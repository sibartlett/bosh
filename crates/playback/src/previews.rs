//! Seek previews (scanning.md#seek-previews): sprite sheets for the seek
//! bar, made by the transcoder in the background for each video file once,
//! and kept by fingerprint in `generated/` (ops.md#the-data-folder): a set's
//! sheets are `generated/ab/{fingerprint}-{size}/previews/0.jpg`, `1.jpg`…,
//! `ab` the fingerprint's first byte in hex.
//!
//! The job ([`PREVIEWS`]) has three kinds of subject:
//!
//! - [`EVERY_LOCATION`], on a schedule every hour and when a location's
//!   files are probed: queues each location with files to make previews
//!   for, and lets go of sets no file has any more.
//! - A location's id: its backlog, in the order every per-file job goes in
//!   (scanning.md#the-order: what's most likely played next first), in the
//!   Idle class, so it waits while anything plays and for quiet hours
//!   (scanning.md#background-work), unless an administrator asked for it
//!   now ([`Previews::make_now`]). Stopped, it goes on from where it was in
//!   that order.
//! - `{location}/{file}`: one file, as someone opened its title, in the
//!   Waiting class, so it's made at once whatever the hour.
//!
//! Every job holds its location's storage, the disk, array, pool or server
//! its folder is on (the `disks` crate tells), so a hard disk or an array
//! of them is read for one set at a time, whichever libraries' folders are
//! on it, and a solid-state disk for up to four; and one of the
//! transcoder's slots for previews. A set takes as long as its file takes
//! to read; the job stops when asked, and ends the one under way, so the
//! transcoder's slot is free for what stopped it. A location's storage is
//! looked for once a transcoder is up at start and by the hourly look, for
//! the folders with previews to make, again after a day; until
//! it's known, its jobs hold the location's own. A location whose storage
//! can't be told (a union's folder) is read alone: its backlog runs beside
//! no other, though an opened title still runs beside it.
//!
//! A file the transcoder can't make them for (it answers `failed`, or won't
//! for want of a video) is marked with its reason and the transcoder's own
//! words, and isn't tried again until it changes or an administrator says
//! Try again, which is kept until they're made or fail again, so its row in
//! Activity says what came of it. A file that can't be read now (offline,
//! the transcoder away or timing out, its share dropping as it's read) is
//! left for the next pass, and isn't the file's failure.
//!
//! Files the transcoder doesn't read by path get none, whatever their
//! library's switches (scanning.md#background-work): `.strm` copies (their
//! library's "Also for .strm copies" is kept but not acted on, and not
//! offered) and copies in locations that aren't folders on this server.
//! Their locations aren't queued, and their files aren't counted in what's
//! left ([`Previews::without_previews`]); a copy's row says why
//! ([`CopyPreviews::None`]). Nor do files only in copies in several files
//! (`cd1`, `cd2`), as nothing shows them: the catalog leaves those out.
//!
//! While a set is made, the transcoder says how far it has read the file
//! ([`Making::progress`]), for Activity → Tasks and the copy's row.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use catalog::{
    Catalog, CatalogError, PreviewFailure, PreviewKey, PreviewSet, PreviewsMade, RankCursor, RankFilter, ToPreview,
};
use db::{Db, DbError};
use disks::{Disk, Disks, Source};
use integrations::Connections;
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Jobs, Retried, Schedule, StopWhy};
use sources_api::{Locator, SourceError};
use tokio::sync::{Semaphore, broadcast};
use transcoder_api::TrickplayInfo;
use uuid::Uuid;

use crate::transcoder::{Transcoder, TranscoderError, Transcoders, Unlocated};

/// The job that makes seek previews; its subject is [`EVERY_LOCATION`], a
/// location's id, or `{location}/{file}`.
pub const PREVIEWS: &str = "playback.previews";
/// The subject of the job that queues every location with previews to make.
pub const EVERY_LOCATION: &str = "all";
/// How often every location is looked through for previews to make.
pub const PREVIEWS_EVERY: Duration = Duration::from_secs(60 * 60);
/// The one width made, for every client (scanning.md#seek-previews).
pub const WIDTH: u32 = 320;
/// The transcoder's slots for previews: a job holds one while it makes a
/// set. Two at most, so a title someone opened needn't wait for the
/// backlog's set; as many as the transcoder makes at once, so one opened
/// takes the backlog's slot rather than waiting in the transcoder behind it
/// ([`Previews::follow_transcoders`]).
pub const TRANSCODER_SLOTS: u32 = 2;
/// The resource of those slots.
pub const TRANSCODER_SLOT: &str = "transcoder.previews";
/// Files read from the catalog at a time.
const PAGE: u32 = 32;
/// Transcoder errors in a row (not about a file) that end a pass.
const TROUBLE_IN_A_ROW: u32 = 3;
/// Sheets in a set at most: a set ten days long at one every 10 seconds.
const SHEETS_AT_MOST: u32 = 1000;
/// How soon a file asked for at once looks again when another job was
/// making its set.
const BUSY_LOOK: Duration = Duration::from_secs(30);
/// How often a set being made looks whether it should stop.
const STOP_LOOK: Duration = Duration::from_millis(500);
/// How many of those looks to each asking the transcoder how far it has
/// got: every 2 seconds.
const PROGRESS_LOOKS: u32 = 4;
/// How long a try again may be in line with no job before the hourly look
/// puts its failure back (milliseconds): past any race with its queueing.
const RETRY_LOST_AFTER: i64 = 10 * 60 * 1000;
/// How long what came of Try again is kept: as long as runs are.
const RETRIES_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Files that get previews made at once are told about in at most this
/// many changes before a slow listener misses some.
const MADE_KEPT: usize = 64;
/// How long a location's storage is looked for: a share whose disks sleep
/// answers within it. One that doesn't ends the look at every location,
/// which the next hour's goes on with, that one last.
const STORAGE_LOOK: Duration = Duration::from_secs(60);
/// Locations' storage looked for at once at most: a share that doesn't
/// answer holds a blocking thread for each, and no more than these.
const STORAGE_LOOKS: usize = 2;
/// How long a location's storage, once found, holds before it's looked for
/// again: disks are rarely moved, and a look may wake a sleeping one.
const STORAGE_KEPT: Duration = Duration::from_secs(24 * 60 * 60);
/// The resource every backlog holds one of, and a backlog read alone all
/// of ([`storage_claims`]); opened titles hold none.
pub const READ_ALONE: &str = "disk.alone";

/// Makes seek previews, runs [`PREVIEWS`] jobs, and keeps their sheets.
pub struct Previews {
    context: context::Context,
    db: Db,
    catalog: Catalog,
    connections: Connections,
    transcoders: Transcoders,
    /// `generated/`.
    dir: PathBuf,
    jobs: OnceLock<Jobs>,
    /// An administrator asked for the backlog now (Make them now), until
    /// it's done, they go back to quiet hours, or the server restarts.
    now: AtomicBool,
    /// The files being made now, with why.
    making: Mutex<HashMap<Uuid, Making>>,
    /// The sets being made now: a set two locations' files share is made
    /// by one job at a time, and isn't tidied away meanwhile.
    keys: Mutex<HashSet<PreviewKey>>,
    /// Sets made since the start, and as many at the last look while Make
    /// them now runs: one that made none ends it.
    sets_made: AtomicU64,
    /// Sets made at the look since which none has been, and when that look
    /// was (milliseconds since 1970).
    last_look: Mutex<Option<(u64, i64)>>,
    /// Files that have previews now, made a moment ago.
    made: broadcast::Sender<Vec<Uuid>>,
    /// Which storage files are read from.
    disks: Arc<Disks>,
    /// Each location's storage, its own and that of the mounts below it,
    /// as last found, and when: its jobs hold it.
    storages: Mutex<HashMap<Uuid, (Vec<Disk>, std::time::SystemTime)>>,
    /// Looks for locations' storage ([`STORAGE_LOOKS`]).
    looks: Arc<Semaphore>,
    /// Held by the look at every location's storage under way.
    finding: tokio::sync::Mutex<()>,
    /// Locations whose storage didn't answer at the last look.
    stuck: Mutex<HashSet<Uuid>>,
}

