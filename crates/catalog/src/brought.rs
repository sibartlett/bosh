//! What moving in from Plex asks of the catalog (moving-in.md): finding a
//! Plex title among the works, by one of its files or by a provider's id,
//! and bringing each person's watch state, resume points and ratings onto
//! the works found, without taking anything away (moving-in.md#moving-in-again):
//! a work watched here stays watched, a resume point further on or newer
//! than Plex's stays, a rating given here stays. And each person's plays, as
//! History keeps them, each once however often the move is made.

use uuid::Uuid;

use crate::watched::next_seq;
use crate::{Catalog, CatalogError, DataField, PeopleChange, RATING_LEAST, RATING_MOST, TIMES_AT_MOST};

/// A work found for a Plex title, with the copy it was found by (for a
/// resume point to go to) and that copy's duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundWork {
    pub work: Uuid,
    pub copy: Option<Uuid>,
    pub duration: Option<i64>,
}

/// One person's data on a work, from Plex, to bring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brought {
    pub work: Uuid,
    /// The copy the title was found by: a resume point goes to it, and all
    /// of it to that copy's work if `work` was merged into another.
    pub copy: Option<Uuid>,
    /// Times watched on Plex; 0 for not watched.
    pub views: i64,
    /// When last watched, or played (milliseconds since 1970).
    pub last_viewed: Option<i64>,
    /// A resume point (milliseconds), past the start.
    pub position: Option<i64>,
    /// The rating, 1 to 10; none for none.
    pub rating: Option<i64>,
}

/// What [`Catalog::bring`] brought: each counts the titles whose data came
/// from Plex (found here already so counts too, as it stays). Two of Plex's
/// that are one work here count as two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BroughtCounts {
    pub watched: u64,
    pub resume_points: u64,
    pub ratings: u64,
}

/// The works [`Catalog::bring`] changed, each with its number and what of
/// it changed, for [`Catalog::tell_brought`].
#[derive(Debug)]
#[must_use = "a change committed is sent with `tell_brought`"]
pub struct BroughtChanges {
    profile: Uuid,
    works: Vec<(Uuid, i64, Vec<DataField>)>,
}

/// One of a person's plays on Plex, to bring into History.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroughtPlay {
    /// What names it on Plex, `<machine>:<history id>`: a play brought
    /// once isn't brought again.
    pub plex_play: String,
    pub work: Uuid,
    /// The copy the title was found by: it plays as long as that, and is of
    /// its work if `work` was merged into another.
    pub copy: Option<Uuid>,
    /// The library the title went into, where the copy says none.
    pub library: Option<Uuid>,
    /// When it was watched (milliseconds since 1970): it ended then.
    pub at: i64,
    /// The device, as Plex named it; empty where it didn't.
    pub device: String,
}

impl BroughtCounts {
    pub fn add(&mut self, other: Self) {
        self.watched += other.watched;
        self.resume_points += other.resume_points;
        self.ratings += other.ratings;
    }
}

/// The work a title found as `work`, by `copy`, is now: `work`, or if that
/// was merged into its duplicate since, the one its copy went to. `None`
/// when it's gone. The collections and playlists a move brings follow
/// titles the same way (`Store::found_titles` in `moving-in`).
async fn work_now(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    work: Uuid,
    copy: Option<Uuid>,
) -> Result<Option<Uuid>, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT IFNULL((SELECT id FROM works WHERE id = ?1), (SELECT work_id FROM copies WHERE id = ?2))
           AS "id?: Uuid""#,
        work,
        copy
    )
    .fetch_one(&mut **tx)
    .await?)
}

