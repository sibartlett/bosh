//! The durable job queue and its scheduler
//! ([overview.md](../../../specs/overview.md#work-and-the-scheduler)), and
//! the bounded pool for processor-heavy work.
//!
//! Everything the server does when no one is waiting on a request is a job:
//! one small step for one subject, of a kind a part registers a [`Handler`]
//! for. Jobs are kept in the database, so a restart loses none; picked by
//! class (Waiting, Live, New, Upkeep, Idle), then what's likely to be
//! watched soon, then the oldest; started only when the resources they hold
//! are free; retried with growing delays when they fail; and queued at
//! their times by the [`Schedule`]s.

pub mod cpu;
mod pick;
pub mod schedule;
mod store;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use context::Context;
use db::{Db, DbError};
use futures_util::FutureExt;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use tracing::Instrument;
use uuid::Uuid;

pub use cpu::{CpuError, CpuPool};
use pick::{Candidate, Gates, pick};
pub use schedule::{MISSED_RUN_DELAY, Schedule};
use schedule::{Plan, ms};
pub use store::{JobInfo, Paused};

/// A New job waiting longer than this moves up to Live.
pub const NEW_WAITS_AT_MOST: Duration = Duration::from_secs(60 * 60);
/// An Upkeep job waiting longer than this moves up to New.
pub const UPKEEP_WAITS_AT_MOST: Duration = Duration::from_secs(24 * 60 * 60);
/// The first retry's delay; each after doubles it, up to [`RETRY_AT_MOST`].
pub const RETRY_FIRST: Duration = Duration::from_secs(60);
pub const RETRY_AT_MOST: Duration = Duration::from_secs(24 * 60 * 60);
/// Tries before a job is given up on and recorded on its subject: the
/// delays between them double from a minute to a day, the last, so about
/// two and a half days in all.
pub const ATTEMPTS: u32 = 13;
/// Idle work waits this long after playback stops.
pub const AFTER_PLAYING: Duration = Duration::from_secs(60);
/// How long running jobs get to reach a checkpoint at a stop.
pub const STOP_WAIT: Duration = Duration::from_secs(10);
/// Jobs running at once, whatever their resources.
const MOST_RUNNING: usize = 32;
/// Waiting jobs read at a time when the queue picks.
const PICK_PAGE: i64 = 512;
/// The most waiting jobs looked at each time the queue picks.
const PICK_SCAN_MOST: usize = 8192;
/// How often the queue looks again when nothing tells it to: ageing, and a
/// safety net.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// A job's class: what it's for, which decides what goes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    /// Someone is waiting on it.
    Waiting = 1,
    /// It has a deadline.
    Live = 2,
    /// Files that just arrived.
    New = 3,
    /// Work that keeps things right.
    Upkeep = 4,
    /// Work that can wait for quiet.
    Idle = 5,
}

impl Class {
    pub fn number(self) -> i64 {
        self as i64
    }

    pub fn from_number(n: i64) -> Option<Self> {
        Some(match n {
            1 => Self::Waiting,
            2 => Self::Live,
            3 => Self::New,
            4 => Self::Upkeep,
            5 => Self::Idle,
            _ => return None,
        })
    }
}

/// Something a job holds while it runs: a disk's slot, a transcoder slot,
/// a connection's budget, a share of the processor pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub resource: String,
    pub units: u32,
}

impl Claim {
    pub fn new(resource: impl Into<String>, units: u32) -> Self {
        Self { resource: resource.into(), units }
    }

    /// One thread of the processor pool.
    pub fn cpu() -> Self {
        Self::new(CPU, 1)
    }
}

/// The processor pool's resource; its capacity is the pool's threads.
pub const CPU: &str = "cpu";

/// How a job's run ended, when it didn't fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// It did all it had to.
    Finished,
    /// It stopped at a checkpoint (saved with [`JobCx::checkpoint`]), as
    /// asked, to go on later.
    Stopped,
    /// It did what it could for now, and runs again after this long, as
    /// upkeep (no one waits for it now): a scan that found files still
    /// being written.
    After(Duration),
    /// It can't go on for now, as what it needs isn't there (a provider
    /// to ask), and goes on from its checkpoint after this long, as
    /// upkeep: [`Done::After`], keeping the checkpoint.
    Held(Duration),
}

/// A job failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct JobError {
    message: String,
    retry: bool,
}

