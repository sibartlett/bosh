//! Playlists (catalog.md#collections-and-playlists): a profile's own
//! ordered lists of works, of any kind they may play (films, episodes, a
//! whole show), or a rule (smart). Nobody sees another profile's
//! playlists; removing a profile removes its playlists (a trigger of the
//! accounts' migration). An entry has its own id, so a work can be in a
//! playlist twice; an entry its profile's limits later hide drops out of
//! the list and its count. A whole show is one entry, which plays from
//! the person's next episode.

use std::collections::{HashMap, HashSet};

use futures_util::TryStreamExt;

use uuid::Uuid;

use crate::collections::{FOUND_AGAIN_AT_MOST, Tx};
use crate::naming::names_lists;
use crate::rules::{RuleFound, RulePlace, RuleScope, SmartRule};
use crate::{Access, Catalog, CatalogError, MoveTo, invalid};

/// A playlist's title, in characters.
pub const PLAYLIST_TITLE_AT_MOST: usize = 200;
/// Playlists one profile may have.
pub const PLAYLISTS_AT_MOST: usize = 500;
/// Entries in one playlist.
pub const ENTRIES_AT_MOST: usize = 5000;
/// Entries added at once.
pub const ADDED_AT_MOST: usize = 1000;
/// The kinds a playlist holds.
pub const PLAYLIST_KINDS: &[&str] = &["movie", "show", "episode", "track", "book"];

/// A playlist, as its profile's list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    pub id: Uuid,
    pub profile: Uuid,
    pub title: String,
    /// A smart one's rule.
    pub rule: Option<SmartRule>,
    /// Whether it's a smart one whose rule this version can't read, so
    /// `rule` is none and it holds nothing.
    pub unreadable: bool,
    pub created: i64,
    pub updated: i64,
}

/// A playlist as it's kept.
struct PlaylistRow {
    id: Uuid,
    profile: Uuid,
    title: String,
    rule: Option<String>,
    created: i64,
    updated: i64,
}

impl Playlist {
    /// Whether a rule finds its works, one this version can't read too.
    pub fn smart(&self) -> bool {
        self.rule.is_some() || self.unreadable
    }
}

impl From<PlaylistRow> for Playlist {
    fn from(row: PlaylistRow) -> Self {
        let rule = SmartRule::read_kept(row.rule.as_deref());
        let unreadable = row.rule.is_some() && rule.is_none();
        Self {
            id: row.id,
            profile: row.profile,
            title: row.title,
            rule,
            unreadable,
            created: row.created,
            updated: row.updated,
        }
    }
}

/// An entry of a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaylistEntry {
    /// The entry's own id: moves and removals name it. A smart playlist's
    /// entries are its works', as it has none of its own.
    pub id: Uuid,
    pub work: Uuid,
}

/// Where a page of a playlist's entries ends (api.md#listings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaylistPlace {
    /// A smart one's: after a work in its rule's order.
    Rule(RulePlace),
    /// After this entry, where it is now; one taken out meanwhile, after
    /// the place it had.
    Entry { position: u64, id: Uuid },
}

/// A page of a playlist's entries, how many it has that the profile sees,
/// and where the next page starts, if there's one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistEntries {
    pub items: Vec<PlaylistEntry>,
    pub total: i64,
    pub next: Option<PlaylistPlace>,
}

fn clean_title(title: &str) -> Result<String, CatalogError> {
    let title = title.trim();
    if title.is_empty() || title.chars().any(char::is_control) {
        return Err(invalid("title", "catalog.playlists.titleEmpty"));
    }
    if title.chars().count() > PLAYLIST_TITLE_AT_MOST {
        return Err(invalid("title", "catalog.playlists.titleTooLong"));
    }
    Ok(title.to_owned())
}

