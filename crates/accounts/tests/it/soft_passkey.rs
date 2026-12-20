//! A passkey authenticator in software, as a browser and its device would
//! be: it makes a P-256 key for a site, keeps it with the account's user
//! handle (a discoverable credential), and signs challenges with it, with a
//! counter that goes up. Its answers can be made wrong on purpose: another
//! origin, another site's name, a counter gone back. Shared with the API's
//! tests.

#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{DerSignature, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Keys made so far, by every authenticator: each a new one.
static MADE: AtomicU8 = AtomicU8::new(0);

/// A credential the authenticator keeps.
struct Credential {
    key: SigningKey,
    rp_id: String,
    user_handle: Vec<u8>,
    counter: u32,
}

/// The authenticator, at `origin` (what the browser says the page is).
pub struct SoftPasskey {
    pub origin: String,
    credentials: HashMap<Vec<u8>, Credential>,
    /// The counter each answer carries, in place of the next one.
    pub counter_override: Option<u32>,
    /// The site name hashed into answers, in place of the credential's.
    pub rp_id_override: Option<String>,
}

impl SoftPasskey {
    pub fn at(origin: &str) -> Self {
        Self { origin: origin.to_owned(), credentials: HashMap::new(), counter_override: None, rp_id_override: None }
    }

    /// Makes a passkey from `options` (`navigator.credentials.create`'s,
    /// as the server gave them): the browser's answer.
    pub fn create(&mut self, options: &Value) -> Value {
        let public = &options["publicKey"];
        let rp_id = public["rp"]["id"].as_str().unwrap().to_owned();
        let challenge = public["challenge"].as_str().unwrap();
        let user_handle = decode(public["user"]["id"].as_str().unwrap());
        let made = MADE.fetch_add(1, Ordering::Relaxed).wrapping_add(1).max(1);
        let key = SigningKey::from_slice(&[made; 32]).unwrap();
        let cred_id: Vec<u8> = Sha256::digest([b"credential".as_slice(), &[made]].concat()).to_vec();
        let point = key.verifying_key().to_sec1_point(false);
        let cose = cbor_map(vec![
            (cbor_int(1), cbor_int(2)),  // kty: EC2
            (cbor_int(3), cbor_int(-7)), // alg: ES256
            (cbor_int(-1), cbor_int(1)), // crv: P-256
            (cbor_int(-2), cbor_bytes(point.x().unwrap())),
            (cbor_int(-3), cbor_bytes(point.y().unwrap())),
        ]);
        let mut auth_data = self.rp_hash(&rp_id);
        auth_data.push(0x01 | 0x04 | 0x40); // present, verified, credential data
        auth_data.extend_from_slice(&0u32.to_be_bytes());
        auth_data.extend_from_slice(&[0; 16]); // AAGUID
        auth_data.extend_from_slice(&u16::try_from(cred_id.len()).unwrap().to_be_bytes());
        auth_data.extend_from_slice(&cred_id);
        auth_data.extend_from_slice(&cose);
        let attestation = cbor_map(vec![
            (cbor_text("fmt"), cbor_text("none")),
            (cbor_text("attStmt"), cbor_map(vec![])),
            (cbor_text("authData"), cbor_bytes(&auth_data)),
        ]);
        let client_data = self.client_data("webauthn.create", challenge);
        self.credentials.insert(cred_id.clone(), Credential { key, rp_id, user_handle, counter: 0 });
        json!({
            "id": URL_SAFE_NO_PAD.encode(&cred_id),
            "rawId": URL_SAFE_NO_PAD.encode(&cred_id),
            "type": "public-key",
            "response": {
                "attestationObject": URL_SAFE_NO_PAD.encode(attestation),
                "clientDataJSON": URL_SAFE_NO_PAD.encode(client_data),
            },
            "extensions": {},
        })
    }

