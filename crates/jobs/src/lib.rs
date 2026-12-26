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
pub mod runs;
pub mod schedule;
pub mod statistics;
mod store;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use context::{Context, ms};
use db::{Db, DbError};
use futures_util::FutureExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use tracing::Instrument;
use uuid::Uuid;

pub use cpu::{CpuError, CpuPool};
use pick::{Candidate, Gates, pick};
use runs::Report;
pub use runs::{
    Again, Bucket, DONE_KEPT, FAILED_KEPT, Failing, Item, KindStats, Outcome, RUNS_KEPT, Run, RunFilter, StopWhy,
    counted,
};
use schedule::Plan;
pub use schedule::{MISSED_RUN_DELAY, Schedule};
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
/// Each kind's own next time (milliseconds since 1970).
type NextTimes = Vec<(&'static str, i64)>;
/// A run's end forgets next times asked longer ago than this.
const FORGET_NEXT_TIMES_AFTER_MS: i64 = 5_000;

/// How long the handlers' next times ([`Handler::next_time`]) are kept
/// before they're asked again: Tasks asks every few seconds.
const NEXT_TIMES_KEPT: Duration = Duration::from_secs(60);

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

/// What a job reading a location's files holds of the storage they're on,
/// by the location: the claims seek previews take for it, so a scan, a
/// probe and a location's previews on one hard disk take turns rather than
/// move each other's heads (overview.md#work-and-the-scheduler). Given by
/// the part that finds storage; nothing where it isn't there.
pub type StorageClaims = Arc<dyn Fn(Uuid) -> Vec<Claim> + Send + Sync>;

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
    /// upkeep: [`Done::After`], keeping the checkpoint. As after that, its
    /// failures are counted afresh: it did what it could.
    Held(Duration),
    /// [`Done::Held`], keeping its class: what it was queued for still
    /// waits as much as it did (a download someone asked for, waiting for
    /// room on a disk). It keeps its turn, but no running job is asked to
    /// stop for it, as what it waits for isn't what they hold; and its
    /// class doesn't age while it's held.
    HeldInClass(Duration),
    /// It stopped to let work it was holding up go first (a scan of the
    /// disk it reads), and goes on after this long, keeping its class:
    /// what it was queued for still waits as much as it did. Its failures
    /// before that count on.
    GaveWay(Duration),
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

    /// When this kind next does something worth saying, where that isn't
    /// a schedule's next run: the daily backup's time, quiet hours' start
    /// for a backlog that waits for them, a guide's next refresh
    /// (milliseconds since 1970). `None` when it isn't known, or its
    /// schedules say.
    fn next_time<'a>(&'a self, now: i64) -> BoxFuture<'a, Option<i64>> {
        let _ = now;
        Box::pin(std::future::ready(None))
    }

    /// What this kind reads, each with runs of its own: the guides, the
    /// lineups, or the folders there are now. One that couldn't be read is
    /// said until it's read again or gone, whatever ran after it
    /// ([`KindSummary::failing`]). `None` for a kind that isn't one of
    /// those, whose last run says how it stands; an error when they can't be
    /// known now.
    fn sources<'a>(&'a self) -> BoxFuture<'a, Result<Option<Sources>, String>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    /// The job failed for good: record it on its subject (a file with
    /// problems, a connection unhealthy). Not called for a job queued again
    /// while it ran: it runs again instead. An error keeps the job, and
    /// this is tried again later, with the delays a failed job waits, until
    /// it's recorded or the job is queued again.
    fn gave_up<'a>(&'a self, subject: &'a str, error: &'a str) -> BoxFuture<'a, Result<(), String>> {
        let _ = (subject, error);
        Box::pin(std::future::ready(Ok(())))
    }

    /// Whether a job for `subject` is a backlog, worked through a night at
    /// a time in as many runs as it takes: Tasks shows its runs by the
    /// night ([`KindStats::nights`]), and an item several of a night's
    /// runs named once ([`Jobs::named_again`]). It's one however soon it
    /// was asked to run, so its class doesn't say.
    fn is_backlog(&self, subject: &str) -> bool {
        let _ = subject;
        false
    }

    /// Whether an item its runs couldn't do ([`JobCx::item_failed`]) can be
    /// tried again ([`Handler::retry_item`]).
    fn retries_items(&self) -> bool {
        false
    }

    /// Tries an item a run couldn't do again, at once: forgets that it
    /// failed and queues what does it; or says why it can't be tried now,
    /// leaving its failure as it was.
    fn retry_item<'a>(&'a self, jobs: &'a Jobs, item: Uuid) -> BoxFuture<'a, Result<Retried, String>> {
        let _ = (jobs, item);
        Box::pin(std::future::ready(Ok(Retried::Settled)))
    }

    /// Of `items`, those still waiting on their failure, which
    /// [`Handler::retry_item`] would try: not one done since, or gone.
    fn still_failed<'a>(&'a self, items: &'a [Uuid]) -> BoxFuture<'a, Result<HashSet<Uuid>, String>> {
        let _ = items;
        Box::pin(std::future::ready(Ok(HashSet::new())))
    }
}

/// What a kind reads, each with runs of its own ([`Handler::sources`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sources {
    /// Their subjects, for a kind whose every read is kept as a run: each
    /// one's last run says how it stands.
    ByLastRun(Vec<String>),
    /// For a kind whose reads that find nothing new aren't kept: how each
    /// stands, as the kind itself keeps it.
    ByState(Vec<SourceState>),
}

/// How one of [`Sources::ByState`] stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    pub subject: String,
    /// When its last read to have ended well began (milliseconds since
    /// 1970), if any has: a run that failed before it is over.
    pub read: Option<i64>,
    /// How many things in it can't be read now. A run that failed at some
    /// stands while there are any.
    pub unread: u64,
    /// Whether it's away, which is said elsewhere: what in it can't be read
    /// isn't said until it's back.
    pub away: bool,
}

/// What came of asking for an item to be tried again
/// ([`Handler::retry_item`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Retried {
    /// It's in line, or was already.
    Queued,
    /// There's nothing to try: it was done since, or is gone.
    Settled,
    /// There's no transcoder to do it with.
    NoTranscoder,
    /// Its folder is offline.
    Offline,
    /// Its library has this work turned off.
    Off,
    /// The file hasn't been read yet, or can't be.
    Unread,
}

