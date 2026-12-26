//! What a show's page reads (catalog.md#kinds, #availability-and-wants): its seasons
//! with how many episodes each has, has here, has aired and the profile has
//! watched, and a season's episodes in order with their numbers in each
//! order, air dates and copies. Copies count only in the libraries the
//! profile's [`Access`] sees; whether it sees the show at all is the
//! caller's check (`work_summaries`).

use std::collections::HashMap;

use uuid::Uuid;

use crate::attention::first_file;
use crate::{Access, Catalog, CatalogError};

/// A show's own facts beyond a work's: its order and status, and when its
/// episodes aired.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShowOwnFacts {
    /// `aired`, `dvd` or `absolute`; `aired` until the owner chooses.
    pub episode_order: String,
    /// `continuing`, `ended` or `canceled`, once matched.
    pub status: Option<String>,
    /// Its own date, else the first episode's the profile sees, and the
    /// last one's, specials aside.
    pub first_aired: Option<String>,
    pub last_aired: Option<String>,
    /// The date of the next episode it sees to air, after today.
    pub next_aired: Option<String>,
    /// The orders its provider numbers its episodes in, `aired` first:
    /// those an administrator may choose among. The absolute numbers
    /// worked out from TMDB's aired order place files numbered so, and
    /// aren't an order offered.
    pub episode_orders: Vec<String>,
}

/// A season of a show, as its page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonListed {
    pub id: Uuid,
    /// 0 for specials.
    pub number: i64,
    pub title: String,
    pub summary: Option<String>,
    /// Its first episode's air date.
    pub date: Option<String>,
    /// The episodes it has, here or not.
    pub episodes: i64,
    /// Those aired by today, or without a date (a file's).
    pub aired: i64,
    /// Those with a copy in a library the profile sees.
    pub copied: i64,
    /// Those with one that plays now.
    pub reachable: i64,
    /// Those aired without a copy here: missing.
    pub missing: i64,
    /// Those the profile has watched.
    pub watched: i64,
    /// Those aired with a copy here that it hasn't: what Mark as watched
    /// would mark, so none left is all marked.
    pub left: i64,
}

/// An episode of a season, as its page lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeListed {
    pub id: Uuid,
    /// Its number in its season: none for a file's not yet placed (its
    /// show unmatched, numbered by date).
    pub number: Option<i64>,
    /// Its number counted from the show's first episode, specials aside.
    pub absolute: Option<f64>,
    pub title: String,
    pub summary: Option<String>,
    /// When it aired, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Milliseconds, from the provider.
    pub runtime: Option<i64>,
    /// Its copies that the profile gets, and those that play now.
    pub copies: i64,
    pub reachable: i64,
    /// Its newest copy's duration that's known, in milliseconds.
    pub duration: Option<i64>,
    /// Whether it airs after today.
    pub to_air: bool,
    /// The episode whose file it's in (a double episode's first), when
    /// every copy of it the profile sees is such a file's.
    pub follows: Option<Uuid>,
}

