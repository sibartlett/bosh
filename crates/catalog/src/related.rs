//! Related works (catalog.md#more-like-this): the titles a provider relates
//! a movie or show to (TMDB's recommendations and similar titles), kept by
//! the provider's ids in its order, and the one ranking every client's
//! "More like this" uses ([`Catalog::works_like`]): a film's box set
//! first (up to half the row; never a hidden one), then those of the
//! provider's titles here, then the rest of a long box set, then the
//! catalog's own score.
//!
//! Lists are kept by id, not by work, so a title added to the library
//! after them is found through its ids (`work_ids`) when it's matched,
//! without asking the provider again.

use std::collections::HashSet;

use uuid::Uuid;

use crate::queried::{LIKE_AT_MOST, Queried, SortKey};
use crate::{Access, Catalog, CatalogError};

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// The works of its kind a provider relates a movie or show to, by the
/// provider's own ids, each list in its order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Related {
    /// What people who liked it liked too (TMDB's `recommendations`).
    pub recommended: Vec<String>,
    /// What's like it by its genres and keywords (TMDB's `similar`).
    pub similar: Vec<String>,
    /// What the provider's list of recommendations says of each, kept as
    /// references for those that aren't here
    /// (automation.md#titles-that-arent-here).
    pub titles: Vec<crate::NewTitle>,
}

/// The most ids each list keeps: a page of TMDB's.
const RELATED_AT_MOST: usize = 20;

/// Where the films of a work's box set go in the works like it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxSetFilms {
    /// First, up to half the row: Jellyfin apps' Similar, which they read
    /// "more in this set" from.
    First,
    /// Left out, wherever else they'd rank: a page that shows the set in a
    /// row of its own (the web client's Part of). A hidden set isn't shown
    /// there, so its films rank as any others do. Only TMDB gives box sets,
    /// so a film is in one at most: the one Part of shows.
    LeftOut,
}

/// A matched movie or show whose related lists its provider's answer left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithoutRelated {
    pub id: Uuid,
    /// `movie` or `show`.
    pub kind: String,
    /// The provider's own id for it.
    pub value: String,
}

/// Writes `related`, from `provider`, as `work`'s lists in place of those
/// it had, as asked for `now`, and keeps its recommendations' references
/// as `kept` says; references no one was shown go once they're a week old
/// ([`crate::not_here::forget_unshown`]), so a library's refreshes don't
/// pile them up.
pub(crate) async fn write(
    tx: &mut Tx,
    work: Uuid,
    provider: &str,
    related: &Related,
    now: i64,
    kept: crate::not_here::Kept,
) -> Result<(), CatalogError> {
    sqlx::query!("DELETE FROM work_related WHERE work_id = ?1", work).execute(&mut **tx).await?;
    for (list, ids) in [("recommended", &related.recommended), ("similar", &related.similar)] {
        let mut seen = HashSet::new();
        let kept = ids.iter().filter(|id| !id.is_empty() && seen.insert(id.as_str())).take(RELATED_AT_MOST);
        for (position, value) in kept.enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            sqlx::query!(
                "INSERT INTO work_related (work_id, list, position, provider, value) VALUES (?1, ?2, ?3, ?4, ?5)",
                work,
                list,
                position,
                provider,
                value
            )
            .execute(&mut **tx)
            .await?;
        }
    }
    sqlx::query!("UPDATE works SET related_fetched = ?2 WHERE id = ?1", work, now).execute(&mut **tx).await?;
    crate::not_here::keep(tx, &related.titles, now, kept).await?;
    crate::not_here::forget_unshown(tx, now - crate::TITLES_KEPT_MS).await?;
    Ok(())
}

