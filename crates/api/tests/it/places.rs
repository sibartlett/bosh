//! Places for addresses through the API (specs/ops.md#places-for-addresses):
//! the settings, only for administrators, and the place beside each address
//! the pages show. A list made in the test, read from a file: nothing is
//! downloaded.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use places::testing::TestList;
use places::{Home, Options, Places, Subnet};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
/// 2026-12-03, noon UTC.
const DEC_3: u64 = 1_796_299_200;
/// 2026-11-02, as GeoLite2's list for November says it was made.
const NOV_2: u64 = 1_793_577_600;

struct Server {
    dir: tempfile::TempDir,
    api: Api,
    accounts: Accounts,
}

async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(DEC_3));
    let context = Context::new(clock, Arc::new(SeededRandom::new(7)));
    let accounts = Accounts::new(context.clone(), db.clone());
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    // Nowhere to download from: an outside request would fail the test.
    let http = integrations::OutsideClient::new(
        context.clone(),
        integrations::Reach::Public,
        integrations::Budget::new(context.clone(), integrations::Limits::default()),
        integrations::Redactor::default(),
    )
    .unwrap();
    let home = Home {
        subnets: vec![Subnet { address: "192.168.1.10".parse().unwrap(), prefix: 24 }],
        bridged: false,
        ..Home::default()
    };
    let options = Options { home: Some(home), ..Options::new(dir.path().join("places")) };
    let places = Places::new(context.clone(), db.clone(), http, options);
    places.load().await.unwrap();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog::Catalog::new(context, db),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_places(places);
    Server { dir, api, accounts }
}

/// A request from `peer`, as the web client sends it.
async fn send(
    s: &Server,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
    peer: &str,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "web")
        .header(header::USER_AGENT, "Mozilla/5.0 (Windows NT 10.0) Firefox/140.0");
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
    let peer: std::net::SocketAddr = format!("{peer}:50000").parse().unwrap();
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    s.api.router().oneshot(request).await.unwrap()
}

