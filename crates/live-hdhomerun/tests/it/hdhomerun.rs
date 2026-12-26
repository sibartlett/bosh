//! The HDHomeRun integration against a local stand-in for a tuner: the
//! conformance suite, its tuners, its guide, and discovery.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use context::Context;
use futures_util::StreamExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live_api::conformance::{FakeChannel, FakeStreams, Fixture};
use live_api::{Discover, GuideChannelId, GuideSource, LiveError, LiveProvider, Place, guide_source_of, provider_of};
use live_hdhomerun::Hdhomerun;
use live_hdhomerun::discovery::{self, Discovery};
use serde_json::{Value, json};

const AUTH: &str = "device-key";
/// 2026-11-27T00:00:00Z, in seconds.
const DAY: i64 = 1_795_737_600;

#[derive(Clone)]
struct Fake {
    lineup: Arc<Mutex<Vec<FakeChannel>>>,
    streams: FakeStreams,
    /// The address it names itself and its streams by.
    base: String,
    /// The hosts its streams were asked for at.
    asked_at: Arc<Mutex<Vec<String>>>,
    /// It answers what it is.
    says: Arc<AtomicBool>,
    /// The channels it won't stream, and why.
    refuses: Arc<Mutex<HashMap<String, &'static str>>>,
}

fn number(c: &FakeChannel) -> &'static str {
    // A tuner numbers every channel; the suite's divider has none.
    c.number.unwrap_or("900")
}

async fn discover(State(fake): State<Fake>) -> Response {
    if !fake.says.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    axum::Json(json!({
        "FriendlyName": "HDHomeRun FLEX 4K", "ModelNumber": "HDFX-4K", "DeviceID": "1040ABCD",
        "DeviceAuth": AUTH, "TunerCount": 2, "BaseURL": fake.base, "LineupURL": format!("{}/lineup.json", fake.base),
    }))
    .into_response()
}

async fn lineup(State(fake): State<Fake>) -> axum::Json<Value> {
    let channels = fake.lineup.lock().unwrap().clone();
    let mut rows: Vec<Value> = channels
        .iter()
        .map(|c| {
            json!({ "GuideNumber": number(c), "GuideName": c.name, "URL": format!("{}/auto/v{}", fake.base, number(c)) })
        })
        .collect();
    // Neither a channel it can't decode nor a stream elsewhere is listed.
    rows.push(
        json!({ "GuideNumber": "800", "GuideName": "Locked", "DRM": 1, "URL": format!("{}/auto/v800", fake.base) }),
    );
    rows.push(json!({ "GuideNumber": "801", "GuideName": "Elsewhere", "URL": "http://10.9.9.9/auto/v801" }));
    axum::Json(Value::Array(rows))
}

async fn status(State(fake): State<Fake>) -> axum::Json<Value> {
    let busy = fake.streams.sending();
    let tuners: Vec<Value> = (0..2)
        .map(|n| {
            if n < busy {
                json!({ "Resource": format!("tuner{n}"), "VctNumber": "101", "TargetIP": "127.0.0.1" })
            } else {
                json!({ "Resource": format!("tuner{n}") })
            }
        })
        .collect();
    axum::Json(Value::Array(tuners))
}

