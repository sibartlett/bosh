//! Settings → Network's reverse proxies (remote.md#named-proxies): the
//! owner changes the list with administration confirmed, the server
//! refuses what would trust too many, asks again for an address on the
//! internet, and believes a change from the next request; another
//! administrator reads it; the configuration's list isn't changed.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

/// The owner.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// An administrator who isn't the owner.
const ADMIN: Viewer = Viewer { account: Uuid::from_u128(4), profile: Uuid::from_u128(5), admin: true };
/// An administrator profile of the owner's account.
const OWNERS_ADMIN: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(3), admin: true };
/// A member.
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(6), profile: Uuid::from_u128(7), admin: false };

/// Who's signed in, by `x-who`; administration confirmed unless
/// `x-unconfirmed` is sent.
struct Who;

impl Auth for Who {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let who = match headers.get("x-who").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("admin") => Some(ADMIN),
            Some("owners-admin") => Some(OWNERS_ADMIN),
            Some("member") => Some(MEMBER),
            _ => None,
        };
        Box::pin(std::future::ready(who))
    }

    fn confirmed<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(std::future::ready(!headers.contains_key("x-unconfirmed")))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    api: Served,
}

async fn server(configured: Option<proxies::SetBy>) -> Server {
    server_on(configured, None).await
}

/// [`server`], with places that know the server's networks as `home`.
async fn server_on(configured: Option<proxies::SetBy>, home: Option<places::Home>) -> Server {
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
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'Robin', 2, 0, 0)")
        .bind(OWNERS_ADMIN.profile)
        .bind(OWNERS_ADMIN.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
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
    let proxies = match configured {
        Some(set_by) => {
            proxies::Proxies::configured(context.clone(), proxies::Trusted::parse("10.0.0.2").unwrap(), set_by)
        }
        None => proxies::Proxies::kept(context.clone(), db.clone()).await.unwrap(),
    };
    let mut api = Api::new(context.clone(), db.clone(), accounts, catalog, connections, jobs, Arc::new(Who));
    if let Some(home) = home {
        let http = integrations::OutsideClient::new(
            context.clone(),
            integrations::Reach::Public,
            integrations::Budget::new(context.clone(), integrations::Limits::default()),
            integrations::Redactor::default(),
        )
        .unwrap();
        let options = places::Options { home: Some(home), ..places::Options::new(dir.path().join("places")) };
        let places = places::Places::new(context, db, http, options);
        places.load().await.unwrap();
        api = api.with_places(places);
    }
    let api = api.with_proxies(proxies);
    Server { _dir: dir, api: api.into() }
}

impl Server {
    /// A request from `who`, arriving from `peer` with `X-Forwarded-For:
    /// 198.51.100.7`.
    async fn send(&self, who: &str, peer: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.send_with(who, peer, Some(("x-forwarded-for", "198.51.100.7")), method, uri, body).await
    }

