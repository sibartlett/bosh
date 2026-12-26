//! Watching shows (catalog.md#next-up, playback.md#the-queue): episodes
//! played and resumed, Next up past specials, missing and to-air episodes
//! and double episodes, Continue Watching's episode cards, a season and a
//! show marked with Undo, limits by the labels on an episode, a season or
//! the show, and the queue carrying on through a show, and a whole show
//! in a playlist. The files are
//! scanned from folders, matched on a local stand-in for TMDB and probed.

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
use catalog::{Access, Catalog, Mark, NewLibrary, NewLocation, PlayedTo, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Registry, Role, SecretKey};
use metadata::Matcher;
use metadata_tmdb::Tmdb;
use metadata_tmdb::fake::{FakeEpisode, FakeSeason, FakeShow, FakeTmdb};
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::Served;

mod double_files;
mod in_turn;
mod rewatch;

const KEY: &str = "0123456789abcdef0123456789abcdef";
/// The owner, an administrator.
const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// A member's main profile, with no limits.
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
/// Another profile of Sam's account: the one limited.
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };
const DEVICE: &str = "00000000-0000-0000-0000-00000000000a";
/// Every file's length, as probed.
const LENGTH: i64 = 600_000;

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
    _media: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
    api: Served,
    clock: Arc<ManualClock>,
    library: Uuid,
    show: Uuid,
    playback: playback::Playback,
}

fn ted_lasso() -> FakeShow {
    FakeShow {
        status: "Ended",
        seasons: vec![
            FakeSeason {
                number: 0,
                episodes: vec![
                    FakeEpisode::new(1, "The Missing Diary", "2021-01-01"),
                    FakeEpisode::new(2, "Making Of", "2021-02-01"),
                    FakeEpisode::new(3, "Bonus", "2021-03-01"),
                ],
            },
            FakeSeason {
                number: 1,
                episodes: vec![
                    FakeEpisode::new(1, "Pilot", "2020-08-14"),
                    FakeEpisode::new(2, "Biscuits", "2020-08-14"),
                    FakeEpisode::new(3, "Trent Crimm", "2020-08-21"),
                    FakeEpisode::new(4, "For the Children", "2020-08-28"),
                    FakeEpisode::new(5, "Tan Lines", "2020-09-04"),
                ],
            },
            // After the clock's today (2026-11-18): yet to air.
            FakeSeason {
                number: 2,
                episodes: vec![
                    FakeEpisode::new(1, "Goodbye Earl", "2021-07-23"),
                    FakeEpisode::new(2, "Still to Come", "2027-02-01"),
                ],
            },
        ],
        ..FakeShow::new(97546, "Ted Lasso", "2020-08-14")
    }
}

/// The files: a double episode, a gap where S1E4 would be, and two of the
/// three specials.
const FILES: [&str; 6] = [
    "Ted Lasso (2020)/Season 1/Ted Lasso S01E01-E02.mp4",
    "Ted Lasso (2020)/Season 1/Ted Lasso S01E03.mp4",
    "Ted Lasso (2020)/Season 1/Ted Lasso S01E05.mp4",
    "Ted Lasso (2020)/Season 2/Ted Lasso S02E01.mp4",
    "Ted Lasso (2020)/Specials/Ted Lasso S00E01.mp4",
    "Ted Lasso (2020)/Specials/Ted Lasso S00E02.mp4",
];

fn write(root: &Path, name: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Each its own bytes: the same fingerprint reads as one file moved.
    let bytes: Vec<u8> = name.bytes().cycle().take(10_000).collect();
    std::fs::write(&path, bytes).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
}

