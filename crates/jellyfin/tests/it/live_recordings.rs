//! Recording Live TV as Jellyfin's apps do it (jellyfin.md#live-tv), their
//! calls replayed as they make them, over an M3U playlist, its XMLTV guide
//! and MPEG-TS feeds served locally, the clock moved on by hand: a timer
//! made from a program's defaults and canceled, a series timer and its
//! episodes, programs marked with their timers, a conflict shown as the
//! timers' status (moved, or missed), a recording under way, a finished
//! recording listed, playing and deleted like any item, and what a
//! profile that doesn't record, a member and an administrator each see.
//!
//! As of jellyfin-web's `recordinghelper`, `recordingcreator`,
//! `recordingeditor`, `seriesrecordingeditor` and `livetvschedule`, and
//! Swiftfin's calls through Jellyfin's Swift SDK (`createTimer`,
//! `getTimers`, `getRecordings`, `cancelTimer`), with the SDK's names for
//! the parameters.

#![allow(clippy::unwrap_used)]

use crate::live_tv::feed;
use crate::shapes;

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use catalog::{NewLibrary, NewLocation, Probed};
use context::{Clock, Context, ManualClock, SystemRandom};
use http_body_util::BodyExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live::recordings::{Asker, NewRule, RecordTimings, RecordingChange, RecordingState, Recordings, RuleKind};
use live::tuning::{Timings, Tuning};
use live::{Live, ProviderChange, Seeing};
use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;
use tower::ServiceExt;
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const SWIFTFIN: &str = r#"MediaBrowser Client="Swiftfin iOS", Device="iPhone", DeviceId="iphone-1", Version="1.3.0""#;
const WEB: &str = r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="firefox-1", Version="10.11.0""#;
/// The clock's start: 2027-01-15, 08:00 UTC.
const T0: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;

/// The guide, from 08:00: EastEnders' second episode at 08:10 (again at
/// 10:10) and its third at 09:10, then a film, on BBC One; football on
/// Sky Sports and Bluey on CBeebies at 08:10; and two series both called
/// The Office, on BBC One at 14:00 and Sky Sports at 15:00, which the
/// guide tells apart by their series ids ([`Server::series_ids`]).
const GUIDE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
<channel id="bbc1.uk"><display-name>BBC One</display-name></channel>
<channel id="skysports.uk"><display-name>Sky Sports</display-name></channel>
<channel id="cbeebies.uk"><display-name>CBeebies</display-name></channel>
<programme start="20270115081000 +0000" stop="20270115084000 +0000" channel="bbc1.uk"><title>EastEnders</title><sub-title>Episode 2</sub-title><desc>In the Square.</desc><category>Drama</category><episode-num system="xmltv_ns">0.1.</episode-num></programme>
<programme start="20270115091000 +0000" stop="20270115094000 +0000" channel="bbc1.uk"><title>EastEnders</title><sub-title>Episode 3</sub-title><category>Drama</category><episode-num system="xmltv_ns">0.2.</episode-num></programme>
<programme start="20270115101000 +0000" stop="20270115104000 +0000" channel="bbc1.uk"><title>EastEnders</title><sub-title>Episode 2</sub-title><desc>In the Square.</desc><category>Drama</category><episode-num system="xmltv_ns">0.1.</episode-num></programme>
<programme start="20270115110000 +0000" stop="20270115130000 +0000" channel="bbc1.uk"><title>The Great Escape</title><category>Movie</category><date>1963</date></programme>
<programme start="20270115081000 +0000" stop="20270115084000 +0000" channel="skysports.uk"><title>Football Live</title><category>Sports</category></programme>
<programme start="20270115081000 +0000" stop="20270115084000 +0000" channel="cbeebies.uk"><title>Bluey</title><category>Children</category></programme>
<programme start="20270115140000 +0000" stop="20270115143000 +0000" channel="bbc1.uk"><title>The Office</title><category>Comedy</category></programme>
<programme start="20270115150000 +0000" stop="20270115153000 +0000" channel="skysports.uk"><title>The Office</title><category>Comedy</category></programme>
</tv>
"#;

async fn playlist(axum::extract::State(base): axum::extract::State<String>) -> String {
    let mut text = format!("#EXTM3U url-tvg=\"{base}/guide.xml\"\n");
    for (name, id, group, number) in [
        ("BBC One", "bbc1.uk", "UK| Entertainment", "1"),
        ("Sky Sports", "skysports.uk", "UK| Sport", "401"),
        ("CBeebies", "cbeebies.uk", "UK| Kids", "201"),
    ] {
        let key: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        let _ = writeln!(
            text,
            "#EXTINF:-1 tvg-id=\"{id}\" tvg-chno=\"{number}\" group-title=\"{group}\",{name}\n{base}/s/{key}.ts"
        );
    }
    text
}

async fn guide() -> Response {
    ([("content-type", "application/xml")], GUIDE).into_response()
}

struct Server {
    _dir: tempfile::TempDir,
    router: Router,
    clock: Arc<ManualClock>,
    db: db::Db,
    live: Live,
    catalog: catalog::Catalog,
    recordings: Recordings,
    limits: limits::ProfileLimits,
    accounts: accounts::Accounts,
    shows: Uuid,
}

async fn server() -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let feeds = Router::new()
        .route("/list.m3u", get(playlist))
        .route("/guide.xml", get(guide))
        .route("/s/{name}", get(feed))
        .with_state(base.clone());
    tokio::spawn(async move { axum::serve(listener, feeds).await });

    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(u64::try_from(T0 / 1000).unwrap()));
    let context = Context::new(clock.clone(), Arc::new(SystemRandom));
    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    registry.register(Arc::new(sources_local::Local)).unwrap();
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
    // One connection: two channels recording at once is a conflict.
    let change = ProviderChange { connection_limit: Some(1), reserve: Some(0), ..ProviderChange::default() };
    live.change_provider(info.id, change).await.unwrap();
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
    let local = sources_local::this_computer(&connections).await.unwrap();
    let library = |name: &str, kind: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        NewLibrary {
            name: name.into(),
            kind: kind.into(),
            language: "en".into(),
            country: "GB".into(),
            locations: vec![NewLocation { connection: local, root: root.to_string_lossy().into_owned() }],
        }
    };
    let shows = catalog.add_library(library("Shows", "shows")).await.unwrap().library.id;
    catalog.add_library(library("Movies", "movies")).await.unwrap();
    let playback = playback::Playback::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        playback::Transcoders::new(),
    );
    let profile_limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let seer = limits::Seer::new(profile_limits.clone(), Arc::new(accounts.clone()));
    let recordings = Recordings::new(
        tuning.clone(),
        catalog.clone(),
        Some(seer.clone()),
        None,
        dir.path().join("recordings"),
        RecordTimings { poll: Duration::from_millis(10), ..RecordTimings::default() },
    );
    let jellyfin = jellyfin::Jellyfin::new(
        context,
        accounts.clone(),
        catalog.clone(),
        playback,
        Some(blobs),
        seer,
        &[5; 32],
        i18n::ServerLanguage::new(),
    )
    .with_live(tuning)
    .with_recordings(recordings.clone());
    let router = jellyfin.router();
    Server { _dir: dir, router, clock, db, live, catalog, recordings, limits: profile_limits, accounts, shows }
}

