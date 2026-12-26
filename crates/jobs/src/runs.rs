//! What background work did ([overview.md](../../../specs/overview.md#work-and-the-scheduler)):
//! a row per run of a job, from its start to its end, with how it ended
//! and what it counted; kept [`RUNS_KEPT`], for Activity → Tasks.
//!
//! A run that found nothing to do (a frequent check with no work) isn't
//! kept: its kind's last check is, and how many such checks it made each
//! day, so checks every few minutes don't crowd out what did something.
//!
//! A run keeps the items it says it did or couldn't do, by id (the files
//! it made seek previews for, those it couldn't), [`DONE_KEPT`] and [`FAILED_KEPT`]
//! at most: what Tasks lists under a run, and what it tries again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use db::{Db, DbError};
use uuid::Uuid;

use crate::{Class, SourceState, Sources};

/// How long runs are kept.
pub const RUNS_KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The longest summary kept, in characters.
const SUMMARY_AT_MOST: usize = 200;
/// The longest error kept, in characters.
const ERROR_AT_MOST: usize = 1000;
/// The most items a run keeps of those done: a first night can do thousands.
pub const DONE_KEPT: usize = 10_000;
/// The most it keeps of those that failed.
pub const FAILED_KEPT: usize = 500;
/// The longest name kept for what a waiting run waits for, in characters.
const REASON_AT_MOST: usize = 40;
/// Characters of the key of why a run's one thing couldn't be done, at most.
const KEY_AT_MOST: usize = 80;
/// The longest reason kept for an item that failed, in characters.
const ITEM_ERROR_AT_MOST: usize = 300;
/// Nights in a kind's series of nights.
pub const NIGHTS: usize = 7;
/// A night runs from noon to noon, named by the day it starts.
const NIGHT_STARTS_AT: u32 = 12 * 60;
const MINUTE_MS: i64 = 60_000;

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// It did all it had to (or all it could for now, to look again later).
    Finished,
    /// It stopped at a checkpoint, to go on later: [`Run::stopped_for`]
    /// says why.
    Stopped,
    /// It can't go on until what it needs comes (a provider to ask).
    Waiting,
    /// It failed, and tries again later.
    Failed,
    /// It failed for good.
    GaveUp,
    /// Someone canceled it.
    Canceled,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Stopped => "stopped",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
            Self::GaveUp => "gave_up",
            Self::Canceled => "canceled",
        }
    }

    pub fn of(text: &str) -> Option<Self> {
        Some(match text {
            "finished" => Self::Finished,
            "stopped" => Self::Stopped,
            "waiting" => Self::Waiting,
            "failed" => Self::Failed,
            "gave_up" => Self::GaveUp,
            "canceled" => Self::Canceled,
            _ => return None,
        })
    }

    /// A failure, once or for good.
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed | Self::GaveUp)
    }
}

impl Run {
    /// It failed, or items in it did: what Tasks lists as failures.
    pub fn has_failures(&self) -> bool {
        self.outcome.is_failure() || self.failed > 0
    }
}

/// Why a run stopped to go on later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopWhy {
    /// Quiet hours ended: the backlog waits for the next.
    QuietHours,
    /// Something started playing.
    Playback,
    /// The queue asked: a job that goes first wanted what it held, or the
    /// server was stopping.
    Asked,
}

impl StopWhy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::QuietHours => "quiet_hours",
            Self::Playback => "playback",
            Self::Asked => "asked",
        }
    }

    pub fn of(text: &str) -> Option<Self> {
        Some(match text {
            "quiet_hours" => Self::QuietHours,
            "playback" => Self::Playback,
            "asked" => Self::Asked,
            _ => return None,
        })
    }

    /// As kept in a running job's stop flag: 0 is not asked to stop.
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::QuietHours => 1,
            Self::Playback => 2,
            Self::Asked => 3,
        }
    }

    pub(crate) fn of_code(code: u8) -> Option<Self> {
        Some(match code {
            1 => Self::QuietHours,
            2 => Self::Playback,
            3 => Self::Asked,
            _ => return None,
        })
    }
}

/// What a running job says of its run, through
/// [`JobCx`](crate::JobCx)'s `done`, `failed`, `skipped`, `summary`,
/// `stopped_for` and `nothing_to_do`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub done: u64,
    pub failed: u64,
    pub skipped: u64,
    pub summary: Option<String>,
    /// [`JobCx::failed_because`](crate::JobCx::failed_because)'s key.
    pub because: Option<String>,
    pub stopped_for: Option<StopWhy>,
    pub nothing: bool,
    /// What it waits for, if it ends [`Done::Held`](crate::Done::Held) or
    /// [`Done::HeldInClass`](crate::Done::HeldInClass).
    pub waiting_for: Option<String>,
    /// The items it named, in the order it named them: [`DONE_KEPT`] of
    /// those done and [`FAILED_KEPT`] of those that failed, at most.
    pub items: Vec<Item>,
    /// Where each is in `items`.
    pub places: HashMap<Uuid, usize>,
    /// How many of them failed.
    pub items_failed: usize,
    /// It only tried an item again ([`JobCx::tried_again`](crate::JobCx::tried_again)).
    pub tried_again: bool,
}