/// What a running job is given.
pub struct JobCx {
    id: Uuid,
    pub subject: String,
    /// Where it stopped last time, if it did.
    pub checkpoint: Option<Vec<u8>>,
    /// Failures before this run.
    pub attempts: u32,
    /// Why it's asked to stop ([`StopWhy::code`]); 0 while it isn't.
    stop: Arc<AtomicU8>,
    /// What it says of its run, recorded when it ends.
    report: Arc<Mutex<Report>>,
    db: Db,
    cpu: CpuPool,
    context: Context,
    jobs: Jobs,
}

impl JobCx {
    /// Whether the job should stop at its next checkpoint: what it holds is
    /// wanted by a job that goes first, or the server is stopping.
    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed) != 0
    }

    fn report(&self) -> MutexGuard<'_, Report> {
        self.report.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts `n` items done in this run (files probed, sets of seek
    /// previews made), for its record ([`runs`]).
    pub fn done(&self, n: u64) {
        let mut report = self.report();
        report.done = report.done.saturating_add(n);
    }

    /// Counts `n` items that failed in this run.
    pub fn failed(&self, n: u64) {
        let mut report = self.report();
        report.failed = report.failed.saturating_add(n);
    }

    /// Counts the one thing a run does as failed, with why: a key the
    /// client words (`live.not_found`), kept as the run's
    /// [error](Run::error) when it finishes all the same. Never what was
    /// asked or answered, which may hold an address or a password: text
    /// that isn't a key (lowercase letters, digits, underscores and dots,
    /// 80 at most) is kept as none.
    pub fn failed_because(&self, key: impl AsRef<str>) {
        self.failed(1);
        self.report().because = runs::bounded_key(key.as_ref());
    }

    /// Counts `n` items left for later in this run (offline, busy).
    pub fn skipped(&self, n: u64) {
        let mut report = self.report();
        report.skipped = report.skipped.saturating_add(n);
    }

    /// Counts an item done, as [`JobCx::done`] does, and names it (a
    /// file's id): kept with the run, [`DONE_KEPT`] at most.
    pub fn item_done(&self, item: Uuid) {
        let mut report = self.report();
        report.done = report.done.saturating_add(1);
        report.keep(Item { id: item, error: None, retried: false });
    }

    /// Counts an item that failed, as [`JobCx::failed`] does, and names it
    /// with why: kept with the run, [`FAILED_KEPT`] at most, for Tasks to
    /// try again where the handler can ([`Handler::retry_item`]).
    pub fn item_failed(&self, item: Uuid, why: impl AsRef<str>) {
        let mut report = self.report();
        report.failed = report.failed.saturating_add(1);
        report.keep(Item { id: item, error: Some(why.as_ref().to_owned()), retried: false });
    }

    /// Says what this run did, in a short line (200 characters at most):
    /// "Made yesterday's backup", "3 lineups refreshed". One whose items
    /// failed says so in it too: clients show it as it is, or count what's
    /// done and [failed](JobCx::failed) in words of their own.
    pub fn summary(&self, text: impl AsRef<str>) {
        self.report().summary = runs::bounded_summary(text.as_ref());
    }

    /// Says why the run is stopping, when it stops of its own accord:
    /// quiet hours ended. Otherwise the queue's reason is kept.
    pub fn stopped_for(&self, why: StopWhy) {
        self.report().stopped_for = Some(why);
    }

    /// Says the run only tried an item of an earlier run again (Try
    /// again): it's kept, and counted, but Past runs leave it out, as that
    /// run's item says what came of it ([`Run::tried_again`]).
    pub fn tried_again(&self) {
        self.report().tried_again = true;
    }

    /// Says the run found nothing to do: unless it counted something or
    /// said what it did, it isn't kept as a run, only as its kind's last
    /// check.
    pub fn nothing_to_do(&self) {
        self.report().nothing = true;
    }

    /// Says what the run waits for, when it ends [`Done::Held`] or
    /// [`Done::HeldInClass`]: a short
    /// name (`plex`, `sign_in`, `files`) for History to say "waiting for
    /// …". Lowercase letters, digits and underscores, 40 at most; any other
    /// is kept as none.
    pub fn waiting_for(&self, name: &str) {
        self.report().waiting_for = runs::bounded_reason(name);
    }

    /// The queue it runs in.
    /// Its class now: as it began, or better if it was queued again at a
    /// better one while it runs.
    pub fn class(&self) -> Class {
        self.jobs.state().running.get(&self.id).map_or(Class::Idle, |running| running.class)
    }

    pub fn jobs(&self) -> &Jobs {
        &self.jobs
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
                next_times: Mutex::new(None),
                next_times_generation: AtomicU64::new(0),
                listeners: Mutex::new(Vec::new()),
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
    /// The handlers' next times, and when they were asked.
    next_times: Mutex<Option<(i64, NextTimes)>>,
    /// Raised as they're forgotten, so an asking that began before isn't
    /// kept.
    next_times_generation: AtomicU64,
    /// Who's told of the queue's changes ([`Jobs::changes`]).
    /// Each with the kind it listens to.
    listeners: Mutex<Vec<(String, UnboundedSender<QueueChange>)>>,
}

/// A job queued, or taken out of the queue, or let run sooner: its kind
/// and subject. Whether it's due may have changed with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueChange {
    pub kind: String,
    pub subject: String,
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
    stop: Arc<AtomicU8>,
    /// When it started (milliseconds since 1970).
    started: i64,
    report: Arc<Mutex<Report>>,
}

/// Asks a running job to stop, for `why`: the first reason asked stays.
fn ask_stop(stop: &AtomicU8, why: StopWhy) {
    let _ = stop.compare_exchange(0, why.code(), Ordering::Relaxed, Ordering::Relaxed);
}

/// A run's end, as the runner learns it.
struct Ended {
    id: Uuid,
    kind: String,
    subject: String,
    attempts: u32,
    end: End,
}

impl Ended {
    /// Whether it ran and failed for good: it isn't tried again.
    fn failed_for_good(&self) -> bool {
        matches!(&self.end, End::Ran(Err(err)) if !(err.retry && self.attempts.saturating_add(1) < ATTEMPTS))
    }
}

