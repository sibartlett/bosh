//! What moving in from Plex writes beyond what an administrator can
//! (moving-in.md#the-librarys-care): a picture chosen or uploaded on Plex,
//! as the owner's choice with no address to fetch it from again; a
//! collection's titles, but for those gone meanwhile, and its sort title;
//! Plex's intro and credits markers on
//! a copy's file, where it has none of its own; a work's date added, where
//! Plex's is earlier; and the lookups the move needs to find shows, seasons
//! and works in a library.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::ids_json;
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
            let ids = ids_json(chunk);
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

    /// Those of `works` in `library` that a collection can hold: movies,
    /// shows and episodes.
    pub async fn works_in_library(&self, library: Uuid, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let mut out = HashSet::new();
        for chunk in works.chunks(500) {
            let ids = ids_json(chunk);
            let rows = sqlx::query_scalar!(
                r#"SELECT DISTINCT lw.work_id AS "w!: Uuid" FROM library_works lw JOIN works w ON w.id = lw.work_id
                   WHERE lw.library_id = ?1 AND w.kind IN ('movie', 'show', 'episode')
                     AND lw.work_id IN (SELECT unhex(value) FROM json_each(?2))"#,
                library,
                ids
            )
            .fetch_all(self.db.read())
            .await?;
            out.extend(rows);
        }
        Ok(out)
    }

    /// Those of `works` in any library here.
    pub async fn works_here(&self, works: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let ids = ids_json(works);
        let here = sqlx::query_scalar!(
            r#"SELECT DISTINCT work_id AS "w!: Uuid" FROM library_works
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            ids
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(here.into_iter().collect())
    }

    /// [`Catalog::add_to_collection`], leaving out those of `works` gone
    /// from the collection's library by now, the write held, rather than
    /// refusing them all. `None` if there's no such collection. How many
    /// were left out.
    pub async fn bring_to_collection(&self, id: Uuid, works: &[Uuid]) -> Result<Option<usize>, CatalogError> {
        Ok(self.add_those(id, works, None, true).await?.map(|(_, left_out)| left_out))
    }

    /// Makes `value` the owner's for `work`'s `field`, as
    /// [`Catalog::edit_work`] does, a rating given in `country` read as that
    /// country's. False if there's no such work. The caller records it in
    /// the same transaction.
    pub async fn bring_edit(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        work: Uuid,
        field: &str,
        value: serde_json::Value,
        country: Option<&str>,
    ) -> Result<bool, CatalogError> {
        let edits = crate::edits::checked(&[(field.to_owned(), crate::Edit::Set(value))])?;
        if self.write_edits(tx, work, edits).await?.is_none() {
            return Ok(false);
        }
        if let Some(country) = country {
            crate::labels::set_rating_country(tx, work, country).await?;
        }
        Ok(true)
    }

    /// `work`'s picture of `kind` chosen by the owner, if one is: its
    /// hash, once it's fetched (one chosen from a provider may not be yet).
    pub async fn owner_picture(&self, work: Uuid, kind: &str) -> Result<Option<Option<String>>, CatalogError> {
        let row = sqlx::query_scalar!(
            "SELECT blob FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'owner' LIMIT 1",
            work,
            kind
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|blob| blob.as_deref().and_then(crate::artwork::hash_of).map(str::to_owned)))
    }

    /// Makes the picture `hash` (stored in the blob store) the owner's
    /// choice of `kind` for `work`, as one uploaded: it stays through
    /// refreshes, and backups keep it. False if there's no such work. The
    /// caller records it in the same transaction.
    pub async fn bring_picture(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        work: Uuid,
        kind: &str,
        hash: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<bool, CatalogError> {
        let blob = crate::artwork::blob_of(hash);
        let exists = sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1"#, work)
            .fetch_optional(&mut **tx)
            .await?
            .is_some();
        if !exists {
            return Ok(false);
        }
        sqlx::query!("DELETE FROM artwork WHERE work_id = ?1 AND kind = ?2 AND source = 'owner'", work, kind)
            .execute(&mut **tx)
            .await?;
        sqlx::query!("UPDATE artwork SET chosen = 0 WHERE work_id = ?1 AND kind = ?2", work, kind)
            .execute(&mut **tx)
            .await?;
        let id = self.context.new_id();
        sqlx::query!(
            "INSERT INTO artwork (id, work_id, kind, source, language, blob, url, width, height, rank, chosen, fetch_tier)
             VALUES (?1, ?2, ?3, 'owner', NULL, ?4, NULL, ?5, ?6, 0, 1, coalesce((SELECT CASE WHEN w.parent_id IS NULL AND ?3 IN ('poster', 'square') THEN 0
                                     WHEN w.parent_id IS NULL THEN 1
                                     WHEN w.kind IN ('season', 'album', 'video_group') AND ?3 IN ('poster', 'square') THEN 2
                                     WHEN w.kind IN ('season', 'album', 'video_group') THEN 3 ELSE 4 END
                           FROM works w WHERE w.id = ?2), 4))",
            id,
            work,
            kind,
            blob,
            width,
            height
        )
        .execute(&mut **tx)
        .await?;
        crate::artwork::drop_unlisted(tx, work).await?;
        let seq = next_seq(tx).await?;
        sqlx::query!("UPDATE works SET revision = revision + 1, seq = ?2 WHERE id = ?1", work, seq)
            .execute(&mut **tx)
            .await?;
        Ok(true)
    }

    /// Sets a collection's sort title, as its sort key (lower case, a
    /// leading article dropped): false if there's no such collection, or
    /// the title can't be one.
    pub async fn set_collection_sort_title(&self, id: Uuid, sort_title: &str) -> Result<bool, CatalogError> {
        let sort_title = sort_title.trim();
        if sort_title.is_empty() || sort_title.chars().any(char::is_control) {
            return Ok(false);
        }
        let short: String = sort_title.chars().take(crate::collections::TITLE_AT_MOST).collect();
        let key = crate::sort_title(&short);
        let mut tx = self.db.write().await?;
        let changed =
            sqlx::query!("UPDATE collections SET sort_title = ?2 WHERE id = ?1", id, key).execute(&mut *tx).await?;
        if changed.rows_affected() == 0 {
            return Ok(false);
        }
        let seq = next_seq(&mut tx).await?;
        sqlx::query!("UPDATE collections SET seq = ?2 WHERE id = ?1", id, seq).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Moves each of `dates`' works' date added in `library` (a movie's or
    /// an episode's, milliseconds since 1970) earlier, to when Plex had it,
    /// where Plex's is earlier than this server's and not in the future;
    /// never later, so moving in again changes nothing. An episode's season
    /// and show follow, as their date is their newest episode's. A scan
    /// after keeps it: a work's date in a library only moves earlier as its
    /// copies come. Returns the works moved so the caller can record them
    /// in the same transaction as this batch.
    pub async fn bring_dates_added(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        library: Uuid,
        dates: &[(Uuid, i64)],
    ) -> Result<Vec<Uuid>, CatalogError> {
        let now = self.context.now_ms();
        let mut changed = Vec::new();
        // Each season and show of an episode moved, with the earliest
        // date among them: written once.
        let mut trees: HashMap<Uuid, i64> = HashMap::new();
        for &(work, at) in dates.iter().filter(|(_, at)| (1..=now).contains(at)) {
            let Some(row) = sqlx::query!(
                r#"UPDATE library_works SET added = ?3
                       WHERE library_id = ?1 AND work_id = ?2 AND kind IN ('movie', 'episode') AND copies > 0
                         AND (added IS NULL OR added > ?3)
                       RETURNING parent_id AS "parent?: Uuid", root_id AS "root!: Uuid""#,
                library,
                work,
                at
            )
            .fetch_optional(&mut **tx)
            .await?
            else {
                continue;
            };
            changed.push((work, at));
            for tree in row.parent.into_iter().chain([row.root]).filter(|w| *w != work) {
                let earliest = trees.entry(tree).or_insert(at);
                *earliest = (*earliest).min(at);
            }
        }

        // When each first had a copy here; a season's and a show's
        // date in the library is their newest episode's.
        for (work, at) in changed.iter().copied().chain(trees.iter().map(|(w, at)| (*w, *at))) {
            sqlx::query!("UPDATE works SET added = min(coalesce(added, ?2), ?2) WHERE id = ?1", work, at)
                .execute(&mut **tx)
                .await?;
        }
        for tree in trees.keys() {
            crate::shows::tree_availability(tx, *tree, now).await?;
        }
        if !changed.is_empty() {
            let ids: Vec<Uuid> = changed.iter().map(|(w, _)| *w).chain(trees.into_keys()).collect();
            let ids = ids_json(&ids);
            let seq = next_seq(tx).await?;
            sqlx::query!("UPDATE works SET seq = ?2 WHERE id IN (SELECT unhex(value) FROM json_each(?1))", ids, seq)
                .execute(&mut **tx)
                .await?;
        }
        Ok(changed.into_iter().map(|(work, _)| work).collect())
    }

    /// Puts Plex's markers (kind, start and end in milliseconds) on
    /// `copy`'s file, in place of those an earlier move put there, unless
    /// the file has markers of its own (from its chapters or its owner).
    pub async fn bring_markers(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        copy: Uuid,
        markers: &[(String, i64, i64)],
    ) -> Result<MarkersBrought, CatalogError> {
        let parts = sqlx::query!(
            r#"SELECT file_id AS "f!: Uuid", start FROM copy_parts WHERE copy_id = ?1 ORDER BY position"#,
            copy
        )
        .fetch_all(&mut **tx)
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
        .fetch_one(&mut **tx)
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
        sqlx::query!("DELETE FROM markers WHERE file_id = ?1 AND source = 'plex'", file).execute(&mut **tx).await?;
        for (kind, start, end) in kept {
            sqlx::query!(
                r#"INSERT INTO markers (file_id, kind, start, "end", source) VALUES (?1, ?2, ?3, ?4, 'plex')
                   ON CONFLICT DO NOTHING"#,
                file,
                kind,
                start,
                end
            )
            .execute(&mut **tx)
            .await?;
        }
        Ok(MarkersBrought::Written)
    }
}

/// A set of ids as a list, for [`Catalog::works_in_library`]'s callers.
pub fn in_order(works: &[Uuid], keep: &HashSet<Uuid>) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    works.iter().copied().filter(|w| keep.contains(w) && seen.insert(*w)).collect()
}