async fn json_of(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or(Value::Null)
}

impl Server {
    async fn send(&self, app: &str, token: &str, method: Method, uri: &str, body: Option<Value>) -> Response {
        let authorization = format!(r#"{app}, Token="{token}""#);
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
        let answer = self.send(app, token, Method::GET, uri, None).await;
        assert_eq!(answer.status(), StatusCode::OK, "{uri}");
        json_of(answer).await
    }

    /// A POST or DELETE's status.
    async fn status(&self, app: &str, token: &str, method: Method, uri: &str, body: Option<Value>) -> StatusCode {
        self.send(app, token, method, uri, body).await.status()
    }

    /// A list of `model`s' items, each checked against Jellyfin's model.
    async fn list(&self, app: &str, token: &str, uri: &str, model: &str) -> Vec<Value> {
        let answer = self.get(app, token, uri).await;
        shapes::check(&format!("{model}QueryResult"), &answer);
        let items = answer["Items"].as_array().unwrap().clone();
        for item in &items {
            check(model, item);
        }
        items
    }

    async fn timers(&self, app: &str, token: &str, query: &str) -> Vec<Value> {
        self.list(app, token, &format!("/LiveTv/Timers{query}"), "TimerInfoDto").await
    }

    /// Signs Sam in from `app`: the token, and the user's id.
    async fn sign_in(&self, app: &str) -> (String, String) {
        let body = json!({ "Username": "sam", "Pw": PASSWORD });
        let request = Request::builder()
            .method(Method::POST)
            .uri("/Users/AuthenticateByName")
            .header("authorization", app)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let answer = json_of(answer).await;
        (answer["AccessToken"].as_str().unwrap().to_owned(), answer["User"]["Id"].as_str().unwrap().to_owned())
    }

    async fn channel(&self, name: &str) -> Uuid {
        let seeing = Seeing { profile: Uuid::nil(), groups: None };
        let page = self.live.channels_for(&seeing, &live::Filter::default(), None, 200).await.unwrap();
        page.items.into_iter().find(|c| c.name == name).unwrap().id
    }

    /// The guide's programs on `channels`, as jellyfin-web's guide asks
    /// for them.
    async fn programs(&self, token: &str, user: &str, channels: &[Uuid]) -> Vec<Value> {
        let ids: Vec<String> = channels.iter().map(|c| c.simple().to_string()).collect();
        let uri = format!(
            "/LiveTv/Programs?UserId={user}&ChannelIds={}&MinStartDate=2027-01-15T07:00:00.000Z\
             &MaxStartDate=2027-01-15T23:00:00.000Z&ImageTypeLimit=1&EnableImageTypes=Primary&EnableTotalRecordCount=false",
            ids.join(",")
        );
        self.list(WEB, token, &uri, "BaseItemDto").await
    }

    /// The program named `name` starting at `start` (minutes from 08:00).
    async fn program(&self, token: &str, user: &str, channel: Uuid, name: &str, start: i64) -> Value {
        let at = format!("2027-01-15T{:02}:{:02}:00.0000000Z", 8 + start / 60, start % 60);
        let programs = self.programs(token, user, &[channel]).await;
        programs
            .into_iter()
            .find(|p| p["Name"] == name && p["StartDate"] == at)
            .unwrap_or_else(|| panic!("{name} {at}"))
    }

    /// Records a program as jellyfin-web does: the defaults for it, then
    /// a timer or a series timer made from them, changed by `change`.
    async fn record(&self, token: &str, program: &str, series: bool, change: Value) -> StatusCode {
        let mut body = self.get(WEB, token, &format!("/LiveTv/Timers/Defaults?programId={program}")).await;
        shapes::check("SeriesTimerInfoDto", &body);
        for (key, value) in change.as_object().unwrap() {
            body[key] = value.clone();
        }
        let uri = if series { "/LiveTv/SeriesTimers" } else { "/LiveTv/Timers" };
        self.status(WEB, token, Method::POST, uri, Some(body)).await
    }

    /// Moves the clock to `minutes` from 08:00 and looks recordings over.
    async fn at(&self, minutes: i64) {
        let now = i64::try_from(self.clock.now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()).unwrap();
        let to = T0 + minutes * MINUTE;
        if to > now {
            self.clock.advance(Duration::from_millis(u64::try_from(to - now).unwrap()));
        }
        self.recordings.tick().await.unwrap();
    }

    async fn state_of(&self, id: &str) -> String {
        sqlx::query_scalar("SELECT state FROM live_recordings WHERE id = ?1")
            .bind(Uuid::parse_str(id).unwrap())
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    async fn until_recording(&self, id: &str) {
        for _ in 0..500 {
            if self.state_of(id).await == "recording" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never recording, still {}", self.state_of(id).await);
    }

    /// Records the timer `id`, on from `start` and over by `end`, in minutes
    /// from 08:00, and waits until everyone was told it's recorded: a moment
    /// after its state says so, and what the lists kept go by.
    async fn record_whole(&self, id: &str, start: i64, end: i64) {
        self.at(start).await;
        self.until_written(id).await;
        let mut changes = self.recordings.changes();
        self.at(end).await;
        self.until_recorded(&mut changes, id).await;
    }

    /// Waits until the timer `id` records and has written something: one
    /// that wrote nothing would fail.
    async fn until_written(&self, id: &str) {
        self.until_recording(id).await;
        let recording = Uuid::parse_str(id).unwrap();
        let file = self._dir.path().join("recordings/.partial").join(format!("{recording}.ts"));
        let written = async {
            while std::fs::metadata(&file).map_or(0, |file| file.len()) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), written).await.unwrap_or_else(|_| panic!("nothing was written"));
    }

    /// Waits until everyone was told the timer `id` is recorded.
    async fn until_recorded(&self, changes: &mut Receiver<RecordingChange>, id: &str) {
        let recording = Uuid::parse_str(id).unwrap();
        let told = async {
            loop {
                match changes.recv().await {
                    Ok(RecordingChange::Changed { recording: told, state: RecordingState::Recorded, .. })
                        if told == recording =>
                    {
                        return;
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => panic!("the changes ended"),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(30), told)
            .await
            .unwrap_or_else(|_| panic!("never told it's recorded"));
    }

    /// Gives the two series called The Office their series ids, as a guide
    /// with them (Schedules Direct's) has them.
    async fn series_ids(&self) {
        let mut tx = self.db.write().await.unwrap();
        for (channel, series) in [("bbc1.uk", "SH-US"), ("skysports.uk", "SH-UK")] {
            sqlx::query("UPDATE live_programs SET series_id = ?2 WHERE title = 'The Office' AND channel = ?1")
                .bind(channel)
                .bind(series)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// Gives every recording `categories`, as JSON.
    async fn categories(&self, categories: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE live_recordings SET categories = ?1").bind(categories).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// Makes Sam a member, or gives back the role Sam had.
    async fn set_role(&self, role: i64) -> i64 {
        let was: i64 =
            sqlx::query_scalar("SELECT role FROM profiles WHERE name = 'sam'").fetch_one(self.db.read()).await.unwrap();
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE profiles SET role = ?1 WHERE name = 'sam'").bind(role).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        was
    }

    /// Another account's profile, a member.
    async fn other_profile(&self) -> Uuid {
        let (account, profile) = (Uuid::from_u128(7), Uuid::from_u128(77));
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'kim', 0)")
            .bind(account)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'kim', 3, 1, 0)")
            .bind(profile)
            .bind(account)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        profile
    }
}

/// A value checked against Jellyfin's model `model`, and what it holds.
fn check(model: &str, value: &Value) {
    shapes::check(model, value);
    for key in ["ProgramInfo", "CurrentProgram"] {
        if let Some(item) = value.get(key) {
            shapes::check("BaseItemDto", item);
        }
    }
    if let Some(data) = value.get("UserData") {
        shapes::check("UserItemDataDto", data);
    }
}

fn id(value: &Value) -> String {
    value["Id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn generic_defaults_and_absent_timers_are_reads_only() {
    let s = server().await;
    let (token, _) = s.sign_in(WEB).await;
    let defaults = s.get(WEB, &token, "/LiveTv/Timers/Defaults").await;
    shapes::check("SeriesTimerInfoDto", &defaults);
    assert_eq!(s.get(WEB, &token, "/LiveTv/Timers/Defaults?ProgramId=").await, defaults);
    assert_eq!(defaults["ChannelId"], Uuid::nil().simple().to_string());
    assert_eq!(defaults["StartDate"], "0001-01-01T00:00:00.0000000Z");
    assert_eq!(defaults["EndDate"], defaults["StartDate"]);
    assert_eq!(defaults["RecordAnyChannel"], false);
    assert_eq!(defaults["RecordNewOnly"], true);
    for key in ["Name", "ChannelName", "Id", "ProgramId"] {
        assert!(defaults.get(key).is_none(), "{key}");
    }

    let missing = "ffffffffffffffffffffffffffffffff";
    let uri = format!("/LiveTv/Timers/{missing}");
    let response = s.send(WEB, &token, Method::GET, &uri, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "application/json");
    assert_eq!(response.into_body().collect().await.unwrap().to_bytes(), "null");
    for (method, path) in [
        (Method::GET, format!("/LiveTv/SeriesTimers/{missing}")),
        (Method::GET, format!("/LiveTv/Timers/Defaults?ProgramId={missing}")),
        (Method::POST, uri.clone()),
        (Method::DELETE, uri),
    ] {
        assert_eq!(s.status(WEB, &token, method, &path, Some(json!({}))).await, StatusCode::NOT_FOUND);
    }
    for query in ["ProgramId=bad", "ProgramId=00000000000000000000000000000000", "ChannelId=bad", "StartDate=bad"] {
        let uri = format!("/LiveTv/Timers/Defaults?{query}");
        assert_eq!(s.status(WEB, &token, Method::GET, &uri, None).await, StatusCode::BAD_REQUEST);
    }
    for path in ["/LiveTv/Timers", "/LiveTv/SeriesTimers"] {
        for body in [json!({}), json!({"ProgramId": Uuid::nil()})] {
            assert_eq!(s.status(WEB, &token, Method::POST, path, Some(body)).await, StatusCode::BAD_REQUEST);
        }
    }
    assert!(s.timers(WEB, &token, "").await.is_empty());
}

#[tokio::test]
async fn jellyfin_web_records_a_program_and_a_series_and_cancels_them() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let me = s.get(WEB, &token, "/Users/Me").await;
    assert_eq!(me["Policy"]["EnableLiveTvManagement"], true, "the record buttons show");
    let bbc = s.channel("BBC One").await;
    let episode = s.program(&token, &user, bbc, "EastEnders", 10).await;
    assert!(episode.get("TimerId").is_none());

    // The defaults: the server's, no padding.
    let defaults = s.get(WEB, &token, &format!("/LiveTv/Timers/Defaults?programId={}", id(&episode))).await;
    assert_eq!(defaults["PrePaddingSeconds"], 0);
    assert_eq!(defaults["ChannelId"], bbc.simple().to_string());
    assert_eq!(defaults["Name"], "EastEnders");
    assert_eq!(defaults["RecordAnyChannel"], true);
    assert_eq!(defaults["RecordNewOnly"], false);
    let by_start = format!("/LiveTv/Timers/Defaults?ChannelId={bbc}&StartDate=2027-01-15T08:10:00Z");
    assert_eq!(s.get(WEB, &token, &by_start).await, defaults);

    // One program, with a minute's padding before; asked twice, as a
    // double tap does, it's made once.
    let made = s.record(&token, &id(&episode), false, json!({ "PrePaddingSeconds": 60 })).await;
    assert_eq!(made, StatusCode::NO_CONTENT);
    assert_eq!(s.record(&token, &id(&episode), false, json!({})).await, StatusCode::NO_CONTENT);
    let timers = s.timers(WEB, &token, "?IsActive=false&IsScheduled=true").await;
    assert_eq!(timers.len(), 1, "{timers:?}");
    let timer = &timers[0];
    assert_eq!(timer["ProgramId"], episode["Id"]);
    assert_eq!(timer["PrePaddingSeconds"], 60);
    assert_eq!(timer["Status"], "New");
    assert!(timer.get("SeriesTimerId").is_none());
    assert_eq!(timer["ProgramInfo"]["TimerId"], timer["Id"]);
    // The guide marks it, as the red dot.
    let marked = s.program(&token, &user, bbc, "EastEnders", 10).await;
    assert_eq!(marked["TimerId"], timer["Id"]);
    assert_eq!(marked["Status"], "New");
    assert!(s.program(&token, &user, bbc, "EastEnders", 70).await.get("TimerId").is_none());

    // jellyfin-web's editor sends the timer back with its padding changed.
    let mut edited = s.get(WEB, &token, &format!("/LiveTv/Timers/{}", id(timer))).await;
    check("TimerInfoDto", &edited);
    edited["PostPaddingSeconds"] = json!(120);
    let uri = format!("/LiveTv/Timers/{}", id(timer));
    assert_eq!(s.status(WEB, &token, Method::POST, &uri, Some(edited)).await, StatusCode::NO_CONTENT);
    assert_eq!(s.get(WEB, &token, &uri).await["PostPaddingSeconds"], 120);

    // Canceled: off the schedule, its one-program rule gone with it.
    assert_eq!(s.status(WEB, &token, Method::DELETE, &uri, None).await, StatusCode::NO_CONTENT);
    assert!(s.timers(WEB, &token, "").await.is_empty());
    assert!(s.program(&token, &user, bbc, "EastEnders", 10).await.get("TimerId").is_none());
    let owner = Asker { profile: Uuid::parse_str(&user).unwrap(), admin: true };
    assert!(s.recordings.rules(&owner).await.unwrap().is_empty());

    // The series: each episode once, the 10:10 repeat left out, kept 3.
    let change = json!({ "KeepUpTo": 3, "RecordAnyChannel": false });
    assert_eq!(s.record(&token, &id(&episode), true, change).await, StatusCode::NO_CONTENT);
    let series =
        s.list(WEB, &token, "/LiveTv/SeriesTimers?SortBy=SortName&SortOrder=Ascending", "SeriesTimerInfoDto").await;
    assert_eq!(series.len(), 1);
    let rule = &series[0];
    assert_eq!(rule["Name"], "EastEnders");
    assert_eq!(rule["KeepUpTo"], 3);
    assert_eq!(rule["RecordAnyChannel"], false);
    assert_eq!(rule["RecordNewOnly"], false);
    assert_eq!(rule["ChannelId"], bbc.simple().to_string());
    let timers = s.timers(WEB, &token, "").await;
    let starts: Vec<&str> = timers.iter().map(|t| t["StartDate"].as_str().unwrap()).collect();
    assert_eq!(starts, ["2027-01-15T08:10:00.0000000Z", "2027-01-15T09:10:00.0000000Z"]);
    assert!(timers.iter().all(|t| t["SeriesTimerId"] == rule["Id"]));
    let third = s.program(&token, &user, bbc, "EastEnders", 70).await;
    assert_eq!(third["SeriesTimerId"], rule["Id"]);
    let of_rule = s.get(WEB, &token, &format!("/LiveTv/Programs?SeriesTimerId={}", id(rule))).await;
    assert_eq!(of_rule["TotalRecordCount"], 2);

    // Its editor: padding changes, new-only can't.
    let uri = format!("/LiveTv/SeriesTimers/{}", id(rule));
    let mut edited = s.get(WEB, &token, &uri).await;
    edited["RecordNewOnly"] = json!(true);
    assert_eq!(s.status(WEB, &token, Method::POST, &uri, Some(edited.clone())).await, StatusCode::BAD_REQUEST);
    edited["RecordNewOnly"] = json!(false);
    edited["PrePaddingSeconds"] = json!(30);
    assert_eq!(s.status(WEB, &token, Method::POST, &uri, Some(edited)).await, StatusCode::NO_CONTENT);
    let timers = s.timers(WEB, &token, "").await;
    assert!(timers.iter().all(|t| t["PrePaddingSeconds"] == 30), "{timers:?}");
    // An episode's own padding is its series timer's.
    let mut episode_timer = timers[1].clone();
    episode_timer["PostPaddingSeconds"] = json!(600);
    let episode_uri = format!("/LiveTv/Timers/{}", id(&episode_timer));
    let refused = s.status(WEB, &token, Method::POST, &episode_uri, Some(episode_timer)).await;
    assert_eq!(refused, StatusCode::BAD_REQUEST);

    // One episode canceled: the series records the other.
    assert_eq!(s.status(WEB, &token, Method::DELETE, &episode_uri, None).await, StatusCode::NO_CONTENT);
    assert_eq!(s.timers(WEB, &token, "").await.len(), 1);
    assert_eq!(s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await.len(), 1);
    // The series canceled.
    assert_eq!(s.status(WEB, &token, Method::DELETE, &uri, None).await, StatusCode::NO_CONTENT);
    assert!(s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await.is_empty());
    assert!(s.timers(WEB, &token, "").await.is_empty());

    // A film's "series" is the film, once: a timer, not a series timer.
    let film = s.program(&token, &user, bbc, "The Great Escape", 180).await;
    assert_eq!(s.record(&token, &id(&film), true, json!({})).await, StatusCode::NO_CONTENT);
    assert!(s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await.is_empty());
    let timers = s.timers(WEB, &token, "").await;
    assert_eq!(timers.len(), 1);
    assert_eq!(timers[0]["Name"], "The Great Escape");
}

#[tokio::test]
async fn a_timer_canceled_as_its_recording_ends_leaves_it_whole() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let bbc = s.channel("BBC One").await;
    let episode = s.program(&token, &user, bbc, "EastEnders", 10).await;
    assert_eq!(s.record(&token, &id(&episode), false, json!({})).await, StatusCode::NO_CONTENT);
    let timer = id(&s.timers(WEB, &token, "").await[0]);
    s.at(10).await;
    s.until_written(&timer).await;

    // Its airing is over and its file moved, but it isn't written recorded
    // yet, so its timer is still listed when it's canceled.
    let held = s.recordings.hold_final_writes().await;
    s.at(40).await;
    let partial = s._dir.path().join("recordings/.partial").join(format!("{}.ts", Uuid::parse_str(&timer).unwrap()));
    let moved = async {
        while partial.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), moved).await.expect("its file moves");
    let uri = format!("/LiveTv/Timers/{timer}");
    assert_eq!(s.status(WEB, &token, Method::DELETE, &uri, None).await, StatusCode::NO_CONTENT);
    let mut changes = s.recordings.changes();
    drop(held);
    s.until_recorded(&mut changes, &timer).await;
    assert_eq!(s.list(WEB, &token, &format!("/LiveTv/Recordings?UserId={user}"), "BaseItemDto").await.len(), 1);
    let owner = Asker { profile: Uuid::parse_str(&user).unwrap(), admin: true };
    assert_eq!(s.recordings.rules(&owner).await.unwrap().len(), 1, "with its rule");
}

#[tokio::test]
async fn a_conflict_is_the_timers_status_and_a_timer_moved_or_missed_still_answers() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let (bbc, sky, cbeebies) = (s.channel("BBC One").await, s.channel("Sky Sports").await, s.channel("CBeebies").await);
    let football = s.program(&token, &user, sky, "Football Live", 10).await;
    let eastenders = s.program(&token, &user, bbc, "EastEnders", 10).await;
    let bluey = s.program(&token, &user, cbeebies, "Bluey", 10).await;
    // One connection: the football comes first.
    assert_eq!(s.record(&token, &id(&football), false, json!({ "Priority": 2 })).await, StatusCode::NO_CONTENT);
    assert_eq!(s.record(&token, &id(&eastenders), false, json!({})).await, StatusCode::NO_CONTENT);
    assert_eq!(s.record(&token, &id(&bluey), false, json!({})).await, StatusCode::NO_CONTENT);

    let timers = s.timers(WEB, &token, "").await;
    let named = |name: &str| timers.iter().find(|t| t["Name"] == name).unwrap().clone();
    assert_eq!(named("Football Live")["Status"], "New");
    assert_eq!(named("Football Live")["Priority"], 2);
    // EastEnders moved to its repeat, under the same timer.
    let moved = named("EastEnders");
    assert_eq!(moved["Status"], "ConflictedOk");
    assert_eq!(moved["StartDate"], "2027-01-15T10:10:00.0000000Z");
    // Bluey has no other airing: it won't record, and says so.
    let lost = named("Bluey");
    assert_eq!(lost["Status"], "ConflictedNotOk");
    let marked = s.program(&token, &user, cbeebies, "Bluey", 10).await;
    assert_eq!(marked["Status"], "ConflictedNotOk");
    assert_eq!(marked["TimerId"], lost["Id"]);

    // The football records: active, in progress, and listed so.
    s.at(10).await;
    s.until_recording(&id(&named("Football Live"))).await;
    let active = s.timers(WEB, &token, "?IsActive=true").await;
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["Status"], "InProgress");
    assert_eq!(s.program(&token, &user, sky, "Football Live", 10).await["Status"], "InProgress");
    let uri =
        format!("/LiveTv/Recordings?UserId={user}&IsInProgress=true&Fields=CanDelete&EnableTotalRecordCount=false");
    let under_way = s.list(WEB, &token, &uri, "BaseItemDto").await;
    assert_eq!(under_way.len(), 1);
    assert_eq!(under_way[0]["Name"], "Football Live");
    // By the guide's categories, which the recording kept.
    let of_kind = |kind: &str| format!("/LiveTv/Recordings?IsInProgress=true&{kind}");
    assert_eq!(s.list(WEB, &token, &of_kind("IsSports=true"), "BaseItemDto").await.len(), 1);
    assert!(s.list(WEB, &token, &of_kind("IsSports=false"), "BaseItemDto").await.is_empty());
    assert!(s.list(WEB, &token, &of_kind("IsKids=true"), "BaseItemDto").await.is_empty());

    // Bluey's airing passed: its timer answers, missed, rather than not
    // being found.
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.at(45).await;
    let missed = s.get(WEB, &token, &format!("/LiveTv/Timers/{}", id(&lost))).await;
    check("TimerInfoDto", &missed);
    assert_eq!(missed["Status"], "Error");
    // EastEnders' first airing passed too: it's simply scheduled, at
    // its repeat.
    let moved = s.get(WEB, &token, &format!("/LiveTv/Timers/{}", id(&moved))).await;
    assert_eq!(moved["StartDate"], "2027-01-15T10:10:00.0000000Z");
    assert_eq!(moved["Status"], "New");
}

#[tokio::test]
async fn a_finished_recording_is_listed_plays_like_any_item_and_is_deleted() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let bbc = s.channel("BBC One").await;
    let episode = s.program(&token, &user, bbc, "EastEnders", 10).await;
    // Swiftfin makes a timer through its SDK: the program, its channel
    // and its start.
    let body = json!({
        "ProgramId": id(&episode), "ChannelId": bbc.simple().to_string(), "StartDate": episode["StartDate"],
        "EndDate": episode["EndDate"], "Name": "EastEnders", "PrePaddingSeconds": 0, "PostPaddingSeconds": 0
    });
    assert_eq!(s.status(SWIFTFIN, &token, Method::POST, "/LiveTv/Timers", Some(body)).await, StatusCode::NO_CONTENT);
    let timer = s.timers(SWIFTFIN, &token, "").await.remove(0);

    s.record_whole(&id(&timer), 10, 40).await;
    let done = s.get(SWIFTFIN, &token, &format!("/LiveTv/Timers/{}", id(&timer))).await;
    assert_eq!(done["Status"], "Completed");
    // The guide's own matching hasn't run since: its program carries the
    // work the recording matched, its watch state and picture.
    let aired = s.program(&token, &user, bbc, "EastEnders", 10).await;
    assert_eq!(aired["UserData"]["Played"], false, "{aired}");
    assert!(s.timers(SWIFTFIN, &token, "").await.is_empty(), "no longer on the schedule");

    // Listed as its work: the episode, which its library lists too.
    let uri = format!(
        "/LiveTv/Recordings?UserId={user}&IsInProgress=false&Fields=CanDelete,PrimaryImageAspectRatio&EnableTotalRecordCount=true"
    );
    let recorded = s.list(SWIFTFIN, &token, &uri, "BaseItemDto").await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    let item = &recorded[0];
    assert_eq!(item["Type"], "Episode");
    assert_eq!(item["SeriesName"], "EastEnders");
    assert_eq!(item["CanDelete"], true);
    let work = id(item);
    let shows =
        s.list(SWIFTFIN, &token, &format!("/Items?ParentId={}&UserId={user}", s.shows.simple()), "BaseItemDto").await;
    assert_eq!(shows.iter().map(|i| i["Name"].as_str().unwrap()).collect::<Vec<_>>(), ["EastEnders"]);
    assert!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings?IsMovie=true", "BaseItemDto").await.is_empty());
    assert_eq!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings?IsSeries=true", "BaseItemDto").await.len(), 1);
    // By the guide's categories, kept from its program: a drama.
    let categories: String =
        sqlx::query_scalar("SELECT categories FROM live_recordings").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(categories, r#"["Drama"]"#);
    assert!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings?IsNews=true", "BaseItemDto").await.is_empty());
    assert_eq!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings?IsNews=false", "BaseItemDto").await.len(), 1);
    assert!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings?IsKids=true", "BaseItemDto").await.is_empty());
    // `Limit=0` asks how many there are.
    let counted = s.get(SWIFTFIN, &token, "/LiveTv/Recordings?Limit=0").await;
    assert_eq!((&counted["Items"], &counted["TotalRecordCount"]), (&json!([]), &json!(1)));
    // Its next pages read the list its first page made; a first page
    // lists again.
    let page = |start: usize| format!("/LiveTv/Recordings?IsNews=false&StartIndex={start}&Limit=1");
    assert_eq!(s.get(SWIFTFIN, &token, &page(0)).await["TotalRecordCount"], 1);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE live_recordings SET categories = '[\"News\"]'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let next = s.get(SWIFTFIN, &token, &page(1)).await;
    assert_eq!(next["TotalRecordCount"], 1, "as the first page listed");
    assert!(next["Items"].as_array().unwrap().is_empty());
    assert_eq!(s.get(SWIFTFIN, &token, &page(0)).await["TotalRecordCount"], 0);
    assert_eq!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings?IsNews=true", "BaseItemDto").await.len(), 1);
    let one = s.get(SWIFTFIN, &token, &format!("/LiveTv/Recordings/{work}")).await;
    check("BaseItemDto", &one);
    assert_eq!(one["Id"], item["Id"]);
    // A program matched to the work, at the guide's next read, has its
    // watch state.
    s.live.match_programs(None).await.unwrap();
    let program = s.program(&token, &user, bbc, "EastEnders", 130).await;
    assert_eq!(program["UserData"]["Played"], false, "{program}");

    // It plays as a file, as any item does once probed, as Swiftfin asks
    // (its player takes MPEG-TS as it is).
    let location: Uuid = sqlx::query_scalar("SELECT id FROM locations WHERE root LIKE '%recordings%'")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let probe = MediaInfo {
        container: Some("mpegts".into()),
        duration_ms: Some(30 * MINUTE),
        streams: vec![
            MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..MediaStream::default() },
            MediaStream { index: 1, kind: StreamKind::Audio, codec: "aac".into(), ..MediaStream::default() },
        ],
        ..MediaInfo::default()
    };
    for file in s.catalog.files_to_probe(location, 1, None, 10).await.unwrap() {
        let probed = Probed {
            probe: serde_json::to_string(&probe).unwrap(),
            version: 1,
            media: playback::probe::summary(&probe),
        };
        assert!(s.catalog.probed(&file, &probed).await.unwrap());
    }
    let uri = format!("/Items/{work}/PlaybackInfo?UserId={user}");
    let info = s.send(SWIFTFIN, &token, Method::POST, &uri, Some(json!({}))).await;
    let status = info.status();
    let body = info.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let info: Value = serde_json::from_slice(&body).unwrap();
    shapes::check("PlaybackInfoResponse", &info);
    let source = &info["MediaSources"][0];
    assert_eq!(source["SupportsDirectPlay"], true, "{info}");
    let (source, play) = (source["Id"].as_str().unwrap(), info["PlaySessionId"].as_str().unwrap());
    let stream = format!("/Videos/{work}/stream?Static=true&MediaSourceId={source}&PlaySessionId={play}");
    let stream = s.send(SWIFTFIN, &token, Method::GET, &stream, None).await;
    assert_eq!(stream.status(), StatusCode::OK);
    let bytes = stream.into_body().collect().await.unwrap().to_bytes();
    let path: String = sqlx::query_scalar("SELECT path FROM live_recordings").fetch_one(s.db.read()).await.unwrap();
    assert!(!bytes.is_empty());
    assert_eq!(bytes.as_ref(), std::fs::read(&path).unwrap().as_slice(), "the recorded file");

    // Deleted from the app, as jellyfin-web deletes an item: its copy and
    // its file go.
    let uri = format!("/Items/{work}");
    assert_eq!(s.status(SWIFTFIN, &token, Method::DELETE, &uri, None).await, StatusCode::NO_CONTENT);
    assert!(std::fs::metadata(&path).is_err());
    assert!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings", "BaseItemDto").await.is_empty());
    assert_eq!(s.status(SWIFTFIN, &token, Method::DELETE, &uri, None).await, StatusCode::FORBIDDEN);

    // A timer on its repeat records it again: the rule that recorded it
    // takes the repeat up.
    let repeat = s.program(&token, &user, bbc, "EastEnders", 130).await;
    let body = json!({
        "ProgramId": id(&repeat), "ChannelId": bbc.simple().to_string(), "StartDate": repeat["StartDate"],
        "EndDate": repeat["EndDate"], "Name": "EastEnders", "PrePaddingSeconds": 0, "PostPaddingSeconds": 0
    });
    assert_eq!(s.status(SWIFTFIN, &token, Method::POST, "/LiveTv/Timers", Some(body)).await, StatusCode::NO_CONTENT);
    let timers = s.timers(SWIFTFIN, &token, "").await;
    assert_eq!(timers.len(), 1, "{timers:?}");
    assert_eq!((&timers[0]["StartDate"], &timers[0]["Status"]), (&repeat["StartDate"], &json!("New")));
}

#[tokio::test]
async fn each_profile_sees_its_own_and_one_that_doesnt_record_sees_none() {
    let s = server().await;
    let owner_role = s.set_role(3).await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let bbc = s.channel("BBC One").await;
    let episode = s.program(&token, &user, bbc, "EastEnders", 10).await;

    // Kim's recording, made in the web client.
    let kim = s.other_profile().await;
    let shows = s.shows;
    let new = NewRule {
        kind: RuleKind::Program,
        channel: bbc,
        start: T0 + 10 * MINUTE,
        library: shows,
        only_this_channel: false,
        padding_before: None,
        padding_after: None,
        keep: None,
        keep_latest: None,
        priority: None,
    };
    s.recordings.add_rule(&Asker { profile: kim, admin: false }, new).await.unwrap();
    let kims: Uuid = sqlx::query_scalar("SELECT id FROM live_recordings").fetch_one(s.db.read()).await.unwrap();

    // Sam, a member, sees none of Kim's.
    assert!(s.timers(SWIFTFIN, &token, "").await.is_empty());
    assert!(s.program(&token, &user, bbc, "EastEnders", 10).await.get("TimerId").is_none());
    let kims_uri = format!("/LiveTv/Timers/{}", kims.simple());
    assert_eq!(s.get(SWIFTFIN, &token, &kims_uri).await, Value::Null);
    assert_eq!(s.status(SWIFTFIN, &token, Method::DELETE, &kims_uri, None).await, StatusCode::NOT_FOUND);
    // and records it too, apart.
    assert_eq!(s.record(&token, &id(&episode), false, json!({})).await, StatusCode::NO_CONTENT);
    let mine = s.timers(SWIFTFIN, &token, "").await;
    assert_eq!(mine.len(), 1);
    assert_ne!(mine[0]["Id"], kims.simple().to_string());

    // Without the record limit: no buttons, empty lists, changes refused.
    let no_record =
        limits::Limits { live_tv: limits::LiveTv { watch: true, record: false }, ..limits::Limits::default() };
    s.limits.set(profile, no_record).await.unwrap();
    assert_eq!(s.get(SWIFTFIN, &token, "/Users/Me").await["Policy"]["EnableLiveTvManagement"], false);
    assert_eq!(s.get(SWIFTFIN, &token, "/Users/Me").await["Policy"]["EnableLiveTvAccess"], true);
    assert!(s.timers(SWIFTFIN, &token, "").await.is_empty());
    assert!(s.list(SWIFTFIN, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await.is_empty());
    assert!(s.list(SWIFTFIN, &token, "/LiveTv/Recordings", "BaseItemDto").await.is_empty());
    assert!(s.program(&token, &user, bbc, "EastEnders", 10).await.get("TimerId").is_none());
    let mine_uri = format!("/LiveTv/Timers/{}", id(&mine[0]));
    assert_eq!(s.status(SWIFTFIN, &token, Method::GET, &mine_uri, None).await, StatusCode::NOT_FOUND);
    let body = json!({ "ProgramId": id(&episode) });
    for (method, uri) in [
        (Method::GET, "/LiveTv/Timers/Defaults".to_owned()),
        (Method::POST, "/LiveTv/Timers".to_owned()),
        (Method::POST, "/LiveTv/SeriesTimers".to_owned()),
        (Method::GET, format!("/LiveTv/Timers/Defaults?programId={}", id(&episode))),
        (Method::DELETE, mine_uri),
    ] {
        assert_eq!(s.status(SWIFTFIN, &token, method, &uri, Some(body.clone())).await, StatusCode::FORBIDDEN, "{uri}");
    }

    // An administrator sees everyone's.
    s.limits.set(profile, limits::Limits::default()).await.unwrap();
    s.set_role(owner_role).await;
    let (token, _) = s.sign_in(WEB).await;
    let all = s.timers(WEB, &token, "").await;
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all.iter().any(|t| t["Id"] == kims.simple().to_string()));
}

#[tokio::test]
async fn two_taps_at_once_make_one_rule_and_a_films_timer_is_a_movie() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let bbc = s.channel("BBC One").await;
    let episode = s.program(&token, &user, bbc, "EastEnders", 10).await;
    let program = id(&episode);
    let (first, second) =
        tokio::join!(s.record(&token, &program, true, json!({})), s.record(&token, &program, true, json!({})));
    assert_eq!((first, second), (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT));
    let series = s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await;
    assert_eq!(series.len(), 1, "{series:?}");
    // Its next recording is what it shows.
    assert_eq!(series[0]["StartDate"], episode["StartDate"]);

