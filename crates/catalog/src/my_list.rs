//! A profile's My List and its own ratings (catalog.md#peoples-data):
//! works saved to watch, in the order added, and the profile's rating of a
//! work, 1 to 10. The server's own API and the Jellyfin-compatible API
//! (favorites, likes) both take these paths, so they agree; each change
//! takes the profile's next number and goes out to
//! [`Catalog::people_changes`], for the event stream.
//!
//! My List holds works at the top of their tree (a movie, a show, an
//! artist, a book…), never a season, an episode or an extra: what's saved
//! to watch is the show. A rating is for any kind.

use std::collections::HashSet;

use uuid::Uuid;

use crate::ids_json;
use crate::watched::{DataField, PeopleChange, next_seq};
use crate::{Access, Catalog, CatalogError, WorkSummary};

/// The lowest rating: half a star.
pub const RATING_LEAST: i64 = 1;
/// The highest rating: five stars.
pub const RATING_MOST: i64 = 10;

/// What a change to My List did: whether the work was in it before, and
/// whether it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListChanged {
    pub was: bool,
    pub now: bool,
}

/// One page of a profile's My List, the latest added first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyListPage {
    pub items: Vec<WorkSummary>,
    /// Where the next page starts, if there's one: the last work's time
    /// added and id.
    pub next: Option<(i64, Uuid)>,
    /// Every work in it the profile sees; none when not asked.
    pub total: Option<i64>,
}

/// Whether a work of `kind` with `parent` goes in My List: a work at the
/// top of its tree, not an extra.
pub(crate) fn listable(kind: &str, has_parent: bool) -> bool {
    !has_parent && kind != "extra"
}