fn info() -> MediaInfo {
    MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(LENGTH),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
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

async fn server() -> Server {
    server_with(&[]).await
}

/// With `more` files beside [`FILES`].
async fn server_with(more: &[&str]) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let fake = FakeTmdb::start(KEY, Vec::new()).await;
    fake.add_show(ted_lasso());
    let mut registry = Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(Tmdb::at(fake.api()))).unwrap();
    let connections =
        Connections::new(context.clone(), db.clone(), registry, SecretKey::derive(&[1; 32]), dir.path().join("cache"));
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let tmdb = connections.registry().get("tmdb").unwrap().clone();
    let info_id = connections
        .store()
        .create(tmdb.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap()
        .id;
    connections.open(info_id).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    for name in FILES.iter().chain(more) {
        write(media.path(), name);
    }
    let added = catalog
        .add_library(NewLibrary {
            name: "TV Shows".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let location = added.locations[0].id;
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(location, || false).await.unwrap();
    for file in catalog.files_to_probe(location, 1, None, 20).await.unwrap() {
        let info = info();
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let matcher = Matcher::new(context.clone(), catalog.clone(), connections.clone());
    let matched = matcher.match_library(added.library.id, || false).await.unwrap();
    assert_eq!(matched.matched, 1, "{matched:?}");
    catalog.recount_copy_durations(None).await.unwrap();
    let show: Uuid = sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show' AND title = 'Ted Lasso'")
        .fetch_one(db.read())
        .await
        .unwrap();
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
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let api = Api::new(context, db.clone(), accounts, catalog.clone(), connections, jobs, Arc::new(As))
        .with_playback(playback.clone());
    Server { _dir: dir, _media: media, db, catalog, playback, api: api.into(), clock, library: added.library.id, show }
}

fn browser() -> Value {
    json!({
        "containers": ["mp4"],
        "video": [{ "codec": "h264" }],
        "audio_decode": ["aac"],
        "hls": { "segments": ["ts", "fmp4"], "variants": true },
        "seamless_switch": false,
    })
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

    async fn get(&self, who: &str, uri: &str) -> Value {
        let response = self.send(who, Method::GET, uri, None).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    async fn put(&self, who: &str, uri: &str, body: Value) -> Value {
        let response = self.send(who, Method::PUT, uri, Some(body)).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        json(response).await
    }

    /// The episode numbered so in its season.
    async fn episode(&self, season: i64, number: i64) -> Uuid {
        sqlx::query_scalar(
            r#"SELECT e.id FROM works e JOIN works s ON s.id = e.parent_id
               WHERE e.root_id = ?1 AND e.kind = 'episode' AND s."index" = ?2 AND e."index" = ?3"#,
        )
        .bind(self.show)
        .bind(season)
        .bind(number)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    /// `profile` played `episode` to `position`, a minute after the last.
    async fn played(&self, profile: Uuid, episode: Uuid, position: i64) {
        self.clock.advance(Duration::from_secs(60));
        let copy: Uuid = sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1 ORDER BY part_of IS NOT NULL")
            .bind(episode)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        let played = PlayedTo {
            profile,
            work: episode,
            copy,
            edition_key: String::new(),
            position,
            duration: Some(LENGTH),
            credits: None,
        };
        self.catalog.played_to(&played).await.unwrap();
    }

    async fn watched(&self, profile: Uuid, episode: Uuid) {
        self.played(profile, episode, LENGTH - 10_000).await;
    }

    /// Continue Watching's cards for `who`.
    async fn continuing(&self, who: &str) -> Vec<Value> {
        let home = self.get(who, "/api/v1/home").await;
        home["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "continue_watching")
            .map(|row| row["items"].as_array().unwrap().clone())
            .unwrap_or_default()
    }

    async fn show_page(&self, who: &str) -> Value {
        self.get(who, &format!("/api/v1/shows/{}", self.show)).await
    }

    /// Plays `work` on [`DEVICE`] as Sam with `more` in the body: its
    /// decision.
    async fn play(&self, work: Uuid, more: Value) -> Value {
        let mut body = json!({ "work": work, "device": DEVICE, "profile": browser() });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let played = self.send("sam", Method::POST, "/api/v1/play", Some(body)).await;
        assert_eq!(played.status(), StatusCode::OK);
        json(played).await
    }

    async fn queue(&self, session: &str) -> Value {
        self.get("sam", &format!("/api/v1/playback/{session}/queue")).await
    }

    /// A playlist of Sam's, of `works` in order.
    async fn playlist(&self, title: &str, works: &[Uuid]) -> Uuid {
        self.catalog.add_playlist(&Access::everything(), SAM.profile, title, None, works).await.unwrap().id
    }

    async fn report(&self, session: &str, position_ms: i64) -> Value {
        self.clock.advance(Duration::from_secs(10));
        let body = json!({ "position_ms": position_ms, "state": "playing" });
        let reported = self.send("sam", Method::POST, &format!("/api/v1/playback/{session}/report"), Some(body)).await;
        assert_eq!(reported.status(), StatusCode::OK);
        json(reported).await
    }
}

/// Sam plays `work`: its session.
async fn session_of(s: &Server, work: Uuid, more: Value) -> String {
    s.play(work, more).await["session"].as_str().unwrap().to_owned()
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

fn ids(values: &Value) -> Vec<Uuid> {
    values.as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().parse().unwrap()).collect()
}

fn works(entries: &Value) -> Vec<Uuid> {
    entries.as_array().unwrap().iter().map(|e| e["work"].as_str().unwrap().parse().unwrap()).collect()
}

fn season(show: &Value, number: i64) -> &Value {
    show["seasons"].as_array().unwrap().iter().find(|s| s["number"] == number).unwrap()
}

#[tokio::test]
async fn next_up_passes_over_specials_gaps_and_episodes_to_come() {
    let s = server().await;
    let [s1e1, s1e2, s1e3, s1e5, s2e1, s0e1] = [
        s.episode(1, 1).await,
        s.episode(1, 2).await,
        s.episode(1, 3).await,
        s.episode(1, 5).await,
        s.episode(2, 1).await,
        s.episode(0, 1).await,
    ];
    // Not begun: nothing to continue, and Play starts at the first.
    assert!(s.continuing("sam").await.is_empty());
    let page = s.show_page("sam").await;
    assert_eq!(page["next"]["id"], s1e1.to_string(), "{page}");
    assert_eq!(page["next"]["why"], "start");
    assert_eq!((page["episodes"].clone(), page["watched_episodes"].clone()), (json!(5), json!(0)), "{page}");

    // The double episode's file played to the end: both are watched, and
    // the next is the one after both.
    s.watched(SAM.profile, s1e1).await;
    let season1 = s.get("sam", &format!("/api/v1/shows/{}/seasons/1", s.show)).await;
    assert_eq!(season1["episodes"][0]["watched"], true);
    assert_eq!(season1["episodes"][0]["also"][0]["id"], s1e2.to_string());
    assert_eq!(season1["episodes"][0]["also"][0]["watched"], true, "{season1}");
    let cards = s.continuing("sam").await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["id"], s1e3.to_string());
    assert_eq!(cards[0]["kind"], "episode");
    assert_eq!(cards[0]["title"], "Trent Crimm");
    assert_eq!(cards[0]["episode"]["show"], s.show.to_string());
    assert_eq!(cards[0]["episode"]["show_title"], "Ted Lasso");
    assert_eq!((cards[0]["episode"]["season"].clone(), cards[0]["episode"]["number"].clone()), (json!(1), json!(3)));
    assert_eq!(cards[0]["episode"]["next"], true, "Next episode, not begun");
    assert_eq!(cards[0]["episode"]["duration_ms"], LENGTH);
    assert!(cards[0].get("resume").is_none());
    let page = s.show_page("sam").await;
    assert_eq!((page["next"]["id"].clone(), page["next"]["why"].clone()), (json!(s1e3), json!("next")));
    assert_eq!(page["watched_episodes"], 2);

    // S1E4 isn't in the library: passed over.
    s.watched(SAM.profile, s1e3).await;
    assert_eq!(s.continuing("sam").await[0]["id"], s1e5.to_string());
    // A special played doesn't move the show's place.
    s.watched(SAM.profile, s0e1).await;
    let cards = s.continuing("sam").await;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["id"], s1e5.to_string());
    s.watched(SAM.profile, s1e5).await;
    assert_eq!(s.continuing("sam").await[0]["id"], s2e1.to_string(), "on into the next season");

    // S2E2 is still to air: caught up, and Play starts again.
    s.watched(SAM.profile, s2e1).await;
    assert!(s.continuing("sam").await.is_empty());
    let page = s.show_page("sam").await;
    assert_eq!((page["next"]["id"].clone(), page["next"]["why"].clone()), (json!(s1e1), json!("caught_up")));
    assert_eq!(page["next_aired"], "2027-02-01");
    // The show's card is watched, with nothing left.
    let cards = s.get("sam", &format!("/api/v1/libraries/{}/works", s.library)).await;
    assert_eq!(cards["items"][0]["watched"], true, "{cards}");
    assert_eq!(cards["items"][0]["left"], 0);
}

#[tokio::test]
async fn continue_watching_resumes_an_episode_and_takes_its_show_off() {
    let s = server().await;
    let (s1e1, s1e3) = (s.episode(1, 1).await, s.episode(1, 3).await);
    s.watched(SAM.profile, s1e1).await;
    s.played(SAM.profile, s1e3, 300_000).await;
    let cards = s.continuing("sam").await;
    assert_eq!(cards.len(), 1, "one card for the show");
    assert_eq!(cards[0]["id"], s1e3.to_string());
    assert_eq!(cards[0]["episode"]["next"], false);
    assert_eq!(cards[0]["resume"]["position_ms"], 300_000);
    let page = s.show_page("sam").await;
    assert_eq!(page["next"]["why"], "resume");
    assert_eq!(page["next"]["resume"]["position_ms"], 300_000);

    // Removed from Continue Watching by its episode: the show goes, its
    // progress stays, and Undo puts it back.
    let hidden = s.put("sam", &format!("/api/v1/works/{s1e3}/hidden"), json!({ "hidden": true })).await;
    assert_eq!(hidden["was_hidden"], false);
    assert!(s.continuing("sam").await.is_empty());
    s.put("sam", &format!("/api/v1/works/{s1e3}/hidden"), json!({ "hidden": false })).await;
    assert_eq!(s.continuing("sam").await.len(), 1);
    // Taken off by the show; playing any episode brings it back.
    s.put("sam", &format!("/api/v1/works/{}/hidden", s.show), json!({ "hidden": true })).await;
    assert!(s.continuing("sam").await.is_empty());
    s.played(SAM.profile, s1e3, 320_000).await;
    assert_eq!(s.continuing("sam").await[0]["resume"]["position_ms"], 320_000);

    // A seen episode stopped part way since stands for the show.
    s.played(SAM.profile, s1e1, 200_000).await;
    assert_eq!(s.continuing("sam").await[0]["id"], s1e1.to_string());

    // Another profile's Continue Watching is its own. The double episode
    // part way: its card names both ("S1 E1–2").
    assert!(s.continuing("kid").await.is_empty());
    s.played(KID.profile, s1e1, 200_000).await;
    let cards = s.continuing("kid").await;
    assert_eq!(cards[0]["id"], s1e1.to_string(), "{cards:?}");
    assert_eq!(cards[0]["episode"]["also_numbers"], serde_json::json!([2]));
}

#[tokio::test]
async fn a_season_and_a_show_are_marked_with_undo() {
    let s = server().await;
    let [s1e1, s1e2, s1e3, s1e4, s1e5] = [
        s.episode(1, 1).await,
        s.episode(1, 2).await,
        s.episode(1, 3).await,
        s.episode(1, 4).await,
        s.episode(1, 5).await,
    ];
    let uri = format!("/api/v1/shows/{}/seasons/1/watched", s.show);
    let mut changes = s.catalog.people_changes();
    // Its aired episodes here: not the missing one.
    let marked = s.put("sam", &uri, json!({ "watched": true })).await;
    assert_eq!(ids(&marked["episodes"]), [s1e1, s1e2, s1e3, s1e5], "{marked}");
    // Said in one message, however long the season, each with its number.
    let said = changes.try_recv().unwrap();
    let works: Vec<Uuid> = said.works().map(|(work, _)| work).collect();
    assert_eq!(works, [s1e1, s1e2, s1e3, s1e5]);
    assert!(said.works().map(|(_, seq)| seq).is_sorted_by(|a, b| a < b));
    assert!(changes.try_recv().is_err(), "nothing more");
    let page = s.show_page("sam").await;
    assert_eq!(season(&page, 1)["left"], 0, "{page}");
    assert_eq!(season(&page, 1)["watched"], 4);
    let listed = s.get("sam", &format!("/api/v1/shows/{}/seasons/1", s.show)).await;
    let missing = listed["episodes"].as_array().unwrap().iter().find(|e| e["id"] == s1e4.to_string()).unwrap();
    assert_eq!((missing["state"].clone(), missing["watched"].clone()), (json!("missing"), json!(false)));

    // Undo puts each back, but not one changed since.
    s.put("sam", &format!("/api/v1/works/{s1e5}/watched"), json!({ "watched": false })).await;
    let undone = s.put("sam", &uri, json!({ "watched": false, "restore": marked["undo"] })).await;
    assert_eq!(ids(&undone["episodes"]), [s1e1, s1e2, s1e3], "{undone}");
    assert!(undone["episodes"].as_array().unwrap().iter().all(|e| e["watched"] == false));
    assert_eq!(season(&s.show_page("sam").await, 1)["watched"], 0);

    // One watched before stays watched through a mark and its Undo.
    s.put("sam", &format!("/api/v1/works/{s1e3}/watched"), json!({ "watched": true })).await;
    let marked = s.put("sam", &uri, json!({ "watched": true })).await;
    s.put("sam", &uri, json!({ "watched": false, "restore": marked["undo"] })).await;
    assert_eq!(season(&s.show_page("sam").await, 1)["watched"], 1);
    // Marked unwatched.
    let unmarked = s.put("sam", &uri, json!({ "watched": false })).await;
    assert!(unmarked["episodes"].as_array().unwrap().iter().all(|e| e["watched"] == false));

    // The whole show: its own episodes, not specials.
    let show = s.put("sam", &format!("/api/v1/shows/{}/watched", s.show), json!({ "watched": true })).await;
    assert_eq!(show["episodes"].as_array().unwrap().len(), 5, "{show}");
    let page = s.show_page("sam").await;
    assert_eq!(season(&page, 0)["watched"], 0);
    assert_eq!(page["watched_episodes"], 5);
    // Specials, by their own season.
    let specials =
        s.put("sam", &format!("/api/v1/shows/{}/seasons/0/watched", s.show), json!({ "watched": true })).await;
    assert_eq!(specials["episodes"].as_array().unwrap().len(), 2, "the two here");

    // A season it doesn't have is refused; an Undo's episode of another
    // show is left out.
    let none = s
        .send(
            "sam",
            Method::PUT,
            &format!("/api/v1/shows/{}/seasons/9/watched", s.show),
            Some(json!({ "watched": true })),
        )
        .await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
    let forged = format!("{}:w0.0.-.w1.1.1795000000000.1", Uuid::from_u128(99).simple());
    let left_out = s.put("sam", &uri, json!({ "watched": false, "restore": forged })).await;
    assert_eq!(left_out["episodes"], json!([]), "{left_out}");
    let unreadable = s.send("sam", Method::PUT, &uri, Some(json!({ "watched": false, "restore": "nope" }))).await;
    assert_eq!(unreadable.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // A mark needs to say which.
    let neither = s.send("sam", Method::PUT, &uri, Some(json!({}))).await;
    assert_eq!(neither.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_double_episode_is_marked_as_one() {
    let s = server().await;
    let (s1e1, s1e2) = (s.episode(1, 1).await, s.episode(1, 2).await);
    let watched_of = |page: &Value| season(page, 1)["watched"].clone();
    // Either half marks both; its Undo puts both back.
    let marked = s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), json!({ "watched": true })).await;
    assert_eq!((marked["watched"].clone(), marked["was_watched"].clone()), (json!(true), json!(false)));
    assert_eq!(watched_of(&s.show_page("sam").await), 2);
    let undo = json!({ "watched": false, "restore": marked["undo"] });
    let undone = s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), undo).await;
    assert_eq!(undone["watched"], false, "{undone}");
    assert_eq!(watched_of(&s.show_page("sam").await), 0);
    s.put("sam", &format!("/api/v1/works/{s1e1}/watched"), json!({ "watched": true })).await;
    assert_eq!(watched_of(&s.show_page("sam").await), 2);
    // An Undo that doesn't name the work, or names it as it wasn't, is refused.
    let other = format!("{}:w0.0.-.w1.1.1795000000000.1", s1e1.simple());
    let as_it_wasnt = format!("{}:w1.1.1795000000000.w0.0.-.1", s1e2.simple());
    for restore in [other, as_it_wasnt] {
        let refused = s
            .send(
                "sam",
                Method::PUT,
                &format!("/api/v1/works/{s1e2}/watched"),
                Some(json!({ "watched": false, "restore": restore })),
            )
            .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "{restore}");
    }

    // Undo puts back neither once either has changed since.
    let unmarked = s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), json!({ "watched": false })).await;
    s.watched(SAM.profile, s1e2).await;
    let undo = json!({ "watched": true, "restore": unmarked["undo"] });
    let refused = s.send("sam", Method::PUT, &format!("/api/v1/works/{s1e2}/watched"), Some(undo)).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "the catalog's refusal");
    assert_eq!(watched_of(&s.show_page("sam").await), 2, "both still as the play left them");

    // Its own mark unchanged, its Undo still names it.
    s.catalog.mark_watched(SAM.profile, s1e1, Mark::Unwatched).await.unwrap();
    let marked = s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), json!({ "watched": true })).await;
    assert_eq!(marked["was_watched"], true);
    let undo = json!({ "watched": true, "restore": marked["undo"] });
    s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), undo).await;
    assert_eq!(watched_of(&s.show_page("sam").await), 1, "the other half put back");

    // Their file gone since, an Undo still puts back both.
    s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), json!({ "watched": true })).await;
    let marked = s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), json!({ "watched": false })).await;
    let marks = async || {
        let data = s.catalog.people_data(SAM.profile, &[s1e1, s1e2]).await.unwrap();
        [s1e1, s1e2].map(|id| data.get(&id).is_some_and(|d| d.watched))
    };
    assert_eq!(marks().await, [false, false]);
    let file: Uuid =
        sqlx::query_scalar("SELECT p.file_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE c.work_id = ?1")
            .bind(s1e2)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    s.catalog.files_missing(&[file]).await.unwrap();
    let undo = json!({ "watched": true, "restore": marked["undo"] });
    s.put("sam", &format!("/api/v1/works/{s1e2}/watched"), undo).await;
    assert_eq!(marks().await, [true, true]);
}

