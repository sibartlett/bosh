//! Recordings (live.md#recordings): rules that record a program, a series,
//! its new episodes or a movie; the schedule they make from the guide,
//! with conflicts worked out ahead; recording through tuning's claim,
//! which comes before every viewer; and the finished file imported as a
//! copy of the program's work, into the rule's library, kept as the rule
//! says.
//!
//! Each rule is a profile's. A member sees and changes only its own
//! profile's rules and recordings, and another's appears to it only as
//! "another recording" in a conflict; administrators see everyone's.
//!
//! Rules want works in automation's sense ([automation.md](../../../../specs/automation.md#wants)):
//! each recording scheduled makes a want of its program's work, which
//! follows its airing: `wanted`, `recording`, then `met` or `missed`.

mod apps;
mod brought;
mod plan;
pub(crate) mod programs;
mod recorder;
mod schedule;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use catalog::Catalog;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast, watch};
use utoipa::ToSchema;
use uuid::Uuid;

pub use apps::{FINISHED_AT_MOST, Finished, ProgramMark, RuleAiring, SCHEDULE_AT_MOST};
pub use brought::{RuleMatch, WantedRule};
pub use plan::{Airing, Capacity, Placed, Wanted, place};
use programs::is_movie_key;
pub use programs::{same_series, title_key};

use crate::tuning::Tuning;
use crate::{Live, LiveError, invalid};

/// The most padding before or after, in seconds: three hours.
pub const PADDING_AT_MOST: u32 = 3 * 3600;
/// The most recordings a "latest n" rule keeps.
pub const KEEP_AT_MOST: u32 = 1000;
/// The most rules a profile has.
pub const RULES_AT_MOST: usize = 1000;
/// Why a rule is refused when its profile has one for the same program or
/// series, on the same channel or any.
pub const RULE_EXISTS: &str = "liveTv.invalid.ruleExists";
/// Why a recording can't be put back while its stop is still finishing,
/// which a moment later it may not be.
pub const STILL_STOPPING: &str = "liveTv.invalid.stillStopping";
/// Why a recording can't be stopped or skipped once it has ended.
pub const RECORDING_ENDED: &str = "liveTv.invalid.recordingEnded";
/// The most recordings an answer lists.
pub const LISTED_AT_MOST: i64 = 500;

/// A page of the recordings that have ended, how many there are in all,
/// and where the next page starts (the last one's start and id), if
/// there's one.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingsPage {
    pub items: Vec<RecordingView>,
    pub total: i64,
    pub next: Option<(i64, Uuid)>,
}
/// How long missed, failed and canceled recordings are listed.
pub const KEPT_FOR: i64 = 30 * 86_400_000;

/// What a rule records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// One program, at the airing it was made from, or another if that
    /// one can't be had.
    Program,
    /// Every episode of a series.
    Series,
    /// A series' episodes the guide marks new.
    New,
    /// A movie, the first time it airs that can be had.
    Movie,
}

impl RuleKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Series => "series",
            Self::New => "new",
            Self::Movie => "movie",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "series" => Self::Series,
            "new" => Self::New,
            "movie" => Self::Movie,
            _ => Self::Program,
        }
    }

    fn is_series(self) -> bool {
        matches!(self, Self::Series | Self::New)
    }
}

/// How soon a schedule that couldn't be worked out is tried again.
const SCHEDULE_AGAIN: Duration = Duration::from_secs(10);

/// How a rule's recordings are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    All,
    /// The latest `keep_latest`, by when they aired.
    Latest,
    /// Each until the rule's profile has watched it.
    Watched,
}

impl Keep {
    fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Latest => "latest",
            Self::Watched => "watched",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "latest" => Self::Latest,
            "watched" => Self::Watched,
            _ => Self::All,
        }
    }
}

/// A rule's priority: the higher gets a connection in a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Lowest,
    Low,
    #[default]
    Normal,
    High,
    Highest,
}

impl Priority {
    fn value(self) -> i64 {
        match self {
            Self::Lowest => -2,
            Self::Low => -1,
            Self::Normal => 0,
            Self::High => 1,
            Self::Highest => 2,
        }
    }

    fn of(value: i64) -> Self {
        match value {
            ..=-2 => Self::Lowest,
            -1 => Self::Low,
            0 => Self::Normal,
            1 => Self::High,
            _ => Self::Highest,
        }
    }
}

/// A recording rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Rule {
    pub id: Uuid,
    /// The profile it's of.
    pub profile: Uuid,
    /// That profile's name: whose it is, to an administrator seeing
    /// everyone's.
    pub profile_name: String,
    /// The library its recordings go into.
    pub library: Uuid,
    /// Whether it records a movie, into a movies library; else into a shows
    /// library. Known still where its library was removed.
    pub movie: bool,
    pub kind: RuleKind,
    /// The program's or series' title, as the guide has it.
    pub title: String,
    /// A series only on this channel; null for any channel.
    pub channel: Option<Uuid>,
    /// That channel's name, or the name it had when it last recorded;
    /// null for any channel.
    pub channel_name: Option<String>,
    /// Seconds recorded before the program starts.
    pub padding_before: u32,
    /// Seconds recorded after it ends.
    pub padding_after: u32,
    pub keep: Keep,
    /// How many `latest` keeps.
    pub keep_latest: Option<u32>,
    pub priority: Priority,
    /// When it was made, in ms since 1970.
    pub created: i64,
    /// When its next recording starts, padding included; null when none
    /// is scheduled.
    pub next: Option<i64>,
    /// Why it records nothing, until it's changed; null while it can
    /// record.
    pub reason: Option<RuleReason>,
}

/// Why a rule records nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleReason {
    /// The library it recorded into was removed: it records again once
    /// it's changed to another.
    LibraryGone,
}

/// A rule to make, from one airing in the guide.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewRule {
    pub kind: RuleKind,
    /// The airing: its channel and its start, in ms since 1970.
    pub channel: Uuid,
    pub start: i64,
    /// The library its recordings go into: a shows library for episodes,
    /// a movies library for movies.
    pub library: Uuid,
    /// A series only on this channel (false: any channel).
    #[serde(default)]
    pub only_this_channel: bool,
    /// Seconds before, 0 to 10,800.
    pub padding_before: Option<u32>,
    /// Seconds after, 0 to 10,800.
    pub padding_after: Option<u32>,
    pub keep: Option<Keep>,
    /// For `latest`: 1 to 1,000.
    pub keep_latest: Option<u32>,
    pub priority: Option<Priority>,
}

/// A change to a rule: what isn't sent stays.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleChange {
    pub library: Option<Uuid>,
    /// A series only on the channel it was made from (false: any).
    pub only_this_channel: Option<bool>,
    pub padding_before: Option<u32>,
    pub padding_after: Option<u32>,
    pub keep: Option<Keep>,
    pub keep_latest: Option<u32>,
    pub priority: Option<Priority>,
}

/// Where a recording is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    /// It will record.
    Scheduled,
    /// It won't get a connection: `conflicts` took them.
    Conflict,
    Recording,
    /// Recorded and imported as a copy of its work.
    Recorded,
    /// Its airing passed without it: `reason` says why.
    Missed,
    /// It recorded nothing, or couldn't be imported.
    Failed,
    /// Taken off the schedule by hand.
    Canceled,
    /// Deleted, by hand or by its rule's keeping: its rule doesn't record
    /// the program again.
    Deleted,
}

impl RecordingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Conflict => "conflict",
            Self::Recording => "recording",
            Self::Recorded => "recorded",
            Self::Missed => "missed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Deleted => "deleted",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "conflict" => Self::Conflict,
            "recording" => Self::Recording,
            "recorded" => Self::Recorded,
            "missed" => Self::Missed,
            "failed" => Self::Failed,
            "canceled" => Self::Canceled,
            "deleted" => Self::Deleted,
            _ => Self::Scheduled,
        }
    }
}

/// A recording that took a connection another needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ConflictView {
    /// The recording; null when it's another profile's and the one asking
    /// isn't an administrator: "another recording".
    pub recording: Option<Uuid>,
    /// Its title, on the same terms.
    pub title: Option<String>,
    /// Its channel, on the same terms.
    pub channel_name: Option<String>,
    /// It's the asking profile's own.
    pub yours: bool,
}

/// The connections reachable at the first instant the airing won't fit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Shortage {
    /// Milliseconds since 1970, including recording padding.
    pub at: i64,
    /// Distinct channels needing a connection in this bottleneck.
    pub required: usize,
    /// Connections shared by those channels, excluding unrelated providers.
    pub available: usize,
}

/// Result of raising the entire rule one step in the current schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PriorityPreview {
    pub priority: Priority,
    pub records: bool,
    /// Newly missed recordings visible to the viewer.
    pub displaced: Vec<String>,
    /// Only the count for other profiles.
    pub anonymous: usize,
}

