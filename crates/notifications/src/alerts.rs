//! Persistent incidents and their recovery notices.
use crate::inbox::{DAY, WINDOW};
use db::{Db, DbError};
use std::collections::HashSet;
use uuid::Uuid;

/// For a continuing failure keep its first observation and last alert.
/// Recoveries close the incident once, even across restarts.
pub async fn incident(db: &Db, now: i64, kind: &str, subject: Uuid, since: Option<i64>) -> Result<(), DbError> {
    let mut tx = db.write().await?;
    let prior =
        sqlx::query!("SELECT since,told FROM notification_failures WHERE kind=?1 AND subject=?2", kind, subject)
            .fetch_optional(&mut *tx)
            .await?;
    let (detail, start) = match (since, prior) {
        (None, None) => return Ok(()),
        (None, Some(_)) => {
            sqlx::query!("DELETE FROM notification_failures WHERE kind=?1 AND subject=?2", kind, subject)
                .execute(&mut *tx)
                .await?;
            ("recovered", now)
        }
        (Some(start), old) => {
            if old.as_ref().is_some_and(|r| now - r.told < DAY) {
                return Ok(());
            }
            let start = old.map_or(start, |r| r.since);
            sqlx::query!(
                "INSERT INTO notification_failures VALUES(?1,?2,?3,?4)
              ON CONFLICT(kind,subject) DO UPDATE SET told=excluded.told",
                kind,
                subject,
                start,
                now
            )
            .execute(&mut *tx)
            .await?;
            ("", start)
        }
    };
    sqlx::query!(
        "INSERT INTO notification_events(profile,kind,subject,detail,since)
         SELECT id,?1,?2,?3,?4 FROM notification_admins",
        kind,
        subject,
        detail,
        start
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn check(store: &Db, now: i64, board: &integrations::HealthBoard) -> Result<(), DbError> {
    let db = store.read();
    let backup = sqlx::query!(
        r#"SELECT (SELECT max(at) FROM backup_runs WHERE ok) AS "good?: i64",
            (SELECT min(created) FROM accounts) AS "first?: i64",
            (SELECT max(at) FROM backup_runs WHERE NOT ok) AS "bad?: i64""#
    )
    .fetch_one(db)
    .await?;
    let overdue = backup.good.or(backup.first).filter(|at| now - at >= 2 * DAY);
    let failed = backup.bad.filter(|bad| backup.good.is_none_or(|good| *bad > good));
    incident(store, now, "backup_failed", Uuid::nil(), overdue.or(failed)).await?;
    let mut offline = HashSet::new();
    let threshold = now - WINDOW;
    for row in sqlx::query!(
        r#"SELECT id AS "id!: Uuid",offline_since AS "since!" FROM locations WHERE offline_since<=?1"#,
        threshold
    )
    .fetch_all(db)
    .await?
    {
        offline.insert(row.id);
        incident(store, now, "location_offline", row.id, Some(row.since)).await?;
    }
    let health = board.all();
    for (&id, status) in &health {
        // DNS is one server problem, even when every connection fails.
        if let integrations::Health::Offline { since, reason } = status
            && reason.key != "dns_down"
            && *since <= threshold
        {
            incident(store, now, "connection_unhealthy", id, Some(*since)).await?;
        }
    }
    let active = sqlx::query!(
        r#"SELECT kind,subject AS "id!: Uuid" FROM notification_failures
           WHERE kind IN ('location_offline','connection_unhealthy')"#
    )
    .fetch_all(db)
    .await?;
    for row in active {
        let recovered = if row.kind == "location_offline" {
            !offline.contains(&row.id)
        } else {
            matches!(health.get(&row.id), Some(integrations::Health::Online | integrations::Health::Degraded { .. }))
        };
        if recovered {
            incident(store, now, &row.kind, row.id, None).await?
        }
    }
    Ok(())
}
