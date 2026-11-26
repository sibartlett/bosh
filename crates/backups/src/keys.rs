//! The server's keys in backups ([ops.md](../../../specs/ops.md#backups)):
//! `identity.key` and `secret.key` sealed together with XChaCha20-Poly1305,
//! under a key derived from the backup passphrase with Argon2id. The bundle
//! keeps its salt, its derivation's parameters and its nonce; the
//! passphrase and the key derived from it are wiped once it's sealed.
//! Opening it checks the passphrase: a wrong one fails its authentication.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use context::Random;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// What the bundle is bound to: a new way of sealing gets a new name.
const PURPOSE: &[u8] = b"bosh backups: identity.key and secret.key, XChaCha20-Poly1305, v1";
/// What the keys' fingerprint is made for, so it's never another hash of them.
const FINGERPRINT: &[u8] = b"bosh backups: the keys' fingerprint, v1";
/// Argon2id with 64 MiB, three passes and one lane: once per backup
/// passphrase set and per restore, so it can cost more than a sign-in, and
/// still fits a Raspberry Pi 3's memory.
pub const MEMORY_KIB: u32 = 64 * 1024;
pub const PASSES: u32 = 3;
pub const LANES: u32 = 1;
/// The most memory a bundle may ask for, so a backup from elsewhere can't
/// ask for more than a small computer has.
const MEMORY_KIB_AT_MOST: u32 = 1024 * 1024;
const PASSES_AT_MOST: u32 = 16;
const LANES_AT_MOST: u32 = 16;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;
/// A passphrase's least length, in characters (web.md's dialog says so).
pub const PASSPHRASE_AT_LEAST: usize = 12;
/// Its most, in bytes, so hashing it costs what it should.
pub const PASSPHRASE_AT_MOST: usize = 1024;

/// The server's two keys, as their files hold them. Never printed, and
/// wiped when dropped.
#[derive(Clone)]
pub struct KeyPair {
    pub identity: Zeroizing<[u8; KEY_LEN]>,
    pub secret: Zeroizing<[u8; KEY_LEN]>,
}

impl KeyPair {
    pub fn new(identity: [u8; KEY_LEN], secret: [u8; KEY_LEN]) -> Self {
        Self { identity: Zeroizing::new(identity), secret: Zeroizing::new(secret) }
    }

    /// A SHA-256 of both keys, for telling whether a bundle holds these.
    pub fn fingerprint(&self) -> Vec<u8> {
        let mut hash = Sha256::new();
        hash.update(FINGERPRINT);
        hash.update(self.identity.as_ref());
        hash.update(self.secret.as_ref());
        hash.finalize().to_vec()
    }
}

impl PartialEq for KeyPair {
    fn eq(&self, other: &Self) -> bool {
        self.fingerprint() == other.fingerprint()
    }
}

impl fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyPair(…)")
    }
}

/// A backup passphrase, as typed. Never printed, and wiped when dropped.
pub struct Passphrase(Zeroizing<String>);

impl Passphrase {
    pub fn new(passphrase: String) -> Self {
        Self(Zeroizing::new(passphrase))
    }

    fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    /// Whether it can be set: 12 characters at least, 1,024 bytes at most.
    pub fn check(&self) -> Result<(), crate::Invalid> {
        if self.0.chars().count() < PASSPHRASE_AT_LEAST {
            return Err(crate::Invalid::PassphraseTooShort);
        }
        if self.0.len() > PASSPHRASE_AT_MOST {
            return Err(crate::Invalid::PassphraseTooLong);
        }
        Ok(())
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(…)")
    }
}

/// The keys sealed with a passphrase, as the database keeps them.
#[derive(Clone, PartialEq, Eq)]
pub struct Bundle {
    pub salt: Vec<u8>,
    pub memory_kib: u32,
    pub passes: u32,
    pub lanes: u32,
    pub nonce: Vec<u8>,
    pub sealed: Vec<u8>,
    pub fingerprint: Vec<u8>,
}

impl fmt::Debug for Bundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Bundle(…)")
    }
}

/// The passphrase doesn't open the bundle, or the bundle is damaged: the
/// two can't be told apart, by design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the passphrase doesn't open the backup's keys")]
pub struct WrongPassphrase;

fn derive(
    passphrase: &Passphrase,
    salt: &[u8],
    memory_kib: u32,
    passes: u32,
    lanes: u32,
) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    if memory_kib > MEMORY_KIB_AT_MOST || passes > PASSES_AT_MOST || lanes > LANES_AT_MOST {
        return None;
    }
    let params = Params::new(memory_kib, passes, lanes, Some(KEY_LEN)).ok()?;
    let mut key = Zeroizing::new([0; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.bytes(), salt, key.as_mut())
        .ok()?;
    Some(key)
}

/// Seals `keys` with `passphrase`. Slow (Argon2id): run it off the async
/// threads.
pub fn seal(keys: &KeyPair, passphrase: &Passphrase, random: &dyn Random) -> Option<Bundle> {
    seal_with(keys, passphrase, random, MEMORY_KIB, PASSES, LANES)
}

