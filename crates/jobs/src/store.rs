//! The queue's rows, read and written through `db`'s one writer.

use db::{Db, DbError};
use sqlx::{SqliteConnection, SqliteExecutor};
use uuid::Uuid;

use crate::Class;

/// A waiting job as read for picking.
pub(crate) struct Waiting {
    pub id: Uuid,
    pub kind: String,
    pub subject: String,
    pub class: Class,
    pub soon: bool,
    pub held: bool,
    pub attempts: u32,
    /// It waits to give up ([`crate::Handler::gave_up`]), not to run.
    pub giving_up: bool,
}

/// A job marked running, as it starts.
pub(crate) struct Marked {
    /// Where it stopped last time, if it did.
    pub checkpoint: Option<Vec<u8>>,
    /// For a job waiting to give up: how many tries at it failed, and the
    /// job's error.
    pub giving_up: Option<(u32, String)>,
}

/// A job as the Activity page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobInfo {
    pub id: Uuid,
    pub kind: String,
    pub subject: String,
    pub class: Class,
    pub soon: bool,
    /// When it was queued (milliseconds since 1970).
    pub queued: i64,
    pub attempts: u32,
    pub last_error: Option<String>,
    pub running: bool,
    /// When it may run, waiting out a failure or a later time
    /// (milliseconds since 1970); 0 for now.
    pub not_before: i64,
}

/// A kind paused: when, and by which profile, where that's known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paused {
    pub kind: String,
    pub since: i64,
    pub by: Option<Uuid>,
}

/// How many jobs of a class and kind wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WaitingCount {
    pub class: Class,
    pub kind: String,
    pub count: u64,
    /// Of them, those waiting for a later time.
    pub later: u64,
    /// Some are for what's likely to be watched soon.
    pub soon: bool,
    /// The soonest of those later times.
    pub next: Option<i64>,
}

fn class(n: i64) -> Class {
    Class::from_number(n).unwrap_or(Class::Idle)
}

