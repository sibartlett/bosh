//! The profile's marks on a work: watched and unwatched, taken off Continue
//! Watching, Undo for each, and the changes on the event stream.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use api::{Api, Auth, Event, Viewer};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{DataField, NewLibrary, NewLocation, PlayedTo};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

/// Whoever `x-test-viewer` names: `sam` or `alex`; no one without it.
struct ByHeader;

impl Auth for ByHeader {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-test-viewer").and_then(|v| v.to_str().ok()) {
            Some("sam") => Some(SAM),
            Some("alex") => Some(ALEX),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };
const ALEX: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    catalog: catalog::Catalog,
    api: Api,
    heat: Uuid,
    copy: Uuid,
}

/// A movie library with Heat; Sam is 2 minutes into it.
async fn server() -> Server {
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
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Heat (1995).mkv"), b"heat").unwrap();
    let library = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = library.locations[0].id;
    scan::Scanner::new(context.clone(), catalog.clone(), connections.clone()).scan(location, || false).await.unwrap();
    let heat: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE title = 'Heat'").fetch_one(db.read()).await.unwrap();
    let copy: Uuid =
        sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1").bind(heat).fetch_one(db.read()).await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts::Accounts::new(context.clone(), db.clone()),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(ByHeader),
    );
    let s = Server { _dir: dir, _media: media, clock, catalog, api, heat, copy };
    s.play(SAM, 120_000).await;
    s
}

impl Server {
    async fn play(&self, viewer: Viewer, position: i64) {
        let played = PlayedTo {
            profile: viewer.profile,
            work: self.heat,
            copy: self.copy,
            edition_key: String::new(),
            position,
            duration: Some(600_000),
            credits: None,
        };
        self.catalog.played_to(&played).await.unwrap();
    }

    async fn send(&self, viewer: Option<&str>, method: Method, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        if let Some(viewer) = viewer {
            request = request.header("x-test-viewer", viewer);
        }
        let request = match body {
            Some(body) => {
                request.header("content-type", "application/json").body(Body::from(body.to_string())).unwrap()
            }
            None => request.body(Body::empty()).unwrap(),
        };
        self.api.router().oneshot(request).await.unwrap()
    }

