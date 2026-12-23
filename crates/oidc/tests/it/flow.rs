//! A sign-in through the fake provider, start to identity, and each check
//! that refuses one.

use std::sync::Arc;

use accounts::sso::{Ask, Callback, FlowSecrets, Kind, KindError, KindProvider, VerifiedIdentity};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use context::{Context, ManualClock, SeededRandom};
use oidc::Oidc;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::fake::{self, CLIENT_ID, CODE, Key, Shared};

const NOW: u64 = 1_800_000_000;
const REDIRECT: &str = "https://bosh.example/api/v1/auth/sso/callback";

struct Setup {
    oidc: Oidc,
    clock: Arc<ManualClock>,
    settings: Value,
    provider: Shared,
    flow: FlowSecrets,
}

async fn setup() -> Setup {
    let (address, provider) = fake::start(NOW as i64).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let oidc = Oidc::new(Context::new(clock.clone(), Arc::new(SeededRandom::new(1)))).unwrap();
    let flow = FlowSecrets { state: "s".repeat(64), nonce: "n".repeat(64), verifier: "v".repeat(64) };
    provider.lock().unwrap().nonce = flow.nonce.clone();
    let settings = oidc.check(&json!({ "issuer": address, "client_id": CLIENT_ID })).await.unwrap();
    Setup { oidc, clock, settings, provider, flow }
}