fn count(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Jobs that were running when the server stopped wait again, to go on
/// from their checkpoints.
pub(crate) async fn reset_running(db: &Db) -> Result<u64, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!("UPDATE jobs SET running = 0 WHERE running = 1").execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

/// Queues a job, or raises the one waiting; one running is marked to run
/// again after. One waiting to give up runs as new instead.
pub(crate) async fn queue(
    db: &Db,
    id: Uuid,
    kind: &str,
    subject: &str,
    class: Class,
    soon: bool,
    now: i64,
) -> Result<(), DbError> {
    let class = class.number();
    let mut tx = db.write().await?;
    // Every right-hand side reads the row as it was. One waiting to give
    // up (`running = 0 AND giving_up > 0`) is made as if inserted.
    sqlx::query!(
        "INSERT INTO jobs (id, kind, subject, class, soon, queued, class_since) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
         ON CONFLICT (kind, subject) DO UPDATE SET
             again = CASE WHEN running = 1 THEN 1 ELSE again END,
             held = CASE WHEN excluded.class < class OR excluded.class = 1 OR (running = 0 AND giving_up > 0)
                 THEN 0 ELSE held END,
             attempts = CASE WHEN running = 0 AND giving_up > 0 THEN 0 ELSE attempts END,
             last_error = CASE WHEN running = 0 AND giving_up > 0 THEN NULL ELSE last_error END,
             checkpoint = CASE WHEN running = 0 AND giving_up > 0 THEN NULL ELSE checkpoint END,
             queued = CASE WHEN running = 0 AND giving_up > 0 THEN excluded.queued ELSE queued END,
             class_since = CASE WHEN running = 0 AND giving_up > 0 OR excluded.class < class
                 THEN excluded.class_since ELSE class_since END,
             not_before = CASE WHEN excluded.class < class OR excluded.class = 1 OR (running = 0 AND giving_up > 0)
                 THEN 0 ELSE not_before END,
             class = CASE WHEN running = 0 AND giving_up > 0 THEN excluded.class ELSE min(class, excluded.class) END,
             soon = CASE WHEN running = 0 AND giving_up > 0 THEN excluded.soon ELSE max(soon, excluded.soon) END,
             giving_up = CASE WHEN running = 1 THEN giving_up ELSE 0 END",
        id,
        kind,
        subject,
        class,
        soon,
        now,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Of `subjects`, those with a job of `kind` due to run, or running:
/// waiting with no wait left (a retry's,
/// [`Done::After`](crate::Done::After)'s), or running.
pub(crate) async fn due(db: &Db, kind: &str, subjects: &[String], now: i64) -> Result<Vec<String>, DbError> {
    // A JSON array, so the list is one value however long it is.
    let subjects = serde_json::to_string(subjects).unwrap_or_default();
    Ok(sqlx::query_scalar!(
        "SELECT subject FROM jobs
         WHERE kind = ?1 AND subject IN (SELECT value FROM json_each(?2))
             AND (running = 1 OR not_before <= ?3)
         ORDER BY subject",
        kind,
        subjects,
        now,
    )
    .fetch_all(db.read())
    .await?)
}

/// The jobs of `kind` waiting for a later time than `now` (a retry's, or
/// [`crate::Done::After`]'s), not running: each one's subject and when its
/// wait ends, soonest first.
pub(crate) async fn waits(db: &Db, kind: &str, now: i64) -> Result<Vec<(String, i64)>, DbError> {
    Ok(sqlx::query!(
        "SELECT subject, not_before FROM jobs
         WHERE kind = ?1 AND running = 0 AND not_before > ?2
         ORDER BY not_before, subject",
        kind,
        now,
    )
    .fetch_all(db.read())
    .await?
    .into_iter()
    .map(|row| (row.subject, row.not_before))
    .collect())
}

/// Of `subjects`, those with a job of `kind` waiting its turn at `now`,
/// at `class` or better: not running, its kind not paused, no wait left.
pub(crate) async fn waiting_at(
    db: &Db,
    kind: &str,
    subjects: &[String],
    class: Class,
    now: i64,
) -> Result<Vec<String>, DbError> {
    let subjects = serde_json::to_string(subjects).unwrap_or_default();
    let class = class.number();
    Ok(sqlx::query_scalar!(
        "SELECT subject FROM jobs
         WHERE kind = ?1 AND subject IN (SELECT value FROM json_each(?2))
             AND running = 0 AND not_before <= ?3 AND class <= ?4
             AND kind NOT IN (SELECT kind FROM job_kinds_paused)
         ORDER BY subject",
        kind,
        subjects,
        now,
        class,
    )
    .fetch_all(db.read())
    .await?)
}

/// Of `subjects`, those with a job of `kind` that failed and waits to try
/// again, its wait over or not.
pub(crate) async fn failing(db: &Db, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
    let subjects = serde_json::to_string(subjects).unwrap_or_default();
    Ok(sqlx::query_scalar!(
        "SELECT subject FROM jobs
         WHERE kind = ?1 AND subject IN (SELECT value FROM json_each(?2)) AND last_error IS NOT NULL
         ORDER BY subject",
        kind,
        subjects,
    )
    .fetch_all(db.read())
    .await?)
}

/// Of `subjects`, those with a job of `kind` in the queue to run: due,
/// running, waiting for a later time, or waiting out a failure; not one
/// that failed for good and waits only to give up (unless queued again).
pub(crate) async fn queued(db: &Db, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
    let subjects = serde_json::to_string(subjects).unwrap_or_default();
    Ok(sqlx::query_scalar!(
        "SELECT DISTINCT subject FROM jobs
         WHERE kind = ?1 AND subject IN (SELECT value FROM json_each(?2))
             AND (giving_up = 0 OR again = 1)
         ORDER BY subject",
        kind,
        subjects,
    )
    .fetch_all(db.read())
    .await?)
}

/// Of `subjects`, those with a job of `kind` for a part of them
/// (`subject/…`) in the queue to run, as [`queued`] counts it.
pub(crate) async fn parts_queued(db: &Db, kind: &str, subjects: &[String]) -> Result<Vec<String>, DbError> {
    let subjects = serde_json::to_string(subjects).unwrap_or_default();
    Ok(sqlx::query_scalar!(
        r#"SELECT CAST(s.value AS TEXT) AS "subject!: String" FROM json_each(?2) s
           WHERE EXISTS (SELECT 1 FROM jobs j WHERE j.kind = ?1 AND (j.giving_up = 0 OR j.again = 1)
                         AND j.subject > s.value || '/' AND j.subject < s.value || '0')
           ORDER BY s.value"#,
        kind,
        subjects,
    )
    .fetch_all(db.read())
    .await?)
}

/// Moves jobs that waited longer than their class allows up one class.
pub(crate) async fn age(db: &Db, now: i64, new_before: i64, upkeep_before: i64) -> Result<u64, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!(
        "UPDATE jobs SET class = class - 1, class_since = ?1
         WHERE running = 0 AND ((class = 3 AND class_since <= ?2) OR (class = 4 AND class_since <= ?3))",
        now,
        new_before,
        upkeep_before,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

/// Waiting jobs that may run now, in the queue's order: by class, what's
/// watched soon, then the oldest. Only kinds in `kinds` (a JSON array of
/// the handlers' kinds) count, and paused ones don't; a page of `limit`
/// from `offset`.
pub(crate) async fn waiting(db: &Db, now: i64, kinds: &str, limit: i64, offset: i64) -> Result<Vec<Waiting>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, held, attempts, giving_up FROM jobs
           WHERE running = 0 AND not_before <= ?1
               AND kind IN (SELECT value FROM json_each(?2))
               AND kind NOT IN (SELECT kind FROM job_kinds_paused)
           ORDER BY class, soon DESC, queued, id LIMIT ?3 OFFSET ?4"#,
        now,
        kinds,
        limit,
        offset,
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Waiting {
            id: r.id,
            kind: r.kind,
            subject: r.subject,
            class: class(r.class),
            soon: r.soon != 0,
            held: r.held != 0,
            attempts: count(r.attempts),
            giving_up: r.giving_up > 0,
        })
        .collect())
}

/// Whether a running job of `kind` for `subject` was queued again while it
/// ran.
pub(crate) async fn again(db: &Db, kind: &str, subject: &str) -> Result<bool, DbError> {
    let found =
        sqlx::query_scalar!("SELECT again FROM jobs WHERE kind = ?1 AND subject = ?2 AND running = 1", kind, subject)
            .fetch_optional(db.read())
            .await?;
    Ok(found.is_some_and(|again| again != 0))
}

/// When the next job waiting out a failure's delay may try again.
pub(crate) async fn next_retry(db: &Db, now: i64) -> Result<Option<i64>, DbError> {
    let next = sqlx::query_scalar!(
        r#"SELECT min(not_before) AS "next: i64" FROM jobs WHERE running = 0 AND not_before > ?1"#,
        now
    )
    .fetch_one(db.read())
    .await?;
    Ok(next)
}

/// Marks jobs running, each given with whether it was read as waiting to
/// give up, and returns those still waiting as read, each as it starts:
/// not one cancelled meanwhile, nor one queued again since it was read
/// waiting to give up (it's picked again, to run).
pub(crate) async fn mark_running(db: &Db, ids: &[(Uuid, bool)]) -> Result<Vec<(Uuid, Marked)>, DbError> {
    let mut tx = db.write().await?;
    let mut marked = Vec::with_capacity(ids.len());
    for (id, giving_up) in ids {
        let row = sqlx::query!(
            "UPDATE jobs SET running = 1, hurried = 0, held = 0 WHERE id = ?1 AND running = 0 AND (giving_up > 0) = ?2
             RETURNING checkpoint, giving_up, last_error",
            id,
            giving_up
        )
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = row {
            let giving_up = (row.giving_up > 0).then(|| (count(row.giving_up), row.last_error.unwrap_or_default()));
            marked.push((*id, Marked { checkpoint: row.checkpoint, giving_up }));
        }
    }
    tx.commit().await?;
    Ok(marked)
}

/// A job finished, or was given up on: it goes, unless it was queued again
/// while it ran, when it waits again as if new.
pub(crate) async fn finished(db: &Db, id: Uuid, now: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("DELETE FROM jobs WHERE id = ?1 AND again = 0", id).execute(&mut *tx).await?;
    as_new(&mut tx, id, now).await?;
    tx.commit().await?;
    Ok(())
}

/// A job queued again while it ran (one not is gone, or untouched) waits
/// again as if new.
async fn as_new(conn: &mut SqliteConnection, id: Uuid, now: i64) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE jobs SET running = 0, again = 0, attempts = 0, not_before = 0, last_error = NULL,
             giving_up = 0, checkpoint = NULL, queued = ?2, class_since = ?2
         WHERE id = ?1 AND again = 1",
        id,
        now,
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// A job finished for now, to run again at `not_before`; at once if it was
/// queued again, or hurried, while it ran. Its checkpoint goes, unless
/// `keep_checkpoint` ([`Done::Held`](crate::Done::Held)).
pub(crate) async fn after(db: &Db, id: Uuid, not_before: i64, now: i64, keep_checkpoint: bool) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, not_before = CASE WHEN again = 1 OR hurried = 1 THEN 0 ELSE ?2 END,
             class = CASE WHEN again = 1 THEN class ELSE max(class, 4) END,
             soon = CASE WHEN again = 1 THEN soon ELSE 0 END, again = 0, hurried = 0, attempts = 0,
             last_error = NULL, checkpoint = CASE WHEN ?4 THEN checkpoint END, queued = ?3, class_since = ?3
         WHERE id = ?1",
        id,
        not_before,
        now,
        keep_checkpoint,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A job gave way to other work: it goes on at `not_before` (at once if
/// queued again or hurried meanwhile), keeping its class and checkpoint, and
/// the count of its failures, as making way mends none. Not a failure: its last
/// error goes ([`failed`]).
pub(crate) async fn gave_way(db: &Db, id: Uuid, not_before: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, not_before = CASE WHEN again = 1 OR hurried = 1 THEN 0 ELSE ?2 END,
             again = 0, hurried = 0, last_error = NULL
         WHERE id = ?1",
        id,
        not_before,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A job held keeping its class ([`Done::HeldInClass`](crate::Done::HeldInClass)):
/// [`gave_way`], its failures counted afresh as with [`after`], and held, so
/// it asks no running job to stop for it, unless queued again or hurried
/// meanwhile; later, a hold ends where its wait does, hurried ([`hurry`]) or
/// queued again to run at once ([`queue`]). Its class's age starts again at
/// `now`, so a hold that goes on doesn't raise it.
pub(crate) async fn held_in_class(db: &Db, id: Uuid, not_before: i64, now: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, not_before = CASE WHEN again = 1 OR hurried = 1 THEN 0 ELSE ?2 END,
             held = CASE WHEN again = 1 OR hurried = 1 THEN 0 ELSE 1 END,
             class_since = CASE WHEN again = 1 OR hurried = 1 THEN class_since ELSE ?3 END,
             again = 0, hurried = 0, attempts = 0, last_error = NULL
         WHERE id = ?1",
        id,
        not_before,
        now,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A job stopped at a checkpoint (already saved), to go on later.
pub(crate) async fn stopped(db: &Db, id: Uuid) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE jobs SET running = 0 WHERE id = ?1", id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// A job failed for good, but its failure couldn't be recorded
/// ([`crate::Handler::gave_up`]), `tries` times: it tries recording it
/// again at `not_before`, keeping `error`, the job's, and its `attempts`. One queued again
/// while it ran waits again as new instead, as [`finished`] has it.
pub(crate) async fn give_up_failed(
    db: &Db,
    id: Uuid,
    attempts: u32,
    tries: u32,
    error: &str,
    not_before: i64,
    now: i64,
) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, attempts = ?2, giving_up = ?3, last_error = ?4, not_before = ?5
         WHERE id = ?1 AND again = 0",
        id,
        attempts,
        tries,
        error,
        not_before,
    )
    .execute(&mut *tx)
    .await?;
    as_new(&mut tx, id, now).await?;
    tx.commit().await?;
    Ok(())
}

/// A job failed and will try again at `not_before`. If it was queued again while
/// it ran, that try is the run it was queued for: it starts over, as its
/// checkpoint is from before that, and counts with those before it. A job has a
/// `last_error` for as long as it waits out a failure; its `attempts` outlast
/// giving way.
pub(crate) async fn failed(db: &Db, id: Uuid, attempts: u32, not_before: i64, error: &str) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, attempts = ?2, not_before = ?3, last_error = ?4,
             checkpoint = CASE WHEN again = 1 THEN NULL ELSE checkpoint END, again = 0
         WHERE id = ?1",
        id,
        attempts,
        not_before,
        error,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn save_checkpoint(db: &Db, id: Uuid, checkpoint: &[u8]) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE jobs SET checkpoint = ?2 WHERE id = ?1", id, checkpoint).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Removes a job (finished for good, given up on, or cancelled). Returns
/// its kind and subject, if it was there.
pub(crate) async fn remove(db: &Db, id: Uuid) -> Result<Option<(String, String)>, DbError> {
    let mut tx = db.write().await?;
    let done =
        sqlx::query!("DELETE FROM jobs WHERE id = ?1 RETURNING kind, subject", id).fetch_optional(&mut *tx).await?;
    tx.commit().await?;
    Ok(done.map(|r| (r.kind, r.subject)))
}

/// Makes a job Waiting and lets it try at once. Returns its kind and
/// subject, if it was there.
pub(crate) async fn run_now(db: &Db, id: Uuid, now: i64) -> Result<Option<(String, String)>, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!(
        "UPDATE jobs SET class_since = CASE WHEN class > 1 THEN ?2 ELSE class_since END, class = 1, not_before = 0
         WHERE id = ?1 RETURNING kind, subject",
        id,
        now,
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.map(|r| (r.kind, r.subject)))
}

/// Lets every job of `kind` (for `subject`, if given) waiting out its
/// [`Done::After`](crate::Done::After) run at once; one waiting out a
/// failure keeps its wait. One running is marked, so the wait its run ends
/// with is let go too. Returns the subjects of those waiting.
pub(crate) async fn hurry(db: &Db, kind: &str, subject: Option<&str>) -> Result<Vec<String>, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query_scalar!(
        "UPDATE jobs SET not_before = 0, held = 0
         WHERE kind = ?1 AND (?2 IS NULL OR subject = ?2) AND running = 0 AND not_before > 0 AND last_error IS NULL
             AND giving_up = 0
         RETURNING subject",
        kind,
        subject
    )
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE jobs SET hurried = 1 WHERE kind = ?1 AND (?2 IS NULL OR subject = ?2) AND running = 1",
        kind,
        subject
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done)
}

