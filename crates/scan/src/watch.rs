//! Finding changes without being asked (scanning.md#finding-changes): a
//! location whose backend pushes is watched, and scanned a few seconds after
//! its changes stop; every location is walked on a schedule as well, a day
//! after its last walk when it's watched (events can be lost), six hours
//! after when it isn't (a share that sends no events).
//!
//! A drive mounted inside a location comes back without an event, so while
//! one is away the watcher looks for its files every [`OFFLINE_AGAIN`].
//!
//! [`Watcher::run`] keeps a watch on each reachable location of a library
//! scanned so far, starting and stopping them as locations come, go, and go
//! offline; the [`WALKS`] job, run by the same [`Watcher`], queues the walks
//! that are due.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use catalog::{Catalog, WatchTarget};
use context::{Context, ms};
use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use integrations::Connections;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Jobs};
use sources_api::{ChangeSupport, Ignore, Nudge, Source, SourcePath};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::{OFFLINE_AGAIN, SCAN_LOCATION};

/// The job that queues the walks that are due; it has no subject.
pub const WALKS: &str = "scan.walks";

/// How often [`WALKS`] runs.
pub const WALKS_EVERY: Duration = Duration::from_secs(15 * 60);

/// A watched location is walked this long after its last walk: a safety
/// net, since events can be lost.
pub const WALK_WATCHED: Duration = Duration::from_secs(24 * 60 * 60);

/// A location that isn't watched is walked this long after its last walk.
pub const WALK_UNWATCHED: Duration = Duration::from_secs(6 * 60 * 60);

/// A watched location is scanned once its changes have stopped this long.
pub const QUIET: Duration = Duration::from_secs(5);

/// A location whose changes never stop (a long copy into it) is scanned at
/// least this often all the same; what's still being written settles first.
pub const LONGEST: Duration = Duration::from_secs(5 * 60);

/// How often the watcher looks for locations added, removed, or back.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// After a watch ends, how long before it's tried again.
const WATCH_AGAIN: Duration = Duration::from_secs(10 * 60);

/// Watches locations, and runs [`WALKS`] jobs.
pub struct Watcher {
    context: Context,
    catalog: Catalog,
    connections: Connections,
    /// The locations being watched now.
    watched: Mutex<HashSet<Uuid>>,
    /// The drives each location's last look found back, with when the file
    /// found went missing: one whose files a scan leaves held (its folder
    /// ignored now) isn't scanned for again at every look.
    back: Mutex<HashMap<Uuid, HashMap<Uuid, i64>>>,
    quiet: Duration,
}

/// A look for the drives away from one location.
struct Look {
    /// When it began, in milliseconds since 1970.
    at: i64,
    task: JoinHandle<()>,
}

/// One location's watch.
struct Watching {
    connection: Uuid,
    root: String,
    task: JoinHandle<()>,
    /// Whether the watch began: set by its task.
    began: Arc<AtomicBool>,
    /// When it was first seen ended, in milliseconds since 1970.
    ended: Option<i64>,
    /// How many times in a row it ended without beginning.
    failures: u32,
}

impl Watcher {
    pub fn new(context: Context, catalog: Catalog, connections: Connections) -> Arc<Self> {
        Self::with_quiet(context, catalog, connections, QUIET)
    }

    /// One that waits `quiet` after a location's last change before
    /// scanning it.
    pub fn with_quiet(context: Context, catalog: Catalog, connections: Connections, quiet: Duration) -> Arc<Self> {
        Arc::new(Self {
            context,
            catalog,
            connections,
            watched: Mutex::new(HashSet::new()),
            back: Mutex::new(HashMap::new()),
            quiet,
        })
    }

    /// Whether `location` is being watched now.
    pub fn is_watched(&self, location: Uuid) -> bool {
        self.watched.lock().unwrap_or_else(PoisonError::into_inner).contains(&location)
    }

