//! Jellyfin's apps behind a proxy the owner named (remote.md#named-proxies):
//! each app's own address counts, for its sign-in limits and its token;
//! `/Users/Public` lists no one to an outside client.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use api::{Api, SessionAuth};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const APP: &str = r#"MediaBrowser Client="Infuse", Device="iPhone", DeviceId="phone-1", Version="8.1""#;
/// Caddy, on the server's own computer.
const PROXY: &str = "127.0.0.1";

struct Server {
    _dir: tempfile::TempDir,
    router: Router,
    db: db::Db,
}

/// A server with one account, Sam's, and Caddy named as its proxy.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let code = accounts.setup_code().await.unwrap().unwrap();
    accounts.setup(&code, "sam", PASSWORD, None, &device).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback.clone())
    .with_trusted_proxies(proxies::Trusted::parse(PROXY).unwrap());
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog,
        playback,
        None,
        limits::Seer::new(profile_limits, Arc::new(accounts)),
        &[5; 32],
        api.server_language(),
    );
    let api = api.with_front(Arc::new(move |router| jellyfin.in_front_of(router)));
    Server { _dir: dir, router: api.router(), db }
}

impl Server {
    /// A request from `peer`, with `X-Forwarded-For: forwarded`.
    async fn send(&self, peer: &str, forwarded: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", APP)
            .header("x-forwarded-for", forwarded);
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let mut request = request.body(body).unwrap();
        let peer: std::net::SocketAddr = (peer.parse::<std::net::IpAddr>().unwrap(), 50000).into();
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn sign_in(&self, peer: &str, forwarded: &str, password: &str) -> StatusCode {
        let body = json!({ "Username": "sam", "Pw": password });
        self.send(peer, forwarded, Method::POST, "/Users/AuthenticateByName", Some(body)).await.status()
    }
}

#[tokio::test]
async fn behind_a_named_proxy_each_app_is_seen_at_its_own_address() {
    let s = server().await;
    assert_eq!(s.sign_in(PROXY, "203.0.113.9", PASSWORD).await, StatusCode::OK);
    let addresses: Vec<String> =
        sqlx::query_scalar("SELECT address FROM jellyfin_tokens").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(addresses, ["203.0.113.9"], "never the proxy's own, which would look at home");
}

#[tokio::test]
async fn wrong_passwords_from_one_app_dont_lock_out_another() {
    let s = server().await;
    for _ in 0..5 {
        assert_eq!(s.sign_in(PROXY, "203.0.113.66", "wrong password").await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(s.sign_in(PROXY, "203.0.113.66", PASSWORD).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        s.sign_in(PROXY, "198.51.100.20", PASSWORD).await,
        StatusCode::OK,
        "another app, through the same proxy"
    );
    // From a peer that isn't named, the header is nobody's word.
    assert_eq!(s.sign_in("203.0.113.66", "198.51.100.30", PASSWORD).await, StatusCode::TOO_MANY_REQUESTS);
}

/// It lists no one to anyone yet; this holds it to remote.md's test for
/// when profiles are listed at home.
#[tokio::test]
async fn the_public_profile_list_shows_no_one_outside() {
    let s = server().await;
    let listed = s.send(PROXY, "203.0.113.9", Method::GET, "/Users/Public", None).await;
    assert_eq!(listed.status(), StatusCode::OK);
    let body = listed.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!([]));
}

#[tokio::test]
async fn an_apps_quality_uses_the_current_requests_network() {
    let s = server().await;
    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let signed = s.send(PROXY, "192.168.1.5", Method::POST, "/Users/AuthenticateByName", Some(body)).await;
    let answer: Value = serde_json::from_slice(&signed.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let token = answer["AccessToken"].as_str().unwrap();
    let anonymous = s.send(PROXY, PROXY, Method::GET, "/System/Endpoint", None).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let lan = "192.168.1.5";
    let remote = "203.0.113.9";
    for (peer, forwarded, listener, local, home) in [
        ("::1", None, Some("::1"), true, true),
        ("127.0.0.2", None, Some(PROXY), false, true),
        (lan, None, Some(lan), true, true),
        (lan, None, Some("192.168.1.6"), false, true),
        (lan, None, None, false, true),
        (remote, None, Some(lan), false, false),
        (PROXY, Some(lan), Some(PROXY), false, true),
        (PROXY, Some(lan), Some("::ffff:192.168.1.5"), true, true),
        (PROXY, Some("::ffff:192.168.1.5"), Some(lan), true, true),
        (PROXY, Some(remote), Some(PROXY), false, false),
        (PROXY, None, Some(PROXY), false, false),
        (remote, Some(lan), Some(lan), false, false),
        ("127.0.0.2", Some(lan), Some("127.0.0.2"), true, false),
    ] {
        let mut request =
            Request::builder().uri("/System/Endpoint").header("authorization", APP).header("x-emby-token", token);
        if let Some(ip) = forwarded {
            request = request.header("x-forwarded-for", ip);
        }
        if let Some(ip) = listener {
            request = request.extension(api::LocalAddress((ip.parse::<std::net::IpAddr>().unwrap(), 2674).into()));
        }
        let peer: std::net::SocketAddr = (peer.parse::<std::net::IpAddr>().unwrap(), 50000).into();
        let request = request.extension(axum::extract::ConnectInfo(peer)).body(Body::empty()).unwrap();
        let response = s.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let info: Value = serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(info, json!({"IsLocal":local,"IsInNetwork":home}), "{peer} {forwarded:?} {listener:?}");
    }
}
