//! Channels' logos (issue #272): fetched through the channel's provider
//! the first time one's shown, never all at import; checked to be JPEG,
//! PNG, WebP or GIF by their own bytes; kept in `blobs/` and served from
//! there after. The logo's address, which can be the provider's, is never
//! sent. A logo that can't be fetched, or isn't a picture, isn't asked for
//! again for a while ([`Failed`]): an hour, or, when it may come right
//! later, a minute that doubles with each failure in a row, up to the hour.
//!
//! Each logo kept is read once for the plate it sits on
//! ([`metadata::plate`]) on the processor pool pictures are made on,
//! [`PLATES_AT_ONCE`] at a time, after it's sent: the first answer doesn't
//! wait for it. Those waiting are held once each, by channel and logo,
//! without their bytes, read from `blobs/` when their turn comes; one whose
//! reading fails, or panics, is on the mid plate. Logos kept
//! without one (before plates were, or when reading
//! failed) are read when they're next asked for, and at start
//! ([`Live::plate_logos`]), from the copies in `blobs/`, never fetched
//! again for it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use live_api::provider_of;
use metadata::plate::Plate;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::{Live, LiveError};

/// Logos read for their plate at once: each decoded within
/// [`metadata::plate`]'s limits, 16 MB or so at most.
pub const PLATES_AT_ONCE: usize = 2;
static PLATES: Semaphore = Semaphore::const_new(PLATES_AT_ONCE);

/// What reading a kept logo for its plate came to.
enum Read {
    Plate(Plate),
    /// Its copy is gone from `blobs/`.
    Gone,
    /// It can't be read now (the store failed, or the pool is stopping):
    /// it's read another time.
    Later,
}

/// The plate of the logo kept as `hash`: its bytes read from `blobs/` only
/// once its turn comes ([`PLATES_AT_ONCE`]), so those waiting hold none,
/// then read on the processor pool. A picture that can't be read, or whose
/// reading panics, is on the mid plate.
async fn plate_of(blobs: &metadata::Blobs, hash: &str) -> Read {
    let Ok(_permit) = PLATES.acquire().await else { return Read::Later };
    let bytes = match blobs.read(hash).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Read::Gone,
        Err(err) => {
            tracing::warn!("a logo's plate can't be read yet: {err}");
            return Read::Later;
        }
    };
    let read =
        blobs.resizer().run(move || std::panic::catch_unwind(|| metadata::plate::of(&bytes)).unwrap_or(Plate::Mid));
    match read.await {
        Ok(plate) => Read::Plate(plate),
        Err(_) => Read::Later,
    }
}

/// The logos waiting to be read for their plate, by channel and hash: one
/// read each at a time, however often it's asked for meanwhile; a channel's
/// new logo is read even while its old one waits.
#[derive(Default)]
pub(crate) struct Reading(Arc<Mutex<HashSet<(Uuid, String)>>>);

impl Reading {
    /// Marks `channel`'s logo `hash` waiting, until what's returned is
    /// dropped; `None` when it's waiting already.
    fn start(&self, channel: Uuid, hash: &str) -> Option<Waiting> {
        let key = (channel, hash.to_owned());
        let mut reading = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        reading.insert(key.clone()).then(|| Waiting { reading: self.0.clone(), key })
    }
}

/// A logo waiting to be read: no longer once dropped, however the read
/// ends, a panic included.
struct Waiting {
    reading: Arc<Mutex<HashSet<(Uuid, String)>>>,
    key: (Uuid, String),
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.key);
    }
}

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
/// failed, until when it isn't asked for again (ms since 1970), and how
/// many times in a row it failed. A channel whose address changes is asked
/// for again, and every channel's after a provider's lineup is refreshed.
#[derive(Default)]
pub(crate) struct Failed(Mutex<HashMap<Uuid, Failure>>);

struct Failure {
    url: String,
    until: i64,
    /// Failures in a row at this address.
    times: u32,
}