    fn set_watched(&self, location: Uuid, watched: bool) {
        let mut set = self.watched.lock().unwrap_or_else(PoisonError::into_inner);
        if watched {
            set.insert(location);
        } else {
            set.remove(&location);
        }
    }

    /// Keeps the watches, queuing a scan through `jobs` when a location
    /// changes, until `stopping` turns true.
    pub async fn run(self: Arc<Self>, jobs: Jobs, mut stopping: watch::Receiver<bool>) {
        let mut watching: HashMap<Uuid, Watching> = HashMap::new();
        let mut looks: HashMap<Uuid, Look> = HashMap::new();
        loop {
            match self.targets().await {
                Ok(targets) => {
                    self.look_for_drives(&jobs, &mut looks, &targets);
                    self.refresh(&jobs, &mut watching, targets);
                }
                Err(err) => tracing::error!("the locations to watch can't be read: {err}"),
            }
            tokio::select! {
                changed = stopping.changed() => if changed.is_err() || *stopping.borrow() { break },
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
        }
        for (location, watch) in watching {
            watch.task.abort();
            self.set_watched(location, false);
        }
        for look in looks.into_values() {
            look.task.abort();
        }
    }

    /// Looks for the drives away from each location that's there, every
    /// [`OFFLINE_AGAIN`], queuing a scan of one with a drive back. Each
    /// location has its own look, one at a time, so a drive that never
    /// answers holds up no other's.
    fn look_for_drives(self: &Arc<Self>, jobs: &Jobs, looks: &mut HashMap<Uuid, Look>, targets: &[WatchTarget]) {
        let now = self.context.now_ms();
        let there = |location: &Uuid| targets.iter().any(|t| t.reachable && t.location == *location);
        looks.retain(|location, look| {
            let keep = there(location);
            if !keep {
                look.task.abort();
            }
            keep
        });
        self.back
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|location, _| targets.iter().any(|t| t.location == *location));
        for target in targets.iter().filter(|t| t.reachable) {
            if let Some(look) = looks.get(&target.location)
                && (!look.task.is_finished() || !due(look.at, now, OFFLINE_AGAIN))
            {
                continue;
            }
            // Its connection not open yet: looked at as soon as it is.
            let Some(open) = self.connections.get(target.connection) else {
                continue;
            };
            let Some(source) = sources_api::source_of(open.as_ref()).and_then(|b| b.at(&target.root).ok()) else {
                continue;
            };
            let (watcher, jobs, location) = (Arc::clone(self), jobs.clone(), target.location);
            let task = tokio::spawn(async move {
                if let Err(err) = watcher.look(location, source.as_ref(), &jobs).await {
                    tracing::error!(%location, "the drives away from a location can't be read: {err}");
                }
            });
            looks.insert(target.location, Look { at: now, task });
        }
    }

    /// Queues a scan of `location` where a drive away from it at its last
    /// scan is back, which no look has queued one for: one of its files is
    /// in `source` where it was, and as large. The scan tells whether the
    /// drive is the same one.
    pub async fn look(&self, location: Uuid, source: &dyn Source, jobs: &Jobs) -> Result<(), catalog::CatalogError> {
        let mut back = HashMap::new();
        for file in self.catalog.files_of_drives_away(location).await? {
            if back.contains_key(&file.drive) {
                continue;
            }
            let Ok(path) = SourcePath::new(&file.path) else {
                continue;
            };
            // One that can't be read is away still.
            let Ok(Some(entry)) = source.stat(&path).await else {
                continue;
            };
            if i64::try_from(entry.size) == Ok(file.size) {
                back.insert(file.drive, file.missing_since);
            }
        }
        let looks = || self.back.lock().unwrap_or_else(PoisonError::into_inner);
        let last = looks().get(&location).cloned().unwrap_or_default();
        let new = back.iter().any(|(drive, since)| last.get(drive) != Some(since));
        // Kept once a scan is queued: where it can't be, the next look tries
        // again.
        if !new || self.queue_scan(location, jobs).await {
            looks().insert(location, back);
        }
        Ok(())
    }

