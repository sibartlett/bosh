//! Watching Live TV through the API: a session started, its raw stream
//! read, reported and stopped; a profile limited to its groups refused a
//! channel outside them; No connection free, saying what holds each, and
//! taking one over; Recently watched and Watched most; a profile's streams limit; a session
//! ended once its profile's groups no longer have its channel; a player
//! saying it's in the small player; the providers' connections in use; a
//! raw stream read twice, as a TV's player opens it, and ended with its
//! session; and a provider's address never sent.

#![allow(clippy::unwrap_used)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use api::{Api, Auth, Viewer};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::get;
use context::Context;
use http_body_util::BodyExt;
use live_api::ts::{self, fake};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use crate::Served;

const OWNER: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
const SAM: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(4), admin: false };
const KID: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(5), admin: false };
const GRAN: Viewer = Viewer { account: Uuid::from_u128(3), profile: Uuid::from_u128(6), admin: false };

struct As;

impl Auth for As {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        let viewer = match headers.get("x-as").and_then(|v| v.to_str().ok()) {
            Some("owner") => Some(OWNER),
            Some("sam") => Some(SAM),
            Some("kid") => Some(KID),
            Some("gran") => Some(GRAN),
            _ => None,
        };
        Box::pin(std::future::ready(viewer))
    }
}

pub(crate) const PLAYLIST: &str = "#EXTM3U\n\
#EXTINF:-1 tvg-id=\"cbeebies\" group-title=\"Kids\",CBeebies\nBASE/live/secret-token/1.ts\n\
#EXTINF:-1 tvg-id=\"news\" group-title=\"News\",News 24\nBASE/live/secret-token/2.ts\n";

/// MPEG-TS, a keyframe every chunk, every 20 ms, for as long as it's read.
pub(crate) async fn feed() -> Body {
    let chunks = futures_util::stream::unfold(0u8, |n| async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(fake::gop(n, 3))), n.wrapping_add(1)))
    });
    Body::from_stream(chunks)
}