impl JobError {
    /// A failure worth trying again later (a provider down, a disk away).
    pub fn retry(message: impl Into<String>) -> Self {
        Self { message: message.into(), retry: true }
    }

    /// A failure trying again won't mend (the file isn't media).
    pub fn give_up(message: impl Into<String>) -> Self {
        Self { message: message.into(), retry: false }
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What runs one kind of job. A job may run more than once (after a
/// restart, or when queued again), so running it twice must do no harm.
pub trait Handler: Send + Sync + 'static {
    /// Its kind, unique among handlers: `scan.walk`, `metadata.identify`.
    fn kind(&self) -> &'static str;

    /// What a job for `subject` holds while it runs.
    fn claims(&self, subject: &str) -> Vec<Claim> {
        let _ = subject;
        Vec::new()
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>>;

    /// The job failed for good: record it on its subject (a file with
    /// problems, a connection unhealthy).
    fn gave_up<'a>(&'a self, subject: &'a str, error: &'a str) -> BoxFuture<'a, ()> {
        let _ = (subject, error);
        Box::pin(std::future::ready(()))
    }
}

/// What a running job is given.
pub struct JobCx {
    id: Uuid,
    pub subject: String,
    /// Where it stopped last time, if it did.
    pub checkpoint: Option<Vec<u8>>,
    /// Failures before this run.
    pub attempts: u32,
    stop: Arc<AtomicBool>,
    db: Db,
    cpu: CpuPool,
    context: Context,
    jobs: Jobs,
}

impl JobCx {
    /// Whether the job should stop at its next checkpoint: what it holds is
    /// wanted by a job that goes first, or the server is stopping.
    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Saves where the job has got to, so a stop or a restart goes on from
    /// here.
    pub async fn checkpoint(&self, checkpoint: &[u8]) -> Result<(), JobError> {
        store::save_checkpoint(&self.db, self.id, checkpoint)
            .await
            .map_err(|err| JobError::retry(format!("can't save the checkpoint: {err}")))
    }

    pub fn cpu(&self) -> &CpuPool {
        &self.cpu
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    /// Queues a job of `kind` for `subject`, as [`Jobs::queue`] does: work
    /// this one leaves to another kind (a scan's files to probe).
    pub async fn queue(&self, kind: &str, subject: &str, class: Class) -> Result<(), DbError> {
        self.jobs.queue(kind, subject, class, class == Class::Waiting).await
    }
}

/// Sets up the queue: its handlers, resources and schedules.
pub struct Builder {
    context: Context,
    db: Db,
    handlers: HashMap<&'static str, Arc<dyn Handler>>,
    capacities: HashMap<String, u32>,
    schedules: Vec<Schedule>,
    cpu: Option<CpuPool>,
}

impl Builder {
    pub fn handler(mut self, handler: Arc<dyn Handler>) -> Self {
        self.handlers.insert(handler.kind(), handler);
        self
    }

    /// How many units of `resource` jobs may hold at once (1 when not set):
    /// four for a solid-state disk, the transcoder's slots.
    pub fn capacity(mut self, resource: impl Into<String>, units: u32) -> Self {
        self.capacities.insert(resource.into(), units);
        self
    }

    pub fn schedule(mut self, schedule: Schedule) -> Self {
        self.schedules.push(schedule);
        self
    }

    /// The processor pool (by default, one thread per processor).
    pub fn cpu(mut self, cpu: CpuPool) -> Self {
        self.cpu = Some(cpu);
        self
    }

