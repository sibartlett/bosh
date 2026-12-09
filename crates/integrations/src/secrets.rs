//! Secrets: the settings an integration's schema marks, kept apart from the
//! rest and sealed with a key derived from the data folder's `secret.key`
//! ([integrations.md](../../../specs/integrations.md#settings-and-secrets)).
//!
//! A secret is never printed: [`Secret`]'s `Debug` shows only that it is
//! one, and [`Redactor`] takes every secret a connection has out of what it
//! logs or shows.

use std::collections::BTreeMap;
use std::fmt;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use context::Random;
use hkdf::Hkdf;
use sha2::Sha256;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

/// What the key for sealing secrets is derived for: a new purpose, or a new
/// way of sealing, gets a new name, so no key is used for two.
const PURPOSE: &[u8] = b"bosh integrations: connection secrets, XChaCha20-Poly1305, v1";
/// What a secret is shown as wherever it would appear.
pub const REDACTED: &str = "[secret]";
pub(crate) const NONCE_LEN: usize = 24;

/// The key secrets are sealed with, derived from `secret.key`. Never
/// printed, and wiped when dropped.
pub struct SecretKey(Zeroizing<[u8; 32]>);

impl SecretKey {
    /// The sealing key for the server whose `secret.key` holds `bytes`.
    pub fn derive(secret_key: &[u8; 32]) -> Self {
        let mut key = Zeroizing::new([0; 32]);
        // HKDF's expand fails only for an output longer than 255 hashes.
        let _ = Hkdf::<Sha256>::new(None, secret_key).expand(PURPOSE, key.as_mut());
        Self(key)
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&(*self.0).into())
    }

    /// Seals `value` as connection `id`'s secret `name`: only that pair
    /// opens it again.
    pub(crate) fn seal(&self, random: &dyn Random, id: Uuid, name: &str, value: &Secret) -> Sealed {
        let mut nonce = [0; NONCE_LEN];
        random.fill(&mut nonce);
        let aad = bound_to(id, name);
        // Sealing fails only for a message longer than XChaCha20 can count
        // (256 GiB); settings are checked far smaller than that.
        let sealed = self
            .cipher()
            .encrypt(&XNonce::from(nonce), Payload { msg: value.expose().as_bytes(), aad: &aad })
            .unwrap_or_default();
        Sealed { nonce: nonce.to_vec(), sealed }
    }

    /// Opens connection `id`'s secret `name`.
    pub(crate) fn open(&self, id: Uuid, name: &str, sealed: &Sealed) -> Result<Secret, Unreadable> {
        let nonce: [u8; NONCE_LEN] = sealed.nonce.as_slice().try_into().map_err(|_| Unreadable)?;
        let aad = bound_to(id, name);
        let mut plain = self
            .cipher()
            .decrypt(&XNonce::from(nonce), Payload { msg: &sealed.sealed, aad: &aad })
            .map_err(|_| Unreadable)?;
        let value = String::from_utf8(std::mem::take(&mut plain)).map_err(|err| {
            let mut bytes = err.into_bytes();
            bytes.zeroize();
            Unreadable
        });
        plain.zeroize();
        value.map(Secret::new)
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(…)")
    }
}

/// What a sealed secret is bound to: its connection and its name, so it
/// can't be moved to another and still open.
fn bound_to(id: Uuid, name: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(16 + name.len());
    aad.extend_from_slice(id.as_bytes());
    aad.extend_from_slice(name.as_bytes());
    aad
}

/// A secret as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sealed {
    pub nonce: Vec<u8>,
    pub sealed: Vec<u8>,
}

/// A secret couldn't be opened: it was sealed with another `secret.key`, or
/// it was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a saved secret can't be read: it was sealed with another secret.key, or changed since")]
pub struct Unreadable;

/// One secret's value. `Debug` never shows it, and it's wiped when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    /// The value, for the one place it's sent: never log or show it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// A connection's secrets, by their names in its settings.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secrets(BTreeMap<String, Secret>);

impl Secrets {
    pub fn new(secrets: BTreeMap<String, Secret>) -> Self {
        Self(secrets)
    }

    pub fn get(&self, name: &str) -> Option<&Secret> {
        self.0.get(name)
    }

    /// Their names, which may be shown.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What takes these secrets out of text.
    pub fn redactor(&self) -> Redactor {
        Redactor::new(self.0.values())
    }
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

/// Takes a connection's secrets out of text before it's logged or shown:
/// each as it is, and as it would be written in an address.
#[derive(Clone, Default)]
pub struct Redactor {
    /// Longest first, so a secret inside another is never left half shown.
    forms: Vec<Zeroizing<String>>,
}

impl Redactor {
    pub fn new<'a>(secrets: impl IntoIterator<Item = &'a Secret>) -> Self {
        let mut forms: Vec<Zeroizing<String>> = Vec::new();
        for secret in secrets {
            let value = secret.expose();
            if value.is_empty() {
                continue;
            }
            for form in written_forms(value) {
                if !forms.iter().any(|f| **f == form) {
                    forms.push(Zeroizing::new(form));
                }
            }
        }
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        Self { forms }
    }

