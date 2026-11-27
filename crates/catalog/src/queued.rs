//! What the playback queue reads ([playback.md](../../../specs/playback.md#the-queue)):
//! the titles a profile may queue, and the items of what a session was
//! started from (a collection or a playlist), in their order. Everything is
//! read as a profile's access sees it: a title it may not see is left out,
//! never named.

use uuid::Uuid;

use crate::played::as_json;
use crate::{Access, Catalog, CatalogError};

/// Titles read in one look at most: the queue's own limits are lower.
pub const QUEUED_AT_MOST: usize = 1000;

/// A title as the queue shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueTitle {
    pub id: Uuid,
    /// The work's kind: `movie`, `episode`, `track`, `extra`…
    pub kind: String,
    pub title: String,
    /// An extra's type (`trailer`, `featurette`…), which is never queued.
    pub extra_type: Option<String>,
    /// An episode's show, by title.
    pub show: Option<String>,
    /// An episode's show.
    pub show_id: Option<Uuid>,
    /// An episode's season and number.
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// Milliseconds: its newest copy's, else what its metadata expects.
    pub duration: Option<i64>,
    /// When it came out, or airs: `YYYY-MM-DD`, or a part of it.
    pub date: Option<String>,
    /// It has a copy here, so it can play.
    pub has_copy: bool,
}

/// What a session was started from, by its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Collection,
    Playlist,
}

/// A collection's or a playlist's title and its works, in its order, as a
/// profile sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItems {
    pub title: String,
    pub works: Vec<Uuid>,
}

impl Catalog {
    /// `works` as `access` sees them, in the order given, each once: those
    /// it doesn't see, or that aren't there, are left out. At most
    /// [`QUEUED_AT_MOST`] are read.
    pub async fn queue_titles(&self, access: &Access, works: &[Uuid]) -> Result<Vec<QueueTitle>, CatalogError> {
        let mut wanted: Vec<Uuid> = Vec::with_capacity(works.len().min(QUEUED_AT_MOST));
        for work in works {
            if !wanted.contains(work) {
                wanted.push(*work);
            }
            if wanted.len() >= QUEUED_AT_MOST {
                break;
            }
        }
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let ids = as_json(&wanted);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.extra_type, w.date, w."index" AS "number?: i64",
                      w.runtime AS "runtime?: i64", s.title AS "show?", s.id AS "show_id?: Uuid", p."index" AS "season?: i64",
                      (SELECT c.duration FROM copies c WHERE c.work_id = w.id
                       ORDER BY c.added DESC, c.id DESC LIMIT 1) AS "copy_duration?: i64",
                      EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id) AS "has_copy!: bool"
               FROM works w
               LEFT JOIN works s ON s.id = w.root_id AND w.kind = 'episode'
               LEFT JOIN works p ON p.id = w.parent_id AND w.kind = 'episode'
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                 AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))"#,
            ids,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let mut found: Vec<QueueTitle> = rows
            .into_iter()
            .map(|row| QueueTitle {
                id: row.id,
                kind: row.kind,
                title: row.title,
                extra_type: row.extra_type,
                episode: row.number.filter(|_| row.show.is_some() || row.season.is_some()),
                show: row.show,
                show_id: row.show_id,
                season: row.season,
                // The runtime is kept in milliseconds, as matching writes it.
                duration: row.copy_duration.filter(|d| *d > 0).or(row.runtime.filter(|r| *r > 0)),
                date: row.date,
                has_copy: row.has_copy,
            })
            .collect();
        found.sort_by_key(|t| wanted.iter().position(|w| *w == t.id));
        Ok(found)
    }

    /// A collection's or a playlist's title and works as `access` sees
    /// them, in its order; `None` when there's no such list, or it isn't
    /// `profile`'s to see: a collection of a library it doesn't see, or
    /// another profile's playlist. A smart list's rule isn't followed: only
    /// the works it holds are read.
    pub async fn list_items(
        &self,
        access: &Access,
        profile: Uuid,
        kind: ListKind,
        id: Uuid,
    ) -> Result<Option<ListItems>, CatalogError> {
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let mut read = self.db.read().begin().await?;
        let (title, works) = match kind {
            ListKind::Collection => {
                let Some(row) = sqlx::query!(
                    r#"SELECT title, sort FROM collections
                       WHERE id = ?1 AND (?2 IS NULL OR library_id IN (SELECT unhex(value) FROM json_each(?2)))"#,
                    id,
                    libraries
                )
                .fetch_optional(&mut *read)
                .await?
                else {
                    return Ok(None);
                };
                let works = sqlx::query!(
                    r#"SELECT w.id AS "id!: Uuid" FROM collection_works cw JOIN works w ON w.id = cw.work_id
                       WHERE cw.collection_id = ?1
                         AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                                    AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                         AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
                       ORDER BY CASE ?4 WHEN 'title' THEN w.sort_title END,
                                CASE ?4 WHEN 'release' THEN w.date IS NULL END,
                                CASE ?4 WHEN 'release' THEN w.date END,
                                cw.position, w.sort_title, w.id"#,
                    id,
                    libraries,
                    rules,
                    row.sort
                )
                .fetch_all(&mut *read)
                .await?;
                (row.title, works.into_iter().map(|w| w.id).collect())
            }
            ListKind::Playlist => {
                let Some(title) =
                    sqlx::query_scalar!("SELECT title FROM playlists WHERE id = ?1 AND profile_id = ?2", id, profile)
                        .fetch_optional(&mut *read)
                        .await?
                else {
                    return Ok(None);
                };
                let works = sqlx::query!(
                    r#"SELECT w.id AS "id!: Uuid" FROM playlist_entries e JOIN works w ON w.id = e.work_id
                       WHERE e.playlist_id = ?1
                         AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                                    AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
                         AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown')))))))
                       ORDER BY e.position, e.id"#,
                    id,
                    libraries,
                    rules
                )
                .fetch_all(&mut *read)
                .await?;
                (title, works.into_iter().map(|w| w.id).collect())
            }
        };
        Ok(Some(ListItems { title, works }))
    }
}