    async fn json(&self, viewer: &str, method: Method, uri: &str, body: Option<Value>) -> Value {
        let response = self.send(Some(viewer), method, uri, body).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    async fn mark(&self, viewer: &str, body: Value) -> Value {
        self.json(viewer, Method::PUT, &format!("/api/v1/works/{}/watched", self.heat), Some(body)).await
    }

    async fn hide(&self, viewer: &str, hidden: bool) -> Value {
        let uri = format!("/api/v1/works/{}/hidden", self.heat);
        self.json(viewer, Method::PUT, &uri, Some(json!({ "hidden": hidden }))).await
    }

    async fn work(&self, viewer: &str) -> Value {
        self.json(viewer, Method::GET, &format!("/api/v1/works/{}", self.heat), None).await
    }

    /// The titles in the viewer's Continue Watching.
    async fn continuing(&self, viewer: &str) -> Vec<String> {
        let home = self.json(viewer, Method::GET, "/api/v1/home", None).await;
        home["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["kind"] == "continue_watching")
            .flat_map(|row| row["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()))
            .collect()
    }
}

#[tokio::test]
async fn marking_watched_holds_the_place_and_unwatched_brings_it_back() {
    let s = server().await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);
    s.clock.advance(Duration::from_secs(60));

    let marked = s.mark("sam", json!({ "watched": true })).await;
    assert_eq!(marked["watched"], true);
    assert!(marked.get("resume").is_none(), "{marked}");
    assert_eq!(marked["held"]["position_ms"], 120_000);
    assert_eq!(marked["was_watched"], false);
    assert!(s.continuing("sam").await.is_empty(), "off Continue Watching");
    let work = s.work("sam").await;
    assert_eq!(work["watched"], true);
    assert!(work.get("resume").is_none());
    assert_eq!(work["held"]["position_ms"], 120_000);
    // A play that names no start begins at the start, not the held place.
    assert_eq!(s.catalog.progress(SAM.profile, s.heat, "").await.unwrap(), None);

    // Marking again changes nothing.
    let again = s.mark("sam", json!({ "watched": true })).await;
    assert_eq!(again["was_watched"], true);

    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    assert_eq!(unmarked["watched"], false);
    assert_eq!(unmarked["resume"]["position_ms"], 120_000, "Back to Resume");
    assert_eq!(s.continuing("sam").await, ["Heat"]);
    assert_eq!(s.catalog.progress(SAM.profile, s.heat, "").await.unwrap().map(|p| p.position), Some(120_000));
}

#[tokio::test]
async fn marking_a_rewatch_watched_holds_its_place() {
    let s = server().await;
    s.play(SAM, 590_000).await;
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 120_000).await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);
    s.clock.advance(Duration::from_secs(60));
    let marked = s.mark("sam", json!({ "watched": true })).await;
    assert_eq!(marked["held"]["position_ms"], 120_000);
    assert!(s.continuing("sam").await.is_empty());
}

#[tokio::test]
async fn an_undo_after_a_play_or_out_of_bounds_is_refused() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/watched", s.heat);
    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    let marked = s.mark("sam", json!({ "watched": true })).await;
    // The earlier Undo is out of date once another mark came.
    let stale = json!({ "watched": false, "restore": unmarked["undo"] });
    assert_eq!(s.send(Some("sam"), Method::PUT, &uri, Some(stale)).await.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // A play that finishes it since: Undo would take it back, so it's refused.
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 590_000).await;
    let stale = json!({ "watched": false, "restore": marked["undo"] });
    let response = s.send(Some("sam"), Method::PUT, &uri, Some(stale)).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "the play since isn't taken back");
    assert_eq!(s.work("sam").await["watched"], true);

    // Choosing subtitles meanwhile doesn't stand in Undo's way.
    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    s.catalog.choose_subtitles(SAM.profile, s.heat, &catalog::SubtitleChoice::Off).await.unwrap();
    let undone = s.mark("sam", json!({ "watched": true, "restore": unmarked["undo"] })).await;
    assert_eq!(undone["watched"], true);

    let now = s.mark("sam", json!({ "watched": false })).await["undo"]
        .as_str()
        .unwrap()
        .split('.')
        .skip(3)
        .collect::<Vec<_>>()
        .join(".");
    // Out of bounds, or one that can't be read: refused as a value that
    // can't be used.
    for (was, status) in [
        ("w1.1.99999999999999", StatusCode::UNPROCESSABLE_ENTITY),
        ("w1.9999999999.1", StatusCode::UNPROCESSABLE_ENTITY),
        ("w1.1.-", StatusCode::UNPROCESSABLE_ENTITY),
        ("w0.0.5", StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let body = json!({ "watched": true, "restore": format!("{was}.{now}") });
        let response = s.send(Some("sam"), Method::PUT, &uri, Some(body)).await;
        assert_eq!(response.status(), status, "{was}");
    }
}

#[tokio::test]
async fn an_old_undo_is_refused_once_the_mark_came_back_to_what_it_left() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/watched", s.heat);
    s.mark("sam", json!({ "watched": true })).await;
    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    // Watched and unwatched again: the mark is as that Undo left it, but
    // it has changed since.
    s.clock.advance(Duration::from_secs(60));
    s.mark("sam", json!({ "watched": true })).await;
    s.mark("sam", json!({ "watched": false })).await;
    let stale = json!({ "watched": true, "restore": unmarked["undo"] });
    let response = s.send(Some("sam"), Method::PUT, &uri, Some(stale)).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(s.work("sam").await["watched"], false);
}

#[tokio::test]
async fn an_undos_date_ahead_of_the_clock_is_put_back_as_now() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/watched", s.heat);
    let now_ms = 1_795_000_000_000_i64;
    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    let after: Vec<&str> = unmarked["undo"].as_str().unwrap().split('.').skip(3).collect();
    // As a clock put back an hour since the mark leaves it.
    let ahead = format!("w1.1.{}.{}", now_ms + 60 * 60 * 1000, after.join("."));
    let undone = s.send(Some("sam"), Method::PUT, &uri, Some(json!({ "watched": true, "restore": ahead }))).await;
    assert_eq!(undone.status(), StatusCode::OK);
    let undone: Value = serde_json::from_slice(&undone.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let now: Vec<&str> = undone["undo"].as_str().unwrap().split('.').skip(3).take(3).collect();
    assert_eq!(now, ["w1", "1", &now_ms.to_string()], "dated now");
    // A play a moment later is a rewatch, not a place the mark holds.
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 120_000).await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);
}

