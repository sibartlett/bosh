//! Adding TMDB as a connection, and a library's works matched on it, with
//! a local stand-in for TMDB.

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
use metadata_tmdb::fake::{FakeMovie, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";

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
    media: tempfile::TempDir,
    fake: FakeTmdb,
    connections: integrations::Connections,
    api: Api,
    jobs: jobs::Jobs,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

async fn server(viewer: Option<Viewer>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(
        KEY,
        vec![FakeMovie {
            imdb: Some("tt0113277"),
            overview: "Bank robbers.",
            ..FakeMovie::new(949, "Heat", "1995-12-15")
        }],
    )
    .await;
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(metadata_tmdb::Tmdb::at(fake.api()))).unwrap();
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
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    let matcher = metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(scanner).handler(matcher).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let api = Api::new(context, db, accounts, catalog, connections.clone(), jobs.clone(), Arc::new(Signed(viewer)));
    let media = tempfile::tempdir().unwrap();
    let film = media.path().join("Heat (1995)/Heat (1995).mkv");
    std::fs::create_dir_all(film.parent().unwrap()).unwrap();
    std::fs::write(&film, vec![7; 4096]).unwrap();
    let file = std::fs::File::options().write(true).open(&film).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
    Server { _dir: dir, media, fake, connections, api, jobs }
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
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn an_administrator_adds_tmdb_and_movies_are_matched() {
    let s = server(Some(OWNER)).await;
    let added = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": KEY } })),
        )
        .await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let added = json(added).await;
    assert_eq!(added["connection"]["integration"], "tmdb");
    assert_eq!(added["connection"]["roles"], json!(["metadata_provider"]));
    assert_eq!(added["connection"]["secrets_set"], json!(["api_key"]));
    assert_eq!(added["connection"]["health"]["state"], "online");
    assert_eq!(added["facts"][0]["key"], "tmdb.key");
    assert!(!added.to_string().contains(KEY), "the key is never sent back");
    let id = added["connection"]["id"].as_str().unwrap().to_owned();

    let listed = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert!(listed["items"].as_array().unwrap().iter().any(|c| c["id"] == id.as_str()));
    assert!(!listed.to_string().contains(KEY));

    let root = s.media.path().to_str().unwrap();
    let library = json(
        s.send(
            Method::POST,
            "/api/v1/libraries",
            Some(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": root }] })),
        )
        .await,
    )
    .await;
    let library = library["id"].as_str().unwrap().to_owned();
    let works = format!("/api/v1/libraries/{library}/works");
    let mut listed = Value::Null;
    for n in 0..500 {
        listed = json(s.send(Method::GET, &works, None).await).await;
        if listed["items"][0]["origin"] == "provider" {
            break;
        }
        // The first scan and matching may pass each other: asking for a
        // scan queues matching again after it.
        if n == 100 {
            assert_eq!(
                s.send(Method::POST, &format!("/api/v1/libraries/{library}/scan"), None).await.status(),
                StatusCode::ACCEPTED
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let work = &listed["items"][0];
    assert_eq!(work["origin"], "provider", "{listed}");
    assert_eq!(work["title"], "Heat");
    assert_eq!(work["original_title"], "Heat");
    assert_eq!(work["summary"], "Bank robbers.");
    assert_eq!(
        work["ids"],
        json!([{ "provider": "imdb", "value": "tt0113277" }, { "provider": "tmdb", "value": "949" }])
    );

    let removed = s.send(Method::DELETE, &format!("/api/v1/connections/{id}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let again = s.send(Method::DELETE, &format!("/api/v1/connections/{id}"), None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_connection_that_doesnt_open_isnt_kept() {
    let s = server(Some(OWNER)).await;
    let refused = s
        .send(
            Method::POST,
            "/api/v1/connections",
            Some(json!({ "integration": "tmdb", "settings": { "api_key": "ffffffffffffffffffffffffffffffff" } })),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(refused).await["details"]["reason"], "tmdb.key_refused");
    assert!(s.fake.requests() > 0, "TMDB was asked");
    let listed = json(s.send(Method::GET, "/api/v1/connections", None).await).await;
    assert_eq!(listed["items"], json!([]));

    for body in [
        json!({ "integration": "nothing" }),
        json!({ "integration": "local" }),
        json!({ "integration": "tmdb", "settings": { "unknown": 1 } }),
        json!({ "integration": "tmdb", "name": "" }),
    ] {
        let bad = s.send(Method::POST, "/api/v1/connections", Some(body.clone())).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
}

#[tokio::test]
async fn only_administrators_see_or_change_connections() {
    let member = server(Some(MEMBER)).await;
    assert_eq!(member.send(Method::GET, "/api/v1/connections", None).await.status(), StatusCode::FORBIDDEN);
    let add = member.send(Method::POST, "/api/v1/connections", Some(json!({ "integration": "tmdb" }))).await;
    assert_eq!(add.status(), StatusCode::FORBIDDEN);
    let remove = member.send(Method::DELETE, &format!("/api/v1/connections/{}", Uuid::from_u128(9)), None).await;
    assert_eq!(remove.status(), StatusCode::FORBIDDEN);
    let nobody = server(None).await;
    assert_eq!(nobody.send(Method::GET, "/api/v1/connections", None).await.status(), StatusCode::UNAUTHORIZED);

    let owner = server(Some(OWNER)).await;
    let local = sources_local::this_computer(&owner.connections).await.unwrap();
    let kept = owner.send(Method::DELETE, &format!("/api/v1/connections/{local}"), None).await;
    assert_eq!(kept.status(), StatusCode::CONFLICT, "this computer's connection stays");
}
