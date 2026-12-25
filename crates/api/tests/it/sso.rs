//! Single sign-on through the API, as the web client uses it: the owner
//! sets a provider up, and a sign-in goes through it and back, with a
//! kind of the test's own standing in for OpenID Connect.

#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use accounts::Accounts;
use accounts::sso::{
    Ask, Callback, ConfiguredProvider, FlowSecrets, Kind, KindError, KindFuture, KindProvider, VerifiedIdentity,
};
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::Served;

pub(crate) const PASSWORD: &str = "correct horse battery";
pub(crate) const ADDRESS: &str = "https://bosh.example";
pub(crate) const NOW: u64 = 1_795_000_000;

/// A provider that signs in whoever the test says, at once.
#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) who: Mutex<Option<VerifiedIdentity>>,
}

impl Kind for Fake {
    fn name(&self) -> &'static str {
        "oidc"
    }

    fn check<'a>(&'a self, settings: &'a Value) -> KindFuture<'a, Result<Value, KindError>> {
        Box::pin(async move { Ok(settings.clone()) })
    }

    fn same_provider(&self, a: &Value, b: &Value) -> bool {
        a["issuer"] == b["issuer"]
    }

    fn start<'a>(
        &'a self,
        _: KindProvider<'a>,
        flow: &'a FlowSecrets,
        _: Ask,
    ) -> KindFuture<'a, Result<String, KindError>> {
        Box::pin(async move { Ok(format!("https://id.example/authorize?state={}", flow.state)) })
    }

    fn finish<'a>(
        &'a self,
        _: KindProvider<'a>,
        _: &'a FlowSecrets,
        _: &'a Callback,
    ) -> KindFuture<'a, Result<VerifiedIdentity, KindError>> {
        Box::pin(async move { self.who.lock().unwrap().clone().ok_or(KindError::Denied) })
    }

    fn sign_out_address<'a>(
        &'a self,
        _: KindProvider<'a>,
        _: Option<&'a str>,
        _: &'a str,
    ) -> KindFuture<'a, Option<String>> {
        Box::pin(async { None })
    }
}

fn identity(subject: &str, name: &str, groups: &[&str]) -> VerifiedIdentity {
    VerifiedIdentity {
        subject: subject.to_owned(),
        name: Some(name.to_owned()),
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        second_factor: false,
        auth_time: Some((NOW as i64) * 1000),
        sign_out_hint: None,
    }
}

pub(crate) struct Setup {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) db: db::Db,
    pub(crate) api: Served,
    pub(crate) accounts: Accounts,
    pub(crate) fake: Arc<Fake>,
}

pub(crate) async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(NOW)), Arc::new(SeededRandom::new(3)));
    let fake = Arc::new(Fake::default());
    let accounts = Accounts::new(context.clone(), db.clone()).with_secret_key(&[7; 32]).with_sign_in_kind(fake.clone());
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
        catalog::Catalog::new(context, db.clone()),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    );
    Setup { dir, db, api: api.into(), accounts, fake }
}

/// A request as the web client at the saved address sends it.
pub(crate) async fn send(api: &Served, method: Method, uri: &str, cookies: &[&str], body: Option<Value>) -> Response {
    api.router().oneshot(web_request(method, uri, cookies, body)).await.unwrap()
}

/// A request as the web client at the saved address makes it.
pub(crate) fn web_request(method: Method, uri: &str, cookies: &[&str], body: Option<Value>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "web")
        .header(header::HOST, "bosh.example")
        .header(header::ORIGIN, ADDRESS);
    if !cookies.is_empty() {
        request = request.header(header::COOKIE, cookies.join("; "));
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    request.body(body).unwrap()
}

pub(crate) async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

/// The cookies a response sets, each as sent back.
pub(crate) fn cookies(response: &Response) -> Vec<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned())
        .collect()
}

pub(crate) fn location(response: &Response) -> String {
    response.headers().get(header::LOCATION).unwrap().to_str().unwrap().to_owned()
}

