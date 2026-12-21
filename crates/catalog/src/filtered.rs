//! A library's works filtered as its Filters choose (specs/web.md#libraries,
//! DESIGN.md#a-shows-seasons-and-episodes): by watch status, by genre and
//! by availability, and the genres there are to choose from. A show's
//! watch status is its watch state's ([`crate::watch_state`],
//! catalog.md#a-shows-watch-state), kept or worked out in the query.

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, WorkSummary, WorksPage};

/// Where a profile is with a work, as the Watch status filter names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchStatus {
    /// Nothing of it watched or begun.
    NotStarted,
    /// Begun, or some of a show's episodes watched, but not all of it.
    Started,
    /// Watched: a show, every episode aired here.
    Watched,
}

impl WatchStatus {
    /// The status as the API and the query name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::Started => "started",
            Self::Watched => "watched",
        }
    }

    /// The status a name gives, if it's one.
    pub fn named(name: &str) -> Option<Self> {
        [Self::NotStarted, Self::Started, Self::Watched].into_iter().find(|s| s.name() == name)
    }
}

/// What a library's listing keeps: everything, unless these say otherwise.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorksFilter {
    /// Only works one of whose copies plays now.
    pub available: bool,
    /// Only works where this profile is at this status.
    pub watch: Option<(Uuid, WatchStatus)>,
    /// Only works of this genre, as the provider names it.
    pub genre: Option<String>,
}

/// A genre among a library's works, with how many have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenreCount {
    pub genre: String,
    pub works: i64,
}

impl Catalog {
    /// A page of a library's top-level works that `access` sees, by title,
    /// kept to those `filter` keeps; `total` counts the same works.
    pub async fn library_works_filtered(
        &self,
        access: &Access,
        library: Uuid,
        after: Option<(String, Uuid)>,
        limit: u32,
        filter: &WorksFilter,
    ) -> Result<WorksPage, CatalogError> {
        let mut read = self.db.read().begin().await?;
        let (profile, status) = match filter.watch {
            Some((profile, status)) => (Some(profile), Some(status.name())),
            None => (None, None),
        };
        let today = self.context.now_ms() / 1000;
        let genre = filter.genre.as_deref();
        let (after_title, after_id) = match after {
            Some((title, id)) => (Some(title), Some(id)),
            None => (None, None),
        };
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // One more than asked, to tell whether there's a next page.
        let asked = i64::from(limit).saturating_add(1);
        let mut items: Vec<WorkSummary> = sqlx::query!(
            r#"WITH watch_shows AS MATERIALIZED (SELECT lw.work_id AS id FROM library_works lw
                                    WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.kind = 'show'
                                      AND ?9 IS NOT NULL),
watch_kept AS MATERIALIZED (
    SELECT k.show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x CROSS JOIN show_watch k ON k.profile_id = ?10 AND k.show_id = x.id
    WHERE (k.libraries IS ?5 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?5 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?5)))
          AND EXISTS (SELECT 1 FROM library_works v WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS ?6 AND k.worked_out_on <= date(?11, 'unixepoch')
      AND (k.fresh_until IS NULL OR k.fresh_until > date(?11, 'unixepoch'))),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= date(?11, 'unixepoch')) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MAX(c.part_of IS NULL) FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = ?10 AND p.work_id = w.id) AS played
    FROM watch_shows x CROSS JOIN works w ON w.root_id = x.id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = ?10
    WHERE x.id NOT IN (SELECT show_id FROM watch_kept)
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                  AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5))))
      AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))),
watch_run AS (
    -- Counted: aired, with a copy. In the run: counted, and of the show's own
    -- seasons when any counted episode is, else a special.
    SELECT show_id, parent_id, date, aired, counted, file, watched, times_watched, last_watched, played,
           counted AND numbered = MAX(counted AND numbered) OVER (PARTITION BY show_id) AS run
    FROM (SELECT *, aired AND file IS NOT NULL AS counted FROM watch_episodes)),
