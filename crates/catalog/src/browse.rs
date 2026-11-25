//! What browsing reads (catalog.md#home-and-rows): a library's works by
//! when they arrived, for its Recently Added; works by id, for rows made
//! of them (Continue Watching); and the libraries a work is in, for its
//! page.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Catalog, CatalogError, Library, WorkSummary};

impl Catalog {
    /// `library`'s top-level works (movies, shows…), the latest to arrive
    /// first: the built-in Recently Added's rule. Works without an arrival
    /// (wanted, never copied in) aren't among them.
    pub async fn recently_added(&self, library: Uuid, limit: u32) -> Result<Vec<WorkSummary>, CatalogError> {
        let limit = i64::from(limit);
        Ok(sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year, lw.copies, lw.reachable
               FROM library_works lw JOIN works w ON w.id = lw.work_id
               WHERE lw.library_id = ?1 AND lw.parent_id IS NULL AND lw.added IS NOT NULL
               ORDER BY lw.added DESC, w.id DESC LIMIT ?2"#,
            library,
            limit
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

    /// Each of `works` that's there, with its copies in every library
    /// and how many of them play now.
    pub async fn work_summaries(&self, works: &[Uuid]) -> Result<HashMap<Uuid, WorkSummary>, CatalogError> {
        let wanted = crate::played::as_json(works);
        Ok(sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.sort_title, w.year,
                      COALESCE(SUM(lw.copies), 0) AS "copies!: i64", COALESCE(SUM(lw.reachable), 0) AS "reachable!: i64"
               FROM works w LEFT JOIN library_works lw ON lw.work_id = w.id
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
               GROUP BY w.id"#,
            wanted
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

    /// The libraries `work` is in, in the shared order.
    pub async fn libraries_of(&self, work: Uuid) -> Result<Vec<Library>, CatalogError> {
        Ok(sqlx::query!(
            r#"SELECT b.id AS "id!: Uuid", b.name, b.kind FROM library_works lw JOIN libraries b ON b.id = lw.library_id
               WHERE lw.work_id = ?1 ORDER BY b.position, b.name"#,
            work
        )
        .fetch_all(self.db.read())
        .await?
        .into_iter()
        .map(|row| Library { id: row.id, name: row.name, kind: row.kind })
        .collect())
    }
}
