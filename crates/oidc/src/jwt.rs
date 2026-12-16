//! The ID token: a JWS in its compact form, its signature checked with a
//! key from the issuer's JWKS by an asymmetric algorithm only (never
//! `none`, never a shared secret), then its claims
//! ([accounts.md](../../../specs/accounts.md#openid-connect)).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::Value;

/// The leeway for the token's times: a minute, for clocks that drift.
pub(crate) const LEEWAY_SECS: i64 = 60;
/// The largest ID token read.
pub(crate) const TOKEN_AT_MOST: usize = 64 * 1024;

/// The algorithms a token may be signed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alg {
    Rs256,
    Rs384,
    Rs512,
    Ps256,
    Ps384,
    Ps512,
    Es256,
    Es384,
    EdDsa,
}

impl Alg {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "RS256" => Self::Rs256,
            "RS384" => Self::Rs384,
            "RS512" => Self::Rs512,
            "PS256" => Self::Ps256,
            "PS384" => Self::Ps384,
            "PS512" => Self::Ps512,
            "ES256" => Self::Es256,
            "ES384" => Self::Es384,
            "EdDSA" => Self::EdDsa,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Rs256 => "RS256",
            Self::Rs384 => "RS384",
            Self::Rs512 => "RS512",
            Self::Ps256 => "PS256",
            Self::Ps384 => "PS384",
            Self::Ps512 => "PS512",
            Self::Es256 => "ES256",
            Self::Es384 => "ES384",
            Self::EdDsa => "EdDSA",
        }
    }

    /// The key type (and curve) it needs.
    fn fits(self, key: &Jwk) -> bool {
        match self {
            Self::Rs256 | Self::Rs384 | Self::Rs512 | Self::Ps256 | Self::Ps384 | Self::Ps512 => key.kty == "RSA",
            Self::Es256 => key.kty == "EC" && key.crv.as_deref() == Some("P-256"),
            Self::Es384 => key.kty == "EC" && key.crv.as_deref() == Some("P-384"),
            Self::EdDsa => key.kty == "OKP" && key.crv.as_deref() == Some("Ed25519"),
        }
    }
}

/// A key from the issuer's JWKS.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Jwk {
    pub(crate) kty: String,
    #[serde(default)]
    pub(crate) kid: Option<String>,
    #[serde(default, rename = "use")]
    pub(crate) use_: Option<String>,
    #[serde(default)]
    pub(crate) alg: Option<String>,
    #[serde(default)]
    pub(crate) crv: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
}

/// The issuer's JWKS, as it's read: keys that can't be read are skipped.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Jwks {
    #[serde(default)]
    pub(crate) keys: Vec<Value>,
}

impl Jwks {
    /// Its signing keys.
    pub(crate) fn signing(&self) -> Vec<Jwk> {
        self.keys
            .iter()
            .filter_map(|k| serde_json::from_value::<Jwk>(k.clone()).ok())
            .filter(|k| k.use_.as_deref().is_none_or(|u| u == "sig"))
            .collect()
    }
}

/// A token, split and decoded, its signature not yet checked.
pub(crate) struct Unverified<'a> {
    alg: Alg,
    pub(crate) kid: Option<String>,
    signed: &'a [u8],
    signature: Vec<u8>,
    claims: Vec<u8>,
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    crit: Option<Value>,
}

/// Why a token was refused: for the log, never shown.
pub(crate) type Why = String;

fn decode(part: &str) -> Result<Vec<u8>, Why> {
    URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).map_err(|_| "a part isn't base64url".to_owned())
}

impl<'a> Unverified<'a> {
    pub(crate) fn parse(token: &'a str) -> Result<Self, Why> {
        if token.len() > TOKEN_AT_MOST {
            return Err("the ID token is too large".to_owned());
        }
        let mut parts = token.split('.');
        let (Some(header), Some(claims), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err("the ID token isn't a signed JWT".to_owned());
        };
        let header: Header =
            serde_json::from_slice(&decode(header)?).map_err(|_| "the ID token's header can't be read".to_owned())?;
        // An extension the token says must be understood isn't.
        if header.crit.is_some() {
            return Err("the ID token has critical extensions".to_owned());
        }
        let alg = Alg::of(&header.alg).ok_or_else(|| format!("the ID token is signed with {:?}", header.alg))?;
        let signed_len = token.len() - signature.len() - 1;
        Ok(Self {
            alg,
            kid: header.kid,
            signed: &token.as_bytes()[..signed_len],
            signature: decode(signature)?,
            claims: decode(claims)?,
        })
    }