    pub fn build(mut self) -> Jobs {
        let cpu = self.cpu.unwrap_or_else(CpuPool::for_this_computer);
        let threads = u32::try_from(cpu.threads()).unwrap_or(u32::MAX);
        self.capacities.entry(CPU.to_owned()).or_insert(threads);
        let kinds =
            serde_json::to_string(&self.handlers.keys().collect::<Vec<_>>()).unwrap_or_else(|_| "[]".to_owned());
        Jobs {
            inner: Arc::new(Inner {
                context: self.context,
                db: self.db,
                cpu,
                handlers: self.handlers,
                kinds,
                capacities: std::sync::RwLock::new(self.capacities),
                schedules: self.schedules,
                wake: Notify::new(),
                stopping: watch::Sender::new(false),
                state: Mutex::new(State::default()),
            }),
        }
    }
}

/// The queue. Cheap to clone.
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    db: Db,
    cpu: CpuPool,
    handlers: HashMap<&'static str, Arc<dyn Handler>>,
    /// The handlers' kinds as a JSON array, for the queue's query: jobs of
    /// other kinds wait, out of the way.
    kinds: String,
    /// Resources' units; set as the queue's built, and changed by
    /// [`Jobs::set_capacity`].
    capacities: std::sync::RwLock<HashMap<String, u32>>,
    schedules: Vec<Schedule>,
    wake: Notify,
    stopping: watch::Sender<bool>,
    state: Mutex<State>,
}

struct State {
    playing: bool,
    /// When Idle work may start again after playback stopped.
    played_until: i64,
    /// Until quiet hours are learned from playback, every hour is quiet.
    quiet: bool,
    running: HashMap<Uuid, Running>,
    cancelled: HashSet<Uuid>,
}

impl Default for State {
    fn default() -> Self {
        Self { playing: false, played_until: 0, quiet: true, running: HashMap::new(), cancelled: HashSet::new() }
    }
}

struct Running {
    kind: String,
    subject: String,
    class: Class,
    claims: Vec<Claim>,
    stop: Arc<AtomicBool>,
}

/// A run's end, as the runner learns it.
struct Ended {
    id: Uuid,
    kind: String,
    subject: String,
    attempts: u32,
    result: Result<Done, JobError>,
}

impl Jobs {
    pub fn builder(context: Context, db: Db) -> Builder {
        Builder { context, db, handlers: HashMap::new(), capacities: HashMap::new(), schedules: Vec::new(), cpu: None }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        let since = self.inner.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default();
        ms(since)
    }

    /// Queues a job of `kind` for `subject`. One already waiting is raised
    /// to `class` if that's higher, never queued twice, and runs without
    /// its wait (a retry's, [`Done::After`]'s) when it's raised or queued
    /// as `Waiting`, as someone asked; one running runs once more after.
    pub async fn queue(&self, kind: &str, subject: &str, class: Class, soon: bool) -> Result<(), DbError> {
        let id = self.inner.context.new_id();
        store::queue(&self.inner.db, id, kind, subject, class, soon, self.now()).await?;
        for running in self.state().running.values_mut().filter(|r| r.kind == kind && r.subject == subject) {
            running.class = running.class.min(class);
        }
        self.inner.wake.notify_one();
        Ok(())
    }

    /// Makes a job Waiting, to run as soon as it can. Returns whether it
    /// was there.
    pub async fn run_now(&self, id: Uuid) -> Result<bool, DbError> {
        let found = store::run_now(&self.inner.db, id, self.now()).await?;
        if let Some(running) = self.state().running.get_mut(&id) {
            running.class = Class::Waiting;
        }
        self.inner.wake.notify_one();
        Ok(found)
    }

    /// Lets every job of `kind` (for `subject`, if given) waiting out its
    /// [`Done::After`] or [`Done::Held`] run without that wait, as when
    /// what it waited for has come. One waiting out a failure keeps its
    /// wait, and its class stays. One running isn't run again if its run
    /// finishes (queue it for that), but if the run ends waiting, it runs
    /// again at once: it may have looked before what it waits for came.
    /// Returns how many were waiting.
    pub async fn hurry(&self, kind: &str, subject: Option<&str>) -> Result<u64, DbError> {
        let hurried = store::hurry(&self.inner.db, kind, subject).await?;
        self.inner.wake.notify_one();
        Ok(hurried)
    }

    /// Marks every Idle job of `kind` as for what's wanted soon, or not:
    /// soon, they run outside quiet hours, still waiting while anything
    /// plays (an administrator's Make them now, and Back to quiet hours).
    /// Jobs queued later take what they're queued with. Returns how many
    /// changed.
    pub async fn set_soon(&self, kind: &str, soon: bool) -> Result<u64, DbError> {
        let changed = store::set_soon(&self.inner.db, kind, soon).await?;
        self.inner.wake.notify_one();
        Ok(changed)
    }

    /// Whether Idle work may run now: nothing plays (nor stopped within
    /// [`AFTER_PLAYING`]), and, for what isn't wanted soon, it's quiet
    /// hours. The first is `playing`, the second `quiet`.
    pub fn gates(&self) -> (bool, bool) {
        let now = self.now();
        let state = self.state();
        (state.playing || now < state.played_until, state.quiet)
    }