impl Setup {
    /// The owner, signed in, with the provider set up and on.
    pub(crate) async fn owner_with_provider(&self) -> (String, Value) {
        let code = self.accounts.setup_code().await.unwrap().unwrap();
        let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
        let response = send(&self.api, Method::POST, "/api/v1/auth/setup", &[], Some(body)).await;
        let owner = cookies(&response).remove(0);
        let body = json!({
            "name": "Authentik", "address": ADDRESS, "issuer": "https://id.example", "client_id": "bosh",
            "client_secret": "s3cret"
        });
        let response = send(&self.api, Method::PUT, "/api/v1/sign-in/providers/oidc", &[&owner], Some(body)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let provider = json(response).await;
        (owner, provider)
    }

    pub(crate) fn signs_in(&self, subject: &str, name: &str, groups: &[&str]) {
        *self.fake.who.lock().unwrap() = Some(identity(subject, name, groups));
    }

    /// Starts `purpose` through the provider and comes back: the callback's
    /// answer.
    pub(crate) async fn through_provider(&self, provider: &Value, purpose: &str, session: Option<&str>) -> Response {
        self.through_provider_with(json!({ "provider": provider["id"], "purpose": purpose }), session).await
    }

    /// Starts through the provider with `body` and comes back.
    pub(crate) async fn through_provider_with(&self, body: Value, session: Option<&str>) -> Response {
        let session: Vec<&str> = session.into_iter().collect();
        let started = send(&self.api, Method::POST, "/api/v1/auth/sso/start", &session, Some(body)).await;
        assert_eq!(started.status(), StatusCode::OK);
        let flow = cookies(&started).remove(0);
        assert!(flow.starts_with("__Host-bosh_sso="), "{flow}");
        let address = json(started).await["address"].as_str().unwrap().to_owned();
        let state = address.split("state=").nth(1).unwrap().to_owned();
        let mut sent = session;
        sent.push(&flow);
        let uri = format!("/api/v1/auth/sso/callback?state={state}&code=c");
        send(&self.api, Method::GET, &uri, &sent, None).await
    }
}

#[tokio::test]
async fn the_owner_sets_a_provider_up_and_people_sign_in_through_it() {
    let s = setup().await;
    let (owner, provider) = s.owner_with_provider().await;
    assert_eq!(provider["redirect"], format!("{ADDRESS}/api/v1/auth/sso/callback"));
    assert_eq!(provider["has_secret"], true);
    assert!(provider.get("client_secret").is_none(), "never shown again");
    let ways = json(send(&s.api, Method::GET, "/api/v1/auth/sso", &[], None).await).await;
    assert_eq!(ways["ways"][0]["name"], "Authentik");
    assert_eq!(ways["ways"][0]["here"], true);

    // Nobody by default: an identity that isn't linked is told so.
    s.signs_in("subject-1", "ada", &["family"]);
    let refused = s.through_provider(&provider, "sign_in", None).await;
    assert_eq!(refused.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&refused), "/sign-in?sso=not_linked");

    // A group's people get an account at their first sign-in.
    let change = json!({ "new_accounts": { "who": "group", "group": "family" } });
    let changed = send(&s.api, Method::PATCH, "/api/v1/sign-in/providers/oidc", &[&owner], Some(change)).await;
    assert_eq!(changed.status(), StatusCode::OK);
    let signed_in = s.through_provider(&provider, "sign_in", None).await;
    assert_eq!(location(&signed_in), "/");
    let set = signed_in.headers().get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap()).collect::<Vec<_>>();
    assert!(set.iter().any(|c| c.starts_with("__Host-bosh_session=") && c.contains("Secure")), "{set:?}");
    assert!(
        set.iter().any(|c| c.starts_with("bosh_session=;") && c.contains("Max-Age=0")),
        "the old one cleared: {set:?}"
    );
    assert!(set.iter().any(|c| c.starts_with("__Host-bosh_sso=;") && c.contains("Max-Age=0")), "cleared: {set:?}");
    let session = cookies(&signed_in).into_iter().find(|c| c.starts_with("__Host-bosh_session=")).unwrap();
    let me = json(send(&s.api, Method::GET, "/api/v1/me", &[&session], None).await).await;
    assert_eq!(me["account"]["name"], "ada");
    assert_eq!(me["profile"]["role"], "member");

    // Their own Sign-in page: no password, and the link, which is their
    // only way in.
    let own = json(send(&s.api, Method::GET, "/api/v1/account/sign-in", &[&session], None).await).await;
    assert_eq!(own["password"], false);
    assert_eq!(own["links"][0]["name"], "ada");
    assert_eq!(own["links"][0]["can_unlink"], false);
}