/// Whether `work` still has `provider`'s id `value` of its kind, as when
/// its lists were asked for: and, when `waiting`, is still waiting for
/// them. Lists written meanwhile (a match, a refresh, a merge) are kept.
pub(crate) async fn still_asked(
    tx: &mut Tx,
    work: Uuid,
    provider: &str,
    value: &str,
    waiting: bool,
) -> Result<bool, CatalogError> {
    let found = sqlx::query_scalar!(
        r#"SELECT 1 AS "one!: i64" FROM works w
           WHERE w.id = ?1 AND (NOT ?4 OR w.related_fetched IS NULL)
             AND EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id AND i.provider = ?2
                         AND i.kind = w.kind AND i.value = ?3)"#,
        work,
        provider,
        value,
        waiting
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(found.is_some())
}

/// Forgets `work`'s lists, as when it's matched to another work with no
/// lists given: matching asks for the new one's.
pub(crate) async fn forget(tx: &mut Tx, work: Uuid) -> Result<(), CatalogError> {
    sqlx::query!("DELETE FROM work_related WHERE work_id = ?1", work).execute(&mut **tx).await?;
    sqlx::query!("UPDATE works SET related_fetched = NULL WHERE id = ?1", work).execute(&mut **tx).await?;
    Ok(())
}

