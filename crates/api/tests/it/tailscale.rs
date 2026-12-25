//! Signing in with Tailscale through the API, against a stubbed
//! `tailscaled` (accounts.md#tailscale's test list): a person's device, a
//! tagged one, a shared-in one, a subnet router, the server's own node and
//! an unknown address; and a request through a reverse proxy on an
//! untagged tailnet device, with a tailnet `Host` and another `Origin`.

#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::Arc;

use accounts::Accounts;
use api::Api;
use api::serving::LocalAddress;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tailscale::stub::{self, Device, Stub};
use tower::ServiceExt;

use crate::Served;

const PASSWORD: &str = "correct horse battery";
const NOW: u64 = 1_795_000_000;
/// This server's tailnet origin, as a browser on the tailnet opens it.
const TAILNET: &str = "http://bosh.example.ts.net:2674";
const SAM: &str = "100.100.1.2";
const TAGGED: &str = "100.100.1.3";
const SHARED: &str = "100.100.1.4";
const ROUTER: &str = "100.100.1.5";
const PROXY: &str = "100.100.1.6";
const UNKNOWN: &str = "100.100.1.9";

struct Setup {
    _dir: tempfile::TempDir,
    api: Served,
    accounts: Accounts,
    stub: Stub,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(NOW)), Arc::new(SeededRandom::new(5)));
    let accounts = Accounts::new(context.clone(), db.clone()).with_secret_key(&[7; 32]);
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let stub = Stub::start().await;
    stub.knows(SAM, Device::person(4242, "sam@example.com"))
        .knows(TAGGED, Device::Tagged)
        .knows(SHARED, Device::SharedIn)
        .knows(ROUTER, Device::SubnetRouter)
        // An untagged device running a reverse proxy: to `whois`, a person's.
        .knows(PROXY, Device::person(77, "vps-owner@example.com"))
        .knows(stub::SERVER_V4, Device::Server);
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog::Catalog::new(context, db),
        connections,
        jobs,
        Arc::new(api::SessionAuth::new(accounts.clone())),
    )
    .with_tailscale(stub.api());
    Setup { _dir: dir, api: api.into(), accounts, stub }
}

/// Where a request comes from, and how.
#[derive(Clone, Copy)]
struct From<'a> {
    peer: &'a str,
    /// The server's address it arrived at.
    local: &'a str,
    host: &'a str,
    origin: Option<&'a str>,
    extra: &'a [(&'a str, &'a str)],
}

/// A browser on a tailnet device at `peer`, at the server's tailnet origin.
fn on_tailnet(peer: &str) -> From<'_> {
    From { peer, local: stub::SERVER_V4, host: "bosh.example.ts.net:2674", origin: Some(TAILNET), extra: &[] }
}

/// A browser on the local network, at the server's LAN address.
const ON_LAN: From<'static> = From {
    peer: "192.168.1.20",
    local: "192.168.1.5",
    host: "192.168.1.5:2674",
    origin: Some("http://192.168.1.5:2674"),
    extra: &[],
};