#[tokio::test]
async fn an_undo_after_the_clock_went_back_keeps_the_place_it_held() {
    let s = server().await;
    // Sam's place, 2 minutes in, held by a mark a minute later.
    s.clock.advance(Duration::from_secs(60));
    s.mark("sam", json!({ "watched": true })).await;
    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);
    // The clock goes back an hour; Undo still holds the place.
    s.clock.set(std::time::UNIX_EPOCH + Duration::from_secs(1_795_000_000 - 60 * 60));
    let undone = s.mark("sam", json!({ "watched": true, "restore": unmarked["undo"] })).await;
    assert_eq!(undone["held"]["position_ms"], 120_000, "{undone}");
    assert!(s.continuing("sam").await.is_empty());
    let dated: Vec<&str> = undone["undo"].as_str().unwrap().split('.').skip(5).take(1).collect();
    assert_eq!(dated, ["1794996400000"], "dated now");
    // A play a minute later, before the mark's old date, is a rewatch.
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 300_000).await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);
    assert_eq!(s.work("sam").await["resume"]["position_ms"], 300_000);
}

#[tokio::test]
async fn marking_a_watched_work_again_changes_nothing() {
    let s = server().await;
    s.play(SAM, 590_000).await;
    let mut changes = s.catalog.people_changes();
    let again = s.mark("sam", json!({ "watched": true })).await;
    assert_eq!(again["was_watched"], true);
    s.hide("sam", true).await;
    assert_eq!(changes.recv().await.unwrap().fields, [DataField::Hidden], "nothing said for the mark");
}

#[tokio::test]
async fn undo_puts_the_mark_back_as_it_was() {
    let s = server().await;
    // Watched once, then a rewatch 2 minutes in.
    s.play(SAM, 590_000).await;
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 120_000).await;
    assert_eq!(s.continuing("sam").await, ["Heat"], "a rewatch continues");
    s.clock.advance(Duration::from_secs(60));

    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    assert_eq!(unmarked["was_watched"], true);
    let undo = unmarked["undo"].as_str().unwrap().to_owned();
    let undone = s.mark("sam", json!({ "watched": true, "restore": undo })).await;
    assert_eq!(undone["watched"], true);
    assert_eq!(undone["resume"]["position_ms"], 120_000, "still a rewatch, not a place held");
    assert_eq!(s.continuing("sam").await, ["Heat"]);

    // Marking watched now holds the rewatch's place; Undo frees it again.
    s.clock.advance(Duration::from_secs(60));
    let unmarked = s.mark("sam", json!({ "watched": false })).await;
    let marked = s.mark("sam", json!({ "watched": true })).await;
    assert!(s.continuing("sam").await.is_empty());
    let undone = s.mark("sam", json!({ "watched": false, "restore": marked["undo"] })).await;
    assert_eq!(undone["watched"], false);
    assert_eq!(s.continuing("sam").await, ["Heat"]);
    assert_eq!(unmarked["watched"], false);

    // An Undo that can't be read, or isn't for that mark, is refused as a
    // value that can't be used; a body that isn't a mark, as a request.
    let uri = format!("/api/v1/works/{}/watched", s.heat);
    for (body, status) in [
        (json!({ "watched": true, "restore": "nonsense" }), StatusCode::UNPROCESSABLE_ENTITY),
        (json!({ "watched": true, "restore": "w0.0.-.w1.1.5" }), StatusCode::UNPROCESSABLE_ENTITY),
        (json!({ "watched": "yes" }), StatusCode::BAD_REQUEST),
    ] {
        let response = s.send(Some("sam"), Method::PUT, &uri, Some(body.clone())).await;
        assert_eq!(response.status(), status, "{body}");
    }
}

#[tokio::test]
async fn a_work_taken_off_continue_watching_stays_off_until_played_again() {
    let s = server().await;
    let hidden = s.hide("sam", true).await;
    assert_eq!((hidden["hidden"].as_bool(), hidden["was_hidden"].as_bool()), (Some(true), Some(false)));
    assert!(s.continuing("sam").await.is_empty());
    let work = s.work("sam").await;
    assert_eq!(work["watched"], false, "not marked watched");
    assert_eq!(work["resume"]["position_ms"], 120_000, "its place stays");

    // Undo.
    s.hide("sam", false).await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);

    // Off again, then played: back.
    s.hide("sam", true).await;
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 180_000).await;
    assert_eq!(s.continuing("sam").await, ["Heat"]);
}