/// Who the provider is the only way in for, in every answer that shows it:
/// a Tailscale link counts only while Tailscale signs people in.
#[tokio::test]
async fn it_names_who_it_is_the_only_way_in_for() {
    let mut s = setup().await;
    let stub = tailscale::stub::Stub::start().await;
    s.api = s.api.with(|api| api.with_tailscale(stub.api()));
    let (owner, provider) = s.owner_with_provider().await;
    let change = async |at: &str, change: Value| {
        let changed = send(&s.api, Method::PATCH, at, &[&owner], Some(change)).await;
        assert_eq!(changed.status(), StatusCode::OK);
        json(changed).await
    };
    let (oidc, tailscale) = ("/api/v1/sign-in/providers/oidc", "/api/v1/sign-in/providers/tailscale");
    change(oidc, json!({ "new_accounts": { "who": "anyone", "confirm_anyone": true } })).await;
    s.signs_in("ben", "ben", &[]);
    s.through_provider(&provider, "sign_in", None).await;
    s.signs_in("ada", "ada", &[]);
    let signed_in = s.through_provider(&provider, "sign_in", None).await;
    let session = cookies(&signed_in).into_iter().find(|c| c.starts_with("__Host-bosh_session=")).unwrap();
    assert_eq!(change(oidc, json!({ "enabled": false })).await["only_way_in_for"], json!(["ada", "ben"]));

    // Ada links their Tailscale user.
    change(tailscale, json!({ "enabled": true })).await;
    let on = s.accounts.tailscale_provider().await.unwrap().unwrap().id;
    let ada = s.accounts.session(session.split_once('=').unwrap().1).await.unwrap().unwrap();
    s.accounts.direct_link(&ada, on, identity("4242", "ada@example.com", &[])).await.unwrap().unwrap();
    let only = async || {
        let shown = json(send(&s.api, Method::GET, oidc, &[&owner], None).await).await;
        shown["provider"]["only_way_in_for"].clone()
    };
    assert_eq!(only().await, json!(["ben"]));
    assert_eq!(change(oidc, json!({ "enabled": true })).await["only_way_in_for"], json!(["ben"]));
    let checked = send(&s.api, Method::POST, &format!("{oidc}/check"), &[&owner], None).await;
    assert_eq!(json(checked).await["only_way_in_for"], json!(["ben"]));
    let form = json!({ "name": "Authelia", "address": ADDRESS, "issuer": "https://id.example", "client_id": "bosh" });
    let saved = send(&s.api, Method::PUT, oidc, &[&owner], Some(form)).await;
    assert_eq!(json(saved).await["only_way_in_for"], json!(["ben"]));

    // Asked before another issuer is saved, too.
    let other = json!({
        "name": "Authelia", "address": ADDRESS, "issuer": "https://other.example", "client_id": "bosh",
        "client_secret": "n3w-secret",
    });
    let asked = async || {
        let asked = send(&s.api, Method::PUT, oidc, &[&owner], Some(other.clone())).await;
        assert_eq!(asked.status(), StatusCode::CONFLICT);
        let details = json(asked).await["details"].clone();
        assert_eq!((&details["reason"], &details["linked"]), (&json!("issuer_change"), &json!(2)));
        details["only_way_in_for"].clone()
    };
    assert_eq!(asked().await, json!(["ben"]));

    // Not signed in to its tailnet, on another one, or turned off, it signs nobody in.
    stub.stopped(true);
    assert_eq!(asked().await, json!(["ada", "ben"]));
    assert_eq!(only().await, json!(["ada", "ben"]));
    stub.stopped(false);
    assert_eq!(only().await, json!(["ben"]));
    stub.moved_to("another.example");
    assert_eq!(only().await, json!(["ada", "ben"]));
    stub.moved_to(tailscale::stub::TAILNET);
    change(tailscale, json!({ "enabled": false })).await;
    assert_eq!(only().await, json!(["ada", "ben"]));
}