/// What a job did as it started.
enum End {
    /// It ran.
    Ran(Result<Done, JobError>),
    /// It waited to give up, and tried recording its failure again
    /// ([`Handler::gave_up`]): how many tries failed before, the job's
    /// error, and how this one went.
    GaveUp { tries: u32, error: String, recorded: Result<(), String> },
}

impl Jobs {
    pub fn builder(context: Context, db: Db) -> Builder {
        Builder { context, db, handlers: HashMap::new(), capacities: HashMap::new(), schedules: Vec::new(), cpu: None }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        self.inner.context.now_ms()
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
        self.tell(kind, subject);
        Ok(())
    }

    /// Each job of `kind` queued, taken out of the queue (it finished,
    /// gave up or was cancelled), waiting for a later time, or let run
    /// sooner, from now on: told once its row is written, so reading the
    /// queue then finds it so. Each listener has its own queue without a
    /// limit; one that's gone is let go.
    pub fn changes(&self, kind: &str) -> UnboundedReceiver<QueueChange> {
        let (sender, receiver) = unbounded_channel();
        self.inner.listeners.lock().unwrap_or_else(PoisonError::into_inner).push((kind.to_owned(), sender));
        receiver
    }

    fn tell(&self, kind: &str, subject: &str) {
        let mut listeners = self.inner.listeners.lock().unwrap_or_else(PoisonError::into_inner);
        if !listeners.iter().any(|(of, _)| of == kind) {
            return;
        }
        let change = QueueChange { kind: kind.to_owned(), subject: subject.to_owned() };
        listeners.retain(|(of, listener)| of != kind || listener.send(change.clone()).is_ok());
    }

    /// Makes a job Waiting, to run as soon as it can. Returns whether it
    /// was there.
    pub async fn run_now(&self, id: Uuid) -> Result<bool, DbError> {
        let found = store::run_now(&self.inner.db, id, self.now()).await?;
        if let Some(running) = self.state().running.get_mut(&id) {
            running.class = Class::Waiting;
        }
        self.inner.wake.notify_one();
        if let Some((kind, subject)) = &found {
            self.tell(kind, subject);
        }
        Ok(found.is_some())
    }

    /// Lets every job of `kind` (for `subject`, if given) waiting out its
    /// [`Done::After`], [`Done::Held`] or [`Done::HeldInClass`] run without
    /// that wait, as when
    /// what it waited for has come. One waiting out a failure keeps its
    /// wait, and its class stays. One running isn't run again if its run
    /// finishes (queue it for that), but if the run ends waiting, it runs
    /// again at once: it may have looked before what it waits for came.
    /// Returns how many were waiting.
    pub async fn hurry(&self, kind: &str, subject: Option<&str>) -> Result<u64, DbError> {
        let hurried = store::hurry(&self.inner.db, kind, subject).await?;
        self.inner.wake.notify_one();
        for subject in &hurried {
            self.tell(kind, subject);
        }
        Ok(u64::try_from(hurried.len()).unwrap_or(u64::MAX))
    }