/// A file being made now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Making {
    pub file: Uuid,
    /// Someone opened its title: it goes first, whatever the hour.
    pub opened: bool,
    /// Since when (milliseconds since 1970).
    pub since: i64,
    /// How far the transcoder has read it, in whole percent: `None` until
    /// it says, and from transcoders that don't. Only this video's.
    pub progress: Option<u8>,
}

/// A copy's seek previews, as its row in Copies and files says them
/// ([`Previews::copies`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyPreviews {
    /// It gets none, whatever its library's switches: a `.strm` copy
    /// (`strm`), or one in a location that isn't a folder on this server.
    None { strm: bool },
    /// Its library has them off.
    Off { library: Uuid, name: String },
    /// Its folder can't be reached now.
    Offline,
    /// Made: its sheets and their bytes; and when, if Try again made them.
    Made { sheets: i64, bytes: i64, tried_again: Option<i64> },
    /// Being made now: how far, and whether by Try again.
    Making(Making, bool),
    /// In line to be made, at once (its title was opened), or by Try again
    /// (`true`).
    Waiting(bool),
    /// Not made yet, and not in line: the backlog makes them, in quiet
    /// hours (or now, if asked), in the order.
    Later,
    /// Not made yet, and nothing makes them: no transcoder makes previews.
    NoTranscoder,
    /// They couldn't be made: why, the transcoder's words, and, when Try
    /// again failed again, when and whether the same way.
    Failed { code: String, said: String, again: Option<(i64, bool)> },
}

/// What a pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewsRun {
    pub made: usize,
    pub failed: usize,
    /// Left for later: not readable now, changed meanwhile, or only
    /// through the read proxy.
    pub skipped: usize,
    /// It stopped early, as asked.
    pub stopped: bool,
    /// A file's set was being made by another job: one asked for at once
    /// looks again shortly, in case that job stops before it's done.
    pub busy: bool,
}

/// Why a pass stopped before its end.
#[derive(Debug, thiserror::Error)]
pub enum PreviewsError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error("the transcoder isn't running")]
    NoTranscoder,
    #[error("the transcoder makes no seek previews")]
    NoTrickplay,
    #[error(transparent)]
    Transcoder(#[from] TranscoderError),
    #[error("the sheets can't be kept: {0}")]
    Disk(#[from] std::io::Error),
}

/// What became of a look for a location's storage.
enum Look {
    Found,
    /// It didn't answer in time: its share may hang.
    Unanswered,
    /// Every look is held by a share that didn't answer.
    Busy,
}

/// What became of one file.
enum Outcome {
    Made,
    /// With why, as its code.
    Failed(PreviewFailure),
    Skipped,
    Stopped,
}

/// A job's subject, read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subject {
    Every,
    Location(Uuid),
    File { location: Uuid, file: Uuid },
}

impl Subject {
    fn parse(subject: &str) -> Option<Self> {
        if subject == EVERY_LOCATION {
            return Some(Self::Every);
        }
        match subject.split_once('/') {
            Some((location, file)) => Some(Self::File { location: location.parse().ok()?, file: file.parse().ok()? }),
            None => Some(Self::Location(subject.parse().ok()?)),
        }
    }
}

/// The subject of a job making one file's previews.
pub fn file_subject(location: Uuid, file: Uuid) -> String {
    format!("{location}/{file}")
}

impl Previews {
    /// Previews kept in `dir` (`generated/`), made by the transcoder Bosh
    /// starts: it reads files through this computer's disks.
    pub fn new(
        context: context::Context,
        db: Db,
        catalog: Catalog,
        connections: Connections,
        transcoders: Transcoders,
        dir: PathBuf,
    ) -> Arc<Self> {
        Self::with_disks(context, db, catalog, connections, transcoders, dir, Disks::new(Source::System, false))
    }

    /// As [`Previews::new`], files read from the storage `disks` tells.
    pub fn with_disks(
        context: context::Context,
        db: Db,
        catalog: Catalog,
        connections: Connections,
        transcoders: Transcoders,
        dir: PathBuf,
        disks: Disks,
    ) -> Arc<Self> {
        Arc::new(Self {
            context,
            db,
            catalog,
            connections,
            transcoders,
            dir,
            jobs: OnceLock::new(),
            now: AtomicBool::new(false),
            making: Mutex::new(HashMap::new()),
            keys: Mutex::new(HashSet::new()),
            sets_made: AtomicU64::new(0),
            last_look: Mutex::new(None),
            made: broadcast::channel(MADE_KEPT).0,
            disks: Arc::new(disks),
            storages: Mutex::new(HashMap::new()),
            looks: Arc::new(Semaphore::new(STORAGE_LOOKS)),
            finding: tokio::sync::Mutex::new(()),
            stuck: Mutex::new(HashSet::new()),
        })
    }

    /// The queue it queues its locations' jobs in, once it's built.
    pub fn set_jobs(&self, jobs: Jobs) {
        jobs.set_capacity(READ_ALONE, TRANSCODER_SLOTS);
        let _ = self.jobs.set(jobs);
    }

    /// The schedule that looks through every location for previews to make.
    pub fn schedule() -> Schedule {
        Schedule {
            name: PREVIEWS.to_owned(),
            every: PREVIEWS_EVERY,
            kind: PREVIEWS,
            subject: EVERY_LOCATION.to_owned(),
            class: Class::Upkeep,
            check: true,
        }
    }

    /// Where a set's sheets are kept.
    pub fn folder(&self, key: &PreviewKey) -> PathBuf {
        let name = key.folder();
        self.dir.join(name.get(..2).unwrap_or("00")).join(name).join("previews")
    }

    /// The sheet `n` of a set, as kept: `None` when there's no such sheet.
    pub async fn sheet(&self, set: &PreviewSet, n: i64) -> Option<Vec<u8>> {
        if n < 0 || n >= set.sheets {
            return None;
        }
        tokio::fs::read(self.folder(&set.key).join(format!("{n}.jpg"))).await.ok()
    }

    /// Files that have previews now, as each set is made: a session playing
    /// one gains them partway (playback.md#progress-and-markers).
    pub fn made(&self) -> broadcast::Receiver<Vec<Uuid>> {
        self.made.subscribe()
    }

    /// The files being made now.
    pub fn making(&self) -> Vec<Making> {
        let mut making: Vec<Making> =
            self.making.lock().unwrap_or_else(PoisonError::into_inner).values().copied().collect();
        making.sort_by_key(|m| (m.since, m.file));
        making
    }

    /// Whether an administrator asked for the backlog now.
    pub fn asked_now(&self) -> bool {
        self.now.load(Ordering::Relaxed)
    }

    /// The transcoder's version of previews, if one is running that makes
    /// them.
    pub fn version(&self) -> Option<u32> {
        self.transcoders.current().map(|t| t.trickplay_version()).filter(|v| *v > 0)
    }

    /// Makes the backlog now, rather than in quiet hours (Make them now):
    /// every library's, still waiting while anything plays, until it's
    /// done, [`Previews::back_to_quiet_hours`], or a restart.
    pub async fn make_now(&self, jobs: &Jobs) -> Result<(), PreviewsError> {
        *self.last_look.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.now.store(true, Ordering::Relaxed);
        jobs.set_soon(PREVIEWS, true).await.map_err(db_error)?;
        // Every location with work, now rather than at the next hour.
        jobs.queue(PREVIEWS, EVERY_LOCATION, Class::Upkeep, false).await.map_err(db_error)?;
        Ok(())
    }

    /// Back to quiet hours: the backlog waits for them again.
    pub async fn back_to_quiet_hours(&self, jobs: &Jobs) -> Result<(), PreviewsError> {
        self.now.store(false, Ordering::Relaxed);
        jobs.set_soon(PREVIEWS, false).await.map_err(db_error)?;
        Ok(())
    }

