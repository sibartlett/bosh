//! Close calls (scanning.md#needs-a-match): works matched without a clear
//! lead, by a tie-breaker or by a score only a little ahead, each with
//! what settled it and the candidates that came near. They play and browse
//! as matched; Settings → Libraries lists them beside Needs a match for the
//! owner to check, until the owner fixes the match or says it's right.

use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::local::named_of_work;
use crate::matched::{CloseCall, MatchCandidate, owners_copies};
use crate::{Catalog, CatalogError, Metadata, NameOf, Written};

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

/// A page of the close calls, how many there are in all, and where the
/// next page starts (the last one's time matched and work), if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloseCallList {
    pub items: Vec<Closed>,
    pub total: usize,
    pub next: Option<(i64, Uuid)>,
}

impl Catalog {
    /// The works matched by a close call, in `library` or every library,
    /// the latest first.
    pub async fn close_calls(&self, library: Option<Uuid>) -> Result<CloseCallList, CatalogError> {
        self.close_calls_after(library, None, CLOSE_CALLS_AT_MOST).await
    }

    /// The close calls a page at a time, by keyset (api.md#listings): at
    /// most `limit` after `after` (a call's time matched and work).
    pub async fn close_calls_after(
        &self,
        library: Option<Uuid>,
        after: Option<(i64, Uuid)>,
        limit: usize,
    ) -> Result<CloseCallList, CatalogError> {
        let (after_at, after_id) = (after.map(|a| a.0), after.map(|a| a.1));
        let fetched = i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1);
        let mut read = self.db.read().begin().await?;
        // Each work once, in its library first by name.
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.title, w.year, l.id AS "library!: Uuid", l.name AS library_name,
                      c.decided, c.provider, c.settled, c.chosen, c.runners_up, c.revisit AS "revisit: bool"
               FROM match_close_calls c JOIN works w ON w.id = c.work_id
               JOIN libraries l ON l.id = (SELECT lw.library_id FROM library_works lw JOIN libraries x ON x.id = lw.library_id
                                           WHERE lw.work_id = w.id AND (?1 IS NULL OR lw.library_id = ?1)
                                           ORDER BY x.name, x.id LIMIT 1)
               WHERE w.origin = 'provider' AND (?3 IS NULL OR (c.decided, w.id) < (?2, ?3))
               ORDER BY c.decided DESC, w.id DESC LIMIT ?4"#,
            library,
            after_at,
            after_id,
            fetched
        )
        .fetch_all(&mut *read)
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM match_close_calls c JOIN works w ON w.id = c.work_id
               WHERE w.origin = 'provider'
                 AND EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND (?1 IS NULL OR lw.library_id = ?1))"#,
            library
        )
        .fetch_one(&mut *read)
        .await?;
        let next = rows.get(limit).and(rows.get(limit.saturating_sub(1))).map(|r| (r.decided, r.id));
        let total = usize::try_from(total).unwrap_or(0);
        let mut items = Vec::with_capacity(limit);
        for row in rows.into_iter().take(limit) {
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
                    revisit: row.revisit,
                },
            });
        }
        Ok(CloseCallList { items, total, next })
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

/// Keeps `close` as `work`'s close call, matched by `provider` at `now`,
/// for a work searched for as `asked` (its title and year as its files'
/// names say), to decide again if it's [`CloseCall::revisit`].
pub(crate) async fn record(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    provider: &str,
    close: &CloseCall,
    asked: (&str, Option<i64>),
    now: i64,
) -> Result<(), CatalogError> {
    let chosen = close.chosen.to_json().to_string();
    let runners_up = Value::Array(close.runners_up.iter().map(MatchCandidate::to_json).collect()).to_string();
    let revisit = close.revisit;
    let (asked_title, asked_year) = asked;
    sqlx::query!(
        "INSERT INTO match_close_calls (work_id, decided, provider, settled, chosen, runners_up, asked_title,
             asked_year, revisit)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (work_id) DO UPDATE SET decided = excluded.decided, provider = excluded.provider,
             settled = excluded.settled, chosen = excluded.chosen, runners_up = excluded.runners_up,
             asked_title = excluded.asked_title, asked_year = excluded.asked_year, revisit = excluded.revisit",
        work,
        now,
        provider,
        close.settled,
        chosen,
        runners_up,
        asked_title,
        asked_year,
        revisit
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A close call to decide again, now its copy's runtime is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revisit {
    pub work: Uuid,
    /// The work's revision as it was read.
    pub revision: i64,
    /// What it was searched for as: its title and year as its files'
    /// names say.
    pub title: String,
    pub year: Option<i64>,
    /// The provider matched, and its id for the candidate taken (`None`
    /// if what's kept of it can't be read).
    pub provider: String,
    pub chosen: Option<String>,
}