    /// Marks every Idle job of `kind` as for what's wanted soon, or not:
    /// soon, they run outside quiet hours, still waiting while anything
    /// plays (an administrator's Make them now, and Back to quiet hours).
    /// Jobs queued later take what they're queued with. Returns how many
    /// changed.
    pub async fn set_soon(&self, kind: &str, soon: bool) -> Result<u64, DbError> {
        let changed = store::set_soon(&self.inner.db, kind, soon).await?;
        self.forget_next_times();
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

    /// Until when Idle work has been held for playback (milliseconds since
    /// 1970): now while anything plays, else a minute after the last
    /// stream ended; 0 if nothing has played since the start.
    pub fn held_for_playback_until(&self) -> i64 {
        let now = self.now();
        let state = self.state();
        if state.playing { now } else { state.played_until }
    }

    /// Cancels a job: one waiting goes, one running is asked to stop and
    /// goes when it does. Returns whether it was there.
    pub async fn cancel(&self, id: Uuid) -> Result<bool, DbError> {
        let found = store::remove(&self.inner.db, id).await?;
        {
            let mut state = self.state();
            if let Some(running) = state.running.get(&id) {
                ask_stop(&running.stop, StopWhy::Asked);
            }
            // Also for one about to start, which then doesn't.
            if found.is_some() {
                state.cancelled.insert(id);
            }
        }
        if let Some((kind, subject)) = &found {
            self.tell(kind, subject);
        }
        Ok(found.is_some())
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

    /// The jobs of `kind` waiting for a later time (a retry's, or
    /// [`Done::After`]'s), not running: each one's subject and how long its
    /// wait has left, soonest first. The queue isn't written as a wait
    /// runs out, so [`Jobs::changes`] doesn't tell of it: a listener that
    /// cares sets its own timer by these.
    pub async fn waits(&self, kind: &str) -> Result<Vec<(String, Duration)>, DbError> {
        let now = self.now();
        Ok(store::waits(&self.inner.db, kind, now)
            .await?
            .into_iter()
            .map(|(subject, at)| (subject, Duration::from_millis(u64::try_from(at.saturating_sub(now)).unwrap_or(0))))
            .collect())
    }

    /// Of `subjects`, those with a job of `kind` waiting its turn now, at
    /// `class` or better: not running, not paused, with no wait left.
    pub async fn waiting(&self, kind: &str, subjects: &[String], class: Class) -> Result<Vec<String>, DbError> {
        store::waiting_at(&self.inner.db, kind, subjects, class, self.now()).await
    }

    /// Of `subjects`, those with a job of `kind` that failed last time and
    /// waits to try again, whether its wait is over or not.
    pub async fn failing(&self, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
        store::failing(&self.inner.db, kind, subjects).await
    }

    /// Of `subjects`, those with a job of `kind` in the queue to run: due,
    /// running, waiting for a later time, or waiting out a failure; not one
    /// that failed for good and waits only to give up.
    pub async fn queued(&self, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
        store::queued(&self.inner.db, kind, subjects).await
    }

    /// Of `subjects`, those with a job of `kind` for a part of them
    /// (`subject/…`) in the queue to run, as [`Jobs::queued`] says.
    pub async fn parts_queued(&self, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
        store::parts_queued(&self.inner.db, kind, subjects).await
    }

    /// Whether the job of `kind` for `subject`, running, was queued again
    /// while it ran: a handler giving up ([`Handler::gave_up`]) leaves its
    /// subject alone then, as the job runs again.
    pub async fn queued_again(&self, kind: &str, subject: &str) -> Result<bool, DbError> {
        store::again(&self.inner.db, kind, subject).await
    }

    /// The jobs, running first, then in the order they'll run.
    pub async fn list(&self, limit: u32) -> Result<Vec<JobInfo>, DbError> {
        store::list(&self.inner.db, i64::from(limit)).await
    }

    /// The kinds paused, with when and by whom.
    pub async fn paused_kinds(&self) -> Result<Vec<Paused>, DbError> {
        store::paused_kinds(self.inner.db.read()).await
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
    /// among them, after those ready (`last_error` says so).
    /// With `class`, only that class's jobs of the kind.
    pub async fn of_kind(&self, kind: &str, class: Option<Class>, limit: u32) -> Result<(Vec<JobInfo>, u64), DbError> {
        store::of_kind(&self.inner.db, kind, class, self.now(), i64::from(limit)).await
    }

    /// The last run of each source of `kind` that couldn't be read, the
    /// latest first; `None` for a kind that doesn't read
    /// [sources](Handler::sources), or whose can't be known now.
    pub async fn unread_sources(&self, kind: &str) -> Result<Option<Vec<Failing>>, DbError> {
        let Some(handler) = self.inner.handlers.get(kind) else { return Ok(None) };
        match handler.sources().await {
            Ok(Some(sources)) => Ok(Some(runs::failing(&self.inner.db, kind, sources).await?)),
            Ok(None) => Ok(None),
            Err(err) => {
                tracing::warn!(kind, "which couldn't be read isn't known: {err}");
                Ok(None)
            }
        }
    }

    /// Keeps a record of a run ([`runs`]). A run that finished having
    /// found nothing to do (it said so, or it's a schedule's check and
    /// said nothing), or that only waited (held, having said nothing), is
    /// kept only as its kind's last check.
    /// `again`: it failed for good, but was queued again while it ran.
    async fn record(&self, ended: &Ended, running: &Running, cancelled: bool, again: bool, now: i64) {
        // A try at giving up isn't a run.
        let End::Ran(result) = &ended.end else { return };
        let report = running.report.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let (outcome, error) = if cancelled {
            (Outcome::Canceled, None)
        } else {
            match result {
                // One that gave way did what it could before, as planned:
                // not stopped by the queue.
                Ok(Done::Finished | Done::After(_) | Done::GaveWay(_)) => (Outcome::Finished, report.because.clone()),
                Ok(Done::Stopped) => (Outcome::Stopped, None),
                Ok(Done::Held(_) | Done::HeldInClass(_)) => (Outcome::Waiting, None),
                Err(err) if !ended.failed_for_good() => (Outcome::Failed, Some(err.message.clone())),
                // Queued again while it ran, it isn't given up on: it runs
                // again.
                Err(err) if again => (Outcome::Failed, Some(err.message.clone())),
                Err(err) => (Outcome::GaveUp, Some(err.message.clone())),
            }
        };
        let db = &self.inner.db;
        let check = self.inner.schedules.iter().any(|s| s.check && s.kind == ended.kind && s.subject == ended.subject);
        let found_nothing = outcome == Outcome::Finished && (report.nothing || check);
        let only_waited = outcome == Outcome::Waiting;
        let written = if report.is_empty() && (found_nothing || only_waited) {
            let zone = self.inner.context.zone();
            let day = runs::day_starts(&zone, now, 1).first().copied().unwrap_or(now);
            runs::checked(db, &ended.kind, now, day).await
        } else {
            let stopped_for = (outcome == Outcome::Stopped).then(|| {
                report
                    .stopped_for
                    .or_else(|| StopWhy::of_code(running.stop.load(Ordering::Relaxed)))
                    .unwrap_or(StopWhy::Asked)
            });
            let run = Run {
                id: self.inner.context.new_id(),
                job: ended.id,
                kind: ended.kind.clone(),
                subject: ended.subject.clone(),
                class: running.class,
                started: running.started,
                ended: now,
                outcome,
                stopped_for,
                done: report.done,
                failed: report.failed,
                skipped: report.skipped,
                summary: report.summary,
                error,
                tried_again: report.tried_again,
                waiting_for: (outcome == Outcome::Waiting).then_some(report.waiting_for).flatten(),
            };
            runs::insert(db, &run, &report.items).await
        };
        if let Err(err) = written {
            tracing::warn!(kind = %ended.kind, "can't record a job's run: {err}");
        }
        self.forget_next_times_after_a_run(now);
    }

    /// The queue as Activity → Tasks shows it (web.md#activity): what runs
    /// and what it holds; what waits, by class and kind, and why; what
    /// waits out a failure (at most `retrying_at_most`); and the
    /// scheduler's next runs.
    pub async fn overview(&self, retrying_at_most: u32) -> Result<Overview, DbError> {
        let now = self.now();
        // One read: the counts, the pauses and the retries agree with
        // each other, whatever's written meanwhile.
        let mut read = self.inner.db.read().begin().await?;
        let counts = store::waiting_counts(&mut *read, now).await?;
        let paused = store::paused_kinds(&mut *read).await?;
        let (retrying, retrying_total) = store::retrying(&mut read, now, i64::from(retrying_at_most)).await?;
        let mut last_runs = HashMap::new();
        for s in &self.inner.schedules {
            if let Some(last) = store::last_run(&mut *read, &s.name).await? {
                last_runs.insert(s.name.clone(), last);
            }
        }
        drop(read);
        let next_times = self.next_times(now).await;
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
            .map(|(id, r)| {
                let report = r.report.lock().unwrap_or_else(PoisonError::into_inner);
                RunningJob {
                    id: *id,
                    kind: r.kind.clone(),
                    subject: r.subject.clone(),
                    class: r.class,
                    holds: r.claims.iter().map(|c| c.resource.clone()).collect(),
                    started: r.started,
                    done: report.done,
                    failed: report.failed,
                }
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
        let mut coming: Vec<Coming> = self
            .inner
            .schedules
            .iter()
            .map(|s| Coming {
                name: s.name.clone(),
                kind: s.kind,
                subject: s.subject.clone(),
                at: schedule_next(s, &last_runs, now),
                check: s.check,
            })
            .collect();
        for (kind, at) in next_times {
            // Named as the kind's check is, where it has one.
            let subject =
                self.inner.schedules.iter().find(|s| s.kind == kind).map(|s| s.subject.clone()).unwrap_or_default();
            coming.push(Coming { name: kind.to_owned(), kind, subject, at, check: false });
        }
        coming.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.check.cmp(&b.check)).then_with(|| a.name.cmp(&b.name)));
        Ok(Overview { running, waiting, retrying, retrying_total, coming })
    }

    /// The handlers' own next times ([`Handler::next_time`]), by kind:
    /// asked at most once in [`NEXT_TIMES_KEPT`], and never before now.
    async fn next_times(&self, now: i64) -> NextTimes {
        let kept = self.inner.next_times.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let times = match kept {
            Some((asked, times)) if (0..ms(NEXT_TIMES_KEPT)).contains(&now.saturating_sub(asked)) => times,
            _ => {
                let generation = self.inner.next_times_generation.load(Ordering::SeqCst);
                let mut times = Vec::new();
                for (kind, handler) in &self.inner.handlers {
                    if let Some(at) = handler.next_time(now).await {
                        times.push((*kind, at));
                    }
                }
                times.sort();
                let mut kept = self.inner.next_times.lock().unwrap_or_else(PoisonError::into_inner);
                if self.inner.next_times_generation.load(Ordering::SeqCst) == generation {
                    *kept = Some((now, times.clone()));
                }
                times
            }
        };
        let running: HashSet<String> = self.state().running.values().map(|r| r.kind.clone()).collect();
        // Due now, it's done at the kind's next check, where one looks
        // for it (the hourly look for a backup that's due), unless one of
        // the kind runs now.
        let mut said = Vec::with_capacity(times.len());
        for (kind, at) in times {
            let mut at = at.max(now);
            if at == now && !running.contains(kind) {
                let mut check = None::<i64>;
                for s in self.inner.schedules.iter().filter(|s| s.check && s.kind == kind) {
                    let last = match store::last_run(self.inner.db.read(), &s.name).await {
                        Ok(last) => last,
                        Err(err) => {
                            tracing::warn!(kind, "a schedule's last run can't be read: {err}");
                            check = None;
                            break;
                        }
                    };
                    let next = schedule_next(s, &last.map(|l| (s.name.clone(), l)).into_iter().collect(), now);
                    check = Some(check.map_or(next, |c| c.min(next)));
                }
                at = check.unwrap_or(now);
            }
            said.push((kind, at));
        }
        said
    }

    /// Forgets the handlers' next times, as what they say may have changed.
    fn forget_next_times(&self) {
        let mut kept = self.inner.next_times.lock().unwrap_or_else(PoisonError::into_inner);
        self.inner.next_times_generation.fetch_add(1, Ordering::SeqCst);
        *kept = None;
    }

    /// Forgets the handlers' next times as a job ends, unless they were
    /// asked within the last few seconds: a backlog ends many a minute.
    fn forget_next_times_after_a_run(&self, now: i64) {
        let fresh = self
            .inner
            .next_times
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(asked, _)| (0..FORGET_NEXT_TIMES_AFTER_MS).contains(&now.saturating_sub(*asked)));
        if !fresh {
            self.forget_next_times();
        }
    }

    /// Whether a job of `kind` runs now: for `subject`, or for any.
    pub fn is_running(&self, kind: &str, subject: Option<&str>) -> bool {
        self.state().running.values().any(|r| r.kind == kind && subject.is_none_or(|s| r.subject == s))
    }

    /// Every kind this server runs, by name.
    pub fn kinds(&self) -> Vec<&'static str> {
        let mut kinds: Vec<&'static str> = self.inner.handlers.keys().copied().collect();
        kinds.sort_unstable();
        kinds
    }

    /// Runs kept ([`runs`]), the newest first, as `filter` says: at most
    /// `limit`.
    pub async fn runs(&self, filter: &RunFilter, limit: u32) -> Result<Vec<Run>, DbError> {
        runs::page(&self.inner.db, filter, i64::from(limit)).await
    }

    /// Whether `run` was a backlog's ([`Handler::is_backlog`]).
    fn of_backlog(&self, run: &Run) -> bool {
        self.inner.handlers.get(run.kind.as_str()).is_some_and(|h| h.is_backlog(&run.subject))
    }

    /// Of what each of `runs` did, and couldn't, what a later run of its
    /// job named again the same night. Only a backlog's are told by the
    /// night: other jobs' runs, and those with nothing named again, aren't
    /// there.
    pub async fn named_again<'a>(
        &self,
        runs: impl IntoIterator<Item = &'a Run>,
    ) -> Result<HashMap<Uuid, Again>, DbError> {
        let backlogs: Vec<&Run> = runs.into_iter().filter(|r| self.of_backlog(r)).collect();
        runs::again(&self.inner.db, &self.inner.context.zone(), backlogs).await
    }

