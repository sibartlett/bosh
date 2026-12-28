//! Of works found already, those that have what's asked of them beyond
//! what [`WorksQuery`](crate::WorksQuery) filters by: the age they're for,
//! their ratings, dates, season and status, their pictures, and what their
//! files are (jellyfin.md#browsing).

use std::collections::HashSet;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, ids_json};

/// A file's picture size, as apps built for Jellyfin sort them: by its
/// width, or for 4K its height too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureSize {
    /// Under 1,200 pixels wide.
    Sd,
    Hd,
    /// From 3,800 pixels wide or 2,100 high.
    Uhd,
}

/// What works must have, all of it. `None` and an empty list ask nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Having {
    /// For this age or younger, or this age or older. An unrated work is
    /// either.
    pub age_at_most: Option<u8>,
    pub age_at_least: Option<u8>,
    /// Whether it has an age rating that says an age.
    pub rated: Option<bool>,
    /// The audience's and the critics' ratings, 0 to 10, from these up.
    pub audience_from: Option<f64>,
    pub critics_from: Option<f64>,
    /// Released or first aired from this day, and by this day
    /// (`YYYY-MM-DD`): never one with no date.
    pub released_from: Option<String>,
    pub released_by: Option<String>,
    /// Whether its day is still to come: one with no date is neither.
    pub to_come: Option<bool>,
    /// An episode of the season of this number.
    pub season: Option<i64>,
    /// A show with one of these statuses (`continuing`).
    pub statuses: Vec<String>,
    /// With a chosen picture of one of these kinds (`backdrop`). An
    /// episode's `poster` is its still.
    pub pictures: Vec<String>,
    /// The largest of its copies is one of these; a show or a season, that
    /// of any episode of it.
    pub sizes: Vec<PictureSize>,
    /// Whether a copy has subtitles, in its file or beside it: a show or a
    /// season, whether any episode has.
    pub subtitles: Option<bool>,
    /// Minimum dimensions of the item itself, each across its visible files.
    pub min_width: Option<i64>,
    pub min_height: Option<i64>,
    pub overview: Option<bool>,
    pub tmdb: Option<bool>,
    pub imdb: Option<bool>,
    /// A rating on the title itself or on one of its visible episodes.
    pub official_rating: Option<bool>,
    pub locked: Option<bool>,
    /// Exact credited name.
    pub person: Option<String>,
}

