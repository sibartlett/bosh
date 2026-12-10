//! Behind a proxy the owner named, the server sees each client's own
//! address (remote.md#named-proxies); from anyone else, forwarded headers
//! are never believed.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
/// Caddy, on the server's own computer.
const PROXY: &str = "127.0.0.1";

async fn api() -> (tempfile::TempDir, Api, Accounts) {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog::Catalog::new(context, db),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_trusted_proxies(proxies::Trusted::parse("127.0.0.1, ::1").unwrap());
    (dir, api, accounts)
}

/// A request as the web client sends it, from `peer`, with
/// `X-Forwarded-For: forwarded` when there's one.
async fn send(
    api: &Api,
    peer: &str,
    forwarded: Option<&str>,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Response {
    let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
    if let Some(forwarded) = forwarded {
        request = request.header("x-forwarded-for", forwarded);
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let mut request = request.body(body).unwrap();
    let peer: std::net::SocketAddr = (peer.parse::<std::net::IpAddr>().unwrap(), 50000).into();
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    api.router().oneshot(request).await.unwrap()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// Sam, the owner, set up at home through the proxy: Sam's cookie.
async fn set_up(api: &Api, accounts: &Accounts) -> String {
    let code = accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(api, PROXY, Some("192.168.1.20"), Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    cookie(&response)
}

async fn sign_in(api: &Api, peer: &str, forwarded: Option<&str>, password: &str) -> Response {
    let body = json!({ "name": "Sam", "password": password });
    send(api, peer, forwarded, Method::POST, "/api/v1/auth/sign-in", None, Some(body)).await
}

/// Each of Sam's sessions' address and whether it's at home, by address.
async fn sessions(api: &Api, cookie: &str) -> Vec<(String, bool)> {
    let uri = "/api/v1/account/sessions";
    let list = json(send(api, PROXY, Some("192.168.1.20"), Method::GET, uri, Some(cookie), None).await).await;
    let mut list: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["address"].as_str().unwrap().to_owned(), s["home_network"].as_bool().unwrap()))
        .collect();
    list.sort();
    list
}

#[tokio::test]
async fn behind_a_named_proxy_the_server_sees_each_clients_own_address() {
    let (_dir, api, accounts) = api().await;
    let sam = set_up(&api, &accounts).await;
    // A phone on mobile data, through the proxy: away, at its own address.
    let away = sign_in(&api, PROXY, Some("203.0.113.9"), PASSWORD).await;
    assert_eq!(away.status(), StatusCode::OK);
    // Over IPv6, the proxy on ::1, a chain the client began itself.
    let v6 = sign_in(&api, "::1", Some("192.168.1.5, 2001:db8::9"), PASSWORD).await;
    assert_eq!(v6.status(), StatusCode::OK);
    // A proxy that gives no address: an outside client all the same.
    let unknown = sign_in(&api, PROXY, None, PASSWORD).await;
    assert_eq!(unknown.status(), StatusCode::OK);
    let seen = sessions(&api, &sam).await;
    let seen: Vec<_> = seen.iter().map(|(a, h)| (a.as_str(), *h)).collect();
    assert_eq!(
        seen,
        [("100::", false), ("192.168.1.20", true), ("2001:db8::9", false), ("203.0.113.9", false)],
        "never the proxy's own, which would look at home"
    );
    assert!(playback::network::shared(proxies::UNKNOWN_CLIENT), "Activity joins no one else's there");
}

#[tokio::test]
async fn a_spoofed_header_from_anyone_else_is_ignored() {
    let (_dir, api, accounts) = api().await;
    let sam = set_up(&api, &accounts).await;
    // Straight to the server from outside, claiming to be at home.
    let response = sign_in(&api, "198.51.100.7", Some("192.168.1.5"), PASSWORD).await;
    assert_eq!(response.status(), StatusCode::OK);
    let seen = sessions(&api, &sam).await;
    assert_eq!(seen, [("192.168.1.20".to_owned(), true), ("198.51.100.7".to_owned(), false)]);
    // And its wrong passwords count against its own address, whatever it
    // claims each time.
    for n in 0..5 {
        let claimed = format!("192.168.1.{n}");
        let wrong = sign_in(&api, "198.51.100.7", Some(&claimed), "wrong password").await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    }
    let held = sign_in(&api, "198.51.100.7", Some("192.168.1.99"), PASSWORD).await;
    assert_eq!(held.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn wrong_passwords_from_one_client_dont_lock_out_another() {
    let (_dir, api, accounts) = api().await;
    set_up(&api, &accounts).await;
    for _ in 0..5 {
        let wrong = sign_in(&api, PROXY, Some("203.0.113.66"), "wrong password").await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    }
    let held = sign_in(&api, PROXY, Some("203.0.113.66"), PASSWORD).await;
    assert_eq!(held.status(), StatusCode::TOO_MANY_REQUESTS, "that client is held");
    // Through the same proxy, someone else signs in.
    let other = sign_in(&api, PROXY, Some("198.51.100.20"), PASSWORD).await;
    assert_eq!(other.status(), StatusCode::OK);
    // Adding to the chain doesn't escape: the proxy's own entry wins.
    let escape = sign_in(&api, PROXY, Some("198.51.100.21, 203.0.113.66"), PASSWORD).await;
    assert_eq!(escape.status(), StatusCode::TOO_MANY_REQUESTS);
}

/// Whether `/me`, asked from `peer` (forwarding `forwarded`), says home.
async fn home(api: &Api, cookie: &str, peer: &str, forwarded: Option<&str>) -> bool {
    let me = json(send(api, peer, forwarded, Method::GET, "/api/v1/me", Some(cookie), None).await).await;
    me["server"]["home"].as_bool().unwrap()
}

#[tokio::test]
async fn who_is_signed_in_says_whether_they_ask_from_home_as_playing_tells_it() {
    let (_dir, api, accounts) = api().await;
    let sam = set_up(&api, &accounts).await;
    // Straight to the server: at home on the local network, away from outside.
    assert!(home(&api, &sam, "192.168.1.20", None).await);
    assert!(home(&api, &sam, "fd12::5", None).await, "unique-local is home");
    assert!(!home(&api, &sam, "203.0.113.9", None).await);
    // A sign-in's answer says so too, as the address it came from.
    let away = json(sign_in(&api, "203.0.113.9", None, PASSWORD).await).await;
    assert_eq!(away["server"]["home"], json!(false));
    let at_home = json(sign_in(&api, "192.168.1.20", None, PASSWORD).await).await;
    assert_eq!(at_home["server"]["home"], json!(true));
}

#[tokio::test]
async fn home_or_away_is_the_clients_behind_a_named_proxy_and_never_a_header_from_anyone_else() {
    let (_dir, api, accounts) = api().await;
    let sam = set_up(&api, &accounts).await;
    // Through the named proxy: the address it forwarded decides.
    assert!(!home(&api, &sam, PROXY, Some("203.0.113.9")).await, "a phone on mobile data");
    assert!(home(&api, &sam, PROXY, Some("192.168.1.5")).await, "a laptop on the local network");
    assert!(!home(&api, &sam, PROXY, None).await, "a proxy that gives no address: an outside client");
    // From a computer the owner hasn't named, its header isn't believed:
    // from outside, claiming home, it's away; on the local network,
    // claiming outside, it's home.
    assert!(!home(&api, &sam, "203.0.113.50", Some("192.168.1.5")).await);
    assert!(home(&api, &sam, "192.168.1.30", Some("203.0.113.9")).await);
}