pub(crate) fn seal_with(
    keys: &KeyPair,
    passphrase: &Passphrase,
    random: &dyn Random,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
) -> Option<Bundle> {
    let mut salt = [0; SALT_LEN];
    random.fill(&mut salt);
    let mut nonce = [0; NONCE_LEN];
    random.fill(&mut nonce);
    let key = derive(passphrase, &salt, memory_kib, passes, lanes)?;
    let mut plain = Zeroizing::new([0; 2 * KEY_LEN]);
    plain[..KEY_LEN].copy_from_slice(keys.identity.as_ref());
    plain[KEY_LEN..].copy_from_slice(keys.secret.as_ref());
    let sealed = XChaCha20Poly1305::new(&(*key).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: plain.as_ref(), aad: PURPOSE })
        .ok()?;
    Some(Bundle {
        salt: salt.to_vec(),
        memory_kib,
        passes,
        lanes,
        nonce: nonce.to_vec(),
        sealed,
        fingerprint: keys.fingerprint(),
    })
}

/// Opens `bundle` with `passphrase`. Slow (Argon2id): run it off the async
/// threads.
pub fn open(bundle: &Bundle, passphrase: &Passphrase) -> Result<KeyPair, WrongPassphrase> {
    let nonce: [u8; NONCE_LEN] = bundle.nonce.as_slice().try_into().map_err(|_| WrongPassphrase)?;
    let key =
        derive(passphrase, &bundle.salt, bundle.memory_kib, bundle.passes, bundle.lanes).ok_or(WrongPassphrase)?;
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new(&(*key).into())
            .decrypt(&XNonce::from(nonce), Payload { msg: &bundle.sealed, aad: PURPOSE })
            .map_err(|_| WrongPassphrase)?,
    );
    if plain.len() != 2 * KEY_LEN {
        return Err(WrongPassphrase);
    }
    let mut identity = [0; KEY_LEN];
    let mut secret = [0; KEY_LEN];
    identity.copy_from_slice(&plain[..KEY_LEN]);
    secret.copy_from_slice(&plain[KEY_LEN..]);
    let keys = KeyPair::new(identity, secret);
    identity.fill(0);
    secret.fill(0);
    Ok(keys)
}

#[cfg(test)]
pub(crate) mod tests {
    use context::SeededRandom;

    use super::*;

    /// Cheap parameters, for tests that seal many times.
    pub(crate) fn quick_seal(keys: &KeyPair, passphrase: &str) -> Bundle {
        seal_with(keys, &Passphrase::new(passphrase.into()), &SeededRandom::new(7), 64, 1, 1).unwrap()
    }

    #[test]
    fn the_right_passphrase_opens_the_keys_and_a_wrong_one_doesnt() {
        let keys = KeyPair::new([1; 32], [2; 32]);
        let bundle = quick_seal(&keys, "correct horse battery");
        let opened = open(&bundle, &Passphrase::new("correct horse battery".into())).unwrap();
        assert_eq!(opened, keys);
        assert_eq!(open(&bundle, &Passphrase::new("correct horse batterz".into())), Err(WrongPassphrase));
        let mut damaged = bundle.clone();
        damaged.sealed[3] ^= 1;
        assert_eq!(open(&damaged, &Passphrase::new("correct horse battery".into())), Err(WrongPassphrase));
        assert_eq!(bundle.fingerprint, keys.fingerprint());
    }

    #[test]
    fn a_bundle_asking_for_too_much_memory_is_refused() {
        let keys = KeyPair::new([1; 32], [2; 32]);
        let mut bundle = quick_seal(&keys, "correct horse battery");
        bundle.memory_kib = u32::MAX;
        assert_eq!(open(&bundle, &Passphrase::new("correct horse battery".into())), Err(WrongPassphrase));
    }

    #[test]
    fn the_real_parameters_seal_and_open() {
        let keys = KeyPair::new([3; 32], [4; 32]);
        let pass = Passphrase::new("a long enough passphrase".into());
        let bundle = seal(&keys, &pass, &SeededRandom::new(1)).unwrap();
        assert_eq!((bundle.memory_kib, bundle.passes, bundle.lanes), (MEMORY_KIB, PASSES, LANES));
        assert_eq!(open(&bundle, &pass).unwrap(), keys);
    }

    #[test]
    fn short_passphrases_are_refused_and_nothing_is_printed() {
        assert!(Passphrase::new("eleven char".into()).check().is_err());
        assert!(Passphrase::new("twelve chars".into()).check().is_ok());
        assert!(Passphrase::new("x".repeat(1025)).check().is_err());
        assert_eq!(format!("{:?}", Passphrase::new("secret words here".into())), "Passphrase(…)");
        assert_eq!(format!("{:?}", KeyPair::new([1; 32], [2; 32])), "KeyPair(…)");
    }
}