/// What deciding a close call again found of the movie it was matched to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rechecked<'a> {
    /// Nothing that changes it: it stays as it is, not decided again. Of
    /// the candidates kept, those among these take their runtimes and
    /// whether they agree with the copy's.
    Kept(&'a [MatchCandidate]),
    /// It's the same one: a sure match now (`None`, off the list), or a
    /// close call still, as this one.
    Confirmed(Option<&'a CloseCall>),
}

impl Catalog {
    /// Of `library`'s movies, after `after` in the order of their ids, up to
    /// `limit` close calls settled without the copy's runtime while the
    /// probe was yet to read its files, which it now has: to decide again.
    /// Not one with a copy the owner placed there, whose choice stays.
    pub async fn close_calls_to_revisit(
        &self,
        library: Uuid,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<Revisit>, CatalogError> {
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.revision, c.asked_title AS "title!: String", c.asked_year, c.provider,
                      c.chosen
               FROM match_close_calls c JOIN works w ON w.id = c.work_id
               JOIN library_works lw ON lw.work_id = w.id AND lw.library_id = ?1
               WHERE c.revisit = 1 AND c.asked_title IS NOT NULL AND w.kind = 'movie' AND w.origin = 'provider'
                 AND (?2 IS NULL OR w.id > ?2)
                 AND EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.duration IS NOT NULL)
                 AND NOT EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.work_by_owner = 1)
               ORDER BY w.id LIMIT ?3"#,
            library,
            after,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| Revisit {
                work: row.id,
                revision: row.revision,
                title: row.title,
                year: row.asked_year,
                provider: row.provider,
                chosen: serde_json::from_str::<Value>(&row.chosen)
                    .ok()
                    .as_ref()
                    .and_then(MatchCandidate::from_json)
                    .map(|chosen| chosen.id),
            })
            .collect())
    }

    /// Writes what deciding `work`'s close call again found, if the work is
    /// still at `revision` and its close call still waits for it: `false`
    /// if not (changed, fixed, said to be right, or given a copy by the
    /// owner meanwhile).
    pub async fn close_call_rechecked(
        &self,
        work: Uuid,
        revision: i64,
        rechecked: Rechecked<'_>,
    ) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        if !to_revisit(&mut tx, work, revision).await? {
            return Ok(false);
        }
        match rechecked {
            Rechecked::Kept(known) => kept(&mut tx, work, known).await?,
            Rechecked::Confirmed(None) => {
                sqlx::query!("DELETE FROM match_close_calls WHERE work_id = ?1", work).execute(&mut *tx).await?;
            }
            Rechecked::Confirmed(Some(close)) => {
                let chosen = close.chosen.to_json().to_string();
                let runners_up =
                    Value::Array(close.runners_up.iter().map(MatchCandidate::to_json).collect()).to_string();
                sqlx::query!(
                    "UPDATE match_close_calls SET settled = ?2, chosen = ?3, runners_up = ?4, revisit = 0
                     WHERE work_id = ?1",
                    work,
                    close.settled,
                    chosen,
                    runners_up
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Deciding `work`'s close call again found, by the copy's runtime,
    /// another movie: the work becomes it, as matching would have made it
    /// with the runtime known, if the work is still at `revision` and its
    /// close call waits for it. Its ids and the provider's fields are
    /// replaced (what the owner set stays), and `close` is kept as its
    /// close call. Not the owner's choice: a work another already has an id
    /// of is left as it is, not decided again, for the owner to check, its
    /// candidates taking what `close` knows of their runtimes.
    pub async fn rematch_close_call(
        &self,
        work: Uuid,
        revision: i64,
        provider: &str,
        found: &Metadata,
        close: &CloseCall,
        asked: (&str, Option<i64>),
    ) -> Result<Written, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        if !to_revisit(&mut tx, work, revision).await? {
            return Ok(Written::Stale);
        }
        for (id_provider, value) in &found.ids {
            let other = sqlx::query_scalar!(
                r#"SELECT work_id AS "w!: Uuid" FROM work_ids
                   WHERE provider = ?1 AND kind = 'movie' AND value = ?2 AND work_id != ?3"#,
                id_provider,
                value,
                work
            )
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(other) = other {
                tracing::info!(%work, %other, "a close call decided again is another work's: kept for the owner");
                let known: Vec<MatchCandidate> =
                    std::iter::once(&close.chosen).chain(&close.runners_up).cloned().collect();
                kept(&mut tx, work, &known).await?;
                tx.commit().await?;
                return Ok(Written::KeptApart);
            }
        }
        sqlx::query!("DELETE FROM work_ids WHERE work_id = ?1", work).execute(&mut *tx).await?;
        sqlx::query!("DELETE FROM match_close_calls WHERE work_id = ?1", work).execute(&mut *tx).await?;
        let seq = crate::next_seq(&mut tx).await?;
        crate::matched::apply(&mut tx, &self.context, work, "movie", provider, found, true, seq, now).await?;
        record(&mut tx, work, provider, close, asked, now).await?;
        tx.commit().await?;
        Ok(Written::Matched)
    }
}

impl Catalog {
    /// Close calls kept before what a work was searched for was kept with
    /// them: each takes it from its NFO's title and year where the work
    /// has them (searched for so), each else from its first file's name, as
    /// `name_of` reads one. Every one settled by what the runtime comes
    /// before (`without_runtime` says which, by what settled it) waits to
    /// be decided again once its copy's runtime is known, as whether it
    /// was known then wasn't kept. How many took it; those without a file
    /// there now are left until they have one.
    pub async fn ask_old_close_calls(
        &self,
        name_of: NameOf<'_>,
        without_runtime: impl Fn(&str) -> bool,
    ) -> Result<u64, CatalogError> {
        let old = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", c.settled, w.title, w.year,
                      COALESCE(json_extract(w.field_sources, '$.title') = 'local', 0) AS "nfo_title!: bool",
                      COALESCE(json_extract(w.field_sources, '$.year') = 'local', 0) AS "nfo_year!: bool"
               FROM match_close_calls c JOIN works w ON w.id = c.work_id
               WHERE c.asked_title IS NULL AND w.kind = 'movie'"#
        )
        .fetch_all(self.db.read())
        .await?;
        if old.is_empty() {
            return Ok(0);
        }
        let mut tx = self.db.write().await?;
        let mut taken = 0;
        for row in old {
            let Some(named) = named_of_work(&mut tx, row.work, name_of).await? else { continue };
            let title = if row.nfo_title { row.title } else { named.title };
            let year = if row.nfo_year { row.year } else { named.year.map(i64::from) };
            if title.is_empty() {
                continue;
            }
            let revisit = without_runtime(&row.settled);
            sqlx::query!(
                "UPDATE match_close_calls SET asked_title = ?2, asked_year = ?3, revisit = ?4
                 WHERE work_id = ?1 AND asked_title IS NULL",
                row.work,
                title,
                year,
                revisit
            )
            .execute(&mut *tx)
            .await?;
            taken += 1;
        }
        tx.commit().await?;
        Ok(taken)
    }
}

