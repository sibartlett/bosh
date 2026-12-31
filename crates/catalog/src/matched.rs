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

use std::collections::{HashMap, HashSet};

use context::Context;
use serde_json::{Map, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::artwork::{FETCH_AGAIN_AT_MOST, FETCH_AGAIN_FOR_GOOD, UNLISTED};
use crate::people::{NewCredit, write_credits};
use crate::scanned::{availability, sort_title};
use crate::{Catalog, CatalogError, next_seq};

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
    /// The language it was made in (`en`, `ja`), kept in its details: the
    /// audio a profile on "The original language" hears
    /// (playback.md#audio).
    pub original_language: Option<String>,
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
    /// The age rating it takes, with the country it was given in: the
    /// library's, or another's when it has none there (`US`, `R`).
    pub content_rating: Option<(String, String)>,
    /// The country it was fetched for (the library's), when known: a
    /// rating from another stands in until it has one there.
    pub rating_wanted: Option<String>,
    /// Its age ratings in every country the provider has, kept for
    /// profiles that use another system.
    pub content_ratings: Vec<(String, String)>,
    /// Who's in it and who made it.
    pub credits: Vec<NewCredit>,
    /// The language its text is in (the library's), when it's known: the
    /// work's becomes it, and new people's.
    pub language: Option<String>,
    /// The box set it's in, as its provider says (a movie's TMDB
    /// collection).
    pub box_set: Option<crate::BoxSet>,
    /// The works a movie or show's provider relates it to; `None` when it
    /// didn't say, which keeps those it had, unless it's another match.
    pub related: Option<crate::Related>,
}

/// A provider's picture, not yet fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewArtwork {
    /// `poster`, `backdrop`, `logo` (catalog.md#artwork).
    pub kind: String,
    pub url: String,
    pub language: Option<String>,
    /// A logo's language tier: 0 the library's language, 1 the work's
    /// original one, 2 any. A light logo goes ahead of dark ones only
    /// within its tier ([`rank_logos`]). `None` for other kinds.
    pub tier: Option<u8>,
}

/// A candidate a search found, kept for Needs a match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchCandidate {
    pub id: String,
    pub title: String,
    pub year: Option<i64>,
    pub score: i64,
    /// Where the provider keeps its poster, small.
    pub poster: Option<String>,
    /// Why it scored as it did, best signals first.
    pub reasons: Vec<MatchReason>,
    /// How many have rated it on the provider, where that was given.
    pub votes: Option<i64>,
    /// Its runtime in minutes, where it was asked for.
    pub runtime: Option<i64>,
    /// Whether that runtime is near the copy's duration, where both were
    /// known when it was decided.
    pub runtime_agrees: Option<bool>,
    /// The copy's runtime ruled it out, whatever else it has (its votes):
    /// its runtime isn't near, and another's is or it was taken by its
    /// title alone.
    pub ruled_out: bool,
}

/// How long a work's copies are, as far as the probe has read them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyLengths {
    /// The durations of its copies that have one, in milliseconds.
    pub durations: Vec<i64>,
    /// When the newest copy with a file the probe is yet to read arrived,
    /// in milliseconds since 1970; `None` when there's no such file.
    pub probing_since: Option<i64>,
}

/// A match taken without a clear lead (scanning.md#needs-a-match): listed
/// beside Needs a match for the owner to check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloseCall {
    /// What settled it: `score`, `title`, `runtime`, `year`, `accents`,
    /// `votes`, `popularity` or `order`.
    pub settled: String,
    /// The candidate taken.
    pub chosen: MatchCandidate,
    /// The others that came near, best first.
    pub runners_up: Vec<MatchCandidate>,
    /// Settled without the copy's runtime by what it comes before (accents,
    /// votes, popularity, the provider's order, the year) while the probe was yet
    /// to read it: decided again once it has
    /// ([`Catalog::close_calls_to_revisit`]).
    pub revisit: bool,
}

/// One reason a candidate scored as it did (scanning.md#needs-a-match):
/// `title_same`, `title_partly`, `title_different`, `year_same`,
/// `year_one_off`, `year_off`, `year_unknown`, or `entered` for one the
/// owner looked up by its id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchReason {
    pub kind: String,
    /// Whether it counts for the candidate.
    pub good: bool,
    /// How many years off, where that's what it says.
    pub years_off: Option<i64>,
}

impl MatchCandidate {
    /// As kept in `match_attempts.candidates`.
    pub(crate) fn to_json(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("id".into(), self.id.clone().into());
        entry.insert("title".into(), self.title.clone().into());
        entry.insert("year".into(), self.year.into());
        entry.insert("score".into(), self.score.into());
        if let Some(poster) = &self.poster {
            entry.insert("poster".into(), poster.clone().into());
        }
        let reasons = self
            .reasons
            .iter()
            .map(|r| {
                let mut reason = Map::new();
                reason.insert("kind".into(), r.kind.clone().into());
                reason.insert("good".into(), r.good.into());
                if let Some(years) = r.years_off {
                    reason.insert("years_off".into(), years.into());
                }
                Value::Object(reason)
            })
            .collect();
        entry.insert("reasons".into(), Value::Array(reasons));
        if let Some(votes) = self.votes {
            entry.insert("votes".into(), votes.into());
        }
        if let Some(runtime) = self.runtime {
            entry.insert("runtime".into(), runtime.into());
        }
        if let Some(agrees) = self.runtime_agrees {
            entry.insert("runtime_agrees".into(), agrees.into());
        }
        if self.ruled_out {
            entry.insert("ruled_out".into(), true.into());
        }
        Value::Object(entry)
    }

    /// Those kept in `match_attempts.candidates`; what can't be read is
    /// left out.
    pub(crate) fn list_from(text: &str) -> Vec<Self> {
        let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(text) else {
            return Vec::new();
        };
        entries.iter().filter_map(Self::from_json).collect()
    }

    /// One kept as JSON; `None` if it can't be read.
    pub(crate) fn from_json(entry: &Value) -> Option<Self> {
        let text = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            id: text(entry, "id")?,
            title: text(entry, "title")?,
            year: entry.get("year").and_then(Value::as_i64),
            score: entry.get("score").and_then(Value::as_i64).unwrap_or(0),
            poster: text(entry, "poster"),
            reasons: entry
                .get("reasons")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    Some(MatchReason {
                        kind: text(r, "kind")?,
                        good: r.get("good").and_then(Value::as_bool).unwrap_or(false),
                        years_off: r.get("years_off").and_then(Value::as_i64),
                    })
                })
                .collect(),
            votes: entry.get("votes").and_then(Value::as_i64),
            runtime: entry.get("runtime").and_then(Value::as_i64),
            runtime_agrees: entry.get("runtime_agrees").and_then(Value::as_bool),
            ruled_out: entry.get("ruled_out").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

/// What became of a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// The work is the provider's now.
    Matched,
    /// Another work had one of its ids: the work's copies (and anything
    /// people had of it) moved there, and the work went. A refresh brings
    /// the other to the work instead: `into` is the work itself.
    Merged { into: Uuid },
    /// Another work has one of its ids, but the owner keeps the two apart:
    /// a match waits in Needs a match. A refresh is written without that
    /// id, as it is when the other is matched to its own entry or is the
    /// owner's.
    KeptApart,
    /// The work changed or went meanwhile: nothing was written.
    Stale,
}

/// A work matched to a provider, as a refresh needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedWork {
    pub id: Uuid,
    /// Its kind: `movie` so far.
    pub kind: String,
    /// Its provider ids.
    pub ids: Vec<(String, String)>,
    pub revision: i64,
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
    /// Its genres, in the provider's order.
    pub genres: Vec<String>,
    /// Public tags from sidecars. Access labels are separate.
    pub tags: Vec<String>,
    /// Its age rating, and the country it's for.
    pub content_rating: Option<String>,
    pub rating_country: Option<String>,
    /// Its release, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// A show's: `continuing`, `ended` or `canceled`, once matched.
    pub status: Option<String>,
}

