//! What moving in from Plex writes beyond what an administrator can
//! (moving-in.md#the-librarys-care): a picture chosen or uploaded on Plex,
//! as the owner's choice with no address to fetch it from again; a
//! collection or a playlist whole, but for the titles gone meanwhile;
//! Plex's intro and credits markers on a copy's file, where it has none of
//! its own; a work's date added, where Plex's is earlier; and which works a
//! library holds.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::collections::{Added, Tx, add_works, delete_collection, place_row, row_of, set_rule};
use crate::naming::is_named;
use crate::playlists::{append, read_playlist, set_playlist_rule, still_there, touch};
use crate::{
    Access, Catalog, CatalogError, ENTRIES_AT_MOST, NewCollection, Picture, Playlist, RowPlace, SmartRule,
    TITLE_AT_MOST,
};
use crate::{ids_json, next_seq};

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

/// What Plex gives a collection beside its titles.
#[derive(Debug, Clone, Default)]
pub struct CollectionCare {
    /// The pictures chosen or uploaded there.
    pub poster: Option<Picture>,
    pub backdrop: Option<Picture>,
    /// A manual one's order, one of [`crate::COLLECTION_SORTS`], unless
    /// it's its own.
    pub sort: Option<&'static str>,
    pub sort_title: Option<String>,
}

/// A playlist as a move left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaylistWritten {
    pub id: Uuid,
    /// As a collection's ([`CollectionWritten`]).
    pub was: i64,
    pub updated: i64,
    /// Titles left out, gone from here since they were found.
    pub left_out: usize,
    /// Titles left out, as it holds as many as it can: the last of them.
    pub no_room: usize,
}

/// Those of `works` a playlist can hold that are `new` to it, in order, up
/// to `room` of them; how many it can't hold, and how many had no room.
/// Looked up [`ENTRIES_AT_MOST`] at a time, and none more once one had no
/// room: Plex may list tens of thousands, and the write is held.
async fn fitting(
    tx: &mut Tx,
    works: &[Uuid],
    room: usize,
    mut new: impl FnMut(Uuid) -> bool,
) -> Result<(Vec<Uuid>, usize, usize), CatalogError> {
    let (mut fit, mut left_out, mut no_room) = (Vec::new(), 0, 0);
    for some in works.chunks(ENTRIES_AT_MOST) {
        if no_room > 0 {
            no_room += some.iter().filter(|w| new(**w)).count();
            continue;
        }
        let there = still_there(tx, &Access::everything(), some).await?;
        left_out += some.len() - there.len();
        fit.extend(there.into_iter().filter(|w| new(*w)));
        no_room += fit.len().saturating_sub(room);
        fit.truncate(room);
    }
    Ok((fit, left_out, no_room))
}

/// A collection as a move left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionWritten {
    pub id: Uuid,
    /// When it last changed before the move wrote it.
    pub was: i64,
    /// When it last changed now: one changed after was changed here.
    pub updated: i64,
    /// Titles left out, gone from its library since they were found.
    pub left_out: usize,
    /// Titles left out, as it holds as many as it can: the last of them.
    pub no_room: usize,
    /// Its library, when it's on a row that shows the change
    /// ([`Catalog::tell_moved_collection`]).
    row: Option<Uuid>,
}

impl Catalog {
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

    /// Makes the collection `new`, whole: its titles, but for those gone
    /// from its library by now and those past the most it holds
    /// ([`crate::COLLECTION_WORKS_AT_MOST`]), and what `care` gives it. The
    /// caller records it in the same transaction, so there's never part of
    /// one.
    pub async fn make_moved_collection(
        &self,
        tx: &mut Tx,
        new: &NewCollection,
        care: &CollectionCare,
    ) -> Result<CollectionWritten, CatalogError> {
        let id = self.insert_collection(tx, new).await?;
        let mut titles = Added::default();
        if new.rule.is_none() {
            titles = add_works(tx, id, new.library, &new.works, true).await?;
            if let Some(sort) = care.sort {
                sqlx::query!("UPDATE collections SET sort = ?2 WHERE id = ?1", id, sort).execute(&mut **tx).await?;
            }
        }
        set_sort_title(tx, id, care.sort_title.as_deref()).await?;
        Self::bring_collection_art(tx, id, care.poster.as_ref(), care.backdrop.as_ref()).await?;
        let at = updated(tx, id).await?.unwrap_or_default();
        Ok(CollectionWritten {
            id,
            was: at,
            updated: at,
            left_out: titles.left_out,
            no_room: titles.no_room,
            row: None,
        })
    }