    // The film, recorded by a single timer, is a movie, not a series.
    let film = s.program(&token, &user, bbc, "The Great Escape", 180).await;
    assert_eq!(s.record(&token, &id(&film), false, json!({})).await, StatusCode::NO_CONTENT);
    let timers = s.timers(WEB, &token, "").await;
    let timer = timers.iter().find(|t| t["Name"] == "The Great Escape").unwrap();
    assert_eq!(timer["ProgramInfo"]["IsMovie"], true, "{timer}");
    assert!(timer["ProgramInfo"].get("IsSeries").is_none_or(|s| s == false), "{timer}");
    // Recorded once already, by that timer: a series tap on the film makes
    // no second rule.
    let rules = |s: &Server, user: String| {
        let recordings = s.recordings.clone();
        async move {
            let me = Asker { profile: Uuid::parse_str(&user).unwrap(), admin: false };
            recordings.rules(&me).await.unwrap().len()
        }
    };
    let before = rules(&s, user.clone()).await;
    assert_eq!(s.record(&token, &id(&film), true, json!({})).await, StatusCode::NO_CONTENT);
    assert_eq!(rules(&s, user.clone()).await, before, "the film's timer is its rule");

    // Taken off the schedule in the web client, its rule stays; recorded
    // again from the app, it's scheduled again.
    let me = Asker { profile: Uuid::parse_str(&user).unwrap(), admin: false };
    s.recordings.remove_recording(&me, Uuid::parse_str(&id(timer)).unwrap()).await.unwrap();
    assert!(s.timers(WEB, &token, "").await.iter().all(|t| t["Name"] != "The Great Escape"));
    assert_eq!(s.record(&token, &id(&film), false, json!({})).await, StatusCode::NO_CONTENT);
    let again = s.timers(WEB, &token, "").await;
    assert!(again.iter().any(|t| t["Name"] == "The Great Escape"), "{again:?}");
    assert_eq!(rules(&s, user).await, before, "one rule for it still");
}