#[tokio::test]
async fn labels_on_an_episode_a_season_or_the_show_limit_a_profile() {
    let s = server().await;
    let [s1e1, s1e3, s1e5] = [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(1, 5).await];
    let labels = format!("/api/v1/works/{s1e3}/labels");
    s.put("owner", &labels, json!({ "labels": ["Too sad"] })).await;
    s.put("sam", &format!("/api/v1/profiles/{}/limits", KID.profile), json!({ "hidden": ["too sad"] })).await;
    let sams = s.get("sam", &format!("/api/v1/libraries/{}/works", s.library)).await;

    // The episode is gone for the kid, not fenced off.
    let season1 = s.get("kid", &format!("/api/v1/shows/{}/seasons/1", s.show)).await;
    assert!(!ids(&season1["episodes"]).contains(&s1e3), "{season1}");
    let page = s.show_page("kid").await;
    assert_eq!(season(&page, 1)["episodes"], 4, "{page}");
    assert_eq!(page["episodes"], 4, "S1E1–2, S1E5 and S2E1");
    let work = s.send("kid", Method::GET, &format!("/api/v1/works/{s1e3}"), None).await;
    assert_eq!(work.status(), StatusCode::NOT_FOUND);
    // Search doesn't find it, nor does the queue take it.
    for (who, finds) in [("sam", true), ("kid", false)] {
        let found = s.get(who, "/api/v1/search?q=trent%20crimm").await;
        let any = found["titles"].as_array().unwrap().iter().any(|t| t["id"] == s1e3.to_string());
        assert_eq!(any, finds, "{who}: {found}");
    }
    // Its counts agree with what it sees, and the available filter too.
    let kids = s.get("kid", &format!("/api/v1/libraries/{}/works", s.library)).await;
    assert_eq!(kids["items"][0]["copies"].as_i64().unwrap(), sams["items"][0]["copies"].as_i64().unwrap() - 1);
    let available = s.get("kid", &format!("/api/v1/libraries/{}/works?available=true", s.library)).await;
    assert_eq!(available["total"], 1);
    // Next up passes over it; Sam's doesn't.
    s.watched(KID.profile, s1e1).await;
    assert_eq!(s.continuing("kid").await[0]["id"], s1e5.to_string());
    s.watched(SAM.profile, s1e1).await;
    assert_eq!(s.continuing("sam").await[0]["id"], s1e3.to_string());
    // Marking the season leaves it out.
    let marked = s.put("kid", &format!("/api/v1/shows/{}/seasons/1/watched", s.show), json!({ "watched": true })).await;
    assert!(!ids(&marked["episodes"]).contains(&s1e3));

    // A label on a season hides the season.
    let season2: Uuid = sqlx::query_scalar(r#"SELECT id FROM works WHERE parent_id = ?1 AND "index" = 2"#)
        .bind(s.show)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    s.put("owner", &format!("/api/v1/works/{season2}/labels"), json!({ "labels": ["Too sad"] })).await;
    let page = s.show_page("kid").await;
    assert!(page["seasons"].as_array().unwrap().iter().all(|s| s["number"] != 2), "{page}");
    let gone = s.send("kid", Method::GET, &format!("/api/v1/shows/{}/seasons/2", s.show), None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    assert_eq!(season(&s.show_page("sam").await, 2)["episodes"], 2, "Sam sees it");

    // A label on the show hides the show and all of it.
    s.put("owner", &format!("/api/v1/works/{}/labels", s.show), json!({ "labels": ["Too sad"] })).await;
    let gone = s.send("kid", Method::GET, &format!("/api/v1/shows/{}", s.show), None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    assert!(s.continuing("kid").await.is_empty());
    let mark = s
        .send("kid", Method::PUT, &format!("/api/v1/shows/{}/watched", s.show), Some(json!({ "watched": true })))
        .await;
    assert_eq!(mark.status(), StatusCode::NOT_FOUND);
}

/// "Check a title" answers for the episode asked about, though a search has
/// it in the row of the other in its file, and by that file: hidden with the
/// other, which it names.
#[tokio::test]
async fn a_title_checked_is_itself_in_a_double_file() {
    let s = server().await;
    let (s1e1, s1e2) = (s.episode(1, 1).await, s.episode(1, 2).await);
    let mut tx = s.db.write().await.unwrap();
    for (episode, age) in [(s1e1, 16), (s1e2, 8)] {
        let rated = "UPDATE works SET content_rating = 'Rated', min_age = ?2 WHERE id = ?1";
        sqlx::query(rated).bind(episode).bind(age).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let limits = format!("/api/v1/profiles/{}/limits", KID.profile);
    s.put("sam", &limits, json!({ "age": { "how": "age", "age": 12 } })).await;
    let found = s.get("sam", "/api/v1/search?q=biscuits").await;
    assert_eq!(ids(&found["titles"]), [s1e1]);
    let checked = async |title: &str, id: Uuid| {
        let checked = s.get("sam", &format!("/api/v1/profiles/{}/sees/check?q={title}", KID.profile)).await;
        assert_eq!(ids(&checked["items"]), [id], "{title}: {checked}");
        let reasons = checked["items"][0]["reasons"].as_array().unwrap().clone();
        (checked["items"][0]["sees"] == true, reasons.last().unwrap()["text"].as_str().unwrap().to_owned())
    };
    assert_eq!(checked("pilot", s1e1).await, (false, "It's rated Rated, for 16 and over, above Kid's 12.".to_owned()));
    let with = "It's in one file with “Pilot”, which Kid doesn't see.";
    assert_eq!(checked("biscuits", s1e2).await, (false, with.to_owned()));
    // An episode's own label hides it, as its show's does.
    s.put("sam", &limits, json!({ "hidden": ["Too sad"] })).await;
    assert!(checked("biscuits", s1e2).await.0);
    s.put("owner", &format!("/api/v1/works/{s1e1}/labels"), json!({ "labels": ["Too sad"] })).await;
    let labelled = "It's labeled Too sad, which Kid never sees. A hidden label wins over everything else.";
    assert_eq!(checked("pilot", s1e1).await, (false, labelled.to_owned()));
    assert_eq!(checked("biscuits", s1e2).await, (false, with.to_owned()));
}

#[tokio::test]
async fn a_shown_label_counts_only_on_the_show() {
    let s = server().await;
    let s1e3 = s.episode(1, 3).await;
    s.put("owner", &format!("/api/v1/works/{s1e3}/labels"), json!({ "labels": ["Family"] })).await;
    // Only works labeled Family: an episode's own label doesn't let it,
    // or its show, through.
    let only = json!({ "shown": ["Family"], "show": "instead" });
    s.put("sam", &format!("/api/v1/profiles/{}/limits", KID.profile), only).await;
    let gone = s.send("kid", Method::GET, &format!("/api/v1/shows/{}", s.show), None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    s.put("owner", &format!("/api/v1/works/{}/labels", s.show), json!({ "labels": ["Family"] })).await;
    let page = s.show_page("kid").await;
    assert_eq!(season(&page, 1)["episodes"], 5, "the show's label lets all of it through");
}

#[tokio::test]
async fn the_queue_carries_on_through_the_show() {
    let s = server().await;
    let [s1e1, s1e3, s1e5, s2e1, s0e1, s0e2] = [
        s.episode(1, 1).await,
        s.episode(1, 3).await,
        s.episode(1, 5).await,
        s.episode(2, 1).await,
        s.episode(0, 1).await,
        s.episode(0, 2).await,
    ];
    let from = json!({ "from": { "kind": "show", "id": s.show } });
    let played = s.play(s1e1, from.clone()).await;
    let session = played["session"].as_str().unwrap().to_owned();
    let queue = s.queue(&session).await;
    assert_eq!(queue["source"]["kind"], "show", "{queue}");
    assert_eq!(queue["source"]["title"], "Ted Lasso");
    // The double episode's second, and the missing S1E4, are passed over.
    assert_eq!(works(&queue["source"]["next"]), [s1e3, s1e5, s2e1], "{queue}");
    assert_eq!(queue["source"]["next"][0]["show_id"], s.show.to_string());
    assert_eq!(queue["source"]["next"][0]["season"], 1);

    // Near the end the next episode autoplays.
    let near = s.report(&session, LENGTH - 20_000).await;
    assert_eq!(near["next"]["entry"]["work"], s1e3.to_string(), "{near}");
    assert_eq!(near["next"]["from_source"], true);
    assert_eq!(near["next"]["autoplay"], true);
    let body = json!({ "entry": near["next"]["entry"]["id"], "replaces": session, "autoplayed": true });
    let session = s.play(s1e3, body).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s1e5, s2e1]);

    // An episode of the show played from Up next moves the show on past it.
    let added = s
        .send(
            "sam",
            Method::POST,
            &format!("/api/v1/playback/{session}/queue"),
            Some(json!({ "works": [s2e1], "at": "next" })),
        )
        .await;
    let added = json(added).await;
    assert_eq!(works(&added["source"]["next"]), [s1e5], "one in Up next is passed over: {added}");
    let body = json!({ "entry": added["next"][0]["id"], "replaces": session });
    let session = s.play(s2e1, body).await["session"].as_str().unwrap().to_owned();
    let queue = s.queue(&session).await;
    assert!(works(&queue["source"]["next"]).is_empty(), "past S2E1, S2E2 is still to air: {queue}");

    // A show adds its next episode (Sam finished only S1E1), a season its
    // episodes here.
    let added = s
        .send(
            "sam",
            Method::POST,
            &format!("/api/v1/playback/{session}/queue"),
            Some(json!({ "works": [s.show], "at": "last" })),
        )
        .await;
    assert_eq!(works(&json(added).await["next"]), [s1e3]);
    let season1: Uuid = sqlx::query_scalar(r#"SELECT id FROM works WHERE parent_id = ?1 AND "index" = 1"#)
        .bind(s.show)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let added = s.send("sam", Method::DELETE, &format!("/api/v1/playback/{session}/queue"), None).await;
    assert_eq!(added.status(), StatusCode::OK);
    let added = s
        .send(
            "sam",
            Method::POST,
            &format!("/api/v1/playback/{session}/queue"),
            Some(json!({ "works": [season1], "at": "last" })),
        )
        .await;
    assert_eq!(works(&json(added).await["next"]), [s1e1, s1e3, s1e5]);

    // From a special, the next special.
    let session = s.play(s0e1, from).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e2]);
}

/// An episode played with nothing said of where from is played from its show
/// (playback.md#the-queue), so what's next is there whatever started it: its
/// address, another program, a remote.
#[tokio::test]
async fn an_episode_played_from_nowhere_named_carries_on_through_its_show() {
    let s = server().await;
    let [s1e1, s1e3, s1e5, s2e1, s0e1, s0e2] = [
        s.episode(1, 1).await,
        s.episode(1, 3).await,
        s.episode(1, 5).await,
        s.episode(2, 1).await,
        s.episode(0, 1).await,
        s.episode(0, 2).await,
    ];
    let session = session_of(&s, s1e1, json!({})).await;
    let queue = s.queue(&session).await;
    assert_eq!(queue["source"]["kind"], "show", "{queue}");
    assert_eq!(queue["source"]["id"], s.show.to_string());
    assert_eq!(works(&queue["source"]["next"]), [s1e3, s1e5, s2e1], "{queue}");
    // The next, by its entry, keeps it, and so does the same one again.
    let near = s.report(&session, LENGTH - 20_000).await;
    assert_eq!(near["next"]["entry"]["work"], s1e3.to_string(), "{near}");
    let body = json!({ "entry": near["next"]["entry"]["id"], "replaces": session, "autoplayed": true });
    let session = session_of(&s, s1e3, body).await;
    let session = session_of(&s, s1e3, json!({ "replaces": session, "start_ms": 1000 })).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s1e5, s2e1]);

    // From a playlist it's the playlist's, also again (a retry, a reload);
    // from its show's page, the show's.
    let playlist = s.playlist("Mine", &[s1e3, s0e1]).await;
    let from = json!({ "from": { "kind": "playlist", "id": playlist, "at": 0 } });
    let session = session_of(&s, s1e3, from).await;
    let session = session_of(&s, s1e3, json!({ "replaces": session })).await;
    s.report(&session, 1000).await;
    let session = session_of(&s, s1e3, json!({})).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e1]);
    let session = session_of(&s, s1e3, json!({ "from": { "kind": "show", "id": s.show } })).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s1e5, s2e1]);

    // From a playlist that's gone: what plays already keeps what it had, and
    // another is its show's.
    let gone = json!({ "from": { "kind": "playlist", "id": Uuid::from_u128(77) } });
    let from = json!({ "from": { "kind": "playlist", "id": playlist, "at": 0 } });
    session_of(&s, s1e3, from).await;
    let session = session_of(&s, s1e3, gone.clone()).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e1]);
    let session = session_of(&s, s1e5, gone).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s2e1]);

    // The last of the show here has none after it, and a special the next special.
    let session = session_of(&s, s2e1, json!({})).await;
    assert!(works(&s.queue(&session).await["source"]["next"]).is_empty());
    assert!(s.report(&session, LENGTH - 20_000).await["next"].is_null());
    let session = session_of(&s, s0e1, json!({})).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e2]);
}

