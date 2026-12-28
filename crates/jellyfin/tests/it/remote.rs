//! Sessions and remote control as Moonfin and Swiftfin use them: an app's
//! socket and its keep-alives, closing when the sign-in ends; an app as a
//! target the web client controls; an app controlling the account's other
//! sessions; and never another account's.

#![allow(clippy::unwrap_used)]

mod recovery;

use crate::discovery::run;
use crate::shapes;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, SESSION_COOKIE, SessionAuth};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Context, ManualClock, SeededRandom};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const MOONFIN: &str = r#"MediaBrowser Client="Moonfin", Device="Pixel", DeviceId="pixel-1", Version="1.0""#;
const SWIFTFIN: &str = r#"MediaBrowser Client="Swiftfin iOS", Device="iPhone", DeviceId="iphone-1", Version="1.3""#;
const TICKS_PER_MS: i64 = 10_000;

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    router: Router,
    hub: api::Hub,
    address: SocketAddr,
    jellyfin: jellyfin::Jellyfin,
    accounts: accounts::Accounts,
    /// Sam's session cookie, in the web client.
    sam: String,
    /// Alex's, another account's.
    alex: String,
    work: Uuid,
    library: Uuid,
    db: db::Db,
    limits: limits::ProfileLimits,
    targets: targets::Targets,
    catalog: catalog::Catalog,
}

const FILM: &str = "Heat (1995).mp4";

/// A server with two accounts and one movie, whose app sockets check their
/// sign-in every second, serving on a port of its own.
async fn server() -> Server {
    server_checking_every(Duration::from_secs(1)).await
}

/// The server, its sockets checking their sign-ins every `check`.
async fn server_checking_every(check: Duration) -> Server {
    server_with(check, None, &[FILM]).await
}

