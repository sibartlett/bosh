//! What matching writes (scanning.md#identifying and #fetching, steps 6 and
//! 7 of scanning.md#a-files-way-in): a work not yet identified becomes the
//! provider's, with the provider's ids and metadata, or is merged into the
//! work that already has one of those ids (catalog.md#identity-and-ids);
//! one a search couldn't match on its own waits in Needs a match, with
//! the candidates found.
//!
//! The `metadata` part asks providers outside any transaction, then writes
//! here: each write checks the work's `revision` is what it read, so a
//! result that's stale (the work matched or changed meanwhile) is dropped
//! (overview.md#work-and-the-scheduler).

use std::collections::HashMap;

use context::Context;
use serde_json::{Map, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::scanned::{availability, sort_title};
use crate::{Catalog, CatalogError, next_seq, now_ms};

/// A work waiting to be identified, as matching needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmatched {
    pub id: Uuid,
    /// Its kind: `movie` so far.
    pub kind: String,
    /// As its files' names say.
    pub title: String,
    pub year: Option<i64>,
    /// The provider ids it has, from its names: (`tmdb`, `949`).
    pub ids: Vec<(String, String)>,
    pub revision: i64,
    /// When its first copy arrived in the library: the newest go first.
    pub added: i64,
}

/// What a provider says a work is, to write.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// Every provider id: the provider's own first.
    pub ids: Vec<(String, String)>,
    pub title: String,
    pub original_title: Option<String>,
    pub summary: Option<String>,
    pub tagline: Option<String>,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub year: Option<i64>,
    /// Milliseconds.
    pub runtime: Option<i64>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub countries: Vec<String>,
    /// 0 to 10, and how many voted.
    pub rating: Option<f64>,
    pub votes: Option<i64>,
    pub artwork: Vec<NewArtwork>,
}

/// A provider's picture, not yet fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewArtwork {
    /// `poster`, `backdrop` (catalog.md#artwork).
    pub kind: String,
    pub url: String,
    pub language: Option<String>,
}

/// A candidate a search found, kept for Needs a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchCandidate {
    pub id: String,
    pub title: String,
    pub year: Option<i64>,
    pub score: i64,
}

/// What became of a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// The work is the provider's now.
    Matched,
    /// Another work had one of its ids: the work's copies (and anything
    /// people had of it) moved there, and the work went.
    Merged { into: Uuid },
    /// Another work has one of its ids, but the owner keeps the two apart:
    /// it waits in Needs a match.
    KeptApart,
    /// The work changed or went meanwhile: nothing was written.
    Stale,
}

/// What a listing shows of a work beyond its summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkFacts {
    /// `provider`, `owners_own` or `unidentified`.
    pub origin: String,
    pub original_title: Option<String>,
    pub summary: Option<String>,
    /// Its provider ids, by provider.
    pub ids: Vec<(String, String)>,
}

