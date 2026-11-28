//! What tuning reads and writes of the lineup: a channel and its feeds in
//! the order a feed is chosen, the program on now, and feeds that didn't
//! play, offline until they do.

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
                    position: r.position,
                    limit: r.connection_limit,
                    reserve: r.reserve,
                }
            })
            .collect())
    }

    /// What's on channel `id` at `now` (ms since 1970), from its guide.
    pub(crate) async fn now_on(&self, id: Uuid, now: i64) -> Result<Option<Now>, LiveError> {
        let row = sqlx::query!(
            r#"SELECT p.title, p.subtitle, p.start, p.stop
               FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id = ?1 AND p.start <= ?2 AND p.stop > ?2
               ORDER BY p.start DESC LIMIT 1"#,
            id,
            now
        )
        .fetch_optional(self.0.db.read())
        .await?;
        Ok(row.map(|r| Now { title: r.title, subtitle: r.subtitle, start: r.start, stop: r.stop }))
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
