//! Live TV as Jellyfin's apps use it (jellyfin.md#live-tv), their calls
//! replayed as they make them, over an M3U playlist, its XMLTV guide and
//! MPEG-TS feeds served locally: the Live TV view and the user's access,
//! the channels a page at a time with their logos and what's on, the
//! guide by channels and time, recommended programs, playing a channel
//! (opened by `PlaybackInfo` or by `/LiveStreams/Open`) and stopping it,
//! which frees its connection at once, its stream read twice as LG's app
//! does, no connection free, a connection
//! taken over, a limited profile's channels, the setting for which
//! channels apps list, and a lineup of 25,000 channels paged.
//!
//! As of Swiftfin's `main` (its `ChannelLibraryViewModel`,
//! `ProgramsViewModel` and `LiveVideoPlayerManager`) and jellyfin-web's
//! `livetv` pages and `playbackmanager`, with Jellyfin's SDK's names for
//! the parameters.

#![allow(clippy::unwrap_used)]

use crate::shapes;
use crate::swiftfin::hiding;

use std::fmt::Write as _;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Path;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use context::{Context, ManualClock, SystemRandom};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live::tuning::{Allowed, Plays, Timings, Tuning, Viewer, Watch};
use live::{AppChannels, Live, ProviderChange, Seeing, SettingsChange};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const SWIFTFIN: &str = r#"MediaBrowser Client="Swiftfin iOS", Device="iPhone", DeviceId="iphone-1", Version="1.3.0""#;
const WEB: &str = r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="firefox-1", Version="10.11.0""#;
const LG: &str = r#"MediaBrowser Client="Jellyfin webOS", Device="LG Smart TV", DeviceId="webos-1", Version="1.2.2""#;
/// The clock's now: 2027-01-15, 08:00 UTC.
const NOW_SECS: u64 = 1_800_000_000;
/// A one-pixel PNG, the channels' logo.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8,
    6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0, 1, 0, 0, 5, 0, 1,
    0x0D, 0x0A, 0x2D, 0xB4, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// The guide: around now, EastEnders then a film on BBC One, football on
/// Sky Sports, Bluey on CBeebies; another film on BBC One three days on;
/// nothing for News 24.
const GUIDE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
<channel id="bbc1.uk"><display-name>BBC One</display-name></channel>
<channel id="skysports.uk"><display-name>Sky Sports</display-name></channel>
<channel id="cbeebies.uk"><display-name>CBeebies</display-name></channel>
<programme start="20270115073000 +0000" stop="20270115083000 +0000" channel="bbc1.uk"><title>EastEnders</title><sub-title>Episode 2</sub-title><desc>In the Square.</desc><category>Drama</category><episode-num system="xmltv_ns">0.1.</episode-num></programme>
<programme start="20270115083000 +0000" stop="20270115103000 +0000" channel="bbc1.uk"><title>The Great Escape</title><category>Movie</category><date>1963</date></programme>
<programme start="20270115070000 +0000" stop="20270115090000 +0000" channel="skysports.uk"><title>Football Live</title><category>Sports</category></programme>
<programme start="20270115075000 +0000" stop="20270115081000 +0000" channel="cbeebies.uk"><title>Bluey</title><category>Children</category></programme>
<programme start="20270118200000 +0000" stop="20270118220000 +0000" channel="bbc1.uk"><title>Zulu</title><category>Movie</category><date>1964</date></programme>
</tv>
"#;

/// What Jellyfin Web says it plays: MPEG-TS and MP4 with H.264 and AAC,
/// and HLS converted.
fn web_profile() -> Value {
    json!({
        "MaxStreamingBitrate": 120_000_000,
        "DirectPlayProfiles": [
            { "Container": "mp4,m4v", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac" },
            { "Container": "ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac" }
        ],
        "TranscodingProfiles": [
            { "Container": "ts", "Type": "Video", "Protocol": "hls", "VideoCodec": "h264", "AudioCodec": "aac" }
        ],
        "CodecProfiles": []
    })
}

/// What a player of MP4 alone says: no raw MPEG-TS.
fn mp4_profile() -> Value {
    json!({
        "DirectPlayProfiles": [{ "Container": "mp4", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac" }],
        "TranscodingProfiles": [
            { "Container": "ts", "Type": "Video", "Protocol": "hls", "VideoCodec": "h264", "AudioCodec": "aac" }
        ]
    })
}

async fn playlist(axum::extract::State(base): axum::extract::State<String>) -> String {
    let mut text = format!("#EXTM3U url-tvg=\"{base}/guide.xml\"\n");
    for (name, id, group, number) in [
        ("BBC One", "bbc1.uk", "UK| Entertainment", "1"),
        ("Sky Sports", "skysports.uk", "UK| Sport", "401"),
        ("CBeebies", "cbeebies.uk", "UK| Kids", "201"),
        ("News 24", "news24.uk", "News", "501"),
    ] {
        let key: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let _ = writeln!(
            text,
            "#EXTINF:-1 tvg-id=\"{id}\" tvg-chno=\"{number}\" tvg-logo=\"{base}/logo.png\" group-title=\"{group}\",{name}\n\
             {base}/s/{key}.ts"
        );
    }
    text
}

async fn guide() -> Response {
    ([("content-type", "application/xml")], GUIDE).into_response()
}

async fn logo() -> Response {
    ([("content-type", "image/png")], PNG).into_response()
}

/// A feed: a picture's packets every 20 ms, for as long as it's read.
pub(crate) async fn feed(Path(_name): Path<String>) -> Response {
    let body = futures_util::stream::unfold(0u8, |n| async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let chunk = live_api::ts::fake::gop(n, 3);
        Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(chunk)), n.wrapping_add(1)))
    });
    ([("content-type", "video/mp2t")], Body::from_stream(body)).into_response()
}

struct Server {
    _dir: tempfile::TempDir,
    router: Router,
    address: std::net::SocketAddr,
    db: db::Db,
    live: Live,
    accounts: accounts::Accounts,
    tuning: Tuning,
    provider: Uuid,
    limits: limits::ProfileLimits,
    /// While set, a feed asked for doesn't answer: its channel is starting.
    held: Arc<AtomicBool>,
}

/// What a profile sees of Live TV, by its limits, as the server reads it.
struct LiveAllowed(limits::Seer);