    /// Cancels a job: one waiting goes, one running is asked to stop and
    /// goes when it does. Returns whether it was there.
    pub async fn cancel(&self, id: Uuid) -> Result<bool, DbError> {
        let found = store::remove(&self.inner.db, id).await?;
        let mut state = self.state();
        if let Some(running) = state.running.get(&id) {
            running.stop.store(true, Ordering::Relaxed);
        }
        // Also for one about to start, which then doesn't.
        if found {
            state.cancelled.insert(id);
        }
        Ok(found)
    }

    /// Pauses a kind: its jobs wait (those running finish). The pause is
    /// kept in the database, so it holds across restarts until someone
    /// resumes it; `by` is the profile that paused it, where there's one.
    pub async fn pause(&self, kind: &str, by: Option<Uuid>) -> Result<(), DbError> {
        store::pause(&self.inner.db, kind, self.now(), by).await
    }

    pub async fn resume(&self, kind: &str) -> Result<(), DbError> {
        store::resume(&self.inner.db, kind).await?;
        self.inner.wake.notify_one();
        Ok(())
    }

    pub async fn paused(&self) -> Result<Vec<String>, DbError> {
        store::paused(&self.inner.db).await
    }

    /// Of `subjects`, those with a job of `kind` due to run, or running:
    /// not those waiting for a retry or a later time.
    pub async fn due(&self, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
        store::due(&self.inner.db, kind, subjects, self.now()).await
    }

    /// Of `subjects`, those with a job of `kind` in the queue at all: due,
    /// running, waiting for a later time, or waiting out a failure.
    pub async fn queued(&self, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
        store::queued(&self.inner.db, kind, subjects).await
    }

    /// The jobs, running first, then in the order they'll run.
    pub async fn list(&self, limit: u32) -> Result<Vec<JobInfo>, DbError> {
        store::list(&self.inner.db, i64::from(limit)).await
    }

    /// The kinds paused, with when and by whom.
    pub async fn paused_kinds(&self) -> Result<Vec<Paused>, DbError> {
        store::paused_kinds(&self.inner.db).await
    }

    /// Whether a part of this server runs jobs of `kind`.
    pub fn knows(&self, kind: &str) -> bool {
        self.inner.handlers.contains_key(kind)
    }

    /// One job, if it's there.
    pub async fn job(&self, id: Uuid) -> Result<Option<JobInfo>, DbError> {
        store::one(&self.inner.db, id).await
    }

    /// A kind's jobs waiting, in the order they'll run, at most `limit`, and
    /// how many there are. A paused kind's jobs waiting out a failure are
    /// among them, after those ready (`attempts` and `last_error` say so).
    /// With `class`, only that class's jobs of the kind.
    pub async fn of_kind(&self, kind: &str, class: Option<Class>, limit: u32) -> Result<(Vec<JobInfo>, u64), DbError> {
        store::of_kind(&self.inner.db, kind, class, self.now(), i64::from(limit)).await
    }