    /// Removes runs that ended longer ago than [`RUNS_KEPT`]: how many
    /// went. The last to say that something in a [source](Handler::sources)
    /// can't be read is kept while anything there can't, as a run says so
    /// only when it's new. None go while that isn't known. History's daily
    /// prune does it.
    pub async fn prune_runs(&self) -> Result<u64, DbError> {
        let mut keep = Vec::new();
        for (kind, handler) in &self.inner.handlers {
            match handler.sources().await {
                Ok(Some(Sources::ByState(states))) => {
                    keep.extend(runs::last_unread(&self.inner.db, kind, states).await?);
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(kind, "old runs are kept, as which couldn't be read isn't known: {err}");
                    return Ok(0);
                }
            }
        }
        runs::prune(&self.inner.db, self.now().saturating_sub(ms(RUNS_KEPT)), &keep).await
    }

    /// What each kind did over the last `days` days (today the last, in
    /// the server's time zone), and for a backlog
    /// ([`Handler::is_backlog`]), over the last [`runs::NIGHTS`] nights:
    /// the runs kept, and those running now as far as they've got, so
    /// tonight's count moves as it goes. Kinds with no runs or checks in
    /// them aren't there.
    pub async fn stats(&self, days: u32) -> Result<Vec<KindStats>, DbError> {
        let now = self.now();
        let zone = self.inner.context.zone();
        let days = runs::day_starts(&zone, now, days.max(1));
        let nights = runs::night_starts(&zone, now);
        let from = days.first().copied().unwrap_or(now).min(nights.first().copied().unwrap_or(now));
        let mut kept = runs::between(&self.inner.db, from, now).await?;
        // Running ones count once they've done something: a check may yet
        // find nothing, and isn't a run then.
        kept.extend(self.running_runs(now).into_iter().filter(|r| r.done + r.failed + r.skipped > 0));
        let first = nights.first().copied().unwrap_or(now);
        // Older nights aren't counted, only whether their failures were made since.
        let counted: Vec<&Run> = kept.iter().filter(|r| r.started >= first || r.failed > 0).collect();
        let again = self.named_again(counted).await?;
        let checks = runs::check_days(&self.inner.db, days.first().copied().unwrap_or(now)).await?;
        Ok(runs::stats(&kept, |r| self.of_backlog(r), &again, &checks, &days, &nights, now))
    }

