//! What requests did to Radarr's and Sonarr's titles
//! (`automation_titles`), so removing the last of them undoes only that:
//! whether a request added the title, and what it monitored before any
//! request. Also episodes Sonarr didn't list yet when they were asked for,
//! monitored once it does; and how far each connection's history is read.

use std::collections::BTreeSet;

use automation_api::{Title, TitleId};
use db::Db;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AutomationError;

/// What a title monitored before any request: never unmonitored by one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prior {
    /// The movie, or the show itself.
    pub monitored: bool,
    /// A show's seasons.
    pub seasons: BTreeSet<u32>,
}

impl Prior {
    /// As `title` is now.
    pub fn of(title: &Title) -> Self {
        Self {
            monitored: title.monitored,
            seasons: title.seasons.iter().filter(|s| s.monitored).map(|s| s.number).collect(),
        }
    }

    fn to_json(&self) -> String {
        json!({ "monitored": self.monitored, "seasons": self.seasons }).to_string()
    }

    /// One that can't be read was monitored: a request never unmonitors
    /// what it can't tell it monitored itself.
    fn from_json(text: &str) -> Self {
        let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        Self {
            monitored: value.get("monitored").and_then(Value::as_bool).unwrap_or(true),
            seasons: value
                .get("seasons")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|n| u32::try_from(n.as_u64()?).ok())
                .collect(),
        }
    }
}

/// A title requests have touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    /// A request added it.
    pub added: bool,
    pub prior: Prior,
    /// Episodes to monitor once the service lists them.
    pub pending: Vec<(u32, u32)>,
}

/// Keeps that requests touched `title` on `connection`, if it isn't kept:
/// the first touch says what was there before.
pub async fn keep(
    db: &Db,
    connection: Uuid,
    title: TitleId,
    added: bool,
    prior: &Prior,
) -> Result<(), AutomationError> {
    let prior = prior.to_json();
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT OR IGNORE INTO automation_titles (connection_id, title_id, added, prior) VALUES (?1, ?2, ?3, ?4)",
        connection,
        title,
        added,
        prior
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn get(db: &Db, connection: Uuid, title: TitleId) -> Result<Option<Touched>, AutomationError> {
    let row = sqlx::query!(
        r#"SELECT added AS "added!: bool", prior, pending FROM automation_titles
           WHERE connection_id = ?1 AND title_id = ?2"#,
        connection,
        title
    )
    .fetch_optional(db.read())
    .await?;
    Ok(row.map(|r| Touched {
        added: r.added,
        prior: Prior::from_json(&r.prior),
        pending: r.pending.as_deref().and_then(|p| serde_json::from_str(p).ok()).unwrap_or_default(),
    }))
}

/// Forgets a title no request asks for any more.
pub async fn forget(db: &Db, connection: Uuid, title: TitleId) -> Result<(), AutomationError> {
    let mut tx = db.write().await?;
    sqlx::query!("DELETE FROM automation_titles WHERE connection_id = ?1 AND title_id = ?2", connection, title)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Keeps `episodes` to monitor once the service lists them.
pub async fn pend(db: &Db, connection: Uuid, title: TitleId, episodes: &[(u32, u32)]) -> Result<(), AutomationError> {
    let mut all = get(db, connection, title).await?.map(|t| t.pending).unwrap_or_default();
    for episode in episodes {
        if !all.contains(episode) {
            all.push(*episode);
        }
    }
    set_pending(db, connection, title, &all).await
}

/// The episodes still to monitor: none clears them.
pub async fn set_pending(
    db: &Db,
    connection: Uuid,
    title: TitleId,
    episodes: &[(u32, u32)],
) -> Result<(), AutomationError> {
    let pending = (!episodes.is_empty()).then(|| json!(episodes).to_string());
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO automation_titles (connection_id, title_id, added, pending) VALUES (?1, ?2, 0, ?3)
         ON CONFLICT (connection_id, title_id) DO UPDATE SET pending = excluded.pending",
        connection,
        title,
        pending
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The titles on `connection` with episodes still to monitor.
pub async fn pending(db: &Db, connection: Uuid) -> Result<Vec<(TitleId, Vec<(u32, u32)>)>, AutomationError> {
    let rows = sqlx::query!(
        r#"SELECT title_id AS "title!: i64", pending AS "pending!: String" FROM automation_titles
           WHERE connection_id = ?1 AND pending IS NOT NULL"#,
        connection
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(|r| (r.title, serde_json::from_str(&r.pending).unwrap_or_default())).collect())
}

/// Where the next read of `connection`'s history starts, if it was read.
pub async fn history_since(db: &Db, connection: Uuid) -> Result<Option<i64>, AutomationError> {
    Ok(sqlx::query_scalar!("SELECT history_since FROM automation_reads WHERE connection_id = ?1", connection)
        .fetch_optional(db.read())
        .await?)
}

pub async fn set_history_since(db: &Db, connection: Uuid, since: i64) -> Result<(), AutomationError> {
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO automation_reads (connection_id, history_since) VALUES (?1, ?2)
         ON CONFLICT (connection_id) DO UPDATE SET history_since = excluded.history_since",
        connection,
        since
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_monitored_before_is_kept_as_it_was() {
        let prior = Prior { monitored: true, seasons: [1, 3].into() };
        assert_eq!(Prior::from_json(&prior.to_json()), prior);
        assert!(Prior::from_json("not json").monitored, "unreadable: it may have been");
    }
}
