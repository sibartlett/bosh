//! Adding, reading, changing and removing libraries, their folders and
//! their order, the folders to make them from, and the server's language
//! and country, which libraries follow.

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
    db: db::Db,
    api: Api,
    jobs: jobs::Jobs,
    scanner: Arc<scan::Scanner>,
    context: Context,
    clock: Arc<ManualClock>,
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
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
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
    let watcher = scan::watch::Watcher::new(context.clone(), catalog.clone(), connections.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(scanner.clone()).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let api =
        Api::new(context.clone(), db.clone(), accounts, catalog, connections, jobs.clone(), Arc::new(Signed(viewer)))
            .with_scans(scanner.clone(), watcher);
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
    Server { _dir: dir, media, db, api, jobs, scanner, context, clock }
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
    let empty = json(s.send(Method::GET, "/api/v1/libraries", None).await).await;
    assert_eq!(empty["scan_kinds"], json!(["movies", "shows"]));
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

    // Read again, it's the same but for what the first scan has done since:
    // the folder's files and when it was last scanned.
    let mut read = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await).await;
    assert_eq!(read["locations"][0]["files"], 1);
    assert!(read["locations"][0]["last_scanned"].is_string());
    let mut added = added;
    for value in [&mut read, &mut added] {
        let folder = value["locations"][0].as_object_mut().unwrap();
        folder.remove("files");
        folder.remove("last_scanned");
        folder.remove("scan_queued");
        folder.remove("scanning");
    }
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
    // Each library says how many works it has, as its listing counts them.
    let libraries = json(s.send(Method::GET, "/api/v1/libraries", None).await).await;
    assert_eq!(libraries["items"][0]["works"], 1, "{libraries}");
    let shared = json(s.send(Method::GET, "/api/v1/libraries/order", None).await).await;
    assert_eq!(shared["items"][0]["works"], 1, "{shared}");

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
async fn a_scan_is_queued_until_every_folders_has_run() {
    let s = server(Some(OWNER)).await;
    // The scans wait, as behind other work.
    s.jobs.pause(scan::SCAN_LOCATION, None).await.unwrap();
    let locations = json!([{ "root": s.root("Movies") }, { "root": s.root("Shows") }]);
    let added = json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": locations })).await).await;
    let id = added["id"].as_str().unwrap().to_owned();
    let status = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}/scan"), None).await).await;
    assert_eq!((status["queued"].as_bool(), status["scanning"].as_bool()), (Some(true), Some(false)), "{status}");
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await).await;
    for folder in read["locations"].as_array().unwrap() {
        assert_eq!((folder["scan_queued"].as_bool(), folder["scanning"].as_bool()), (Some(true), Some(false)));
    }

    // Once every folder's scan has run, none is.
    s.jobs.resume(scan::SCAN_LOCATION).await.unwrap();
    let mut status = Value::Null;
    for _ in 0..500 {
        status = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}/scan"), None).await).await;
        if status["queued"] == false && status["scanning"] == false {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!((status["queued"].as_bool(), status["scanning"].as_bool()), (Some(false), Some(false)), "{status}");
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await).await;
    for folder in read["locations"].as_array().unwrap() {
        assert_eq!((folder["scan_queued"].as_bool(), folder["scanning"].as_bool()), (Some(false), Some(false)));
        assert!(folder["last_scanned"].is_string(), "{folder}");
    }
}

#[tokio::test]
async fn a_scan_joining_or_leaving_the_queue_is_told_to_who_sees_its_library() {
    let s = server(Some(OWNER)).await;
    tokio::spawn(s.api.send_scans_queued());
    s.jobs.pause(scan::SCAN_LOCATION, None).await.unwrap();
    let mut events = s.send(Method::GET, "/api/v1/events", None).await.into_body();
    let locations = json!([{ "root": s.root("Movies") }]);
    let added = json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": locations })).await).await;
    let (library, location) = (added["id"].as_str().unwrap(), added["locations"][0]["id"].as_str().unwrap());
    // Starting the scan must not repeat the queue announcement.
    let mut told = String::new();
    let mut next = async |queued: bool| loop {
        while let Some(end) = told.find("\n\n") {
            let event: String = told.drain(..end + 2).collect();
            if event.contains("event: scan_queued\n") {
                assert!(event.contains(&format!("\"queued\":{queued}")), "{event}");
                return event;
            }
        }
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), events.frame()).await.unwrap();
        told.push_str(&String::from_utf8_lossy(&frame.unwrap().unwrap().into_data().unwrap_or_default()));
    };
    // Queued as the library's added; the administrator is told its folder.
    let event = next(true).await;
    assert!(event.contains(&format!("\"library\":\"{library}\"")), "{event}");
    assert!(event.contains(&format!("\"location\":\"{location}\"")), "{event}");
    // Out of the queue once it has run, with no timer asked.
    s.jobs.resume(scan::SCAN_LOCATION).await.unwrap();
    let event = next(false).await;
    assert!(event.contains(&format!("\"library\":\"{library}\"")), "{event}");
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{library}"), None).await).await;
    assert_eq!(read["locations"][0]["scan_queued"], false, "the folder reads as the event said");
}