    /// At start: Make them now ends with a restart, so jobs left marked
    /// soon by it wait for quiet hours again.
    pub async fn forget_now(&self, jobs: &Jobs) -> Result<(), DbError> {
        self.now.store(false, Ordering::Relaxed);
        jobs.set_soon(PREVIEWS, false).await.map(drop)
    }

    /// Someone opened `work` (its page, or playing it): its files' previews
    /// are made at once, whatever the hour, if they aren't yet.
    pub async fn opened(&self, work: Uuid) -> Result<(), PreviewsError> {
        self.opened_only(work, None).await
    }

    /// As [`Previews::opened`], but only `files` of it: those of the copies
    /// the one who opened it may play.
    pub async fn opened_only(&self, work: Uuid, files: Option<&[Uuid]>) -> Result<(), PreviewsError> {
        let Some(jobs) = self.jobs.get() else { return Ok(()) };
        let Some(version) = self.version() else { return Ok(()) };
        for (location, file) in self.catalog.work_files_to_preview(work, version).await? {
            if files.is_some_and(|only| !only.contains(&file)) {
                continue;
            }
            jobs.queue(PREVIEWS, &file_subject(location, file), Class::Waiting, true).await.map_err(db_error)?;
        }
        Ok(())
    }

    /// Try again for a file previews couldn't be made for: made at once,
    /// or why they can't be, its failure left as it was.
    pub async fn try_again(&self, jobs: &Jobs, file: Uuid) -> Result<Retried, PreviewsError> {
        let Some(known) = self.catalog.file_previews(&[file]).await?.remove(&file) else {
            return Ok(Retried::Settled);
        };
        let trying = known.retry.is_some_and(|r| r.ended.is_none());
        if !known.there || (!trying && self.catalog.still_without_previews(&[file]).await?.is_empty()) {
            return Ok(Retried::Settled);
        }
        if !known.on {
            return Ok(Retried::Off);
        }
        if !known.reachable {
            return Ok(Retried::Offline);
        }
        if !known.video {
            return Ok(Retried::Unread);
        }
        let Some(version) = self.version() else { return Ok(Retried::NoTranscoder) };
        if self.connections.get(known.connection).is_none() {
            return Ok(Retried::Offline);
        }
        // Not a folder the transcoder can read.
        if !self.read_by_path(known.connection, &known.root) {
            return Ok(Retried::Unread);
        }
        // In line already.
        if trying {
            return Ok(Retried::Queued);
        }
        if !self.catalog.forget_preview_failure(file).await? {
            return Ok(Retried::Settled);
        }
        let Some(found) = self.catalog.file_to_preview(file, version).await? else {
            // It changed meanwhile: its failure is put back.
            self.catalog.abandon_preview_retry(file, version, self.context.now_ms()).await?;
            return Ok(Retried::Settled);
        };
        jobs.queue(PREVIEWS, &file_subject(found.location, found.id), Class::Waiting, true).await.map_err(db_error)?;
        Ok(Retried::Queued)
    }

    /// A file tried again whose job ended without making its previews or
    /// failing (skipped: offline, the transcoder away or busy with an
    /// error of its own; or none to make them with): its failure is put
    /// back, with Try again, rather than left in line for good.
    /// Only a try of the file's own, asked by `started`, when this job
    /// began: not a copy's with the same fingerprint, nor one asked since.
    async fn tried_for_nothing(&self, subject: Subject, started: i64) {
        let Subject::File { file, .. } = subject else { return };
        if let Err(err) = self.catalog.abandon_preview_retry(file, self.version().unwrap_or(1), started).await {
            tracing::warn!(file = %file, "a seek previews' Try again that came to nothing can't be put back: {err}");
        }
    }

    /// Queues the backlog of `locations`, as their files are probed.
    pub async fn queue_locations(&self, jobs: &Jobs, locations: &[Uuid]) -> Result<(), DbError> {
        let soon = self.asked_now();
        for location in locations {
            jobs.queue(PREVIEWS, &location.to_string(), Class::Idle, soon).await?;
        }
        Ok(())
    }

    /// The storage `location`'s jobs hold, as last found: its own and that
    /// of the mounts below it.
    pub fn storage(&self, location: Uuid) -> Option<Vec<Disk>> {
        self.storages.lock().unwrap_or_else(PoisonError::into_inner).get(&location).map(|(disks, _)| disks.clone())
    }

    /// What a job reading `location`'s files holds of their storage, as
    /// its previews do, without their transcoder slot: each storage its
    /// folder is on where it's been found, else the location's own. Scans
    /// and probes hold it ([`jobs::StorageClaims`]), so a hard disk is read
    /// by one of them, or a set of previews, at once.
    pub fn read_claims(&self, location: Uuid) -> Vec<Claim> {
        let mut claims = storage_claims(location, self.storage(location).as_deref(), false);
        claims.retain(|claim| claim.resource != TRANSCODER_SLOT);
        claims
    }

    /// Looks for the storage of the folders with previews to make that the
    /// transcoder reads by path, not found in the last [`STORAGE_KEPT`]: by
    /// the hourly look, and once a transcoder is up at start. Those that
    /// didn't answer last time go last; one that doesn't answer, or no look
    /// free (each held by a share that didn't), ends it. One at a time:
    /// another meanwhile does nothing.
    pub async fn find_storages(&self) {
        let (Some(jobs), Some(version)) = (self.jobs.get(), self.version()) else { return };
        let Ok(_one) = self.finding.try_lock() else { return };
        let Ok(mut locations) = self.locations_to_preview(version).await else { return };
        {
            let mut stuck = self.stuck.lock().unwrap_or_else(PoisonError::into_inner);
            stuck.retain(|location| locations.contains(location));
            locations.sort_by_key(|location| stuck.contains(location));
        }
        let now = self.context.clock().now();
        for location in locations {
            let found = self.storages.lock().unwrap_or_else(PoisonError::into_inner).get(&location).map(|f| f.1);
            if found.is_some_and(|at| now.duration_since(at).is_ok_and(|age| age < STORAGE_KEPT)) {
                continue;
            }
            let Ok(Some(target)) = self.catalog.scan_target(location).await else { continue };
            if !target.reachable || !self.read_by_path(target.connection, &target.root) {
                continue;
            }
            match self.find_storage(jobs, location, PathBuf::from(target.root), now).await {
                Look::Found => {
                    self.stuck.lock().unwrap_or_else(PoisonError::into_inner).remove(&location);
                }
                Look::Unanswered => {
                    tracing::debug!(%location, "a location's storage can't be found now");
                    self.stuck.lock().unwrap_or_else(PoisonError::into_inner).insert(location);
                    return;
                }
                Look::Busy => return,
            }
        }
    }

    /// [`Previews::find_storages`] once a transcoder that makes previews is
    /// up: at start, as the hourly look may be an hour away.
    pub async fn find_storages_once_up(self: Arc<Self>) {
        let mut changes = self.transcoders.changes();
        let up = changes.wait_for(|t| t.as_ref().is_some_and(|t| t.trickplay_version() > 0)).await.is_ok();
        if up {
            self.find_storages().await;
        }
    }

    /// The locations with files to make previews for by a transcoder of
    /// `version`, but those whose files can't have them.
    async fn locations_to_preview(&self, version: u32) -> Result<Vec<Uuid>, CatalogError> {
        let mut locations = self.catalog.locations_to_preview(version).await?;
        if !locations.is_empty() {
            let without = self.without_previews().await?;
            locations.retain(|l| !without.contains(l));
        }
        Ok(locations)
    }