    /// [`send`](Self::send), with the one forwarded header given, or none.
    async fn send_with(
        &self,
        who: &str,
        peer: &str,
        forwarded: Option<(&str, &str)>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("x-requested-with", "web")
            .header("x-who", who);
        if let Some((name, value)) = forwarded {
            request = request.header(name, value);
        }
        let mut request = request.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        let peer: std::net::SocketAddr = (peer.parse::<std::net::IpAddr>().unwrap(), 50000).into();
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        let response = self.api.router().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn add(&self, who: &str, add: &str, internet: bool) -> (StatusCode, Value) {
        let body = json!({ "add": add, "internet": internet });
        self.send(who, "127.0.0.1", Method::POST, "/api/v1/network/proxies", Some(body)).await
    }

    async fn list(&self, who: &str) -> Value {
        let (status, body) = self.send(who, "127.0.0.1", Method::GET, "/api/v1/network/proxies", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
}

fn networks(list: &Value) -> Vec<&str> {
    list["proxies"].as_array().unwrap().iter().map(|p| p["network"].as_str().unwrap()).collect()
}

/// A private /16 that holds none of this computer's networks, so trusting
/// it whole isn't refused as the home's: CI's Windows runners are on one
/// in 172.16.0.0/12 of their own.
fn private_network_not_here() -> String {
    let home = places::Home::of_this_computer();
    let held = |second: u8| {
        home.subnets.iter().any(|subnet| match subnet.address {
            std::net::IpAddr::V4(v4) => {
                let [a, b, ..] = v4.octets();
                a == 172 && (b == second || subnet.prefix <= 12)
            }
            std::net::IpAddr::V6(_) => false,
        })
    };
    let Some(second) = (16..32).rev().find(|&second| !held(second)) else {
        panic!("this computer is on every network in 172.16.0.0/12");
    };
    format!("172.{second}.0.0/16")
}

#[tokio::test]
async fn the_owner_trusts_a_proxy_and_the_next_request_is_seen_through_it() {
    let server = server(None).await;
    let wide = private_network_not_here();
    let empty = server.list("owner").await;
    assert_eq!(networks(&empty), Vec::<&str>::new(), "none by default");
    assert_eq!(empty["changes"], true);
    assert_eq!(empty["set_by"], Value::Null);
    assert_eq!(empty["owner"], "Sam");
    // The request came from 127.0.0.1 with forwarded headers: seen as the
    // proxy's own, and the proxy noticed to suggest.
    assert_eq!(
        empty["you"],
        json!({ "client": { "address": "127.0.0.1", "place": "this_computer" }, "through": null, "untrusted": true })
    );
    assert_eq!(empty["suggested"], json!({ "address": "127.0.0.1", "place": "this_computer", "gateway": false }));

    let (status, added) = server.add("owner", &format!("127.0.0.1/32, {wide}"), false).await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(networks(&added), ["127.0.0.1", wide.as_str()]);
    assert_eq!(added["proxies"][1]["prefix"], 16);
    assert_eq!(added["proxies"][1]["place"], "private");
    assert_eq!(added["suggested"], Value::Null, "trusted now");
    let you = json!({
        "client": { "address": "198.51.100.7", "place": "internet" },
        "untrusted": false, "through": { "address": "127.0.0.1", "place": "this_computer" },
    });
    assert_eq!(added["you"], you, "the answer sees the request through it already");
    // And the very next request.
    let after = server.list("owner").await;
    assert_eq!(after["you"], you);
    assert!(after["proxies"][0]["last_request"].is_i64(), "{after}");
    assert_eq!(after["proxies"][1]["last_request"], Value::Null);

    let uri = "/api/v1/network/proxies?network=127.0.0.1";
    let (status, removed) = server.send("owner", "10.9.9.9", Method::DELETE, uri, None).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(networks(&removed), [wide.as_str()]);
    let (status, _) = server.send("owner", "10.9.9.9", Method::DELETE, uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn what_would_trust_too_many_is_refused_with_a_reason() {
    let server = server(None).await;
    server.add("owner", "127.0.0.1", false).await;
    for (typed, reason) in [
        ("caddy.local", "That isn't an address or a network. Try one like 192.168.1.2 or 172.18.0.0/16."),
        (
            "0.0.0.0/0",
            "Bosh can't trust every address: anyone could then say who they are. Add the proxy's own address.",
        ),
        ("::/0", "Bosh can't trust every address"),
        ("198.0.0.0/8", "198.0.0.0/8 covers about 17 million addresses on the internet"),
        ("10.0.0.0/1", "10.0.0.0/1 covers about 2147 million addresses on the internet"),
        ("2a06::/16", "2a06::/16 covers a vast share of the addresses on the internet"),
        ("127.0.0.1/32", "127.0.0.1/32 is already on the list."),
        ("192.168.7.2, 192.168.7.2", "192.168.7.2 is in what you typed twice."),
        ("192.168.7.2, nope", "nope: That isn't an address or a network."),
        ("", "Type an address or a network."),
    ] {
        let (status, body) = server.add("owner", typed, true).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{typed}: {body}");
        let said = body["details"]["fields"]["add"].as_str().unwrap();
        assert!(said.starts_with(reason), "{typed}: {said}");
    }
    assert_eq!(networks(&server.list("owner").await), ["127.0.0.1"], "nothing refused was added");
}

#[tokio::test]
async fn an_address_on_the_internet_is_confirmed_again_by_the_server() {
    let server = server(None).await;
    let (status, body) = server.add("owner", "192.168.7.2, 203.0.113.80", false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "on_the_internet");
    assert_eq!(body["details"]["networks"], json!(["203.0.113.80"]));
    assert_eq!(networks(&server.list("owner").await), Vec::<&str>::new(), "nothing added without it");
    let (status, body) = server.add("owner", "192.168.7.2, 203.0.113.80", true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["proxies"][0]["confirmed"], Value::Null);
    assert_eq!(body["proxies"][1]["place"], "internet");
    assert_eq!(body["proxies"][1]["confirmed"]["by"], "Sam");
    assert!(body["proxies"][1]["confirmed"]["at"].is_i64());
}

#[tokio::test]
async fn only_the_owner_with_administration_confirmed_changes_the_list() {
    let server = server(None).await;
    let theirs = server.list("admin").await;
    assert_eq!(theirs["changes"], false, "another administrator reads it");
    assert_eq!(theirs["owner"], "Sam");
    let (status, body) = server.add("admin", "127.0.0.1", false).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::FORBIDDEN, Some("forbidden")), "{body}");
    let uri = "/api/v1/network/proxies?network=127.0.0.1";
    let (status, _) = server.send("admin", "127.0.0.1", Method::DELETE, uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Nor an administrator profile of the owner's account: the owner's
    // profile alone.
    assert_eq!(server.list("owners-admin").await["changes"], false);
    let (status, _) = server.add("owners-admin", "127.0.0.1", false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = server.send("member", "127.0.0.1", Method::GET, "/api/v1/network/proxies", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = server.send("nobody", "127.0.0.1", Method::GET, "/api/v1/network/proxies", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Unconfirmed, the owner is asked to confirm first.
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/network/proxies")
        .header("content-type", "application/json")
        .header("x-requested-with", "web")
        .header("x-who", "owner")
        .header("x-unconfirmed", "1")
        .body(Body::from(json!({ "add": "127.0.0.1" }).to_string()))
        .unwrap();
    let response = server.api.router().oneshot(request).await.unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["code"], "confirmation_required");
    assert_eq!(networks(&server.list("owner").await), Vec::<&str>::new());
}

#[tokio::test]
async fn a_list_the_configuration_sets_is_read_only() {
    for (set_by, word) in
        [(proxies::SetBy::File, "file"), (proxies::SetBy::Environment, "environment"), (proxies::SetBy::Flag, "flag")]
    {
        let server = server(Some(set_by)).await;
        let list = server.list("owner").await;
        assert_eq!(list["set_by"], word);
        assert_eq!(list["changes"], false);
        assert_eq!(networks(&list), ["10.0.0.2"]);
        let (status, body) = server.add("owner", "127.0.0.1", false).await;
        assert_eq!((status, body["code"].as_str()), (StatusCode::CONFLICT, Some("conflict")), "{body}");
    }
}

#[tokio::test]
async fn a_proxy_on_the_homes_global_ipv6_prefix_is_suggested_to_the_owner_coming_through_it() {
    let home = places::Home {
        subnets: vec![places::Subnet { address: "2001:db8:1::10".parse().unwrap(), prefix: 64 }],
        ..places::Home::default()
    };
    let list = "/api/v1/network/proxies";
    // The owner's own request came through it, with forwarded headers.
    let server = server_on(None, Some(home.clone())).await;
    let (status, body) = server.send("owner", "2001:db8:1::5", Method::GET, list, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["suggested"], json!({ "address": "2001:db8:1::5", "place": "home", "gateway": false }));
    // Another's request through it isn't noticed for the run: the prefix
    // may be a hosting provider's, shared with strangers.
    let server = server_on(None, Some(home.clone())).await;
    let (status, body) = server.send("admin", "2001:db8:1::5", Method::GET, list, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["suggested"], Value::Null, "the owner's alone");
    let (_, body) = server.send("owner", "2001:db8:2::9", Method::GET, list, None).await;
    assert_eq!(body["suggested"], Value::Null, "nothing noticed");
    // Off the home's prefix, a public peer is never suggested for its headers alone.
    let server = server_on(None, Some(home)).await;
    let (_, body) = server.send("owner", "2001:db8:2::5", Method::GET, list, None).await;
    assert_eq!(body["suggested"], Value::Null);
}

#[tokio::test]
async fn a_containers_own_gateway_is_suggested_as_one() {
    let home = places::Home {
        subnets: vec![places::Subnet { address: "172.17.0.2".parse().unwrap(), prefix: 16 }],
        bridged: true,
        gateways: vec!["172.17.0.1".parse().unwrap()],
        ..places::Home::default()
    };
    let list = "/api/v1/network/proxies";
    for (peer, gateway) in [("172.17.0.1", true), ("172.17.0.5", false)] {
        let server = server_on(None, Some(home.clone())).await;
        let (_, body) = server.send("owner", peer, Method::GET, list, None).await;
        assert_eq!(body["suggested"], json!({ "address": peer, "place": "private", "gateway": gateway }));
    }
}

#[tokio::test]
async fn removing_a_proxy_that_sends_nothing_makes_everyone_through_it_count_as_at_home() {
    let home = places::Home {
        subnets: vec![places::Subnet { address: "192.168.1.10".parse().unwrap(), prefix: 24 }],
        ..places::Home::default()
    };
    // Two devices on the tailnet, one connected straight from the home network.
    let stub = tailscale::stub::Stub::start().await;
    let (at_home, elsewhere) = ("100.100.1.2", "100.100.1.3");
    for (ip, id) in [(at_home, 42), (elsewhere, 43)] {
        stub.knows(ip, tailscale::stub::Device::person(id, "sam@example.com"));
    }
    stub.path(at_home, "n42", "192.168.1.12:41641");
    let mut server = server_on(None, Some(home)).await;
    server.api = server.api.with(|api| api.with_tailscale(stub.api()));

    let uri = "/api/v1/network/proxies";
    // Each entry, a proxy in it, the one forwarded header that sends, and
    // whether everyone through it counts as at home once it isn't trusted.
    let entries = [
        ("127.0.0.1", "127.0.0.1", None, true),
        ("192.168.1.2", "192.168.1.2", None, true),
        ("172.18.0.0/16", "172.18.0.5", None, true),
        (at_home, at_home, None, true),
        // Away by their own address.
        (elsewhere, elsewhere, None, false),
        ("203.0.113.80", "203.0.113.80", None, false),
        // One that sends any is noticed, whether it gives an address or not.
        ("127.0.0.2", "127.0.0.2", Some(("x-forwarded-for", "198.51.100.7")), false),
        ("::1", "::1", Some(("x-forwarded-for", "unknown")), false),
        ("192.168.1.3", "192.168.1.3", Some(("x-forwarded-proto", "https")), false),
    ];
    // The owner's own requests come another way.
    let said = async |who, network| {
        let (_, list) = server.send(who, "10.9.9.9", Method::GET, uri, None).await;
        let entry = list["proxies"].as_array().unwrap().iter().find(|p| p["network"] == network).cloned();
        entry.unwrap()["home_if_removed"].as_bool().unwrap()
    };
    let counts_home = async |peer, forwarded| {
        let (_, me) = server.send_with("member", peer, forwarded, Method::GET, "/api/v1/me", None).await;
        me["server"]["home"].as_bool().unwrap()
    };
    let add = json!({ "add": entries.map(|(network, ..)| network).join(" "), "internet": true });
    let (status, added) = server.send("owner", "10.9.9.9", Method::POST, uri, Some(add)).await;
    assert_eq!(status, StatusCode::OK, "{added}");
    for (network, peer, forwarded, home_after) in entries {
        let what = format!("{network} {forwarded:?}");
        assert!(!said("owner", network).await, "{what}: nothing came through it yet");
        assert!(!counts_home(peer, forwarded).await, "{what}: away while it's trusted");
        assert_eq!(said("owner", network).await, home_after, "{what}");
        assert_eq!(said("admin", network).await, home_after, "{what}: another administrator reads the same");
        let uri = format!("{uri}?network={network}");
        let (status, removed) = server.send("owner", "10.9.9.9", Method::DELETE, &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{what}: {removed}");
        assert_eq!(counts_home(peer, forwarded).await, home_after, "{what}: what the list said would happen");
    }
}
