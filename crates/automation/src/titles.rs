//! What requests did to Radarr's and Sonarr's titles
//! (`automation_titles`), so removing the last of them undoes only that:
//! whether a request added the title, and what it monitored before any
//! request. Also what's still to be looked for there: episodes Sonarr didn't
//! list yet when they were asked for, monitored once it does, and what waits
//! for a rescan ([`crate::rescans`]). And how far each connection's history
//! is read.

use std::collections::BTreeSet;

use automation_api::{Title, TitleId};
use db::Db;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AutomationError;
use crate::rescans::Rescan;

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

/// What's still to be looked for of a title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pending {
    /// Episodes to monitor once the service lists them.
    pub episodes: Vec<(u32, u32)>,
    pub rescan: Option<Rescan>,
}

impl Pending {
    /// Kept as the episodes alone before a rescan could be waited for.
    fn from_json(text: &str) -> Self {
        match serde_json::from_str(text) {
            Ok(episodes) => Self { episodes, rescan: None },
            Err(_) => serde_json::from_str(text).unwrap_or_default(),
        }
    }
}

/// A title requests have touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    /// A request added it.
    pub added: bool,
    pub prior: Prior,
    pub pending: Pending,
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
        pending: r.pending.as_deref().map(Pending::from_json).unwrap_or_default(),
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
    change_pending(db, connection, title, |pending| {
        for episode in episodes {
            if !pending.episodes.contains(episode) {
                pending.episodes.push(*episode);
            }
        }
    })
    .await
}

/// Changes what's still to be looked for of a title that's kept, as it is
/// then: one forgotten has nothing.
pub async fn change_pending(
    db: &Db,
    connection: Uuid,
    title: TitleId,
    change: impl FnOnce(&mut Pending),
) -> Result<(), AutomationError> {
    let mut tx = db.write().await?;
    let kept = sqlx::query_scalar!(
        "SELECT pending FROM automation_titles WHERE connection_id = ?1 AND title_id = ?2",
        connection,
        title
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(kept) = kept else { return Ok(()) };
    let mut pending = kept.as_deref().map(Pending::from_json).unwrap_or_default();
    change(&mut pending);
    let pending = (pending != Pending::default()).then(|| json!(pending).to_string());
    sqlx::query!(
        "UPDATE automation_titles SET pending = ?3 WHERE connection_id = ?1 AND title_id = ?2",
        connection,
        title,
        pending
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The titles on `connection` with something still to be looked for.
pub async fn pending(db: &Db, connection: Uuid) -> Result<Vec<(TitleId, Pending)>, AutomationError> {
    let rows = sqlx::query!(
        r#"SELECT title_id AS "title!: i64", pending AS "pending!: String" FROM automation_titles
           WHERE connection_id = ?1 AND pending IS NOT NULL"#,
        connection
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(|r| (r.title, Pending::from_json(&r.pending))).collect())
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
    use automation_api::Part;

    use super::*;

    #[test]
    fn what_was_monitored_before_is_kept_as_it_was() {
        let prior = Prior { monitored: true, seasons: [1, 3].into() };
        assert_eq!(Prior::from_json(&prior.to_json()), prior);
        assert!(Prior::from_json("not json").monitored, "unreadable: it may have been");
    }

    #[test]
    fn whats_to_be_looked_for_is_read_as_it_was_kept_before() {
        let episodes = vec![(1, 2), (2, 1)];
        let before = Pending::from_json("[[1,2],[2,1]]");
        assert_eq!(before, Pending { episodes: episodes.clone(), rescan: None });
        let rescan = Some(Rescan::new(7, 9, [(2, 1)].into(), &[Part::Seasons(vec![2])]));
        let both = Pending { episodes, rescan };
        assert_eq!(Pending::from_json(&json!(both).to_string()), both);
        assert_eq!(Pending::from_json("not json"), Pending::default());
    }
}
