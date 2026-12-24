//! Bosh's address (remote.md#one-address): the owner sets it with
//! administration confirmed, another administrator reads it; the signed
//! answer is the server's, for the address asked for; a phone's check
//! opens once, is placed at home or away, and reports; the check from home
//! says how the browser came, and learns the home's address from the long
//! way.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const ADMIN: Viewer = Viewer { account: Uuid::from_u128(4), profile: Uuid::from_u128(5), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(6), profile: Uuid::from_u128(7), admin: false };

/// Who's signed in, by `x-who`.
struct Who;

impl Auth for Who {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let who = match headers.get("x-who").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("admin") => Some(ADMIN),
            Some("member") => Some(MEMBER),
            _ => None,
        };
        Box::pin(std::future::ready(who))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    api: Served,
    clock: Arc<ManualClock>,
    key: String,
}

/// A server on 192.168.1.0/24, at 192.168.1.10.
async fn server() -> Server {
    server_with(None).await
}

/// With the address its environment sets.
async fn server_with(configured: Option<away::Address>) -> Server {
    server_as(configured, None, None).await
}

/// With the result a check from away left, and the proxies its
/// configuration trusts, too.
async fn server_as(
    configured: Option<away::Address>,
    checked: Option<Value>,
    trusted: Option<(&str, proxies::SetBy)>,
) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let mut tx = db.write().await.unwrap();
    for (viewer, name, role) in [(OWNER, "Sam", 1), (ADMIN, "Alex", 2), (MEMBER, "Kim", 3)] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(viewer.account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 1, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .bind(role)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    if let Some(checked) = checked {
        sqlx::query("UPDATE away_address SET way = 'proxy', name = 'bosh.example.com', away_check = ?1")
            .bind(checked.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let http = integrations::OutsideClient::new(
        context.clone(),
        integrations::Reach::Public,
        integrations::Budget::new(context.clone(), integrations::Limits::default()),
        integrations::Redactor::default(),
    )
    .unwrap();
    let home = places::Home {
        subnets: vec![places::Subnet { address: "192.168.1.10".parse().unwrap(), prefix: 24 }],
        own: vec!["192.168.1.10".parse().unwrap()],
        ..places::Home::default()
    };
    let options = places::Options { home: Some(home), ..places::Options::new(dir.path().join("places")) };
    let places = places::Places::new(context.clone(), db.clone(), http, options);
    places.load().await.unwrap();
    let signer = away::Signer::from_seed(&[9; 32]).unwrap();
    let key = signer.public_key();
    let away = away::Away::with_configured(db.clone(), context.clone(), signer, configured).await.unwrap().0;
    let proxies = match trusted {
        Some((list, set_by)) => {
            proxies::Proxies::configured(context.clone(), proxies::Trusted::parse(list).unwrap(), set_by)
        }
        None => proxies::Proxies::kept(context.clone(), db.clone()).await.unwrap(),
    };
    let api = Api::new(context, db, accounts, catalog, connections, jobs, Arc::new(Who))
        .with_places(places)
        .with_proxies(proxies)
        .with_away(Some(away))
        .with_listening("0.0.0.0:2674".parse().unwrap());
    Server { _dir: dir, api: api.into(), key, clock }
}

impl Server {
    async fn send(&self, who: &str, peer: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, _, body) = self.send_with(who, peer, method, uri, body, &[]).await;
        (status, body)
    }

    /// A phone's page at `host` opens the check named `check`.
    async fn phone(&self, peer: &str, host: &str, check: &str) -> (StatusCode, Value) {
        let body = json!({ "check": check });
        let uri = "/api/v1/away-check/start";
        let (status, _, body) = self.send_with("", peer, Method::POST, uri, Some(body), &[("host", host)]).await;
        (status, body)
    }

    async fn send_with(
        &self,
        who: &str,
        peer: &str,
        method: Method,
        uri: &str,
        body: Option<Value>,
        headers: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("x-requested-with", "web")
            .header("x-who", who);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut request = request.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let peer: std::net::SocketAddr = (peer.parse::<std::net::IpAddr>().unwrap(), 50000).into();
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        let response = self.api.router().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn set(&self, way: &str, name: &str) -> Value {
        let body = json!({ "way": way, "name": name });
        let (status, view) =
            self.send("owner", "192.168.1.20", Method::PUT, "/api/v1/network/address", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        view
    }

    /// Opens a check from away: its id and code.
    async fn open(&self) -> (String, String) {
        let uri = "/api/v1/network/address/away-check";
        let (status, view) =
            self.send("owner", "192.168.1.20", Method::POST, uri, Some(json!({ "force": true }))).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        let of = |field: &str| view["open"][field].as_str().unwrap().to_owned();
        (of("id"), of("code"))
    }

    /// A phone's page opens the check named `check` through a proxy at
    /// `peer`, which sends `forwarded` as `X-Forwarded-For`.
    async fn phone_through(&self, peer: &str, forwarded: Option<&str>, check: &str) -> (StatusCode, Value) {
        let mut headers = vec![("host", "bosh.example.com")];
        headers.extend(forwarded.map(|to| ("x-forwarded-for", to)));
        let body = json!({ "check": check });
        let uri = "/api/v1/away-check/start";
        let (status, _, body) = self.send_with("", peer, Method::POST, uri, Some(body), &headers).await;
        (status, body)
    }

    async fn trust(&self, who: &str, add: &str, internet: bool) -> (StatusCode, Value) {
        let body = json!({ "add": add, "internet": internet });
        self.send(who, "192.168.1.20", Method::POST, "/api/v1/network/proxies", Some(body)).await
    }

    async fn view(&self, who: &str, peer: &str) -> Value {
        let (status, view) = self.send(who, peer, Method::GET, "/api/v1/network/address", None).await;
        assert_eq!(status, StatusCode::OK, "{view}");
        view
    }
}

#[tokio::test]
async fn the_owner_sets_the_address_and_another_administrator_reads_it() {
    let server = server().await;
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!((view["way"].as_str(), view["name"].as_str()), (Some("home"), None));
    assert_eq!(view["local"], "http://192.168.1.10:2674");
    assert_eq!(view["changes"], true);
    assert_eq!(view["browser"]["at"], "home");

    let view = server.set("proxy", "HTTPS://Bosh.Example.com/").await;
    assert_eq!(view["name"], "bosh.example.com");
    assert_eq!(view["url"], "https://bosh.example.com");

    let read = server.view("admin", "192.168.1.21").await;
    assert_eq!((read["name"].as_str(), read["changes"].as_bool()), (Some("bosh.example.com"), Some(false)));
    assert_eq!(read["owner"], "Sam");
    let body = json!({ "way": "home" });
    let (status, _) = server.send("admin", "192.168.1.21", Method::PUT, "/api/v1/network/address", Some(body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the owner alone changes it");
    let (status, _) = server.send("member", "192.168.1.22", Method::GET, "/api/v1/network/address", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let body = json!({ "way": "proxy", "name": "192.168.1.10" });
    let (status, error) =
        server.send("owner", "192.168.1.20", Method::PUT, "/api/v1/network/address", Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error["details"]["fields"]["name"].is_string(), "{error}");
}

#[tokio::test]
async fn an_address_the_environment_sets_is_shown_and_checked_but_not_changed() {
    let given = away::Address { way: away::Way::Proxy, name: Some("bosh.example.com".to_owned()) };
    let server = server_with(Some(given)).await;
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!((&view["set_by"], &view["name"]), (&json!("environment"), &json!("bosh.example.com")));
    assert_eq!(view["changes"], false, "not even the owner");
    let uri = "/api/v1/network/address";
    for body in [json!({ "way": "home" }), json!({ "way": "proxy", "name": "bosh.example.com" })] {
        let (status, refused) = server.send("owner", "192.168.1.20", Method::PUT, uri, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        let said = "The server's environment sets Bosh's address, so it's changed there.";
        assert_eq!(refused["message"], said);
    }
    let (status, _) = server.send("admin", "192.168.1.20", Method::PUT, uri, Some(json!({ "way": "home" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the owner's alone all the same");
    let started = json!({ "force": true });
    let (status, view) =
        server.send("owner", "192.168.1.20", Method::POST, &format!("{uri}/away-check"), Some(started)).await;
    assert_eq!((status, &view["open"]["phase"]), (StatusCode::OK, &json!("waiting")));
}

#[tokio::test]
async fn the_answer_is_signed_for_the_address_asked_for() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let uri = "/.well-known/away-check?nonce=abc-DEF_1";
    let (status, headers, answer) =
        server.send_with("", "198.51.100.9", Method::GET, uri, None, &[("host", "bosh.example.com")]).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(answer["address"], "bosh.example.com");
    let signature = answer["signature"].as_str().unwrap();
    assert!(away::sign::verify(&server.key, "bosh.example.com", "abc-DEF_1", signature));

    let (status, _) = server.send("", "198.51.100.9", Method::GET, "/.well-known/away-check?nonce=a%0Ab", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a nonce of its own lines");
    for _ in 0..30 {
        server.send("", "198.51.100.10", Method::GET, uri, None).await;
    }
    let (status, _) = server.send("", "198.51.100.10", Method::GET, uri, None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "30 a minute from one address");
}

#[tokio::test]
async fn a_phone_away_checks_and_settings_shows_it() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let (status, view) = server
        .send(
            "owner",
            "192.168.1.20",
            Method::POST,
            "/api/v1/network/address/away-check",
            Some(json!({ "force": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    let open = &view["open"];
    assert_eq!(open["phase"], "waiting");
    let id = open["id"].as_str().unwrap().to_owned();
    assert_eq!(open["link"], format!("https://bosh.example.com/away-check#{id}.{}", server.key));

    // A phone at home is told to turn Wi-Fi off; the check stays open.
    // At another name for this server, it's sent to Bosh's address, the check untouched.
    let (status, elsewhere) = server.phone("198.51.100.9", "bosh.duckdns.org", &id).await;
    assert_eq!((status, elsewhere["details"]["name"].as_str()), (StatusCode::CONFLICT, Some("bosh.example.com")));
    // So is one at the server's IP address from outside.
    let (status, _) = server.phone("198.51.100.9", "203.0.113.5:8096", &id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Without the check, the address isn't told.
    let (status, unknown) = server.phone("198.51.100.9", "bosh.duckdns.org", "nothing").await;
    assert_eq!((status, unknown["details"]["name"].as_str()), (StatusCode::NOT_FOUND, None));
    let (status, at_home) = server.phone("192.168.1.30", "bosh.example.com", &id).await;
    assert_eq!((status, at_home["result"].as_str()), (StatusCode::OK, Some("at_home")), "{at_home}");
    assert_eq!(server.view("owner", "192.168.1.20").await["open"]["phase"], "at_home");

    // Away, by its typed code.
    let code = open["code"].as_str().unwrap().to_lowercase();
    let (status, started) = server.phone("198.51.100.9", "bosh.example.com", &code).await;
    assert_eq!((status, started["result"].as_str()), (StatusCode::OK, Some("check")), "{started}");
    assert_eq!(started["id"], id.as_str());

    let request = Request::builder().uri(format!("/api/v1/away-check/{id}/download")).body(Body::empty()).unwrap();
    let response = server.api.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.into_body().collect().await.unwrap().to_bytes().len(), 10_000_000);

    let report = json!({ "round_trip_ms": 84, "mbps": 41.0, "signed": true, "listed": 0 });
    let uri = format!("/api/v1/away-check/{id}/report");
    let (status, result) = server.send("", "198.51.100.9", Method::POST, &uri, Some(report.clone())).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!((result["outcome"].as_str(), result["enough_for"].as_str()), (Some("passed"), Some("4k")));
    let (status, _) = server.send("", "198.51.100.9", Method::POST, &uri, Some(report)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a check reports once");

    let view = server.view("admin", "192.168.1.21").await;
    assert_eq!(view["open"], Value::Null);
    assert_eq!((view["away"]["outcome"].as_str(), view["away"]["round_trip_ms"].as_u64()), (Some("passed"), Some(84)));
    let (status, _) = server.phone("198.51.100.9", "bosh.example.com", &id).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "used up");
}

#[tokio::test]
async fn a_phone_behind_address_translation_without_headers_is_taken_for_home() {
    let server = server().await;
    server.set("funnel", "bosh.tail4f2a9.ts.net").await;
    let (_, view) = server
        .send(
            "owner",
            "192.168.1.20",
            Method::POST,
            "/api/v1/network/address/away-check",
            Some(json!({ "force": true })),
        )
        .await;
    let id = view["open"]["id"].as_str().unwrap();
    let (status, started) = server.phone("127.0.0.1", "bosh.tail4f2a9.ts.net", id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((started["result"].as_str(), started["seen"].as_str()), (Some("taken_for_home"), Some("127.0.0.1")));
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!(view["away"]["outcome"], "taken_for_home");

    // What the phone showed, when none got through.
    let told = json!({ "shown": "certificate" });
    let uri = "/api/v1/network/address/away-check/told";
    let (status, view) = server.send("owner", "192.168.1.20", Method::POST, uri, Some(told)).await;
    assert_eq!((status, view["away"]["outcome"].as_str()), (StatusCode::OK, Some("certificate")));
}

/// A check from home: started from `settings`, its answer asked for from
/// `arrives` (with `headers`), then finished.
async fn check_from_home(server: &Server, settings: &str, arrives: &str, headers: &[(&str, &str)]) -> Value {
    let (status, started) =
        server.send("owner", settings, Method::POST, "/api/v1/network/address/home-check", None).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let nonce = started["nonce"].as_str().unwrap().to_owned();
    assert_eq!(started["url"], format!("https://bosh.example.com/.well-known/away-check?nonce={nonce}"));
    let uri = format!("/.well-known/away-check?nonce={nonce}");
    let (status, _, _) = server.send_with("", arrives, Method::GET, &uri, None, headers).await;
    assert_eq!(status, StatusCode::OK);
    let done = format!("/api/v1/network/address/home-check/{nonce}");
    let (status, view) = server.send("owner", settings, Method::POST, &done, Some(json!({ "reached": true }))).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view
}

#[tokio::test]
async fn the_check_from_home_tells_the_long_way_and_learns_the_homes_address() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;

    let view = check_from_home(&server, "192.168.1.20", "192.168.1.20", &[]).await;
    assert_eq!(
        (view["home"]["outcome"].as_str(), view["home"]["from"].as_str()),
        (Some("passed"), Some("192.168.1.20"))
    );

    let view = check_from_home(&server, "192.168.1.20", "203.0.113.7", &[]).await;
    assert_eq!(view["home"]["outcome"], "long_way");
    assert_eq!(view["home_address"], "203.0.113.7");

    // A TV's app at Bosh's address from the home's own address came the long way too.
    let tv = [
        ("host", "bosh.example.com"),
        ("x-emby-authorization", r#"MediaBrowser Client="Infuse", Device="Living room TV""#),
    ];
    server.send_with("", "203.0.113.7", Method::GET, "/System/Info/Public", None, &tv).await;
    let view = check_from_home(&server, "192.168.1.20", "203.0.113.7", &[]).await;
    assert_eq!(view["home"]["long_way"][0]["device"], "Living room TV", "{view}");

    let view = check_from_home(&server, "192.168.1.20", "127.0.0.1", &[("x-forwarded-for", "192.168.1.20")]).await;
    assert_eq!((view["home"]["outcome"].as_str(), view["home"]["proxy"].as_str()), (Some("proxy"), Some("127.0.0.1")));

    let view = check_from_home(&server, "100.101.7.20", "100.101.7.20", &[]).await;
    assert_eq!(view["home"]["outcome"], "tailscale");

    // Away from home, it doesn't run.
    let view = server.view("owner", "81.2.69.142").await;
    assert_eq!(view["browser"]["at"], "away");
    let (status, _) =
        server.send("owner", "81.2.69.142", Method::POST, "/api/v1/network/address/home-check", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // And a check that never reached the name failed.
    let (_, started) =
        server.send("owner", "192.168.1.20", Method::POST, "/api/v1/network/address/home-check", None).await;
    let done = format!("/api/v1/network/address/home-check/{}", started["nonce"].as_str().unwrap());
    let (_, view) = server.send("owner", "192.168.1.20", Method::POST, &done, Some(json!({ "reached": false }))).await;
    assert_eq!(view["home"]["outcome"], "unreachable");
}

#[tokio::test]
async fn at_home_only_there_is_no_check_from_away() {
    let server = server().await;
    server.set("home_https", "bosh.example.com").await;
    let (status, _) = server
        .send(
            "owner",
            "192.168.1.20",
            Method::POST,
            "/api/v1/network/address/away-check",
            Some(json!({ "force": true })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_tailnet_peer_at_home_may_move_or_fall_back_to_a_relay() {
    let mut server = server().await;
    let stub = tailscale::stub::Stub::start().await;
    let ip = "100.101.7.20";
    stub.knows(ip, tailscale::stub::Device::person(42, "sam@example.com"));
    server.api = server.api.with(|api| api.with_tailscale(stub.api()));
    server.set("proxy", "bosh.example.com").await;
    for (id, endpoint, outcome) in [
        ("n42", "192.168.1.22:41641", "passed"),
        ("n42", "192.168.2.22:41641", "tailscale"),
        ("n42", "", "tailscale"),
        ("another", "192.168.1.22:41641", "tailscale"),
        ("n42", "192.168.1.22:41641", "passed"),
    ] {
        server.clock.advance(std::time::Duration::from_secs(6));
        stub.path(ip, id, endpoint);
        let view = check_from_home(&server, ip, ip, &[]).await;
        assert_eq!(view["home"]["outcome"], outcome, "{view}");
        assert_eq!(view["browser"]["at"], if outcome == "passed" { "home" } else { "tailscale" });
    }
    let view = check_from_home(&server, ip, ip, &[("x-forwarded-for", "192.168.1.22")]).await;
    assert_eq!(view["home"]["outcome"], "proxy");
}

#[tokio::test]
async fn a_tailnet_peer_is_asked_about_once_and_only_from_an_endpoint_at_home() {
    let mut server = server().await;
    let stub = tailscale::stub::Stub::start().await;
    let ip = "100.101.7.20";
    stub.knows(ip, tailscale::stub::Device::person(42, "sam@example.com"));
    server.api = server.api.with(|api| api.with_tailscale(stub.api()));
    server.set("proxy", "bosh.example.com").await;
    let at = |ip: &'static str| {
        let server = &server;
        async move { server.view("owner", ip).await["browser"]["at"].as_str().unwrap().to_owned() }
    };
    // Not the server's own status, which the view asks for (`?peers=false`).
    let asked = |what: &str| {
        let asked = stub.asked();
        asked
            .iter()
            .filter(|path| path.trim_start_matches("/localapi/v0/").split("?addr=").next() == Some(what))
            .count()
    };

    // Elsewhere, or through a relay: whose address it is doesn't matter.
    stub.path(ip, "n42", "198.51.100.9:41641");
    assert_eq!(at(ip).await, "tailscale");
    assert_eq!(at(ip).await, "tailscale");
    assert_eq!(at("100.101.7.21").await, "tailscale");
    assert_eq!((asked("status"), asked("whois")), (1, 0), "one answer for every device");

    // A device often starts through a relay: that's asked again sooner
    // than an endpoint found.
    server.clock.advance(std::time::Duration::from_secs(5));
    stub.path(ip, "n42", "");
    assert_eq!(at(ip).await, "tailscale");
    stub.path(ip, "n42", "192.168.1.22:41641");
    assert_eq!(at(ip).await, "tailscale");
    server.clock.advance(std::time::Duration::from_secs(1));
    assert_eq!(at(ip).await, "home");
    stub.path(ip, "n42", "198.51.100.9:41641");
    server.clock.advance(std::time::Duration::from_secs(4));
    assert_eq!(at(ip).await, "home");
    assert_eq!((asked("status"), asked("whois")), (3, 1));
    server.clock.advance(std::time::Duration::from_secs(1));
    assert_eq!(at(ip).await, "tailscale");

    // Not answered: a device at home keeps the last answer until it's 10
    // seconds old.
    server.clock.advance(std::time::Duration::from_secs(5));
    stub.path(ip, "n42", "192.168.1.22:41641");
    assert_eq!(at(ip).await, "home");
    drop(stub);
    server.clock.advance(std::time::Duration::from_secs(2));
    assert_eq!(at("100.101.7.21").await, "tailscale");
    assert_eq!(at(ip).await, "home");
    server.clock.advance(std::time::Duration::from_secs(7));
    assert_eq!(at(ip).await, "home");
    server.clock.advance(std::time::Duration::from_secs(1));
    assert_eq!(at(ip).await, "tailscale");
}

#[tokio::test]
async fn only_the_owner_claims_each_address_offer_once() {
    let server = server().await;
    let path = "/api/v1/network/address/offer";
    for (who, occasion, expected, show) in [
        ("admin", "invite", 403, None),
        ("owner", "invite", 200, Some(true)),
        ("owner", "invite", 200, Some(false)),
        ("owner", "quick", 200, Some(true)),
    ] {
        let (status, reply) = server.send(who, "192.168.1.20", Method::POST, path, Some(json!(occasion))).await;
        assert_eq!(status.as_u16(), expected, "{reply}");
        assert_eq!(reply.as_bool(), show);
    }
}

/// How a check opened by a phone that a proxy hides is left: nothing used
/// up, nothing to download, and the phone told only its result and the name.
async fn hidden(server: &Server, id: &str, (status, told): (StatusCode, Value), result: &str) {
    assert_eq!(status, StatusCode::OK, "{told}");
    assert_eq!(told, json!({ "result": result, "name": "bosh.example.com", "id": null, "seen": null }));
    let (status, _) =
        server.send("", "198.51.100.9", Method::GET, &format!("/api/v1/away-check/{id}/download"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nothing downloads");
    let report = json!({ "round_trip_ms": 84, "mbps": 41.0, "signed": true, "listed": 0 });
    let uri = format!("/api/v1/away-check/{id}/report");
    let (status, _) = server.send("", "198.51.100.9", Method::POST, &uri, Some(report)).await;
    assert_eq!(status, StatusCode::GONE, "nor is a report taken");
}

#[tokio::test]
async fn a_phone_through_a_proxy_nobody_named_neither_passes_nor_uses_up_the_code() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let (id, code) = server.open().await;
    // Nothing is told before the check is named.
    let (status, unknown) = server.phone_through("127.0.0.1", Some("198.51.100.9"), "nothing").await;
    assert_eq!((status, &unknown["result"]), (StatusCode::NOT_FOUND, &Value::Null));
    assert_eq!(server.view("owner", "192.168.1.20").await["away"], Value::Null);

    let told = server.phone_through("127.0.0.1", Some("192.168.1.30"), &code).await;
    hidden(&server, &id, told, "through_proxy").await;
    let view = server.view("admin", "192.168.1.21").await;
    assert_eq!(
        (view["away"]["outcome"].as_str(), view["away"]["by"].as_str()),
        (Some("untrusted_proxy"), Some("phone"))
    );
    assert_eq!(
        (view["away"]["proxy"].as_str(), view["away_proxy"]["place"].as_str()),
        (Some("127.0.0.1"), Some("this_computer"))
    );
    assert_eq!(view["untrusted"], json!({ "address": "127.0.0.1", "place": "this_computer", "gateway": false }));
    assert_eq!((view["open"]["phase"].as_str(), view["open"]["again"].as_bool()), (Some("through_proxy"), Some(true)));

    // One that comes another way passes, though that proxy is noticed still.
    let (_, started) = server.phone("198.51.100.9", "bosh.example.com", &id).await;
    assert_eq!(started["result"], "check", "the same code: {started}");
}

#[tokio::test]
async fn trusting_the_proxy_the_phone_came_through_starts_its_time_again_once() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let (id, _) = server.open().await;
    let first = server.view("owner", "192.168.1.20").await["open"]["until"].as_i64().unwrap();
    server.phone_through("127.0.0.1", Some("192.168.1.30"), &id).await;
    server.clock.advance(std::time::Duration::from_secs(500));

    // Not by an administrator, nor by trusting another.
    assert_eq!(server.trust("admin", "127.0.0.1", false).await.0, StatusCode::FORBIDDEN);
    let again = "/api/v1/network/address/away-check/again";
    let until = |view: &Value| view["open"]["until"].as_i64().unwrap();
    assert_eq!(server.trust("owner", "10.9.9.9", false).await.0, StatusCode::OK);
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!((until(&view), view["away"]["outcome"].as_str()), (first, Some("untrusted_proxy")));

    let (status, list) = server.trust("owner", "127.0.0.1", false).await;
    assert_eq!((status, &list["suggested"]), (StatusCode::OK, &Value::Null), "{list}");
    let (_, view) = server.send("admin", "192.168.1.21", Method::POST, again, None).await;
    assert_eq!((view["open"]["id"].as_str(), until(&view)), (Some(id.as_str()), first + 500_000));
    assert_eq!((view["open"]["phase"].as_str(), view["open"]["again"].as_bool()), (Some("waiting"), Some(true)));
    assert_eq!((&view["away"], &view["untrusted"]), (&Value::Null, &Value::Null), "the result is over");

    // Once: neither showing it again nor the proxy listed again adds time.
    server.clock.advance(std::time::Duration::from_secs(60));
    let (_, view) = server.send("admin", "192.168.1.21", Method::POST, again, None).await;
    assert_eq!(until(&view), first + 500_000);
    let gone = "/api/v1/network/proxies?network=127.0.0.1";
    assert_eq!(server.send("owner", "192.168.1.20", Method::DELETE, gone, None).await.0, StatusCode::OK);
    assert_eq!(server.trust("owner", "127.0.0.1", false).await.0, StatusCode::OK);
    assert_eq!(until(&server.view("owner", "192.168.1.20").await), first + 500_000);

    // Now the proxy says where the phone is.
    let (_, told) = server.phone_through("127.0.0.1", Some("192.168.1.30"), &id).await;
    assert_eq!(told["result"], "at_home", "{told}");
    let (_, told) = server.phone_through("127.0.0.1", Some("198.51.100.9"), &id).await;
    assert_eq!(told["result"], "check", "{told}");
}

#[tokio::test]
async fn the_proxy_asked_about_is_the_phones_then_this_browsers_then_the_one_noticed() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let list =
        |peer: &'static str| server.send_with("owner", peer, Method::GET, "/api/v1/network/proxies", None, &FORWARDED);
    let address =
        |peer: &'static str| server.send_with("owner", peer, Method::GET, "/api/v1/network/address", None, &FORWARDED);
    const FORWARDED: [(&str, &str); 1] = [("x-forwarded-for", "192.168.1.20")];
    // Both places name the same one, whichever it is.
    let named = async |peer: &'static str| {
        let (listed, checked) = (list(peer).await.2, address(peer).await.2);
        assert_eq!(listed["suggested"], checked["untrusted"]);
        listed["suggested"].clone()
    };
    server.send_with("", "10.0.0.7", Method::GET, "/api/v1/setup", None, &FORWARDED).await;
    assert_eq!(server.view("owner", "192.168.1.20").await["untrusted"]["address"], "10.0.0.7", "noticed");
    assert_eq!(named("127.0.0.1").await["address"], "127.0.0.1", "this browser's");
    let (id, _) = server.open().await;
    server.phone_through("203.0.113.80", Some("198.51.100.9"), &id).await;
    assert_eq!(named("127.0.0.1").await, json!({ "address": "203.0.113.80", "place": "internet", "gateway": false }));

    // One on the internet is asked about again, however it's trusted.
    let (status, refused) = server.trust("owner", "203.0.113.80", false).await;
    assert_eq!((status, refused["code"].as_str()), (StatusCode::CONFLICT, Some("on_the_internet")));
    assert_eq!(server.trust("owner", "203.0.113.80", true).await.0, StatusCode::OK);
    assert_eq!(named("127.0.0.1").await["address"], "127.0.0.1", "one at a time");
}

#[tokio::test]
async fn a_result_that_only_names_a_proxy_ends_after_a_day() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let (id, _) = server.open().await;
    server.phone_through("203.0.113.80", Some("198.51.100.9"), &id).await;
    server.clock.advance(std::time::Duration::from_secs(24 * 3600 - 1));
    assert_eq!(server.view("owner", "192.168.1.20").await["away"]["outcome"], "untrusted_proxy");
    server.clock.advance(std::time::Duration::from_secs(1));
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!((&view["away"], &view["untrusted"]), (&Value::Null, &Value::Null));
}

#[tokio::test]
async fn a_trusted_proxy_that_gives_no_address_neither_passes_nor_uses_up_the_code() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    assert_eq!(server.trust("owner", "127.0.0.1", false).await.0, StatusCode::OK);
    let (id, code) = server.open().await;
    for forwarded in [None, Some("unknown")] {
        let told = server.phone_through("127.0.0.1", forwarded, &code).await;
        hidden(&server, &id, told, "proxy_silent").await;
        for (who, peer) in [("owner", "192.168.1.20"), ("admin", "192.168.1.21")] {
            let view = server.view(who, peer).await;
            assert_eq!(view["away"]["outcome"], "proxy_silent", "{forwarded:?} {who}");
            assert_eq!(
                (view["away"]["proxy"].as_str(), view["away_proxy"]["place"].as_str()),
                (Some("127.0.0.1"), Some("this_computer"))
            );
            assert_eq!(view["untrusted"], Value::Null, "it's trusted already");
        }
    }
    // Once it gives one: at home is told so, and away passes.
    let (_, told) = server.phone_through("127.0.0.1", Some("192.168.1.30"), &id).await;
    assert_eq!(told["result"], "at_home", "{told}");
    let (_, told) = server.phone_through("127.0.0.1", Some("198.51.100.9"), &id).await;
    assert_eq!(told["result"], "check", "{told}");
}

#[tokio::test]
async fn a_silent_proxys_result_ends_off_the_list_or_after_a_day() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let gone = "/api/v1/network/proxies?network=127.0.0.1";
    for off_the_list in [true, false] {
        assert_eq!(server.trust("owner", "127.0.0.1", false).await.0, StatusCode::OK);
        let (id, _) = server.open().await;
        server.phone_through("127.0.0.1", None, &id).await;
        assert_eq!(server.view("owner", "192.168.1.20").await["away"]["outcome"], "proxy_silent");
        if off_the_list {
            assert_eq!(server.send("owner", "192.168.1.20", Method::DELETE, gone, None).await.0, StatusCode::OK);
        } else {
            server.clock.advance(std::time::Duration::from_secs(24 * 3600));
        }
        let view = server.view("owner", "192.168.1.20").await;
        assert_eq!((&view["away"], &view["untrusted"]), (&Value::Null, &Value::Null), "nor is it asked about");
    }
}

/// A pass as it was kept before Bosh asked where a phone was.
fn old_pass() -> Value {
    json!({
        "outcome": "passed", "by": "phone", "at": 1_794_900_000_000_i64, "name": "bosh.example.com",
        "round_trip_ms": 84, "mbps": 41.0, "signed": true, "seen": null, "leads_to": [],
    })
}

#[tokio::test]
async fn a_pass_from_before_is_in_doubt_while_a_proxy_is_noticed_and_goes_once_its_trusted() {
    let server = server_as(None, Some(old_pass()), None).await;
    let doubt =
        |view: &Value| (view["away"]["outcome"].as_str().map(str::to_owned), view["away"]["in_doubt"].as_bool());
    let passed = Some("passed".to_owned());
    assert_eq!(doubt(&server.view("owner", "192.168.1.20").await), (passed.clone(), Some(false)));
    server.send_with("", "10.0.0.7", Method::GET, "/api/v1/setup", None, &[("x-forwarded-for", "192.168.1.20")]).await;
    assert_eq!(doubt(&server.view("owner", "192.168.1.20").await), (passed.clone(), Some(true)));
    // The proxy gone for a day, nothing says it was behind one.
    server.clock.advance(std::time::Duration::from_secs(24 * 3600));
    assert_eq!(doubt(&server.view("owner", "192.168.1.20").await), (passed, Some(false)));
    // Another noticed since doesn't stand in for it: trusted, either ends the pass for good.
    server.send_with("", "10.0.0.8", Method::GET, "/api/v1/setup", None, &[("x-forwarded-for", "192.168.1.20")]).await;
    assert_eq!(server.view("owner", "192.168.1.20").await["untrusted"]["address"], "10.0.0.8");
    assert_eq!(server.trust("owner", "10.0.0.7", false).await.0, StatusCode::OK);
    assert_eq!(server.view("owner", "192.168.1.20").await["away"], Value::Null);

    // One the configuration trusts since goes too.
    let mut doubted = old_pass();
    doubted["doubts"] = json!(["10.0.0.7"]);
    let server = server_as(None, Some(doubted), Some(("10.0.0.7", proxies::SetBy::File))).await;
    assert_eq!(server.view("admin", "192.168.1.21").await["away"], Value::Null);
}

#[tokio::test]
async fn a_new_pass_is_never_in_doubt_and_outlasts_a_proxys_trust() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let (id, _) = server.open().await;
    server.phone("198.51.100.9", "bosh.example.com", &id).await;
    let report = json!({ "round_trip_ms": 84, "mbps": 41.0, "signed": true, "listed": 0 });
    let uri = format!("/api/v1/away-check/{id}/report");
    assert_eq!(server.send("", "198.51.100.9", Method::POST, &uri, Some(report)).await.0, StatusCode::OK);
    server.send_with("", "10.0.0.7", Method::GET, "/api/v1/setup", None, &[("x-forwarded-for", "192.168.1.20")]).await;
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!(
        (view["untrusted"]["address"].as_str(), view["away"]["in_doubt"].as_bool()),
        (Some("10.0.0.7"), Some(false))
    );
    assert_eq!(server.trust("owner", "10.0.0.7", false).await.0, StatusCode::OK);
    assert_eq!(server.view("owner", "192.168.1.20").await["away"]["outcome"], "passed");
}

#[tokio::test]
async fn a_failed_check_from_home_ends_once_its_proxy_is_trusted() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    let view = check_from_home(&server, "192.168.1.20", "127.0.0.1", &[("x-forwarded-for", "192.168.1.20")]).await;
    assert_eq!(view["home"]["outcome"], "proxy");
    assert_eq!(view["home_proxy"], json!({ "address": "127.0.0.1", "place": "this_computer", "gateway": false }));
    assert_eq!(server.trust("owner", "127.0.0.1", false).await.0, StatusCode::OK);
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!((&view["home"], &view["home_proxy"]), (&Value::Null, &Value::Null));
}

#[tokio::test]
async fn a_browser_a_trusted_proxy_says_nothing_of_is_neither_at_home_nor_away() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    assert_eq!(server.trust("owner", "127.0.0.1", false).await.0, StatusCode::OK);
    // Settings opened through it isn't said to be away, and may check.
    let view = server.view("owner", "127.0.0.1").await;
    assert_eq!(view["browser"], json!({ "at": "hidden", "address": null, "place": null }));
    for settings in ["127.0.0.1", "192.168.1.20"] {
        let view = check_from_home(&server, settings, "127.0.0.1", &[]).await;
        assert_eq!((&view["home"]["outcome"], &view["home"]["from"]), (&json!("proxy_silent"), &Value::Null));
        assert_eq!(view["home_proxy"], json!({ "address": "127.0.0.1", "place": "this_computer", "gateway": false }));
        assert_eq!(view["home_address"], Value::Null, "nothing is learned of the home");
    }
    // It ends after a day, or once the proxy is off the list.
    server.clock.advance(std::time::Duration::from_secs(24 * 3600));
    assert_eq!(server.view("owner", "192.168.1.20").await["home"], Value::Null);
    check_from_home(&server, "192.168.1.20", "127.0.0.1", &[]).await;
    let gone = "/api/v1/network/proxies?network=127.0.0.1";
    assert_eq!(server.send("owner", "192.168.1.20", Method::DELETE, gone, None).await.0, StatusCode::OK);
    assert_eq!(server.view("owner", "192.168.1.20").await["home"], Value::Null);
}

#[tokio::test]
async fn a_hidden_browser_that_comes_from_the_internet_teaches_no_home_address() {
    let server = server().await;
    server.set("proxy", "bosh.example.com").await;
    assert_eq!(server.trust("owner", "127.0.0.1", false).await.0, StatusCode::OK);
    // It may be away: its address isn't the home's, whose phones would then count as at home.
    let view = check_from_home(&server, "127.0.0.1", "203.0.113.7", &[]).await;
    assert_eq!(view["home"]["outcome"], "proxy_silent");
    assert_eq!(view["home_address"], Value::Null);
    let (id, _) = server.open().await;
    let (_, told) = server.phone("203.0.113.7", "bosh.example.com", &id).await;
    assert_eq!(told["result"], "check", "{told}");
}

#[tokio::test]
async fn an_earlier_pass_is_set_aside_once_a_trusted_proxy_says_nothing_of_who_comes() {
    let loopback = Some(("127.0.0.1", proxies::SetBy::File));
    let server = server_as(None, Some(old_pass()), loopback).await;
    let doubt = async || server.view("owner", "192.168.1.20").await["away"]["in_doubt"].clone();
    let visit = async |host: &str, forwarded: Option<&str>| {
        let mut headers = vec![("host", host)];
        headers.extend(forwarded.map(|to| ("x-forwarded-for", to)));
        server.send_with("", "127.0.0.1", Method::GET, "/api/v1/auth/setup", None, &headers).await;
    };
    // One that says who comes leaves it, as does this computer asking for itself.
    visit("bosh.example.com", Some("198.51.100.9")).await;
    visit("127.0.0.1:2674", None).await;
    assert_eq!(doubt().await, false);
    visit("bosh.example.com", None).await;
    assert_eq!(doubt().await, true);
    // For good, whatever the proxy sends since, until the next result.
    server.clock.advance(std::time::Duration::from_secs(24 * 3600));
    visit("bosh.example.com", Some("198.51.100.9")).await;
    assert_eq!(doubt().await, true);
    let (id, _) = server.open().await;
    server.phone_through("127.0.0.1", Some("198.51.100.9"), &id).await;
    let report = json!({ "round_trip_ms": 84, "mbps": 41.0, "signed": true, "listed": 0 });
    let uri = format!("/api/v1/away-check/{id}/report");
    let from = [("host", "bosh.example.com"), ("x-forwarded-for", "198.51.100.9")];
    assert_eq!(server.send_with("", "127.0.0.1", Method::POST, &uri, Some(report), &from).await.0, StatusCode::OK);
    visit("bosh.example.com", None).await;
    let view = server.view("owner", "192.168.1.20").await;
    assert_eq!((&view["away"]["outcome"], &view["away"]["in_doubt"]), (&json!("passed"), &json!(false)));
}