impl Report {
    /// Keeps `item`, unless as many of its sort are kept already. An item
    /// named twice is kept as it was named last.
    pub fn keep(&mut self, item: Item) {
        if let Some(kept) = self.places.get(&item.id).and_then(|&at| self.items.get_mut(at)) {
            let (was, is) = (kept.error.is_some(), item.error.is_some());
            if was != is {
                if was {
                    self.items_failed -= 1;
                } else {
                    self.items_failed += 1;
                }
            }
            *kept = item;
            return;
        }
        let failed = item.error.is_some();
        let fits =
            if failed { self.items_failed < FAILED_KEPT } else { self.items.len() - self.items_failed < DONE_KEPT };
        if fits {
            self.items_failed += usize::from(failed);
            self.places.insert(item.id, self.items.len());
            self.items.push(item);
        }
    }
}

/// An item a run did, or couldn't do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What it was: a file's id, for the kinds that name items.
    pub id: Uuid,
    /// Why it couldn't be done; `None` for one done.
    pub error: Option<String>,
    /// It's being tried again, or was since. One asked for that was done
    /// since, or gone, isn't.
    pub retried: bool,
}

impl Report {
    /// It said it did nothing, or said nothing at all.
    pub fn is_empty(&self) -> bool {
        self.done == 0 && self.failed == 0 && self.skipped == 0 && self.summary.is_none()
    }
}

/// One run of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub id: Uuid,
    /// The queue's job it was a run of.
    pub job: Uuid,
    pub kind: String,
    pub subject: String,
    pub class: Class,
    /// When it started and ended (milliseconds since 1970).
    pub started: i64,
    pub ended: i64,
    pub outcome: Outcome,
    pub stopped_for: Option<StopWhy>,
    /// Items done, failed and left for later, as the job counted them.
    pub done: u64,
    pub failed: u64,
    pub skipped: u64,
    pub summary: Option<String>,
    /// Why it failed, once or for good; for one that finished, the key
    /// [`JobCx::failed_because`](crate::JobCx::failed_because) kept.
    pub error: Option<String>,
    /// It only tried an item of an earlier run again: Past runs leave it
    /// out ([`page`]), as that run's item says what came of it.
    pub tried_again: bool,
    /// For `waiting`, what it waits for, as its job names it (`plex`,
    /// `sign_in`, `files`); `None` where it named nothing.
    pub waiting_for: Option<String>,
}

/// Which runs to list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunFilter {
    /// Only this kind's.
    pub kind: Option<String>,
    /// Only those that failed (once or for good), or had items that
    /// failed.
    pub failures: bool,
    /// Only those before this place (when it ended, and its id), newest
    /// first: the page after one that ended there.
    pub before: Option<(i64, Uuid)>,
}

/// Text as kept: at most `most` characters, without control characters
/// but line breaks turned to spaces.
pub(crate) fn bounded(text: &str, most: usize) -> String {
    text.chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .take(most)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub(crate) fn bounded_summary(text: &str) -> Option<String> {
    Some(bounded(text, SUMMARY_AT_MOST)).filter(|s| !s.is_empty())
}

/// How many, in a run's [summary](crate::JobCx::summary): "1 file", "1,234
/// files".
pub fn counted(n: u64, one: &str, many: &str) -> String {
    let digits = n.to_string();
    let mut shown = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    format!("{shown} {}", if n == 1 { one } else { many })
}

/// What a run waits for, as kept: a short name of lowercase letters, digits
/// and underscores, or nothing.
pub(crate) fn bounded_reason(name: &str) -> Option<String> {
    named(name, REASON_AT_MOST, "_")
}

/// [`JobCx::failed_because`](crate::JobCx::failed_because)'s key, as kept,
/// or nothing.
pub(crate) fn bounded_key(key: &str) -> Option<String> {
    named(key, KEY_AT_MOST, "_.")
}

/// `name` where it's of lowercase letters, digits and `marks`, `most`
/// characters at most.
fn named(name: &str, most: usize, marks: &str) -> Option<String> {
    let name = name.trim();
    let fits = !name.is_empty()
        && name.len() <= most
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || marks.contains(c));
    fits.then(|| name.to_owned())
}

fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// Ids for a query's `json_each`, unhexed there.
fn ids_json<'a>(ids: impl IntoIterator<Item = &'a Uuid>) -> String {
    let ids: Vec<String> = ids.into_iter().map(|id| id.simple().to_string()).collect();
    serde_json::to_string(&ids).unwrap_or_default()
}