    /// The queue as Activity → Tasks shows it (web.md#activity): what runs
    /// and what it holds; what waits, by class and kind, and why; what
    /// waits out a failure (at most `retrying_at_most`); and the
    /// scheduler's next runs.
    pub async fn overview(&self, retrying_at_most: u32) -> Result<Overview, DbError> {
        let now = self.now();
        let db = &self.inner.db;
        let counts = store::waiting_counts(db, now).await?;
        let paused = store::paused_kinds(db).await?;
        let (retrying, retrying_total) = store::retrying(db, i64::from(retrying_at_most)).await?;
        let mut last_runs = HashMap::new();
        for s in &self.inner.schedules {
            if let Some(last) = store::last_run(db, &s.name).await? {
                last_runs.insert(s.name.clone(), last);
            }
        }
        let capacities = self.inner.capacities.read().unwrap_or_else(PoisonError::into_inner).clone();
        let capacity = |resource: &str| capacities.get(resource).copied().unwrap_or(1);
        let state = self.state();
        let mut used: HashMap<String, u32> = HashMap::new();
        for claim in state.running.values().flat_map(|r| &r.claims) {
            let held = used.entry(claim.resource.clone()).or_default();
            *held = held.saturating_add(claim.units);
        }
        let gates = Gates { playing: state.playing || now < state.played_until, quiet: state.quiet };
        let mut running: Vec<RunningJob> = state
            .running
            .iter()
            .map(|(id, r)| RunningJob {
                id: *id,
                kind: r.kind.clone(),
                subject: r.subject.clone(),
                class: r.class,
                holds: r.claims.iter().map(|c| c.resource.clone()).collect(),
            })
            .collect();
        // Oldest first: ids are UUIDv7.
        running.sort_by_key(|r| r.id);
        let full = state.running.len() >= MOST_RUNNING;
        let waiting = counts
            .into_iter()
            .map(|c| {
                let paused = paused.iter().find(|p| p.kind == c.kind).cloned();
                let handler = self.inner.handlers.get(c.kind.as_str());
                let why = if paused.is_some() {
                    Why::Paused
                } else if handler.is_none() {
                    Why::NotRun
                } else if c.later == c.count {
                    Why::Later(c.next.unwrap_or(now))
                } else if c.class == Class::Idle && gates.playing {
                    Why::Playback
                } else if !gates.allow(c.class, c.soon) {
                    Why::Quiet
                } else if full {
                    // No room for another job at all: its turn, with none named.
                    Why::Turn(String::new())
                } else {
                    // By a subject-less claim: a handler whose claims depend
                    // on the subject (a location's disk) is read as its
                    // first job's would be, roughly.
                    let claims = handler.map(|h| h.claims("")).unwrap_or_default();
                    let busy = claims.iter().find(|claim| {
                        // Capped at the resource's capacity, as `pick` takes it.
                        let units = claim.units.min(capacity(&claim.resource));
                        used.get(&claim.resource).copied().unwrap_or(0).saturating_add(units)
                            > capacity(&claim.resource)
                    });
                    match busy {
                        Some(claim) => Why::Turn(claim.resource.clone()),
                        None => Why::Ready,
                    }
                };
                KindWaiting { class: c.class, kind: c.kind, count: c.count, why, paused }
            })
            .collect();
        drop(state);
        let missed = now.saturating_add(ms(MISSED_RUN_DELAY));
        let mut coming: Vec<Coming> = self
            .inner
            .schedules
            .iter()
            .map(|s| {
                let at = last_runs.get(&s.name).map_or(missed, |last| last.saturating_add(ms(s.every)).max(now));
                Coming { name: s.name.clone(), kind: s.kind, subject: s.subject.clone(), at }
            })
            .collect();
        coming.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.name.cmp(&b.name)));
        Ok(Overview { running, waiting, retrying, retrying_total, coming })
    }

    /// Playback says whether anything plays. Idle work stops at its next
    /// checkpoint when something starts, and waits a minute after the last
    /// stream ends.
    pub fn playing(&self, playing: bool) {
        let now = self.now();
        let mut state = self.state();
        if state.playing && !playing {
            state.played_until = now.saturating_add(ms(AFTER_PLAYING));
        }
        state.playing = playing;
        if playing {
            for running in state.running.values().filter(|r| r.class == Class::Idle) {
                running.stop.store(true, Ordering::Relaxed);
            }
        }
        drop(state);
        self.inner.wake.notify_one();
    }

    /// Changes how many units of `resource` jobs may hold at once, as what
    /// it stands for changes (the transcoder's runs, say). Jobs holding
    /// more go on; no more start until they're under it.
    pub fn set_capacity(&self, resource: &str, units: u32) {
        self.inner.capacities.write().unwrap_or_else(PoisonError::into_inner).insert(resource.to_owned(), units.max(1));
        self.inner.wake.notify_one();
    }

    /// Whether it's quiet hours, when Idle work not likely to be watched
    /// soon may run.
    pub fn quiet_hours(&self, quiet: bool) {
        self.state().quiet = quiet;
        self.inner.wake.notify_one();
    }

    pub fn cpu(&self) -> &CpuPool {
        &self.inner.cpu
    }

    /// Asks the queue to look again now, as after the clock was changed
    /// (tests do, with a manual clock).
    pub fn wake(&self) {
        self.inner.wake.notify_one();
    }

    /// Stops the queue: running jobs are asked to stop at their next
    /// checkpoint and get [`STOP_WAIT`]; [`Jobs::run`] then returns.
    pub fn stop(&self) {
        self.inner.stopping.send_replace(true);
    }

    /// Runs the queue and the schedules until [`Jobs::stop`].
    pub async fn run(&self) -> Result<(), DbError> {
        let reset = store::reset_running(&self.inner.db).await?;
        if reset > 0 {
            tracing::info!(jobs = reset, "jobs running at the last stop wait again, to go on from their checkpoints");
        }
        let start = self.now();
        let mut last_runs = HashMap::new();
        for s in &self.inner.schedules {
            if let Some(last) = store::last_run(&self.inner.db, &s.name).await? {
                last_runs.insert(s.name.clone(), last);
            }
        }
        let mut plan = Plan::at_start(&self.inner.schedules, &last_runs, start);
        let mut tasks: JoinSet<Ended> = JoinSet::new();
        let mut stopping = self.inner.stopping.subscribe();
        let mut aged = i64::MIN;

        while !*stopping.borrow() {
            let now = self.now();
            let wait = match self.look(now, &mut plan, &mut aged, &mut tasks).await {
                Ok(wait) => wait,
                Err(err) => {
                    // The database is busy or failing: try again shortly,
                    // rather than stop all background work.
                    tracing::warn!("the job queue can't read or write the database: {err}");
                    Duration::from_secs(5)
                }
            };
            tokio::select! {
                Some(ended) = tasks.join_next() => {
                    if let Ok(ended) = ended {
                        self.ended(ended).await;
                    }
                }
                () = self.inner.wake.notified() => {}
                () = tokio::time::sleep(wait) => {}
                _ = stopping.changed() => {}
            }
        }

        for running in self.state().running.values() {
            running.stop.store(true, Ordering::Relaxed);
        }
        let deadline = tokio::time::sleep(STOP_WAIT);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                ended = tasks.join_next() => match ended {
                    Some(Ok(ended)) => self.ended(ended).await,
                    Some(Err(_)) => {}
                    None => break,
                },
                () = &mut deadline => {
                    // Left marked running: they wait again at the next start.
                    tracing::warn!(jobs = tasks.len(), "jobs still running after {} s end with the server", STOP_WAIT.as_secs());
                    break;
                }
            }
        }
        Ok(())
    }

    /// Ages the queue, queues what the schedules have due, starts what can
    /// start, and says how long until it's worth looking again.
    async fn look(
        &self,
        now: i64,
        plan: &mut Plan,
        aged: &mut i64,
        tasks: &mut JoinSet<Ended>,
    ) -> Result<Duration, DbError> {
        let db = &self.inner.db;
        if now.saturating_sub(*aged) >= ms(LOOK_EVERY) {
            let new_before = now.saturating_sub(ms(NEW_WAITS_AT_MOST));
            let upkeep_before = now.saturating_sub(ms(UPKEEP_WAITS_AT_MOST));
            let moved = store::age(db, now, new_before, upkeep_before).await?;
            if moved > 0 {
                tracing::debug!(jobs = moved, "jobs that waited too long moved up a class");
            }
            *aged = now;
        }
        for s in plan.due(&self.inner.schedules, now) {
            store::queue(db, self.inner.context.new_id(), s.kind, &s.subject, s.class, false, now).await?;
            store::set_last_run(db, &s.name, now).await?;
            plan.ran(s, now);
        }
        self.start(now, tasks).await?;

        let reopens = {
            let state = self.state();
            (!state.playing && state.played_until > now).then_some(state.played_until)
        };
        let next = [plan.next(), store::next_retry(db, now).await?, reopens, Some(aged.saturating_add(ms(LOOK_EVERY)))]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(i64::MAX);
        let wait = u64::try_from(next.saturating_sub(now)).unwrap_or(0);
        Ok(Duration::from_millis(wait).clamp(Duration::from_millis(10), LOOK_EVERY))
    }

    /// Starts the waiting jobs that can start. Pages through the queue
    /// until there's no more room, the queue ends, or [`PICK_SCAN_MOST`]
    /// jobs were looked at, so a backlog blocked on one disk doesn't hide
    /// jobs behind it that need another.
    async fn start(&self, now: i64, tasks: &mut JoinSet<Ended>) -> Result<(), DbError> {
        let room = MOST_RUNNING.saturating_sub(self.state().running.len());
        if room == 0 {
            return Ok(());
        }
        let capacities = self.inner.capacities.read().unwrap_or_else(PoisonError::into_inner).clone();
        let capacity = |resource: &str| capacities.get(resource).copied().unwrap_or(1);
        let mut waiting = Vec::new();
        let mut candidates: Vec<Candidate> = Vec::new();
        let picked = loop {
            let offset = i64::try_from(waiting.len()).unwrap_or(i64::MAX);
            let page = store::waiting(&self.inner.db, now, &self.inner.kinds, PICK_PAGE, offset).await?;
            let last_page = i64::try_from(page.len()).unwrap_or(0) < PICK_PAGE;
            for w in &page {
                candidates.push(Candidate {
                    class: w.class,
                    soon: w.soon,
                    claims: self.inner.handlers.get(w.kind.as_str()).map(|h| h.claims(&w.subject)),
                });
            }
            waiting.extend(page);
            let state = self.state();
            let mut used: HashMap<String, u32> = HashMap::new();
            for claim in state.running.values().flat_map(|r| &r.claims) {
                let held = used.entry(claim.resource.clone()).or_default();
                *held = held.saturating_add(claim.units);
            }
            let gates = Gates { playing: state.playing || now < state.played_until, quiet: state.quiet };
            let picked = pick(&candidates, &used, &capacity, gates, room);
            if last_page || picked.start.len() >= room || waiting.len() >= PICK_SCAN_MOST {
                // A job that goes first waits for what these hold: they
                // stop at their next checkpoint.
                for running in state.running.values() {
                    let wanted = running
                        .claims
                        .iter()
                        .any(|c| picked.wanted.get(&c.resource).is_some_and(|&w| w < running.class));
                    if wanted {
                        running.stop.store(true, Ordering::Relaxed);
                    }
                }
                break picked;
            }
        };
        if picked.start.is_empty() {
            return Ok(());
        }

        let ids: Vec<Uuid> = picked.start.iter().map(|&i| waiting[i].id).collect();
        // One cancelled since it was read isn't marked, and isn't started.
        let marked = store::mark_running(&self.inner.db, &ids).await?;
        let mut checkpoints = HashMap::new();
        for id in &marked {
            checkpoints.insert(*id, store::checkpoint(&self.inner.db, *id).await?);
        }
        let mut state = self.state();
        for i in picked.start {
            let (job, candidate) = (&waiting[i], &candidates[i]);
            // Cancelled between being marked and now: its row is gone.
            if !marked.contains(&job.id) || state.cancelled.remove(&job.id) {
                continue;
            }
            let Some(handler) = self.inner.handlers.get(job.kind.as_str()).cloned() else { continue };
            let stop = Arc::new(AtomicBool::new(false));
            let claims = candidate.claims.clone().unwrap_or_default();
            let running = Running {
                kind: job.kind.clone(),
                subject: job.subject.clone(),
                class: job.class,
                claims: claims
                    .iter()
                    .map(|c| Claim::new(c.resource.clone(), c.units.min(capacity(&c.resource))))
                    .collect(),
                stop: stop.clone(),
            };
            state.running.insert(job.id, running);
            let cx = JobCx {
                id: job.id,
                subject: job.subject.clone(),
                checkpoint: checkpoints.remove(&job.id).flatten(),
                attempts: job.attempts,
                stop,
                db: self.inner.db.clone(),
                cpu: self.inner.cpu.clone(),
                context: self.inner.context.clone(),
                jobs: Jobs { inner: self.inner.clone() },
            };
            let span = tracing::info_span!(
                "job",
                request = %self.inner.context.new_request_id(),
                kind = %job.kind,
                id = %job.id,
            );
            let (id, kind, subject, attempts) = (job.id, job.kind.clone(), job.subject.clone(), job.attempts);
            tasks.spawn(
                async move {
                    // The handler is called inside, so a panic before its
                    // first await is caught too.
                    let run = async { handler.run(cx).await };
                    let result = AssertUnwindSafe(run)
                        .catch_unwind()
                        .await
                        .unwrap_or_else(|_| Err(JobError::retry("the job panicked")));
                    Ended { id, kind, subject, attempts, result }
                }
                .instrument(span),
            );
        }
        // Cancels of jobs that weren't running and now never will be.
        let State { cancelled, running, .. } = &mut *state;
        cancelled.retain(|id| running.contains_key(id));
        Ok(())
    }

    /// A run ended: the job goes, waits to go on, or waits out a failure.
    async fn ended(&self, ended: Ended) {
        let cancelled = {
            let mut state = self.state();
            state.running.remove(&ended.id);
            state.cancelled.remove(&ended.id)
        };
        self.inner.wake.notify_one();
        if cancelled {
            return;
        }
        let now = self.now();
        let db = &self.inner.db;
        let written = match &ended.result {
            Ok(Done::Finished) => store::finished(db, ended.id, now).await,
            Ok(Done::Stopped) => store::stopped(db, ended.id).await,
            Ok(Done::After(delay)) => store::after(db, ended.id, now.saturating_add(ms(*delay)), now, false).await,
            Ok(Done::Held(delay)) => store::after(db, ended.id, now.saturating_add(ms(*delay)), now, true).await,
            Err(err) => {
                let attempts = ended.attempts.saturating_add(1);
                if err.retry && attempts < ATTEMPTS {
                    let delay = retry_delay(attempts);
                    tracing::info!(kind = %ended.kind, attempts, "a job failed, and tries again in {} s: {err}", delay.as_secs());
                    store::failed(db, ended.id, attempts, now.saturating_add(ms(delay)), &err.message).await
                } else {
                    tracing::warn!(kind = %ended.kind, attempts, "a job failed for good: {err}");
                    if let Some(handler) = self.inner.handlers.get(ended.kind.as_str()) {
                        handler.gave_up(&ended.subject, &err.message).await;
                    }
                    // Queued again while it ran: it waits again, as new.
                    store::finished(db, ended.id, now).await
                }
            }
        };
        if let Err(err) = written {
            // The row stays marked running, so the job runs again at the
            // next start, which does no harm.
            tracing::warn!(kind = %ended.kind, "can't record a job's end: {err}");
        }
    }
}

