//! The queue's rows, read and written through `db`'s one writer.

use db::{Db, DbError};
use uuid::Uuid;

use crate::Class;

/// A waiting job as read for picking.
pub(crate) struct Waiting {
    pub id: Uuid,
    pub kind: String,
    pub subject: String,
    pub class: Class,
    pub soon: bool,
    pub attempts: u32,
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
/// again after.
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
    // Every right-hand side reads the row as it was.
    sqlx::query!(
        "INSERT INTO jobs (id, kind, subject, class, soon, queued, class_since) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
         ON CONFLICT (kind, subject) DO UPDATE SET
             again = CASE WHEN running = 1 THEN 1 ELSE again END,
             class_since = CASE WHEN excluded.class < class THEN excluded.class_since ELSE class_since END,
             not_before = CASE WHEN excluded.class < class OR excluded.class = 1 THEN 0 ELSE not_before END,
             class = min(class, excluded.class),
             soon = max(soon, excluded.soon)",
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
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, attempts FROM jobs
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
            attempts: count(r.attempts),
        })
        .collect())
}

/// Where a job stopped last time, if it did.
pub(crate) async fn checkpoint(db: &Db, id: Uuid) -> Result<Option<Vec<u8>>, DbError> {
    let found = sqlx::query_scalar!("SELECT checkpoint FROM jobs WHERE id = ?1", id).fetch_optional(db.read()).await?;
    Ok(found.flatten())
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

/// Marks jobs running, and returns those that were still waiting (one
/// cancelled meanwhile isn't).
pub(crate) async fn mark_running(db: &Db, ids: &[Uuid]) -> Result<Vec<Uuid>, DbError> {
    let mut tx = db.write().await?;
    let mut marked = Vec::with_capacity(ids.len());
    for id in ids {
        let done =
            sqlx::query!("UPDATE jobs SET running = 1 WHERE id = ?1 AND running = 0", id).execute(&mut *tx).await?;
        if done.rows_affected() > 0 {
            marked.push(*id);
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
    sqlx::query!(
        "UPDATE jobs SET running = 0, again = 0, attempts = 0, not_before = 0, last_error = NULL,
             checkpoint = NULL, queued = ?2, class_since = ?2
         WHERE id = ?1",
        id,
        now,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A job finished for now, to run again at `not_before`; at once if it was
/// queued again while it ran.
pub(crate) async fn after(db: &Db, id: Uuid, not_before: i64, now: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, not_before = CASE WHEN again = 1 THEN 0 ELSE ?2 END,
             class = CASE WHEN again = 1 THEN class ELSE max(class, 4) END,
             soon = CASE WHEN again = 1 THEN soon ELSE 0 END, again = 0, attempts = 0,
             last_error = NULL, checkpoint = NULL, queued = ?3, class_since = ?3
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

/// A job failed and will try again at `not_before`.
pub(crate) async fn failed(db: &Db, id: Uuid, attempts: u32, not_before: i64, error: &str) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE jobs SET running = 0, attempts = ?2, not_before = ?3, last_error = ?4 WHERE id = ?1",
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
/// whether it was there.
pub(crate) async fn remove(db: &Db, id: Uuid) -> Result<bool, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!("DELETE FROM jobs WHERE id = ?1", id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

/// Makes a job Waiting and lets it try at once. Returns whether it was
/// there.
pub(crate) async fn run_now(db: &Db, id: Uuid, now: i64) -> Result<bool, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!(
        "UPDATE jobs SET class_since = CASE WHEN class > 1 THEN ?2 ELSE class_since END, class = 1, not_before = 0
         WHERE id = ?1",
        id,
        now,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

/// Lets every job of `kind` (for `subject`, if given) waiting out its
/// [`Done::After`](crate::Done::After) run at once; one waiting out a
/// failure keeps its wait. Returns how many there were.
pub(crate) async fn hurry(db: &Db, kind: &str, subject: Option<&str>) -> Result<u64, DbError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!(
        "UPDATE jobs SET not_before = 0
         WHERE kind = ?1 AND (?2 IS NULL OR subject = ?2) AND running = 0 AND not_before > 0 AND attempts = 0",
        kind,
        subject
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected())
}

pub(crate) async fn pause(db: &Db, kind: &str, now: i64) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    sqlx::query!("INSERT OR IGNORE INTO job_kinds_paused (kind, since) VALUES (?1, ?2)", kind, now)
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

/// Every job, running first, then in the queue's order, at most `limit`.
pub(crate) async fn list(db: &Db, limit: i64) -> Result<Vec<JobInfo>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id: Uuid", kind, subject, class, soon, queued, attempts, last_error, running FROM jobs
           ORDER BY running DESC, class, soon DESC, queued LIMIT ?1"#,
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
        })
        .collect())
}

pub(crate) async fn last_run(db: &Db, name: &str) -> Result<Option<i64>, DbError> {
    Ok(sqlx::query_scalar!("SELECT last_run FROM schedule_runs WHERE name = ?1", name)
        .fetch_optional(db.read())
        .await?)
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