fn signed(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

pub(crate) async fn insert(db: &Db, run: &Run, items: &[Item]) -> Result<(), DbError> {
    let class = run.class.number();
    let outcome = run.outcome.as_str();
    let stopped_for = run.stopped_for.map(StopWhy::as_str);
    let (done, failed, skipped) = (signed(run.done), signed(run.failed), signed(run.skipped));
    let summary = run.summary.as_deref().and_then(bounded_summary);
    let error = run.error.as_deref().map(|e| bounded(e, ERROR_AT_MOST));
    let waiting_for = run.waiting_for.as_deref().and_then(bounded_reason);
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO job_runs (id, job_id, kind, subject, class, started, ended, outcome, stopped_for, done, failed,
             skipped, summary, error, tried_again, waiting_for)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        run.id,
        run.job,
        run.kind,
        run.subject,
        class,
        run.started,
        run.ended,
        outcome,
        stopped_for,
        done,
        failed,
        skipped,
        summary,
        error,
        run.tried_again,
        waiting_for,
    )
    .execute(&mut *tx)
    .await?;
    // All at once, as there can be thousands and nothing else writes meanwhile.
    let named: Vec<(String, Option<String>)> = items
        .iter()
        .map(|i| (i.id.simple().to_string(), i.error.as_deref().map(|e| bounded(e, ITEM_ERROR_AT_MOST))))
        .collect();
    if !named.is_empty() {
        let named = serde_json::to_string(&named).unwrap_or_default();
        sqlx::query!(
            "INSERT INTO job_run_items (run_id, item, n, error)
             SELECT ?1, unhex(value ->> 0), key, value ->> 1 FROM json_each(?2)",
            run.id,
            named,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// A kind checked and found nothing to do at `at`, in the day starting at
/// `day` (the server's).
pub(crate) async fn checked(db: &Db, kind: &str, at: i64, day: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO job_kind_checks (kind, last_checked) VALUES (?1, ?2)
         ON CONFLICT (kind) DO UPDATE SET last_checked = max(last_checked, excluded.last_checked)",
        kind,
        at,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO job_kind_check_days (kind, day, checks) VALUES (?1, ?2, 1)
         ON CONFLICT (kind, day) DO UPDATE SET checks = checks + 1",
        kind,
        day,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// How many checks that found nothing each kind made, by the day they
/// were in, for the days starting from `from`.
pub(crate) async fn check_days(db: &Db, from: i64) -> Result<Vec<(String, i64, u64)>, DbError> {
    let rows =
        sqlx::query!(r#"SELECT kind, day, checks FROM job_kind_check_days WHERE day >= ?1 ORDER BY kind, day"#, from)
            .fetch_all(db.read())
            .await?;
    Ok(rows.into_iter().map(|r| (r.kind, r.day, count(r.checks))).collect())
}

/// A run's items, in the order it named them; `None` if there's no such
/// run.
pub(crate) async fn items(db: &Db, run: Uuid) -> Result<Option<(Run, Vec<Item>)>, DbError> {
    let Some(row) = sqlx::query_as!(
        Row,
        r#"SELECT id AS "id: Uuid", job_id AS "job_id: Uuid", kind, subject, class, started, ended, outcome,
                  stopped_for, done, failed, skipped, summary, error, tried_again AS "tried_again: bool",
                  waiting_for
           FROM job_runs WHERE id = ?1"#,
        run
    )
    .fetch_optional(db.read())
    .await?
    else {
        return Ok(None);
    };
    let items = sqlx::query!(
        r#"SELECT item AS "item: Uuid", error, retried AS "retried: bool" FROM job_run_items
           WHERE run_id = ?1 ORDER BY n"#,
        run
    )
    .fetch_all(db.read())
    .await?
    .into_iter()
    .map(|r| Item { id: r.item, error: r.error, retried: r.retried })
    .collect();
    Ok(Some((Run::from(row), items)))
}

/// Marks a run's failed `items` as asked to be tried again.
pub(crate) async fn retried(db: &Db, run: Uuid, items: &[Uuid]) -> Result<(), DbError> {
    if items.is_empty() {
        return Ok(());
    }
    let items = ids_json(items);
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE job_run_items SET retried = 1
         WHERE run_id = ?1 AND item IN (SELECT unhex(value) FROM json_each(?2))",
        run,
        items
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Removes runs that ended before `before`, but for `keep`, and checks as
/// old: how many runs went.
pub(crate) async fn prune(db: &Db, before: i64, keep: &[Uuid]) -> Result<u64, DbError> {
    let keep = ids_json(keep);
    let mut tx = db.write().await?;
    sqlx::query!(
        "DELETE FROM job_run_items WHERE run_id IN (SELECT id FROM job_runs WHERE ended < ?1)
             AND run_id NOT IN (SELECT unhex(value) FROM json_each(?2))",
        before,
        keep
    )
    .execute(&mut *tx)
    .await?;
    let gone = sqlx::query!(
        "DELETE FROM job_runs WHERE ended < ?1 AND id NOT IN (SELECT unhex(value) FROM json_each(?2))",
        before,
        keep
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query!("DELETE FROM job_kind_checks WHERE last_checked < ?1", before).execute(&mut *tx).await?;
    // A day's checks go with the day's runs: by its start, a day before.
    sqlx::query!("DELETE FROM job_kind_check_days WHERE day < ?1 - 86400000", before).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(gone)
}

struct Row {
    id: Uuid,
    job_id: Uuid,
    kind: String,
    subject: String,
    class: i64,
    started: i64,
    ended: i64,
    outcome: String,
    stopped_for: Option<String>,
    done: i64,
    failed: i64,
    skipped: i64,
    summary: Option<String>,
    error: Option<String>,
    tried_again: bool,
    waiting_for: Option<String>,
}

impl From<Row> for Run {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            job: r.job_id,
            kind: r.kind,
            subject: r.subject,
            class: Class::from_number(r.class).unwrap_or(Class::Idle),
            started: r.started,
            ended: r.ended,
            outcome: Outcome::of(&r.outcome).unwrap_or(Outcome::Finished),
            stopped_for: r.stopped_for.as_deref().and_then(StopWhy::of),
            done: count(r.done),
            failed: count(r.failed),
            skipped: count(r.skipped),
            summary: r.summary,
            error: r.error,
            tried_again: r.tried_again,
            waiting_for: r.waiting_for,
        }
    }
}

/// Runs, newest first, as `filter` says, at most `limit`.
pub(crate) async fn page(db: &Db, filter: &RunFilter, limit: i64) -> Result<Vec<Run>, DbError> {
    let kind = filter.kind.as_deref();
    let (before_at, before_id) = match filter.before {
        Some((at, id)) => (Some(at), Some(id)),
        None => (None, None),
    };
    // The failures' partial index is used only where its condition is
    // written out, so failures are a query of their own.
    let rows = if filter.failures {
        sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", job_id AS "job_id: Uuid", kind, subject, class, started, ended, outcome,
                      stopped_for, done, failed, skipped, summary, error, tried_again AS "tried_again: bool",
                  waiting_for
               FROM job_runs
               WHERE (outcome IN ('failed', 'gave_up') OR failed > 0) AND tried_again = 0
                 AND (?1 IS NULL OR kind = ?1)
                 AND (?2 IS NULL OR ended < ?2 OR (ended = ?2 AND id < ?3))
               ORDER BY ended DESC, id DESC LIMIT ?4"#,
            kind,
            before_at,
            before_id,
            limit,
        )
        .fetch_all(db.read())
        .await?
    } else {
        sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", job_id AS "job_id: Uuid", kind, subject, class, started, ended, outcome,
                      stopped_for, done, failed, skipped, summary, error, tried_again AS "tried_again: bool",
                  waiting_for
               FROM job_runs
               WHERE tried_again = 0 AND (?1 IS NULL OR kind = ?1)
                 AND (?2 IS NULL OR ended < ?2 OR (ended = ?2 AND id < ?3))
               ORDER BY ended DESC, id DESC LIMIT ?4"#,
            kind,
            before_at,
            before_id,
            limit,
        )
        .fetch_all(db.read())
        .await?
    };
    Ok(rows.into_iter().map(Run::from).collect())
}

/// Each kind's last run.
pub(crate) async fn last_of_each_kind(db: &Db) -> Result<Vec<Run>, DbError> {
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT r.id AS "id!: Uuid", r.job_id AS "job_id!: Uuid", r.kind AS "kind!", r.subject AS "subject!",
                  r.class AS "class!", r.started AS "started!", r.ended AS "ended!", r.outcome AS "outcome!",
                  r.stopped_for, r.done AS "done!", r.failed AS "failed!", r.skipped AS "skipped!", r.summary, r.error,
                  r.tried_again AS "tried_again!: bool", r.waiting_for
           FROM (SELECT kind, max(ended) AS ended FROM job_runs GROUP BY kind) AS l
           JOIN job_runs r ON r.id = (SELECT id FROM job_runs WHERE kind = l.kind AND ended = l.ended
                                      ORDER BY id DESC LIMIT 1)
           ORDER BY r.kind"#
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(Run::from).collect())
}

/// A source that couldn't be read ([`Handler::sources`](crate::Handler::sources)),
/// by the last run to say so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failing {
    pub run: Run,
    /// Where it was read, but for some things in it: how many can't be read
    /// now, whichever run found each.
    pub unread: Option<u64>,
}

/// The last run of each of `sources` that couldn't be read, the latest
/// first.
pub(crate) async fn failing(db: &Db, kind: &str, sources: Sources) -> Result<Vec<Failing>, DbError> {
    match sources {
        Sources::ByLastRun(subjects) => {
            let failing = last_of_each(db, kind, &subjects).await?.into_iter().filter(Run::has_failures);
            Ok(failing.map(|run| Failing { run, unread: None }).collect())
        }
        Sources::ByState(states) => {
            let mut failing = Vec::new();
            for state in states {
                if let Some(run) = last_that_stands(db, kind, &state).await? {
                    let whole = run.outcome.is_failure() && state.read.is_none_or(|read| run.ended >= read);
                    failing.push(Failing { run, unread: (!whole).then_some(state.unread) });
                }
            }
            failing.sort_by_key(|f| std::cmp::Reverse((f.run.ended, f.run.id)));
            Ok(failing)
        }
    }
}

/// The last run of each of `subjects`, the latest first. One canceled said
/// nothing of how its subject stands, so the one before it does.
async fn last_of_each(db: &Db, kind: &str, subjects: &[String]) -> Result<Vec<Run>, DbError> {
    let subjects = serde_json::to_string(subjects).unwrap_or_default();
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT r.id AS "id!: Uuid", r.job_id AS "job_id!: Uuid", r.kind AS "kind!", r.subject AS "subject!",
                  r.class AS "class!", r.started AS "started!", r.ended AS "ended!", r.outcome AS "outcome!",
                  r.stopped_for, r.done AS "done!", r.failed AS "failed!", r.skipped AS "skipped!", r.summary, r.error,
                  r.tried_again AS "tried_again!: bool", r.waiting_for
           FROM json_each(?2) AS s
           JOIN job_runs r ON r.id = (SELECT id FROM job_runs
                                      WHERE kind = ?1 AND subject = s.value AND outcome <> 'canceled'
                                      ORDER BY ended DESC, id DESC LIMIT 1)
           ORDER BY r.ended DESC, r.id DESC"#,
        kind,
        subjects,
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(Run::from).collect())
}