/// Play shuffled has no source, though the episode it starts with is played
/// with nothing said of where from.
#[tokio::test]
async fn an_episode_play_shuffled_starts_with_has_no_source() {
    let s = server().await;
    let s1e1 = s.episode(1, 1).await;
    let device: Uuid = DEVICE.parse().unwrap();
    let everything = Access::everything;
    // To an idle player, then to one that plays.
    let (first, undo) =
        s.playback.queue_shuffled_for_device(SAM.profile, device, "Pixel", &[s.show], everything()).await.unwrap();
    drop(undo);
    let session = session_of(&s, first, json!({})).await;
    let queue = s.queue(&session).await;
    assert!(queue["source"].is_null() && !works(&queue["next"]).is_empty(), "{queue}");
    let changer = playback::Changer::Own { device: "Pixel".into() };
    let (first, undo) = s.playback.queue_replace_shuffled(session.parse().unwrap(), &changer, &[s.show]).await.unwrap();
    drop(undo);
    let session = session_of(&s, first, json!({})).await;
    assert!(s.queue(&session).await["source"].is_null());
    // What plays changes quality as the title is on its way.
    let session = session_of(&s, s1e1, json!({})).await;
    let shuffled = [s.episode(2, 1).await, s.episode(1, 5).await];
    let (first, undo) = s.playback.queue_replace_shuffled(session.parse().unwrap(), &changer, &shuffled).await.unwrap();
    drop(undo);
    let session = session_of(&s, s1e1, json!({ "replaces": session })).await;
    let session = session_of(&s, first, json!({ "replaces": session })).await;
    assert!(s.queue(&session).await["source"].is_null());
    // An episode played from its show's page since is its show's again.
    let session = session_of(&s, s1e1, json!({ "from": { "kind": "show", "id": s.show } })).await;
    assert_eq!(s.queue(&session).await["source"]["kind"], "show");
}