#[tokio::test]
async fn a_scan_whose_wait_runs_out_is_told_queued() {
    let s = server(Some(OWNER)).await;
    s.jobs.pause(scan::SCAN_LOCATION, None).await.unwrap();
    let locations = json!([{ "root": s.root("Movies") }]);
    let added = json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": locations })).await).await;
    let (library, location) = (added["id"].as_str().unwrap(), added["locations"][0]["id"].as_str().unwrap());
    // The scan waits a moment, as a retry does.
    let now = s.context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let until = i64::try_from(now.as_millis()).unwrap() + 2000;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE jobs SET not_before = ?1 WHERE kind = ?2")
        .bind(until)
        .bind(scan::SCAN_LOCATION)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{library}"), None).await).await;
    assert_eq!(read["locations"][0]["scan_queued"], false, "waiting for its time");
    let mut events = s.send(Method::GET, "/api/v1/events", None).await.into_body();
    tokio::spawn(s.api.send_scans_queued());
    // It has read the wait (2 s left) before the clock is moved past it.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    s.clock.advance(std::time::Duration::from_secs(3));
    // Told once the wait has run out, though nothing wrote to the queue.
    let mut told = String::new();
    let event = loop {
        if let Some(end) = told.find("\n\n") {
            let event: String = told.drain(..end + 2).collect();
            if event.contains("event: scan_queued\n") {
                break event;
            }
            continue;
        }
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), events.frame()).await.unwrap();
        told.push_str(&String::from_utf8_lossy(&frame.unwrap().unwrap().into_data().unwrap_or_default()));
    };
    assert!(event.contains("\"queued\":true"), "{event}");
    assert!(event.contains(&format!("\"location\":\"{location}\"")), "{event}");
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{library}"), None).await).await;
    assert_eq!(read["locations"][0]["scan_queued"], true, "the folder reads as the event said");
}

#[tokio::test]
async fn a_queue_that_cant_be_read_leaves_whether_a_scan_is_queued_unknown() {
    let s = server(Some(OWNER)).await;
    s.jobs.pause(scan::SCAN_LOCATION, None).await.unwrap();
    let locations = json!([{ "root": s.root("Movies") }]);
    let added = json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": locations })).await).await;
    let library = added["id"].as_str().unwrap();
    s.jobs.stop();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("ALTER TABLE jobs RENAME TO jobs_away").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{library}"), None).await).await;
    assert_eq!(read["locations"][0]["scan_queued"], Value::Null, "unknown, not \"not queued\": {read}");
    let status = json(s.send(Method::GET, &format!("/api/v1/libraries/{library}/scan"), None).await).await;
    assert_eq!(status["queued"], Value::Null, "{status}");
}

#[tokio::test]
async fn a_scan_under_way_is_queued_whatever_the_queue_said() {
    let s = server(Some(OWNER)).await;
    s.jobs.pause(scan::SCAN_LOCATION, None).await.unwrap();
    let locations = json!([{ "root": s.root("Movies") }, { "root": s.root("Shows") }]);
    let added = json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": locations })).await).await;
    let id = added["id"].as_str().unwrap().to_owned();
    let library: Uuid = id.parse().unwrap();
    let movies: Uuid = added["locations"][0]["id"].as_str().unwrap().parse().unwrap();
    // The queue read before the scan began, and its job taken since: the
    // queue says nothing of it, but it runs.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM jobs WHERE kind = ?1").bind(scan::SCAN_LOCATION).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let running = s.scanner.pretend(library, movies);
    let status = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}/scan"), None).await).await;
    assert_eq!((status["queued"].as_bool(), status["scanning"].as_bool()), (Some(true), Some(true)), "{status}");
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await).await;
    let folders: Vec<_> = read["locations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["id"] == movies.to_string(), f["scan_queued"].as_bool(), f["scanning"].as_bool()))
        .collect();
    assert_eq!(folders, [(true, Some(true), Some(true)), (false, Some(false), Some(false))], "{read}");

    // Once it ends, it isn't.
    drop(running);
    let status = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}/scan"), None).await).await;
    assert_eq!((status["queued"].as_bool(), status["scanning"].as_bool()), (Some(false), Some(false)), "{status}");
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

