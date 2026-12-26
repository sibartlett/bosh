//! What listings of shows beyond a show's own page read
//! (catalog.md#kinds, #home-and-rows): episodes across a show, a season
//! or a library, each in its place, in order or as they arrived; how many
//! of each show's episodes are here and watched; the shows a profile has
//! been watching; and where seasons and episodes sit. Each reads only what
//! the profile's [`Access`] sees (catalog.md#access), and counts copies in
//! the libraries it sees.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

/// Which episodes [`Catalog::episodes`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodesOf<'a> {
    /// A show's, here or not.
    Show(Uuid),
    /// A season's, here or not.
    Season(Uuid),
    /// Those with a copy in a library, of every show.
    Library(Uuid),
    /// These, here or not, of whichever shows: one query for many.
    Ids(&'a [Uuid]),
}

/// An episode in its place in its show.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeRow {
    pub id: Uuid,
    pub show: Uuid,
    pub show_title: String,
    /// The show's sort title, as its owner may have set it.
    pub show_sort_title: String,
    pub season: Uuid,
    /// 0 for specials.
    pub season_number: i64,
    pub season_title: String,
    /// Its number in its season: none for a file's not yet placed.
    pub number: Option<i64>,
    pub title: String,
    /// When it aired, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Milliseconds, from the provider.
    pub runtime: Option<i64>,
    /// Its copies in the libraries the profile sees, and those that play
    /// now.
    pub copies: i64,
    pub reachable: i64,
    /// Its newest copy's duration that's known, in milliseconds.
    pub duration: Option<i64>,
    /// When its first copy arrived in a library the profile sees; for
    /// [`EpisodesOf::Library`], in that library.
    pub added: Option<i64>,
    /// Whether it airs after today.
    pub to_air: bool,
    /// The episode whose file it's in (a double episode's first), when
    /// every copy of it the profile sees is such a file's.
    pub follows: Option<Uuid>,
}

/// Only what `profile` has watched, or hasn't, for a list that keeps to
/// its marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkedBy {
    pub profile: Uuid,
    pub watched: bool,
}

impl MarkedBy {
    /// As a query binds it: no profile keeps everything.
    pub(crate) fn parts(marked: Option<Self>) -> (Option<Uuid>, bool) {
        (marked.map(|m| m.profile), marked.is_some_and(|m| m.watched))
    }
}

/// How many of a show's episodes are here and watched, for its card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShowCounts {
    /// Episodes aired with a copy in a library the profile sees, that its
    /// limits let it see, specials apart (catalog.md#next-up) unless
    /// they're all it has here. Each of a double episode's two counts.
    pub episodes: i64,
    /// Of them, those the profile has watched.
    pub episodes_watched: i64,
    /// Those episodes as files, as Jellyfin's apps count them: a double
    /// episode's second, in its first's file, isn't counted.
    pub here: i64,
    /// Of them, those the profile has watched.
    pub watched: i64,
    /// Seasons with one of those episodes here, specials too.
    pub seasons: i64,
}