struct Server {
    _dir: tempfile::TempDir,
    api: Served,
    db: db::Db,
    base: String,
    tuning: live::tuning::Tuning,
    downloads: playback::Downloads,
    provider: Uuid,
    /// While set, a feed asked for doesn't answer: its channel is starting.
    held: Arc<AtomicBool>,
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let playlist = PLAYLIST.replace("BASE", &base);
    let held = Arc::new(AtomicBool::new(false));
    let app = Router::new().route("/list.m3u", get(move || std::future::ready(playlist.clone()))).route(
        "/live/secret-token/{feed}",
        get({
            let held = held.clone();
            async move || {
                while held.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                feed().await
            }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await });

    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let context = Context::system();
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(OWNER.account, "owner"), (SAM.account, "sam")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (viewer, name, role, main) in
        [(OWNER, "Owner", 1, 1), (SAM, "Sam", 3, 1), (KID, "Kid", 3, 0), (GRAN, "Gran", 3, 0)]
    {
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
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let live = live::Live::with(context.clone(), db.clone(), connections.clone(), None, Vec::new());
    let tuning =
        live::tuning::Tuning::new(live.clone(), dir.path().join("cache/live"), None, live::tuning::Timings::default());
    // The accounts' devices are kept with downloads.
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let downloads = playback::Downloads::new(playback, dir.path().join("conversions"));
    let api = Api::new(context, db.clone(), accounts, catalog, connections, jobs, Arc::new(As))
        .with_downloads(downloads.clone())
        .with_live(live.clone())
        .with_tuning(tuning.clone());

    // A provider of one connection.
    let connections = live.connections();
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({ "address": format!("{base}/list.m3u") });
    let info =
        connections.store().create(m3u.as_ref(), "IPTV", &[integrations::Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    let change = live::ProviderChange { connection_limit: Some(1), ..Default::default() };
    live.change_provider(info.id, change).await.unwrap();
    Server { _dir: dir, api: api.into(), db, base, tuning, downloads, provider: info.id, held }
}

impl Server {
    /// Waits until `channel` holds a connection, or (`holds` false) lets it
    /// go.
    async fn until_held(&self, channel: &str, holds: bool) {
        while self.tuning.in_use(self.provider).iter().any(|c| c.channel.as_deref() == Some(channel)) != holds {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn response(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> axum::response::Response {
        let request = Request::builder().method(method).uri(uri).header("x-requested-with", "web").header("x-as", who);
        let (request, body) = match body {
            Some(body) => (request.header("content-type", "application/json"), Body::from(body.to_string())),
            None => (request, Body::empty()),
        };
        self.api.router().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    async fn json(&self, who: &str, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let response = self.response(who, method, uri, body).await;
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn channel(&self, name: &str) -> String {
        let (status, page) = self.json("owner", Method::GET, "/api/v1/live/channels", None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let found = page["items"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap();
        found["id"].as_str().unwrap().to_owned()
    }

    async fn watch(&self, who: &str, channel: &str, device: u128, take_over: Option<&Value>) -> (StatusCode, Value) {
        let mut body = json!({
            "device": Uuid::from_u128(device),
            "profile": {
                "containers": ["ts", "mp4"],
                "video": [{ "codec": "h264" }],
                "audio_decode": ["aac"],
            },
        });
        if let Some(connection) = take_over {
            body["take_over"] = connection.clone();
        }
        self.json(who, Method::POST, &format!("/api/v1/live/channels/{channel}/watch"), Some(body)).await
    }

    /// Limits `profiles` to the group `name`.
    async fn see_only(&self, name: &str, profiles: &[Uuid]) {
        let (_, groups) = self.json("owner", Method::GET, "/api/v1/live/groups", None).await;
        let group = groups["items"].as_array().unwrap().iter().find(|g| g["name"] == name).unwrap()["id"].clone();
        let limits = limits::ProfileLimits::new(Context::system(), self.db.clone());
        for profile in profiles {
            let only = limits::Limits {
                live_groups: Some(vec![group.as_str().unwrap().parse().unwrap()]),
                ..limits::Limits::default()
            };
            limits.set(*profile, only).await.unwrap();
        }
    }

    /// A read of `stream`, its first bytes come.
    async fn read(&self, stream: &str) -> Body {
        let response = self.response("nobody", Method::GET, stream, None).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body();
        assert!(body.frame().await.unwrap().unwrap().is_data());
        body
    }

    /// Whether `who`'s session is read: a raw stream's is `playing` while
    /// any of its reads is open, and `paused` once none is.
    async fn read_now(&self, who: &str, session: &Value) -> bool {
        let uri = format!("/api/v1/live/sessions/{}", session.as_str().unwrap());
        let (status, state) = self.json(who, Method::GET, &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{state}");
        state["state"] == "playing"
    }

    async fn report(&self, who: &str, session: &Value) -> (StatusCode, Value) {
        let uri = format!("/api/v1/live/sessions/{}/report", session.as_str().unwrap());
        self.json(who, Method::POST, &uri, Some(json!({ "state": "playing" }))).await
    }
}

#[tokio::test]
async fn a_channel_is_watched_read_reported_and_stopped() {
    let s = server().await;
    let news = s.channel("News 24").await;
    let (status, watching) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{watching}");
    assert_eq!(watching["delivery"], "ts");
    assert_eq!(watching["state"]["channel"]["name"], "News 24");
    let text = watching.to_string();
    assert!(!text.contains("secret-token") && !text.contains(&s.base), "the provider's address: {text}");

    // The raw stream, from its last keyframe, the tables first.
    let stream = watching["stream"].as_str().unwrap();
    assert!(stream.starts_with("/api/v1/live/streams/") && stream.ends_with("/stream.ts"));
    let response = s.response("nobody", Method::GET, stream, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "video/mp2t");
    let mut body = response.into_body();
    let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(ts::packet_pid(&first[..188]), 0, "the PAT first");
    drop(body);
    assert_eq!(
        s.json("nobody", Method::GET, "/api/v1/live/streams/nothex/stream.ts", None).await.0,
        StatusCode::NOT_FOUND
    );

    // Reported, its state read; another profile's isn't there.
    let session = &watching["session"];
    let (status, state) = s.report("sam", session).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["state"], "playing");
    let uri = format!("/api/v1/live/sessions/{}", session.as_str().unwrap());
    assert_eq!(s.json("sam", Method::GET, &uri, None).await.0, StatusCode::OK);
    assert_eq!(s.json("kid", Method::GET, &uri, None).await.0, StatusCode::NOT_FOUND);

    // A raw stream, with no transcoder: nothing smaller to give, and only
    // to its own profile.
    let smaller = format!("{uri}/smaller");
    let (status, answer) = s.json("sam", Method::POST, &smaller, None).await;
    assert_eq!((status, answer), (StatusCode::OK, serde_json::json!({ "smaller": false })));
    assert_eq!(s.json("kid", Method::POST, &smaller, None).await.0, StatusCode::NOT_FOUND);

    // Recently watched has it (#276).
    let (_, recent) = s.json("sam", Method::GET, "/api/v1/live/channels?recent=true", None).await;
    assert_eq!(recent["items"][0]["name"], "News 24", "{recent}");
    // The home's Watched most counts it only once it has lasted a minute
    // (live's own tests move a clock on for that).
    s.tuning.count_plays().await;
    let (_, most) = s.json("owner", Method::GET, "/api/v1/live/channels?watched_most=true", None).await;
    assert_eq!(most["total"].as_i64(), Some(0), "{most}");

    // Stopped on purpose: its connection is let go at once; its player's
    // next report learns it ended.
    let (status, _) = s.json("sam", Method::DELETE, &format!("{uri}?on_purpose=true"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, ended) = s.report("sam", session).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(ended["details"]["reason"], "left");
    let (status, ended) = s.json("sam", Method::POST, &smaller, None).await;
    assert_eq!((status, &ended["details"]["reason"]), (StatusCode::GONE, &serde_json::json!("left")));
    let response = s.response("nobody", Method::GET, stream, None).await;
    assert_eq!(response.status(), StatusCode::GONE);
}

#[tokio::test]
async fn a_stream_read_twice_stays_watched_while_either_is_read() {
    let s = server().await;
    let news = s.channel("News 24").await;

    // As a TV's player starts: the stream opened twice, one read on, the
    // other let go; either may be the one kept.
    for keep_first in [true, false] {
        let (status, watching) = s.watch("sam", &news, 1, None).await;
        assert_eq!(status, StatusCode::CREATED, "{watching}");
        let (session, stream) = (&watching["session"], watching["stream"].as_str().unwrap());
        let (first, second) = (s.read(stream).await, s.read(stream).await);
        let (mut kept, other) = if keep_first { (first, second) } else { (second, first) };
        drop(other);
        assert!(s.read_now("sam", session).await, "keep_first: {keep_first}");
        assert!(kept.frame().await.unwrap().unwrap().is_data());
        drop(kept);
        assert!(!s.read_now("sam", session).await);
    }
}

#[tokio::test]
async fn a_raw_stream_ends_with_its_session() {
    let s = server().await;
    let news = s.channel("News 24").await;
    let (_, watching) = s.watch("sam", &news, 1, None).await;
    let mut reading = s.read(watching["stream"].as_str().unwrap()).await;

    // The device asks for the channel again: its new session takes the
    // tuner on, and what the old one read ends rather than play on
    // uncounted.
    let (status, again) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{again}");
    let mut new = s.read(again["stream"].as_str().unwrap()).await;
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = reading.frame().await {
            frame.unwrap();
        }
    });
    assert!(ended.await.is_ok(), "the replaced session's stream ended");
    assert!(new.frame().await.unwrap().unwrap().is_data(), "the new one plays on");
}

#[tokio::test]
async fn a_channel_a_device_cant_play_with_no_transcoder_says_what_it_cant_play() {
    let s = server().await;
    let news = s.channel("News 24").await;
    let (status, watching) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{watching}");
    // Once the channel's tables have come, a device that plays its picture
    // but not its AAC is told so.
    let body = json!({
        "device": Uuid::from_u128(2),
        "profile": { "containers": ["ts"], "video": [{ "codec": "h264" }], "audio_decode": ["ac3"] },
    });
    let uri = format!("/api/v1/live/channels/{news}/watch");
    let mut answer = Value::Null;
    for _ in 0..200 {
        let (status, said) = s.json("sam", Method::POST, &uri, Some(body.clone())).await;
        answer = said;
        if status == StatusCode::UNPROCESSABLE_ENTITY && answer["details"]["audio"] == "aac" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(answer["code"], "not_playable", "{answer}");
    assert_eq!(answer["details"], json!({ "video": null, "audio": "aac" }));
    assert_eq!(
        answer["message"],
        "This device can't play the channel's AAC sound, and there's no transcoder to convert it."
    );
}

#[tokio::test]
async fn a_channel_with_no_feed_playing_is_said_to_be_offline() {
    let s = server().await;
    let news = s.channel("News 24").await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM live_feeds WHERE channel_id = ?1")
        .bind(news.parse::<Uuid>().unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (status, refused) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert_eq!(refused["code"], "unavailable");
    assert_eq!(refused["details"]["reason"], "offline", "told from the server having no Live TV: {refused}");
}

#[tokio::test]
async fn a_profile_watches_only_the_channels_it_sees() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    s.see_only("Kids", &[KID.profile]).await;
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    let no_tv = limits::Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..limits::Limits::default() };
    limits.set(GRAN.profile, no_tv).await.unwrap();

    assert_eq!(s.watch("kid", &news, 2, None).await.0, StatusCode::NOT_FOUND, "outside its groups");
    assert_eq!(s.watch("gran", &cbeebies, 3, None).await.0, StatusCode::FORBIDDEN, "no Live TV");
    let (status, watching) = s.watch("kid", &cbeebies, 2, None).await;
    assert_eq!(status, StatusCode::CREATED, "{watching}");
}

#[tokio::test]
async fn no_connection_free_says_what_holds_it_and_an_administrator_takes_it_over() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    let (status, sams) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{sams}");

    // Kid's of the same account: it's theirs to take, and they see who.
    let (status, full) = s.watch("kid", &cbeebies, 2, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{full}");
    assert_eq!(full["code"], "no_connection_free");
    let held = &full["details"]["connections"][0];
    assert_eq!(held["channel"]["name"], "News 24");
    assert_eq!(held["provider"], "IPTV");
    assert_eq!(held["viewers"][0]["name"], "Sam");
    assert_eq!(held["yours"], true);
    assert_eq!(held["can_take_over"], true);

    // The owner sees it too, and takes it over.
    let (status, full) = s.watch("owner", &cbeebies, 3, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let held = &full["details"]["connections"][0];
    assert_eq!(held["can_take_over"], true);
    let (status, taken) = s.watch("owner", &cbeebies, 3, Some(&held["connection"])).await;
    assert_eq!(status, StatusCode::CREATED, "{taken}");

    // Sam learns who took it.
    let (status, ended) = s.report("sam", &sams["session"]).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(ended["details"]["reason"], "taken_over");
    assert_eq!(ended["details"]["by"], "Owner");
    assert_eq!(ended["details"]["channel"], "CBeebies");
    // And whose connections were all in use: the taken-over card's line.
    assert_eq!((&ended["details"]["provider"], &ended["details"]["provider_limit"]), (&json!("IPTV"), &json!(1)));

    // A member can't take an administrator's, nor see who holds it.
    let (status, full) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let held = &full["details"]["connections"][0];
    assert_eq!(held["viewers"][0]["name"], Value::Null);
    assert_eq!(held["people"], 1);
    assert_eq!(held["can_take_over"], false);
    let (status, refused) = s.watch("sam", &news, 1, Some(&held["connection"])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
}

/// Someone whose channel is still starting holds its connection too: said
/// so, by name only to whoever may see it, and told why it didn't start.
#[tokio::test]
async fn a_channel_still_starting_is_said_so_and_taken_over_by_an_administrator() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    s.see_only("News", &[SAM.profile]).await;
    s.held.store(true, Ordering::SeqCst);
    let taking = async {
        s.until_held("News 24", true).await;
        let (status, full) = s.watch("owner", &cbeebies, 2, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{full}");
        let held = &full["details"]["connections"][0];
        assert_eq!((&held["viewers"][0]["name"], &held["viewers"][0]["starting"]), (&json!("Sam"), &json!(true)));
        assert_eq!((&held["people"], &held["can_take_over"]), (&json!(1), &json!(true)));
        let (taken, ()) = tokio::join!(s.watch("owner", &cbeebies, 2, Some(&held["connection"])), async {
            s.until_held("News 24", false).await;
            s.held.store(false, Ordering::SeqCst);
        });
        assert_eq!(taken.0, StatusCode::CREATED, "{}", taken.1);
    };
    let ((status, ended), ()) = tokio::join!(s.watch("sam", &news, 1, None), taking);
    assert_eq!(status, StatusCode::GONE, "{ended}");
    assert_eq!((&ended["details"]["reason"], &ended["details"]["by"]), (&json!("taken_over"), &json!("Owner")));
    // Sam's profile doesn't see the channel it went to: it isn't named.
    assert_eq!(ended["message"], "Owner took over this connection.");
    assert_eq!(ended["details"]["channel"], Value::Null);
}

#[tokio::test]
async fn an_administrators_channel_still_starting_names_nobody_to_a_member() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    s.held.store(true, Ordering::SeqCst);
    let asking = async {
        s.until_held("News 24", true).await;
        let (status, full) = s.watch("kid", &cbeebies, 2, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{full}");
        let held = &full["details"]["connections"][0];
        assert_eq!(held["viewers"][0], json!({ "name": null, "device": null, "small": false, "starting": true }));
        assert_eq!((&held["people"], &held["can_take_over"]), (&json!(1), &json!(false)));
        s.held.store(false, Ordering::SeqCst);
    };
    let ((status, started), ()) = tokio::join!(s.watch("owner", &news, 1, None), asking);
    assert_eq!(status, StatusCode::CREATED, "{started}");
}

/// A channel outside the caller's groups isn't named, nor told apart: the
/// connection is there, without it.
#[tokio::test]
async fn no_connection_free_names_no_channel_the_caller_cant_see() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    s.see_only("Kids", &[SAM.profile, KID.profile]).await;
    let (status, owners) = s.watch("owner", &news, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{owners}");

    let (status, full) = s.watch("sam", &cbeebies, 2, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{full}");
    let held = &full["details"]["connections"][0];
    assert_eq!(held["channel"], Value::Null);
    assert_eq!((&held["provider"], &held["people"]), (&json!("IPTV"), &json!(1)));
    let said = full.to_string();
    assert!(!said.contains("News 24") && !said.contains(&news), "the channel is told: {said}");

    // An administrator sees every channel, whatever their own groups are.
    s.see_only("Kids", &[OWNER.profile]).await;
    assert_eq!(s.report("owner", &owners["session"]).await.0, StatusCode::OK);
    let (status, full) = s.watch("owner", &cbeebies, 3, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{full}");
    assert_eq!(full["details"]["connections"][0]["channel"]["name"], "News 24");
}

/// What's said as a channel ends goes by the channels the profile sees.
#[tokio::test]
async fn a_channel_that_ends_for_another_names_it_only_where_its_profile_sees_it() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    s.see_only("Kids", &[SAM.profile]).await;
    let (status, sams) = s.watch("sam", &cbeebies, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{sams}");
    let (_, full) = s.watch("owner", &news, 2, None).await;
    let connection = &full["details"]["connections"][0]["connection"];
    assert_eq!(s.watch("owner", &news, 2, Some(connection)).await.0, StatusCode::CREATED);

    // By whom, and whose connections ran out, as ever.
    let (status, ended) = s.report("sam", &sams["session"]).await;
    assert_eq!(status, StatusCode::GONE);
    let details = &ended["details"];
    assert_eq!((&details["reason"], &details["by"]), (&json!("taken_over"), &json!("Owner")), "{ended}");
    assert_eq!((&details["provider"], &details["provider_limit"]), (&json!("IPTV"), &json!(1)));
    assert_eq!(details.get("channel"), Some(&Value::Null));
    let (status, stream) = s.json("nobody", Method::GET, sams["stream"].as_str().unwrap(), None).await;
    assert_eq!(status, StatusCode::GONE, "{stream}");
    assert!(!ended.to_string().contains("News 24") && !stream.to_string().contains("News 24"));
}

/// What holds a connection is named as it is now, not as it was when the
/// watch started, to whoever may see it.
#[tokio::test]
async fn a_device_renamed_while_it_watches_holds_its_connection_by_its_new_name() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    let device = Uuid::from_u128(1);
    s.downloads.browser_connected(SAM.account, device, "Firefox on Mac").await.unwrap();
    let named = async |name: Option<&str>| {
        let name = playback::downloads::DeviceChange { name: Some(name.map(str::to_owned)), remove_watched: None };
        s.downloads.change_device(SAM.account, device, name).await.unwrap();
    };
    named(Some("Den")).await;
    assert_eq!(s.watch("sam", &news, 1, None).await.0, StatusCode::CREATED);
    let held_on = async |who| {
        let (status, full) = s.watch(who, &cbeebies, 2, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{full}");
        full["details"]["connections"][0]["viewers"][0]["device"].clone()
    };
    assert_eq!(held_on("kid").await, "Den");
    named(Some("Studio")).await;
    assert_eq!((held_on("kid").await, held_on("owner").await), (json!("Studio"), json!("Studio")));
    named(None).await;
    assert_eq!(held_on("kid").await, Value::Null, "worded as a browser not named");
}

#[tokio::test]
async fn a_channel_counts_against_the_profiles_streams() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    limits.set(SAM.profile, limits::Limits { streams: 1, ..limits::Limits::default() }).await.unwrap();
    let (status, watching) = s.watch("sam", &news, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{watching}");

    // A second channel elsewhere is a second stream: refused, as a play is.
    let (status, refused) = s.watch("sam", &cbeebies, 2, None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{refused}");
    assert_eq!(refused["code"], "limit_reached");
    assert_eq!(refused["details"]["limit"], "streams");
    assert_eq!(refused["details"]["sessions"], json!([watching["session"]]));
    // On the same device it takes the first one's place.
    let (status, changed) = s.watch("sam", &cbeebies, 1, None).await;
    assert_eq!(status, StatusCode::CREATED, "{changed}");
}

#[tokio::test]
async fn a_channel_no_longer_in_the_profiles_groups_ends_though_its_player_never_reports() {
    let s = server().await;
    let cbeebies = s.channel("CBeebies").await;
    let (status, watching) = s.watch("kid", &cbeebies, 2, None).await;
    assert_eq!(status, StatusCode::CREATED, "{watching}");
    assert_eq!(s.tuning.end_revoked().await, 0, "it may watch it");

    s.see_only("News", &[KID.profile]).await;
    assert_eq!(s.tuning.end_revoked().await, 1);
    let (status, ended) = s.report("kid", &watching["session"]).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(ended["details"]["reason"], "not_allowed");
}

#[tokio::test]
async fn a_report_says_the_small_player_and_administrators_see_who_holds_each_connection() {
    let s = server().await;
    let (cbeebies, news) = (s.channel("CBeebies").await, s.channel("News 24").await);
    let (_, sams) = s.watch("sam", &news, 1, None).await;
    let small = || async {
        let (status, full) = s.watch("kid", &cbeebies, 2, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{full}");
        full["details"]["connections"][0]["viewers"][0]["small"].clone()
    };
    assert_eq!(small().await, false);
    let uri = format!("/api/v1/live/sessions/{}/report", sams["session"].as_str().unwrap());
    let (status, _) = s.json("sam", Method::POST, &uri, Some(json!({ "state": "playing", "small": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(small().await, true, "said after it started");
    s.report("sam", &sams["session"]).await;
    assert_eq!(small().await, true, "left out, it stays");

    let (status, providers) = s.json("owner", Method::GET, "/api/v1/live/providers", None).await;
    assert_eq!(status, StatusCode::OK, "{providers}");
    let provider = &providers["items"][0];
    assert_eq!(provider["connection_limit"], 1);
    assert_eq!(provider["own_limit"], Value::Null, "an M3U playlist says none");
    assert_eq!(provider["in_use"], json!([{ "channel": "News 24", "holder": "viewers", "viewers": ["Sam"] }]));
    let id = provider["id"].as_str().unwrap();
    let uri = format!("/api/v1/live/providers/{id}");
    let (status, changed) = s.json("owner", Method::PATCH, &uri, Some(json!({ "reserve": 0 }))).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["in_use"][0]["viewers"], json!(["Sam"]), "a change answers it too");

    // Each may be changed alone, over someone else's change of the other: the reserve stays under the limit.
    for (change, limit, reserve) in [
        (json!({ "connection_limit": 6, "reserve": 4 }), json!(6), 4),
        (json!({ "connection_limit": 3 }), json!(3), 2),
        (json!({ "reserve": 5 }), json!(3), 2),
        (json!({ "refresh_hours": 12 }), json!(3), 2),
        (json!({ "connection_limit": 0, "reserve": 5 }), Value::Null, 5),
    ] {
        let (status, changed) = s.json("owner", Method::PATCH, &uri, Some(change.clone())).await;
        assert_eq!(status, StatusCode::OK, "{changed}");
        assert_eq!((&changed["connection_limit"], &changed["reserve"]), (&limit, &json!(reserve)), "{change}");
    }
}