#[tokio::test]
async fn a_library_is_renamed_and_its_language_changed() {
    let s = server(Some(OWNER)).await;
    let added =
        json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("Movies") }] })).await)
            .await;
    let id = added["id"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/libraries/{id}");
    let refreshes = |s: &Server| {
        let jobs = s.jobs.clone();
        let id = id.clone();
        async move {
            let jobs = jobs.list(100).await.unwrap();
            jobs.iter().filter(|j| j.kind == metadata::REFRESH && j.subject == id).count()
        }
    };
    // The same language and country moves nothing.
    s.send(Method::PATCH, &uri, Some(json!({ "language": "en", "country": "US" }))).await;
    assert_eq!(refreshes(&s).await, 0);
    let changed =
        s.send(Method::PATCH, &uri, Some(json!({ "name": " Films ", "language": "fr", "country": "FR" }))).await;
    assert_eq!(refreshes(&s).await, 1, "the works matched are fetched again in the new language");
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = json(changed).await;
    assert_eq!((changed["name"].as_str(), changed["kind"].as_str()), (Some("Films"), Some("movies")));
    assert_eq!((changed["language"].as_str(), changed["country"].as_str()), (Some("fr"), Some("FR")));
    // As they were, but for what the first scan has done since.
    let folders = |library: &serde_json::Value| -> Vec<(String, String)> {
        let locations = library["locations"].as_array().unwrap();
        locations.iter().map(|l| (l["id"].to_string(), l["root"].to_string())).collect()
    };
    assert_eq!(folders(&changed), folders(&added), "its folders stay");
    let renamed = json(s.send(Method::PATCH, &uri, Some(json!({ "name": "Movies" }))).await).await;
    assert_eq!(renamed["language"], "fr", "a field not sent stays");

    for (body, field) in [
        (json!({ "name": "" }), "name"),
        (json!({ "language": "French" }), "language"),
        (json!({ "country": "fr" }), "country"),
    ] {
        let bad = s.send(Method::PATCH, &uri, Some(body.clone())).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(json(bad).await["details"]["fields"][field].is_string(), "{body}");
    }
    let kind = s.send(Method::PATCH, &uri, Some(json!({ "kind": "shows" }))).await;
    assert_eq!(kind.status(), StatusCode::BAD_REQUEST, "its kind stays what it was made as");
    let gone =
        s.send(Method::PATCH, &format!("/api/v1/libraries/{}", Uuid::from_u128(9)), Some(json!({ "name": "x" }))).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn folders_are_added_to_a_library_and_taken_away() {
    let s = server(Some(OWNER)).await;
    let added =
        json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("Movies") }] })).await)
            .await;
    let id = added["id"].as_str().unwrap().to_owned();
    let first = added["locations"][0]["id"].as_str().unwrap().to_owned();
    let locations = format!("/api/v1/libraries/{id}/locations");

    let more = s.send(Method::POST, &locations, Some(json!({ "root": s.root("Shows") }))).await;
    assert_eq!(more.status(), StatusCode::CREATED);
    let more = json(more).await;
    assert_eq!(more["root"], s.root("Shows").as_str());
    let twice = s.send(Method::POST, &locations, Some(json!({ "root": s.root("Shows") }))).await;
    assert_eq!(twice.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let missing = s.send(Method::POST, &locations, Some(json!({ "root": s.root("Nothing") }))).await;
    assert_eq!(missing.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}"), None).await).await;
    assert_eq!(read["locations"].as_array().unwrap().len(), 2);

    // Heat, found in the first folder, goes with it.
    let mut found = false;
    for _ in 0..500 {
        let works = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}/works"), None).await).await;
        if works["total"] == 1 {
            found = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(found, "the first scan finds Heat");
    let removed = s.send(Method::DELETE, &format!("{locations}/{first}"), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let works = json(s.send(Method::GET, &format!("/api/v1/libraries/{id}/works"), None).await).await;
    assert_eq!(works["total"], 0);
    assert!(s.media.path().join("Movies/Heat (1995)/Heat (1995).mkv").exists(), "nothing on disk is touched");
    let again = s.send(Method::DELETE, &format!("{locations}/{first}"), None).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
    let last = s.send(Method::DELETE, &format!("{locations}/{}", more["id"].as_str().unwrap()), None).await;
    assert_eq!(last.status(), StatusCode::CONFLICT, "a library keeps a folder");
    let elsewhere = s
        .send(
            Method::POST,
            &format!("/api/v1/libraries/{}/locations", Uuid::from_u128(9)),
            Some(json!({ "root": s.root("Movies") })),
        )
        .await;
    assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_libraries_are_put_in_order() {
    let s = server(Some(OWNER)).await;
    let mut ids = Vec::new();
    for (name, root) in [("Movies", "Movies"), ("Shows", "Shows")] {
        let added =
            json(s.add(json!({ "name": name, "kind": "movies", "locations": [{ "root": s.root(root) }] })).await).await;
        ids.push(added["id"].as_str().unwrap().to_owned());
    }
    let ordered = s.send(Method::PUT, "/api/v1/libraries/order", Some(json!({ "libraries": [ids[1], ids[0]] }))).await;
    assert_eq!(ordered.status(), StatusCode::OK);
    let names: Vec<String> = json(ordered).await["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["Shows", "Movies"]);
    let list = json(s.send(Method::GET, "/api/v1/libraries", None).await).await;
    assert_eq!(list["items"][0]["name"], "Shows");
    for body in [
        json!({ "libraries": [ids[0]] }),
        json!({ "libraries": [ids[0], ids[0]] }),
        json!({ "libraries": [ids[0], ids[1], Uuid::from_u128(9)] }),
    ] {
        let bad = s.send(Method::PUT, "/api/v1/libraries/order", Some(body.clone())).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
}

#[tokio::test]
async fn libraries_follow_the_servers_language_and_country() {
    let s = server(Some(OWNER)).await;
    let settings = json(s.send(Method::GET, "/api/v1/server/settings", None).await).await;
    assert_eq!(named(&settings), json!({ "name": null, "language": "en", "country": "US" }));
    let following =
        json(s.add(json!({ "name": "Movies", "kind": "movies", "locations": [{ "root": s.root("Movies") }] })).await)
            .await;
    let own = json(
        s.add(
            json!({ "name": "Shows", "kind": "shows", "language": "de", "locations": [{ "root": s.root("Shows") }] }),
        )
        .await,
    )
    .await;

    let changed =
        s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "name": "  Home  ", "language": "fr" }))).await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = json(changed).await;
    assert_eq!(named(&changed["settings"]), json!({ "name": "Home", "language": "fr", "country": "US" }));
    assert_eq!(changed["refetch"], json!([{ "what": "titles", "libraries": [following["id"]] }]));
    let movies =
        json(s.send(Method::GET, &format!("/api/v1/libraries/{}", following["id"].as_str().unwrap()), None).await)
            .await;
    assert_eq!(movies["language"], "fr");
    let shows =
        json(s.send(Method::GET, &format!("/api/v1/libraries/{}", own["id"].as_str().unwrap()), None).await).await;
    assert_eq!((shows["language"].as_str(), shows["country"].as_str()), (Some("de"), Some("US")), "its own stays");

    let country = json(s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "country": "GB" }))).await).await;
    let both: Vec<&Value> = country["refetch"][0]["libraries"].as_array().unwrap().iter().collect();
    assert_eq!((country["refetch"][0]["what"].as_str(), both.len()), (Some("ratings"), 2));
    let same = json(s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "country": "GB" }))).await).await;
    assert_eq!(same["refetch"], json!([]), "nothing changed, nothing is fetched again");
    let added = json(
        s.add(json!({ "name": "More", "kind": "movies", "locations": [{ "root": s.root("Movies/Heat (1995)") }] }))
            .await,
    )
    .await;
    assert_eq!(
        (added["language"].as_str(), added["country"].as_str()),
        (Some("fr"), Some("GB")),
        "a new one takes the server's"
    );

    let server = json(s.send(Method::GET, "/api/v1/server", None).await).await;
    assert_eq!(server["name"], "Home", "the sign-in page names it");
    for (body, field) in [
        (json!({ "name": "" }), "name"),
        (json!({ "name": "x".repeat(65) }), "name"),
        (json!({ "language": "French" }), "language"),
        (json!({ "country": "gb", "name": "Never saved" }), "country"),
        (json!({ "language": "en-12", "name": "Never saved" }), "language"),
    ] {
        let bad = s.send(Method::PATCH, "/api/v1/server/settings", Some(body.clone())).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(json(bad).await["details"]["fields"][field].is_string(), "{body}");
    }
    let kept = json(s.send(Method::GET, "/api/v1/server/settings", None).await).await;
    assert_eq!(named(&kept), json!({ "name": "Home", "language": "fr", "country": "GB" }), "nothing wrong is saved");
}