impl Catalog {
    /// `show`'s own facts, when it's a show: its dates by the episodes
    /// `access` sees, but for its own.
    pub async fn show_facts(&self, access: &Access, show: Uuid) -> Result<Option<ShowOwnFacts>, CatalogError> {
        let (today, rules) = (self.context.today(), access.rules_json());
        // Each date from its end of the index to the first episode the rules
        // allow: they're slow to check, and a show may have a thousand.
        let Some(row) = sqlx::query!(
            r#"SELECT sh.episode_order, sh.status,
                      COALESCE(sh.date, (SELECT w.date FROM works w INDEXED BY works_by_root_date
                                          WHERE w.root_id = sh.id AND w.kind = 'episode' AND w.date IS NOT NULL
                                            AND (SELECT s."index" FROM works s WHERE s.id = w.parent_id) <> 0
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
                                          ORDER BY w.date LIMIT 1)) AS "first_aired?: String",
                      (SELECT w.date FROM works w INDEXED BY works_by_root_date
                                          WHERE w.root_id = sh.id AND w.kind = 'episode' AND w.date <= ?2
                                            AND (SELECT s."index" FROM works s WHERE s.id = w.parent_id) <> 0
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
                                          ORDER BY w.date DESC LIMIT 1) AS "last_aired?: String",
                      (SELECT w.date FROM works w INDEXED BY works_by_root_date
                                          WHERE w.root_id = sh.id AND w.kind = 'episode' AND w.date > ?2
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
                                          ORDER BY w.date LIMIT 1) AS "next_aired?: String"
               FROM works sh WHERE sh.id = ?1 AND sh.kind = 'show'"#,
            show,
            today,
            rules
        )
        .fetch_optional(self.db.read())
        .await?
        else {
            return Ok(None);
        };
        let episode_orders = sqlx::query_scalar!(
            r#"SELECT DISTINCT n."order" AS "order!: String" FROM episode_numbers n JOIN works e ON e.id = n.work_id
               WHERE e.root_id = ?1 AND n."order" <> 'absolute'
               ORDER BY n."order" <> 'aired', n."order""#,
            show
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(Some(ShowOwnFacts {
            episode_orders,
            episode_order: row.episode_order.unwrap_or_else(|| "aired".to_owned()),
            status: row.status,
            first_aired: row.first_aired,
            last_aired: row.last_aired,
            next_aired: row.next_aired,
        }))
    }

    /// The first of `show`'s files `access` sees, as its location's root
    /// and its path there.
    pub async fn show_first_file(&self, access: &Access, show: Uuid) -> Result<Option<(String, String)>, CatalogError> {
        let libraries = access.libraries_json();
        Ok(first_file(self.db.read(), show, libraries.as_deref()).await?.map(|f| (f.root, f.path)))
    }

    /// `show`'s seasons in order, specials last, with their episodes
    /// counted for `profile` and what `access` sees: a season or an
    /// episode it may not see is left out (catalog.md#next-up).
    pub async fn show_seasons(
        &self,
        access: &Access,
        profile: Uuid,
        show: Uuid,
    ) -> Result<Vec<SeasonListed>, CatalogError> {
        let today = self.context.today();
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let silent = crate::ids_json(&self.silent_episodes(access, Some(&[show])).await?);
        Ok(sqlx::query!(
            r#"WITH seen AS (
                   SELECT w.id, w.parent_id, w.date,
                          (w.date IS NULL OR w.date <= ?4) AS aired,
                          EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.copies > 0
                            AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))) AS copied,
                          EXISTS (SELECT 1 FROM library_works lw WHERE lw.work_id = w.id AND lw.reachable > 0
                            AND lw.work_id NOT IN (SELECT unhex(value) FROM json_each(?6))
                            AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))) AS reachable,
                          EXISTS (SELECT 1 FROM work_states st WHERE st.work_id = w.id AND st.profile_id = ?3
                            AND st.watched = 1) AS watched
                   FROM works w WHERE w.root_id = ?1 AND w.kind = 'episode'
                     AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
               SELECT s.id AS "id!: Uuid", s."index" AS "number!: i64", s.title, s.summary,
                      coalesce(s.date, (SELECT MIN(e.date) FROM seen e WHERE e.parent_id = s.id)) AS "date?: String",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id) AS "episodes!: i64",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id AND e.aired) AS "aired!: i64",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id AND e.copied) AS "copied!: i64",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id AND e.reachable) AS "reachable!: i64",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id AND e.aired AND NOT e.copied)
                        AS "missing!: i64",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id AND e.watched) AS "watched!: i64",
                      (SELECT COUNT(*) FROM seen e WHERE e.parent_id = s.id AND e.aired AND e.copied AND NOT e.watched)
                        AS "left!: i64"
               FROM works s WHERE s.parent_id = ?1 AND s.kind = 'season' AND s."index" IS NOT NULL
                 AND EXISTS (SELECT 1 FROM works w WHERE w.id = s.id
                   AND (?5 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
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
          SELECT (?5 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?5) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?5, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?5, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
               ORDER BY s."index" = 0, s."index""#,
            show,
            libraries,
            profile,
            today,
            rules,
            silent
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| SeasonListed {
            id: r.id,
            number: r.number,
            title: r.title,
            summary: r.summary,
            date: r.date,
            episodes: r.episodes,
            aired: r.aired,
            copied: r.copied,
            reachable: r.reachable,
            missing: r.missing,
            watched: r.watched,
            left: r.left,
        })
        .collect())
    }

    /// Season `number` of `show` and its episodes in order (those not yet
    /// placed after, by date), their copies counted in the libraries
    /// `access` sees; `None` when the show has no such season, or `access`
    /// may not see it. Episodes it may not see are left out.
    pub async fn season_episodes(
        &self,
        access: &Access,
        show: Uuid,
        number: i64,
    ) -> Result<Option<(Uuid, Vec<EpisodeListed>)>, CatalogError> {
        let rules = access.rules_json();
        let Some(season) = sqlx::query_scalar!(
            r#"SELECT w.id AS "id!: Uuid" FROM works w WHERE w.parent_id = ?1 AND w.kind = 'season' AND w."index" = ?2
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
               ORDER BY w.id LIMIT 1"#,
            show,
            number,
            rules
        )
        .fetch_optional(self.db.read())
        .await?
        else {
            return Ok(None);
        };
        let libraries = access.libraries_json();
        let today = self.context.today();
        let mut episodes: Vec<EpisodeListed> = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w."index" AS "number?: i64", w.title, w.summary, w.date, w.runtime,
                      (SELECT n.number FROM episode_numbers n WHERE n.work_id = w.id AND n."order" = 'absolute')
                        AS "absolute?: f64",
                      IFNULL((SELECT SUM(lw.copies) FROM library_works lw WHERE lw.work_id = w.id
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))), 0) AS "copies!: i64",
                      IFNULL((SELECT SUM(lw.reachable) FROM library_works lw WHERE lw.work_id = w.id
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))), 0) AS "reachable!: i64",
                      (SELECT c.duration FROM visible_copies c WHERE c.work_id = w.id AND c.duration IS NOT NULL
                         AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                              JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                              AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                              AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                         ORDER BY c.added DESC LIMIT 1) AS "duration?: i64",
                      coalesce(w.date > ?3, 0) AS "to_air!: bool",
                      (SELECT m.work_id
                        FROM copies f JOIN copies m ON m.id = f.part_of
                        WHERE f.work_id = w.id AND f.part_of IS NOT NULL
                          AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = f.part_of OR y.part_of = IFNULL(f.part_of, f.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                          AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                               AND (?2 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                               FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                               WHERE p.copy_id = f.id)
                          AND NOT EXISTS (SELECT 1 FROM copies o WHERE o.work_id = f.work_id
                               AND o.part_of IS NULL
                               AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                               AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
                                    AND (?2 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                                    FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
                                    WHERE p.copy_id = o.id))
                        ORDER BY m.added, m.id LIMIT 1) AS "follows?: Uuid"
               FROM works w WHERE w.parent_id = ?1 AND w.kind = 'episode'
                 AND (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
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
          SELECT (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?4, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?4, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY w."index" IS NULL, w."index", w.date, w.title, w.id"#,
            season,
            libraries,
            today,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| EpisodeListed {
            to_air: r.to_air,
            follows: r.follows,
            id: r.id,
            number: r.number,
            absolute: r.absolute,
            title: r.title,
            summary: r.summary,
            date: r.date,
            runtime: r.runtime,
            copies: r.copies,
            reachable: r.reachable,
            duration: r.duration,
        })
        .collect();
        let ids: Vec<Uuid> = episodes.iter().map(|e| e.id).collect();
        let seen = self.copies_seen(access, &ids).await?;
        for episode in &mut episodes {
            if let Some(copies) = seen.get(&episode.id) {
                (episode.copies, episode.reachable) = *copies;
            }
        }
        Ok(Some((season, episodes)))
    }

    /// How many seasons each of `shows` has, specials aside, for their
    /// cards.
    pub async fn season_counts(&self, shows: &[Uuid]) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::ids_json(shows);
        Ok(sqlx::query!(
            r#"SELECT s.parent_id AS "show!: Uuid", COUNT(*) AS "seasons!: i64" FROM works s
               WHERE s.parent_id IN (SELECT unhex(value) FROM json_each(?1)) AND s.kind = 'season' AND s."index" > 0
               GROUP BY s.parent_id"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.show, r.seasons))
        .collect())
    }

    /// Where each of `episodes` is: its show, the show's title, and its
    /// season and number there, for a search's results. One whose show
    /// `access`'s rules hide (by the show's own age or labels, which its
    /// episode may not share) is left out.
    pub async fn episode_places(
        &self,
        access: &Access,
        episodes: &[Uuid],
    ) -> Result<HashMap<Uuid, EpisodePlace>, CatalogError> {
        let wanted = crate::ids_json(episodes);
        let rules = access.rules_json();
        let mut also = self.also_in_row(access, episodes).await?;
        Ok(sqlx::query!(
            r#"SELECT e.id AS "id!: Uuid", sh.id AS "show!: Uuid", sh.title AS show_title,
                      s."index" AS "season?: i64", e."index" AS "number?: i64"
               FROM works e JOIN works sh ON sh.id = e.root_id LEFT JOIN works s ON s.id = e.parent_id
               WHERE e.id IN (SELECT unhex(value) FROM json_each(?1)) AND e.kind = 'episode'
                 -- The show, as `w` for the rules' text.
                 AND EXISTS (SELECT 1 FROM works w WHERE w.id = sh.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))"#,
            wanted,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| {
            let place = EpisodePlace {
                show: r.show,
                show_title: r.show_title,
                season: r.season,
                number: r.number,
                also: also.remove(&r.id).unwrap_or_default(),
            };
            (r.id, place)
        })
        .collect())
    }

    /// The episodes in the row of each of `episodes` after it, in order, as
    /// `access` sees their file and them ("E1–2"): those of its season that
    /// a list puts there ([`EpisodeListed::follows`]). One of those has none
    /// itself.
    pub async fn also_in_row(
        &self,
        access: &Access,
        episodes: &[Uuid],
    ) -> Result<HashMap<Uuid, Vec<AlsoInRow>>, CatalogError> {
        let mut found: HashMap<Uuid, Vec<AlsoInRow>> = HashMap::new();
        if episodes.is_empty() {
            return Ok(found);
        }
        let wanted = crate::ids_json(episodes);
        let after = sqlx::query!(
            r#"SELECT DISTINCT e.id AS "first!: Uuid", w.id AS "id!: Uuid", w."index" AS "number!: i64", w.title
               FROM works e CROSS JOIN copies a ON a.work_id = e.id
               CROSS JOIN copies b ON b.part_of = a.id
               CROSS JOIN works w ON w.id = b.work_id AND w.parent_id = e.parent_id AND w."index" > e."index"
               WHERE e.id IN (SELECT unhex(value) FROM json_each(?1)) AND e.kind = 'episode'
               ORDER BY 1, 3"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        let ids: Vec<Uuid> = after.iter().map(|r| r.id).collect();
        let follows = self.follows(access, &ids).await?;
        for r in after.into_iter().filter(|r| follows.get(&r.id) == Some(&r.first)) {
            found.entry(r.first).or_default().push(AlsoInRow { id: r.id, number: r.number, title: r.title });
        }
        Ok(found)
    }

    /// The episode whose row each of `episodes` is in, for those `access`
    /// sees in another's ([`EpisodeListed::follows`]).
    pub(crate) async fn follows(
        &self,
        access: &Access,
        episodes: &[Uuid],
    ) -> Result<HashMap<Uuid, Uuid>, CatalogError> {
        if episodes.is_empty() {
            return Ok(HashMap::new());
        }
        let wanted = crate::ids_json(episodes);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // A search asks for the few it found: each by its id, as a list of
        // episodes would read every one there is.
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", (SELECT m.work_id
  FROM copies f JOIN copies m ON m.id = f.part_of
  WHERE f.work_id = w.id AND f.part_of IS NOT NULL
    AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = f.part_of OR y.part_of = IFNULL(f.part_of, f.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
    AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
         AND (?2 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
         FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
         WHERE p.copy_id = f.id)
    AND NOT EXISTS (SELECT 1 FROM copies o WHERE o.work_id = f.work_id
         AND o.part_of IS NULL
         AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
         AND (SELECT IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1)
              AND (?2 IS NULL OR MAX(l.library_id IN (SELECT unhex(value) FROM json_each(?2))))
              FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
              WHERE p.copy_id = o.id))
  ORDER BY m.added, m.id LIMIT 1) AS "follows?: Uuid"
               FROM json_each(?1) x CROSS JOIN works w ON w.id = unhex(x.value)"#,
            wanted,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().filter_map(|r| Some((r.id, r.follows?))).collect())
    }
}

/// Where an episode is in its show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodePlace {
    pub show: Uuid,
    pub show_title: String,
    pub season: Option<i64>,
    pub number: Option<i64>,
    /// The rest in its row, for two episodes in one file.
    pub also: Vec<AlsoInRow>,
}

/// An episode in the row of another whose file it's in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlsoInRow {
    pub id: Uuid,
    pub number: i64,
    pub title: String,
}
