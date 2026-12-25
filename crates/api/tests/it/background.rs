//! Settings' background work (scanning.md#background-work): quiet hours,
//! seek previews' numbers and state, Make them now, failures, and each
//! library's switches and what was made for it.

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

use crate::Served;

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
    api: Served,
    jobs: jobs::Jobs,
    db: db::Db,
    context: Context,
    catalog: catalog::Catalog,
    connections: integrations::Connections,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

/// The API, its seek previews made by no transcoder (none is running).
async fn server(viewer: Option<Viewer>, previews: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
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
    let made = playback::Previews::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
        dir.path().join("generated"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(made.clone()).build();
    made.set_jobs(jobs.clone());
    let mut api = Api::new(
        context.clone(),
        db.clone(),
        accounts,
        catalog.clone(),
        connections.clone(),
        jobs.clone(),
        Arc::new(Signed(viewer)),
    );
    if previews {
        api = api.with_previews(made);
    }
    let media = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(media.path().join("Movies")).unwrap();
    std::fs::create_dir_all(media.path().join("Music")).unwrap();
    Server { _dir: dir, media, api: api.into(), jobs, db, context, catalog, connections }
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

    async fn library(&self, name: &str, kind: &str) -> String {
        let root = self.root(name);
        let added = self
            .send(
                Method::POST,
                "/api/v1/libraries",
                Some(json!({ "name": name, "kind": kind, "locations": [{ "root": root }] })),
            )
            .await;
        assert_eq!(added.status(), StatusCode::CREATED);
        json(added).await["id"].as_str().unwrap().to_owned()
    }

    /// A movies library of `files`, scanned and read as videos.
    async fn movies(&self, files: &[&str]) -> String {
        for file in files {
            std::fs::write(self.media.path().join("Movies").join(file), file).unwrap();
        }
        let movies = self.library("Movies", "movies").await;
        let location: Uuid = sqlx::query_scalar("SELECT id FROM locations").fetch_one(self.db.read()).await.unwrap();
        scan::Scanner::new(self.context.clone(), self.catalog.clone(), self.connections.clone())
            .scan(location, || false)
            .await
            .unwrap();
        let mut video = transcoder_api::MediaStream {
            kind: transcoder_api::StreamKind::Video,
            codec: "h264".into(),
            ..Default::default()
        };
        (video.width, video.height) = (Some(1920), Some(800));
        let info = transcoder_api::MediaInfo { duration_ms: Some(600_000), streams: vec![video], ..Default::default() };
        for file in self.catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
            let probed = catalog::Probed {
                probe: serde_json::to_string(&info).unwrap(),
                version: 1,
                media: playback::probe::summary(&info),
            };
            assert!(self.catalog.probed(&file, &probed).await.unwrap());
        }
        movies
    }

    async fn background(&self) -> Value {
        let read = self.send(Method::GET, "/api/v1/libraries/background", None).await;
        assert_eq!(read.status(), StatusCode::OK);
        json(read).await
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn background_work_says_how_far_previews_have_got() {
    let s = server(Some(OWNER), true).await;
    s.library("Movies", "movies").await;
    let read = s.background().await;
    // Learned, from 2:00 AM, as nothing has played.
    assert_eq!(read["quiet_hours"]["learned"], true);
    assert_eq!((read["quiet_hours"]["from"].as_u64(), read["quiet_hours"]["to"].as_u64()), (Some(2), Some(6)));
    assert!(read["quiet_hours"]["zone"].is_string());
    let kind = &read["kinds"][0];
    assert_eq!(kind["kind"], "previews");
    assert_eq!((kind["files"].as_u64(), kind["done"].as_u64(), kind["bytes"].as_i64()), (Some(0), Some(0), Some(0)));
    assert_eq!(kind["state"], "done");
    assert!(kind["off_for"].as_array().unwrap().is_empty());
    assert_eq!(kind["can_make_now"], false);
}

#[tokio::test]
async fn quiet_hours_are_set_or_learned() {
    let s = server(Some(OWNER), true).await;
    let set = s.send(Method::PUT, "/api/v1/libraries/background/hours", Some(json!({ "from": 23, "to": 5 }))).await;
    assert_eq!(set.status(), StatusCode::NO_CONTENT);
    let read = s.background().await;
    assert_eq!(read["quiet_hours"]["learned"], false);
    assert_eq!((read["quiet_hours"]["from"].as_u64(), read["quiet_hours"]["to"].as_u64()), (Some(23), Some(5)));
    for bad in [json!({ "from": 24, "to": 5 }), json!({ "from": 3, "to": 3 }), json!({ "from": 3 }), json!({})] {
        let refused = s.send(Method::PUT, "/api/v1/libraries/background/hours", Some(bad.clone())).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    let learned = s.send(Method::PUT, "/api/v1/libraries/background/hours", Some(json!({ "learned": true }))).await;
    assert_eq!(learned.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.background().await["quiet_hours"]["learned"], true);
}

#[tokio::test]
async fn make_them_now_and_back_to_quiet_hours() {
    let s = server(Some(OWNER), true).await;
    let now = s.send(Method::POST, "/api/v1/libraries/background/previews/now", None).await;
    assert_eq!(now.status(), StatusCode::ACCEPTED);
    let back = s.send(Method::DELETE, "/api/v1/libraries/background/previews/now", None).await;
    assert_eq!(back.status(), StatusCode::NO_CONTENT);
    let unknown = s.send(Method::POST, "/api/v1/libraries/background/chapters/now", None).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn failures_are_listed_and_unknown_files_cant_be_tried_again() {
    let s = server(Some(OWNER), true).await;
    let failed = s.send(Method::GET, "/api/v1/libraries/background/previews/failed", None).await;
    assert_eq!(failed.status(), StatusCode::OK);
    let failed = json(failed).await;
    assert_eq!(failed["total"], 0);
    assert!(failed["items"].as_array().unwrap().is_empty());
    let uri = format!("/api/v1/libraries/background/previews/failed/{}/retry", Uuid::from_u128(99));
    assert_eq!(s.send(Method::POST, &uri, None).await.status(), StatusCode::NOT_FOUND);
}

/// Try again says why a file can't be tried, and leaves its failure as it
/// was: nothing queued isn't a success.
#[tokio::test]
async fn try_again_says_why_a_file_cant_be_tried() {
    let s = server(Some(OWNER), true).await;
    let movies = s.movies(&["Heat (1995).mkv"]).await;
    let file: Uuid = sqlx::query_scalar("SELECT id FROM files").fetch_one(s.db.read()).await.unwrap();
    let change = async |sql: &'static str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    change(
        "INSERT INTO previews (fingerprint, size, version, made, error_code, error)
         SELECT fingerprint, size, 1, 5, 'unreadable', 'no' FROM files",
    )
    .await;
    let uri = format!("/api/v1/libraries/background/previews/failed/{file}/retry");
    let refused = async || {
        let answer = s.send(Method::POST, &uri, None).await;
        let status = answer.status();
        let body = json(answer).await;
        (status, body["details"]["reason"].clone(), body["message"].as_str().unwrap().to_owned())
    };
    let left = async || {
        let list = json(s.send(Method::GET, "/api/v1/libraries/background/previews/failed", None).await).await;
        (list["total"].clone(), list["items"][0].get("retry").cloned())
    };

    let (status, reason, said) = refused().await;
    assert_eq!((status, &reason), (StatusCode::CONFLICT, &json!("no_transcoder")), "{said}");
    assert_eq!(said, "It can't be tried again without the transcoder.");
    assert_eq!(left().await, (json!(1), None), "the failure stays as it was");

    change("UPDATE locations SET reachable = 0").await;
    let (status, reason, said) = refused().await;
    assert_eq!((status, &reason), (StatusCode::CONFLICT, &json!("offline")), "{said}");
    assert_eq!(said, "It can't be tried now: the folder it's in is offline.");
    assert_eq!(left().await, (json!(1), None));

    // One in line already can't be tried without the transcoder either.
    change("UPDATE locations SET reachable = 1").await;
    assert!(s.catalog.forget_preview_failure(file).await.unwrap());
    let (status, reason, said) = refused().await;
    assert_eq!((status, &reason), (StatusCode::CONFLICT, &json!("no_transcoder")), "{said}");

    let off = json!({ "background": { "previews": false } });
    assert!(s.send(Method::PATCH, &format!("/api/v1/libraries/{movies}"), Some(off)).await.status().is_success());
    let (status, reason, said) = refused().await;
    assert_eq!((status, &reason), (StatusCode::CONFLICT, &json!("off")), "{said}");
    assert_eq!(said, "It can't be tried: seek previews are off for its library.");

    // Gone, it isn't among them.
    change("UPDATE files SET missing_since = 1").await;
    let (status, _, said) = refused().await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(said, "That file is gone, or its seek previews were made since.");
}

#[tokio::test]
async fn a_librarys_switches_change_and_what_was_made_is_removed_once_off() {
    let s = server(Some(OWNER), true).await;
    let movies = s.library("Movies", "movies").await;
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{movies}"), None).await).await;
    assert_eq!(read["background"], json!({ "previews": true, "subtitles": true, "strm": false, "previews_bytes": 0 }));

    // Still on, nothing is removed.
    let uri = format!("/api/v1/libraries/{movies}/background/previews");
    assert_eq!(s.send(Method::DELETE, &uri, None).await.status(), StatusCode::CONFLICT);

    let changed = s
        .send(
            Method::PATCH,
            &format!("/api/v1/libraries/{movies}"),
            Some(json!({ "background": { "previews": false, "strm": true } })),
        )
        .await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = json(changed).await;
    assert_eq!(changed["name"], "Movies");
    assert_eq!(changed["background"]["previews"], false);
    assert_eq!(changed["background"]["strm"], true);
    assert_eq!(changed["background"]["subtitles"], true);
    let kind = &s.background().await["kinds"][0];
    assert_eq!(kind["state"], "off");
    assert_eq!(kind["off_for"][0]["name"], "Movies");

    let removed = s.send(Method::DELETE, &uri, None).await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(json(removed).await["bytes"], 0);
    let nowhere = format!("/api/v1/libraries/{}/background/previews", Uuid::from_u128(98));
    assert_eq!(s.send(Method::DELETE, &nowhere, None).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn music_has_no_previews() {
    let s = server(Some(OWNER), true).await;
    let music = s.library("Music", "music").await;
    let refused = s
        .send(
            Method::PATCH,
            &format!("/api/v1/libraries/{music}"),
            Some(json!({ "name": "Tunes", "background": { "previews": true } })),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Refused, nothing of it is kept.
    let read = json(s.send(Method::GET, &format!("/api/v1/libraries/{music}"), None).await).await;
    assert_eq!(read["name"], "Music");
}

#[tokio::test]
async fn members_and_servers_without_previews_are_refused() {
    let member = server(Some(MEMBER), true).await;
    assert_eq!(member.send(Method::GET, "/api/v1/libraries/background", None).await.status(), StatusCode::FORBIDDEN);
    let set = member.send(Method::PUT, "/api/v1/libraries/background/hours", Some(json!({ "learned": true }))).await;
    assert_eq!(set.status(), StatusCode::FORBIDDEN);
    let none = server(Some(OWNER), false).await;
    let read = none.send(Method::GET, "/api/v1/libraries/background", None).await;
    assert_eq!(read.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_copys_seek_previews_say_where_they_are() {
    let s = server(Some(OWNER), true).await;
    let movies = s.movies(&["Heat (1995).mkv"]).await;
    let (work, copy, file): (Uuid, Uuid, Uuid) =
        sqlx::query_as("SELECT c.work_id, c.id, p.file_id FROM copies c JOIN copy_parts p ON p.copy_id = c.id")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    let uri = format!("/api/v1/works/{work}/previews");
    // No transcoder is running: its previews can't be made yet.
    let read = json(s.send(Method::GET, &uri, None).await).await;
    assert_eq!(read["items"][0]["copy"], copy.to_string());
    assert_eq!(read["items"][0]["file"], file.to_string());
    assert_eq!(read["items"][0]["state"], "no_transcoder");
    // Off for its library, which it names.
    let off = format!("/api/v1/libraries/{movies}");
    let changed = s.send(Method::PATCH, &off, Some(json!({ "background": { "previews": false } }))).await;
    assert_eq!(changed.status(), StatusCode::OK);
    let read = json(s.send(Method::GET, &uri, None).await).await;
    assert_eq!(read["items"][0]["state"], "off");
    assert_eq!(read["items"][0]["library"]["name"], "Movies");
    // A work that isn't there, and a member, are refused.
    let nowhere = format!("/api/v1/works/{}/previews", Uuid::from_u128(97));
    assert_eq!(s.send(Method::GET, &nowhere, None).await.status(), StatusCode::NOT_FOUND);
    let member = server(Some(MEMBER), true).await;
    assert_eq!(member.send(Method::GET, &uri, None).await.status(), StatusCode::FORBIDDEN);
}

/// A copy in several files has no picture on the seek bar, whatever was made
/// for its files or its library's switch says: its row says so.
#[tokio::test]
async fn a_copy_in_several_files_says_it_gets_no_seek_previews() {
    let s = server(Some(OWNER), true).await;
    let movies = s.movies(&["Ronin (1998) - cd1.mkv", "Ronin (1998) - cd2.mkv"]).await;
    let copies: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT id, work_id FROM copies").fetch_all(s.db.read()).await.unwrap();
    let [(copy, work)] = copies[..] else { panic!("{copies:?}") };
    let uri = format!("/api/v1/works/{work}/previews");
    let none = |read: &Value| {
        assert_eq!(read["items"].as_array().unwrap().len(), 1, "{read}");
        let item = &read["items"][0];
        assert_eq!(item["copy"], copy.to_string());
        assert_eq!((&item["state"], &item["several_files"]), (&json!("none"), &json!(true)), "{read}");
    };
    none(&json(s.send(Method::GET, &uri, None).await).await);
    let off = json!({ "background": { "previews": false } });
    let changed = s.send(Method::PATCH, &format!("/api/v1/libraries/{movies}"), Some(off)).await;
    assert_eq!(changed.status(), StatusCode::OK);
    none(&json(s.send(Method::GET, &uri, None).await).await);
}

#[tokio::test]
async fn opening_a_title_probes_its_file_and_matches_it_next() {
    let s = server(Some(OWNER), true).await;
    std::fs::write(s.media.path().join("Movies").join("Heat (1995).mkv"), b"heat").unwrap();
    let movies = s.library("Movies", "movies").await;
    let location: Uuid = sqlx::query_scalar("SELECT id FROM locations").fetch_one(s.db.read()).await.unwrap();
    scan::Scanner::new(s.context.clone(), s.catalog.clone(), s.connections.clone())
        .scan(location, || false)
        .await
        .unwrap();
    let (work, file): (Uuid, Uuid) =
        sqlx::query_as("SELECT c.work_id, p.file_id FROM copies c JOIN copy_parts p ON p.copy_id = c.id")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(s.send(Method::GET, &format!("/api/v1/works/{work}"), None).await.status(), StatusCode::OK);
    // Queued as it's opened, beside the answer.
    let probe = playback::probe::file_subject(location, file);
    let mut queued = Vec::new();
    for _ in 0..500 {
        queued = s.jobs.list(100).await.unwrap();
        if queued.iter().any(|j| j.kind == metadata::MATCH) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let class =
        |kind: &str, subject: &str| queued.iter().find(|j| j.kind == kind && j.subject == subject).map(|j| j.class);
    assert_eq!(class(playback::PROBE, &probe), Some(jobs::Class::Waiting), "{queued:?}");
    assert_eq!(class(metadata::MATCH, &format!("{movies}/{work}")), Some(jobs::Class::Waiting), "{queued:?}");

    // Its own match waiting out a failure, or its library's, keeps its wait;
    // another title's doesn't hold this one back.
    let sql = async |sql: &'static str, kind: &str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(sql).bind(kind).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let own = format!("{movies}/{work}");
    for (failed, waits) in [(own.clone(), true), (movies.to_string(), true), (format!("{movies}/{file}"), false)] {
        sql("DELETE FROM jobs WHERE kind = ?1", metadata::MATCH).await;
        s.jobs.queue(metadata::MATCH, &failed, jobs::Class::Upkeep, false).await.unwrap();
        sql("UPDATE jobs SET attempts = 1, last_error = 'down' WHERE kind = ?1", metadata::MATCH).await;
        assert_eq!(s.send(Method::GET, &format!("/api/v1/works/{work}"), None).await.status(), StatusCode::OK);
        let asked = async || {
            let queued = s.jobs.list(100).await.unwrap();
            queued.iter().any(|j| j.kind == metadata::MATCH && j.subject == own && j.class == jobs::Class::Waiting)
        };
        // Beside the answer: long enough to see that nothing is queued.
        for _ in 0..if waits { 30 } else { 500 } {
            if asked().await {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(asked().await, !waits, "{failed}");
    }
}