/// Marks a kind's Idle jobs as for what's wanted soon, or not: soon, they
/// wait for playback but not for quiet hours. Returns how many changed.
pub(crate) async fn set_soon(db: &Db, kind: &str, soon: bool) -> Result<u64, DbError> {
    let mut tx = db.write().await?;
    let idle = Class::Idle.number();
    let done =
        sqlx::query!("UPDATE jobs SET soon = ?3 WHERE kind = ?1 AND class = ?2 AND soon != ?3", kind, idle, soon)
            .execute(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

/// Pauses a kind, noting who did; one paused already keeps who and when.
pub(crate) async fn pause(db: &Db, kind: &str, now: i64, by: Option<Uuid>) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("INSERT OR IGNORE INTO job_kinds_paused (kind, since, paused_by) VALUES (?1, ?2, ?3)", kind, now, by)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn resume(db: &Db, kind: &str) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("DELETE FROM job_kinds_paused WHERE kind = ?1", kind).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn paused(db: &Db) -> Result<Vec<String>, DbError> {
    Ok(sqlx::query_scalar!("SELECT kind FROM job_kinds_paused ORDER BY kind").fetch_all(db.read()).await?)
}

/// The kinds paused, with when and by whom.
pub(crate) async fn paused_kinds(read: impl SqliteExecutor<'_>) -> Result<Vec<Paused>, DbError> {
    let rows = sqlx::query!(r#"SELECT kind, since, paused_by AS "by: Uuid" FROM job_kinds_paused ORDER BY kind"#)
        .fetch_all(read)
        .await?;
    Ok(rows.into_iter().map(|r| Paused { kind: r.kind, since: r.since, by: r.by }).collect())
}

/// How many jobs of each class and kind wait (not running, not waiting
/// out a failure's delay: a failed job whose delay is over waits its
/// turn), and of those how many wait for a later time, with the soonest
/// such time.
/// A paused kind's jobs waiting out a failure count too: its row is
/// where it's resumed, and they wait on the pause as much as on the try.
pub(crate) async fn waiting_counts(read: impl SqliteExecutor<'_>, now: i64) -> Result<Vec<WaitingCount>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT class AS "class!: i64", kind AS "kind!: String", count(*) AS "count!: i64",
                  sum(CASE WHEN not_before > ?1 THEN 1 ELSE 0 END) AS "later!: i64",
                  sum(soon) AS "soon!: i64",
                  min(CASE WHEN not_before > ?1 THEN not_before END) AS "next: i64"
           FROM jobs WHERE running = 0
             AND (last_error IS NULL OR not_before <= ?1 OR kind IN (SELECT kind FROM job_kinds_paused))
           GROUP BY class, kind ORDER BY class, kind"#,
        now
    )
    .fetch_all(read)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| WaitingCount {
            class: class(r.class),
            kind: r.kind,
            count: u64::try_from(r.count).unwrap_or(0),
            later: u64::try_from(r.later).unwrap_or(0),
            soon: r.soon > 0,
            next: r.next,
        })
        .collect())
}