impl Catalog {
    /// `profile`'s playlists, by title.
    pub async fn playlists(&self, profile: Uuid) -> Result<Vec<Playlist>, CatalogError> {
        let rows = sqlx::query_as!(
            PlaylistRow,
            r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid", title, rule, created, updated
               FROM playlists WHERE profile_id = ?1 ORDER BY lower(title), id"#,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(Playlist::from).collect())
    }

    /// `profile`'s playlist `id`: `None` if there's no such playlist, or
    /// it's another profile's.
    pub async fn playlist(&self, profile: Uuid, id: Uuid) -> Result<Option<Playlist>, CatalogError> {
        read_playlist(self.db.read(), profile, id).await
    }

    /// The profile whose playlist `id` is, if it's there: for its cover,
    /// which apps fetch by its id alone.
    pub async fn playlist_owner(&self, id: Uuid) -> Result<Option<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT profile_id AS "p!: Uuid" FROM playlists WHERE id = ?1"#, id)
            .fetch_optional(self.db.read())
            .await?)
    }

    /// Makes a playlist for `profile`: a smart one with `rule` (checked
    /// first, [`Catalog::check_rule`]), else with `works` in order, each
    /// one `access` sees. Refused for a title another of its playlists has.
    pub async fn add_playlist(
        &self,
        access: &Access,
        profile: Uuid,
        title: &str,
        rule: Option<&SmartRule>,
        works: &[Uuid],
    ) -> Result<Playlist, CatalogError> {
        if works.len() > ADDED_AT_MOST {
            return Err(invalid("works", "catalog.playlists.tooManyEntries"));
        }
        let fit = if rule.is_none() { self.playable(access, works).await? } else { Vec::new() };
        let mut tx = self.db.write().await?;
        let made = self.insert_playlist(&mut tx, profile, title, rule).await?;
        append(&mut tx, &self.context, made.id, &fit).await?;
        tx.commit().await?;
        Ok(made)
    }

    /// Puts a new playlist in for `profile`, with no entries. Refused for a
    /// title another of its playlists has.
    pub(crate) async fn insert_playlist(
        &self,
        tx: &mut Tx,
        profile: Uuid,
        title: &str,
        rule: Option<&SmartRule>,
    ) -> Result<Playlist, CatalogError> {
        let title = clean_title(title)?;
        let now = self.context.now_ms();
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "n!: i64", IFNULL(SUM(title = ?2 COLLATE NOCASE), 0) AS "same!: i64"
               FROM playlists WHERE profile_id = ?1"#,
            profile,
            title
        )
        .fetch_one(&mut **tx)
        .await?;
        if usize::try_from(row.n).unwrap_or(usize::MAX) >= PLAYLISTS_AT_MOST {
            return Err(invalid("title", "catalog.playlists.tooMany"));
        }
        if row.same > 0 {
            return Err(invalid("title", "catalog.playlists.titleTaken"));
        }
        if let Some(rule) = rule {
            names_lists(tx, rule, None).await?;
        }
        let id = self.context.new_id();
        let rule_json = rule.map(|r| r.to_json().to_string());
        let seq = crate::next_seq(tx).await?;
        sqlx::query!(
            "INSERT INTO playlists (id, profile_id, title, rule, created, updated, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            id,
            profile,
            title,
            rule_json,
            now,
            seq
        )
        .execute(&mut **tx)
        .await?;
        Ok(Playlist { id, profile, title, rule: rule.cloned(), unreadable: false, created: now, updated: now })
    }

    /// Renames `profile`'s playlist, or gives it a rule (`Some(None)`
    /// makes a smart one a list again, holding what its rule finds then for
    /// `access`; one that's a list already isn't changed by it). `None` if
    /// there's no such playlist.
    pub async fn change_playlist(
        &self,
        access: &Access,
        profile: Uuid,
        id: Uuid,
        title: Option<&str>,
        rule: Option<Option<&SmartRule>>,
    ) -> Result<Option<Playlist>, CatalogError> {
        let title = title.map(clean_title).transpose()?;
        let made_a_list = matches!(rule, Some(None));
        let Some(mut before) = self.playlist(profile, id).await? else { return Ok(None) };
        let mut found_again = 0;
        let (mut tx, kept) = loop {
            // Made a list, it would hold nothing, and its rule be lost.
            if made_a_list && before.unreadable {
                return Err(CatalogError::RuleUnreadable);
            }
            let found: Vec<Uuid> = if made_a_list && before.rule.is_some() {
                self.playlist_entries(access, &before).await?.into_iter().map(|e| e.work).collect()
            } else {
                Vec::new()
            };
            let mut tx = self.db.write().await?;
            // As it is now, with the write held: what it found is found
            // again should its rule have changed meanwhile.
            let Some(now) = read_playlist(&mut *tx, profile, id).await? else { return Ok(None) };
            let same = (&now.rule, now.unreadable) == (&before.rule, before.unreadable);
            before = now;
            if !made_a_list {
                break (tx, found);
            }
            if same {
                let kept = still_there(&mut tx, access, &found).await?;
                // One gone may be here as another by now (merged into its
                // duplicate): found again, and left out only when titles go
                // each time.
                if found_again == FOUND_AGAIN_AT_MOST || kept.len() == found.len() {
                    break (tx, kept);
                }
                found_again += 1;
            }
        };
        // It's that list already.
        if made_a_list && before.rule.is_none() && title.as_ref().is_none_or(|t| *t == before.title) {
            return Ok(Some(before));
        }
        let now = self.context.now_ms();
        if let Some(title) = &title {
            retitle(&mut tx, profile, id, title).await?;
        }
        match rule {
            Some(Some(rule)) => {
                set_playlist_rule(&mut tx, id, rule).await?;
            }
            Some(None) if before.rule.is_some() => {
                sqlx::query!("UPDATE playlists SET rule = NULL WHERE id = ?1", id).execute(&mut *tx).await?;
                append(&mut tx, &self.context, id, &kept).await?;
            }
            _ => {}
        }
        let seq = crate::next_seq(&mut tx).await?;
        sqlx::query!("UPDATE playlists SET updated = ?2, seq = ?3 WHERE id = ?1", id, now, seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.playlist(profile, id).await
    }

    /// Deletes `profile`'s playlist. Whether it was there.
    pub async fn remove_playlist(&self, profile: Uuid, id: Uuid) -> Result<bool, CatalogError> {
        let mut tx = self.db.write().await?;
        let removed = sqlx::query!("DELETE FROM playlists WHERE id = ?1 AND profile_id = ?2", id, profile)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if removed > 0 {
            crate::next_seq(&mut tx).await?;
        }
        tx.commit().await?;
        Ok(removed > 0)
    }

    /// Adds `works` to the end of `profile`'s playlist (at `at`, from 0,
    /// when it's given), in order, a work already in it added again. Each
    /// must be one `access` sees, of a kind a playlist holds. `None` if
    /// there's no such playlist; refused for a smart one. The entries made.
    pub async fn add_to_playlist(
        &self,
        access: &Access,
        profile: Uuid,
        id: Uuid,
        works: &[Uuid],
        at: Option<usize>,
    ) -> Result<Option<Vec<PlaylistEntry>>, CatalogError> {
        if works.len() > ADDED_AT_MOST {
            return Err(invalid("works", "catalog.playlists.tooManyEntries"));
        }
        let fit = self.playable(access, works).await?;
        let mut tx = self.db.write().await?;
        let Some(rule) = sqlx::query!("SELECT rule FROM playlists WHERE id = ?1 AND profile_id = ?2", id, profile)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(None);
        };
        if rule.rule.is_some() {
            return Err(invalid("works", "catalog.playlists.smart"));
        }
        let made = append(&mut tx, &self.context, id, &fit).await?;
        if let Some(at) = at {
            let mut order = entries_in_order(&mut tx, id).await?;
            let moved: Vec<Uuid> = made.iter().map(|e| e.id).collect();
            order.retain(|e| !moved.contains(e));
            let at = at.min(order.len());
            for (n, entry) in moved.into_iter().enumerate() {
                order.insert(at + n, entry);
            }
            renumber(&mut tx, &order).await?;
        }
        touch(&mut tx, id, self.context.now_ms()).await?;
        tx.commit().await?;
        Ok(Some(made))
    }

    /// Puts `works` in `profile`'s playlist in place of its entries
    /// `replaced` (those it sees), and names it `title` when that's some,
    /// all at once: refused, it's left as it was. `None` if there's no such
    /// playlist; refused for a smart one.
    pub async fn replace_playlist_entries(
        &self,
        access: &Access,
        profile: Uuid,
        id: Uuid,
        replaced: &[Uuid],
        works: &[Uuid],
        title: Option<&str>,
    ) -> Result<Option<Vec<PlaylistEntry>>, CatalogError> {
        if works.len() > ENTRIES_AT_MOST {
            return Err(invalid("works", "catalog.playlists.tooManyEntries"));
        }
        let title = title.map(clean_title).transpose()?;
        let fit = self.playable(access, works).await?;
        let mut tx = self.db.write().await?;
        let Some(rule) = sqlx::query!("SELECT rule FROM playlists WHERE id = ?1 AND profile_id = ?2", id, profile)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(None);
        };
        if rule.rule.is_some() {
            return Err(invalid("works", "catalog.playlists.smart"));
        }
        if let Some(title) = &title {
            retitle(&mut tx, profile, id, title).await?;
        }
        let before = entries_in_order(&mut tx, id).await?;
        let ids = crate::ids_json(replaced);
        sqlx::query!(
            "DELETE FROM playlist_entries WHERE playlist_id = ?1 AND id IN (SELECT unhex(value) FROM json_each(?2))",
            id,
            ids
        )
        .execute(&mut *tx)
        .await?;
        let made = append(&mut tx, &self.context, id, &fit).await?;
        // The new entries take the replaced ones' places, in order, those
        // over after the last of them: entries the caller doesn't see stay
        // where they were among them.
        let replaced: HashSet<&Uuid> = replaced.iter().collect();
        if let Some(last) = before.iter().rposition(|e| replaced.contains(e)) {
            let mut new = made.iter().map(|e| e.id);
            let mut order = Vec::with_capacity(before.len().max(made.len()));
            for (n, entry) in before.iter().enumerate() {
                if replaced.contains(entry) {
                    order.extend(new.next());
                    if n == last {
                        order.extend(new.by_ref());
                    }
                } else {
                    order.push(*entry);
                }
            }
            renumber(&mut tx, &order).await?;
        }
        touch(&mut tx, id, self.context.now_ms()).await?;
        tx.commit().await?;
        Ok(Some(made))
    }

    /// Takes entries out of `profile`'s playlist. `None` if there's no such
    /// playlist. How many were taken out.
    pub async fn remove_from_playlist(
        &self,
        profile: Uuid,
        id: Uuid,
        entries: &[Uuid],
    ) -> Result<Option<usize>, CatalogError> {
        let mut tx = self.db.write().await?;
        let there = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM playlists WHERE id = ?1 AND profile_id = ?2) AS "t!: bool""#,
            id,
            profile
        )
        .fetch_one(&mut *tx)
        .await?;
        if !there {
            return Ok(None);
        }
        let ids = crate::ids_json(entries);
        let removed = sqlx::query!(
            "DELETE FROM playlist_entries WHERE playlist_id = ?1 AND id IN (SELECT unhex(value) FROM json_each(?2))",
            id,
            ids
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        touch(&mut tx, id, self.context.now_ms()).await?;
        tx.commit().await?;
        Ok(Some(usize::try_from(removed).unwrap_or(usize::MAX)))
    }

    /// Moves an entry of `profile`'s playlist to `to`. `None` if there's
    /// no such playlist or entry (or entry to put it after).
    pub async fn move_in_playlist(
        &self,
        profile: Uuid,
        id: Uuid,
        entry: Uuid,
        to: MoveTo,
    ) -> Result<Option<()>, CatalogError> {
        let mut tx = self.db.write().await?;
        let there = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM playlists WHERE id = ?1 AND profile_id = ?2) AS "t!: bool""#,
            id,
            profile
        )
        .fetch_one(&mut *tx)
        .await?;
        if !there {
            return Ok(None);
        }
        let mut order = entries_in_order(&mut tx, id).await?;
        let Some(at) = order.iter().position(|e| *e == entry) else { return Ok(None) };
        order.remove(at);
        let Some(to) = to.place(&order, at, entry) else { return Ok(None) };
        order.insert(to, entry);
        renumber(&mut tx, &order).await?;
        touch(&mut tx, id, self.context.now_ms()).await?;
        tx.commit().await?;
        Ok(Some(()))
    }

    /// All of a profile's playlists by title, each with the works it sees,
    /// in order and with repeats, for counts, running times and covers.
    pub async fn playlists_with_works(
        &self,
        access: &Access,
        profile: Uuid,
    ) -> Result<Vec<(Playlist, Vec<Uuid>)>, CatalogError> {
        let playlists = self.playlists(profile).await?;
        let manual: Vec<_> = playlists.iter().filter(|p| p.rule.is_none()).map(|p| p.id).collect();
        let mut works = self.manual_playlist_works(access, &manual).await?;
        let mut lists = Vec::with_capacity(playlists.len());
        for playlist in playlists {
            let ids = if let Some(rule) = &playlist.rule {
                let found = self.smart_playlist_works(access, profile, rule).await?;
                found.items.into_iter().map(|work| work.id).collect()
            } else {
                works.remove(&playlist.id).unwrap_or_default()
            };
            lists.push((playlist, ids));
        }
        Ok(lists)
    }

    async fn smart_playlist_works(
        &self,
        access: &Access,
        profile: Uuid,
        rule: &SmartRule,
    ) -> Result<RuleFound, CatalogError> {
        self.evaluate_rule(access, profile, rule, RuleScope::Everywhere, 0, ENTRIES_AT_MOST as u32).await
    }

    async fn manual_playlist_works(
        &self,
        access: &Access,
        playlists: &[Uuid],
    ) -> Result<HashMap<Uuid, Vec<Uuid>>, CatalogError> {
        let mut found = HashMap::new();
        if playlists.is_empty() {
            return Ok(found);
        }
        let ids = crate::ids_json(playlists);
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        // Check access once per distinct work. Return one row per playlist
        // so even a long list crosses the SQLite worker boundary just once.
        let mut rows = sqlx::query!(
            r#"WITH lists AS MATERIALIZED (SELECT unhex(value) AS id FROM json_each(?1)),
               visible AS MATERIALIZED (
               SELECT w.id FROM works w
               WHERE w.id IN (SELECT work_id FROM playlist_entries WHERE playlist_id IN (SELECT id FROM lists))
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               )
               SELECT e.playlist_id AS "playlist!: Uuid",
                      json_group_array(hex(e.work_id) ORDER BY e.position, e.id) AS "works!: String"
               FROM playlist_entries e
               WHERE e.playlist_id IN (SELECT id FROM lists) AND e.work_id IN (SELECT id FROM visible)
               GROUP BY e.playlist_id"#,
            ids,
            libraries,
            rules
        )
        .fetch(self.db.read());
        while let Some(row) = rows.try_next().await? {
            found.insert(row.playlist, serde_json::from_str(&row.works).map_err(sqlx::Error::decode)?);
        }
        Ok(found)
    }

    /// The entries of `playlist` that `access` sees, in its order: a smart
    /// one's works as its rule finds them for its profile.
    pub async fn playlist_entries(
        &self,
        access: &Access,
        playlist: &Playlist,
    ) -> Result<Vec<PlaylistEntry>, CatalogError> {
        if let Some(rule) = &playlist.rule {
            let found = self.smart_playlist_works(access, playlist.profile, rule).await?;
            return Ok(found.items.into_iter().map(|w| PlaylistEntry { id: w.id, work: w.id }).collect());
        }
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let rows = sqlx::query!(
            r#"SELECT e.id AS "id!: Uuid", w.id AS "work!: Uuid" FROM playlist_entries e JOIN works w ON w.id = e.work_id
               WHERE e.playlist_id = ?1
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY e.position, e.id"#,
            playlist.id,
            libraries,
            rules
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| PlaylistEntry { id: r.id, work: r.work }).collect())
    }

    /// [`Catalog::playlist_entries`] a page at a time, by keyset
    /// (api.md#listings): at most `limit` after `after`. `None` when
    /// `after` is a place in another kind of playlist.
    pub async fn playlist_entries_after(
        &self,
        access: &Access,
        playlist: &Playlist,
        after: Option<&PlaylistPlace>,
        limit: u32,
    ) -> Result<Option<PlaylistEntries>, CatalogError> {
        let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
        if let Some(rule) = &playlist.rule {
            let after = match after {
                None => None,
                Some(PlaylistPlace::Rule(place)) => Some(place),
                Some(PlaylistPlace::Entry { .. }) => return Ok(None),
            };
            // As many as `playlist_entries` gives: its rule's limit, else
            // the most a playlist holds.
            let page = self
                .evaluate_rule_after(
                    access,
                    playlist.profile,
                    rule,
                    RuleScope::Everywhere,
                    None,
                    after,
                    limit,
                    ENTRIES_AT_MOST as u32,
                )
                .await?;
            return Ok(Some(PlaylistEntries {
                items: page.items.into_iter().map(|w| PlaylistEntry { id: w.id, work: w.id }).collect(),
                total: page.total,
                next: page.next.map(PlaylistPlace::Rule),
            }));
        }
        let (after_position, after_id) = match after {
            None => (None, None),
            Some(PlaylistPlace::Entry { position, id }) => (Some(f64::from_bits(*position)), Some(*id)),
            Some(PlaylistPlace::Rule(_)) => return Ok(None),
        };
        let (libraries, rules) = (access.libraries_json(), access.rules_json());
        let fetched = i64::from(limit) + 1;
        let mut read = self.db.read().begin().await?;
        let rows = sqlx::query!(
            r#"SELECT e.id AS "id!: Uuid", w.id AS "work!: Uuid", e.position AS "position!: f64"
               FROM playlist_entries e JOIN works w ON w.id = e.work_id
               WHERE e.playlist_id = ?1
                 -- After the entry shown last, where it is now (a move renumbers them), else where it was.
                 AND (?4 IS NULL OR (e.position, e.id) > (COALESCE((SELECT a.position FROM playlist_entries a
                                                                     WHERE a.id = ?4 AND a.playlist_id = ?1), ?5), ?4))
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
          FROM copies c WHERE c.work_id = w.id) h WHERE h.here IS NOT NULL))))
               ORDER BY e.position, e.id LIMIT ?6"#,
            playlist.id,
            libraries,
            rules,
            after_id,
            after_position,
            fetched
        )
        .fetch_all(&mut *read)
        .await?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM playlist_entries e JOIN works w ON w.id = e.work_id
               WHERE e.playlist_id = ?1
                 AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                             AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))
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
            playlist.id,
            libraries,
            rules
        )
        .fetch_one(&mut *read)
        .await?;
        let next = rows
            .get(wanted)
            .and(rows.get(wanted.saturating_sub(1)))
            .map(|r| PlaylistPlace::Entry { position: r.position.to_bits(), id: r.id });
        let items = rows.into_iter().take(wanted).map(|r| PlaylistEntry { id: r.id, work: r.work }).collect();
        Ok(Some(PlaylistEntries { items, total, next }))
    }

    /// The playlists of `profile` that hold `work`, by title.
    pub async fn playlists_with(&self, profile: Uuid, work: Uuid) -> Result<Vec<Uuid>, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT p.id AS "id!: Uuid" FROM playlists p JOIN playlist_entries e ON e.playlist_id = p.id
               WHERE p.profile_id = ?1 AND e.work_id = ?2"#,
            profile,
            work
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// `works` that `access` sees and a playlist holds, in the order
    /// given, repeats kept. Refused when one isn't.
    async fn playable(&self, access: &Access, works: &[Uuid]) -> Result<Vec<Uuid>, CatalogError> {
        if works.is_empty() {
            return Ok(Vec::new());
        }
        let found = self.work_summaries(access, works).await?;
        if works.iter().any(|w| found.get(w).is_none_or(|s| !PLAYLIST_KINDS.contains(&s.kind.as_str()))) {
            return Err(invalid("works", "catalog.playlists.notPlayable"));
        }
        Ok(works.to_vec())
    }
}

