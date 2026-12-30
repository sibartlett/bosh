//! Home Assistant's Jellyfin integration (jellyfin.md#home-assistant), its
//! calls replayed as it makes them: finding the server and signing in, its
//! config entry's id, polling the sessions for its media players, its
//! commands, browsing the movies in its media browser, and the picture and
//! stream addresses it hands to other players.
//!
//! As of Home Assistant's `homeassistant/components/jellyfin` with
//! `jellyfin-apiclient-python` 1.21.0, the version it pins.

#![allow(clippy::unwrap_used)]

mod groups;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use api::{Api, SESSION_COOKIE, SessionAuth};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use catalog::{Metadata, NewArtwork, NewLibrary, NewLocation, Probed};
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
const TICKS_PER_MS: i64 = 10_000;
/// Its header before signing in: its name and Home Assistant's version,
/// the place's name (`ascii()` of it, quotes and all) and the config
/// entry's device id.
const HOME_ASSISTANT: &str = r#"MediaBrowser Client="Home Assistant", Device="'Home'", DeviceId="5d8e0f6a2b1c4d3e9f7a6b5c4d3e2f1a", Version="2026.11.4""#;
/// The fields `get_item` asks for: the client's `info()`.
const INFO: &str = "Path,Genres,SortName,Studios,Writer,Taglines,LocalTrailerCount,OfficialRating,\
    CumulativeRunTimeTicks,ItemCounts,Metascore,AirTime,DateCreated,People,Overview,CriticRating,\
    CriticRatingSummary,Etag,ShortOverview,ProductionLocations,Tags,ProviderIds,ParentId,RemoteTrailers,\
    SpecialEpisodeNumbers,MediaSources,VoteCount,RecursiveItemCount,PrimaryImageAspectRatio";
/// The extensions Python's `mimetypes` guesses a video type for, of those
/// the server's files have.
const GUESSED: &[&str] = &[".mp4", ".mkv", ".m4v", ".mov", ".avi", ".webm", ".ts", ".mpg", ".mpeg"];

struct Server {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    _shows: tempfile::TempDir,
    router: Router,
    api: Api,
    serving: tokio::task::JoinHandle<std::io::Result<()>>,
    rebuild: Box<dyn Fn() -> Api + Send + Sync>,
    clock: Arc<ManualClock>,
    address: SocketAddr,
    /// Sam's session cookie, in the web client.
    sam: String,
    work: Uuid,
    /// An episode, in a library of shows: its show's second, not matched,
    /// with the show's poster and backdrop and its own still.
    episode: Uuid,
    show: Uuid,
    backdrop: Vec<u8>,
    library: Uuid,
    db: db::Db,
    /// Profiles' limits, as the server's API sets them.
    limits: limits::ProfileLimits,
}

/// A PNG's start, `width` by `height`, and a byte to tell it apart.
fn png(width: u32, height: u32, mark: u8) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, mark]);
    png
}

/// A server with two accounts, one movie, matched with a poster and a
/// backdrop, and one episode, serving on a port of its own.
async fn server() -> Server {
    server_with(None).await
}

async fn server_with(screens: Option<cast::airplay::player::fake::Receivers>) -> Server {
    fixture(screens, playback::Transcoders::new()).await
}