/// A whole show in a playlist queues its next episode for the profile, in
/// turn, as the queue's source and when the playlist is added; once that
/// episode plays, the playlist carries on after the show
/// (playback.md#the-queue).
#[tokio::test]
async fn a_whole_show_in_a_playlist_queues_its_next_episode_in_turn() {
    let s = server().await;
    let [s1e1, s1e3, s0e1, s0e2] =
        [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(0, 1).await, s.episode(0, 2).await];
    s.watched(SAM.profile, s1e1).await;
    let playlist = s.playlist("Mine", &[s0e2, s.show, s0e1]).await;

    let from = json!({ "from": { "kind": "playlist", "id": playlist, "at": 0 } });
    let session = s.play(s0e2, from).await["session"].as_str().unwrap().to_owned();
    let queue = s.queue(&session).await;
    assert_eq!(works(&queue["source"]["next"]), [s1e3, s0e1], "the show by its next episode: {queue}");

    // Added, the show is its next episode too.
    let added = s
        .send(
            "sam",
            Method::POST,
            &format!("/api/v1/playback/{session}/queue"),
            Some(json!({ "works": [playlist], "at": "last" })),
        )
        .await;
    assert_eq!(added.status(), StatusCode::OK);
    assert_eq!(works(&json(added).await["next"]), [s0e2, s1e3, s0e1]);
    s.send("sam", Method::DELETE, &format!("/api/v1/playback/{session}/queue"), None).await;

    // Its episode played, the playlist goes on after the show, not from
    // its start.
    let queue = s.queue(&session).await;
    let body = json!({ "entry": queue["source"]["next"][0]["id"], "replaces": session });
    let session = s.play(s1e3, body).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e1]);

    // Watched, the show has nothing left at its place, and the playlist
    // still goes on after it.
    s.watched(SAM.profile, s1e3).await;
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e1]);
}