impl Catalog {
    /// Movies and shows in `library` matched to `provider` whose related
    /// lists its answer left out, after `after`, in the order of their ids.
    pub async fn works_without_related(
        &self,
        library: Uuid,
        provider: &str,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<WithoutRelated>, CatalogError> {
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind AS "kind!: String", i.value AS "value!: String"
               FROM works w INDEXED BY works_without_related
               JOIN work_ids i ON i.work_id = w.id AND i.provider = ?2 AND i.kind = w.kind
               WHERE w.origin = 'provider' AND w.related_fetched IS NULL AND w.kind IN ('movie', 'show')
                 AND EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.library_id = ?1)
                 AND (?3 IS NULL OR w.id > ?3)
               ORDER BY w.id LIMIT ?4"#,
            library,
            provider,
            after,
            limit
        )
        .fetch_all(self.db.read())
        .await?;
        // A work with two of the provider's ids (merged) is asked for once.
        let mut seen = HashSet::new();
        Ok(rows
            .into_iter()
            .filter(|r| seen.insert(r.id))
            .map(|r| WithoutRelated { id: r.id, kind: r.kind, value: r.value })
            .collect())
    }

    /// Writes what `provider` said each work asked for in the background
    /// relates it to ([`Self::works_without_related`]), in place of what it
    /// had (empty lists for one it has nothing for, so it isn't asked
    /// again until it's matched or refreshed), in one transaction: only for those
    /// still waiting for their lists and still with the id asked about, so
    /// a match or refresh meanwhile (or a merge) keeps what it wrote. How
    /// many were written.
    pub async fn write_related_asked(
        &self,
        provider: &str,
        written: &[(WithoutRelated, Related)],
    ) -> Result<usize, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let mut count = 0;
        for (asked, related) in written {
            if still_asked(&mut tx, asked.id, provider, &asked.value, true).await? {
                write(&mut tx, asked.id, provider, related, now, crate::not_here::Kept::Known).await?;
                count += 1;
            }
        }
        tx.commit().await?;
        Ok(count)
    }

    /// Up to `limit` works like `work` that `access` sees, best first
    /// (catalog.md#more-like-this): the films of its box set, in release
    /// order (one with only a year after that year's dated films; one with
    /// neither last), up to half the row, then the provider's recommendations that
    /// are here, in its order, then its similar titles, then the rest of
    /// its box set, then the rest by the catalog's own score, each once. Of
    /// its kind, in a library it's in that `access` sees, within the
    /// profile's limits; none for a work `access` doesn't see, or that
    /// isn't a movie or a show. A hidden box set counts for nothing. With
    /// [`BoxSetFilms::LeftOut`], its box set's films are left out instead,
    /// and the row starts with the provider's recommendations.
    pub async fn works_like(
        &self,
        access: &Access,
        work: Uuid,
        limit: u32,
        box_set: BoxSetFilms,
    ) -> Result<Vec<Queried>, CatalogError> {
        if !matches!(self.work_kind(work).await?.as_deref(), Some("movie" | "show")) || !self.sees(access, work).await?
        {
            return Ok(Vec::new());
        }
        let limit = usize::try_from(limit.min(LIKE_AT_MOST)).unwrap_or(usize::MAX);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"WITH source AS (SELECT id, kind FROM works WHERE id = ?1),
               listed AS (
                 SELECT b.work_id AS id, 0 AS list, 0 AS position
                 FROM work_box_sets a JOIN work_box_sets b ON b.provider = a.provider AND b.value = a.value
                 WHERE a.work_id = ?1
                   AND EXISTS (SELECT 1 FROM box_sets s WHERE s.provider = a.provider AND s.provider_id = a.value
                               AND NOT s.hidden)
                 UNION ALL
                 SELECT i.work_id, CASE r.list WHEN 'recommended' THEN 1 ELSE 2 END, r.position
                 FROM work_related r
                 JOIN work_ids i ON i.provider = r.provider AND i.kind = (SELECT kind FROM source) AND i.value = r.value
                 WHERE r.work_id = ?1
               )
               SELECT listed.list AS "list!: i64", w.id AS "id!: Uuid", w.kind AS "kind!: String",
                      w.title AS "title!: String", w.sort_title AS "sort_title!: String", w.year
               FROM listed JOIN works w ON w.id = listed.id
               WHERE w.id <> ?1 AND w.kind = (SELECT kind FROM source) AND w.kind IN ('movie', 'show')
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND v.library_id IN (SELECT library_id FROM library_works WHERE work_id = ?1)
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))
    AND (w.kind <> 'episode'
      OR NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id
                     AND (c.part_of IS NOT NULL OR EXISTS (SELECT 1 FROM copies y WHERE y.part_of = c.id)))
      OR (SELECT IFNULL(MIN(h.seen) OR MAX(h.seen AND h.here), 1) FROM (
          SELECT (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?3, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?3, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY listed.list, listed.position,
                        CASE WHEN w.date IS NOT NULL THEN w.date
                             WHEN w.year IS NOT NULL THEN printf('%04d-99', w.year) END IS NULL,
                        CASE WHEN w.date IS NOT NULL THEN w.date
                             WHEN w.year IS NOT NULL THEN printf('%04d-99', w.year) END,
                        w.sort_title, w.id"#,
            work,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        // A long series (two dozen films) leaves room for TMDB's lists: the
        // rest of it follows them.
        let (set, lists): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.list == 0);
        // Left out: marked seen, so they're passed over wherever they rank.
        let mut seen = HashSet::new();
        let set = match box_set {
            BoxSetFilms::First => set,
            BoxSetFilms::LeftOut => {
                seen.extend(set.iter().map(|r| r.id));
                Vec::new()
            }
        };
        let first = limit.div_ceil(2).min(set.len());
        let mut set = set.into_iter();
        let ordered = set.by_ref().take(first).collect::<Vec<_>>().into_iter().chain(lists).chain(set);
        let mut like: Vec<Queried> = ordered
            .filter(|r| seen.insert(r.id))
            .take(limit)
            .map(|r| Queried {
                id: r.id,
                kind: r.kind,
                title: r.title,
                sort_title: r.sort_title,
                year: r.year,
                library: None,
                key: SortKey::Null,
            })
            .collect();
        if like.len() < limit {
            // Enough to fill the rest past those already listed.
            let wanted = u32::try_from(limit + seen.len()).unwrap_or(u32::MAX);
            for scored in self.works_scored(access, work, wanted).await? {
                if like.len() == limit {
                    break;
                }
                if seen.insert(scored.id) {
                    like.push(scored);
                }
            }
        }
        Ok(like)
    }
}