impl Catalog {
    /// The work a file is in: the file at `path` in `location` (relative to
    /// its root) with `size` bytes, still there, and the copy it plays in.
    pub async fn work_of_file(&self, location: Uuid, path: &str, size: i64) -> Result<Option<FoundWork>, CatalogError> {
        let row = sqlx::query!(
            r#"SELECT c.work_id AS "work!: Uuid", c.id AS "copy!: Uuid", c.duration
               FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               WHERE f.location_id = ?1 AND f.path = ?2 AND f.size = ?3 AND f.missing_since IS NULL
               ORDER BY p.position LIMIT 1"#,
            location,
            path,
            size
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(row.map(|r| FoundWork { work: r.work, copy: Some(r.copy), duration: r.duration }))
    }

    /// The files in `location` with `size` bytes, still there, by their
    /// paths (relative to its root), with the work and copy each is in: at
    /// most 50, for a file whose path's case or form differs from the one
    /// asked ([`Catalog::work_of_file`]).
    pub async fn works_of_size(&self, location: Uuid, size: i64) -> Result<Vec<(String, FoundWork)>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT f.path, c.work_id AS "work!: Uuid", c.id AS "copy!: Uuid", c.duration
               FROM files f JOIN copy_parts p ON p.file_id = f.id JOIN copies c ON c.id = p.copy_id
               WHERE f.location_id = ?1 AND f.size = ?2 AND f.missing_since IS NULL
               ORDER BY f.id, p.position LIMIT 50"#,
            location,
            size
        )
        .fetch_all(self.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.path, FoundWork { work: r.work, copy: Some(r.copy), duration: r.duration }))
            .collect())
    }

    /// The work of `kind` with `provider`'s id `value` (catalog.md#identity-and-ids),
    /// with its newest copy.
    pub async fn work_by_id(&self, kind: &str, provider: &str, value: &str) -> Result<Option<FoundWork>, CatalogError> {
        match self.work_by_provider_id(kind, provider, value).await? {
            Some(work) => self.with_copy(work).await.map(Some),
            None => Ok(None),
        }
    }

    /// `show`'s episode `episode` of season `season`, in its aired order,
    /// with its newest copy.
    pub async fn episode_of(&self, show: Uuid, season: i64, episode: i64) -> Result<Option<FoundWork>, CatalogError> {
        let work = sqlx::query_scalar!(
            r#"SELECT e.id AS "id!: Uuid" FROM works s JOIN works e ON e.parent_id = s.id
               WHERE s.parent_id = ?1 AND s.kind = 'season' AND s."index" = ?2
                 AND e.kind = 'episode' AND e."index" = ?3
               LIMIT 1"#,
            show,
            season,
            episode
        )
        .fetch_optional(self.db.read())
        .await?;
        match work {
            Some(work) => self.with_copy(work).await.map(Some),
            None => Ok(None),
        }
    }

    async fn with_copy(&self, work: Uuid) -> Result<FoundWork, CatalogError> {
        let copy = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", duration FROM copies WHERE work_id = ?1 ORDER BY added DESC LIMIT 1"#,
            work
        )
        .fetch_optional(self.db.read())
        .await?;
        Ok(FoundWork { work, copy: copy.as_ref().map(|c| c.id), duration: copy.and_then(|c| c.duration) })
    }

    /// Brings `items`, one person's data from Plex, to `profile`, in one
    /// change: watched where Plex says (a work watched here stays as it
    /// is), a resume point where there's none further on or newer here, a
    /// rating where there's none here. That of a work merged into another
    /// since it was found goes to that one, after any of `items` found as
    /// it, so its own comes first. Works gone meanwhile are left out.
    /// The caller records them as brought in the same transaction, then
    /// sends what changed ([`Catalog::tell_brought`]).
    pub async fn bring(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        profile: Uuid,
        items: &[Brought],
    ) -> Result<(BroughtCounts, BroughtChanges), CatalogError> {
        let now = self.context.now_ms();
        let mut counts = BroughtCounts::default();
        let mut changes = Vec::new();
        let mut now_as = Vec::with_capacity(items.len());
        for item in items {
            if let Some(work) = work_now(tx, item.work, item.copy).await? {
                now_as.push((work, item));
            }
        }
        now_as.sort_by_key(|(work, item)| *work != item.work);
        for (work, item) in now_as {
            let here = sqlx::query!(
                r#"SELECT watched AS "watched!: bool", times_watched, last_watched, rating FROM work_states
                   WHERE profile_id = ?1 AND work_id = ?2"#,
                profile,
                work
            )
            .fetch_optional(&mut **tx)
            .await?;
            let (watched_here, rating_here) = here.as_ref().map_or((false, None), |r| (r.watched, r.rating));
            let mut fields = Vec::new();
            let last_viewed = item.last_viewed.map(|at| at.clamp(0, now));
            // A resume point on a work watched on Plex is a rewatch, played
            // after the watch: its mark is dated just before it.
            let rewatching = item.views > 0 && item.position.is_some();
            // As a resume point is kept (played.rs): one on a work watched,
            // here or on Plex, is a rewatch.
            let rewatch = (item.views > 0 || watched_here) && item.position.is_some();
            let mut seq = None;
            if item.views > 0 {
                counts.watched += 1;
                if !watched_here {
                    let at = last_viewed.unwrap_or(now);
                    let at = if rewatching { at.saturating_sub(1) } else { at };
                    let times = item.views.clamp(1, TIMES_AT_MOST);
                    let s = next_seq(tx, profile).await?;
                    seq = Some(s);
                    sqlx::query!(
                        "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
                         VALUES (?1, ?2, 1, ?3, ?4, ?5)
                         ON CONFLICT (profile_id, work_id) DO UPDATE SET
                             watched = 1, times_watched = MAX(times_watched, excluded.times_watched),
                             last_watched = excluded.last_watched, seq = excluded.seq",
                        profile,
                        work,
                        times,
                        at,
                        s
                    )
                    .execute(&mut **tx)
                    .await?;
                    fields.push(DataField::Watched);
                }
            }
            if let Some(position) = item.position.filter(|p| *p > 0) {
                counts.resume_points += 1;
                let (edition, duration) = match item.copy {
                    Some(copy) => sqlx::query!(
                        r#"SELECT edition_key AS "edition!: String", duration FROM copies WHERE id = ?1"#,
                        copy
                    )
                    .fetch_optional(&mut **tx)
                    .await?
                    .map_or((String::new(), None), |r| (r.edition, r.duration)),
                    None => (String::new(), None),
                };
                let updated = last_viewed.unwrap_or(now);
                let stays = sqlx::query_scalar!(
                    r#"SELECT EXISTS (SELECT 1 FROM progress WHERE profile_id = ?1 AND work_id = ?2
                         AND edition_key = ?3 AND (position >= ?4 OR updated > ?5)) AS "x!: bool""#,
                    profile,
                    work,
                    edition,
                    position,
                    updated
                )
                .fetch_one(&mut **tx)
                .await?;
                if !stays {
                    let s = match seq {
                        Some(s) => s,
                        None => {
                            let s = next_seq(tx, profile).await?;
                            seq = Some(s);
                            s
                        }
                    };
                    sqlx::query!(
                        "INSERT INTO progress (profile_id, work_id, edition_key, position, copy_id, duration,
                             rewatch, updated, seq)
                         VALUES (?1, ?2, ?3, ?4, (SELECT id FROM copies WHERE id = ?5), ?6, ?7, ?8, ?9)
                         ON CONFLICT (profile_id, work_id, edition_key) DO UPDATE SET
                             position = excluded.position, copy_id = excluded.copy_id,
                             duration = excluded.duration, rewatch = excluded.rewatch,
                             updated = excluded.updated, seq = excluded.seq",
                        profile,
                        work,
                        edition,
                        position,
                        item.copy,
                        duration,
                        rewatch,
                        updated,
                        s
                    )
                    .execute(&mut **tx)
                    .await?;
                    fields.push(DataField::Progress);
                }
            }
            if let Some(rating) = item.rating.filter(|r| (RATING_LEAST..=RATING_MOST).contains(r)) {
                counts.ratings += 1;
                if rating_here.is_none() {
                    let s = match seq {
                        Some(s) => s,
                        None => {
                            let s = next_seq(tx, profile).await?;
                            seq = Some(s);
                            s
                        }
                    };
                    sqlx::query!(
                        "INSERT INTO work_states (profile_id, work_id, rating, rated, seq) VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT (profile_id, work_id) DO UPDATE
                         SET rating = excluded.rating, rated = excluded.rated, seq = excluded.seq",
                        profile,
                        work,
                        rating,
                        now,
                        s
                    )
                    .execute(&mut **tx)
                    .await?;
                    fields.push(DataField::Rating);
                }
            }
            if let Some(seq) = seq {
                changes.push((work, seq, fields));
            }
        }
        Ok((counts, BroughtChanges { profile, works: changes }))
    }

    /// Sends what [`Catalog::bring`] changed to [`Catalog::people_changes`],
    /// once it's committed: a few messages, in order, so a long list brought
    /// doesn't overrun what a receiver keeps.
    pub fn tell_brought(&self, changes: BroughtChanges) {
        for change in PeopleChange::chunked(changes.profile, changes.works) {
            self.changed(change);
        }
    }

    /// Brings a person's plays into History, each a finished play of its
    /// copy's length ending when Plex says it was watched, on the device
    /// Plex named, played with Plex. A play brought to this profile before
    /// (by its Plex name) stays as it is, one whose work was merged into
    /// another meanwhile is that one's, and one whose work, or the profile,
    /// is gone is left out. How many of them are in History now.
    pub async fn bring_plays(&self, profile: Uuid, plays: &[BroughtPlay]) -> Result<u64, CatalogError> {
        let now = self.context.now_ms();
        let mut there = 0u64;
        let mut tx = self.db.write().await?;
        for play in plays {
            let work = work_now(&mut tx, play.work, play.copy).await?;
            let id = self.context.new_id();
            let at = play.at.clamp(0, now);
            let device: String = play.device.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
            let device = device.split_whitespace().collect::<Vec<_>>().join(" ");
            let added = sqlx::query!(
                r#"INSERT OR IGNORE INTO history (id, profile_id, work_id, copy_id, device, device_kind, app, app_version,
                                                  library_id, started, played, position, finished, method, duration,
                                                  ended, updated, plex_play)
                   SELECT ?1, ?2, ?3, c.id, ?4, 'plex', 'Plex', '',
                          COALESCE((SELECT l.library_id FROM copy_parts p JOIN files f ON f.id = p.file_id
                                      JOIN locations l ON l.id = f.location_id
                                    WHERE p.copy_id = c.id ORDER BY p.position LIMIT 1),
                                   (SELECT id FROM libraries WHERE id = ?5)),
                          MAX(?6 - IFNULL(c.duration, 0), 0), IFNULL(c.duration, 0), NULL, 1, 'direct', c.duration,
                          ?6, ?7, ?8
                   FROM (SELECT 1) LEFT JOIN copies c ON c.id = ?9
                   WHERE EXISTS (SELECT 1 FROM works WHERE id = ?3)
                     AND EXISTS (SELECT 1 FROM profiles WHERE id = ?2)"#,
                id,
                profile,
                work,
                device,
                play.library,
                at,
                now,
                play.plex_play,
                play.copy
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if added > 0 {
                there += 1;
                continue;
            }
            let before = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM history WHERE plex_play = ?1 AND profile_id = ?2) AS "x!: bool""#,
                play.plex_play,
                profile
            )
            .fetch_one(&mut *tx)
            .await?;
            there += u64::from(before);
        }
        tx.commit().await?;
        Ok(there)
    }
}
