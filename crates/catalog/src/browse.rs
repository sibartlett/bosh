//! What browsing reads (catalog.md#home-and-rows): a library's works by
//! when they arrived, for its Recently Added; works by id, for rows made
//! of them (Continue Watching); and the libraries a work is in, for its
//! page. Each reads only what the profile's [`Access`] sees
//! (catalog.md#access), and counts a work's copies in the libraries it
//! sees.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, Library, WorkSummary};

impl Catalog {
    /// `library`'s top-level works (movies, shows…) that `access` sees,
    /// the latest to arrive first: the built-in Recently Added's rule.
    /// Works without an arrival (wanted, never copied in) aren't among
    /// them.
    pub async fn recently_added(
        &self,
        access: &Access,
        library: Uuid,
        limit: u32,
    ) -> Result<Vec<WorkSummary>, CatalogError> {
        let limit = i64::from(limit);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year,
                      (SELECT IFNULL(SUM(v.copies), 0) FROM library_works v WHERE v.work_id = w.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))) AS "copies!: i64",
                      (SELECT IFNULL(SUM(v.reachable), 0) FROM library_works v WHERE v.work_id = w.id
                         AND (?3 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?3)))) AS "reachable!: i64"
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.added IS NOT NULL
                 AND (?3 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?3)))
                 AND (?4 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?4) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               ORDER BY lw.added DESC, w.id DESC LIMIT ?2"#,
            library,
            limit,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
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
        .collect())
    }

    /// Each of `works` that's there and that `access` sees, with its
    /// copies in the libraries it sees and how many of them play now.
    pub async fn work_summaries(
        &self,
        access: &Access,
        works: &[Uuid],
    ) -> Result<HashMap<Uuid, WorkSummary>, CatalogError> {
        let wanted = crate::played::as_json(works);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        Ok(sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year,
                      IFNULL(SUM(lw.copies), 0) AS "copies!: i64", IFNULL(SUM(lw.reachable), 0) AS "reachable!: i64"
               FROM works w LEFT JOIN library_works lw ON lw.work_id = w.id
                 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
               GROUP BY w.id
               HAVING ?2 IS NULL OR COUNT(lw.work_id) > 0"#,
            wanted,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|r| {
            let summary = WorkSummary {
                id: r.id,
                kind: r.kind,
                title: r.title,
                sort_title: r.sort_title,
                year: r.year,
                copies: r.copies,
                reachable: r.reachable,
            };
            (r.id, summary)
        })
        .collect())
    }

    /// The libraries `work` is in that `access` sees, in the shared order.
    pub async fn libraries_of(&self, access: &Access, work: Uuid) -> Result<Vec<Library>, CatalogError> {
        let libraries = access.libraries_json();
        Ok(sqlx::query!(
            r#"SELECT b.id AS "id!: Uuid", b.name, b.kind FROM library_works lw JOIN libraries b ON b.id = lw.library_id
               WHERE lw.work_id = ?1 AND (?2 IS NULL OR lw.library_id IN (SELECT unhex(value) FROM json_each(?2)))
               ORDER BY b.position, b.name"#,
            work,
            libraries
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|row| Library { id: row.id, name: row.name, kind: row.kind })
        .collect())
    }

    /// The libraries `access` sees, in the shared order.
    pub async fn libraries_seen(&self, access: &Access) -> Result<Vec<Library>, CatalogError> {
        Ok(self.libraries().await?.into_iter().filter(|l| access.sees_library(l.id)).collect())
    }
}