    /// Whether a scan of `location` could be queued.
    async fn queue_scan(&self, location: Uuid, jobs: &Jobs) -> bool {
        let queued = jobs.queue(SCAN_LOCATION, &location.to_string(), Class::New, false).await;
        if let Err(err) = &queued {
            tracing::error!(%location, "a scan of a changed location can't be queued: {err}");
        }
        queued.is_ok()
    }

    async fn targets(&self) -> Result<Vec<WatchTarget>, catalog::CatalogError> {
        let mut targets = Vec::new();
        for kind in crate::scanned_kinds() {
            targets.extend(self.catalog.locations_of_kind(kind).await?);
        }
        Ok(targets)
    }

    /// Starts the watches of locations that have none, and stops those of
    /// locations gone, moved or offline. An offline location's scan looks
    /// at it again, and its watch starts when it's back.
    fn refresh(self: &Arc<Self>, jobs: &Jobs, watching: &mut HashMap<Uuid, Watching>, targets: Vec<WatchTarget>) {
        let now = self.context.now_ms();
        let wanted: HashMap<Uuid, &WatchTarget> =
            targets.iter().filter(|t| t.reachable).map(|t| (t.location, t)).collect();
        watching.retain(|location, watch| {
            let keep = wanted.get(location).is_some_and(|t| t.connection == watch.connection && t.root == watch.root);
            if !keep {
                watch.task.abort();
                self.set_watched(*location, false);
            }
            keep
        });
        for (location, target) in wanted {
            let mut failures = 0;
            if let Some(watch) = watching.get_mut(&location) {
                if !watch.task.is_finished() {
                    continue;
                }
                if watch.ended.is_none() {
                    watch.ended = Some(now);
                    let began = watch.began.load(Ordering::Relaxed);
                    watch.failures = if began { 0 } else { watch.failures.saturating_add(1) };
                }
                if now.saturating_sub(watch.ended.unwrap_or(now)) < ms(retry_wait(watch.failures)) {
                    continue;
                }
                failures = watch.failures;
            }
            // Its connection not open yet (at start, before connections
            // open): tried again at the next look, keeping its failures.
            let Some(open) = self.connections.get(target.connection) else {
                continue;
            };
            let began = Arc::new(AtomicBool::new(false));
            let task = self.start(jobs, target, open.as_ref(), Arc::clone(&began));
            // One that can't be watched has a task that's done: tried
            // again after a while, walked meanwhile.
            let task = task.unwrap_or_else(|| tokio::spawn(async {}));
            watching.insert(
                location,
                Watching {
                    connection: target.connection,
                    root: target.root.clone(),
                    task,
                    began,
                    ended: None,
                    failures,
                },
            );
        }
    }

    /// Starts watching `target`, if its backend can push.
    fn start(
        self: &Arc<Self>,
        jobs: &Jobs,
        target: &WatchTarget,
        open: &dyn integrations::Connection,
        began: Arc<AtomicBool>,
    ) -> Option<JoinHandle<()>> {
        let backend = sources_api::source_of(open)?;
        let source = match backend.at(&target.root) {
            Ok(source) => source,
            Err(err) => {
                tracing::warn!(location = %target.location, "the location can't be watched: {err}");
                return None;
            }
        };
        if source.capabilities().changes != ChangeSupport::Push {
            return None;
        }
        let nudges = source.watch(ignore())?;
        let watcher = Arc::clone(self);
        let (location, jobs) = (target.location, jobs.clone());
        Some(tokio::spawn(async move {
            watcher.follow(location, nudges, &jobs, &began).await;
            watcher.set_watched(location, false);
        }))
    }