/// The last run of `source` whose failure still stands: one that failed
/// since it was last read, or that couldn't read some things in it while any
/// still can't be.
async fn last_that_stands(db: &Db, kind: &str, source: &SourceState) -> Result<Option<Run>, DbError> {
    let some = source.unread > 0 && !source.away;
    // The failures' partial index is used only where its condition is
    // written out, and before the kind's own (`+`): most sources have none.
    let row = sqlx::query_as!(
        Row,
        r#"SELECT id AS "id: Uuid", job_id AS "job_id: Uuid", kind, subject, class, started, ended, outcome,
                  stopped_for, done, failed, skipped, summary, error, tried_again AS "tried_again: bool",
                  waiting_for
           FROM job_runs
           WHERE (outcome IN ('failed', 'gave_up') OR failed > 0) AND +kind = ?1 AND subject = ?2
             AND ((outcome IN ('failed', 'gave_up') AND (?3 IS NULL OR ended >= ?3)) OR (failed > 0 AND ?4))
           ORDER BY ended DESC, id DESC LIMIT 1"#,
        kind,
        source.subject,
        source.read,
        some,
    )
    .fetch_optional(db.read())
    .await?;
    Ok(row.map(Run::from))
}

/// Of each of `sources` that has things that can't be read, away or not, the
/// last run to say so.
pub(crate) async fn last_unread(db: &Db, kind: &str, sources: Vec<SourceState>) -> Result<Vec<Uuid>, DbError> {
    let mut last = Vec::new();
    for source in sources.into_iter().filter(|s| s.unread > 0) {
        // As if just read: no failure of the whole of it stands.
        let source = SourceState { read: Some(i64::MAX), away: false, ..source };
        last.extend(last_that_stands(db, kind, &source).await?.map(|run| run.id));
    }
    Ok(last)
}