/// `profile`'s playlist `id` ([`Catalog::playlist`]).
pub(crate) async fn read_playlist(
    db: impl sqlx::SqliteExecutor<'_>,
    profile: Uuid,
    id: Uuid,
) -> Result<Option<Playlist>, CatalogError> {
    let row = sqlx::query_as!(
        PlaylistRow,
        r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid", title, rule, created, updated
               FROM playlists WHERE id = ?1 AND profile_id = ?2"#,
        id,
        profile
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(Playlist::from))
}

/// Those of `works` still in a library `access` sees that a playlist can
/// hold, in the order given, repeats kept.
pub(crate) async fn still_there(tx: &mut Tx, access: &Access, works: &[Uuid]) -> Result<Vec<Uuid>, CatalogError> {
    let (ids, libraries) = (crate::ids_json(works), access.libraries_json());
    let kinds = serde_json::json!(PLAYLIST_KINDS).to_string();
    let there: HashSet<Uuid> = sqlx::query_scalar!(
        r#"SELECT w.id AS "id!: Uuid" FROM works w
           WHERE w.id IN (SELECT unhex(value) FROM json_each(?1)) AND w.kind IN (SELECT value FROM json_each(?3))
             AND EXISTS (SELECT 1 FROM library_works v WHERE v.work_id = w.id
                         AND (?2 IS NULL OR v.library_id IN (SELECT unhex(value) FROM json_each(?2))))"#,
        ids,
        libraries,
        kinds
    )
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    Ok(works.iter().copied().filter(|w| there.contains(w)).collect())
}