    /// Scans `location` once each burst of nudges has stopped, until they
    /// end. The first nudge says the watch has begun, and sets `began`.
    async fn follow(&self, location: Uuid, mut nudges: BoxStream<'static, Nudge>, jobs: &Jobs, began: &AtomicBool) {
        while nudges.next().await.is_some() {
            began.store(true, Ordering::Relaxed);
            self.set_watched(location, true);
            let ended = settle(&mut nudges, self.quiet).await;
            self.queue_scan(location, jobs).await;
            if ended {
                break;
            }
        }
        tracing::debug!(%location, "the location's watch ended; it's walked until it's watched again");
    }

    /// The locations whose walk is due: those never walked, those watched
    /// and walked [`WALK_WATCHED`] ago, and the rest walked
    /// [`WALK_UNWATCHED`] ago. A walk counts from when its scan began,
    /// whether it finished or not: one running isn't due again, and one
    /// that fails for good isn't tried more often than its schedule.
    pub async fn walks_due(&self) -> Result<Vec<Uuid>, catalog::CatalogError> {
        let targets = self.targets().await?;
        // After reading: a scan begun meanwhile isn't from the future.
        let now = self.context.now_ms();
        Ok(targets
            .into_iter()
            .filter(|t| {
                let every = if self.is_watched(t.location) { WALK_WATCHED } else { WALK_UNWATCHED };
                t.walked_at.is_none_or(|at| due(at, now, every))
            })
            .map(|t| t.location)
            .collect())
    }
}

/// What a watch doesn't nudge for: changes no scan reads.
fn ignore() -> Ignore {
    Arc::new(|path: &SourcePath, kind| crate::media::ignored_change(path, kind))
}

/// Waits for the nudges to stop for `quiet` ([`QUIET`]), or for
/// [`LONGEST`]. Returns whether they ended.
async fn settle(nudges: &mut BoxStream<'static, Nudge>, quiet: Duration) -> bool {
    let longest = tokio::time::sleep(LONGEST);
    tokio::pin!(longest);
    loop {
        tokio::select! {
            () = &mut longest => return false,
            next = tokio::time::timeout(quiet, nudges.next()) => match next {
                Err(_) => return false,
                Ok(Some(Nudge)) => {}
                Ok(None) => return true,
            },
        }
    }
}

/// Whether what's done `every` so often, last at `at`, is due. One from
/// the future (a clock put back) is: it would otherwise wait as long as
/// the clock was wrong.
fn due(at: i64, now: i64, every: Duration) -> bool {
    at > now || now.saturating_sub(at) >= ms(every)
}

/// How long after a watch ended it's tried again, after `failures` in a
/// row that never began: one that keeps failing (a library with more
/// folders than the system lets be watched) is tried less and less often,
/// up to every 5 hours and 20 minutes.
fn retry_wait(failures: u32) -> Duration {
    WATCH_AGAIN.saturating_mul(1 << failures.saturating_sub(1).min(5))
}

impl Handler for Watcher {
    fn kind(&self) -> &'static str {
        WALKS
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let due = self.walks_due().await.map_err(|err| JobError::retry(format!("the catalog failed: {err}")))?;
            for location in due {
                job.queue(SCAN_LOCATION, &location.to_string(), Class::Upkeep)
                    .await
                    .map_err(|err| JobError::retry(format!("a walk can't be queued: {err}")))?;
            }
            Ok(Done::Finished)
        })
    }
}