#[tokio::test]
async fn two_series_of_one_title_are_told_apart_by_their_series_ids() {
    let s = server().await;
    s.series_ids().await;
    let (token, user) = s.sign_in(WEB).await;
    let (bbc, sky) = (s.channel("BBC One").await, s.channel("Sky Sports").await);
    let us = s.program(&token, &user, bbc, "The Office", 360).await;
    let uk = s.program(&token, &user, sky, "The Office", 420).await;

    // The American one, on any channel.
    assert_eq!(s.record(&token, &id(&us), true, json!({})).await, StatusCode::NO_CONTENT);
    let series = s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await;
    assert_eq!(series.len(), 1);
    let american = series[0]["Id"].clone();
    assert_eq!(s.program(&token, &user, bbc, "The Office", 360).await["SeriesTimerId"], american);
    // The British one isn't marked as recorded by it, nor scheduled.
    assert!(s.program(&token, &user, sky, "The Office", 420).await.get("SeriesTimerId").is_none());
    assert_eq!(s.timers(WEB, &token, "").await.len(), 1);

    // Recording the British one makes a second series timer.
    assert_eq!(s.record(&token, &id(&uk), true, json!({})).await, StatusCode::NO_CONTENT);
    let series = s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await;
    assert_eq!(series.len(), 2, "{series:?}");
    let british = series.iter().map(|r| r["Id"].clone()).find(|id| *id != american).unwrap();
    let marked = s.program(&token, &user, sky, "The Office", 420).await;
    assert_eq!(marked["SeriesTimerId"], british);
    let timers = s.timers(WEB, &token, "").await;
    assert_eq!(timers.len(), 2);
    let of = |rule: &Value| timers.iter().find(|t| t["SeriesTimerId"] == *rule).unwrap()["ChannelId"].clone();
    assert_eq!(of(&american), bbc.simple().to_string());
    assert_eq!(of(&british), sky.simple().to_string());
    // Asked again, neither makes a third.
    assert_eq!(s.record(&token, &id(&uk), true, json!({})).await, StatusCode::NO_CONTENT);
    assert_eq!(s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await.len(), 2);
}