/// The server's name, language and country, of its settings.
fn named(settings: &Value) -> Value {
    json!({ "name": settings["name"], "language": settings["language"], "country": settings["country"] })
}

#[tokio::test]
async fn the_servers_time_zone_follows_the_hosts_until_its_set() {
    let s = server(Some(OWNER)).await;
    let host = context::Zone::host().name().to_owned();
    let settings = json(s.send(Method::GET, "/api/v1/server/settings", None).await).await;
    assert_eq!(
        (&settings["time_zone"], &settings["time_zone_set"], &settings["host_time_zone"]),
        (&json!(host), &json!(false), &json!(host))
    );
    let set = s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "time_zone": "asia/tokyo" }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let set = json(set).await;
    assert_eq!(
        (&set["settings"]["time_zone"], &set["settings"]["time_zone_set"]),
        (&json!("Asia/Tokyo"), &json!(true))
    );
    assert_eq!(set["refetch"], json!([]));
    assert_eq!(s.context.zone().name(), "Asia/Tokyo", "at once");

    for zone in ["Asia/Nowhere", "", "EST5EDT,M3.2.0,M11.1.0", "../etc/passwd"] {
        let bad =
            s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "time_zone": zone, "name": "Never" }))).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{zone}");
        assert!(json(bad).await["details"]["fields"]["time_zone"].is_string());
    }
    let kept = json(s.send(Method::GET, "/api/v1/server/settings", None).await).await;
    assert_eq!((&kept["time_zone"], &kept["name"]), (&json!("Asia/Tokyo"), &json!(null)), "nothing wrong is saved");

    let host_again =
        json(s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "time_zone": null }))).await).await;
    assert_eq!(
        (&host_again["settings"]["time_zone"], &host_again["settings"]["time_zone_set"]),
        (&json!(host), &json!(false))
    );
    assert_eq!(s.context.zone().name(), host);
    assert!(host_again["settings"].get("unknown_time_zone").is_none());

    // A name saved that the time zone database doesn't know (a later
    // release of it dropped it): the host's, and the name said.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE server_time_zone SET name = 'Mars/Olympus_Mons' WHERE id = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let unknown = json(s.send(Method::GET, "/api/v1/server/settings", None).await).await;
    assert_eq!(
        (&unknown["time_zone"], &unknown["time_zone_set"], &unknown["unknown_time_zone"]),
        (&json!(host), &json!(false), &json!("Mars/Olympus_Mons"))
    );
}