watch_live AS (
    SELECT show_id, SUM(run) AS episodes, SUM(run AND watched) AS episodes_watched, SUM(run AND file) AS files,
           SUM(run AND file AND watched) AS files_watched,
           COUNT(DISTINCT CASE WHEN counted THEN parent_id END) AS seasons,
           SUM(CASE WHEN run AND file THEN times_watched ELSE 0 END) AS times_watched,
           MAX(CASE WHEN run THEN last_watched END) AS last_watched, MAX(CASE WHEN run THEN played END) AS last_played,
           -- The day the first episode not yet aired airs, which changes the counts.
           MIN(CASE WHEN NOT aired THEN date END) AS fresh_until
    FROM watch_run GROUP BY show_id),
watch AS MATERIALIZED (
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_kept WHERE episodes > 0
    UNION ALL
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_live WHERE episodes > 0)
               SELECT id AS "id!: Uuid", kind, title, sort_title, year, copies AS "copies!: i64",
                      reachable AS "reachable!: i64"
               FROM (SELECT w.id, w.kind, w.title, w.sort_title, w.year,
                            CASE WHEN ?6 IS NULL OR w.kind <> 'show' THEN
                              (SELECT IFNULL(SUM(v.copies), 0) FROM library_works v WHERE v.work_id = w.id
                                 AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5))))
                            ELSE
                              -- A show's episodes the rules let through (a label can hide one).
                              (SELECT COUNT(*) FROM library_works v JOIN works w ON w.id = v.work_id
                                 WHERE v.root_id = lw.work_id AND v.kind = 'episode' AND v.copies > 0
                                   AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5)))
                                   AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                            END AS copies,
                            CASE WHEN ?6 IS NULL OR w.kind <> 'show' THEN
                              (SELECT IFNULL(SUM(v.reachable), 0) FROM library_works v WHERE v.work_id = w.id
                                 AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5))))
                            ELSE
                              (SELECT COUNT(*) FROM library_works v JOIN works w ON w.id = v.work_id
                                 WHERE v.root_id = lw.work_id AND v.kind = 'episode' AND v.reachable > 0
                                   AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5)))
                                   AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                            END AS reachable
                     FROM library_works lw JOIN works w ON w.id = lw.work_id
                     WHERE lw.library_id = ?1 AND lw.parent_id IS NULL
                       AND (?2 IS NULL OR (w.sort_title, w.id) > (?2, ?3))
                       AND (?5 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?5)))
                       AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
                       AND (?8 IS NULL OR EXISTS (SELECT 1 FROM work_tags g WHERE g.work_id = w.id
                                                  AND g.kind = 'genre' AND g.value = ?8))
                       AND (?9 IS NULL OR ?9 = CASE WHEN w.kind = 'show' THEN
    -- A show's, by its run (catalog.md#a-shows-watch-state).
    IFNULL((SELECT CASE WHEN ws.files > 0 AND ws.files_watched >= ws.files THEN 'watched'
                        WHEN ws.files_watched > 0 OR ws.last_played IS NOT NULL THEN 'started'
                        ELSE 'not_started' END
            FROM watch ws WHERE ws.show_id = w.id), 'not_started')
  ELSE CASE WHEN EXISTS (SELECT 1 FROM work_states st WHERE st.work_id = w.id AND st.profile_id = ?10
                         AND st.watched = 1) THEN 'watched'
            WHEN EXISTS (SELECT 1 FROM progress p WHERE p.work_id = w.id AND p.profile_id = ?10) THEN 'started'
            ELSE 'not_started' END END))
               WHERE ?7 = 0 OR reachable > 0
               ORDER BY sort_title, id
               LIMIT ?4"#,
            library,
            after_title,
            after_id,
            asked,
            libraries,
            rules,
            filter.available,
            genre,
            status,
            profile,
            today
        )
        .fetch_all(&mut *read)
        .await?
        .into_iter()
        .map(|r| WorkSummary {
            id: r.id,
            kind: r.kind,
            title: r.title,
            sort_title: r.sort_title,
            year: r.year,
            copies: r.copies,
            reachable: r.reachable,
        })
        .collect();
        let total = sqlx::query_scalar!(
            r#"WITH watch_shows AS MATERIALIZED (SELECT lw.work_id AS id FROM library_works lw
                                    WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.kind = 'show'
                                      AND ?6 IS NOT NULL),
