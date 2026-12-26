//! Activity's Now playing and Tasks through the API (web.md#activity): who sees
//! whose sessions, stopping one with a message its player learns, and the
//! job queue's controls, a pause holding across a restart.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use accounts::Accounts;
use api::{Api, SessionAuth};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use http_body_util::BodyExt;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError};
use serde_json::{Value, json};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::Served;

const PASSWORD: &str = "correct horse battery";
const KIND: &str = "test.previews";

/// A kind of job that never gets to run in these tests: the queue isn't
/// started.
struct Previews;

impl Handler for Previews {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn run<'a>(&'a self, _: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async { Ok(Done::Finished) })
    }
}

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    context: Context,
    accounts: Accounts,
    catalog: catalog::Catalog,
    connections: integrations::Connections,
    api: Served,
    jobs: jobs::Jobs,
    work: Uuid,
}

/// A server with one movie, an MP4 of H.264 and AAC, scanned and probed,
/// playing as it is, and no transcoder.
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
    let accounts = Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let film = media.path().join("Heat (1995).mp4");
    std::fs::write(&film, vec![7u8; 10_000]).unwrap();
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
        bitrate: Some(4_000_000),
        streams: vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "h264".into(),
                width: Some(1920),
                height: Some(1080),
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
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(Arc::new(Previews)).build();
    let api = make_api(&context, &db, &accounts, &catalog, &connections, true);
    Server { _dir: dir, _media: media, db, clock, context, accounts, catalog, connections, api: api.into(), jobs, work }
}

/// The API over the server's parts, with playback or without.
fn make_api(
    context: &Context,
    db: &db::Db,
    accounts: &Accounts,
    catalog: &catalog::Catalog,
    connections: &integrations::Connections,
    playing: bool,
) -> Api {
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(Arc::new(Previews)).build();
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    );
    if !playing {
        return api;
    }
    api.with_playback(playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    ))
}

impl Server {
    /// The API made afresh over the same database, as after a restart.
    fn restart(&self, playing: bool) -> Api {
        make_api(&self.context, &self.db, &self.accounts, &self.catalog, &self.connections, playing)
    }

