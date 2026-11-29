//! What moving in from Plex writes beyond what an administrator can
//! (moving-in.md#the-librarys-care): a picture chosen or uploaded on Plex,
//! as the owner's choice with no address to fetch it from again; a
//! collection's sort title and poster; Plex's intro and credits markers on
//! a copy's file, where it has none of its own; and the lookups the move
//! needs to find shows, seasons and works in a library.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::played::as_json;
use crate::{Catalog, CatalogError, next_seq};

/// The marker kinds moving in brings (playback.md#progress-and-markers).
pub const MARKER_KINDS: &[&str] = &["intro", "credits"];

/// What became of Plex's markers for a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkersBrought {
    /// Written (in place of what an earlier move wrote).
    Written,
    /// Its file has markers of its own (from its chapters or its owner),
    /// which stay.
    HasOwn,
    /// It's of several files: Plex's positions are in the whole, and
    /// aren't split between them.
    Parts,
    /// No such copy, or none of the markers could be kept.
    Nothing,
}

impl Catalog {
    /// Each of `works`' parent and top (a season's or an episode's show),
    /// by work.
    pub async fn work_parents(&self, works: &[Uuid]) -> Result<HashMap<Uuid, (Option<Uuid>, Uuid)>, CatalogError> {
        let mut out = HashMap::new();
        for chunk in works.chunks(500) {
            let ids = as_json(chunk);
            let rows = sqlx::query!(
                r#"SELECT id AS "id!: Uuid", parent_id AS "parent: Uuid", root_id AS "root!: Uuid" FROM works
                   WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
                ids
            )
            .fetch_all(self.db.read())
            .await?;
            out.extend(rows.into_iter().map(|r| (r.id, (r.parent, r.root))));
        }
        Ok(out)
    }

    /// Those of `works` in `library`.
    pub async fn works_in_library(&self, library: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let mut out = HashSet::new();
        for chunk in works.chunks(500) {
            let ids = as_json(chunk);
            let rows = sqlx::query_scalar!(
                r#"SELECT DISTINCT work_id AS "w!: Uuid" FROM library_works
                   WHERE library_id = ?1 AND work_id IN (SELECT unhex(value) FROM json_each(?2))"#,
                library,
                ids
            )
            .fetch_all(self.db.read())
            .await?;
            out.extend(rows);
        }
        Ok(out)
    }

    /// The hash of `work`'s picture of `kind` chosen by the owner, if one
    /// is.
    pub async fn owner_picture(&self, work: Uuid, kind: &str) -> Result<Option<String>, CatalogError> {
        let blob = sqlx::query_scalar!(
            "SELECT blob FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'owner' LIMIT 1",
            work,
            kind
        )
        .fetch_optional(self.db.read())
        .await?
        .flatten();
        Ok(blob.as_deref().and_then(crate::artwork::hash_of).map(str::to_owned))
    }

