//! Refreshing a provider's lineup: its feeds and group names kept, those it
//! stopped listing marked missing (and gone after a week), groups cleaned
//! of their regions and found or made, a large first lineup held for the
//! administrators' choice, then the channels made again.

use std::collections::{HashMap, HashSet};

use integrations::{Reach, Role};
use live_api::{SubscriptionState, provider_of};
use uuid::Uuid;

use crate::jobs::backoff;
use crate::names::clean_name;
use crate::{GROUPS_AT_MOST, LARGE_CHANNELS, LARGE_GROUPS, Live, LiveError, MISSING_FOR};

/// The integration a playlist's guide address is read with, and its
/// setting: `xmltv`'s.
const GUIDE_INTEGRATION: &str = "xmltv";
const GUIDE_ADDRESS: &str = "address";
/// How long after a playlist's guide didn't open it's tried again, the
/// first time; doubled each time after, up to [`HEADER_GUIDE_AGAIN_AT_MOST`].
pub(crate) const HEADER_GUIDE_AGAIN: i64 = 6 * 3_600_000;
pub(crate) const HEADER_GUIDE_AGAIN_AT_MOST: i64 = 7 * 86_400_000;

/// What a refresh found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refreshed {
    pub feeds: usize,
    pub groups: usize,
    /// It was the first, and large: nothing shows until a choice.
    pub large: bool,
    /// It was the provider's first: the lineup is new.
    pub first: bool,
}

impl Live {
    /// Reads `provider`'s lineup again. A failure is kept on the provider,
    /// as a key the client words.
    pub async fn refresh(&self, provider: Uuid) -> Result<Refreshed, LiveError> {
        match self.refresh_inner(provider).await {
            Ok(done) => Ok(done),
            Err(err) => {
                let key = match &err {
                    LiveError::Provider(key) => key.clone(),
                    _ => "live.refresh_failed".to_owned(),
                };
                // Counted, so the next is tried later each time.
                let now = self.now();
                let mut tx = self.0.db.write().await?;
                sqlx::query!(
                    "UPDATE live_providers SET refresh_error = ?2, failures = failures + 1, failed = ?3
                     WHERE connection_id = ?1",
                    provider,
                    key,
                    now
                )
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Err(err)
            }
        }
    }