#[tokio::test]
async fn the_timers_list_every_recording_scheduled_past_the_servers_own_page() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let bbc = s.channel("BBC One").await;
    // 600 recordings, a minute apart, as a very full schedule has them.
    let mut tx = s.db.write().await.unwrap();
    for n in 0..600 {
        let start = T0 + (60 + n) * MINUTE;
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, channel_id, channel_name,
                 program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, ?4, ?5, 'BBC One', ?6, ?7, ?6, ?7, 'Filler', 'scheduled', 0)",
        )
        .bind(Uuid::from_u128(1000 + n as u128))
        .bind(profile)
        .bind(s.shows)
        .bind(format!("a:filler:{start}"))
        .bind(bbc)
        .bind(start)
        .bind(start + MINUTE)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let answer = s.get(WEB, &token, "/LiveTv/Timers").await;
    assert_eq!(answer["TotalRecordCount"], 600);
    assert_eq!(answer["Items"].as_array().unwrap().len(), 600);
}

#[tokio::test]
async fn a_series_timer_shows_its_next_recording_however_much_is_scheduled_before_it() {
    let s = server().await;
    let (token, user) = s.sign_in(WEB).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let (bbc, sky) = (s.channel("BBC One").await, s.channel("Sky Sports").await);
    // A series timer made from the third episode, at 09:10: its next
    // recording is the second's, at 08:10.
    let third = s.program(&token, &user, bbc, "EastEnders", 70).await;
    assert_eq!(s.record(&token, &id(&third), true, json!({})).await, StatusCode::NO_CONTENT);
    // More recordings before it than an app's schedule reads.
    let mut tx = s.db.write().await.unwrap();
    for n in 0..=live::recordings::SCHEDULE_AT_MOST {
        let start = T0 + (1 + n % 8) * MINUTE;
        sqlx::query(
            "INSERT INTO live_recordings (id, profile_id, library_id, program_key, channel_id, channel_name,
                 program_start, program_stop, start, stop, title, state, created)
             VALUES (?1, ?2, ?3, ?4, ?5, 'BBC One', ?6, ?7, ?6, ?7, 'Filler', 'scheduled', 0)",
        )
        .bind(Uuid::from_u128(1000 + u128::try_from(n).unwrap()))
        .bind(profile)
        .bind(s.shows)
        .bind(format!("a:filler:{n}"))
        .bind(bbc)
        .bind(start)
        .bind(start + MINUTE)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let listed = s.list(WEB, &token, "/LiveTv/SeriesTimers", "SeriesTimerInfoDto").await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["StartDate"], "2027-01-15T08:10:00.0000000Z", "{}", listed[0]);
    let opened = s.get(WEB, &token, &format!("/LiveTv/SeriesTimers/{}", id(&listed[0]))).await;
    assert_eq!(opened["StartDate"], listed[0]["StartDate"], "the list and the one opened agree");
    assert_eq!(opened["ProgramId"], listed[0]["ProgramId"]);
    // Its timers are listed too, past what the schedule reads in all.
    let timers = s.timers(WEB, &token, &format!("?SeriesTimerId={}", id(&listed[0]))).await;
    assert_eq!(timers.len(), 2, "{timers:?}");
    assert_eq!(timers[0]["StartDate"], "2027-01-15T08:10:00.0000000Z");

    // A channel's timers are listed past them too.
    let start = T0 + 600 * MINUTE;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO live_recordings (id, profile_id, library_id, program_key, channel_id, channel_name,
             program_start, program_stop, start, stop, title, state, created)
         VALUES (?1, ?2, ?3, 'a:late', ?4, 'Sky Sports', ?5, ?6, ?5, ?6, 'Late Match', 'scheduled', 0)",
    )
    .bind(Uuid::from_u128(999))
    .bind(profile)
    .bind(s.shows)
    .bind(sky)
    .bind(start)
    .bind(start + MINUTE)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let timers = s.timers(WEB, &token, &format!("?ChannelId={}", sky.simple())).await;
    assert_eq!(timers.len(), 1, "{timers:?}");
    assert_eq!(timers[0]["Name"], "Late Match");
}