    /// Makes the picture `hash` (stored in the blob store) the owner's
    /// choice of `kind` for `work`, as one uploaded: it stays through
    /// refreshes, and backups keep it. False if there's no such work.
    pub async fn bring_picture(
        &self,
        work: Uuid,
        kind: &str,
        hash: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<bool, CatalogError> {
        let blob = crate::artwork::blob_of(hash);
        let mut tx = self.db.write().await?;
        let exists = sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1"#, work)
            .fetch_optional(&mut *tx)
            .await?
            .is_some();
        if !exists {
            return Ok(false);
        }
        sqlx::query!("DELETE FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'owner'", work, kind)
            .execute(&mut *tx)
            .await?;
        sqlx::query!("UPDATE artwork SET chosen = 0 WHERE work_id = ?1 AND kind = ?2", work, kind)
            .execute(&mut *tx)
            .await?;
        let id = self.context.new_id();
        sqlx::query!(
            "INSERT INTO artwork (id, work_id, kind, source, language, blob, url, width, height, rank, chosen)
             VALUES (?1, ?2, ?3, 'owner', NULL, ?4, NULL, ?5, ?6, 0, 1)",
            id,
            work,
            kind,
            blob,
            width,
            height
        )
        .execute(&mut *tx)
        .await?;
        crate::artwork::drop_unlisted(&mut tx, work).await?;
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// A collection's poster (a blob's hash), as kept.
    pub async fn collection_poster(&self, id: Uuid) -> Result<Option<String>, CatalogError> {
        let poster = sqlx::query_scalar!("SELECT poster FROM collections WHERE id = ?1", id)
            .fetch_optional(self.db.read())
            .await?
            .flatten();
        Ok(poster.as_deref().and_then(crate::artwork::hash_of).map(str::to_owned))
    }

    /// Sets a collection's sort title and its poster (a blob's hash), each
    /// where it's given. False if there's no such collection.
    pub async fn set_collection_look(
        &self,
        id: Uuid,
        sort_title: Option<&str>,
        poster: Option<&str>,
    ) -> Result<bool, CatalogError> {
        let sort_title = sort_title
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .map(|s| s.chars().take(crate::collections::TITLE_AT_MOST).collect::<String>());
        let poster = poster.map(crate::artwork::blob_of);
        let mut tx = self.db.write().await?;
        let mut changed = 0;
        if let Some(sort_title) = &sort_title {
            changed += sqlx::query!("UPDATE collections SET sort_title = ?2 WHERE id = ?1", id, sort_title)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
        if let Some(poster) = &poster {
            changed += sqlx::query!("UPDATE collections SET poster = ?2 WHERE id = ?1", id, poster)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
        if changed > 0 {
            let seq = next_seq(&mut tx).await?;
            sqlx::query!("UPDATE collections SET seq = ?2 WHERE id = ?1", id, seq).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(changed > 0 || (sort_title.is_none() && poster.is_none()))
    }

    /// Puts Plex's markers (kind, start and end in milliseconds) on
    /// `copy`'s file, in place of those an earlier move put there, unless
    /// the file has markers of its own (from its chapters or its owner).
    pub async fn bring_markers(
        &self,
        copy: Uuid,
        markers: &[(String, i64, i64)],
    ) -> Result<MarkersBrought, CatalogError> {
        let mut tx = self.db.write().await?;
        let parts = sqlx::query!(
            r#"SELECT file_id AS "f!: Uuid", start FROM copy_parts WHERE copy_id = ?1 ORDER BY position"#,
            copy
        )
        .fetch_all(&mut *tx)
        .await?;
        // A copy sharing its file with another (a double episode's part of
        // it) is as one of several: its positions aren't the file's.
        let file = match parts.as_slice() {
            [] => return Ok(MarkersBrought::Nothing),
            [part] if part.start.is_none() => part.f,
            _ => return Ok(MarkersBrought::Parts),
        };
        let own = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM markers WHERE file_id = ?1 AND source IN ('owner', 'chapter')
                              AND kind IN ('intro', 'credits')) AS "o!: bool""#,
            file
        )
        .fetch_one(&mut *tx)
        .await?;
        if own {
            return Ok(MarkersBrought::HasOwn);
        }
        let kept: Vec<&(String, i64, i64)> = markers
            .iter()
            .filter(|(kind, start, end)| MARKER_KINDS.contains(&kind.as_str()) && *start >= 0 && end > start)
            .collect();
        if kept.is_empty() {
            return Ok(MarkersBrought::Nothing);
        }
        sqlx::query!("DELETE FROM markers WHERE file_id = ?1 AND source = 'plex'", file).execute(&mut *tx).await?;
        for (kind, start, end) in kept {
            sqlx::query!(
                r#"INSERT INTO markers (file_id, kind, start, "end", source) VALUES (?1, ?2, ?3, ?4, 'plex')
                   ON CONFLICT DO NOTHING"#,
                file,
                kind,
                start,
                end
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(MarkersBrought::Written)
    }
}

/// A set of ids as a list, for [`Catalog::works_in_library`]'s callers.
pub fn in_order(works: &[Uuid], keep: &HashSet<Uuid>) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    works.iter().copied().filter(|w| keep.contains(w) && seen.insert(*w)).collect()
}