    async fn refresh_inner(&self, id: Uuid) -> Result<Refreshed, LiveError> {
        let known = sqlx::query!(
            r#"SELECT refreshed, large, choosing, header_guide_offered, header_guide_failures, header_guide_tried,
                      header_guide_tried_address,
                      (SELECT COUNT(*) FROM live_feeds f WHERE f.provider = ?1 AND f.missing_since IS NULL)
                          AS "had!: i64"
               FROM live_providers WHERE connection_id = ?1"#,
            id
        )
        .fetch_optional(self.0.db.read())
        .await?
        .ok_or(LiveError::NotFound("provider"))?;
        let connection = self.0.connections.get(id).ok_or_else(|| LiveError::Provider("live.not_open".into()))?;
        let provider =
            provider_of(connection.as_ref()).ok_or_else(|| LiveError::Provider("live.not_a_provider".into()))?;
        // The account first: a lapsed one may refuse its lineup, and its
        // channels then show offline, not as if nothing changed.
        let status = provider.connections().await.ok();
        let (subscription, expires) = match status.as_ref().and_then(|s| s.subscription.as_ref()) {
            Some(s) => (Some(state_name(s.state)), s.expires),
            None => (None, None),
        };
        let lineup = match provider.lineup().await {
            Ok(lineup) => lineup,
            Err(err) => {
                if subscription.is_some() {
                    let mut tx = self.0.db.write().await?;
                    sqlx::query!(
                        "UPDATE live_providers SET subscription = ?2, expires = ?3 WHERE connection_id = ?1",
                        id,
                        subscription,
                        expires
                    )
                    .execute(&mut *tx)
                    .await?;
                    tx.commit().await?;
                    // The provider's reason is what's kept, whatever this does.
                    if let Err(rebuilt) = self.rebuild().await {
                        tracing::warn!(provider = %id, "a lapsed account's channels can't be made again: {rebuilt}");
                    }
                }
                return Err(LiveError::Provider(reason(&err).into()));
            }
        };

        let mut source_groups: Vec<String> = Vec::new();
        let mut listed: HashSet<&str> = HashSet::new();
        for feed in &lineup.feeds {
            let group = feed.group.as_deref().unwrap_or_default();
            if listed.insert(group) {
                source_groups.push(group.to_owned());
            }
        }
        // A lapsed account, or a lineup that comes back empty, keeps what
        // it had: offline until it's renewed, never missing and then gone.
        let lapsed = status
            .as_ref()
            .and_then(|s| s.subscription.as_ref())
            .is_some_and(|s| matches!(s.state, SubscriptionState::Expired | SubscriptionState::Disabled));
        let emptied = lineup.feeds.is_empty() && known.had > 0;
        let keep = lapsed || emptied;
        let first = known.refreshed.is_none();
        let channels = lineup.feeds.iter().filter(|f| !f.divider).count();
        let large = known.large != 0 || (first && (channels > LARGE_CHANNELS || source_groups.len() > LARGE_GROUPS));
        let choosing = if first { large } else { known.choosing != 0 };

        let now = self.now();
        let mut tx = self.0.db.write().await?;
        let mut groups_kept: i64 =
            sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM live_groups"#).fetch_one(&mut *tx).await?;
        if !keep {
            sqlx::query!(
                "UPDATE live_group_sources SET missing_since = COALESCE(missing_since, ?2) WHERE provider = ?1",
                id,
                now
            )
            .execute(&mut *tx)
            .await?;
        }
        let mut kept_groups: HashMap<String, bool> = HashMap::new();
        for (position, source) in source_groups.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            let had = sqlx::query!(
                "UPDATE live_group_sources SET position = ?3, missing_since = NULL
                 WHERE provider = ?1 AND source_name = ?2",
                id,
                source,
                position
            )
            .execute(&mut *tx)
            .await?;
            if had.rows_affected() > 0 {
                kept_groups.insert(source.clone(), true);
                continue;
            }
            // Another provider's group of the same name, else one of the
            // same cleaned name and region, else a new one.
            let (name, region) = clean_name(source);
            let found: Option<Uuid> = match sqlx::query_scalar!(
                r#"SELECT group_id AS "id: Uuid" FROM live_group_sources WHERE source_name = ?1 LIMIT 1"#,
                source
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                Some(group) => Some(group),
                None => {
                    sqlx::query_scalar!(
                        r#"SELECT id AS "id: Uuid" FROM live_groups
                       WHERE renamed = 0 AND name = ?1 COLLATE NOCASE AND region IS ?2 LIMIT 1"#,
                        name,
                        region
                    )
                    .fetch_optional(&mut *tx)
                    .await?
                }
            };
            // A large provider chosen from that starts listing a group
            // another provider's is shown in has it left out, as a new group
            // of its own comes in hidden: the administrators chose what it
            // brings in. One of its own in that group already decides. Left
            // out, it's new, to look over as the provider's others are.
            let mut left_out = 0_i64;
            let group = match found {
                Some(group) => {
                    if large && !choosing {
                        let decided = sqlx::query_scalar!(
                            r#"SELECT (g.hidden = 1 OR EXISTS (SELECT 1 FROM live_group_sources s
                                   WHERE s.provider = ?1 AND s.group_id = g.id AND s.left_out = 0)) AS "d!: bool"
                               FROM live_groups g WHERE g.id = ?2"#,
                            id,
                            group
                        )
                        .fetch_optional(&mut *tx)
                        .await?
                        .unwrap_or(true);
                        left_out = i64::from(!decided);
                        if !decided {
                            sqlx::query!("UPDATE live_groups SET is_new = 1 WHERE id = ?1", group)
                                .execute(&mut *tx)
                                .await?;
                        }
                    }
                    group
                }
                None if usize::try_from(groups_kept).unwrap_or(usize::MAX) >= GROUPS_AT_MOST => {
                    kept_groups.insert(source.clone(), false);
                    continue;
                }
                None => {
                    let group = self.0.context.new_id();
                    // A large provider's come in hidden: while it's being
                    // chosen from, and new ones after, to look over.
                    let hidden = i64::from(large);
                    let is_new = i64::from(large && !choosing);
                    sqlx::query!(
                        "INSERT INTO live_groups (id, name, region, hidden, is_new) VALUES (?1, ?2, ?3, ?4, ?5)",
                        group,
                        name,
                        region,
                        hidden,
                        is_new
                    )
                    .execute(&mut *tx)
                    .await?;
                    groups_kept += 1;
                    group
                }
            };
            sqlx::query!(
                "INSERT INTO live_group_sources (provider, source_name, group_id, position, left_out)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                id,
                source,
                group,
                position,
                left_out
            )
            .execute(&mut *tx)
            .await?;
            kept_groups.insert(source.clone(), true);
        }

        if keep {
            let offline = if emptied { Some(now) } else { None };
            sqlx::query!(
                "UPDATE live_feeds SET offline_since = COALESCE(offline_since, ?2) WHERE provider = ?1",
                id,
                offline
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!(
                "UPDATE live_feeds SET missing_since = COALESCE(missing_since, ?2), offline_since = NULL
                 WHERE provider = ?1",
                id,
                now
            )
            .execute(&mut *tx)
            .await?;
        }
        for (position, feed) in lineup.feeds.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(i64::MAX);
            let group = feed.group.clone().filter(|g| kept_groups.get(g).copied().unwrap_or(false)).unwrap_or_default();
            let logo = feed.logo.as_ref().map(url::Url::as_str);
            let quality = feed.quality.map(|q| q.as_str());
            let divider = i64::from(feed.divider);
            sqlx::query!(
                "INSERT INTO live_feeds (provider, feed_id, name, number, source_group, logo, guide_id, quality,
                                         divider, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT (provider, feed_id) DO UPDATE SET
                     name = excluded.name, number = excluded.number, source_group = excluded.source_group,
                     logo = excluded.logo, guide_id = excluded.guide_id, quality = excluded.quality,
                     divider = excluded.divider, position = excluded.position, missing_since = NULL,
                     offline_since = NULL",
                id,
                feed.id.0,
                feed.name,
                feed.number,
                group,
                logo,
                feed.guide_id,
                quality,
                divider,
                position
            )
            .execute(&mut *tx)
            .await?;
        }
        // Those gone a week go for good.
        let gone = now - MISSING_FOR;
        sqlx::query!("DELETE FROM live_feeds WHERE provider = ?1 AND missing_since < ?2", id, gone)
            .execute(&mut *tx)
            .await?;
        sqlx::query!("DELETE FROM live_group_sources WHERE provider = ?1 AND missing_since < ?2", id, gone)
            .execute(&mut *tx)
            .await?;
        sqlx::query!("DELETE FROM live_groups WHERE id NOT IN (SELECT group_id FROM live_group_sources)")
            .execute(&mut *tx)
            .await?;

        let (large_flag, choosing_flag) = (i64::from(large), i64::from(choosing));
        let tuner = i64::from(provider.capabilities().tuner);
        // A lineup that came back empty is kept, and said so.
        let error = emptied.then_some("live.empty_lineup");
        sqlx::query!(
            "UPDATE live_providers SET refreshed = ?2, refresh_error = ?7, large = ?3, choosing = ?4,
                 subscription = ?5, expires = ?6, tuner = ?8, failures = 0, failed = NULL
             WHERE connection_id = ?1",
            id,
            now,
            large_flag,
            choosing_flag,
            subscription,
            expires,
            error,
            tuner
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        if let Some(guide) = lineup.guide
            && known.header_guide_offered == 0
            && (known.header_guide_tried_address.as_deref() != Some(address_key(&guide).as_str())
                || known.header_guide_tried.is_none_or(|tried| {
                    tried + backoff(known.header_guide_failures, HEADER_GUIDE_AGAIN, HEADER_GUIDE_AGAIN_AT_MOST) <= now
                }))
        {
            self.add_header_guide(id, guide).await;
        }
        // A refresh is how a provider fixed is tried again: its logos too.
        self.0.logos_failed.forget();
        self.rebuild().await?;
        Ok(Refreshed { feeds: channels, groups: source_groups.len(), large: first && large, first })
    }

    /// The guide a playlist names becomes a guide connection of its own, its
    /// address a secret as every guide's is. It's offered once: one that
    /// doesn't open is tried again at a later refresh, later each time
    /// ([`HEADER_GUIDE_AGAIN`] doubled, up to [`HEADER_GUIDE_AGAIN_AT_MOST`]),
    /// and one an administrator removes stays gone.
    async fn add_header_guide(&self, provider: Uuid, guide: url::Url) {
        let address = address_key(&guide);
        if !self.add_header_guide_inner(provider, guide).await {
            let now = self.now();
            let counted = async {
                let mut tx = self.0.db.write().await?;
                // Counted for this address; another starts again at one.
                sqlx::query!(
                    "UPDATE live_providers SET
                         header_guide_failures = CASE WHEN header_guide_tried_address IS ?3
                             THEN header_guide_failures + 1 ELSE 1 END,
                         header_guide_tried = ?2, header_guide_tried_address = ?3
                     WHERE connection_id = ?1",
                    provider,
                    now,
                    address
                )
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Ok::<_, LiveError>(())
            };
            if let Err(err) = counted.await {
                tracing::warn!(%provider, "a playlist's guide that wasn't added can't be counted: {err}");
            }
        }
    }

    /// Whether the playlist's guide was added.
    async fn add_header_guide_inner(&self, provider: Uuid, guide: url::Url) -> bool {
        // A playlist set up with a public address can't name a guide on
        // the local network: the guide reaches no further than it.
        let reach = self.0.connections.reach(provider);
        let guide_reach = Reach::of(&guide).await;
        if !matches!((reach, guide_reach), (Some(Reach::Local), Ok(_)) | (Some(Reach::Public), Ok(Reach::Public))) {
            tracing::info!(%provider, "a playlist's guide is past its reach, and is left");
            return false;
        }
        let Some(integration) = self.0.connections.registry().get(GUIDE_INTEGRATION).cloned() else { return false };
        let name = match self.0.connections.store().get(provider).await {
            Ok(Some(info)) => info.name,
            _ => return false,
        };
        let name: String = name.chars().take(integrations::NAME_AT_MOST.saturating_sub(8)).collect();
        let settings = serde_json::json!({ GUIDE_ADDRESS: guide.as_str() });
        let info = match self
            .0
            .connections
            .store()
            .create(integration.as_ref(), &format!("{name} (guide)"), &[Role::GuideSource], settings)
            .await
        {
            Ok(info) => info,
            Err(err) => {
                tracing::warn!(%provider, "a playlist's guide can't be added: {err}");
                return false;
            }
        };
        // One that doesn't open, or can't be kept on the provider, goes
        // again: nothing would point to it.
        let forget = || async {
            if let Err(err) = self.discard_connection(info.id).await {
                tracing::warn!(%provider, "a playlist's guide that's left can't be removed: {err}");
            }
        };
        if let Err(err) = self.0.connections.open(info.id).await {
            tracing::info!(%provider, "a playlist's guide didn't open, and is left: {err}");
            forget().await;
            return false;
        }
        let kept = async {
            let mut tx = self.0.db.write().await?;
            sqlx::query!(
                "UPDATE live_providers SET header_guide = ?2, header_guide_offered = 1 WHERE connection_id = ?1",
                provider,
                info.id
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok::<_, LiveError>(())
        };
        if let Err(err) = kept.await {
            tracing::warn!(%provider, "a playlist's guide can't be kept: {err}");
            forget().await;
            return false;
        }
        // Taken up now, or at the next due check.
        if let Err(err) = self.adopt().await {
            tracing::warn!(%provider, "a playlist's guide isn't taken up yet: {err}");
        }
        true
    }
}

