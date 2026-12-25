//! Close calls (scanning.md#needs-a-match): matches taken without a clear
//! lead, by a tie-breaker or by a score only a little ahead, each with
//! what settled it and the candidates that came near. A movie's are kept
//! per copy, the copies it matched, whether their work was made for them
//! or was matched already; a show's on the show, matched whole. They play
//! and browse as matched; Settings → Libraries lists them beside Needs a
//! match for the owner to check, until the owner fixes the match or says
//! it's right.

use context::Context;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use crate::attention::first_file;
use crate::labels::{Moves, labels_follow};
use crate::matched::{CloseCall, MatchCandidate, owners_copies};
use crate::scanned::availability;
use crate::{Catalog, CatalogError, Metadata, Written, ids_json};

/// The most close calls the list reads; the rest are counted.
pub const CLOSE_CALLS_AT_MOST: usize = 100;

/// A close call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    /// The close call's own id: what the owner's answers name.
    pub id: Uuid,
    /// The work matched, as it is now, and the copy the close call
    /// matched (`None` for a show, matched whole).
    pub work: Uuid,
    pub copy: Option<Uuid>,
    /// Its title and year, as matched.
    pub title: String,
    pub year: Option<i64>,
    pub library: Uuid,
    pub library_name: String,
    /// The copy's first file (for a show, its episodes' first copy's): the
    /// location's root and the file's path in it; `None` for one without
    /// files now.
    pub root: Option<String>,
    pub path: Option<String>,
    /// When it was matched, in milliseconds since 1970.
    pub decided: i64,
    /// The provider matched: `tmdb`.
    pub provider: String,
    pub call: CloseCall,
}

/// A page of the close calls, how many there are in all, and where the
/// next page starts (the last one's time matched and id), if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloseCallList {
    pub items: Vec<Closed>,
    pub total: usize,
    pub next: Option<(i64, Uuid)>,
}

/// What a close call matched: a movie's copy in its work, or a show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseCallOf {
    pub work: Uuid,
    pub copy: Option<Uuid>,
}

impl Catalog {
    /// The close calls, in `library` or every library, the latest first.
    pub async fn close_calls(&self, library: Option<Uuid>) -> Result<CloseCallList, CatalogError> {
        self.close_calls_after(library, None, CLOSE_CALLS_AT_MOST).await
    }