impl Catalog {
    /// The libraries holding `work`'s title (its show, for an episode)
    /// while it's yet to be matched, and not tried in the last
    /// `tried_before`: its title opened, matching them goes first.
    pub async fn libraries_to_match(&self, work: Uuid, tried_before: i64) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT lw.library_id AS "id!: Uuid"
               FROM works w JOIN works r ON r.id = w.root_id JOIN library_works lw ON lw.work_id = r.id
               WHERE w.id = ?1 AND r.origin = 'unidentified'
                 AND NOT EXISTS (SELECT 1 FROM match_attempts a WHERE a.work_id = r.id AND a.tried >= ?2)"#,
            work,
            tried_before
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// The title of `work` (its show, for an episode or a season) while it's
    /// one of [`Catalog::unmatched_works`] of `library`: worked out as it's
    /// asked, as a scan may have moved the work since it was opened.
    pub async fn unmatched_title(
        &self,
        library: Uuid,
        work: Uuid,
        kind: &str,
        tried_before: i64,
    ) -> Result<Vec<Unmatched>, CatalogError> {
        self.unmatched_in(library, kind, Some(work), tried_before, None, 1).await
    }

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
        self.unmatched_in(library, kind, None, tried_before, after, limit).await
    }

    async fn unmatched_in(
        &self,
        library: Uuid,
        kind: &str,
        only: Option<Uuid>,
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
                 AND (?7 IS NULL OR w.id = (SELECT root_id FROM works WHERE id = ?7))
               ORDER BY COALESCE(lw.added, 0) DESC, w.id DESC LIMIT ?6"#,
            library,
            kind,
            tried_before,
            after_added,
            after_id,
            limit,
            only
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

    /// Works of `kind` in `library` matched to a provider and not locked
    /// against refreshes, after `after`, in the order of their ids. A work
    /// also in a library of another language or country is left out: its
    /// text is the same row, which a refresh for one would take from the
    /// other.
    pub async fn matched_works(
        &self,
        library: Uuid,
        kind: &str,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<MatchedWork>, CatalogError> {
        self.matched_in(library, kind, None, after, limit).await
    }

    /// `work`, if it's one of [`Catalog::matched_works`] of `library`
    /// still: as it is now.
    pub async fn matched_work(
        &self,
        library: Uuid,
        kind: &str,
        work: Uuid,
    ) -> Result<Option<MatchedWork>, CatalogError> {
        Ok(self.matched_in(library, kind, Some(work), None, 1).await?.pop())
    }

    async fn matched_in(
        &self,
        library: Uuid,
        kind: &str,
        only: Option<Uuid>,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<MatchedWork>, CatalogError> {
        let limit = i64::from(limit);
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.revision FROM works w
               WHERE w.origin = 'provider' AND w.kind = ?2 AND w.refresh_locked = 0
                 AND EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.library_id = ?1)
                 AND NOT EXISTS (SELECT 1 FROM library_works o JOIN libraries l ON l.id = o.library_id
                                 JOIN libraries this ON this.id = ?1
                                 WHERE o.work_id = w.id AND o.library_id != ?1
                                   AND (l.language != this.language OR l.country != this.country))
                 AND (?3 IS NULL OR w.id > ?3) AND (?5 IS NULL OR w.id = ?5)
               ORDER BY w.id LIMIT ?4"#,
            library,
            kind,
            after,
            limit,
            only
        )
        .fetch_all(&mut *read)
        .await?;
        let mut works = Vec::with_capacity(rows.len());
        for row in rows {
            let ids = ids_of(&mut read, row.id).await?;
            works.push(MatchedWork { id: row.id, kind: row.kind, ids, revision: row.revision });
        }
        Ok(works)
    }

    /// Writes what `provider` says `work` is, if the work is still waiting
    /// to be identified as it was read: at its revision, with the ids it
    /// had (a scan may give it one from a new file's name meanwhile, which
    /// is then looked up instead). Fields come from the provider only where
    /// their value came from a source it outranks or equals
    /// (catalog.md#where-values-come-from).
    pub async fn write_match(
        &self,
        work: &Unmatched,
        provider: &str,
        found: &Metadata,
    ) -> Result<Written, CatalogError> {
        self.write_match_with(work, provider, found, None).await
    }

    /// [`Catalog::write_match`], and, for a match taken without a clear
    /// lead, the close call to list for the owner to check: a movie's kept
    /// with each of the copies it matched, in the work matched or the one
    /// they went into (whose other copies' match was settled already); a
    /// show's with the show, unless it went into another.
    pub async fn write_match_with(
        &self,
        work: &Unmatched,
        provider: &str,
        found: &Metadata,
        close: Option<&CloseCall>,
    ) -> Result<Written, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        if !as_read(&mut tx, work).await? {
            return Ok(Written::Stale);
        }
        let mut other = None;
        for (id_provider, value) in &found.ids {
            other = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids
                   WHERE provider = ?1 AND kind = ?2 AND value = ?3 AND work_id != ?4"#,
                id_provider,
                work.kind,
                value,
                work.id
            )
            .fetch_optional(&mut *tx)
            .await?;
            if other.is_some() {
                break;
            }
        }
        let written = match other {
            Some(into) if kept_apart(&mut tx, work.id, into).await? => {
                record_attempt(&mut tx, work.id, provider, Some(&[]), now).await?;
                Written::KeptApart
            }
            Some(into) => {
                // A movie's copies keep their close call where they go.
                let of = match close {
                    Some(_) if work.kind != "show" => crate::close_calls::matched_by(&mut tx, work.id, "movie").await?,
                    _ => Vec::new(),
                };
                let seq = next_seq(&mut tx).await?;
                merge(&mut tx, work.id, into, seq, now).await?;
                // Not decided again (scanning.md#needs-a-match): the work
                // it went into had the id before it, matched or by name.
                if let Some(close) = close {
                    let close = CloseCall { revisit: false, ..close.clone() };
                    let asked = (work.title.as_str(), work.year);
                    crate::close_calls::record(&mut tx, &self.context, &of, provider, &close, asked, now).await?;
                    // Nor are those of the work's own copies: it's no longer
                    // theirs alone (they wait for the owner).
                    sqlx::query!(
                        "UPDATE match_close_calls SET revisit = 0 WHERE copy_id IN (SELECT id FROM copies WHERE work_id = ?1)",
                        into
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                crate::local::local_artwork(&mut tx, &self.context, into).await?;
                // A work that had the id from its name but wasn't matched
                // yet takes the provider's metadata too.
                let origin =
                    sqlx::query_scalar!("SELECT origin FROM works WHERE id = ?1", into).fetch_one(&mut *tx).await?;
                if origin == "unidentified" {
                    apply(&mut tx, &self.context, into, &work.kind, provider, found, false, seq, now).await?;
                }
                Written::Merged { into }
            }
            None => {
                let seq = next_seq(&mut tx).await?;
                apply(&mut tx, &self.context, work.id, &work.kind, provider, found, false, seq, now).await?;
                if let Some(close) = close {
                    let asked = (work.title.as_str(), work.year);
                    let of = crate::close_calls::matched_by(&mut tx, work.id, &work.kind).await?;
                    crate::close_calls::record(&mut tx, &self.context, &of, provider, close, asked, now).await?;
                }
                Written::Matched
            }
        };
        tx.commit().await?;
        Ok(written)
    }

    /// How long `work`'s copies are, as far as the probe has read them:
    /// for telling namesakes apart by their runtime.
    pub async fn copy_lengths(&self, work: Uuid) -> Result<CopyLengths, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let durations = sqlx::query_scalar!(
            r#"SELECT duration AS "d!: i64" FROM copies WHERE work_id = ?1 AND duration IS NOT NULL ORDER BY added, id"#,
            work
        )
        .fetch_all(&mut *read)
        .await?;
        // A file the probe is yet to read, and will: not tried yet, or
        // tried again later (couldn't be read now); not a `.strm` file
        // (probed at its first play), not missing, its folder online.
        let probing_since = sqlx::query_scalar!(
            r#"SELECT MAX(c.added) AS "a: i64" FROM copies c JOIN copy_parts p ON p.copy_id = c.id
               JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
               WHERE c.work_id = ?1 AND f.probe IS NULL AND f.probe_error IS NULL
                 AND (f.probe_tries = 0 OR f.probe_retry_at IS NOT NULL)
                 AND f.strm_address IS NULL AND f.missing_since IS NULL AND l.reachable = 1"#,
            work
        )
        .fetch_one(&mut *read)
        .await?;
        Ok(CopyLengths { durations, probing_since })
    }

    /// Writes what `provider` says the work `work` is, if it's still at
    /// `revision`: a refresh of the work it's matched to, or, with
    /// `rematch`, another match, chosen by an administrator (Fix the
    /// match, or a choice in Needs a match). Another match replaces the
    /// ids the work had, and the provider's fields even where the new one
    /// has nothing; what the owner set stays. A work another already has
    /// one of the ids of is merged into it, unless they're kept apart
    /// (catalog.md#identity-and-ids). A refresh never merges the work
    /// away: one that finds the other waiting for its match (and not placed
    /// by the owner) brings that one here, and otherwise is written without
    /// the id the other holds.
    pub async fn write_metadata(
        &self,
        work: Uuid,
        revision: i64,
        provider: &str,
        found: &Metadata,
        rematch: bool,
    ) -> Result<Written, CatalogError> {
        let mut tx = self.db.write().await?;
        let written = self.metadata_in(&mut tx, work, revision, provider, found, rematch).await?;
        // A match kept apart is undone: it took the work's ids before it
        // found the other. A refresh kept apart wrote what it could.
        if !(rematch && written == Written::KeptApart) {
            tx.commit().await?;
            self.told_my_list_moves().await;
        }
        Ok(written)
    }

    /// [`Catalog::write_metadata`]'s writes, in `tx`, left to the caller to
    /// commit.
    pub(crate) async fn metadata_in(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        work: Uuid,
        revision: i64,
        provider: &str,
        found: &Metadata,
        rematch: bool,
    ) -> Result<Written, CatalogError> {
        let now = self.context.now_ms();
        let Some(row) =
            sqlx::query!(r#"SELECT kind, origin FROM works WHERE id = ?1 AND revision = ?2"#, work, revision)
                .fetch_optional(&mut **tx)
                .await?
        else {
            return Ok(Written::Stale);
        };
        // A refresh is of a work matched already.
        if !rematch && row.origin != "provider" {
            return Ok(Written::Stale);
        }
        if rematch {
            sqlx::query!("DELETE FROM work_ids WHERE work_id = ?1", work).execute(&mut **tx).await?;
            // The owner has looked: the work's close calls are settled.
            crate::close_calls::forget(tx, work).await?;
        }
        let mut other = None;
        for (id_provider, value) in &found.ids {
            other = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids
                   WHERE provider = ?1 AND kind = ?2 AND value = ?3 AND work_id != ?4"#,
                id_provider,
                row.kind,
                value,
                work
            )
            .fetch_optional(&mut **tx)
            .await?;
            if other.is_some() {
                break;
            }
        }
        let written = match other {
            Some(other) if rematch && kept_apart(tx, work, other).await? => return Ok(Written::KeptApart),
            // A refresh found the work another holds an id of waiting for
            // its match, and not placed by the owner: that one is this one,
            // and comes here (catalog.md#identity-and-ids), as matching
            // would bring it.
            Some(other) if !rematch && !kept_apart(tx, work, other).await? && waiting(tx, other).await? => {
                let seq = next_seq(tx).await?;
                merge(tx, other, work, seq, now).await?;
                crate::local::local_artwork(tx, &self.context, work).await?;
                apply(tx, &self.context, work, &row.kind, provider, found, false, seq, now).await?;
                Written::Merged { into: work }
            }
            // Otherwise a refresh writes what it can, and the id stays the
            // other's: two works each matched to their own entry, or the
            // owner's, are told apart by the owner, not merged by a refresh.
            Some(other) if !rematch => {
                tracing::info!(%work, %other, "a refresh found another work holding one of its ids: kept apart");
                let seq = next_seq(tx).await?;
                apply(tx, &self.context, work, &row.kind, provider, found, false, seq, now).await?;
                Written::KeptApart
            }
            // Another match, chosen by hand: the work goes there.
            Some(into) => {
                let seq = next_seq(tx).await?;
                // The owner's choice goes with its copies (scanning.md#identifying).
                sqlx::query!("UPDATE copies SET work_by_owner = 1 WHERE work_id = ?1", work).execute(&mut **tx).await?;
                merge(tx, work, into, seq, now).await?;
                sqlx::query!("UPDATE works SET match_by_owner = 1 WHERE id = ?1 AND kind = 'show'", into)
                    .execute(&mut **tx)
                    .await?;
                crate::local::local_artwork(tx, &self.context, into).await?;
                // A work that had the id from its name but wasn't matched
                // yet takes the provider's metadata, as matching does.
                if origin_of(tx, into).await? == "unidentified" {
                    apply(tx, &self.context, into, &row.kind, provider, found, true, seq, now).await?;
                }
                Written::Merged { into }
            }
            None => {
                let seq = next_seq(tx).await?;
                apply(tx, &self.context, work, &row.kind, provider, found, rematch, seq, now).await?;
                if rematch {
                    // The owner's choice is never second-guessed by matching
                    // (scanning.md#identifying).
                    owners_copies(tx, work).await?;
                }
                Written::Matched
            }
        };
        Ok(written)
    }

    /// `work`'s kind, if it's there.
    pub async fn work_kind(&self, work: Uuid) -> Result<Option<String>, CatalogError> {
        Ok(sqlx::query_scalar!("SELECT kind FROM works WHERE id = ?1", work).fetch_optional(self.db.read()).await?)
    }

    /// `work`'s revision: what a write of its metadata checks.
    pub async fn work_revision(&self, work: Uuid) -> Result<Option<i64>, CatalogError> {
        Ok(sqlx::query_scalar!("SELECT revision FROM works WHERE id = ?1", work).fetch_optional(self.db.read()).await?)
    }

    /// `work` couldn't be matched on its own: it waits in Needs a match,
    /// with the best `candidates` (`None` keeps those an earlier try found:
    /// the provider's answer couldn't be read), and isn't asked of
    /// providers again until the matcher's next try. False if the work
    /// changed or went meanwhile.
    pub async fn match_failed(
        &self,
        work: &Unmatched,
        provider: &str,
        candidates: Option<&[MatchCandidate]>,
    ) -> Result<bool, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let still = as_read(&mut tx, work).await?;
        if still {
            record_attempt(&mut tx, work.id, provider, candidates, now).await?;
            tx.commit().await?;
        }
        Ok(still)
    }

    /// What listings show of `works` beyond their summaries, by id; a work
    /// not there (merged away meanwhile) is left out.
    pub async fn work_facts(&self, works: &[Uuid]) -> Result<HashMap<Uuid, WorkFacts>, CatalogError> {
        let wanted = crate::ids_json(works);
        let mut read = self.db.read().begin().await?;
        let mut facts: HashMap<Uuid, WorkFacts> = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", origin, original_title, summary, content_rating, rating_country,
                      date, status FROM works
               WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|row| {
            let facts = WorkFacts {
                origin: row.origin,
                original_title: row.original_title,
                summary: row.summary,
                ids: Vec::new(),
                genres: Vec::new(),
                tags: Vec::new(),
                content_rating: row.content_rating,
                rating_country: row.rating_country,
                date: row.date,
                status: row.status,
            };
            (row.id, facts)
        })
        .collect();
        let ids = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", provider, value FROM work_ids
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1)) ORDER BY provider, value"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        for row in ids {
            if let Some(work) = facts.get_mut(&row.work) {
                work.ids.push((row.provider, row.value));
            }
        }
        let tags = sqlx::query!(
            r#"SELECT work_id AS "work!: Uuid", kind, value FROM work_tags
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1)) AND kind IN ('genre', 'tag')
               ORDER BY work_id, position, value"#,
            wanted
        )
        .fetch_all(&mut *read)
        .await?;
        for row in tags {
            if let Some(work) = facts.get_mut(&row.work) {
                if row.kind == "genre" {
                    work.genres.push(row.value);
                } else {
                    work.tags.push(row.value);
                }
            }
        }
        Ok(facts)
    }
}