    /// This one's secrets and `other`'s.
    pub fn joined(&self, other: &Redactor) -> Redactor {
        let mut forms = self.forms.clone();
        for form in &other.forms {
            if !forms.iter().any(|f| **f == **form) {
                forms.push(form.clone());
            }
        }
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        Self { forms }
    }

    /// `text` with every secret replaced by [`REDACTED`].
    pub fn redact(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for form in &self.forms {
            if text.contains(form.as_str()) {
                text = text.replace(form.as_str(), REDACTED);
            }
        }
        text
    }
}

/// `value` as it is, and as each part of an address writes it: a query
/// (form-encoded, and with `%20` for spaces), a path segment, and a user
/// name or password. Each part leaves different characters as they are.
fn written_forms(value: &str) -> Vec<String> {
    let query: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
    let mut forms = vec![value.to_owned(), query.replace('+', "%20"), query];
    if let Ok(mut url) = url::Url::parse("http://h/") {
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.clear().push(value);
        }
        if let Some(segment) = url.path().strip_prefix('/') {
            forms.push(segment.to_owned());
        }
        if url.set_username(value).is_ok() {
            forms.push(url.username().to_owned());
        }
        if url.set_password(Some(value)).is_ok()
            && let Some(password) = url.password()
        {
            forms.push(password.to_owned());
        }
    }
    forms
}

impl fmt::Debug for Redactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Redactor({} forms)", self.forms.len())
    }
}

#[cfg(test)]
mod tests {
    use context::SeededRandom;

    use super::*;

    fn key() -> SecretKey {
        SecretKey::derive(&[7; 32])
    }

    #[test]
    fn a_sealed_secret_opens_only_where_it_was_sealed() {
        let random = SeededRandom::new(1);
        let id = Uuid::from_u128(1);
        let password = Secret::new("hunter2".into());
        let sealed = key().seal(&random, id, "password", &password);
        assert!(!sealed.sealed.windows(7).any(|w| w == b"hunter2"), "sealed, not stored as it is");
        assert_eq!(key().open(id, "password", &sealed), Ok(password));

        assert_eq!(key().open(Uuid::from_u128(2), "password", &sealed), Err(Unreadable), "another connection");
        assert_eq!(key().open(id, "token", &sealed), Err(Unreadable), "another setting");
        assert_eq!(SecretKey::derive(&[8; 32]).open(id, "password", &sealed), Err(Unreadable), "another key");
        let mut changed = sealed.clone();
        changed.sealed[0] ^= 1;
        assert_eq!(key().open(id, "password", &changed), Err(Unreadable), "changed");
    }

    #[test]
    fn each_seal_is_different() {
        let random = SeededRandom::new(1);
        let id = Uuid::from_u128(1);
        let value = Secret::new("same".into());
        assert_ne!(key().seal(&random, id, "a", &value), key().seal(&random, id, "a", &value));
    }

    #[test]
    fn secrets_never_print() {
        let secrets = Secrets::new(BTreeMap::from([("password".into(), Secret::new("hunter2".into()))]));
        let printed = format!("{secrets:?} {:?} {:?}", secrets.get("password"), key());
        assert!(!printed.contains("hunter2") && !printed.contains("[7, 7"), "{printed}");
        assert!(printed.contains("password"), "names may be shown: {printed}");
    }

    #[test]
    fn the_redactor_takes_secrets_out_as_they_are_and_as_written_in_addresses() {
        let secrets = Secrets::new(BTreeMap::from([
            ("password".into(), Secret::new("p@ss word/1".into())),
            ("user".into(), Secret::new("p@ss".into())),
            ("empty".into(), Secret::new(String::new())),
        ]));
        let redactor = secrets.redactor();
        assert_eq!(redactor.redact("login p@ss word/1 ok"), "login [secret] ok", "the longer one first");
        assert_eq!(redactor.redact("http://h/get?password=p%40ss+word%2F1"), "http://h/get?password=[secret]");
        assert_eq!(redactor.redact("http://h/p%40ss%20word%2F1/x"), "http://h/[secret]/x");
        assert_eq!(redactor.redact("nothing here"), "nothing here", "an empty secret takes nothing out");

        // As the url crate writes it in each part of an address.
        let secret = Secret::new("abc def!@:".into());
        let redactor = Redactor::new([&secret]);
        let mut url = url::Url::parse("http://h/live/").unwrap();
        url.path_segments_mut().unwrap().pop_if_empty().push(secret.expose()).push("1.ts");
        url.query_pairs_mut().append_pair("password", secret.expose());
        url.set_username(secret.expose()).unwrap();
        url.set_password(Some(secret.expose())).unwrap();
        let written = url.as_str();
        assert_eq!(redactor.redact(written).matches(REDACTED).count(), 4, "{written}");
        assert!(!redactor.redact(written).contains("abc"), "{}", redactor.redact(written));
    }
}
