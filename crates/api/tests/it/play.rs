//! Playing through the API: the decision, the stream at its keyed address
//! with ranges, reports, what doesn't play, and the server's playback
//! settings.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, Auth, Viewer};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Clock, Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::Served;

struct Signed(Option<Viewer>);

impl Auth for Signed {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(self.0))
    }
}

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: false };
const OWNER: Viewer = Viewer { account: Uuid::from_u128(5), profile: Uuid::from_u128(6), admin: true };
const DEVICE: &str = "00000000-0000-0000-0000-00000000000a";

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    api: Served,
    work: Uuid,
    bytes: Vec<u8>,
    db: db::Db,
    clock: Arc<ManualClock>,
    catalog: catalog::Catalog,
    previews: Arc<playback::Previews>,
}

/// A server with one movie, an MP4 of H.264 and AAC, scanned and probed,
/// and no transcoder.
async fn server(viewer: Option<Viewer>, playing: bool) -> Server {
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
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let film = media.path().join("Heat (1995).mp4");
    let bytes: Vec<u8> = (0..10_000u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(&film, &bytes).unwrap();
    let file = std::fs::File::options().write(true).open(&film).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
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
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(location, || false).await.unwrap();
    let info = MediaInfo {
        container: Some("mp4".into()),
        duration_ms: Some(600_000),
        streams: vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "h264".into(),
                width: Some(1280),
                height: Some(720),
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
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let previews = playback::Previews::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
        dir.path().join("generated"),
    );
    let mut api = Api::new(
        context.clone(),
        db.clone(),
        accounts,
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(Signed(viewer)),
    );
    if playing {
        let playback =
            playback::Playback::new(context, db.clone(), catalog.clone(), connections, playback::Transcoders::new());
        playback.set_previews(previews.clone());
        api = api.with_playback(playback).with_previews(previews.clone());
    }
    Server { _dir: dir, _media: media, api: api.into(), work, bytes, db, clock, catalog, previews }
}

fn browser() -> Value {
    json!({
        "containers": ["mp4", "webm"],
        "video": [{ "codec": "h264" }, { "codec": "smell-o-vision" }],
        "audio_decode": ["aac"],
        "hls": { "segments": ["ts", "fmp4"], "variants": true },
        "seamless_switch": false,
    })
}

impl Server {
    async fn send(&self, method: Method, uri: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Response {
        let mut request = Request::builder().method(method).uri(uri).header("x-requested-with", "web");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn play(&self, profile: Value) -> Response {
        let body = json!({ "work": self.work, "device": DEVICE, "profile": profile });
        self.send(Method::POST, "/api/v1/play", Some(body), &[]).await
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

async fn bytes(response: Response) -> Vec<u8> {
    response.into_body().collect().await.unwrap().to_bytes().to_vec()
}

#[tokio::test]
async fn a_play_waiting_for_the_writer_names_its_device_unless_canceled() {
    let s = server(Some(OWNER), true).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'Owner', 0)")
        .bind(OWNER.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'Owner', 1, 1, 0)")
        .bind(OWNER.profile)
        .bind(OWNER.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let play = |work| {
        let body = json!({ "work": work, "device": DEVICE, "profile": browser() });
        s.send(Method::POST, "/api/v1/play", Some(body), &[("user-agent", "Windows Firefox/1")])
    };
    let device = async || {
        sqlx::query_as::<_, (String, i64)>("SELECT name, seen FROM play_devices WHERE profile_id = ?1 AND id = ?2")
            .bind(OWNER.profile)
            .bind(Uuid::parse_str(DEVICE).unwrap())
            .fetch_optional(s.db.read())
            .await
            .unwrap()
    };
    let waiting = async || {
        tokio::time::timeout(Duration::from_secs(10), async {
            while s.db.waiting_to_write() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("Play asks for the writer");
    };
    let held = s.db.write().await.unwrap();
    tokio::select! {
        _ = waiting() => {}
        _ = play(s.work) => panic!("Play finished before the writer was free"),
    }
    assert_eq!(s.db.waiting_to_write(), 0);
    drop(held);
    assert_eq!(device().await, None);

    let held = s.db.write().await.unwrap();
    let asked = context::unix_ms(s.clock.now());
    let (answer, ()) = tokio::join!(play(s.work), async {
        waiting().await;
        s.clock.advance(Duration::from_secs(2));
        drop(held);
    });
    assert_eq!(answer.status(), StatusCode::OK);
    let name = "Firefox on Windows";
    assert_eq!(device().await, Some((name.into(), asked)), "seen when asked");
    let decision = json(answer).await;
    let report = format!("/api/v1/playback/{}/report", decision["session"].as_str().unwrap());
    s.clock.advance(Duration::from_secs(2));
    let body = json!({ "position_ms": 2000, "state": "playing" });
    assert_eq!(s.send(Method::POST, &report, Some(body), &[]).await.status(), StatusCode::OK);
    let recorded: String = sqlx::query_scalar("SELECT device FROM history").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(recorded, name);

    // Even a failed request from the same browser refreshes its timestamp.
    let again = context::unix_ms(s.clock.now());
    assert_eq!(play(Uuid::nil()).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(device().await, Some((name.into(), again)));
}

#[tokio::test]
async fn a_work_plays_from_its_keyed_address_with_ranges_until_it_stops() {
    let s = server(Some(SAM), true).await;
    let played = s.play(browser()).await;
    assert_eq!(played.status(), StatusCode::OK);
    let decision = json(played).await;
    assert_eq!(decision["method"], "direct");
    assert!(decision["output"].is_null(), "the file as it is: no stream sent");
    assert_eq!((decision["start_ms"].as_i64(), decision["duration_ms"].as_i64()), (Some(0), Some(600_000)));
    assert_eq!(decision["seekable"], true);
    let url = decision["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with("/api/v1/streams/") && url.ends_with("/file.mp4"), "{url}");

    let whole = s.send(Method::GET, &url, None, &[]).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(whole.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(whole.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(whole.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*", "players on other origins fetch it");
    assert_eq!(bytes(whole).await, s.bytes);

    let part = s.send(Method::GET, &url, None, &[("range", "bytes=100-199")]).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 100-199/10000");
    assert_eq!(part.headers()[header::CONTENT_LENGTH], "100");
    assert_eq!(bytes(part).await, s.bytes[100..200]);
    let tail = s.send(Method::GET, &url, None, &[("range", "bytes=-10")]).await;
    assert_eq!(bytes(tail).await, s.bytes[9_990..]);
    let past = s.send(Method::GET, &url, None, &[("range", "bytes=10000-")]).await;
    assert_eq!(past.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(past.headers()[header::CONTENT_RANGE], "bytes */10000");

    let elsewhere = url.replace("file.mp4", "file.mkv");
    assert_eq!(s.send(Method::GET, &elsewhere, None, &[]).await.status(), StatusCode::NOT_FOUND);
    let other_key = format!("/api/v1/streams/{}/file.mp4", "0".repeat(64));
    assert_eq!(s.send(Method::GET, &other_key, None, &[]).await.status(), StatusCode::NOT_FOUND);

    let session = decision["session"].as_str().unwrap();
    let report = format!("/api/v1/playback/{session}/report");
    let stopped = s.send(Method::POST, &report, Some(json!({ "position_ms": 120_000, "state": "stopped" })), &[]).await;
    assert_eq!(stopped.status(), StatusCode::OK);
    let gone = s.send(Method::GET, &url, None, &[]).await;
    assert_eq!(gone.status(), StatusCode::GONE);
    assert_eq!(json(gone).await["code"], "gone");
    let again = s.send(Method::POST, &report, Some(json!({ "position_ms": 0, "state": "playing" })), &[]).await;
    assert_eq!(again.status(), StatusCode::GONE);

    let resumed = json(s.play(browser()).await).await;
    assert_eq!(resumed["start_ms"], 120_000, "played again, it resumes");
}

#[tokio::test]
async fn the_play_answer_carries_seek_previews_once_made_and_serves_their_sheets() {
    let s = server(Some(SAM), true).await;
    // None made: the player shows none (playback.md#seek-previews).
    let decision = json(s.play(browser()).await).await;
    assert!(decision["previews"].is_null());

    // A set made for the movie's file, kept where the job keeps it.
    let file: Uuid = sqlx::query_scalar("SELECT id FROM files").fetch_one(s.db.read()).await.unwrap();
    let found = s.catalog.file_to_preview(file, 1).await.unwrap().unwrap();
    let key = found.key();
    let folder = s.previews.folder(&key);
    std::fs::create_dir_all(&folder).unwrap();
    for n in 0..2 {
        std::fs::write(folder.join(format!("{n}.jpg")), format!("sheet {n}")).unwrap();
    }
    let made = catalog::PreviewsMade {
        version: 1,
        width: 320,
        height: 180,
        interval_ms: 10_000,
        columns: 10,
        rows: 10,
        count: 150,
        sheets: 2,
        bytes: 14,
    };
    assert_eq!(s.catalog.previews_made(&key, &made).await.unwrap(), vec![file]);

    let decision = json(s.play(browser()).await).await;
    let previews = &decision["previews"];
    assert_eq!(
        (previews["width"].as_i64(), previews["height"].as_i64(), previews["interval_ms"].as_i64()),
        (Some(320), Some(180), Some(10_000))
    );
    assert_eq!(
        (previews["columns"].as_i64(), previews["rows"].as_i64(), previews["count"].as_i64()),
        (Some(10), Some(10), Some(150))
    );
    let sheets: Vec<String> =
        previews["sheets"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
    assert_eq!(sheets.len(), 2);
    let url = decision["url"].as_str().unwrap();
    let base = &url[..url.rfind('/').unwrap()];
    assert!(sheets[1].starts_with(&format!("{base}/preview-1.jpg?v=")), "{}", sheets[1]);
    let sheet = s.send(Method::GET, &sheets[1], None, &[]).await;
    assert_eq!(sheet.status(), StatusCode::OK);
    assert_eq!(sheet.headers()[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(bytes(sheet).await, b"sheet 1");
    assert_eq!(sheet_cache(&s, &sheets[0]).await, "private, max-age=86400");
    let past = s.send(Method::GET, &format!("{base}/preview-2.jpg"), None, &[]).await;
    assert_eq!(past.status(), StatusCode::NOT_FOUND);
    let guessed = s.send(Method::GET, "/api/v1/streams/not-a-key/preview-0.jpg", None, &[]).await;
    assert_eq!(guessed.status(), StatusCode::NOT_FOUND);
}

async fn sheet_cache(s: &Server, url: &str) -> String {
    let sheet = s.send(Method::GET, url, None, &[]).await;
    sheet.headers()[header::CACHE_CONTROL].to_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_sign_out_keeps_where_the_player_stopped() {
    let s = server(Some(SAM), true).await;
    let decision = json(s.play(browser()).await).await;
    let session = decision["session"].as_str().unwrap();
    let not_one = s.send(Method::POST, "/api/v1/auth/sign-out", Some(json!({ "position": 1 })), &[]).await;
    assert_eq!(not_one.status(), StatusCode::NO_CONTENT, "a body that isn't one still signs out");
    let last = json!({ "playback": { "id": session, "position_ms": 90_000 } });
    let signed_out = s.send(Method::POST, "/api/v1/auth/sign-out", Some(last), &[]).await;
    assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
    let url = decision["url"].as_str().unwrap();
    assert_eq!(s.send(Method::GET, url, None, &[]).await.status(), StatusCode::GONE, "the session ended");
    let resumed = json(s.play(browser()).await).await;
    assert_eq!(resumed["start_ms"], 90_000, "played again, it resumes where it stopped");

    // A session gone already, or none, doesn't keep it from signing out.
    let again = json!({ "playback": { "id": session, "position_ms": 1_000 } });
    assert_eq!(s.send(Method::POST, "/api/v1/auth/sign-out", Some(again), &[]).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.send(Method::POST, "/api/v1/auth/sign-out", None, &[]).await.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn what_doesnt_play_says_why() {
    let s = server(Some(SAM), true).await;
    let profile = json!({ "containers": ["webm"], "video": [{ "codec": "vp9" }], "audio_decode": ["opus"] });
    let refused = s.play(profile).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(refused).await;
    assert_eq!(body["code"], "not_playable");
    let reasons: Vec<&str> =
        body["details"]["reasons"].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
    assert!(reasons.contains(&"no_streams") && reasons.contains(&"video_codec"), "{reasons:?}");

    let mut stream = browser();
    stream["containers"] = json!(["mkv"]);
    let unavailable = s.play(stream).await;
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE, "a stream with no transcoder");

    let missing = json!({ "work": Uuid::from_u128(9), "device": DEVICE, "profile": browser() });
    assert_eq!(s.send(Method::POST, "/api/v1/play", Some(missing), &[]).await.status(), StatusCode::NOT_FOUND);
    let malformed = json!({ "work": s.work, "profile": browser() });
    assert_eq!(s.send(Method::POST, "/api/v1/play", Some(malformed), &[]).await.status(), StatusCode::BAD_REQUEST);
    let report = format!("/api/v1/playback/{}/report", Uuid::from_u128(9));
    let unknown = s.send(Method::POST, &report, Some(json!({ "position_ms": 0, "state": "playing" })), &[]).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reading_ahead_answers_without_starting_anything() {
    let ahead = |work: Uuid| json!({ "work": work, "device": DEVICE, "profile": browser(), "start_ms": 60_000 });
    let s = server(None, true).await;
    let answer = s.send(Method::POST, "/api/v1/play/ahead", Some(ahead(s.work)), &[]).await;
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    let s = server(Some(SAM), true).await;
    // No transcoder to read it: nothing to do.
    let answer = s.send(Method::POST, "/api/v1/play/ahead", Some(ahead(s.work)), &[]).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let missing = s.send(Method::POST, "/api/v1/play/ahead", Some(ahead(Uuid::from_u128(9))), &[]).await;
    assert_eq!(missing.status(), StatusCode::NO_CONTENT, "no transcoder: nothing is looked up");
    let malformed = json!({ "work": s.work, "profile": browser() });
    let answer = s.send(Method::POST, "/api/v1/play/ahead", Some(malformed), &[]).await;
    assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn playing_needs_a_sign_in_and_playback() {
    let s = server(None, true).await;
    assert_eq!(s.play(browser()).await.status(), StatusCode::UNAUTHORIZED);
    let s = server(Some(SAM), false).await;
    assert_eq!(s.play(browser()).await.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn an_administrator_changes_how_the_server_plays() {
    let s = server(Some(OWNER), true).await;
    let read = s.send(Method::GET, "/api/v1/playback/settings", None, &[]).await;
    assert_eq!(read.status(), StatusCode::OK);
    let read = json(read).await;
    assert!(read["transcoder"].is_null(), "none is running");
    assert_eq!(read["video_conversions"], json!({ "value": null, "set": null, "default": null, "at_most": 32 }));
    assert_eq!(read["streams"]["at_most"], 64);
    assert_eq!((read["convert_video"].as_bool(), read["picture_subtitles"].as_str()), (Some(true), Some("burn")));

    let body = json!({ "video_conversions": 2, "streams": 6, "convert_video": false, "picture_subtitles": "off" });
    let changed = s.send(Method::PATCH, "/api/v1/playback/settings", Some(body), &[]).await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = json(changed).await;
    assert_eq!((changed["video_conversions"]["set"].as_u64(), changed["streams"]["set"].as_u64()), (Some(2), Some(6)));
    assert_eq!((changed["convert_video"].as_bool(), changed["picture_subtitles"].as_str()), (Some(false), Some("off")));
    let back = s.send(Method::PATCH, "/api/v1/playback/settings", Some(json!({ "streams": null })), &[]).await;
    let back = json(back).await;
    assert!(back["streams"]["set"].is_null(), "null follows the default again");
    assert_eq!(back["video_conversions"]["set"], 2, "a field not sent stays");

    for (body, field) in [
        (json!({ "video_conversions": 0 }), "video_conversions"),
        (json!({ "streams": 65 }), "streams"),
        (json!({ "picture_subtitles": "sometimes" }), "picture_subtitles"),
    ] {
        let bad = s.send(Method::PATCH, "/api/v1/playback/settings", Some(body.clone()), &[]).await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(json(bad).await["details"]["fields"][field].is_string(), "{body}");
    }
    let unknown = s.send(Method::PATCH, "/api/v1/playback/settings", Some(json!({ "scratch": "/tmp" })), &[]).await;
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);

    let member = server(Some(SAM), true).await;
    let refused = member.send(Method::GET, "/api/v1/playback/settings", None, &[]).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let refused = member.send(Method::PATCH, "/api/v1/playback/settings", Some(json!({})), &[]).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let none = server(Some(OWNER), false).await;
    let unavailable = none.send(Method::GET, "/api/v1/playback/settings", None, &[]).await;
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
}