/// Play shuffled on a show plays all its episodes here in a random order,
/// specials too, not only its next (playback.md#the-queue).
#[tokio::test]
async fn a_show_played_shuffled_is_all_its_episodes() {
    let s = server().await;
    let mut all = Vec::new();
    for (season, number) in [(1, 1), (1, 3), (1, 5), (2, 1), (0, 1), (0, 2)] {
        all.push(s.episode(season, number).await);
    }
    // Seen episodes too.
    s.watched(SAM.profile, all[0]).await;
    all.sort();
    let sorted = |mut titles: Vec<Uuid>| {
        titles.sort();
        titles
    };
    let everything = catalog::Access::everything;

    // To an idle cast device, and to an idle player.
    let shuffled = s.playback.queue_shuffled(SAM.profile, &[s.show], everything()).await.unwrap();
    assert_eq!(sorted(shuffled), all);
    let device: Uuid = DEVICE.parse().unwrap();
    let (first, undo) =
        s.playback.queue_shuffled_for_device(SAM.profile, device, "Pixel", &[s.show], everything()).await.unwrap();
    drop(undo);
    let session = s.play(first, json!({})).await["session"].as_str().unwrap().to_owned();
    let mut titles = works(&s.queue(&session).await["next"]);
    titles.push(first);
    assert_eq!(sorted(titles), all);

    // To one that plays, replacing its queue.
    let changer = playback::Changer::Own { device: "Pixel".into() };
    let (first, undo) = s.playback.queue_replace_shuffled(session.parse().unwrap(), &changer, &[s.show]).await.unwrap();
    drop(undo);
    let mut titles = works(&s.queue(&session).await["next"]);
    titles.push(first);
    assert_eq!(sorted(titles), all);

    // In a playlist it's its next episode, as everywhere there.
    let list = s.playlist("Mine", &[s.show]).await;
    let shuffled = s.playback.queue_shuffled(SAM.profile, &[list], everything()).await.unwrap();
    assert_eq!(shuffled.len(), 1);
}