// Older schedules stored just the array of recording IDs in this JSON column.
#[derive(Default, Serialize, Deserialize)]
struct ConflictInfo {
    ids: Vec<Uuid>,
    shortage: Option<Shortage>,
}

impl ConflictInfo {
    fn read(json: &str) -> Self {
        if json.starts_with('[') {
            Self { ids: serde_json::from_str(json).unwrap_or_default(), shortage: None }
        } else {
            serde_json::from_str(json).unwrap_or_default()
        }
    }
}

/// A recording: scheduled, under way, or what it became.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RecordingView {
    pub id: Uuid,
    /// Its rule; null once the rule is gone.
    pub rule: Option<Uuid>,
    pub profile: Uuid,
    /// That profile's name: whose it is, to an administrator seeing
    /// everyone's.
    pub profile_name: String,
    pub library: Uuid,
    /// The program's work, once known.
    pub work: Option<Uuid>,
    pub channel: Uuid,
    pub channel_name: String,
    /// The program's own times, and those recorded with padding, in ms
    /// since 1970.
    pub program_start: i64,
    pub program_stop: i64,
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub year: Option<i64>,
    pub state: RecordingState,
    /// Why it's in conflict, missed, failed or canceled: `conflict`,
    /// `no_feed`, `not_started`, `no_connection`, `offline`,
    /// `channel_gone`, `folder`, `no_data`, `import`, `stopped`.
    pub reason: Option<String>,
    /// What took its connections, for a conflict or a miss by one.
    pub conflicts: Vec<ConflictView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortage: Option<Shortage>,
    /// On a single recording when the current plan can preview a raise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority_preview: Option<PriorityPreview>,
    /// Another recording records its work, for both.
    pub shares: Option<Uuid>,
    /// The airing it was moved from by a conflict, in ms since 1970.
    pub moved_from: Option<i64>,
    /// Its feed failed for a while: part of the program is missing.
    pub incomplete: bool,
    /// Bytes written.
    pub size: Option<i64>,
    /// The copy it became.
    pub copy: Option<Uuid>,
}

/// Who asks: members see their own profile's, administrators everyone's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asker {
    pub profile: Uuid,
    pub admin: bool,
}

impl Asker {
    fn sees(&self, profile: Uuid) -> bool {
        self.admin || self.profile == profile
    }
}

/// A recording changed, or a schedule: for the event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingChange {
    /// A recording started, ended, or was deleted.
    Changed { recording: Uuid, profile: Uuid, state: RecordingState },
    /// These profiles' schedules changed.
    Schedule { profiles: Vec<Uuid> },
    /// `library` got a folder it hadn't, for a recording imported into it.
    Folder { library: Uuid },
    /// A recording's copy was added to, or removed from, a title these
    /// libraries hold. The scan that follows finds nothing it didn't know.
    Copies { libraries: Vec<Uuid> },
}

/// How often recordings look at the clock, and try again.
#[derive(Debug, Clone, Copy)]
pub struct RecordTimings {
    /// How often due recordings are started.
    pub tick: Duration,
    /// How often a recording under way looks at the clock.
    pub poll: Duration,
    /// How long after its feeds fail a recording tries its channel again.
    pub retry: Duration,
    /// How often the schedule is worked out again, between guide refreshes
    /// and rule changes.
    pub reschedule: Duration,
}

impl Default for RecordTimings {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(1),
            poll: Duration::from_millis(250),
            retry: Duration::from_secs(60),
            reschedule: Duration::from_secs(300),
        }
    }
}

/// Recordings. Cheap to clone.
#[derive(Clone)]
pub struct Recordings(Arc<Inner>);

/// A rule written but not saved: dropped, there's none, and what it
/// replaces stays. It holds the database's one writer and the schedule, so
/// nothing slow is waited for meanwhile.
#[must_use = "a rule is made once it's saved"]
pub struct UnsavedRule<'a> {
    id: Uuid,
    tx: sqlx::Transaction<'static, sqlx::Sqlite>,
    /// The wants of the replaced rules' recordings.
    wants: Vec<Uuid>,
    recordings: &'a Recordings,
    /// The schedule isn't worked out until it's saved.
    planning: tokio::sync::MutexGuard<'a, ()>,
}

impl UnsavedRule<'_> {
    /// The rule's id, once it's saved.
    pub fn id(&self) -> Uuid {
        self.id
    }

    /// The change it's written in, for what's to be saved with it.
    pub fn tx(&mut self) -> &mut sqlx::Transaction<'static, sqlx::Sqlite> {
        &mut self.tx
    }

    /// Saves it. The schedule is worked out again soon after, so once this
    /// answers the rule is made, whatever becomes of that.
    pub async fn save(self) -> Result<Uuid, LiveError> {
        let recordings = self.recordings;
        let id = self.commit().await?;
        recordings.reschedule_soon();
        Ok(id)
    }

    /// [`Self::save`], the schedule the caller's to work out again.
    async fn commit(self) -> Result<Uuid, LiveError> {
        let Self { id, tx, wants, recordings, planning } = self;
        tx.commit().await?;
        drop(planning);
        for want in wants {
            if let Err(err) = recordings.0.catalog.drop_want(want).await {
                tracing::warn!("a replaced rule's want can't be dropped: {err}");
            }
        }
        Ok(id)
    }
}

pub(crate) struct Inner {
    live: Live,
    tuning: Tuning,
    catalog: Catalog,
    seer: Option<limits::Seer>,
    jobs: Option<jobs::Jobs>,
    /// The recordings folder when Settings names none.
    default_folder: PathBuf,
    timings: RecordTimings,
    changes: broadcast::Sender<RecordingChange>,
    /// Recordings under way, by id: how each is to stop.
    running: Mutex<HashMap<Uuid, Arc<AtomicU8>>>,
    /// Recordings being removed: canceled before their want is dropped,
    /// so not put back meanwhile.
    removing: Mutex<HashMap<Uuid, usize>>,
    /// Recordings that had ended (a skip among them) being deleted: not
    /// put back meanwhile, as they're going.
    deleting: Mutex<HashMap<Uuid, usize>>,
    /// One working out of the schedule at a time.
    scheduling: tokio::sync::Mutex<()>,
    preview: Mutex<Option<Arc<schedule::PreviewPlan>>>,
    /// One import names and moves its file at a time.
    importing: tokio::sync::Mutex<()>,
    /// Held by each import while it writes its recording recorded; tests
    /// hold it whole to delete a recording just before.
    final_writes: tokio::sync::RwLock<()>,
    /// The schedule wants working out again.
    dirty: AtomicBool,
    woken: Notify,
    /// When the schedule is next worked out, whatever changes meanwhile, by
    /// the clock's elapsed time.
    schedule_due: Mutex<Option<Duration>>,
    /// The guide refreshes it was worked out after.
    guides_read: std::sync::atomic::AtomicU64,
    /// How many times a recording was recorded or deleted, in all and
    /// by profile.
    generations: Mutex<Generations>,
}

/// How many times a recording was recorded or deleted: `all` counts every
/// one; each profile's entry, and each work's whose copies changed, is
/// what `all` was at its latest. Profiles' stay (one each); works' go
/// after [`CHANGES_KEPT_FOR_MS`] (ms since 1970 when told): a list read
/// before then is out of date by its age anyway.
#[derive(Default)]
struct Generations {
    all: u64,
    of: HashMap<Uuid, u64>,
    works: HashMap<Uuid, (u64, i64)>,
    /// The latest generation among the works' entries gone.
    works_gone: u64,
}

/// How long a profile's or a work's latest change is told, in ms: longer
/// than an app keeps a list of finished recordings.
pub const CHANGES_KEPT_FOR_MS: i64 = 120_000;

/// Where the recordings an asker sees are ([`Recordings::generation`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation {
    /// Moves on when one the asker sees is recorded or deleted.
    pub seen: u64,
    /// Moves on when anyone's is; what [`Recordings::works_changed_after`]
    /// is asked from.
    pub all: u64,
}

/// How a recording under way is to stop.
const GOING: u8 = 0;
/// Canceled: what it wrote goes.
const CANCELED: u8 = 1;
/// The server stops: it's taken up again at the next start.
const PAUSED: u8 = 2;
/// A tick is marking it under way: not yet going.
const STARTING: u8 = 3;
/// It has ended, and what it wrote is being imported: only a delete still
/// cancels it.
const ENDED: u8 = 4;

/// What a stop found.
enum Stopped {
    /// Canceled, and what's left to do. `by_task`: its task, which was
    /// there, drops its file and says so. `rule`: the one that went with it.
    Canceled { canceled: Canceled, by_task: bool, rule: Option<Box<Rule>> },
    /// Its state is another by now: it's to be read again.
    Changed,
    /// It had ended, and stays.
    Ended,
}

/// What a cancel leaves to do, told by the write itself, so nothing read
/// after it can fail.
struct Canceled {
    /// Its want, to drop.
    want: Option<Uuid>,
    /// The file it wrote, if it had one.
    path: Option<String>,
}