/// The provider's rating with its votes, or `None` when it's from no
/// votes: TMDB gives 0 for a title nobody has rated, with a count of 0 or
/// none. Such a rating is never kept, so no listing, sort or rule takes it
/// for a score.
fn scored(rating: Option<f64>, votes: Option<i64>) -> Option<(f64, Option<i64>)> {
    let rating = rating?;
    let voted = match votes {
        Some(votes) => votes > 0,
        None => rating > 0.0,
    };
    voted.then_some((rating, votes))
}

/// The audience rating and votes a match writes, from what the provider
/// scored (`found`) and what's kept: always as a pair, so a new rating never
/// goes with the old one's votes. A refresh without a score keeps the one
/// kept; another match (`replace`), its own or none.
fn audience_pair(
    found: Option<(f64, Option<i64>)>,
    current: (Option<f64>, Option<i64>),
    replace: bool,
) -> (Option<f64>, Option<i64>) {
    match found {
        Some((rating, votes)) => (Some(rating), votes),
        None if replace => (None, None),
        None => current,
    }
}

/// `work`'s copies are its by the owner, who chose it; a show is marked
/// so itself, its episodes' copies still moving as their names say.
pub(crate) async fn owners_copies(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    sqlx::query!("UPDATE copies SET work_by_owner = 1 WHERE work_id = ?1", work).execute(&mut **tx).await?;
    sqlx::query!("UPDATE works SET match_by_owner = 1 WHERE id = ?1 AND kind = 'show'", work)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Whether the ids of `work`, waiting for its match, were put on it
/// ([`Catalog::put_match`]), rather than read from its files' names or an
/// NFO: nothing else makes one still waiting the owner's, as a match the
/// owner chooses is written at once.
pub(crate) async fn ids_put(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<bool, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1
             AND (match_by_owner = 1 OR EXISTS (SELECT 1 FROM copies WHERE work_id = ?1 AND work_by_owner = 1
                                                  AND origin = 'scanned'))"#,
        work
    )
    .fetch_optional(&mut **tx)
    .await?
    .is_some())
}

