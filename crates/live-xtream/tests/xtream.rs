//! The Xtream integration against a local stand-in for an Xtream Codes
//! server: the conformance suite, the account's state and its guide.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use context::Context;
use futures_util::StreamExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live_api::conformance::{FakeChannel, FakeStreams, Fixture};
use live_api::{GuideChannelId, GuideSource, LiveProvider, SubscriptionState, guide_source_of, provider_of};
use live_xtream::Xtream;
use serde_json::{Value, json};

const USER: &str = "me";
const PASSWORD: &str = "s3cret";

#[derive(Clone)]
struct Fake {
    lineup: Arc<Mutex<Vec<FakeChannel>>>,
    /// Stream ids by name, so a channel keeps its id as the order changes.
    ids: Arc<Mutex<HashMap<&'static str, usize>>>,
    streams: FakeStreams,
    status: Arc<Mutex<&'static str>>,
}

impl Fake {
    fn id(&self, name: &'static str) -> usize {
        let mut ids = self.ids.lock().unwrap();
        let next = ids.len() + 100;
        *ids.entry(name).or_insert(next)
    }
}

async fn api(State(fake): State<Fake>, Query(query): Query<HashMap<String, String>>) -> Response {
    if query.get("username").map(String::as_str) != Some(USER)
        || query.get("password").map(String::as_str) != Some(PASSWORD)
    {
        return axum::Json(json!({ "user_info": { "auth": 0 } })).into_response();
    }
    let lineup = fake.lineup.lock().unwrap().clone();
    let answer: Value = match query.get("action").map(String::as_str) {
        None => json!({
            "user_info": {
                "auth": 1, "status": *fake.status.lock().unwrap(), "exp_date": "1893456000", "is_trial": "0",
                "max_connections": "2", "active_cons": fake.streams.sending().to_string(),
            },
            "server_info": {},
        }),
        Some("get_live_categories") => {
            let mut groups: Vec<&str> = lineup.iter().filter_map(|c| c.group).collect();
            groups.dedup();
            groups
                .iter()
                .enumerate()
                .map(|(n, g)| json!({ "category_id": n.to_string(), "category_name": g }))
                .collect()
        }
        Some("get_live_streams") => {
            let mut groups: Vec<&str> = lineup.iter().filter_map(|c| c.group).collect();
            groups.dedup();
            lineup
                .iter()
                .map(|c| {
                    json!({
                        "num": c.number.map(|n| n.parse::<i64>().unwrap()),
                        "name": c.name,
                        "stream_type": "live",
                        "stream_id": fake.id(c.name),
                        "epg_channel_id": c.guide_id,
                        "category_id": c.group.and_then(|g| groups.iter().position(|x| *x == g)).map(|n| n.to_string()),
                    })
                })
                .chain([json!({ "num": 900, "name": "A film", "stream_type": "movie", "stream_id": 9 })])
                .collect()
        }
        Some(_) => json!([]),
    };
    axum::Json(answer).into_response()
}