/// An episode in a playlist both alone and through its show is two items,
/// each carrying on from its own place, before the episode is watched and
/// once the show has gone on to its next (playback.md#the-queue).
#[tokio::test]
async fn an_episode_listed_alone_and_through_its_show_carries_on_from_the_one_played() {
    let s = server().await;
    let [s1e1, s1e3, s0e1, s0e2] =
        [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(0, 1).await, s.episode(0, 2).await];
    let show_first = s.playlist("Show first", &[s.show, s0e2, s1e1, s0e1]).await;
    let alone_first = s.playlist("Alone first", &[s1e1, s.show, s0e1]).await;
    let from = |playlist: Uuid, at: usize| json!({ "from": { "kind": "playlist", "id": playlist, "at": at } });

    // Added whole, it goes in at both places.
    let session = s.play(s0e1, json!({})).await["session"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/playback/{session}/queue");
    let added = s.send("sam", Method::POST, &uri, Some(json!({ "works": [show_first], "at": "last" }))).await;
    assert_eq!(works(&json(added).await["next"]), [s1e1, s0e2, s1e1, s0e1]);
    s.send("sam", Method::DELETE, &uri, None).await;

    // From its own place, it goes on after that, not after the show's.
    let session = s.play(s1e1, from(show_first, 2)).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e1]);

    // Before the show, the show follows, by the episode after once it's watched.
    let alone = s.play(s1e1, from(alone_first, 0)).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&alone).await["source"]["next"]), [s1e1, s0e1]);
    s.watched(SAM.profile, s1e1).await;
    let queue = s.queue(&alone).await;
    assert_eq!(works(&queue["source"]["next"]), [s1e3, s0e1], "{queue}");
    let body = json!({ "entry": queue["source"]["next"][0]["id"], "replaces": alone });
    let through = s.play(s1e3, body).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&through).await["source"]["next"]), [s0e1]);

    // Through the show, which has since gone on: still after the show, not
    // after the episode's own place further down.
    let session = s.play(s1e1, from(show_first, 0)).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&session).await["source"]["next"]), [s0e2, s1e1, s0e1]);
}