    /// The locations of libraries that can have previews whose files can't:
    /// those the transcoder doesn't read by path (a bucket's, a source
    /// server's), whatever their switches. Their files aren't counted in
    /// what's left, nor queued.
    pub async fn without_previews(&self) -> Result<Vec<Uuid>, CatalogError> {
        Ok(self
            .catalog
            .preview_locations()
            .await?
            .into_iter()
            .filter(|(_, connection, root)| !self.read_by_path(*connection, root))
            .map(|(location, _, _)| location)
            .collect())
    }

    /// The files being tried again (Try again), in the order asked, each
    /// with how far it's got if it's being made now.
    pub async fn retrying(&self) -> Result<Vec<(Uuid, Option<Making>)>, CatalogError> {
        let making = self.making.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Ok(self.catalog.retrying_previews().await?.into_iter().map(|file| (file, making.get(&file).copied())).collect())
    }

    /// Each of `files`' seek previews, as its copy's row says them; a file
    /// that isn't a video, or isn't in a library that has them, isn't
    /// there. One to make is in line if a job of its own is queued (its
    /// title was opened, or Try again), else it waits for the backlog.
    pub async fn copies(&self, files: &[Uuid]) -> Result<HashMap<Uuid, CopyPreviews>, CatalogError> {
        let version = self.version();
        let making = self.making.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut states = HashMap::new();
        let mut later = Vec::new();
        for (file, f) in self.catalog.file_previews(files).await? {
            if !f.video_library {
                continue;
            }
            let retrying = f.retry.is_some_and(|r| r.ended.is_none());
            let state = if f.strm {
                CopyPreviews::None { strm: true }
            } else if !self.read_by_path(f.connection, &f.root) {
                CopyPreviews::None { strm: false }
            } else if !f.on {
                CopyPreviews::Off { library: f.library, name: f.library_name }
            } else if let Some(m) = making.get(&file) {
                CopyPreviews::Making(*m, retrying)
            } else if let Some((code, said)) = f.failure {
                let again = f.retry.and_then(|r| r.ended.filter(|_| !r.made).map(|at| (at, r.same_way)));
                CopyPreviews::Failed { code, said, again }
            } else if let Some(sheets) = f.sheets.filter(|_| f.version.is_some_and(|v| Some(v) >= version)) {
                let tried_again = f.retry.filter(|r| r.made).and_then(|r| r.ended);
                CopyPreviews::Made { sheets, bytes: f.bytes, tried_again }
            } else if !f.reachable {
                CopyPreviews::Offline
            } else if !f.video {
                continue;
            } else if version.is_none() {
                // An older transcoder's set still shows until it's made again.
                match f.sheets {
                    Some(sheets) => CopyPreviews::Made { sheets, bytes: f.bytes, tried_again: None },
                    None => CopyPreviews::NoTranscoder,
                }
            } else if retrying {
                CopyPreviews::Waiting(true)
            } else {
                // In line or not: asked of the queue for all of them at once.
                later.push((file_subject(f.location, file), file));
                CopyPreviews::Later
            };
            states.insert(file, state);
        }
        // In line: a job of its own is queued (its title was opened).
        if let Some(jobs) = self.jobs.get()
            && !later.is_empty()
        {
            let subjects: Vec<String> = later.iter().map(|(subject, _)| subject.clone()).collect();
            let queued = jobs.queued(PREVIEWS, &subjects).await.unwrap_or_default();
            for (subject, file) in later {
                if queued.contains(&subject) {
                    states.insert(file, CopyPreviews::Waiting(false));
                }
            }
        }
        Ok(states)
    }

    /// Whether the transcoder reads the files of a location at `root` of
    /// `connection` by their path, as it does this computer's folders.
    fn read_by_path(&self, connection: Uuid, root: &str) -> bool {
        let Some(open) = self.connections.get(connection) else { return false };
        let Some(backend) = sources_api::source_of(open.as_ref()) else { return false };
        backend.at(root).is_ok_and(|source| source.capabilities().locators.path)
    }

