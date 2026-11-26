//! Close calls (scanning.md#needs-a-match): works matched without a clear
//! lead, by a tie-breaker or by a score only a little ahead, each with
//! what settled it and the candidates that came near. They play and browse
//! as matched; Settings → Libraries lists them beside Needs a match for the
//! owner to check, until the owner fixes the match or says it's right.

use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::matched::{CloseCall, MatchCandidate, owners_copies};
use crate::{Catalog, CatalogError};

/// The most close calls the list reads; the rest are counted.
pub const CLOSE_CALLS_AT_MOST: usize = 100;

/// A work matched by a close call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub work: Uuid,
    /// Its title and year, as matched.
    pub title: String,
    pub year: Option<i64>,
    pub library: Uuid,
    pub library_name: String,
    /// Its first copy's first file: the location's root and the file's
    /// path in it; `None` for a work without files now.
    pub root: Option<String>,
    pub path: Option<String>,
    /// When it was matched, in milliseconds since 1970.
    pub decided: i64,
    /// The provider matched: `tmdb`.
    pub provider: String,
    pub call: CloseCall,
}

/// The close calls, and how many there are in all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloseCallList {
    pub items: Vec<Closed>,
    pub total: usize,
}

impl Catalog {
    /// The works matched by a close call, in `library` or every library,
    /// the latest first.
    pub async fn close_calls(&self, library: Option<Uuid>) -> Result<CloseCallList, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.title, w.year, lw.library_id AS "library!: Uuid", l.name AS library_name,
                      c.decided, c.provider, c.settled, c.chosen, c.runners_up
               FROM match_close_calls c JOIN works w ON w.id = c.work_id
               JOIN library_works lw ON lw.work_id = w.id JOIN libraries l ON l.id = lw.library_id
               WHERE w.origin = 'provider' AND (?1 IS NULL OR lw.library_id = ?1)
               ORDER BY c.decided DESC, w.id DESC, l.name, l.id"#,
            library
        )
        .fetch_all(&mut *read)
        .await?;
        let mut seen = std::collections::HashSet::new();
        let rows: Vec<_> = rows.into_iter().filter(|row| seen.insert(row.id)).collect();
        let total = rows.len();
        let mut items = Vec::with_capacity(total.min(CLOSE_CALLS_AT_MOST));
        for row in rows.into_iter().take(CLOSE_CALLS_AT_MOST) {
            let Some(chosen) =
                serde_json::from_str::<Value>(&row.chosen).ok().as_ref().and_then(MatchCandidate::from_json)
            else {
                continue;
            };
            let file = sqlx::query!(
                r#"SELECT l.root, f.path FROM copies c JOIN copy_parts p ON p.copy_id = c.id
                   JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                   WHERE c.work_id = ?1 AND l.library_id = ?2
                   ORDER BY c.added, c.id, p.position LIMIT 1"#,
                row.id,
                row.library
            )
            .fetch_optional(&mut *read)
            .await?;
            items.push(Closed {
                work: row.id,
                title: row.title,
                year: row.year,
                library: row.library,
                library_name: row.library_name,
                root: file.as_ref().map(|f| f.root.clone()),
                path: file.map(|f| f.path),
                decided: row.decided,
                provider: row.provider,
                call: CloseCall {
                    settled: row.settled,
                    chosen,
                    runners_up: MatchCandidate::list_from(&row.runners_up),
                },
            });
        }
        Ok(CloseCallList { items, total })
    }

    /// The owner says `work`'s close call is right: it leaves the list, and
    /// its copies are the work's by the owner, as a match chosen by hand's
    /// are, so no later scan or match second-guesses it. The libraries it's
    /// in; `None` if it had no close call.
    pub async fn close_call_right(&self, work: Uuid) -> Result<Option<Vec<Uuid>>, CatalogError> {
        let mut tx = self.db.write().await?;
        let gone = sqlx::query!("DELETE FROM match_close_calls WHERE work_id = ?1", work).execute(&mut *tx).await?;
        if gone.rows_affected() == 0 {
            return Ok(None);
        }
        owners_copies(&mut tx, work).await?;
        let libraries = sqlx::query_scalar!(
            r#"SELECT library_id AS "l!: Uuid" FROM library_works WHERE work_id = ?1 ORDER BY library_id"#,
            work
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(libraries))
    }
}

/// Keeps `close` as `work`'s close call, matched by `provider` at `now`.
pub(crate) async fn record(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    provider: &str,
    close: &CloseCall,
    now: i64,
) -> Result<(), CatalogError> {
    let chosen = close.chosen.to_json().to_string();
    let runners_up = Value::Array(close.runners_up.iter().map(MatchCandidate::to_json).collect()).to_string();
    sqlx::query!(
        "INSERT INTO match_close_calls (work_id, decided, provider, settled, chosen, runners_up)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (work_id) DO UPDATE SET decided = excluded.decided, provider = excluded.provider,
             settled = excluded.settled, chosen = excluded.chosen, runners_up = excluded.runners_up",
        work,
        now,
        provider,
        close.settled,
        chosen,
        runners_up
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