impl Catalog {
    /// Episodes of `of` that `access` sees, in their show's order (by
    /// season, specials last, then number; those not yet placed after, by
    /// date), or the latest to arrive first with `newest_first`; at most
    /// `limit`, or all of them. With `marked`, only those a profile has
    /// watched, or hasn't, a double file's all together: with both kinds in
    /// it, they're kept either way, for the caller to go by its row's.
    pub async fn episodes(
        &self,
        access: &Access,
        of: EpisodesOf<'_>,
        newest_first: bool,
        marked: Option<MarkedBy>,
        limit: Option<u32>,
    ) -> Result<Vec<EpisodeRow>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let (show, season, library, ids) = match of {
            EpisodesOf::Show(id) => (Some(id), None, None, None),
            EpisodesOf::Season(id) => (None, Some(id), None, None),
            EpisodesOf::Library(id) => (None, None, Some(id), None),
            EpisodesOf::Ids(ids) => (None, None, None, Some(crate::ids_json(ids))),
        };
        let today = self.context.today();
        let limit = limit.map_or(-1, i64::from);
        let (profile, watched) = MarkedBy::parts(marked);
        Ok(sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", sh.id AS "show!: Uuid", sh.title AS show_title,
                      sh.sort_title AS show_sort_title, s.id AS "season!: Uuid",
                      s."index" AS "season_number!: i64", s.title AS season_title,
                      w."index" AS "number?: i64", w.title, w.date, w.runtime,
                      IFNULL((SELECT SUM(lw.copies) FROM library_works lw WHERE lw.work_id = w.id
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))), 0) AS "copies!: i64",
                      IFNULL((SELECT SUM(lw.reachable) FROM library_works lw WHERE lw.work_id = w.id
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))), 0) AS "reachable!: i64",
                      (SELECT MIN(lw.added) FROM library_works lw WHERE lw.work_id = w.id AND lw.copies > 0
                         AND (?5 IS NULL OR lw.library_id = ?5)
                         AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))) AS "added?: i64",
                      (SELECT c.duration FROM visible_copies c WHERE c.work_id = w.id AND c.duration IS NOT NULL
                         AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                              JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                              AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                              AND (?1 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?1) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                         ORDER BY c.added DESC LIMIT 1) AS "duration?: i64",
                      coalesce(w.date > ?7, 0) AS "to_air!: bool",
                      (SELECT m.work_id
                        FROM copies f JOIN copies m ON m.id = f.part_of
                        WHERE f.work_id = w.id AND f.part_of IS NOT NULL
                          AND (?1 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = f.part_of OR y.part_of = IFNULL(f.part_of, f.id))
      AND EXISTS (SELECT 1 FROM json_each(?1) r WHERE NOT (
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
                               AND (?1 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = o.part_of OR y.part_of = IFNULL(o.part_of, o.id))
      AND EXISTS (SELECT 1 FROM json_each(?1) r WHERE NOT (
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
               FROM works w JOIN works s ON s.id = w.parent_id AND s.kind = 'season' AND s."index" IS NOT NULL
               JOIN works sh ON sh.id = w.root_id AND sh.kind = 'show'
               WHERE w.kind = 'episode'
                 AND (?3 IS NULL OR w.root_id = ?3)
                 AND (?4 IS NULL OR w.parent_id = ?4)
                 AND (?9 IS NULL OR w.id IN (SELECT unhex(value) FROM json_each(?9)))
                 AND (?10 IS NULL
                      OR ?11 = EXISTS (SELECT 1 FROM work_states st WHERE st.profile_id = ?10 AND st.work_id = w.id
                                         AND st.watched = 1)
                      OR EXISTS (SELECT 1 FROM copies a CROSS JOIN copies b
                                   ON b.id = a.part_of OR b.part_of = IFNULL(a.part_of, a.id)
                                 WHERE a.work_id = w.id
                                   AND ?11 = EXISTS (SELECT 1 FROM work_states st WHERE st.profile_id = ?10
                                                       AND st.work_id = b.work_id AND st.watched = 1)))
                 AND (?5 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id = ?5 AND v.copies > 0))
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = sh.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?1 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?1) r WHERE NOT (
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
          SELECT (?1 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?1) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))) AS seen,
            (SELECT CASE WHEN json_extract(?1, '$[0].libraries') IS NULL OR IFNULL(MIN(l.library_id IN (
                  SELECT unhex(value) FROM json_each(?1, '$[0].libraries'))), 1)
                THEN IFNULL(MIN(pf.missing_since IS NULL OR pf.drive_id IS NOT NULL OR l.holding <> 0), 1) END
             FROM copy_parts p JOIN files pf ON pf.id = p.file_id JOIN locations l ON l.id = pf.location_id
             WHERE p.copy_id = c.id) AS here
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY CASE WHEN ?6 THEN (SELECT MIN(lw.added) FROM library_works lw WHERE lw.work_id = w.id
                                             AND lw.copies > 0 AND (?5 IS NULL OR lw.library_id = ?5)
                                             AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                        END DESC,
                        sh.sort_title, sh.id, s."index" = 0, s."index", w."index" IS NULL, w."index", w.date, w.title, w.id
               LIMIT ?8"#,
            rules,
            libraries,
            show,
            season,
            library,
            newest_first,
            today,
            limit,
            ids,
            profile,
            watched
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| EpisodeRow {
            id: r.id,
            show: r.show,
            show_title: r.show_title,
            show_sort_title: r.show_sort_title,
            season: r.season,
            season_number: r.season_number,
            season_title: r.season_title,
            number: r.number,
            title: r.title,
            date: r.date,
            runtime: r.runtime,
            copies: r.copies,
            reachable: r.reachable,
            duration: r.duration,
            added: r.added,
            to_air: r.to_air,
            follows: r.follows,
        })
        .collect())
    }

    /// Of `works`, those of `kinds` that `access` sees, in their order, each
    /// with its place in `works`; with `opened`, the seasons and episodes
    /// here of the shows among them too, where the show first stands, in its
    /// run's order, specials last (jellyfin.md#collections-playlists-and-editing).
    /// At most `limit` after the first `offset`, and how many in all. An
    /// episode in `works` itself is listed there alone, and a double file's
    /// second with its first.
    pub async fn works_within(
        &self,
        access: &Access,
        works: &[Uuid],
        kinds: &[&str],
        opened: bool,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<(usize, Uuid)>, i64), CatalogError> {
        let (offset, limit) = (i64::from(offset), i64::from(limit));
        let works = crate::ids_json(works);
        let kinds = serde_json::Value::from(kinds).to_string();
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"WITH held AS MATERIALIZED (SELECT CAST(key AS INTEGER) AS place, unhex(value) AS id FROM json_each(?1)),
               within AS (
                 SELECT place, id, 1 AS own FROM held
                 UNION ALL
                 -- A show held again isn't opened again: a playlist may hold one thousands of times.
                 SELECT h.place, e.id, 0 FROM (SELECT MIN(place) AS place, id FROM held GROUP BY id) h
                 CROSS JOIN works sh ON sh.id = h.id AND sh.kind = 'show'
                 CROSS JOIN works e ON e.root_id = sh.id AND e.kind = 'episode' WHERE ?5),
               found AS MATERIALIZED (
                 SELECT x.place, x.own, w.id, w.kind, w.parent_id, s."index" AS season, w."index" AS number, w.date, w.title
                 FROM within x CROSS JOIN works w ON w.id = x.id LEFT JOIN works s ON s.id = w.parent_id
                 WHERE (x.own OR (s."index" IS NOT NULL AND (SELECT MIN(c.part_of IS NULL) OR EXISTS (
                     SELECT 1 FROM copies o WHERE o.work_id = w.id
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
                   FROM copies c WHERE c.work_id = w.id)))
                   AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND (x.own OR v.copies > 0)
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))),
               listed AS MATERIALIZED (
                 SELECT place, own, id, season, 1 AS in_season, number, date, title FROM found
                 WHERE kind IN (SELECT value FROM json_each(?4)) AND (own OR id NOT IN (SELECT id FROM held))
                 UNION ALL
                 SELECT DISTINCT place, 0, parent_id, season, 0, NULL, NULL, NULL FROM found
                 WHERE NOT own AND 'season' IN (SELECT value FROM json_each(?4))),
               page AS (
                 SELECT place, id, ROW_NUMBER() OVER (ORDER BY place, own DESC, season = 0, season, in_season,
                                                      number IS NULL, number, date, title, id) AS n
                 FROM listed ORDER BY n LIMIT ?6 OFFSET ?7)
               -- A row with no work past the end, for the count.
               SELECT (SELECT COUNT(*) FROM listed) AS "total!: i64", page.place AS "place?: i64", page.id AS "id?: Uuid"
               FROM (SELECT 1) LEFT JOIN page ORDER BY page.n"#,
            works,
            libraries,
            rules,
            kinds,
            opened,
            limit,
            offset
        )
        .fetch_all(self.db.read())
        .await?;
        let total = rows.first().map_or(0, |r| r.total);
        let page = rows.into_iter().filter_map(|r| Some((usize::try_from(r.place?).ok()?, r.id?))).collect();
        Ok((page, total))
    }

    /// The shows `access` sees whose episodes `profile` has watched or
    /// played part of, the latest first, with when it last did: where a
    /// show's next episode is looked for (catalog.md#next-up).
    pub async fn shows_watching(
        &self,
        access: &Access,
        profile: Uuid,
        limit: u32,
    ) -> Result<Vec<(Uuid, i64)>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let limit = i64::from(limit);
        Ok(sqlx::query!(
            r#"SELECT w.id AS "show!: Uuid", MAX(a.at) AS "at!: i64"
               FROM (SELECT work_id, last_watched AS at FROM work_states
                       WHERE profile_id = ?1 AND watched = 1 AND last_watched IS NOT NULL
                     UNION ALL SELECT work_id, updated AS at FROM progress WHERE profile_id = ?1) a
               JOIN works e ON e.id = a.work_id AND e.kind = 'episode'
               JOIN works w ON w.id = e.root_id AND w.kind = 'show'
               WHERE -- Only what it did on episodes it sees, as Next up reads them.
                 -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                 AND (?3 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?3))))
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
               GROUP BY w.id ORDER BY MAX(a.at) DESC, w.id LIMIT ?2"#,
            profile,
            limit,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.show, r.at))
        .collect())
    }

    /// Where each of `works` that's a season or an episode sits: its parent
    /// and its show.
    pub async fn parents(&self, works: &[Uuid]) -> Result<HashMap<Uuid, (Uuid, Uuid)>, CatalogError> {
        let wanted = crate::ids_json(works);
        Ok(sqlx::query!(
            r#"SELECT id AS "id!: Uuid", parent_id AS "parent!: Uuid", root_id AS "show!: Uuid" FROM works
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND kind IN ('season', 'episode')
                 AND parent_id IS NOT NULL"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.id, (r.parent, r.show)))
        .collect())
    }

    /// When each of `works` first arrived in a library `access` sees, or
    /// in `library`, for those that have: a show and a season, when the
    /// newest of their episodes there that it sees did.
    pub async fn arrivals(
        &self,
        access: &Access,
        works: &[Uuid],
        library: Option<Uuid>,
    ) -> Result<HashMap<Uuid, i64>, CatalogError> {
        let wanted = crate::ids_json(works);
        let libraries = access.libraries_json();
        let mut arrived: HashMap<Uuid, i64> = sqlx::query!(
            r#"SELECT lw.work_id AS "work!: Uuid",
                      CASE WHEN w.kind IN ('show', 'season') THEN MAX(lw.added) ELSE MIN(lw.added) END AS "added!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.work_id IN (SELECT unhex(value) FROM json_each(?1)) AND lw.added IS NOT NULL
                 AND (?3 IS NULL OR lw.library_id = ?3)
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               GROUP BY lw.work_id"#,
            wanted,
            libraries,
            library
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| (r.work, r.added))
        .collect();
        for (show, added) in self.shows_arrived(access, works, library.as_ref().map(std::slice::from_ref)).await? {
            match added {
                Some(added) => arrived.insert(show, added),
                None => arrived.remove(&show),
            };
        }
        Ok(arrived)
    }

    /// When the newest episode that `access` sees arrived, in `libraries`
    /// (`None` for each it sees), of each show and season among `works` that
    /// has arrived there; no date for one with none it sees. Theirs in
    /// `library_works` is their newest episode's, seen or not, so it's never
    /// earlier. For access without rules, which sees every episode, that's
    /// the date, and this has none.
    ///
    /// Every list by when shows came goes by this, but for Home's carousel,
    /// whose arrivals have also aired and play.
    pub(crate) async fn shows_arrived(
        &self,
        access: &Access,
        works: &[Uuid],
        libraries: Option<&[Uuid]>,
    ) -> Result<HashMap<Uuid, Option<i64>>, CatalogError> {
        let Some(rules) = access.rules_json() else { return Ok(HashMap::new()) };
        let (wanted, scope) = (crate::ids_json(works), libraries.map(crate::ids_json));
        let (seen, rules) = (access.libraries_json(), Some(rules));
        let rows = sqlx::query!(
            r#"SELECT s.id AS "work!: Uuid",
                      -- From the newest back to the first the rules allow: they're
                      -- slow to check, and most often allow the newest. SQLite drops
                      -- the inner order without a limit, and checks every one. None
                      -- of a hidden show is looked at.
                      CASE WHEN EXISTS (SELECT 1 FROM works w WHERE w.id = s.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))) THEN
                          (SELECT e.added FROM (
                               SELECT lw.work_id, lw.added FROM libraries b
                               CROSS JOIN library_works lw INDEXED BY library_works_by_root
                                 ON lw.library_id = b.id AND lw.root_id = s.id AND lw.kind = 'episode'
                               WHERE s.kind = 'show' AND lw.added IS NOT NULL
                                 AND (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
                                 AND (?3 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?3)))
                               UNION ALL SELECT lw.work_id, lw.added FROM libraries b
                               CROSS JOIN library_works lw INDEXED BY library_works_by_parent
                                 ON lw.library_id = b.id AND lw.parent_id = s.id AND lw.kind = 'episode'
                               WHERE s.kind = 'season' AND lw.added IS NOT NULL
                                 AND (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
                                 AND (?3 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?3)))
                               ORDER BY added DESC LIMIT -1) e
                           CROSS JOIN works w ON w.id = e.work_id
                           WHERE (?4 IS NULL OR (NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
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
                           ORDER BY e.added DESC LIMIT 1) END AS "added?: i64"
               FROM json_each(?1) x CROSS JOIN works s ON s.id = unhex(x.value)
               WHERE s.kind IN ('show', 'season')
                 AND EXISTS (SELECT 1 FROM library_works own WHERE own.work_id = s.id AND own.added IS NOT NULL
                             AND (?2 IS NULL OR own.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                             AND (?3 IS NULL OR own.library_id IN (SELECT unhex(value) FROM json_each(?3))))"#,
            wanted,
            scope,
            seen,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.work, r.added)).collect())
    }
}