/// A one-program or movie rule that goes with its recording's stop.
struct OneOff<'a> {
    rule: Uuid,
    /// Held, so the schedule isn't worked out until its removal is written.
    _planning: tokio::sync::MutexGuard<'a, ()>,
}

impl Recordings {
    /// Recordings through `tuning`, imported into `catalog`; the default
    /// folder `default_folder` (`recordings` in the data folder). `seer`
    /// says which groups each rule's profile sees, `jobs` probes and
    /// matches what's imported.
    pub fn new(
        tuning: Tuning,
        catalog: Catalog,
        seer: Option<limits::Seer>,
        jobs: Option<jobs::Jobs>,
        default_folder: PathBuf,
        timings: RecordTimings,
    ) -> Self {
        let live = tuning.live().clone();
        let _ = live.0.catalog.set(catalog.clone());
        let _ = live.0.recordings_default.set(default_folder.clone());
        Self(Arc::new(Inner {
            live,
            tuning,
            catalog,
            seer,
            jobs,
            default_folder,
            timings,
            changes: broadcast::channel(256).0,
            running: Mutex::new(HashMap::new()),
            removing: Mutex::new(HashMap::new()),
            deleting: Mutex::new(HashMap::new()),
            scheduling: tokio::sync::Mutex::new(()),
            preview: Mutex::new(None),
            importing: tokio::sync::Mutex::new(()),
            final_writes: tokio::sync::RwLock::new(()),
            dirty: AtomicBool::new(true),
            woken: Notify::new(),
            schedule_due: Mutex::new(None),
            guides_read: std::sync::atomic::AtomicU64::new(0),
            generations: Mutex::new(Generations::default()),
        }))
    }

    pub fn live(&self) -> &Live {
        &self.0.live
    }

    /// Where the recordings `asker` sees are: `seen` moves on whenever
    /// one of them is recorded or deleted (for an administrator, anyone's;
    /// for a member, its own profile's), so a list of finished recordings
    /// read before is out of date once it does. A member's list also
    /// depends on which libraries hold its works, which another profile's
    /// recording of the same work changes: [`Self::works_changed_after`]
    /// tells those.
    pub fn generation(&self, asker: &Asker) -> Generation {
        let generations = self.0.generations.lock().unwrap_or_else(PoisonError::into_inner);
        let all = generations.all;
        let seen = if asker.admin { all } else { generations.of.get(&asker.profile).copied().unwrap_or(0) };
        Generation { seen, all }
    }

    /// The works whose recorded copies came or went since the generation
    /// `all` was read; `None` when that was too long ago to tell
    /// ([`CHANGES_KEPT_FOR_MS`]): any may have.
    pub fn works_changed_after(&self, all: u64) -> Option<Vec<Uuid>> {
        let generations = self.0.generations.lock().unwrap_or_else(PoisonError::into_inner);
        if generations.works_gone > all {
            return None;
        }
        Some(generations.works.iter().filter(|(_, (g, _))| *g > all).map(|(w, _)| *w).collect())
    }