/// The kinds with jobs that failed and wait to try again: with whether
/// any still waits out a failure's delay at `now` (else they wait their
/// turn, the delay over).
pub(crate) async fn retrying_kinds(db: &Db, now: i64) -> Result<Vec<(String, bool)>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT kind AS "kind!: String", max(not_before > ?1) AS "delayed!: i64" FROM jobs
           WHERE running = 0 AND last_error IS NOT NULL GROUP BY kind ORDER BY kind"#,
        now
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(|r| (r.kind, r.delayed != 0)).collect())
}

/// Jobs waiting out a failure's delay at `now`, the soonest try first, at most `limit`; and
/// how many there are. A paused kind's are left out: they're with its
/// row ([`waiting_counts`], [`of_kind`]), where it's resumed.
pub(crate) async fn retrying(
    read: &mut SqliteConnection,
    now: i64,
    limit: i64,
) -> Result<(Vec<JobInfo>, u64), DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, queued, attempts, last_error, running, not_before
           FROM jobs WHERE running = 0 AND last_error IS NOT NULL AND not_before > ?2
             AND kind NOT IN (SELECT kind FROM job_kinds_paused)
           ORDER BY not_before, id LIMIT ?1"#,
        limit,
        now
    )
    .fetch_all(&mut *read)
    .await?;
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!: i64" FROM jobs
           WHERE running = 0 AND last_error IS NOT NULL AND not_before > ?1
             AND kind NOT IN (SELECT kind FROM job_kinds_paused)"#,
        now
    )
    .fetch_one(&mut *read)
    .await?;
    let jobs = rows
        .into_iter()
        .map(|r| JobInfo {
            id: r.id,
            kind: r.kind,
            subject: r.subject,
            class: class(r.class),
            soon: r.soon != 0,
            queued: r.queued,
            attempts: count(r.attempts),
            last_error: r.last_error,
            running: r.running != 0,
            not_before: r.not_before,
        })
        .collect();
    Ok((jobs, u64::try_from(total).unwrap_or(0)))
}

