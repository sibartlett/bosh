//! A library's cover, for Jellyfin's apps (catalog.md#a-librarys-cover): the
//! posters of its best rated titles, side by side in a wide picture.
//!
//! Which titles those are is worked out by reading the whole library, so it's
//! kept a while, and what was kept is checked each time it's used: a title
//! hidden or gone since is never on a cover.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use uuid::Uuid;

use crate::collections::TOP_RATED_VOTES;
use crate::covers::composed;
use crate::{Access, Catalog, CatalogError, ComposedCover, CoverShape};

/// The most titles a library's cover shows.
pub const LIBRARY_COVER_WORKS: usize = 3;
/// How long a library's best rated titles are kept: a better one that
/// arrives shows on its cover within this.
const KEPT_MS: i64 = 10 * 60_000;
/// How long fewer than [`LIBRARY_COVER_WORKS`] are: the library may be
/// filling up.
const FEW_KEPT_MS: i64 = 30_000;

/// A library's titles for its cover, for those held to `rules`.
#[derive(Debug)]
pub(crate) struct KeptWorks {
    at: i64,
    rules: Option<String>,
    works: Vec<Uuid>,
}

impl KeptWorks {
    fn is_fresh(&self, now: i64) -> bool {
        let kept = if self.works.len() == LIBRARY_COVER_WORKS { KEPT_MS } else { FEW_KEPT_MS };
        (0..kept).contains(&(now - self.at))
    }
}

#[derive(Debug, Default)]
pub(crate) struct LibraryCovers {
    kept: Mutex<HashMap<Uuid, KeptWorks>>,
    /// Held while a library is read, so what several ask at once is read once.
    reading: tokio::sync::Mutex<()>,
}

impl LibraryCovers {
    fn kept(&self, library: Uuid, rules: Option<&str>, now: i64) -> Option<Vec<Uuid>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.get(&library).filter(|k| k.rules.as_deref() == rules && k.is_fresh(now)).map(|k| k.works.clone())
    }
}

impl Catalog {
    /// `library`'s cover, of titles in it that `access` sees: the posters of
    /// its best rated movies or shows ([`LIBRARY_COVER_WORKS`] at most), those
    /// with too few votes to go by after the rest, then those not rated, the
    /// first Bosh knew of first. `None` when it sees no title there with a poster.
    ///
    /// The posters are in an order of their own, so ratings that change places
    /// among them leave the cover as it is.
    pub async fn library_cover(&self, access: &Access, library: Uuid) -> Result<Option<ComposedCover>, CatalogError> {
        if !access.sees_library(library) {
            return Ok(None);
        }
        // As the library itself has them: a title is there in its own right.
        let access = Access::new(Some(vec![library]), access.rules().to_vec());
        let rules = access.rules_json();
        if let Some(cover) = self.kept_cover(&access, library).await? {
            return Ok(cover);
        }
        let _reading = self.library_covers.reading.lock().await;
        if let Some(cover) = self.kept_cover(&access, library).await? {
            return Ok(cover);
        }
        let at = self.context.now_ms();
        let mut works = self.best_rated(library, rules.as_deref()).await?;
        works.sort_unstable();
        let cover = self.wide_cover(&works).await?;
        let mut kept = self.library_covers.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.insert(library, KeptWorks { at, rules, works });
        Ok(cover)
    }

    /// The cover of the titles kept for `library`, if they're fresh, `access`
    /// still sees them all and each still has a copy and a poster.
    async fn kept_cover(&self, access: &Access, library: Uuid) -> Result<Option<Option<ComposedCover>>, CatalogError> {
        let rules = access.rules_json();
        let Some(works) = self.library_covers.kept(library, rules.as_deref(), self.context.now_ms()) else {
            return Ok(None);
        };
        if self.sees_all(access, &works).await?.len() != works.len()
            || self.copied(library, &works).await? != works.len()
        {
            return Ok(None);
        }
        let cover = self.wide_cover(&works).await?;
        let posters = cover.as_ref().map_or(0, |cover| cover.posters.len());
        Ok((posters == works.len()).then_some(cover))
    }

    /// How many of `works` have a copy in `library`.
    async fn copied(&self, library: Uuid, works: &[Uuid]) -> Result<usize, CatalogError> {
        let works = crate::ids_json(works);
        let copied = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM library_works
               WHERE library_id = ?1 AND added IS NOT NULL AND work_id IN (SELECT unhex(value) FROM json_each(?2))"#,
            library,
            works
        )
        .fetch_one(self.db.read())
        .await?;
        Ok(usize::try_from(copied).unwrap_or(0))
    }

    /// The cover of `works`' posters, in order; none without any.
    async fn wide_cover(&self, works: &[Uuid]) -> Result<Option<ComposedCover>, CatalogError> {
        let posters = self.chosen_pictures(works, "poster").await?;
        Ok(composed(CoverShape::Wide, works, &posters))
    }

    /// `library`'s best rated titles with a poster that `rules` allow, the
    /// best first, at most [`LIBRARY_COVER_WORKS`]. A rating counts from
    /// [`TOP_RATED_VOTES`].
    async fn best_rated(&self, library: Uuid, rules: Option<&str>) -> Result<Vec<Uuid>, CatalogError> {
        let limit = i64::try_from(LIBRARY_COVER_WORKS).unwrap_or(i64::MAX);
        Ok(sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM library_works lw CROSS JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.added IS NOT NULL
                 AND EXISTS (SELECT 1 FROM artwork a WHERE a.work_id = w.id AND a.kind = 'poster' AND a.chosen = 1
                             AND a.blob IS NOT NULL)
                 AND (?2 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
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
          SELECT (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?2, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?2, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY IFNULL(w.audience_votes, 0) >= ?4 DESC, w.audience_rating DESC, w.id LIMIT ?3"#,
            library,
            rules,
            limit,
            TOP_RATED_VOTES
        )
        .fetch_all(self.db.read())
        .await?)
    }
}