    /// Holds every import just before it writes its recording recorded
    /// with its copy, its file moved, until the guard is dropped.
    #[cfg(feature = "test-util")]
    pub async fn hold_final_writes(&self) -> tokio::sync::RwLockWriteGuard<'_, ()> {
        self.0.final_writes.write().await
    }

    /// Changes to recordings and schedules, for the event stream.
    pub fn changes(&self) -> broadcast::Receiver<RecordingChange> {
        self.0.changes.subscribe()
    }

    /// The folder recordings are written to now.
    pub async fn folder(&self) -> Result<PathBuf, LiveError> {
        self.0.folder().await
    }

    /// Asks for the schedule to be worked out again soon: the guide or a
    /// rule changed.
    pub fn reschedule_soon(&self) {
        self.0.dirty.store(true, Ordering::SeqCst);
        self.0.woken.notify_one();
    }

    /// `library` was removed: what was to be recorded into it goes from the
    /// schedule, and the profiles whose rules did are told, though nothing
    /// was to come: their rules say so.
    pub async fn library_removed(&self, library: Uuid) {
        let profiles = sqlx::query_scalar!(
            r#"SELECT DISTINCT profile_id AS "p: Uuid" FROM live_rules WHERE library_id = ?1"#,
            library
        )
        .fetch_all(self.0.live.0.db.read())
        .await
        .unwrap_or_else(|err| {
            tracing::warn!("whose rules a removed library leaves can't be read: {err}");
            self.reschedule_soon();
            Vec::new()
        });
        if !profiles.is_empty() {
            self.schedule_or_soon("a library was removed").await;
            let _ = self.0.changes.send(RecordingChange::Schedule { profiles });
        }
    }

    /// Rules `asker` sees: its own, or everyone's for an administrator.
    pub async fn rules(&self, asker: &Asker) -> Result<Vec<Rule>, LiveError> {
        self.rules_of(asker, None).await
    }

    /// The rules `asker` sees, or only `only` among them.
    async fn rules_of(&self, asker: &Asker, only: Option<Uuid>) -> Result<Vec<Rule>, LiveError> {
        let mut read = self.0.live.0.db.read().acquire().await?;
        let mut rules = Self::rules_in(&mut read, asker, only).await?;
        drop(read);
        if rules.is_empty() {
            return Ok(rules);
        }
        // A rule whose library went records nothing, and says so: the
        // libraries read once; where they can't be, none is said gone.
        match self.0.catalog.libraries().await {
            Ok(libraries) => {
                let libraries: HashMap<Uuid, String> = libraries.into_iter().map(|l| (l.id, l.kind)).collect();
                for rule in &mut rules {
                    match libraries.get(&rule.library) {
                        // As it was checked to be when it was made.
                        Some(kind) => rule.movie = kind == "movies",
                        None => rule.reason = Some(RuleReason::LibraryGone),
                    }
                }
            }
            Err(err) => tracing::warn!("the libraries can't be read for the rules' own: {err}"),
        }
        Ok(rules)
    }

    /// [`Recordings::rules_of`], read through `read`: a library that went
    /// isn't said, and whether it records a movie goes by its program.
    async fn rules_in(
        read: &mut sqlx::SqliteConnection,
        asker: &Asker,
        only: Option<Uuid>,
    ) -> Result<Vec<Rule>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT r.id AS "id: Uuid", r.profile_id AS "profile: Uuid", p.name AS profile_name,
                      r.library_id AS "library: Uuid", r.kind, r.program_key,
                      r.title, r.only_channel AS "only_channel: Uuid", r.padding_before, r.padding_after, r.keep,
                      r.keep_count, r.priority, r.created,
                      COALESCE((SELECT CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END FROM live_channels c WHERE c.id = r.only_channel),
                               (SELECT x.channel_name FROM live_recordings x WHERE x.rule_id = r.id
                                AND x.channel_id = r.only_channel AND x.state NOT IN ('scheduled', 'conflict')
                                ORDER BY x.start DESC LIMIT 1)) AS channel_name,
                      (SELECT MIN(x.start) FROM live_recordings x WHERE x.rule_id = r.id
                           AND x.state IN ('scheduled', 'recording')) AS "next: i64"
               FROM live_rules r JOIN profiles p ON p.id = r.profile_id
               WHERE (?1 OR r.profile_id = ?2) AND (?3 IS NULL OR r.id = ?3)
               ORDER BY r.created"#,
            asker.admin,
            asker.profile,
            only
        )
        .fetch_all(read)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Rule {
                reason: None,
                id: r.id,
                profile: r.profile,
                profile_name: r.profile_name,
                library: r.library,
                movie: r.kind == RuleKind::Movie.as_str() || r.program_key.as_deref().is_some_and(is_movie_key),
                kind: RuleKind::parse(&r.kind),
                title: r.title,
                channel_name: r.only_channel.and(r.channel_name),
                channel: r.only_channel,
                padding_before: seconds(r.padding_before),
                padding_after: seconds(r.padding_after),
                keep: Keep::parse(&r.keep),
                keep_latest: r.keep_count.and_then(|n| u32::try_from(n).ok()),
                priority: Priority::of(r.priority),
                created: r.created,
                next: r.next,
            })
            .collect())
    }

    pub async fn rule(&self, asker: &Asker, id: Uuid) -> Result<Rule, LiveError> {
        self.rules_of(asker, Some(id)).await?.into_iter().next().ok_or(LiveError::NotFound("rule"))
    }

    /// [`Recordings::rule`], read through `read`, as [`Recordings::rules_in`]
    /// does.
    async fn rule_in(read: &mut sqlx::SqliteConnection, asker: &Asker, id: Uuid) -> Result<Rule, LiveError> {
        Self::rules_in(read, asker, Some(id)).await?.pop().ok_or(LiveError::NotFound("rule"))
    }

    /// The answer to a change that wrote `saved`: the rule as it's read
    /// now, with what's scheduled next. Its change is saved, so where it
    /// can't be read it's as it was written, never an error.
    async fn rule_after(&self, asker: &Asker, saved: Rule) -> Rule {
        self.rule(asker, saved.id).await.unwrap_or_else(|err| {
            tracing::warn!("a rule that's saved can't be read again: {err}");
            saved
        })
    }

    /// Makes a rule from an airing in the guide, for `asker`'s profile,
    /// recording into `new.library` (which the caller has checked the
    /// profile sees), then works the schedule out again.
    pub async fn add_rule(&self, asker: &Asker, new: NewRule) -> Result<Rule, LiveError> {
        self.add_rule_replacing(asker, new, &[]).await
    }

    /// [`Recordings::add_rule`], but a spent rule for the program isn't
    /// taken up: refused as any rule the profile has. For rules brought
    /// from elsewhere, which change none of the profile's own. It isn't
    /// saved until the caller says so ([`UnsavedRule::save`]), having
    /// written where it came from in the same change.
    pub async fn add_new_rule(&self, asker: &Asker, new: NewRule) -> Result<UnsavedRule<'_>, LiveError> {
        self.add(asker, new, &[], false).await
    }

    /// [`Recordings::add_rule`], removing `replacing` (rules of `asker`'s
    /// profile for the same program, as [`Recordings::remove_rule`] does)
    /// in the same write: a new rule that's refused leaves them as they
    /// were. Where the profile has a one-program rule for the program with
    /// nothing left to record ([`Recordings::spent`]), that rule takes up
    /// this airing, a repeat, with the settings asked for, and is the one
    /// answered.
    pub async fn add_rule_replacing(&self, asker: &Asker, new: NewRule, replacing: &[Uuid]) -> Result<Rule, LiveError> {
        let mut unsaved = self.add(asker, new, replacing, true).await?;
        let id = unsaved.id;
        let saved = Self::rule_in(&mut unsaved.tx, asker, id).await?;
        unsaved.commit().await?;
        self.schedule_or_soon("a rule was made").await;
        Ok(self.rule_after(asker, saved).await)
    }

    /// Works the schedule out after a change that's saved whether it can be
    /// or not (`after` says which): where it can't now, it's tried again at
    /// the next tick, then every [`SCHEDULE_AGAIN`], and this answers
    /// `false`.
    async fn schedule_or_soon(&self, after: &str) -> bool {
        let Err(err) = self.schedule().await else { return true };
        tracing::warn!("the schedule can't be worked out after {after}: {err}");
        self.reschedule_soon();
        false
    }

    /// Writes a rule, and drops those it replaces: the one it made or took
    /// up, once saved. The schedule is the caller's to work out again.
    async fn add(
        &self,
        asker: &Asker,
        new: NewRule,
        replacing: &[Uuid],
        pick_up: bool,
    ) -> Result<UnsavedRule<'_>, LiveError> {
        let inner = &self.0;
        check_padding(new.padding_before, new.padding_after)?;
        let keep = new.keep.unwrap_or(Keep::All);
        let keep_latest = check_keep(keep, new.keep_latest)?;
        let airing = inner.airing(new.channel, new.start).await?.ok_or(LiveError::NotFound("program"))?;
        let movie = airing.is_movie();
        match new.kind {
            RuleKind::Movie if !movie => return Err(invalid("kind", "liveTv.invalid.notAMovie")),
            RuleKind::Series | RuleKind::New if movie => return Err(invalid("kind", "liveTv.invalid.notASeries")),
            _ => {}
        }
        inner.check_library(new.library, movie).await?;
        let id = inner.live.0.context.new_id();
        let now = inner.live.now();
        let kind = new.kind.as_str();
        let series_id = if new.kind.is_series() { airing.series_id.clone().filter(|s| !s.is_empty()) } else { None };
        let program_key = (!new.kind.is_series()).then(|| airing.program_key());
        let key = rule_key(new.kind, series_id.as_deref(), &airing.title, program_key.as_deref());
        let only = (new.kind.is_series() && new.only_this_channel).then_some(new.channel);
        let before = i64::from(new.padding_before.unwrap_or(0)) * 1000;
        let after = i64::from(new.padding_after.unwrap_or(0)) * 1000;
        let keep_s = keep.as_str();
        let keep_count = keep_latest.map(i64::from);
        let priority = new.priority.unwrap_or_default().value();
        // Not while the schedule is worked out, which may be making the
        // replaced rules' recordings' wants, or the recording a rule taken
        // up would otherwise be found without.
        let planning = inner.scheduling.lock().await;
        let mut wants: Vec<Uuid> = Vec::new();
        let mut tx = inner.live.0.db.write().await?;
        // Read once the write is held, as remove_rule does.
        let stopping = inner.under_way_json();
        for &old in replacing {
            let theirs = sqlx::query_scalar!(
                r#"SELECT 1 AS "one!: i64" FROM live_rules WHERE id = ?1 AND profile_id = ?2"#,
                old,
                asker.profile
            )
            .fetch_optional(&mut *tx)
            .await?;
            if theirs.is_none() {
                continue;
            }
            wants.extend(
                sqlx::query_scalar!(
                    r#"SELECT want_id AS "w: Uuid" FROM live_recordings
                       WHERE rule_id = ?1 AND state IN ('scheduled', 'conflict')"#,
                    old
                )
                .fetch_all(&mut *tx)
                .await?
                .into_iter()
                .flatten(),
            );
            sqlx::query!(
                "DELETE FROM live_recordings
                 WHERE rule_id = ?1 AND state IN ('scheduled', 'conflict', 'deleted', 'canceled')
                     AND id NOT IN (SELECT unhex(value) FROM json_each(?2))",
                old,
                stopping
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("DELETE FROM live_rules WHERE id = ?1", old).execute(&mut *tx).await?;
        }
        // The profile's rule for the same program or series, on the same
        // channel or any, is the one it has.
        let made = sqlx::query!(
            "INSERT INTO live_rules (id, profile_id, library_id, kind, title, series_id, rule_key, program_key,
                 channel_id, start, only_channel, padding_before, padding_after, keep, keep_count, priority, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT DO NOTHING",
            id,
            asker.profile,
            new.library,
            kind,
            airing.title,
            series_id,
            key,
            program_key,
            new.channel,
            new.start,
            only,
            before,
            after,
            keep_s,
            keep_count,
            priority,
            now
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let id = if made > 0 {
            // At most so many a profile, but those this replaced.
            let count = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "n!: i64" FROM live_rules WHERE profile_id = ?1"#,
                asker.profile
            )
            .fetch_one(&mut *tx)
            .await?;
            if usize::try_from(count).unwrap_or(usize::MAX) > RULES_AT_MOST {
                return Err(invalid("kind", "liveTv.invalid.tooManyRules"));
            }
            id
        } else {
            // The profile's one-program rule with nothing left to record
            // takes up this airing (a repeat), with the settings asked for:
            // what it finished before no longer counts. As
            // `Recordings::spent` asks, in the same write.
            let picked = if pick_up && new.kind == RuleKind::Program {
                sqlx::query_scalar!(
                    r#"UPDATE live_rules SET channel_id = ?4, start = ?5, picked_up = ?6, title = ?7,
                           library_id = ?8, padding_before = ?9, padding_after = ?10, keep = ?11,
                           keep_count = ?12, priority = ?13
                       WHERE profile_id = ?1 AND rule_key = ?2 AND only_channel IS ?3 AND kind = 'program'
                         AND NOT EXISTS (SELECT 1 FROM live_recordings r WHERE r.rule_id = live_rules.id
                                         AND r.state IN ('scheduled', 'conflict', 'recording'))
                       RETURNING id AS "id: Uuid""#,
                    asker.profile,
                    key,
                    only,
                    new.channel,
                    new.start,
                    now,
                    airing.title,
                    new.library,
                    before,
                    after,
                    keep_s,
                    keep_count,
                    priority
                )
                .fetch_optional(&mut *tx)
                .await?
            } else {
                None
            };
            // Else, nothing replaced either: the write is dropped whole.
            picked.ok_or_else(|| invalid("kind", RULE_EXISTS))?
        };
        Ok(UnsavedRule { id, tx, wants, recordings: self, planning })
    }

    /// The rule of `profile` for what a rule of `kind`, made from the
    /// airing at `start` on `channel`, would record (on that channel only,
    /// for a series with `only_this_channel`): the one that new rule would
    /// be refused for, or taken up by where it's spent
    /// ([`Recordings::spent`]). `None` when it has none, or the guide has no such
    /// airing.
    pub async fn rule_like(
        &self,
        profile: Uuid,
        kind: RuleKind,
        (channel, start): (Uuid, i64),
        only_this_channel: bool,
    ) -> Result<Option<Uuid>, LiveError> {
        let inner = &self.0;
        let Some(airing) = inner.airing(channel, start).await? else { return Ok(None) };
        let series_id = if kind.is_series() { airing.series_id.clone().filter(|s| !s.is_empty()) } else { None };
        let program_key = (!kind.is_series()).then(|| airing.program_key());
        let key = rule_key(kind, series_id.as_deref(), &airing.title, program_key.as_deref());
        let only = (kind.is_series() && only_this_channel).then_some(channel);
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id: Uuid" FROM live_rules
               WHERE profile_id = ?1 AND rule_key = ?2 AND only_channel IS ?3"#,
            profile,
            key,
            only
        )
        .fetch_optional(inner.live.0.db.read())
        .await?)
    }

    /// Changes a rule `asker` sees, then works the schedule out again.
    pub async fn change_rule(&self, asker: &Asker, id: Uuid, change: RuleChange) -> Result<Rule, LiveError> {
        let inner = &self.0;
        let rule = self.rule(asker, id).await?;
        check_padding(change.padding_before, change.padding_after)?;
        if let Some(library) = change.library {
            inner.check_library(library, rule.movie).await?;
        }
        let before = change.padding_before.map(|s| i64::from(s) * 1000);
        let after = change.padding_after.map(|s| i64::from(s) * 1000);
        let priority = change.priority.map(Priority::value);
        let mut tx = inner.live.0.db.write().await?;
        // What isn't asked for stays as it is now, whoever changed it since
        // it was shown.
        let rule = Self::rule_in(&mut tx, asker, id).await?;
        let keep = change.keep.unwrap_or(rule.keep);
        let keep_latest = check_keep(keep, change.keep_latest.or(rule.keep_latest))?;
        let keep_s = keep.as_str();
        let keep_count = keep_latest.map(i64::from);
        // A series only on the channel it was made from, or on any.
        let only: Option<Option<Uuid>> = match change.only_this_channel {
            Some(true) if rule.kind.is_series() => Some(
                sqlx::query_scalar!(r#"SELECT channel_id AS "c: Uuid" FROM live_rules WHERE id = ?1"#, id)
                    .fetch_one(&mut *tx)
                    .await?,
            ),
            Some(_) => Some(None),
            None => None,
        };
        let only_set = only.is_some();
        let only_id = only.flatten();
        // Not onto another of its profile's rules: a series on any channel
        // and on one are two.
        let changed = sqlx::query!(
            "UPDATE OR IGNORE live_rules SET
                 library_id = COALESCE(?2, library_id),
                 only_channel = CASE WHEN ?3 THEN ?4 ELSE only_channel END,
                 padding_before = COALESCE(?5, padding_before),
                 padding_after = COALESCE(?6, padding_after),
                 keep = ?7, keep_count = ?8,
                 priority = COALESCE(?9, priority)
             WHERE id = ?1",
            id,
            change.library,
            only_set,
            only_id,
            before,
            after,
            keep_s,
            keep_count,
            priority
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 0 {
            return Err(invalid("only_this_channel", RULE_EXISTS));
        }
        // What's scheduled goes into the library it now names.
        if let Some(library) = change.library {
            sqlx::query!(
                "UPDATE live_recordings SET library_id = ?2 WHERE rule_id = ?1 AND state IN ('scheduled', 'conflict')",
                id,
                library
            )
            .execute(&mut *tx)
            .await?;
        }
        let saved = Self::rule_in(&mut tx, asker, id).await?;
        tx.commit().await?;
        self.schedule_or_soon("a rule was changed").await;
        if keep != rule.keep || keep_latest != rule.keep_latest {
            // Tried again at the next round.
            if let Err(err) = inner.keep(id).await {
                tracing::warn!("what a changed rule no longer keeps can't be deleted: {err}");
            }
        }
        Ok(self.rule_after(asker, saved).await)
    }

    /// Removes a rule `asker` sees: what it scheduled goes with it; what
    /// it recorded, and what records now, stays.
    pub async fn remove_rule(&self, asker: &Asker, id: Uuid) -> Result<(), LiveError> {
        let inner = &self.0;
        self.rule(asker, id).await?;
        // Not while the schedule is worked out, which may be making its
        // recordings' wants.
        let planning = inner.scheduling.lock().await;
        let mut tx = inner.live.0.db.write().await?;
        let wants = inner.write_rule_gone(&mut tx, id, None).await?;
        tx.commit().await?;
        drop(planning);
        inner.rule_gone(Some(wants)).await;
        self.schedule_or_soon("a rule was removed").await;
        Ok(())
    }

    /// The schedule `asker` sees, from `from` to `to` (ms since 1970):
    /// what will record, what records now, and what's in conflict.
    pub async fn schedule_of(&self, asker: &Asker, from: i64, to: i64) -> Result<Vec<RecordingView>, LiveError> {
        if to <= from {
            return Err(invalid("to", "liveTv.invalid.window"));
        }
        let ids = sqlx::query_scalar!(
            r#"SELECT id AS "id: Uuid" FROM live_recordings
               WHERE state IN ('scheduled', 'conflict', 'recording') AND stop > ?1 AND start < ?2
                 AND (?3 OR profile_id = ?4)
               ORDER BY start, id LIMIT ?5"#,
            from,
            to,
            asker.admin,
            asker.profile,
            LISTED_AT_MOST
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        self.0.views(asker, &ids).await
    }

    /// The recordings `asker` sees that have ended: recorded, missed and
    /// failed, the latest first; the first [`LISTED_AT_MOST`].
    pub async fn recordings(&self, asker: &Asker) -> Result<Vec<RecordingView>, LiveError> {
        Ok(self.recordings_after(asker, None, LISTED_AT_MOST).await?.items)
    }

    /// [`Recordings::recordings`] a page at a time, by keyset
    /// (api.md#listings): at most `limit` after `after` (a recording's
    /// start and id), and how many there are in all.
    pub async fn recordings_after(
        &self,
        asker: &Asker,
        after: Option<(i64, Uuid)>,
        limit: i64,
    ) -> Result<RecordingsPage, LiveError> {
        let (after_start, after_id) = (after.map(|a| a.0), after.map(|a| a.1));
        // The page and its count as one moment.
        let mut read = self.0.live.0.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", start FROM live_recordings
               WHERE state IN ('recorded', 'missed', 'failed') AND (?1 OR profile_id = ?2)
                 AND (?4 IS NULL OR (start, id) < (?3, ?4))
               ORDER BY start DESC, id DESC LIMIT ?5"#,
            asker.admin,
            asker.profile,
            after_start,
            after_id,
            limit.saturating_add(1)
        )
        .fetch_all(&mut *read)
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM live_recordings
               WHERE state IN ('recorded', 'missed', 'failed') AND (?1 OR profile_id = ?2)"#,
            asker.admin,
            asker.profile
        )
        .fetch_one(&mut *read)
        .await?;
        let wanted = usize::try_from(limit).unwrap_or(0);
        let next = rows.get(wanted).and(rows.get(wanted.saturating_sub(1))).map(|r| (r.start, r.id));
        let ids: Vec<Uuid> = rows.into_iter().take(wanted).map(|r| r.id).collect();
        // Through the same reader: one moment, and one connection held.
        let items = Inner::views_in(&mut read, asker, &ids).await?;
        read.commit().await?;
        Ok(RecordingsPage { items, total, next })
    }

    pub async fn recording(&self, asker: &Asker, id: Uuid) -> Result<RecordingView, LiveError> {
        let views = self.0.views(asker, &[id]).await?;
        views.into_iter().next().filter(|v| v.state != RecordingState::Deleted).ok_or(LiveError::NotFound("recording"))
    }

    /// Only the detail page requests a simulation. Listing a schedule or
    /// changing a rule never causes a replan per conflicting recording.
    pub async fn recording_detail(&self, asker: &Asker, id: Uuid) -> Result<RecordingView, LiveError> {
        let mut view = self.recording(asker, id).await?;
        if view.state == RecordingState::Conflict && view.reason.as_deref() == Some("conflict") {
            let plan = self.0.preview.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(plan) = plan {
                let asker = *asker;
                let rule = view.rule;
                let start = view.start;
                view.priority_preview =
                    tokio::task::spawn_blocking(move || plan.preview(asker, id, rule, start)).await.ok().flatten();
            }
        }
        Ok(view)
    }

    /// Deletes a recording `asker` sees, whatever became of it: one that
    /// hasn't ended as [`Recordings::stop_recording`] does, one recorded
    /// with its file and its copy. Its rule stays, and doesn't record the
    /// program again.
    pub async fn remove_recording(&self, asker: &Asker, id: Uuid) -> Result<(), LiveError> {
        let _removing = Removing::new(&self.0.removing, id);
        self.remove_now(asker, id, true).await.map(drop)
    }

    /// Stops or skips a recording `asker` sees: one scheduled is taken off
    /// the schedule, one under way is stopped and what it wrote goes. Its
    /// rule doesn't record the program again: one for one program or movie
    /// goes too, in the same write, as [`Recordings::remove_rule`] removes
    /// it. One that has ended is refused ([`RECORDING_ENDED`]) and stays
    /// whole, with its rule, whenever it ended: whoever stops it saw it
    /// recording. One stopped already stays so. Answers the rule that went,
    /// so it can be made again.
    pub async fn stop_recording(&self, asker: &Asker, id: Uuid) -> Result<Option<Rule>, LiveError> {
        let _removing = Removing::new(&self.0.removing, id);
        self.remove_now(asker, id, false).await
    }

    /// `ended`: one that has ended goes too, rather than being refused.
    async fn remove_now(&self, asker: &Asker, id: Uuid, ended: bool) -> Result<Option<Rule>, LiveError> {
        let view = self.recording(asker, id).await?;
        let inner = &self.0;
        if !ended {
            match view.state {
                RecordingState::Canceled => return Ok(None),
                RecordingState::Scheduled | RecordingState::Conflict | RecordingState::Recording
                    if view.stop > inner.live.now() => {}
                _ => return Err(invalid("id", RECORDING_ENDED)),
            }
        }
        match view.state {
            RecordingState::Scheduled | RecordingState::Conflict => {
                let (want, rule) = match inner.cancel_waiting(asker, id, ended).await? {
                    Stopped::Canceled { canceled, rule, .. } => (canceled.want, rule),
                    // It started meanwhile: then it's stopped as one under
                    // way.
                    Stopped::Changed => return Box::pin(self.remove_now(asker, id, ended)).await,
                    Stopped::Ended => return Err(invalid("id", RECORDING_ENDED)),
                };
                if let Some(want) = want {
                    let _ = inner.catalog.drop_want(want).await;
                }
                inner.changed(id, view.profile, RecordingState::Canceled);
                self.schedule_or_soon("a recording was skipped").await;
                Ok(rule.map(|rule| *rule))
            }
            RecordingState::Recording => {
                let (canceled, by_task, rule) = match inner.stop_under_way(asker, id, ended).await? {
                    Stopped::Canceled { canceled, by_task, rule } => (canceled, by_task, rule),
                    // It ended first, or another stopped it.
                    Stopped::Changed => return Box::pin(self.remove_now(asker, id, ended)).await,
                    Stopped::Ended => return Err(invalid("id", RECORDING_ENDED)),
                };
                // Its want goes now: its rule may go before its task stops.
                if let Some(want) = canceled.want {
                    let _ = inner.catalog.drop_want(want).await;
                }
                // Paused by a stop, its task gone: what it wrote goes.
                if !by_task {
                    if let Some(path) = canceled.path {
                        let _ = tokio::fs::remove_file(path).await;
                    }
                    inner.changed(id, view.profile, RecordingState::Canceled);
                    self.reschedule_soon();
                }
                Ok(rule.map(|rule| *rule))
            }
            _ => {
                let _deleting = Removing::new(&inner.deleting, id);
                inner.delete_recorded(id).await?;
                Ok(None)
            }
        }
    }

    /// Undoes a skip or a stop: a recording `asker` sees, taken off the
    /// schedule or stopped ([`Recordings::stop_recording`]), is forgotten,
    /// so its rule may record the program again, and the schedule is worked
    /// out again. Only one canceled, whose rule is still there, whose
    /// program hasn't ended, and whose stop has finished (its want dropped).
    /// Answers the recording the schedule has for the program now, if it
    /// put one back (a stopped one records the rest); `None` when it didn't,
    /// when it can't be read again, or when the schedule couldn't be worked
    /// out now and waits for the next tick: the schedule's change event says
    /// when it's back.
    pub async fn restore_recording(&self, asker: &Asker, id: Uuid) -> Result<Option<RecordingView>, LiveError> {
        let view = self.recording(asker, id).await?;
        let not_skipped = || invalid("id", "liveTv.invalid.notSkipped");
        let inner = &self.0;
        if view.state != RecordingState::Canceled {
            return Err(not_skipped());
        }
        // Being deleted: it's going, not to be put back.
        if inner.deleting.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&id) {
            return Err(LiveError::NotFound("recording"));
        }
        // Its stop is still finishing: its want isn't dropped yet.
        let stopping = inner.running.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&id)
            || inner.removing.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&id);
        if stopping {
            return Err(invalid("id", STILL_STOPPING));
        }
        // After a stop still finishing, so that's said whenever it is.
        if view.program_stop <= inner.live.now() {
            return Err(not_skipped());
        }
        let Some(rule) = view.rule else { return Err(not_skipped()) };
        let Some(key) = sqlx::query_scalar!("SELECT program_key FROM live_recordings WHERE id = ?1", id)
            .fetch_optional(inner.live.0.db.read())
            .await?
        else {
            return Err(not_skipped());
        };
        let mut tx = inner.live.0.db.write().await?;
        let gone = sqlx::query!("DELETE FROM live_recordings WHERE id = ?1 AND state = 'canceled'", id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        if gone == 0 {
            return Err(not_skipped());
        }
        inner.changed(id, view.profile, RecordingState::Deleted);
        if !self.schedule_or_soon("a recording was put back").await {
            return Ok(None);
        }
        let again = async {
            let again = sqlx::query_scalar!(
                r#"SELECT id AS "id: Uuid" FROM live_recordings
               WHERE rule_id = ?1 AND program_key = ?2 AND state IN ('scheduled', 'conflict', 'recording')
               ORDER BY start LIMIT 1"#,
                rule,
                key
            )
            .fetch_optional(inner.live.0.db.read())
            .await?;
            inner.views(asker, again.as_slice()).await
        };
        // It's put back, whether or not it can be read again.
        Ok(again.await.map(|views| views.into_iter().next()).unwrap_or_else(|err| {
            tracing::warn!("a recording that's put back can't be read again: {err}");
            None
        }))
    }

    /// Works the schedule out again now, to the end even if what asked
    /// for it stops waiting (a request's time limit).
    pub async fn schedule(&self) -> Result<(), LiveError> {
        let this = self.clone();
        tokio::spawn(async move {
            this.0.dirty.store(false, Ordering::SeqCst);
            let result = this.0.plan().await;
            // One that failed is soon tried again, but not at every tick:
            // what's scheduled already has to start meanwhile.
            let every = this.0.timings.reschedule;
            let wait = if result.is_ok() { every } else { every.min(SCHEDULE_AGAIN) };
            *this.0.schedule_due.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(this.0.live.0.context.clock().elapsed() + wait);
            result
        })
        .await
        .unwrap_or_else(|err| Err(LiveError::Provider(format!("the schedule stopped: {err}"))))
    }

    /// One round: the schedule worked out again when it's due, recordings
    /// whose time came started, airings that passed without theirs marked
    /// missed, and old ones forgotten. [`Recordings::run`] does it every
    /// [`RecordTimings::tick`]; tests call it with their clock moved on.
    pub async fn tick(&self) -> Result<(), LiveError> {
        let inner = &self.0;
        let elapsed = inner.live.0.context.clock().elapsed();
        let due = inner.schedule_due.lock().unwrap_or_else(PoisonError::into_inner).is_none_or(|due| elapsed >= due);
        // A guide read again shows what's new, and what moved.
        let read = inner.live.0.guides_read.load(Ordering::SeqCst);
        let guides = inner.guides_read.swap(read, Ordering::SeqCst) != read;
        if due || guides || inner.dirty.load(Ordering::SeqCst) {
            self.schedule().await?;
        }
        if due {
            inner.keep_every().await?;
        }
        inner.pass_missed().await?;
        if due {
            inner.forget_old().await?;
        }
        self.start_due().await?;
        Ok(())
    }

    /// Recordings under way now.
    pub fn under_way(&self) -> usize {
        self.0.running.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Ticks until `stopping`; then stops what records, to be taken up
    /// again at the next start.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let mut tick = tokio::time::interval(self.0.timings.tick);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                () = self.0.woken.notified() => {}
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
            if let Err(err) = self.tick().await {
                tracing::warn!("recordings can't be looked over: {err}");
            }
        }
        self.pause_all().await;
    }

    /// Stops every recording under way, leaving each to be taken up again.
    pub async fn pause_all(&self) {
        let stops: Vec<Arc<AtomicU8>> =
            self.0.running.lock().unwrap_or_else(PoisonError::into_inner).values().cloned().collect();
        // One being deleted stays deleted: its task drops its file.
        for stop in &stops {
            let _ = stop.compare_exchange(GOING, PAUSED, Ordering::SeqCst, Ordering::SeqCst);
        }
        // Each lets go within a poll.
        for _ in 0..200 {
            if self.under_way() == 0 {
                break;
            }
            tokio::time::sleep(self.0.timings.poll).await;
        }
    }
}