impl Catalog {
    /// Of `works`, which `access` sees, those that have all of `having`. A
    /// show's and a season's files are those of the episodes `access` sees,
    /// in the libraries it sees.
    pub async fn works_having(
        &self,
        access: &Access,
        works: &[Uuid],
        having: &Having,
    ) -> Result<HashSet<Uuid>, CatalogError> {
        if works.is_empty() || *having == Having::default() {
            return Ok(works.iter().copied().collect());
        }
        let list = |values: &[String]| (!values.is_empty()).then(|| serde_json::Value::from(values).to_string());
        let works = ids_json(works);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let (statuses, pictures) = (list(&having.statuses), list(&having.pictures));
        let sizes: Vec<i64> = having.sizes.iter().map(|size| *size as i64).collect();
        let sizes = (!sizes.is_empty()).then(|| serde_json::Value::from(sizes).to_string());
        let today = self.context.today();
        Ok(sqlx::query_scalar!(
            r#"WITH asked AS MATERIALIZED (SELECT DISTINCT unhex(value) AS id FROM json_each(?1)),
               -- The movies and episodes whose files are each one's: read only where files are asked about.
               titles AS (
                 SELECT a.id AS work, a.id AS title FROM asked a CROSS JOIN works t ON t.id = a.id
                 WHERE t.kind IN ('movie', 'episode') AND (?16 IS NOT NULL OR ?17 IS NOT NULL OR ?18 IS NOT NULL OR ?19 IS NOT NULL)
                 UNION ALL
                 SELECT a.id, e.id FROM asked a CROSS JOIN works t ON t.id = a.id AND t.kind = 'show'
                 CROSS JOIN works e ON e.root_id = t.id AND e.kind = 'episode'
                 WHERE ?16 IS NOT NULL OR ?17 IS NOT NULL OR ?23 IS NOT NULL
                 UNION ALL
                 SELECT a.id, e.id FROM asked a CROSS JOIN works t ON t.id = a.id AND t.kind = 'season'
                 CROSS JOIN works e ON e.parent_id = t.id AND e.kind = 'episode'
                 WHERE ?16 IS NOT NULL OR ?17 IS NOT NULL OR ?23 IS NOT NULL),
               filed AS MATERIALIZED (
                 SELECT x.work, x.title,
                        MAX(CASE WHEN f.width >= 3800 OR f.height >= 2100 THEN 2 WHEN f.width >= 1200 THEN 1
                                 WHEN f.width > 0 THEN 0 END) AS size,
                        MAX(f.width) AS width, MAX(f.height) AS height,
                        NULLIF(w.content_rating, '') IS NOT NULL AS rated,
                        MAX(?17 IS NOT NULL AND (
                            EXISTS (SELECT 1 FROM file_tracks k WHERE k.file_id = f.id AND k.kind = 'subtitle')
                            OR EXISTS (SELECT 1 FROM json_each(f.sidecars) b
                                       WHERE json_extract(b.value, '$.kind') = 'subtitle'))) AS subtitles
                 FROM titles x CROSS JOIN works w ON w.id = x.title
                 CROSS JOIN visible_copies c ON c.work_id = w.id
                 CROSS JOIN copy_parts p ON p.copy_id = c.id CROSS JOIN files f ON f.id = p.file_id
                 CROSS JOIN locations l ON l.id = f.location_id
                 WHERE (?2 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                   AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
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
                 GROUP BY x.work, x.title)
               SELECT w.id AS "id!: Uuid" FROM asked a CROSS JOIN works w ON w.id = a.id
               WHERE (?4 IS NULL OR w.min_age IS NULL OR w.min_age <= ?4)
                 AND (?5 IS NULL OR w.min_age IS NULL OR w.min_age >= ?5)
                 AND (?6 IS NULL OR (w.min_age IS NOT NULL) = ?6)
                 AND (?7 IS NULL OR w.audience_rating >= ?7)
                 AND (?8 IS NULL OR w.critic_rating >= ?8)
                 AND (?9 IS NULL OR w.date >= ?9)
                 AND (?10 IS NULL OR w.date <= ?10)
                 AND (?11 IS NULL OR (w.date > ?12) = ?11)
                 AND (?13 IS NULL OR (w.kind = 'episode'
                                      AND (SELECT s."index" FROM works s WHERE s.id = w.parent_id) = ?13))
                 AND (?14 IS NULL OR (w.kind = 'show' AND w.status IN (SELECT value FROM json_each(?14))))
                 AND (?15 IS NULL OR EXISTS (
                      SELECT 1 FROM artwork p WHERE p.work_id = w.id AND p.chosen = 1 AND p.blob IS NOT NULL
                        AND CASE WHEN w.kind = 'episode' AND p.kind = 'thumb'
                              THEN EXISTS (SELECT 1 FROM json_each(?15) WHERE value IN ('poster', 'thumb'))
                              ELSE p.kind IN (SELECT value FROM json_each(?15)) END))
                 AND (?16 IS NULL OR EXISTS (SELECT 1 FROM filed h WHERE h.work = w.id
                                             AND h.size IN (SELECT value FROM json_each(?16))))
                 AND (?17 IS NULL OR EXISTS (SELECT 1 FROM filed h WHERE h.work = w.id AND h.subtitles) = ?17)
                 AND ((?18 IS NULL AND ?19 IS NULL) OR EXISTS (
                   SELECT 1 FROM filed h WHERE h.work = w.id AND h.title = w.id
                     AND (?18 IS NULL OR h.width >= ?18) AND (?19 IS NULL OR h.height >= ?19)))
                 AND (?20 IS NULL OR (NULLIF(w.summary, '') IS NOT NULL) = ?20)
                 AND (?21 IS NULL OR EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id AND i.provider = 'tmdb') = ?21)
                 AND (?22 IS NULL OR EXISTS (SELECT 1 FROM work_ids i WHERE i.work_id = w.id AND i.provider = 'imdb') = ?22)
                 AND (?23 IS NULL OR (NULLIF(w.content_rating, '') IS NOT NULL OR EXISTS (
                   SELECT 1 FROM filed h WHERE h.work = w.id AND h.rated)) = ?23)
                 AND (?24 IS NULL OR w.refresh_locked = ?24)
                 AND (?25 IS NULL OR EXISTS (SELECT 1 FROM credits c JOIN people p ON p.id = c.person_id
                                              WHERE c.work_id = w.id AND p.name = ?25))"#,
            works,
            libraries,
            rules,
            having.age_at_most,
            having.age_at_least,
            having.rated,
            having.audience_from,
            having.critics_from,
            having.released_from,
            having.released_by,
            having.to_come,
            today,
            having.season,
            statuses,
            pictures,
            sizes,
            having.subtitles,
            having.min_width,
            having.min_height,
            having.overview,
            having.tmdb,
            having.imdb,
            having.official_rating,
            having.locked,
            having.person
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .collect())
    }
}
