//! What moving in from Plex asks of the catalog (moving-in.md): finding a
//! Plex title among the works, by one of its files or by a provider's id,
//! and bringing each person's watch state, resume points and ratings onto
//! the works found, without taking anything away (moving-in.md#moving-in-again):
//! a work watched here stays watched, a resume point further on than
//! Plex's stays, a rating given here stays.

use uuid::Uuid;

use crate::watched::next_seq;
use crate::{Catalog, CatalogError, DataField, PeopleChange, RATING_LEAST, RATING_MOST, TIMES_AT_MOST, now_ms};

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
    /// The copy the title was found by: a resume point goes to it.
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

/// What [`Catalog::bring`] brought: each counts the works whose data came
/// from Plex (found here already so counts too, as it stays).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BroughtCounts {
    pub watched: u64,
    pub resume_points: u64,
    pub ratings: u64,
}

impl BroughtCounts {
    pub fn add(&mut self, other: Self) {
        self.watched += other.watched;
        self.resume_points += other.resume_points;
        self.ratings += other.ratings;
    }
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

    /// Whether a file at `path` in `location` has `size` bytes, as the
    /// catalog knows it (a scan found it).
    pub async fn has_file(&self, location: Uuid, path: &str, size: i64) -> Result<bool, CatalogError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM files WHERE location_id = ?1 AND path = ?2 AND size = ?3)
               AS "x!: bool""#,
            location,
            path,
            size
        )
        .fetch_one(self.db.read())
        .await?)
    }

    /// The work of `kind` with `provider`'s id `value` (catalog.md#identity-and-ids),
    /// with its newest copy.
    pub async fn work_by_id(&self, kind: &str, provider: &str, value: &str) -> Result<Option<FoundWork>, CatalogError> {
        let work = sqlx::query_scalar!(
            r#"SELECT work_id AS "work!: Uuid" FROM work_ids WHERE provider = ?1 AND kind = ?2 AND value = ?3"#,
            provider,
            kind,
            value
        )
        .fetch_optional(self.db.read())
        .await?;
        match work {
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
    /// is), a resume point where there's none further on here, a rating
    /// where there's none here. Works gone meanwhile are left out. Each
    /// change takes the profile's next number and goes out to
    /// [`Catalog::people_changes`].
    pub async fn bring(&self, profile: Uuid, items: &[Brought]) -> Result<BroughtCounts, CatalogError> {
        let now = now_ms(&self.context);
        let mut counts = BroughtCounts::default();
        let mut changes = Vec::new();
        let mut tx = self.db.write().await?;
        for item in items {
            let exists =
                sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM works WHERE id = ?1) AS "x!: bool""#, item.work)
                    .fetch_one(&mut *tx)
                    .await?;
            if !exists {
                continue;
            }
            let here = sqlx::query!(
                r#"SELECT watched AS "watched!: bool", times_watched, last_watched, rating FROM work_states
                   WHERE profile_id = ?1 AND work_id = ?2"#,
                profile,
                item.work
            )
            .fetch_optional(&mut *tx)
            .await?;
            let (watched_here, rating_here) = here.as_ref().map_or((false, None), |r| (r.watched, r.rating));
            let mut fields = Vec::new();
            let last_viewed = item.last_viewed.map(|at| at.clamp(0, now));
            // A resume point on a work watched on Plex is a rewatch, played
            // after the watch: its mark is dated just before it.
            let rewatching = item.views > 0 && item.position.is_some();
            let mut seq = None;
            if item.views > 0 {
                counts.watched += 1;
                if !watched_here {
                    let at = last_viewed.unwrap_or(now);
                    let at = if rewatching { at.saturating_sub(1) } else { at };
                    let times = item.views.clamp(1, TIMES_AT_MOST);
                    let s = next_seq(&mut tx, profile).await?;
                    seq = Some(s);
                    sqlx::query!(
                        "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
                         VALUES (?1, ?2, 1, ?3, ?4, ?5)
                         ON CONFLICT (profile_id, work_id) DO UPDATE SET
                             watched = 1, times_watched = MAX(times_watched, excluded.times_watched),
                             last_watched = excluded.last_watched, seq = excluded.seq",
                        profile,
                        item.work,
                        times,
                        at,
                        s
                    )
                    .execute(&mut *tx)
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
                    .fetch_optional(&mut *tx)
                    .await?
                    .map_or((String::new(), None), |r| (r.edition, r.duration)),
                    None => (String::new(), None),
                };
                let further = sqlx::query_scalar!(
                    r#"SELECT EXISTS (SELECT 1 FROM progress WHERE profile_id = ?1 AND work_id = ?2
                         AND edition_key = ?3 AND position >= ?4) AS "x!: bool""#,
                    profile,
                    item.work,
                    edition,
                    position
                )
                .fetch_one(&mut *tx)
                .await?;
                if !further {
                    let s = match seq {
                        Some(s) => s,
                        None => {
                            let s = next_seq(&mut tx, profile).await?;
                            seq = Some(s);
                            s
                        }
                    };
                    let updated = last_viewed.unwrap_or(now);
                    sqlx::query!(
                        "INSERT INTO progress (profile_id, work_id, edition_key, position, copy_id, duration,
                             rewatch, updated, seq)
                         VALUES (?1, ?2, ?3, ?4, (SELECT id FROM copies WHERE id = ?5), ?6, ?7, ?8, ?9)
                         ON CONFLICT (profile_id, work_id, edition_key) DO UPDATE SET
                             position = excluded.position, copy_id = excluded.copy_id,
                             duration = excluded.duration, rewatch = excluded.rewatch,
                             updated = excluded.updated, seq = excluded.seq",
                        profile,
                        item.work,
                        edition,
                        position,
                        item.copy,
                        duration,
                        rewatching,
                        updated,
                        s
                    )
                    .execute(&mut *tx)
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
                            let s = next_seq(&mut tx, profile).await?;
                            seq = Some(s);
                            s
                        }
                    };
                    sqlx::query!(
                        "INSERT INTO work_states (profile_id, work_id, rating, rated, seq) VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT (profile_id, work_id) DO UPDATE
                         SET rating = excluded.rating, rated = excluded.rated, seq = excluded.seq",
                        profile,
                        item.work,
                        rating,
                        now,
                        s
                    )
                    .execute(&mut *tx)
                    .await?;
                    fields.push(DataField::Rating);
                }
            }
            if let Some(seq) = seq {
                changes.push(PeopleChange { profile, work: item.work, seq, fields });
            }
        }
        tx.commit().await?;
        for change in changes {
            self.changed(change);
        }
        Ok(counts)
    }
}
