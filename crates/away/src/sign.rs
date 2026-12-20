//! The check's signed answer ([remote.md](../../../specs/remote.md#from-away)):
//! a fixed label, the address asked for and the nonce, signed with the
//! server's Ed25519 key (`identity.key`, pairing.md#server-identity), so
//! the answer can't stand in for any other signed message.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

/// What every signed answer starts with.
pub const LABEL: &str = "bosh away-check v1";

/// The longest nonce answered, in bytes.
pub const NONCE_AT_MOST: usize = 32;

/// The server's key, for signing answers. Never printed.
pub struct Signer(Ed25519KeyPair);

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Signer")
    }
}

impl Signer {
    /// The key made from `identity.key`'s 32 bytes (its seed).
    pub fn from_seed(seed: &[u8; 32]) -> Option<Self> {
        Ed25519KeyPair::from_seed_unchecked(seed).ok().map(Self)
    }

    /// The public key, base64url without padding: what the QR code carries.
    pub fn public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0.public_key().as_ref())
    }

    /// The signature of `address` and `nonce`, base64url without padding.
    pub fn sign(&self, address: &str, nonce: &str) -> String {
        URL_SAFE_NO_PAD.encode(self.0.sign(&message(address, nonce)).as_ref())
    }
}

/// What's signed: the label, the address and the nonce, each on a line.
pub fn message(address: &str, nonce: &str) -> Vec<u8> {
    format!("{LABEL}\n{address}\n{nonce}").into_bytes()
}

/// Whether `nonce` is one the answer takes: 1 to 32 bytes of base64url's
/// letters, so it can't carry a line of its own.
pub fn nonce_ok(nonce: &str) -> bool {
    (1..=NONCE_AT_MOST).contains(&nonce.len())
        && nonce.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `signature` is `key`'s for `address` and `nonce`: as the
/// phone's page checks it, for tests.
pub fn verify(key: &str, address: &str, nonce: &str, signature: &str) -> bool {
    let (Ok(key), Ok(signature)) = (URL_SAFE_NO_PAD.decode(key), URL_SAFE_NO_PAD.decode(signature)) else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, key).verify(&message(address, nonce), &signature).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_signed_for_its_address_and_nonce_alone() {
        let signer = Signer::from_seed(&[7; 32]).unwrap();
        let other = Signer::from_seed(&[8; 32]).unwrap();
        let signed = signer.sign("bosh.example.com", "abc");
        assert!(verify(&signer.public_key(), "bosh.example.com", "abc", &signed));
        assert!(!verify(&signer.public_key(), "bosh.example.org", "abc", &signed), "another address");
        assert!(!verify(&signer.public_key(), "bosh.example.com", "abd", &signed), "another nonce");
        assert!(!verify(&other.public_key(), "bosh.example.com", "abc", &signed), "another server");
    }

    #[test]
    fn a_nonce_is_short_and_plain() {
        assert!(nonce_ok("Zm9v-YmFy_baz"));
        assert!(nonce_ok(&"a".repeat(32)));
        assert!(!nonce_ok(&"a".repeat(33)));
        assert!(!nonce_ok(""));
        assert!(!nonce_ok("a\nb"));
        assert!(!nonce_ok("a b"));
    }
}
