//! Web push's secrets sealed with a key derived from the data folder's
//! `secret.key` (ops.md#keys): the server's VAPID private key, and each
//! browser's subscription. Losing `secret.key` loses them, and browsers
//! turn push on again.

use std::fmt;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use context::Random;
use hkdf::Hkdf;
use hmac::Hmac;
use sha2::Sha256;
use zeroize::Zeroizing;

/// What the key is derived for: a new purpose, or a new way of sealing,
/// gets a new name, so no key is used for two.
const PURPOSE: &[u8] = b"bosh notifications: web push, XChaCha20-Poly1305, v1";
/// What the key that names a profile's push topic is derived for.
const TOPIC_PURPOSE: &[u8] = b"bosh notifications: web push topics, HMAC-SHA-256, v1";
const NONCE_LEN: usize = 24;

/// The key web push's secrets are sealed with. Never printed, and wiped
/// when dropped.
pub(crate) struct SealKey(Zeroizing<[u8; 32]>);

impl SealKey {
    pub(crate) fn derive(secret_key: &[u8; 32]) -> Self {
        let mut key = Zeroizing::new([0; 32]);
        // HKDF's expand fails only for an output longer than 255 hashes.
        let _ = Hkdf::<Sha256>::new(None, secret_key).expand(PURPOSE, key.as_mut());
        Self(key)
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&(*self.0).into())
    }

    /// Seals `plain`, bound to `aad`: only the same `aad` opens it.
    pub(crate) fn seal(&self, random: &dyn Random, aad: &[u8], plain: &[u8]) -> Sealed {
        let mut nonce = [0; NONCE_LEN];
        random.fill(&mut nonce);
        // Sealing fails only for a message longer than XChaCha20 can count
        // (256 GiB); what's sealed here is a few hundred bytes.
        let sealed = self.cipher().encrypt(&XNonce::from(nonce), Payload { msg: plain, aad }).unwrap_or_default();
        Sealed { nonce: nonce.to_vec(), sealed }
    }

    /// Opens what [`SealKey::seal`] sealed with the same `aad`.
    pub(crate) fn open(&self, aad: &[u8], sealed: &Sealed) -> Option<Zeroizing<Vec<u8>>> {
        let nonce: [u8; NONCE_LEN] = sealed.nonce.as_slice().try_into().ok()?;
        self.cipher().decrypt(&XNonce::from(nonce), Payload { msg: &sealed.sealed, aad }).ok().map(Zeroizing::new)
    }
}

impl fmt::Debug for SealKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SealKey(…)")
    }
}

/// A secret as stored.
pub(crate) struct Sealed {
    pub nonce: Vec<u8>,
    pub sealed: Vec<u8>,
}

/// The key that names a profile's push topic. Never printed, and wiped
/// when dropped.
pub(crate) struct TopicKey(Zeroizing<[u8; 32]>);

impl TopicKey {
    pub(crate) fn derive(secret_key: &[u8; 32]) -> Self {
        let mut key = Zeroizing::new([0; 32]);
        let _ = Hkdf::<Sha256>::new(None, secret_key).expand(TOPIC_PURPOSE, key.as_mut());
        Self(key)
    }

    /// A push topic for `id` (RFC 8030's `Topic`, 32 base64url characters
    /// at most): the same for the same id, telling push services nothing
    /// of it, as it's an HMAC keyed from `secret.key`.
    pub(crate) fn topic(&self, id: &[u8]) -> String {
        use base64::Engine as _;
        use hmac::{KeyInit as _, Mac as _};
        // HMAC takes a key of any length.
        let Ok(mac) = Hmac::<Sha256>::new_from_slice(self.0.as_ref()) else { return String::new() };
        let hash = mac.chain_update(id).finalize().into_bytes();
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&hash[..24])
    }
}

impl fmt::Debug for TopicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TopicKey(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_key_and_binding_open_a_secret() {
        let random = context::SeededRandom::new(1);
        let key = SealKey::derive(&[7; 32]);
        let sealed = key.seal(&random, b"profile-device", b"https://push.example/abc");
        assert_eq!(
            key.open(b"profile-device", &sealed).as_deref().map(Vec::as_slice),
            Some(&b"https://push.example/abc"[..])
        );
        assert!(key.open(b"another", &sealed).is_none(), "moved to another row");
        assert!(SealKey::derive(&[8; 32]).open(b"profile-device", &sealed).is_none(), "another secret.key");
        assert!(!sealed.sealed.windows(4).any(|w| w == b"push"), "never kept in the clear");
    }

    #[test]
    fn a_topic_is_the_same_for_one_id_and_tells_nothing_of_it() {
        let key = TopicKey::derive(&[7; 32]);
        let topic = key.topic(b"sam");
        assert_eq!(topic.len(), 32);
        assert!(topic.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "{topic}");
        assert_eq!(topic, key.topic(b"sam"));
        assert_ne!(topic, key.topic(b"alex"));
        assert_ne!(topic, TopicKey::derive(&[8; 32]).topic(b"sam"), "another secret.key");
    }
}
