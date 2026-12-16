//! A provider of the test's own, on this computer over plain HTTP (a
//! private address, so allowed): discovery, its keys, the token endpoint
//! and userinfo, each answering as the test sets it.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::SystemRandom;
use ring::signature::{self, EcdsaKeyPair, Ed25519KeyPair, KeyPair, RsaKeyPair};
use serde_json::{Value, json};

pub(crate) const CLIENT_ID: &str = "bosh";
pub(crate) const CODE: &str = "the-code";

/// A signing key, and its id.
pub(crate) enum Key {
    Es256(String, EcdsaKeyPair),
    Ed25519(String, Ed25519KeyPair),
    Rs256(String, RsaKeyPair),
}

impl Key {
    pub(crate) fn es256(kid: &str) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        Self::Es256(kid.to_owned(), pair)
    }

    pub(crate) fn ed25519(kid: &str) -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Self::Ed25519(kid.to_owned(), Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap())
    }

    /// A 2048-bit key made for these tests alone (ring makes no RSA keys).
    pub(crate) fn rs256(kid: &str) -> Self {
        let pair = RsaKeyPair::from_pkcs8(include_bytes!("keys/rsa-2048.pk8")).unwrap();
        Self::Rs256(kid.to_owned(), pair)
    }

    fn kid(&self) -> &str {
        match self {
            Self::Es256(kid, _) | Self::Ed25519(kid, _) | Self::Rs256(kid, _) => kid,
        }
    }

    fn jwk(&self) -> Value {
        let b64 = |b: &[u8]| URL_SAFE_NO_PAD.encode(b);
        match self {
            Self::Es256(kid, pair) => {
                let point = pair.public_key().as_ref();
                json!({ "kty": "EC", "crv": "P-256", "kid": kid, "use": "sig", "alg": "ES256",
                        "x": b64(&point[1..33]), "y": b64(&point[33..]) })
            }
            Self::Ed25519(kid, pair) => {
                json!({ "kty": "OKP", "crv": "Ed25519", "kid": kid, "x": b64(pair.public_key().as_ref()) })
            }
            Self::Rs256(kid, pair) => {
                let public = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(pair.public());
                json!({ "kty": "RSA", "kid": kid, "alg": "RS256", "n": b64(&public.n), "e": b64(&public.e) })
            }
        }
    }

    /// `claims` as a compact JWS signed by this key.
    pub(crate) fn sign(&self, claims: &Value) -> String {
        let alg = match self {
            Self::Es256(..) => "ES256",
            Self::Ed25519(..) => "EdDSA",
            Self::Rs256(..) => "RS256",
        };
        let header = json!({ "alg": alg, "kid": self.kid(), "typ": "JWT" });
        let signed =
            format!("{}.{}", URL_SAFE_NO_PAD.encode(header.to_string()), URL_SAFE_NO_PAD.encode(claims.to_string()));
        let rng = SystemRandom::new();
        let signature = match self {
            Self::Es256(_, pair) => pair.sign(&rng, signed.as_bytes()).unwrap().as_ref().to_vec(),
            Self::Ed25519(_, pair) => pair.sign(signed.as_bytes()).as_ref().to_vec(),
            Self::Rs256(_, pair) => {
                let mut out = vec![0; pair.public().modulus_len()];
                pair.sign(&signature::RSA_PKCS1_SHA256, &rng, signed.as_bytes(), &mut out).unwrap();
                out
            }
        };
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}

/// What the provider answers, as the test sets it.
pub(crate) struct Provider {
    /// The issuer it names itself as; its address unless a test changes it.
    pub(crate) issuer: String,
    /// The keys its JWKS lists.
    pub(crate) keys: Vec<Arc<Key>>,
    /// The key that signs its ID tokens.
    pub(crate) signer: Arc<Key>,
    /// The ID token's claims, to which `nonce` is added.
    pub(crate) claims: Value,
    /// Answered by the token endpoint in place of tokens.
    pub(crate) token_error: Option<(StatusCode, &'static str)>,
    /// Userinfo's answer.
    pub(crate) userinfo: Value,
    /// The nonce the ID token carries.
    pub(crate) nonce: String,
    /// What the token endpoint was sent: its form and authorization.
    pub(crate) token_requests: Vec<(String, Option<String>)>,
    pub(crate) jwks_reads: usize,
    pub(crate) discovery_extra: Value,
}

pub(crate) type Shared = Arc<Mutex<Provider>>;

/// A provider, listening: its address and what it answers.
pub(crate) async fn start(now_secs: i64) -> (String, Shared) {
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let signer = Arc::new(Key::es256("k1"));
    let provider = Arc::new(Mutex::new(Provider {
        issuer: address.clone(),
        keys: vec![signer.clone()],
        signer,
        claims: json!({
            "iss": address, "sub": "subject-1", "aud": CLIENT_ID, "exp": now_secs + 300, "iat": now_secs,
            "auth_time": now_secs - 10, "preferred_username": "ada", "amr": ["pwd", "otp"],
            "groups": ["bosh-admins", "family"],
        }),
        token_error: None,
        userinfo: json!({}),
        nonce: String::new(),
        token_requests: Vec::new(),
        jwks_reads: 0,
        discovery_extra: json!({}),
    }));
    let router = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(jwks))
        .route("/token", post(token))
        .route("/userinfo", get(userinfo))
        .with_state(provider.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (address, provider)
}

async fn discovery(State(state): State<Shared>, headers: HeaderMap) -> Json<Value> {
    let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
    let at = format!("http://{host}");
    let (issuer, extra) = {
        let p = state.lock().unwrap();
        (p.issuer.clone(), p.discovery_extra.clone())
    };
    let mut doc = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{at}/authorize?tenant=home"),
        "token_endpoint": format!("{at}/token"),
        "jwks_uri": format!("{at}/jwks"),
        "userinfo_endpoint": format!("{at}/userinfo"),
        "end_session_endpoint": format!("{at}/end-session"),
        "scopes_supported": ["openid", "profile", "email", "groups"],
        "response_types_supported": ["code"],
        "code_challenge_methods_supported": ["S256"],
    });
    if let (Some(doc), Some(extra)) = (doc.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            doc.insert(k.clone(), v.clone());
        }
    }
    Json(doc)
}

async fn jwks(State(state): State<Shared>) -> Json<Value> {
    let mut p = state.lock().unwrap();
    p.jwks_reads += 1;
    Json(json!({ "keys": p.keys.iter().map(|k| k.jwk()).collect::<Vec<_>>() }))
}

async fn token(State(state): State<Shared>, headers: HeaderMap, body: String) -> Response {
    let mut p = state.lock().unwrap();
    let authorization = headers.get("authorization").and_then(|h| h.to_str().ok()).map(str::to_owned);
    p.token_requests.push((body.clone(), authorization));
    if let Some((status, error)) = p.token_error {
        return (status, Json(json!({ "error": error }))).into_response();
    }
    if !body.split('&').any(|pair| pair == format!("code={CODE}")) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response();
    }
    let mut claims = p.claims.clone();
    claims["nonce"] = p.nonce.clone().into();
    let id_token = p.signer.sign(&claims);
    Json(json!({ "id_token": id_token, "access_token": "access-1", "token_type": "Bearer" })).into_response()
}

async fn userinfo(State(state): State<Shared>, headers: HeaderMap) -> Response {
    if headers.get("authorization").and_then(|h| h.to_str().ok()) != Some("Bearer access-1") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(state.lock().unwrap().userinfo.clone()).into_response()
}