/// What a rule records, as a profile has it once (with the channel a
/// series is only on): one program or movie by its key, whatever its kind;
/// a series, or its new episodes, by the guide's series id, else by its
/// title (ASCII's case aside, as the schedule compares titles).
fn rule_key(kind: RuleKind, series_id: Option<&str>, title: &str, program_key: Option<&str>) -> String {
    if kind.is_series() {
        match series_id.filter(|s| !s.is_empty()) {
            Some(series) => format!("{}:id:{series}", kind.as_str()),
            None => format!("{}:t:{}", kind.as_str(), title.to_ascii_lowercase()),
        }
    } else {
        format!("one:{}", program_key.unwrap_or_default())
    }
}

fn seconds(ms: i64) -> u32 {
    u32::try_from(ms / 1000).unwrap_or(0)
}

fn check_padding(before: Option<u32>, after: Option<u32>) -> Result<(), LiveError> {
    if before.is_some_and(|s| s > PADDING_AT_MOST) {
        return Err(invalid("padding_before", "liveTv.invalid.padding"));
    }
    if after.is_some_and(|s| s > PADDING_AT_MOST) {
        return Err(invalid("padding_after", "liveTv.invalid.padding"));
    }
    Ok(())
}

fn check_keep(keep: Keep, latest: Option<u32>) -> Result<Option<u32>, LiveError> {
    match keep {
        Keep::Latest => match latest {
            Some(n) if (1..=KEEP_AT_MOST).contains(&n) => Ok(Some(n)),
            _ => Err(invalid("keep_latest", "liveTv.invalid.keepLatest")),
        },
        _ => Ok(None),
    }
}

