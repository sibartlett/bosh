//! Secrets kept in the database, sealed with a key derived from the data
//! folder's `secret.key` (ops.md#keys): web push's keys and subscriptions,
//! connections' secrets, AirPlay pairings. Each part derives its own key
//! for its own purpose, so no key seals two kinds of secret, and binds each
//! secret to where it's kept (its row), so a sealed value moved elsewhere
//! doesn't open.

use std::fmt;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use context::Random;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

/// A nonce's length: XChaCha20's, long enough to be drawn at random.
pub const NONCE_LEN: usize = 24;

/// A key for `purpose` derived from `secret.key`'s `secret_key` (HKDF with
/// SHA-256), wiped when dropped: what [`Sealer`] seals with, and what
/// another key of the server's (an HMAC's) is made from.
pub fn derive_key(secret_key: &[u8; 32], purpose: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0; 32]);
    // HKDF's expand fails only for an output longer than 255 hashes.
    let _ = Hkdf::<Sha256>::new(None, secret_key).expand(purpose, key.as_mut());
    key
}

/// A key secrets are sealed with, with XChaCha20-Poly1305. Never printed,
/// and wiped when dropped.
pub struct Sealer(Zeroizing<[u8; 32]>);

impl Sealer {
    /// The key for `purpose` of the server whose `secret.key` holds
    /// `secret_key`. A new purpose, or a new way of sealing, gets a new
    /// name: "bosh cast: airplay pairings, XChaCha20-Poly1305, v1".
    pub fn derive(secret_key: &[u8; 32], purpose: &[u8]) -> Self {
        Self(derive_key(secret_key, purpose))
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&(*self.0).into())
    }

    /// Seals `plain`, bound to `aad`: only the same `aad` opens it.
    pub fn seal(&self, random: &dyn Random, aad: &[u8], plain: &[u8]) -> Sealed {
        let mut nonce = [0; NONCE_LEN];
        random.fill(&mut nonce);
        // Sealing fails only for a message longer than XChaCha20 can count
        // (256 GiB); what's sealed here is far smaller.
        let sealed = self.cipher().encrypt(&XNonce::from(nonce), Payload { msg: plain, aad }).unwrap_or_default();
        Sealed { nonce: nonce.to_vec(), sealed }
    }

    /// Opens what [`Sealer::seal`] sealed with the same `aad`; `None` when
    /// it was sealed with another `secret.key`, changed, or bound to
    /// another `aad`.
    pub fn open(&self, aad: &[u8], sealed: &Sealed) -> Option<Zeroizing<Vec<u8>>> {
        self.open_parts(aad, &sealed.nonce, &sealed.sealed)
    }

    /// [`Sealer::open`], the nonce and the sealed bytes as they're kept.
    pub fn open_parts(&self, aad: &[u8], nonce: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let nonce: [u8; NONCE_LEN] = nonce.try_into().ok()?;
        self.cipher().decrypt(&XNonce::from(nonce), Payload { msg: sealed, aad }).ok().map(Zeroizing::new)
    }
}

impl fmt::Debug for Sealer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sealer(…)")
    }
}

/// A secret as it's kept: its nonce, and what was sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub nonce: Vec<u8>,
    pub sealed: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const PURPOSE: &[u8] = b"bosh seal: tests, XChaCha20-Poly1305, v1";

    #[test]
    fn only_the_same_key_purpose_and_binding_open_a_secret() {
        let random = context::SeededRandom::new(1);
        let key = Sealer::derive(&[7; 32], PURPOSE);
        let sealed = key.seal(&random, b"row", b"https://push.example/abc");
        assert_eq!(key.open(b"row", &sealed).as_deref().map(Vec::as_slice), Some(&b"https://push.example/abc"[..]));
        assert!(key.open(b"another", &sealed).is_none(), "moved to another row");
        assert!(Sealer::derive(&[8; 32], PURPOSE).open(b"row", &sealed).is_none(), "another secret.key");
        assert!(Sealer::derive(&[7; 32], b"another purpose").open(b"row", &sealed).is_none(), "another purpose");
        assert!(key.open_parts(b"row", &sealed.nonce[1..], &sealed.sealed).is_none(), "a nonce cut short");
        assert!(!sealed.sealed.windows(4).any(|w| w == b"push"), "never kept in the clear");
        assert_eq!(format!("{key:?}"), "Sealer(…)");
    }

    #[test]
    fn each_seal_takes_a_new_nonce() {
        let random = context::SeededRandom::new(2);
        let key = Sealer::derive(&[7; 32], PURPOSE);
        let (one, two) = (key.seal(&random, b"row", b"same"), key.seal(&random, b"row", b"same"));
        assert_ne!(one.nonce, two.nonce);
        assert_ne!(one.sealed, two.sealed);
    }
}