    async fn send(&self, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-requested-with", "web")
            .header(header::USER_AGENT, "Mozilla/5.0 (Macintosh) Firefox/140.0");
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn call(&self, method: Method, uri: &str, cookie: &str, body: Option<Value>) -> (StatusCode, Value) {
        let response = self.send(method, uri, Some(cookie), body).await;
        (response.status(), json(response).await)
    }

    /// Plays the movie as the cookie's profile, on a device of its own: the
    /// session's id.
    async fn play(&self, cookie: &str, device: u128) -> String {
        let body = json!({
            "work": self.work,
            "device": Uuid::from_u128(device),
            "profile": {
                "containers": ["mp4"],
                "video": [{ "codec": "h264" }],
                "audio_decode": ["aac"],
                "hls": { "segments": ["ts"], "variants": true },
                "seamless_switch": false,
            },
        });
        let (status, decision) = self.call(Method::POST, "/api/v1/play", cookie, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{decision}");
        decision["session"].as_str().unwrap().to_owned()
    }

    async fn sessions(&self, cookie: &str) -> Vec<String> {
        let (status, list) = self.call(Method::GET, "/api/v1/activity/sessions", cookie, None).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        let (status, counted) = self.call(Method::GET, "/api/v1/activity/sessions/count", cookie, None).await;
        assert_eq!(status, StatusCode::OK, "{counted}");
        assert_eq!(counted, json!({ "count": list["items"].as_array().unwrap().len() }), "counted as it's listed");
        list["items"].as_array().unwrap().iter().map(|s| s["profile"]["name"].as_str().unwrap().to_owned()).collect()
    }
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

fn cookie(response: &Response) -> String {
    let set = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

/// Sam, the owner; Jordan, an administrator of another account; Priya, a
/// member: their cookies.
async fn household(s: &Server) -> (String, String, String) {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let body = json!({ "code": code, "name": "Sam", "password": PASSWORD });
    let response = s.send(Method::POST, "/api/v1/auth/setup", None, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let sam = cookie(&response);
    let mut joined = Vec::new();
    for (name, role) in [("Jordan", "administrator"), ("Priya", "member")] {
        let (status, made) =
            s.call(Method::POST, "/api/v1/invitations", &sam, Some(json!({ "role": role, "note": name }))).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let body = json!({ "code": made["code"], "name": name, "password": PASSWORD });
        let response = s.send(Method::POST, "/api/v1/auth/invitations/accept", None, Some(body)).await;
        assert_eq!(response.status(), StatusCode::OK);
        joined.push(cookie(&response));
    }
    let priya = joined.pop().unwrap();
    let jordan = joined.pop().unwrap();
    for who in [&sam, &jordan] {
        let confirm = json!({ "password": PASSWORD });
        assert_eq!(s.call(Method::POST, "/api/v1/auth/confirm", who, Some(confirm)).await.0, StatusCode::NO_CONTENT);
    }
    (sam, jordan, priya)
}

#[tokio::test]
async fn the_owner_sees_every_session_and_another_administrator_not_the_owners() {
    let s = server().await;
    let (sam, jordan, priya) = household(&s).await;
    let sams = s.play(&sam, 1).await;
    s.play(&jordan, 2).await;
    s.play(&priya, 3).await;

    let mut seen = s.sessions(&sam).await;
    seen.sort();
    assert_eq!(seen, ["Jordan", "Priya", "Sam"], "the owner sees everyone's");
    let mut seen = s.sessions(&jordan).await;
    seen.sort();
    assert_eq!(seen, ["Jordan", "Priya"], "another administrator: their own and members', never the owner's");

    let (status, list) = s.call(Method::GET, "/api/v1/activity/sessions", &jordan, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["totals"]["playing"], 2, "the totals count only what's shown");
    let card = &list["items"][0];
    assert_eq!(card["work"]["title"], "Heat");
    assert_eq!(card["work"]["library"], "Movies");
    assert_eq!(card["method"], "direct");
    assert_eq!(card["device"]["kind"], "browser");
    assert_eq!(card["copy"]["source"]["video"]["height"], 1080);
    assert_eq!(card["kbps"], 4000);

    // The owner's session answers as not there to Jordan, and stays.
    let stop = format!("/api/v1/activity/sessions/{sams}/stop");
    let (status, body) = s.call(Method::POST, &stop, &jordan, None).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")));
    assert_eq!(s.sessions(&sam).await.len(), 3);

    // A member isn't let in.
    for route in ["/api/v1/activity/sessions", "/api/v1/activity/sessions/count"] {
        let (status, _) = s.call(Method::GET, route, &priya, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
    }
    let (status, _) = s.call(Method::GET, "/api/v1/jobs", &priya, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_session_stopped_with_a_message_tells_its_player() {
    let s = server().await;
    let (sam, _, priya) = household(&s).await;
    let session = s.play(&priya, 3).await;
    let stop = format!("/api/v1/activity/sessions/{session}/stop");

    let long = json!({ "message": "a".repeat(201) });
    assert_eq!(s.call(Method::POST, &stop, &sam, Some(long)).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let refused = s.send(Method::POST, &stop, Some(&sam), None).await;
    assert_eq!(refused.status(), StatusCode::NO_CONTENT, "no body is no message");
    assert!(s.sessions(&sam).await.is_empty(), "the card leaves");

    let session = s.play(&priya, 4).await;
    let stop = format!("/api/v1/activity/sessions/{session}/stop");
    let message = json!({ "message": "  Time for bed.\u{202E}  " });
    assert_eq!(s.call(Method::POST, &stop, &sam, Some(message)).await.0, StatusCode::NO_CONTENT);
    let report = json!({ "position_ms": 1000, "state": "playing" });
    let (status, body) =
        s.call(Method::POST, &format!("/api/v1/playback/{session}/report"), &priya, Some(report)).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["details"]["stopped_by"], "Sam");
    assert_eq!(body["details"]["message"], "Time for bed.", "plain text, cleaned");
    let (status, _) = s.call(Method::POST, &stop, &sam, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "stopped already");
}

/// A Live TV provider of one channel, streaming for as long as it's read,
/// watched through the API.
async fn with_live_tv(s: &Server) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let playlist = format!("#EXTM3U\n#EXTINF:-1 tvg-id=\"news\" group-title=\"News\",News 24\n{base}/news.ts\n");
    let feed = || async {
        let chunks = futures_util::stream::unfold(0u8, |n| async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let chunk = axum::body::Bytes::from(live_api::ts::fake::gop(n, 3));
            Some((Ok::<_, std::io::Error>(chunk), n.wrapping_add(1)))
        });
        Body::from_stream(chunks)
    };
    let app = axum::Router::new()
        .route("/list.m3u", axum::routing::get(move || std::future::ready(playlist.clone())))
        .route("/news.ts", axum::routing::get(feed));
    tokio::spawn(async move { axum::serve(listener, app).await });
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    let connections = integrations::Connections::new(
        Context::system(),
        s.db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        s._dir.path().join("cache/connections"),
    );
    let live = live::Live::new(s.context.clone(), s.db.clone(), connections.clone());
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({ "address": format!("{base}/list.m3u") });
    let info =
        connections.store().create(m3u.as_ref(), "IPTV", &[integrations::Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    let tuning = live::tuning::Tuning::new(
        live.clone(),
        s._dir.path().join("cache/live"),
        None,
        live::tuning::Timings::default(),
    );
    let _ = s.api.clone().with_live(live).with_tuning(tuning);
    info.id.to_string()
}

#[tokio::test]
async fn a_live_session_is_in_now_playing_with_its_channel_and_stops_with_a_message() {
    let s = server().await;
    let (sam, jordan, priya) = household(&s).await;
    with_live_tv(&s).await;
    let (status, page) = s.call(Method::GET, "/api/v1/live/channels", &priya, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let news = page["items"][0]["id"].as_str().unwrap().to_owned();
    let body = json!({
        "device": Uuid::from_u128(7),
        "profile": { "containers": ["ts"], "video": [{ "codec": "h264" }], "audio_decode": ["aac"] },
        "small": true,
    });
    let (status, watching) =
        s.call(Method::POST, &format!("/api/v1/live/channels/{news}/watch"), &priya, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{watching}");
    let session = watching["session"].as_str().unwrap().to_owned();

    // Both administrators see it: a member's.
    for cookie in [&sam, &jordan] {
        let (status, list) = s.call(Method::GET, "/api/v1/activity/sessions", cookie, None).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        let item = &list["items"][0];
        assert_eq!(item["id"], session.as_str());
        assert_eq!(item["profile"]["name"], "Priya");
        assert_eq!(item["work"]["kind"], "live");
        assert_eq!(item["work"]["title"], "News 24", "the channel's name without a guide");
        assert_eq!(item["channel"]["name"], "News 24");
        assert_eq!(item["channel"]["small"], true);
        assert_eq!(item["method"], "direct");
        assert_eq!(list["totals"]["playing"], 1);
        assert_eq!(s.sessions(cookie).await, ["Priya"], "and in the count");
    }

    // Stopped with a message: its player's next report says who and why.
    let stop = format!("/api/v1/activity/sessions/{session}/stop");
    let message = json!({ "message": "Time for bed." });
    assert_eq!(s.call(Method::POST, &stop, &sam, Some(message)).await.0, StatusCode::NO_CONTENT);
    let report = json!({ "state": "playing" });
    let (status, body) =
        s.call(Method::POST, &format!("/api/v1/live/sessions/{session}/report"), &priya, Some(report)).await;
    assert_eq!(status, StatusCode::GONE, "{body}");
    assert_eq!(body["details"]["reason"], "stopped");
    assert_eq!(body["details"]["stopped_by"], "Sam");
    assert_eq!(body["details"]["message"], "Time for bed.");
    assert!(s.sessions(&sam).await.is_empty(), "the card leaves");
}

#[tokio::test]
async fn a_kind_paused_in_tasks_stays_paused_across_a_restart() {
    let mut s = server().await;
    let (sam, jordan, _) = household(&s).await;
    s.jobs.queue(KIND, "", Class::Idle, false).await.unwrap();

    let unknown = s.call(Method::POST, "/api/v1/jobs/kinds/no.such/pause", &sam, None).await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let pause = format!("/api/v1/jobs/kinds/{KIND}/pause");
    assert_eq!(s.call(Method::POST, &pause, &jordan, None).await.0, StatusCode::NO_CONTENT);

    // The server starts again.
    s.api = s.restart(false).into();
    let (status, queue) = s.call(Method::GET, &format!("/api/v1/jobs?kind={KIND}"), &sam, None).await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    let kind = &queue["waiting"][0];
    assert_eq!(
        (kind["kind"].as_str(), kind["why"].as_str(), kind["count"].as_u64()),
        (Some(KIND), Some("paused"), Some(1))
    );
    assert_eq!(kind["paused"]["by"], "Jordan", "who paused it is said");
    let job = queue["kind"]["items"][0]["id"].as_str().unwrap().to_owned();

    let resume = format!("/api/v1/jobs/kinds/{KIND}/resume");
    assert_eq!(s.call(Method::POST, &resume, &sam, None).await.0, StatusCode::NO_CONTENT);
    let run_now = format!("/api/v1/jobs/{job}/run-now");
    assert_eq!(s.call(Method::POST, &run_now, &sam, None).await.0, StatusCode::NO_CONTENT);
    let (_, queue) = s.call(Method::GET, "/api/v1/jobs", &sam, None).await;
    assert_eq!(queue["waiting"][0]["class"], "waiting", "run now moves it to the front");
    assert!(queue["waiting"][0]["paused"].is_null());
    let cancel = format!("/api/v1/jobs/{job}");
    assert_eq!(s.call(Method::DELETE, &cancel, &sam, None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(s.call(Method::DELETE, &cancel, &sam, None).await.0, StatusCode::NOT_FOUND);
    let (_, queue) = s.call(Method::GET, "/api/v1/jobs", &sam, None).await;
    assert!(queue["waiting"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_stop_extends_administration_only_once_its_made() {
    let s = server().await;
    let (sam, jordan, priya) = household(&s).await;
    // Long enough after confirming for a use to extend it.
    s.clock.advance(std::time::Duration::from_secs(120));
    let sams = s.play(&sam, 1).await;
    let priyas = s.play(&priya, 3).await;
    let until = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT s.confirmed_until FROM sessions s JOIN profiles p ON p.id = s.profile_id WHERE p.name = 'Jordan'",
        )
        .fetch_one(s.db.read())
        .await
        .unwrap()
    };
    let confirmed = until().await;

    // One that's not there for Jordan, or not there at all, isn't use.
    for session in [sams, Uuid::from_u128(99).to_string()] {
        let (status, _) =
            s.call(Method::POST, &format!("/api/v1/activity/sessions/{session}/stop"), &jordan, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    assert_eq!(until().await, confirmed);
    let (status, _) = s.call(Method::POST, &format!("/api/v1/activity/sessions/{priyas}/stop"), &jordan, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(until().await > confirmed, "a stop made is use");
}

#[tokio::test]
async fn a_kinds_jobs_asked_for_with_a_class_are_only_that_classs() {
    let s = server().await;
    let (sam, _, _) = household(&s).await;
    s.jobs.queue(KIND, "a", Class::Idle, false).await.unwrap();
    s.jobs.queue(KIND, "b", Class::Idle, false).await.unwrap();
    s.jobs.queue(KIND, "c", Class::Waiting, false).await.unwrap();

    let (status, queue) = s.call(Method::GET, &format!("/api/v1/jobs?kind={KIND}"), &sam, None).await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    assert_eq!(queue["kind"]["total"], 3, "without a class, every class's");
    assert!(queue["kind"]["class"].is_null());

    let (status, queue) = s.call(Method::GET, &format!("/api/v1/jobs?kind={KIND}&class=idle"), &sam, None).await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    assert_eq!(queue["kind"]["class"], "idle");
    assert_eq!(queue["kind"]["total"], 2);
    let items = queue["kind"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|j| j["class"] == "idle"), "{items:?}");

    let (_, queue) = s.call(Method::GET, &format!("/api/v1/jobs?kind={KIND}&class=waiting"), &sam, None).await;
    assert_eq!(queue["kind"]["total"], 1);
    assert_eq!(queue["kind"]["items"][0]["class"], "waiting");

    let (status, _) = s.call(Method::GET, &format!("/api/v1/jobs?kind={KIND}&class=soonish"), &sam, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a class that isn't one");
}

/// `s`, keeping an account's devices.
fn with_downloads(s: Server) -> (Server, playback::Downloads) {
    let playback = playback::Playback::new(
        s.context.clone(),
        s.db.clone(),
        s.catalog.clone(),
        s.connections.clone(),
        playback::Transcoders::new(),
    );
    let downloads = playback::Downloads::new(playback.clone(), s._dir.path().join("conversions"));
    let api = s.restart(false).with_playback(playback).with_downloads(downloads.clone());
    let s = Server { api: api.into(), ..s };
    (s, downloads)
}

#[tokio::test]
async fn a_browser_the_person_named_is_called_so_where_it_plays() {
    let s = server().await;
    let (sam, _, _) = household(&s).await;
    let (s, downloads) = with_downloads(s);
    let (_, me) = s.call(Method::GET, "/api/v1/me", &sam, None).await;
    let account: Uuid = me["account"]["id"].as_str().unwrap().parse().unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO account_devices (account_id, id, name, keeps, seen, chosen) VALUES (?1, ?2, 'Firefox on Mac', 0, 0, 'Studio Mac')")
        .bind(account)
        .bind(Uuid::from_u128(1))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // An app's device, whose id a browser says is its own.
    downloads
        .app_device(s.db.write().await.unwrap(), account, Uuid::from_u128(3), "Swiftfin", "iPad", "ipad-1")
        .await
        .unwrap();
    let name = playback::downloads::DeviceChange { name: Some(Some("Kitchen".into())), remove_watched: None };
    downloads.change_device(account, Uuid::from_u128(3), name).await.unwrap();

    for device in 1..=3 {
        s.play(&sam, device).await;
    }
    let (_, list) = s.call(Method::GET, "/api/v1/activity/sessions", &sam, None).await;
    let mut names: Vec<Value> = list["items"].as_array().unwrap().iter().map(|i| i["device"]["name"].clone()).collect();
    names.sort_by_key(Value::to_string);
    // One not named is worded from its user agent by the client.
    assert_eq!(names, vec![json!("Studio Mac"), Value::Null, Value::Null], "{list}");
}

/// A device renamed as it plays is called so at once, and Activity told;
/// another account's browser with the same id isn't.
#[tokio::test]
async fn a_browser_renamed_while_it_plays_is_called_by_its_new_name_at_once() {
    let s = server().await;
    let (sam, _, priya) = household(&s).await;
    let (s, downloads) = with_downloads(s);
    let (_, me) = s.call(Method::GET, "/api/v1/me", &sam, None).await;
    let account: Uuid = me["account"]["id"].as_str().unwrap().parse().unwrap();
    let limits = limits::Limits { downloads: true, ..limits::Limits::default() };
    let profile = me["profile"]["id"].as_str().unwrap().parse().unwrap();
    s.api.seer().limits().set(profile, limits).await.unwrap();
    let device = Uuid::from_u128(1);
    downloads.browser_connected(account, device, "Firefox on Mac").await.unwrap();
    let session = s.play(&sam, 1).await;
    s.play(&priya, 1).await;
    let names = async || {
        let (_, list) = s.call(Method::GET, "/api/v1/activity/sessions", &sam, None).await;
        let name = |who| list["items"].as_array().unwrap().iter().find(|i| i["profile"]["name"] == who).unwrap();
        (name("Sam")["device"]["name"].clone(), name("Priya")["device"]["name"].clone())
    };
    assert_eq!(names().await, (Value::Null, Value::Null));

    let mut events = s.send(Method::GET, "/api/v1/events", Some(&sam), None).await.into_body();
    let path = format!("/api/v1/devices/{device}");
    for (name, shown) in [(json!("Studio"), json!("Studio")), (json!("Den"), json!("Den")), (Value::Null, Value::Null)]
    {
        let (status, renamed) = s.call(Method::PATCH, &path, &sam, Some(json!({ "name": name }))).await;
        assert_eq!(status, StatusCode::OK, "{renamed}");
        assert_eq!(names().await, (shown, Value::Null));
        // Of its account's session alone: Priya's would come before the next.
        let told = tokio::time::timeout(Duration::from_secs(5), events.frame()).await.unwrap().unwrap().unwrap();
        let told = String::from_utf8(told.into_data().unwrap().to_vec()).unwrap();
        assert!(told.contains("event: activity_session\n") && told.contains(&session), "{told}");
    }
}

/// What was removed on Downloads, its Undo still offered, goes with a switch
/// of profile: as the profile that removed it, and only once switched.
#[tokio::test]
async fn a_switch_removes_the_downloads_the_profile_before_removed_and_a_refused_one_none() {
    let s = server().await;
    let (sam, _, _) = household(&s).await;
    let (s, _) = with_downloads(s);
    let (_, me) = s.call(Method::GET, "/api/v1/me", &sam, None).await;
    let profile_of = |me: &Value| me["profile"]["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    let account: Uuid = me["account"]["id"].as_str().unwrap().parse().unwrap();
    let (_, kid) = s.call(Method::POST, "/api/v1/account/profiles", &sam, Some(json!({ "name": "Kid" }))).await;
    let (sams, kids) = (profile_of(&me), kid["id"].as_str().unwrap().parse::<Uuid>().unwrap());
    let pin = json!({ "pin": "1234" });
    let (status, body) = s.call(Method::PUT, &format!("/api/v1/profiles/{sams}/pin"), &sam, Some(pin)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let mut tx = s.db.write().await.unwrap();
    // The last two are on their way as they're canceled; one arrives first.
    for (id, profile, state) in [
        (1, sams, "waiting"),
        (2, sams, "waiting"),
        (3, kids, "waiting"),
        (4, kids, "waiting"),
        (5, sams, "collecting"),
        (6, sams, "on_device"),
    ] {
        sqlx::query(
            "INSERT INTO downloads (id, account_id, profile_id, work_id, copy_id, size, audio, burned, state, asked,
                                    ask_size)
             VALUES (?1, ?2, ?3, ?4, ?4, '720p', 0, 0, ?5, 0, '720p')",
        )
        .bind(Uuid::from_u128(id))
        .bind(account)
        .bind(profile)
        .bind(s.work)
        .bind(state)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let left = async || {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM downloads ORDER BY id")
            .fetch_all(s.db.read())
            .await
            .unwrap()
            .iter()
            .map(Uuid::as_u128)
            .collect::<Vec<_>>()
    };
    let ids = |of: &[u128]| of.iter().map(|id| Uuid::from_u128(*id)).collect::<Vec<Uuid>>();
    let switch = async |to: Uuid, pin: Option<&str>, removed: &[u128], canceled: &[u128]| {
        let body = json!({ "profile": to, "pin": pin, "removed": ids(removed), "canceled": ids(canceled) });
        s.call(Method::POST, "/api/v1/auth/switch", &sam, Some(body)).await
    };

    // Sam manages the account's downloads, so the kid's goes too; one already gone is let be.
    // Of those canceled on their way, the one there already stays.
    let (status, body) = switch(kids, None, &[9, 1, 3], &[5, 6]).await;
    assert_eq!((status, profile_of(&body)), (StatusCode::OK, kids), "{body}");
    assert_eq!(left().await, [2, 4, 6]);

    // A wrong PIN removes nothing.
    let (status, body) = switch(sams, Some("0000"), &[4], &[4]).await;
    assert_eq!((status, body["code"].as_str()), (StatusCode::UNPROCESSABLE_ENTITY, Some("wrong_pin")));
    assert_eq!(left().await, [2, 4, 6]);

    // The kid, now, removes its own and not Sam's, though it's Sam's session after.
    let (status, body) = switch(sams, Some("1234"), &[2, 4], &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(left().await, [2, 6]);

    // An account that must change its password first cancels nothing, here as elsewhere.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_change_needed = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (status, body) = switch(kids, None, &[2], &[2]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(left().await, [2, 6]);
}