impl Inner {
    async fn folder(&self) -> Result<PathBuf, LiveError> {
        let set = self.live.settings().await?.recordings_folder;
        Ok(if set.is_empty() { self.default_folder.clone() } else { PathBuf::from(set) })
    }

    /// The library a rule records into must be a shows library for
    /// episodes, a movies library for movies.
    async fn check_library(&self, library: Uuid, movie: bool) -> Result<(), LiveError> {
        let detail = self.catalog.library(library).await?.ok_or(invalid("library", "liveTv.invalid.library"))?;
        let wanted = if movie { "movies" } else { "shows" };
        if detail.library.kind != wanted {
            return Err(invalid("library", "liveTv.invalid.libraryKind"));
        }
        Ok(())
    }

    /// The recordings whose task hasn't let go, as a JSON list of hex ids
    /// for `json_each`: one canceled among them is still stopping, and
    /// holds its connection and its row until it has.
    pub(super) fn under_way_json(&self) -> String {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        catalog::ids_json(running.keys())
    }

    fn changed(&self, recording: Uuid, profile: Uuid, state: RecordingState) {
        self.changed_of(recording, profile, state, None);
    }

    /// Puts every list of finished recordings read before now out of date
    /// ([`Recordings::works_changed_after`] tells none): what they list
    /// changed in a way no recording's change tells.
    fn lists_out_of_date(&self) {
        let mut generations = self.generations.lock().unwrap_or_else(PoisonError::into_inner);
        generations.all += 1;
        generations.works_gone = generations.all;
    }

