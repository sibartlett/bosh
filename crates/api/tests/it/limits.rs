//! Profiles' limits through the API (accounts.md#limits): who sets them,
//! and that browsing, the available filter, the counts, a work's page,
//! search, people and starting playback agree for a limited profile and
//! an unlimited one (PLAN.md's test for phase 1b's limits).

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use catalog::{Catalog, Metadata, NewCredit, NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::Served;

use crate::told::told_until;

/// The owner, an administrator.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// A member's main profile, with no limits.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of Sam's account: the one limited.
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };
const DEVICE: &str = "00000000-0000-0000-0000-00000000000a";

/// Signed in as the profile the request's `x-as` header names.
struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("sam") => Some(SAM),
            Some("kid") => Some(KID),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

struct Server {
    _dir: tempfile::TempDir,
    _kids_media: tempfile::TempDir,
    _movies_media: tempfile::TempDir,
    api: Served,
    db: db::Db,
    context: Context,
    clock: Arc<ManualClock>,
    kids: Uuid,
    movies: Uuid,
    toy_story: Uuid,
    /// The 4K copy, in Movies.
    uhd: Uuid,
    heat: Uuid,
    actor: Uuid,
}

fn info(width: i64, height: i64) -> MediaInfo {
    MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(600_000),
        streams: vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "h264".into(),
                width: Some(width),
                height: Some(height),
                ..MediaStream::default()
            },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                channels: Some(2),
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    }
}

/// A movie's file, in a folder of its own.
fn write(folder: &Path, name: &str) {
    let movie = name.split(" - ").next().unwrap().trim_end_matches(".mp4");
    let path = folder.join(movie).join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Each its own bytes: the same fingerprint reads as one file moved.
    let bytes: Vec<u8> = name.bytes().cycle().take(10_000).collect();
    std::fs::write(&path, bytes).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
}

/// Matches every unmatched work of `library` titled `title` as tmdb's
/// `id`, rated `rating` in the US, with `actor` in it: two libraries'
/// works of the same movie become one.
async fn matched(catalog: &Catalog, library: Uuid, title: &str, id: &str, rating: &str) {
    for work in catalog.unmatched_works(library, "movie", 0, None, 100).await.unwrap() {
        if work.title != title {
            continue;
        }
        let found = Metadata {
            ids: vec![("tmdb".into(), id.into())],
            title: title.into(),
            year: work.year,
            content_rating: Some(("US".into(), rating.into())),
            credits: vec![NewCredit {
                person: format!("p{id}"),
                name: format!("Actor of {title}"),
                role: "cast".into(),
                character: None,
                order: 0,
                photo_url: None,
            }],
            ..Metadata::default()
        };
        catalog.write_match(&work, "tmdb", &found).await.unwrap();
    }
}

/// Two libraries: Kids Movies with Toy Story's HD copy, offline, and
/// Movies with its 4K copy, reachable, and Heat (rated R). The kid's
/// profile sees Kids Movies only.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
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
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = Catalog::new(context.clone(), db.clone());
    let kids_media = tempfile::tempdir().unwrap();
    let movies_media = tempfile::tempdir().unwrap();
    write(kids_media.path(), "Toy Story (1995).mp4");
    write(movies_media.path(), "Toy Story (1995) - 2160p.mp4");
    write(movies_media.path(), "Heat (1995).mp4");
    let mut libraries = Vec::new();
    for (name, media) in [("Kids Movies", &kids_media), ("Movies", &movies_media)] {
        let added = catalog
            .add_library(NewLibrary {
                name: name.into(),
                kind: "movies".into(),
                language: "en".into(),
                country: "US".into(),
                locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
            })
            .await
            .unwrap();
        let location = added.locations[0].id;
        let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
        scanner.scan(location, || false).await.unwrap();
        for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
            let info = if file.path.contains("2160p") { info(3840, 2160) } else { info(1280, 720) };
            let probed = Probed {
                probe: serde_json::to_string(&info).unwrap(),
                version: 1,
                media: playback::probe::summary(&info),
            };
            assert!(catalog.probed(&file, &probed).await.unwrap());
        }
        libraries.push((added.library.id, location));
    }
    let [(kids, kids_location), (movies, _)] = libraries[..] else { unreachable!() };
    matched(&catalog, kids, "Toy Story", "862", "G").await;
    matched(&catalog, movies, "Toy Story", "862", "G").await;
    matched(&catalog, movies, "Heat", "949", "R").await;
    catalog.recount_copy_durations(None).await.unwrap();
    // The HD copy's folder is offline.
    catalog.set_reachable(kids_location, false).await.unwrap();
    let toy_story: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE title = 'Toy Story'").fetch_one(db.read()).await.unwrap();
    let heat: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE title = 'Heat'").fetch_one(db.read()).await.unwrap();
    let uhd: Uuid = sqlx::query_scalar(
        "SELECT p.copy_id FROM copy_parts p JOIN files f ON f.id = p.file_id
         WHERE f.path LIKE '%2160p%'",
    )
    .fetch_one(db.read())
    .await
    .unwrap();
    let actor: Uuid =
        sqlx::query_scalar("SELECT id FROM people WHERE name = 'Actor of Heat'").fetch_one(db.read()).await.unwrap();
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in [(OWNER, "Owner", 1, 1), (SAM, "Sam", 3, 1), (KID, "Kid", 3, 0)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, ?5, 0)")
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let api = Api::new(context.clone(), db.clone(), accounts, catalog, connections, jobs, Arc::new(As))
        .with_playback(playback);
    Server {
        _dir: dir,
        _kids_media: kids_media,
        _movies_media: movies_media,
        api: api.into(),
        db,
        context,
        clock,
        kids,
        movies,
        toy_story,
        uhd,
        heat,
        actor,
    }
}