/// `work`'s close call stays, not decided again; of its candidates, those
/// among `known` with a runtime take it, and whether it agrees with the
/// copy's (not whether that ruled them out: what settled it stays).
async fn kept(tx: &mut Transaction<'static, Sqlite>, work: Uuid, known: &[MatchCandidate]) -> Result<(), CatalogError> {
    let row = sqlx::query!("SELECT chosen, runners_up FROM match_close_calls WHERE work_id = ?1", work)
        .fetch_one(&mut **tx)
        .await?;
    let learn = |mut candidate: MatchCandidate| {
        if let Some(now) = known.iter().find(|k| k.id == candidate.id && k.runtime.is_some()) {
            // Not whether it was ruled out: what settled it is as it was.
            candidate.runtime = now.runtime;
            candidate.runtime_agrees = now.runtime_agrees;
        }
        candidate
    };
    let chosen = match serde_json::from_str::<Value>(&row.chosen).ok().as_ref().and_then(MatchCandidate::from_json) {
        Some(chosen) => learn(chosen).to_json().to_string(),
        None => row.chosen,
    };
    let runners_up =
        Value::Array(MatchCandidate::list_from(&row.runners_up).into_iter().map(|c| learn(c).to_json()).collect())
            .to_string();
    sqlx::query!(
        "UPDATE match_close_calls SET chosen = ?2, runners_up = ?3, revisit = 0 WHERE work_id = ?1",
        work,
        chosen,
        runners_up
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Whether `work` is still at `revision`, matched, with a close call that
/// waits to be decided again, and no copy the owner placed there.
async fn to_revisit(tx: &mut Transaction<'static, Sqlite>, work: Uuid, revision: i64) -> Result<bool, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM works w JOIN match_close_calls c ON c.work_id = w.id
               WHERE w.id = ?1 AND w.revision = ?2 AND w.origin = 'provider' AND c.revisit = 1
                 AND NOT EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.work_by_owner = 1))
           AS "x!: bool""#,
        work,
        revision
    )
    .fetch_one(&mut **tx)
    .await?)
}