async fn fixture(
    screens: Option<cast::airplay::player::fake::Receivers>,
    transcoders: playback::Transcoders,
) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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
    let film = media.path().join("Heat (1995).mp4");
    std::fs::write(&film, vec![7u8; 4096]).unwrap();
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
        duration_ms: Some(6_000_000),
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
    };
    for file in catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    catalog.recount_copy_durations(None).await.unwrap();

    // Matched, with a poster and a backdrop fetched.
    let unmatched = catalog.unmatched_works(library.library.id, "movie", 0, None, 10).await.unwrap();
    let found = Metadata {
        ids: vec![("tmdb".into(), "949".into())],
        title: "Heat".into(),
        year: Some(1995),
        artwork: ["poster", "backdrop"]
            .into_iter()
            .map(|kind| NewArtwork {
                kind: kind.into(),
                url: format!("https://pictures.test/{kind}.png"),
                language: None,
                tier: None,
            })
            .collect(),
        ..Metadata::default()
    };
    catalog.write_match(&unmatched[0], "tmdb", &found).await.unwrap();
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(640, 960).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let poster = bytes.into_inner();
    for picture in catalog.artwork_to_fetch(&[], 10).await.unwrap() {
        let bytes = if picture.kind == "poster" { poster.clone() } else { png(1280, 720, 2) };
        let hash = blobs.put(bytes).await.unwrap();
        assert!(catalog.artwork_fetched(&picture, &hash, None, None, None).await.unwrap());
    }
    let work: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'movie'").fetch_one(db.read()).await.unwrap();

    // A library of shows, with an episode's file, scanned and probed.
    let shows = tempfile::tempdir().unwrap();
    let file = shows.path().join("Severance/Season 01/Severance S01E02.mp4");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, vec![7u8; 4096]).unwrap();
    let tv = catalog
        .add_library(NewLibrary {
            name: "TV".into(),
            kind: "shows".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: shows.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    scanner.scan(tv.locations[0].id, || false).await.unwrap();
    for file in catalog.files_to_probe(tv.locations[0].id, 1, None, 10).await.unwrap() {
        let probed =
            Probed { probe: serde_json::to_string(&info).unwrap(), version: 1, media: playback::probe::summary(&info) };
        assert!(catalog.probed(&file, &probed).await.unwrap());
    }
    catalog.recount_copy_durations(None).await.unwrap();
    let episode: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'episode'").fetch_one(db.read()).await.unwrap();
    let show: Uuid = sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show'").fetch_one(db.read()).await.unwrap();
    let backdrop = png(1920, 1080, 4);
    let pictures = [
        (show, "poster", png(1000, 1500, 3)),
        (show, "backdrop", backdrop.clone()),
        (episode, "thumb", png(1920, 1080, 5)),
    ];
    for (n, (work, kind, bytes)) in pictures.into_iter().enumerate() {
        let hash = blobs.put(bytes).await.unwrap();
        let mut tx = db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, work_id, kind, source, blob, width, height, chosen)
             VALUES (?1, ?2, ?3, 'local', ?4, 100, 100, 1)",
        )
        .bind(Uuid::from_u128(0xa000 + n as u128))
        .bind(work)
        .bind(kind)
        .bind(format!("blob:{hash}"))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let rebuild = {
        let db = db.clone();
        let context = context.clone();
        let catalog = catalog.clone();
        let profile_limits = profile_limits.clone();
        move || {
            let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
            let playback = playback::Playback::new(
                context.clone(),
                db.clone(),
                catalog.clone(),
                connections.clone(),
                transcoders.clone(),
            );
            let api = Api::new(
                context.clone(),
                db.clone(),
                accounts.clone(),
                catalog.clone(),
                connections.clone(),
                jobs,
                Arc::new(SessionAuth::new(accounts.clone())),
            )
            .with_playback(playback.clone());
            let jellyfin = jellyfin::Jellyfin::new(
                context.clone(),
                accounts.clone(),
                catalog.clone(),
                playback.clone(),
                Some(blobs.clone()),
                limits::Seer::new(profile_limits.clone(), Arc::new(accounts.clone())),
                &[5; 32],
                api.server_language(),
            )
            .with_targets(api.targets().clone())
            .with_joining(api.joining())
            .with_group_players(api.group_players());
            (api.with_front(Arc::new(move |router| jellyfin.in_front_of(router))), playback)
        }
    };
    let (api, playback) = rebuild();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let serving = tokio::spawn(api.serve(listener));
    let server = Server {
        _dir: dir,
        _media: media,
        _shows: shows,
        router: api.router(),
        api,
        serving,
        rebuild: Box::new(move || rebuild().0),
        clock,
        address,
        sam,
        work,
        episode,
        show,
        backdrop,
        library: library.library.id,
        db,
        limits: profile_limits,
    };
    server.join("alex").await;
    if let Some(screens) = screens {
        groups::airplay::attach(&server, context, catalog, playback, screens).await;
    }
    server
}