    /// The jobs running now, as runs that end now: what each has counted
    /// so far.
    fn running_runs(&self, now: i64) -> Vec<Run> {
        self.state()
            .running
            .iter()
            .map(|(id, r)| {
                let report = r.report.lock().unwrap_or_else(PoisonError::into_inner);
                Run {
                    id: *id,
                    job: *id,
                    kind: r.kind.clone(),
                    subject: r.subject.clone(),
                    class: r.class,
                    started: r.started,
                    ended: now,
                    outcome: Outcome::Finished,
                    stopped_for: None,
                    done: report.done,
                    failed: report.failed,
                    skipped: report.skipped,
                    summary: None,
                    error: None,
                    tried_again: report.tried_again,
                    waiting_for: None,
                }
            })
            .collect()
    }

    /// A run kept, with the items it named; `None` if it isn't kept.
    pub async fn run_items(&self, run: Uuid) -> Result<Option<(Run, Vec<Item>)>, DbError> {
        runs::items(&self.inner.db, run).await
    }

    /// Whether `kind`'s items that failed can be tried again.
    pub fn retries_items(&self, kind: &str) -> bool {
        self.inner.handlers.get(kind).is_some_and(|h| h.retries_items())
    }

    /// Of `items`, which a run of `kind` couldn't do, those trying again
    /// would try: none of a kind that can't.
    pub async fn still_failed(&self, kind: &str, items: &[Uuid]) -> Result<HashSet<Uuid>, String> {
        match self.inner.handlers.get(kind) {
            Some(handler) if !items.is_empty() => handler.still_failed(items).await,
            _ => Ok(HashSet::new()),
        }
    }

    /// Tries a run's items that failed again, at once: `item`, or every
    /// one not tried again yet. What came of it, and for how many; `None`
    /// if there's no such run, or no such failed item in it. A run of a kind
    /// that reads [sources](Handler::sources) has one thing to try: its
    /// source, settled once it's been read since, or is gone.
    pub async fn retry_items(
        &self,
        run: Uuid,
        item: Option<Uuid>,
    ) -> Result<Option<BTreeMap<Retried, u64>>, RetryError> {
        let Some((kept, items)) = runs::items(&self.inner.db, run).await? else { return Ok(None) };
        let Some(handler) = self.inner.handlers.get(kept.kind.as_str()) else { return Err(RetryError::Not) };
        if !handler.retries_items() {
            let Some(sources) = handler.sources().await.map_err(RetryError::Handler)? else {
                return Err(RetryError::Not);
            };
            let failing = runs::failing(&self.inner.db, &kept.kind, sources).await?;
            if item.is_some() {
                return Ok(None);
            }
            let stands = failing.iter().any(|f| f.run.subject == kept.subject);
            if stands {
                self.queue(&kept.kind, &kept.subject, Class::Waiting, true).await?;
            }
            return Ok(Some(BTreeMap::from([(if stands { Retried::Queued } else { Retried::Settled }, 1)])));
        }
        let failed: Vec<&Item> =
            items.iter().filter(|i| i.error.is_some() && item.map_or(!i.retried, |one| i.id == one)).collect();
        if failed.is_empty() {
            return Ok(None);
        }
        // Only those queued are marked: the rest aren't tried again.
        let mut asked = Vec::with_capacity(failed.len());
        let mut came_of = BTreeMap::new();
        for i in failed {
            match handler.retry_item(self, i.id).await {
                Ok(retried) => {
                    if retried == Retried::Queued {
                        asked.push(i.id);
                    }
                    *came_of.entry(retried).or_insert(0) += 1;
                }
                Err(err) => {
                    // What was queued before it stays marked.
                    runs::retried(&self.inner.db, run, &asked).await?;
                    return Err(RetryError::Handler(err));
                }
            }
        }
        runs::retried(&self.inner.db, run, &asked).await?;
        Ok(Some(came_of))
    }

    /// The minutes in which background work was going, in each bucket
    /// starting at `starts` (the last up to now): the runs kept, and those
    /// running now.
    pub async fn busy_minutes(&self, starts: &[i64]) -> Result<Vec<u32>, DbError> {
        let now = self.now();
        let from = starts.first().copied().unwrap_or(now);
        let mut spans: Vec<(i64, i64)> =
            runs::between(&self.inner.db, from, now).await?.iter().map(|r| (r.started, r.ended)).collect();
        spans.extend(self.running_runs(now).iter().map(|r| (r.started, r.ended)));
        Ok(runs::busy_minutes(starts, now, &spans))
    }