    /// Looks for the storage of `location`'s folder `root`, and keeps it,
    /// each with its width as the queue's capacity, if it answers within
    /// [`STORAGE_LOOK`] and a look is free.
    async fn find_storage(&self, jobs: &Jobs, location: Uuid, root: PathBuf, now: std::time::SystemTime) -> Look {
        let Ok(permit) = self.looks.clone().try_acquire_owned() else { return Look::Busy };
        let disks = self.disks.clone();
        let look = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            disks.under(&root, now)
        });
        let Ok(Ok(found)) = tokio::time::timeout(STORAGE_LOOK, look).await else { return Look::Unanswered };
        for disk in &found {
            jobs.set_capacity(&storage_resource(disk), u32::from(disk.width));
        }
        self.storages.lock().unwrap_or_else(PoisonError::into_inner).insert(location, (found, now));
        Look::Found
    }

    /// Removes the previews made for `library`'s files, but those another
    /// library with them on uses: the bytes freed.
    pub async fn remove_for_library(&self, library: Uuid) -> Result<i64, PreviewsError> {
        let (keys, bytes) = self.catalog.forget_library_previews(library).await?;
        for key in &keys {
            self.remove_sheets(key).await;
        }
        Ok(bytes)
    }

    /// Lets go of sets no file has any more, and their sheets; and of sets
    /// whose sheets are gone (a restore leaves them out, ops.md#backups),
    /// so they're made again. How many sets went.
    pub async fn tidy(&self) -> Result<usize, PreviewsError> {
        let keys = self.catalog.forget_unused_previews().await?;
        // Their rows are gone: their sheets go before anything else can fail.
        for key in &keys {
            self.remove_sheets(key).await;
        }
        let kept = context::ms(RETRIES_KEPT);
        if let Err(err) = self.catalog.forget_old_preview_retries(self.context.now_ms().saturating_sub(kept)).await {
            tracing::warn!("seek previews' old tries again can't be forgotten: {err}");
        }
        if let Err(err) = self.put_back_lost_retries().await {
            tracing::warn!("seek previews' tries again whose job is gone can't be put back: {err}");
        }
        let mut missing = Vec::new();
        for key in self.catalog.made_preview_keys().await? {
            // One being made again is between its folders.
            if self.keys.lock().unwrap_or_else(PoisonError::into_inner).contains(&key) {
                continue;
            }
            if !tokio::fs::try_exists(self.folder(&key)).await.unwrap_or(true) {
                missing.push(key);
            }
        }
        if !missing.is_empty() {
            tracing::info!(sets = missing.len(), "seek previews whose sheets are gone are made again");
            self.catalog.forget_previews(&missing).await?;
        }
        Ok(keys.len())
    }

    /// Tries again whose job is gone without an end (the queue gave up on
    /// it, its file went), asked a while ago and not being made: their
    /// failures are put back, with Try again, rather than left in line.
    async fn put_back_lost_retries(&self) -> Result<(), PreviewsError> {
        let Some(jobs) = self.jobs.get() else { return Ok(()) };
        let now = self.context.now_ms();
        let making = self.making.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let version = self.version().unwrap_or(1);
        for (file, location, asked) in self.catalog.pending_preview_retries().await? {
            if now.saturating_sub(asked) < RETRY_LOST_AFTER || making.contains_key(&file) {
                continue;
            }
            // One that can't be looked at is left for the next look; the rest go on.
            if let Some(location) = location {
                let subject = file_subject(location, file);
                match jobs.queued(PREVIEWS, std::slice::from_ref(&subject)).await {
                    Ok(queued) if !queued.is_empty() => continue,
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!(file = %file, "a seek previews' try again can't be looked at: {err}");
                        continue;
                    }
                }
            }
            if let Err(err) = self.catalog.abandon_preview_retry(file, version, asked).await {
                tracing::warn!(file = %file, "a seek previews' try again whose job is gone can't be put back: {err}");
            }
        }
        Ok(())
    }

    async fn remove_sheets(&self, key: &PreviewKey) {
        let folder = self.folder(key);
        match tokio::fs::remove_dir_all(&folder).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!(folder = %folder.display(), "seek previews can't be removed: {err}"),
        }
        // The fingerprint's folder, and its first byte's, once nothing else
        // is in them (chapter pictures, later, are kept beside).
        if let Some(parent) = folder.parent() {
            let _ = tokio::fs::remove_dir(parent).await;
            if let Some(grand) = parent.parent() {
                let _ = tokio::fs::remove_dir(grand).await;
            }
        }
    }

    /// Queues every location with previews to make, and tidies.
    async fn every_location(&self) -> Result<(), PreviewsError> {
        if let Some(version) = self.version()
            && let Some(jobs) = self.jobs.get()
        {
            let locations = self.locations_to_preview(version).await?;
            // Make them now ends with the backlog, or once an hour has made
            // none and nothing is being made: what's left is files skipped
            // every pass (offline, timing out), which wait for quiet hours.
            // Time while anything plays doesn't count, whenever in the hour
            // it played: the backlog waits then.
            let made = self.sets_made.load(Ordering::Relaxed);
            let now = self.context.now_ms();
            let held = jobs.held_for_playback_until();
            let stalled = {
                let mut last = self.last_look.lock().unwrap_or_else(PoisonError::into_inner);
                match *last {
                    Some((before, since)) if self.asked_now() && before == made => {
                        made_none_for_an_hour(since, held, now) && self.making().is_empty()
                    }
                    _ => {
                        *last = self.asked_now().then_some((made, now));
                        false
                    }
                }
            };
            if (locations.is_empty() || stalled) && self.now.swap(false, Ordering::Relaxed) {
                jobs.set_soon(PREVIEWS, false).await.map_err(db_error)?;
            }
            self.find_storages().await;
            self.queue_locations(jobs, &locations).await.map_err(db_error)?;
        }
        match self.tidy().await {
            Ok(0) => {}
            Ok(gone) => tracing::info!(sets = gone, "seek previews no file has any more were removed"),
            Err(err) => tracing::warn!("seek previews no file has any more can't be removed: {err}"),
        }
        Ok(())
    }

    /// Makes a location's backlog, in the order (scanning.md#the-order),
    /// from where it stopped, or one file. Stopped, where to go on from:
    /// past the last file it finished.
    async fn make(&self, job: &JobCx, subject: Subject) -> Result<(PreviewsRun, Option<RankCursor>), PreviewsError> {
        let transcoder = self.transcoders.current().ok_or(PreviewsError::NoTranscoder)?;
        let version = transcoder.trickplay_version();
        if version == 0 {
            return Err(PreviewsError::NoTrickplay);
        }
        let mut run = PreviewsRun::default();
        let mut trouble = 0;
        match subject {
            Subject::Every => {}
            Subject::File { file, .. } => {
                if let Some(found) = self.catalog.file_to_preview(file, version).await? {
                    // Try again's: its failure's row says what came of it.
                    if self.catalog.preview_retrying(&found.key()).await? {
                        job.tried_again();
                    }
                    self.one(job, &transcoder, &found, version, true, &mut run, &mut trouble).await?;
                }
            }
            Subject::Location(location) => {
                let filter = RankFilter::Previews { version };
                let mut after = job.checkpoint.as_deref().and_then(RankCursor::from_checkpoint);
                // Something still to do ranks before where it stopped (begun,
                // put in My List or added since, or passed over then): from
                // the top again, where what's done is left out.
                if let Some(cursor) = &after {
                    let first = self.catalog.files_by_rank(location, filter, None, 1).await?;
                    if first.first().is_some_and(|f| f.cursor < *cursor) {
                        after = None;
                    }
                }
                loop {
                    let files = self.catalog.files_by_rank(location, filter, after.as_ref(), PAGE).await?;
                    if files.is_empty() {
                        break;
                    }
                    for ranked in files {
                        if job.should_stop() || self.out_of_hours() {
                            if !job.should_stop() {
                                job.stopped_for(StopWhy::QuietHours);
                            }
                            run.stopped = true;
                            return Ok((run, after));
                        }
                        // Read again: its library's switch may have gone
                        // off since the page was read.
                        if let Some(file) = self.catalog.file_to_preview(ranked.file, version).await? {
                            self.one(job, &transcoder, &file, version, false, &mut run, &mut trouble).await?;
                            // Stopped part way, it's made again.
                            if run.stopped {
                                return Ok((run, after));
                            }
                        }
                        after = Some(ranked.cursor);
                    }
                }
            }
        }
        Ok((run, None))
    }

    /// Quiet hours ended, and the backlog wasn't asked for now: a backlog's
    /// job stops at its next file, and waits for them again.
    fn out_of_hours(&self) -> bool {
        let Some(jobs) = self.jobs.get() else { return false };
        let (_, quiet) = jobs.gates();
        !quiet && !self.asked_now()
    }

    /// Makes one file's previews, and keeps them, or why they can't be.
    #[allow(clippy::too_many_arguments)]
    async fn one(
        &self,
        job: &JobCx,
        transcoder: &Transcoder,
        file: &ToPreview,
        version: u32,
        opened: bool,
        run: &mut PreviewsRun,
        trouble: &mut u32,
    ) -> Result<(), PreviewsError> {
        let Some(input) = self.input(file).await else {
            run.skipped += 1;
            job.skipped(1);
            return Ok(());
        };
        // Another job is making the set its fingerprint shares.
        let key = file.key();
        if !self.keys.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone()) {
            run.skipped += 1;
            job.skipped(1);
            run.busy = true;
            return Ok(());
        }
        let since = self.context.now_ms();
        self.making
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(file.id, Making { file: file.id, opened, since, progress: None });
        let outcome = self.made_or_not(job, transcoder, file, &input, version).await;
        self.making.lock().unwrap_or_else(PoisonError::into_inner).remove(&file.id);
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).remove(&key);
        match outcome {
            Ok(Outcome::Made) => {
                *trouble = 0;
                run.made += 1;
                job.item_done(file.id);
            }
            Ok(Outcome::Failed(why)) => {
                *trouble = 0;
                run.failed += 1;
                job.item_failed(file.id, why.code());
            }
            Ok(Outcome::Skipped) => {
                *trouble = 0;
                run.skipped += 1;
                job.skipped(1);
            }
            Ok(Outcome::Stopped) => run.stopped = true,
            Err(err) => {
                // The transcoder in trouble (it went, it's busy): the file
                // waits, and a few in a row end the pass.
                run.skipped += 1;
                job.skipped(1);
                *trouble += 1;
                tracing::warn!(file = %file.id, "seek previews can't be made now: {err}");
                if *trouble >= TROUBLE_IN_A_ROW || self.transcoders.current().is_none() {
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    async fn made_or_not(
        &self,
        job: &JobCx,
        transcoder: &Transcoder,
        file: &ToPreview,
        input: &str,
        version: u32,
    ) -> Result<Outcome, PreviewsError> {
        // Stopped, the request is dropped, which ends the transcoder's run:
        // the slot is free for what stopped it, and the set is made again
        // from its start next time.
        let making = transcoder.trickplay(input, WIDTH);
        tokio::pin!(making);
        // Every few looks at whether to stop, a look at how far it's got.
        let mut looks = 0_u32;
        let answer = loop {
            tokio::select! {
                answer = &mut making => break answer,
                () = tokio::time::sleep(STOP_LOOK) => {
                    if job.should_stop() {
                        return Ok(Outcome::Stopped);
                    }
                    if !opened_now(job) && self.out_of_hours() {
                        job.stopped_for(StopWhy::QuietHours);
                        return Ok(Outcome::Stopped);
                    }
                    looks += 1;
                    if looks.is_multiple_of(PROGRESS_LOOKS) {
                        self.look_how_far(transcoder, file.id, input).await;
                    }
                }
            }
        };
        let key = file.key();
        let info = match answer {
            Ok(info) => info,
            // FFmpeg couldn't read it: damaged. Trying again finds the
            // same, until it changes or an administrator asks.
            Err(TranscoderError::Refused { status: 500, code, message }) if code == "ffmpeg_failed" => {
                return self.failed(file, version, PreviewFailure::Unreadable, &message).await;
            }
            // It won't: no video, no length.
            Err(TranscoderError::Refused { status: 400, code, message }) if code == "bad_request" => {
                return self.failed(file, version, PreviewFailure::Refused, &message).await;
            }
            Err(err @ TranscoderError::Unreadable(_)) => {
                return self.failed(file, version, PreviewFailure::AnswerUnreadable, &err.to_string()).await;
            }
            // Gone since the scan, a share asleep, a run that timed out or
            // failed for the transcoder's own reasons: tried next pass.
            Err(TranscoderError::Refused { status: 404 | 500 | 504, code, message }) => {
                tracing::info!(file = %file.id, path = %file.path, "seek previews can't be made now: {code}: {message}");
                return Ok(Outcome::Skipped);
            }
            Err(err) => return Err(err.into()),
        };
        let room = u64::from(info.sheets) * u64::from(info.columns) * u64::from(info.rows);
        if info.columns == 0
            || info.rows == 0
            || info.sheets == 0
            || info.sheets > SHEETS_AT_MOST
            || info.count == 0
            || (u64::from(info.count) > room && !info.cut_short)
            || info.interval_ms <= 0
            || info.width == 0
            || info.height == 0
        {
            let said = format!(
                "the transcoder made {} thumbnails of {}×{} every {} ms on {} sheets of {}×{}",
                info.count, info.width, info.height, info.interval_ms, info.sheets, info.columns, info.rows
            );
            return self.failed(file, version, PreviewFailure::AnswerUnreadable, &said).await;
        }
        let bytes = match self.keep(transcoder, &key, &info).await {
            Ok(bytes) => bytes,
            Err(PreviewsError::Transcoder(TranscoderError::Refused { status: 404, .. })) => {
                // Its sheets went before they were fetched (another server's
                // fetch, or the transcoder's tidying): made again next pass.
                return Ok(Outcome::Skipped);
            }
            Err(err) => return Err(err),
        };
        let made = PreviewsMade {
            version: info.version.max(version),
            width: i64::from(info.width),
            height: i64::from(info.height),
            interval_ms: info.interval_ms,
            columns: i64::from(info.columns),
            rows: i64::from(info.rows),
            count: i64::from(info.count),
            sheets: i64::from(info.sheets),
            bytes,
        };
        let files = self.catalog.previews_made(&key, &made).await?;
        self.sets_made.fetch_add(1, Ordering::Relaxed);
        tracing::info!(file = %file.id, sheets = info.sheets, cut_short = info.cut_short, bytes, "seek previews were made");
        let _ = self.made.send(files);
        Ok(Outcome::Made)
    }

    /// Asks the transcoder how far `file`'s set has got, and keeps it: what
    /// it said last stays if it doesn't answer in time.
    async fn look_how_far(&self, transcoder: &Transcoder, file: Uuid, input: &str) {
        let asked = tokio::time::timeout(STOP_LOOK, transcoder.trickplay_progress(input)).await;
        let Ok(Ok(Some(progress))) = asked else { return };
        let percent = percent(progress);
        if let Some(making) = self.making.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&file) {
            // A set the GPU failed starts again in software: so does its figure.
            making.progress = Some(percent);
        }
    }

    /// Fetches a set's sheets into its folder, in place of what was there:
    /// the bytes written.
    async fn keep(
        &self,
        transcoder: &Transcoder,
        key: &PreviewKey,
        info: &TrickplayInfo,
    ) -> Result<i64, PreviewsError> {
        let folder = self.folder(key);
        let part = folder.with_extension("part");
        let _ = tokio::fs::remove_dir_all(&part).await;
        tokio::fs::create_dir_all(&part).await?;
        let mut bytes: i64 = 0;
        for n in 0..info.sheets {
            let sheet = match transcoder.trickplay_sheet(&info.id, n).await {
                Ok(sheet) => sheet,
                Err(err) => {
                    let _ = tokio::fs::remove_dir_all(&part).await;
                    return Err(err.into());
                }
            };
            if let Err(err) = tokio::fs::write(part.join(format!("{n}.jpg")), &sheet).await {
                let _ = tokio::fs::remove_dir_all(&part).await;
                return Err(err.into());
            }
            // Measured as written, never estimated.
            bytes = bytes.saturating_add(i64::try_from(sheet.len()).unwrap_or(i64::MAX));
        }
        match tokio::fs::remove_dir_all(&folder).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                let _ = tokio::fs::remove_dir_all(&part).await;
                return Err(err.into());
            }
        }
        if let Err(err) = tokio::fs::rename(&part, &folder).await {
            let _ = tokio::fs::remove_dir_all(&part).await;
            return Err(err.into());
        }
        Ok(bytes)
    }

    async fn failed(
        &self,
        file: &ToPreview,
        version: u32,
        why: PreviewFailure,
        said: &str,
    ) -> Result<Outcome, PreviewsError> {
        tracing::warn!(file = %file.id, path = %file.path, code = why.code(), "seek previews can't be made: {said}");
        self.catalog.previews_failed(&file.key(), file.id, version, why, said).await?;
        // An older transcoder's set, if there was one, goes with it.
        self.remove_sheets(&file.key()).await;
        Ok(Outcome::Failed(why))
    }

    /// Where the transcoder reads a file: its path on disk. The transcoder
    /// makes previews only from files it can open, so a file it reads
    /// through an address (a `.strm` copy, a source server's) gets none yet.
    async fn input(&self, file: &ToPreview) -> Option<String> {
        match crate::transcoder::locate(&self.connections, file.connection, &file.root, &file.path).await {
            Ok(Locator::Path(path)) => path.into_os_string().into_string().ok(),
            Ok(_) | Err(Unlocated::Closed | Unlocated::Unusable) => None,
            Err(Unlocated::Source(SourceError::NotFound | SourceError::Offline(_))) => None,
            Err(Unlocated::Source(err)) => {
                tracing::warn!(file = %file.id, "a file can't be located for the transcoder: {err}");
                None
            }
        }
    }

    /// The server's quiet hours as set: `None` while they're learned.
    pub async fn quiet_hours(&self) -> Result<Option<(u8, u8)>, DbError> {
        let row = sqlx::query!("SELECT from_hour, to_hour FROM quiet_hours WHERE id = 1")
            .fetch_optional(self.db.read())
            .await?;
        Ok(row.and_then(|r| match (r.from_hour, r.to_hour) {
            (Some(from), Some(to)) => Some((u8::try_from(from).ok()?, u8::try_from(to).ok()?)),
            _ => None,
        }))
    }

    /// Sets the server's quiet hours, from and to (`to` not included, on
    /// the server's clock), or learns them from when things play (`None`).
    pub async fn set_quiet_hours(&self, hours: Option<(u8, u8)>) -> Result<(), DbError> {
        let (from, to) = match hours {
            Some((from, to)) => (Some(i64::from(from % 24)), Some(i64::from(to % 24))),
            None => (None, None),
        };
        let mut tx = self.db.write().await?;
        sqlx::query!("UPDATE quiet_hours SET from_hour = ?1, to_hour = ?2 WHERE id = 1", from, to)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Quiet hours learned from when things play: the four in a row in
    /// which the fewest plays started over the last 30 days, on the
    /// server's clock; 2:00 to 6:00 AM until anything has played.
    pub async fn learned_quiet_hours(&self, now_ms: i64, zone: &context::Zone) -> Result<(u8, u8), DbError> {
        let since = now_ms.saturating_sub(context::ms(LEARNED_OVER));
        let started = sqlx::query_scalar!("SELECT started FROM history WHERE started >= ?1", since)
            .fetch_all(self.db.read())
            .await?;
        let mut plays = [0u64; 24];
        for at in started {
            if let Some(hour) = hour_at(at, zone) {
                plays[usize::from(hour)] += 1;
            }
        }
        Ok(quietest(&plays))
    }

    /// Whether `now_ms` is in quiet hours, and the hours: the
    /// administrator's, or learned.
    pub async fn in_quiet_hours(&self, now_ms: i64, zone: &context::Zone) -> Result<(bool, (u8, u8)), DbError> {
        let hours = match self.quiet_hours().await? {
            Some(hours) => hours,
            None => self.learned_quiet_hours(now_ms, zone).await?,
        };
        let hour = hour_at(now_ms, zone).unwrap_or(0);
        Ok((within(hour, hours), hours))
    }

    /// Tells the queue whether it's quiet hours now: before it first runs,
    /// so what's queued doesn't start in the day.
    pub async fn tell_quiet_hours(&self, jobs: &Jobs, context: &context::Context) {
        let now = context.now_ms();
        match self.in_quiet_hours(now, &context.zone()).await {
            Ok((quiet, _)) => jobs.quiet_hours(quiet),
            Err(err) => tracing::warn!("quiet hours can't be read: {err}"),
        }
    }

    /// Sizes the queue's transcoder slots for previews to what the running
    /// transcoder makes at once (at most [`TRANSCODER_SLOTS`]), as it
    /// comes and goes, until the transcoder's watch ends.
    pub async fn follow_transcoders(self: Arc<Self>, jobs: Jobs) {
        let mut changes = self.transcoders.changes();
        loop {
            let runs = changes.borrow_and_update().as_ref().map_or(1, Transcoder::trickplay_runs);
            jobs.set_capacity(TRANSCODER_SLOT, runs.clamp(1, TRANSCODER_SLOTS));
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// Tells the queue whether it's quiet hours, every minute, until
    /// `stopping`.
    pub async fn follow_quiet_hours(
        self: Arc<Self>,
        jobs: Jobs,
        context: context::Context,
        mut stopping: tokio::sync::watch::Receiver<bool>,
    ) {
        loop {
            self.tell_quiet_hours(&jobs, &context).await;
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(60)) => {}
                _ = stopping.wait_for(|&stop| stop) => return,
            }
        }
    }
}