watch_kept AS MATERIALIZED (
    SELECT k.show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x CROSS JOIN show_watch k ON k.profile_id = ?7 AND k.show_id = x.id
    WHERE (k.libraries IS ?2 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
          AND EXISTS (SELECT 1 FROM library_works v WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS ?3 AND k.worked_out_on <= date(?8, 'unixepoch')
      AND (k.fresh_until IS NULL OR k.fresh_until > date(?8, 'unixepoch'))),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= date(?8, 'unixepoch')) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MAX(c.part_of IS NULL) FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = ?7 AND p.work_id = w.id) AS played
    FROM watch_shows x CROSS JOIN works w ON w.root_id = x.id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = ?7
    WHERE x.id NOT IN (SELECT show_id FROM watch_kept)
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
                  AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
      AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))),
watch_run AS (
    -- Counted: aired, with a copy. In the run: counted, and of the show's own
    -- seasons when any counted episode is, else a special.
    SELECT show_id, parent_id, date, aired, counted, file, watched, times_watched, last_watched, played,
           counted AND numbered = MAX(counted AND numbered) OVER (PARTITION BY show_id) AS run
    FROM (SELECT *, aired AND file IS NOT NULL AS counted FROM watch_episodes)),
watch_live AS (
    SELECT show_id, SUM(run) AS episodes, SUM(run AND watched) AS episodes_watched, SUM(run AND file) AS files,
           SUM(run AND file AND watched) AS files_watched,
           COUNT(DISTINCT CASE WHEN counted THEN parent_id END) AS seasons,
           SUM(CASE WHEN run AND file THEN times_watched ELSE 0 END) AS times_watched,
           MAX(CASE WHEN run THEN last_watched END) AS last_watched, MAX(CASE WHEN run THEN played END) AS last_played,
           -- The day the first episode not yet aired airs, which changes the counts.
           MIN(CASE WHEN NOT aired THEN date END) AS fresh_until
    FROM watch_run GROUP BY show_id),
watch AS MATERIALIZED (
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_kept WHERE episodes > 0
    UNION ALL
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_live WHERE episodes > 0)
               SELECT COUNT(*) AS "n!: i64" FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?4 = 0 OR CASE WHEN ?3 IS NULL OR w.kind <> 'show' THEN
                        EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.reachable > 0
                                AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                      ELSE
                        EXISTS (SELECT 1 FROM library_works v JOIN works w ON w.id = v.work_id
                                WHERE v.root_id = lw.work_id AND v.kind = 'episode' AND v.reachable > 0
                                  AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                                  AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                      END)
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
                       AND (?5 IS NULL OR EXISTS (SELECT 1 FROM work_tags g WHERE g.work_id = w.id
                                                  AND g.kind = 'genre' AND g.value = ?5))
                       AND (?6 IS NULL OR ?6 = CASE WHEN w.kind = 'show' THEN
    -- A show's, by its run (catalog.md#a-shows-watch-state).
    IFNULL((SELECT CASE WHEN ws.files > 0 AND ws.files_watched >= ws.files THEN 'watched'
                        WHEN ws.files_watched > 0 OR ws.last_played IS NOT NULL THEN 'started'
                        ELSE 'not_started' END
            FROM watch ws WHERE ws.show_id = w.id), 'not_started')
  ELSE CASE WHEN EXISTS (SELECT 1 FROM work_states st WHERE st.work_id = w.id AND st.profile_id = ?7
                         AND st.watched = 1) THEN 'watched'
            WHEN EXISTS (SELECT 1 FROM progress p WHERE p.work_id = w.id AND p.profile_id = ?7) THEN 'started'
            ELSE 'not_started' END END)"#,
            library,
            libraries,
            rules,
            filter.available,
            genre,
            status,
            profile,
            today
        )
        .fetch_one(&mut *read)
        .await?;
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let next = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|w| (w.sort_title.clone(), w.id))
        } else {
            None
        };
        Ok(WorksPage { items, next, total })
    }

    /// The genres of a library's top-level works that `access` sees, by
    /// name, with how many works have each.
    pub async fn library_genres(&self, access: &Access, library: Uuid) -> Result<Vec<GenreCount>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query!(
            r#"SELECT g.value AS "genre!: String", COUNT(DISTINCT w.id) AS "works!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               JOIN work_tags g ON g.work_id = w.id AND g.kind = 'genre'
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               GROUP BY g.value
               ORDER BY g.value"#,
            library,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| GenreCount { genre: r.genre, works: r.works })
        .collect())
    }
}
