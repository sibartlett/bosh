//! Web push topics: each profile's named by an HMAC keyed from the data
//! folder's `secret.key` (ops.md#keys), telling push services nothing of
//! it. Its key, and web push's secrets', come from the `seal` crate.

use std::fmt;

use hmac::Hmac;
use sha2::Sha256;
use zeroize::Zeroizing;

/// What the key that names a profile's push topic is derived for.
const TOPIC_PURPOSE: &[u8] = b"bosh notifications: web push topics, HMAC-SHA-256, v1";

/// The key that names a profile's push topic. Never printed, and wiped
/// when dropped.
pub(crate) struct TopicKey(Zeroizing<[u8; 32]>);

impl TopicKey {
    pub(crate) fn derive(secret_key: &[u8; 32]) -> Self {
        Self(seal::derive_key(secret_key, TOPIC_PURPOSE))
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
