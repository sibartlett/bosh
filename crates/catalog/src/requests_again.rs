//! What a request got that has gone since, to ask for again
//! (automation.md#phase-7-requests-through-radarr-and-sonarr, "Asking
//! again"): never wanted again by itself.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

/// Something a request asks for that isn't here, and that it has no open
/// want of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestGone {
    /// The season with such episodes, out by now or undated; `None` for a
    /// movie.
    pub season: Option<i64>,
    /// Whether the request still has others of the season to come.
    pub waiting: bool,
}

impl Catalog {
    /// What of each of `requests` can be asked for again, of what `access`'s
    /// rules allow, seasons in order. A copy whose file is only missing for
    /// now counts as here: one its location can't reach or holds, and one
    /// whose record is still kept (scanning.md#finding-changes).
    pub async fn requests_gone(
        &self,
        requests: &[Uuid],
        access: &Access,
    ) -> Result<HashMap<Uuid, Vec<RequestGone>>, CatalogError> {
        let mut out: HashMap<Uuid, Vec<RequestGone>> = HashMap::new();
        if requests.is_empty() {
            return Ok(out);
        }
        let (ids, rules, today) = (crate::ids_json(requests), access.rules_json(), self.context.today());
        let rows = sqlx::query!(
            r#"WITH asked AS (
                   SELECT q.id AS request, w.id AS work, NULL AS season, TRUE AS due
                   FROM requests q CROSS JOIN works w ON w.id = q.work_id AND w.kind = 'movie'
                   WHERE q.id IN (SELECT unhex(value) FROM json_each(?1))
                   UNION ALL
                   SELECT q.id, w.id, COALESCE(n.season, s."index") AS season, w.date IS NULL OR w.date <= ?3
                   FROM requests q CROSS JOIN works w ON w.root_id = q.work_id AND w.kind = 'episode'
                   LEFT JOIN episode_numbers n ON n.work_id = w.id AND n."order" = 'aired'
                   LEFT JOIN works s ON s.id = w.parent_id AND s.kind = 'season'
                   WHERE q.id IN (SELECT unhex(value) FROM json_each(?1))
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
                     AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?2) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
               SELECT request AS "request!: Uuid", season AS "season?: i64", max(open) AS "waiting!: bool"
               FROM absent GROUP BY request, season HAVING max(due AND NOT open) ORDER BY request, season"#,
            ids,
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
}