/// Whether `work` is still waiting to be identified as it was read: at its
/// revision, with the same ids.
pub(crate) async fn as_read(tx: &mut Transaction<'static, Sqlite>, work: &Unmatched) -> Result<bool, CatalogError> {
    let still = sqlx::query_scalar!(
        r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1 AND revision = ?2 AND origin = 'unidentified'"#,
        work.id,
        work.revision
    )
    .fetch_optional(&mut **tx)
    .await?
    .is_some();
    Ok(still && ids_of(tx, work.id).await? == work.ids)
}

pub(crate) async fn ids_of(
    read: &mut Transaction<'static, Sqlite>,
    work: Uuid,
) -> Result<Vec<(String, String)>, CatalogError> {
    Ok(sqlx::query!("SELECT provider, value FROM work_ids WHERE work_id = ?1 ORDER BY provider, value", work)
        .fetch_all(&mut **read)
        .await?
        .into_iter()
        .map(|row| (row.provider, row.value))
        .collect())
}

/// Whether `work` is waiting for its match, with no copy the owner placed
/// there.
async fn waiting(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<bool, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1 AND origin = 'unidentified'
             AND match_by_owner = 0 AND NOT EXISTS (SELECT 1 FROM copies WHERE work_id = ?1 AND work_by_owner = 1)"#,
        work
    )
    .fetch_optional(&mut **tx)
    .await?
    .is_some())
}

