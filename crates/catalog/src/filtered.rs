//! A library's works filtered as its Filters choose (specs/web.md#libraries,
//! DESIGN.md#a-shows-seasons-and-episodes): by watch status, by genre and
//! by availability, and the genres there are to choose from. A show's
//! watch status is its watch state's ([`crate::watch_state`],
//! catalog.md#a-shows-watch-state), kept or worked out in the query.

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, SortKey, WorksAfter, WorksPage};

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
        let rows = self.library_keys(access, library, filter, None, &self.context.today()).await?;
        let total = rows.len() as i64;
        let start = after.map_or(0, |(title, id)| rows.partition_point(|r| (&r.sort_title, r.id) <= (&title, id)));
        let end = start.saturating_add(limit as usize).min(rows.len());
        let page = &rows[start..end];
        let next = page.last().filter(|_| end < rows.len()).map(|r| (r.sort_title.clone(), r.id));
        let ids: Vec<_> = page.iter().map(|r| r.id).collect();
        let mut found = self.work_summaries(access, &ids).await?;
        Ok(WorksPage { items: ids.iter().filter_map(|id| found.remove(id)).collect(), next, total })
    }

    // Read only the sort keys for the filtered set. The bar and both
    // paging directions must apply exactly the same access and watch rules.
    pub(crate) async fn library_keys(
        &self,
        access: &Access,
        library: Uuid,
        filter: &WorksFilter,
        order: Option<(crate::WorksSort, Uuid)>,
        today: &str,
    ) -> Result<Vec<WorksAfter>, CatalogError> {
        let profile = order.map(|(_, profile)| profile).or_else(|| filter.watch.map(|(profile, _)| profile));
        let sort = order.map(|(sort, _)| sort.code());
        let status = filter.watch.map(|(_, status)| status.name());
        let genre = filter.genre.as_deref();
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let silent = if filter.available { self.silent_episodes(access, None, None).await? } else { Vec::new() };
        let silent = crate::ids_json(&silent);
        // SQLite sorts even when every ORDER BY expression yields NULL.
        // Only the raw title cursor needs SQL ordering. Keep both queries
        // checked by SQLx with one copy of the access and watch rules.
        macro_rules! keys {
            ($order:literal) => {
                sqlx::query_as!(WorksAfter,
                    r#"WITH watch_shows AS (SELECT lw.work_id AS id FROM library_works lw
                                    WHERE lw.library_id = +?1 AND lw.parent_id IS NULL AND lw.kind = 'show'
                                      AND (?6 IS NOT NULL OR ?9 IN ('times', 'played_at'))),
watch_lookup AS MATERIALIZED (
    SELECT x.id AS show_id, k.episodes, k.episodes_watched, k.files, k.files_watched, k.seasons, k.times_watched,
           k.last_watched, k.last_played
    FROM watch_shows x LEFT JOIN show_watch k ON k.profile_id = +?7 AND k.show_id = x.id
      AND (k.libraries IS ?2 OR NOT EXISTS (
        SELECT 1 FROM libraries b
        WHERE (k.libraries IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(k.libraries)))
           != (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
          AND EXISTS (SELECT 1 FROM library_works v INDEXED BY library_works_by_root WHERE v.library_id = b.id
                      AND v.root_id = k.show_id AND v.kind = 'episode' AND v.copies > 0)))
      AND k.rules IS +?3 AND k.worked_out_on <= ?8
      AND (k.fresh_until IS NULL OR k.fresh_until > ?8)),
watch_episodes AS MATERIALIZED (
    SELECT w.root_id AS show_id, w.parent_id, w.date, (w.date IS NULL OR w.date <= ?8) AS aired,
           IFNULL(s."index", 0) > 0 AS numbered,
           (SELECT MIN(c.part_of IS NULL) OR EXISTS (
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
             FROM copies c WHERE c.work_id = w.id) AS file,
           IFNULL(st.watched, 0) AS watched, IFNULL(st.times_watched, 0) AS times_watched, st.last_watched,
           (SELECT MAX(p.updated) FROM progress p WHERE p.profile_id = +?7 AND p.work_id = w.id) AS played
    FROM watch_lookup x CROSS JOIN works w ON w.root_id = x.show_id AND w.kind = 'episode'
    CROSS JOIN works s ON s.id = w.parent_id
    LEFT JOIN work_states st ON st.work_id = w.id AND st.profile_id = +?7
    WHERE x.episodes IS NULL
      AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.copies > 0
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
watch_live AS (
    -- Count both groups in one pass. When any numbered episode counts,
    -- even a NULL last watch comes from that group alone.
    SELECT show_id,
           CASE WHEN MAX(regular) THEN SUM(regular) ELSE SUM(counted) END AS episodes,
           CASE WHEN MAX(regular) THEN SUM(regular AND watched) ELSE SUM(counted AND watched) END AS episodes_watched,
           CASE WHEN MAX(regular) THEN SUM(regular AND file) ELSE SUM(counted AND file) END AS files,
           CASE WHEN MAX(regular) THEN SUM(regular AND file AND watched)
                ELSE SUM(counted AND file AND watched) END AS files_watched,
           COUNT(DISTINCT CASE WHEN counted THEN parent_id END) AS seasons,
           CASE WHEN MAX(regular) THEN SUM(CASE WHEN regular AND file THEN times_watched ELSE 0 END)
                ELSE SUM(CASE WHEN counted AND file THEN times_watched ELSE 0 END) END AS times_watched,
           CASE WHEN MAX(regular) THEN MAX(last_watched) FILTER (WHERE regular)
                ELSE MAX(last_watched) FILTER (WHERE counted) END AS last_watched,
           CASE WHEN MAX(regular) THEN MAX(played) FILTER (WHERE regular)
                ELSE MAX(played) FILTER (WHERE counted) END AS last_played,
           MIN(CASE WHEN NOT aired THEN date END) AS fresh_until
    FROM (SELECT *, counted AND numbered AS regular
          FROM (SELECT *, aired AND file IS NOT NULL AS counted FROM watch_episodes))
    GROUP BY show_id),
watch AS MATERIALIZED (
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_lookup WHERE episodes > 0
    UNION ALL
    SELECT show_id, episodes, episodes_watched, files, files_watched, seasons, times_watched, last_watched,
           last_played FROM watch_live WHERE episodes > 0),
watch_status AS NOT MATERIALIZED (
    SELECT show_id, CASE WHEN files > 0 AND files_watched >= files THEN 'watched'
                         WHEN files_watched > 0 OR last_played IS NOT NULL THEN 'started'
                         ELSE 'not_started' END AS status
    FROM watch)
               SELECT w.id AS "id!: Uuid", w.sort_title,
                      CASE ?9
                       WHEN 'year' THEN w.year
                       WHEN 'released' THEN COALESCE(w.date, CAST(w.year AS TEXT))
                       WHEN 'latest_episode' THEN (
                           -- A show's newest episode in the library that's out.
                           SELECT MAX(e.date) FROM works e INDEXED BY works_by_root_date
                           WHERE lw.kind = 'show' AND e.root_id = lw.work_id AND e.kind = 'episode' AND e.date <= ?8
                             AND EXISTS (SELECT 1 FROM library_works v
                                         WHERE v.library_id = +?1 AND v.work_id = e.id AND v.copies > 0)
                             AND -- The episode, as `w` here for the rules' text, hiding the outer `w`.
    EXISTS (SELECT 1 FROM works w WHERE w.id = e.id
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))))
                       WHEN 'added' THEN lw.added
                       WHEN 'audience' THEN w.audience_rating
                       WHEN 'critic' THEN w.critic_rating
                       -- By its longest copy in the library.
                       WHEN 'runtime' THEN COALESCE((SELECT MAX(c.duration) FROM visible_copies c WHERE c.work_id = w.id
                                                              AND NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                                                  JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                                                                  AND l.library_id <> +?1)),
                                                    w.runtime)
                       -- A show's by its watch state (catalog.md#a-shows-watch-state); others, their own.
                       WHEN 'times' THEN CASE WHEN w.kind = 'show'
                         THEN IFNULL((SELECT ws.times_watched FROM watch ws WHERE ws.show_id = w.id), 0)
                         ELSE (SELECT IFNULL(SUM(st.times_watched), 0) FROM work_states st
                               WHERE st.profile_id = +?7 AND st.work_id = w.id) END
                       WHEN 'played_at' THEN CASE WHEN w.kind = 'show'
                         THEN (SELECT NULLIF(max(IFNULL(ws.last_watched, 0), IFNULL(ws.last_played, 0)), 0)
                               FROM watch ws WHERE ws.show_id = w.id)
                         ELSE NULLIF(max((SELECT IFNULL(MAX(st.last_watched), 0) FROM work_states st
                                          WHERE st.profile_id = +?7 AND st.work_id = w.id),
                                         (SELECT IFNULL(MAX(pr.updated), 0) FROM progress pr
                                          WHERE pr.profile_id = +?7 AND pr.work_id = w.id)), 0) END
                       WHEN 'rating_age' THEN w.min_age
                      END AS "key!: SortKey"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = +?1 AND lw.parent_id IS NULL
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?4 = 0 OR CASE WHEN ?3 IS NULL OR w.kind <> 'show' THEN
                        EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id AND v.reachable > 0
                                AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                      ELSE
                        -- Seek to this show's episodes in each library the profile sees.
                        EXISTS (SELECT 1 FROM libraries b CROSS JOIN library_works v INDEXED BY library_works_by_root
                                  ON v.library_id = b.id AND v.root_id = lw.work_id AND v.kind = 'episode'
                                CROSS JOIN works w ON w.id = v.work_id
                                WHERE v.reachable > 0 AND v.work_id NOT IN (SELECT unhex(value) FROM json_each(?10))
                                  AND (?2 IS NULL OR b.id IN (SELECT unhex(value) FROM json_each(?2)))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
                      END)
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
                       AND (?5 IS NULL OR EXISTS (SELECT 1 FROM work_tags g WHERE g.work_id = w.id
                                                  AND g.kind = 'genre' AND g.value = ?5))
                       AND (?6 IS NULL OR CASE
    -- Build just the matching IDs. Shows with no counted episodes have
    -- no row in watch, so for Not started exclude the other two states.
    WHEN w.kind = 'show' AND ?6 = 'not_started'
      THEN w.id NOT IN (SELECT show_id FROM watch_status WHERE status <> ?6)
    WHEN w.kind = 'show' THEN w.id IN (SELECT show_id FROM watch_status WHERE status = +?6)
    ELSE ?6 = CASE WHEN EXISTS (SELECT 1 FROM work_states st WHERE st.work_id = w.id AND st.profile_id = +?7
                         AND st.watched = 1) THEN 'watched'
            WHEN EXISTS (SELECT 1 FROM progress p WHERE p.work_id = w.id AND p.profile_id = +?7) THEN 'started'
            ELSE 'not_started' END END)"# + $order,
                    library,
                    libraries,
                    rules,
                    filter.available,
                    genre,
                    status,
                    profile,
                    today,
                    sort,
                    silent
                )
                .fetch_all(self.db.read())
                .await?
            };
        }
        let mut rows = if sort.is_some() { keys!("") } else { keys!(" ORDER BY w.sort_title, w.id") };
        if sort == Some(crate::WorksSort::Added.code()) {
            let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
            let seen = self.shows_arrived(access, &ids, Some(&[library])).await?;
            for row in &mut rows {
                if let Some(added) = seen.get(&row.id) {
                    row.key = added.map_or(SortKey::Null, SortKey::Int);
                }
            }
        }
        Ok(rows)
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