impl Setup {
    fn kind_provider(&self, secret: Option<&'static str>) -> KindProvider<'_> {
        KindProvider { id: Uuid::nil(), settings: &self.settings, secret, redirect: REDIRECT }
    }

    fn callback(&self, extra: &[(&str, &str)]) -> Callback {
        let mut params = vec![("state".to_owned(), self.flow.state.clone()), ("code".to_owned(), CODE.to_owned())];
        params.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
        Callback { params }
    }

    async fn finish(&self, callback: &Callback) -> Result<VerifiedIdentity, KindError> {
        self.oidc.finish(self.kind_provider(Some("s3cret:&")), &self.flow, callback).await
    }

    fn set(&self, claim: &str, value: Value) {
        self.provider.lock().unwrap().claims[claim] = value;
    }
}

fn query(address: &str) -> Vec<(String, String)> {
    Url::parse(address).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

fn param<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
    query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

#[tokio::test]
async fn a_sign_in_starts_with_pkce_state_and_nonce() {
    let s = setup().await;
    let address = s.oidc.start(s.kind_provider(None), &s.flow, Ask::default()).await.unwrap();
    assert!(address.contains("/authorize?"), "{address}");
    let q = query(&address);
    assert_eq!(param(&q, "tenant"), Some("home"), "the endpoint's own query is kept");
    assert_eq!(param(&q, "response_type"), Some("code"));
    assert_eq!(param(&q, "client_id"), Some(CLIENT_ID));
    assert_eq!(param(&q, "redirect_uri"), Some(REDIRECT));
    assert_eq!(param(&q, "scope"), Some("openid profile groups"));
    assert_eq!(param(&q, "state"), Some(s.flow.state.as_str()));
    assert_eq!(param(&q, "nonce"), Some(s.flow.nonce.as_str()));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(s.flow.verifier.as_bytes()));
    assert_eq!(param(&q, "code_challenge"), Some(challenge.as_str()));
    assert_eq!(param(&q, "code_challenge_method"), Some("S256"));
    assert_eq!(param(&q, "prompt"), None);

    let fresh = s.oidc.start(s.kind_provider(None), &s.flow, Ask { fresh: true, show_sign_in: false }).await.unwrap();
    let q = query(&fresh);
    assert_eq!((param(&q, "prompt"), param(&q, "max_age")), (Some("login"), Some("0")), "confirming");
    let again = s.oidc.start(s.kind_provider(None), &s.flow, Ask { fresh: false, show_sign_in: true }).await.unwrap();
    let q = query(&again);
    assert_eq!((param(&q, "prompt"), param(&q, "max_age")), (Some("login"), None), "choosing another account");
}

#[tokio::test]
async fn the_callback_gives_the_verified_identity() {
    let s = setup().await;
    let identity = s.finish(&s.callback(&[])).await.unwrap();
    assert_eq!(identity.subject, "subject-1");
    assert_eq!(identity.name.as_deref(), Some("ada"));
    assert_eq!(identity.groups, ["bosh-admins", "family"]);
    assert!(identity.second_factor, "amr: pwd and otp");
    assert_eq!(identity.auth_time, Some((NOW as i64 - 10) * 1000));
    assert!(identity.sign_out_hint.is_some_and(|t| t.split('.').count() == 3), "the ID token, as the hint");

    let (form, authorization) = s.provider.lock().unwrap().token_requests[0].clone();
    assert!(form.contains("grant_type=authorization_code"), "{form}");
    assert!(form.contains(&format!("code_verifier={}", s.flow.verifier)), "{form}");
    assert!(!form.contains("s3cret"), "the secret goes as HTTP Basic: {form}");
    // RFC 6749 § 2.3.1: the id and secret each form-encoded first.
    let basic = base64::engine::general_purpose::STANDARD.encode("bosh:s3cret%3A%26");
    assert_eq!(authorization, Some(format!("Basic {basic}")));
}

#[tokio::test]
async fn the_secret_goes_in_the_form_where_the_endpoint_wants_it_there() {
    let s = setup().await;
    s.provider.lock().unwrap().discovery_extra =
        json!({ "token_endpoint_auth_methods_supported": ["client_secret_post"] });
    // The discovery document read again, as it would be an hour later.
    s.clock.advance(std::time::Duration::from_secs(2 * 60 * 60));
    s.set("exp", json!(NOW + 3 * 60 * 60));
    s.set("iat", json!(NOW + 2 * 60 * 60));
    s.finish(&s.callback(&[])).await.unwrap();
    let (form, authorization) = s.provider.lock().unwrap().token_requests[0].clone();
    assert!(form.contains("client_id=bosh") && form.contains("client_secret=s3cret%3A%26"), "{form}");
    assert_eq!(authorization, None);
}

#[tokio::test]
async fn each_algorithm_is_checked_by_its_key() {
    for key in [Key::ed25519("ed"), Key::rs256("rsa"), Key::es256("ec")] {
        let s = setup().await;
        let key = Arc::new(key);
        {
            let mut p = s.provider.lock().unwrap();
            p.keys.push(key.clone());
            p.signer = key;
        }
        s.finish(&s.callback(&[])).await.unwrap();
    }
}

#[tokio::test]
async fn a_token_signed_by_another_key_is_refused() {
    let s = setup().await;
    // Signed by a key the JWKS doesn't list, under a listed key's id.
    s.provider.lock().unwrap().signer = Arc::new(Key::es256("k1"));
    assert!(matches!(s.finish(&s.callback(&[])).await, Err(KindError::Refused(_))));
}

#[tokio::test]
async fn a_rotated_key_is_read_again_but_not_for_every_token() {
    let s = setup().await;
    s.finish(&s.callback(&[])).await.unwrap();
    assert_eq!(s.provider.lock().unwrap().jwks_reads, 1);
    let rotated = Arc::new(Key::es256("k2"));
    s.clock.advance(std::time::Duration::from_secs(31));
    {
        let mut p = s.provider.lock().unwrap();
        p.keys = vec![rotated.clone()];
        p.signer = rotated;
    }
    s.finish(&s.callback(&[])).await.unwrap();
    assert_eq!(s.provider.lock().unwrap().jwks_reads, 2, "read again for the new kid");
    // A token naming a key the provider doesn't have: read again at most
    // every 30 seconds.
    s.provider.lock().unwrap().signer = Arc::new(Key::es256("k3"));
    assert!(s.finish(&s.callback(&[])).await.is_err());
    assert!(s.finish(&s.callback(&[])).await.is_err());
    assert_eq!(s.provider.lock().unwrap().jwks_reads, 2, "just read: not again");
}

#[tokio::test]
async fn a_key_rotated_under_the_same_id_is_read_again() {
    let s = setup().await;
    s.finish(&s.callback(&[])).await.unwrap();
    let same_kid = Arc::new(Key::es256("k1"));
    s.clock.advance(std::time::Duration::from_secs(31));
    {
        let mut p = s.provider.lock().unwrap();
        p.keys = vec![same_kid.clone()];
        p.signer = same_kid;
    }
    s.finish(&s.callback(&[])).await.unwrap();
    assert_eq!(s.provider.lock().unwrap().jwks_reads, 2, "the old key didn't check it: read again");
}

#[tokio::test]
async fn keys_are_read_again_after_an_hour() {
    let s = setup().await;
    s.finish(&s.callback(&[])).await.unwrap();
    s.clock.advance(std::time::Duration::from_secs(60 * 60 + 1));
    s.set("iat", json!(NOW + 60 * 60 + 1));
    s.set("exp", json!(NOW + 2 * 60 * 60));
    s.finish(&s.callback(&[])).await.unwrap();
    assert_eq!(s.provider.lock().unwrap().jwks_reads, 2);
}

#[tokio::test]
async fn an_odd_optional_claim_reads_as_none() {
    let s = setup().await;
    s.set("amr", Value::Null);
    s.set("groups", json!({ "admins": true }));
    s.set("name", json!(5));
    let identity = s.finish(&s.callback(&[])).await.unwrap();
    assert!(identity.groups.is_empty() && !identity.second_factor);
}

#[tokio::test]
async fn the_claims_must_be_the_flows() {
    let cases: [(&str, Value); 6] = [
        ("iss", json!("http://another.example")),
        ("aud", json!("another-client")),
        ("nonce", Value::Null),
        ("exp", json!(NOW - 61)),
        ("iat", json!(NOW + 61)),
        ("sub", json!("")),
    ];
    for (claim, value) in cases {
        let s = setup().await;
        if claim == "nonce" {
            s.provider.lock().unwrap().nonce = "another".to_owned();
        } else {
            s.set(claim, value);
        }
        assert!(matches!(s.finish(&s.callback(&[])).await, Err(KindError::Refused(_))), "{claim}");
    }
}

#[tokio::test]
async fn the_callback_is_checked_before_the_code_is_used() {
    let s = setup().await;
    let wrong_state = Callback { params: vec![("state".into(), "x".into()), ("code".into(), CODE.into())] };
    assert!(matches!(s.finish(&wrong_state).await, Err(KindError::Refused(_))));
    let wrong_iss = s.callback(&[("iss", "http://another.example")]);
    assert!(matches!(s.finish(&wrong_iss).await, Err(KindError::Refused(_))));
    let issuer = s.settings["issuer"].as_str().unwrap().to_owned();
    s.finish(&s.callback(&[("iss", &issuer)])).await.unwrap();
    let denied =
        Callback { params: vec![("state".into(), s.flow.state.clone()), ("error".into(), "access_denied".into())] };
    assert_eq!(s.finish(&denied).await.unwrap_err(), KindError::Denied);
    assert_eq!(s.provider.lock().unwrap().token_requests.len(), 1, "only the good callback reached the token endpoint");
}

#[tokio::test]
async fn a_turned_down_client_says_so() {
    let s = setup().await;
    s.provider.lock().unwrap().token_error = Some((axum::http::StatusCode::UNAUTHORIZED, "invalid_client"));
    assert!(matches!(s.finish(&s.callback(&[])).await, Err(KindError::TurnedDown(_))));
}

#[tokio::test]
async fn a_callback_saying_the_client_is_wrong_is_only_refused() {
    // The browser brings it, and anyone can send one: not the provider's word.
    let s = setup().await;
    let said = s.callback(&[("error", "invalid_client")]);
    assert!(matches!(s.finish(&said).await, Err(KindError::Refused(_))));
    assert!(s.provider.lock().unwrap().token_requests.is_empty());
}

#[tokio::test]
async fn groups_come_from_userinfo_with_the_same_subject() {
    let s = setup().await;
    s.set("groups", Value::Null);
    let without = |claims: &mut Value| {
        claims.as_object_mut().unwrap().remove("groups");
    };
    without(&mut s.provider.lock().unwrap().claims);
    s.provider.lock().unwrap().userinfo = json!({ "sub": "subject-1", "groups": "family" });
    assert_eq!(s.finish(&s.callback(&[])).await.unwrap().groups, ["family"]);
    s.provider.lock().unwrap().userinfo = json!({ "sub": "someone-else", "groups": ["bosh-admins"] });
    assert!(s.finish(&s.callback(&[])).await.unwrap().groups.is_empty(), "another subject's groups aren't read");
}

#[tokio::test]
async fn the_issuer_must_answer_as_itself() {
    let s = setup().await;
    let issuer = s.settings["issuer"].as_str().unwrap().to_owned();
    // A slash at the end, where the provider's issuer has none: the
    // provider's is kept.
    let kept = s.oidc.check(&json!({ "issuer": format!("{issuer}/"), "client_id": CLIENT_ID })).await.unwrap();
    assert_eq!(kept["issuer"], issuer.as_str());
    s.provider.lock().unwrap().issuer = "http://another.example".to_owned();
    let other = s.oidc.check(&json!({ "issuer": issuer, "client_id": CLIENT_ID })).await;
    assert_eq!(other.unwrap_err(), KindError::WrongIssuer);
    assert!(s.oidc.same_provider(&s.settings, &json!({ "issuer": issuer, "client_id": "another" })));
    let slash = json!({ "issuer": format!("{issuer}/"), "client_id": CLIENT_ID });
    assert!(s.oidc.same_provider(&s.settings, &slash), "a slash at its end aside");
    assert!(!s.oidc.same_provider(&s.settings, &json!({ "issuer": "http://another.example", "client_id": CLIENT_ID })));
}

/// The environment's issuer is used as typed, not as a check settled it.
#[tokio::test]
async fn an_issuer_typed_with_another_slash_still_signs_in() {
    let mut s = setup().await;
    s.settings["issuer"] = format!("{}/", s.settings["issuer"].as_str().unwrap()).into();
    let own = s.provider.lock().unwrap().issuer.clone();
    s.oidc.start(s.kind_provider(None), &s.flow, Ask::default()).await.unwrap();
    s.finish(&s.callback(&[("iss", &own)])).await.unwrap();
    // The token's and the callback's issuer are still the provider's exactly.
    let typed = format!("{own}/");
    assert!(matches!(s.finish(&s.callback(&[("iss", &typed)])).await, Err(KindError::Refused(_))));
    s.set("iss", typed.into());
    assert!(matches!(s.finish(&s.callback(&[])).await, Err(KindError::Refused(_))));
}

#[tokio::test]
async fn plain_http_reaches_private_addresses_only() {
    let s = setup().await;
    // A public address, given as it is: refused before anything is sent.
    let public = s.oidc.check(&json!({ "issuer": "http://8.8.8.8", "client_id": CLIENT_ID })).await;
    assert_eq!(public.unwrap_err(), KindError::NotSecure);
    let settings = |issuer: &str| json!({ "issuer": issuer, "client_id": CLIENT_ID });
    assert_eq!(s.oidc.check(&settings("ftp://id.example")).await.unwrap_err(), KindError::Setting("issuer"));
    assert_eq!(s.oidc.check(&settings("https://id.example/?a=1")).await.unwrap_err(), KindError::Setting("issuer"));
    assert_eq!(
        s.oidc.check(&json!({ "issuer": "https://id.example" })).await.unwrap_err(),
        KindError::Setting("client_id")
    );
}

#[tokio::test]
async fn signing_out_there_uses_its_end_session_address() {
    let s = setup().await;
    let address = s
        .oidc
        .sign_out_address(s.kind_provider(None), Some("the-id-token"), "https://bosh.example/sign-in")
        .await
        .unwrap();
    let q = query(&address);
    assert!(address.contains("/end-session?"), "{address}");
    assert_eq!(param(&q, "id_token_hint"), Some("the-id-token"));
    assert_eq!(param(&q, "post_logout_redirect_uri"), Some("https://bosh.example/sign-in"));
    assert_eq!(param(&q, "client_id"), Some(CLIENT_ID));
}