    /// The keys from `keys` it could be signed by: its `kid`'s, or, with
    /// none, every key its algorithm fits.
    pub(crate) fn candidates<'k>(&self, keys: &'k [Jwk]) -> Vec<&'k Jwk> {
        keys.iter()
            .filter(|k| self.alg.fits(k))
            .filter(|k| k.alg.as_deref().is_none_or(|a| a == self.alg.name()))
            .filter(|k| match &self.kid {
                Some(kid) => k.kid.as_deref() == Some(kid),
                None => true,
            })
            .collect()
    }

    /// Its claims, once its signature is checked by one of `keys`.
    pub(crate) fn verify(&self, keys: &[&Jwk]) -> Result<Claims, Why> {
        if !keys.iter().any(|k| verify(self.alg, k, self.signed, &self.signature)) {
            return Err("the ID token's signature isn't by any of the issuer's keys".to_owned());
        }
        serde_json::from_slice(&self.claims).map_err(|_| "the ID token's claims can't be read".to_owned())
    }
}

fn verify(alg: Alg, key: &Jwk, message: &[u8], sig: &[u8]) -> bool {
    verified(alg, key, message, sig).is_some()
}

fn verified(alg: Alg, key: &Jwk, message: &[u8], sig: &[u8]) -> Option<()> {
    let part = |p: &Option<String>| p.as_deref().and_then(|p| decode(p).ok());
    let ok = match alg {
        Alg::Rs256 | Alg::Rs384 | Alg::Rs512 | Alg::Ps256 | Alg::Ps384 | Alg::Ps512 => {
            // Some providers' numbers carry a leading zero byte (a sign
            // byte), which ring doesn't take.
            let unsigned = |b: Vec<u8>| b.iter().position(|&x| x != 0).map(|at| b[at..].to_vec());
            let (n, e) = (unsigned(part(&key.n)?)?, unsigned(part(&key.e)?)?);
            let params = match alg {
                Alg::Rs256 => &signature::RSA_PKCS1_2048_8192_SHA256,
                Alg::Rs384 => &signature::RSA_PKCS1_2048_8192_SHA384,
                Alg::Rs512 => &signature::RSA_PKCS1_2048_8192_SHA512,
                Alg::Ps256 => &signature::RSA_PSS_2048_8192_SHA256,
                Alg::Ps384 => &signature::RSA_PSS_2048_8192_SHA384,
                _ => &signature::RSA_PSS_2048_8192_SHA512,
            };
            RsaPublicKeyComponents { n: &n, e: &e }.verify(params, message, sig).is_ok()
        }
        Alg::Es256 | Alg::Es384 => {
            let (x, y) = (part(&key.x)?, part(&key.y)?);
            let (len, params) = match alg {
                Alg::Es256 => (32, &signature::ECDSA_P256_SHA256_FIXED),
                _ => (48, &signature::ECDSA_P384_SHA384_FIXED),
            };
            if x.len() != len || y.len() != len {
                return None;
            }
            let point = [&[4u8][..], &x, &y].concat();
            UnparsedPublicKey::new(params, point).verify(message, sig).is_ok()
        }
        Alg::EdDsa => {
            let x = part(&key.x)?;
            UnparsedPublicKey::new(&signature::ED25519, x).verify(message, sig).is_ok()
        }
    };
    ok.then_some(())
}

/// A string, or a list of them, as `aud`, `amr` and `groups` may be.
/// Anything else (`null`, an object, a number) reads as none, so one odd
/// claim doesn't refuse the whole token.
#[derive(Debug, Clone, Default)]
pub(crate) enum OneOrMany {
    One(String),
    Many(Vec<Value>),
    #[default]
    None,
}

impl<'de> Deserialize<'de> for OneOrMany {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::String(s) => Self::One(s),
            Value::Array(v) => Self::Many(v),
            _ => Self::None,
        })
    }
}

/// A string claim; anything else reads as none.
fn lenient_string<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(s) => Some(s),
        _ => None,
    })
}

impl OneOrMany {
    pub(crate) fn strings(&self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s.clone()],
            Self::Many(v) => v.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            Self::None => Vec::new(),
        }
    }
}

/// What the ID token (or userinfo) says.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct Claims {
    #[serde(default)]
    pub(crate) iss: Option<String>,
    #[serde(default)]
    pub(crate) sub: Option<String>,
    #[serde(default)]
    pub(crate) aud: OneOrMany,
    #[serde(default)]
    pub(crate) azp: Option<String>,
    #[serde(default)]
    pub(crate) exp: Option<f64>,
    #[serde(default)]
    pub(crate) iat: Option<f64>,
    #[serde(default)]
    pub(crate) nonce: Option<String>,
    #[serde(default)]
    pub(crate) auth_time: Option<f64>,
    #[serde(default)]
    pub(crate) amr: OneOrMany,
    #[serde(default, deserialize_with = "lenient_string")]
    pub(crate) preferred_username: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) groups: Option<OneOrMany>,
}

/// What the claims are checked against.
pub(crate) struct Expected<'a> {
    pub(crate) issuer: &'a str,
    pub(crate) client_id: &'a str,
    pub(crate) nonce: &'a str,
    /// Now, in seconds.
    pub(crate) now: i64,
}

