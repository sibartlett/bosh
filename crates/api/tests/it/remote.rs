//! Remote control over its WebSocket: players announcing themselves and
//! reporting, remotes listing them and sending commands, who sees and
//! reaches which, and the socket closing when its sign-in ends.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{Api, Auth, Viewer};
use axum::http::HeaderMap;
use context::{Context, ManualClock, SeededRandom};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

use crate::Served;

mod groups;
mod synchronized;

const GROUPS: &str = "/api/v1/playback/groups";

/// Signs in by the `x-test-as` header's name, while the name is signed in;
/// checks can't tell while `unsure`. Counts the times the sign-in was used
/// (`viewer`), as against only checked.
#[derive(Clone, Default)]
struct ByName(Arc<Mutex<HashMap<&'static str, Viewer>>>, Arc<AtomicBool>, Arc<AtomicUsize>);

impl ByName {
    fn used(&self) -> usize {
        self.2.load(Ordering::SeqCst)
    }
    fn find(&self, headers: &HeaderMap) -> Option<Viewer> {
        let name = headers.get("x-test-as").and_then(|v| v.to_str().ok()).unwrap_or_default();
        self.0.lock().unwrap().get(name).copied()
    }
    fn unsure(&self, unsure: bool) {
        self.1.store(unsure, Ordering::SeqCst);
    }
    fn sign_in(&self, name: &'static str, viewer: Viewer) {
        self.0.lock().unwrap().insert(name, viewer);
    }
    fn sign_out(&self, name: &'static str) {
        self.0.lock().unwrap().remove(name);
    }
}

impl Auth for ByName {
    fn signed_in<'a>(&'a self, headers: &'a HeaderMap) -> api::SignedInAs<'a> {
        Box::pin(async move {
            let viewer = self.viewer(headers).await?;
            let name = headers.get("x-test-as")?.to_str().ok()?;
            Some((viewer, Some(device_of(name))))
        })
    }

    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        self.2.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(self.find(headers)))
    }

    fn check<'a>(
        &'a self,
        headers: &'a HeaderMap,
        used: bool,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Viewer>, ()>> + Send + 'a>> {
        if used {
            self.2.fetch_add(1, Ordering::SeqCst);
        }
        if self.1.load(Ordering::SeqCst) {
            return Box::pin(std::future::ready(Err(())));
        }
        Box::pin(std::future::ready(Ok(self.find(headers))))
    }
}

const SAM: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin: true };
/// Another profile of Sam's account.
const SAMS_CHILD: Viewer = Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(3), admin: false };
/// Another account.
const ALEX: Viewer = Viewer { account: Uuid::from_u128(4), profile: Uuid::from_u128(5), admin: false };

struct Server {
    _dir: tempfile::TempDir,
    db: db::Db,
    api: Served,
    address: SocketAddr,
    auth: ByName,
    clock: Arc<ManualClock>,
    /// For a server that keeps the account's devices.
    downloads: Option<playback::Downloads>,
    films: Vec<Uuid>,
    receiver: Option<(cast::Casting, playback::Playback)>,
}

/// A server whose sockets check their sign-in and ping every second.
async fn server() -> Server {
    server_checking(Duration::from_secs(1)).await
}

/// A server whose sockets check their sign-in and ping every `every`: a
/// client that reads nothing for three of them is taken as gone.
async fn server_checking(every: Duration) -> Server {
    server_made(every, Devices::None).await
}

/// A server that keeps the account's devices (playback.md#an-accounts-devices),
/// Sam's and Alex's accounts and profiles stored, Sam's main.
async fn server_with_devices() -> Server {
    server_made(Duration::from_secs(1), Devices::Browsers).await
}

enum Devices {
    None,
    Browsers,
    BrowsersAndTvs,
    Synchronized,
    Screens(cast::airplay::player::fake::Receivers),
    Channels(cast::airplay::player::fake::Receivers, Option<Arc<tokio::sync::Barrier>>),
}

async fn server_made(every: Duration, devices: Devices) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database(dir.path()).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(3)));
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    if matches!(devices, Devices::Channels(..)) {
        registry.register(Arc::new(live_m3u::M3u)).unwrap();
    }
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache/connections"),
    );
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).build();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let auth = ByName::default();
    for (name, viewer) in [("sam", SAM), ("sam-too", SAM), ("child", SAMS_CHILD), ("alex", ALEX)] {
        auth.sign_in(name, viewer);
    }
    let mut api = Api::new(
        context.clone(),
        db.clone(),
        accounts,
        catalog.clone(),
        connections.clone(),
        jobs,
        Arc::new(auth.clone()),
    )
    .with_session_check(every);
    let films = if matches!(devices, Devices::Synchronized | Devices::Screens(_) | Devices::Channels(..)) {
        let connection = sources_local::this_computer(&connections).await.unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir(&media).unwrap();
        crate::queue::films(&media, &context, &db, &catalog, &connections, connection).await.0
    } else {
        vec![]
    };
    let mut kept = None;
    let mut receiver = None;
    if !matches!(devices, Devices::None) {
        for (viewer, name, main) in [(SAM, "Sam", 1), (SAMS_CHILD, "Robin", 0), (ALEX, "Alex", 1)] {
            let mut tx = db.write().await.unwrap();
            sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0) ON CONFLICT DO NOTHING")
                .bind(viewer.account)
                .bind(name)
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, 3, ?4, 0)",
            )
            .bind(viewer.profile)
            .bind(viewer.account)
            .bind(name)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
        let playback = playback::Playback::new(
            context.clone(),
            db.clone(),
            catalog.clone(),
            connections.clone(),
            playback::Transcoders::new(),
        );
        if let Devices::Channels(_, ref barrier) = devices {
            api = synchronized::channels::serve(
                api,
                context.clone(),
                db.clone(),
                connections,
                dir.path(),
                barrier.clone(),
            )
            .await;
        }
        if matches!(devices, Devices::BrowsersAndTvs | Devices::Screens(_) | Devices::Channels(..)) {
            let screens = if let Devices::Screens(screens) | Devices::Channels(screens, _) = devices {
                Some(screens)
            } else {
                None
            };
            let (with_tvs, casting) = groups::with_tvs(api, context, &db, catalog, playback.clone(), screens).await;
            api = with_tvs;
            receiver = Some((casting, playback.clone()));
        }
        let downloads = playback::Downloads::new(playback.clone(), dir.path().join("conversions"));
        kept = Some(downloads.clone());
        api = api.with_playback(playback).with_downloads(downloads);
        // Downloads are on for Sam's account: Sam, its main profile, manages them.
        let limits = limits::Limits { downloads: true, ..limits::Limits::default() };
        api.seer().limits().set(SAM.profile, limits).await.unwrap();
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(api.serve(listener));
    Server { _dir: dir, db, api: api.into(), address, auth, clock, downloads: kept, films, receiver }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn connect(server: &Server, name: &str) -> Socket {
    let mut request = format!("ws://{}/api/v1/remote", server.address).into_client_request().unwrap();
    request.headers_mut().insert("x-test-as", name.parse().unwrap());
    request.headers_mut().insert("origin", format!("http://{}", server.address).parse().unwrap());
    let (socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    socket
}

/// The next message, as JSON (5 s at most); `Value::Null` when the socket
/// closed, with its close code under `"closed"`.
async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap();
        match message {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
            Some(Ok(Message::Close(frame))) => return json!({ "closed": frame.map(|f| u16::from(f.code)) }),
            None | Some(Err(_)) => return json!({ "closed": null }),
            Some(Ok(_)) => {}
        }
    }
}

