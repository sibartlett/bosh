//! Channels' logos (issue #272): fetched through the channel's provider
//! the first time one's shown, never all at import; checked to be JPEG,
//! PNG, WebP or GIF by their own bytes; kept in `blobs/` and served from
//! there after. The logo's address, which can be the provider's, is never
//! sent. A logo that can't be fetched, or isn't a picture, isn't asked for
//! again for a while ([`Failed`]).

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use live_api::provider_of;
use uuid::Uuid;

use crate::{Live, LiveError};

/// A logo's bytes and media type.
#[derive(Debug, Clone)]
pub struct Logo {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

/// How long a logo that couldn't be fetched isn't asked for again, in ms.
const FAILED_FOR_MS: i64 = 3_600_000;
/// Failures remembered at most; past that, those over are forgotten, and
/// if none is, all are.
const FAILED_AT_MOST: usize = 50_000;

/// Logos that couldn't be fetched lately, by channel: the address that
/// failed, and when (ms since 1970). A channel whose address changes is
/// asked for again.
#[derive(Default)]
pub(crate) struct Failed(Mutex<HashMap<Uuid, (String, i64)>>);

/// Whether a failure at `when` is still remembered at `now`.
fn lately(when: i64, now: i64) -> bool {
    (when..when.saturating_add(FAILED_FOR_MS)).contains(&now)
}

impl Failed {
    fn lately(&self, channel: Uuid, url: &str, now: i64) -> bool {
        let failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        failed.get(&channel).is_some_and(|(at, when)| at == url && lately(*when, now))
    }

    fn failed(&self, channel: Uuid, url: &str, now: i64) {
        let mut failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if failed.len() >= FAILED_AT_MOST && !failed.contains_key(&channel) {
            failed.retain(|_, (_, when)| lately(*when, now));
            if failed.len() >= FAILED_AT_MOST {
                failed.clear();
            }
        }
        failed.insert(channel, (url.to_owned(), now));
    }
}

impl Live {
    /// The logo of `channel`, fetched now if it hasn't been. `None` when it
    /// has none, or it can't be fetched or isn't a picture.
    pub async fn logo(&self, channel: Uuid) -> Result<Option<Logo>, LiveError> {
        let Some(blobs) = self.0.blobs.as_ref() else { return Ok(None) };
        let Some(row) = sqlx::query!(
            r#"SELECT logo_provider AS "provider: Uuid", logo_url, logo_hash FROM live_channels WHERE id = ?1"#,
            channel
        )
        .fetch_optional(self.0.db.read())
        .await?
        else {
            return Ok(None);
        };
        if let Some(hash) = row.logo_hash
            && let Ok(Some(bytes)) = blobs.read(&hash).await
            && let Some(format) = metadata::picture::Format::of(&bytes)
        {
            return Ok(Some(Logo { bytes, content_type: format.content_type() }));
        }
        let (Some(provider), Some(url)) = (row.provider, row.logo_url) else { return Ok(None) };
        let Ok(address) = url::Url::parse(&url) else { return Ok(None) };
        if self.0.logos_failed.lately(channel, &url, self.now()) {
            return Ok(None);
        }
        let Some(connection) = self.0.connections.get(provider) else { return Ok(None) };
        let Some(provider) = provider_of(connection.as_ref()) else { return Ok(None) };
        let bytes = match provider.logo(&address).await {
            Ok(bytes) => bytes.to_vec(),
            Err(err) => {
                tracing::debug!(%channel, "a logo couldn't be fetched: {err}");
                self.0.logos_failed.failed(channel, &url, self.now());
                return Ok(None);
            }
        };
        let Some(format) = metadata::picture::Format::of(&bytes) else {
            self.0.logos_failed.failed(channel, &url, self.now());
            return Ok(None);
        };
        let hash = match blobs.put(bytes.clone()).await {
            Ok(hash) => hash,
            Err(err) => {
                tracing::warn!("a logo can't be kept: {err}");
                return Ok(Some(Logo { bytes, content_type: format.content_type() }));
            }
        };
        let mut tx = self.0.db.write().await?;
        sqlx::query!("UPDATE live_channels SET logo_hash = ?2 WHERE id = ?1 AND logo_url = ?3", channel, hash, url)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(Logo { bytes, content_type: format.content_type() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_logo_is_remembered_for_an_hour_at_its_address() {
        let failed = Failed::default();
        let channel = Uuid::from_u128(1);
        failed.failed(channel, "http://a/logo.png", 1_000);
        assert!(failed.lately(channel, "http://a/logo.png", 1_000 + FAILED_FOR_MS - 1));
        assert!(!failed.lately(channel, "http://a/logo.png", 1_000 + FAILED_FOR_MS), "an hour on");
        assert!(!failed.lately(channel, "http://a/other.png", 1_001), "a new address");
        assert!(!failed.lately(Uuid::from_u128(2), "http://a/logo.png", 1_001));
    }
}