impl Allowed for LiveAllowed {
    fn seeing<'a>(
        &'a self,
        profile: Uuid,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Seeing>, String>> + Send + 'a>> {
        Box::pin(async move {
            let live = self.0.effective(profile, false).await.map_err(|err| err.to_string())?.live;
            Ok(live.watch.then_some(Seeing { profile, groups: live.groups }))
        })
    }
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let held = Arc::new(AtomicBool::new(false));
    let feeds = Router::new()
        .route("/list.m3u", get(playlist))
        .route("/guide.xml", get(guide))
        .route("/logo.png", get(logo))
        .route(
            "/s/{name}",
            get({
                let held = held.clone();
                async move |name| {
                    while held.load(Ordering::SeqCst) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    feed(name).await
                }
            }),
        )
        .with_state(base.clone());
    tokio::spawn(async move { axum::serve(listener, feeds).await });

    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW_SECS));
    let context = Context::new(clock, Arc::new(SystemRandom));
    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    let connections =
        Connections::new(context.clone(), db.clone(), registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let live = Live::with(context.clone(), db.clone(), connections.clone(), Some(blobs.clone()), Vec::new());
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({ "address": format!("{base}/list.m3u") });
    let info = connections.store().create(m3u.as_ref(), "IPTV", &[Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    // One connection: a second channel needs the first's.
    live.change_provider(info.id, ProviderChange { connection_limit: Some(1), ..ProviderChange::default() })
        .await
        .unwrap();
    for guide in live.guides().await.unwrap() {
        live.refresh_guide(guide.id).await.unwrap();
    }
    let timings = Timings {
        tune_wait: Duration::from_secs(3),
        first_bytes: Duration::from_secs(3),
        sweep_every: Duration::from_secs(3600),
        retry_every: Duration::from_secs(3600),
        ..Timings::default()
    };
    let tuning = Tuning::new(live.clone(), dir.path().join("cache/live"), None, timings);

    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let code = accounts.setup_code().await.unwrap().unwrap();
    accounts.setup(&code, "sam", PASSWORD, None, &device).await.unwrap();
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let seer = limits::Seer::new(profile_limits.clone(), Arc::new(accounts.clone()));
    tuning.set_allowed(Arc::new(LiveAllowed(seer.clone())));
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog,
        playback,
        Some(blobs),
        seer,
        &[5; 32],
        i18n::ServerLanguage::new(),
    )
    .with_live(tuning.clone());
    tokio::spawn(jellyfin.clone().tell_live_endings(tuning.endings()));
    let router = jellyfin.router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn({
        let router = router.clone();
        async move { axum::serve(listener, router).await }
    });
    Server { _dir: dir, router, address, db, live, accounts, tuning, provider: info.id, limits: profile_limits, held }
}

async fn json_of(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

impl Server {
    /// Waits until `channel` holds a connection, or (`holds` false) lets it
    /// go.
    async fn until_held(&self, channel: &str, holds: bool) {
        while self.tuning.in_use(self.provider).iter().any(|c| c.channel.as_deref() == Some(channel)) != holds {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Watches `channel` in the web client as `user`, an administrator
    /// there, by taking over the one connection.
    async fn take_over(&self, user: &str, channel: &str) {
        let profile = Uuid::parse_str(user).unwrap();
        let account: Uuid = sqlx::query_scalar("SELECT account_id FROM profiles WHERE id = ?1")
            .bind(profile)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        let watch = |take_over| Watch {
            viewer: Viewer { account, profile, admin: true, name: "Sam".into() },
            channel: Uuid::parse_str(channel).unwrap(),
            device: Uuid::from_u128(77),
            client: playback::Client::default(),
            address: None,
            small: false,
            plays: Plays {
                ts: true,
                video: vec!["h264".into()],
                audio: vec!["aac".into()],
                max_height: None,
                max_kbps: None,
            },
            take_over,
            replaces: None,
            streams: None,
            uncounted: Vec::new(),
            asked: None,
        };
        let Err(live::tuning::TuneError::NoConnectionFree(busy)) = self.tuning.watch(watch(None)).await else {
            panic!("one connection, in use")
        };
        self.tuning.watch(watch(Some(busy[0].connection))).await.unwrap();
    }

    async fn sql(&self, sql: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn send(&self, app: &str, token: Option<&str>, method: Method, uri: &str, body: Option<Value>) -> Response {
        let authorization = match token {
            Some(token) => format!(r#"{app}, Token="{token}""#),
            None => app.to_owned(),
        };
        let mut request = Request::builder().method(method).uri(uri).header("authorization", authorization);
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.router.clone().oneshot(request.body(body).unwrap()).await.unwrap()
    }

    /// A GET that must answer 200 with JSON.
    async fn get(&self, app: &str, token: &str, uri: &str) -> Value {
        let answer = self.send(app, Some(token), Method::GET, uri, None).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        json_of(answer).await
    }

    /// Checks that each of `table` finds these, by name and in this order,
    /// and counts them.
    async fn finds(&self, app: &str, token: &str, table: &[(String, &[&str])]) {
        for (uri, found) in table {
            let answer = self.get(app, token, uri).await;
            assert_eq!(names(answer["Items"].as_array().unwrap()), *found, "{uri}");
            assert_eq!(answer["TotalRecordCount"], found.len(), "{uri}");
        }
    }

    /// A list's items, each checked against Jellyfin's model.
    async fn items(&self, app: &str, token: &str, uri: &str) -> Vec<Value> {
        let answer = self.get(app, token, uri).await;
        shapes::check("BaseItemDtoQueryResult", &answer);
        let items = answer["Items"].as_array().unwrap().clone();
        for item in &items {
            check_item(item);
        }
        items
    }

    /// Signs Sam in from `app`: the token, and the user's id.
    async fn sign_in(&self, app: &str) -> (String, String) {
        let body = json!({ "Username": "sam", "Pw": PASSWORD });
        let answer = self.send(app, None, Method::POST, "/Users/AuthenticateByName", Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json_of(answer).await;
        (answer["AccessToken"].as_str().unwrap().to_owned(), answer["User"]["Id"].as_str().unwrap().to_owned())
    }

    /// What the app can do, said as it starts: media control and messages.
    async fn capabilities(&self, app: &str, token: &str) {
        let uri = "/Sessions/Capabilities?playableMediaTypes=Video&supportedCommands=DisplayMessage\
                   &supportedCommands=PlayState&supportsMediaControl=true";
        let said = self.send(app, Some(token), Method::POST, uri, None).await;
        assert_eq!(said.status(), StatusCode::NO_CONTENT);
    }

    /// The channels by name, as Sam sees them.
    async fn channel(&self, name: &str) -> String {
        let seeing = Seeing { profile: Uuid::nil(), groups: None };
        let page = self.live.channels_for(&seeing, &live::Filter::default(), None, 200).await.unwrap();
        page.items.into_iter().find(|c| c.name == name).unwrap().id.simple().to_string()
    }

    async fn group(&self, name: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM live_groups WHERE name = ?1")
            .bind(name)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// Plays `channel` as Jellyfin Web does: `PlaybackInfo`, opened at
    /// once. The `PlaybackInfo` answer.
    async fn play(&self, app: &str, token: &str, user: &str, channel: &str) -> Value {
        let uri = format!(
            "/Items/{channel}/PlaybackInfo?UserId={user}&StartTimeTicks=0&IsPlayback=true&AutoOpenLiveStream=true&MaxStreamingBitrate=120000000"
        );
        let body = json!({ "DeviceProfile": web_profile(), "AutoOpenLiveStream": true, "IsPlayback": true });
        let answer = self.send(app, Some(token), Method::POST, &uri, Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json_of(answer).await;
        shapes::check("PlaybackInfoResponse", &answer);
        answer
    }
}

/// An item, checked against Jellyfin's model, its program and watch
/// state too.
fn check_item(item: &Value) {
    shapes::check("BaseItemDto", item);
    if let Some(program) = item.get("CurrentProgram") {
        shapes::check("BaseItemDto", program);
    }
    if let Some(data) = item.get("UserData") {
        shapes::check("UserItemDataDto", data);
    }
}

fn names(items: &[Value]) -> Vec<&str> {
    items.iter().map(|i| i["Name"].as_str().unwrap()).collect()
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn socket(s: &Server, token: &str) -> Socket {
    let request = format!("ws://{}/socket?api_key={token}", s.address).into_client_request().unwrap();
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// The next message the app is sent past `ForceKeepAlive`s (5 s at most).
async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap();
        let value: Value = match message {
            Some(Ok(Message::Text(text))) => serde_json::from_str(&text).unwrap(),
            Some(Ok(_)) => continue,
            other => panic!("the socket closed: {other:?}"),
        };
        if value["MessageType"] != "ForceKeepAlive" {
            return value;
        }
    }
}

#[tokio::test]
async fn swiftfin_lists_the_channels_and_the_guide() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;

    // Live TV is a view, and the user may watch it.
    let views = s.items(SWIFTFIN, &token, &format!("/UserViews?userId={user}")).await;
    let view = views.iter().find(|v| v["CollectionType"] == "livetv").unwrap();
    assert_eq!(view["Type"], "UserView");
    assert_eq!(view["Name"], "Live TV");
    let opened = s.get(SWIFTFIN, &token, &format!("/Items/{}", view["Id"].as_str().unwrap())).await;
    assert_eq!(opened["CollectionType"], "livetv");
    let me = s.get(SWIFTFIN, &token, "/Users/Me").await;
    assert_eq!(me["Policy"]["EnableLiveTvAccess"], true);
    assert_eq!(me["Policy"]["EnableLiveTvManagement"], false, "no recording buttons");
    let info = s.get(SWIFTFIN, &token, "/LiveTv/Info").await;
    shapes::check("LiveTvInfo", &info);
    shapes::check("LiveTvServiceInfo", &info["Services"][0]);
    assert_eq!(info["IsEnabled"], true);
    assert_eq!(info["EnabledUsers"], json!([user]));
    let guide = s.get(SWIFTFIN, &token, "/LiveTv/GuideInfo").await;
    shapes::check("GuideInfo", &guide);
    assert!(guide["StartDate"].as_str().unwrap().starts_with("2027-01-15T08:00:00"));
    assert!(guide["EndDate"].as_str().unwrap().starts_with("2027-01-22T08:00:00"), "7 days ahead");

    // The channels, in Group order, with what's on now and their logos
    // (ChannelLibraryViewModel).
    let uri = format!(
        "/LiveTv/Channels?userId={user}&startIndex=0&limit=100&enableImageTypes=Primary&fields=ChannelInfo\
         &enableUserData=false&sortBy=SortName"
    );
    let page = s.get(SWIFTFIN, &token, &uri).await;
    assert_eq!(page["TotalRecordCount"], 4);
    let channels = s.items(SWIFTFIN, &token, &uri).await;
    assert_eq!(names(&channels), ["BBC One", "Sky Sports", "CBeebies", "News 24"]);
    let bbc = &channels[0];
    assert_eq!(bbc["Type"], "TvChannel");
    assert_eq!(bbc["ChannelType"], "TV");
    assert_eq!(bbc["Number"], "1");
    assert_eq!(bbc["CurrentProgram"]["Name"], "EastEnders");
    assert_eq!(bbc["CurrentProgram"]["EpisodeTitle"], "Episode 2");
    assert_eq!(bbc["CurrentProgram"]["IsSeries"], true);
    assert_eq!(bbc["CurrentProgram"]["StartDate"], "2027-01-15T07:30:00.0000000Z");
    assert!(channels[3].get("CurrentProgram").is_none(), "News 24 has no guide");
    let tag = bbc["ImageTags"]["Primary"].as_str().unwrap();
    assert!(!tag.contains("logo") && !tag.contains("http"), "a tag, never the logo's address: {tag}");
    // The logo, loaded as apps load pictures: without a token.
    let id = bbc["Id"].as_str().unwrap();
    let logo = s.send(SWIFTFIN, None, Method::GET, &format!("/Items/{id}/Images/Primary?tag={tag}"), None).await;
    assert_eq!(logo.status(), StatusCode::OK);
    assert_eq!(logo.headers()["content-type"], "image/png");
    assert_eq!(logo.into_body().collect().await.unwrap().to_bytes().as_ref(), PNG);
    // A page of them.
    let second = s.items(SWIFTFIN, &token, "/LiveTv/Channels?startIndex=1&limit=2").await;
    assert_eq!(names(&second), ["Sky Sports", "CBeebies"]);
    // A channel by itself, and as an item.
    let one = s.get(SWIFTFIN, &token, &format!("/LiveTv/Channels/{id}")).await;
    check_item(&one);
    assert_eq!(one["Name"], "BBC One");
    let item = s.get(SWIFTFIN, &token, &format!("/Users/{user}/Items/{id}")).await;
    assert_eq!(item["Type"], "TvChannel");
    // Sports, by the group's name.
    let sports = s.items(SWIFTFIN, &token, "/LiveTv/Channels?isSports=true").await;
    assert_eq!(names(&sports), ["Sky Sports"]);
    // Radio: none.
    assert!(s.items(SWIFTFIN, &token, "/LiveTv/Channels?type=Radio").await.is_empty());

    // The guide for those channels, from now on (ChannelLibraryViewModel's
    // programs), asked by body.
    let ids: Vec<&str> = channels.iter().map(|c| c["Id"].as_str().unwrap()).collect();
    let body = json!({
        "ChannelIds": ids,
        "UserId": user,
        "MinEndDate": "2027-01-15T08:00:00.000Z",
        "MaxStartDate": "2027-01-15T12:00:00.000Z",
        "SortBy": ["StartDate"],
        "EnableUserData": false
    });
    let answer = s.send(SWIFTFIN, Some(&token), Method::POST, "/LiveTv/Programs", Some(body)).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let programs = json_of(answer).await;
    shapes::check("BaseItemDtoQueryResult", &programs);
    let programs = programs["Items"].as_array().unwrap().clone();
    programs.iter().for_each(check_item);
    assert_eq!(names(&programs), ["Football Live", "EastEnders", "Bluey", "The Great Escape"], "by start");
    let film = programs.iter().find(|p| p["Name"] == "The Great Escape").unwrap();
    assert_eq!(film["Type"], "Program");
    assert_eq!(film["IsMovie"], true);
    assert_eq!(film["ChannelId"], id);
    assert_eq!(film["ChannelName"], "BBC One");
    assert_eq!(film["ChannelPrimaryImageTag"], tag);
    assert_eq!(film["RunTimeTicks"], 2 * 3600 * 10_000_000_i64);

    // Jellyfin Web's guide: by query, the channels joined by commas.
    let uri = format!(
        "/LiveTv/Programs?UserId={user}&MaxStartDate=2027-01-15T09:00:00.000Z&MinEndDate=2027-01-15T08:00:00.000Z\
         &channelIds={}&ImageTypeLimit=1&EnableImages=false&SortBy=StartDate&EnableTotalRecordCount=false",
        ids[..2].join(",")
    );
    let web = s.items(WEB, &token, &uri).await;
    assert_eq!(names(&web), ["Football Live", "EastEnders", "The Great Escape"]);

    // Upcoming films (ProgramsViewModel), and what's on now
    // (`/LiveTv/Programs/Recommended`, On Now).
    let movies = s
        .items(SWIFTFIN, &token, &format!("/LiveTv/Programs?userId={user}&hasAired=false&isMovie=true&limit=20"))
        .await;
    // The next hours are read first; a page they don't fill, further.
    assert_eq!(names(&movies), ["The Great Escape", "Zulu"]);
    let next = s.items(SWIFTFIN, &token, "/LiveTv/Programs?hasAired=false&isMovie=true&limit=1").await;
    assert_eq!(names(&next), ["The Great Escape"]);
    let after = s.items(SWIFTFIN, &token, "/LiveTv/Programs?hasAired=false&isMovie=true&startIndex=1&limit=1").await;
    assert_eq!(names(&after), ["Zulu"]);
    let sports = s.items(SWIFTFIN, &token, "/LiveTv/Programs?isSports=true&hasAired=false").await;
    assert_eq!(names(&sports), ["Football Live"]);
    let kids = s.items(SWIFTFIN, &token, "/LiveTv/Programs?isKids=true").await;
    assert_eq!(names(&kids), ["Bluey"]);
    let on_now = s
        .items(WEB, &token, &format!("/LiveTv/Programs/Recommended?userId={user}&IsAiring=true&limit=24&ImageTypeLimit=1&EnableImageTypes=Primary,Thumb,Backdrop&EnableTotalRecordCount=false&Fields=ChannelInfo,PrimaryImageAspectRatio"))
        .await;
    assert_eq!(names(&on_now), ["EastEnders", "Football Live", "Bluey"], "in the channels' order");
    let coming = s.items(WEB, &token, "/LiveTv/Programs/Recommended?HasAired=false&limit=16").await;
    assert_eq!(
        names(&coming),
        ["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu"],
        "by when they start"
    );
    let counted = s.get(WEB, &token, "/LiveTv/Programs?isMovie=true&EnableTotalRecordCount=false&limit=5").await;
    assert_eq!(counted["TotalRecordCount"], 2, "those listed, uncounted");

    // A program again, by its id, and as an item.
    let program = film["Id"].as_str().unwrap();
    let again = s.get(SWIFTFIN, &token, &format!("/LiveTv/Programs/{program}")).await;
    assert_eq!(again["Name"], "The Great Escape");
    let item = s.get(WEB, &token, &format!("/Users/{user}/Items/{program}")).await;
    assert_eq!(item["Type"], "Program");

    // A server that doesn't record: no recordings or timers, and apps
    // carry on (live_recordings.rs records).
    for uri in [
        format!("/LiveTv/Recordings?userId={user}&isInProgress=true"),
        "/LiveTv/Recordings/Series".to_owned(),
        "/LiveTv/Recordings/Folders".to_owned(),
        "/LiveTv/Timers?isActive=false&isScheduled=true".to_owned(),
        "/LiveTv/SeriesTimers?sortBy=SortName".to_owned(),
    ] {
        let answer = s.get(WEB, &token, &uri).await;
        assert_eq!(answer["TotalRecordCount"], 0, "{uri}");
    }
}

#[tokio::test]
async fn swiftfin_plays_a_program_on_its_channel() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let bbc = s.channel("BBC One").await;
    let on_now = s.items(SWIFTFIN, &token, "/LiveTv/Programs/Recommended?isAiring=true").await;
    let program = on_now.iter().find(|p| p["Name"] == "EastEnders").unwrap();
    let program_id = program["Id"].as_str().unwrap();
    assert_eq!(program["ChannelId"], bbc.as_str());

    // A program plays on its channel, which Swiftfin finds by `Ids`
    // (`BaseItemDto.getChannel`), as `/LiveTv/Channels` gives it.
    let found = s.items(SWIFTFIN, &token, &format!("/Items?ids={bbc}")).await;
    assert_eq!(found.len(), 1);
    assert_eq!((found[0]["Id"].as_str(), found[0]["Type"].as_str()), (Some(bbc.as_str()), Some("TvChannel")));
    assert_eq!(found[0]["ChannelType"], "TV");
    assert_eq!(found[0]["CurrentProgram"]["Name"], "EastEnders");
    // Programs too, in the order asked; neither when other kinds are.
    let both = s.items(SWIFTFIN, &token, &format!("/Items?ids={program_id},{bbc}")).await;
    assert_eq!(names(&both), ["EastEnders", "BBC One"]);
    for asked in [
        "includeItemTypes=Movie",
        "excludeItemTypes=TvChannel,Program",
        "filters=IsFavorite",
        "searchTerm=bbc",
        "genres=Drama",
        "mediaTypes=Audio",
    ] {
        let uri = format!("/Items?ids={bbc}&{asked}");
        assert!(s.items(SWIFTFIN, &token, &uri).await.is_empty(), "{uri}");
    }
    let channels =
        s.items(SWIFTFIN, &token, &format!("/Items?ids={bbc},{program_id}&includeItemTypes=TvChannel")).await;
    assert_eq!(names(&channels), ["BBC One"]);
    // A program by any of Jellyfin's names for one, as jellyfin-web has it.
    for (asked, found) in [
        ("includeItemTypes=LiveTvProgram", &["EastEnders"][..]),
        ("includeItemTypes=TvProgram", &["EastEnders"]),
        ("includeItemTypes=Program", &["EastEnders"]),
        ("includeItemTypes=LiveTvProgram,TvChannel", &["BBC One", "EastEnders"]),
        ("includeItemTypes=LiveTvChannel", &["BBC One"]),
        ("excludeItemTypes=LiveTvProgram", &["BBC One"]),
        ("excludeItemTypes=LiveTvProgram,TvChannel", &[]),
        ("excludeItemTypes=LiveTvProgram&includeItemTypes=LiveTvProgram", &["EastEnders"]),
    ] {
        let uri = format!("/Items?ids={bbc},{program_id}&{asked}");
        assert_eq!(names(&s.items(SWIFTFIN, &token, &uri).await), found, "{uri}");
    }
    for asked in ["mediaTypes=Video", "isHd=false"] {
        let uri = format!("/Items?ids={bbc}&{asked}");
        assert_eq!(names(&s.items(SWIFTFIN, &token, &uri).await), ["BBC One"], "{uri}");
    }

    // What a channel can't be isn't listed, a program as the guide has it.
    for (asked, found) in [
        ("isMovie=true", &[][..]),
        ("isMovie=false", &["BBC One", "EastEnders"]),
        ("isSports=true", &[]),
        ("isNews=true", &[]),
        ("isKids=true", &[]),
        ("isSeries=true", &["EastEnders"]),
        ("isSeries=false", &["BBC One"]),
        ("hasParentalRating=true", &[]),
        ("hasParentalRating=false", &["BBC One", "EastEnders"]),
        ("maxOfficialRating=PG", &["BBC One", "EastEnders"]),
        ("parentIndexNumber=1", &["EastEnders"]),
        ("parentIndexNumber=2", &[]),
        ("imageTypes=Primary", &["BBC One"]),
        ("imageTypes=Backdrop", &[]),
        ("audioLanguages=eng", &[]),
        ("subtitleLanguages=eng", &[]),
        ("hasThemeSong=true", &[]),
        ("is3D=true", &[]),
        ("artists=Queen", &[]),
        ("isUnaired=true", &[]),
        ("hasThemeSong=false&is3D=false&isKids=false&isMissing=false", &["BBC One", "EastEnders"]),
    ] {
        let uri = format!("/Items?ids={bbc},{program_id}&{asked}");
        assert_eq!(names(&s.items(SWIFTFIN, &token, &uri).await), found, "{uri}");
    }
    let guide = s.items(SWIFTFIN, &token, "/LiveTv/Programs?hasAired=false").await;
    for (flag, title) in [("isKids", "Bluey"), ("isSports", "Football Live"), ("isMovie", "Zulu")] {
        let id = guide.iter().find(|p| p["Name"] == title).unwrap()["Id"].as_str().unwrap();
        for (asked, found) in [("true", &[title][..]), ("false", &["BBC One"])] {
            let uri = format!("/Items?ids={bbc},{id}&{flag}={asked}");
            assert_eq!(names(&s.items(SWIFTFIN, &token, &uri).await), found, "{uri}");
        }
    }
    let uri = format!("/Items?ids={bbc},{program_id}&excludeItemIds={bbc}");
    assert_eq!(names(&s.items(SWIFTFIN, &token, &uri).await), ["EastEnders"]);

    // Opened, the channel has the media source it plays from
    // (`MediaPlaybackConfiguration.mediaSource(in:)`).
    let channel = s.get(SWIFTFIN, &token, &format!("/Items/{bbc}?userId={user}")).await;
    check_item(&channel);
    let source = &channel["MediaSources"][0];
    shapes::check("MediaSourceInfo", source);
    assert_eq!(source["RequiresOpening"], true);
    assert_eq!(source["IsInfiniteStream"], true);
    let listed = s.items(SWIFTFIN, &token, &format!("/Items?ids={bbc}&fields=MediaSources")).await;
    assert_eq!(listed[0]["MediaSources"][0]["Id"], source["Id"]);

    // `PlaybackInfo` as Swiftfin posts it for a channel: opened at once,
    // no media source named.
    let body = json!({
        "AutoOpenLiveStream": true,
        // Its mpv player's, which plays MPEG-TS as it is.
        "DeviceProfile": {
            "DirectPlayProfiles": [{
                "Type": "Video", "Container": "mkv,mov,mp4,mpegts,ts", "VideoCodec": "h264,hevc,mpeg2video",
                "AudioCodec": "aac,ac3,eac3,mp2,mp3"
            }],
            "TranscodingProfiles": [{ "Type": "Video", "Protocol": "hls", "Container": "mp4", "VideoCodec": "h264", "AudioCodec": "aac" }],
            "SubtitleProfiles": [{ "Format": "subrip", "Method": "Embed" }, { "Format": "vtt", "Method": "External" }]
        },
        "MaxStreamingBitrate": 40_000_000,
        "UserId": user,
        "AudioStreamIndex": -1,
        "SubtitleStreamIndex": -1,
    });
    let answer = s.send(SWIFTFIN, Some(&token), Method::POST, &format!("/Items/{bbc}/PlaybackInfo"), Some(body)).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let info = json_of(answer).await;
    shapes::check("PlaybackInfoResponse", &info);
    assert!(info["PlaySessionId"].is_string(), "{info}");
    let live_stream = info["MediaSources"][0]["LiveStreamId"].as_str().unwrap().to_owned();
    assert_eq!(s.tuning.sessions(), 1);
    let closed = s
        .send(SWIFTFIN, Some(&token), Method::POST, &format!("/LiveStreams/Close?liveStreamId={live_stream}"), None)
        .await;
    assert_eq!(closed.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.tuning.sessions(), 0);
}

#[tokio::test]
async fn a_channel_plays_and_stopping_frees_its_connection_at_once() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let bbc = s.channel("BBC One").await;

    // Opened by `PlaybackInfo`, as Jellyfin Web and Swiftfin ask.
    let info = s.play(WEB, &token, &user, &bbc).await;
    let source = &info["MediaSources"][0];
    shapes::check("MediaSourceInfo", source);
    assert_eq!(source["IsInfiniteStream"], true);
    assert_eq!(source["RequiresOpening"], false, "opened");
    assert_eq!(source["RequiresClosing"], true);
    assert_eq!(source["SupportsDirectStream"], true, "the raw MPEG-TS: the device plays it");
    assert_eq!(source["SupportsDirectPlay"], false);
    assert_eq!(source["Container"], "ts");
    let live_stream = source["LiveStreamId"].as_str().unwrap().to_owned();
    let source_id = source["Id"].as_str().unwrap();
    assert_eq!(info["PlaySessionId"], live_stream.as_str());
    assert!(!source.to_string().contains("127.0.0.1"), "never the provider's address: {source}");
    assert_eq!(s.tuning.sessions(), 1);
    assert_eq!(s.tuning.tuners(), 1);

    // The stream, as Jellyfin Web asks for it, and as Swiftfin's player
    // does, with no token: the live stream's id stands for it.
    for uri in [
        format!(
            "/Videos/{bbc}/stream.ts?Static=true&mediaSourceId={source_id}&deviceId=firefox-1&api_key={token}&LiveStreamId={live_stream}"
        ),
        format!("/Videos/{bbc}/stream?static=true&mediaSourceId={source_id}&liveStreamId={live_stream}"),
    ] {
        let answer = s.send(WEB, None, Method::GET, &uri, None).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        assert_eq!(answer.headers()["content-type"], "video/mp2t");
        let mut body = answer.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(5), body.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(first[0], 0x47, "MPEG-TS");
    }
    // Another's id opens nothing.
    let wrong = format!("/Videos/{bbc}/stream?static=true&liveStreamId={}", "0".repeat(32));
    assert_eq!(s.send(WEB, None, Method::GET, &wrong, None).await.status(), StatusCode::NOT_FOUND);

    // Reports keep the session; a stop leaves it, and the connection goes.
    let report = json!({ "ItemId": bbc, "MediaSourceId": source_id, "PlaySessionId": live_stream, "LiveStreamId": live_stream, "PositionTicks": 0, "IsPaused": false, "PlayMethod": "DirectStream" });
    for path in ["/Sessions/Playing", "/Sessions/Playing/Progress"] {
        let reported = s.send(WEB, Some(&token), Method::POST, path, Some(report.clone())).await;
        assert_eq!(reported.status(), StatusCode::NO_CONTENT, "{path}");
    }
    let ping = format!("/Sessions/Playing/Ping?playSessionId={live_stream}");
    assert_eq!(s.send(WEB, Some(&token), Method::POST, &ping, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.tuning.sessions(), 1);
    // A late stop for another item that named the same play session isn't
    // this channel's.
    let mut other = report.clone();
    other["ItemId"] = json!(s.channel("CBeebies").await);
    s.send(WEB, Some(&token), Method::POST, "/Sessions/Playing/Stopped", Some(other)).await;
    assert_eq!(s.tuning.sessions(), 1);
    let stopped = s.send(WEB, Some(&token), Method::POST, "/Sessions/Playing/Stopped", Some(report)).await;
    assert_eq!(stopped.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.tuning.sessions(), 0);
    assert_eq!(s.tuning.tuners(), 0, "stopped at once, not lingering");

    // Opened by `/LiveStreams/Open`, as Jellyfin Web does when the source
    // asks to be.
    let uri = format!("/Items/{bbc}/PlaybackInfo?UserId={user}");
    let info = s.send(WEB, Some(&token), Method::POST, &uri, Some(json!({ "DeviceProfile": web_profile() }))).await;
    let info = json_of(info).await;
    let source = &info["MediaSources"][0];
    shapes::check("MediaSourceInfo", source);
    assert_eq!(source["RequiresOpening"], true);
    assert!(source.get("LiveStreamId").is_none());
    assert_eq!(s.tuning.sessions(), 0, "nothing opened yet");
    let open = format!(
        "/LiveStreams/Open?UserId={user}&PlaySessionId={}&OpenToken={}&ItemId={bbc}",
        info["PlaySessionId"].as_str().unwrap(),
        source["OpenToken"].as_str().unwrap()
    );
    let opened = s.send(WEB, Some(&token), Method::POST, &open, Some(json!({ "DeviceProfile": web_profile() }))).await;
    assert_eq!(opened.status(), StatusCode::OK);
    let opened = json_of(opened).await;
    shapes::check("LiveStreamResponse", &opened);
    shapes::check("MediaSourceInfo", &opened["MediaSource"]);
    let live_stream = opened["MediaSource"]["LiveStreamId"].as_str().unwrap();
    let named = info["PlaySessionId"].as_str().unwrap();
    assert_ne!(live_stream, named, "the server's own id, never the app's");
    assert_eq!(s.tuning.sessions(), 1);
    // The play session it named reaches it in reports, but opens no stream.
    let alias = format!("/Videos/{bbc}/stream?static=true&liveStreamId={named}");
    assert_eq!(s.send(WEB, None, Method::GET, &alias, None).await.status(), StatusCode::NOT_FOUND);
    let report = json!({ "ItemId": bbc, "PlaySessionId": named, "IsPaused": true });
    let reported = s.send(WEB, Some(&token), Method::POST, "/Sessions/Playing/Progress", Some(report)).await;
    assert_eq!(reported.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.tuning.sessions(), 1);
    let close = format!("/LiveStreams/Close?LiveStreamId={live_stream}");
    assert_eq!(s.send(WEB, Some(&token), Method::POST, &close, None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.tuning.sessions(), 0);
    assert_eq!(s.tuning.tuners(), 0);

    // A device that plays no raw MPEG-TS, and no transcoder for HLS:
    // Jellyfin's playback error.
    let body = json!({ "DeviceProfile": mp4_profile(), "AutoOpenLiveStream": true });
    let info = s.send(SWIFTFIN, Some(&token), Method::POST, &uri, Some(body)).await;
    let info = json_of(info).await;
    shapes::check("PlaybackInfoResponse", &info);
    assert_eq!(info["ErrorCode"], "NoCompatibleStream");
    assert_eq!(s.tuning.sessions(), 0, "nothing playing: the connection lingers, unwatched, as tuning's do");
}

/// Whether the one live session is read: a raw stream's plays while any of
/// its reads is open, and is paused once none is.
async fn stream_read(s: &Server) -> bool {
    let sessions = s.tuning.activity().await;
    assert_eq!(sessions.len(), 1);
    sessions[0].state == playback::PlayState::Playing
}

#[tokio::test]
async fn a_stream_read_twice_as_lgs_app_does_stays_watched_while_either_is_read() {
    let s = server().await;
    let (token, user) = s.sign_in(LG).await;
    let bbc = s.channel("BBC One").await;

    // LG's player opens the stream twice as it starts, reads one on and
    // lets the other go; either may be the one kept.
    for keep_first in [true, false] {
        let info = s.play(LG, &token, &user, &bbc).await;
        let live_stream = info["MediaSources"][0]["LiveStreamId"].as_str().unwrap();
        let uri = format!("/Videos/{bbc}/stream.ts?Static=true&api_key={token}&LiveStreamId={live_stream}");
        let mut reads = Vec::new();
        for _ in 0..2 {
            let answer = s.send(LG, None, Method::GET, &uri, None).await;
            assert_eq!(answer.status(), StatusCode::OK);
            let mut body = answer.into_body().into_data_stream();
            tokio::time::timeout(Duration::from_secs(5), body.next()).await.unwrap().unwrap().unwrap();
            reads.push(body);
        }
        let mut kept = reads.remove(usize::from(!keep_first));
        drop(reads);
        assert!(stream_read(&s).await, "keep_first: {keep_first}");
        assert!(tokio::time::timeout(Duration::from_secs(5), kept.next()).await.unwrap().is_some());
        drop(kept);
        assert!(!stream_read(&s).await);
    }
}

#[tokio::test]
async fn zapping_keeps_one_connection_and_with_none_free_the_app_is_told() {
    let s = server().await;
    let (web, user) = s.sign_in(WEB).await;
    let (swiftfin, _) = s.sign_in(SWIFTFIN).await;
    s.capabilities(SWIFTFIN, &swiftfin).await;
    let mut socket = socket(&s, &swiftfin).await;
    let (bbc, sports) = (s.channel("BBC One").await, s.channel("Sky Sports").await);

    // Changing channel on the same device leaves the last: one connection
    // is enough.
    let first = s.play(WEB, &web, &user, &bbc).await;
    assert!(first["MediaSources"][0]["LiveStreamId"].is_string());
    let second = s.play(WEB, &web, &user, &sports).await;
    assert!(second["MediaSources"][0]["LiveStreamId"].is_string(), "{second}");
    assert_eq!(s.tuning.sessions(), 1);

    // Another device: no connection free. A playback error, and a message
    // on its socket.
    let answer = s.play(SWIFTFIN, &swiftfin, &user, &bbc).await;
    assert_eq!(answer["ErrorCode"], "NoCompatibleStream");
    let message = next(&mut socket).await;
    assert_eq!(message["MessageType"], "GeneralCommand", "{message}");
    assert_eq!(message["Data"]["Name"], "DisplayMessage");
    assert_eq!(message["Data"]["Arguments"]["Header"], "Live TV");
    assert!(message["Data"]["Arguments"]["Text"].as_str().unwrap().contains("Every connection is in use"));
    // Joining the channel already playing costs no connection.
    let joined = s.play(SWIFTFIN, &swiftfin, &user, &sports).await;
    assert!(joined["MediaSources"][0]["LiveStreamId"].is_string(), "{joined}");
    assert_eq!(s.tuning.sessions(), 2);
    assert_eq!(s.tuning.tuners(), 1);
    let _ = socket.close(None).await;
}

#[tokio::test]
async fn a_channel_counts_against_the_profiles_streams_and_the_app_is_told() {
    let s = server().await;
    // Sam's a member here: an administrator's limits cap nothing.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (web, user) = s.sign_in(WEB).await;
    let (swiftfin, _) = s.sign_in(SWIFTFIN).await;
    s.capabilities(SWIFTFIN, &swiftfin).await;
    let mut socket = socket(&s, &swiftfin).await;
    s.limits
        .set(Uuid::parse_str(&user).unwrap(), limits::Limits { streams: 1, ..limits::Limits::default() })
        .await
        .unwrap();
    let bbc = s.channel("BBC One").await;
    let first = s.play(WEB, &web, &user, &bbc).await;
    assert!(first["MediaSources"][0]["LiveStreamId"].is_string(), "{first}");

    // Another device is a second stream, though it joins the same tuner.
    let answer = s.play(SWIFTFIN, &swiftfin, &user, &bbc).await;
    assert_eq!(answer["ErrorCode"], "NoCompatibleStream");
    let message = next(&mut socket).await;
    assert_eq!(message["Data"]["Arguments"]["Text"], "Too many streams play at once.", "{message}");
    assert_eq!(s.tuning.sessions(), 1);
    let _ = socket.close(None).await;
}

#[tokio::test]
async fn a_connection_taken_over_stops_the_app_and_says_who() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    s.capabilities(SWIFTFIN, &token).await;
    let mut socket = socket(&s, &token).await;
    let (bbc, sports) = (s.channel("BBC One").await, s.channel("Sky Sports").await);
    let info = s.play(SWIFTFIN, &token, &user, &bbc).await;
    assert!(info["MediaSources"][0]["LiveStreamId"].is_string());

    // Sam, in the web client, takes the one connection over for Sky Sports.
    s.take_over(&user, &sports).await;

    // The app is stopped, then told who took it.
    let stop = next(&mut socket).await;
    assert_eq!(stop["MessageType"], "Playstate", "{stop}");
    assert_eq!(stop["Data"]["Command"], "Stop");
    let said = next(&mut socket).await;
    assert_eq!(said["Data"]["Name"], "DisplayMessage", "{said}");
    assert_eq!(said["Data"]["Arguments"]["Text"], "Sam took over this connection to watch Sky Sports.");

    // Played again, then stopped in Activity: stopped, with the message.
    let mut changes = s.tuning.changes();
    let info = s.play(SWIFTFIN, &token, &user, &sports).await;
    assert!(info["MediaSources"][0]["LiveStreamId"].is_string(), "{info}");
    let session = loop {
        if let playback::LiveChange::Started { session, .. } = changes.recv().await.unwrap() {
            break session;
        }
    };
    let note = playback::StopNote { by: "Sam".into(), message: Some("Bedtime".into()) };
    assert!(s.tuning.stop(session, note));
    // The message, then the stop, as a film stopped in Activity is.
    let said = next(&mut socket).await;
    assert_eq!(said["Data"]["Arguments"]["Text"], "Bedtime", "{said}");
    let stop = next(&mut socket).await;
    assert_eq!(stop["Data"]["Command"], "Stop", "{stop}");
    let _ = socket.close(None).await;
}

#[tokio::test]
async fn an_app_whose_channel_is_taken_over_as_it_starts_is_told_who() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    s.capabilities(SWIFTFIN, &token).await;
    let mut socket = socket(&s, &token).await;
    let (bbc, sports) = (s.channel("BBC One").await, s.channel("Sky Sports").await);
    s.held.store(true, Ordering::SeqCst);
    let taking = async {
        s.until_held("BBC One", true).await;
        tokio::join!(s.take_over(&user, &sports), async {
            // The start is over before the feeds answer again.
            s.until_held("BBC One", false).await;
            s.held.store(false, Ordering::SeqCst);
        });
    };
    let (info, ()) = tokio::join!(s.play(SWIFTFIN, &token, &user, &bbc), taking);
    assert_eq!(info["ErrorCode"], "NoCompatibleStream", "{info}");
    let said = next(&mut socket).await;
    assert_eq!(said["Data"]["Arguments"]["Text"], "Sam took over this connection to watch Sky Sports.", "{said}");
    let _ = socket.close(None).await;
}

#[tokio::test]
async fn an_app_whose_channel_ends_for_another_is_told_by_the_channels_its_profile_sees() {
    let s = server().await;
    let (bbc, sports) = (s.channel("BBC One").await, s.channel("Sky Sports").await);
    // A member's profile, which sees BBC One's group alone.
    s.sql("UPDATE profiles SET role = 3").await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let own = limits::Limits { live_groups: Some(vec![s.group("Entertainment").await]), ..limits::Limits::default() };
    s.limits.set(Uuid::parse_str(&user).unwrap(), own).await.unwrap();
    s.capabilities(SWIFTFIN, &token).await;
    let mut socket = socket(&s, &token).await;
    let mut told = async || {
        assert_eq!(next(&mut socket).await["Data"]["Command"], "Stop");
        next(&mut socket).await["Data"]["Arguments"]["Text"].clone()
    };
    s.play(SWIFTFIN, &token, &user, &bbc).await;
    s.take_over(&user, &sports).await;
    assert_eq!(told().await, "Sam took over this connection.");
    s.tuning.leave_device(Uuid::parse_str(&user).unwrap(), Uuid::from_u128(77));

    s.play(SWIFTFIN, &token, &user, &bbc).await;
    let _recording = s.tuning.record(Uuid::parse_str(&sports).unwrap()).await.unwrap();
    assert_eq!(told().await, "A recording needed this connection.");
}

#[tokio::test]
async fn a_profiles_limits_keep_channels_from_it() {
    let s = server().await;
    // Sam's a member here: an administrator's limits cap nothing.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let bbc = s.channel("BBC One").await;
    let cbeebies = s.channel("CBeebies").await;
    let on_now = s.items(SWIFTFIN, &token, "/LiveTv/Programs/Recommended?isAiring=true").await;
    let program = |name: &str| on_now.iter().find(|p| p["Name"] == name).unwrap()["Id"].as_str().unwrap().to_owned();
    let programs_named =
        format!("/Items?ids={},{}&includeItemTypes=LiveTvProgram", program("EastEnders"), program("Bluey"));
    assert_eq!(names(&s.items(SWIFTFIN, &token, &programs_named).await), ["EastEnders", "Bluey"]);

    // Only the Kids group.
    let kids = limits::Limits { live_groups: Some(vec![s.group("Kids").await]), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();
    assert_eq!(names(&s.items(SWIFTFIN, &token, "/LiveTv/Channels").await), ["CBeebies"]);
    let body = json!({ "ChannelIds": [bbc, cbeebies] });
    let programs = json_of(s.send(SWIFTFIN, Some(&token), Method::POST, "/LiveTv/Programs", Some(body)).await).await;
    assert_eq!(names(programs["Items"].as_array().unwrap()), ["Bluey"]);
    let on_now = s.items(SWIFTFIN, &token, "/LiveTv/Programs/Recommended?isAiring=true").await;
    assert_eq!(names(&on_now), ["Bluey"]);
    for uri in [format!("/LiveTv/Channels/{bbc}"), format!("/Items/{bbc}"), format!("/Items/{bbc}/Images/Primary")] {
        let answer = s.send(SWIFTFIN, Some(&token), Method::GET, &uri, None).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    let named = s.items(SWIFTFIN, &token, &format!("/Items?ids={bbc},{cbeebies}")).await;
    assert_eq!(names(&named), ["CBeebies"], "named, only those it sees");
    assert_eq!(names(&s.items(SWIFTFIN, &token, &programs_named).await), ["Bluey"], "and programs");
    let uri = format!("/Items/{bbc}/PlaybackInfo?UserId={user}");
    let body = json!({ "DeviceProfile": web_profile(), "AutoOpenLiveStream": true });
    let answer = s.send(SWIFTFIN, Some(&token), Method::POST, &uri, Some(body)).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    assert_eq!(s.tuning.sessions(), 0);

    // A channel playing that's no longer the profile's ends at its next
    // report, and the app's told.
    s.limits.set(profile, limits::Limits::default()).await.unwrap();
    s.capabilities(SWIFTFIN, &token).await;
    let mut socket = socket(&s, &token).await;
    let info = s.play(SWIFTFIN, &token, &user, &bbc).await;
    let live_stream = info["MediaSources"][0]["LiveStreamId"].as_str().unwrap().to_owned();
    let kids = limits::Limits { live_groups: Some(vec![s.group("Kids").await]), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();
    let report = json!({ "ItemId": bbc, "LiveStreamId": live_stream, "PlaySessionId": live_stream, "IsPaused": false });
    s.send(SWIFTFIN, Some(&token), Method::POST, "/Sessions/Playing/Progress", Some(report)).await;
    assert_eq!(s.tuning.sessions(), 0);
    let stop = next(&mut socket).await;
    assert_eq!(stop["Data"]["Command"], "Stop", "{stop}");
    let said = next(&mut socket).await;
    assert_eq!(said["Data"]["Name"], "DisplayMessage", "{said}");
    let _ = socket.close(None).await;

    // No Live TV at all: no view, no channels, no access.
    let none = limits::Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..limits::Limits::default() };
    s.limits.set(profile, none).await.unwrap();
    let views = s.items(SWIFTFIN, &token, "/UserViews").await;
    assert!(views.iter().all(|v| v["CollectionType"] != "livetv"));
    assert_eq!(s.get(SWIFTFIN, &token, "/Users/Me").await["Policy"]["EnableLiveTvAccess"], false);
    assert_eq!(s.get(SWIFTFIN, &token, "/LiveTv/Info").await["IsEnabled"], false);
    assert!(s.items(SWIFTFIN, &token, "/LiveTv/Channels").await.is_empty());
    assert!(s.items(SWIFTFIN, &token, "/LiveTv/Programs").await.is_empty());
    assert!(s.items(SWIFTFIN, &token, "/LiveTv/Programs/Recommended").await.is_empty());
}

#[tokio::test]
async fn the_setting_lists_only_favorites_and_pinned_groups() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let seeing = Seeing { profile: Uuid::parse_str(&user).unwrap(), groups: None };
    let news = Uuid::parse_str(&s.channel("News 24").await).unwrap();
    s.live.set_favorite(&seeing, news, true).await.unwrap();

    // Every channel, favorites first where asked.
    let all = s.items(SWIFTFIN, &token, "/LiveTv/Channels?EnableFavoriteSorting=true").await;
    assert_eq!(names(&all), ["News 24", "BBC One", "Sky Sports", "CBeebies"]);
    assert_eq!(all[0]["UserData"]["IsFavorite"], true);
    assert_eq!(names(&s.items(SWIFTFIN, &token, "/LiveTv/Channels?isFavorite=true").await), ["News 24"]);
    let others = s.items(SWIFTFIN, &token, "/LiveTv/Channels?isFavorite=false").await;
    assert_eq!(names(&others), ["BBC One", "Sky Sports", "CBeebies"]);

    // Only Favorites and pinned groups.
    let settings = s
        .live
        .set_settings(SettingsChange {
            jellyfin_channels: Some(AppChannels::FavoritesAndPins),
            ..SettingsChange::default()
        })
        .await
        .unwrap();
    assert_eq!(settings.jellyfin_channels, AppChannels::FavoritesAndPins);
    assert_eq!(names(&s.items(SWIFTFIN, &token, "/LiveTv/Channels").await), ["News 24"]);
    s.live.set_pins(&seeing, &[s.group("Sport").await]).await.unwrap();
    assert_eq!(names(&s.items(SWIFTFIN, &token, "/LiveTv/Channels").await), ["Sky Sports", "News 24"]);
    // The guide without channels named is of those.
    let on_now = s.items(SWIFTFIN, &token, "/LiveTv/Programs/Recommended?isAiring=true").await;
    assert_eq!(names(&on_now), ["Football Live"]);
    // A channel not listed still plays when asked for by id.
    let bbc = s.channel("BBC One").await;
    assert_eq!(s.get(SWIFTFIN, &token, &format!("/LiveTv/Channels/{bbc}")).await["Name"], "BBC One");
    assert_eq!(s.live.provider(s.provider).await.unwrap().channels, 4);

    // With no favorite, pin or start-here group, nothing's listed: no
    // access, as there's no view, at sign-in and after.
    assert_eq!(s.get(SWIFTFIN, &token, "/Users/Me").await["Policy"]["EnableLiveTvAccess"], true);
    s.live.set_favorite(&seeing, news, false).await.unwrap();
    s.live.set_pins(&seeing, &[]).await.unwrap();
    assert!(s.items(SWIFTFIN, &token, "/LiveTv/Channels").await.is_empty());
    let policy = &s.get(SWIFTFIN, &token, "/Users/Me").await["Policy"];
    assert_eq!((&policy["EnableLiveTvAccess"], &policy["EnableLiveTvManagement"]), (&json!(false), &json!(false)));
    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let answer = json_of(s.send(SWIFTFIN, None, Method::POST, "/Users/AuthenticateByName", Some(body)).await).await;
    assert_eq!(answer["User"]["Policy"]["EnableLiveTvAccess"], false);
}

#[tokio::test]
async fn a_lineup_of_25000_channels_is_paged() {
    let s = server().await;
    let (token, _) = s.sign_in(SWIFTFIN).await;
    // 25,000 more channels, shown, after the four.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 24999)
         INSERT INTO live_channels (id, name, search_name, number, shown, rank, created)
         SELECT randomblob(16), 'Channel ' || i, 'channel ' || i, CAST(1000 + i AS TEXT), 1, 1000000 + i, 0 FROM n",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Asked for without a limit, or for more: 500 at most.
    let page = s.get(SWIFTFIN, &token, "/LiveTv/Channels").await;
    assert_eq!(page["TotalRecordCount"], 25_004);
    assert_eq!(page["Items"].as_array().unwrap().len(), 500);
    let page = s.get(SWIFTFIN, &token, "/LiveTv/Channels?limit=10000").await;
    assert_eq!(page["Items"].as_array().unwrap().len(), 500);

    // Every page, each quick (a debug build, on a loaded runner: generous),
    // none repeated.
    let mut seen = std::collections::HashSet::new();
    for start in (0..25_004).step_by(500) {
        let uri = format!("/LiveTv/Channels?startIndex={start}&limit=500&addCurrentProgram=true");
        let page = tokio::time::timeout(Duration::from_secs(5), s.get(SWIFTFIN, &token, &uri))
            .await
            .unwrap_or_else(|_| panic!("the page at {start} took over 5 s"));
        assert_eq!(page["StartIndex"], start);
        for item in page["Items"].as_array().unwrap() {
            assert!(seen.insert(item["Id"].as_str().unwrap().to_owned()), "listed twice");
        }
    }
    assert_eq!(seen.len(), 25_004);

    // The guide is read for 500 channels at most.
    let ids: Vec<String> = seen.into_iter().take(600).collect();
    let body = json!({ "ChannelIds": ids });
    let programs = s.send(SWIFTFIN, Some(&token), Method::POST, "/LiveTv/Programs", Some(body)).await;
    assert_eq!(programs.status(), StatusCode::OK);
}

/// Gives each program its age rating.
async fn rate(s: &Server, ratings: &[(&str, Option<&str>)]) {
    let mut tx = s.db.write().await.unwrap();
    for (title, rating) in ratings {
        let sql = "UPDATE live_programs SET rating = ?2 WHERE title = ?1";
        let changed = sqlx::query(sql).bind(title).bind(rating).execute(&mut *tx).await.unwrap().rows_affected();
        assert_eq!(changed, 1, "{title}");
    }
    tx.commit().await.unwrap();
}

/// Jellyfin 12 keeps a program to `MaxOfficialRating` as it does a title:
/// one with no rating it can read stays.
#[tokio::test]
async fn an_apps_age_limit_keeps_programs_out_by_the_servers_countrys_ratings() {
    let s = server().await;
    let (token, _) = s.sign_in(SWIFTFIN).await;
    rate(
        &s,
        &[
            ("The Great Escape", Some("R")),
            ("EastEnders", Some("TV-PG")),
            ("Football Live", Some("M")),
            ("Bluey", None),
            ("Zulu", Some("Adults")),
        ],
    )
    .await;
    let guide = s.items(SWIFTFIN, &token, "/LiveTv/Programs?hasAired=false").await;
    assert_eq!(names(&guide), ["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu"]);
    let mut ids: Vec<&str> = guide.iter().map(|p| p["Id"].as_str().unwrap()).collect();
    let bbc = s.channel("BBC One").await;
    ids.push(&bbc);
    let named = format!("/Items?ids={}", ids.join(","));
    let found = "/Items?recursive=true&includeItemTypes=LiveTvProgram&searchTerm";
    for (country, asked, by_id) in [
        // In the US, M says no age.
        ("US", "maxOfficialRating=PG-13", &["Football Live", "EastEnders", "Bluey", "Zulu", "BBC One"][..]),
        ("US", "maxOfficialRating=TV-G", &["Football Live", "Bluey", "Zulu", "BBC One"]),
        (
            "US",
            "maxOfficialRating=18",
            &["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu", "BBC One"],
        ),
        (
            "US",
            "maxOfficialRating=NR",
            &["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu", "BBC One"],
        ),
        // One nobody knows is the strictest.
        ("US", "maxOfficialRating=nonsense", &["Football Live", "Bluey", "Zulu", "BBC One"]),
        ("US", "minOfficialRating=R", &["Football Live", "Bluey", "The Great Escape", "Zulu", "BBC One"]),
        ("US", "maxOfficialRating=R&hasParentalRating=true", &["EastEnders", "The Great Escape"]),
        ("US", "hasParentalRating=false", &["Football Live", "Bluey", "Zulu", "BBC One"]),
        // In Australia it's 15 and over, and R isn't one of its ratings.
        ("AU", "maxOfficialRating=PG-13", &["EastEnders", "Bluey", "The Great Escape", "Zulu", "BBC One"]),
        (
            "AU",
            "maxOfficialRating=15",
            &["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu", "BBC One"],
        ),
    ] {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query("UPDATE catalog_defaults SET country = ?1").bind(country).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let uri = format!("{named}&{asked}");
        assert_eq!(names(&s.items(SWIFTFIN, &token, &uri).await), by_id, "{country}: {uri}");
        // Searched for, the same.
        for term in ["e", "u"] {
            let uri = format!("{found}={term}&{asked}");
            let answer = s.get(SWIFTFIN, &token, &uri).await;
            let of_term: Vec<&str> =
                by_id.iter().copied().filter(|n| *n != "BBC One" && n.to_lowercase().contains(term)).collect();
            assert_eq!(names(answer["Items"].as_array().unwrap()), of_term, "{country}: {uri}");
            assert_eq!(answer["TotalRecordCount"], of_term.len(), "{country}: {uri}");
        }
    }
}

/// jellyfin-web searches Live TV a row at a time: movies, episodes,
/// sports, kids, news, and the rest (`useLiveTvSearch.ts`).
#[tokio::test]
async fn a_search_for_programs_keeps_to_its_filters() {
    let s = server().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (token, user) = s.sign_in(WEB).await;
    let all = &["Football Live", "EastEnders", "Bluey", "The Great Escape"][..];
    let programs = "/Items?recursive=true&includeItemTypes=LiveTvProgram&searchTerm=e";
    let guide = s.items(WEB, &token, programs).await;
    assert_eq!(names(&guide), all);
    let bluey = guide[2]["Id"].as_str().unwrap();
    let views = s.items(WEB, &token, "/UserViews").await;
    let live = views.iter().find(|v| v["CollectionType"] == "livetv").unwrap()["Id"].as_str().unwrap();
    let table = [
        ("isMovie=true".to_owned(), &["The Great Escape"][..]),
        ("isMovie=false&isSeries=true&isSports=false&isKids=false&isNews=false".to_owned(), &["EastEnders"]),
        ("isSports=true".to_owned(), &["Football Live"]),
        ("isKids=true".to_owned(), &["Bluey"]),
        ("isNews=true".to_owned(), &[]),
        ("isMovie=false&isSeries=false&isSports=false&isKids=false&isNews=false".to_owned(), &[]),
        ("isMovie=false".to_owned(), &["Football Live", "EastEnders", "Bluey"]),
        ("parentIndexNumber=1".to_owned(), &["EastEnders"]),
        ("parentIndexNumber=2".to_owned(), &[]),
        ("hasParentalRating=true".to_owned(), &[]),
        ("imageTypes=Primary".to_owned(), &[]),
        (format!("excludeItemIds={bluey}"), &["Football Live", "EastEnders", "The Great Escape"]),
        ("genres=drama".to_owned(), &["EastEnders"]),
        ("genres=Drama|Movie".to_owned(), &["EastEnders", "The Great Escape"]),
        ("years=1963,1964".to_owned(), &["The Great Escape"]),
        ("years=1964".to_owned(), &[]),
        ("years=soon".to_owned(), &[]),
        ("officialRatings=PG".to_owned(), &[]),
        // What a program has none of finds none, never every one.
        ("isFavorite=true".to_owned(), &[]),
        ("filters=IsFavoriteOrLikes".to_owned(), &[]),
        ("filters=IsPlayed".to_owned(), &[]),
        ("filters=IsResumable".to_owned(), &[]),
        ("filters=Likes".to_owned(), &[]),
        ("filters=IsFolder".to_owned(), &[]),
        ("studios=BBC".to_owned(), &[]),
        ("audioLanguages=eng".to_owned(), &[]),
        ("hasThemeSong=true".to_owned(), &[]),
        ("isUnaired=true".to_owned(), &[]),
        ("isMissing=true".to_owned(), &[]),
        ("parentIndexNumber=none".to_owned(), &[]),
        (format!("parentId={}", Uuid::from_u128(1).simple()), &[]),
        // And these ask nothing.
        ("isMissing=false&isHd=false&genres=&isFavorite=&parentId=".to_owned(), all),
        ("isFavorite=false&isPlayed=false".to_owned(), all),
        ("filters=IsUnplayed,IsNotFolder".to_owned(), all),
        (format!("parentId={live}"), all),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{programs}&{asked}"), found))).await;
    // Paged, whether what's asked is looked at here or in the guide.
    for asked in ["isSports=false", "isSports=false&maxOfficialRating=R"] {
        for (start, found) in [(0, &["EastEnders", "Bluey"][..]), (2, &["The Great Escape"]), (3, &[])] {
            let uri = format!("{programs}&{asked}&startIndex={start}&limit=2");
            let answer = s.get(WEB, &token, &uri).await;
            assert_eq!(names(answer["Items"].as_array().unwrap()), found, "{uri}");
            assert_eq!(answer["TotalRecordCount"], 3, "{uri}");
            assert_eq!(answer["StartIndex"], start, "{uri}");
        }
    }
    // A channel is of no kind, and has a logo.
    let channels = "/Items?recursive=true&includeItemTypes=TvChannel&searchTerm=n";
    let bbc = s.channel("BBC One").await;
    let table = [
        (String::new(), &["BBC One", "News 24"][..]),
        ("isMovie=true".to_owned(), &[]),
        ("isNews=true".to_owned(), &[]),
        ("isMovie=false&maxOfficialRating=G".to_owned(), &["BBC One", "News 24"]),
        ("imageTypes=Primary".to_owned(), &["BBC One", "News 24"]),
        ("imageTypes=Backdrop".to_owned(), &[]),
        ("genres=Drama".to_owned(), &[]),
        (format!("excludeItemIds={bbc}"), &["News 24"]),
        (format!("parentId={live}"), &["BBC One", "News 24"]),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{channels}&{asked}"), found))).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE live_channels SET logo_url = NULL WHERE name = 'News 24'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.finds(WEB, &token, &[(format!("{channels}&imageTypes=Primary"), &["BBC One"])]).await;
    // One can be a favorite.
    let seeing = Seeing { profile: Uuid::parse_str(&user).unwrap(), groups: None };
    s.live.set_favorite(&seeing, Uuid::parse_str(&bbc).unwrap(), true).await.unwrap();
    let table = [
        ("isFavorite=true", &["BBC One"][..]),
        ("filters=IsFavorite", &["BBC One"]),
        ("isFavorite=false", &["News 24"]),
        ("filters=IsUnplayed", &["BBC One", "News 24"]),
        ("filters=IsPlayed", &[]),
        ("filters=IsFavoriteOrLikes", &["BBC One"]),
        ("isFavorite=false&filters=IsFavoriteOrLikes", &[]),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{channels}&{asked}"), found))).await;
    let table = [("isFavorite=true", &["BBC One"][..]), ("isFavorite=false", &[])];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("/Items?ids={bbc}&{asked}"), found))).await;
    // By id, in Live TV's view and in nothing else.
    let table = [(live, &["BBC One"][..]), (bluey, &[])];
    s.finds(WEB, &token, &table.map(|(parent, found)| (format!("/Items?ids={bbc}&parentId={parent}"), found))).await;

    // By where a name starts, with a search or alone: a program's as a
    // title's sort name, a channel's by its number, then its name.
    let programs_named = "/Items?recursive=true&includeItemTypes=LiveTvProgram";
    let table = [
        ("nameStartsWith=e", &["EastEnders"][..]),
        // "The Great Escape" is under G, as in Jellyfin.
        ("nameStartsWith=G", &["The Great Escape"]),
        ("nameStartsWith=The%20Great", &["The Great Escape"]),
        ("nameStartsWith=T", &[]),
        ("nameStartsWith=E&isSports=true", &[]),
        ("nameLessThan=E", &["Bluey"]),
        ("nameStartsWithOrGreater=F", &["Football Live", "The Great Escape"]),
        ("nameStartsWithOrGreater=E&nameLessThan=G", &["Football Live", "EastEnders"]),
        ("nameLessThan=A", &[]),
        ("nameStartsWith=%20", all),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{programs}&{asked}"), found))).await;
    let named: Vec<&str> = guide.iter().map(|p| p["Id"].as_str().unwrap()).collect();
    let by_id = format!("/Items?ids={}", named.join(","));
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{by_id}&{asked}"), found))).await;
    let table = [
        ("nameStartsWith=E", &["EastEnders"][..]),
        ("nameStartsWith=Z", &["Zulu"]),
        // Nothing asked: every one.
        ("nameStartsWith=", &["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu"]),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{programs_named}&{asked}"), found))).await;
    let page = format!("{programs_named}&nameStartsWithOrGreater=F&limit=1&startIndex=2");
    let page = s.get(WEB, &token, &page).await;
    assert_eq!(names(page["Items"].as_array().unwrap()), ["Zulu"]);
    assert_eq!(page["TotalRecordCount"], 3);
    let table = [
        // BBC One is 1, News 24 is 501.
        ("nameStartsWith=1", &["BBC One"][..]),
        ("nameStartsWith=5", &["News 24"]),
        ("nameStartsWith=N", &[]),
        ("nameLessThan=501", &["BBC One"]),
        ("nameStartsWithOrGreater=12", &["News 24"]),
        ("nameLessThan=A", &["BBC One", "News 24"]),
        ("nameStartsWithOrGreater=A", &[]),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{channels}&{asked}"), found))).await;
    let news = s.channel("News 24").await;
    let by_id = format!("/Items?ids={bbc},{news}");
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{by_id}&{asked}"), found))).await;
    let table = [
        ("nameStartsWithOrGreater=200", &["Sky Sports", "CBeebies", "News 24"][..]),
        ("nameStartsWithOrGreater=200&isMovie=true", &[]),
    ];
    let channels = "/Items?recursive=true&includeItemTypes=TvChannel";
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{channels}&{asked}"), found))).await;
    let answer = s.get(WEB, &token, &format!("{channels}&nameStartsWithOrGreater=200&startIndex=1&limit=1")).await;
    assert_eq!(names(answer["Items"].as_array().unwrap()), ["CBeebies"]);
    assert_eq!((&answer["TotalRecordCount"], &answer["StartIndex"]), (&json!(3), &json!(1)));

    // What the profile's groups keep from it is never found, whatever's asked.
    let kids = limits::Limits { live_groups: Some(vec![s.group("Kids").await]), ..limits::Limits::default() };
    s.limits.set(Uuid::parse_str(&user).unwrap(), kids).await.unwrap();
    let table = [
        ("isMovie=true", &[][..]),
        ("isMovie=false", &["Bluey"]),
        ("maxOfficialRating=99", &["Bluey"]),
        ("minOfficialRating=G&hasParentalRating=false", &["Bluey"]),
        ("nameStartsWithOrGreater=A", &["Bluey"]),
        ("nameStartsWith=E", &[]),
    ];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{programs}&{asked}"), found))).await;
    let table = [("nameStartsWith=E", &[][..]), ("nameLessThan=Z", &["Bluey"])];
    s.finds(WEB, &token, &table.map(|(asked, found)| (format!("{programs_named}&{asked}"), found))).await;
    s.finds(WEB, &token, &[(format!("{channels}&nameLessThan=A"), &["CBeebies"])]).await;
}

/// Apps list channels and programs with nothing searched for: Roku's
/// channel grid (`LoadItemsTask2.bs`) and guide (`LoadChannelsTask.bs`),
/// and Jellyfin web's favorite channels (`favorites.js`).
#[tokio::test]
async fn channels_and_programs_are_listed_with_nothing_searched_for() {
    let s = server().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let seeing = Seeing { profile, groups: None };
    let sky = s.channel("Sky Sports").await;
    s.live.set_favorite(&seeing, Uuid::parse_str(&sky).unwrap(), true).await.unwrap();

    let all = &["BBC One", "Sky Sports", "CBeebies", "News 24"][..];
    let by_number = &["BBC One", "CBeebies", "Sky Sports", "News 24"][..];
    let guide = &["Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu"][..];
    let channels = "/Items?recursive=true&includeItemTypes=TvChannel";
    let programs = "/Items?recursive=true&includeItemTypes=LiveTvProgram";
    let grid = "/Items?IncludeItemTypes=TvChannel&parentid=%20&StartIndex=0&limit=60&SortBy=SortName\
                &SortOrder=Ascending&recursive=true&StudioIds=&genreIds=";
    let favorites = "/Items?SortBy=SeriesSortName,SortName&SortOrder=Ascending&Filters=IsFavorite&Recursive=true\
                     &CollapseBoxSetItems=false&ExcludeLocationTypes=Virtual&EnableTotalRecordCount=false&Limit=20\
                     &IncludeItemTypes=LiveTVChannel";
    let table = [
        (grid.to_owned(), by_number),
        (format!("{grid}&searchTerm=%20"), by_number),
        (format!("{grid}&Filters=IsFavorite&isFavorite=true"), &["Sky Sports"]),
        (
            "/Items?includeItemTypes=LiveTvChannel&SortBy=SortName&SortOrder=Descending&recursive=true\
             &EnableFavoriteSorting=true&AddCurrentProgram=false"
                .to_owned(),
            &["News 24", "Sky Sports", "CBeebies", "BBC One"],
        ),
        (favorites.to_owned(), &["Sky Sports"]),
        (channels.to_owned(), all),
        (format!("{channels}&isMovie=true"), &[]),
        (format!("{channels}&parentId={}", Uuid::from_u128(1).simple()), &[]),
        (programs.to_owned(), guide),
        (format!("{programs}&isMovie=true"), &["The Great Escape", "Zulu"]),
        (format!("{programs}&genres=Drama"), &["EastEnders"]),
        (format!("{programs}&isFavorite=true"), &[]),
        // Not with other types, nor with none, though Jellyfin has them there.
        ("/Items?recursive=true&includeItemTypes=Movie,TvChannel".to_owned(), &[]),
        ("/Items?recursive=true&includeItemTypes=Movie,LiveTvProgram".to_owned(), &[]),
        ("/Items?recursive=true".to_owned(), &[]),
    ];
    s.finds(WEB, &token, &table).await;
    // What's on comes with each channel, as in the channel list.
    let found = s.items(WEB, &token, grid).await;
    assert_eq!(found[0]["CurrentProgram"]["Name"], "EastEnders");
    // A page at a time.
    for (list, start, found) in [
        (channels, 0, &all[..3]),
        (channels, 3, &all[3..]),
        (programs, 0, &guide[..3]),
        (programs, 3, &guide[3..]),
        (programs, 6, &[]),
    ] {
        let answer = s.get(WEB, &token, &format!("{list}&startIndex={start}&limit=3")).await;
        assert_eq!(names(answer["Items"].as_array().unwrap()), found, "{list}, {start}");
        let total = if list == channels { 4 } else { 5 };
        assert_eq!((&answer["TotalRecordCount"], &answer["StartIndex"]), (&json!(total), &json!(start)), "{list}");
    }

    // Only what the profile is listed: its groups', none hidden, those of
    // the setting; and none without Live TV.
    let kids = limits::Limits { live_groups: Some(vec![s.group("Kids").await]), ..limits::Limits::default() };
    s.limits.set(profile, kids).await.unwrap();
    let lists =
        |c: &'static [&'static str], p: &'static [&'static str]| [(channels.to_owned(), c), (programs.to_owned(), p)];
    s.finds(WEB, &token, &lists(&["CBeebies"], &["Bluey"])).await;
    let none = limits::Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..limits::Limits::default() };
    s.limits.set(profile, none).await.unwrap();
    s.finds(WEB, &token, &lists(&[], &[])).await;
    s.limits.set(profile, limits::Limits::default()).await.unwrap();
    let chosen = SettingsChange { jellyfin_channels: Some(AppChannels::FavoritesAndPins), ..SettingsChange::default() };
    s.live.set_settings(chosen).await.unwrap();
    s.finds(WEB, &token, &lists(&["Sky Sports"], &["Football Live"])).await;
    let every = SettingsChange { jellyfin_channels: Some(AppChannels::All), ..SettingsChange::default() };
    s.live.set_settings(every).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE live_channels SET shown = 0 WHERE name = 'BBC One'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.finds(WEB, &token, &lists(&["Sky Sports", "CBeebies", "News 24"], &["Football Live", "Bluey"])).await;
}

#[tokio::test]
async fn live_tv_is_listed_in_the_order_an_app_asks_for() {
    let s = server().await;
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "UPDATE profiles SET role = 3",
        "UPDATE live_channels SET created = CASE name WHEN 'BBC One' THEN 3 WHEN 'News 24' THEN 1 ELSE 2 END",
        "UPDATE live_programs SET season = 3, episode = 1, original_air_date = '1990-05-01' WHERE title = 'Football Live'",
        "UPDATE live_programs SET original_air_date = '1985-02-19' WHERE title = 'EastEnders'",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let (token, user) = s.sign_in(WEB).await;
    let seeing = Seeing { profile: Uuid::parse_str(&user).unwrap(), groups: None };
    let cbeebies = Uuid::parse_str(&s.channel("CBeebies").await).unwrap();
    s.live.set_favorite(&seeing, cbeebies, true).await.unwrap();
    s.live.watched(seeing.profile, Uuid::parse_str(&s.channel("News 24").await).unwrap()).await.unwrap();
    // Longer ago than Recently watched goes, though not yet forgotten.
    let sql = "INSERT INTO live_recent (profile_id, channel_id, watched)
               SELECT ?1, id, ?2 - 8 * 86400000 FROM live_channels WHERE name = 'Sky Sports'";
    let now = i64::try_from(NOW_SECS).unwrap() * 1000;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(sql).bind(seeing.profile).bind(now).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let (bbc, sky, cbb, news) = ("BBC One", "Sky Sports", "CBeebies", "News 24");
    let group = [bbc, sky, cbb, news];
    let number = [bbc, cbb, sky, news];
    let table = [
        ("SortBy=SortName", number),
        ("SortBy=SortName&SortOrder=Descending", [news, sky, cbb, bbc]),
        ("SortBy=AirTime", number),
        ("SortBy=Name", [bbc, cbb, news, sky]),
        ("SortBy=Name&SortOrder=Descending", [sky, news, cbb, bbc]),
        ("SortBy=DatePlayed&SortOrder=Descending", [news, bbc, sky, cbb]),
        ("SortBy=DatePlayed,SortName&SortOrder=Descending,Ascending", [news, bbc, cbb, sky]),
        ("SortBy=IsFavoriteOrLiked,SortName&SortOrder=Descending,Ascending", [cbb, bbc, sky, news]),
        ("SortBy=DateCreated", [news, sky, cbb, bbc]),
        ("SortBy=DateCreated,Name&SortOrder=Ascending", [news, cbb, sky, bbc]),
        // What a channel has none of sorts nothing: the order without a sort.
        ("SortBy=PremiereDate&SortOrder=Descending", group),
        ("SortBy=SeriesSortName", group),
        ("SortBy=CommunityRating,SortName&SortOrder=Ascending", number),
        ("SortBy=Nonsense", group),
        ("SortBy=", group),
    ];
    for (asked, found) in &table {
        let uri = format!("/Items?recursive=true&includeItemTypes=TvChannel&{asked}");
        assert_eq!(names(&s.items(WEB, &token, &uri).await), found, "{uri}");
    }
    let (football, east, bluey, escape, zulu) = ("Football Live", "EastEnders", "Bluey", "The Great Escape", "Zulu");
    let start = [football, east, bluey, escape, zulu];
    let title = [bluey, east, football, escape, zulu];
    let table = [
        ("SortBy=StartDate", start),
        ("SortBy=StartDate&SortOrder=Descending", [zulu, escape, bluey, east, football]),
        // "The Great Escape" is under G.
        ("SortBy=SortName", title),
        ("SortBy=Name&SortOrder=Descending", [zulu, escape, football, east, bluey]),
        // Undated first, and by the year where there's no date.
        ("SortBy=PremiereDate", [bluey, escape, zulu, east, football]),
        ("SortBy=PremiereDate&SortOrder=Descending", [football, east, zulu, escape, bluey]),
        ("SortBy=ProductionYear,SortName&SortOrder=Descending,Ascending", [zulu, escape, bluey, east, football]),
        ("SortBy=Runtime", [bluey, east, football, escape, zulu]),
        ("SortBy=ParentIndexNumber,IndexNumber&SortOrder=Descending", [football, east, bluey, escape, zulu]),
        ("SortBy=DateCreated&SortOrder=Descending", start),
        ("SortBy=CommunityRating,SortName&SortOrder=Ascending", title),
        ("SortBy=Random", start),
    ];
    for (asked, found) in &table {
        // As the guide is read, and judged here (`beyond_kinds`).
        for more in ["", "&hasParentalRating=false"] {
            let uri = format!("/Items?recursive=true&includeItemTypes=LiveTvProgram{more}&{asked}");
            assert_eq!(names(&s.items(WEB, &token, &uri).await), found, "{uri}");
        }
    }
    // With a search too.
    let searched = [
        ("includeItemTypes=TvChannel&searchTerm=n&SortBy=SortName&SortOrder=Descending".to_owned(), &[news, bbc][..]),
        ("includeItemTypes=LiveTvProgram&searchTerm=e&SortBy=SortName".to_owned(), &title[..4]),
    ];
    s.finds(WEB, &token, &searched.map(|(asked, found)| (format!("/Items?recursive=true&{asked}"), found))).await;

    // Shuffled: each once, however it's paged, and otherwise the next time.
    let shuffled = "/Items?recursive=true&includeItemTypes=TvChannel&SortBy=Random&limit=1";
    let mut orders = std::collections::BTreeSet::new();
    for _ in 0..12 {
        let mut order = Vec::new();
        for at in 0..group.len() {
            let page = s.items(WEB, &token, &format!("{shuffled}&startIndex={at}")).await;
            order.push(page[0]["Name"].as_str().unwrap().to_owned());
        }
        assert!(group.iter().all(|name| order.iter().any(|n| n == name)), "{order:?}");
        orders.insert(order);
    }
    assert!(orders.len() > 1, "{orders:?}");
}

/// `Limit=0` asks how many there are.
#[tokio::test]
async fn no_channel_or_program_is_given_where_none_is_asked_for() {
    let s = server().await;
    let (token, _) = s.sign_in(WEB).await;
    for (asked, total) in [
        ("TvChannel", 4),
        ("TvChannel&searchTerm=n", 2),
        ("TvChannel&nameLessThan=300", 2),
        ("LiveTvProgram", 5),
        ("LiveTvProgram&searchTerm=e", 4),
        ("LiveTvProgram&searchTerm=e&startIndex=2", 4),
        ("LiveTvProgram&searchTerm=e&genres=Drama", 1),
        ("LiveTvProgram&searchTerm=nothing", 0),
    ] {
        let uri = format!("/Items?recursive=true&limit=0&includeItemTypes={asked}");
        let answer = s.get(WEB, &token, &uri).await;
        assert_eq!((&answer["Items"], &answer["TotalRecordCount"]), (&json!([]), &json!(total)), "{uri}");
    }
}

/// `/LiveTv`'s own lists, by query and by body.
#[tokio::test]
async fn live_tvs_own_lists_give_none_where_none_is_asked_for() {
    let s = server().await;
    let (token, _) = s.sign_in(WEB).await;
    for (uri, total) in [
        ("/LiveTv/Channels?limit=0", 4),
        ("/LiveTv/Channels?limit=0&startIndex=2", 4),
        ("/LiveTv/Channels?limit=0&isFavorite=true", 0),
        ("/LiveTv/Programs?limit=0", 5),
        ("/LiveTv/Programs?limit=0&hasAired=false&isMovie=true", 2),
        ("/LiveTv/Programs?limit=0&isMovie=true&enableTotalRecordCount=false", 0),
        ("/LiveTv/Programs/Recommended?limit=0&hasAired=false", 5),
    ] {
        let answer = s.get(WEB, &token, uri).await;
        assert_eq!((&answer["Items"], &answer["TotalRecordCount"]), (&json!([]), &json!(total)), "{uri}");
    }
    let body = json!({ "Limit": 0, "HasAired": false });
    let answer = json_of(s.send(WEB, Some(&token), Method::POST, "/LiveTv/Programs", Some(body)).await).await;
    assert_eq!((&answer["Items"], &answer["TotalRecordCount"]), (&json!([]), &json!(5)));
    // What's on now is the default page, as Jellyfin reads the 0 there.
    let on_now = s.get(WEB, &token, "/LiveTv/Programs/Recommended?isAiring=true&limit=0").await;
    assert_eq!(names(on_now["Items"].as_array().unwrap()), ["EastEnders", "Football Live", "Bluey"]);
}

/// A library of `films`, by number and title: its id.
async fn films(s: &Server, films: &[(u128, &str)]) -> Uuid {
    let movies = Uuid::from_u128(9000);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Movies', 'movies', 1, 'en', 'US', 0, 0)",
    )
    .bind(movies)
    .execute(&mut *tx)
    .await
    .unwrap();
    for (n, title) in films {
        for sql in [
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?2, 'movie', ?2, 'en', ?3, ?3, 'provider', 0)",
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?1, ?2, ?2, 'movie', 1, 1, 0)",
        ] {
            sqlx::query(sql).bind(movies).bind(Uuid::from_u128(*n)).bind(*title).execute(&mut *tx).await.unwrap();
        }
    }
    tx.commit().await.unwrap();
    movies
}

/// What Roku's app searches with: everything but people and programs
/// (`source/api/Items.bs`).
fn rokus_search(user: &str, term: &str) -> String {
    format!(
        "/Items?userid={user}&searchTerm={term}&fields=RecursiveItemCount\
         &IncludeItemTypes=LiveTvChannel,Movie,BoxSet,Series,Episode,Video,Audio,MusicAlbum,MusicArtist,Playlist\
         &EnableTotalRecordCount=false&ImageTypeLimit=1&Recursive=true&limit=100"
    )
}

/// What jellyfin-web searches with: all it has no search of its own for
/// (`useSearchItems.ts`).
fn webs_search(term: &str) -> String {
    format!(
        "/Items?recursive=true&searchTerm={term}&isMissing=false&limit=800&includeItemTypes=Movie,Series,Episode,\
         Playlist,MusicAlbum,Audio,TvChannel,PhotoAlbum,Photo,AudioBook,Book,BoxSet"
    )
}

/// Roku's app and jellyfin-web search for channels with other types.
#[tokio::test]
async fn a_search_for_titles_and_channels_finds_both() {
    let s = server().await;
    let movies = films(&s, &[(9001, "Anchorman"), (9002, "Network"), (9003, "Newsies")]).await;
    // A member: an administrator's limits cap nothing.
    s.sql("UPDATE profiles SET role = 3").await;
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();

    let roku = |term: &str| rokus_search(&user, term);
    // The nearest first: those that begin with it, though A is before N.
    let films = &["Network", "Newsies", "Anchorman"][..];
    let all = &["Network", "Newsies", "Anchorman", "BBC One", "News 24"][..];
    let table = [
        (roku("n"), all),
        (webs_search("n"), all),
        (roku("news"), &["Newsies", "News 24"]),
        // By its number, and where there are only channels.
        (roku("501"), &["News 24"]),
        (roku("nothing"), &[]),
        // Asked for what only titles have, or in a library: no channel.
        (format!("{}&isMovie=true", roku("n")), films),
        (format!("{}&parentId={}", roku("n"), movies.simple()), films),
        // Nothing searched for, and searches that don't ask for channels.
        ("/Items?recursive=true&includeItemTypes=Movie,TvChannel".to_owned(), &["Anchorman", "Network", "Newsies"]),
        ("/Items?recursive=true&includeItemTypes=Movie,Series&searchTerm=n".to_owned(), films),
        ("/Items?recursive=true&searchTerm=n&excludeItemTypes=Episode,TvChannel".to_owned(), films),
    ];
    s.finds(WEB, &token, &table).await;
    let found = s.items(WEB, &token, &roku("news")).await;
    assert_eq!(found.iter().map(|i| i["Type"].as_str().unwrap()).collect::<Vec<_>>(), ["Movie", "TvChannel"]);

    // A page at a time, over both.
    let both = "/Items?recursive=true&includeItemTypes=TvChannel,Movie&searchTerm=n";
    for start in 0..=6 {
        for limit in 0..=5 {
            let answer = s.get(WEB, &token, &format!("{both}&startIndex={start}&limit={limit}")).await;
            let page: Vec<&str> = all.iter().copied().skip(start).take(limit).collect();
            assert_eq!(names(answer["Items"].as_array().unwrap()), page, "{start}, {limit}");
            assert_eq!((&answer["TotalRecordCount"], &answer["StartIndex"]), (&json!(5), &json!(start)));
        }
    }

    // Shuffled, both by one shuffle of what's as near, which the next pages
    // go on with.
    for _ in 0..8 {
        let mut shuffled = Vec::new();
        for start in 0..5 {
            shuffled.extend(s.items(WEB, &token, &format!("{both}&sortBy=Random&startIndex={start}&limit=1")).await);
        }
        let mut shuffled = names(&shuffled);
        shuffled[..2].sort_unstable();
        shuffled[3..].sort_unstable();
        assert_eq!(shuffled, all);
    }

    // Channels as in their own search: a favorite, those the profile's
    // groups let it see, those of the setting, and none without Live TV.
    let seeing = Seeing { profile, groups: None };
    let bbc = Uuid::parse_str(&s.channel("BBC One").await).unwrap();
    s.live.set_favorite(&seeing, bbc, true).await.unwrap();
    s.finds(WEB, &token, &[(format!("{both}&isFavorite=true"), &["BBC One"])]).await;
    let news = limits::Limits { live_groups: Some(vec![s.group("News").await]), ..limits::Limits::default() };
    s.limits.set(profile, news).await.unwrap();
    s.finds(WEB, &token, &[(both.to_owned(), &["Network", "Newsies", "Anchorman", "News 24"])]).await;
    let none = limits::Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..limits::Limits::default() };
    s.limits.set(profile, none).await.unwrap();
    s.finds(WEB, &token, &[(both.to_owned(), films)]).await;
    s.limits.set(profile, limits::Limits::default()).await.unwrap();
    let chosen = SettingsChange { jellyfin_channels: Some(AppChannels::FavoritesAndPins), ..SettingsChange::default() };
    s.live.set_settings(chosen).await.unwrap();
    s.finds(WEB, &token, &[(both.to_owned(), &["Network", "Newsies", "Anchorman", "BBC One"])]).await;

    // Live TV that can't be read doesn't lose the titles.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("ALTER TABLE live_favorites RENAME TO live_favorites_aside").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.finds(WEB, &token, &[(both.to_owned(), films)]).await;
}

/// Roku's app and jellyfin-web search for collections, box sets and
/// playlists with titles and channels too.
#[tokio::test]
async fn a_search_for_titles_finds_the_collections_box_sets_and_playlists_asked_for_with_them() {
    let s = server().await;
    let movies = films(&s, &[(9001, "Anchorman"), (9002, "Network"), (9003, "Newsies"), (9004, "Heat")]).await;
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let id = |n: u128| Uuid::from_u128(n).simple();
    for uri in [
        format!("/Collections?name=Newsroom&ids={}", id(9003)),
        format!("/Collections?name=Heists&ids={}", id(9004)),
        format!("/Playlists?name=Nightly&ids={}", id(9003)),
        format!("/Playlists?name=Weekly&ids={}", id(9003)),
    ] {
        assert_eq!(s.send(WEB, Some(&token), Method::POST, &uri, None).await.status(), StatusCode::OK, "{uri}");
    }
    s.sql(
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
             VALUES (x'0000000000000000000000000000004d', 'tmdb', '10', 'The Anchors', 'anchors', 0, 0),
                    (x'0000000000000000000000000000004e', 'tmdb', '11', 'Not two here', 'not two here', 0, 0);
         INSERT INTO work_box_sets (work_id, provider, value, title)
             SELECT id, 'tmdb', CASE title WHEN 'Heat' THEN '11' ELSE '10' END, 'A set' FROM works;
         INSERT INTO profiles (id, account_id, name, role, main, created)
             SELECT x'0000000000000000000000000000004f', id, 'Another', 3, 0, 1 FROM accounts;
         INSERT INTO playlists (id, profile_id, title, created, updated, seq)
             VALUES (x'00000000000000000000000000000050', x'0000000000000000000000000000004f', 'Not mine', 0, 0, 0);
         UPDATE profiles SET role = 3",
    )
    .await;

    let titles = &["Network", "Newsies", "Anchorman"][..];
    let all = &["Network", "Newsies", "Anchorman", "Newsroom", "The Anchors", "Nightly", "BBC One", "News 24"][..];
    let of = |types: &str, asked: &str| format!("/Items?recursive=true&searchTerm=n&includeItemTypes={types}{asked}");
    let mixed = of("Movie,BoxSet,Playlist,TvChannel", "");
    let table = [
        (rokus_search(&user, "n"), all),
        (webs_search("n"), all),
        // The types asked for alone, whichever they are.
        (of("Movie,Playlist", ""), &["Network", "Newsies", "Anchorman", "Nightly"]),
        (of("Series,BoxSet", ""), &["Newsroom", "The Anchors"]),
        (of("BoxSet,TvChannel", ""), &["Newsroom", "The Anchors", "BBC One", "News 24"]),
        (of("Movie,Series", ""), titles),
        // In a library, its collections; what only titles have, none.
        (of("Movie,BoxSet,Playlist", &format!("&parentId={}", movies.simple())), &all[..4]),
        (of("Movie,BoxSet,Playlist", "&isMovie=true"), titles),
        (of("Movie,BoxSet,Playlist", "&nameStartsWith=n"), &["Network", "Newsies", "Newsroom", "Nightly"]),
        (
            of("Movie,BoxSet,Playlist", &format!("&excludeItemIds={},{}", id(9001), id(77))),
            &["Network", "Newsies", "Newsroom", "Nightly"],
        ),
        // Each type sorted as asked.
        (
            of("Movie,BoxSet", "&sortBy=SortName&sortOrder=Descending"),
            &["Newsies", "Network", "Anchorman", "Newsroom", "The Anchors"],
        ),
        // Nothing searched for: the titles alone.
        (
            "/Items?recursive=true&includeItemTypes=Movie,BoxSet,Playlist".to_owned(),
            &["Anchorman", "Heat", "Network", "Newsies"],
        ),
    ];
    s.finds(WEB, &token, &table).await;
    let found = s.items(WEB, &token, &mixed).await;
    let types: Vec<&str> = found.iter().map(|i| i["Type"].as_str().unwrap()).collect();
    assert_eq!(types[2..7], ["Movie", "BoxSet", "BoxSet", "Playlist", "TvChannel"]);

    // A page at a time, over all of them.
    for start in 0..=9 {
        for limit in 0..=9 {
            let answer = s.get(WEB, &token, &format!("{mixed}&startIndex={start}&limit={limit}")).await;
            let page: Vec<&str> = all.iter().copied().skip(start).take(limit).collect();
            assert_eq!(names(answer["Items"].as_array().unwrap()), page, "{start}, {limit}");
            assert_eq!((&answer["TotalRecordCount"], &answer["StartIndex"]), (&json!(8), &json!(start)));
        }
    }

    // One that can't be read doesn't lose the rest.
    for (table, lost) in [
        ("collections", &["Newsroom"][..]),
        ("box_sets", &["The Anchors"]),
        ("playlists", &["Nightly"]),
        // Channels can still be counted without the guide.
        ("live_programs", &["BBC One", "News 24"]),
    ] {
        s.sql(&format!("ALTER TABLE {table} RENAME TO aside")).await;
        let rest: Vec<&str> = all.iter().copied().filter(|name| !lost.contains(name)).collect();
        s.finds(WEB, &token, &[(mixed.clone(), &rest)]).await;
        let answer = s.get(WEB, &token, &format!("{mixed}&startIndex=2&limit=3")).await;
        assert_eq!(names(answer["Items"].as_array().unwrap()), rest[2..5], "{table}");
        assert_eq!(answer["TotalRecordCount"], json!(rest.len()), "{table}");
        s.sql(&format!("ALTER TABLE aside RENAME TO {table}")).await;
    }

    // What the profile may not see is in none of them, and what holds
    // nothing else isn't there: but its own playlist is, empty.
    s.sql("INSERT INTO work_tags (work_id, kind, value) SELECT id, 'label', 'Gore' FROM works WHERE title = 'Newsies'")
        .await;
    s.limits.set(profile, hiding("Gore")).await.unwrap();
    let left = &["Network", "Anchorman", "The Anchors", "Nightly", "BBC One", "News 24"][..];
    s.finds(WEB, &token, &[(mixed.clone(), left)]).await;
    s.sql("INSERT INTO work_tags (work_id, kind, value) SELECT id, 'label', 'Gore' FROM works WHERE title = 'Network'")
        .await;
    s.finds(WEB, &token, &[(mixed.clone(), &["Anchorman", "Nightly", "BBC One", "News 24"])]).await;
    let nowhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    s.limits.set(profile, nowhere).await.unwrap();
    s.finds(WEB, &token, &[(mixed, &["Nightly", "BBC One", "News 24"])]).await;
}

/// The name of a collection, a box set or a playlist is read as a title is:
/// its accents, apostrophes and punctuation aside, by the words it has.
#[tokio::test]
async fn a_search_finds_lists_by_the_words_that_find_a_title() {
    let s = server().await;
    films(&s, &[(9001, "Amélie & l’été"), (9002, "Heat")]).await;
    let (token, _) = s.sign_in(WEB).await;
    let film = Uuid::from_u128(9001).simple();
    // "Amélie & l’été", as each kind of list.
    for path in ["Collections", "Playlists"] {
        for name in ["Am%C3%A9lie%20%26%20l%E2%80%99%C3%A9t%C3%A9", "Heat"] {
            let made = s.send(WEB, Some(&token), Method::POST, &format!("/{path}?name={name}&ids={film}"), None).await;
            assert_eq!(made.status(), StatusCode::OK, "{path}, {name}");
        }
    }
    s.sql(
        "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
             VALUES (x'0000000000000000000000000000004d', 'tmdb', '10', 'Amélie & l’été', 'amélie & l’été', 0, 0);
         INSERT INTO work_box_sets (work_id, provider, value, title) SELECT id, 'tmdb', '10', 'A set' FROM works",
    )
    .await;
    let named = ["Amélie & l’été"; 4];
    let term = |types: &str, term: &str| format!("/Items?recursive=true&searchTerm={term}&includeItemTypes={types}");
    // Those as near by name, the way asked with no sort of the app's own.
    let playlists = term("Playlist", "e");
    let descending = format!("{playlists}&sortOrder=Descending");
    s.finds(WEB, &token, &[(playlists, &["Amélie & l’été", "Heat"]), (descending, &["Heat", "Amélie & l’été"])]).await;
    // Without its accents, its punctuation or its apostrophe, its words in
    // any order and each only begun, and with what it's written with.
    for (asked, found) in [
        ("amelie", true),
        ("am%C3%A9lie", true),
        ("AMELIE%20lete", true),
        ("ete%20amelie", false),
        ("lete%20ame", true),
        ("am%C3%A9lie%20%26%20l%E2%80%99", true),
        ("%C3%A9lie", true),
        ("elie", false),
        // No word at all.
        ("%26", true),
        ("%21%3F", false),
        ("amelie%20heat", false),
    ] {
        let times = |n: usize| &named[..if found { n } else { 0 }];
        let table = [
            (term("Movie", asked), times(1)),
            (term("Playlist", asked), times(1)),
            (term("BoxSet", asked), times(2)),
            (term("Movie,BoxSet,Playlist", asked), times(4)),
        ];
        s.finds(WEB, &token, &table).await;
    }
}

/// A search lists the nearest names first, as Jellyfin does: the whole of
/// what's typed, what begins with it, what has a word that does, then the
/// rest. A show's many episodes don't crowd out the movies and shows as near.
#[tokio::test]
async fn a_search_lists_the_nearest_first_and_episodes_after_movies_and_shows() {
    let s = server().await;
    let names_of = ["Bad Love", "Glove Story", "Love", "Love Story", "Lovely Bones", "Zoë’s Love"];
    let numbered: Vec<(u128, &str)> = (9001..).zip(names_of).collect();
    let library = films(&s, &numbered).await;
    // A show named by it, whose 120 episodes are too: one as near as can be,
    // the others as near as the show.
    s.sql(&format!(
        "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (unhex(printf('%032x', 9100)), 'show', unhex(printf('%032x', 9100)), 'en', 'Isle of Love',
                     'Isle of Love', 'provider', 0);
         INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
             VALUES (unhex(printf('%032x', 9101)), 'season', unhex(printf('%032x', 9100)),
                     unhex(printf('%032x', 9100)), 'en', 'Season 1', 'Season 1', 1, 'provider', 0);
         WITH RECURSIVE n (n) AS (VALUES (1) UNION ALL SELECT n + 1 FROM n WHERE n < 120)
         INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
             SELECT unhex(printf('%032x', 9200 + n)), 'episode', unhex(printf('%032x', 9101)),
                    unhex(printf('%032x', 9100)), 'en', iif(n = 120, 'Love', printf('My Love %03d', n)), 'x', n,
                    'provider', 0 FROM n;
         INSERT INTO copies (id, work_id, origin, added, seq)
             SELECT id, id, 'scanned', 0, 0 FROM works WHERE kind = 'episode';
         INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             SELECT x'{}', id, parent_id, root_id, kind, 1, 1, 0 FROM works WHERE root_id <> id OR kind = 'show'",
        library.simple()
    ))
    .await;
    let (token, user) = s.sign_in(WEB).await;
    let of =
        |types: &str, asked: &str| format!("/Items?recursive=true&searchTerm=love&includeItemTypes={types}{asked}");
    let films = ["Love", "Love Story", "Lovely Bones", "Bad Love", "Zoë’s Love", "Glove Story"];
    // Jellyfin's order for it, whatever sort an app names: that sorts what's
    // as near.
    let descending = ["Love", "Lovely Bones", "Love Story", "Zoë’s Love", "Bad Love", "Glove Story"];
    let table = [
        (of("Movie", ""), &films[..]),
        (of("Movie", "&sortBy=SortName"), &films),
        (of("Movie", "&sortBy=SortName&sortOrder=Descending"), &descending),
        (of("Series", ""), &["Isle of Love"]),
        (format!("/Items?searchTerm=love&parentId={}&includeItemTypes=Movie", library.simple()), &films),
        // Gathered from their shows, with the seasons asked for too.
        (of("Movie,Season", ""), &films),
        // What's typed is read as names are.
        ("/Items?recursive=true&searchTerm=zoes%20love&includeItemTypes=Movie".to_owned(), &["Zoë’s Love"]),
    ];
    s.finds(WEB, &token, &table).await;

    let episodes = s.items(WEB, &token, &of("Episode", "")).await;
    assert_eq!(names(&episodes)[..3], ["Love", "My Love 001", "My Love 002"]);
    // Roku's app reads a page of a hundred, for each of its rows.
    let page = s.items(WEB, &token, &rokus_search(&user, "love")).await;
    assert_eq!(page.len(), 100);
    let of_kind = |kind: &str| -> Vec<&str> {
        page.iter().filter(|i| i["Type"] == kind).map(|i| i["Name"].as_str().unwrap()).collect()
    };
    assert_eq!(of_kind("Series"), ["Isle of Love"]);
    let near = of_kind("Movie");
    assert_eq!(near, films[..5], "all but the least near, with {} episodes", of_kind("Episode").len());
    // Pages of any length are the one order.
    let web = "Movie,Series,Episode,BoxSet,Playlist,TvChannel";
    let whole = s.items(WEB, &token, &of(web, "&limit=800")).await;
    assert_eq!(whole.len(), 127);
    for limit in [1, 7, 60, 100] {
        let mut paged = Vec::new();
        for start in (0..127).step_by(limit) {
            let page = format!("&limit={limit}&startIndex={start}");
            paged.extend(s.items(WEB, &token, &of(web, &page)).await);
        }
        assert_eq!(names(&paged), names(&whole), "{limit}");
    }
}

/// Roku's app asks for a page of 100 and no more, whatever is found.
#[tokio::test]
async fn a_search_that_finds_a_page_of_titles_leaves_room_for_each_other_type() {
    let s = server().await;
    let titles: Vec<(u128, String)> = (0..120).map(|n| (10_000 + n, format!("Night {n:03}"))).collect();
    films(&s, &titles.iter().map(|(n, title)| (*n, title.as_str())).collect::<Vec<_>>()).await;
    s.sql(
        "WITH RECURSIVE n (n) AS (VALUES (1) UNION ALL SELECT n + 1 FROM n WHERE n < 15)
         INSERT INTO playlists (id, profile_id, title, created, updated, seq)
             SELECT unhex(printf('%032x', 500 + n)), (SELECT id FROM profiles), printf('Nap %02d', n), n, 0, 0 FROM n",
    )
    .await;
    let (token, user) = s.sign_in(WEB).await;
    let collection = format!("/Collections?name=Nights&ids={}", Uuid::from_u128(10_000).simple());
    assert_eq!(s.send(WEB, Some(&token), Method::POST, &collection, None).await.status(), StatusCode::OK);

    let of_type = |items: &[Value], kind: &str| -> Vec<String> {
        items.iter().filter(|i| i["Type"] == kind).map(|i| i["Name"].as_str().unwrap().to_owned()).collect()
    };
    let roku = rokus_search(&user, "n");
    let page = s.items(WEB, &token, &roku).await;
    assert_eq!(page.len(), 100);
    let counts = ["Movie", "BoxSet", "Playlist", "TvChannel"].map(|kind| of_type(&page, kind).len());
    assert_eq!(counts, [87, 1, 10, 2]);

    // Whatever the pages' length, they give all of it, each once, in the one
    // order, and each type's in its own.
    let whole = s.get(WEB, &token, &webs_search("n")).await;
    let (whole, total) = (whole["Items"].as_array().unwrap(), &whole["TotalRecordCount"]);
    assert_eq!((whole.len(), total), (138, &json!(138)));
    assert_eq!(names(&whole[..100]), names(&page));
    for kind in ["Movie", "Playlist", "TvChannel"] {
        let alone = s.items(WEB, &token, &format!("/Items?recursive=true&searchTerm=n&includeItemTypes={kind}")).await;
        assert_eq!(of_type(whole, kind), names(&alone), "{kind}");
    }
    let paged = async |uri: &str, limit: usize| {
        let mut found = Vec::new();
        for start in (0..140).step_by(limit) {
            let answer = s.get(WEB, &token, &format!("{uri}&startIndex={start}&limit={limit}")).await;
            assert_eq!(answer["TotalRecordCount"], 138, "{start}, {limit}");
            found.extend(answer["Items"].as_array().unwrap().clone());
        }
        found
    };
    let mixed = "/Items?recursive=true&searchTerm=n&includeItemTypes=Movie,BoxSet,Playlist,TvChannel";
    for limit in [1, 7, 60, 100, 137] {
        assert_eq!(names(&paged(mixed, limit).await), names(whole), "{limit}");
    }
    // Shuffled too, by one shuffle.
    let shuffled = paged(&format!("{mixed}&sortBy=Random"), 30).await;
    assert_eq!(counts, ["Movie", "BoxSet", "Playlist", "TvChannel"].map(|kind| of_type(&shuffled[..100], kind).len()));
    let sorted = |items: &[Value]| {
        let mut names: Vec<String> = names(items).into_iter().map(str::to_owned).collect();
        names.sort();
        names
    };
    assert_ne!(names(&shuffled), names(whole));
    assert_eq!(sorted(&shuffled), sorted(whole));
    // And where what's shown is excluded: from where it was, and from the
    // start, as Swiftfin asks, of what's left.
    for by_start in [true, false] {
        let mut shown: Vec<Value> = Vec::new();
        while shown.len() < 138 {
            let ids: Vec<&str> = shown.iter().map(|i| i["Id"].as_str().unwrap()).collect();
            let start = if by_start { shown.len() } else { 0 };
            let uri = format!("{mixed}&sortBy=Random&startIndex={start}&limit=60&excludeItemIds={}", ids.join(","));
            let answer = s.get(WEB, &token, &uri).await;
            assert_eq!(answer["TotalRecordCount"], json!(138 - if by_start { 0 } else { shown.len() }));
            let page = answer["Items"].as_array().unwrap();
            assert_eq!(page.len(), 60.min(138 - shown.len()));
            shown.extend(page.clone());
        }
        assert_eq!(sorted(&shown), sorted(whole));
    }
    // One not yet shown keeps its place past the start, so the rest keep theirs.
    let random = format!("{mixed}&sortBy=Random");
    s.items(WEB, &token, &format!("{random}&limit=60")).await;
    let page = s.items(WEB, &token, &format!("{random}&startIndex=60&limit=20")).await;
    let left = page[5]["Id"].as_str().unwrap();
    let rest = s.items(WEB, &token, &format!("{random}&startIndex=60&limit=20&excludeItemIds={left}")).await;
    assert_eq!(names(&rest), [&names(&page)[..5], &names(&page)[6..]].concat());
    // Far past the end, none.
    let past = s.get(WEB, &token, &format!("{mixed}&startIndex=9223372036854775807&limit=100")).await;
    assert_eq!((&past["Items"], &past["TotalRecordCount"]), (&json!([]), &json!(138)));
}

/// A search looks at the guide of every channel the profile is listed, past
/// the 500 a guide is read for, and of no other.
#[tokio::test]
async fn a_search_for_programs_covers_the_whole_lineup_the_profile_sees() {
    let s = server().await;
    let (news, kids) = (s.group("News").await, s.group("Kids").await);
    let hidden = Uuid::from_u128(77);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET role = 3").execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO live_groups (id, name, hidden, rank) SELECT ?1, 'Hidden', 1, 99")
        .bind(hidden)
        .execute(&mut *tx)
        .await
        .unwrap();
    // 700 more after the four, one in seven hidden: those in a hidden group
    // aren't shown. Each has one program on now, "Late 0" to "Late 699".
    let sql = "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 699)
         INSERT INTO live_channels (id, name, search_name, number, group_id, shown, rank, created, guide, guide_channel)
         SELECT randomblob(16), 'More ' || i, 'more ' || i, CAST(1000 + i AS TEXT),
                CASE WHEN i % 7 = 0 THEN ?1 WHEN i % 2 = 0 THEN ?2 ELSE ?3 END, i % 7 != 0, 1000 + i, 0, g.guide, 'more' || i
         FROM n, (SELECT guide FROM live_channels WHERE name = 'BBC One') g";
    sqlx::query(sql).bind(hidden).bind(news).bind(kids).execute(&mut *tx).await.unwrap();
    let sql = "INSERT INTO live_programs (guide, channel, start, stop, title, search_title)
         SELECT guide, guide_channel, ?1 - 60000, ?1 + 60000, 'Late ' || substr(name, 6), 'late ' || substr(name, 6)
         FROM live_channels WHERE name LIKE 'More %'";
    let now = i64::try_from(NOW_SECS).unwrap() * 1000;
    sqlx::query(sql).bind(now).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let programs = "/Items?recursive=true&includeItemTypes=LiveTvProgram";
    let counted = async |asked: &str| s.get(WEB, &token, &format!("{programs}&limit=3&{asked}")).await;

    // 693 is hidden. 699 is odd (Kids), 698 even (News).
    let table = |found: [&'static [&'static str]; 3]| {
        let asked = ["searchTerm=late%20698", "searchTerm=late%20699", "searchTerm=late%20693"];
        asked.into_iter().zip(found).map(|(asked, found)| (format!("{programs}&{asked}"), found)).collect::<Vec<_>>()
    };
    s.finds(WEB, &token, &table([&["Late 698"], &["Late 699"], &[]])).await;
    assert_eq!(counted("searchTerm=late").await["TotalRecordCount"], 600);
    assert_eq!(counted("nameStartsWith=L").await["TotalRecordCount"], 600);
    assert_eq!(counted("searchTerm=late&hasParentalRating=false").await["TotalRecordCount"], 600, "judged");
    // Every channel shown in one answer, past the 500 a guide is read for.
    let channels = s.get(WEB, &token, "/Items?recursive=true&includeItemTypes=LiveTvChannel").await;
    assert_eq!((&channels["TotalRecordCount"], channels["Items"].as_array().unwrap().len()), (&json!(604), 604));
    // Not counted where the app says not to: up to the page's last.
    let page = counted("searchTerm=late&enableTotalRecordCount=false&startIndex=2").await;
    assert_eq!((&page["TotalRecordCount"], page["Items"].as_array().unwrap().len()), (&json!(5), 3));

    // A favorite's come first of those on at once, as a guide lists them.
    let seeing = Seeing { profile, groups: None };
    let sql = "SELECT id FROM live_channels WHERE name = 'More 698'";
    let last: Uuid = sqlx::query_scalar(sql).fetch_one(s.db.read()).await.unwrap();
    s.live.set_favorite(&seeing, last, true).await.unwrap();
    assert_eq!(names(counted("searchTerm=late").await["Items"].as_array().unwrap()), ["Late 698", "Late 1", "Late 2"]);

    // Only its groups', whatever's asked, and only those the setting lists.
    let limited = limits::Limits { live_groups: Some(vec![kids]), ..limits::Limits::default() };
    s.limits.set(profile, limited).await.unwrap();
    s.finds(WEB, &token, &table([&[], &["Late 699"], &[]])).await;
    assert_eq!(counted("searchTerm=late").await["TotalRecordCount"], 300);
    s.limits.set(profile, limits::Limits::default()).await.unwrap();
    let chosen = SettingsChange { jellyfin_channels: Some(AppChannels::FavoritesAndPins), ..SettingsChange::default() };
    s.live.set_settings(chosen).await.unwrap();
    s.finds(WEB, &token, &table([&["Late 698"], &[], &[]])).await;
    s.live.set_pins(&seeing, &[kids]).await.unwrap();
    s.finds(WEB, &token, &table([&["Late 698"], &["Late 699"], &[]])).await;
}