/// Names `profile`'s playlist `title`, unless another of its has that name.
async fn retitle(tx: &mut Tx, profile: Uuid, id: Uuid, title: &str) -> Result<(), CatalogError> {
    let same = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM playlists WHERE profile_id = ?1 AND id != ?2
                          AND title = ?3 COLLATE NOCASE) AS "s!: bool""#,
        profile,
        id,
        title
    )
    .fetch_one(&mut **tx)
    .await?;
    if same {
        return Err(invalid("title", "catalog.playlists.titleTaken"));
    }
    sqlx::query!("UPDATE playlists SET title = ?2 WHERE id = ?1", id, title).execute(&mut **tx).await?;
    Ok(())
}

/// Appends `works` to playlist `id`, each its own entry.
pub(crate) async fn append(
    tx: &mut Tx,
    context: &context::Context,
    id: Uuid,
    works: &[Uuid],
) -> Result<Vec<PlaylistEntry>, CatalogError> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let held = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM playlist_entries WHERE playlist_id = ?1"#, id)
        .fetch_one(&mut **tx)
        .await?;
    if usize::try_from(held).unwrap_or(usize::MAX).saturating_add(works.len()) > ENTRIES_AT_MOST {
        return Err(invalid("works", "catalog.playlists.tooManyEntries"));
    }
    let mut last = sqlx::query_scalar!(
        r#"SELECT CAST(IFNULL(MAX(position), 0) AS REAL) AS "p!: f64" FROM playlist_entries WHERE playlist_id = ?1"#,
        id
    )
    .fetch_one(&mut **tx)
    .await?;
    let mut made = Vec::with_capacity(works.len());
    for work in works {
        last += 1.0;
        let entry = context.new_id();
        sqlx::query!(
            "INSERT INTO playlist_entries (id, playlist_id, work_id, position) VALUES (?1, ?2, ?3, ?4)",
            entry,
            id,
            work,
            last
        )
        .execute(&mut **tx)
        .await?;
        made.push(PlaylistEntry { id: entry, work: *work });
    }
    Ok(made)
}