#[tokio::test]
async fn a_library_set_to_the_servers_language_keeps_it() {
    let s = server(Some(OWNER)).await;
    let library = |id: &Value| format!("/api/v1/libraries/{}", id.as_str().unwrap());
    let set = json(
        s.add(json!({
            "name": "Movies", "kind": "movies", "language": "en", "country": "US",
            "locations": [{ "root": s.root("Movies") }]
        }))
        .await,
    )
    .await;
    assert_eq!((&set["language_follows"], &set["country_follows"]), (&json!(false), &json!(false)), "{set}");
    let following =
        json(s.add(json!({ "name": "Shows", "kind": "shows", "locations": [{ "root": s.root("Shows") }] })).await)
            .await;
    assert_eq!((&following["language_follows"], &following["country_follows"]), (&json!(true), &json!(true)));

    let changed = json(
        s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "language": "fr", "country": "GB" }))).await,
    )
    .await;
    assert_eq!(
        changed["refetch"],
        json!([
            { "what": "titles", "libraries": [following["id"]] },
            { "what": "ratings", "libraries": [following["id"]] },
        ]),
        "only the one that follows"
    );
    let kept = json(s.send(Method::GET, &library(&set["id"]), None).await).await;
    assert_eq!((kept["language"].as_str(), kept["country"].as_str()), (Some("en"), Some("US")), "set on purpose");

    // Sent as null, it follows the server's again, which it takes at once.
    let back = s.send(Method::PATCH, &library(&set["id"]), Some(json!({ "language": null }))).await;
    assert_eq!(back.status(), StatusCode::OK);
    let back = json(back).await;
    assert_eq!((back["language"].as_str(), &back["language_follows"]), (Some("fr"), &json!(true)));
    assert_eq!((back["country"].as_str(), &back["country_follows"]), (Some("US"), &json!(false)));
    // Set to the server's own, it stops following.
    let own = json(s.send(Method::PATCH, &library(&following["id"]), Some(json!({ "country": "GB" }))).await).await;
    assert_eq!((own["country"].as_str(), &own["country_follows"]), (Some("GB"), &json!(false)));

    let changed = json(
        s.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "language": "de", "country": "IE" }))).await,
    )
    .await;
    let mut both = vec![set["id"].as_str().unwrap(), following["id"].as_str().unwrap()];
    both.sort_unstable();
    assert_eq!(changed["refetch"], json!([{ "what": "titles", "libraries": both }]), "neither follows the country");
    let set = json(s.send(Method::GET, &library(&set["id"]), None).await).await;
    assert_eq!((set["language"].as_str(), set["country"].as_str()), (Some("de"), Some("US")));
    let following = json(s.send(Method::GET, &library(&following["id"]), None).await).await;
    assert_eq!((following["language"].as_str(), following["country"].as_str()), (Some("de"), Some("GB")));
}