#[tokio::test]
async fn a_list_kept_for_next_pages_outlives_another_profiles_changes_but_not_its_own_access() {
    let s = server().await;
    s.set_role(3).await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let bbc = s.channel("BBC One").await;
    let episode = s.program(&token, &user, bbc, "EastEnders", 10).await;
    assert_eq!(s.record(&token, &id(&episode), false, json!({})).await, StatusCode::NO_CONTENT);
    let timer = s.timers(SWIFTFIN, &token, "").await.remove(0);
    s.record_whole(&id(&timer), 10, 40).await;

    // A first page lists, and keeps the list for the next.
    let page = |start: usize| format!("/LiveTv/Recordings?IsNews=false&StartIndex={start}&Limit=1");
    assert_eq!(s.get(SWIFTFIN, &token, &page(0)).await["TotalRecordCount"], 1);
    // Listed again, it would now count none.
    s.categories(r#"["News"]"#).await;
    // Kim's recording is taken off and put back: deleted, for Kim.
    let kim = Asker { profile: s.other_profile().await, admin: false };
    let new = NewRule {
        kind: RuleKind::Program,
        channel: bbc,
        start: T0 + 70 * MINUTE,
        library: s.shows,
        only_this_channel: false,
        padding_before: None,
        padding_after: None,
        keep: None,
        keep_latest: None,
        priority: None,
    };
    s.recordings.add_rule(&kim, new).await.unwrap();
    let kims = s.recordings.schedule_of(&kim, T0, T0 + 600 * MINUTE).await.unwrap()[0].id;
    let before = s.recordings.generation(&Asker { profile, admin: false }).seen;
    s.recordings.remove_recording(&kim, kims).await.unwrap();
    s.recordings.restore_recording(&kim, kims).await.unwrap();
    assert_eq!(s.recordings.generation(&Asker { profile, admin: false }).seen, before);
    let next = s.get(SWIFTFIN, &token, &page(1)).await;
    assert_eq!(next["TotalRecordCount"], 1, "Kim's change leaves Sam's list kept");

    // Sam's libraries change: the list kept goes.
    s.categories("[]").await;
    let movies: Uuid =
        sqlx::query_scalar("SELECT id FROM libraries WHERE kind = 'movies'").fetch_one(s.db.read()).await.unwrap();
    let only_movies = limits::Limits { libraries: Some(vec![movies]), ..limits::Limits::default() };
    s.limits.set(profile, only_movies).await.unwrap();
    let next = s.get(SWIFTFIN, &token, &page(1)).await;
    assert_eq!(next["TotalRecordCount"], 0, "listed again for what Sam sees now");
}

#[tokio::test]
async fn a_list_kept_goes_with_a_rule_removed_a_sign_in_ended_or_a_work_merged() {
    let s = server().await;
    let (token, user) = s.sign_in(SWIFTFIN).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let bbc = s.channel("BBC One").await;
    // EastEnders' second episode at 08:10 and its third at 09:10.
    let second = s.program(&token, &user, bbc, "EastEnders", 10).await;
    let third = s.program(&token, &user, bbc, "EastEnders", 70).await;
    assert_eq!(s.record(&token, &id(&second), false, json!({})).await, StatusCode::NO_CONTENT);
    assert_eq!(s.record(&token, &id(&third), false, json!({})).await, StatusCode::NO_CONTENT);
    let timers = s.timers(SWIFTFIN, &token, "").await;
    for (timer, start) in timers.iter().zip([10, 70]) {
        s.record_whole(&id(timer), start, start + 30).await;
    }
    let total = |query: String| {
        let (s, token) = (&s, &token);
        async move {
            s.get(SWIFTFIN, token, &format!("/LiveTv/Recordings?Limit=1&{query}")).await["TotalRecordCount"].clone()
        }
    };
    let rule: Uuid =
        sqlx::query_scalar("SELECT rule_id FROM live_recordings WHERE title = 'EastEnders' ORDER BY start")
            .fetch_one(s.db.read())
            .await
            .unwrap();

    // Its rule removed, a list of its recordings goes.
    let of_rule = |start: usize| format!("SeriesTimerId={}&StartIndex={start}", rule.simple());
    assert_eq!(total(of_rule(0)).await, 1);
    s.recordings.remove_rule(&Asker { profile, admin: true }, rule).await.unwrap();
    assert_eq!(total(of_rule(1)).await, 0, "no longer the rule's");

    // A sign-in ended (a profile deleted, say): every list goes.
    let not_news = |start: usize| format!("IsNews=false&StartIndex={start}");
    assert_eq!(total(not_news(0)).await, 2);
    s.categories(r#"["News"]"#).await;
    assert_eq!(total(not_news(1)).await, 2, "kept");
    let (other, _) = s.sign_in(WEB).await;
    s.accounts.sign_out_jellyfin_token(&other).await.unwrap();
    assert_eq!(total(not_news(1)).await, 0, "listed again");
    s.categories("[]").await;

    // The work on the page asked for merged into the other: listed again.
    let first = s.get(SWIFTFIN, &token, "/LiveTv/Recordings?Limit=1&StartIndex=0").await;
    assert_eq!(first["TotalRecordCount"], 2);
    let kept = Uuid::parse_str(first["Items"][0]["Id"].as_str().unwrap()).unwrap();
    let gone: Uuid =
        sqlx::query_scalar("SELECT work_id FROM live_recordings WHERE work_id != ?1 AND state = 'recorded'")
            .bind(kept)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "UPDATE copies SET work_id = ?2 WHERE work_id = ?1",
        "UPDATE live_recordings SET work_id = ?2 WHERE work_id = ?1",
        "DELETE FROM wants WHERE work_id = ?1",
        "DELETE FROM library_works WHERE work_id = ?1",
        "DELETE FROM works WHERE id = ?1",
    ] {
        sqlx::query(sql).bind(gone).bind(kept).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(total("StartIndex=1".into()).await, 1, "one work now");
}