async fn origin_of(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<String, CatalogError> {
    Ok(sqlx::query_scalar!("SELECT origin FROM works WHERE id = ?1", work).fetch_one(&mut **tx).await?)
}

pub(crate) async fn kept_apart(tx: &mut Transaction<'static, Sqlite>, a: Uuid, b: Uuid) -> Result<bool, CatalogError> {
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
    candidates: Option<&[MatchCandidate]>,
    now: i64,
) -> Result<(), CatalogError> {
    let candidates =
        candidates.map(|candidates| Value::Array(candidates.iter().map(MatchCandidate::to_json).collect()).to_string());
    sqlx::query!(
        "INSERT INTO match_attempts (work_id, tried, provider, candidates) VALUES (?1, ?2, ?3, coalesce(?4, '[]'))
         ON CONFLICT (work_id) DO UPDATE SET tried = excluded.tried, provider = excluded.provider,
             candidates = coalesce(?4, candidates)",
        work,
        now,
        provider,
        candidates
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Puts the labels of the work `from` on `into` too, after its own, all but
/// `but`. Those it didn't have.
pub(crate) async fn labels_too(
    tx: &mut Transaction<'static, Sqlite>,
    from: Uuid,
    into: Uuid,
    but: &[&str],
) -> Result<Vec<String>, CatalogError> {
    let but = serde_json::to_string(but).unwrap_or_default();
    Ok(sqlx::query_scalar!(
        "INSERT OR IGNORE INTO work_tags (work_id, kind, value, position)
         SELECT ?2, kind, value,
                position + (SELECT IFNULL(MAX(position), -1) + 1 FROM work_tags WHERE work_id = ?2 AND kind = 'label')
         FROM work_tags WHERE work_id = ?1 AND kind = 'label' AND value NOT IN (SELECT value FROM json_each(?3))
         RETURNING value",
        from,
        into,
        but
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Moves what `from` has to `into`, the same work by an id they share
/// (catalog.md#identity-and-ids), and removes `from`. People's data `into`
/// already has for the same thing (a rating, progress in an edition) stays
/// as it is. Movies have no children; a kind with them merges them when
/// it's matched.
pub(crate) async fn merge(
    tx: &mut Transaction<'static, Sqlite>,
    from: Uuid,
    into: Uuid,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    // A show the owner matched by hand stays so, merged.
    sqlx::query!(
        "UPDATE works SET match_by_owner = 1 WHERE id = ?2 AND (SELECT match_by_owner FROM works WHERE id = ?1) = 1",
        from,
        into
    )
    .execute(&mut **tx)
    .await?;
    // A show's seasons, and a season's episodes, first: a work goes only
    // after its children.
    crate::shows::merge_children(tx, from, into, seq, now).await?;
    sqlx::query!("UPDATE copies SET work_id = ?2, seq = ?3 WHERE work_id = ?1", from, into, seq)
        .execute(&mut **tx)
        .await?;
    sqlx::query!("UPDATE work_ids SET work_id = ?2 WHERE work_id = ?1", from, into).execute(&mut **tx).await?;
    sqlx::query!("UPDATE OR IGNORE work_aliases SET work_id = ?2 WHERE work_id = ?1", from, into)
        .execute(&mut **tx)
        .await?;
    // People's data is counted per profile (catalog.md#changes), each
    // profile's moved rows at its counter's next value.
    let profiles = sqlx::query_scalar!(
        r#"SELECT profile_id AS "p!: Uuid" FROM work_states WHERE work_id = ?1
           UNION SELECT profile_id FROM progress WHERE work_id = ?1"#,
        from
    )
    .fetch_all(&mut **tx)
    .await?;
    for profile in profiles {
        let changed = sqlx::query_scalar!(
            r#"INSERT INTO profile_seq (profile_id, value) VALUES (?1, 1)
               ON CONFLICT (profile_id) DO UPDATE SET value = value + 1 RETURNING value AS "v!: i64""#,
            profile
        )
        .fetch_one(&mut **tx)
        .await?;
        // Where `into` has its own row, `from`'s marks carry to it: watched,
        // its plays added, the latest watched, its place in My List (the
        // earlier), and its rating, tracks, edition and following where
        // `into` has none.
        sqlx::query!(
            "UPDATE work_states AS i
             SET watched = MAX(i.watched, f.watched),
                 times_watched = i.times_watched + f.times_watched,
                 last_watched = COALESCE(MAX(i.last_watched, f.last_watched), i.last_watched, f.last_watched),
                 listed = COALESCE(MIN(i.listed, f.listed), i.listed, f.listed),
                 rated = CASE WHEN i.rating IS NULL THEN f.rated ELSE i.rated END,
                 rating = IFNULL(i.rating, f.rating),
                 tracks = IFNULL(i.tracks, f.tracks),
                 edition_key = IFNULL(i.edition_key, f.edition_key),
                 following = IFNULL(i.following, f.following)
             FROM work_states AS f
             WHERE i.work_id = ?2 AND i.profile_id = ?3 AND f.work_id = ?1 AND f.profile_id = ?3",
            from,
            into,
            profile
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!(
            "UPDATE OR IGNORE work_states SET work_id = ?2, seq = ?4 WHERE work_id = ?1 AND profile_id = ?3",
            from,
            into,
            profile,
            changed
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!(
            "UPDATE OR IGNORE progress SET work_id = ?2, seq = ?4 WHERE work_id = ?1 AND profile_id = ?3",
            from,
            into,
            profile,
            changed
        )
        .execute(&mut **tx)
        .await?;
        // What couldn't move (`into` had its own) goes with `from`: the
        // profile's rows on `into` are marked changed, so its clients read
        // the work again.
        sqlx::query!("UPDATE work_states SET seq = ?3 WHERE work_id = ?1 AND profile_id = ?2", into, profile, changed)
            .execute(&mut **tx)
            .await?;
        sqlx::query!("UPDATE progress SET seq = ?3 WHERE work_id = ?1 AND profile_id = ?2", into, profile, changed)
            .execute(&mut **tx)
            .await?;
    }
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
    // The owner's labels go along: the same work, so a label hidden from a
    // profile keeps hiding it (accounts.md#limits). All of them, past 50 if
    // both had many: one dropped could show what it hid.
    labels_too(tx, from, into, &[]).await?;
    crate::follows::merged(tx, from, into).await?;
    // A box set's poster chosen from it is the film it's merged into.
    sqlx::query!("UPDATE artwork SET film_id = ?2 WHERE film_id = ?1", from, into).execute(&mut **tx).await?;
    // When each was added to its libraries, and first had a copy here, may
    // be earlier than its copies say (moving-in.md#the-librarys-care): the
    // merged work keeps the earlier.
    // A show's and a season's are their newest episode's, worked out from
    // them: a movie's and an episode's only.
    let added = sqlx::query!(
        r#"SELECT library_id AS "library!: Uuid", added AS "added!: i64" FROM library_works
           WHERE work_id = ?1 AND added IS NOT NULL AND kind IN ('movie', 'episode')"#,
        from
    )
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query!(
        "UPDATE works SET added = coalesce(min(added, (SELECT added FROM works WHERE id = ?1)), added,
                                           (SELECT added FROM works WHERE id = ?1))
         WHERE id = ?2",
        from,
        into
    )
    .execute(&mut **tx)
    .await?;
    // Its wants, and a show's episodes', are where they go by now.
    crate::requests_merged::merge_requests(tx, from, into, seq, now).await?;
    // Availability below follows the surviving episode. Its old season
    // may have lost its newest episode, or its last one in a library.
    let old_season = sqlx::query_scalar!(
        r#"DELETE FROM works WHERE id = ?1
           RETURNING CASE WHEN kind = 'episode' AND parent_id <> root_id THEN parent_id END AS "season?: Uuid""#,
        from
    )
    .fetch_one(&mut **tx)
    .await?;
    let parent = sqlx::query_scalar!(
        r#"UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1 RETURNING parent_id AS "parent?: Uuid""#,
        into,
        seq
    )
    .fetch_one(&mut **tx)
    .await?;
    if let Some(season) = old_season.filter(|s| Some(*s) != parent) {
        crate::shows::tree_availability(tx, season, now).await?;
        sqlx::query!("UPDATE works SET seq = ?2 WHERE id = ?1", season, seq).execute(&mut **tx).await?;
    }
    availability(tx, into, now).await?;
    // Once what's here has met its wants.
    crate::requests_merged::count_work_once(tx, into).await?;
    let mut earlier = None;
    for row in added {
        let moved = sqlx::query!(
            "UPDATE library_works SET added = ?3
             WHERE library_id = ?1 AND work_id = ?2 AND kind IN ('movie', 'episode') AND added > ?3",
            row.library,
            into,
            row.added
        )
        .execute(&mut **tx)
        .await?;
        if moved.rows_affected() > 0 {
            earlier = Some(earlier.map_or(row.added, |e: i64| e.min(row.added)));
        }
    }
    // An episode's season and show follow it.
    if let Some(at) = earlier
        && let Some(tree) = sqlx::query!(
            r#"SELECT parent_id AS "parent?: Uuid", root_id AS "root!: Uuid" FROM works WHERE id = ?1 AND kind = 'episode'"#,
            into
        )
        .fetch_optional(&mut **tx)
        .await?
    {
        if let Some(parent) = tree.parent.filter(|p| *p != tree.root) {
            crate::shows::tree_availability(tx, parent, now).await?;
        }
        crate::shows::tree_availability(tx, tree.root, now).await?;
        sqlx::query!(
            "UPDATE works SET added = min(coalesce(added, ?3), ?3), seq = ?4 WHERE id IN (?1, ?2)",
            tree.parent,
            tree.root,
            at,
            seq
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Where a field's value came from, by rank: `owner` first
/// (catalog.md#where-values-come-from).
pub(crate) fn rank(source: &str) -> u8 {
    match source {
        "owner" => 0,
        "local" => 1,
        "embedded" => 2,
        "provider" => 3,
        _ => 4,
    }
}

/// Writes `pictures` as `work`'s provider's, in their order. A picture it
/// had already, by its address, keeps what was fetched of it; those the
/// provider no longer lists go, but for one shown, which stays until the
/// best takes over ([`UNLISTED`]). One that couldn't be fetched is tried again
/// at once, as a new one would be, unless it failed for good: it keeps its
/// wait ([`crate::artwork::FETCH_AGAIN_FOR_GOOD`]), as the provider's answer
/// for it is the same. The provider's best is then chosen where nothing
/// else is, or only a picture of the provider's not fetched yet.
async fn write_provider_artwork(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    pictures: &[NewArtwork],
    replace: bool,
    now: i64,
) -> Result<(), CatalogError> {
    // Only a failure for good waits longer than a passing one can; a wait
    // longer than any was set by a clock since put back, and is over.
    let passing = now.saturating_add(context::ms(FETCH_AGAIN_AT_MOST));
    let longest = now.saturating_add(context::ms(FETCH_AGAIN_FOR_GOOD + FETCH_AGAIN_AT_MOST));
    // Each picture by its kind and address, apart by a character no kind
    // has: one listed only under another kind isn't listed.
    let addresses =
        Value::from(pictures.iter().map(|p| format!("{}\u{1f}{}", p.kind, p.url)).collect::<Vec<_>>()).to_string();
    // One shown stays until the provider's best takes over from it, last
    // (a refresh in another language lists other pictures); another match
    // takes it away at once.
    sqlx::query!(
        "DELETE FROM artwork WHERE work_id = ?1 AND source = 'provider'
             AND (url IS NULL OR kind || char(31) || url NOT IN (SELECT value FROM json_each(?2)))
             AND (?3 OR chosen = 0 OR blob IS NULL)",
        work,
        addresses,
        replace
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "UPDATE artwork SET rank = ?3, listed = NULL WHERE work_id = ?1 AND source = 'provider'
             AND kind || char(31) || url NOT IN (SELECT value FROM json_each(?2))",
        work,
        addresses,
        UNLISTED
    )
    .execute(&mut **tx)
    .await?;
    // Ranked within each kind, so the best of a kind is 0: one shown
    // that isn't is a picture another may take over from
    // ([`Catalog::artwork_to_fetch`](crate::Catalog::artwork_to_fetch)).
    let mut kinds: HashMap<&str, i64> = HashMap::new();
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    for picture in pictures {
        // An address listed twice keeps its first place.
        if !seen.insert((&picture.kind, &picture.url)) {
            continue;
        }
        let next = kinds.entry(&picture.kind).or_insert(0);
        let rank = *next;
        *next += 1;
        // A logo's place in the provider's order, and its tier: what its
        // rank is made from ([`rank_logos`]).
        let tier = picture.tier.map(i64::from);
        let listed = tier.map(|_| rank);
        let kept = sqlx::query!(
            "UPDATE artwork SET rank = ?5, language = ?4, tier = ?8, listed = ?9,
                 fetch_tries = CASE WHEN again THEN 0 ELSE fetch_tries END,
                 fetch_retry_at = CASE WHEN again THEN NULL ELSE fetch_retry_at END,
                 fetch_error = CASE WHEN again THEN NULL ELSE fetch_error END
             FROM (SELECT id AS this, blob IS NULL AND (fetch_retry_at IS NULL OR fetch_retry_at <= ?6
                                                         OR fetch_retry_at > ?7) AS again
                   FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'provider' AND url = ?3)
             WHERE id = this",
            work,
            picture.kind,
            picture.url,
            picture.language,
            rank,
            passing,
            longest,
            tier,
            listed
        )
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if kept == 0 {
            let id = context.new_id();
            sqlx::query!(
                "INSERT INTO artwork (id, work_id, kind, source, language, url, rank, tier, listed, chosen, fetch_tier)
                 VALUES (?1, ?2, ?3, 'provider', ?4, ?5, ?6, ?7, ?8, 0, coalesce((SELECT CASE WHEN w.parent_id IS NULL AND ?3 IN ('poster', 'square') THEN 0
                                     WHEN w.parent_id IS NULL THEN 1
                                     WHEN w.kind IN ('season', 'album', 'video_group') AND ?3 IN ('poster', 'square') THEN 2
                                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3 ELSE 4 END
                           FROM works w WHERE w.id = ?2), 4))",
                id,
                work,
                picture.kind,
                picture.language,
                picture.url,
                rank,
                tier,
                listed
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    for kind in kinds.keys() {
        rank_pictures(tx, work, kind, now).await?;
    }
    // The provider's best is chosen, unless the owner's, a local or the
    // file's own picture is, or one of the provider's that's fetched while
    // the best isn't: a picture shown isn't swapped for one that may never
    // come. The best is fetched first, then takes over
    // ([`Catalog::artwork_fetched`]).
    for kind in kinds.into_keys() {
        choose_best(tx, work, kind).await?;
    }
    crate::artwork::drop_unlisted(tx, work).await?;
    Ok(())
}

/// Chooses the provider's best of `work`'s `kind`, unless the owner's, a
/// local or the file's own picture is chosen, or one of the provider's
/// that's fetched while the best isn't: a picture shown isn't swapped for
/// one that may never come.
pub(crate) async fn choose_best(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    kind: &str,
) -> Result<(), CatalogError> {
    sqlx::query!(
        "WITH best AS (SELECT id, blob FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'provider'
                       ORDER BY rank, id LIMIT 1)
         UPDATE artwork SET chosen = (id = (SELECT id FROM best))
         WHERE work_id = ?1 AND kind = ?2 AND source = 'provider'
           AND NOT EXISTS (SELECT 1 FROM artwork a WHERE a.work_id = ?1 AND a.kind = ?2 AND a.chosen = 1
                           AND (a.source != 'provider'
                                OR (a.blob IS NOT NULL AND (SELECT blob FROM best) IS NULL)))",
        work,
        kind
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Ranks `work`'s provider pictures of `kind` again: logos as
/// [`rank_logos`] does; any other kind in the provider's order, but for one
/// that won't come by trying again soon (not there, or not a picture: its
/// wait, as of `now`, is longer than any passing failure's), which makes
/// way for the next. Those no longer listed keep their rank ([`UNLISTED`]).
pub(crate) async fn rank_pictures(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    kind: &str,
    now: i64,
) -> Result<(), CatalogError> {
    if kind == "logo" {
        return rank_logos(tx, work, now).await;
    }
    let passing = now.saturating_add(context::ms(FETCH_AGAIN_AT_MOST));
    sqlx::query!(
        "UPDATE artwork SET rank = ranked.n
         FROM (SELECT id AS this,
                      ROW_NUMBER() OVER (ORDER BY blob IS NULL AND fetch_retry_at IS NOT NULL AND fetch_retry_at > ?4,
                                                  rank, id) - 1 AS n
               FROM artwork
               WHERE work_id = ?1 AND kind = ?2 AND source = 'provider' AND rank != ?3) AS ranked
         WHERE id = ranked.this AND rank != ranked.n",
        work,
        kind,
        UNLISTED,
        passing
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A provider's logos tried for a light one in each tier, at most, in the
/// provider's order: past them, one whose tone isn't known yet isn't
/// fetched to find out.
pub const LOGOS_TRIED: i64 = 3;

/// Ranks `work`'s provider logos (catalog.md#artwork): by tier, then the
/// light among the first [`LOGOS_TRIED`] of their tier ahead of the rest,
/// then in the provider's order. One whose tone isn't known yet counts as
/// light, so it's fetched as the best and read; one that won't come by
/// trying again soon (its wait is longer than any passing failure's, as of
/// `now`) is held back, whatever its tone: one found dark, or not to be
/// had, makes way for the next. Those past the
/// first few are held back whatever their tone (one fetched for the owner
/// to see doesn't change what's chosen). When every one tried is dark,
/// the provider's first is the best again. Those no longer listed (no
/// `listed`) keep their rank.
pub(crate) async fn rank_logos(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    now: i64,
) -> Result<(), CatalogError> {
    // Only a failure for good waits longer than a passing one can.
    let passing = now.saturating_add(context::ms(FETCH_AGAIN_AT_MOST));
    sqlx::query!(
        "UPDATE artwork SET rank = ranked.n
         FROM (SELECT id AS this, ROW_NUMBER() OVER (ORDER BY tier, held_back, listed, id) - 1 AS n
               FROM (SELECT id, tier, listed,
                            NOT (place < ?2 AND (tone IS 'light' OR tone IS NULL)
                                 AND NOT (blob IS NULL AND fetch_retry_at IS NOT NULL AND fetch_retry_at > ?3))
                                AS held_back
                     FROM (SELECT id, tier, listed, tone, blob, fetch_retry_at,
                                  ROW_NUMBER() OVER (PARTITION BY tier ORDER BY listed, id) - 1 AS place
                           FROM artwork
                           WHERE work_id = ?1 AND kind = 'logo' AND source = 'provider'
                             AND listed IS NOT NULL))) AS ranked
         WHERE id = ranked.this",
        work,
        LOGOS_TRIED,
        passing
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Writes the provider's ids and metadata on `work`, which becomes the
/// provider's. With `replace` (another match), the provider's fields take
/// the new values even where it has none.
#[allow(clippy::too_many_arguments, reason = "one transaction's parts")]
pub(crate) async fn apply(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    kind: &str,
    provider: &str,
    found: &Metadata,
    replace: bool,
    seq: i64,
    now: i64,
) -> Result<(), CatalogError> {
    let current = sqlx::query!(
        r#"SELECT origin, title, original_title, summary, tagline, date, year, runtime, audience_rating, audience_votes,
                  content_rating, rating_country, field_sources, details, language,
                  refresh_locked AS "locked!: bool"
           FROM works WHERE id = ?1"#,
        work
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut sources = match serde_json::from_str::<Value>(&current.field_sources) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let mut details = match serde_json::from_str::<Value>(&current.details) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let locked = current.locked;
    // What the provider has for a field the owner set: kept beside the
    // owner's value, as the way back to the provider's.
    let mut replaced = match details.remove("replaced") {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    // The provider's rating kept for an owner's rating, when one is kept,
    // with its country, if it has one.
    let kept_rating = match replaced.get("content_rating") {
        Some(Value::Object(entry)) => entry
            .get("value")
            .and_then(Value::as_str)
            .map(|rating| (entry.get("country").and_then(Value::as_str).map(str::to_owned), rating.to_owned())),
        _ => None,
    };
    // Only where the provider may write it: a value kept from an NFO or the
    // file outranks it. A refresh with nothing for it keeps what was kept,
    // as a field that isn't edited keeps its value. A rating is kept with
    // its country (`rating_country`).
    let mut keep_for_owner =
        |field: &str, value: Value, rating_country: Option<Value>, sources: &Map<String, Value>| {
            let empty = value.is_null() || value.as_array().is_some_and(Vec::is_empty);
            if sources.get(field).and_then(Value::as_str) == Some("owner")
                && !(empty && !replace)
                && let Some(Value::Object(entry)) = replaced.get_mut(field)
                && rank(entry.get("source").and_then(Value::as_str).unwrap_or("provider")) >= rank("provider")
            {
                entry.insert("value".into(), value);
                entry.insert("source".into(), "provider".into());
                if let Some(country) = rating_country {
                    entry.insert("country".into(), country);
                }
            }
        };
    // Whether the provider may write `field`, and if so, it becomes the
    // provider's (a field not named in `field_sources` is). A title and
    // year read from a file's name are `generated`, which a provider
    // outranks; an NFO's are `local`, which it doesn't.
    let may = |field: &str, sources: &mut Map<String, Value>| -> bool {
        if locked {
            return false;
        }
        let source = sources.get(field).and_then(Value::as_str).unwrap_or("provider");
        let ok = rank(source) >= rank("provider");
        if ok {
            sources.remove(field);
        }
        ok
    };
    let mut text = |field: &str, new: &Option<String>, old: Option<String>, sources: &mut Map<String, Value>| {
        if may(field, sources) {
            if replace { new.clone() } else { new.clone().or(old) }
        } else {
            keep_for_owner(field, new.clone().map_or(Value::Null, Value::String), None, sources);
            old
        }
    };
    let title =
        text("title", &Some(found.title.clone()), Some(current.title.clone()), &mut sources).unwrap_or(current.title);
    let original_title = text("original_title", &found.original_title, current.original_title, &mut sources);
    let summary = text("summary", &found.summary, current.summary, &mut sources);
    let tagline = text("tagline", &found.tagline, current.tagline, &mut sources);
    let date = text("date", &found.date, current.date, &mut sources);
    // A date the owner set gives the year too.
    let date_by_owner = sources.get("date").and_then(Value::as_str) == Some("owner");
    let year = if !date_by_owner && may("year", &mut sources) {
        if replace { found.year } else { found.year.or(current.year) }
    } else {
        current.year
    };
    let runtime = if may("runtime", &mut sources) {
        if replace { found.runtime } else { found.runtime.or(current.runtime) }
    } else {
        current.runtime
    };
    let rating_ours = may("audience_rating", &mut sources);
    let found_score = scored(found.rating, found.votes);
    let (rating, votes) = if rating_ours {
        audience_pair(found_score, (current.audience_rating, current.audience_votes), replace)
    } else {
        (current.audience_rating, current.audience_votes)
    };
    let new_rating = found.content_rating.as_ref().map(|(_, rating)| rating.clone());
    // A refresh takes the provider's rating over any but one from a
    // country the rule prefers more, so a work rated in the library's country
    // stays so when the provider stops rating it there
    // (catalog.md#content-ratings). Where the country wanted isn't known,
    // it's taken.
    let takes = |current: Option<(Option<&str>, &str)>| match (&found.content_rating, current) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some((country, rating)), Some(current)) => found
            .rating_wanted
            .as_deref()
            .is_none_or(|wanted| crate::ratings::prefers((country, rating), current, wanted)),
    };
    let found_country = found.content_rating.as_ref().map(|(country, _)| country.clone());
    let (content_rating, rating_country) = if may("content_rating", &mut sources) {
        let current_rated = current.content_rating.as_deref().map(|rating| (current.rating_country.as_deref(), rating));
        if replace || takes(current_rated) {
            (new_rating, found_country)
        } else {
            (current.content_rating, current.rating_country)
        }
    } else {
        let kept = kept_rating.as_ref().map(|(country, rating)| (country.as_deref(), rating.as_str()));
        if replace || new_rating.is_none() || takes(kept) {
            let country = found_country.map_or(Value::Null, Value::String);
            keep_for_owner("content_rating", new_rating.map_or(Value::Null, Value::String), Some(country), &sources);
        }
        (current.content_rating, current.rating_country)
    };
    let genres_ok = may("genres", &mut sources);
    if !genres_ok {
        keep_for_owner(
            "genres",
            Value::Array(found.genres.iter().cloned().map(Value::String).collect()),
            None,
            &sources,
        );
    }
    // A sort title the owner set keeps, as the way back, the one the title
    // gives now (catalog.md#where-values-come-from).
    if sources.get("sort_title").and_then(Value::as_str) == Some("owner")
        && let Some(Value::Object(entry)) = replaced.get_mut("sort_title")
    {
        entry.insert("value".into(), Value::String(sort_title(&title)));
    }
    let cast = may("cast", &mut sources);
    let tags = [
        ("genre", genres_ok, &found.genres),
        ("studio", may("studios", &mut sources), &found.studios),
        ("country", may("countries", &mut sources), &found.countries),
    ];
    if !found.content_ratings.is_empty() || replace {
        let ratings: Map<String, Value> =
            found.content_ratings.iter().map(|(country, rating)| (country.clone(), rating.clone().into())).collect();
        details.insert("content_ratings".into(), Value::Object(ratings));
    }
    // Which provider the audience rating is from, kept with it, for a
    // client to name the source of the score (catalog.md#fields).
    if rating_ours {
        if found_score.is_some() {
            details.insert("audience_provider".into(), Value::String(provider.to_owned()));
        } else if replace {
            details.remove("audience_provider");
        }
    }
    // A refresh without one keeps what was kept; another match, its own.
    match &found.original_language {
        Some(language) => {
            details.insert("original_language".into(), Value::String(language.clone()));
        }
        None if replace => {
            details.remove("original_language");
        }
        None => {}
    }
    if !replaced.is_empty() {
        details.insert("replaced".into(), Value::Object(replaced));
    }
    // The text is in the library's language once the provider wrote its
    // title, which it always gives.
    let wrote_text = !locked && !sources.contains_key("title");
    let field_sources = Value::Object(sources).to_string();
    let details = Value::Object(details).to_string();
    let language = found.language.clone().filter(|_| wrote_text).unwrap_or(current.language);
    let sort = sort_title(&title);
    sqlx::query!(
        "UPDATE works SET title = ?2, sort_title = CASE WHEN json_extract(field_sources, '$.sort_title') = 'owner'
                 THEN sort_title ELSE ?3 END, original_title = ?4, summary = ?5, tagline = ?6, date = ?7,
             year = ?8, runtime = ?9, audience_rating = ?10, audience_votes = ?11, field_sources = ?12,
             origin = 'provider', refreshed = ?13, revision = revision + 1, seq = ?14, content_rating = ?15,
             rating_country = ?16, details = ?17, language = ?18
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
        seq,
        content_rating,
        rating_country,
        details,
        language
    )
    .execute(&mut **tx)
    .await?;
    crate::labels::rate(tx, work).await?;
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
        if !ok || (values.is_empty() && !replace) {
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
    if !found.artwork.is_empty() || replace {
        write_provider_artwork(tx, context, work, &found.artwork, replace, now).await?;
    }
    if !locked && (!found.credits.is_empty() || replace) {
        let credits = found.credits.iter().filter(|c| cast || c.role != "cast");
        write_credits(tx, context, work, provider, &language, credits, seq).await?;
    }
    if kind == "movie" && !locked {
        crate::box_sets::write_box_set(tx, context, work, provider, found.box_set.as_ref()).await?;
    }
    // Not the work's own text, so kept whatever's locked: they only rank
    // what's like it (catalog.md#more-like-this).
    if matches!(kind, "movie" | "show") {
        match &found.related {
            Some(related) => {
                crate::related::write(tx, work, provider, related, now, crate::not_here::Kept::Known).await?
            }
            None if replace => crate::related::forget(tx, work).await?,
            None => {}
        }
    }
    sqlx::query!("DELETE FROM match_attempts WHERE work_id = ?1", work).execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_rating_is_kept_with_its_own_votes_and_never_from_none() {
        assert_eq!(scored(Some(7.2), Some(22_000)), Some((7.2, Some(22_000))));
        assert_eq!(scored(Some(0.0), Some(0)), None, "TMDB's for a title nobody rated");
        assert_eq!(scored(Some(6.0), Some(0)), None);
        assert_eq!(scored(Some(0.0), None), None, "0 with its votes not given");
        assert_eq!(scored(Some(6.5), None), Some((6.5, None)), "a rating given without its votes");
        let kept = (Some(7.4), Some(1200));
        assert_eq!(audience_pair(scored(Some(7.5), None), kept, false), (Some(7.5), None), "not the old votes");
        assert_eq!(audience_pair(scored(Some(0.0), Some(0)), kept, false), kept, "a refresh with no score keeps it");
        assert_eq!(audience_pair(None, kept, true), (None, None), "another match, its own");
    }

    #[tokio::test]
    async fn a_merge_keeps_the_marks_of_the_work_merged_away() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let (sam, from, into) = (Uuid::from_u128(1), Uuid::from_u128(20), Uuid::from_u128(30));
        let mut tx = db.write().await.unwrap();
        for work in [from, into] {
            sqlx::query(
                "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
                 VALUES (?1, 'movie', ?1, 'en', 'A title', 'title', 'provider', 0)",
            )
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        // Watched twice, in My List and rated on the one merged away;
        // watched once and in My List, later, on the other.
        sqlx::query(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, listed, rating, rated, seq)
             VALUES (?1, ?2, 1, 2, 90, 100, 8, 101, 0)",
        )
        .bind(sam)
        .bind(from)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO work_states (profile_id, work_id, watched, times_watched, listed, seq) VALUES (?1, ?2, 1, 1, 150, 0)")
            .bind(sam)
            .bind(into)
            .execute(&mut *tx)
            .await
            .unwrap();
        merge(&mut tx, from, into, 1, 200).await.unwrap();
        tx.commit().await.unwrap();
        let kept: (Option<i64>, Option<i64>, Option<i64>, bool, i64, Option<i64>) = sqlx::query_as(
            "SELECT listed, rating, rated, watched, times_watched, last_watched FROM work_states
             WHERE profile_id = ?1 AND work_id = ?2",
        )
        .bind(sam)
        .bind(into)
        .fetch_one(db.read())
        .await
        .unwrap();
        assert_eq!(kept, (Some(100), Some(8), Some(101), true, 3, Some(90)), "plays add up");
    }

    #[tokio::test]
    async fn a_merge_keeps_the_earlier_date_added() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let (library, location, from, into) =
            (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(20), Uuid::from_u128(30));
        let mut tx = db.write().await.unwrap();
        let run = |sql: &'static str| sqlx::query(sql).bind(library).bind(location).bind(from).bind(into);
        for sql in [
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Films', 'movies', 0, 'en', 'US', 0, 0)",
            "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?2, ?1, ?2, '/films', 0)",
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq, added)
             VALUES (?3, 'movie', ?3, 'en', 'A title', 'title', 'provider', 0, 100), (?4, 'movie', ?4, 'en', 'A title', 'title', 'provider', 0, 500)",
            // The copy the merged-away work had, its date in the library
            // brought earlier than the copy's; and the other's copy.
            "INSERT INTO files (id, location_id, path, size, change_seq, added) VALUES (?3, ?2, 'a.mkv', 1, 0, 400), (?4, ?2, 'b.mkv', 1, 0, 500)",
            "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?3, ?3, 'scanned', 400, 0), (?4, ?4, 'scanned', 500, 0)",
            "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?3, 1, ?3), (?4, 1, ?4)",
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?3, ?3, 'movie', 1, 1, 100), (?1, ?4, ?4, 'movie', 1, 1, 500)",
        ] {
            run(sql).execute(&mut *tx).await.unwrap();
        }
        merge(&mut tx, from, into, 1, 600).await.unwrap();
        tx.commit().await.unwrap();
        let added: (i64, i64) = sqlx::query_as(
            "SELECT lw.added, w.added FROM library_works lw JOIN works w ON w.id = lw.work_id WHERE lw.work_id = ?1",
        )
        .bind(into)
        .fetch_one(db.read())
        .await
        .unwrap();
        assert_eq!(added, (100, 100), "not the copies' 400");
    }

    #[tokio::test]
    async fn an_episode_merged_with_an_earlier_date_takes_its_season_and_show_with_it() {
        merge_episode(false).await;
    }

    #[tokio::test]
    async fn a_merge_updates_the_season_the_episode_left() {
        merge_episode(true).await;
    }

    async fn merge_episode(across_seasons: bool) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let (library, location, show, season, from, into) = (
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            Uuid::from_u128(10),
            Uuid::from_u128(11),
            Uuid::from_u128(20),
            Uuid::from_u128(30),
        );
        let mut tx = db.write().await.unwrap();
        let run = |sql: &'static str| {
            sqlx::query(sql).bind(library).bind(location).bind(show).bind(season).bind(from).bind(into)
        };
        for sql in [
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'TV', 'shows', 0, 'en', 'US', 0, 0)",
            "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?2, ?1, ?2, '/tv', 0)",
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq, added)
             VALUES (?3, 'show', NULL, ?3, 'en', 'A show', 'show', 'provider', 0, 400),
                    (?4, 'season', ?3, ?3, 'en', 'Season 1', 'season 1', 'provider', 0, 400),
                    (?5, 'episode', ?4, ?3, 'en', 'E', 'e', 'unidentified', 0, 100),
                    (?6, 'episode', ?4, ?3, 'en', 'E', 'e', 'provider', 0, 500)",
            "INSERT INTO files (id, location_id, path, size, change_seq, added) VALUES (?5, ?2, 'a.mkv', 1, 0, 400), (?6, ?2, 'b.mkv', 1, 0, 500)",
            "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?5, ?5, 'scanned', 400, 0), (?6, ?6, 'scanned', 500, 0)",
            "INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?5, 1, ?5), (?6, 1, ?6)",
            // The one merged away was brought earlier by a move.
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?5, ?4, ?3, 'episode', 1, 1, 100), (?1, ?6, ?4, ?3, 'episode', 1, 1, 500),
                    (?1, ?4, ?3, ?3, 'season', 2, 2, 500), (?1, ?3, NULL, ?3, 'show', 2, 2, 500)",
        ] {
            run(sql).execute(&mut *tx).await.unwrap();
        }
        let old = Uuid::from_u128(12);
        if across_seasons {
            let other = Uuid::from_u128(21);
            for sql in [
                "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq, added)
                 VALUES (?7, 'season', ?3, ?3, 'en', 'Season 2', 'season 2', 'provider', 0, 50),
                        (?8, 'episode', ?7, ?3, 'en', 'Other', 'other', 'provider', 0, 50)",
                "UPDATE works SET parent_id = ?7 WHERE id = ?5",
                "UPDATE library_works SET parent_id = ?7 WHERE work_id = ?5",
                "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
                 VALUES (?1, ?7, ?3, ?3, 'season', 2, 2, 100), (?1, ?8, ?7, ?3, 'episode', 1, 1, 50)",
            ] {
                run(sql).bind(old).bind(other).execute(&mut *tx).await.unwrap();
            }
        }
        merge(&mut tx, from, into, 1, 600).await.unwrap();
        tx.commit().await.unwrap();
        if across_seasons {
            let row: (i64, i64, i64) = sqlx::query_as(
                "SELECT lw.copies, lw.added, w.seq FROM library_works lw JOIN works w ON w.id = lw.work_id WHERE w.id = ?1"
            ).bind(old).fetch_one(db.read()).await.unwrap();
            assert_eq!(row, (1, 50, 1), "only the older episode remains");
        }
        for (work, what) in [(into, "the episode"), (season, "its season"), (show, "its show")] {
            let added: i64 = sqlx::query_scalar("SELECT added FROM library_works WHERE work_id = ?1")
                .bind(work)
                .fetch_one(db.read())
                .await
                .unwrap();
            assert_eq!(added, 100, "{what}");
        }
        let (added, seq): (i64, i64) =
            sqlx::query_as("SELECT added, seq FROM works WHERE id = ?1").bind(show).fetch_one(db.read()).await.unwrap();
        assert_eq!((added, seq), (100, 1), "first had a copy then, and marked changed");
    }
}