/// Each kind's last check that found nothing to do.
pub(crate) async fn checks(db: &Db) -> Result<HashMap<String, i64>, DbError> {
    let rows = sqlx::query!("SELECT kind, last_checked FROM job_kind_checks").fetch_all(db.read()).await?;
    Ok(rows.into_iter().map(|r| (r.kind, r.last_checked)).collect())
}

/// Runs going at any time from `from` to `to`, the oldest first.
pub(crate) async fn between(db: &Db, from: i64, to: i64) -> Result<Vec<Run>, DbError> {
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT id AS "id: Uuid", job_id AS "job_id: Uuid", kind, subject, class, started, ended, outcome,
                  stopped_for, done, failed, skipped, summary, error, tried_again AS "tried_again: bool",
                  waiting_for
           FROM job_runs WHERE ended >= ?1 AND started <= ?2
           ORDER BY started, id"#,
        from,
        to,
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(Run::from).collect())
}

/// Of what a run did, and couldn't, the items a later run of its job
/// named again the same night: what a night's count leaves out, to count
/// each item once, as the last run to name it had it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Again {
    pub done: u64,
    pub failed: u64,
    /// Which they are.
    pub items: HashSet<Uuid>,
}

impl Again {
    /// Whether `run` had items that failed, every one named again since: a
    /// later run has those that failed again, so this one isn't a failure
    /// to list or count.
    pub fn has_every_failure_of(&self, run: &Run) -> bool {
        run.failed > 0 && self.failed >= run.failed
    }
}