async fn stream(State(fake): State<Fake>, Path(channel): Path<String>, headers: HeaderMap) -> Response {
    fake.asked_at.lock().unwrap().push(headers["host"].to_str().unwrap().to_owned());
    if let Some(why) = fake.refuses.lock().unwrap().get(&channel) {
        return (StatusCode::SERVICE_UNAVAILABLE, [("X-HDHomeRun-Error", *why)]).into_response();
    }
    match fake.streams.start() {
        Some(stream) => Body::from_stream(stream).into_response(),
        // As a tuner says every tuner is busy.
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn guide(Query(query): Query<HashMap<String, String>>) -> Response {
    if query.get("DeviceAuth").map(String::as_str) != Some(AUTH) {
        return StatusCode::FORBIDDEN.into_response();
    }
    axum::Json(json!([
        { "GuideNumber": "101", "GuideName": "BBC One", "Guide": [
            { "StartTime": DAY + 72_000, "EndTime": DAY + 75_600, "Title": "EastEnders", "EpisodeNumber": "S40E12" },
            { "StartTime": DAY + 75_600, "EndTime": DAY + 79_200, "Title": "News" },
        ]},
        { "GuideNumber": "103", "GuideName": "ITV", "Guide": [
            { "StartTime": DAY + 72_000, "EndTime": DAY + 75_600, "Title": "Emmerdale" },
        ]},
    ]))
    .into_response()
}

struct TunerFixture {
    fake: Fake,
    provider: Arc<dyn LiveProvider>,
}

impl Fixture for TunerFixture {
    fn provider(&self) -> Arc<dyn LiveProvider> {
        self.provider.clone()
    }

    fn shares_ids(&self) -> bool {
        false
    }

    fn has_groups(&self) -> bool {
        false
    }

    fn set_lineup<'a>(&'a self, channels: &'a [FakeChannel]) -> integrations::BoxFuture<'a, ()> {
        *self.fake.lineup.lock().unwrap() = channels.to_vec();
        Box::pin(std::future::ready(()))
    }

    fn set_limit(&self, limit: u32) {
        self.fake.streams.set_limit(limit as usize);
    }

    fn streaming(&self) -> usize {
        self.fake.streams.sending()
    }

    fn stop_streams(&self) {
        self.fake.streams.stop_all();
    }
}

struct Setup {
    /// Where the tuner answers.
    at: String,
    _dir: tempfile::TempDir,
    connections: Connections,
    fake: Fake,
}

async fn setup() -> Setup {
    setup_with(None).await
}

/// A tuner that names itself by `own`, where it isn't where it answers.
async fn setup_with(own: Option<&str>) -> Setup {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let fake = Fake {
        lineup: Arc::new(Mutex::new(vec![FakeChannel {
            name: "BBC One",
            number: Some("101"),
            group: None,
            guide_id: None,
        }])),
        streams: FakeStreams::new(2),
        base: own.unwrap_or(&base).to_owned(),
        asked_at: Arc::default(),
        says: Arc::new(AtomicBool::new(true)),
        refuses: Arc::default(),
    };
    let app = Router::new()
        .route("/discover.json", get(discover))
        .route("/lineup.json", get(lineup))
        .route("/status.json", get(status))
        .route("/auto/{channel}", get(stream))
        .route("/api/guide.php", get(guide))
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut registry = Registry::new();
    let guide_api = url::Url::parse(&format!("{base}/api/guide.php")).unwrap();
    registry.register(Arc::new(Hdhomerun::with_guide_api(guide_api))).unwrap();
    let connections =
        Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    Setup { at: base, _dir: dir, connections, fake }
}

impl Setup {
    async fn open(&self) -> uuid::Uuid {
        self.open_at(&self.fake.base).await
    }

    async fn open_at(&self, address: &str) -> uuid::Uuid {
        let tuner = self.connections.registry().get("hdhomerun").unwrap().clone();
        let roles = [Role::LiveProvider, Role::GuideSource];
        let settings = json!({ "address": address, "device_id": "1040ABCD" });
        let info = self.connections.store().create(tuner.as_ref(), "Tuner", &roles, settings).await.unwrap();
        self.connections.open(info.id).await.unwrap();
        info.id
    }
}

#[tokio::test]
async fn the_tuner_passes_the_suite() {
    let setup = setup().await;
    let id = setup.open().await;
    let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    assert!(provider.capabilities().limit_known);
    assert!(provider.capabilities().tuner, "a tuner says it is one");
    live_api::conformance::run(&TunerFixture { fake: setup.fake.clone(), provider }).await;
}

#[tokio::test]
async fn the_tuner_says_its_tuners_and_skips_what_it_cant_play() {
    let setup = setup().await;
    let summary = setup.connections.test("hdhomerun", None, json!({ "address": setup.fake.base })).await.unwrap();
    let keys: Vec<&str> = summary.facts.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["live.lineup", "live.connections", "hdhomerun.device"]);
    assert_eq!(summary.facts[0].values["channels"], "1", "neither the locked channel nor the one elsewhere");
    assert_eq!(summary.facts[1].values["limit"], "2");

    let id = setup.open().await;
    let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    let status = provider.connections().await.unwrap();
    assert_eq!((status.limit, status.in_use), (Some(2), Some(0)));
    let feeds = provider.lineup().await.unwrap().feeds;
    assert_eq!(feeds.iter().map(|f| f.number.as_deref()).collect::<Vec<_>>(), [Some("101")]);

    let elsewhere = setup.connections.test("hdhomerun", None, json!({ "address": "file:///etc" })).await;
    assert!(elsewhere.is_err(), "a tuner is on the network");
}

#[tokio::test]
async fn a_channel_that_isnt_on_is_told_from_a_tuner_thats_busy() {
    let setup = setup().await;
    let id = setup.open().await;
    let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    let feed = provider.lineup().await.unwrap().feeds[0].id.clone();
    let refused = async |why: &'static str| {
        setup.fake.refuses.lock().unwrap().insert("v101".to_owned(), why);
        provider.tune(&feed, None, &Place::default()).await.map(|_| ()).unwrap_err()
    };
    assert_eq!(refused("807 No Video Data").await, LiveError::NotFound);
    assert_eq!(refused("801 Unknown Channel").await, LiveError::NotFound);
    assert_eq!(refused("805 All Tuners In Use").await, LiveError::Limited);
}