    /// Signs the challenge in `options` (`navigator.credentials.get`'s)
    /// with a passkey for its site: one it allows, or any kept for the site
    /// where it allows any.
    pub fn get(&mut self, options: &Value) -> Value {
        let public = &options["publicKey"];
        let rp_id = public["rpId"].as_str().unwrap().to_owned();
        let allowed: Vec<Vec<u8>> = public["allowCredentials"]
            .as_array()
            .map(|list| list.iter().map(|c| decode(c["id"].as_str().unwrap())).collect())
            .unwrap_or_default();
        let cred_id = self
            .credentials
            .iter()
            .filter(|(id, c)| c.rp_id == rp_id && (allowed.is_empty() || allowed.contains(id)))
            .map(|(id, _)| id.clone())
            .min()
            .expect("a passkey for the site");
        self.sign(&cred_id, public["challenge"].as_str().unwrap())
    }

    /// Signs `challenge` with the passkey `cred_id`.
    pub fn sign(&mut self, cred_id: &[u8], challenge: &str) -> Value {
        let rp_override = self.rp_id_override.clone();
        let counter_override = self.counter_override;
        let credential = self.credentials.get_mut(cred_id).unwrap();
        credential.counter += 1;
        let counter = counter_override.unwrap_or(credential.counter);
        let rp_id = rp_override.unwrap_or_else(|| credential.rp_id.clone());
        let mut auth_data = Sha256::digest(rp_id.as_bytes()).to_vec();
        auth_data.push(0x01 | 0x04);
        auth_data.extend_from_slice(&counter.to_be_bytes());
        let client_data = serde_json::to_vec(&json!({
            "type": "webauthn.get",
            "challenge": challenge,
            "origin": self.origin,
            "crossOrigin": false,
        }))
        .unwrap();
        let signed = [auth_data.as_slice(), &Sha256::digest(&client_data)].concat();
        let signature: DerSignature = credential.key.sign(&signed);
        let user_handle = credential.user_handle.clone();
        json!({
            "id": URL_SAFE_NO_PAD.encode(cred_id),
            "rawId": URL_SAFE_NO_PAD.encode(cred_id),
            "type": "public-key",
            "response": {
                "authenticatorData": URL_SAFE_NO_PAD.encode(&auth_data),
                "clientDataJSON": URL_SAFE_NO_PAD.encode(&client_data),
                "signature": URL_SAFE_NO_PAD.encode(signature.as_bytes()),
                "userHandle": URL_SAFE_NO_PAD.encode(user_handle),
            },
            "extensions": {},
        })
    }

    /// The ids of the passkeys it keeps.
    pub fn ids(&self) -> Vec<Vec<u8>> {
        let mut ids: Vec<_> = self.credentials.keys().cloned().collect();
        ids.sort();
        ids
    }

    fn rp_hash(&self, rp_id: &str) -> Vec<u8> {
        Sha256::digest(self.rp_id_override.as_deref().unwrap_or(rp_id).as_bytes()).to_vec()
    }

    fn client_data(&self, kind: &str, challenge: &str) -> Vec<u8> {
        serde_json::to_vec(
            &json!({ "type": kind, "challenge": challenge, "origin": self.origin, "crossOrigin": false }),
        )
        .unwrap()
    }
}

fn decode(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).unwrap()
}

// CBOR, as much as an attestation needs (RFC 8949).

fn cbor_head(major: u8, value: u64) -> Vec<u8> {
    let major = major << 5;
    match value {
        0..=23 => vec![major | u8::try_from(value).unwrap()],
        24..=0xff => vec![major | 24, u8::try_from(value).unwrap()],
        0x100..=0xffff => [vec![major | 25], u16::try_from(value).unwrap().to_be_bytes().to_vec()].concat(),
        _ => [vec![major | 26], u32::try_from(value).unwrap().to_be_bytes().to_vec()].concat(),
    }
}

fn cbor_int(value: i64) -> Vec<u8> {
    if value >= 0 { cbor_head(0, value.unsigned_abs()) } else { cbor_head(1, (-1 - value).unsigned_abs()) }
}

fn cbor_bytes(bytes: &[u8]) -> Vec<u8> {
    [cbor_head(2, bytes.len() as u64), bytes.to_vec()].concat()
}

fn cbor_text(text: &str) -> Vec<u8> {
    [cbor_head(3, text.len() as u64), text.as_bytes().to_vec()].concat()
}

fn cbor_map(entries: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<u8> {
    let mut out = cbor_head(5, entries.len() as u64);
    for (key, value) in entries {
        out.extend(key);
        out.extend(value);
    }
    out
}