async fn call(s: &Server, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
    let response = send(s, method, uri, cookie, body, "192.168.1.20").await;
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// Sam, the owner, set up from the home network: Sam's cookie.
async fn owner(s: &Server) -> String {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/setup", None, Some(body), "192.168.1.20").await;
    assert_eq!(response.status(), StatusCode::OK);
    cookie(&response)
}

/// Sam signs in again, from `peer`.
async fn sign_in_from(s: &Server, peer: &str) {
    let body = json!({ "name": "Sam", "password": PASSWORD });
    let response = send(s, Method::POST, "/api/v1/auth/sign-in", None, Some(body), peer).await;
    assert_eq!(response.status(), StatusCode::OK, "Sam signs in from {peer}");
}

/// A GeoLite2 country list in the server's data folder: its path.
fn list_file(s: &Server) -> String {
    let path = s.dir.path().join("GeoLite2-Country.mmdb");
    std::fs::write(&path, TestList::geolite2(NOV_2).bytes()).unwrap();
    path.to_str().unwrap().to_owned()
}

#[tokio::test]
async fn only_an_administrator_reads_or_changes_places() {
    let s = server().await;
    let sam = owner(&s).await;
    let (status, made) =
        call(&s, Method::POST, "/api/v1/invitations", Some(&sam), Some(json!({ "role": "member", "note": "Jo" })))
            .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let body = json!({ "code": made["code"], "name": "Jo", "password": PASSWORD });
    let response = send(&s, Method::POST, "/api/v1/auth/invitations/accept", None, Some(body), "192.168.1.30").await;
    let jo = cookie(&response);
    for (method, uri, body) in [
        (Method::GET, "/api/v1/network/places", None),
        (Method::PATCH, "/api/v1/network/places", Some(json!({ "on": true }))),
        (Method::POST, "/api/v1/network/places/update", None),
    ] {
        let (status, _) = call(&s, method.clone(), uri, Some(&jo), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} as a member");
        let (status, _) = call(&s, method.clone(), uri, None, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri} signed out");
    }
    let (status, places) = call(&s, Method::GET, "/api/v1/network/places", Some(&sam), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(places["on"], false, "{places}");
    assert_eq!(places["state"], "off");
    assert_eq!(places["source"], "dbip");
    assert_eq!(places["file_from_config"], false);
}

#[tokio::test]
async fn a_file_is_read_where_it_is_allowed_and_refused_otherwise() {
    let s = server().await;
    let sam = owner(&s).await;
    let uri = "/api/v1/network/places";
    let on = json!({ "on": true, "source": "file" });
    let (status, places) = call(&s, Method::PATCH, uri, Some(&sam), Some(on)).await;
    assert_eq!((status, places["state"].as_str()), (StatusCode::OK, Some("waiting")), "{places}");

    // A relative path, or one that isn't a list's, is never read. The
    // missing one is absolute on every platform (`/nowhere` has no drive
    // letter on Windows).
    let missing = s.dir.path().join("nowhere").join("GeoLite2-Country.mmdb");
    for (file, problem) in
        [("GeoLite2-Country.mmdb", "notAllowed"), ("/etc/passwd", "notAllowed"), (missing.to_str().unwrap(), "missing")]
    {
        let (status, places) = call(&s, Method::PATCH, uri, Some(&sam), Some(json!({ "file": file }))).await;
        assert_eq!(status, StatusCode::OK, "{file}: {places}");
        assert_eq!(
            (places["state"].as_str(), places["file_problem"].as_str()),
            (Some("unreadable"), Some(problem)),
            "{file}: {places}"
        );
    }
    let not_a_list = s.dir.path().join("notes.mmdb");
    std::fs::write(&not_a_list, b"not a list").unwrap();
    let (_, places) =
        call(&s, Method::PATCH, uri, Some(&sam), Some(json!({ "file": not_a_list.to_str().unwrap() }))).await;
    assert_eq!(places["file_problem"], "notAList", "{places}");

    let file = list_file(&s);
    let (_, places) = call(&s, Method::PATCH, uri, Some(&sam), Some(json!({ "file": file }))).await;
    assert_eq!(places["state"], "ready", "{places}");
    assert_eq!(places["file"], file.as_str());
    assert_eq!(places["list"]["maker"], "geolite2");
    assert_eq!(places["list"]["month"], "2026-11");
    assert_eq!(places["list"]["places_by"]["text"], "GeoLite2 data created by MaxMind");

    // What the API doesn't know is refused, not ignored.
    let (status, _) = call(&s, Method::PATCH, uri, Some(&sam), Some(json!({ "url": "https://example.com/" }))).await;
    assert!(status.is_client_error(), "{status}");
}

#[tokio::test]
async fn sign_ins_say_where_each_address_is_and_nothing_when_places_are_off() {
    let s = server().await;
    let sam = owner(&s).await;
    sign_in_from(&s, "81.2.69.160").await;
    sign_in_from(&s, "10.8.0.6").await;
    sign_in_from(&s, "100.84.12.7").await;

    let places_of = |sessions: &Value| -> Vec<(String, Value)> {
        let mut all: Vec<(String, Value)> = sessions
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["address"].as_str().unwrap_or_default().to_owned(), s["place"].clone()))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };

    // Off: the home's networks still count, and no country is said.
    let (_, sessions) = call(&s, Method::GET, "/api/v1/account/sessions", Some(&sam), None).await;
    let all = places_of(&sessions);
    assert_eq!(all.len(), 4, "{sessions}");
    assert_eq!(all[0], ("10.8.0.6".to_owned(), json!({ "kind": "private" })));
    assert_eq!(all[1], ("100.84.12.7".to_owned(), json!({ "kind": "private", "network": "tailscale" })));
    assert_eq!(all[2], ("192.168.1.20".to_owned(), json!({ "kind": "home" })));
    assert_eq!(all[3], ("81.2.69.160".to_owned(), json!({ "kind": "none" })));

    let file = list_file(&s);
    let change = json!({ "on": true, "source": "file", "file": file });
    let (_, places) = call(&s, Method::PATCH, "/api/v1/network/places", Some(&sam), Some(change)).await;
    assert_eq!(places["state"], "ready", "{places}");

    let (_, sessions) = call(&s, Method::GET, "/api/v1/account/sessions", Some(&sam), None).await;
    let all = places_of(&sessions);
    assert_eq!(
        all[3].1,
        json!({
            "kind": "country",
            "country": "GB",
            "places_by": { "text": "GeoLite2 data created by MaxMind", "link": "https://www.maxmind.com" },
        })
    );
    assert_eq!(all[2].1, json!({ "kind": "home" }), "the home's network is never a country");
}