#[tokio::test]
async fn a_provider_from_the_environment_is_shown_checked_and_not_changed_here() {
    let s = setup().await;
    let (owner, saved) = s.owner_with_provider().await;
    assert_eq!(saved["set_by"], Value::Null);
    let configured = ConfiguredProvider {
        kind: "oidc",
        name: "Keycloak".into(),
        settings: json!({ "issuer": "https://new.example", "client_id": "from-the-environment" }),
        secret: zeroize::Zeroizing::new("hunter2".into()),
    };
    s.accounts.use_configured_provider(Some(configured)).await.unwrap();
    s.accounts.boshs_address(Some(ADDRESS), accounts::passkeys::Follow::Started).await;
    let one = "/api/v1/sign-in/providers/oidc";
    let shown = json(send(&s.api, Method::GET, one, &[&owner], None).await).await;
    assert!(!shown.to_string().contains("hunter2"), "{shown}");
    let provider = &shown["provider"];
    assert_eq!((&provider["set_by"], &provider["name"]), (&json!("environment"), &json!("Keycloak")));
    assert_eq!((&provider["issuer"], &provider["address"]), (&json!("https://new.example"), &json!(ADDRESS)));
    assert_eq!(shown["stranded"], json!([]));

    let body = json!({
        "name": "Authelia", "address": ADDRESS, "issuer": "https://id.example", "client_id": "bosh",
        "client_secret": "s3cret", "unlink": true
    });
    for (method, body) in [(Method::PUT, Some(body)), (Method::DELETE, None)] {
        let refused = send(&s.api, method, one, &[&owner], body).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert_eq!(json(refused).await["details"]["reason"], "set_by_environment");
    }
    let change = json!({ "sign_out_there": true });
    let changed = json(send(&s.api, Method::PATCH, one, &[&owner], Some(change)).await).await;
    assert_eq!(changed["sign_out_there"], true, "the choices stay the owner's");

    let check = "/api/v1/sign-in/providers/oidc/check";
    assert_eq!(send(&s.api, Method::POST, check, &[], None).await.status(), StatusCode::UNAUTHORIZED);
    let checked = send(&s.api, Method::POST, check, &[&owner], None).await;
    assert_eq!(checked.status(), StatusCode::OK);
    assert_eq!(json(checked).await["state"]["state"], "working");
}

#[tokio::test]
async fn a_flow_starts_only_at_the_saved_address_and_ends_in_its_browser() {
    let s = setup().await;
    let (owner, provider) = s.owner_with_provider().await;
    // A page at another address (a LAN one) is told where to go instead.
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/auth/sso/start")
        .header("x-requested-with", "web")
        .header(header::ORIGIN, "http://192.168.1.5:2674")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "provider": provider["id"], "purpose": "sign_in" }).to_string()))
        .unwrap();
    let elsewhere = s.api.router().oneshot(request).await.unwrap();
    assert_eq!(elsewhere.status(), StatusCode::CONFLICT);
    let error = json(elsewhere).await;
    assert_eq!(error["details"]["reason"], "sso_wrong_address");
    assert_eq!(error["details"]["address"], ADDRESS);

    // The callback in a browser without the flow's cookie is refused.
    let body = json!({ "provider": provider["id"], "purpose": "sign_in" });
    let started = send(&s.api, Method::POST, "/api/v1/auth/sso/start", &[], Some(body)).await;
    let address = json(started).await["address"].as_str().unwrap().to_owned();
    let state = address.split("state=").nth(1).unwrap().to_owned();
    let uri = format!("/api/v1/auth/sso/callback?state={state}&code=c");
    let stranger = send(&s.api, Method::GET, &uri, &[], None).await;
    assert_eq!(location(&stranger), "/sign-in?sso=refused");
    let again = send(&s.api, Method::GET, &uri, &[], None).await;
    assert_eq!(location(&again), "/sign-in?sso=expired", "and not usable again");

    // Linking needs the account's identity confirmed recently: the owner's
    // setup did that.
    s.signs_in("subject-9", "sam-at-id", &[]);
    let linked = s.through_provider(&provider, "link", Some(&owner)).await;
    assert_eq!(location(&linked), "/account/sign-in?sso=linked");
    let own = json(send(&s.api, Method::GET, "/api/v1/account/sign-in", &[&owner], None).await).await;
    assert_eq!(own["password"], true);
    assert_eq!(own["links"][0]["can_unlink"], true);
}