    /// Gives collection `id`, here already, those of `works` it lacks, but
    /// for those gone from its library by now, if it's a manual one, in
    /// order for as long as it has room; and `care`'s pictures, shown where
    /// none was chosen here. `None` if there's no such collection. The
    /// caller records it in the same transaction.
    pub async fn fill_moved_collection(
        &self,
        tx: &mut Tx,
        id: Uuid,
        works: &[Uuid],
        care: &CollectionCare,
    ) -> Result<Option<CollectionWritten>, CatalogError> {
        let Some(row) =
            sqlx::query!(r#"SELECT library_id AS "library!: Uuid", kind, updated FROM collections WHERE id = ?1"#, id)
                .fetch_optional(&mut **tx)
                .await?
        else {
            return Ok(None);
        };
        Self::bring_collection_art(tx, id, care.poster.as_ref(), care.backdrop.as_ref()).await?;
        let works = if row.kind == "manual" { works } else { &[] };
        let Added { added, left_out, no_room } = add_works(tx, id, row.library, works, true).await?;
        let (was, mut updated, mut on_row) = (row.updated, row.updated, None);
        if added > 0 {
            (updated, on_row) = self.changed_by_move(tx, id).await?;
        }
        Ok(Some(CollectionWritten { id, was, updated, left_out, no_room, row: on_row }))
    }

    /// Makes the manual collection `id` smart, in place, and gives it what
    /// `care` does, unless it changed here after `unchanged_since` or a tool
    /// took it over, or a smart collection or playlist names it (it would
    /// empty that), when it's left as it is: `None`, as when there's no such
    /// collection. Refused for a rule its library can't have. The caller
    /// records it in the same transaction.
    pub async fn make_moved_smart(
        &self,
        tx: &mut Tx,
        id: Uuid,
        unchanged_since: i64,
        rule: &SmartRule,
        care: &CollectionCare,
    ) -> Result<Option<CollectionWritten>, CatalogError> {
        let Some(library) = sqlx::query_scalar!(
            r#"SELECT library_id AS "library!: Uuid" FROM collections
               WHERE id = ?1 AND kind = 'manual' AND updated = ?2
                 AND (kept_by IS NULL OR kept_by = zeroblob(16))"#,
            id,
            unchanged_since
        )
        .fetch_optional(&mut **tx)
        .await?
        else {
            return Ok(None);
        };
        if is_named(tx, id).await? {
            return Ok(None);
        }
        set_rule(tx, id, library, rule).await?;
        sqlx::query!("UPDATE collections SET sort = 'custom' WHERE id = ?1", id).execute(&mut **tx).await?;
        set_sort_title(tx, id, care.sort_title.as_deref()).await?;
        Self::bring_collection_art(tx, id, care.poster.as_ref(), care.backdrop.as_ref()).await?;
        let (updated, row) = self.changed_by_move(tx, id).await?;
        Ok(Some(CollectionWritten { id, was: unchanged_since, updated, left_out: 0, no_room: 0, row }))
    }

    /// Deletes collection `id`, made by a move, unless it changed here
    /// after `unchanged_since`, is on a row, a tool keeps it, or a smart
    /// collection or playlist names it. Whether it was; `None` if there's no
    /// such collection.
    pub async fn remove_moved_collection(
        &self,
        tx: &mut Tx,
        id: Uuid,
        unchanged_since: i64,
    ) -> Result<Option<bool>, CatalogError> {
        let named = is_named(tx, id).await?;
        let as_made = sqlx::query_scalar!(
            r#"SELECT updated = ?2 AND kept_by IS NULL AND home_position IS NULL AND library_position IS NULL
                      AND NOT ?3 AS "as_made!: bool"
               FROM collections WHERE id = ?1"#,
            id,
            unchanged_since,
            named
        )
        .fetch_optional(&mut **tx)
        .await?;
        Ok(match as_made {
            Some(true) => Some(delete_collection(tx, id).await?),
            other => other,
        })
    }

    /// Marks collection `id` changed now: when that is, and its library
    /// when it's on a row that shows it.
    async fn changed_by_move(&self, tx: &mut Tx, id: Uuid) -> Result<(i64, Option<Uuid>), CatalogError> {
        let now = self.context.now_ms();
        crate::collections::touch(tx, id, now).await?;
        Ok((now, row_of(tx, id).await?))
    }

    /// Tells of the row a collection written is on, once it's committed
    /// ([`Catalog::rows_changes`]).
    pub fn tell_moved_collection(&self, written: &CollectionWritten) {
        self.rows_changed(written.row.map(Some));
    }

    /// Puts each of `collections` last on `place`'s rows, in order: those
    /// there already stay where they are, as does everything else there.
    /// One deleted since is left out, as are those past the most a place
    /// holds ([`crate::ROWS_AT_MOST`]). Which of them are there now.
    pub async fn bring_rows(&self, place: RowPlace, collections: &[Uuid]) -> Result<HashSet<Uuid>, CatalogError> {
        let mut tx = self.db.write().await?;
        let (mut on, mut changed) = (HashSet::new(), false);
        for &id in collections {
            if updated(&mut tx, id).await?.is_none() {
                continue;
            }
            match place_row(&mut tx, place, id, Some(true)).await {
                Ok(placed) => {
                    changed |= placed;
                    on.insert(id);
                }
                // Full: one further on may be there already.
                Err(CatalogError::Invalid { .. }) => {}
                Err(err) => return Err(err),
            }
        }
        tx.commit().await?;
        let library = match place {
            RowPlace::Home => None,
            RowPlace::Library(library) => Some(library),
        };
        self.rows_changed(changed.then_some(library));
        Ok(on)
    }

    /// Makes `profile` a playlist, whole: a smart one with `rule`, else
    /// with `works` in order, repeats kept, but for those a playlist can't
    /// hold (gone from here by now, as a rule) and those past the most it
    /// holds ([`crate::ENTRIES_AT_MOST`]). The caller records it in the same
    /// transaction, so there's never part of one.
    pub async fn make_moved_playlist(
        &self,
        tx: &mut Tx,
        profile: Uuid,
        title: &str,
        rule: Option<&SmartRule>,
        works: &[Uuid],
    ) -> Result<PlaylistWritten, CatalogError> {
        let Playlist { id, updated, .. } = self.insert_playlist(tx, profile, title, rule).await?;
        let (mut left_out, mut no_room) = (0, 0);
        if rule.is_none() {
            let fit;
            (fit, left_out, no_room) = fitting(tx, works, ENTRIES_AT_MOST, |_| true).await?;
            append(tx, &self.context, id, &fit).await?;
        }
        Ok(PlaylistWritten { id, was: updated, updated, left_out, no_room })
    }

    /// Makes `profile`'s playlist `id`, a list, smart in place, unless it
    /// changed here after `unchanged_since`, when it's left as it is:
    /// `None`, as when there's no such playlist. Refused for a rule that
    /// names what a rule can't. The caller records it in the same
    /// transaction.
    pub async fn make_moved_playlist_smart(
        &self,
        tx: &mut Tx,
        profile: Uuid,
        id: Uuid,
        unchanged_since: i64,
        rule: &SmartRule,
    ) -> Result<Option<PlaylistWritten>, CatalogError> {
        let Some(playlist) = read_playlist(&mut **tx, profile, id).await? else { return Ok(None) };
        if playlist.smart() || playlist.updated != unchanged_since {
            return Ok(None);
        }
        set_playlist_rule(tx, id, rule).await?;
        let updated = self.context.now_ms();
        touch(tx, id, updated).await?;
        Ok(Some(PlaylistWritten { id, was: unchanged_since, updated, left_out: 0, no_room: 0 }))
    }

    /// Adds to the end of `profile`'s playlist `id`, an ordinary one, those
    /// of `works` it lacks, each once, for as long as it has room, but for
    /// those a playlist can't hold, as [`Self::make_moved_playlist`] does.
    /// `None` if there's no such playlist. The caller records it in the same
    /// transaction.
    pub async fn fill_moved_playlist(
        &self,
        tx: &mut Tx,
        profile: Uuid,
        id: Uuid,
        works: &[Uuid],
    ) -> Result<Option<PlaylistWritten>, CatalogError> {
        let Some(playlist) = read_playlist(&mut **tx, profile, id).await? else { return Ok(None) };
        let was = playlist.updated;
        if playlist.smart() {
            return Ok(Some(PlaylistWritten { id, was, updated: was, left_out: 0, no_room: 0 }));
        }
        let held =
            sqlx::query_scalar!(r#"SELECT work_id AS "w!: Uuid" FROM playlist_entries WHERE playlist_id = ?1"#, id)
                .fetch_all(&mut **tx)
                .await?;
        // One in it twice takes two places.
        let room = ENTRIES_AT_MOST.saturating_sub(held.len());
        let mut seen: HashSet<Uuid> = held.into_iter().collect();
        let (here, left_out, no_room) = fitting(tx, works, room, |w| seen.insert(w)).await?;
        let mut updated = was;
        if !here.is_empty() {
            updated = self.context.now_ms();
            append(tx, &self.context, id, &here).await?;
            touch(tx, id, updated).await?;
        }
        Ok(Some(PlaylistWritten { id, was, updated, left_out, no_room }))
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

/// When collection `id` last changed, if it's there.
async fn updated(tx: &mut Tx, id: Uuid) -> Result<Option<i64>, CatalogError> {
    Ok(sqlx::query_scalar!("SELECT updated FROM collections WHERE id = ?1", id).fetch_optional(&mut **tx).await?)
}

/// Sets a collection's sort title, as its sort key (lower case, a leading
/// article dropped), if it can be one.
async fn set_sort_title(tx: &mut Tx, id: Uuid, sort_title: Option<&str>) -> Result<(), CatalogError> {
    let Some(title) = sort_title.map(str::trim).filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) else {
        return Ok(());
    };
    let short: String = title.chars().take(TITLE_AT_MOST).collect();
    let key = crate::sort_title(&short);
    sqlx::query!("UPDATE collections SET sort_title = ?2 WHERE id = ?1", id, key).execute(&mut **tx).await?;
    Ok(())
}

/// A set of ids as a list, for [`Catalog::works_in_library`]'s callers.
pub fn in_order(works: &[Uuid], keep: &HashSet<Uuid>) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    works.iter().copied().filter(|w| keep.contains(w) && seen.insert(*w)).collect()
}
