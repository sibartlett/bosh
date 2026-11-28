//! Channels' logos (issue #272): fetched through the channel's provider
//! the first time one's shown, never all at import; checked to be JPEG,
//! PNG, WebP or GIF by their own bytes; kept in `blobs/` and served from
//! there after. The logo's address, which can be the provider's, is never
//! sent. A logo that can't be fetched, or isn't a picture, isn't asked for
//! again for a while ([`Failed`]): an hour, or a minute when it may come
//! right later.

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

/// How long a logo that couldn't be fetched isn't asked for again, in ms:
/// one that isn't there or isn't a picture, and one that may come right
/// later (the provider's server was busy or slow).
const FAILED_FOR_MS: i64 = 3_600_000;
const UNAVAILABLE_FOR_MS: i64 = 60_000;
/// Failures remembered at most; past that, those over are forgotten, and
/// if none is, all are.
const FAILED_AT_MOST: usize = 50_000;

/// Logos that couldn't be fetched lately, by channel: the address that
/// failed, and until when it isn't asked for again (ms since 1970). A
/// channel whose address changes is asked for again, and every channel's
/// after a rebuild of the channels (a provider refreshed or changed).
#[derive(Default)]
pub(crate) struct Failed(Mutex<HashMap<Uuid, (String, i64)>>);

impl Failed {
    fn lately(&self, channel: Uuid, url: &str, now: i64) -> bool {
        let failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        failed.get(&channel).is_some_and(|(at, until)| at == url && now < *until)
    }

    /// `channel`'s logo at `url` failed at `now`, for `for_ms`.
    fn failed(&self, channel: Uuid, url: &str, now: i64, for_ms: i64) {
        let mut failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if failed.len() >= FAILED_AT_MOST && !failed.contains_key(&channel) {
            failed.retain(|_, (_, until)| now < *until);
            if failed.len() >= FAILED_AT_MOST {
                failed.clear();
            }
        }
        failed.insert(channel, (url.to_owned(), now.saturating_add(for_ms)));
    }

    /// Forgets every failure: the channels were rebuilt.
    pub(crate) fn forget(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// How long a logo that failed so isn't asked for again.
fn failed_for(err: &live_api::LiveError) -> i64 {
    match err {
        live_api::LiveError::Unavailable(_) | live_api::LiveError::Limited => UNAVAILABLE_FOR_MS,
        _ => FAILED_FOR_MS,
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
                self.0.logos_failed.failed(channel, &url, self.now(), failed_for(&err));
                return Ok(None);
            }
        };
        let Some(format) = metadata::picture::Format::of(&bytes) else {
            self.0.logos_failed.failed(channel, &url, self.now(), FAILED_FOR_MS);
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
    fn a_failed_logo_is_remembered_for_a_while_at_its_address() {
        let failed = Failed::default();
        let channel = Uuid::from_u128(1);
        let missing = live_api::LiveError::NotFound;
        failed.failed(channel, "http://a/logo.png", 1_000, failed_for(&missing));
        assert!(failed.lately(channel, "http://a/logo.png", 1_000 + FAILED_FOR_MS - 1));
        assert!(!failed.lately(channel, "http://a/logo.png", 1_000 + FAILED_FOR_MS), "an hour on");
        assert!(!failed.lately(channel, "http://a/other.png", 1_001), "a new address");
        assert!(!failed.lately(Uuid::from_u128(2), "http://a/logo.png", 1_001));
        // A busy server: a minute.
        let busy = live_api::LiveError::Unavailable("429".into());
        failed.failed(channel, "http://a/logo.png", 1_000, failed_for(&busy));
        assert!(failed.lately(channel, "http://a/logo.png", 1_000 + UNAVAILABLE_FOR_MS - 1));
        assert!(!failed.lately(channel, "http://a/logo.png", 1_000 + UNAVAILABLE_FOR_MS));
        // A rebuild forgets them.
        failed.failed(channel, "http://a/logo.png", 1_000, FAILED_FOR_MS);
        failed.forget();
        assert!(!failed.lately(channel, "http://a/logo.png", 1_001));
    }
}