#[tokio::test]
async fn only_the_owner_changes_the_provider() {
    let s = setup().await;
    let (owner, _) = s.owner_with_provider().await;
    // Changing the issuer, with accounts linked, asks first.
    s.signs_in("subject-9", "sam-at-id", &[]);
    let provider = json(send(&s.api, Method::GET, "/api/v1/sign-in/providers/oidc", &[&owner], None).await).await;
    let provider = provider["provider"].clone();
    let linked = s.through_provider(&provider, "link", Some(&owner)).await;
    assert_eq!(location(&linked), "/account/sign-in?sso=linked");
    let body =
        json!({ "name": "Authentik", "address": ADDRESS, "issuer": "https://other.example", "client_id": "bosh" });
    // Another issuer needs its own secret: the old one isn't sent to it.
    let unsecret = send(&s.api, Method::PUT, "/api/v1/sign-in/providers/oidc", &[&owner], Some(body.clone())).await;
    assert_eq!(unsecret.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(json(unsecret).await["details"]["fields"]["secret"].is_string());
    let mut body = body;
    body["client_secret"] = "n3w-secret".into();
    let asked = send(&s.api, Method::PUT, "/api/v1/sign-in/providers/oidc", &[&owner], Some(body.clone())).await;
    assert_eq!(asked.status(), StatusCode::CONFLICT);
    let error = json(asked).await;
    assert_eq!(error["details"]["reason"], "issuer_change");
    assert_eq!(error["details"]["linked"], 1);
    let mut agreed = body;
    agreed["unlink"] = true.into();
    let changed = send(&s.api, Method::PUT, "/api/v1/sign-in/providers/oidc", &[&owner], Some(agreed)).await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = json(changed).await;
    assert_eq!((changed["issuer"].as_str(), changed["linked"].as_i64()), (Some("https://other.example"), Some(0)));
    assert_eq!(changed["has_secret"], true);

    let removed = send(&s.api, Method::DELETE, "/api/v1/sign-in/providers/oidc", &[&owner], None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let none = json(send(&s.api, Method::GET, "/api/v1/sign-in/providers/oidc", &[&owner], None).await).await;
    assert_eq!(none["provider"], Value::Null);
    let other = send(&s.api, Method::GET, "/api/v1/sign-in/providers/saml", &[&owner], None).await;
    assert_eq!(other.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_sign_in_link_goes_back_to_the_page_when_starts_are_limited() {
    let s = setup().await;
    let (_, provider) = s.owner_with_provider().await;
    let uri = format!("/api/v1/auth/sso/start?provider={}", provider["id"].as_str().unwrap());
    // No address known: the limit everyone the server can't tell apart shares.
    for _ in 0..300 {
        let started = send(&s.api, Method::GET, &uri, &[], None).await;
        assert!(location(&started).starts_with("https://id.example/"), "{}", location(&started));
    }
    let limited = send(&s.api, Method::GET, &uri, &[], None).await;
    assert_eq!(location(&limited), "/sign-in?sso=too_many");
}
