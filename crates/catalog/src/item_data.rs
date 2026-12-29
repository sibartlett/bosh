//! Item data that apps may write directly (jellyfin.md#watch-state).
//! Read and change it in one transaction, so even concurrent dated
//! marks each count a play.

use uuid::Uuid;

use crate::watched::next_seq;
use crate::{
    Catalog, CatalogError, CopyToPlay, DataField, PeopleChange, PeopleData, RATING_LEAST, RATING_MOST, TIMES_AT_MOST,
};

const TICKS_PER_MS: i64 = 10_000;

/// A date is in 100 ns ticks since the Unix epoch, a position from the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemPlay {
    pub count: i32,
    pub date_ticks: Option<i64>,
    pub position_ticks: i64,
}

impl PeopleData {
    /// Includes favorites outside My List, such as episodes.
    pub fn is_favorite(&self) -> bool {
        self.listed.is_some() || self.item_favorite
    }

    /// The rating an app reads, including fractional stars.
    pub fn exact_rating(&self) -> Option<f64> {
        self.item_rating.or_else(|| self.rating.map(|v| v as f64))
    }

    /// The exact values while they apply, otherwise the last native play.
    pub fn play(&self) -> ItemPlay {
        self.item_play.unwrap_or_else(|| ItemPlay {
            count: self.times_watched as i32,
            date_ticks: self.last_played().map(|at| at.saturating_mul(TICKS_PER_MS)),
            position_ticks: self.resume.map_or(0, |p| p.position.saturating_mul(TICKS_PER_MS)),
        })
    }
}

/// Only the fields supplied change. A rating can also be cleared.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ItemPatch {
    pub played: Option<bool>,
    pub count: Option<i32>,
    pub date_ticks: Option<i64>,
    pub position_ticks: Option<i64>,
    pub favorite: Option<bool>,
    pub rating: Option<Option<f64>>,
}

#[derive(Debug, Clone, Copy)]
pub enum ItemUpdate {
    Played(Option<i64>),
    Unplayed,
    Patch(ItemPatch),
}

impl ItemUpdate {
    fn apply(self, was: &PeopleData, now: i64) -> (bool, ItemPlay) {
        let mut play = was.play();
        let watched = match self {
            Self::Played(date) => {
                if date.is_some() {
                    play.count = play.count.wrapping_add(1);
                }
                play.count = play.count.max(1);
                play.date_ticks = date.or(play.date_ticks).or(Some(now * TICKS_PER_MS));
                play.position_ticks = 0;
                true
            }
            Self::Unplayed => return (false, ItemPlay::default()),
            Self::Patch(patch) => {
                play.count = patch.count.unwrap_or(play.count);
                play.date_ticks = patch.date_ticks.or(play.date_ticks);
                play.position_ticks = patch.position_ticks.unwrap_or(play.position_ticks);
                patch.played.unwrap_or(was.watched)
            }
        };
        (watched, play)
    }
}

impl Catalog {
    /// The same score as PeopleData::exact_rating, including zero.
    pub async fn item_ratings(&self, access: &crate::Access, profile: Uuid) -> Result<Vec<(Uuid, f64)>, CatalogError> {
        let rows = sqlx::query!(
            r#"SELECT work_id AS "id!: Uuid", CAST(COALESCE(item_rating, rating) AS REAL) AS "score!: f64"
               FROM work_states WHERE profile_id = ?1 AND (item_rating IS NOT NULL OR rating IS NOT NULL)
               ORDER BY work_id"#,
            profile
        )
        .fetch_all(self.db.read())
        .await?;
        let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
        let visible = self.sees_all(access, &ids).await?;
        Ok(rows.into_iter().filter(|r| visible.contains(&r.id)).map(|r| (r.id, r.score)).collect())
    }