/// A kind's jobs waiting (not waiting out a failure's delay, unless the kind is
/// paused, as [`waiting_counts`] counts them), in the order they'll run,
/// at most `limit`; and how many there are. With `class`, only that
/// class's: a kind may wait in two, each its own row.
pub(crate) async fn of_kind(
    db: &Db,
    kind: &str,
    in_class: Option<Class>,
    now: i64,
    limit: i64,
) -> Result<(Vec<JobInfo>, u64), DbError> {
    let in_class = in_class.map(Class::number);
    let rows = sqlx::query!(
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, queued, attempts, last_error, running, not_before
           FROM jobs WHERE kind = ?1 AND running = 0 AND (?4 IS NULL OR class = ?4)
             AND (last_error IS NULL OR not_before <= ?3 OR kind IN (SELECT kind FROM job_kinds_paused))
           ORDER BY not_before > ?3, class, soon DESC, queued, id LIMIT ?2"#,
        kind,
        limit,
        now,
        in_class
    )
    .fetch_all(db.read())
    .await?;
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!: i64" FROM jobs WHERE kind = ?1 AND running = 0 AND (?2 IS NULL OR class = ?2)
             AND (last_error IS NULL OR not_before <= ?3 OR kind IN (SELECT kind FROM job_kinds_paused))"#,
        kind,
        in_class,
        now
    )
    .fetch_one(db.read())
    .await?;
    let jobs = rows
        .into_iter()
        .map(|r| JobInfo {
            id: r.id,
            kind: r.kind,
            subject: r.subject,
            class: class(r.class),
            soon: r.soon != 0,
            queued: r.queued,
            attempts: count(r.attempts),
            last_error: r.last_error,
            running: r.running != 0,
            not_before: r.not_before,
        })
        .collect();
    Ok((jobs, u64::try_from(total).unwrap_or(0)))
}

