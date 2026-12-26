//! What the playback queue reads ([playback.md](../../../specs/playback.md#the-queue)):
//! the titles a profile may queue, and the items of what a session was
//! started from (a collection or a playlist), in their order. Everything is
//! read as a profile's access sees it: a title it may not see is left out,
//! never named.

use uuid::Uuid;

use crate::ids_json;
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
    /// The numbers of the others in its row, for two episodes in one file.
    pub also_episodes: Vec<i64>,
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
    /// A box set: its films the profile may see, in release order.
    BoxSet,
}

/// A collection's or a playlist's title and its works, in its order, as a
/// profile sees them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItems {
    pub title: String,
    /// What plays for each of its items, in its order: a whole show as the
    /// profile's next episode of it, or the show itself when it has none
    /// (which no queue takes), so each stays at its item's place.
    pub works: Vec<Uuid>,
    /// The item each of `works` stands for: the show, for its episode.
    pub listed: Vec<Uuid>,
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
        let ids = ids_json(&wanted);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"SELECT w.id AS "id!: Uuid", w.kind, w.title, w.extra_type, w.date, w."index" AS "number?: i64",
                      w.runtime AS "runtime?: i64", s.title AS "show?", s.id AS "show_id?: Uuid", p."index" AS "season?: i64",
                      (SELECT c.duration FROM visible_copies c WHERE c.work_id = w.id
                         AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                              JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                              AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                              AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))
                       ORDER BY c.added DESC, c.id DESC LIMIT 1) AS "copy_duration?: i64",
                      EXISTS (SELECT 1 FROM visible_copies c WHERE c.work_id = w.id
                         AND (?2 IS NULL OR NOT EXISTS (SELECT 1 FROM copy_parts p JOIN files f ON f.id = p.file_id
                              JOIN locations l ON l.id = f.location_id WHERE p.copy_id = c.id
                              AND l.library_id NOT IN (SELECT unhex(value) FROM json_each(?2))))
                              AND (?3 IS NULL OR NOT EXISTS (SELECT 1 FROM copies y CROSS JOIN works w ON w.id = y.work_id
    WHERE (y.id = c.part_of OR y.part_of = IFNULL(c.part_of, c.id))
      AND EXISTS (SELECT 1 FROM json_each(?3) r WHERE NOT (
    NOT EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id IN (w.id, w.parent_id, w.root_id) AND t.kind = 'label'
                AND t.value IN (SELECT value FROM json_each(r.value, '$.hidden')))
    AND ((json_extract(r.value, '$.only') = 0
          AND (json_extract(r.value, '$.age') IS NULL OR w.kind IN ('artist', 'album', 'track')
               OR IFNULL(w.min_age <= json_extract(r.value, '$.age'), json_extract(r.value, '$.unrated'))))
         OR EXISTS (SELECT 1 FROM work_tags t WHERE t.work_id = w.root_id AND t.kind = 'label'
                    AND t.value IN (SELECT value FROM json_each(r.value, '$.shown'))))))))) AS "has_copy!: bool"
               FROM works w
               LEFT JOIN works s ON s.id = w.root_id AND w.kind = 'episode'
               LEFT JOIN works p ON p.id = w.parent_id AND w.kind = 'episode'
               WHERE w.id IN (SELECT unhex(value) FROM json_each(?1))
                 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                                            AND v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))"#,
            ids,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        let episodes: Vec<Uuid> = rows.iter().filter(|r| r.kind == "episode").map(|r| r.id).collect();
        let also = self.also_in_row(access, &episodes).await?;
        let mut found: Vec<QueueTitle> = rows
            .into_iter()
            .map(|row| QueueTitle {
                also_episodes: also.get(&row.id).into_iter().flatten().map(|also| also.number).collect(),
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
    /// another profile's playlist. A smart list's works are what its rule
    /// finds for `profile`; a whole show in a playlist is the episode its
    /// Play plays for `profile` (its next one).
    pub async fn list_items(
        &self,
        access: &Access,
        profile: Uuid,
        kind: ListKind,
        id: Uuid,
    ) -> Result<Option<ListItems>, CatalogError> {
        let at_most = u32::try_from(QUEUED_AT_MOST).unwrap_or(u32::MAX);
        match kind {
            ListKind::Collection => {
                let Some(collection) = self.collection(id).await?.filter(|c| access.sees_library(c.library)) else {
                    return Ok(None);
                };
                let (works, _) = self.collection_works(access, profile, &collection, None, 0, at_most).await?;
                let listed = works;
                let works = self.playable_steps(access, profile, &listed).await?;
                Ok(Some(ListItems { title: collection.title, works, listed }))
            }
            ListKind::BoxSet => {
                let Some(view) = self.box_set(access, id, false).await? else { return Ok(None) };
                let ids: Vec<Uuid> = view
                    .parts
                    .iter()
                    .filter_map(|p| if let crate::BoxSetPart::Here(w) = p { Some(*w) } else { None })
                    .take(QUEUED_AT_MOST)
                    .collect();
                let works = self.playable_steps(access, profile, &ids).await?;
                Ok(Some(ListItems { title: view.set.name, works, listed: ids }))
            }
            ListKind::Playlist => {
                let Some(playlist) = self.playlist(profile, id).await? else { return Ok(None) };
                let entries = self.playlist_entries(access, &playlist).await?;
                let ids: Vec<Uuid> = entries.iter().take(QUEUED_AT_MOST).map(|e| e.work).collect();
                let works = self.playable_steps(access, profile, &ids).await?;
                Ok(Some(ListItems { title: playlist.title, works, listed: ids }))
            }
        }
    }

    /// `works` as a queue plays them, one for each in order: a show as
    /// `profile`'s next episode of it, or itself when it has none.
    async fn playable_steps(&self, access: &Access, profile: Uuid, works: &[Uuid]) -> Result<Vec<Uuid>, CatalogError> {
        let kinds = self.work_summaries(access, works).await?;
        let mut steps = Vec::with_capacity(works.len());
        for work in works {
            if kinds.get(work).is_some_and(|w| w.kind == "show") {
                let episodes = self.show_episodes(access, profile, *work).await?;
                steps.push(crate::show_next(&episodes).map_or(*work, |next| next.episode.id));
            } else {
                steps.push(*work);
            }
        }
        Ok(steps)
    }
}