/// The queue as Activity → Tasks shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    /// What runs now, the oldest first.
    pub running: Vec<RunningJob>,
    /// What waits, by class then kind.
    pub waiting: Vec<KindWaiting>,
    /// What waits out a failure, the soonest try first.
    pub retrying: Vec<JobInfo>,
    /// How many wait out a failure in all.
    pub retrying_total: u64,
    /// The scheduler's next runs, the soonest first.
    pub coming: Vec<Coming>,
}

/// A job running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningJob {
    pub id: Uuid,
    pub kind: String,
    pub subject: String,
    pub class: Class,
    /// The resources it holds.
    pub holds: Vec<String>,
}

/// A kind's jobs waiting in a class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindWaiting {
    pub class: Class,
    pub kind: String,
    pub count: u64,
    pub why: Why,
    pub paused: Option<Paused>,
}

/// Why a kind's jobs wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Someone paused the kind.
    Paused,
    /// No part of this server runs it (a kind of an older or newer one).
    NotRun,
    /// Each waits for a later time: the soonest (milliseconds since 1970).
    Later(i64),
    /// Idle work gives way to playback.
    Playback,
    /// Idle work waits for quiet hours.
    Quiet,
    /// Its turn with a resource that's in use.
    Turn(String),
    /// Nothing holds it back: it starts as soon as the queue looks.
    Ready,
}

/// One of the scheduler's next runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coming {
    pub name: String,
    pub kind: &'static str,
    pub subject: String,
    /// When (milliseconds since 1970).
    pub at: i64,
}

/// The delay before the next try after `attempts` failures: a minute,
/// doubling, up to a day.
pub fn retry_delay(attempts: u32) -> Duration {
    let doublings = attempts.saturating_sub(1).min(20);
    RETRY_FIRST.saturating_mul(1 << doublings).min(RETRY_AT_MOST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_wait_longer_each_time_up_to_a_day() {
        assert_eq!(retry_delay(1), Duration::from_secs(60));
        assert_eq!(retry_delay(2), Duration::from_secs(120));
        assert_eq!(retry_delay(11), Duration::from_secs(60 * 1024));
        assert_eq!(retry_delay(12), RETRY_AT_MOST);
        assert_eq!(retry_delay(40), RETRY_AT_MOST);
    }

    #[test]
    fn classes_round_trip() {
        for class in [Class::Waiting, Class::Live, Class::New, Class::Upkeep, Class::Idle] {
            assert_eq!(Class::from_number(class.number()), Some(class));
        }
        assert_eq!(Class::from_number(0), None);
    }
}