/// What each of `runs` named that was named again the same night (noon to
/// noon in `zone`); runs with nothing named again aren't there. Runs that
/// failed, and those that only tried an item again, are left out of it both
/// ways, as Tasks has rows of their own for them: what they named isn't
/// taken from earlier runs, nor from them. Only the items kept
/// ([`DONE_KEPT`], [`FAILED_KEPT`]) are known.
pub(crate) async fn again<'a>(
    db: &Db,
    zone: &context::Zone,
    runs: impl IntoIterator<Item = &'a Run>,
) -> Result<HashMap<Uuid, Again>, DbError> {
    let counting: Vec<&Run> = runs.into_iter().filter(|r| r.done + r.failed > 0).collect();
    let nights: HashSet<(Uuid, i64)> = counting.iter().map(|r| (r.job, night_of(zone, r.started))).collect();
    let (Some(from), Some(to)) = (nights.iter().map(|n| n.1).min(), counting.iter().map(|r| r.started).max()) else {
        return Ok(HashMap::new());
    };
    let kinds: HashSet<&str> = counting.iter().map(|r| r.kind.as_str()).collect();
    let kinds = serde_json::to_string(&kinds).unwrap_or_default();
    // To the end of the last one's night, a day and an hour at most.
    let to = to.saturating_add(25 * 60 * MINUTE_MS);
    let mut by_night: HashMap<(Uuid, i64), Vec<Uuid>> = HashMap::new();
    for run in sqlx::query!(
        r#"SELECT id AS "id: Uuid", job_id AS "job: Uuid", started FROM job_runs
           WHERE kind IN (SELECT value FROM json_each(?1)) AND ended >= ?2 AND started BETWEEN ?2 AND ?3
             AND done + failed > 0 AND outcome NOT IN ('failed', 'gave_up') AND tried_again = 0
           ORDER BY started DESC, id DESC"#,
        kinds,
        from,
        to,
    )
    .fetch_all(db.read())
    .await?
    {
        let night = (run.job, night_of(zone, run.started));
        if nights.contains(&night) {
            by_night.entry(night).or_default().push(run.id);
        }
    }
    by_night.retain(|_, runs| runs.len() > 1);
    if by_night.is_empty() {
        return Ok(HashMap::new());
    }
    let wanted = ids_json(by_night.values().flatten());
    // Only what more than one of them named: a night can have thousands.
    let mut items: HashMap<Uuid, Vec<(Uuid, bool)>> = HashMap::new();
    for row in sqlx::query!(
        r#"SELECT run_id AS "run: Uuid", item AS "item: Uuid", error IS NOT NULL AS "failed!: bool" FROM job_run_items
           WHERE run_id IN (SELECT unhex(value) FROM json_each(?1))
             AND item IN (SELECT item FROM job_run_items WHERE run_id IN (SELECT unhex(value) FROM json_each(?1))
                          GROUP BY item HAVING COUNT(*) > 1)"#,
        wanted
    )
    .fetch_all(db.read())
    .await?
    {
        items.entry(row.run).or_default().push((row.item, row.failed));
    }
    let mut found = HashMap::new();
    for runs in by_night.values() {
        // The latest first: an item seen already was named again.
        let mut seen = HashSet::new();
        for run in runs {
            let mut again = Again::default();
            for &(item, failed) in items.get(run).into_iter().flatten() {
                if !seen.insert(item) {
                    *(if failed { &mut again.failed } else { &mut again.done }) += 1;
                    again.items.insert(item);
                }
            }
            if !again.items.is_empty() {
                found.insert(*run, again);
            }
        }
    }
    Ok(found)
}

/// What a kind did in a day or a night.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bucket {
    /// Its start (milliseconds since 1970).
    pub start: i64,
    pub runs: u64,
    pub done: u64,
    pub failed: u64,
    pub skipped: u64,
    /// How long its runs took, added up, in milliseconds.
    pub busy_ms: i64,
    /// Checks for work that found nothing to do, which aren't runs. Days
    /// count them; nights don't.
    pub checks: u64,
}

impl Bucket {
    fn add(&mut self, run: &Run) {
        self.runs += 1;
        self.done += run.done;
        self.failed += run.failed;
        self.skipped += run.skipped;
        self.busy_ms = self.busy_ms.saturating_add(run.ended.saturating_sub(run.started).max(0));
    }
}

/// What a kind did over a window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KindStats {
    pub kind: String,
    /// Runs, and of them those that failed (once or for good) or had
    /// items that failed; not counting one that only tried an item again,
    /// nor a backlog's whose failed items a later one named again the same
    /// night.
    pub runs: u64,
    pub failed_runs: u64,
    /// Items done, failed and left for later.
    pub done: u64,
    pub failed: u64,
    pub skipped: u64,
    /// How long its runs took, added up, in milliseconds.
    pub busy_ms: i64,
    /// Checks for work that found nothing to do, which aren't runs.
    pub checks: u64,
    /// The time an item took, on average, in milliseconds: the runs that
    /// did items, over the items done. `None` with none done.
    pub per_item_ms: Option<i64>,
    /// Each day in the window, the oldest first.
    pub days: Vec<Bucket>,
    /// For a backlog ([`crate::Handler::is_backlog`]): the last [`NIGHTS`]
    /// nights, noon to noon, the oldest first, counting only its runs,
    /// asked to run now or not (not what was made at once for a title
    /// opened), and an item that several of a job's runs named once, as
    /// the last had it.
    pub nights: Option<Vec<Bucket>>,
}

/// The starts of the last `days` days in `zone`, today last.
pub(crate) fn day_starts(zone: &context::Zone, now: i64, days: u32) -> Vec<i64> {
    let today = zone.date_at(now);
    (0..i64::from(days))
        .rev()
        .map(|n| {
            let day = today.checked_sub(context::jiff::Span::new().days(n)).unwrap_or(today);
            zone.at(day, 0)
        })
        .collect()
}