    /// The close calls a page at a time, by keyset (api.md#listings): at
    /// most `limit` after `after` (a call's time matched and id). A copy's
    /// is in the library of its first file there, a show's in its library
    /// first by name, of those with a file of it.
    pub async fn close_calls_after(
        &self,
        library: Option<Uuid>,
        after: Option<(i64, Uuid)>,
        limit: usize,
    ) -> Result<CloseCallList, CatalogError> {
        let (after_at, after_id) = (after.map(|a| a.0), after.map(|a| a.1));
        let fetched = i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1);
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT c.id AS "id!: Uuid", c.copy_id AS "copy?: Uuid", w.id AS "work!: Uuid", w.title, w.year,
                      l.id AS "library!: Uuid", l.name AS library_name, c.decided, c.provider, c.settled, c.chosen,
                      c.runners_up, c.revisit AS "revisit: bool"
               FROM match_close_calls c LEFT JOIN copies p ON p.id = c.copy_id
               JOIN works w ON w.id = coalesce(p.work_id, c.work_id)
               JOIN libraries l ON l.id = coalesce(
                   (SELECT o.library_id FROM copy_parts cp JOIN files f ON f.id = cp.file_id
                    JOIN locations o ON o.id = f.location_id
                    WHERE cp.copy_id = c.copy_id AND (?1 IS NULL OR o.library_id = ?1) ORDER BY cp.position LIMIT 1),
                   (SELECT lw.library_id FROM library_works lw JOIN libraries x ON x.id = lw.library_id
                    WHERE c.copy_id IS NULL AND lw.work_id = w.id AND lw.copies > 0
                      AND (?1 IS NULL OR lw.library_id = ?1)
                    ORDER BY x.name, x.id LIMIT 1))
               WHERE w.origin = 'provider' AND (?3 IS NULL OR (c.decided, c.id) < (?2, ?3))
                 AND (c.copy_id IS NULL OR c.copy_id NOT IN (SELECT copy_id FROM hidden_copies))
               ORDER BY c.decided DESC, c.id DESC LIMIT ?4"#,
            library,
            after_at,
            after_id,
            fetched
        )
        .fetch_all(&mut *read)
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM match_close_calls c LEFT JOIN copies p ON p.id = c.copy_id
               JOIN works w ON w.id = coalesce(p.work_id, c.work_id)
               WHERE w.origin = 'provider' AND (c.copy_id IS NULL OR c.copy_id NOT IN (SELECT copy_id FROM hidden_copies))
                 AND (EXISTS (SELECT 1 FROM copy_parts cp JOIN files f ON f.id = cp.file_id
                              JOIN locations o ON o.id = f.location_id
                              WHERE cp.copy_id = c.copy_id AND (?1 IS NULL OR o.library_id = ?1))
                      OR EXISTS (SELECT 1 FROM library_works lw
                                 WHERE c.copy_id IS NULL AND lw.work_id = w.id AND lw.copies > 0
                                   AND (?1 IS NULL OR lw.library_id = ?1)))"#,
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
            // A movie's is its copy's; a show's, matched whole, its first.
            let file = match row.copy {
                Some(copy) => sqlx::query!(
                    r#"SELECT l.root, f.path FROM copy_parts p
                       JOIN files f ON f.id = p.file_id JOIN locations l ON l.id = f.location_id
                       WHERE p.copy_id = ?1 AND l.library_id = ?2 ORDER BY p.position LIMIT 1"#,
                    copy,
                    row.library
                )
                .fetch_optional(&mut *read)
                .await?
                .map(|f| (f.root, f.path)),
                None => {
                    first_file(&mut *read, row.work, Some(&ids_json(&[row.library]))).await?.map(|f| (f.root, f.path))
                }
            };
            let (root, path) = file.unzip();
            items.push(Closed {
                id: row.id,
                work: row.work,
                copy: row.copy,
                title: row.title,
                year: row.year,
                library: row.library,
                library_name: row.library_name,
                root,
                path,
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

    /// What the close call `id` matched, if it's of a work matched and its
    /// copy doesn't count as none.
    pub async fn close_call_of(&self, id: Uuid) -> Result<Option<CloseCallOf>, CatalogError> {
        Ok(sqlx::query!(
            r#"SELECT w.id AS "work!: Uuid", c.copy_id AS "copy?: Uuid"
               FROM match_close_calls c LEFT JOIN copies p ON p.id = c.copy_id
               JOIN works w ON w.id = coalesce(p.work_id, c.work_id)
               WHERE c.id = ?1 AND w.origin = 'provider'
                 AND (c.copy_id IS NULL OR c.copy_id NOT IN (SELECT copy_id FROM hidden_copies))"#,
            id
        )
        .fetch_optional(self.db.read())
        .await?
        .map(|row| CloseCallOf { work: row.work, copy: row.copy }))
    }

    /// The owner says the close call `id` is right: it leaves the list,
    /// and the copy it matched is its work's by the owner (a show is the
    /// owner's match), as a match chosen by hand is, so no later scan or
    /// match second-guesses it. The work's other copies are as they were.
    /// The libraries its work is in; `None` if there's no such close call.
    pub async fn close_call_right(&self, id: Uuid) -> Result<Option<Vec<Uuid>>, CatalogError> {
        // Only one of a work matched whose copy counts, as the list has
        // them: asked before the writer's taken, which the delete then needs.
        if self.close_call_of(id).await?.is_none() {
            return Ok(None);
        }
        let mut tx = self.db.write().await?;
        let Some(gone) = sqlx::query!(
            r#"DELETE FROM match_close_calls WHERE id = ?1
               RETURNING copy_id AS "copy?: Uuid", work_id AS "work?: Uuid""#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        let work = match (gone.copy, gone.work) {
            (Some(copy), _) => {
                sqlx::query_scalar!(
                    r#"UPDATE copies SET work_by_owner = 1 WHERE id = ?1 RETURNING work_id AS "w!: Uuid""#,
                    copy
                )
                .fetch_one(&mut *tx)
                .await?
            }
            (None, Some(work)) => {
                owners_copies(&mut tx, work).await?;
                work
            }
            // Never: a close call is a copy's or a show's.
            (None, None) => return Ok(None),
        };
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

/// What a close call matching `work`, of `kind`, would be kept for:
/// (copy, show), one of them given. A movie's copies (not one the owner
/// placed: its work is settled), or a show.
pub(crate) async fn matched_by(
    tx: &mut Transaction<'static, Sqlite>,
    work: Uuid,
    kind: &str,
) -> Result<Vec<(Option<Uuid>, Option<Uuid>)>, CatalogError> {
    if kind == "show" {
        return Ok(vec![(None, Some(work))]);
    }
    Ok(sqlx::query_scalar!(
        r#"SELECT id AS "id!: Uuid" FROM copies WHERE work_id = ?1 AND part_of IS NULL AND work_by_owner = 0"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|copy| (Some(copy), None))
    .collect())
}

/// Keeps `close` as the close call of each of `of` ([`matched_by`]),
/// matched by `provider` at `now`. Recorded once the copies are where the
/// match put them: one moved after leaves it behind. `asked` is what the
/// work was searched for as (its title and year as its files' names say),
/// to decide it again if it's [`CloseCall::revisit`].
pub(crate) async fn record(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    of: &[(Option<Uuid>, Option<Uuid>)],
    provider: &str,
    close: &CloseCall,
    asked: (&str, Option<i64>),
    now: i64,
) -> Result<(), CatalogError> {
    let chosen = close.chosen.to_json().to_string();
    let runners_up = Value::Array(close.runners_up.iter().map(MatchCandidate::to_json).collect()).to_string();
    let revisit = close.revisit;
    let (asked_title, asked_year) = asked;
    for &(copy, show) in of {
        let id = context.new_id();
        sqlx::query!(
            "INSERT INTO match_close_calls (id, copy_id, work_id, decided, provider, settled, chosen, runners_up,
                 asked_title, asked_year, revisit)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT DO UPDATE SET decided = excluded.decided, provider = excluded.provider,
                 settled = excluded.settled, chosen = excluded.chosen, runners_up = excluded.runners_up,
                 asked_title = excluded.asked_title, asked_year = excluded.asked_year, revisit = excluded.revisit",
            id,
            copy,
            show,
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
    }
    Ok(())
}

/// `work`'s close calls go, its copies' and its own: the owner has looked
/// at the whole work.
pub(crate) async fn forget(tx: &mut Transaction<'static, Sqlite>, work: Uuid) -> Result<(), CatalogError> {
    sqlx::query!(
        "DELETE FROM match_close_calls WHERE work_id = ?1 OR copy_id IN (SELECT id FROM copies WHERE work_id = ?1)",
        work
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Moves `copy` out of `work` into a work of its own, waiting for its
/// match, named as its close call's search was (else as `work` is), for
/// the owner's choice to be written to it alone. The new work's id and
/// revision. The caller has the labels follow ([`labels_follow`]) once it
/// knows the work the copy ends up in.
pub(crate) async fn apart(
    tx: &mut Transaction<'static, Sqlite>,
    context: &Context,
    work: Uuid,
    copy: Uuid,
    seq: i64,
    now: i64,
) -> Result<(Uuid, i64), CatalogError> {
    let from = sqlx::query!(
        r#"SELECT w.kind, w.language, coalesce(c.asked_title, w.title) AS "title!: String",
                  CASE WHEN c.asked_title IS NULL THEN w.year ELSE c.asked_year END AS "year?: i64",
                  p.added AS "added!: i64"
           FROM copies p JOIN works w ON w.id = p.work_id LEFT JOIN match_close_calls c ON c.copy_id = p.id
           WHERE p.id = ?1"#,
        copy
    )
    .fetch_one(&mut **tx)
    .await?;
    let id = context.new_id();
    let named = (from.title.as_str(), from.year);
    crate::scanned::new_work(tx, id, &from.kind, &from.language, named, from.added, seq).await?;
    sqlx::query!("UPDATE copies SET work_id = ?2, seq = ?3 WHERE id = ?1", copy, id, seq).execute(&mut **tx).await?;
    sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
        .execute(&mut **tx)
        .await?;
    for changed in [work, id] {
        availability(tx, changed, now).await?;
        crate::local::local_artwork(tx, context, changed).await?;
    }
    let revision = sqlx::query_scalar!("SELECT revision FROM works WHERE id = ?1", id).fetch_one(&mut **tx).await?;
    Ok((id, revision))
}

impl Catalog {
    /// The owner's choice for the copy `copy` matched by a close call in
    /// `work`, if the work is still at `revision` and has it: as
    /// [`Catalog::write_metadata`]'s match chosen by hand, of the copy
    /// alone. The only copy of its work, the work is matched; else the
    /// copy leaves it first for a work of its own, and the work's other
    /// copies (and what people have of it) stay as they are. A work of its
    /// own keeps the labels too ([`labels_follow`]).
    pub async fn write_copy_metadata(
        &self,
        work: Uuid,
        revision: i64,
        copy: Uuid,
        provider: &str,
        found: &Metadata,
    ) -> Result<Written, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let others = sqlx::query_scalar!(
            r#"SELECT (SELECT COUNT(*) FROM copies o WHERE o.work_id = w.id AND o.part_of IS NULL AND o.id != ?3)
                      AS "n!: i64"
               FROM works w JOIN copies c ON c.work_id = w.id
               WHERE w.id = ?1 AND w.revision = ?2 AND c.id = ?3
                 AND EXISTS (SELECT 1 FROM match_close_calls x WHERE x.copy_id = ?3)"#,
            work,
            revision,
            copy
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(others) = others else {
            return Ok(Written::Stale);
        };
        let seq = crate::next_seq(&mut tx).await?;
        let (target, revision) =
            if others == 0 { (work, revision) } else { apart(&mut tx, &self.context, work, copy, seq, now).await? };
        let written = self.metadata_in(&mut tx, target, revision, provider, found, true).await?;
        if target != work {
            let on = if let Written::Merged { into } = written { into } else { target };
            let mut moves = Moves::of(&mut tx, copy).await?;
            labels_follow(&mut tx, work, on, &mut moves, seq).await?;
        }
        // As a match chosen by hand that's kept apart, nothing's written.
        if written != Written::KeptApart {
            tx.commit().await?;
            self.told_my_list_moves().await;
        }
        Ok(written)
    }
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
    /// `limit` matched by close calls settled without the copy's runtime
    /// while the probe was yet to read its files, which it now has: to
    /// decide again, each work once, by its latest. Not one with a copy
    /// the owner placed there, whose choice stays, nor one with a copy whose
    /// close call doesn't wait for it (or that has none): a work matched
    /// already that close calls went into is left for the owner to check.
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
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               JOIN match_close_calls c ON c.id = (
                   SELECT x.id FROM copies p CROSS JOIN match_close_calls x ON x.copy_id = p.id
                   WHERE p.work_id = w.id AND x.revisit = 1 AND x.asked_title IS NOT NULL
                   ORDER BY x.decided DESC, x.id LIMIT 1)
               WHERE lw.library_id = ?1 AND (?2 IS NULL OR lw.work_id > ?2)
                 AND lw.work_id IN (SELECT p.work_id FROM match_close_calls x JOIN copies p ON p.id = x.copy_id
                                    WHERE x.revisit = 1)
                 AND EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.duration IS NOT NULL)
                 AND w.kind = 'movie' AND w.origin = 'provider'
                 AND NOT EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.work_by_owner = 1)
                 AND NOT EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.part_of IS NULL
                                 AND NOT EXISTS (SELECT 1 FROM match_close_calls x WHERE x.copy_id = p.id AND x.revisit = 1))
               ORDER BY lw.work_id LIMIT ?3"#,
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

    /// Writes what deciding `work`'s close calls again found, if the work is
    /// still at `revision` and its close calls still wait for it: `false`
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
            Rechecked::Confirmed(None) => forget(&mut tx, work).await?,
            Rechecked::Confirmed(Some(close)) => {
                let chosen = close.chosen.to_json().to_string();
                let runners_up =
                    Value::Array(close.runners_up.iter().map(MatchCandidate::to_json).collect()).to_string();
                sqlx::query!(
                    "UPDATE match_close_calls SET settled = ?2, chosen = ?3, runners_up = ?4, revisit = 0
                     WHERE copy_id IN (SELECT id FROM copies WHERE work_id = ?1)",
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

    /// Deciding `work`'s close calls again found, by the copy's runtime,
    /// another movie: the work becomes it, as matching would have made it
    /// with the runtime known, if the work is still at `revision` and its
    /// close calls wait for it. Its ids and the provider's fields are
    /// replaced (what the owner set stays), and `close` is kept as its
    /// copies' close call. Not the owner's choice: a work another already
    /// has an id of is left as it is, not decided again, for the owner to
    /// check, its candidates taking what `close` knows of their runtimes.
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
        forget(&mut tx, work).await?;
        let seq = crate::next_seq(&mut tx).await?;
        crate::matched::apply(&mut tx, &self.context, work, "movie", provider, found, true, seq, now).await?;
        let of = matched_by(&mut tx, work, "movie").await?;
        record(&mut tx, &self.context, &of, provider, close, asked, now).await?;
        tx.commit().await?;
        Ok(Written::Matched)
    }
}

/// `work`'s close calls stay, not decided again; of their candidates,
/// those among `known` with a runtime take it, and whether it agrees with
/// the copy's (not whether that ruled them out: what settled it stays).
async fn kept(tx: &mut Transaction<'static, Sqlite>, work: Uuid, known: &[MatchCandidate]) -> Result<(), CatalogError> {
    let rows = sqlx::query!(
        r#"SELECT c.id AS "id!: Uuid", c.chosen, c.runners_up FROM match_close_calls c JOIN copies p ON p.id = c.copy_id
           WHERE p.work_id = ?1"#,
        work
    )
    .fetch_all(&mut **tx)
    .await?;
    let learn = |mut candidate: MatchCandidate| {
        if let Some(now) = known.iter().find(|k| k.id == candidate.id && k.runtime.is_some()) {
            // Not whether it was ruled out: what settled it is as it was.
            candidate.runtime = now.runtime;
            candidate.runtime_agrees = now.runtime_agrees;
        }
        candidate
    };
    for row in rows {
        let chosen = match serde_json::from_str::<Value>(&row.chosen).ok().as_ref().and_then(MatchCandidate::from_json)
        {
            Some(chosen) => learn(chosen).to_json().to_string(),
            None => row.chosen,
        };
        let runners_up =
            Value::Array(MatchCandidate::list_from(&row.runners_up).into_iter().map(|c| learn(c).to_json()).collect())
                .to_string();
        sqlx::query!(
            "UPDATE match_close_calls SET chosen = ?2, runners_up = ?3, revisit = 0 WHERE id = ?1",
            row.id,
            chosen,
            runners_up
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Whether `work` is still at `revision`, its close calls decided again
/// ([`Catalog::close_calls_to_revisit`]), and one waits for it.
async fn to_revisit(tx: &mut Transaction<'static, Sqlite>, work: Uuid, revision: i64) -> Result<bool, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM works w WHERE w.id = ?1 AND w.revision = ?2
               AND EXISTS (SELECT 1 FROM match_close_calls c JOIN copies p ON p.id = c.copy_id
                           WHERE p.work_id = w.id AND c.revisit = 1)
               AND w.kind = 'movie' AND w.origin = 'provider'
               AND NOT EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.work_by_owner = 1)
               AND NOT EXISTS (SELECT 1 FROM copies p WHERE p.work_id = w.id AND p.part_of IS NULL
                               AND NOT EXISTS (SELECT 1 FROM match_close_calls x WHERE x.copy_id = p.id AND x.revisit = 1))) AS "x!: bool""#,
        work,
        revision
    )
    .fetch_one(&mut **tx)
    .await?)
}