impl Catalog {
    /// Works of `kind` in `library` waiting to be identified, newest first,
    /// after `after` (the last one's `added` and id): those never tried, or
    /// last tried before `tried_before` (milliseconds since 1970).
    pub async fn unmatched_works(
        &self,
        library: Uuid,
        kind: &str,
        tried_before: i64,
        after: Option<(i64, Uuid)>,
        limit: u32,
    ) -> Result<Vec<Unmatched>, CatalogError> {
        let (after_added, after_id) = match after {
            Some((added, id)) => (Some(added), Some(id)),
            None => (None, None),
        };
        let limit = i64::from(limit);
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w.revision, COALESCE(lw.added, 0) AS "added!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND w.kind = ?2 AND w.origin = 'unidentified'
                 AND NOT EXISTS (SELECT 1 FROM match_attempts a WHERE a.work_id = w.id AND a.tried >= ?3)
                 AND (?4 IS NULL OR (COALESCE(lw.added, 0), w.id) < (?4, ?5))
               ORDER BY COALESCE(lw.added, 0) DESC, w.id DESC LIMIT ?6"#,
            library,
            kind,
            tried_before,
            after_added,
            after_id,
            limit
        )
        .fetch_all(&mut *read)
        .await?;
        let mut works = Vec::with_capacity(rows.len());
        for row in rows {
            let ids = ids_of(&mut read, row.id).await?;
            works.push(Unmatched {
                id: row.id,
                kind: row.kind,
                title: row.title,
                year: row.year,
                ids,
                revision: row.revision,
                added: row.added,
            });
        }
        Ok(works)
    }

    /// Writes what `provider` says `work` is, if the work is still waiting
    /// to be identified at `revision`. Fields come from the provider only
    /// where their value came from a source it outranks or equals
    /// (catalog.md#where-values-come-from).
    pub async fn write_match(
        &self,
        work: Uuid,
        revision: i64,
        provider: &str,
        found: &Metadata,
    ) -> Result<Written, CatalogError> {
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let Some(current) = sqlx::query!(r#"SELECT kind, origin, revision FROM works WHERE id = ?1"#, work)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(Written::Stale);
        };
        if current.revision != revision || current.origin != "unidentified" {
            return Ok(Written::Stale);
        }
        let kind = current.kind;
        let mut other = None;
        for (id_provider, value) in &found.ids {
            other = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids
                   WHERE provider = ?1 AND kind = ?2 AND value = ?3 AND work_id != ?4"#,
                id_provider,
                kind,
                value,
                work
            )
            .fetch_optional(&mut *tx)
            .await?;
            if other.is_some() {
                break;
            }
        }
        let seq = next_seq(&mut tx).await?;
        let written = match other {
            Some(into) if kept_apart(&mut tx, work, into).await? => {
                record_attempt(&mut tx, work, provider, &[], now).await?;
                sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
                    .execute(&mut *tx)
                    .await?;
                Written::KeptApart
            }
            Some(into) => {
                merge(&mut tx, work, into, seq, now).await?;
                // A work that had the id from its name but wasn't matched
                // yet takes the provider's metadata too.
                let origin =
                    sqlx::query_scalar!("SELECT origin FROM works WHERE id = ?1", into).fetch_one(&mut *tx).await?;
                if origin == "unidentified" {
                    apply(&mut tx, &self.context, into, &kind, found, seq, now).await?;
                }
                Written::Merged { into }
            }
            None => {
                apply(&mut tx, &self.context, work, &kind, found, seq, now).await?;
                Written::Matched
            }
        };
        tx.commit().await?;
        Ok(written)
    }

    /// `work` couldn't be matched on its own: it waits in Needs a match,
    /// with the best `candidates`, and isn't asked of providers again until
    /// the matcher's next try. False if the work changed or went
    /// meanwhile.
    pub async fn match_failed(
        &self,
        work: Uuid,
        revision: i64,
        provider: &str,
        candidates: &[MatchCandidate],
    ) -> Result<bool, CatalogError> {
        let now = now_ms(&self.context);
        let mut tx = self.db.write().await?;
        let still = sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1 AND revision = ?2 AND origin = 'unidentified'"#,
            work,
            revision
        )
        .fetch_optional(&mut *tx)
        .await?
        .is_some();
        if still {
            record_attempt(&mut tx, work, provider, candidates, now).await?;
            tx.commit().await?;
        }
        Ok(still)
    }

    /// What listings show of `works` beyond their summaries, by id; a work
    /// not there is left out.
    pub async fn work_facts(&self, works: &[Uuid]) -> Result<HashMap<Uuid, WorkFacts>, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let mut facts = HashMap::with_capacity(works.len());
        for &work in works {
            let Some(row) = sqlx::query!("SELECT origin, original_title, summary FROM works WHERE id = ?1", work)
                .fetch_optional(&mut *read)
                .await?
            else {
                continue;
            };
            let ids = ids_of(&mut read, work).await?;
            facts.insert(
                work,
                WorkFacts { origin: row.origin, original_title: row.original_title, summary: row.summary, ids },
            );
        }
        Ok(facts)
    }
}