/// How far back plays are counted to learn quiet hours.
const LEARNED_OVER: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Quiet hours learned are this many in a row.
const LEARNED_HOURS: u8 = 4;
/// Where learned hours start when nothing has played: 2:00 AM.
const LEARNED_DEFAULT_FROM: u8 = 2;

/// The hour of the day at `ms` on `zone`'s clock.
pub fn hour_at(ms: i64, zone: &context::Zone) -> Option<u8> {
    let at = jiff::Timestamp::from_millisecond(ms).ok()?;
    u8::try_from(at.to_zoned_datetime(zone.tz().clone()).hour()).ok()
}

/// The next time after `now` it's `hour` o'clock on `zone`'s clock.
pub fn next_hour(now: i64, hour: u8, zone: &context::Zone) -> i64 {
    let today = zone.date_at(now);
    let minutes = u32::from(hour % 24) * 60;
    match zone.at(today, minutes) {
        at if at > now => at,
        at => today.tomorrow().map_or(at + 24 * 3_600_000, |day| zone.at(day, minutes)),
    }
}

/// Whether `hour` is from `from` until `to` (not included), across
/// midnight if `to` comes first.
pub fn within(hour: u8, (from, to): (u8, u8)) -> bool {
    if from == to {
        return false;
    }
    if from < to { hour >= from && hour < to } else { hour >= from || hour < to }
}

