//! Radarr as a connection, its webhook by its own key, and the root
//! folders and quality profiles to choose from, with a local stand-in for
//! Radarr.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use servarr::fake::{FakeMovie, FakeServarr};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const KEY: &str = "0123456789abcdef0123456789abcdef";
/// Where the server listens: this computer alone, so Radarr on it is
/// given this computer's address (listening on every address, it would be
/// given the server's on its network, which depends on the machine).
const LISTENING: &str = "127.0.0.1:2674";

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const MEMBER: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    fake: FakeServarr,
    hooks: automation::Hooks,
    api: Served,
    jobs: jobs::Jobs,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

async fn server(viewer: Option<Viewer>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake =
        FakeServarr::radarr(KEY, 0, vec![FakeMovie { tmdb: 949, imdb: "tt0113277", title: "Heat", year: 1995 }]).await;
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(radarr::Radarr)).unwrap();
    // The connections' budgets go by the system's clock: a manual one
    // would never let a window pass.
    let connections = integrations::Connections::new(
        Context::system(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let hooks = automation::Hooks::new(context.clone(), db.clone());
    let api = Api::new(context, db, accounts, catalog, connections, jobs.clone(), Arc::new(Signed(viewer)))
        .with_hooks(hooks.clone())
        .with_listening(LISTENING.parse().unwrap());
    Server { _dir: dir, fake, hooks, api: api.into(), jobs }
}

impl Server {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// A webhook as Radarr sends it: a JSON body, no token, and none of
    /// the web client's headers.
    async fn hook(&self, path: &str) -> StatusCode {
        let body = json!({ "eventType": "Grab", "movie": { "id": 1, "tmdbId": 949 } }).to_string();
        let request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("content-type", "application/json")
            .header("cookie", "bosh_session=whatever")
            .body(Body::from(body))
            .unwrap();
        self.api.router().oneshot(request).await.unwrap().status()
    }

    async fn add(&self) -> String {
        let settings = json!({ "address": self.fake.address().as_str(), "api_key": KEY });
        let added = self
            .send(Method::POST, "/api/v1/connections", Some(json!({ "integration": "radarr", "settings": settings })))
            .await;
        assert_eq!(added.status(), StatusCode::CREATED);
        let added = json(added).await;
        assert_eq!(
            added["facts"][0],
            json!({ "key": "fulfiller.found",
            "values": { "service": "Radarr", "version": "5.14.0.9383" } })
        );
        assert_eq!(added["connection"]["secrets_set"], json!(["api_key"]));
        added["connection"]["id"].as_str().unwrap().to_owned()
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

/// The connections due a read, if any are, without waiting.
async fn due(hooks: &automation::Hooks) -> Vec<Uuid> {
    tokio::time::timeout(std::time::Duration::from_millis(50), hooks.take_due()).await.unwrap_or_default()
}

#[tokio::test]
async fn a_webhook_by_its_key_prompts_a_read_and_nothing_else_does() {
    let s = server(Some(OWNER)).await;
    let id = s.add().await;
    let webhook = s.send(Method::GET, &format!("/api/v1/connections/{id}/webhook"), None).await;
    assert_eq!(webhook.status(), StatusCode::OK);
    let webhook = json(webhook).await;
    let path = webhook["path"].as_str().unwrap().to_owned();
    // By the server's own address on the way to Radarr's, which is this
    // computer here, and the port it listens on.
    assert_eq!(webhook["address"], format!("http://127.0.0.1:2674{path}"));
    let prefix = format!("/api/v1/automation/hooks/{id}/");
    let key = path.strip_prefix(&prefix).unwrap().to_owned();
    assert_eq!(key.len(), 32, "128 bits, in hexadecimal");
    let again = json(s.send(Method::GET, &format!("/api/v1/connections/{id}/webhook"), None).await).await;
    assert_eq!(again["path"], path, "made once");

    assert_eq!(due(&s.hooks).await, Vec::<Uuid>::new());
    assert_eq!(s.hook(&path).await, StatusCode::NO_CONTENT);
    assert_eq!(s.hook(&path).await, StatusCode::NO_CONTENT);
    assert_eq!(due(&s.hooks).await, vec![Uuid::parse_str(&id).unwrap()], "two calls, one read");
    assert_eq!(s.fake.requests().iter().filter(|r| !r.starts_with("GET /")).count(), 0, "the body is never acted on");

    let mut wrong = key.clone().into_bytes();
    wrong[31] = if wrong[31] == b'0' { b'1' } else { b'0' };
    let wrong = String::from_utf8(wrong).unwrap();
    for path in [
        format!("{prefix}{wrong}"),
        format!("{prefix}{}", &key[..31]),
        format!("{prefix}{key}0"),
        format!("/api/v1/automation/hooks/{}/{key}", Uuid::from_u128(9)),
        format!("/api/v1/automation/hooks/not-a-connection/{key}"),
    ] {
        assert_eq!(s.hook(&path).await, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(due(&s.hooks).await, Vec::<Uuid>::new());

    // Made again, the old address stops working.
    let renewed = s.send(Method::POST, &format!("/api/v1/connections/{id}/webhook"), None).await;
    let renewed = json(renewed).await["path"].as_str().unwrap().to_owned();
    assert_ne!(renewed, path);
    assert_eq!(s.hook(&path).await, StatusCode::NOT_FOUND);
    assert_eq!(s.hook(&renewed).await, StatusCode::NO_CONTENT);

    // And it goes with its connection.
    assert_eq!(
        s.send(Method::DELETE, &format!("/api/v1/connections/{id}"), None).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(s.hook(&renewed).await, StatusCode::NOT_FOUND);
}

/// What tells a connection only tested from one somebody saved since.
#[tokio::test]
async fn a_connection_says_when_it_was_last_saved() {
    let s = server(Some(OWNER)).await;
    let id = s.add().await;
    let updated = async || {
        let list = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
        list["items"].as_array().unwrap().iter().find(|c| c["id"] == id.as_str()).unwrap()["updated"].as_i64().unwrap()
    };
    let tested = updated().await;
    // The clock must have moved on for a save to show.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    assert_eq!(updated().await, tested, "reading it saves nothing");
    let as_it_was = Some(json!({ "name": "radarr", "settings": {} }));
    let saved = s.send(Method::PATCH, &format!("/api/v1/connections/{id}"), as_it_was).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let saved = json(saved).await["connection"]["updated"].as_i64().unwrap();
    assert!(saved > tested, "saved as it was, it's still saved");
    assert_eq!(updated().await, saved);
}

#[tokio::test]
async fn an_administrator_sees_where_titles_can_go() {
    let s = server(Some(OWNER)).await;
    let id = s.add().await;
    let choices = s.send(Method::GET, &format!("/api/v1/connections/{id}/fulfiller"), None).await;
    assert_eq!(choices.status(), StatusCode::OK);
    let choices = json(choices).await;
    assert_eq!(
        choices["root_folders"][1],
        json!({ "path": "/media/two", "accessible": true, "free_bytes": 1_000_000_000 })
    );
    assert_eq!(choices["quality_profiles"], json!([{ "id": 1, "name": "Any" }, { "id": 4, "name": "HD-1080p" }]));

    // Chosen, they're where titles go; one it hasn't is saved, and said.
    let (address, uri) = (s.fake.address().to_string(), format!("/api/v1/connections/{id}"));
    let change = |mut settings: Value| {
        settings["address"] = json!(address);
        s.send(Method::PATCH, &uri, Some(json!({ "settings": settings })))
    };
    let changed = change(json!({ "root_folder": "/media/two", "quality_profile": 4 })).await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = json(changed).await;
    assert_eq!(changed["facts"][1], json!({ "key": "fulfiller.root_folder", "values": { "path": "/media/two" } }));
    let gone = json(change(json!({ "root_folder": "/elsewhere" })).await).await;
    assert_eq!(gone["facts"][1], json!({ "key": "fulfiller.root_folder_gone", "values": { "path": "/elsewhere" } }));

    s.fake.set_down(true);
    let down = s.send(Method::GET, &format!("/api/v1/connections/{id}/fulfiller"), None).await;
    assert_eq!(down.status(), StatusCode::SERVICE_UNAVAILABLE);

    // Not for a connection that isn't Radarr's or Sonarr's.
    let tmdb_like = s.send(Method::GET, &format!("/api/v1/connections/{}/webhook", Uuid::from_u128(5)), None).await;
    assert_eq!(tmdb_like.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn members_see_neither_the_webhook_nor_the_choices() {
    let s = server(Some(MEMBER)).await;
    let id = Uuid::from_u128(7);
    for uri in [format!("/api/v1/connections/{id}/webhook"), format!("/api/v1/connections/{id}/fulfiller")] {
        assert_eq!(s.send(Method::GET, &uri, None).await.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(
        s.send(Method::POST, &format!("/api/v1/connections/{id}/webhook"), None).await.status(),
        StatusCode::FORBIDDEN
    );
}