/// One job, if it's there.
pub(crate) async fn one(db: &Db, id: Uuid) -> Result<Option<JobInfo>, DbError> {
    let row = sqlx::query!(
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, queued, attempts, last_error, running, not_before
           FROM jobs WHERE id = ?1"#,
        id
    )
    .fetch_optional(db.read())
    .await?;
    Ok(row.map(|r| JobInfo {
        id: r.id,
        kind: r.kind,
        subject: r.subject,
        class: class(r.class),
        soon: r.soon != 0,
        queued: r.queued,
        attempts: count(r.attempts),
        last_error: r.last_error,
        running: r.running != 0,
        not_before: r.not_before,
    }))
}

/// Every job, running first, then in the queue's order, at most `limit`.
pub(crate) async fn list(db: &Db, limit: i64) -> Result<Vec<JobInfo>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, queued, attempts, last_error, running, not_before
           FROM jobs ORDER BY running DESC, class, soon DESC, queued LIMIT ?1"#,
        limit
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| JobInfo {
            id: r.id,
            kind: r.kind,
            subject: r.subject,
            class: class(r.class),
            soon: r.soon != 0,
            queued: r.queued,
            attempts: count(r.attempts),
            last_error: r.last_error,
            running: r.running != 0,
            not_before: r.not_before,
        })
        .collect())
}