/// The [`LEARNED_HOURS`] hours in a row with the fewest plays, nearest to
/// 2:00 AM among equals: from and to.
pub fn quietest(plays: &[u64; 24]) -> (u8, u8) {
    let mut best = (u64::MAX, u8::MAX, LEARNED_DEFAULT_FROM);
    for from in 0..24u8 {
        let sum: u64 = (0..LEARNED_HOURS).map(|i| plays[usize::from((from + i) % 24)]).sum();
        // Hours from 2:00 AM, going round: 2 is nearest, 1 the furthest.
        let distance = (from + 24 - LEARNED_DEFAULT_FROM) % 24;
        if (sum, distance) < (best.0, best.1) {
            best = (sum, distance, from);
        }
    }
    (best.2, (best.2 + LEARNED_HOURS) % 24)
}

/// Whether Make them now has made nothing for an hour it could have:
/// since the look at `since` that last saw a set made, and since playback
/// last held it (`held`, [`Jobs::held_for_playback_until`]), at `now`. The
/// hourly looks are an hour apart as queued, give or take the queue's turn:
/// a minute's grace.
fn made_none_for_an_hour(since: i64, held: i64, now: i64) -> bool {
    let hour = context::ms(PREVIEWS_EVERY) - 60_000;
    now.saturating_sub(since.max(held)) >= hour
}

/// How far the transcoder has read, 0 to 1, in whole percent, at most 99:
/// read to its end, its last sheet is still being written and the set
/// fetched and kept. It's done when it leaves what's being made.
fn percent(progress: f64) -> u8 {
    let progress = if progress.is_nan() { 0.0 } else { progress.clamp(0.0, 1.0) };
    (progress * 100.0).floor().min(99.0) as u8
}

/// A job making the file of a title someone opened, which goes on
/// whatever the hour.
fn opened_now(job: &JobCx) -> bool {
    matches!(Subject::parse(&job.subject), Some(Subject::File { .. }))
}

/// The queue's resource for storage `disk`: as many units as files it
/// gives at once, one where it's read alone.
fn storage_resource(disk: &Disk) -> String {
    format!("disk.{}", disk.key)
}

/// What a job making `location`'s previews holds: each storage its folder
/// is on, where they're known (`disk.{key}`, of the width each takes), else
/// the location's own (`disk.{location}`), and a transcoder slot. A
/// `backlog` holds one of [`READ_ALONE`] too, and all of them where its
/// storage can't be told, so that no other backlog is read beside it; a
/// title someone opened holds none, and goes beside it.
fn storage_claims(location: Uuid, storage: Option<&[Disk]>, backlog: bool) -> Vec<Claim> {
    let mut claims: Vec<Claim> = match storage {
        Some(disks) if !disks.is_empty() => disks.iter().map(|d| Claim::new(storage_resource(d), 1)).collect(),
        _ => vec![Claim::new(format!("disk.{location}"), 1)],
    };
    claims.push(Claim::new(TRANSCODER_SLOT, 1));
    if backlog {
        let alone = storage.is_some_and(|disks| disks.iter().any(|d| d.width == 0));
        claims.push(Claim::new(READ_ALONE, if alone { TRANSCODER_SLOTS } else { 1 }));
    }
    claims
}

fn db_error(err: DbError) -> PreviewsError {
    PreviewsError::Catalog(CatalogError::Write(err))
}