impl Claims {
    /// Checks the ID token's claims: the issuer exactly, the client in its
    /// audience (and `azp` it, where given), not expired nor issued in the
    /// future (a minute's leeway), and the flow's nonce.
    pub(crate) fn check(&self, expected: &Expected<'_>) -> Result<(), Why> {
        if self.iss.as_deref() != Some(expected.issuer) {
            return Err("the ID token is from another issuer".to_owned());
        }
        let audience = self.aud.strings();
        if !audience.iter().any(|a| a == expected.client_id) {
            return Err("the ID token isn't for this client".to_owned());
        }
        match &self.azp {
            Some(azp) if azp != expected.client_id => return Err("the ID token's azp is another client".to_owned()),
            None if audience.len() > 1 => return Err("the ID token has other audiences and no azp".to_owned()),
            _ => {}
        }
        let exp = self.exp.ok_or("the ID token has no exp")?;
        if (exp as i64) + LEEWAY_SECS <= expected.now {
            return Err("the ID token has expired".to_owned());
        }
        let iat = self.iat.ok_or("the ID token has no iat")?;
        if (iat as i64) - LEEWAY_SECS > expected.now {
            return Err("the ID token was issued in the future".to_owned());
        }
        if self.nonce.as_deref() != Some(expected.nonce) {
            return Err("the ID token's nonce isn't the flow's".to_owned());
        }
        match self.sub.as_deref() {
            Some(sub) if !sub.is_empty() && sub.len() <= 255 => Ok(()),
            _ => Err("the ID token has no usable sub".to_owned()),
        }
    }

    /// Whether `amr` says a second factor was used: `mfa`, or two methods
    /// or more (a password and a code, say).
    pub(crate) fn second_factor(&self) -> bool {
        let mut methods = self.amr.strings();
        methods.sort();
        methods.dedup();
        methods.iter().any(|m| m == "mfa") || methods.len() >= 2
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn claims(json: Value) -> Claims {
        serde_json::from_value(json).unwrap()
    }

    fn expected(now: i64) -> Expected<'static> {
        Expected { issuer: "https://id.example", client_id: "bosh", nonce: "n1", now }
    }

    #[test]
    fn the_claims_are_checked() {
        let good = serde_json::json!({
            "iss": "https://id.example", "sub": "s1", "aud": "bosh", "exp": 1000, "iat": 900, "nonce": "n1"
        });
        assert!(claims(good.clone()).check(&expected(950)).is_ok());
        assert!(claims(good.clone()).check(&expected(1059)).is_ok(), "a minute's leeway after exp");
        assert!(claims(good.clone()).check(&expected(1060)).is_err());
        assert!(claims(good.clone()).check(&expected(839)).is_err(), "issued more than a minute ahead");
        let with = |k: &str, v: Value| {
            let mut c = good.clone();
            c[k] = v;
            claims(c)
        };
        assert!(with("iss", "https://id.example/".into()).check(&expected(950)).is_err(), "exactly");
        assert!(with("nonce", "n2".into()).check(&expected(950)).is_err());
        assert!(with("nonce", Value::Null).check(&expected(950)).is_err());
        assert!(with("aud", "other".into()).check(&expected(950)).is_err());
        assert!(with("aud", serde_json::json!(["other", "bosh"])).check(&expected(950)).is_err(), "needs azp");
        let mut both = good.clone();
        both["aud"] = serde_json::json!(["other", "bosh"]);
        both["azp"] = "bosh".into();
        assert!(claims(both.clone()).check(&expected(950)).is_ok());
        both["azp"] = "other".into();
        assert!(claims(both).check(&expected(950)).is_err());
        assert!(with("sub", "".into()).check(&expected(950)).is_err());
        assert!(with("exp", Value::Null).check(&expected(950)).is_err());
    }

    #[test]
    fn amr_says_whether_a_second_factor_was_used() {
        assert!(!claims(serde_json::json!({ "amr": ["pwd"] })).second_factor());
        assert!(!claims(serde_json::json!({ "amr": ["pwd", "pwd"] })).second_factor());
        assert!(claims(serde_json::json!({ "amr": ["pwd", "otp"] })).second_factor());
        assert!(claims(serde_json::json!({ "amr": ["mfa"] })).second_factor());
        assert!(!claims(serde_json::json!({})).second_factor());
    }

    #[test]
    fn none_and_shared_secret_algorithms_are_refused() {
        let token = |alg: &str| {
            let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"{alg}"}}"#));
            format!("{header}.e30.")
        };
        assert!(Unverified::parse(&token("none")).is_err());
        assert!(Unverified::parse(&token("HS256")).is_err());
        assert!(Unverified::parse(&token("ES256")).is_ok());
        assert!(Unverified::parse("a.b").is_err());
        let crit = URL_SAFE_NO_PAD.encode(r#"{"alg":"ES256","crit":["b64"]}"#);
        assert!(Unverified::parse(&format!("{crit}.e30.")).is_err());
    }
}
