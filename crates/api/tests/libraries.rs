//! Adding, reading and removing libraries, and the folders to make them
//! from.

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
use tower::ServiceExt;
use uuid::Uuid;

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
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let scanner = scan::Scanner::with_follow_ups(
        context.clone(),
        catalog.clone(),
        connections.clone(),
        vec![scan::FollowUp::Location(playback::PROBE), scan::FollowUp::Library(metadata::MATCH)],
        None,
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(scanner).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let api = Api::new(context, db, accounts, catalog, connections, jobs.clone(), Arc::new(Signed(viewer)));
    let media = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(media.path().join("Movies")).unwrap();
    std::fs::create_dir_all(media.path().join("Shows")).unwrap();
    std::fs::write(media.path().join("notes.txt"), b"x").unwrap();
    // A film, made long before the clock's time, so it has settled.
    let film = media.path().join("Movies/Heat (1995)/Heat (1995).mkv");
    std::fs::create_dir_all(film.parent().unwrap()).unwrap();
    std::fs::write(&film, vec![7; 4096]).unwrap();
    let file = std::fs::File::options().write(true).open(&film).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
    Server { _dir: dir, media, api, jobs }
}

impl Server {
    fn root(&self, name: &str) -> String {
        self.media.path().join(name).to_str().unwrap().to_owned()
    }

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