async fn json(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

impl Server {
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

    /// Someone joins by Sam's invitation.
    async fn join(&self, name: &str) {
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
    }

    /// A request as the client makes it: its header, with the token once
    /// it has one, and JSON's content type on every request, a body or
    /// not.
    async fn call(&self, token: Option<&str>, method: Method, uri: &str, body: Option<Value>) -> Response {
        let authorization = match token {
            Some(token) => format!(r#"{HOME_ASSISTANT}, Token="{token}""#),
            None => HOME_ASSISTANT.to_owned(),
        };
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .header("x-application", "Home Assistant/2026.11.4")
            .header("user-agent", "Home-Assistant/2026.11.4");
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// A GET that must answer 200 with JSON.
    async fn get(&self, token: &str, uri: &str) -> Value {
        let answer = self.call(Some(token), Method::GET, uri, None).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        json(answer).await
    }

    /// Signs in as `name`, as the integration's config flow and setup do:
    /// the public info twice, then the name and password. Its token, its
    /// user's id and the server's id.
    async fn sign_in(&self, name: &str) -> (String, String, String) {
        let mut server_id = String::new();
        // `check_redirect`, then `get_public_info`.
        for _ in 0..2 {
            let public = self.call(None, Method::GET, "/system/info/public", None).await;
            assert_eq!(public.status(), StatusCode::OK);
            let public = json(public).await;
            for key in ["ServerName", "Id", "Version"] {
                assert!(public[key].is_string(), "{key}: {public}");
            }
            server_id = public["Id"].as_str().unwrap().to_owned();
        }
        let body = json!({ "username": name, "Pw": PASSWORD });
        let answer = self.call(None, Method::POST, "/Users/AuthenticateByName", Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json(answer).await;
        // The login is kept only when its server is the one it found.
        assert_eq!(answer["ServerId"], server_id.as_str(), "{answer}");
        let token = answer["AccessToken"].as_str().unwrap().to_owned();
        let user = answer["User"]["Id"].as_str().unwrap().to_owned();
        (token, user, server_id)
    }
}

/// `get_artwork_url`: the picture Home Assistant shows for an item, and
/// the address it hands on.
fn artwork_url(token: &str, item: &Value) -> Option<String> {
    // Read without `.get()`: a KeyError when it isn't there.
    let image_tags = item["ImageTags"].as_object().unwrap();
    let (id, kind) = if item.get("AlbumPrimaryImageTag").is_some() {
        (item["AlbumId"].as_str().unwrap(), "Primary")
    } else if image_tags.contains_key("Backdrop") {
        (item["Id"].as_str().unwrap(), "Backdrop")
    } else if let Some(parent) = item.get("ParentBackdropItemId").and_then(Value::as_str) {
        (parent, "Backdrop")
    } else if image_tags.contains_key("Primary") {
        (item["Id"].as_str().unwrap(), "Primary")
    } else {
        return None;
    };
    Some(format!("/Items/{id}/Images/{kind}?MaxWidth=500&format=jpg&ApiKey={token}"))
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The web client's remote socket, signed in with `cookie`.
async fn web_socket(s: &Server, cookie: &str) -> Socket {
    let mut request = format!("ws://{}/api/v1/remote", s.address).into_client_request().unwrap();
    request.headers_mut().insert("cookie", cookie.parse().unwrap());
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// The next message the web client is sent that `wanted`, past others.
async fn until(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap();
        let message: Value = match message {
            Some(Ok(Message::Text(text))) => serde_json::from_str(&text).unwrap(),
            Some(Ok(_)) => continue,
            other => panic!("closed: {other:?}"),
        };
        if wanted(&message) {
            return message;
        }
    }
}

async fn say(socket: &mut Socket, message: Value) {
    socket.send(Message::Text(message.to_string().into())).await.unwrap();
}

/// Sam's web client, as a player, playing the movie: its socket and its
/// id as a session.
async fn playing(s: &Server) -> (Socket, String) {
    playing_work(s, s.work, "Heat").await
}

/// Sam's web client, as a player, playing `work`.
async fn playing_work(s: &Server, work: Uuid, title: &str) -> (Socket, String) {
    let mut player = web_socket(s, &s.sam).await;
    let can = ["play", "pause", "seek", "tracks", "stop", "volume"];
    say(&mut player, json!({ "type": "hello", "device": Uuid::from_u128(9), "tab": Uuid::from_u128(10), "can": can, "browser": "firefox", "system": "mac" }))
        .await;
    let announced = until(&mut player, |m| m["type"] == "announced").await;
    let web = announced["id"].as_str().unwrap().replace('-', "");
    let state = json!({ "playing": "playing", "work": work, "title": title, "position_ms": 61_000, "duration_ms": 6_000_000, "volume": { "level": 80, "muted": false } });
    say(&mut player, json!({ "type": "state", "state": state })).await;
    (player, web)
}

/// `GET /Sessions` once the session `web` is listed playing (5 s at
/// most).
async fn sessions_playing(s: &Server, token: &str, web: &str) -> Value {
    let mut sessions = Value::Null;
    for _ in 0..250 {
        sessions = s.get(token, "/Sessions").await;
        if sessions.as_array().unwrap().iter().any(|s| s["Id"] == web && s["PlayState"].get("PositionTicks").is_some())
        {
            return sessions;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the web player never listed playing: {sessions}");
}

/// Asserts `value[key]` is there and of the type the integration reads.
fn typed(value: &Value, key: &str, is: fn(&Value) -> bool) {
    assert!(value.get(key).is_some_and(is), "{key} in {value}");
}

#[tokio::test]
async fn home_assistant_signs_in_follows_and_controls_a_session_and_browses() {
    let s = server().await;
    let (token, user, server_id) = s.sign_in("sam").await;

    // Home Assistant uses the preference id as its config entry's id.
    // Keep Bosh's literal value stable for existing entries.
    let settings = format!("/DisplayPreferences/usersettings?userId={user}&client=emby");
    let settings = s.get(&token, &settings).await;
    assert_eq!(settings["Id"], "usersettings");
    assert_eq!(settings["Client"], "emby");

    // The web client, as a player, plays the movie; the coordinator polls
    // `/Sessions`, with no query.
    let (mut player, web) = playing(&s).await;
    let sessions = sessions_playing(&s, &token, &web).await;
    for session in sessions.as_array().unwrap() {
        // The coordinator's and the entities' reads.
        for key in ["Id", "DeviceId", "Client", "DeviceName", "ApplicationVersion", "LastPlaybackCheckIn"] {
            typed(session, key, Value::is_string);
        }
        typed(session, "SupportsRemoteControl", Value::is_boolean);
        typed(session, "IsActive", Value::is_boolean);
        let capabilities = &session["Capabilities"];
        typed(capabilities, "SupportsPersistentIdentifier", Value::is_boolean);
        typed(capabilities, "SupportedCommands", Value::is_array);
        typed(capabilities, "SupportsMediaControl", Value::is_boolean);
        assert_ne!(session["DeviceId"], server_id.as_str());
    }
    // Its own session it leaves out, by its name.
    assert!(sessions.as_array().unwrap().iter().all(|s| s["Id"] != web || s["Client"] != "Home Assistant"));
    let session = sessions.as_array().unwrap().iter().find(|s| s["Id"] == web).expect("the web player").clone();
    assert_eq!(session["SupportsRemoteControl"], true);
    assert_eq!(session["Capabilities"]["SupportsMediaControl"], true, "play, pause, seek and stop");
    let commands = session["Capabilities"]["SupportedCommands"].as_array().unwrap();
    for command in ["Mute", "Unmute", "SetVolume"] {
        assert!(commands.contains(&json!(command)), "{command}: volume and mute");
    }
    let check_in = session["LastPlaybackCheckIn"].as_str().unwrap();
    assert!(check_in.len() == 28 && check_in.ends_with('Z'), "a time `parse_datetime` reads: {check_in}");

    let playing = &session["NowPlayingItem"];
    assert_eq!(playing["Type"], "Movie");
    assert_eq!(playing["Id"], s.work.simple().to_string());
    assert_eq!(playing["Name"], "Heat");
    typed(playing, "RunTimeTicks", Value::is_i64);
    assert_eq!(playing["ProductionYear"], 1995);
    typed(playing, "ImageTags", Value::is_object);
    assert!(playing["ImageTags"]["Primary"].is_string(), "{playing}");
    assert!(playing["ImageTags"].get("Backdrop").is_none(), "backdrops are in BackdropImageTags, as Jellyfin's");
    assert_eq!(playing["BackdropImageTags"].as_array().unwrap().len(), 1);
    let play_state = &session["PlayState"];
    typed(play_state, "IsPaused", Value::is_boolean);
    assert_eq!(play_state["PositionTicks"], 61_000 * TICKS_PER_MS);
    typed(play_state, "IsMuted", Value::is_boolean);
    assert_eq!(play_state["VolumeLevel"], 80);

    // `media_image_url`: the poster, at the address it builds, the token
    // in the query.
    let image = artwork_url(&token, playing).unwrap();
    assert_eq!(image, format!("/Items/{}/Images/Primary?MaxWidth=500&format=jpg&ApiKey={token}", s.work.simple()));
    let picture = s.send(Method::GET, &image, None, &[]).await;
    assert_eq!(picture.status(), StatusCode::OK);
    assert_eq!(picture.headers()[header::CONTENT_TYPE], "image/jpeg");
    let resized = image::load_from_memory(&picture.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!((resized.width(), resized.height()), (500, 750));

    // Its commands, as the client sends them.
    let id = s.work.simple().to_string();
    let sent = [
        (
            format!("/Sessions/{web}/Playing/Seek?seekPositionTicks={}", 30_000 * TICKS_PER_MS),
            Some(json!({})),
            json!({ "type": "seek", "position_ms": 30_000 }),
        ),
        (format!("/Sessions/{web}/Playing/Pause"), None, json!({ "type": "pause" })),
        (format!("/Sessions/{web}/Playing/Unpause"), None, json!({ "type": "resume" })),
        (format!("/Sessions/{web}/Playing/PlayPause"), None, json!({ "type": "pause" })),
        (format!("/Sessions/{web}/Playing/Stop"), None, json!({ "type": "stop" })),
        (
            format!("/Sessions/{web}/Command"),
            Some(json!({ "Name": "SetVolume", "Arguments": { "Volume": 50 } })),
            json!({ "type": "volume", "level": 50 }),
        ),
        (
            format!("/Sessions/{web}/Command"),
            Some(json!({ "Name": "Mute", "Arguments": null })),
            json!({ "type": "volume", "muted": true }),
        ),
        (
            format!("/Sessions/{web}/Command"),
            Some(json!({ "Name": "Unmute", "Arguments": null })),
            json!({ "type": "volume", "muted": false }),
        ),
    ];
    for (uri, body, expected) in sent {
        let call = s.call(Some(&token), Method::POST, &uri, body);
        let obeyed = async {
            let command = until(&mut player, |m| m["type"] == "command").await;
            assert_eq!(command["command"], expected, "{uri}");
            say(&mut player, json!({ "type": "answer", "id": command["id"], "ok": true })).await;
        };
        let (answer, ()) = tokio::join!(call, obeyed);
        assert_eq!(answer.status(), StatusCode::NO_CONTENT, "{uri}");
    }
    // `play_media`: the title chosen in its media browser.
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayNow&itemIds={id}");
    let call = s.call(Some(&token), Method::POST, &uri, Some(json!({})));
    let obeyed = async {
        let command = until(&mut player, |m| m["type"] == "command").await;
        assert_eq!(command["command"]["type"], "play", "{command}");
        assert_eq!(command["command"]["work"], s.work.to_string());
        say(&mut player, json!({ "type": "answer", "id": command["id"], "ok": true })).await;
    };
    let (answer, ()) = tokio::join!(call, obeyed);
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    // Queueing (playback.md#the-queue): Play next and Add to queue to a
    // player playing nothing go into the queue its next session takes up.
    for command in ["PlayNext", "PlayLast"] {
        let uri = format!("/Sessions/{web}/Playing?playCommand={command}&itemIds={id}");
        let queued = s.call(Some(&token), Method::POST, &uri, Some(json!({}))).await;
        assert_eq!(queued.status(), StatusCode::NO_CONTENT, "{command}");
    }
    // Play shuffled plays one of the titles now.
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayShuffle&itemIds={id}");
    let call = s.call(Some(&token), Method::POST, &uri, Some(json!({})));
    let obeyed = async {
        let command = until(&mut player, |m| m["type"] == "command").await;
        assert_eq!(command["command"]["type"], "play", "{command}");
        assert_eq!(command["command"]["work"], s.work.to_string());
        say(&mut player, json!({ "type": "answer", "id": command["id"], "ok": true })).await;
    };
    let (answer, ()) = tokio::join!(call, obeyed);
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    // A command Jellyfin has that the server doesn't is refused.
    let uri = format!("/Sessions/{web}/Playing?playCommand=PlayInstantMix&itemIds={id}");
    let refused = s.call(Some(&token), Method::POST, &uri, Some(json!({}))).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);

    // Its media browser: the libraries, `get_media_folders`, with no query.
    let folders = s.get(&token, &format!("/Users/{user}/Items")).await;
    let library_id = s.library.simple().to_string();
    let library = folders["Items"].as_array().unwrap().iter().find(|f| f["Id"] == library_id.as_str()).unwrap();
    assert_eq!(library["CollectionType"], "movies", "{library}");
    for folder in folders["Items"].as_array().unwrap() {
        typed(folder, "Name", Value::is_string);
        typed(folder, "Type", Value::is_string);
        typed(folder, "ImageTags", Value::is_object);
    }

    // A library, `get_item` with `info()`, as the media source and the
    // player's browser open it.
    let opened = s.get(&token, &format!("/Users/{user}/Items/{library_id}?Fields={INFO}")).await;
    assert_eq!(opened["Type"], "CollectionFolder");
    assert_eq!(opened["CollectionType"], "movies");
    assert_eq!(opened["IsFolder"], true);
    typed(&opened, "Name", Value::is_string);
    typed(&opened, "ImageTags", Value::is_object);

    // Its movies, as the media source lists them: each needs a file whose
    // type Python's `mimetypes` guesses from its path.
    let movies =
        format!("/Users/{user}/Items?Recursive=true&ParentId={library_id}&IncludeItemTypes=Movie&Fields=MediaSources");
    let movies = s.get(&token, &movies).await;
    let movie = &movies["Items"][0];
    assert_eq!(movie["Id"], id.as_str());
    typed(movie, "Name", Value::is_string);
    assert!(movie["ImageTags"]["Primary"].is_string(), "its thumbnail: {movie}");
    let path = movie["MediaSources"][0]["Path"].as_str().unwrap();
    assert!(GUESSED.iter().any(|ext| path.to_ascii_lowercase().ends_with(ext)), "{path}");

    // The player's browser: a folder's children.
    let children = s.get(&token, &format!("/Users/{user}/Items?parentId={library_id}&fields=childCount")).await;
    let children = children["Items"].as_array().unwrap();
    assert!(children.iter().any(|c| c["Id"] == id.as_str() && c["Type"] == "Movie"), "{children:?}");
    for child in children {
        typed(child, "ImageTags", Value::is_object);
    }

    // A movie resolved to play elsewhere: `get_item`, its type, its file,
    // and its stream's address, the token in the query.
    let resolved = s.get(&token, &format!("/Users/{user}/Items/{id}?Fields={INFO}")).await;
    assert_eq!(resolved["MediaType"], "Video");
    typed(&resolved, "ImageTags", Value::is_object);
    assert!(resolved["MediaSources"][0]["Path"].as_str().unwrap().ends_with(".mp4"));
    let thumbnail = artwork_url(&token, &resolved).unwrap();
    assert_eq!(s.send(Method::GET, &thumbnail, None, &[]).await.status(), StatusCode::OK);
    let stream = format!("/Videos/{id}/stream?static=true&DeviceId=5d8e0f6a2b1c4d3e9f7a6b5c4d3e2f1a&ApiKey={token}");
    let stream = s.send(Method::GET, &stream, None, &[]).await;
    assert_eq!(stream.status(), StatusCode::OK);
    assert_eq!(stream.into_body().collect().await.unwrap().to_bytes().len(), 4096);

    // A wrong token opens neither.
    let wrong = "0".repeat(64);
    let image = format!("/Items/{id}/Images/Primary?MaxWidth=500&format=jpg&ApiKey={wrong}");
    assert_eq!(s.send(Method::GET, &image, None, &[]).await.status(), StatusCode::UNAUTHORIZED);
    let stream = format!("/Videos/{id}/stream?static=true&DeviceId=x&ApiKey={wrong}");
    assert_eq!(s.send(Method::GET, &stream, None, &[]).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn another_account_in_home_assistant_sees_none_of_the_first() {
    let s = server().await;
    let (sams, _, _) = s.sign_in("sam").await;
    let (_player, web) = playing(&s).await;
    sessions_playing(&s, &sams, &web).await;

    let path = "/DisplayPreferences/usersettings?client=emby";
    let prefs = json!({"Id":"different", "CustomPrefs":{"homesection0":"resume"}});
    assert_eq!(s.call(Some(&sams), Method::POST, path, Some(prefs)).await.status(), StatusCode::NO_CONTENT);
    let saved = s.get(&sams, path).await;
    assert_eq!(saved["Id"], "usersettings");
    assert_eq!(saved["CustomPrefs"]["homesection0"], "resume");
    let (theirs, alex, _) = s.sign_in("alex").await;
    let settings = s.get(&theirs, &format!("/DisplayPreferences/usersettings?userId={alex}&client=emby")).await;
    assert_eq!(settings["Id"], "usersettings");
    assert_eq!(settings["CustomPrefs"], json!({}));
    let sessions = s.get(&theirs, "/Sessions").await;
    assert!(sessions.as_array().unwrap().iter().all(|s| s["Id"] != web.as_str()), "{sessions}");
    let paused = s.call(Some(&theirs), Method::POST, &format!("/Sessions/{web}/Playing/Pause"), None).await;
    assert_eq!(paused.status(), StatusCode::NOT_FOUND);
}

async fn restrict(s: &Server, user: &str) {
    let profile = Uuid::parse_str(user).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3 WHERE id = ?1").bind(profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();
}

#[tokio::test]
async fn a_title_its_profile_doesnt_see_is_listed_playing_no_item() {
    let s = server().await;
    let (token, user, _) = s.sign_in("sam").await;
    // Sam's a member here, under an age limit of 12: the movie, unrated,
    // is hidden, though Sam's own player plays it.
    restrict(&s, &user).await;

    let (_player, web) = playing(&s).await;
    let sessions = sessions_playing(&s, &token, &web).await;
    let session = sessions.as_array().unwrap().iter().find(|s| s["Id"] == web.as_str()).unwrap();
    // Playing, but neither the work's id nor its title is listed.
    assert!(session.get("NowPlayingItem").is_none(), "{session}");
    assert_eq!(session["PlayState"]["PositionTicks"], 610_000_000_i64);
    let work = s.work.simple().to_string();
    assert!(!sessions.to_string().contains(&work), "{sessions}");
    let image = format!("/Items/{}/Images/Primary?MaxWidth=500&format=jpg&ApiKey={token}", s.work.simple());
    assert_eq!(s.send(Method::GET, &image, None, &[]).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn home_assistant_shows_an_episode_playing_with_its_show() {
    let s = server().await;
    let (token, _, _) = s.sign_in("sam").await;
    let (_player, web) = playing_work(&s, s.episode, "Severance S01E02").await;
    let sessions = sessions_playing(&s, &token, &web).await;
    let session = sessions.as_array().unwrap().iter().find(|s| s["Id"] == web.as_str()).unwrap();
    let playing = &session["NowPlayingItem"];
    // `media_series_title`, `media_season` and `media_episode`.
    assert_eq!(playing["Type"], "Episode", "{playing}");
    assert_eq!(playing["Id"], s.episode.simple().to_string());
    assert_eq!(playing["SeriesName"], "Severance");
    assert_eq!(playing["SeriesId"], s.show.simple().to_string());
    assert_eq!(playing["ParentIndexNumber"], 1);
    assert_eq!(playing["IndexNumber"], 2);
    assert!(playing.get("IndexNumberEnd").is_none(), "{playing}");
    assert!(playing["SeriesPrimaryImageTag"].is_string(), "{playing}");
    // Its still is its primary picture; no backdrop of its own, so the
    // picture is the show's backdrop.
    assert!(playing["ImageTags"]["Primary"].is_string(), "{playing}");
    assert_eq!(playing["BackdropImageTags"], json!([]));
    assert_eq!(playing["ParentBackdropImageTags"].as_array().map(Vec::len), Some(1));
    let image = artwork_url(&token, playing).unwrap();
    assert_eq!(image, format!("/Items/{}/Images/Backdrop?MaxWidth=500&format=jpg&ApiKey={token}", s.show.simple()));
    let picture = s.send(Method::GET, &image, None, &[]).await;
    assert_eq!(picture.status(), StatusCode::OK);
    assert_eq!(picture.into_body().collect().await.unwrap().to_bytes().to_vec(), s.backdrop);

    // The next episode is in the same file, so its number is given too.
    let next = Uuid::from_u128(0x7703);
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", origin, seq)
           SELECT ?1, kind, parent_id, root_id, language, 'Both', 'both', 3, origin, seq FROM works WHERE id = ?2"#,
        "INSERT INTO copies (id, work_id, origin, added, seq, part_of)
         SELECT ?1, ?1, origin, added, seq, id FROM copies WHERE work_id = ?2",
    ] {
        sqlx::query(sql).bind(next).bind(s.episode).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let sessions = s.get(&token, "/Sessions").await;
    let session = sessions.as_array().unwrap().iter().find(|s| s["Id"] == web.as_str()).unwrap();
    assert_eq!(session["NowPlayingItem"]["IndexNumber"], 2, "{session}");
    assert_eq!(session["NowPlayingItem"]["IndexNumberEnd"], 3, "{session}");
}

/// An empty collection is an administrator's alone: a member neither
/// lists it, nor opens it by its id, nor sees the Collections view for it.
#[tokio::test]
async fn an_empty_collection_is_hidden_from_members() {
    let s = server().await;
    let (admin, admins, _) = s.sign_in("sam").await;
    let made =
        s.call(Some(&admin), Method::POST, &format!("/Collections?name=Empty&ids={}", s.work.simple()), None).await;
    assert_eq!(made.status(), StatusCode::OK);
    let empty = json(made).await["Id"].as_str().unwrap().to_owned();
    let uri = format!("/Collections/{empty}/Items?ids={}", s.work.simple());
    assert_eq!(s.call(Some(&admin), Method::DELETE, &uri, None).await.status(), StatusCode::NO_CONTENT);

    s.join("max").await;
    let (member, members, _) = s.sign_in("max").await;
    let (s, empty) = (&s, empty.as_str());
    let boxsets = |token: String, user: String| async move {
        let views = s.get(&token, &format!("/Users/{user}/Views")).await;
        let has_view = views["Items"].as_array().unwrap().iter().any(|v| v["CollectionType"] == "boxsets");
        let listed = s.get(&token, &format!("/Users/{user}/Items?IncludeItemTypes=BoxSet&Recursive=true")).await;
        let ids: Vec<String> =
            listed["Items"].as_array().unwrap().iter().filter_map(|i| i["Id"].as_str().map(str::to_owned)).collect();
        let opened = s.call(Some(&token), Method::GET, &format!("/Users/{user}/Items/{empty}"), None).await.status();
        (has_view, ids, opened)
    };
    let (view, ids, opened) = boxsets(admin.clone(), admins).await;
    assert_eq!((view, ids.iter().any(|i| i == empty), opened), (true, true, StatusCode::OK), "the administrator's");
    let (view, ids, opened) = boxsets(member.clone(), members.clone()).await;
    assert_eq!((view, ids.is_empty(), opened), (false, true, StatusCode::NOT_FOUND), "not a member's");

    // One with something in it the member sees, the empty one still not.
    let made =
        s.call(Some(&admin), Method::POST, &format!("/Collections?name=Full&ids={}", s.work.simple()), None).await;
    let full = json(made).await["Id"].as_str().unwrap().to_owned();
    let (view, ids, opened) = boxsets(member, members).await;
    assert_eq!((view, ids, opened), (true, vec![full], StatusCode::NOT_FOUND), "a member's");
}

#[tokio::test]
async fn list_folders_and_ancestors_follow_the_signed_in_profile() {
    let s = server().await;
    let (admin, _, _) = s.sign_in("sam").await;
    let (member, profile, _) = s.sign_in("alex").await;
    let film = s.work.simple();
    let make = async |path: &str| {
        let response = s.call(Some(&admin), Method::POST, &format!("/{path}?name=Mine&ids={film}"), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        json(response).await["Id"].as_str().unwrap().to_owned()
    };
    let collection = make("Collections").await;
    let playlist = make("Playlists").await;
    let share = format!("/Playlists/{playlist}/Users/{profile}");
    let body = json!({"CanEdit":true});
    assert_eq!(s.call(Some(&admin), Method::POST, &share, Some(body)).await.status(), StatusCode::BAD_REQUEST);
    let folders = ["/UserViews", "/Items", "/Library/MediaFolders"];
    for path in folders {
        let root = s.get(&member, path).await;
        let views = root["Items"].as_array().unwrap();
        assert!(views.iter().any(|v| v["CollectionType"] == "boxsets"));
        assert!(!views.iter().any(|v| v["CollectionType"] == "playlists"));
    }
    let path = format!("/Items/{playlist}/Ancestors");
    assert_eq!(s.call(Some(&member), Method::GET, &path, None).await.status(), StatusCode::NOT_FOUND);
    let path = format!("/Collections/{collection}/Items?ids={film}");
    for method in [Method::POST, Method::DELETE] {
        assert_eq!(s.call(Some(&member), method, &path, None).await.status(), StatusCode::FORBIDDEN);
    }
    let path = format!("/Items/{collection}/Ancestors");
    assert_eq!(s.get(&member, &path).await[0]["Name"], "Collections");
    let limits = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    s.limits.set(Uuid::parse_str(&profile).unwrap(), limits).await.unwrap();
    assert_eq!(s.call(Some(&member), Method::GET, &path, None).await.status(), StatusCode::NOT_FOUND);
    for path in folders {
        assert_eq!(s.get(&member, path).await["Items"], json!([]));
    }
}

#[tokio::test]
async fn an_empty_collection_needs_a_manager_and_an_unambiguous_library() {
    let s = server().await;
    let (admin, _, _) = s.sign_in("sam").await;
    let (member, profile, _) = s.sign_in("alex").await;
    let uri = "/Collections?name=Empty";
    assert_eq!(s.call(Some(&admin), Method::POST, uri, None).await.status(), StatusCode::BAD_REQUEST);
    for libraries in [vec![s.library], vec![]] {
        let limits = limits::Limits { libraries: Some(libraries.clone()), ..limits::Limits::default() };
        s.limits.set(Uuid::parse_str(&profile).unwrap(), limits).await.unwrap();
        assert_eq!(s.get(&member, "/UserViews").await["TotalRecordCount"], libraries.len());
        assert_eq!(s.call(Some(&member), Method::POST, uri, None).await.status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(s.get(&admin, "/Items?IncludeItemTypes=BoxSet").await["Items"], json!([]));
}

#[tokio::test]
async fn a_collection_stays_in_its_library_and_refuses_a_mixed_write_as_a_whole() {
    let s = server().await;
    let (admin, _, _) = s.sign_in("sam").await;
    let movies = s.library.simple();
    let both = format!("{},{}", s.work.simple(), s.show.simple());
    let uri = format!("/Collections?name=Mixed&parentId={movies}&ids={both}");
    assert_eq!(s.call(Some(&admin), Method::POST, &uri, None).await.status(), StatusCode::BAD_REQUEST);
    let listed = format!("/Items?ParentId={movies}&IncludeItemTypes=BoxSet");
    assert_eq!(s.get(&admin, &listed).await["Items"], json!([]));

    let uri = format!("/Collections?name=Films&parentId={movies}");
    let made = json(s.call(Some(&admin), Method::POST, &uri, None).await).await;
    let id = made["Id"].as_str().unwrap();
    let uri = format!("/Collections/{id}/Items?ids={both}");
    assert_eq!(s.call(Some(&admin), Method::POST, &uri, None).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(s.get(&admin, &listed).await["Items"][0]["Id"], id);
    assert_eq!(s.get(&admin, &format!("/Items?ParentId={id}")).await["Items"], json!([]));
}