    /// [`Inner::changed`], for a recording whose copy came or went: its
    /// work is told too. One that can't be read is told as any work.
    pub(super) async fn changed_copy(&self, recording: Uuid, profile: Uuid, state: RecordingState) {
        let work = sqlx::query_scalar!(r#"SELECT work_id AS "w: Uuid" FROM live_recordings WHERE id = ?1"#, recording)
            .fetch_optional(self.live.0.db.read())
            .await;
        let work = work.unwrap_or_else(|err| {
            tracing::warn!("a recording's work can't be read: {err}");
            None
        });
        self.changed_of(recording, profile, state, Some(work.flatten()));
    }

    /// [`Inner::changed`], with the work whose copy came or went: `None`
    /// for none, `Some(None)` for one not known, which may be any.
    pub(super) fn changed_of(&self, recording: Uuid, profile: Uuid, state: RecordingState, work: Option<Option<Uuid>>) {
        if matches!(state, RecordingState::Recorded | RecordingState::Deleted) {
            let now = self.live.now();
            let mut generations = self.generations.lock().unwrap_or_else(PoisonError::into_inner);
            generations.all += 1;
            let all = generations.all;
            let mut gone = generations.works_gone;
            generations.works.retain(|_, (g, at)| {
                let kept = now.saturating_sub(*at) < CHANGES_KEPT_FOR_MS;
                if !kept {
                    gone = gone.max(*g);
                }
                kept
            });
            generations.works_gone = gone;
            generations.of.insert(profile, all);
            match work {
                Some(Some(work)) => {
                    generations.works.insert(work, (all, now));
                }
                // Not known: any list may hold it.
                Some(None) => generations.works_gone = all,
                None => {}
            }
        }
        let _ = self.changes.send(RecordingChange::Changed { recording, profile, state });
    }

    /// Stops a recording under way, its cancel written and its task told in
    /// one step, so its end comes before both or after. One that has ended,
    /// by the clock or by its task ([`ENDED`]), is left as it is unless
    /// `ended`.
    async fn stop_under_way(&self, asker: &Asker, id: Uuid, ended: bool) -> Result<Stopped, LiveError> {
        let one_off = if ended { None } else { self.one_off_of(id).await? };
        let mut tx = self.live.0.db.write().await?;
        let Some(canceled) = self.write_cancel(&mut tx, id, ended).await? else { return Ok(Stopped::Changed) };
        let (rule, wants) = self.write_one_off_gone(&mut tx, asker, one_off.as_ref(), id).await?;
        // Read while this holds the one writer, so a tick taking it up after
        // a restart is either seen here, or finds it canceled.
        let stop = self.running.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned();
        let was = stop.map(|stop| {
            stop.try_update(Ordering::SeqCst, Ordering::SeqCst, |s| (ended || s != ENDED).then_some(CANCELED))
        });
        let by_task = match was {
            // The cancel isn't kept.
            Some(Err(_)) => return Ok(Stopped::Ended),
            // Its task drops its file, as does a tick that was starting it;
            // unless a server stopping paused it first: then it's as one
            // paused.
            Some(Ok(was)) => was != PAUSED,
            None => false,
        };
        tx.commit().await?;
        drop(one_off);
        self.rule_gone(wants).await;
        Ok(Stopped::Canceled { canceled, by_task, rule })
    }

    /// Cancels a recording under way, or one already canceled; `None` when
    /// it's neither.
    async fn cancel_recording(&self, id: Uuid) -> Result<Option<Canceled>, LiveError> {
        let mut tx = self.live.0.db.write().await?;
        let canceled = self.write_cancel(&mut tx, id, true).await?;
        tx.commit().await?;
        Ok(canceled)
    }

    /// Writes the cancel of a recording under way, or of one already
    /// canceled, its time not over unless `ended`; `None` when it's neither.
    async fn write_cancel(
        &self,
        tx: &mut sqlx::SqliteConnection,
        id: Uuid,
        ended: bool,
    ) -> Result<Option<Canceled>, LiveError> {
        let now = self.live.now();
        Ok(sqlx::query_as!(
            Canceled,
            r#"UPDATE live_recordings SET state = 'canceled', reason = 'stopped', ended = COALESCE(ended, ?2)
               WHERE id = ?1 AND state IN ('recording', 'canceled') AND (?3 OR stop > ?2)
               RETURNING want_id AS "want: Uuid", path"#,
            id,
            now,
            ended
        )
        .fetch_optional(tx)
        .await?)
    }

    /// Cancels a recording still waiting to start, or sharing another under
    /// way. One whose time is over, or that shares one that has ended, is
    /// left as it is unless `ended`.
    async fn cancel_waiting(&self, asker: &Asker, id: Uuid, ended: bool) -> Result<Stopped, LiveError> {
        let one_off = if ended { None } else { self.one_off_of(id).await? };
        let mut tx = self.live.0.db.write().await?;
        let now = self.live.now();
        let Some(canceled) = sqlx::query!(
            r#"UPDATE live_recordings SET state = 'canceled', reason = 'stopped', ended = ?2
               WHERE id = ?1 AND state IN ('scheduled', 'conflict') AND (?3 OR stop > ?2)
               RETURNING shares AS "shares: Uuid", want_id AS "want: Uuid""#,
            id,
            now,
            ended
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(Stopped::Changed);
        };
        let over = canceled.shares.is_some_and(|other| {
            let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            running.get(&other).is_some_and(|stop| stop.load(Ordering::SeqCst) == ENDED)
        });
        if over && !ended {
            // The cancel isn't kept: it's recorded with the other.
            return Ok(Stopped::Ended);
        }
        let (rule, wants) = self.write_one_off_gone(&mut tx, asker, one_off.as_ref(), id).await?;
        tx.commit().await?;
        drop(one_off);
        self.rule_gone(wants).await;
        Ok(Stopped::Canceled { canceled: Canceled { want: canceled.want, path: None }, by_task: false, rule })
    }

    /// The rule that goes with a stop of recording `id`, as it records
    /// nothing else: one for one program or movie. The schedule isn't
    /// worked out while it's held ([`Recordings::remove_rule`]).
    async fn one_off_of(&self, id: Uuid) -> Result<Option<OneOff<'_>>, LiveError> {
        let rule = sqlx::query_scalar!(
            r#"SELECT l.id AS "id: Uuid" FROM live_recordings r JOIN live_rules l ON l.id = r.rule_id
               WHERE r.id = ?1 AND l.kind IN ('program', 'movie')"#,
            id
        )
        .fetch_optional(self.live.0.db.read())
        .await?;
        Ok(match rule {
            Some(rule) => Some(OneOff { rule, _planning: self.scheduling.lock().await }),
            None => None,
        })
    }

