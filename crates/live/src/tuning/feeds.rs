//! What tuning reads and writes of the lineup: a channel and its feeds in
//! the order a feed is chosen, the program on now, and feeds that didn't
//! play, offline until they do.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use live_api::{FeedId, Quality};
use uuid::Uuid;

use crate::{Live, LiveError};

/// A channel, as tuning knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    pub id: Uuid,
    pub name: String,
    pub number: Option<String>,
    pub group: Option<Uuid>,
    pub shown: bool,
}

/// One of a channel's feeds, with what choosing among them needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedRow {
    pub provider: Uuid,
    pub feed: FeedId,
    pub name: String,
    pub quality: Option<Quality>,
    /// Offline: its account lapsed, it didn't play when last tuned, or its
    /// lineup came back empty.
    pub offline: bool,
    /// It didn't play when last tuned.
    pub unplayable: bool,
    /// Offline but for not playing: its account lapsed, or its lineup came
    /// back empty. One that only didn't play is tried again, by a tuner or
    /// in the background.
    pub withdrawn: bool,
    /// Its provider's place in the administrators' order.
    pub position: i64,
    /// Connections set by hand; `None` for the provider's own.
    pub limit: Option<i64>,
    pub reserve: i64,
}

/// The program on a channel now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Now {
    pub title: String,
    pub subtitle: Option<String>,
    /// In ms since 1970.
    pub start: i64,
    pub stop: i64,
}

/// The longest a channel's program is held before its guide is read
/// again: what changes it unseen (a guide removed) shows within this.
const HELD_FOR_MS: i64 = 60_000;
/// Channels whose program is held at most: past that, they're all forgotten.
const HELD_AT_MOST: usize = 4096;

/// The program on each channel as last read, so Activity and players asking
/// every few seconds don't each read the guide: held from when it was read
/// until it ends or the next program starts, a minute at most, and
/// forgotten by each rebuild of the channels and each write of a guide's
/// programs.
#[derive(Default)]
pub(crate) struct OnAir {
    held: Mutex<HashMap<Uuid, Held>>,
    /// Raised by each forgetting, so a read begun before one isn't kept.
    generation: AtomicU64,
}

struct Held {
    /// The moments (ms since 1970) it holds for: `from..until`.
    from: i64,
    until: i64,
    now: Option<Now>,
}

impl OnAir {
    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, channel: Uuid, at: i64) -> Option<Option<Now>> {
        self.held().get(&channel).filter(|h| (h.from..h.until).contains(&at)).map(|h| h.now.clone())
    }

    /// Keeps what was read when the generation was `read`, unless the
    /// programs or channels changed since.
    fn keep(&self, read: u64, channel: Uuid, held: Held) {
        let mut all = self.held();
        if self.generation.load(Ordering::SeqCst) != read {
            return;
        }
        if all.len() >= HELD_AT_MOST && !all.contains_key(&channel) {
            all.clear();
        }
        all.insert(channel, held);
    }

    /// Forgets every program held: the channels or a guide changed.
    pub(crate) fn forget(&self) {
        let mut all = self.held();
        self.generation.fetch_add(1, Ordering::SeqCst);
        all.clear();
    }
}

impl Live {
    /// Channel `id`, if there is one.
    pub(crate) async fn channel_row(&self, id: Uuid) -> Result<Option<ChannelRow>, LiveError> {
        let row = sqlx::query!(
            r#"SELECT id AS "id: Uuid", name, number, group_id AS "group_id: Uuid", shown
               FROM live_channels WHERE id = ?1"#,
            id
        )
        .fetch_optional(self.0.db.read())
        .await?;
        Ok(row.map(|r| ChannelRow { id: r.id, name: r.name, number: r.number, group: r.group_id, shown: r.shown != 0 }))
    }