impl Failed {
    fn lately(&self, channel: Uuid, url: &str, now: i64) -> bool {
        let failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        failed.get(&channel).is_some_and(|f| f.url == url && now < f.until)
    }

    /// `channel`'s logo at `url` failed at `now`, for `for_ms`: where it may
    /// come right later ([`UNAVAILABLE_FOR_MS`]), the wait doubles with each
    /// failure in a row at the address, up to [`FAILED_FOR_MS`], so a host
    /// gone for good is asked rarely and a short blip soon.
    fn failed(&self, channel: Uuid, url: &str, now: i64, for_ms: i64) {
        let mut failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if failed.len() >= FAILED_AT_MOST && !failed.contains_key(&channel) {
            failed.retain(|_, f| now < f.until);
            if failed.len() >= FAILED_AT_MOST {
                failed.clear();
            }
        }
        // In a row: the last failure at the address, its wait over less
        // than an hour ago. A host that came back for longer starts again.
        let times = failed
            .get(&channel)
            .filter(|f| f.url == url && now.saturating_sub(f.until) < FAILED_FOR_MS)
            .map_or(0, |f| f.times)
            .saturating_add(1);
        let wait = if for_ms < FAILED_FOR_MS {
            let doubled = for_ms.saturating_mul(1_i64.checked_shl(times - 1).filter(|m| *m > 0).unwrap_or(i64::MAX));
            doubled.clamp(for_ms, FAILED_FOR_MS)
        } else {
            for_ms
        };
        failed.insert(channel, Failure { url: url.to_owned(), until: now.saturating_add(wait), times });
    }

    /// Forgets every failure: a lineup was refreshed.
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
            r#"SELECT logo_provider AS "provider: Uuid", logo_url, logo_hash, logo_plate FROM live_channels WHERE id = ?1"#,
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
            if row.logo_plate.is_none() {
                self.read_plate_later(channel, hash);
            }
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
        sqlx::query!(
            "UPDATE live_channels SET logo_hash = ?2,
                 logo_plate = CASE WHEN logo_hash = ?2 THEN logo_plate END
             WHERE id = ?1 AND logo_url = ?3",
            channel,
            hash,
            url
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.read_plate_later(channel, hash);
        Ok(Some(Logo { bytes, content_type: format.content_type() }))
    }

    /// Reads the plate of `channel`'s logo, kept as `hash`, after the
    /// answer's sent, from its copy in `blobs/`, and saves it while it's
    /// still that logo. Once at a time for each logo.
    fn read_plate_later(&self, channel: Uuid, hash: String) {
        let Some(blobs) = self.0.blobs.clone() else { return };
        let Some(waiting) = self.0.plates_reading.start(channel, &hash) else { return };
        let live = self.clone();
        tokio::spawn(async move {
            let _waiting = waiting;
            let Read::Plate(plate) = plate_of(&blobs, &hash).await else { return };
            let plate = plate.as_str();
            let saved = async {
                let mut tx = live.0.db.write().await?;
                sqlx::query!(
                    "UPDATE live_channels SET logo_plate = ?3 WHERE id = ?1 AND logo_hash = ?2",
                    channel,
                    hash,
                    plate
                )
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Ok::<_, LiveError>(())
            };
            if let Err(err) = saved.await {
                tracing::debug!(%channel, "a logo's plate can't be saved: {err}");
            }
        });
    }