/// The server, its sockets checking their sign-ins every `check`, and the
/// web client's players given `answer_within` to answer, if said, rather
/// than five seconds. Its movie's versions are `films`.
async fn server_with(check: Duration, answer_within: Option<Duration>, films: &[&str]) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let kept_db = db.clone();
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
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let code = accounts.setup_code().await.unwrap().unwrap();
    let signed_in = accounts.setup(&code, "sam", PASSWORD, None, &device).await.unwrap();
    let sam = format!("{SESSION_COOKIE}={}", signed_in.token.expose());
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    for (n, name) in (7u8..).zip(films) {
        let film = media.path().join(name);
        std::fs::create_dir_all(film.parent().unwrap()).unwrap();
        std::fs::write(&film, vec![n; 4096]).unwrap();
        let file = std::fs::File::options().write(true).open(&film).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    }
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
        duration_ms: Some(6_000_000),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                channels: Some(2),
                language: Some("eng".into()),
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
    catalog.recount_copy_durations(None).await.unwrap();
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let playback_changes = playback.changes();
    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let api = Api::new(
        context.clone(),
        db.clone(),
        accounts.clone(),
        catalog.clone(),
        connections,
        jobs,
        Arc::new(SessionAuth::new(accounts.clone())),
    )
    .with_playback(playback.clone())
    .with_session_check(check);
    // Apps' devices are among the account's (playback.md#an-accounts-devices).
    let downloads = playback::Downloads::new(playback.clone(), dir.path().join("conversions"));
    let api = api.with_downloads(downloads.clone());
    let api = match answer_within {
        Some(within) => api.with_answer_window(within),
        None => api,
    };
    let kept_catalog = catalog.clone();
    let targets = api.targets().clone();
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog,
        playback,
        None,
        limits::Seer::new(profile_limits.clone(), Arc::new(accounts.clone())),
        &[5; 32],
        api.server_language(),
    )
    .with_targets(targets.clone())
    .with_downloads(downloads)
    .with_session_check(check);
    // Stops from Activity reach the apps playing (web.md#activity).
    tokio::spawn(jellyfin.clone().tell_stops(playback_changes));
    let api = api.with_front(Arc::new({
        let jellyfin = jellyfin.clone();
        move |router| jellyfin.in_front_of(router)
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(api.serve(listener));
    let mut server = Server {
        _dir: dir,
        _media: media,
        clock,
        router: api.router(),
        hub: api.hub().clone(),
        address,
        jellyfin,
        accounts,
        sam,
        alex: String::new(),
        work,
        library: library.library.id,
        db: kept_db,
        limits: profile_limits,
        targets,
        catalog: kept_catalog,
    };
    server.alex = server.join("alex").await;
    server
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

impl Server {
    /// Sam's web client on `device` plays the movie: its session.
    async fn plays(&self, device: Uuid) -> String {
        let profile = json!({
            "containers": ["mp4"], "video": [{ "codec": "h264" }], "audio_decode": ["aac"],
            "hls": { "segments": ["ts", "fmp4"], "variants": true }, "seamless_switch": false,
        });
        let body = json!({ "work": self.work, "device": device, "profile": profile });
        let headers = [("cookie", self.sam.as_str()), ("x-requested-with", "web")];
        let played = self.send(Method::POST, "/api/v1/play", Some(body), &headers).await;
        assert_eq!(played.status(), StatusCode::OK);
        json(played).await["session"].as_str().unwrap().to_owned()
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>, headers: &[(&str, &str)]) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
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
        self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// Another movie library, with nothing in it.
    async fn second_library(&self) -> Uuid {
        let connection: Uuid =
            sqlx::query_scalar("SELECT connection_id FROM locations").fetch_one(self.db.read()).await.unwrap();
        let root = self._media.path().join("more");
        std::fs::create_dir_all(&root).unwrap();
        let new = NewLibrary {
            name: "More".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: root.to_str().unwrap().to_owned() }],
        };
        self.catalog.add_library(new).await.unwrap().library.id
    }

    /// Someone joins by Sam's invitation: their session cookie.
    async fn join(&self, name: &str) -> String {
        let web = [("cookie", self.sam.as_str()), ("x-requested-with", "web")];
        let made =
            self.send(Method::POST, "/api/v1/invitations", Some(json!({ "role": "member", "note": name })), &web).await;
        assert_eq!(made.status(), StatusCode::CREATED);
        let code = json(made).await["code"].as_str().unwrap().to_owned();
        let body = json!({ "code": code, "name": name, "password": PASSWORD });
        let accepted = self
            .send(Method::POST, "/api/v1/auth/invitations/accept", Some(body), &[("x-requested-with", "web")])
            .await;
        assert_eq!(accepted.status(), StatusCode::OK);
        let cookie = accepted.headers().get("set-cookie").unwrap().to_str().unwrap();
        cookie.split(';').next().unwrap().to_owned()
    }

    /// Signs `name` in from the app `app` says it is: its token, and its
    /// user's id.
    async fn sign_in(&self, app: &str, name: &str) -> (String, String) {
        let body = json!({ "Username": name, "Pw": PASSWORD });
        let answer = self.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", app)]).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json(answer).await;
        (answer["AccessToken"].as_str().unwrap().to_owned(), answer["User"]["Id"].as_str().unwrap().to_owned())
    }

    /// A request from the app `app` says it is, with `token`.
    async fn app(&self, app: &str, token: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let authorization = format!(r#"{app}, Token="{token}""#);
        self.send(method, uri, body, &[("authorization", &authorization)]).await
    }

    fn id(&self) -> String {
        self.work.simple().to_string()
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// An app's socket, as Moonfin opens it: the token in the query alone.
async fn app_socket(s: &Server, token: &str) -> Socket {
    let request = format!("ws://{}/socket?ApiKey={token}", s.address).into_client_request().unwrap();
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// The web client's remote socket, signed in with `cookie`.
async fn web_socket(s: &Server, cookie: &str) -> Socket {
    let mut request = format!("ws://{}/api/v1/remote", s.address).into_client_request().unwrap();
    request.headers_mut().insert("cookie", cookie.parse().unwrap());
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// The next message as JSON (5 s at most); `{"closed": code}` when the
/// socket closed.
async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap();
        match message {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
            Some(Ok(Message::Binary(bytes))) => return serde_json::from_slice(&bytes).unwrap(),
            Some(Ok(Message::Close(frame))) => return json!({ "closed": frame.map(|f| u16::from(f.code)) }),
            Some(Ok(_)) => {}
            None | Some(Err(_)) => return json!({ "closed": null }),
        }
    }
}

/// The next message an app is sent of type `kind`, past others.
async fn next_of(socket: &mut Socket, kind: &str) -> Value {
    loop {
        let message = next(socket).await;
        assert!(message.get("closed").is_none(), "closed waiting for {kind}: {message}");
        if message["MessageType"] == kind {
            return message;
        }
    }
}

/// The next message the web client is sent that `wanted`, past others.
async fn until(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Value {
    loop {
        let message = next(socket).await;
        assert!(message.get("closed").is_none(), "closed: {message}");
        if wanted(&message) {
            return message;
        }
    }
}

/// The target `id` as the web client is told of it next.
async fn target(socket: &mut Socket, id: &str) -> Value {
    let message = until(socket, |m| {
        m["type"] == "target" && m["target"]["id"] == id
            || m["type"] == "targets" && m["targets"].as_array().unwrap().iter().any(|t| t["id"] == id)
    })
    .await;
    if message["type"] == "target" {
        return message["target"].clone();
    }
    message["targets"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone()
}

async fn say(socket: &mut Socket, message: Value) {
    socket.send(Message::Text(message.to_string().into())).await.unwrap();
}

/// Moonfin's capabilities, as it sends them as its socket opens.
fn moonfin_capabilities() -> Value {
    json!({
        "PlayableMediaTypes": ["Audio", "Video"],
        "SupportsMediaControl": true,
        "SupportedCommands": [
            "DisplayMessage", "SetVolume", "Mute", "Unmute", "ToggleMute", "SetAudioStreamIndex",
            "SetSubtitleStreamIndex", "VolumeUp", "VolumeDown", "MoveUp", "Select", "Back",
        ],
    })
}

/// Swiftfin's, as query parameters, repeated.
const SWIFTFIN_CAPABILITIES: &str = "/Sessions/Capabilities?playableMediaTypes=Video&supportedCommands=DisplayContent\
    &supportedCommands=Play&supportedCommands=PlayMediaSource&supportedCommands=PlayState\
    &supportedCommands=PlayTrailers&supportedCommands=SetAudioStreamIndex\
    &supportedCommands=SetMaxStreamingBitrate&supportedCommands=SetSubtitleStreamIndex&supportsMediaControl=true";

/// An app's id as a target: as `GET /Sessions` lists it, in the web
/// client's form.
fn as_target(id: &str) -> String {
    Uuid::parse_str(id).unwrap().to_string()
}

/// Sam's Moonfin, signed in, its capabilities said and its socket open,
/// past its first message: its token, its socket, and its id as a target.
async fn moonfin(s: &Server) -> (String, Socket, String) {
    let (token, _) = s.sign_in(MOONFIN, "sam").await;
    let said = s.app(MOONFIN, &token, Method::POST, "/Sessions/Capabilities/Full", Some(moonfin_capabilities())).await;
    assert_eq!(said.status(), StatusCode::NO_CONTENT);
    let mut socket = app_socket(s, &token).await;
    let hello = next(&mut socket).await;
    assert_eq!(hello["MessageType"], "ForceKeepAlive");
    assert_eq!(hello["Data"], 60, "the keep-alive Jellyfin asks for");
    assert_eq!(hello["MessageId"].as_str().unwrap().len(), 32, "a Guid as Jellyfin writes it");
    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions?DeviceId=pixel-1", None).await).await;
    let id = sessions[0]["Id"].as_str().unwrap().to_owned();
    (token, socket, as_target(&id))
}

/// A Google Cast receiver plays with its app's token: what it plays isn't
/// the app's, whose pause and seek would reach the phone (#482).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cast_receivers_play_isnt_shown_as_its_apps() {
    let s = server().await;
    let (token, mut app, _) = moonfin(&s).await;
    let receiver = r#"MediaBrowser Client="Chromecast", Device="Living Room TV", DeviceId="cast-1", Version="3.0.0""#;
    let report = |ms: i64| json!({ "ItemId": s.id(), "PositionTicks": ms * TICKS_PER_MS, "IsPaused": false });
    let info = format!("/Items/{}/PlaybackInfo", s.id());
    let playing = async || {
        let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions?DeviceId=pixel-1", None).await).await;
        let plays = sessions[0]["NowPlayingItem"]["Id"] == s.id();
        let queued = sessions[0]["NowPlayingQueue"].as_array().is_some_and(|q| !q.is_empty());
        assert!(plays || !queued, "nor what the receiver's queue holds: {sessions}");
        plays
    };
    for (by, shown) in [(receiver, false), (MOONFIN, true)] {
        s.app(by, &token, Method::POST, &info, Some(json!({}))).await;
        for (uri, ms) in [("/Sessions/Playing", 0), ("/Sessions/Playing/Progress", 60_000)] {
            let taken = s.app(by, &token, Method::POST, uri, Some(report(ms))).await;
            assert_eq!(taken.status(), StatusCode::NO_CONTENT);
            assert_eq!(playing().await, shown, "{uri}");
        }
        // Its place is kept as any play's.
        assert_eq!(
            s.app(by, &token, Method::POST, "/Sessions/Playing/Stopped", Some(report(90_000))).await.status(),
            204
        );
        let item = json(s.app(MOONFIN, &token, Method::GET, &format!("/Items/{}", s.id()), None).await).await;
        assert_eq!(item["UserData"]["PlaybackPositionTicks"], 90_000 * TICKS_PER_MS, "{item}");
        assert!(!playing().await);
    }
    // One that hands over what it plays without saying it stopped plays
    // nothing once its receiver starts it, whatever report of its comes
    // late, until it starts something itself.
    let (start, progress) = ("/Sessions/Playing", "/Sessions/Playing/Progress");
    for (by, uri, ms, shown) in [
        (MOONFIN, start, 0, true),
        (receiver, start, 1_000, false),
        (MOONFIN, progress, 2_000, false),
        (receiver, progress, 3_000, false),
        (MOONFIN, start, 4_000, true),
    ] {
        s.app(by, &token, Method::POST, uri, Some(report(ms))).await;
        assert_eq!(playing().await, shown, "{uri} at {ms}");
    }
    let _ = app.close(None).await;
}

/// An app connected keeps its device's record, however long unseen, as
/// others' come past the most an account keeps.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connected_apps_device_never_makes_way_for_another() {
    let s = server().await;
    let first = s.heard("ipad-0").await;
    let mut socket = app_socket(&s, &first).await;
    next_of(&mut socket, "ForceKeepAlive").await;
    for n in 1..=playback::downloads::DEVICES_AT_MOST {
        s.heard(&format!("ipad-{n}")).await;
    }
    let kept = s.kept().await;
    assert_eq!(kept.len(), usize::try_from(playback::downloads::DEVICES_AT_MOST).unwrap());
    assert!(kept.iter().any(|id| id == "ipad-0"), "connected");
    assert!(!kept.iter().any(|id| id == "ipad-1"), "the longest unseen of the rest");
}

/// `device`'s app, as its header names it.
fn ipad(device: &str) -> String {
    format!(r#"MediaBrowser Client="Swiftfin", Device="iPad", DeviceId="{device}", Version="1.3""#)
}

impl Server {
    /// The app on `device` signs in, and asks something.
    async fn heard(&self, device: &str) -> String {
        // Each a moment after the last, all within a minute: past that, a
        // socket that says nothing is lost.
        self.clock.advance(Duration::from_millis(100));
        let (token, _) = self.sign_in(&ipad(device), "sam").await;
        self.asks(device, &token).await;
        token
    }

    async fn asks(&self, device: &str, token: &str) {
        let asked = self.app(&ipad(device), token, Method::GET, "/System/Info", None).await;
        assert_eq!(asked.status(), StatusCode::OK);
    }

    /// An app password for Sam's current profile.
    async fn app_password(&self) -> String {
        let main = self.accounts.session(self.sam.split_once('=').unwrap().1).await.unwrap().unwrap();
        self.accounts.make_app_password(&main, "Phone").await.unwrap().password.expose().to_owned()
    }

    /// The token of the app `client` as it signs in with sam's app `password`.
    async fn sign_in_with(&self, client: &str, password: &str) -> String {
        let body = json!({ "Username": "sam", "Pw": password });
        let answer =
            self.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", client)]).await;
        json(answer).await["AccessToken"].as_str().unwrap().to_owned()
    }

    /// The apps' devices recorded, by their own ids.
    async fn kept(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT app_device_id FROM account_devices WHERE app IS NOT NULL")
            .fetch_all(self.db.read())
            .await
            .unwrap()
    }

    async fn keeps(&self, device: &str) -> bool {
        self.kept().await.iter().any(|id| id == device)
    }

    /// Waits until `device` is recorded, 5 s at most: a socket opened
    /// records it beside its first messages.
    async fn until_kept(&self, device: &str) {
        let kept = async {
            while !self.keeps(device).await {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        assert!(tokio::time::timeout(Duration::from_secs(5), kept).await.is_ok(), "not recorded");
    }
}

/// An app whose device made way for another's is recorded again as it
/// connects, or signs in: not an hour after it was last heard from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_whose_device_made_way_is_recorded_again_as_it_connects_or_signs_in() {
    let s = server().await;
    let most = playback::downloads::DEVICES_AT_MOST;
    let first = s.heard("ipad-0").await;
    for n in 1..=most + 1 {
        s.heard(&format!("ipad-{n}")).await;
    }
    assert!(!s.keeps("ipad-0").await && !s.keeps("ipad-1").await, "the longest unseen two");
    // Not by asking alone, or more apps than are kept would each put
    // another out at every request.
    s.asks("ipad-0", &first).await;
    assert!(!s.keeps("ipad-0").await);

    let mut socket = app_socket(&s, &first).await;
    next_of(&mut socket, "ForceKeepAlive").await;
    s.until_kept("ipad-0").await;
    s.heard("ipad-1").await;
    assert!(s.keeps("ipad-0").await && s.keeps("ipad-1").await);
    assert_eq!(s.kept().await.len(), usize::try_from(most).unwrap());
}

/// So is one that signs in again with its app password, though its sign-in
/// goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_whose_device_made_way_is_recorded_again_as_it_signs_in_with_its_app_password() {
    let s = server().await;
    let password = s.app_password().await;
    let sign_in = async || {
        let token = s.sign_in_with(&ipad("ipad-0"), &password).await;
        s.asks("ipad-0", &token).await;
    };
    sign_in().await;
    for n in 1..=playback::downloads::DEVICES_AT_MOST {
        s.heard(&format!("ipad-{n}")).await;
    }
    assert!(!s.keeps("ipad-0").await);
    sign_in().await;
    assert!(s.keeps("ipad-0").await);
}

/// An app whose device there's no room for is tried again an hour on, or as
/// it connects: not at every request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_there_is_no_room_for_is_tried_again_hourly_or_as_it_connects() {
    let s = server().await;
    for n in 1..=playback::downloads::DEVICES_AT_MOST {
        s.heard(&format!("ipad-{n}")).await;
    }
    run(&s.db, "UPDATE account_devices SET chosen = 'Named'").await;
    let (connects, asks) = (s.heard("ipad-0").await, s.heard("ipad-00").await);
    assert!(!s.keeps("ipad-0").await && !s.keeps("ipad-00").await, "none makes way");
    run(&s.db, "DELETE FROM account_devices WHERE app_device_id IN ('ipad-1', 'ipad-2')").await;
    s.asks("ipad-0", &connects).await;
    s.asks("ipad-00", &asks).await;
    assert!(!s.keeps("ipad-0").await && !s.keeps("ipad-00").await, "not at every request");
    let _socket = app_socket(&s, &connects).await;
    s.until_kept("ipad-0").await;
    s.clock.advance(Duration::from_secs(60 * 60));
    s.asks("ipad-00", &asks).await;
    assert!(s.keeps("ipad-00").await);
}

/// A stop come late for a version the app left leaves the one it plays now
/// shown to remotes.
#[tokio::test]
async fn a_late_stop_of_another_version_leaves_what_plays() {
    let versions = ["Heat (1995)/Heat (1995) - 1080p.mp4", "Heat (1995)/Heat (1995) - 2160p.mp4"];
    let s = server_with(Duration::from_secs(1), None, &versions).await;
    let (token, _socket, id) = moonfin(&s).await;
    let mut web = web_socket(&s, &s.sam).await;
    target(&mut web, &id).await;
    let uri = format!("/Items/{}", s.id());
    let opened = json(s.app(MOONFIN, &token, Method::GET, &uri, None).await).await;
    let report = |version: usize| {
        let version = &opened["MediaSources"][version]["Id"];
        assert!(version.is_string(), "{opened}");
        json!({ "ItemId": s.id(), "MediaSourceId": version, "PositionTicks": 60_000 * TICKS_PER_MS, "IsPaused": false })
    };
    for version in [1, 0] {
        let asked = json!({ "MediaSourceId": opened["MediaSources"][version]["Id"] });
        s.app(MOONFIN, &token, Method::POST, &format!("{uri}/PlaybackInfo"), Some(asked)).await;
        s.clock.advance(Duration::from_secs(10));
        s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing", Some(report(version))).await;
    }
    until(&mut web, |m| m["type"] == "target" && m["target"]["state"]["playing"] == "playing").await;
    let playing = async || {
        let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions?DeviceId=pixel-1", None).await).await;
        sessions[0]["NowPlayingItem"]["Id"] == s.id()
    };
    s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing/Stopped", Some(report(1))).await;
    assert!(playing().await, "the other version goes on");
    s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing/Stopped", Some(report(0))).await;
    assert!(!playing().await);
}

#[tokio::test]
async fn an_apps_socket_keeps_alive_as_jellyfins_does() {
    let s = server().await;
    let (token, _) = s.sign_in(SWIFTFIN, "sam").await;
    // Swiftfin opens it with its header too, and sends binary frames.
    let mut request =
        format!("ws://{}/socket?ApiKey={token}&deviceId=iphone-1", s.address).into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("{SWIFTFIN}, Token=\"{token}\"").parse().unwrap());
    let mut socket = tokio_tungstenite::connect_async(request).await.unwrap().0;
    assert_eq!(next(&mut socket).await["MessageType"], "ForceKeepAlive");
    socket.send(Message::Binary(br#"{"MessageType":"KeepAlive"}"#.to_vec().into())).await.unwrap();
    let answer = next(&mut socket).await;
    assert_eq!(answer["MessageType"], "KeepAlive", "answered, as Swiftfin waits for");
    assert!(answer.get("Data").is_none());

    // The sessions feed Moonfin and Swiftfin ask for.
    say(&mut socket, json!({ "MessageType": "SessionsStart", "Data": "0,1500" })).await;
    let feed = next_of(&mut socket, "Sessions").await;
    assert!(feed["Data"].is_array());

    // Silent for 45 seconds, it's reminded; for 60, it's closed.
    s.clock.advance(Duration::from_secs(46));
    assert_eq!(next_of(&mut socket, "ForceKeepAlive").await["Data"], 60);
    s.clock.advance(Duration::from_secs(15));
    loop {
        let message = next(&mut socket).await;
        if let Some(code) = message.get("closed") {
            assert_eq!(code, 4408);
            break;
        }
    }

    let refused = format!("ws://{}/socket?ApiKey={}", s.address, "0".repeat(64)).into_client_request().unwrap();
    assert!(tokio_tungstenite::connect_async(refused).await.is_err(), "no socket for a token that isn't one");
}

#[tokio::test]
async fn a_close_the_app_sends_is_answered() {
    let s = server().await;
    let (_token, mut socket, _) = moonfin(&s).await;
    socket.close(None).await.unwrap();
    // The server's close comes in answer, then the connection's end.
    let mut answered = false;
    while let Some(message) = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap() {
        answered |= matches!(message.expect("closed cleanly"), Message::Close(_));
    }
    assert!(answered);
}

#[tokio::test]
async fn an_apps_socket_closes_when_its_sign_in_ends() {
    let s = server().await;
    let (token, mut socket, id) = moonfin(&s).await;
    let mut web = web_socket(&s, &s.sam).await;
    assert_eq!(target(&mut web, &id).await["kind"], "jellyfin_app");

    // Signing out in the app: no target at once, and the socket closes at
    // its next check.
    let out = s.app(MOONFIN, &token, Method::POST, "/Sessions/Logout", None).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    until(&mut web, |m| m["type"] == "target_gone" && m["id"] == id).await;
    loop {
        let message = next(&mut socket).await;
        if let Some(code) = message.get("closed") {
            assert_eq!(code, jellyfin::CLOSE_SIGNED_OUT);
            break;
        }
    }

    // A sign-in ended elsewhere (Settings → Devices) closes it too.
    let (token, mut socket, id) = moonfin(&s).await;
    assert_eq!(target(&mut web, &id).await["name"], "Pixel");
    let viewer = s.accounts.jellyfin_token(&token).await.unwrap().unwrap();
    s.accounts.end_jellyfin_token(viewer.id).await.unwrap();
    loop {
        let message = next(&mut socket).await;
        if let Some(code) = message.get("closed") {
            assert_eq!(code, jellyfin::CLOSE_SIGNED_OUT);
            break;
        }
    }
    until(&mut web, |m| m["type"] == "target_gone" && m["id"] == id).await;
}

#[tokio::test]
async fn an_app_ended_elsewhere_is_no_target_at_once() {
    // Sockets check their sign-ins only hourly here: what ends one is told.
    let s = server_checking_every(Duration::from_secs(3600)).await;
    let (_token, mut socket, id) = moonfin(&s).await;
    let mut web = web_socket(&s, &s.sam).await;
    assert_eq!(target(&mut web, &id).await["kind"], "jellyfin_app");
    let main = s.accounts.session(s.sam.split_once('=').unwrap().1).await.unwrap().unwrap();
    s.accounts.sign_out_everywhere(&main, main.account).await.unwrap();
    loop {
        let message = next(&mut socket).await;
        if let Some(code) = message.get("closed") {
            assert_eq!(code, jellyfin::CLOSE_SIGNED_OUT);
            break;
        }
    }
    until(&mut web, |m| m["type"] == "target_gone" && m["id"] == id).await;
}

#[tokio::test]
async fn an_app_that_signs_in_again_is_the_same_target_anew() {
    let s = server_checking_every(Duration::from_secs(3600)).await;
    let password = s.app_password().await;
    let starts = async || {
        let token = s.sign_in_with(MOONFIN, &password).await;
        s.app(MOONFIN, &token, Method::POST, "/Sessions/Capabilities/Full", Some(moonfin_capabilities())).await;
        let socket = app_socket(&s, &token).await;
        (token, socket)
    };
    let session = async |token: &str| {
        let sessions = json(s.app(MOONFIN, token, Method::GET, "/Sessions?DeviceId=pixel-1", None).await).await;
        sessions[0].clone()
    };
    let (token, mut before) = starts().await;
    s.app(MOONFIN, &token, Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(json!({}))).await;
    let report = json!({ "ItemId": s.id(), "MediaSourceId": s.id(), "PositionTicks": 0, "IsPaused": false });
    s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing", Some(report)).await;
    let first = session(&token).await;
    assert_eq!(first["NowPlayingItem"]["Id"], s.id(), "{first}");

    // Killed as it played, it starts again and signs in. The socket of the
    // token before closes, which leaves it the target it is by its new one.
    let (token, _socket) = starts().await;
    loop {
        let message = next(&mut before).await;
        if let Some(code) = message.get("closed") {
            assert_eq!(code, jellyfin::CLOSE_SIGNED_OUT);
            break;
        }
    }
    let again = session(&token).await;
    assert_eq!(again["Id"], first["Id"]);
    assert!(again["NowPlayingItem"].is_null(), "it plays nothing yet: {again}");
    let mut web = web_socket(&s, &s.sam).await;
    assert_eq!(target(&mut web, &as_target(again["Id"].as_str().unwrap())).await["name"], "Pixel");
}

#[tokio::test]
async fn what_an_app_can_do_is_kept_with_its_sign_in() {
    let s = server().await;
    let (token, _socket, _id) = moonfin(&s).await;
    let kept = s.accounts.jellyfin_token(&token).await.unwrap().unwrap().capabilities.unwrap();
    let kept: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["media_control"], true);
    assert!(kept["commands"].as_array().unwrap().iter().any(|c| c == "SetVolume"), "{kept}");
}

#[tokio::test]
async fn the_web_client_controls_an_app_with_its_socket_open() {
    let s = server().await;
    let (token, mut moonfin, id) = moonfin(&s).await;
    let mut web = web_socket(&s, &s.sam).await;
    let listed = target(&mut web, &id).await;
    assert_eq!(listed["kind"], "jellyfin_app");
    assert_eq!(listed["name"], "Pixel", "its device's name");
    assert_eq!(listed["app"], "Moonfin 1.0");
    assert_eq!(listed["reachable"], true);
    assert_eq!(listed["can"], json!(["play", "pause", "seek", "next", "previous", "tracks", "stop", "volume"]));

    // Its state is its reports'.
    let report = json!({
        "ItemId": s.id(), "PositionTicks": 60_000 * TICKS_PER_MS, "IsPaused": false,
        "VolumeLevel": 80, "IsMuted": false, "AudioStreamIndex": 1, "SubtitleStreamIndex": -1,
    });
    let reported = s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing/Progress", Some(report)).await;
    assert_eq!(reported.status(), StatusCode::NO_CONTENT);
    let state = until(&mut web, |m| m["type"] == "target" && m["target"]["state"]["playing"] == "playing").await;
    let state = &state["target"]["state"];
    assert_eq!(state["title"], "Heat");
    assert_eq!(state["position_ms"], 60_000);
    assert_eq!(state["duration_ms"], 6_000_000);
    assert_eq!(state["volume"], json!({ "level": 80, "muted": false }));
    assert_eq!(state["audio"], 1);
    assert!(state.get("subtitles").is_none(), "none showing");
    assert_eq!(state["audio_tracks"][0]["id"], 1);

    // Commands go over its socket as Jellyfin's messages.
    let commands = [
        (json!({ "type": "pause" }), "Playstate", json!({ "Command": "Pause" })),
        (json!({ "type": "resume" }), "Playstate", json!({ "Command": "Unpause" })),
        (
            json!({ "type": "seek", "position_ms": 90_000 }),
            "Playstate",
            json!({ "Command": "Seek", "SeekPositionTicks": 90_000 * TICKS_PER_MS }),
        ),
        (json!({ "type": "next" }), "Playstate", json!({ "Command": "NextTrack" })),
        (json!({ "type": "previous" }), "Playstate", json!({ "Command": "PreviousTrack" })),
        (json!({ "type": "stop" }), "Playstate", json!({ "Command": "Stop" })),
        (
            json!({ "type": "volume", "level": 30 }),
            "GeneralCommand",
            json!({ "Name": "SetVolume", "Arguments": { "Volume": "30" } }),
        ),
        (json!({ "type": "volume", "muted": true }), "GeneralCommand", json!({ "Name": "Mute", "Arguments": {} })),
        (
            json!({ "type": "tracks", "subtitles": null }),
            "GeneralCommand",
            json!({ "Name": "SetSubtitleStreamIndex", "Arguments": { "Index": "-1" } }),
        ),
    ];
    let sam = s.accounts.jellyfin_token(&token).await.unwrap().unwrap().profile.simple().to_string();
    for (n, (command, kind, data)) in commands.into_iter().enumerate() {
        say(&mut web, json!({ "type": "command", "id": n, "target": id, "command": command })).await;
        let message = next_of(&mut moonfin, kind).await;
        for (key, value) in data.as_object().unwrap() {
            assert_eq!(&message["Data"][key], value, "{command}: {message}");
        }
        assert_eq!(message["Data"]["ControllingUserId"], sam.as_str());
        until(&mut web, |m| m["type"] == "done" && m["id"] == n).await;
    }
    // Both tracks: one message each.
    say(&mut web, json!({ "type": "command", "id": 50, "target": id, "command": { "type": "tracks", "audio": 1, "subtitles": 2 } }))
        .await;
    let audio = next_of(&mut moonfin, "GeneralCommand").await;
    assert_eq!(audio["Data"]["Name"], "SetAudioStreamIndex");
    assert_eq!(audio["Data"]["Arguments"]["Index"], "1");
    let subtitles = next_of(&mut moonfin, "GeneralCommand").await;
    assert_eq!(subtitles["Data"]["Arguments"], json!({ "Index": "2" }));

    // A stop report: nothing plays.
    let stopped = json!({ "ItemId": s.id(), "PositionTicks": 130_000 * TICKS_PER_MS });
    s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing/Stopped", Some(stopped)).await;
    until(&mut web, |m| m["type"] == "target" && m["target"]["id"] == id && m["target"]["state"]["playing"] == "idle")
        .await;

    // Play, from the profile's resume point: where it stopped.
    say(&mut web, json!({ "type": "command", "id": 60, "target": id, "command": { "type": "play", "work": s.work } }))
        .await;
    let play = next_of(&mut moonfin, "Play").await;
    assert_eq!(play["Data"]["ItemIds"], json!([s.id()]));
    assert_eq!(play["Data"]["PlayCommand"], "PlayNow");
    assert_eq!(play["Data"]["StartPositionTicks"], 130_000 * TICKS_PER_MS);
    until(&mut web, |m| m["type"] == "done" && m["id"] == 60).await;

    // Play from a playlist, Heat, Casino, Heat, Heat: the app's own queue
    // takes the playlist's titles after the place played, a title in it
    // twice sent twice, but not Casino, which has no copy to play.
    let profile = s.accounts.jellyfin_token(&token).await.unwrap().unwrap().profile;
    let (list, casino) = (Uuid::from_u128(600), Uuid::from_u128(601));
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         VALUES (?1, 'movie', ?1, 'en', 'Casino', 'casino', 'provider', 1)",
    )
    .bind(casino)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO library_works (library_id, work_id, root_id, kind) VALUES (?1, ?2, ?2, 'movie')")
        .bind(s.library)
        .bind(casino)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlists (id, profile_id, title, created, seq) VALUES (?1, ?2, 'Mine', 0, 0)")
        .bind(list)
        .bind(profile)
        .execute(&mut *tx)
        .await
        .unwrap();
    for (position, work) in [s.work, casino, s.work, s.work].into_iter().enumerate() {
        sqlx::query("INSERT INTO playlist_entries (id, playlist_id, work_id, position) VALUES (?1, ?2, ?3, ?4)")
            .bind(Uuid::from_u128(700 + position as u128))
            .bind(list)
            .bind(work)
            .bind(position as f64)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    for (n, at, after) in [(61, 0, 2), (62, 2, 1), (63, 3, 0)] {
        let from = json!({ "kind": "playlist", "id": list, "at": at });
        let command = json!({ "type": "play", "work": s.work, "start_ms": 0, "from": from });
        say(&mut web, json!({ "type": "command", "id": n, "target": id, "command": command })).await;
        let play = next_of(&mut moonfin, "Play").await;
        let ids = vec![s.id(); 1 + after];
        assert_eq!(play["Data"]["ItemIds"], json!(ids), "from place {at}");
        until(&mut web, |m| m["type"] == "done" && m["id"] == n).await;
    }

    // From a list shuffled: the titles that follow are sent as they come,
    // 100 at most; one that can't be queued is left out alone.
    for (n, then, after) in
        [(64, vec![s.work; 2], 2), (65, vec![s.work; 150], 100), (66, vec![Uuid::from_u128(77), s.work], 1)]
    {
        let command = json!({ "type": "play", "work": s.work, "start_ms": 0, "then": then });
        say(&mut web, json!({ "type": "command", "id": n, "target": id, "command": command })).await;
        let play = next_of(&mut moonfin, "Play").await;
        assert_eq!(play["Data"]["ItemIds"], json!(vec![s.id(); 1 + after]));
        until(&mut web, |m| m["type"] == "done" && m["id"] == n).await;
    }

    // Swiftfin takes no volume.
    let (swift, _) = s.sign_in(SWIFTFIN, "sam").await;
    assert_eq!(
        s.app(SWIFTFIN, &swift, Method::POST, SWIFTFIN_CAPABILITIES, None).await.status(),
        StatusCode::NO_CONTENT
    );
    let mut swiftfin = app_socket(&s, &swift).await;
    next(&mut swiftfin).await;
    let listed = until(&mut web, |m| m["type"] == "target" && m["target"]["app"] == "Swiftfin iOS 1.3").await;
    assert_eq!(listed["target"]["can"], json!(["play", "pause", "seek", "next", "previous", "tracks", "stop"]));

    // Its socket closed, it's no target.
    moonfin.close(None).await.unwrap();
    until(&mut web, |m| m["type"] == "target_gone" && m["id"] == id).await;
}

/// What plays in the web client moved to an app takes its queue with it, in
/// the app's own: Up next, then the list's titles after it. The browser has
/// none of it left to carry on (#482).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_moved_to_an_app_takes_its_queue() {
    let s = server().await;
    let (token, mut moonfin, id) = moonfin(&s).await;
    let mut web = web_socket(&s, &s.sam).await;
    target(&mut web, &id).await;
    let headers = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let browser = Uuid::from_u128(9);
    let left = async || {
        let session = s.plays(browser).await;
        let queue = format!("/api/v1/playback/{session}/queue");
        let added = s.send(Method::POST, &queue, Some(json!({ "works": [s.work, s.work], "at": "last" })), &headers);
        assert_eq!(added.await.status(), StatusCode::OK);
        let stopped = json!({ "position_ms": 60_000, "state": "stopped" });
        s.send(Method::POST, &format!("/api/v1/playback/{session}/report"), Some(stopped), &headers).await;
        session
    };
    let next_there = async || {
        let session = s.plays(browser).await;
        let queue = json(s.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None, &headers).await).await;
        queue["next"].as_array().unwrap().len()
    };
    let play = |n: u64, target: &str, from: &str| {
        let command = json!({ "type": "play", "work": s.work, "start_ms": 60_000, "queue_from": from });
        json!({ "type": "command", "id": n, "target": target, "command": command })
    };

    let session = left().await;
    // Not sent, it stays with the browser.
    say(&mut web, play(1, &Uuid::from_u128(404).to_string(), &session)).await;
    until(&mut web, |m| m["type"] == "error" && m["id"] == 1).await;
    assert_eq!(next_there().await, 2);

    // Sent, it's the browser's until the app plays it, or its cast receiver does. What it played before is no word of that.
    let receiver = r#"MediaBrowser Client="Chromecast", Device="Living Room TV", DeviceId="cast-1", Version="3.0.0""#;
    let began = [(2, 4, None), (3, 6, Some((MOONFIN, "/Playing/Progress"))), (4, 8, Some((MOONFIN, "/Playing")))];
    for (n, titles, began) in began.into_iter().chain([(5, 2, Some((receiver, "/Playing")))]) {
        let session = left().await;
        say(&mut web, play(n, &id, &session)).await;
        let sent = next_of(&mut moonfin, "Play").await;
        assert_eq!(sent["Data"]["ItemIds"], json!(vec![s.id(); 1 + titles]), "{sent}");
        until(&mut web, |m| m["type"] == "done" && m["id"] == n).await;
        let plays = began.is_some_and(|(_, report)| report == "/Playing");
        if let Some((by, said)) = began {
            let report = json!({ "ItemId": s.id(), "MediaSourceId": s.id(), "PositionTicks": 0, "IsPaused": false });
            s.app(by, &token, Method::POST, &format!("/Sessions{said}"), Some(report)).await;
        }
        assert_eq!(next_there().await, if plays { 0 } else { titles }, "gone from the browser once the app plays");
    }
}

#[tokio::test]
async fn an_app_stays_a_target_through_what_it_says_again() {
    let s = server().await;
    let (token, mut first, id) = moonfin(&s).await;
    let hex = Uuid::parse_str(&id).unwrap().simple().to_string();
    let mut web = web_socket(&s, &s.sam).await;
    target(&mut web, &id).await;
    let pause = |n: u64| json!({ "type": "command", "id": n, "target": id, "command": { "type": "pause" } });

    // Its capabilities said again, as Moonfin does each time it connects,
    // now without volume: still a target, as it now is, commands still
    // reaching it.
    let mut less = moonfin_capabilities();
    less["SupportedCommands"] = json!(["SetAudioStreamIndex", "SetSubtitleStreamIndex"]);
    let said = s.app(MOONFIN, &token, Method::POST, "/Sessions/Capabilities/Full", Some(less)).await;
    assert_eq!(said.status(), StatusCode::NO_CONTENT);
    let changed = target(&mut web, &id).await;
    assert_eq!(changed["can"], json!(["play", "pause", "seek", "next", "previous", "tracks", "stop"]));
    say(&mut web, pause(1)).await;
    next_of(&mut first, "Playstate").await;
    until(&mut web, |m| m["type"] == "done" && m["id"] == 1).await;

    // A second socket of its; the first closed, commands go to the second.
    let mut second = app_socket(&s, &token).await;
    next(&mut second).await;
    first.close(None).await.unwrap();
    // Sent again until the server has seen the first close: those sent
    // before went to the first.
    let mut reached = false;
    for n in 2..40 {
        say(&mut web, pause(n)).await;
        until(&mut web, |m| m["type"] == "done" && m["id"] == n).await;
        if let Ok(message) = tokio::time::timeout(Duration::from_millis(100), next_of(&mut second, "Playstate")).await {
            assert_eq!(message["Data"]["Command"], "Pause");
            reached = true;
            break;
        }
    }
    assert!(reached, "the second socket was never sent the command");

    // A stop for another title, which came late, leaves what plays.
    let progress = json!({ "ItemId": s.id(), "PositionTicks": 60_000 * TICKS_PER_MS, "IsPaused": false });
    s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing", Some(progress)).await;
    until(&mut web, |m| m["type"] == "target" && m["target"]["state"]["playing"] == "playing").await;
    let other = json!({ "ItemId": "0123456789abcdef0123456789abcdef", "PositionTicks": 0 });
    s.app(MOONFIN, &token, Method::POST, "/Sessions/Playing/Stopped", Some(other)).await;
    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions?DeviceId=pixel-1", None).await).await;
    assert_eq!(sessions[0]["NowPlayingItem"]["Id"], s.id(), "{sessions}");

    // Swiftfin, its socket not open: listed to itself, as Jellyfin lists
    // an app's own session, under the id its sign-in gave; no target.
    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let answer = s.send(Method::POST, "/Users/AuthenticateByName", Some(body), &[("authorization", SWIFTFIN)]).await;
    let answer = json(answer).await;
    let swift = answer["AccessToken"].as_str().unwrap().to_owned();
    let own = json(s.app(SWIFTFIN, &swift, Method::GET, "/Sessions?DeviceId=iphone-1", None).await).await;
    assert_eq!(own.as_array().unwrap().len(), 1, "before it said what it can do: {own}");
    assert_eq!(own[0]["Id"], answer["SessionInfo"]["Id"]);
    s.app(SWIFTFIN, &swift, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    let own = json(s.app(SWIFTFIN, &swift, Method::GET, "/Sessions?DeviceId=iphone-1", None).await).await;
    assert_eq!(own.as_array().unwrap().len(), 1, "{own}");
    assert_eq!(own[0]["Id"], answer["SessionInfo"]["Id"], "the id its sign-in gave");
    assert_eq!(own[0]["SupportsRemoteControl"], false);
    let controllable = format!("/Sessions?ControllableByUserId={}", answer["User"]["Id"].as_str().unwrap());
    let listed = json(s.app(SWIFTFIN, &swift, Method::GET, &controllable, None).await).await;
    assert!(listed.as_array().unwrap().iter().all(|l| l["Id"] != own[0]["Id"]), "{listed}");
    assert!(listed.as_array().unwrap().iter().any(|l| l["Id"] == hex.as_str()), "Moonfin: {listed}");

    // What Swiftfin didn't say it takes isn't sent it.
    let mut swiftfin = app_socket(&s, &swift).await;
    next(&mut swiftfin).await;
    let swift_id = json(s.app(SWIFTFIN, &swift, Method::GET, "/Sessions?DeviceId=iphone-1", None).await).await[0]["Id"]
        .as_str()
        .unwrap()
        .to_owned();
    let message = json!({ "Header": "Hi", "Text": "there" });
    let shown = s.app(MOONFIN, &token, Method::POST, &format!("/Sessions/{swift_id}/Message"), Some(message)).await;
    assert_eq!(shown.status(), StatusCode::BAD_REQUEST);
    let muted = s.app(MOONFIN, &token, Method::POST, &format!("/Sessions/{swift_id}/Command/Mute"), None).await;
    assert_eq!(muted.status(), StatusCode::BAD_REQUEST);
}

/// A cast device, idle: the household's, reached by `owner`'s account,
/// which cast to it, and no profile's until it plays.
struct CastDevice {
    owner: Uuid,
    /// The playback session it plays once it's sent a title, and whether it
    /// was.
    session: Option<Uuid>,
    sent: AtomicBool,
}

impl targets::Target for CastDevice {
    fn describe(&self) -> targets::Description {
        targets::Description {
            name: "Living Room TV".into(),
            kind: targets::TargetKind::GoogleCast,
            can: vec![targets::Capability::Play, targets::Capability::Pause, targets::Capability::Stop],
            profile: None,
            device: None,
            browser: None,
            system: None,
            app: None,
            on_tv: false,
        }
    }
    fn state(&self) -> targets::TargetState {
        targets::TargetState::default()
    }
    fn reach(&self, who: &targets::Who) -> targets::Reach {
        if who.account == self.owner { targets::Reach::Yes } else { targets::Reach::Never }
    }
    fn session(&self) -> Option<Uuid> {
        self.session.filter(|_| self.sent.load(Ordering::SeqCst))
    }
    fn send(&self, _: targets::Command, _: targets::Who) -> targets::Sent<'_> {
        self.sent.store(true, Ordering::SeqCst);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A cast device the profile's commands reach is listed with the reader as
/// its user, as Jellyfin's apps show who plays on a session; another
/// account sees none of it.
#[tokio::test]
async fn a_reachable_cast_device_is_listed_as_the_readers() {
    let s = server().await;
    let (token, user) = s.sign_in(MOONFIN, "sam").await;
    let me = json(s.app(MOONFIN, &token, Method::GET, "/Users/Me", None).await).await;
    let account = sqlx::query_scalar::<_, Uuid>("SELECT account_id FROM profiles WHERE id = ?1")
        .bind(Uuid::parse_str(&user).unwrap())
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let id = Uuid::from_u128(77);
    let _cast = s.targets.add(id, Arc::new(CastDevice { owner: account, session: None, sent: AtomicBool::new(false) }));

    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions", None).await).await;
    let tv = sessions.as_array().unwrap().iter().find(|session| session["Id"] == id.simple().to_string());
    let tv = tv.unwrap_or_else(|| panic!("the cast device is listed: {sessions}"));
    shapes::check("SessionInfoDto", tv);
    assert_eq!(tv["DeviceName"], "Living Room TV");
    assert_eq!(tv["UserId"], me["Id"]);
    assert_eq!(tv["UserName"], "sam");
    assert_eq!(tv["UserName"], me["Name"], "as the user's own name");
    assert_eq!(tv["SupportsRemoteControl"], true);

    let (theirs, _) = s.sign_in(MOONFIN, "alex").await;
    let listed = json(s.app(MOONFIN, &theirs, Method::GET, "/Sessions", None).await).await;
    assert!(listed.as_array().unwrap().iter().all(|session| session["Id"] != id.simple().to_string()), "{listed}");
}

/// Shuffled onto an idle cast device, what follows the first title is the
/// list's, not added by hand, and takes the queue's place, as on any other
/// player, though nothing follows (#482).
#[tokio::test]
async fn a_list_shuffled_onto_an_idle_cast_device_is_a_list_there() {
    let s = server().await;
    let (token, user) = s.sign_in(MOONFIN, "sam").await;
    let account = sqlx::query_scalar::<_, Uuid>("SELECT account_id FROM profiles WHERE id = ?1")
        .bind(Uuid::parse_str(&user).unwrap())
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let headers = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    for titles in [3, 1] {
        // What it plays once it's told to: a session whose queue holds a
        // title by hand, and one an earlier list put in.
        let session = s.plays(Uuid::from_u128(90 + titles as u128)).await;
        let queue_uri = format!("/api/v1/playback/{session}/queue");
        for at in ["last", "then"] {
            let body = json!({ "works": [s.work], "at": at });
            s.send(Method::POST, &queue_uri, Some(body), &headers).await;
        }
        let id = Uuid::from_u128(77 + titles as u128);
        let cast = CastDevice { owner: account, session: Some(session.parse().unwrap()), sent: AtomicBool::new(false) };
        let _cast = s.targets.add(id, Arc::new(cast));

        let ids = vec![s.id(); titles].join(",");
        let uri = format!("/Sessions/{}/Playing?playCommand=PlayShuffle&itemIds={ids}", id.simple());
        let answer = s.app(MOONFIN, &token, Method::POST, &uri, None).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        let queue = json(s.send(Method::GET, &queue_uri, None, &headers).await).await;
        let lists = queue["next"].as_array().unwrap().iter().map(|e| e["from_list"] == true).collect::<Vec<_>>();
        assert_eq!(lists, vec![true; titles - 1], "{queue}");
    }
}

#[tokio::test]
async fn ping_requires_a_query_id_and_ignores_playback_fields_in_the_body() {
    let s = server().await;
    let (token, _) = s.sign_in(MOONFIN, "sam").await;
    let info = format!("/Items/{}/PlaybackInfo", s.id());
    let play = json(s.app(MOONFIN, &token, Method::POST, &info, Some(json!({}))).await).await;
    let id = play["PlaySessionId"].as_str().unwrap();
    let ping = "/Sessions/Playing/Ping";
    let body = json!({"ItemId": s.id(), "PlaySessionId": id, "PositionTicks": 120_000 * TICKS_PER_MS});
    for query in ["", "?playSessionId=", "?playSessionId=%20"] {
        let response = s.app(MOONFIN, &token, Method::POST, &format!("{ping}{query}"), Some(body.clone())).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let oversized = json!({"extra": "x".repeat(256 * 1024)});
    let uri = format!("{ping}?playSessionId={id}");
    assert_eq!(s.app(MOONFIN, &token, Method::POST, &uri, Some(oversized)).await.status(), StatusCode::BAD_REQUEST);
    for named in ["expired", id] {
        s.clock.advance(Duration::from_secs(2));
        let uri = format!("{ping}?PlaySessionId={named}");
        let response = s.app(MOONFIN, &token, Method::POST, &uri, Some(body.clone())).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let item = json(s.app(MOONFIN, &token, Method::GET, &format!("/Items/{}", s.id()), None).await).await;
        assert_eq!(item["UserData"]["PlaybackPositionTicks"], 0);
    }
}

#[tokio::test]
async fn viewing_checks_the_request_and_control_before_sending_to_a_capable_player() {
    let s = server().await;
    let (screen, mut socket, id) = moonfin(&s).await;
    let (token, user) = s.sign_in(SWIFTFIN, "sam").await;
    let (other, _) = s.sign_in(SWIFTFIN, "alex").await;
    let mut peer = app_socket(&s, &token).await;
    next_of(&mut peer, "ForceKeepAlive").await;
    s.app(SWIFTFIN, &token, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    let path = format!("/Sessions/{id}");
    let view = format!("Viewing?ItemId={}&itemType=movie&itemName=Heat", s.id());
    let uri = format!("{path}/{view}");
    // The screen hasn't listed DisplayContent yet.
    assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &uri, None).await.status(), StatusCode::BAD_REQUEST);
    let said = s.app(MOONFIN, &screen, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    assert_eq!(said.status(), StatusCode::NO_CONTENT);
    let rows = json(s.app(SWIFTFIN, &token, Method::GET, "/Sessions?DeviceId=pixel-1", None).await).await;
    assert!(rows[0]["SupportedCommands"].as_array().unwrap().contains(&json!("DisplayContent")));
    // Make each bad field the only reason to reject the request.
    let item = s.id();
    for query in [
        "itemType=Movie&itemName=Heat".to_owned(),
        "itemId=1&itemType=Movie&itemName=Heat".to_owned(),
        format!("itemId={item}&itemName=Heat"),
        format!("itemId={item}&itemType=Movie"),
        format!("itemId={item}&itemType=Movie&itemName=%20"),
        format!("itemId={item}&itemType=Invalid&itemName=Heat"),
    ] {
        let invalid = format!("{path}/Viewing?{query}");
        assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &invalid, None).await.status(), StatusCode::BAD_REQUEST);
    }
    let direct = json!({
        "Name": "DisplayContent", "Arguments": {"ItemId": item, "ItemName": "Stale", "ItemType": "Movie"}
    });
    let command = s.app(SWIFTFIN, &token, Method::POST, &format!("{path}/Command"), Some(direct)).await;
    assert_eq!(command.status(), StatusCode::BAD_REQUEST);
    let absent = uri.replace(&s.id(), &Uuid::nil().to_string());
    assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &absent, None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.app(SWIFTFIN, &other, Method::POST, &uri, None).await.status(), StatusCode::NOT_FOUND);
    let missing = format!("/Sessions/{}/{view}", Uuid::nil());
    assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &missing, None).await.status(), StatusCode::NOT_FOUND);
    for (method, command) in [
        (Method::POST, "System/GoHome".to_owned()),
        (Method::POST, "Command/DisplayContent".to_owned()),
        (Method::POST, format!("User/{user}")),
        (Method::DELETE, format!("User/{user}")),
    ] {
        let refused = s.app(SWIFTFIN, &token, method, &format!("{path}/{command}"), None).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    }
    assert!(until_keep_alive(&mut socket).await.is_empty());

    let mut newest = app_socket(&s, &screen).await;
    next_of(&mut newest, "ForceKeepAlive").await;
    // A stale name or type in the request can't be passed off as the item's.
    for (item, kind, name) in [(s.work, "Movie", "Heat"), (s.library, "CollectionFolder", "Movies")] {
        let uri = format!("{path}/Viewing?itemId={item}&itemName=Stale&itemType=series");
        assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
        let frame = next(&mut newest).await;
        assert_eq!(frame["MessageType"], "GeneralCommand");
        assert_eq!(
            frame["Data"],
            json!({
                "Name": "DisplayContent", "ControllingUserId": user,
                "Arguments": {"ItemId": item.simple().to_string(), "ItemName": name, "ItemType": kind}
            })
        );
    }
    s.app(MOONFIN, &screen, Method::POST, "/Sessions/Capabilities/Full", Some(moonfin_capabilities())).await;
    assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &uri, None).await.status(), StatusCode::BAD_REQUEST);
    s.app(MOONFIN, &screen, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    assert!(until_keep_alive(&mut socket).await.is_empty());
    assert!(until_keep_alive(&mut newest).await.is_empty());
    s.accounts.sign_out_jellyfin_token(&screen).await.unwrap();
    assert_eq!(s.app(SWIFTFIN, &token, Method::POST, &uri, None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(next(&mut socket).await["closed"], jellyfin::CLOSE_SIGNED_OUT);
    assert_eq!(next(&mut newest).await["closed"], jellyfin::CLOSE_SIGNED_OUT);
    assert!(until_keep_alive(&mut peer).await.is_empty());
}

#[tokio::test]
async fn viewing_never_crosses_profiles_or_keeps_access_after_a_library_is_hidden() {
    let s = server_checking_every(Duration::from_secs(3600)).await;
    let (main, mut parent, parent_id) = moonfin(&s).await;
    s.app(MOONFIN, &main, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    let viewer = s.accounts.session(s.sam.split_once('=').unwrap().1).await.unwrap().unwrap();
    let kid = s.accounts.add_profile(&viewer, viewer.account, "Kid").await.unwrap().id;
    s.accounts.switch_profile(&viewer, kid, None).await.unwrap();
    let password = s.app_password().await;
    let player = s.sign_in_with(SWIFTFIN, &password).await;
    let remote = s.sign_in_with(MOONFIN, &s.app_password().await).await;
    s.app(SWIFTFIN, &player, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    let mut child = app_socket(&s, &player).await;
    next_of(&mut child, "ForceKeepAlive").await;
    let rows = json(s.app(MOONFIN, &remote, Method::GET, "/Sessions?DeviceId=iphone-1", None).await).await;
    let child_id = rows[0]["Id"].as_str().unwrap();
    let view = async |token: &str, id: &str| {
        let uri = format!("/Sessions/{id}/Viewing?itemId={}&itemName=Stale&itemType=Movie", s.id());
        s.app(MOONFIN, token, Method::POST, &uri, None).await
    };
    assert_eq!(view(&remote, child_id).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(next(&mut child).await["Data"]["Arguments"]["ItemName"], "Heat");
    assert_eq!(view(&main, child_id).await.status(), StatusCode::FORBIDDEN);
    s.limits.set(kid, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await.unwrap();
    for (from, to, status) in [
        (&remote, child_id, StatusCode::NOT_FOUND),
        (&remote, &parent_id, StatusCode::FORBIDDEN),
        (&main, child_id, StatusCode::FORBIDDEN),
    ] {
        let response = view(from, to).await;
        assert_eq!(response.status(), status);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&bytes);
        assert!(!body.contains("Heat") && !body.contains(&s.id()) && !body.contains("Stale"));
    }
    s.limits.set(kid, Default::default()).await.unwrap();
    // The replacement sign-in keeps the session id. The old socket must
    // receive no command, even before it handles the sign-in change.
    let replacement = s.sign_in_with(SWIFTFIN, &password).await;
    assert_eq!(view(&remote, child_id).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(next(&mut child).await["closed"], jellyfin::CLOSE_SIGNED_OUT);
    s.app(SWIFTFIN, &replacement, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    let mut child = app_socket(&s, &replacement).await;
    next_of(&mut child, "ForceKeepAlive").await;
    assert_eq!(view(&remote, child_id).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(next(&mut child).await["Data"]["Name"], "DisplayContent");
    s.accounts.sign_out_jellyfin_token(&remote).await.unwrap();
    assert_eq!(view(&remote, child_id).await.status(), StatusCode::UNAUTHORIZED);
    assert!(until_keep_alive(&mut child).await.is_empty());
    assert!(until_keep_alive(&mut parent).await.is_empty());
}

#[tokio::test]
async fn another_accounts_apps_are_never_listed_or_reached() {
    let s = server().await;
    let (_, mut moonfin, id) = moonfin(&s).await;
    let mut alex = web_socket(&s, &s.alex).await;
    let everything = until(&mut alex, |m| m["type"] == "targets").await;
    assert!(everything["targets"].as_array().unwrap().iter().all(|t| t["id"] != id), "{everything}");
    say(&mut alex, json!({ "type": "command", "id": 1, "target": id, "command": { "type": "pause" } })).await;
    let refused = until(&mut alex, |m| m["id"] == 1).await;
    assert_eq!(refused["type"], "error");
    assert_eq!(refused["code"], "not_found");

    // Alex's own app lists no session of Sam's, and reaches none.
    let (theirs, alexs_user) = s.sign_in(MOONFIN, "alex").await;
    let listed = json(s.app(MOONFIN, &theirs, Method::GET, "/Sessions", None).await).await;
    assert!(listed.as_array().unwrap().iter().all(|session| session["Id"] != id.replace('-', "")), "{listed}");
    let paused = s.app(MOONFIN, &theirs, Method::POST, &format!("/Sessions/{id}/Playing/Pause"), None).await;
    assert_eq!(paused.status(), StatusCode::NOT_FOUND);
    let shown = json!({ "Header": "Hi", "Text": "From Alex" });
    let message = s.app(MOONFIN, &theirs, Method::POST, &format!("/Sessions/{id}/Message"), Some(shown)).await;
    assert_eq!(message.status(), StatusCode::NOT_FOUND);
    let sams =
        json(s.app(MOONFIN, &theirs, Method::GET, &format!("/Sessions?ControllableByUserId={alexs_user}"), None).await)
            .await;
    assert!(sams.as_array().unwrap().iter().all(|session| session["Id"] != id.replace('-', "")));

    // Nothing reached Sam's app.
    say(&mut moonfin, json!({ "MessageType": "KeepAlive" })).await;
    assert_eq!(next(&mut moonfin).await["MessageType"], "KeepAlive", "nothing came before");
}

#[tokio::test]
async fn an_app_controls_its_accounts_other_sessions() {
    let s = server().await;
    let (token, mut moonfin, moonfins) = moonfin(&s).await;
    // The web client, as a player.
    let mut player = web_socket(&s, &s.sam).await;
    let can = ["play", "pause", "seek", "tracks", "stop", "volume"];
    say(&mut player, json!({ "type": "hello", "device": Uuid::from_u128(9), "tab": Uuid::from_u128(10), "can": can, "browser": "firefox", "system": "mac" }))
        .await;
    let announced = until(&mut player, |m| m["type"] == "announced").await;
    let web = announced["id"].as_str().unwrap().replace('-', "");

    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions", None).await).await;
    let sessions = sessions.as_array().unwrap();
    assert_eq!(sessions.len(), 2, "the web player, and the app itself: {sessions:?}");
    let general = shapes::values("GeneralCommandType");
    for session in sessions {
        shapes::check("SessionInfoDto", session);
        shapes::check("PlayerStateInfo", &session["PlayState"]);
        shapes::check("ClientCapabilitiesDto", &session["Capabilities"]);
        for command in session["SupportedCommands"].as_array().unwrap() {
            assert!(general.contains(&command.as_str().unwrap()), "{command} is a GeneralCommandType");
        }
    }
    let browser = sessions.iter().find(|session| session["Id"] == web).unwrap();
    assert_eq!(browser["Client"], "Bosh");
    assert_eq!(browser["DeviceName"], "Firefox on Mac");
    assert_eq!(browser["UserName"], "sam");
    assert_eq!(browser["SupportsRemoteControl"], true);
    let app = sessions.iter().find(|session| session["Id"] == moonfins.replace('-', "")).unwrap();
    assert_eq!(app["Client"], "Moonfin");
    assert_eq!(app["DeviceId"], "pixel-1", "as Moonfin finds its own");
    assert!(app["SupportedCommands"].as_array().unwrap().contains(&json!("DisplayMessage")));
    let user = app["UserId"].as_str().unwrap().to_owned();
    let controllable =
        json(s.app(MOONFIN, &token, Method::GET, &format!("/Sessions?ControllableByUserId={user}"), None).await).await;
    assert_eq!(controllable.as_array().unwrap().len(), 2);

    // Commands reach the web player as its own remote's would.
    let sent = [
        (Method::POST, format!("/Sessions/{web}/Playing/Pause"), None, json!({ "type": "pause" })),
        (Method::POST, format!("/Sessions/{web}/Playing/Unpause"), None, json!({ "type": "resume" })),
        (
            Method::POST,
            format!("/Sessions/{web}/Playing/Seek?seekPositionTicks={}", 30_000 * TICKS_PER_MS),
            None,
            json!({ "type": "seek", "position_ms": 30_000 }),
        ),
        (Method::POST, format!("/Sessions/{web}/Playing/Stop"), None, json!({ "type": "stop" })),
        (
            Method::POST,
            format!(
                "/Sessions/{web}/Playing?playCommand=PlayNow&itemIds={}&startPositionTicks={}",
                s.id(),
                5_000 * TICKS_PER_MS
            ),
            None,
            json!({ "type": "play", "work": s.work, "start_ms": 5_000, "title": "Heat" }),
        ),
        (
            Method::POST,
            format!("/Sessions/{web}/Command"),
            Some(json!({ "Name": "SetVolume", "Arguments": { "Volume": "40" } })),
            json!({ "type": "volume", "level": 40 }),
        ),
        (Method::POST, format!("/Sessions/{web}/Command/Mute"), None, json!({ "type": "volume", "muted": true })),
        (
            Method::POST,
            format!("/Sessions/{web}/Command"),
            Some(json!({ "Name": "SetSubtitleStreamIndex", "Arguments": { "Index": "-1" } })),
            json!({ "type": "tracks", "subtitles": null }),
        ),
    ];
    for (method, uri, body, expected) in sent {
        let call = s.app(MOONFIN, &token, method, &uri, body);
        let obeyed = async {
            let command = until(&mut player, |m| m["type"] == "command").await;
            assert_eq!(command["command"], expected, "{uri}");
            say(&mut player, json!({ "type": "answer", "id": command["id"], "ok": true })).await;
        };
        let (answer, ()) = tokio::join!(call, obeyed);
        assert_eq!(answer.status(), StatusCode::NO_CONTENT, "{uri}");
    }

    // A message: shown on an app that shows them, not on the web player
    // or on Swiftfin, which doesn't.
    let (swift, _) = s.sign_in(SWIFTFIN, "sam").await;
    s.app(SWIFTFIN, &swift, Method::POST, SWIFTFIN_CAPABILITIES, None).await;
    let mut swiftfin = app_socket(&s, &swift).await;
    next(&mut swiftfin).await;
    let shown = json!({ "Header": "Dinner", "Text": "It's ready", "TimeoutMs": 5000 });
    let message = s
        .app(
            SWIFTFIN,
            &swift,
            Method::POST,
            &format!("/Sessions/{}/Message", moonfins.replace('-', "")),
            Some(shown.clone()),
        )
        .await;
    assert_eq!(message.status(), StatusCode::NO_CONTENT);
    let message = next_of(&mut moonfin, "GeneralCommand").await;
    assert_eq!(message["Data"]["Name"], "DisplayMessage");
    assert_eq!(message["Data"]["Arguments"], json!({ "Header": "Dinner", "Text": "It's ready", "TimeoutMs": "5000" }));
    let on_web = s.app(SWIFTFIN, &swift, Method::POST, &format!("/Sessions/{web}/Message"), Some(shown.clone())).await;
    assert_eq!(on_web.status(), StatusCode::BAD_REQUEST);
    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions?DeviceId=iphone-1", None).await).await;
    let swiftfins = sessions[0]["Id"].as_str().unwrap().to_owned();
    let on_swiftfin =
        s.app(MOONFIN, &token, Method::POST, &format!("/Sessions/{swiftfins}/Message"), Some(shown)).await;
    assert_eq!(on_swiftfin.status(), StatusCode::BAD_REQUEST);

    // And one app controls another: Swiftfin pauses Moonfin.
    let paused = s
        .app(SWIFTFIN, &swift, Method::POST, &format!("/Sessions/{}/Playing/Pause", moonfins.replace('-', "")), None)
        .await;
    assert_eq!(paused.status(), StatusCode::NO_CONTENT);
    assert_eq!(next_of(&mut moonfin, "Playstate").await["Data"]["Command"], "Pause");
    let unknown =
        s.app(SWIFTFIN, &swift, Method::POST, &format!("/Sessions/{}/Playing/Pause", "0".repeat(32)), None).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_app_hears_of_its_profiles_watch_state_and_its_libraries() {
    let s = server().await;
    let (_, mut moonfin, _) = moonfin(&s).await;
    let (theirs, _) = s.sign_in(MOONFIN, "alex").await;
    let mut alexs = app_socket(&s, &theirs).await;
    next(&mut alexs).await;

    // Marked watched from another app of Sam's.
    let (swift, user) = s.sign_in(SWIFTFIN, "sam").await;
    let marked = s.app(SWIFTFIN, &swift, Method::POST, &format!("/UserPlayedItems/{}", s.id()), None).await;
    assert_eq!(marked.status(), StatusCode::OK);
    let changed = next_of(&mut moonfin, "UserDataChanged").await;
    assert_eq!(changed["Data"]["UserId"], user.as_str());
    let data = &changed["Data"]["UserDataList"][0];
    shapes::check("UserItemDataDto", data);
    assert_eq!(data["ItemId"], s.id());
    assert_eq!(data["Played"], true);

    // Nothing in it changed since the app connected: the library is.
    let library = s.library.simple().to_string();
    s.jellyfin.library_changed(s.library);
    let changed = next_of(&mut moonfin, "LibraryChanged").await;
    assert_eq!(changed["Data"]["CollectionFolders"], json!([library]));
    assert_eq!(changed["Data"]["ItemsUpdated"], json!([library]));
    assert_eq!(changed["Data"]["ItemsAdded"], json!([]));

    // A work that changed is named; one new to it is added, by the change
    // number its row in the library was made at, whatever the clock said:
    // a scan that began long before, written since, adds what it found.
    for (new, list) in [(false, "ItemsUpdated"), (true, "ItemsAdded")] {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE catalog_seq SET value = value + 1 WHERE id = 1").execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE works SET seq = (SELECT value FROM catalog_seq), added = 0 WHERE id = ?1")
            .bind(s.work)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE library_works SET added = 0,
                 added_seq = CASE WHEN ?2 THEN (SELECT value FROM catalog_seq) ELSE 0 END WHERE work_id = ?1",
        )
        .bind(s.work)
        .bind(new)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        s.jellyfin.library_changed(s.library);
        let changed = next_of(&mut moonfin, "LibraryChanged").await;
        assert_eq!(changed["Data"][list], json!([s.id()]), "{changed}");
        let folders = if list == "ItemsAdded" { json!([library]) } else { json!([]) };
        assert_eq!(changed["Data"]["FoldersAddedTo"], folders);
    }
    // Told once: the next change of it names it no more.
    s.jellyfin.library_changed(s.library);
    let changed = next_of(&mut moonfin, "LibraryChanged").await;
    assert_eq!(changed["Data"]["ItemsUpdated"], json!([library]), "{changed}");

    // A change the web client told of is told only when the catalog
    // counted one there: none for rows moved, the work for its change.
    s.jellyfin.library_may_have_changed(s.library);
    // Round trips: the socket picks among what's waiting at random.
    for _ in 0..5 {
        for message in until_keep_alive(&mut moonfin).await {
            assert_ne!(message["MessageType"], "LibraryChanged", "{message}");
        }
    }
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE catalog_seq SET value = value + 1 WHERE id = 1").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET seq = (SELECT value FROM catalog_seq) WHERE id = ?1")
        .bind(s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.jellyfin.library_may_have_changed(s.library);
    let changed = next_of(&mut moonfin, "LibraryChanged").await;
    assert_eq!(changed["Data"]["ItemsUpdated"], json!([s.id()]), "only the second is told: {changed}");

    // Sam's watch state is never told to Alex's app.
    for message in until_keep_alive(&mut alexs).await {
        assert_ne!(message["MessageType"], "UserDataChanged", "{message}");
    }
}

/// An app whose socket falls behind the libraries' changes misses none:
/// each library it sees that changed is told what changed in it, and one
/// that didn't isn't told at all.
#[tokio::test]
async fn an_app_behind_the_libraries_changes_is_told_of_each() {
    let s = server().await;
    let other = s.second_library().await;
    // Opened after the other library was made, with its built-in
    // collections.
    let (_, mut moonfin, _) = moonfin(&s).await;
    // The movie changed in the first library, and more of the other's
    // changes come than a socket keeps, before it reads any: the first is
    // told what changed in it, once; the other, where nothing changed,
    // not at all.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE catalog_seq SET value = value + 1 WHERE id = 1").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET seq = (SELECT value FROM catalog_seq) WHERE id = ?1")
        .bind(s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for _ in 0..200 {
        s.jellyfin.library_changed(other);
    }
    let told = libraries_told(&mut moonfin).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[&s.library.simple().to_string()], json!([s.id()]), "{told:?}");

    // The movie leaves the first library: it's told again, as itself, so
    // the app reads it again; the other still isn't.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM library_works WHERE library_id = ?1 AND work_id = ?2")
        .bind(s.library)
        .bind(s.work)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    for _ in 0..200 {
        s.jellyfin.library_changed(other);
    }
    let told = libraries_told(&mut moonfin).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[&s.library.simple().to_string()], json!([s.library.simple().to_string()]), "{told:?}");

    // A collection of the other library made: it's told, as itself.
    s.catalog
        .add_collection(catalog::NewCollection {
            library: other,
            title: "Heists".into(),
            summary: None,
            rule: None,
            works: Vec::new(),
            builtin: None,
            kept_by: None,
        })
        .await
        .unwrap();
    for _ in 0..200 {
        s.jellyfin.library_changed(s.library);
    }
    let told = libraries_told(&mut moonfin).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[&other.simple().to_string()], json!([other.simple().to_string()]), "{told:?}");
}

/// A scan of one library tells of the others that hold the same titles
/// too: each app only of those its profile sees.
#[tokio::test]
async fn an_app_hears_of_a_shared_titles_change_only_in_the_libraries_it_sees() {
    let s = server().await;
    let other = s.second_library().await;
    let (_, mut sams, _) = moonfin(&s).await;
    let (token, user) = s.sign_in(MOONFIN, "alex").await;
    let only = limits::Limits { libraries: Some(vec![other]), ..limits::Limits::default() };
    s.limits.set(Uuid::parse_str(&user).unwrap(), only).await.unwrap();
    let mut alexs = app_socket(&s, &token).await;
    next(&mut alexs).await;

    // As the end of a scan of the first library, which holds one of the
    // other's titles, does: the other's last.
    s.jellyfin.library_changed(s.library);
    s.jellyfin.library_changed(other);
    let folders = |said: &Value| said["Data"]["CollectionFolders"].clone();
    let mut told = Vec::new();
    for _ in 0..2 {
        told.push(folders(&next_of(&mut sams, "LibraryChanged").await));
    }
    assert_eq!(told, [json!([s.library.simple().to_string()]), json!([other.simple().to_string()])]);
    let first = next_of(&mut alexs, "LibraryChanged").await;
    assert_eq!(folders(&first), json!([other.simple().to_string()]), "never of the one they don't see");
}

/// An edit that hides a title from a profile's limits tells its app to read
/// the library again, without naming the title; an app that still sees it is
/// told of the title.
#[tokio::test]
async fn an_app_hears_when_a_title_is_hidden_from_its_profile() {
    let s = server().await;
    let web = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let edit = async |path: &str, method: Method, body: Value| {
        let edited = s.send(method, &format!("/api/v1/works/{}/{path}", s.work), Some(body), &web).await;
        assert_eq!(edited.status(), StatusCode::OK);
        // As the hub's changes reach it, once told.
        s.jellyfin.library_may_have_changed(s.library);
    };
    edit("fields", Method::PATCH, json!({ "set": { "content_rating": "G" } })).await;
    let (_, mut sams, _) = moonfin(&s).await;
    let (token, user) = s.sign_in(MOONFIN, "alex").await;
    let limits = limits::Limits {
        age: Some(limits::AgeLimit::Age { age: 12 }),
        hidden: vec!["Scary".into()],
        ..limits::Limits::default()
    };
    s.limits.set(Uuid::parse_str(&user).unwrap(), limits).await.unwrap();
    let mut alexs = app_socket(&s, &token).await;
    next(&mut alexs).await;

    let library = s.library.simple().to_string();
    let rating = |rating: &str| ("fields", Method::PATCH, json!({ "set": { "content_rating": rating } }));
    let labels = |labels: Value| ("labels", Method::PUT, json!({ "labels": labels }));
    for ((path, method, body), alex_sees) in
        [(rating("R"), false), (rating("G"), true), (labels(json!(["Scary"])), false), (labels(json!([])), true)]
    {
        edit(path, method, body.clone()).await;
        let told = next_of(&mut sams, "LibraryChanged").await;
        assert_eq!(told["Data"]["ItemsUpdated"], json!([s.id()]), "{body}");
        let told = next_of(&mut alexs, "LibraryChanged").await;
        let named = if alex_sees { s.id() } else { library.clone() };
        assert_eq!(told["Data"]["ItemsUpdated"], json!([named]), "{body}");
        assert_eq!(told["Data"]["CollectionFolders"], json!([library]));
        assert!(alex_sees || !told.to_string().contains(&s.id()), "{told}");
    }
}

/// What an app's socket is sent before the answer to a keep-alive it asks
/// for now.
async fn until_keep_alive(socket: &mut Socket) -> Vec<Value> {
    say(socket, json!({ "MessageType": "KeepAlive" })).await;
    let mut said = Vec::new();
    loop {
        let message = next(socket).await;
        if message["MessageType"] == "KeepAlive" {
            return said;
        }
        said.push(message);
    }
}

/// The libraries an app's socket is told of, each with what it updated,
/// until the answer to a keep-alive: what waited is let go, so each comes
/// once, not once a change.
async fn libraries_told(socket: &mut Socket) -> std::collections::HashMap<String, Value> {
    let mut told = std::collections::HashMap::new();
    for message in until_keep_alive(socket).await {
        assert_eq!(message["MessageType"], "LibraryChanged", "{message}");
        let library = message["Data"]["CollectionFolders"][0].as_str().unwrap().to_owned();
        assert!(told.insert(library, message["Data"]["ItemsUpdated"].clone()).is_none(), "once: {message}");
    }
    told
}

/// An app whose socket falls behind its profile's watch state misses none
/// of it, and isn't told again what it was told as it came.
#[tokio::test]
async fn an_app_behind_its_watch_state_is_told_only_what_it_missed() {
    let s = server().await;
    let (token, mut moonfin, _) = moonfin(&s).await;
    // A second movie, as the first is.
    let other = Uuid::from_u128(0x5eed);
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "CREATE TEMP TABLE w AS SELECT * FROM works WHERE id = ?1",
        "UPDATE w SET id = ?2, root_id = ?2",
        "INSERT INTO works SELECT * FROM w",
        "CREATE TEMP TABLE lw AS SELECT * FROM library_works WHERE work_id = ?1",
        "UPDATE lw SET work_id = ?2, root_id = ?2",
        "INSERT INTO library_works SELECT * FROM lw",
    ] {
        sqlx::query(sql).bind(s.work).bind(other).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let profile: Uuid =
        sqlx::query_scalar("SELECT profile_id FROM jellyfin_tokens").fetch_one(s.db.read()).await.unwrap();

    // Told as it came: the first marked watched.
    let marked = s.app(MOONFIN, &token, Method::POST, &format!("/UserPlayedItems/{}", s.id()), None).await;
    assert_eq!(marked.status(), StatusCode::OK);
    let changed = next_of(&mut moonfin, "UserDataChanged").await;
    assert_eq!(changed["Data"]["UserDataList"][0]["ItemId"], s.id());

    // The second marked, and more changes after it than a socket keeps,
    // before it reads any (the test's runtime runs one task at a time):
    // it misses the second's.
    s.catalog.mark_watched(profile, other, catalog::Mark::Watched).await.unwrap();
    let someone = Uuid::from_u128(0xa1e);
    for seq in 0..1100 {
        s.catalog.send_people_change(catalog::PeopleChange::one(
            someone,
            other,
            seq,
            vec![catalog::DataField::Watched],
        ));
    }

    // Told the second, read again, and not the first.
    let mut told = Vec::new();
    for message in until_keep_alive(&mut moonfin).await {
        assert_eq!(message["MessageType"], "UserDataChanged", "{message}");
        told.extend(message["Data"]["UserDataList"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["ItemId"], other.simple().to_string());
    assert_eq!(told[0]["Played"], true);
}

/// An app's play carries where it asks from, as the web's do: Activity
/// says whether it's at home.
#[tokio::test]
async fn an_apps_play_is_home_or_away_by_its_address() {
    let s = server().await;
    let (token, _) = s.sign_in(MOONFIN, "sam").await;
    let authorization = format!(r#"{MOONFIN}, Token="{token}""#);
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!("/Items/{}/PlaybackInfo", s.id()))
        .header("authorization", authorization)
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let peer: std::net::SocketAddr = ([203, 0, 113, 9], 50000).into();
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    let info = s.router.clone().oneshot(request).await.unwrap();
    assert_eq!(info.status(), StatusCode::OK);
    let web = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let list = json(s.send(Method::GET, "/api/v1/activity/sessions", None, &web).await).await;
    let card = &list["items"][0];
    assert_eq!(card["address"], "203.0.113.9", "{card}");
    assert_eq!(card["home"], false, "{card}");
}

/// An app on a TV is listed as on one whatever the person calls its device,
/// and one that isn't stays off it: the cast menu's icon is by it (#482).
#[tokio::test]
async fn an_app_on_a_tv_is_listed_as_on_one_whatever_its_device_is_called() {
    let s = server().await;
    let web = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let on_tv = r#"MediaBrowser Client="Moonfin", Device="Android TV", DeviceId="tv-1", Version="1.0""#;
    let mut remote = web_socket(&s, &s.sam).await;
    for (app, own, given, tv) in
        [(on_tv, "Android TV", "Den", json!(true)), (MOONFIN, "Pixel", "By the TV", json!(null))]
    {
        let (token, _) = s.sign_in(app, "sam").await;
        let said = s.app(app, &token, Method::POST, "/Sessions/Capabilities/Full", Some(moonfin_capabilities())).await;
        assert_eq!(said.status(), StatusCode::NO_CONTENT);
        let _socket = app_socket(&s, &token).await;
        let listed = until(&mut remote, |m| m["type"] == "target" && m["target"]["name"] == own).await;
        assert_eq!(listed["target"]["on_tv"], tv, "{listed}");
        let devices = json(s.send(Method::GET, "/api/v1/devices", None, &web).await).await;
        let mut apps = devices["devices"].as_array().unwrap().iter().filter(|d| d["kind"] == "app");
        let device = apps.find(|d| d["name"] != "Den").unwrap();
        let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
        assert_eq!(s.send(Method::PATCH, &path, Some(json!({ "name": given })), &web).await.status(), StatusCode::OK);
        let listed = until(&mut remote, |m| m["type"] == "target" && m["target"]["name"] == given).await;
        assert_eq!(listed["target"]["on_tv"], tv, "{listed}");
    }
}

/// An app that has said nothing of itself since a restart is shown in
/// Activity as it signed in.
#[tokio::test]
async fn an_app_not_heard_from_since_a_restart_plays_by_the_name_it_signed_in_with() {
    let s = server().await;
    let (token, _) = s.sign_in(MOONFIN, "sam").await;
    let play = s.app(MOONFIN, &token, Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(json!({}))).await;
    assert_eq!(play.status(), StatusCode::OK);
    let web = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let list = json(s.send(Method::GET, "/api/v1/activity/sessions", None, &web).await).await;
    let device = &list["items"][0]["device"];
    assert_eq!((&device["name"], &device["app"]), (&json!("Pixel"), &json!("Moonfin 1.0")), "{list}");
}

/// The name the person gives an app's device is what its sessions, the cast
/// menu and Activity call it, every sign-in there, until it's removed.
#[tokio::test]
async fn an_app_goes_by_the_name_the_person_gave_its_device() {
    let s = server().await;
    let web = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let profile: Uuid =
        sqlx::query_scalar("SELECT id FROM profiles WHERE name = 'sam'").fetch_one(s.db.read()).await.unwrap();
    s.limits.set(profile, limits::Limits { downloads: true, ..limits::Limits::default() }).await.unwrap();
    let (token, moonfin, id) = moonfin(&s).await;
    let mut remote = web_socket(&s, &s.sam).await;
    assert_eq!(target(&mut remote, &id).await["name"], "Pixel");
    let playing = format!("/Items/{}/PlaybackInfo", s.id());
    assert_eq!(s.app(MOONFIN, &token, Method::POST, &playing, Some(json!({}))).await.status(), StatusCode::OK);

    let devices = json(s.send(Method::GET, "/api/v1/devices", None, &web).await).await;
    let device = devices["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "app").unwrap();
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    let renamed = s.send(Method::PATCH, &path, Some(json!({ "name": "Kitchen phone" })), &web).await;
    assert_eq!(renamed.status(), StatusCode::OK);

    // The cast menu, told at once; its app is still its own.
    let listed = until(&mut remote, |m| m["type"] == "target" && m["target"]["name"] == "Kitchen phone").await;
    assert_eq!((&listed["target"]["id"], &listed["target"]["app"]), (&json!(id), &json!("Moonfin 1.0")), "{listed}");
    // Its session, as every app of the account lists it.
    let sessions = async |app: &str, token: &str| -> Vec<(Value, Value, Value)> {
        let list = json(s.app(app, token, Method::GET, "/Sessions", None).await).await;
        let named = |s: &Value| (s["DeviceId"].clone(), s["DeviceName"].clone(), s["HasCustomDeviceName"].clone());
        list.as_array().unwrap().iter().map(named).collect()
    };
    let kitchen = (json!("pixel-1"), json!("Kitchen phone"), json!(true));
    let (swiftfin, _) = s.sign_in(SWIFTFIN, "sam").await;
    let listed = sessions(SWIFTFIN, &swiftfin).await;
    assert!(listed.contains(&kitchen), "{listed:?}");
    assert!(listed.contains(&(json!("iphone-1"), json!("iPhone"), json!(false))), "its own, not named: {listed:?}");
    // Activity, what plays and who Bosh sends to.
    let called = async || {
        let list = json(s.send(Method::GET, "/api/v1/activity/sessions", None, &web).await).await;
        list["items"][0]["device"]["name"].clone()
    };
    assert_eq!(called().await, "Kitchen phone");

    // Its socket closed, it's no target: listed to itself by the name too,
    // and by it again as it comes back.
    drop(moonfin);
    until(&mut remote, |m| m["type"] == "target_gone" && m["id"] == id.as_str()).await;
    assert!(sessions(MOONFIN, &token).await.contains(&kitchen));
    let _moonfin = app_socket(&s, &token).await;
    until(&mut remote, |m| m["type"] == "target" && m["target"]["name"] == "Kitchen phone").await;

    // Another account's app on the same device is called nothing of it.
    let (theirs, _) = s.sign_in(MOONFIN, "alex").await;
    assert_eq!(sessions(MOONFIN, &theirs).await, [(json!("pixel-1"), json!("Pixel"), json!(false))]);

    // Given back its own name.
    let own = s.send(Method::PATCH, &path, Some(json!({ "name": null })), &web).await;
    assert_eq!(own.status(), StatusCode::OK);
    until(&mut remote, |m| m["type"] == "target" && m["target"]["name"] == "Pixel").await;
    assert_eq!(called().await, "Pixel");
}

/// The name an account gives its app's device isn't shown to another
/// account's administrator, who sees it as the app names it.
#[tokio::test]
async fn the_name_given_an_apps_device_stays_in_its_account() {
    let s = server().await;
    let profile: Uuid =
        sqlx::query_scalar("SELECT id FROM profiles WHERE name = 'alex'").fetch_one(s.db.read()).await.unwrap();
    s.limits.set(profile, limits::Limits { downloads: true, ..limits::Limits::default() }).await.unwrap();
    let (token, _) = s.sign_in(MOONFIN, "alex").await;
    let playing = format!("/Items/{}/PlaybackInfo", s.id());
    assert_eq!(s.app(MOONFIN, &token, Method::POST, &playing, Some(json!({}))).await.status(), StatusCode::OK);
    let alex = [("cookie", s.alex.as_str()), ("x-requested-with", "web")];
    let devices = json(s.send(Method::GET, "/api/v1/devices", None, &alex).await).await;
    let device = devices["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "app").unwrap();
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    let renamed = s.send(Method::PATCH, &path, Some(json!({ "name": "Alex's secret phone" })), &alex).await;
    assert_eq!(renamed.status(), StatusCode::OK);

    let owner = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let list = json(s.send(Method::GET, "/api/v1/activity/sessions", None, &owner).await).await;
    assert_eq!(list["items"][0]["device"]["name"], "Pixel", "{list}");
}

#[tokio::test]
async fn an_app_stopped_in_activity_shows_the_message_then_stops() {
    let s = server().await;
    let (token, mut moonfin, _) = moonfin(&s).await;
    let info = s.app(MOONFIN, &token, Method::POST, &format!("/Items/{}/PlaybackInfo", s.id()), Some(json!({}))).await;
    assert_eq!(info.status(), StatusCode::OK);
    let web = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let list = json(s.send(Method::GET, "/api/v1/activity/sessions", None, &web).await).await;
    let card = &list["items"][0];
    assert_eq!(card["device"]["kind"], "jellyfin");
    assert_eq!(card["device"]["name"], "Pixel");
    assert_eq!(card["device"]["app"], "Moonfin 1.0");
    let stop = format!("/api/v1/activity/sessions/{}/stop", card["id"].as_str().unwrap());
    let stopped = s.send(Method::POST, &stop, Some(json!({ "message": "Time for bed." })), &web).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);

    let message = next_of(&mut moonfin, "GeneralCommand").await;
    assert_eq!(message["Data"]["Name"], "DisplayMessage");
    assert_eq!(message["Data"]["Arguments"]["Header"], "sam");
    assert_eq!(message["Data"]["Arguments"]["Text"], "Time for bed.");
    let stop = next_of(&mut moonfin, "Playstate").await;
    assert_eq!(stop["Data"]["Command"], "Stop");
}

#[tokio::test]
async fn play_next_and_add_to_queue_reach_the_servers_queue_and_an_apps_own() {
    let s = server().await;
    let (token, mut moonfin, moonfins) = moonfin(&s).await;
    let mut player = web_socket(&s, &s.sam).await;
    let device = Uuid::from_u128(9);
    let can = ["play", "pause", "seek", "tracks", "stop", "volume"];
    say(&mut player, json!({ "type": "hello", "device": device, "tab": Uuid::from_u128(10), "can": can, "browser": "firefox", "system": "mac" }))
        .await;
    let announced = until(&mut player, |m| m["type"] == "announced").await;
    let web = announced["id"].as_str().unwrap().replace('-', "");

    // The web player plays Heat.
    let headers = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let session = s.plays(device).await;

    // Play next and Add to queue, from an app, go into its queue.
    for command in ["PlayNext", "PlayLast"] {
        let uri = format!("/Sessions/{web}/Playing?playCommand={command}&itemIds={}", s.id());
        let queued = s.app(MOONFIN, &token, Method::POST, &uri, None).await;
        assert_eq!(queued.status(), StatusCode::NO_CONTENT, "{command}");
    }
    let queue = json(s.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None, &headers).await).await;
    assert_eq!(queue["next"].as_array().unwrap().len(), 2, "{queue}");
    assert_eq!(queue["next"][0]["added_by"]["device"], "Pixel", "the app's device");
    // The remote's bar hears of it.
    let listed = until(&mut player, |m| m["type"] == "target" && m["target"]["queue"]["count"] == 2).await;
    assert_eq!(listed["target"]["queue"]["session"], session.as_str());
    assert_eq!(listed["target"]["queue"]["first"]["work"], s.work.to_string());

    // Jellyfin's sessions list it: what plays, then Up next, each entry
    // by its own id.
    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions", None).await).await;
    let browser = sessions.as_array().unwrap().iter().find(|session| session["Id"] == web).unwrap();
    let items = browser["NowPlayingQueue"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{browser}");
    assert!(items.iter().all(|item| item["Id"] == s.id()));
    let entries: std::collections::HashSet<&str> =
        items.iter().map(|item| item["PlaylistItemId"].as_str().unwrap()).collect();
    assert_eq!(entries.len(), 3, "each entry its own id");

    // To a Jellyfin app, which keeps its own queue, the command goes as it
    // came, once it lists `PlayNext`.
    let (swift, _) = s.sign_in(SWIFTFIN, "sam").await;
    let uri = format!("/Sessions/{}/Playing?playCommand=PlayLast&itemIds={}", moonfins.replace('-', ""), s.id());
    let refused = s.app(SWIFTFIN, &swift, Method::POST, &uri, None).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let mut capabilities = moonfin_capabilities();
    capabilities["SupportedCommands"].as_array_mut().unwrap().push(json!("PlayNext"));
    let said = s.app(MOONFIN, &token, Method::POST, "/Sessions/Capabilities/Full", Some(capabilities)).await;
    assert_eq!(said.status(), StatusCode::NO_CONTENT);
    let queued = s.app(SWIFTFIN, &swift, Method::POST, &uri, None).await;
    assert_eq!(queued.status(), StatusCode::NO_CONTENT);
    let play = next_of(&mut moonfin, "Play").await;
    assert_eq!(play["Data"]["PlayCommand"], "PlayLast");
    assert_eq!(play["Data"]["ItemIds"], json!([s.id()]));
    assert!(play["Data"].get("StartPositionTicks").is_none(), "{play}");

    // Shuffled, the queue is replaced and one of the titles plays now.
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayShuffle&itemIds={}", s.id());
    let call = s.app(MOONFIN, &token, Method::POST, &uri, None);
    let obeyed = async {
        let command = until(&mut player, |m| m["type"] == "command").await;
        assert_eq!(command["command"]["type"], "play", "{command}");
        say(&mut player, json!({ "type": "answer", "id": command["id"], "ok": true })).await;
    };
    let (answer, ()) = tokio::join!(call, obeyed);
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let queue = json(s.send(Method::GET, &format!("/api/v1/playback/{session}/queue"), None, &headers).await).await;
    assert!(queue["next"].as_array().unwrap().is_empty(), "{queue}");
}

#[tokio::test]
async fn a_queued_title_the_profile_no_longer_sees_isnt_listed_in_its_session() {
    let s = server().await;
    let (token, _moonfin, _) = moonfin(&s).await;
    let mut player = web_socket(&s, &s.sam).await;
    let device = Uuid::from_u128(9);
    let can = ["play", "pause", "seek", "tracks", "stop", "volume"];
    say(&mut player, json!({ "type": "hello", "device": device, "tab": Uuid::from_u128(10), "can": can, "browser": "firefox", "system": "mac" }))
        .await;
    let announced = until(&mut player, |m| m["type"] == "announced").await;
    let web = announced["id"].as_str().unwrap().replace('-', "");
    s.plays(device).await;
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayLast&itemIds={}", s.id());
    assert_eq!(s.app(MOONFIN, &token, Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    let listed = |sessions: &Value| {
        let browser = sessions.as_array().unwrap().iter().find(|session| session["Id"] == web.as_str()).cloned();
        browser.map(|b| b["NowPlayingQueue"].as_array().unwrap().len())
    };
    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions", None).await).await;
    assert_eq!(listed(&sessions), Some(2), "{sessions}");

    // Sam's made a member, under an age limit the movie, unrated, is past.
    let me = json(s.app(MOONFIN, &token, Method::GET, "/Users/Me", None).await).await;
    let profile = Uuid::parse_str(me["Id"].as_str().unwrap()).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3 WHERE id = ?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();

    let sessions = json(s.app(MOONFIN, &token, Method::GET, "/Sessions", None).await).await;
    assert!(!sessions.to_string().contains(&s.id()), "{sessions}");
    // Still listed, playing no item, its queue empty.
    let browser = sessions.as_array().unwrap().iter().find(|session| session["Id"] == web.as_str()).unwrap();
    assert!(browser.get("NowPlayingItem").is_none(), "{browser}");
    assert!(browser["PlayState"].get("PlaylistItemId").is_none(), "{browser}");
    assert_eq!(browser["NowPlayingQueue"], json!([]), "{browser}");
}

#[tokio::test]
async fn a_play_the_player_refuses_leaves_its_queue_as_it_was() {
    // A short answer window, so the player that doesn't answer isn't
    // waited on for long.
    let s = server_with(Duration::from_secs(1), Some(Duration::from_millis(1500)), &[FILM]).await;
    let (token, _moonfin, _) = moonfin(&s).await;
    let mut player = web_socket(&s, &s.sam).await;
    let device = Uuid::from_u128(9);
    let can = ["play", "pause", "seek", "tracks", "stop", "volume"];
    say(&mut player, json!({ "type": "hello", "device": device, "tab": Uuid::from_u128(10), "can": can, "browser": "firefox", "system": "mac" }))
        .await;
    let announced = until(&mut player, |m| m["type"] == "announced").await;
    let web = announced["id"].as_str().unwrap().replace('-', "");
    let headers = [("cookie", s.sam.as_str()), ("x-requested-with", "web")];
    let session = s.plays(device).await;
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayNext&itemIds={}", s.id());
    assert_eq!(s.app(MOONFIN, &token, Method::POST, &uri, None).await.status(), StatusCode::NO_CONTENT);
    let queue_uri = format!("/api/v1/playback/{session}/queue");
    let before = json(s.send(Method::GET, &queue_uri, None, &headers).await).await;
    assert_eq!(before["next"].as_array().unwrap().len(), 1, "{before}");

    // Play now with more after it, and Play shuffled, each refused by the
    // player: what they put in the queue comes out again.
    let id = s.id();
    for command in [format!("PlayNow&itemIds={id},{id},{id}"), format!("PlayShuffle&itemIds={id},{id}")] {
        let uri = format!("/Sessions/{web}/Playing?playCommand={command}");
        let call = s.app(MOONFIN, &token, Method::POST, &uri, None);
        let refused = async {
            let command = until(&mut player, |m| m["type"] == "command").await;
            say(&mut player, json!({ "type": "answer", "id": command["id"], "ok": false })).await;
        };
        let (answer, ()) = tokio::join!(call, refused);
        assert_ne!(answer.status(), StatusCode::NO_CONTENT, "{command}");
        let after = json(s.send(Method::GET, &queue_uri, None, &headers).await).await;
        let ids = |q: &Value| q["next"].as_array().unwrap().iter().map(|e| e["id"].clone()).collect::<Vec<_>>();
        assert_eq!(ids(&after), ids(&before), "{command}: {after}");
    }

    // A player that doesn't answer in time may have played it: what was
    // put in for it stays.
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayNow&itemIds={id},{id},{id}");
    let call = s.app(MOONFIN, &token, Method::POST, &uri, None);
    let silent = async {
        until(&mut player, |m| m["type"] == "command").await;
    };
    let (answer, ()) = tokio::join!(call, silent);
    assert_ne!(answer.status(), StatusCode::NO_CONTENT);
    let after = json(s.send(Method::GET, &queue_uri, None, &headers).await).await;
    assert_eq!(after["next"].as_array().unwrap().len(), 3, "{after}");

    // Nor does one that goes once it was given the command: it may have
    // played it.
    let call = s.app(MOONFIN, &token, Method::POST, &uri, None);
    let gone = async {
        until(&mut player, |m| m["type"] == "command").await;
        player.close(None).await.unwrap();
    };
    let (answer, ()) = tokio::join!(call, gone);
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    let after = json(s.send(Method::GET, &queue_uri, None, &headers).await).await;
    assert_eq!(after["next"].as_array().unwrap().len(), 5, "{after}");
}