    /// Channel `id`'s feeds that are listed now, in the providers' order,
    /// then each provider's.
    pub(crate) async fn feeds_of(&self, id: Uuid) -> Result<Vec<FeedRow>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT f.provider AS "provider: Uuid", f.feed_id, f.name, f.quality, f.offline_since,
                      f.unplayable_since, p.subscription, p.position, p.connection_limit, p.reserve, p.choosing,
                      (COALESCE(s.left_out, 0) = 1 AND c.set_group IS NULL) AS "left_out!: bool"
               FROM live_feeds f JOIN live_providers p ON p.connection_id = f.provider
               JOIN live_channels c ON c.id = f.channel_id
               LEFT JOIN live_group_sources s ON s.provider = f.provider AND s.source_name = f.source_group
               WHERE f.channel_id = ?1 AND f.divider = 0 AND f.missing_since IS NULL
               ORDER BY p.position, f.position"#,
            id
        )
        .fetch_all(self.0.db.read())
        .await?;
        Ok(rows
            .into_iter()
            // Not a provider still chosen from, nor one that left the feed's
            // group out of its choice.
            .filter(|r| r.choosing == 0 && !r.left_out)
            .map(|r| {
                let lapsed = matches!(r.subscription.as_deref(), Some("expired" | "disabled"));
                FeedRow {
                    provider: r.provider,
                    feed: FeedId(r.feed_id),
                    name: r.name,
                    quality: r.quality.as_deref().and_then(Quality::parse),
                    offline: lapsed || r.offline_since.is_some() || r.unplayable_since.is_some(),
                    unplayable: r.unplayable_since.is_some(),
                    withdrawn: lapsed || r.offline_since.is_some(),
                    position: r.position,
                    limit: r.connection_limit,
                    reserve: r.reserve,
                }
            })
            .collect())
    }

    /// What's on channel `id` at `now` (ms since 1970), from its guide,
    /// held a while ([`OnAir`]).
    pub(crate) async fn now_on(&self, id: Uuid, now: i64) -> Result<Option<Now>, LiveError> {
        let on_air = &self.0.on_air;
        if let Some(held) = on_air.get(id, now) {
            return Ok(held);
        }
        let read = on_air.generation.load(Ordering::SeqCst);
        let db = self.0.db.read();
        let row = sqlx::query!(
            r#"SELECT p.title, p.subtitle, p.start, p.stop
               FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id = ?1 AND p.start <= ?2 AND p.stop > ?2
               ORDER BY p.start DESC LIMIT 1"#,
            id,
            now
        )
        .fetch_optional(db)
        .await?;
        // What starts next ends what's held: a program then takes over.
        let next: Option<i64> = sqlx::query_scalar!(
            r#"SELECT MIN(p.start) AS "start: i64"
               FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id = ?1 AND p.start > ?2"#,
            id,
            now
        )
        .fetch_one(db)
        .await?;
        let on = row.map(|r| Now { title: r.title, subtitle: r.subtitle, start: r.start, stop: r.stop });
        let held = now.saturating_add(HELD_FOR_MS);
        let ends = on.as_ref().map_or(held, |on| on.stop.min(held));
        let until = next.map_or(ends, |next| ends.min(next));
        on_air.keep(read, id, Held { from: now, until, now: on.clone() });
        Ok(on)
    }

    /// Feed `feed` of `provider` was tuned and gave nothing: offline until
    /// it plays, and its channel offline when it was its last.
    pub(crate) async fn mark_unplayable(&self, provider: Uuid, feed: &FeedId) -> Result<(), LiveError> {
        let now = self.now();
        let mut tx = self.0.db.write().await?;
        sqlx::query!(
            "UPDATE live_feeds SET unplayable_since = COALESCE(unplayable_since, ?3)
             WHERE provider = ?1 AND feed_id = ?2",
            provider,
            feed.0,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.channel_offline_of(provider, feed).await
    }

    /// Feed `feed` of `provider` played: online again.
    pub(crate) async fn mark_played(&self, provider: Uuid, feed: &FeedId) -> Result<(), LiveError> {
        let mut tx = self.0.db.write().await?;
        let done = sqlx::query!(
            "UPDATE live_feeds SET unplayable_since = NULL, unplayable_tried = NULL
             WHERE provider = ?1 AND feed_id = ?2 AND unplayable_since IS NOT NULL",
            provider,
            feed.0
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if done.rows_affected() > 0 {
            self.channel_offline_of(provider, feed).await?;
        }
        Ok(())
    }

    /// Whether the channel of a feed is offline, worked out again: every
    /// feed of it missing or offline.
    async fn channel_offline_of(&self, provider: Uuid, feed: &FeedId) -> Result<(), LiveError> {
        let mut tx = self.0.db.write().await?;
        sqlx::query!(
            "UPDATE live_channels SET offline = NOT EXISTS (
                 SELECT 1 FROM live_feeds f JOIN live_providers p ON p.connection_id = f.provider
                 WHERE f.channel_id = live_channels.id AND f.divider = 0 AND f.missing_since IS NULL
                   AND f.offline_since IS NULL AND f.unplayable_since IS NULL
                   AND (p.subscription IS NULL OR p.subscription NOT IN ('expired', 'disabled')))
             WHERE id = (SELECT channel_id FROM live_feeds WHERE provider = ?1 AND feed_id = ?2)",
            provider,
            feed.0
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Feeds that didn't play, to try again, those tried longest ago
    /// first: at most `limit`.
    pub(crate) async fn unplayable_feeds(&self, limit: i64) -> Result<Vec<(Uuid, FeedId)>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT provider AS "provider: Uuid", feed_id FROM live_feeds
               WHERE unplayable_since IS NOT NULL AND missing_since IS NULL
               ORDER BY COALESCE(unplayable_tried, unplayable_since) LIMIT ?1"#,
            limit
        )
        .fetch_all(self.0.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.provider, FeedId(r.feed_id))).collect())
    }

    /// Feed `feed` of `provider` was tried again in the background.
    pub(crate) async fn mark_retried(&self, provider: Uuid, feed: &FeedId) -> Result<(), LiveError> {
        let now = self.now();
        let mut tx = self.0.db.write().await?;
        sqlx::query!(
            "UPDATE live_feeds SET unplayable_tried = ?3 WHERE provider = ?1 AND feed_id = ?2",
            provider,
            feed.0,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// A provider's name, as its connection has it.
    pub(crate) async fn provider_name(&self, id: Uuid) -> String {
        match self.0.connections.store().get(id).await {
            Ok(Some(info)) => info.name,
            _ => String::new(),
        }
    }
}
