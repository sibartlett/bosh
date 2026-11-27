//! Channels' logos (issue #272): fetched through the channel's provider
//! the first time one's shown, never all at import; checked to be JPEG,
//! PNG, WebP or GIF by their own bytes; kept in `blobs/` and served from
//! there after. The logo's address, which can be the provider's, is never
//! sent.

use live_api::provider_of;
use uuid::Uuid;

use crate::{Live, LiveError};

/// A logo's bytes and media type.
#[derive(Debug, Clone)]
pub struct Logo {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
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
        let Some(connection) = self.0.connections.get(provider) else { return Ok(None) };
        let Some(provider) = provider_of(connection.as_ref()) else { return Ok(None) };
        let bytes = match provider.logo(&address).await {
            Ok(bytes) => bytes.to_vec(),
            Err(err) => {
                tracing::debug!(%channel, "a logo couldn't be fetched: {err}");
                return Ok(None);
            }
        };
        let Some(format) = metadata::picture::Format::of(&bytes) else { return Ok(None) };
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