    /// Each kind as Tasks sums it up: what it's doing, its last run, its
    /// last check that found nothing, and when it next does something
    /// worth saying. Every kind this server runs, and any other with runs
    /// kept, by name.
    pub async fn kind_summaries(&self) -> Result<Vec<KindSummary>, DbError> {
        let now = self.now();
        let db = &self.inner.db;
        let last: HashMap<String, Run> =
            runs::last_of_each_kind(db).await?.into_iter().map(|r| (r.kind.clone(), r)).collect();
        let checks = runs::checks(db).await?;
        let paused: HashSet<String> = store::paused(db).await?.into_iter().collect();
        let failed = store::retrying_kinds(db, now).await?;
        let retrying: HashSet<String> = failed.iter().filter(|(_, delayed)| *delayed).map(|(k, _)| k.clone()).collect();
        // A failed job whose delay is over waits its turn, as the overview
        // counts it.
        let waiting: HashSet<String> =
            store::waiting_counts(db.read(), now).await?.into_iter().map(|c| c.kind).collect();
        let mut last_runs = HashMap::new();
        for s in &self.inner.schedules {
            if let Some(at) = store::last_run(db.read(), &s.name).await? {
                last_runs.insert(s.name.clone(), at);
            }
        }
        let next_times: HashMap<&str, i64> = self.next_times(now).await.into_iter().collect();
        let running: HashSet<String> = self.state().running.values().map(|r| r.kind.clone()).collect();
        let mut kinds: Vec<String> = self.inner.handlers.keys().map(|k| (*k).to_owned()).collect();
        kinds.extend(last.keys().filter(|k| !self.inner.handlers.contains_key(k.as_str())).cloned());
        kinds.sort();
        let mut failing = HashMap::new();
        for kind in self.inner.handlers.keys() {
            if let Some(unread) = self.unread_sources(kind).await? {
                failing.insert(*kind, unread);
            }
        }
        Ok(kinds
            .into_iter()
            .map(|kind| {
                let state = if running.contains(&kind) {
                    KindState::Running
                } else if paused.contains(&kind) {
                    KindState::Paused
                } else if retrying.contains(&kind) {
                    KindState::Retrying
                } else if waiting.contains(&kind) {
                    KindState::Waiting
                } else {
                    KindState::Idle
                };
                let schedules = self.inner.schedules.iter().filter(|s| s.kind == kind);
                let (mut next, mut next_check) = (None::<i64>, None::<i64>);
                for s in schedules {
                    let at = schedule_next(s, &last_runs, now);
                    let slot = if s.check { &mut next_check } else { &mut next };
                    *slot = Some(slot.map_or(at, |t| t.min(at)));
                }
                if let Some(&at) = next_times.get(kind.as_str()) {
                    next = Some(next.map_or(at, |t| t.min(at)));
                }
                KindSummary {
                    last_run: last.get(&kind).cloned(),
                    failing: failing.remove(kind.as_str()),
                    last_checked: checks.get(&kind).copied(),
                    state,
                    next,
                    next_check,
                    kind,
                }
            })
            .collect())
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
                ask_stop(&running.stop, StopWhy::Playback);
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
            if let Some(last) = store::last_run(self.inner.db.read(), &s.name).await? {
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
            ask_stop(&running.stop, StopWhy::Asked);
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
            self.tell(s.kind, &s.subject);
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
                let handler = self.inner.handlers.get(w.kind.as_str());
                candidates.push(Candidate {
                    class: w.class,
                    soon: w.soon,
                    giving_up: w.giving_up,
                    held: w.held,
                    // Giving up only writes: it holds nothing.
                    claims: handler.map(|h| if w.giving_up { Vec::new() } else { h.claims(&w.subject) }),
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
                        ask_stop(&running.stop, StopWhy::Asked);
                    }
                }
                break picked;
            }
        };
        if picked.start.is_empty() {
            return Ok(());
        }