async fn stream(State(fake): State<Fake>, Path((user, password, _id)): Path<(String, String, String)>) -> Response {
    if user != USER || password != PASSWORD {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match fake.streams.start() {
        Some(stream) => Body::from_stream(stream).into_response(),
        None => StatusCode::FORBIDDEN.into_response(),
    }
}

const GUIDE: &str = r#"<?xml version="1.0"?><tv>
<channel id="bbc1.uk"><display-name>BBC One</display-name></channel>
<channel id="itv.uk"><display-name>ITV</display-name></channel>
<programme start="20261127200000 +0000" stop="20261127210000 +0000" channel="bbc1.uk"><title>EastEnders</title></programme>
<programme start="20261127200000 +0000" stop="20261127210000 +0000" channel="itv.uk"><title>Emmerdale</title></programme>
</tv>"#;

async fn guide(Query(query): Query<HashMap<String, String>>) -> Response {
    if query.get("password").map(String::as_str) != Some(PASSWORD) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    GUIDE.into_response()
}

struct XtreamFixture {
    fake: Fake,
    provider: Arc<dyn LiveProvider>,
}

impl Fixture for XtreamFixture {
    fn provider(&self) -> Arc<dyn LiveProvider> {
        self.provider.clone()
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
    _dir: tempfile::TempDir,
    connections: Connections,
    fake: Fake,
    server: String,
}

async fn setup() -> Setup {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let fake = Fake {
        lineup: Arc::new(Mutex::new(vec![FakeChannel {
            name: "BBC One",
            number: Some("1"),
            group: Some("UK| General"),
            guide_id: Some("bbc1.uk"),
        }])),
        ids: Arc::default(),
        streams: FakeStreams::new(2),
        status: Arc::new(Mutex::new("Active")),
    };
    let app = Router::new()
        .route("/player_api.php", get(api))
        .route("/xmltv.php", get(guide))
        .route("/live/{user}/{password}/{id}", get(stream))
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(Xtream)).unwrap();
    let connections =
        Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    Setup { _dir: dir, connections, fake, server }
}

impl Setup {
    fn settings(&self, password: &str) -> Value {
        json!({ "server": format!("{}/player_api.php", self.server), "username": USER, "password": password })
    }

    async fn open(&self) -> uuid::Uuid {
        let xtream = self.connections.registry().get("xtream").unwrap().clone();
        let roles = [Role::LiveProvider, Role::GuideSource];
        let info =
            self.connections.store().create(xtream.as_ref(), "IPTV", &roles, self.settings(PASSWORD)).await.unwrap();
        self.connections.open(info.id).await.unwrap();
        info.id
    }
}

#[tokio::test]
async fn the_provider_passes_the_suite() {
    let setup = setup().await;
    let id = setup.open().await;
    let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    assert!(provider.capabilities().limit_known);
    assert!(!provider.capabilities().tuner, "not a tuner");
    live_api::conformance::run(&XtreamFixture { fake: setup.fake.clone(), provider }).await;
}

#[tokio::test]
async fn the_account_says_its_state_and_connections() {
    let setup = setup().await;
    let summary = setup.connections.test("xtream", None, setup.settings(PASSWORD)).await.unwrap();
    let keys: Vec<&str> = summary.facts.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["live.lineup", "live.subscription", "live.connections"]);
    assert_eq!(summary.facts[0].values["channels"], "1");
    assert_eq!(summary.facts[2].values["limit"], "2");
    let refused = setup.connections.test("xtream", None, setup.settings("wrong")).await.unwrap_err();
    match refused {
        integrations::OpenFailed::Open(open) => assert_eq!(open.reason.key, "live.refused"),
        other => panic!("{other}"),
    }

    let id = setup.open().await;
    let provider = provider_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    let status = provider.connections().await.unwrap();
    assert_eq!((status.limit, status.in_use), (Some(2), Some(0)));
    assert_eq!(status.subscription.map(|s| s.state), Some(SubscriptionState::Active));
    *setup.fake.status.lock().unwrap() = "Expired";
    let status = provider.connections().await.unwrap();
    assert_eq!(status.subscription.map(|s| s.state), Some(SubscriptionState::Expired));
}

#[tokio::test]
async fn the_accounts_guide_is_its_epg() {
    let setup = setup().await;
    let id = setup.open().await;
    let guide: Arc<dyn GuideSource> = guide_source_of(setup.connections.get(id).unwrap().as_ref()).unwrap();
    let channels = guide.guide_channels().await.unwrap();
    assert_eq!(channels.len(), 2);
    let day = 1_795_737_600_000_i64; // 2026-11-27T00:00:00Z
    let programs: Vec<_> = guide
        .programs(
            &[GuideChannelId("bbc1.uk".into())],
            jiff::Timestamp::from_millisecond(day).unwrap()
                ..jiff::Timestamp::from_millisecond(day + 86_400_000).unwrap(),
        )
        .collect::<Vec<_>>()
        .await;
    let titles: Vec<String> = programs.into_iter().map(|p| p.unwrap().title).collect();
    assert_eq!(titles, ["EastEnders"]);
}