/// The next message of `kind`, skipping others.
async fn next_of(socket: &mut Socket, kind: &str) -> Value {
    loop {
        let message = next(socket).await;
        if message["type"] == kind || message.get("closed").is_some() {
            return message;
        }
    }
}

/// Nothing more comes for a moment.
async fn quiet(socket: &mut Socket) {
    let more = tokio::time::timeout(Duration::from_millis(200), async {
        loop {
            match socket.next().await {
                // The server's pings are answered as they're read.
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                other => return other,
            }
        }
    })
    .await;
    assert!(more.is_err(), "nothing more: {more:?}");
}

/// Reads what comes until nothing more does for a moment.
async fn drain(socket: &mut Socket) {
    while tokio::time::timeout(Duration::from_millis(200), socket.next()).await.is_ok() {}
}

async fn say(socket: &mut Socket, message: Value) {
    socket.send(Message::Text(message.to_string().into())).await.unwrap();
}

/// A browser's own id, one for each name.
fn device_of(name: &str) -> Uuid {
    Uuid::from_u128(name.bytes().fold(99u128, |n, b| n.wrapping_mul(31).wrapping_add(u128::from(b))))
}

/// Announces a player named `name`, of a browser of its own, and gives its id.
async fn hello(socket: &mut Socket, name: &str) -> String {
    say(socket, json!({ "type": "hello", "device": device_of(name), "name": name, "can": ["play", "pause", "seek", "stop", "volume"] })).await;
    let announced = next_of(socket, "announced").await;
    announced["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_player_announces_reports_and_obeys() {
    let server = server().await;
    let mut laptop = connect(&server, "sam").await;
    assert_eq!(next(&mut laptop).await, json!({ "type": "targets", "targets": [] }));
    let mut phone = connect(&server, "sam-too").await;
    assert_eq!(next(&mut phone).await, json!({ "type": "targets", "targets": [] }));

    let id = hello(&mut laptop, "Firefox on Linux").await;
    let listed = next_of(&mut phone, "target").await;
    assert_eq!(listed["target"]["id"], id.as_str());
    assert_eq!(listed["target"]["name"], "Firefox on Linux");
    assert_eq!(listed["target"]["kind"], "player");
    assert_eq!(listed["target"]["reachable"], true);
    assert_eq!(listed["target"]["can"], json!(["play", "pause", "seek", "stop", "volume"]));
    assert_eq!(listed["target"]["state"], json!({ "playing": "idle" }));

    // Its state, as it reports it.
    let work = Uuid::from_u128(7);
    say(
        &mut laptop,
        json!({ "type": "state", "state": { "playing": "playing", "work": work, "title": "Heat", "position_ms": 61_000, "duration_ms": 600_000, "volume": { "level": 80, "muted": false } } }),
    )
    .await;
    let changed = next_of(&mut phone, "target").await;
    assert_eq!(changed["target"]["state"]["title"], "Heat");
    assert_eq!(changed["target"]["state"]["position_ms"], 61_000);
    assert_eq!(changed["target"]["state"]["playing"], "playing");

    // A command from the phone reaches the laptop, which answers, and the
    // phone is told.
    say(
        &mut phone,
        json!({ "type": "command", "id": 1, "target": id, "command": { "type": "seek", "position_ms": 120_000 } }),
    )
    .await;
    let told = next_of(&mut laptop, "command").await;
    assert_eq!(told["command"], json!({ "type": "seek", "position_ms": 120_000 }));
    say(&mut laptop, json!({ "type": "answer", "id": told["id"], "ok": true })).await;
    assert_eq!(next_of(&mut phone, "done").await, json!({ "type": "done", "id": 1 }));
    say(
        &mut phone,
        json!({ "type": "command", "id": 2, "target": id, "command": { "type": "play", "work": work, "start_ms": 0 } }),
    )
    .await;
    let told = next_of(&mut laptop, "command").await;
    assert_eq!(told["command"], json!({ "type": "play", "work": work, "start_ms": 0 }));
    say(&mut laptop, json!({ "type": "answer", "id": told["id"], "ok": true })).await;
    assert_eq!(next_of(&mut phone, "done").await["id"], 2);

    // One the player can't carry out now comes back as it says.
    say(&mut phone, json!({ "type": "command", "id": 4, "target": id, "command": { "type": "pause" } })).await;
    let told = next_of(&mut laptop, "command").await;
    say(&mut laptop, json!({ "type": "answer", "id": told["id"], "ok": false, "message": "Nothing plays here." }))
        .await;
    let refused = next_of(&mut phone, "error").await;
    assert_eq!((refused["id"].clone(), refused["message"].clone()), (json!(4), json!("Nothing plays here.")));

    // What it can't do isn't sent.
    say(&mut phone, json!({ "type": "command", "id": 3, "target": id, "command": { "type": "next" } })).await;
    let refused = next_of(&mut phone, "error").await;
    assert_eq!((refused["id"].clone(), refused["code"].clone()), (json!(3), json!("not_supported")));

    // A second connection sees it from the start.
    let mut tablet = connect(&server, "sam").await;
    let first = next(&mut tablet).await;
    assert_eq!(first["targets"][0]["id"], id.as_str());
    assert_eq!(first["targets"][0]["state"]["title"], "Heat");
}

#[tokio::test]
async fn another_accounts_players_are_never_listed_or_reached() {
    let server = server().await;
    let mut sams = connect(&server, "sam").await;
    next(&mut sams).await;
    let mut alexs = connect(&server, "alex").await;
    next(&mut alexs).await;

    let id = hello(&mut sams, "Safari on Mac").await;
    say(
        &mut sams,
        json!({ "type": "state", "state": { "playing": "paused", "work": Uuid::from_u128(7), "title": "Heat" } }),
    )
    .await;
    // Sam's connection is a remote too: it's told of its own player.
    drain(&mut sams).await;
    quiet(&mut alexs).await;

    // Asked by its id, it isn't there.
    say(&mut alexs, json!({ "type": "command", "id": 1, "target": id, "command": { "type": "pause" } })).await;
    let refused = next_of(&mut alexs, "error").await;
    assert_eq!(refused["code"], "not_found");
    quiet(&mut sams).await;

    // Nor in what a new connection is sent.
    let mut again = connect(&server, "alex").await;
    assert_eq!(next(&mut again).await, json!({ "type": "targets", "targets": [] }));

    // And its going says nothing to Alex either.
    drop(sams);
    quiet(&mut alexs).await;
}

#[tokio::test]
async fn another_profiles_player_is_listed_but_refused() {
    let server = server().await;
    let mut tv = connect(&server, "child").await;
    next(&mut tv).await;
    let id = hello(&mut tv, "Chrome on Android").await;
    drain(&mut tv).await;

    let mut sams = connect(&server, "sam").await;
    let first = next(&mut sams).await;
    assert_eq!(first["targets"][0]["id"], id.as_str());
    assert_eq!(first["targets"][0]["reachable"], false);
    // Nor what it plays: that's its profile's to see.
    say(
        &mut tv,
        json!({ "type": "state", "state": { "playing": "playing", "work": Uuid::from_u128(7), "title": "Heat" } }),
    )
    .await;
    assert_eq!(next_of(&mut sams, "target").await["target"]["state"], json!({ "playing": "idle" }));
    drain(&mut tv).await;

    say(&mut sams, json!({ "type": "command", "id": 5, "target": id, "command": { "type": "pause" } })).await;
    let refused = next_of(&mut sams, "error").await;
    assert_eq!(refused["id"], 5);
    assert_eq!(refused["code"], "other_profile");
    assert!(refused["message"].as_str().unwrap().contains("another profile"), "{refused}");
    quiet(&mut tv).await;
}

#[tokio::test]
async fn a_player_that_disconnects_goes_from_the_list() {
    let server = server().await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;
    let id = hello(&mut laptop, "Edge on Windows").await;
    assert_eq!(next_of(&mut phone, "target").await["target"]["id"], id.as_str());

    laptop.close(None).await.unwrap();
    assert_eq!(next_of(&mut phone, "target_gone").await, json!({ "type": "target_gone", "id": id }));
    assert!(server.api.targets().list(&targets::Who { account: SAM.account, profile: SAM.profile }).is_empty());

    // Commands to it now find nothing.
    say(&mut phone, json!({ "type": "command", "id": 1, "target": id, "command": { "type": "pause" } })).await;
    assert_eq!(next_of(&mut phone, "error").await["code"], "not_found");
}

#[tokio::test]
async fn a_close_the_client_sends_is_answered() {
    let server = server().await;
    let mut socket = connect(&server, "sam").await;
    hello(&mut socket, "Chrome on Mac").await;
    socket.close(None).await.unwrap();
    // The server's close comes in answer, then the connection's end: cut
    // off without one, a browser says it closed badly.
    let mut answered = false;
    while let Some(message) = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap() {
        answered |= matches!(message.expect("closed cleanly"), Message::Close(_));
    }
    assert!(answered);
}

#[tokio::test]
async fn the_socket_closes_when_its_sign_in_ends() {
    let server = server_checking(Duration::from_millis(100)).await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;
    hello(&mut laptop, "Firefox on Linux").await;
    next_of(&mut phone, "target").await;

    server.auth.sign_out("sam-too");
    // Checked every 100 ms here: it closes by itself, and its player goes.
    assert_eq!(next_of(&mut laptop, "never").await, json!({ "closed": 4401 }));
    assert_eq!(next_of(&mut phone, "target_gone").await["type"], "target_gone");
}

#[tokio::test]
async fn a_socket_switches_profile_with_its_session_in_place() {
    let server = server_checking(Duration::from_millis(100)).await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;
    let id = hello(&mut laptop, "Firefox on Linux").await;
    next_of(&mut phone, "target").await;
    say(
        &mut laptop,
        json!({ "type": "state", "state": { "playing": "playing", "work": Uuid::from_u128(7), "title": "Heat" } }),
    )
    .await;
    assert_eq!(next_of(&mut phone, "target").await["target"]["state"]["title"], "Heat");

    // The laptop's session switches to the child's profile: it's told,
    // then sent the targets again, and stays open.
    server.auth.sign_in("sam-too", SAMS_CHILD);
    let switched = next_of(&mut laptop, "profile").await;
    assert_eq!(switched["profile"], SAMS_CHILD.profile.to_string());
    let again = next(&mut laptop).await;
    assert_eq!(again["type"], "targets");
    // Its player, under the same id, is now the child's: the phone can't
    // reach it, nor see what it played.
    let moved = next_of(&mut phone, "target").await;
    assert_eq!(moved["target"]["id"], id.as_str());
    assert_eq!(moved["target"]["reachable"], false);
    assert_eq!(moved["target"]["state"], json!({ "playing": "idle" }));
    say(&mut phone, json!({ "type": "command", "id": 1, "target": id, "command": { "type": "pause" } })).await;
    assert_eq!(next_of(&mut phone, "error").await["code"], "other_profile");
}

#[tokio::test]
async fn a_command_that_finds_its_session_switched_is_the_one_befores() {
    // Not checked by itself here: the command is the first to find out.
    let server = server_checking(Duration::from_secs(600)).await;
    let mut kitchen = connect(&server, "child").await;
    next(&mut kitchen).await;
    let id = hello(&mut kitchen, "Safari on iPad").await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;

    server.auth.sign_in("sam-too", SAMS_CHILD);
    let pause = |n: u32| json!({ "type": "command", "id": n, "target": id, "command": { "type": "pause" } });
    say(&mut laptop, pause(1)).await;
    let refused = next_of(&mut laptop, "error").await;
    assert_eq!((refused["id"].as_u64(), refused["code"].as_str()), (Some(1), Some("profile_switched")));
    // Told of the switch, what it sends next is the child's; not what it
    // sent as Sam before it heard.
    let mut late = pause(2);
    late["profile"] = json!(SAM.profile);
    say(&mut laptop, late).await;
    let refused = next_of(&mut laptop, "error").await;
    assert_eq!((refused["id"].as_u64(), refused["code"].as_str()), (Some(2), Some("profile_switched")));
    say(&mut laptop, pause(3)).await;
    assert_eq!(next_of(&mut kitchen, "command").await["command"]["type"], "pause");
}

#[tokio::test]
async fn a_tabs_player_keeps_its_id_and_its_last_socket_is_replaced() {
    let server = server().await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let tab = Uuid::from_u128(500);
    let hello_from_tab = json!({ "type": "hello", "device": Uuid::from_u128(99), "tab": tab, "browser": "safari", "system": "mac", "can": ["pause"] });
    let mut first = connect(&server, "sam-too").await;
    next(&mut first).await;
    say(&mut first, hello_from_tab.clone()).await;
    let id = next_of(&mut first, "announced").await["id"].clone();
    assert_eq!(next_of(&mut phone, "target").await["target"]["id"], id);

    // The tab connects again while its first socket seems open: the same
    // id, and the first socket is closed.
    let mut second = connect(&server, "sam-too").await;
    next(&mut second).await;
    say(&mut second, hello_from_tab).await;
    assert_eq!(next_of(&mut second, "announced").await["id"], id);
    // Closed with 4409; a client that reads it late may first fail to
    // answer the pings it missed, once the server has let it go.
    let closed = next_of(&mut first, "never").await;
    assert!(closed == json!({ "closed": 4409 }) || closed == json!({ "closed": null }), "{closed}");
    drop(first);
    // Its going doesn't take the player away.
    let listed = next_of(&mut phone, "target").await;
    assert_eq!(listed["target"]["id"], id);
    quiet(&mut phone).await;
    say(&mut phone, json!({ "type": "command", "id": 2, "target": id, "command": { "type": "pause" } })).await;
    let told = next_of(&mut second, "command").await;
    say(&mut second, json!({ "type": "answer", "id": told["id"], "ok": true })).await;
    assert_eq!(next_of(&mut phone, "done").await["id"], 2);

    // Another tab of the device is the same player: its browser.
    let mut other = connect(&server, "sam-too").await;
    next(&mut other).await;
    say(&mut other, json!({ "type": "hello", "device": Uuid::from_u128(99), "tab": Uuid::from_u128(501), "can": [] }))
        .await;
    assert_eq!(next_of(&mut other, "announced").await["id"], id);
}

/// Announces a tab `tab` of the browser `device`, and gives the browser's
/// id.
async fn tab_hello(socket: &mut Socket, device: u128, tab: u128) -> String {
    next(socket).await;
    say(socket, json!({ "type": "hello", "device": Uuid::from_u128(device), "tab": Uuid::from_u128(tab), "browser": "safari", "system": "mac", "can": ["play", "pause"] })).await;
    next_of(socket, "announced").await["id"].as_str().unwrap().to_owned()
}

/// The command a tab is sent next, answered as carried out.
async fn obeys(socket: &mut Socket) -> Value {
    let told = next_of(socket, "command").await;
    say(socket, json!({ "type": "answer", "id": told["id"], "ok": true })).await;
    told["command"].clone()
}

#[tokio::test]
async fn a_browsers_tabs_are_one_player_that_its_tab_playing_or_focused_last_obeys() {
    let server = server().await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut first = connect(&server, "sam-too").await;
    let mut second = connect(&server, "sam-too").await;
    let id = tab_hello(&mut first, 77, 1).await;
    assert_eq!(tab_hello(&mut second, 77, 2).await, id, "one id for the browser");
    // A browser with its tab beside.
    let mut elsewhere = connect(&server, "sam-too").await;
    let other = tab_hello(&mut elsewhere, 78, 3).await;
    assert_ne!(other, id);

    drain(&mut phone).await;
    let mut listing = connect(&server, "sam").await;
    let listed = next(&mut listing).await["targets"].as_array().unwrap().clone();
    assert_eq!(listed.len(), 2, "one row for each browser: {listed:?}");
    let row = |id: &str| listed.iter().find(|t| t["id"] == id).unwrap().clone();
    // With no record of the browser, when it was used is known once it is.
    assert_eq!(row(&id).get("used_at"), None, "{listed:?}");

    // Nothing plays, nothing focused: the tab that came last.
    say(&mut phone, json!({ "type": "command", "id": 1, "target": id, "command": { "type": "pause" } })).await;
    assert_eq!(obeys(&mut second).await, json!({ "type": "pause" }));
    assert_eq!(next_of(&mut phone, "done").await["id"], 1);
    // The first focused: it obeys.
    server.clock.advance(Duration::from_secs(120));
    say(&mut first, json!({ "type": "focus" })).await;
    let moved = next_of(&mut phone, "target").await;
    assert_eq!(moved["target"]["used_at"], "2026-11-18T11:08:40Z", "focus is use");
    say(&mut phone, json!({ "type": "command", "id": 2, "target": id, "command": { "type": "pause" } })).await;
    assert_eq!(obeys(&mut first).await, json!({ "type": "pause" }));
    assert_eq!(next_of(&mut phone, "done").await["id"], 2);
    // The second plays: it obeys, focused or not.
    say(
        &mut second,
        json!({ "type": "state", "state": { "playing": "playing", "work": Uuid::from_u128(7), "title": "Heat" } }),
    )
    .await;
    let playing = next_of(&mut phone, "target").await;
    assert_eq!(
        (playing["target"]["id"].as_str(), playing["target"]["state"]["title"].as_str()),
        (Some(id.as_str()), Some("Heat"))
    );
    say(&mut phone, json!({ "type": "command", "id": 3, "target": id, "command": { "type": "pause" } })).await;
    assert_eq!(obeys(&mut second).await, json!({ "type": "pause" }));
    assert_eq!(next_of(&mut phone, "done").await["id"], 3);

    // A tab going leaves the browser; its last takes it away.
    drop(second);
    let left = next_of(&mut phone, "target").await;
    assert_eq!(
        (left["target"]["id"].as_str(), &left["target"]["state"]),
        (Some(id.as_str()), &json!({ "playing": "idle" }))
    );
    drop(first);
    assert_eq!(next_of(&mut phone, "target_gone").await["id"], id.as_str());
}

#[tokio::test]
async fn a_players_name_and_reasons_are_worded_for_each_reader() {
    let server = server().await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;
    say(&mut laptop, json!({ "type": "hello", "device": Uuid::from_u128(99), "browser": "firefox", "system": "linux", "can": ["pause"] })).await;
    let id = next_of(&mut laptop, "announced").await["id"].clone();
    let listed = next_of(&mut phone, "target").await;
    assert_eq!(listed["target"]["name"], "Firefox on Linux");
    assert_eq!(
        (listed["target"]["browser"].clone(), listed["target"]["system"].clone()),
        (json!("firefox"), json!("linux"))
    );
    // A browser this server doesn't know is no browser it can name.
    let mut tablet = connect(&server, "sam-too").await;
    next(&mut tablet).await;
    say(
        &mut tablet,
        json!({ "type": "hello", "device": Uuid::from_u128(98), "browser": "netscape", "system": "ipad", "can": [] }),
    )
    .await;
    next_of(&mut tablet, "announced").await;
    assert_eq!(next_of(&mut phone, "target").await["target"]["name"], "A browser on iPad");

    // A command says how long it may still be carried out; a refusal's
    // reason is a code, worded for the remote.
    say(&mut phone, json!({ "type": "command", "id": 4, "target": id, "command": { "type": "pause" } })).await;
    let told = next_of(&mut laptop, "command").await;
    let within = told["within_ms"].as_u64().unwrap();
    assert!(within > 3000 && within <= 4000, "{told}");
    assert!(told["at_ms"].is_u64(), "{told}");
    // And a player is told the socket's clock at each check.
    assert!(next_of(&mut laptop, "clock").await["at_ms"].is_u64());
    say(&mut laptop, json!({ "type": "answer", "id": told["id"], "ok": false, "reason": "nothing_plays" })).await;
    let refused = next_of(&mut phone, "error").await;
    assert_eq!(
        (refused["id"].clone(), refused["code"].clone(), refused["message"].clone()),
        (json!(4), json!("conflict"), json!("Nothing plays on that player now."))
    );
}

#[tokio::test]
async fn the_socket_is_refused_signed_out_or_from_another_site() {
    let server = server().await;
    let mut request = format!("ws://{}/api/v1/remote", server.address).into_client_request().unwrap();
    request.headers_mut().insert("x-test-as", "nobody".parse().unwrap());
    let refused = tokio_tungstenite::connect_async(request).await.unwrap_err();
    assert!(refused.to_string().contains("401"), "{refused}");

    let mut request = format!("ws://{}/api/v1/remote", server.address).into_client_request().unwrap();
    request.headers_mut().insert("x-test-as", "sam".parse().unwrap());
    request.headers_mut().insert("origin", "http://evil.example".parse().unwrap());
    let refused = tokio_tungstenite::connect_async(request).await.unwrap_err();
    assert!(refused.to_string().contains("403"), "{refused}");
}

#[tokio::test]
async fn messages_that_cant_be_read_are_refused() {
    let server = server().await;
    let mut socket = connect(&server, "sam").await;
    next(&mut socket).await;
    say(&mut socket, json!({ "type": "self_destruct" })).await;
    assert_eq!(next(&mut socket).await["code"], "bad_request");
    socket.send(Message::Text("not json".into())).await.unwrap();
    assert_eq!(next(&mut socket).await["code"], "bad_request");
    say(&mut socket, json!({ "type": "state", "state": { "playing": "playing" } })).await;
    assert_eq!(next(&mut socket).await["code"], "bad_request", "a state before hello");

    hello(&mut socket, "Chrome on Mac").await;
    say(&mut socket, json!({ "type": "hello", "device": Uuid::from_u128(1), "name": "Again", "can": [] })).await;
    assert_eq!(next_of(&mut socket, "error").await["code"], "conflict", "one player per connection");
}

#[tokio::test]
async fn the_socket_closes_when_the_server_stops() {
    let server = server().await;
    let mut socket = connect(&server, "sam").await;
    next(&mut socket).await;
    server.api.stop();
    assert_eq!(next_of(&mut socket, "never").await, json!({ "closed": 1001 }));
}

#[test]
fn the_document_lists_the_sockets_messages() {
    let document: Value = serde_json::from_str(&api::openapi_json()).unwrap();
    let socket = &document["x-websockets"]["/api/v1/remote"];
    assert_eq!(socket["client"]["$ref"], "#/components/schemas/RemoteIn");
    assert_eq!(socket["server"]["$ref"], "#/components/schemas/RemoteOut");
    let schemas = &document["components"]["schemas"];
    for name in ["RemoteIn", "RemoteOut", "TargetInfo", "TargetState", "Command", "Capability", "TargetKind"] {
        assert!(schemas.get(name).is_some(), "{name} is in the document");
    }
    assert_eq!(document["paths"]["/api/v1/remote"]["get"]["x-access"], "session");
}

#[tokio::test]
async fn a_player_that_stops_answering_goes_from_the_list() {
    let server = server_checking(Duration::from_millis(100)).await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;
    let id = hello(&mut laptop, "Firefox on Linux").await;
    assert_eq!(next_of(&mut phone, "target").await["target"]["id"], id.as_str());
    // The laptop's lid shuts: it reads nothing more, so answers no ping.
    // The phone, read meanwhile, answers its own and stays.
    assert_eq!(next_of(&mut phone, "target_gone").await, json!({ "type": "target_gone", "id": id }));
    drop(laptop);
    quiet(&mut phone).await;
}

#[tokio::test]
async fn a_sign_in_that_cant_be_checked_now_keeps_the_socket() {
    let server = server_checking(Duration::from_millis(100)).await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    server.auth.unsure(true);
    server.auth.sign_out("sam");
    // Several checks pass: it stays open, answering pings as it's read.
    quiet(&mut phone).await;
    quiet(&mut phone).await;
    // Once it can be told, the ended sign-in closes it.
    server.auth.unsure(false);
    assert_eq!(next_of(&mut phone, "never").await, json!({ "closed": 4401 }));
}

#[tokio::test]
async fn a_sign_in_that_cant_be_checked_for_long_closes_the_socket() {
    let server = server_checking(Duration::from_millis(100)).await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    server.auth.unsure(true);
    quiet(&mut phone).await;
    // Unchecked this long, it's taken as ended: a sign-in ended meanwhile
    // isn't honoured for ever.
    server.clock.advance(api::UNCHECKED_AT_MOST);
    assert_eq!(next_of(&mut phone, "never").await, json!({ "closed": 4401 }));
}

#[tokio::test]
async fn a_player_that_goes_with_a_command_unanswered_says_so() {
    let server = server().await;
    let mut phone = connect(&server, "sam").await;
    next(&mut phone).await;
    let mut laptop = connect(&server, "sam-too").await;
    next(&mut laptop).await;
    let id = hello(&mut laptop, "Safari on Mac").await;
    say(&mut phone, json!({ "type": "command", "id": 9, "target": id, "command": { "type": "stop" } })).await;
    next_of(&mut laptop, "command").await;
    laptop.close(None).await.unwrap();
    let refused = next_of(&mut phone, "error").await;
    assert_eq!((refused["id"].clone(), refused["code"].clone()), (json!(9), json!("gone")));
}

#[tokio::test]
async fn refusals_name_the_command() {
    let server = server().await;
    let mut socket = connect(&server, "sam").await;
    next(&mut socket).await;
    // A command this server doesn't know.
    say(
        &mut socket,
        json!({ "type": "command", "id": 3, "target": Uuid::from_u128(1), "command": { "type": "rewind" } }),
    )
    .await;
    let refused = next(&mut socket).await;
    assert_eq!((refused["id"].clone(), refused["code"].clone()), (json!(3), json!("bad_request")));
    // Past the pace: each refused command is said, by its id, for the
    // remote waiting on it.
    for n in 0..60u64 {
        say(
            &mut socket,
            json!({ "type": "command", "id": 100 + n, "target": Uuid::from_u128(1), "command": { "type": "pause" } }),
        )
        .await;
    }
    let mut paced = Vec::new();
    while let Ok(Some(Ok(message))) = tokio::time::timeout(Duration::from_millis(300), socket.next()).await {
        let Message::Text(text) = message else { continue };
        let answer: Value = serde_json::from_str(&text).unwrap();
        if answer["message"] == "Too many messages. Slow down." {
            paced.push(answer["id"].as_u64().unwrap());
        }
    }
    // The clock stands still here: none is let through after the burst.
    assert!(paced.len() >= 20 && paced == (paced[0]..160).collect::<Vec<_>>(), "{paced:?}");
    // Other refusals, only the first of a run: a second on, 20 are let
    // through (each refused as unreadable), then 5 aren't.
    server.clock.advance(Duration::from_secs(1));
    for _ in 0..25 {
        socket.send(Message::Binary(vec![0; 8].into())).await.unwrap();
    }
    let mut codes = Vec::new();
    while let Ok(Some(Ok(message))) = tokio::time::timeout(Duration::from_millis(300), socket.next()).await {
        let Message::Text(text) = message else { continue };
        codes.push(serde_json::from_str::<Value>(&text).unwrap()["code"].as_str().unwrap().to_owned());
    }
    assert_eq!(codes.iter().filter(|c| *c == "bad_request").count(), 20, "{codes:?}");
    assert_eq!(codes.iter().filter(|c| *c == "too_many_requests").count(), 1, "{codes:?}");
}

#[tokio::test]
async fn a_client_past_its_pace_is_closed_however_it_spaces_its_messages() {
    let server = server().await;
    let mut socket = connect(&server, "sam").await;
    next(&mut socket).await;
    // Twice its pace: every other message is refused.
    let mut sent = 0;
    let closed = loop {
        server.clock.advance(Duration::from_millis(25));
        say(&mut socket, json!({ "type": "state", "state": { "playing": "idle" } })).await;
        sent += 1;
        assert!(sent < 1000, "still open");
        let next = tokio::time::timeout(Duration::from_millis(20), socket.next()).await;
        if let Ok(Some(Ok(Message::Close(frame)))) = next {
            break frame.map(|f| u16::from(f.code));
        }
    };
    assert_eq!(closed, Some(1008));
    // 40 at once, then 20 a second: about seven seconds of refusals.
    assert!((200..400).contains(&sent), "{sent}");
}

#[tokio::test]
async fn what_a_client_asks_counts_as_using_its_sign_in_and_the_timed_check_doesnt() {
    let server = server_checking(Duration::from_millis(100)).await;
    let mut socket = connect(&server, "sam").await;
    next(&mut socket).await;
    let connected = server.auth.used();
    // A few checks, answered as it reads.
    let _ = tokio::time::timeout(Duration::from_millis(350), async { while socket.next().await.is_some() {} }).await;
    assert_eq!(server.auth.used(), connected, "checks didn't use it");
    hello(&mut socket, "Laptop").await;
    assert_eq!(server.auth.used(), connected + 1);
}

#[tokio::test]
async fn a_client_that_keeps_on_past_its_pace_is_closed() {
    let server = server().await;
    let mut socket = connect(&server, "sam").await;
    next(&mut socket).await;
    for _ in 0..200 {
        if socket.send(Message::Binary(vec![0; 8].into())).await.is_err() {
            break;
        }
    }
    let mut refusals = 0;
    loop {
        let message = next(&mut socket).await;
        if message.get("closed").is_some() {
            assert_eq!(message["closed"], 1008);
            break;
        }
        refusals += 1;
    }
    // One for each message within its pace (more as the pace refills on a
    // slow machine), one when it ran out, and none for the rest.
    assert!(refusals < 100, "{refusals}");
}

#[tokio::test]
async fn a_socket_asking_whether_its_tab_is_still_there_carries_on_meanwhile() {
    let server = server().await;
    let tab = Uuid::from_u128(700);
    let hello_from_tab = json!({ "type": "hello", "device": Uuid::from_u128(99), "tab": tab, "can": ["pause"] });
    let mut left = connect(&server, "sam").await;
    next(&mut left).await;
    say(&mut left, hello_from_tab.clone()).await;
    let id = next_of(&mut left, "announced").await["id"].clone();

    // The tab connects again; its first socket, never read, doesn't answer
    // the ping for up to 2 s. Meanwhile the new socket is still told of
    // what changes.
    let mut again = connect(&server, "sam").await;
    next(&mut again).await;
    say(&mut again, hello_from_tab).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut other = connect(&server, "sam-too").await;
    next(&mut other).await;
    let other_id = hello(&mut other, "Kitchen").await;
    let first = next(&mut again).await;
    assert_eq!((first["type"].clone(), first["target"]["id"].clone()), (json!("target"), json!(other_id)), "{first}");
    // Told before it's announced: then, no answer, it takes the tab's place.
    assert_eq!(next_of(&mut again, "announced").await["id"], id);
}

#[tokio::test]
async fn a_socket_that_closes_while_asking_takes_no_tabs_place() {
    let server = server().await;
    let tab = Uuid::from_u128(800);
    let hello_from_tab = json!({ "type": "hello", "device": Uuid::from_u128(99), "tab": tab, "can": ["pause"] });
    let mut left = connect(&server, "sam").await;
    next(&mut left).await;
    say(&mut left, hello_from_tab.clone()).await;
    let id = next_of(&mut left, "announced").await["id"].clone();

    // It asks whether the first socket, never read, is still there, and
    // closes meanwhile: its close is seen, and it announces nothing.
    let mut again = connect(&server, "sam").await;
    next(&mut again).await;
    say(&mut again, hello_from_tab).await;
    again.close(None).await.unwrap();
    drop(again);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let listed = server.api.targets().list(&targets::Who { account: SAM.account, profile: SAM.profile });
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id.to_string(), id.as_str().unwrap(), "the first socket's still");
    let closed = tokio::time::timeout(Duration::from_millis(300), next_of(&mut left, "never")).await;
    assert!(closed.is_err(), "not replaced: {closed:?}");
}