#[tokio::test]
async fn one_profiles_marks_never_touch_anothers() {
    let s = server().await;
    s.play(ALEX, 300_000).await;
    s.mark("sam", json!({ "watched": true })).await;
    s.hide("alex", true).await;
    let alex = s.work("alex").await;
    assert_eq!(alex["watched"], false);
    assert_eq!(alex["resume"]["position_ms"], 300_000);
    assert!(s.continuing("alex").await.is_empty(), "Alex took it off");
    let sam = s.work("sam").await;
    assert_eq!(sam["watched"], true);
    s.mark("sam", json!({ "watched": false })).await;
    assert_eq!(s.continuing("sam").await, ["Heat"], "Alex's hiding isn't Sam's");
}

#[tokio::test]
async fn marks_need_a_sign_in_a_work_and_a_body() {
    let s = server().await;
    let uri = format!("/api/v1/works/{}/watched", s.heat);
    let body = json!({ "watched": true });
    assert_eq!(s.send(None, Method::PUT, &uri, Some(body.clone())).await.status(), StatusCode::UNAUTHORIZED);
    let missing = format!("/api/v1/works/{}/watched", Uuid::from_u128(99));
    assert_eq!(s.send(Some("sam"), Method::PUT, &missing, Some(body.clone())).await.status(), StatusCode::NOT_FOUND);
    let missing = format!("/api/v1/works/{}/hidden", Uuid::from_u128(99));
    let hide = json!({ "hidden": true });
    assert_eq!(s.send(Some("sam"), Method::PUT, &missing, Some(hide)).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.send(Some("sam"), Method::PUT, &uri, None).await.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn each_change_goes_to_the_profiles_event_stream_alone() {
    let s = server().await;
    let mut changes = s.catalog.people_changes();
    s.mark("sam", json!({ "watched": true })).await;
    let marked = changes.recv().await.unwrap();
    assert_eq!((marked.profile, marked.work), (SAM.profile, s.heat));
    assert_eq!(marked.fields, [DataField::Watched, DataField::Progress]);
    s.hide("sam", true).await;
    let hidden = changes.recv().await.unwrap();
    assert_eq!(hidden.fields, [DataField::Hidden]);
    assert!(hidden.seq > marked.seq, "numbered per profile, in order");
    // Nothing changed, nothing said.
    s.hide("sam", true).await;
    s.clock.advance(Duration::from_secs(60));
    s.play(SAM, 200_000).await;
    let played = changes.recv().await.unwrap();
    assert_eq!(played.fields, [DataField::Progress, DataField::Hidden], "a rewatch, back on Continue Watching");
    // A play moving on: its place, for clients to space out.
    s.clock.advance(Duration::from_secs(10));
    s.play(SAM, 210_000).await;
    assert_eq!(changes.recv().await.unwrap().fields, [DataField::Progress]);
    // A report where it already was says nothing.
    s.clock.advance(Duration::from_secs(10));
    s.play(SAM, 210_000).await;
    s.hide("sam", true).await;
    assert_eq!(changes.recv().await.unwrap().fields, [DataField::Hidden]);

    let mut sams = s.send(Some("sam"), Method::GET, "/api/v1/events", None).await.into_body();
    let mut alexs = s.send(Some("alex"), Method::GET, "/api/v1/events", None).await.into_body();
    for event in Event::people(&marked) {
        s.api.hub().publish(event);
    }
    let sent = chunk(&mut sams).await.unwrap();
    assert!(sent.contains("event: work_changed\n"), "{sent}");
    assert!(sent.contains(&format!("\"work\":\"{}\"", s.heat)), "{sent}");
    assert!(sent.contains("\"fields\":[\"watched\",\"progress\"]"), "{sent}");
    assert!(sent.contains(&format!("\"profile_seq\":{}", marked.seq)), "{sent}");
    let elsewhere = tokio::time::timeout(Duration::from_millis(200), alexs.frame()).await;
    assert!(elsewhere.is_err(), "Alex isn't told of Sam's marks");
}

async fn chunk(body: &mut Body) -> Option<String> {
    let frame = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.unwrap()?.unwrap();
    Some(String::from_utf8(frame.into_data().unwrap_or_else(|_| Bytes::new()).to_vec()).unwrap())
}