/// A playlist's guide address as it's kept to tell it from another: the
/// SHA-256, as hex, of its scheme, host, port and path, never its user,
/// password or query (where credentials and tokens that change each time
/// go). An Xtream-style guide (`xmltv.php` with a `username` and
/// `password` in its query) is told apart by its account too, so new
/// credentials are tried at once: by four hex digits of their own SHA-256,
/// too few to say what they are.
fn address_key(address: &url::Url) -> String {
    use sha2::Digest as _;
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let kept = format!(
        "{}://{}:{}{}",
        address.scheme(),
        address.host_str().unwrap_or_default(),
        address.port_or_known_default().unwrap_or_default(),
        address.path()
    );
    let key = hex(&sha2::Sha256::digest(kept.as_bytes()));
    match xtream_account(address) {
        Some((user, password)) => {
            let account = sha2::Sha256::digest(format!("{user}\0{password}").as_bytes());
            format!("{key}:{}", hex(&account[..2]))
        }
        None => key,
    }
}

/// An Xtream-style guide's account: its query's `username` and `password`,
/// where its path ends in `xmltv.php`.
fn xtream_account(address: &url::Url) -> Option<(String, String)> {
    if address.path_segments()?.next_back()? != "xmltv.php" {
        return None;
    }
    let find = |name: &str| address.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    Some((find("username")?, find("password")?))
}