#[tokio::test]
async fn a_duplicated_tabs_copy_is_closed_to_come_back_as_its_own() {
    let server = server().await;
    let tab = Uuid::from_u128(600);
    let hello_from_tab = json!({ "type": "hello", "device": Uuid::from_u128(99), "tab": tab, "can": ["pause"] });
    let mut original = connect(&server, "sam").await;
    next(&mut original).await;
    say(&mut original, hello_from_tab.clone()).await;
    let id = next_of(&mut original, "announced").await["id"].clone();

    // The copy says hello as the same tab while the original still answers
    // (read meanwhile, so its pings are answered): the copy is closed.
    let mut copy = connect(&server, "sam").await;
    next(&mut copy).await;
    say(&mut copy, hello_from_tab).await;
    let (closed, _) = tokio::join!(next_of(&mut copy, "never"), async {
        let _ = tokio::time::timeout(Duration::from_secs(3), next_of(&mut original, "never")).await;
    });
    assert_eq!(closed, json!({ "closed": 4409 }));
    let listed = server.api.targets().list(&targets::Who { account: SAM.account, profile: SAM.profile });
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id.to_string(), id.as_str().unwrap());
}

/// A request to the API as `who`, as the web client sends it.
async fn call(server: &Server, who: &str, method: &str, uri: &str, body: Option<Value>) -> (u16, Value) {
    use tower::ServiceExt;
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("x-requested-with", "web")
        .header("x-test-as", who);
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            axum::body::Body::from(body.to_string())
        }
        None => axum::body::Body::empty(),
    };
    let response = server.api.router().oneshot(request.body(body).unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let bytes = http_body_util::BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_browser_is_recorded_as_it_connects_and_listed_by_the_name_given() {
    let server = server_with_devices().await;
    let device = Uuid::from_u128(77);
    let path = format!("/api/v1/devices/{device}");
    assert_eq!(call(&server, "sam", "GET", &path, None).await.0, 404, "not connected yet");

    let mut tab = connect(&server, "sam-too").await;
    let id = tab_hello(&mut tab, 77, 1).await;
    let (status, recorded) = call(&server, "sam", "GET", &path, None).await;
    assert_eq!(status, 200, "{recorded}");
    assert_eq!(
        (&recorded["name"], &recorded["own_name"], &recorded["keeps_downloads"], &recorded["kind"]),
        (&json!("Safari on Mac"), &json!("Safari on Mac"), &json!(false), &json!("browser"))
    );
    // Recorded, but it keeps no downloads: the Downloads page doesn't list it.
    let (_, listed) = call(&server, "sam", "GET", "/api/v1/devices", None).await;
    assert_eq!(listed["devices"], json!([]), "{listed}");
    // Another account knows nothing of it.
    assert_eq!(call(&server, "alex", "GET", &path, None).await.0, 404);

    // Its record says when it was last used.
    let mut phone = connect(&server, "sam").await;
    let first = next(&mut phone).await;
    let row = first["targets"].as_array().unwrap().iter().find(|t| t["id"] == id.as_str()).unwrap().clone();
    assert_eq!(row["used_at"], "2026-11-18T11:06:40Z", "{row}");
    // Named, by a profile that manages the account's devices: listed so at once.
    let (status, named) = call(&server, "sam", "PATCH", &path, Some(json!({ "name": " Studio  Mac " }))).await;
    assert_eq!((status, &named["name"]), (200, &json!("Studio Mac")), "{named}");
    let renamed = next_of(&mut phone, "target").await;
    assert_eq!(renamed["target"]["name"], "Studio Mac");
    // Used a while later: its record keeps it, and a tab connecting again reads it.
    server.clock.advance(Duration::from_secs(600));
    say(&mut tab, json!({ "type": "focus" })).await;
    assert_eq!(next_of(&mut phone, "target").await["target"]["used_at"], "2026-11-18T11:16:40Z");
    let mut seen = 0;
    for _ in 0..50 {
        seen = call(&server, "sam", "GET", &path, None).await.1["seen"].as_i64().unwrap();
        if seen == 1_795_000_600_000 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(seen, 1_795_000_600_000);
    drop(tab);
    assert_eq!(next_of(&mut phone, "target_gone").await["id"], id.as_str());
    let mut again = connect(&server, "sam-too").await;
    assert_eq!(tab_hello(&mut again, 77, 2).await, id);
    let back = next_of(&mut phone, "target").await;
    assert_eq!(
        (&back["target"]["name"], &back["target"]["used_at"]),
        (&json!("Studio Mac"), &json!("2026-11-18T11:16:40Z"))
    );
}

#[tokio::test]
async fn any_profile_names_the_browser_it_uses_and_only_a_manager_others() {
    let server = server_with_devices().await;
    let (mine, theirs) = (Uuid::from_u128(77), Uuid::from_u128(78));
    let mut robins = connect(&server, "child").await;
    tab_hello(&mut robins, 77, 1).await;
    let mut sams = connect(&server, "sam").await;
    tab_hello(&mut sams, 78, 2).await;

    // Robin manages nothing, but names the browser Robin's tab is in.
    let (status, named) =
        call(&server, "child", "PATCH", &format!("/api/v1/devices/{mine}"), Some(json!({ "name": "Robin's iPad" })))
            .await;
    assert_eq!((status, &named["name"]), (200, &json!("Robin's iPad")), "{named}");
    // Not another browser, nor anything else of its own.
    let refused =
        call(&server, "child", "PATCH", &format!("/api/v1/devices/{theirs}"), Some(json!({ "name": "Mine now" })))
            .await;
    assert_eq!((refused.0, &refused.1["details"]["reason"]), (403, &json!("not_manager")));
    let refused = call(
        &server,
        "child",
        "PATCH",
        &format!("/api/v1/devices/{mine}"),
        Some(json!({ "name": "x", "remove_watched": true })),
    )
    .await;
    assert_eq!(refused.0, 403);
    assert_eq!(call(&server, "child", "DELETE", &format!("/api/v1/devices/{mine}"), None).await.0, 403);
    // Its tab gone, it isn't the browser Robin uses.
    drop(robins);
    let mut refused = 0;
    for _ in 0..100 {
        refused = call(&server, "child", "PATCH", &format!("/api/v1/devices/{mine}"), Some(json!({ "name": "Later" })))
            .await
            .0;
        if refused == 403 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(refused, 403);
    // Sam manages: any of the account's.
    let (status, named) =
        call(&server, "sam", "PATCH", &format!("/api/v1/devices/{mine}"), Some(json!({ "name": "Hall iPad" }))).await;
    assert_eq!((status, &named["name"]), (200, &json!("Hall iPad")));
    // Removed, its name goes with it.
    assert_eq!(call(&server, "sam", "DELETE", &format!("/api/v1/devices/{mine}"), None).await.0, 204);
    assert_eq!(call(&server, "sam", "GET", &format!("/api/v1/devices/{mine}"), None).await.0, 404);
}

/// Removed while a tab of it is open, a browser is listed by its own name;
/// recorded and named again, by the new one.
#[tokio::test]
async fn a_browser_removed_and_named_again_is_listed_by_its_new_name() {
    let server = server_with_devices().await;
    let device = Uuid::from_u128(77);
    let path = format!("/api/v1/devices/{device}");
    let mut tab = connect(&server, "sam").await;
    let id = tab_hello(&mut tab, 77, 1).await.parse::<Uuid>().unwrap();
    let who = targets::Who { account: SAM.account, profile: SAM.profile };
    let listed = || server.api.targets().find(&who, id).unwrap();
    for name in ["Studio", "Den"] {
        assert_eq!(call(&server, "sam", "PATCH", &path, Some(json!({ "name": name }))).await.0, 200);
        assert_eq!((listed().description.name.as_str(), listed().named), (name, true));
    }
    assert_eq!(call(&server, "sam", "DELETE", &path, None).await.0, 204);
    // Its own: worded by each client from its browser and system.
    assert_eq!((listed().description.name.as_str(), listed().named), ("", false));
    let downloads = server.downloads.as_ref().unwrap();
    let again = downloads.browser_connected(SAM.account, device, "Safari on Mac").await.unwrap().unwrap();
    // As new as its removal, which it undoes wherever that wasn't told.
    assert_eq!(again.naming, downloads.naming(SAM.account, Uuid::from_u128(5), false).await.unwrap());
    assert_eq!(call(&server, "sam", "PATCH", &path, Some(json!({ "name": "Hall" }))).await.0, 200);
    assert_eq!(listed().description.name, "Hall");

    // An app's device's name is never a browser's, whatever id it says.
    let app = Uuid::from_u128(6);
    downloads
        .app_device(server.db.write().await.unwrap(), SAM.account, app, "Swiftfin", "iPad", "ipad-1")
        .await
        .unwrap();
    let name = playback::downloads::DeviceChange { name: Some(Some("Kitchen".into())), remove_watched: None };
    downloads.change_device(SAM.account, app, name).await.unwrap();
    assert_eq!(downloads.naming(SAM.account, app, false).await.unwrap().chosen, None);
    assert_eq!(downloads.naming(SAM.account, app, true).await.unwrap().chosen.as_deref(), Some("Kitchen"));
}

/// A tab open but idle keeps its browser's record at the most an account
/// has (playback.md#an-accounts-devices).
#[tokio::test]
async fn an_idle_tabs_browser_isnt_the_one_to_make_way() {
    let server = server_with_devices().await;
    let path = format!("/api/v1/devices/{}", Uuid::from_u128(77));
    let mut tab = connect(&server, "sam").await;
    tab_hello(&mut tab, 77, 1).await;
    for n in 0..playback::downloads::DEVICES_AT_MOST as u128 {
        server.clock.advance(Duration::from_secs(1));
        let device = Uuid::from_u128(0x1000 + n);
        let downloads = server.downloads.as_ref().unwrap();
        assert!(downloads.browser_connected(SAM.account, device, "Chrome on Mac").await.unwrap().is_some());
    }
    assert_eq!(call(&server, "sam", "GET", &path, None).await.0, 200, "still recorded");
    let gone = format!("/api/v1/devices/{}", Uuid::from_u128(0x1000));
    assert_eq!(call(&server, "sam", "GET", &gone, None).await.0, 404, "the longest unseen without a tab");
}