impl Handler for Previews {
    fn kind(&self) -> &'static str {
        PREVIEWS
    }

    /// A location's backlog and a file's hold the location's storage, so a
    /// hard disk is read for one set at once, and one of the transcoder's
    /// slots; looking through every location holds only itself.
    fn claims(&self, subject: &str) -> Vec<Claim> {
        match Subject::parse(subject) {
            Some(Subject::Location(location)) => storage_claims(location, self.storage(location).as_deref(), true),
            Some(Subject::File { location, .. }) => storage_claims(location, self.storage(location).as_deref(), false),
            Some(Subject::Every) | None => vec![Claim::new(PREVIEWS, 1)],
        }
    }

    /// The backlog waits for quiet hours: their next start, or now while
    /// they last (or it was asked for now), which the queue says as the
    /// hourly look's time. None with no backlog, or no transcoder making
    /// previews.
    fn next_time<'a>(&'a self, now: i64) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move {
            let version = self.version()?;
            let zone = self.context.zone();
            let (quiet, (from, to)) = self.in_quiet_hours(now, &zone).await.ok()?;
            if self.locations_to_preview(version).await.ok()?.is_empty() {
                return None;
            }
            if quiet || self.asked_now() {
                return Some(now);
            }
            (from != to).then(|| next_hour(now, from, &zone))
        })
    }

    /// A location's is; a title opened, or tried again, has a job of its
    /// own.
    fn is_backlog(&self, subject: &str) -> bool {
        matches!(Subject::parse(subject), Some(Subject::Location(_)))
    }

    fn retries_items(&self) -> bool {
        true
    }

    /// A file whose set couldn't be made is made again at once, as
    /// Settings' Try again does.
    fn retry_item<'a>(&'a self, jobs: &'a Jobs, item: Uuid) -> BoxFuture<'a, Result<Retried, String>> {
        Box::pin(async move { self.try_again(jobs, item).await.map_err(|err| err.to_string()) })
    }

    fn still_failed<'a>(&'a self, items: &'a [Uuid]) -> BoxFuture<'a, Result<HashSet<Uuid>, String>> {
        Box::pin(async move { self.catalog.still_without_previews(items).await.map_err(|err| err.to_string()) })
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Some(subject) = Subject::parse(&job.subject) else {
                return Err(JobError::give_up("the subject isn't a location's or a file's"));
            };
            if subject == Subject::Every {
                return match self.every_location().await {
                    Ok(()) => Ok(Done::Finished),
                    Err(err) => Err(JobError::retry(err.to_string())),
                };
            }
            let started = self.context.now_ms();
            let (run, from) = match self.make(&job, subject).await {
                Ok(done) => done,
                // The schedule looks again when one is up: no failure.
                Err(err @ (PreviewsError::NoTranscoder | PreviewsError::NoTrickplay)) => {
                    tracing::debug!("no seek previews are made: {err}");
                    self.tried_for_nothing(subject, started).await;
                    return Ok(Done::Finished);
                }
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            // Each file was counted as it was done, so a run that ends in
            // an error keeps what it did.
            if run.made + run.failed + run.skipped == 0 && !run.stopped {
                job.nothing_to_do();
            }
            if run.made + run.failed > 0 {
                tracing::info!(
                    subject = %job.subject,
                    made = run.made,
                    failed = run.failed,
                    skipped = run.skipped,
                    "seek previews were made"
                );
            }
            if run.busy && opened_now(&job) && !run.stopped {
                return Ok(Done::After(BUSY_LOOK));
            }
            if run.stopped {
                // Goes on past the last file it finished: the one it
                // stopped at is made again.
                job.checkpoint(&from.map(|c| c.to_checkpoint()).unwrap_or_default()).await?;
                return Ok(Done::Stopped);
            }
            self.tried_for_nothing(subject, started).await;
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_are_read() {
        let (location, file) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(Subject::parse("all"), Some(Subject::Every));
        assert_eq!(Subject::parse(&location.to_string()), Some(Subject::Location(location)));
        assert_eq!(Subject::parse(&file_subject(location, file)), Some(Subject::File { location, file }));
        assert_eq!(Subject::parse("nonsense"), None);
        assert_eq!(Subject::parse("a/b"), None);
    }

    #[test]
    fn jobs_hold_their_storage_and_a_backlog_read_alone_keeps_others_off() {
        let location = Uuid::from_u128(1);
        let slot = Claim::new(TRANSCODER_SLOT, 1);
        let backlog = |units| Claim::new(READ_ALONE, units);
        let own = Claim::new(format!("disk.{location}"), 1);
        assert_eq!(storage_claims(location, None, true), [own.clone(), slot.clone(), backlog(1)], "unknown");
        assert_eq!(storage_claims(location, Some(&[]), false), [own, slot.clone()]);
        let array = Disk { key: "disk:md2".into(), width: 1 };
        let array_claim = Claim::new("disk.disk:md2", 1);
        assert_eq!(
            storage_claims(location, Some(std::slice::from_ref(&array)), true),
            [array_claim.clone(), slot.clone(), backlog(1)]
        );
        // A title someone opened holds no backlog's turn.
        assert_eq!(
            storage_claims(location, Some(std::slice::from_ref(&array)), false),
            [array_claim.clone(), slot.clone()]
        );
        // A folder over an SSD with a hard disk mounted below holds both.
        let solid = Disk { key: "disk:nvme0n1".into(), width: 4 };
        assert_eq!(
            storage_claims(location, Some(&[solid, array]), false),
            [Claim::new("disk.disk:nvme0n1", 1), array_claim, slot.clone()]
        );
        // A union's folder: no other backlog beside it, an opened title still.
        let union = [Disk { key: "shfs:/mnt/user".into(), width: 0 }];
        let union_claim = Claim::new("disk.shfs:/mnt/user", 1);
        assert_eq!(
            storage_claims(location, Some(&union), true),
            [union_claim.clone(), slot.clone(), backlog(TRANSCODER_SLOTS)]
        );
        assert_eq!(storage_claims(location, Some(&union), false), [union_claim, slot]);
    }

    /// Make them now ends after an hour that made nothing, but an hour
    /// spent mostly watching, idle only at the look, doesn't count.
    #[test]
    fn an_hour_made_nothing_only_counting_time_nothing_played() {
        let minute = 60_000;
        let since = 1_000 * 60 * minute;
        let now = since + 60 * minute;
        assert!(made_none_for_an_hour(since, 0, now), "nothing played");
        assert!(made_none_for_an_hour(since, since - 5 * minute, now), "played before the hour");
        // Played until 10 minutes before the look: not an hour yet.
        assert!(!made_none_for_an_hour(since, now - 10 * minute, now));
        // An hour after that, with nothing made, it is.
        assert!(made_none_for_an_hour(since, now - 10 * minute, now + 60 * minute));
        // Playing at the look.
        assert!(!made_none_for_an_hour(since, now, now));
        // The looks a minute early, as the queue's turn may make them.
        assert!(made_none_for_an_hour(since, 0, now - minute));
        assert!(!made_none_for_an_hour(since, 0, now - 2 * minute));
    }

    #[test]
    fn a_figure_never_says_done_before_the_set_is_kept() {
        assert_eq!(percent(0.384), 38);
        assert_eq!(percent(0.999), 99);
        assert_eq!(percent(1.0), 99);
        assert_eq!(percent(-1.0), 0);
        assert_eq!(percent(f64::NAN), 0);
    }

    #[test]
    fn the_next_start_of_an_hour_is_today_or_tomorrow() {
        let utc = context::Zone::utc();
        let midnight = 20_000 * 24 * 3_600_000;
        assert_eq!(next_hour(midnight + 3_600_000, 2, &utc), midnight + 2 * 3_600_000);
        assert_eq!(next_hour(midnight + 2 * 3_600_000, 2, &utc), midnight + 26 * 3_600_000, "on the hour: the next");
        assert_eq!(next_hour(midnight + 5 * 3_600_000, 2, &utc), midnight + 26 * 3_600_000);
    }

    #[test]
    fn hours_go_round_midnight() {
        assert!(within(2, (2, 6)));
        assert!(!within(6, (2, 6)));
        assert!(within(23, (22, 3)));
        assert!(within(1, (22, 3)));
        assert!(!within(12, (22, 3)));
        assert!(!within(4, (4, 4)), "no hours");
    }

    #[test]
    fn the_quietest_hours_are_learned_and_2_am_wins_ties() {
        assert_eq!(quietest(&[0; 24]), (2, 6), "nothing played");
        let mut plays = [5u64; 24];
        for hour in [9, 10, 11, 12] {
            plays[hour] = 0;
        }
        assert_eq!(quietest(&plays), (9, 13));
        let mut plays = [5u64; 24];
        for hour in [22, 23, 0, 1] {
            plays[hour] = 1;
        }
        assert_eq!(quietest(&plays), (22, 2), "across midnight");
    }

    #[test]
    fn the_hour_is_on_the_servers_clock() {
        let zone = context::Zone::named("America/New_York").unwrap();
        // 2026-11-28 07:30 UTC is 2:30 AM in New York.
        assert_eq!(hour_at(1_795_851_000_000, &zone), Some(2));
    }
}