    /// Update the visible items selected by the caller. Only a direct
    /// position write needs a copy for the native resume point.
    pub async fn update_item_data(
        &self,
        profile: Uuid,
        works: &[Uuid],
        update: ItemUpdate,
        copy: Option<&CopyToPlay>,
    ) -> Result<(), CatalogError> {
        if works.is_empty() || matches!(update, ItemUpdate::Patch(p) if p == ItemPatch::default()) {
            return Ok(());
        }
        let mut tx = self.db.write().await?;
        let now = self.context.now_ms();
        let mut data = Self::read_people_data(&mut tx, profile, works).await?;
        let (patch, clear) = match update {
            ItemUpdate::Patch(patch) => (patch, patch.position_ticks.is_some_and(|ticks| ticks < TICKS_PER_MS)),
            _ => (ItemPatch::default(), true),
        };
        let mut changes = Vec::new();
        for &work in works {
            let was = data.remove(&work).unwrap_or_default();
            let (watched, play) = update.apply(&was, now);
            let playback = watched != was.watched || play != was.play() || (clear && was.held.is_some());
            let favorite = patch.favorite.filter(|&f| f != was.is_favorite());
            let rating = patch.rating.filter(|&r| r != was.exact_rating());
            if !playback && favorite.is_none() && rating.is_none() {
                continue;
            }
            let mut fields = Vec::new();
            let seq = next_seq(&mut tx, profile).await?;
            sqlx::query!(
                "INSERT INTO work_states (profile_id, work_id, seq) VALUES (?1, ?2, ?3)
                 ON CONFLICT (profile_id, work_id) DO UPDATE SET seq = excluded.seq",
                profile,
                work,
                seq
            )
            .execute(&mut *tx)
            .await?;
            if playback {
                // Keep native dates safe for sorting and a simultaneous
                // resume point later than the mark, even for future dates.
                let position = play.position_ticks / TICKS_PER_MS;
                let date = play.date_ticks.map(|d| d.div_euclid(TICKS_PER_MS)).unwrap_or(now).clamp(0, now);
                let last = watched.then_some(date.min(now - i64::from(position > 0)));
                let count = i64::from(play.count).clamp(0, TIMES_AT_MOST);
                sqlx::query!(
                    "UPDATE work_states SET watched = ?3, times_watched = ?4, last_watched = ?5
                     WHERE profile_id = ?1 AND work_id = ?2",
                    profile,
                    work,
                    watched,
                    count,
                    last
                )
                .execute(&mut *tx)
                .await?;
                if clear && (was.resume.is_some() || was.held.is_some()) {
                    sqlx::query!("DELETE FROM progress WHERE profile_id = ?1 AND work_id = ?2", profile, work)
                        .execute(&mut *tx)
                        .await?;
                } else if position > 0 {
                    let at = last.map_or(date, |at| (at + 1).max(date));
                    if let Some(copy) = copy {
                        sqlx::query!(
                            "INSERT INTO progress (profile_id, work_id, edition_key, position, copy_id, duration, rewatch, updated, seq)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                             ON CONFLICT (profile_id, work_id, edition_key) DO UPDATE SET position = excluded.position,
                             copy_id = excluded.copy_id, duration = excluded.duration, rewatch = excluded.rewatch,
                             updated = excluded.updated, seq = excluded.seq",
                            profile, work, copy.edition_key, position, copy.id, copy.duration, watched, at, seq
                        ).execute(&mut *tx).await?;
                    } else if let Some(resume) = was.resume {
                        sqlx::query!(
                            "UPDATE progress SET updated = ?3, rewatch = ?4, seq = ?5
                             WHERE profile_id = ?1 AND work_id = ?2 AND updated = ?6",
                            profile,
                            work,
                            at,
                            watched,
                            seq,
                            resume.updated
                        )
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                sqlx::query!(
                    "UPDATE work_states SET item_play_count = ?3, item_date_ticks = ?4, item_position_ticks = ?5
                     WHERE profile_id = ?1 AND work_id = ?2",
                    profile,
                    work,
                    play.count,
                    play.date_ticks,
                    play.position_ticks
                )
                .execute(&mut *tx)
                .await?;
                fields.extend([DataField::Watched, DataField::Progress]);
            }
            if let Some(favorite) = favorite {
                let row = sqlx::query!(
                    r#"SELECT kind, parent_id IS NOT NULL AS "parent!: bool" FROM works WHERE id = ?1"#,
                    work
                )
                .fetch_one(&mut *tx)
                .await?;
                let listable = crate::my_list::listable(&row.kind, row.parent);
                let listed = (favorite && listable).then_some(was.listed.unwrap_or(now));
                let other = favorite && !listable;
                sqlx::query!(
                    "UPDATE work_states SET listed = ?3, item_favorite = ?4 WHERE profile_id = ?1 AND work_id = ?2",
                    profile,
                    work,
                    listed,
                    other
                )
                .execute(&mut *tx)
                .await?;
                fields.push(DataField::Listed);
            }
            if let Some(rating) = rating {
                let native = rating.map(|r| (r.round() as i64).clamp(RATING_LEAST, RATING_MOST));
                let rated = native.map(|_| now);
                sqlx::query!(
                    "UPDATE work_states SET rating = ?3, rated = ?4 WHERE profile_id = ?1 AND work_id = ?2",
                    profile,
                    work,
                    native,
                    rated
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query!(
                    "UPDATE work_states SET item_rating = ?3 WHERE profile_id = ?1 AND work_id = ?2",
                    profile,
                    work,
                    rating
                )
                .execute(&mut *tx)
                .await?;
                fields.push(DataField::Rating);
            }
            changes.push((work, seq, fields));
        }
        tx.commit().await?;
        for change in PeopleChange::chunked(profile, changes) {
            self.changed(change);
        }
        Ok(())
    }
}