    /// Writes `one_off` gone with the stop of recording `stopped`, as
    /// [`Inner::write_rule_gone`] does, and answers it with what's left to
    /// drop; none where the stop takes no rule.
    async fn write_one_off_gone(
        &self,
        tx: &mut sqlx::SqliteConnection,
        asker: &Asker,
        one_off: Option<&OneOff<'_>>,
        stopped: Uuid,
    ) -> Result<(Option<Box<Rule>>, Option<Vec<Uuid>>), LiveError> {
        let Some(one_off) = one_off else { return Ok((None, None)) };
        let rule = Recordings::rules_in(&mut *tx, asker, Some(one_off.rule)).await?.pop();
        Ok((rule.map(Box::new), Some(self.write_rule_gone(tx, one_off.rule, Some(stopped)).await?)))
    }

    /// Writes a rule gone, with what it scheduled; what it recorded, and
    /// what records now, stays. So does `stopped`, the recording whose stop
    /// takes the rule, so the stop sent again finds it stopped. The wants of
    /// what it scheduled are the caller's to drop ([`Inner::rule_gone`]).
    async fn write_rule_gone(
        &self,
        tx: &mut sqlx::SqliteConnection,
        rule: Uuid,
        stopped: Option<Uuid>,
    ) -> Result<Vec<Uuid>, LiveError> {
        let wants = sqlx::query_scalar!(
            r#"DELETE FROM live_recordings WHERE rule_id = ?1 AND state IN ('scheduled', 'conflict')
               RETURNING want_id AS "w: Uuid""#,
            rule
        )
        .fetch_all(&mut *tx)
        .await?;
        // What it deleted was kept so it wasn't recorded again; with the
        // rule gone, that goes too, but for one still stopping, whose task
        // writes its end.
        let stopping = self.under_way_json();
        sqlx::query!(
            "DELETE FROM live_recordings WHERE rule_id = ?1 AND state IN ('deleted', 'canceled')
                 AND id NOT IN (SELECT unhex(value) FROM json_each(?2)) AND id IS NOT ?3",
            rule,
            stopping,
            stopped
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!("DELETE FROM live_rules WHERE id = ?1", rule).execute(&mut *tx).await?;
        Ok(wants.into_iter().flatten().collect())
    }

    /// After a rule's removal is written: `wants`, of what it scheduled, go,
    /// and what it recorded is no longer its, so a list of its own is out of
    /// date. Nothing for `None`: no rule went.
    async fn rule_gone(&self, wants: Option<Vec<Uuid>>) {
        let Some(wants) = wants else { return };
        self.lists_out_of_date();
        for want in wants {
            if let Err(err) = self.catalog.drop_want(want).await {
                tracing::warn!("a removed rule's want can't be dropped: {err}");
            }
        }
    }

    async fn set_state(&self, id: Uuid, state: RecordingState, reason: Option<&str>) -> Result<(), LiveError> {
        let s = state.as_str();
        let now = self.live.now();
        let ended = matches!(
            state,
            RecordingState::Recorded
                | RecordingState::Missed
                | RecordingState::Failed
                | RecordingState::Canceled
                | RecordingState::Deleted
        )
        .then_some(now);
        let mut tx = self.live.0.db.write().await?;
        sqlx::query!(
            "UPDATE live_recordings SET state = ?2, reason = COALESCE(?3, reason), ended = COALESCE(?4, ended)
             WHERE id = ?1",
            id,
            s,
            reason,
            ended
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The views of recordings `ids`, those `asker` sees, in order: read
    /// together, with the recordings they name, in two queries whatever
    /// their number, as one moment.
    async fn views(&self, asker: &Asker, ids: &[Uuid]) -> Result<Vec<RecordingView>, LiveError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut read = self.live.0.db.read().begin().await?;
        let views = Self::views_in(&mut read, asker, ids).await?;
        read.commit().await?;
        Ok(views)
    }

    /// [`Inner::views`], read through `read`.
    async fn views_in(
        read: &mut sqlx::SqliteConnection,
        asker: &Asker,
        ids: &[Uuid],
    ) -> Result<Vec<RecordingView>, LiveError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query!(
            r#"SELECT r.id AS "id: Uuid", r.rule_id AS "rule: Uuid", r.profile_id AS "profile: Uuid",
                      p.name AS profile_name, r.library_id AS "library: Uuid", r.work_id AS "work: Uuid", r.channel_id AS "channel: Uuid",
                      r.channel_name, r.program_start, r.program_stop, r.start, r.stop, r.title, r.subtitle,
                      r.description, r.season, r.episode, r.year, r.state, r.reason, r.conflicts,
                      r.shares AS "shares: Uuid", r.moved_from, r.incomplete, r.size, r.copy_id AS "copy: Uuid"
               FROM json_each(?1) j JOIN live_recordings r ON r.id = unhex(j.value)
               JOIN profiles p ON p.id = r.profile_id
               WHERE ?2 OR r.profile_id = ?3
               ORDER BY j.key"#,
            catalog::ids_json(ids),
            asker.admin,
            asker.profile
        )
        .fetch_all(&mut *read)
        .await?;
        // The recordings they name: those that took their connections, and
        // those they share with.
        let mut named: Vec<Uuid> = Vec::new();
        let mut conflicts_of = Vec::with_capacity(rows.len());
        for r in &rows {
            let others = ConflictInfo::read(&r.conflicts);
            named.extend(&others.ids);
            named.extend(r.shares);
            conflicts_of.push(others);
        }
        named.sort_unstable();
        named.dedup();
        let others: HashMap<Uuid, (Uuid, String, String)> = if named.is_empty() {
            HashMap::new()
        } else {
            sqlx::query!(
                r#"SELECT id AS "id: Uuid", profile_id AS "profile: Uuid", title, channel_name FROM live_recordings
                   WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
                catalog::ids_json(&named)
            )
            .fetch_all(&mut *read)
            .await?
            .into_iter()
            .map(|o| (o.id, (o.profile, o.title, o.channel_name)))
            .collect()
        };
        let mut out = Vec::with_capacity(rows.len());
        for (r, others_of) in rows.into_iter().zip(conflicts_of) {
            let conflicts = others_of
                .ids
                .into_iter()
                .filter_map(|other| {
                    let (profile, title, channel) = others.get(&other)?;
                    let seen = asker.sees(*profile);
                    Some(ConflictView {
                        recording: seen.then_some(other),
                        title: seen.then(|| title.clone()),
                        channel_name: seen.then(|| channel.clone()),
                        yours: *profile == asker.profile,
                    })
                })
                .collect();
            // Another profile's recording isn't named to a member.
            let shares = match r.shares {
                Some(other) if !asker.admin => {
                    others.get(&other).filter(|(profile, ..)| *profile == asker.profile).map(|_| other)
                }
                shares => shares,
            };
            out.push(RecordingView {
                id: r.id,
                rule: r.rule,
                profile: r.profile,
                profile_name: r.profile_name,
                library: r.library,
                work: r.work,
                channel: r.channel,
                channel_name: r.channel_name,
                program_start: r.program_start,
                program_stop: r.program_stop,
                start: r.start,
                stop: r.stop,
                title: r.title,
                subtitle: r.subtitle,
                description: r.description,
                season: r.season,
                episode: r.episode,
                year: r.year,
                state: RecordingState::parse(&r.state),
                reason: r.reason,
                conflicts,
                shortage: others_of.shortage,
                priority_preview: None,
                shares,
                moved_from: r.moved_from,
                incomplete: r.incomplete != 0,
                size: r.size,
                copy: r.copy,
            });
        }
        Ok(out)
    }
}

/// The path of `id`'s file while it records.
/// A recording being removed (or deleted), while this is held: however
/// the removal ends, its request dropped included. Counted, as two may
/// remove it.
struct Removing<'a> {
    held: &'a Mutex<HashMap<Uuid, usize>>,
    id: Uuid,
}

impl<'a> Removing<'a> {
    fn new(held: &'a Mutex<HashMap<Uuid, usize>>, id: Uuid) -> Self {
        *held.lock().unwrap_or_else(PoisonError::into_inner).entry(id).or_default() += 1;
        Self { held, id }
    }
}

impl Drop for Removing<'_> {
    fn drop(&mut self) {
        let mut removing = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = removing.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                removing.remove(&self.id);
            }
        }
    }
}

pub(crate) fn partial_path(folder: &Path, id: Uuid) -> PathBuf {
    folder.join(".partial").join(format!("{id}.ts"))
}