/// Typed by name, as `hdhomerun.local` is, a tuner still names itself and
/// its streams by IP address.
#[tokio::test]
async fn a_tuner_typed_by_name_keeps_its_channels_and_reads_them_there() {
    let setup = setup().await;
    let named = setup.fake.base.replace("127.0.0.1", "localhost");
    let summary = setup.connections.test("hdhomerun", None, json!({ "address": named })).await.unwrap();
    assert_eq!(summary.facts[0].values["channels"], "1", "its own channel, and still none elsewhere");

    let id = setup.open_at(&named).await;
    let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    let feeds = provider.lineup().await.unwrap().feeds;
    assert_eq!(feeds.iter().map(|f| f.number.as_deref()).collect::<Vec<_>>(), [Some("101")]);
    let mut tuned = provider.tune(&feeds[0].id, None, &Place::default()).await.unwrap();
    assert!(tuned.stream.as_mut().unwrap().next().await.unwrap().is_ok());
    let host = named.strip_prefix("http://").unwrap();
    assert_eq!(*setup.fake.asked_at.lock().unwrap(), [host], "read at the address typed");

    // Too busy to say what it is: its lineup is read by what it last said.
    setup.fake.says.store(false, Ordering::SeqCst);
    assert_eq!(provider.lineup().await.unwrap().feeds, feeds);
}

/// Reached by another port than its own, as one in a container is.
#[tokio::test]
async fn a_tuner_behind_a_mapped_port_streams_through_it() {
    // On a host of the container's own, or the one it's published on.
    for own in ["http://10.9.9.8:34400", "http://127.0.0.1:1"] {
        let setup = setup_with(Some(own)).await;
        let id = setup.open_at(&setup.at).await;
        let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
        let feeds = provider.lineup().await.unwrap().feeds;
        assert_eq!(feeds.len(), 1, "its own channel, and still none elsewhere");
        let mut tuned = provider.tune(&feeds[0].id, None, &Place::default()).await.unwrap();
        assert!(tuned.stream.as_mut().unwrap().next().await.unwrap().is_ok());
    }
}

#[tokio::test]
async fn the_tuners_guide_is_silicondusts_for_it() {
    let setup = setup().await;
    let id = setup.open().await;
    let guide: Arc<dyn GuideSource> = guide_source_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    let channels = guide.guide_channels().await.unwrap();
    let ids: Vec<&str> = channels.iter().map(|c| c.id.0.as_str()).collect();
    assert_eq!(ids, ["101", "103"]);
    let day = DAY * 1000;
    let programs: Vec<_> = guide
        .programs(
            &[GuideChannelId("101".into())],
            jiff::Timestamp::from_millisecond(day).unwrap()
                ..jiff::Timestamp::from_millisecond(day + 75_600_000).unwrap(),
        )
        .collect::<Vec<_>>()
        .await;
    let programs: Vec<_> = programs.into_iter().map(Result::unwrap).collect();
    assert_eq!(programs.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["EastEnders"], "the window's");
    assert_eq!((programs[0].season, programs[0].episode), (Some(40), Some(12)));
}

#[tokio::test]
async fn discovery_finds_a_tuner_that_answers() {
    let tuner = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = tuner.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 1500];
        loop {
            let (n, from) = tuner.recv_from(&mut buf).await.unwrap();
            if buf[..n] != discovery::request()[..] {
                continue;
            }
            // Garbage first, then a tuner's answer.
            tuner.send_to(b"not a reply", from).await.unwrap();
            let mut payload = discovery::tag(0x01, &1u32.to_be_bytes());
            payload.extend(discovery::tag(0x02, &0x1040_ABCD_u32.to_be_bytes()));
            payload.extend(discovery::tag(0x10, &[4]));
            payload.extend(discovery::tag(0x2A, b"http://127.0.0.1:80"));
            tuner.send_to(&discovery::frame(0x0003, &payload), from).await.unwrap();
        }
    });
    let found = Discovery::at(at).discover().await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].device_id, "1040ABCD");
    assert_eq!(found[0].tuners, Some(4));
    assert_eq!(found[0].address.as_str(), "http://127.0.0.1/");
}