#[tokio::test]
async fn the_servers_settings_save_whole_or_not_at_all() {
    let s = server(Some(OWNER)).await;
    // The database fails after the name is written, at the language.
    let mut tx = s.db.write().await.unwrap();
    sqlx::raw_sql("CREATE TRIGGER refuse BEFORE UPDATE ON catalog_defaults BEGIN SELECT RAISE(ABORT, 'refused'); END")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let change = json!({ "name": "Home", "language": "fr", "time_zone": "Asia/Tokyo" });
    let failed = s.send(Method::PATCH, "/api/v1/server/settings", Some(change)).await;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let kept = json(s.send(Method::GET, "/api/v1/server/settings", None).await).await;
    assert_eq!(named(&kept), json!({ "name": null, "language": "en", "country": "US" }), "the name isn't saved alone");
    assert_eq!(kept["time_zone_set"], false, "nor the time zone");
    assert_eq!(s.context.zone().name(), "UTC");
}

#[tokio::test]
async fn only_administrators_see_or_change_the_servers_settings() {
    let member = server(Some(MEMBER)).await;
    assert_eq!(member.send(Method::GET, "/api/v1/server/settings", None).await.status(), StatusCode::FORBIDDEN);
    let change = member.send(Method::PATCH, "/api/v1/server/settings", Some(json!({ "name": "Mine" }))).await;
    assert_eq!(change.status(), StatusCode::FORBIDDEN);
    let id = Uuid::from_u128(9);
    for (method, uri, body) in [
        (Method::PATCH, format!("/api/v1/libraries/{id}"), json!({ "name": "x" })),
        (Method::POST, format!("/api/v1/libraries/{id}/locations"), json!({ "root": "/" })),
        (Method::DELETE, format!("/api/v1/libraries/{id}/locations/{id}"), json!(null)),
        (Method::PUT, "/api/v1/libraries/order".to_owned(), json!({ "libraries": [] })),
    ] {
        let refused = member.send(method.clone(), &uri, Some(body)).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let nobody = server(None).await;
    assert_eq!(nobody.send(Method::GET, "/api/v1/server/settings", None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        nobody.send(Method::GET, "/api/v1/server", None).await.status(),
        StatusCode::OK,
        "what the server is is public"
    );
}

fn urlencode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