/// Gives playlist `id` a rule, in place of its own or of its titles.
pub(crate) async fn set_playlist_rule(tx: &mut Tx, id: Uuid, rule: &SmartRule) -> Result<(), CatalogError> {
    names_lists(tx, rule, None).await?;
    let rule = rule.to_json().to_string();
    sqlx::query!("UPDATE playlists SET rule = ?2 WHERE id = ?1", id, rule).execute(&mut **tx).await?;
    sqlx::query!("DELETE FROM playlist_entries WHERE playlist_id = ?1", id).execute(&mut **tx).await?;
    Ok(())
}

async fn entries_in_order(tx: &mut Tx, id: Uuid) -> Result<Vec<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT id AS "id!: Uuid" FROM playlist_entries WHERE playlist_id = ?1 ORDER BY position, id"#,
        id
    )
    .fetch_all(&mut **tx)
    .await?)
}

async fn renumber(tx: &mut Tx, order: &[Uuid]) -> Result<(), CatalogError> {
    for (n, entry) in order.iter().enumerate() {
        let position = n as f64 + 1.0;
        sqlx::query!("UPDATE playlist_entries SET position = ?2 WHERE id = ?1", entry, position)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub(crate) async fn touch(tx: &mut Tx, id: Uuid, now: i64) -> Result<(), CatalogError> {
    let seq = crate::next_seq(tx).await?;
    sqlx::query!("UPDATE playlists SET updated = ?2, seq = ?3 WHERE id = ?1", id, now, seq).execute(&mut **tx).await?;
    Ok(())
}