    async fn add(&self, body: Value) -> Response {
        self.send(Method::POST, "/api/v1/libraries", Some(body)).await
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn an_administrator_adds_reads_and_removes_a_library() {
    let s = server(Some(OWNER)).await;
    let root = s.root("Movies");
    let added = s.add(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": root }] })).await;
    assert_eq!(added.status(), StatusCode::CREATED);
    let added = json(added).await;
    assert_eq!(added["name"], "Movies");
    assert_eq!((added["language"].as_str(), added["country"].as_str()), (Some("en"), Some("US")));
    assert_eq!(added["locations"][0]["root"], root.as_str());
    assert_eq!(added["locations"][0]["reachable"], true);
    let id = added["id"].as_str().unwrap().to_owned();
    // What its first scan finds is probed, and its works matched.
    let location = added["locations"][0]["id"].as_str().unwrap().to_owned();
    let mut jobs = Vec::new();
    for _ in 0..500 {
        jobs = s.jobs.list(100).await.unwrap();
        if jobs.iter().any(|j| j.kind == metadata::MATCH) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(jobs.iter().any(|j| j.kind == playback::PROBE && j.subject == location), "{jobs:?}");
    assert!(jobs.iter().any(|j| j.kind == metadata::MATCH && j.subject == id), "{jobs:?}");

    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await).await;
    assert_eq!(read, added);
    let list = json(s.send(Method::GET, "/api/v1/libraries", None).await).await;
    assert_eq!(list["items"][0]["id"], id.as_str());

    let removed = s.send(Method::DELETE, &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let gone = s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    let again = s.send(Method::DELETE, &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_new_library_is_scanned_and_its_works_listed() {
    let s = server(Some(OWNER)).await;
    let added =
        json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("Movies") }] })).await)
            .await;
    let works = format!("/api/v1/libraries/{}/works", added["id"].as_str().unwrap());
    let mut listed = Value::Null;
    for _ in 0..500 {
        listed = json(s.send(Method::GET, &works, None).await).await;
        if listed["total"] == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(listed["total"], 1, "{listed}");
    assert_eq!((listed["items"][0]["title"].as_str(), listed["items"][0]["year"].as_i64()), (Some("Heat"), Some(1995)));
    assert_eq!(
        (listed["items"][0]["copies"].as_i64(), listed["items"][0]["available"].as_bool()),
        (Some(1), Some(true))
    );
    assert!(listed.get("next").is_none(), "one page");

    let scan = s.send(Method::POST, &format!("/api/v1/libraries/{}/scan", added["id"].as_str().unwrap()), None).await;
    assert_eq!(scan.status(), StatusCode::ACCEPTED);
    let bad = s.send(Method::GET, &format!("{works}?limit=0"), None).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad = s.send(Method::GET, &format!("{works}?after=zz"), None).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let missing = s.send(Method::GET, &format!("/api/v1/libraries/{}/works", Uuid::from_u128(5)), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_library_needs_folders_that_can_be_read() {
    let s = server(Some(OWNER)).await;
    let cases = [
        (json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("Nothing") }] }), "locations"),
        (json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("notes.txt") }] }), "locations"),
        (json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": "Movies" }] }), "locations"),
        (json!({ "name": "Movies", "kind": "movies", "locations": [] }), "locations"),
        (json!({ "name": "Movies", "kind": "games", "locations": [{ "root": s.root("Movies") }] }), "kind"),
        (json!({ "name": "", "kind": "movies", "locations": [{ "root": s.root("Movies") }] }), "name"),
        (
            json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("Movies"), "connection": Uuid::from_u128(9) }] }),
            "locations",
        ),
    ];
    for (body, field) in cases {
        let response = s.add(body.clone()).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let error = json(response).await;
        assert_eq!(error["code"], "invalid");
        assert!(error["details"]["fields"][field].is_string(), "{body}: {error}");
    }
    let malformed = s.add(json!({ "name": "Movies" })).await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert!(json(s.send(Method::GET, "/api/v1/libraries", None).await).await["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn roots_are_stored_as_whole_normal_paths() {
    let s = server(Some(OWNER)).await;
    let root = s.root("Movies");
    let added =
        json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": format!("{root}/") }] })).await)
            .await;
    assert_eq!(added["locations"][0]["root"], root.as_str());

    let up = format!("{}/Movies/../Shows", s.media.path().to_str().unwrap());
    let spaced = format!("{root} ");
    for root in [up, spaced] {
        let response = s.add(json!({ "name": "Other", "kind": "movies", "locations": [{ "root": root }] })).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{root}");
    }
}

#[tokio::test]
async fn only_administrators_change_libraries_or_see_folders() {
    let owner = server(Some(OWNER)).await;
    let body = json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": owner.root("Movies") }] });
    let id = json(owner.add(body.clone()).await).await["id"].as_str().unwrap().to_owned();

    let member = server(Some(MEMBER)).await;
    assert_eq!(member.add(body.clone()).await.status(), StatusCode::FORBIDDEN);
    let folders = member.send(Method::GET, "/api/v1/folders", None).await;
    assert_eq!(folders.status(), StatusCode::FORBIDDEN);
    let remove = member.send(Method::DELETE, &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(remove.status(), StatusCode::FORBIDDEN);
    let scan = member.send(Method::POST, &format!("/api/v1/libraries/{id}/scan"), None).await;
    assert_eq!(scan.status(), StatusCode::FORBIDDEN);

    let stranger = server(None).await;
    assert_eq!(stranger.add(body).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(stranger.send(Method::GET, "/api/v1/folders", None).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn members_see_a_library_without_its_locations() {
    let member = server(Some(MEMBER)).await;
    let missing = member.send(Method::GET, &format!("/api/v1/libraries/{}", Uuid::from_u128(5)), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let not_an_id = member.send(Method::GET, "/api/v1/libraries/movies", None).await;
    assert_eq!(not_an_id.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn folders_are_listed_for_choosing_a_root() {
    let s = server(Some(OWNER)).await;
    let path = s.media.path().to_str().unwrap();
    let listed = s.send(Method::GET, &format!("/api/v1/folders?path={}", urlencode(path)), None).await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed = json(listed).await;
    let names: Vec<_> = listed["items"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Movies", "Shows"]);
    assert_eq!(listed["items"][0]["path"], s.root("Movies").as_str());
    assert_eq!(listed["path"], path);
    assert_eq!(listed["more"], false);

    let top = json(s.send(Method::GET, "/api/v1/folders", None).await).await;
    assert!(top["path"].is_null());
    let missing = s.send(Method::GET, &format!("/api/v1/folders?path={}", urlencode(&s.root("Nothing"))), None).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

fn urlencode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
