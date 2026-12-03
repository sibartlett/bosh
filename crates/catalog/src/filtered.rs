//! A library's works filtered as its Filters choose (specs/web.md#libraries,
//! DESIGN.md#a-shows-seasons-and-episodes): by watch status, by genre and
//! by availability, and the genres there are to choose from. A show's
//! watch status is its episodes': those it sees aired with a copy here, specials
//! aside (catalog.md#next-up's counts).

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, WorkSummary, WorksPage, now_ms};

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
        let today = now_ms(&self.context) / 1000;
        let genre = filter.genre.as_deref();
        let (after_title, after_id) = match after {
            Some((title, id)) => (Some(title), Some(id)),
            None => (None, None),
        };
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // One more than asked, to tell whether there's a next page.
        let asked = i64::from(limit).saturating_add(1);
        let mut items: Vec<WorkSummary> = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", kind, title, sort_title, year, copies AS "copies!: i64",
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
                       AND (?9 IS NULL OR ?9 = CASE WHEN w.kind = 'show' THEN (
    -- A show's: its own episodes aired with a copy here that the profile may see,
    -- its specials when it has none of its own here.
    -- As its counts are: which of them by every episode, then each file once (a
    -- double file's second is its first's).
    SELECT CASE WHEN CASE WHEN SUM(x.numbered) > 0
                          THEN SUM(x.numbered * x.own) > 0
                               AND SUM(x.numbered * x.own * x.seen) = SUM(x.numbered * x.own)
                          ELSE SUM(x.own) > 0 AND SUM(x.own * x.seen) = SUM(x.own) END THEN 'watched'
                WHEN CASE WHEN SUM(x.numbered) > 0 THEN SUM(x.numbered * x.own * x.seen)
                          ELSE SUM(x.own * x.seen) END > 0 OR EXISTS (SELECT 1 FROM progress p JOIN works pe ON pe.id = p.work_id
                                                      WHERE p.profile_id = ?10 AND pe.root_id = w.id
                                                        AND pe.kind = 'episode'
                                                        AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = pe.id
    AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                                        AND (?5 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = pe.id
                  AND v.library_id IN (SELECT unhex(value) FROM json_each(?5))))) THEN 'started'
                ELSE 'not_started' END
    FROM (SELECT IFNULL(s."index", 0) > 0 AS numbered, st.work_id IS NOT NULL AS seen,
                 EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id AND c.part_of IS NULL) AS own
    FROM works e JOIN works s ON s.id = e.parent_id
    LEFT JOIN work_states st ON st.work_id = e.id AND st.profile_id = ?10 AND st.watched = 1
    WHERE e.root_id = w.id AND e.kind = 'episode' AND (e.date IS NULL OR e.date <= date(?11, 'unixepoch'))
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = e.id AND v.copies > 0
                  AND (?5 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?5))))
      AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?6 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?6) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))) x)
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
            r#"SELECT COUNT(*) AS "n!: i64" FROM library_works lw JOIN works w ON w.id = lw.work_id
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
                       AND (?6 IS NULL OR ?6 = CASE WHEN w.kind = 'show' THEN (
    -- A show's: its own episodes aired with a copy here that the profile may see,
    -- its specials when it has none of its own here.
    -- As its counts are: which of them by every episode, then each file once (a
    -- double file's second is its first's).
    SELECT CASE WHEN CASE WHEN SUM(x.numbered) > 0
                          THEN SUM(x.numbered * x.own) > 0
                               AND SUM(x.numbered * x.own * x.seen) = SUM(x.numbered * x.own)
                          ELSE SUM(x.own) > 0 AND SUM(x.own * x.seen) = SUM(x.own) END THEN 'watched'
                WHEN CASE WHEN SUM(x.numbered) > 0 THEN SUM(x.numbered * x.own * x.seen)
                          ELSE SUM(x.own * x.seen) END > 0 OR EXISTS (SELECT 1 FROM progress p JOIN works pe ON pe.id = p.work_id
                                                      WHERE p.profile_id = ?7 AND pe.root_id = w.id
                                                        AND pe.kind = 'episode'
                                                        AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = pe.id
    AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                                                        AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = pe.id
                  AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))) THEN 'started'
                ELSE 'not_started' END
    FROM (SELECT IFNULL(s."index", 0) > 0 AS numbered, st.work_id IS NOT NULL AS seen,
                 EXISTS (SELECT 1 FROM copies c WHERE c.work_id = e.id AND c.part_of IS NULL) AS own
    FROM works e JOIN works s ON s.id = e.parent_id
    LEFT JOIN work_states st ON st.work_id = e.id AND st.profile_id = ?7 AND st.watched = 1
    WHERE e.root_id = w.id AND e.kind = 'episode' AND (e.date IS NULL OR e.date <= date(?8, 'unixepoch'))
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = e.id AND v.copies > 0
                  AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
      AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
    AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))) x)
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