/// The start of the night `at` is in: the noon before it, in `zone`.
fn night_of(zone: &context::Zone, at: i64) -> i64 {
    let day = zone.date_at(at);
    let noon = zone.at(day, NIGHT_STARTS_AT);
    if noon <= at { noon } else { zone.at(day.yesterday().unwrap_or(day), NIGHT_STARTS_AT) }
}

/// The starts of the last [`NIGHTS`] nights in `zone`, the one going on
/// (or last ended, before noon) last.
pub(crate) fn night_starts(zone: &context::Zone, now: i64) -> Vec<i64> {
    let anchor = zone.date_at(night_of(zone, now));
    (0..i64::try_from(NIGHTS).unwrap_or(7))
        .rev()
        .map(|n| {
            let day = anchor.checked_sub(context::jiff::Span::new().days(n)).unwrap_or(anchor);
            zone.at(day, NIGHT_STARTS_AT)
        })
        .collect()
}

/// Each kind's numbers from `runs`, over the days starting at `days` (to
/// `now`), and of those `of_backlog` picks, over the nights starting at
/// `nights`. A run counts in the bucket it started in; a night's leave out
/// what a later run did `again` in it.
/// `checks` are the kinds' checks that found nothing, by the day they were
/// in.
pub(crate) fn stats(
    runs: &[Run],
    of_backlog: impl Fn(&Run) -> bool,
    again: &HashMap<Uuid, Again>,
    checks: &[(String, i64, u64)],
    days: &[i64],
    nights: &[i64],
    now: i64,
) -> Vec<KindStats> {
    let from = days.first().copied().unwrap_or(now);
    let index = |starts: &[i64], at: i64| starts.iter().rposition(|&s| s <= at);
    let mut kinds: BTreeMap<&str, (KindStats, i64, u64, bool)> = BTreeMap::new();
    let fresh = |kind: &str| {
        let stats = KindStats {
            kind: kind.to_owned(),
            days: days.iter().map(|&start| Bucket { start, ..Bucket::default() }).collect(),
            nights: Some(nights.iter().map(|&start| Bucket { start, ..Bucket::default() }).collect()),
            ..KindStats::default()
        };
        (stats, 0, 0, false)
    };
    for (kind, day, n) in checks {
        let Some(i) = days.iter().position(|d| d == day) else { continue };
        let (stats, ..) = kinds.entry(kind.as_str()).or_insert_with(|| fresh(kind));
        stats.days[i].checks += n;
        stats.checks += n;
    }
    let none = Again::default();
    for run in runs {
        let again = again.get(&run.id).unwrap_or(&none);
        let (stats, item_ms, items, by_night) = kinds.entry(run.kind.as_str()).or_insert_with(|| fresh(&run.kind));
        if let Some(i) = index(nights, run.started)
            && of_backlog(run)
            && let Some(night) = stats.nights.as_mut().and_then(|n| n.get_mut(i))
        {
            *by_night = true;
            night.add(run);
            night.done = night.done.saturating_sub(again.done);
            night.failed = night.failed.saturating_sub(again.failed);
        }
        if run.started < from || run.started > now {
            continue;
        }
        if let Some(day) = index(days, run.started).and_then(|i| stats.days.get_mut(i)) {
            day.add(run);
        }
        let took = run.ended.saturating_sub(run.started).max(0);
        stats.runs += 1;
        // A run that only tried an item again isn't listed: the item's row
        // says what came of it, so the list's Failed count leaves it out. It
        // leaves out one whose failures a later run named again too: that
        // run has those that failed again.
        let elsewhere = run.tried_again || again.has_every_failure_of(run);
        stats.failed_runs += u64::from(run.has_failures() && !elsewhere);
        stats.done += run.done;
        stats.failed += run.failed;
        stats.skipped += run.skipped;
        stats.busy_ms = stats.busy_ms.saturating_add(took);
        if run.done > 0 {
            *item_ms = item_ms.saturating_add(took);
            *items += run.done;
        }
    }
    kinds
        .into_values()
        .filter(|(stats, _, _, by_night)| stats.runs > 0 || stats.checks > 0 || *by_night)
        .map(|(mut stats, item_ms, items, by_night)| {
            stats.per_item_ms = (items > 0).then(|| item_ms / signed(items));
            if !by_night {
                stats.nights = None;
            }
            stats
        })
        .collect()
}

