//! What administrators' Activity reads of works (web.md#activity): each
//! playing work's title, with its episode and show, its year, and the
//! library it's in, for every library, as administrators see them all.

use std::collections::HashMap;

use uuid::Uuid;

use crate::{Access, Catalog, CatalogError};

/// A work as an Activity card names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityWork {
    pub id: Uuid,
    /// `movie`, `episode`, `video`, …
    pub kind: String,
    pub title: String,
    pub year: Option<i64>,
    /// Its number in its parent: an episode's.
    pub index: Option<i64>,
    /// Its parent's number: an episode's season.
    pub parent_index: Option<i64>,
    /// The numbers of the others in its row, for two episodes in one file.
    pub also: Vec<i64>,
    /// The top of its tree, when it isn't itself: an episode's show.
    pub root: Option<(Uuid, String)>,
    /// The first library it's in, in the shared order.
    pub library: Option<(Uuid, String)>,
}

impl Catalog {
    /// Each of `works` that's there, as Activity names it.
    pub async fn activity_works(&self, works: &[Uuid]) -> Result<HashMap<Uuid, ActivityWork>, CatalogError> {
        let wanted = crate::ids_json(works);
        let also = self.also_in_row(&Access::everything(), works).await?;
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.year, w."index" AS "idx: i64",
                      p."index" AS "parent_index: i64",
                      r.id AS "root_id: Uuid", r.title AS "root_title?: String",
                      (SELECT l.id FROM library_works lw JOIN libraries l ON l.id = lw.library_id
                         WHERE lw.work_id = w.id ORDER BY l.position LIMIT 1) AS "library_id: Uuid",
                      (SELECT l.name FROM library_works lw JOIN libraries l ON l.id = lw.library_id
                         WHERE lw.work_id = w.id ORDER BY l.position LIMIT 1) AS "library_name: String"
               FROM works w
               LEFT JOIN works p ON p.id = w.parent_id
               LEFT JOIN works r ON r.id = w.root_id AND w.root_id != w.id
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))"#,
            wanted
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let work = ActivityWork {
                    id: r.id,
                    kind: r.kind,
                    title: r.title,
                    year: r.year,
                    index: r.idx,
                    parent_index: r.parent_index,
                    also: also.get(&r.id).into_iter().flatten().map(|also| also.number).collect(),
                    root: r.root_id.zip(r.root_title),
                    library: r.library_id.zip(r.library_name),
                };
                (r.id, work)
            })
            .collect())
    }
}