impl Server {
    async fn send(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn get(&self, who: &str, uri: &str) -> (StatusCode, Value) {
        let response = self.send(who, Method::GET, uri, None).await;
        let status = response.status();
        (status, json(response).await)
    }

    async fn limit_kid(&self, limits: Value) -> (StatusCode, Value) {
        let response =
            self.send("sam", Method::PUT, &format!("/api/v1/profiles/{}/limits", KID.profile), Some(limits)).await;
        let status = response.status();
        (status, json(response).await)
    }

    async fn play(&self, who: &str) -> (StatusCode, Value) {
        let body = json!({
            "work": self.toy_story,
            "device": DEVICE,
            "profile": {
                "containers": ["mp4"],
                "video": [{ "codec": "h264" }],
                "audio_decode": ["aac"],
                "seamless_switch": false,
            },
        });
        let response = self.send(who, Method::POST, "/api/v1/play", Some(body)).await;
        let status = response.status();
        (status, json(response).await)
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap() }
}

fn titles(list: &Value) -> Vec<String> {
    list["items"].as_array().unwrap().iter().map(|w| w["title"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn browsing_the_available_filter_counts_and_playing_agree_for_both_profiles() {
    let s = server().await;
    let (status, _) = s.limit_kid(json!({ "libraries": [s.kids] })).await;
    assert_eq!(status, StatusCode::OK);

    // Browsing: the kid sees Kids Movies alone.
    let (_, sams) = s.get("sam", "/api/v1/libraries").await;
    let (_, kids) = s.get("kid", "/api/v1/libraries").await;
    assert_eq!(sams["items"].as_array().unwrap().len(), 2);
    let kids: Vec<&str> = kids["items"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(kids, ["Kids Movies"]);
    let movies = format!("/api/v1/libraries/{}/works", s.movies);
    assert_eq!(s.get("kid", &movies).await.0, StatusCode::NOT_FOUND, "a library it doesn't see isn't there");
    assert_eq!(s.get("kid", &format!("/api/v1/libraries/{}", s.movies)).await.0, StatusCode::NOT_FOUND);

    // In Kids Movies, Toy Story: one copy for the kid, offline; two for
    // Sam, one of which plays.
    let kids_works = format!("/api/v1/libraries/{}/works", s.kids);
    let (_, sams) = s.get("sam", &kids_works).await;
    let (_, kids) = s.get("kid", &kids_works).await;
    assert_eq!((titles(&sams), titles(&kids)), (vec!["Toy Story".to_owned()], vec!["Toy Story".to_owned()]));
    assert_eq!((sams["items"][0]["copies"].clone(), sams["items"][0]["available"].clone()), (json!(2), json!(true)));
    assert_eq!((kids["items"][0]["copies"].clone(), kids["items"][0]["available"].clone()), (json!(1), json!(false)));

    // The available filter and the counts agree with that.
    let available = format!("{kids_works}?available=true");
    let (_, sams) = s.get("sam", &available).await;
    let (_, kids) = s.get("kid", &available).await;
    assert_eq!((titles(&sams), sams["total"].clone()), (vec!["Toy Story".to_owned()], json!(1)));
    assert_eq!((titles(&kids), kids["total"].clone()), (Vec::<String>::new(), json!(0)));
    let (_, kids_all) = s.get("kid", &kids_works).await;
    assert_eq!(kids_all["total"], 1);

    // The work's page: the kid's has the HD copy alone, offline; nothing
    // of the 4K copy.
    let page = format!("/api/v1/works/{}", s.toy_story);
    let (_, sams) = s.get("sam", &page).await;
    let (_, kids) = s.get("kid", &page).await;
    assert_eq!(sams["copies"].as_array().unwrap().len(), 2);
    assert_eq!(kids["copies"].as_array().unwrap().len(), 1);
    assert_eq!(kids["copies"][0]["available"], false);
    assert_eq!(kids["available"], false);
    assert!(!kids.to_string().contains(&s.uhd.to_string()), "no trace of the other copy: {kids}");
    assert!(!kids.to_string().contains("2160"), "{kids}");

    // Playing: Sam's plays the 4K copy; the kid's is refused as
    // unavailable, with no path, and no trace of the other copy.
    let (status, sams) = s.play("sam").await;
    assert_eq!(status, StatusCode::OK, "{sams}");
    assert_eq!(sams["copy"], json!(s.uhd));
    let (status, kids) = s.play("kid").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{kids}");
    assert_eq!(kids["code"], "unavailable");
    let said = kids.to_string();
    assert!(!said.contains(&s.uhd.to_string()) && !said.contains("2160") && !said.contains('/'), "{said}");
    // Asking for the 4K copy by its id is the same as asking for none.
    let body = json!({ "work": s.toy_story, "copy": s.uhd, "device": DEVICE, "profile": { "containers": ["mp4"], "video": [{ "codec": "h264" }], "audio_decode": ["aac"] } });
    let response = s.send("kid", Method::POST, "/api/v1/play", Some(body)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    // What the kid sees, as Sam reads it.
    let (status, sees) = s.get("sam", &format!("/api/v1/profiles/{}/sees", KID.profile)).await;
    assert_eq!(status, StatusCode::OK, "{sees}");
    assert_eq!((sees["works"].clone(), sees["of"].clone()), (json!(1), json!(2)));
}

#[tokio::test]
async fn an_age_limit_hides_what_its_rating_is_above_everywhere() {
    let s = server().await;
    let (status, limits) = s.limit_kid(json!({ "age": { "how": "age", "age": 12 } })).await;
    assert_eq!(status, StatusCode::OK, "{limits}");
    let heat = format!("/api/v1/works/{}", s.heat);
    assert_eq!(s.get("sam", &heat).await.0, StatusCode::OK);
    assert_eq!(s.get("kid", &heat).await.0, StatusCode::NOT_FOUND, "Heat is rated R");
    assert_eq!(s.get("kid", &format!("/api/v1/works/{}", s.toy_story)).await.0, StatusCode::OK, "rated G");
    // A library's list and its count.
    let movies = format!("/api/v1/libraries/{}/works", s.movies);
    let (_, sams) = s.get("sam", &movies).await;
    let (_, kids) = s.get("kid", &movies).await;
    assert_eq!((sams["total"].clone(), kids["total"].clone()), (json!(2), json!(1)));
    assert_eq!(titles(&kids), ["Toy Story"]);
    // Home's rows.
    let (_, sams) = s.get("sam", "/api/v1/home").await;
    let (_, kids) = s.get("kid", "/api/v1/home").await;
    assert!(sams.to_string().contains("Heat"), "{sams}");
    assert!(!kids.to_string().contains("Heat") && kids.to_string().contains("Toy Story"), "{kids}");
    // Its pictures.
    let poster = format!("/api/v1/works/{}/artwork/poster", s.heat);
    assert_eq!(s.get("kid", &poster).await.0, StatusCode::NOT_FOUND);
    // Search, people and their photos.
    let (_, found) = s.get("kid", "/api/v1/search?q=heat").await;
    assert!(!found.to_string().contains("Heat"), "{found}");
    let (_, found) = s.get("sam", "/api/v1/search?q=heat").await;
    assert!(found.to_string().contains("Heat"), "{found}");
    let person = format!("/api/v1/people/{}", s.actor);
    assert_eq!(s.get("sam", &person).await.0, StatusCode::OK);
    assert_eq!(s.get("kid", &person).await.0, StatusCode::NOT_FOUND, "seen only in a work it doesn't see");
    assert_eq!(s.get("kid", &format!("{person}/photo")).await.0, StatusCode::NOT_FOUND);
    let (_, found) = s.get("kid", "/api/v1/search?q=actor").await;
    assert!(!found.to_string().contains("Actor of Heat"), "{found}");
    // Watch state and artwork routes answer as for a work that isn't there.
    let mark = Some(json!({ "watched": true }));
    let watched = s.send("kid", Method::PUT, &format!("/api/v1/works/{}/watched", s.heat), mark).await;
    assert_eq!(watched.status(), StatusCode::NOT_FOUND);
    // A label shown lets it through, and a label hidden wins.
    let labelled = s
        .send("owner", Method::PUT, &format!("/api/v1/works/{}/labels", s.heat), Some(json!({ "labels": ["Family"] })))
        .await;
    assert_eq!(labelled.status(), StatusCode::OK);
    s.limit_kid(json!({ "age": { "how": "age", "age": 12 }, "shown": ["family"] })).await;
    assert_eq!(s.get("kid", &heat).await.0, StatusCode::OK);
    s.limit_kid(json!({ "age": { "how": "age", "age": 12 }, "shown": ["family"], "hidden": ["Family"] })).await;
    assert_eq!(s.get("kid", &heat).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn home_leaves_out_a_library_the_profile_hides_without_closing_it() {
    let s = server().await;
    let (_, before) = s.get("sam", "/api/v1/home").await;
    assert!(before.to_string().contains("Heat"), "{before}");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO profile_libraries (profile_id, library_id, position, hidden) VALUES (?1, ?2, NULL, 1)")
        .bind(SAM.profile)
        .bind(s.movies)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, home) = s.get("sam", "/api/v1/home").await;
    let rows: Vec<Value> = home["rows"].as_array().unwrap().iter().map(|r| r["library"].clone()).collect();
    assert!(!rows.contains(&json!(s.movies)) && !home.to_string().contains("Heat"), "{home}");
    // Hidden, never closed: its works still open, and its list says so.
    assert_eq!(s.get("sam", &format!("/api/v1/works/{}", s.heat)).await.0, StatusCode::OK);
    let (_, libraries) = s.get("sam", "/api/v1/libraries").await;
    let movies = libraries["items"].as_array().unwrap().iter().find(|l| l["id"] == json!(s.movies)).cloned();
    assert_eq!(movies.map(|l| l["hidden"].clone()), Some(json!(true)));
}

#[tokio::test]
async fn limits_set_end_what_they_no_longer_let_through() {
    let s = server().await;
    let (status, played) = s.play("kid").await;
    assert_eq!(status, StatusCode::OK, "{played}");
    let report = format!("/api/v1/playback/{}/report", played["session"].as_str().unwrap());
    let playing = Some(json!({ "position_ms": 5_000, "state": "playing" }));
    assert_eq!(s.send("kid", Method::POST, &report, playing.clone()).await.status(), StatusCode::OK);
    // The 4K copy it plays is in Movies, which the kid no longer sees.
    let (status, _) = s.limit_kid(json!({ "libraries": [s.kids] })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.send("kid", Method::POST, &report, playing).await.status(), StatusCode::GONE);
}

#[tokio::test]
async fn a_profiles_open_clients_are_told_when_its_limits_change() {
    let s = server().await;
    let mut kids = s.send("kid", Method::GET, "/api/v1/events", None).await.into_body();
    let mut sams = s.send("sam", Method::GET, "/api/v1/events", None).await.into_body();
    // Its own limits: it alone is told.
    assert_eq!(s.limit_kid(json!({ "libraries": [s.kids] })).await.0, StatusCode::OK);
    let told = told_until(&mut kids, "event: profile_changed\n").await;
    assert!(told.contains(&format!(r#""limits":true,"profile":"{}""#, KID.profile)), "{told}");
    let elsewhere = tokio::time::timeout(Duration::from_millis(200), sams.frame()).await;
    assert!(elsewhere.is_err(), "Sam's limits didn't change");
    // Its main profile's: both are, as the main profile's cap the kid's.
    let sams_limits = format!("/api/v1/profiles/{}/limits", SAM.profile);
    let set = s.send("owner", Method::PUT, &sams_limits, Some(json!({ "age": { "how": "age", "age": 12 } }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let told = told_until(&mut sams, "event: profile_changed\n").await;
    assert!(told.contains(&format!(r#""limits":true,"profile":"{}""#, SAM.profile)), "{told}");
    let told = told_until(&mut kids, "event: profile_changed\n").await;
    assert!(told.contains(&format!(r#""limits":true,"profile":"{}""#, KID.profile)), "{told}");
}

#[tokio::test]
async fn open_pages_are_told_when_a_titles_labels_change() {
    let s = server().await;
    let mut sams = s.send("sam", Method::GET, "/api/v1/events", None).await.into_body();
    let labels = format!("/api/v1/works/{}/labels", s.heat);
    let set = s.send("owner", Method::PUT, &labels, Some(json!({ "labels": ["Scary"] }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let told = told_until(&mut sams, "event: works_changed\n").await;
    assert!(told.contains(&s.movies.to_string()), "names the title's library: {told}");
}

#[tokio::test]
async fn files_forgotten_or_removed_tell_a_profile_only_of_the_libraries_it_sees() {
    let s = server().await;
    assert_eq!(s.limit_kid(json!({ "libraries": [s.kids] })).await.0, StatusCode::OK);
    let mut kids = s.send("kid", Method::GET, "/api/v1/events", None).await.into_body();
    let mut sams = s.send("sam", Method::GET, "/api/v1/events", None).await.into_body();
    // Heat, in Movies alone, then Toy Story, with a copy in each library:
    // every folder is offline.
    let catalog = Catalog::new(s.context.clone(), s.db.clone());
    let movies = catalog.library(s.movies).await.unwrap().unwrap().locations[0].id;
    catalog.set_reachable(movies, false).await.unwrap();
    for work in [s.heat, s.toy_story] {
        let forgot = s.send("owner", Method::POST, &format!("/api/v1/works/{work}/forget"), None).await;
        assert_eq!(forgot.status(), StatusCode::OK);
    }
    // Sam sees both: told of each Forget once, naming every library.
    let told = told_until(&mut sams, "event: works_changed\n").await;
    assert!(told.contains(&format!(r#""libraries":["{}"]"#, s.movies)), "{told}");
    let told = told_until(&mut sams, "event: works_changed\n").await;
    assert!(told.contains(&s.movies.to_string()) && told.contains(&s.kids.to_string()), "{told}");
    // The kid: only of the second, and only of Kids Movies.
    let mut told = told_until(&mut kids, "event: works_changed\n").await;
    assert!(told.contains(&format!(r#""libraries":["{}"]"#, s.kids)), "{told}");
    // Nor of Movies being removed; of Kids Movies, yes.
    for library in [s.movies, s.kids] {
        let removed = s.send("owner", Method::DELETE, &format!("/api/v1/libraries/{library}"), None).await;
        assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    }
    told += &told_until(&mut kids, "event: works_changed\n").await;
    assert_eq!(told.matches("event: works_changed\n").count(), 2, "{told}");
    for hidden in [s.movies, s.heat, s.toy_story] {
        assert!(!told.contains(&hidden.to_string()), "neither a library it doesn't see nor a title: {told}");
    }
}

#[tokio::test]
async fn a_library_removed_refreshes_the_others_that_share_its_titles() {
    let s = server().await;
    assert_eq!(s.limit_kid(json!({ "libraries": [s.kids] })).await.0, StatusCode::OK);
    let mut kids = s.send("kid", Method::GET, "/api/v1/events", None).await.into_body();
    let mut sams = s.send("sam", Method::GET, "/api/v1/events", None).await.into_body();
    // Toy Story is in Kids Movies too, where it may now be unavailable.
    let removed = s.send("owner", Method::DELETE, &format!("/api/v1/libraries/{}", s.movies), None).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let told = told_until(&mut sams, "event: works_changed\n").await;
    let (_, works) = told.split_once("event: works_changed\n").unwrap();
    assert!(works.contains(&s.movies.to_string()) && works.contains(&s.kids.to_string()), "{told}");
    let told = told_until(&mut kids, "event: works_changed\n").await;
    assert!(told.contains(&format!(r#""libraries":["{}"]"#, s.kids)), "{told}");
    assert!(!told.contains(&s.movies.to_string()), "not a library it doesn't see: {told}");
}

#[tokio::test]
async fn who_is_signed_in_says_when_what_their_limits_let_them_see_changes() {
    let s = server().await;
    let limits = |who: &'static str| {
        let s = &s;
        async move {
            let (status, me) = s.get(who, "/api/v1/me").await;
            assert_eq!(status, StatusCode::OK, "{me}");
            me["profile"]["limits"].as_str().unwrap().to_owned()
        }
    };
    let open = limits("kid").await;
    assert_eq!(open, limits("sam").await, "no limits: the same as any profile that sees everything");
    assert_eq!(open, limits("owner").await);

    let (status, _) = s.limit_kid(json!({ "libraries": [s.kids] })).await;
    assert_eq!(status, StatusCode::OK);
    let one_library = limits("kid").await;
    assert_ne!(one_library, open);
    assert_eq!(limits("sam").await, open, "only the kid's changed");

    let (status, _) = s.limit_kid(json!({ "libraries": [s.kids], "age": { "how": "age", "age": 12 } })).await;
    assert_eq!(status, StatusCode::OK);
    let aged = limits("kid").await;
    assert_ne!(aged, one_library);

    // Its main profile's limits are its ceiling: they change it too.
    let sams = format!("/api/v1/profiles/{}/limits", SAM.profile);
    let set = s.send("owner", Method::PUT, &sams, Some(json!({ "age": { "how": "age", "age": 7 } }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    assert_ne!(limits("kid").await, aged);

    // The same limits again, the same fingerprint.
    let set = s.send("owner", Method::PUT, &sams, Some(json!({}))).await;
    assert_eq!(set.status(), StatusCode::OK);
    assert_eq!(limits("kid").await, aged);
    let (status, _) = s.limit_kid(json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(limits("kid").await, open);
}

#[tokio::test]
async fn a_main_profile_is_told_only_of_the_libraries_it_sees() {
    let s = server().await;
    // Sam sees Kids Movies alone; an administrator gives the kid Movies too.
    let sams = format!("/api/v1/profiles/{}/limits", SAM.profile);
    let set = s.send("owner", Method::PUT, &sams, Some(json!({ "libraries": [s.kids] }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let kids = format!("/api/v1/profiles/{}/limits", KID.profile);
    let set = s.send("owner", Method::PUT, &kids, Some(json!({ "libraries": [s.kids, s.movies] }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    let (_, limits) = s.get("sam", &kids).await;
    assert_eq!(limits["limits"]["libraries"], json!([s.kids]), "{limits}");
    let (_, sees) = s.get("sam", &format!("/api/v1/profiles/{}/sees", KID.profile)).await;
    assert_eq!(sees["lines"][0]["text"], "Only Kids Movies.", "not Movies, which Sam doesn't see");
    assert_eq!((sees["works"].clone(), sees["of"].clone()), (json!(1), json!(1)), "Toy Story, of what Sam sees");
    // The administrator reads them whole.
    let (_, limits) = s.get("owner", &kids).await;
    assert_eq!(limits["limits"]["libraries"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn who_reads_and_sets_limits_and_labels() {
    let s = server().await;
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    // The account's main profile and administrators read and set them.
    assert_eq!(s.get("owner", &limits).await.0, StatusCode::OK);
    assert_eq!(s.get("sam", &limits).await.0, StatusCode::OK);
    // The profile itself never reads them, nor labels, even with no
    // limits keeping anything from it (a member's labels are its main
    // profile's to read).
    let (status, said) = s.get("kid", &limits).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(said["code"], "forbidden");
    assert_eq!(s.get("kid", "/api/v1/labels").await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.get("kid", &format!("/api/v1/profiles/{}/sees", KID.profile)).await.0, StatusCode::FORBIDDEN);
    let set = s.send("kid", Method::PUT, &limits, Some(json!({}))).await;
    assert_eq!(set.status(), StatusCode::FORBIDDEN);
    // The main profile doesn't set its own; a member's main profile caps
    // its others within its own.
    let own = s.send("sam", Method::PUT, &format!("/api/v1/profiles/{}/limits", SAM.profile), Some(json!({}))).await;
    assert_eq!(own.status(), StatusCode::FORBIDDEN);
    let sams = s
        .send(
            "owner",
            Method::PUT,
            &format!("/api/v1/profiles/{}/limits", SAM.profile),
            Some(json!({ "libraries": [s.movies] })),
        )
        .await;
    assert_eq!(sams.status(), StatusCode::OK);
    let (status, _) = s.limit_kid(json!({ "libraries": [s.kids] })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "past the main profile's libraries");
    // Another account's profile isn't there.
    let owners = format!("/api/v1/profiles/{}/limits", OWNER.profile);
    assert_eq!(s.get("sam", &owners).await.0, StatusCode::NOT_FOUND);
    // Labels: administrators set them; the main profile reads them on a
    // work's page, the kid never.
    let labelled = s
        .send(
            "sam",
            Method::PUT,
            &format!("/api/v1/works/{}/labels", s.toy_story),
            Some(json!({ "labels": ["Pixar"] })),
        )
        .await;
    assert_eq!(labelled.status(), StatusCode::FORBIDDEN);
    let labelled = s
        .send(
            "owner",
            Method::PUT,
            &format!("/api/v1/works/{}/labels", s.toy_story),
            Some(json!({ "labels": ["Pixar"] })),
        )
        .await;
    assert_eq!(labelled.status(), StatusCode::OK);
    let (_, labels) = s.get("owner", "/api/v1/labels").await;
    assert!(labels.to_string().contains("Pixar"), "{labels}");
    let page = format!("/api/v1/works/{}", s.toy_story);
    assert_eq!(s.get("sam", &page).await.1["labels"], json!(["Pixar"]));
    let (_, kids) = s.get("kid", &page).await;
    assert!(kids.get("labels").is_none() && !kids.to_string().contains("Pixar"), "{kids}");
}

#[tokio::test]
async fn a_work_merged_past_fifty_labels_keeps_them_and_can_lose_them() {
    let s = server().await;
    // As a merge leaves them: more than a work may be given.
    let mut tx = s.db.write().await.unwrap();
    for n in 0..55 {
        sqlx::query("INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'label', ?2, ?3)")
            .bind(s.heat)
            .bind(format!("L{n}"))
            .bind(n)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let labels = format!("/api/v1/works/{}/labels", s.heat);
    let some = |range: std::ops::Range<i32>| range.map(|n| format!("l{n}")).collect::<Vec<_>>();
    // Taking some off is fine, though still past 50.
    let fewer = s.send("owner", Method::PUT, &labels, Some(json!({ "labels": some(1..55) }))).await;
    assert_eq!(fewer.status(), StatusCode::OK);
    assert_eq!(json(fewer).await["items"].as_array().unwrap().len(), 54);
    // Adding one isn't, until it's within 50.
    let mut more = some(1..55);
    more.push("New".into());
    let more = s.send("owner", Method::PUT, &labels, Some(json!({ "labels": more }))).await;
    assert_eq!(more.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let mut within = some(1..50);
    within.push("New".into());
    let within = s.send("owner", Method::PUT, &labels, Some(json!({ "labels": within }))).await;
    assert_eq!(within.status(), StatusCode::OK);
}

#[tokio::test]
async fn ratings_say_what_they_mean_and_a_limit_on_one_gone_says_so() {
    let s = server().await;
    let (status, systems) = s.get("kid", "/api/v1/limits/ratings").await;
    assert_eq!(status, StatusCode::OK);
    let gb = systems["items"].as_array().unwrap().iter().find(|c| c["country"] == "GB").unwrap();
    assert_eq!(gb["ratings"][0], json!({ "rating": "U", "age": 0, "meaning": "Suitable for all" }));
    assert_eq!(gb["ratings"][2], json!({ "rating": "12A", "age": 12, "meaning": "Suitable for 12 and over" }));
    // A limit set to a rating since taken out of the table.
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    let (status, _) = s.limit_kid(json!({ "age": { "how": "rating", "country": "GB", "rating": "12A" } })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.get("sam", &limits).await.1["rating_unknown"], json!(false));
    let gone = json!({ "age": { "how": "rating", "country": "GB", "rating": "13B" } }).to_string();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profile_limits SET limits = ?2 WHERE profile_id = ?1")
        .bind(KID.profile)
        .bind(gone)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, read) = s.get("sam", &limits).await;
    assert_eq!(read["rating_unknown"], json!(true), "{read}");
    assert_eq!(read["limits"]["age"]["rating"], "13B", "kept as set");
}

#[tokio::test]
async fn limits_say_this_month_in_the_servers_time_zone() {
    let s = server().await;
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    // 8pm on November 30th in UTC: still November there, December in Auckland.
    s.clock.set(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_796_068_800));
    assert_eq!(s.get("sam", &limits).await.1["month"], json!({ "year": 2026, "month": 11 }));
    s.context.set_zone(context::Zone::named("Pacific/Auckland").unwrap());
    let (status, read) = s.get("sam", &limits).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read["month"], json!({ "year": 2026, "month": 12 }), "{read}");
    assert!(read.get("time_zone").is_none(), "the zone itself isn't told: {read}");
}

#[tokio::test]
async fn a_rating_edited_ends_what_it_now_keeps_out() {
    let s = server().await;
    let (status, _) = s.limit_kid(json!({ "age": { "how": "age", "age": 12 } })).await;
    assert_eq!(status, StatusCode::OK);
    let (status, played) = s.play("kid").await;
    assert_eq!(status, StatusCode::OK, "{played}");
    let report = format!("/api/v1/playback/{}/report", played["session"].as_str().unwrap());
    let playing = Some(json!({ "position_ms": 5_000, "state": "playing" }));
    assert_eq!(s.send("kid", Method::POST, &report, playing.clone()).await.status(), StatusCode::OK);
    // Reading the fields changes nothing.
    let fields = format!("/api/v1/works/{}/fields", s.toy_story);
    assert_eq!(s.get("owner", &fields).await.0, StatusCode::OK);
    assert_eq!(s.send("kid", Method::POST, &report, playing.clone()).await.status(), StatusCode::OK);
    // Rated R now: above the kid's 12.
    let edit = s.send("owner", Method::PATCH, &fields, Some(json!({ "set": { "content_rating": "R" } }))).await;
    assert_eq!(edit.status(), StatusCode::OK);
    assert_eq!(s.send("kid", Method::POST, &report, playing).await.status(), StatusCode::GONE);
}

#[tokio::test]
async fn the_api_ends_what_a_match_or_refresh_rated_out_of_reach() {
    let s = server().await;
    let (status, _) = s.limit_kid(json!({ "age": { "how": "age", "age": 12 } })).await;
    assert_eq!(status, StatusCode::OK);
    let (status, played) = s.play("kid").await;
    assert_eq!(status, StatusCode::OK, "{played}");
    let report = format!("/api/v1/playback/{}/report", played["session"].as_str().unwrap());
    let playing = Some(json!({ "position_ms": 5_000, "state": "playing" }));
    // As a refresh writes it, outside the API.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET min_age = 17 WHERE id = ?1").bind(s.toy_story).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.send("kid", Method::POST, &report, playing.clone()).await.status(), StatusCode::OK);
    s.api.end_what_isnt_seen_in(&[s.kids, s.movies]).await;
    assert_eq!(s.send("kid", Method::POST, &report, playing).await.status(), StatusCode::GONE);
}

impl Server {
    /// Toy Story and Heat as a box set, with Ronin, a film nobody has.
    async fn box_set(&self) -> Uuid {
        let set = Uuid::from_u128(77);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
             VALUES (?1, 'tmdb', '10', 'The Collection', 'collection', 0, 0)",
        )
        .bind(set)
        .execute(&mut *tx)
        .await
        .unwrap();
        for work in [self.toy_story, self.heat] {
            sqlx::query(
                "INSERT INTO work_box_sets (work_id, provider, value, title) VALUES (?1, 'tmdb', '10', 'The Collection')",
            )
            .bind(work)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        let catalog = Catalog::new(self.context.clone(), self.db.clone());
        let part = |id: &str, title: &str, date: &str| catalog::BoxSetPartInfo {
            id: id.into(),
            title: title.into(),
            date: Some(date.into()),
        };
        let info = catalog::BoxSetInfo {
            name: "The Collection".into(),
            summary: None,
            posters: vec![],
            backdrops: vec![],
            parts: vec![
                part("862", "Toy Story", "1995-11-22"),
                part("949", "Heat", "1995-12-15"),
                part("8195", "Ronin", "1998-09-25"),
            ],
        };
        assert!(catalog.write_box_set_info(set, 1, &info).await.unwrap());
        set
    }
}

#[tokio::test]
async fn a_box_set_shows_a_limited_profile_only_what_it_may_watch() {
    let s = server().await;
    let set = s.box_set().await;
    let page = format!("/api/v1/box-sets/{set}");
    let (status, sams) = s.get("sam", &page).await;
    assert_eq!(status, StatusCode::OK, "{sams}");
    assert_eq!((sams["have"].clone(), sams["of"].clone()), (json!(2), json!(3)));
    assert!(sams.to_string().contains("Ronin"), "the film it's missing: {sams}");
    let strip = format!("/api/v1/works/{}/box-set", s.toy_story);
    let (status, sams_strip) = s.get("sam", &strip).await;
    assert_eq!(status, StatusCode::OK);
    assert!(sams_strip.to_string().contains("Heat") && !sams_strip.to_string().contains("Ronin"), "{sams_strip}");
    let (_, listed) = s.get("sam", &format!("/api/v1/libraries/{}/box-sets", s.movies)).await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 1, "{listed}");

    // Rated 12 at most, the kid sees Toy Story only.
    s.limit_kid(json!({ "age": { "how": "age", "age": 12 } })).await;
    let (status, kids) = s.get("kid", &page).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kids["have"], json!(1));
    assert!(kids.get("of").is_none_or(Value::is_null), "nothing says how many it doesn't see: {kids}");
    assert!(!kids.to_string().contains("Heat") && !kids.to_string().contains("Ronin"), "{kids}");
    assert_eq!(s.get("kid", &strip).await.0, StatusCode::NO_CONTENT, "one film has no strip");
    let (_, listed) = s.get("kid", &format!("/api/v1/libraries/{}/box-sets", s.movies)).await;
    assert!(listed["items"].as_array().unwrap().is_empty(), "{listed}");
    let (_, found) = s.get("kid", "/api/v1/search?q=collection").await;
    assert_eq!(found["box_sets"][0]["have"], json!(1), "{found}");
    assert!(!found.to_string().contains("Heat"), "{found}");
    let (_, found) = s.get("kid", "/api/v1/search?q=heat").await;
    assert!(found["box_sets"].as_array().unwrap().is_empty(), "found by its own name only: {found}");

    // Seeing none of its films, it isn't there.
    s.send(
        "owner",
        Method::PUT,
        &format!("/api/v1/works/{}/labels", s.toy_story),
        Some(json!({ "labels": ["Family"] })),
    )
    .await;
    s.limit_kid(json!({ "age": { "how": "age", "age": 12 }, "hidden": ["Family"] })).await;
    assert_eq!(s.get("kid", &page).await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.get("kid", &format!("{page}/artwork/poster")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(s.get("kid", &format!("{page}/artwork")).await.0, StatusCode::FORBIDDEN, "administrators only");
    let (_, found) = s.get("kid", "/api/v1/search?q=collection").await;
    assert!(found["box_sets"].as_array().unwrap().is_empty(), "{found}");
}

#[tokio::test]
async fn only_administrators_change_a_box_set_and_see_it_hidden() {
    let s = server().await;
    let set = s.box_set().await;
    let page = format!("/api/v1/box-sets/{set}");
    let hide = Some(json!({ "hidden": true }));
    assert_eq!(s.send("sam", Method::PATCH, &page, hide.clone()).await.status(), StatusCode::FORBIDDEN);
    let named = s.send("owner", Method::PATCH, &page, Some(json!({ "name": "Mine" }))).await;
    assert_eq!(named.status(), StatusCode::BAD_REQUEST, "its name is TMDB's");
    // A change is whole or refused: a good poster with a film's backdrop
    // (only a poster may be a film's) changes neither.
    let both = json!({ "poster": { "kind": "work", "work": s.heat }, "backdrop": { "kind": "work", "work": s.heat } });
    let refused = s.send("owner", Method::PATCH, &page, Some(both)).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let (_, art) = s.get("owner", &format!("{page}/artwork")).await;
    assert_ne!(art["poster"]["chosen"], json!("work"), "{art}");
    // Everyone is told it changed, so pages showing it ask again.
    let mut sams = s.send("sam", Method::GET, "/api/v1/events", None).await.into_body();
    assert_eq!(s.send("owner", Method::PATCH, &page, hide).await.status(), StatusCode::OK);
    let mut told = String::new();
    while !told.contains("event: box_set_changed\n") {
        let frame = tokio::time::timeout(Duration::from_secs(5), sams.frame()).await.unwrap().unwrap().unwrap();
        told.push_str(&String::from_utf8_lossy(&frame.into_data().unwrap_or_default()));
    }
    assert!(told.contains(&format!("\"box_set\":\"{set}\"")), "{told}");
    assert_eq!(s.get("sam", &page).await.0, StatusCode::NOT_FOUND);
    let (status, owners) = s.get("owner", &page).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(owners["hidden"], json!(true));
    assert_eq!(s.get("owner", &format!("/api/v1/works/{}/box-set", s.heat)).await.0, StatusCode::NO_CONTENT);
    let (_, found) = s.get("owner", "/api/v1/search?q=collection").await;
    assert!(found["box_sets"].as_array().unwrap().is_empty(), "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offline_limit_is_for_a_profile_held_back_by_an_age_limit_or_a_pin() {
    let s = server().await;
    let (status, said) = s.limit_kid(json!({ "downloads": true, "offline_days": 7 })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    assert!(said["details"]["fields"]["offline_days"].is_string(), "{said}");
    let (status, said) = s.limit_kid(json!({ "age": { "how": "age", "age": 8 }, "offline_days": 2 })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "1, 3, 7, 14 or 30 days: {said}");
    let (status, said) = s.limit_kid(json!({ "age": { "how": "age", "age": 8 }, "offline_days": 7 })).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(said["limits"]["offline_days"], 7);
    // A PIN is enough.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET pin_hash = 'x' WHERE id = ?1").bind(KID.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, said) = s.limit_kid(json!({ "offline_days": 3 })).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    // Its PIN removed, with no age limit, the offline limit goes with it.
    let pin_removed = |who| {
        let s = &s;
        async move {
            let mut tx = s.db.write().await.unwrap();
            sqlx::query("UPDATE profiles SET pin_hash = NULL WHERE id = ?1").bind(who).execute(&mut *tx).await.unwrap();
            s.api.seer().limits().pin_removed_in(&mut tx, who).await.unwrap();
            tx.commit().await.unwrap();
            s.api.seer().limits().of(who).await.unwrap().offline_days
        }
    };
    assert_eq!(pin_removed(KID.profile).await, None);
    // Held by an age limit too, it stays.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET pin_hash = 'x' WHERE id = ?1").bind(KID.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, _) = s.limit_kid(json!({ "age": { "how": "age", "age": 8 }, "offline_days": 7 })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pin_removed(KID.profile).await, Some(7));

    // The profile removing its own PIN keeps the limit (no `pin_removed`):
    // it saves back unchanged, but isn't set anew without a PIN or an age.
    let (status, _) = s.limit_kid(json!({ "offline_days": 7 })).await;
    assert_eq!(status, StatusCode::OK);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET pin_hash = NULL WHERE id = ?1").bind(KID.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, said) = s.limit_kid(json!({ "offline_days": 7 })).await;
    assert_eq!(status, StatusCode::OK, "kept: {said}");
    let (status, _) = s.limit_kid(json!({ "offline_days": 3 })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn download_permissions_are_saved_as_the_rules_say() {
    let s = server().await;
    let kids = format!("/api/v1/profiles/{}/limits", KID.profile);
    let refused = |answer: (StatusCode, Value), field: &str| {
        assert_eq!(answer.0, StatusCode::UNPROCESSABLE_ENTITY, "{}", answer.1);
        assert!(answer.1["details"]["fields"][field].is_string(), "{}", answer.1);
    };
    // A new profile's defaults.
    let (_, read) = s.get("sam", &kids).await;
    let permissions = |limits: &Value| {
        let l = &limits["limits"];
        (
            l["downloads"].clone(),
            l["download_devices"].clone(),
            l["send_downloads"].clone(),
            l["manage_downloads"].clone(),
        )
    };
    assert_eq!(permissions(&read), (json!(true), Value::Null, json!(false), json!(false)));
    // The main profile grants managing, but never with an age limit.
    let aged = json!({ "manage_downloads": true, "age": { "how": "age", "age": 12 } });
    refused(s.limit_kid(aged.clone()).await, "manage_downloads");
    // Nor with any other limit on what it sees: libraries or labels.
    refused(s.limit_kid(json!({ "manage_downloads": true, "libraries": [s.kids] })).await, "manage_downloads");
    refused(s.limit_kid(json!({ "manage_downloads": true, "hidden": ["Scary"] })).await, "manage_downloads");
    assert_eq!(s.limit_kid(json!({ "manage_downloads": true })).await.0, StatusCode::OK);
    // Managing already, an age limit ends it, as the form sends back what it read.
    let (status, set) = s.limit_kid(aged).await;
    assert_eq!((status, permissions(&set).3), (StatusCode::OK, json!(false)), "{set}");
    assert_eq!(s.limit_kid(json!({ "download_devices": [] })).await.0, StatusCode::OK, "none: downloads on none");
    assert_eq!(s.limit_kid(json!({ "send_downloads": true })).await.0, StatusCode::OK);

    // The main profile's are all of them, whatever is sent, while the
    // account downloads.
    let sams = format!("/api/v1/profiles/{}/limits", SAM.profile);
    let narrow = json!({ "download_devices": [], "send_downloads": false, "manage_downloads": false });
    let set = s.send("owner", Method::PUT, &sams, Some(narrow)).await;
    assert_eq!(set.status(), StatusCode::OK);
    assert_eq!(permissions(&json(set).await), (json!(true), Value::Null, json!(true), json!(true)));
    // An administrator turns downloads off for the whole account: the main
    // profile's read as held, and its others' are within it.
    let set = s.send("owner", Method::PUT, &sams, Some(json!({ "downloads": false }))).await;
    assert_eq!(set.status(), StatusCode::OK);
    assert_eq!(permissions(&json(set).await), (json!(false), Value::Null, json!(false), json!(false)));
    let (_, read) = s.get("sam", &kids).await;
    assert_eq!(read["within"]["limits"]["downloads"], false, "{read}");
    let held = (read["limits"]["downloads"].clone(), read["limits"]["send_downloads"].clone());
    assert_eq!(held, (json!(false), json!(false)), "held as they apply: {read}");
    // With an age limit, the main profile doesn't manage, nor may its
    // others; the form sends back the managing it read.
    let aged = json!({ "age": { "how": "age", "age": 12 }, "manage_downloads": true });
    let aged = s.send("owner", Method::PUT, &sams, Some(aged)).await;
    assert_eq!(aged.status(), StatusCode::OK);
    assert_eq!(permissions(&json(aged).await).3, json!(false));
    refused(s.limit_kid(json!({ "manage_downloads": true })).await, "manage_downloads");
    let (_, read) = s.get("sam", &kids).await;
    assert_eq!(read["within"]["limits"]["manage_downloads"], false, "{read}");
    assert_eq!(read["limits"]["manage_downloads"], false, "as it applies: {read}");
    // Too many devices is said as such.
    let many: Vec<Uuid> = (0..65u128).map(Uuid::from_u128).collect();
    refused(s.limit_kid(json!({ "download_devices": many })).await, "download_devices");
}