/// For each bucket starting at `starts` (the last ending at `now`), the
/// minutes in which any of `spans` (start, end) was going: a minute with
/// two going at once counts once.
pub fn busy_minutes(starts: &[i64], now: i64, spans: &[(i64, i64)]) -> Vec<u32> {
    let Some(&from) = starts.first() else { return Vec::new() };
    let minutes = usize::try_from(now.saturating_sub(from) / MINUTE_MS + 1).unwrap_or(0);
    let mut busy = vec![false; minutes];
    for &(start, end) in spans {
        let (start, end) = (start.max(from), end.min(now));
        if end < start {
            continue;
        }
        let first = usize::try_from((start - from) / MINUTE_MS).unwrap_or(0);
        let last = usize::try_from((end - from) / MINUTE_MS).unwrap_or(0).min(minutes.saturating_sub(1));
        for minute in busy.iter_mut().take(last + 1).skip(first) {
            *minute = true;
        }
    }
    let mut counts = vec![0u32; starts.len()];
    for (m, &on) in busy.iter().enumerate() {
        if !on {
            continue;
        }
        let at = from + i64::try_from(m).unwrap_or(0) * MINUTE_MS;
        if let Some(i) = starts.iter().rposition(|&s| s <= at) {
            counts[i] += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn run(kind: &str, class: Class, started: i64, took: i64, done: u64, outcome: Outcome) -> Run {
        Run {
            id: Uuid::nil(),
            job: Uuid::nil(),
            kind: kind.into(),
            subject: String::new(),
            class,
            started,
            ended: started + took,
            outcome,
            stopped_for: None,
            done,
            failed: 0,
            skipped: 0,
            summary: None,
            error: None,
            tried_again: false,
            waiting_for: None,
        }
    }

    #[test]
    fn stats_count_items_by_day_and_night() {
        let utc = context::Zone::utc();
        // Day 20,000 at 15:00.
        let now = 20_000 * 24 * HOUR + 15 * HOUR;
        let days = day_starts(&utc, now, 2);
        assert_eq!(days, [now - 15 * HOUR - 24 * HOUR, now - 15 * HOUR]);
        let nights = night_starts(&utc, now);
        assert_eq!(nights.len(), NIGHTS);
        assert_eq!(*nights.last().unwrap(), now - 3 * HOUR, "tonight's started at noon");
        let last_night = now - 13 * HOUR; // 2:00 this morning
        let backlog = |run: Run| Run { subject: "backlog".to_owned(), ..run };
        let runs = [
            backlog(run("p", Class::Idle, last_night, 2 * HOUR, 30, Outcome::Stopped)),
            // Asked to run now, it's the backlog's still.
            backlog(run("p", Class::Waiting, last_night + 3 * HOUR, HOUR, 10, Outcome::Stopped)),
            run("p", Class::Waiting, now - HOUR, 60_000, 1, Outcome::Finished),
            backlog(run("p", Class::Idle, now - 30 * 24 * HOUR, HOUR, 9, Outcome::Finished)),
            run("m", Class::Upkeep, now - 2 * HOUR, 1_000, 0, Outcome::Failed),
            // Tried again, and failed: its item's row says so, not the list.
            Run { tried_again: true, ..run("m", Class::Waiting, now - HOUR, 1_000, 0, Outcome::Failed) },
        ];
        let checks = [("m".to_owned(), days[1], 3), ("m".to_owned(), days[0] - 24 * HOUR, 9)];
        let of_backlog = |r: &Run| r.subject == "backlog";
        let stats = stats(&runs, of_backlog, &HashMap::new(), &checks, &days, &nights, now);
        assert_eq!(stats.len(), 2);
        let m = &stats[0];
        assert_eq!((m.kind.as_str(), m.runs, m.failed_runs, m.per_item_ms), ("m", 2, 1, None));
        assert!(m.nights.is_none(), "no backlog");
        assert_eq!((m.checks, m.days[1].checks), (3, 3), "a day's checks, not those before the window");
        let p = &stats[1];
        assert_eq!((p.runs, p.done), (3, 41), "the run before the window doesn't count");
        assert_eq!(p.per_item_ms, Some((3 * HOUR + 60_000) / 41));
        assert_eq!(p.days[1].done, 41);
        let nights = p.nights.as_ref().unwrap();
        assert_eq!(nights[NIGHTS - 2].done, 40, "last night's backlog, not the title opened today");
        assert_eq!(nights[NIGHTS - 1].done, 0);
    }

    #[test]
    fn before_noon_the_last_night_is_the_one_ending() {
        let utc = context::Zone::utc();
        let now = 20_000 * 24 * HOUR + 3 * HOUR;
        assert_eq!(*night_starts(&utc, now).last().unwrap(), now - 3 * HOUR - 12 * HOUR);
    }

    #[test]
    fn busy_minutes_count_each_minute_once() {
        let starts = [0, HOUR];
        let now = 2 * HOUR - 1;
        let spans = [(0, 10 * 60_000 - 1), (5 * 60_000, 12 * 60_000 - 1), (HOUR - 60_000, HOUR + 60_000)];
        assert_eq!(busy_minutes(&starts, now, &spans), [13, 2]);
        assert_eq!(busy_minutes(&starts, now, &[(-5 * HOUR, 10 * HOUR)]), [60, 60], "clipped to the window");
    }

    #[test]
    fn text_is_bounded() {
        assert_eq!(bounded("a\nb\u{7}c", 10), "a bc");
        assert_eq!(bounded_summary("  "), None);
        assert_eq!(bounded(&"x".repeat(500), SUMMARY_AT_MOST).len(), SUMMARY_AT_MOST);
    }
}