impl Catalog {
    /// Those of `works` My List can hold, as [`Catalog::set_listed`]
    /// decides: at the top of their tree, not extras. Clients ask this
    /// rather than guess from the kind.
    pub async fn listable(&self, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let wanted = ids_json(works);
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", kind, parent_id IS NOT NULL AS "has_parent!: bool"
               FROM works WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().filter(|r| listable(&r.kind, r.has_parent)).map(|r| r.id).collect())
    }

    /// Puts `work` in `profile`'s My List, or takes it out: what it did,
    /// `None` if there's no such work. A work already so is left as it
    /// is, keeping when it was added. Refused for a work My List doesn't
    /// hold (a season, an episode, an extra).
    pub async fn set_listed(
        &self,
        profile: Uuid,
        work: Uuid,
        listed: bool,
    ) -> Result<Option<ListChanged>, CatalogError> {
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(found) = sqlx::query!(
            r#"SELECT w.kind, w.parent_id IS NOT NULL AS "has_parent!: bool",
                      (SELECT s.listed FROM work_states s WHERE s.profile_id = ?2 AND s.work_id = w.id) AS listed
               FROM works w WHERE w.id = ?1"#,
            work,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        if !listable(&found.kind, found.has_parent) {
            return Err(crate::invalid("work", "catalog.invalid.notListable"));
        }
        let was = found.listed.is_some();
        if was == listed {
            return Ok(Some(ListChanged { was, now: was }));
        }
        let seq = next_seq(&mut tx, profile).await?;
        let at = listed.then_some(now);
        sqlx::query!(
            "INSERT INTO work_states (profile_id, work_id, listed, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (profile_id, work_id) DO UPDATE SET listed = excluded.listed, seq = excluded.seq",
            profile,
            work,
            at,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.changed(PeopleChange::one(profile, work, seq, vec![DataField::Listed]));
        Ok(Some(ListChanged { was, now: listed }))
    }

    /// Sets `profile`'s rating of `work`, 1 to 10, or clears it (`None`):
    /// the rating before, `None` if there's no such work (`Some(None)`
    /// when it had none). Refused outside 1 to 10.
    pub async fn set_rating(
        &self,
        profile: Uuid,
        work: Uuid,
        rating: Option<i64>,
    ) -> Result<Option<Option<i64>>, CatalogError> {
        if rating.is_some_and(|r| !(RATING_LEAST..=RATING_MOST).contains(&r)) {
            return Err(crate::invalid("rating", "catalog.invalid.rating"));
        }
        let now = self.context.now_ms();
        let mut tx = self.db.write().await?;
        let Some(was) = sqlx::query!(
            r#"SELECT (SELECT s.rating FROM work_states s WHERE s.profile_id = ?2 AND s.work_id = w.id) AS rating
               FROM works w WHERE w.id = ?1"#,
            work,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| row.rating) else {
            return Ok(None);
        };
        if was == rating {
            return Ok(Some(was));
        }
        let seq = next_seq(&mut tx, profile).await?;
        let rated = rating.map(|_| now);
        sqlx::query!(
            "INSERT INTO work_states (profile_id, work_id, rating, rated, seq) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (profile_id, work_id) DO UPDATE
             SET rating = excluded.rating, rated = excluded.rated, seq = excluded.seq",
            profile,
            work,
            rating,
            rated,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.changed(PeopleChange::one(profile, work, seq, vec![DataField::Rating]));
        Ok(Some(was))
    }

    /// A page of `profile`'s My List that `access` sees, the latest added
    /// first, after `after` (a page's `next`), with how many there are in
    /// all when `counted`. A work the profile may not see is never listed
    /// or counted.
    pub async fn my_list(
        &self,
        access: &Access,
        profile: Uuid,
        after: Option<(i64, Uuid)>,
        limit: u32,
        counted: bool,
    ) -> Result<MyListPage, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let (after_at, after_id) = after.map_or((None, None), |(at, id)| (Some(at), Some(id)));
        // One more than asked, to know whether there's a next page.
        let asked = i64::from(limit) + 1;
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year, s.listed AS "listed!: i64",
                      IFNULL(SUM(lw.copies), 0) AS "copies!: i64", IFNULL(SUM(lw.reachable), 0) AS "reachable!: i64"
               FROM work_states s JOIN works w ON w.id = s.work_id
               LEFT JOIN library_works lw ON lw.work_id = w.id
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               WHERE s.profile_id = ?1 AND s.listed IS NOT NULL
                 AND (?4 IS NULL OR s.listed < ?4 OR (s.listed = ?4 AND w.id < ?5))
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
               GROUP BY w.id
               HAVING ?2 IS NULL OR COUNT(lw.work_id) > 0
               ORDER BY s.listed DESC, w.id DESC LIMIT ?6"#,
            profile,
            libraries,
            rules,
            after_at,
            after_id,
            asked
        )
        .fetch_all(&mut *read)
        .await?;
        let total = if !counted {
            None
        } else {
            Some(
                sqlx::query_scalar!(
                    r#"SELECT COUNT(*) AS "n!: i64" FROM work_states s JOIN works w ON w.id = s.work_id
               WHERE s.profile_id = ?1 AND s.listed IS NOT NULL
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
                    profile,
                    libraries,
                    rules
                )
                .fetch_one(&mut *read)
                .await?,
            )
        };
        drop(read);
        let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
        let mut items = Vec::with_capacity(rows.len());
        let mut last = None;
        for row in rows.into_iter().take(usize::try_from(limit).unwrap_or(usize::MAX)) {
            last = Some((row.listed, row.id));
            items.push(WorkSummary {
                id: row.id,
                kind: row.kind,
                title: row.title,
                sort_title: row.sort_title,
                year: row.year,
                copies: row.copies,
                reachable: row.reachable,
            });
        }
        self.shows_as_seen(access, items.iter_mut()).await?;
        Ok(MyListPage { items, next: if more { last } else { None }, total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn my_list_holds_works_at_the_top() {
        assert!(listable("movie", false));
        assert!(listable("show", false));
        assert!(!listable("episode", true));
        assert!(!listable("season", true));
        assert!(!listable("extra", false));
    }
}