/// The schedule that runs [`WALKS`].
pub fn walks_schedule() -> jobs::Schedule {
    jobs::Schedule {
        name: WALKS.into(),
        every: WALKS_EVERY,
        kind: WALKS,
        subject: String::new(),
        class: Class::Upkeep,
        check: true,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use sources_api::EntryKind;

    use super::*;

    /// Nudges after each of `gaps`, counting them in `sent`, then holds
    /// the stream open.
    fn nudging(gaps: Vec<Duration>, sent: Arc<AtomicUsize>) -> BoxStream<'static, Nudge> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            for gap in gaps {
                tokio::time::sleep(gap).await;
                sent.fetch_add(1, Ordering::Relaxed);
                if tx.send(Nudge).is_err() {
                    return;
                }
            }
            std::future::pending::<()>().await;
        });
        futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|n| (n, rx)) }).boxed()
    }

    fn millis(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[tokio::test(start_paused = true)]
    async fn changes_closer_than_quiet_settle_once_after_the_last() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut nudges = nudging(vec![millis(0), millis(50), millis(250), millis(50), millis(290)], Arc::clone(&sent));
        assert!(nudges.next().await.is_some());
        assert!(!settle(&mut nudges, millis(300)).await);
        assert_eq!(sent.load(Ordering::Relaxed), 5, "settled before the burst ended");
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_as_long_as_quiet_settles() {
        let sent = Arc::new(AtomicUsize::new(0));
        let mut nudges = nudging(vec![millis(0), millis(50), millis(400), millis(0)], Arc::clone(&sent));
        assert!(nudges.next().await.is_some());
        assert!(!settle(&mut nudges, millis(300)).await);
        assert_eq!(sent.load(Ordering::Relaxed), 2);
        // The next burst settles by itself.
        assert!(nudges.next().await.is_some());
        assert!(!settle(&mut nudges, millis(300)).await);
        assert_eq!(sent.load(Ordering::Relaxed), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn changes_that_never_stop_settle_at_the_longest() {
        let sent = Arc::new(AtomicUsize::new(0));
        let every = millis(100);
        let mut nudges = nudging(vec![every; 10_000], Arc::clone(&sent));
        assert!(nudges.next().await.is_some());
        assert!(!settle(&mut nudges, millis(300)).await);
        let sent = sent.load(Ordering::Relaxed);
        let expected = usize::try_from(LONGEST.as_millis() / every.as_millis()).unwrap();
        assert!((expected..=expected + 2).contains(&sent), "{sent} nudges before settling");
    }

    #[tokio::test(start_paused = true)]
    async fn nudges_that_end_settle_as_ended() {
        let mut nudges = futures_util::stream::iter([Nudge, Nudge]).boxed();
        assert!(settle(&mut nudges, millis(300)).await);
    }

    #[test]
    fn a_watch_ignores_changes_no_scan_reads() {
        let ignore = ignore();
        let path = |p: &str| SourcePath::new(p).unwrap();
        assert!(ignore(&path("Heat (1995)/.DS_Store"), EntryKind::File));
        assert!(ignore(&path("Heat (1995)/Heat (1995).mkv.part"), EntryKind::File));
        assert!(ignore(&path("@eaDir"), EntryKind::Folder));
        assert!(!ignore(&path("Heat (1995)/.ignore"), EntryKind::File));
        assert!(!ignore(&path("Heat (1995)/Heat (1995).mkv"), EntryKind::File));
        assert!(!ignore(&path("Heat (1995)"), EntryKind::Folder));
    }

    #[test]
    fn a_location_is_looked_at_for_its_drives_every_10_minutes() {
        let minutes = |n: i64| n * 60 * 1000;
        assert!(!due(minutes(100), minutes(109), OFFLINE_AGAIN));
        assert!(due(minutes(100), minutes(110), OFFLINE_AGAIN));
        assert!(due(minutes(100), minutes(99), OFFLINE_AGAIN), "a clock put back");
    }

    #[test]
    fn a_watch_that_keeps_failing_is_tried_less_and_less_often() {
        let minutes = |failures| retry_wait(failures).as_secs() / 60;
        // One that began and ended, or failed once: 10 minutes.
        assert_eq!(minutes(0), 10);
        assert_eq!(minutes(1), 10);
        assert_eq!(minutes(2), 20);
        assert_eq!(minutes(3), 40);
        assert_eq!(minutes(6), 320);
        assert_eq!(minutes(60), 320);
    }
}