async fn ids_of(read: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<Vec<(String, String)>, CatalogError> {
    Ok(sqlx::query!("SELECT provider, value FROM work_ids WHERE work_id = ?1 ORDER BY provider, value", work)
        .fetch_all(&mut **read)
        .await?
        .into_iter()
        .map(|row| (row.provider, row.value))
        .collect())
}

async fn kept_apart(tx: &mut Transaction<'static, Sqlite>, a: Uuid, b: Uuid) -> Result<bool, CatalogError> {
    let (low, high) = if a < b { (a, b) } else { (b, a) };
    Ok(sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM works_apart WHERE work_a = ?1 AND work_b = ?2"#, low, high)
        .fetch_optional(&mut **tx)
        .await?
        .is_some())
}

async fn record_attempt(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    provider: &str,
    candidates: &[MatchCandidate],
    now: i64,
) -> Result<(), CatalogError> {
    let candidates = Value::Array(
        candidates
            .iter()
            .map(|c| {
                let mut entry = Map::new();
                entry.insert("id".into(), c.id.clone().into());
                entry.insert("title".into(), c.title.clone().into());
                entry.insert("year".into(), c.year.into());
                entry.insert("score".into(), c.score.into());
                Value::Object(entry)
            })
            .collect(),
    )
    .to_string();
    sqlx::query!(
        "INSERT INTO match_attempts (work_id, tried, provider, candidates) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (work_id) DO UPDATE SET tried = excluded.tried, provider = excluded.provider,
             candidates = excluded.candidates",
        work,
        now,
        provider,
        candidates
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Moves what `from` has to `into`, the same work by an id they share
/// (catalog.md#identity-and-ids), and removes `from`. People's data `into`
/// already has for the same thing (a rating, progress in an edition) stays
/// as it is. Movies have no children; a kind with them merges them when
/// it's matched.
async fn merge(
    tx: &mut Transaction<'static, Sqlite>,
    from: Uuid,
    into: Uuid,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    sqlx::query!("UPDATE copies SET work_id = ?2, seq = ?3 WHERE work_id = ?1", from, into, seq)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE work_ids SET work_id = ?2 WHERE work_id = ?1", from, into).execute(&mut **tx).await?;
    sqlx::query!("UPDATE OR IGNORE work_aliases SET work_id = ?2 WHERE work_id = ?1", from, into)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE OR IGNORE work_states SET work_id = ?2, seq = ?3 WHERE work_id = ?1", from, into, seq)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE OR IGNORE progress SET work_id = ?2, seq = ?3 WHERE work_id = ?1", from, into, seq)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE history SET work_id = ?2 WHERE work_id = ?1", from, into).execute(&mut **tx).await?;
    sqlx::query!("UPDATE wants SET work_id = ?2, seq = ?3 WHERE work_id = ?1", from, into, seq)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE OR IGNORE collection_works SET work_id = ?2 WHERE work_id = ?1", from, into)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE OR IGNORE playlist_entries SET work_id = ?2 WHERE work_id = ?1", from, into)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("DELETE FROM works WHERE id = ?1", from).execute(&mut **tx).await?;
    sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", into, seq)
        .execute(&mut **tx)
        .await?;
    availability(tx, into, now).await?;
    Ok(())
}

/// Where a field's value came from, by rank: `owner` first
/// (catalog.md#where-values-come-from).
fn rank(source: &str) -> u8 {
    match source {
        "owner" => 0,
        "local" => 1,
        "embedded" => 2,
        "provider" => 3,
        _ => 4,
    }
}

/// Writes the provider's ids and metadata on `work`, which becomes the
/// provider's.
async fn apply(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    kind: &str,
    found: &Metadata,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    let current = sqlx::query!(
        r#"SELECT origin, title, original_title, summary, tagline, date, year, runtime, audience_rating, audience_votes,
                  field_sources, refresh_locked AS "locked!: bool"
           FROM works WHERE id = ?1"#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut sources = match serde_json::from_str::<Value>(&current.field_sources) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let unidentified = current.origin == "unidentified";
    let locked = current.locked;
    // Whether the provider may write `field`, and if so, it becomes the
    // provider's (a field not named in `field_sources` is). The scanner
    // marks a title and year read from a file's name `local`; until NFOs
    // are read (scanning.md#sidecars), nothing else gives a work not yet
    // identified a `local` value, so there they're taken as the name's
    // (`generated`), which a provider outranks.
    let mut may = |field: &str| -> bool {
        if locked {
            return false;
        }
        let source = sources.get(field).and_then(Value::as_str).unwrap_or("provider");
        let name_only = unidentified && source == "local" && matches!(field, "title" | "year");
        let ok = name_only || rank(source) >= rank("provider");
        if ok {
            sources.remove(field);
        }
        ok
    };
    let pick = |ok: bool, new: Option<String>, old: Option<String>| if ok { new.or(old) } else { old };
    let title = if may("title") { found.title.clone() } else { current.title };
    let original_title = pick(may("original_title"), found.original_title.clone(), current.original_title);
    let summary = pick(may("summary"), found.summary.clone(), current.summary);
    let tagline = pick(may("tagline"), found.tagline.clone(), current.tagline);
    let date = pick(may("date"), found.date.clone(), current.date);
    let year = if may("year") { found.year.or(current.year) } else { current.year };
    let runtime = if may("runtime") { found.runtime.or(current.runtime) } else { current.runtime };
    let (rating, votes) = if may("audience_rating") {
        (found.rating.or(current.audience_rating), found.votes.or(current.audience_votes))
    } else {
        (current.audience_rating, current.audience_votes)
    };
    let tags = [
        ("genre", may("genres"), &found.genres),
        ("studio", may("studios"), &found.studios),
        ("country", may("countries"), &found.countries),
    ];
    let field_sources = Value::Object(sources).to_string();
    let sort = sort_title(&title);
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = ?3, original_title = ?4, summary = ?5, tagline = ?6, date = ?7,
             year = ?8, runtime = ?9, audience_rating = ?10, audience_votes = ?11, field_sources = ?12,
             origin = 'provider', refreshed = ?13, revision = revision + 1, seq = ?14
         WHERE id = ?1",
        work,
        title,
        sort,
        original_title,
        summary,
        tagline,
        date,
        year,
        runtime,
        rating,
        votes,
        field_sources,
        now,
        seq
    )
    .execute(&mut **tx)
    .await?;
    for (provider, value) in &found.ids {
        sqlx::query!(
            "INSERT INTO work_ids (provider, kind, value, work_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
            provider,
            kind,
            value,
            work
        )
        .execute(&mut **tx)
        .await?;
    }
    for (tag, ok, values) in tags {
        if !ok || values.is_empty() {
            continue;
        }
        sqlx::query!("DELETE FROM work_tags WHERE work_id = ?1 AND kind = ?2", work, tag).execute(&mut **tx).await?;
        for (position, value) in values.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
                work,
                tag,
                value,
                position
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    if !found.artwork.is_empty() {
        sqlx::query!("DELETE FROM artwork WHERE work_id = ?1 AND source = 'provider'", work).execute(&mut **tx).await?;
        for (rank, picture) in found.artwork.iter().enumerate() {
            let id = context.new_id();
            let rank = i64::try_from(rank).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO artwork (id, work_id, kind, source, language, url, rank, chosen)
                 VALUES (?1, ?2, ?3, 'provider', ?4, ?5, ?6,
                         NOT EXISTS (SELECT 1 FROM artwork a WHERE a.work_id = ?2 AND a.kind = ?3 AND a.chosen = 1))",
                id,
                work,
                picture.kind,
                picture.language,
                picture.url,
                rank
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    sqlx::query!("DELETE FROM match_attempts WHERE work_id = ?1", work).execute(&mut **tx).await?;
    Ok(())
}
