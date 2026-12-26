//! What a request got that has gone since, to ask for again
//! (automation.md#phase-7-requests-through-radarr-and-sonarr, "Asking
//! again"): never wanted again by itself.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, RequestRow, RequestsAfter, RequestsFilter};

/// How many requests [`Catalog::requests_page`] tells `available` from
/// `gone` at once.
const MET_AT_ONCE: u32 = 200;

/// Something a request asks for that isn't here, and that it has no open
/// want of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestGone {
    /// The season with such episodes, out by now or without a date; `None`
    /// for a movie.
    pub season: Option<i64>,
    /// Whether the request still has others of the season to come.
    pub waiting: bool,
}

impl Catalog {
    /// What of each of `requests` can be asked for again, of what `access`'s
    /// rules allow, seasons in order: not an episode listed since it was
    /// made, which it wants by itself within the hour, unless its connection
    /// has been deleted. A copy whose file is only missing for now counts as
    /// here: one its location can't reach or holds, and one whose record is
    /// still kept (scanning.md#finding-changes).
    pub async fn requests_gone(
        &self,
        requests: &[RequestRow],
        access: &Access,
    ) -> Result<HashMap<Uuid, Vec<RequestGone>>, CatalogError> {
        let mut out: HashMap<Uuid, Vec<RequestGone>> = HashMap::new();
        if requests.is_empty() {
            return Ok(out);
        }
        // Each with the day it was made: episodes from then on are wanted as
        // they're listed, till they come.
        let asked = self.with_days(requests.iter().map(|r| (r.id, r.made)));
        let (rules, today) = (access.rules_json(), self.context.today());
        let rows = sqlx::query!(
            r#"WITH made AS (SELECT unhex(json_extract(value, '$[0]')) AS request, json_extract(value, '$[1]') AS day
                             FROM json_each(?1)),
               asked AS (
                   SELECT q.id AS request, w.id AS work, NULL AS season, TRUE AS due
                   FROM made m CROSS JOIN requests q ON q.id = m.request
                   CROSS JOIN works w ON w.id = q.work_id AND w.kind = 'movie'
                   UNION ALL
                   SELECT q.id, w.id, COALESCE(n.season, s."index") AS season,
                          w.date < m.day
                          OR (IFNULL(w.date <= ?3, TRUE)
                              AND (EXISTS (SELECT 1 FROM wants d
                                          WHERE d.work_id = w.id AND d.library_id = q.library_id
                                            AND d.reason = 'request' AND d.state = 'met' AND d.ended >= q.made)
                                  -- With its Radarr or Sonarr gone, it wants nothing by itself.
                                  OR NOT EXISTS (SELECT 1 FROM connections o WHERE o.id = q.connection_id)))
                   FROM made m CROSS JOIN requests q ON q.id = m.request
                   CROSS JOIN works w ON w.root_id = q.work_id AND w.kind = 'episode'
                   LEFT JOIN episode_numbers n ON n.work_id = w.id AND n."order" = 'aired'
                   LEFT JOIN works s ON s.id = w.parent_id AND s.kind = 'season'
                   -- Those that can be asked for, as `episodes_to_request` numbers them.
                   WHERE COALESCE(n.number, w."index") >= 0
                     AND COALESCE(n.number, w."index") = CAST(COALESCE(n.number, w."index") AS INTEGER)
                     AND ((q.episodes = 'all' AND COALESCE(n.season, s."index") > 0)
                          OR COALESCE(n.season, s."index") IN (SELECT value FROM json_each(q.seasons)))),
               -- Kept apart, so what has a copy goes before its season is looked up.
               absent AS MATERIALIZED (
                   SELECT a.request, a.season, a.due,
                          EXISTS (SELECT 1 FROM wants d
                                  CROSS JOIN want_requests wr ON wr.want_id = d.id AND wr.request_id = a.request
                                  WHERE d.work_id = a.work AND d.state NOT IN ('met', 'missed')) AS open
                   FROM asked a CROSS JOIN works w ON w.id = a.work
                   WHERE NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = a.work)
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL)))))
               SELECT request AS "request!: Uuid", season AS "season?: i64", max(open) AS "waiting!: bool"
               FROM absent GROUP BY request, season HAVING max(due AND NOT open) ORDER BY request, season"#,
            asked,
            rules,
            today
        )
        .fetch_all(self.db.read())
        .await?;
        for row in rows {
            out.entry(row.request).or_default().push(RequestGone { season: row.season, waiting: row.waiting });
        }
        Ok(out)
    }

    /// Of `requests`, those with something they ask for here, of what
    /// `access`'s rules allow: a movie, or any episode of the seasons asked
    /// for, of the whole show, or that it wanted, in a library it sees. And
    /// whether any of that plays now. A copy whose file is only
    /// missing for now is here, as [`Self::requests_gone`] has it, but
    /// doesn't play.
    pub async fn requests_here(
        &self,
        requests: impl Iterator<Item = &RequestRow>,
        access: &Access,
    ) -> Result<HashMap<Uuid, bool>, CatalogError> {
        // Each with the day its coming episodes count from.
        let asked = self.with_days(requests.map(|r| (r.id, r.coming_since.unwrap_or(r.made))));
        let (rules, libraries) = (access.rules_json(), access.libraries_json());
        let rows = sqlx::query!(
            r#"WITH since AS (SELECT unhex(json_extract(value, '$[0]')) AS request, json_extract(value, '$[1]') AS day
                              FROM json_each(?1)),
               asked AS (
                   SELECT q.id AS request, w.id AS work FROM since m CROSS JOIN requests q ON q.id = m.request
                   CROSS JOIN works w ON w.id = q.work_id AND w.kind = 'movie'
                   UNION
                   SELECT q.id, w.id FROM since m CROSS JOIN requests q ON q.id = m.request
                   CROSS JOIN works w ON w.root_id = q.work_id AND w.kind = 'episode'
                   LEFT JOIN episode_numbers n ON n.work_id = w.id AND n."order" = 'aired'
                   LEFT JOIN works s ON s.id = w.parent_id AND s.kind = 'season'
                   WHERE (q.episodes = 'all' AND COALESCE(n.season, s."index") > 0)
                      OR COALESCE(n.season, s."index") IN (SELECT value FROM json_each(q.seasons))
                   UNION
                   SELECT wr.request_id, d.work_id FROM since m CROSS JOIN want_requests wr ON wr.request_id = m.request
                   CROSS JOIN wants d ON d.id = wr.want_id
                   UNION
                   -- What came for a running show's, let go of since (`arrived_for`).
                   SELECT q.id, d.work_id FROM since m CROSS JOIN requests q ON q.id = m.request
                   CROSS JOIN works w ON w.root_id = q.work_id AND w.kind = 'episode'
                   CROSS JOIN wants d ON d.work_id = w.id AND d.library_id = q.library_id AND d.reason = 'request'
                               AND d.state = 'met' AND d.ended >= q.made
                   LEFT JOIN episode_numbers n ON n.work_id = w.id AND n."order" = 'aired'
                   LEFT JOIN works s ON s.id = w.parent_id AND s.kind = 'season'
                   WHERE q.episodes = 'coming' AND IFNULL(w.date > m.day, 1) AND COALESCE(n.season, s."index") > 0)
               SELECT a.request AS "request!: Uuid",
                      max(EXISTS (SELECT 1 FROM library_works l WHERE l.work_id = a.work AND l.reachable > 0
                                    AND (?3 IS NULL OR l.library_id IN (SELECT unhex(value) FROM json_each(?3)))))
                          AS "plays!: bool"
               FROM asked a CROSS JOIN works w ON w.id = a.work
               WHERE EXISTS (SELECT 1 FROM copies c WHERE c.work_id = a.work
                               AND (?3 IS NULL OR EXISTS (
                                   SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                                   JOIN locations l ON l.id = f.location_id
                                   WHERE p.copy_id = c.id
                                     AND l.library_id IN (SELECT unhex(value) FROM json_each(?3)))))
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
               GROUP BY a.request"#,
            asked,
            rules,
            libraries
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.request, r.plays)).collect())
    }

    /// `requests`, each with the day of its time, for a query to read.
    fn with_days(&self, requests: impl Iterator<Item = (Uuid, i64)>) -> String {
        let zone = self.context.zone();
        requests
            .map(|(id, at)| serde_json::json!([id.simple().to_string(), zone.date_at(at).to_string()]))
            .collect::<serde_json::Value>()
            .to_string()
    }

    /// A page of requests, newest first, after `after`: a profile's, or
    /// everyone's (`None`), only those `access` sees now (their library,
    /// and their work by its rules), at most `limit`; as `filter` narrows
    /// them, by the episodes `access`'s rules allow. One whose wants are all
    /// met is `available` while [`Self::requests_here`] has something of it,
    /// else `gone`.
    pub async fn requests_page(
        &self,
        profile: Option<Uuid>,
        access: &Access,
        mut after: Option<RequestsAfter>,
        limit: u32,
        filter: RequestsFilter<'_>,
    ) -> Result<Vec<RequestRow>, CatalogError> {
        let here = match filter.state {
            Some("available") => true,
            Some("gone") => false,
            _ => return self.requests_by_wants(profile, access, after, limit, filter).await,
        };
        let limit = limit.max(1) as usize;
        let met = RequestsFilter { state: Some("available"), ..filter };
        let mut page = Vec::new();
        loop {
            // More at once than are looked for: few of them may be the kind asked for.
            let rows = self.requests_by_wants(profile, access, after, MET_AT_ONCE, met).await?;
            let last = rows.last().map(|r| RequestsAfter { made: r.made, id: r.id });
            let more = rows.len() == MET_AT_ONCE as usize;
            let found = self.requests_here(rows.iter(), access).await?;
            page.extend(rows.into_iter().filter(|r| found.contains_key(&r.id) == here));
            if page.len() >= limit || !more {
                page.truncate(limit);
                return Ok(page);
            }
            after = last;
        }
    }

    /// Whether a copy of `work`, a movie or a show, is on record in any
    /// library: one whose file is missing too.
    pub async fn on_record(&self, work: Uuid) -> Result<bool, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM works w CROSS JOIN copies c ON c.work_id = w.id
               WHERE w.root_id = ?1 LIMIT 1"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?
        .is_some())
    }
}