fn state_name(state: SubscriptionState) -> &'static str {
    match state {
        SubscriptionState::Active => "active",
        SubscriptionState::Trial => "trial",
        SubscriptionState::Expired => "expired",
        SubscriptionState::Disabled => "disabled",
    }
}

/// Why a provider couldn't be read, as a key the client words.
pub(crate) fn reason(err: &live_api::LiveError) -> &'static str {
    match err {
        live_api::LiveError::Unavailable(_) => "cant_connect",
        live_api::LiveError::Refused => "live.refused",
        live_api::LiveError::Limited => "live.limited",
        live_api::LiveError::NotFound => "live.not_found",
        live_api::LiveError::Malformed(_) => "live.malformed",
        live_api::LiveError::TooLarge => "live.too_large",
        live_api::LiveError::Unsupported(_) => "live.unsupported",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(address: &str) -> String {
        address_key(&url::Url::parse(address).unwrap())
    }

    #[test]
    fn only_an_xtream_style_guide_is_told_apart_by_its_query() {
        // Another token is the same guide.
        assert_eq!(key("http://a.example/guide.xml?token=1"), key("http://a.example/guide.xml?token=2"));
        // Another account of an Xtream-style guide isn't; its order is.
        let xtream = key("http://a.example:8080/xmltv.php?username=u&password=p");
        assert_ne!(xtream, key("http://a.example:8080/xmltv.php?username=u&password=q"));
        assert_eq!(xtream, key("http://a.example:8080/xmltv.php?password=p&username=u&x=1"));
        assert_eq!(xtream.len(), 64 + 1 + 4, "the account only as a short fingerprint");
        // An `xmltv.php` without an account is told apart as any other.
        assert_eq!(key("http://a.example/xmltv.php?a=1"), key("http://a.example/xmltv.php?a=2"));
    }
}