        let ids: Vec<(Uuid, bool)> = picked.start.iter().map(|&i| (waiting[i].id, waiting[i].giving_up)).collect();
        // One cancelled since it was read isn't marked, and isn't started.
        let mut marked: HashMap<Uuid, store::Marked> =
            store::mark_running(&self.inner.db, &ids).await?.into_iter().collect();
        let mut state = self.state();
        for i in picked.start {
            let (job, candidate) = (&waiting[i], &candidates[i]);
            // Cancelled, or changed, since it was read: not marked.
            let Some(marked) = marked.remove(&job.id) else { continue };
            // Cancelled between being marked and now: its row is gone.
            if state.cancelled.remove(&job.id) {
                continue;
            }
            let Some(handler) = self.inner.handlers.get(job.kind.as_str()).cloned() else { continue };
            let stop = Arc::new(AtomicU8::new(0));
            let report = Arc::new(Mutex::new(Report::default()));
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
                // Read now, not when the queue began to look.
                started: self.now(),
                report: report.clone(),
            };
            state.running.insert(job.id, running);
            let cx = JobCx {
                id: job.id,
                subject: job.subject.clone(),
                checkpoint: marked.checkpoint,
                attempts: job.attempts,
                stop,
                report,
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
            let db = self.inner.db.clone();
            tasks.spawn(
                async move {
                    let end = match marked.giving_up {
                        Some((tries, error)) => {
                            let recorded = give_up(&db, handler.as_ref(), &kind, &subject, &error).await;
                            End::GaveUp { tries, error, recorded }
                        }
                        None => {
                            // The handler is called inside, so a panic
                            // before its first await is caught too.
                            let run = async { handler.run(cx).await };
                            End::Ran(
                                AssertUnwindSafe(run)
                                    .catch_unwind()
                                    .await
                                    .unwrap_or_else(|_| Err(JobError::retry("the job panicked"))),
                            )
                        }
                    };
                    Ended { id, kind, subject, attempts, end }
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
        let (running, cancelled) = {
            let mut state = self.state();
            (state.running.remove(&ended.id), state.cancelled.remove(&ended.id))
        };
        self.inner.wake.notify_one();
        let now = self.now();
        let db = &self.inner.db;
        // Whether one failing for good was queued again while it ran, for
        // its record: read again as it's given up on, since it may be
        // queued meanwhile.
        if let Some(running) = running {
            let again = !cancelled
                && ended.failed_for_good()
                && store::again(db, &ended.kind, &ended.subject).await.unwrap_or(false);
            self.record(&ended, &running, cancelled, again, now).await;
        }
        if cancelled {
            // Its row went when it was cancelled; it has stopped running now.
            self.tell(&ended.kind, &ended.subject);
            return;
        }
        let result = match &ended.end {
            End::Ran(result) => result,
            End::GaveUp { recorded: Ok(()), .. } => &Ok(Done::Finished),
            End::GaveUp { tries, error, recorded: Err(why) } => {
                let written =
                    self.give_up_failed(&ended, ended.attempts, tries.saturating_add(1), error, why, now).await;
                return self.written(&ended, written);
            }
        };
        let written = match result {
            Ok(Done::Finished) => store::finished(db, ended.id, now).await,
            Ok(Done::Stopped) => store::stopped(db, ended.id).await,
            Ok(Done::After(delay)) => store::after(db, ended.id, now.saturating_add(ms(*delay)), now, false).await,
            Ok(Done::Held(delay)) => store::after(db, ended.id, now.saturating_add(ms(*delay)), now, true).await,
            Ok(Done::GaveWay(delay)) => store::gave_way(db, ended.id, now.saturating_add(ms(*delay))).await,
            Ok(Done::HeldInClass(delay)) => {
                store::held_in_class(db, ended.id, now.saturating_add(ms(*delay)), now).await
            }
            Err(err) => {
                let attempts = ended.attempts.saturating_add(1);
                if !ended.failed_for_good() {
                    let delay = retry_delay(attempts);
                    tracing::info!(kind = %ended.kind, attempts, "a job failed, and tries again in {} s: {err}", delay.as_secs());
                    store::failed(db, ended.id, attempts, now.saturating_add(ms(delay)), &err.message).await
                } else {
                    tracing::warn!(kind = %ended.kind, attempts, "a job failed for good: {err}");
                    let recorded = match self.inner.handlers.get(ended.kind.as_str()) {
                        Some(handler) => give_up(db, handler.as_ref(), &ended.kind, &ended.subject, &err.message).await,
                        None => Ok(()),
                    };
                    match recorded {
                        // Queued again while it ran: it waits again, as new.
                        Ok(()) => store::finished(db, ended.id, now).await,
                        Err(why) => self.give_up_failed(&ended, attempts, 1, &err.message, &why, now).await,
                    }
                }
            }
        };
        self.written(&ended, written);
    }

    /// Says when a job's end couldn't be written; tells of it when it was.
    fn written(&self, ended: &Ended, written: Result<(), DbError>) {
        match written {
            Ok(()) => self.tell(&ended.kind, &ended.subject),
            // The row stays marked running, so the job runs again at the
            // next start, which does no harm.
            Err(err) => tracing::warn!(kind = %ended.kind, "can't record a job's end: {err}"),
        }
    }

    /// A job's failure couldn't be recorded on its subject, `tries` times:
    /// the job stays, to try again after a wait growing as a failed job's.
    async fn give_up_failed(
        &self,
        ended: &Ended,
        attempts: u32,
        tries: u32,
        error: &str,
        why: &str,
        now: i64,
    ) -> Result<(), DbError> {
        let delay = retry_delay(tries);
        tracing::warn!(
            kind = %ended.kind,
            tries,
            "a job's failure can't be recorded, and is tried again in {} s: {why}",
            delay.as_secs()
        );
        store::give_up_failed(&self.inner.db, ended.id, attempts, tries, error, now.saturating_add(ms(delay)), now)
            .await
    }
}

/// A job failed for good: `handler` records it on its subject
/// ([`Handler::gave_up`]), unless the job was queued again while it ran,
/// when it runs again instead. `Ok` once there's nothing left to record.
async fn give_up(db: &Db, handler: &dyn Handler, kind: &str, subject: &str, error: &str) -> Result<(), String> {
    match store::again(db, kind, subject).await {
        Ok(true) => Ok(()),
        Ok(false) => gave_up(handler, subject, error).await,
        Err(err) => Err(err.to_string()),
    }
}

/// [`Handler::gave_up`], a panic its error.
async fn gave_up(handler: &dyn Handler, subject: &str, error: &str) -> Result<(), String> {
    AssertUnwindSafe(handler.gave_up(subject, error))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| Err("giving up panicked".to_owned()))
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

/// Why a run's items can't be tried again.
#[derive(Debug, thiserror::Error)]
pub enum RetryError {
    #[error("its kind can't try items again")]
    Not,
    #[error("the database: {0}")]
    Db(#[from] DbError),
    #[error("{0}")]
    Handler(String),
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
    /// When it started (milliseconds since 1970).
    pub started: i64,
    /// Items it has done, and that failed, so far.
    pub done: u64,
    pub failed: u64,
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

/// One of the scheduler's next runs, or a kind's own next time
/// ([`Handler::next_time`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coming {
    pub name: String,
    pub kind: &'static str,
    pub subject: String,
    /// When (milliseconds since 1970).
    pub at: i64,
    /// A frequent check ([`Schedule::check`]), not something worth saying.
    pub check: bool,
}

/// A schedule's next run at `now`, from its last runs: a minute after
/// start for one never made, never before now.
fn schedule_next(s: &Schedule, last_runs: &HashMap<String, i64>, now: i64) -> i64 {
    let missed = now.saturating_add(ms(MISSED_RUN_DELAY));
    last_runs.get(&s.name).map_or(missed, |last| last.saturating_add(ms(s.every)).max(now))
}

/// What a kind is doing, as Tasks sums it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindState {
    /// A job of it runs.
    Running,
    /// Someone paused it.
    Paused,
    /// A job of it waits out a failure.
    Retrying,
    /// Jobs of it wait their turn, or a later time.
    Waiting,
    /// Nothing of it is in the queue.
    Idle,
}

/// A kind, as Tasks sums it up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindSummary {
    pub kind: String,
    pub state: KindState,
    /// Its last run kept.
    pub last_run: Option<Run>,
    /// The last run of each of its sources that couldn't be read, the
    /// latest first ([`Handler::sources`]).
    pub failing: Option<Vec<Failing>>,
    /// Its last check that found nothing to do (milliseconds since 1970).
    pub last_checked: Option<i64>,
    /// When it next does something worth saying: a schedule's run that
    /// isn't a check, or its own next time (quiet hours' start for seek
    /// previews). Its own time due now is said as its next check's, which
    /// does it, unless one of the kind runs now.
    pub next: Option<i64>,
    /// Its next check, where a schedule checks for it.
    pub next_check: Option<i64>,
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