pub(crate) async fn last_run(read: impl SqliteExecutor<'_>, name: &str) -> Result<Option<i64>, DbError> {
    Ok(sqlx::query_scalar!("SELECT last_run FROM schedule_runs WHERE name = ?1", name).fetch_optional(read).await?)
}

pub(crate) async fn set_last_run(db: &Db, name: &str, at: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO schedule_runs (name, last_run) VALUES (?1, ?2)
         ON CONFLICT (name) DO UPDATE SET last_run = excluded.last_run",
        name,
        at,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// The overview reads in one transaction: what's written between two
    /// of its reads isn't seen by the second, so its counts agree.
    #[tokio::test]
    async fn reads_in_one_transaction_agree_whatever_is_written_between() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        queue(&db, Uuid::from_u128(1), "k", "a", Class::New, false, 0).await.unwrap();
        let mut read = db.read().begin().await.unwrap();
        assert_eq!(waiting_counts(&mut *read, 0).await.unwrap()[0].count, 1);
        queue(&db, Uuid::from_u128(2), "k", "b", Class::New, false, 0).await.unwrap();
        pause(&db, "k", 0, None).await.unwrap();
        assert!(paused_kinds(&mut *read).await.unwrap().is_empty());
        assert_eq!(waiting_counts(&mut *read, 0).await.unwrap()[0].count, 1);
        assert_eq!(retrying(&mut read, 0, 10).await.unwrap().1, 0);
        drop(read);
        assert_eq!(waiting_counts(db.read(), 0).await.unwrap()[0].count, 2);
        assert_eq!(paused_kinds(db.read()).await.unwrap().len(), 1);
        db.close().await;
    }
}