async fn send(
    s: &Setup,
    from: From<'_>,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Response {
    let mut request =
        Request::builder().method(method).uri(uri).header("x-requested-with", "web").header(header::HOST, from.host);
    if let Some(origin) = from.origin {
        request = request.header(header::ORIGIN, origin);
    }
    for (name, value) in from.extra {
        request = request.header(*name, *value);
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
    let peer: SocketAddr = SocketAddr::new(from.peer.parse().unwrap(), 51_000);
    request.extensions_mut().insert(ConnectInfo(peer));
    request.extensions_mut().insert(LocalAddress(SocketAddr::new(from.local.parse().unwrap(), 2674)));
    s.api.router().oneshot(request).await.unwrap()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn cookie(response: &Response) -> String {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned())
        .find(|c| c.starts_with("bosh_session="))
        .unwrap()
}

impl Setup {
    /// The owner, Simon, signed in on the LAN.
    async fn owner(&self) -> String {
        let code = self.accounts.setup_code().await.unwrap().unwrap();
        let body = json!({ "code": code, "name": "simon", "password": PASSWORD });
        let response = send(self, ON_LAN, Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
        assert_eq!(response.status(), StatusCode::OK);
        cookie(&response)
    }

    /// The owner turns Tailscale sign-in on.
    async fn turned_on(&self, owner: &str) -> Value {
        let body = json!({ "enabled": true });
        let response =
            send(self, ON_LAN, Method::PATCH, "/api/v1/sign-in/providers/tailscale", Some(owner), Some(body));
        let response = response.await;
        assert_eq!(response.status(), StatusCode::OK);
        json(response).await
    }

    /// What Tailscale says of the device a request comes from.
    async fn device(&self, from: From<'_>, cookie: Option<&str>) -> (StatusCode, Value) {
        let response = send(self, from, Method::POST, "/api/v1/auth/tailscale/device", cookie, None).await;
        (response.status(), json(response).await)
    }

    async fn sign_in(&self, from: From<'_>) -> Response {
        send(self, from, Method::POST, "/api/v1/auth/tailscale/sign-in", None, None).await
    }

    /// An invitation's code, made by `by`.
    async fn invitation(&self, by: &str) -> String {
        let body = json!({ "role": "member", "note": "Sam" });
        let response = send(self, ON_LAN, Method::POST, "/api/v1/invitations", Some(by), Some(body)).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        json(response).await["code"].as_str().unwrap().to_owned()
    }
}

fn reason(body: &Value) -> &str {
    body["details"]["reason"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn the_owner_turns_it_on_and_sees_the_tailnet() {
    let s = setup().await;
    let owner = s.owner().await;
    let (status, _) = s.device(on_tailnet(SAM), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "off by default: nothing shown");
    let settings = send(&s, ON_LAN, Method::GET, "/api/v1/sign-in/providers/tailscale", Some(&owner), None).await;
    let settings = json(settings).await;
    assert_eq!(settings["reachable"], true);
    assert_eq!(settings["enabled"], false);
    assert_eq!(settings["tailnet"], stub::TAILNET);
    assert_eq!(settings["address"], TAILNET);

    let on = s.turned_on(&owner).await;
    assert_eq!(on["enabled"], true);
    assert_eq!(on["linked"], 0);
    // It isn't there for the OpenID Connect provider's routes, however its
    // name is written.
    for (method, path) in [
        (Method::POST, "/api/v1/sign-in/providers/tailscale/check"),
        (Method::PATCH, "/api/v1/sign-in/providers/%74ailscale"),
        (Method::DELETE, "/api/v1/sign-in/providers/%74ailscale"),
    ] {
        let body = (method == Method::PATCH).then(|| json!({ "enabled": false }));
        let response = send(&s, ON_LAN, method, path, Some(&owner), body).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }

    // Turned off, nothing is shown; Tailscale not signed in to its tailnet
    // can't be turned on.
    let off = json!({ "enabled": false });
    let response =
        send(&s, ON_LAN, Method::PATCH, "/api/v1/sign-in/providers/tailscale", Some(&owner), Some(off)).await;
    assert_eq!(json(response).await["enabled"], false);
    assert_eq!(s.device(on_tailnet(SAM), None).await.0, StatusCode::NOT_FOUND);
    s.stub.stopped(true);
    let on = json!({ "enabled": true });
    let response = send(&s, ON_LAN, Method::PATCH, "/api/v1/sign-in/providers/tailscale", Some(&owner), Some(on));
    let response = response.await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(reason(&json(response).await), "tailscale_unreachable");
}

#[tokio::test]
async fn only_the_owner_turns_it_on() {
    let s = setup().await;
    let owner = s.owner().await;
    let code = s.invitation(&owner).await;
    let body = json!({ "code": code, "name": "jordan", "password": PASSWORD });
    let jordan = cookie(&send(&s, ON_LAN, Method::POST, "/api/v1/auth/invitations/accept", None, Some(body)).await);
    let on = json!({ "enabled": true });
    let response =
        send(&s, ON_LAN, Method::PATCH, "/api/v1/sign-in/providers/tailscale", Some(&jordan), Some(on)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(s.stub.asked().is_empty(), "Tailscale isn't asked for a member");
}

#[tokio::test]
async fn a_person_links_their_device_and_signs_in_with_one_click() {
    let s = setup().await;
    let owner = s.owner().await;
    s.turned_on(&owner).await;

    // Not linked: the device's user is named, and signing in says so.
    let (status, device) = s.device(on_tailnet(SAM), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(device["state"], "unlinked");
    assert_eq!(device["login"], "sam@example.com");
    assert!(device.get("address").is_none(), "nothing more for someone not signed in");
    let refused = s.sign_in(on_tailnet(SAM)).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let refused = json(refused).await;
    assert_eq!(reason(&refused), "tailscale_not_linked");
    assert_eq!(refused["details"]["login"], "sam@example.com");

    // The owner links it from Account → Sign-in on that device: by the
    // Tailscale user's id, its login kept as its name.
    let linked = send(&s, on_tailnet(SAM), Method::POST, "/api/v1/account/sign-in/tailscale", Some(&owner), None);
    let linked = linked.await;
    assert_eq!(linked.status(), StatusCode::OK);
    assert_eq!(json(linked).await["login"], "sam@example.com");
    let own = json(send(&s, ON_LAN, Method::GET, "/api/v1/account/sign-in", Some(&owner), None).await).await;
    assert_eq!(own["links"][0]["kind"], "tailscale");
    assert_eq!(own["links"][0]["name"], "sam@example.com");
    assert_eq!(own["links"][0]["can_unlink"], true, "Tailscale can always be unlinked");

    // Continue as: the account's main profile.
    let (_, device) = s.device(on_tailnet(SAM), None).await;
    assert_eq!(device["state"], "linked");
    assert_eq!(device["account"]["name"], "simon");

    let first = s.sign_in(on_tailnet(SAM)).await;
    assert_eq!(first.status(), StatusCode::OK);
    // Again in the same browser: the session it replaces ends.
    let first = cookie(&first);
    let uri = "/api/v1/auth/tailscale/sign-in";
    let signed_in = send(&s, on_tailnet(SAM), Method::POST, uri, Some(&first), None).await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    assert!(s.accounts.session(first.split_once('=').unwrap().1).await.unwrap().is_none());
    let session = cookie(&signed_in);
    let me = json(signed_in).await;
    assert_eq!(me["account"]["name"], "simon");
    // Tailscale never confirms administration: Settings asks for the
    // password first.
    let refused = send(&s, ON_LAN, Method::GET, "/api/v1/sign-in/providers/tailscale", Some(&session), None).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(json(refused).await["code"], "confirmation_required");

    // The session records the link that signed it in: unlinking can sign
    // it out.
    let provider = own["links"][0]["provider"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/account/sign-in/links/{provider}?sign_out=true");
    let unlinked = json(send(&s, ON_LAN, Method::DELETE, &uri, Some(&owner), None).await).await;
    assert_eq!(unlinked["signed_out"], 1);
    let gone = send(&s, ON_LAN, Method::GET, "/api/v1/me", Some(&session), None).await;
    assert_eq!(gone.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn devices_that_arent_a_person_s_own_never_sign_in() {
    let s = setup().await;
    let owner = s.owner().await;
    s.turned_on(&owner).await;
    for (peer, state, refusal) in [
        (TAGGED, "tagged", "tailscale_tagged"),
        (SHARED, "shared_in", "tailscale_shared_in"),
        (ROUTER, "routes", "tailscale_routes"),
    ] {
        assert_eq!(s.device(on_tailnet(peer), None).await.1["state"], state, "{peer}");
        let refused = s.sign_in(on_tailnet(peer)).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert_eq!(reason(&json(refused).await), refusal, "{peer}");
        let link = send(&s, on_tailnet(peer), Method::POST, "/api/v1/account/sign-in/tailscale", Some(&owner), None);
        assert_eq!(reason(&json(link.await).await), refusal, "never linked: {peer}");
    }
    // The server's own node (a proxy or tunnel on it), and an address
    // Tailscale doesn't know, are as good as away.
    for peer in [stub::SERVER_V4, UNKNOWN] {
        assert_eq!(s.device(on_tailnet(peer), None).await.1["state"], "away", "{peer}");
        assert_eq!(reason(&json(s.sign_in(on_tailnet(peer)).await).await), "tailscale_not_direct", "{peer}");
    }
}

#[tokio::test]
async fn nothing_through_a_proxy_or_off_the_tailnet_is_asked_about() {
    let s = setup().await;
    let owner = s.owner().await;
    s.turned_on(&owner).await;
    // The proxy's owner links their own device: through the proxy, anyone
    // on the internet would otherwise be them.
    let link = send(&s, on_tailnet(PROXY), Method::POST, "/api/v1/account/sign-in/tailscale", Some(&owner), None);
    assert_eq!(link.await.status(), StatusCode::OK);
    assert_eq!(s.sign_in(on_tailnet(PROXY)).await.status(), StatusCode::OK, "the device itself still signs in");
    s.stub.asked();

    // A reverse proxy on an untagged tailnet device (a VPS publishing a
    // domain): it arrives from a tailnet address with a tailnet `Host`,
    // but the browser's `Origin` is the proxy's site.
    let proxied = From { origin: Some("https://bosh.example.com"), ..on_tailnet(PROXY) };
    let forwarded =
        From { extra: &[("x-forwarded-for", "203.0.113.7"), ("x-forwarded-proto", "https")], ..on_tailnet(PROXY) };
    let via = From { extra: &[("via", "1.1 caddy")], ..on_tailnet(PROXY) };
    let real_ip = From { extra: &[("x-real-ip", "203.0.113.7")], ..on_tailnet(PROXY) };
    let forwarded_rfc = From { extra: &[("forwarded", "for=203.0.113.7")], ..on_tailnet(PROXY) };
    let no_origin = From { origin: None, ..on_tailnet(PROXY) };
    let cross_site = From { extra: &[("sec-fetch-site", "cross-site")], ..on_tailnet(PROXY) };
    // A page that rebinds its own name to the server's address.
    let rebound = From { host: "evil.example:2674", origin: Some("http://evil.example:2674"), ..on_tailnet(PROXY) };
    // Funnel and Serve come from this computer.
    let funnel = From { peer: "127.0.0.1", ..on_tailnet(PROXY) };
    // A tailnet address put on the LAN, at the server's LAN address.
    let spoofed = From { local: "192.168.1.5", ..on_tailnet(SAM) };
    let asked_before = s.stub.asked().iter().filter(|p| p.contains("whois")).count();
    for (what, from) in [
        ("another Origin", proxied),
        ("X-Forwarded-*", forwarded),
        ("Via", via),
        ("X-Real-IP", real_ip),
        ("Forwarded", forwarded_rfc),
        ("no Origin", no_origin),
        ("cross-site", cross_site),
        ("a rebound name", rebound),
        ("Funnel", funnel),
        ("not at the tailnet address", spoofed),
        ("the LAN", ON_LAN),
    ] {
        let (status, device) = s.device(from, None).await;
        assert_eq!((status, device["state"].as_str()), (StatusCode::OK, Some("away")), "{what}");
        assert!(device.get("account").is_none() && device.get("login").is_none(), "{what}: nothing said");
        let refused = s.sign_in(from).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT, "{what}");
        assert_eq!(reason(&json(refused).await), "tailscale_not_direct", "{what}");
    }
    let asked = s.stub.asked().iter().filter(|p| p.contains("whois")).count();
    assert_eq!(asked, asked_before, "whois is never asked about a request that isn't straight over the tailnet");

    // A signed-in browser away from the tailnet is told where to open Bosh.
    let (_, away) = s.device(ON_LAN, Some(&owner)).await;
    assert_eq!(away["address"], TAILNET);
}

#[tokio::test]
async fn joining_with_tailscale_still_chooses_a_password() {
    let s = setup().await;
    let owner = s.owner().await;
    s.turned_on(&owner).await;
    let code = s.invitation(&owner).await;
    let accept = |password: &str| json!({ "code": code, "name": "sam", "password": password, "tailscale": true });
    let weak = send(&s, on_tailnet(SAM), Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept("")));
    assert_eq!(weak.await.status(), StatusCode::UNPROCESSABLE_ENTITY, "never an account's only way in");
    // Off the tailnet, nothing is linked and the invitation still works.
    let away = send(&s, ON_LAN, Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept(PASSWORD)));
    assert_eq!(reason(&json(away.await).await), "tailscale_not_direct");

    let joined =
        send(&s, on_tailnet(SAM), Method::POST, "/api/v1/auth/invitations/accept", None, Some(accept(PASSWORD)));
    let joined = joined.await;
    assert_eq!(joined.status(), StatusCode::OK);
    let session = cookie(&joined);
    let sam = json(joined).await["account"]["id"].as_str().unwrap().to_owned();
    let own = json(send(&s, ON_LAN, Method::GET, "/api/v1/account/sign-in", Some(&session), None).await).await;
    assert_eq!(own["password"], true);
    assert_eq!(own["links"][0]["name"], "sam@example.com");
    assert_eq!(s.device(on_tailnet(SAM), None).await.1["state"], "linked");
    // The joining browser's session records the link: unlinking it (a lost
    // phone's) can sign it out.
    let uri = format!("/api/v1/accounts/{sam}/links");
    let links = json(send(&s, ON_LAN, Method::GET, &uri, Some(&owner), None).await).await;
    assert_eq!(links[0]["sessions"], 1);

    // The same Tailscale user can't join twice.
    let code = s.invitation(&owner).await;
    let again = json!({ "code": code, "name": "sam2", "password": PASSWORD, "tailscale": true });
    let refused = send(&s, on_tailnet(SAM), Method::POST, "/api/v1/auth/invitations/accept", None, Some(again)).await;
    assert_eq!(reason(&json(refused).await), "linked_elsewhere");
    // A tagged device can't join with Tailscale.
    let tagged = json!({ "code": code, "name": "sam2", "password": PASSWORD, "tailscale": true });
    let refused =
        send(&s, on_tailnet(TAGGED), Method::POST, "/api/v1/auth/invitations/accept", None, Some(tagged)).await;
    assert_eq!(reason(&json(refused).await), "tailscale_tagged");
}

#[tokio::test]
async fn an_ipv4_mapped_peer_is_asked_about_as_its_ipv4_address() {
    let s = setup().await;
    let owner = s.owner().await;
    s.turned_on(&owner).await;
    // A dual-stack listener sees an IPv4 browser as `::ffff:100.100.1.2`.
    let mapped = From { peer: "::ffff:100.100.1.2", local: "::ffff:100.100.1.1", ..on_tailnet(SAM) };
    let (status, device) = s.device(mapped, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(device["state"], "unlinked");
    assert_eq!(device["login"], "sam@example.com");
}

#[tokio::test]
async fn on_another_tailnet_nobody_signs_in_until_the_owner_turns_it_on_there() {
    let s = setup().await;
    let owner = s.owner().await;
    s.turned_on(&owner).await;
    let linked = send(&s, on_tailnet(SAM), Method::POST, "/api/v1/account/sign-in/tailscale", Some(&owner), None);
    assert_eq!(linked.await.status(), StatusCode::OK);
    assert_eq!(s.sign_in(on_tailnet(SAM)).await.status(), StatusCode::OK);

    // The server's computer signs in to another tailnet: its user ids are
    // others', so the link made on the first one signs nobody in.
    s.stub.moved_to("elsewhere.example");
    let refused = s.sign_in(on_tailnet(SAM)).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert_eq!(reason(&json(refused).await), "tailscale_off");
    // Settings says so: still on, for the other tailnet.
    let shown =
        json(send(&s, ON_LAN, Method::GET, "/api/v1/sign-in/providers/tailscale", Some(&owner), None).await).await;
    assert_eq!(shown["enabled"], true);
    assert_eq!(shown["moved"], true);
    assert_eq!(shown["tailnet"], "elsewhere.example");

    // Turned on there, it starts again with no link.
    let now = s.turned_on(&owner).await;
    assert_eq!(now["tailnet"], "elsewhere.example");
    assert_eq!(now["moved"], false);
    assert_eq!(now["linked"], 0);
    let own = json(send(&s, ON_LAN, Method::GET, "/api/v1/account/sign-in", Some(&owner), None).await).await;
    assert_eq!(own["links"], json!([]));
    let refused = s.sign_in(on_tailnet(SAM)).await;
    assert_eq!(reason(&json(refused).await), "tailscale_not_linked");
}