#[tokio::test]
async fn playback_user_is_checked_before_tuning_or_returning_an_open_stream() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let admin = s.accounts.profile_by_id(profile).await.unwrap().unwrap();
    let guest = Uuid::from_u128(42);
    s.accounts.add_moved_profile(guest, admin.account, "Guest").await.unwrap();
    let channel = s.channel("BBC One").await;
    let path = format!("/Items/{channel}/PlaybackInfo");
    let target = format!("{path}?UserId={guest}");
    let body = json!({"AutoOpenLiveStream":true, "DeviceProfile":web_profile(), "UserId":guest});
    let kids = limits::Limits { live_groups: Some(vec![s.group("Kids").await]), ..Default::default() };
    s.limits.set(guest, kids).await.unwrap();
    let post = async |uri: &str, body: Value| s.send(WEB, Some(&token), Method::POST, uri, Some(body)).await;
    assert_eq!(post(&path, body.clone()).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(post(&format!("{path}?UserId=bad"), body.clone()).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(s.tuning.sessions(), 0);
    assert_eq!(s.tuning.tuners(), 0);

    s.limits.set(guest, limits::Limits::default()).await.unwrap();
    let opened = s.play(WEB, &token, &guest.to_string(), &channel).await;
    let original = &s.tuning.activity().await[0];
    assert_eq!(original.profile, profile);
    s.sql("UPDATE profiles SET role = 3").await;
    let mut retry = body.clone();
    retry["LiveStreamId"] = opened["MediaSources"][0]["LiveStreamId"].clone();
    assert!(retry["LiveStreamId"].is_string());
    assert_eq!(post(&path, retry).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.send(WEB, Some(&token), Method::GET, &target, None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(post(&target, body.clone()).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(s.tuning.sessions(), 1);
    assert_eq!(s.tuning.activity().await[0].id, original.id);
    let matching = format!("{path}?UserId={user}");
    assert_eq!(post(&matching, body).await.status(), StatusCode::OK);
}