    /// Reads the plate of every logo kept without one (fetched before
    /// plates were), from its copy in `blobs/`, a hundred at a time. One
    /// whose copy is gone loses its hash, so it's fetched again when it's
    /// next shown, and read then.
    pub async fn plate_logos(&self) -> Result<u64, LiveError> {
        let Some(blobs) = self.0.blobs.as_ref() else { return Ok(0) };
        let mut read = 0;
        loop {
            let rows = sqlx::query!(
                r#"SELECT id AS "id: Uuid", logo_hash AS "hash!" FROM live_channels
                   WHERE logo_hash IS NOT NULL AND logo_plate IS NULL LIMIT 100"#
            )
            .fetch_all(self.0.db.read())
            .await?;
            if rows.is_empty() {
                return Ok(read);
            }
            let mut plates = Vec::with_capacity(rows.len());
            for row in rows {
                let plate = match plate_of(blobs, &row.hash).await {
                    Read::Plate(plate) => Some(plate.as_str()),
                    Read::Gone => None,
                    // The store can't be read, or the pool is stopping: the
                    // rest are read when they're asked for, or at the next start.
                    Read::Later => return Ok(read),
                };
                plates.push((row.id, row.hash, plate));
            }
            let mut tx = self.0.db.write().await?;
            for (id, hash, plate) in plates {
                // Only while it's still that logo: a refresh may have changed it since.
                sqlx::query!(
                    "UPDATE live_channels SET logo_plate = ?3,
                         logo_hash = CASE WHEN ?3 IS NULL THEN NULL ELSE logo_hash END
                     WHERE id = ?1 AND logo_hash = ?2",
                    id,
                    hash,
                    plate
                )
                .execute(&mut *tx)
                .await?;
                read += 1;
            }
            tx.commit().await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logo_waits_to_be_read_once_and_a_channels_new_logo_waits_beside_its_old() {
        let reading = Reading::default();
        let channel = Uuid::from_u128(1);
        let old = reading.start(channel, "old").expect("waiting");
        assert!(reading.start(channel, "old").is_none(), "once");
        let new = reading.start(channel, "new");
        assert!(new.is_some(), "its new logo");
        drop(old);
        assert!(reading.start(channel, "old").is_some(), "read again once done");
    }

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
        // A busy server: a minute, the first time.
        let busy = live_api::LiveError::Unavailable("429".into());
        let other = Uuid::from_u128(3);
        failed.failed(other, "http://a/logo.png", 1_000, failed_for(&busy));
        assert!(failed.lately(other, "http://a/logo.png", 1_000 + UNAVAILABLE_FOR_MS - 1));
        assert!(!failed.lately(other, "http://a/logo.png", 1_000 + UNAVAILABLE_FOR_MS));
        // A refresh forgets them.
        failed.failed(channel, "http://a/logo.png", 1_000, FAILED_FOR_MS);
        failed.forget();
        assert!(!failed.lately(channel, "http://a/logo.png", 1_001));
    }

    #[test]
    fn a_logo_host_that_stays_away_is_asked_less_and_less() {
        let failed = Failed::default();
        let channel = Uuid::from_u128(1);
        let url = "http://a/logo.png";
        let busy = live_api::LiveError::Unavailable("unreachable".into());
        // A minute, then two, four, eight...
        let mut now = 0;
        for minutes in [1, 2, 4, 8, 16, 32] {
            failed.failed(channel, url, now, failed_for(&busy));
            assert!(failed.lately(channel, url, now + minutes * 60_000 - 1), "{minutes} minutes");
            assert!(!failed.lately(channel, url, now + minutes * 60_000), "{minutes} minutes");
            now += minutes * 60_000;
        }
        // ...never past the hour, however many times.
        for _ in 0..100 {
            failed.failed(channel, url, now, failed_for(&busy));
        }
        assert!(!failed.lately(channel, url, now + FAILED_FOR_MS));
        // A new address starts again at a minute; so does a refresh.
        failed.failed(channel, "http://b/logo.png", now, failed_for(&busy));
        assert!(!failed.lately(channel, "http://b/logo.png", now + UNAVAILABLE_FOR_MS));
        failed.forget();
        failed.failed(channel, url, now, failed_for(&busy));
        assert!(!failed.lately(channel, url, now + UNAVAILABLE_FOR_MS));
        // A blip long after the last: a minute again.
        failed.failed(channel, url, now, failed_for(&busy));
        let later = now + 2 * UNAVAILABLE_FOR_MS + FAILED_FOR_MS;
        failed.failed(channel, url, later, failed_for(&busy));
        assert!(!failed.lately(channel, url, later + UNAVAILABLE_FOR_MS));
    }
}
