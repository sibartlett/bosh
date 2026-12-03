//! The M3U integration against a local stand-in for an IPTV provider: the
//! conformance suite, and a playlist by file.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use context::Context;
use integrations::{Connections, Registry, Role, SecretKey};
use live_api::conformance::{FakeChannel, FakeStreams, Fixture};
use live_api::{LiveProvider, provider_of};
use live_m3u::M3u;

#[derive(Clone)]
struct Fake {
    lineup: Arc<Mutex<Vec<FakeChannel>>>,
    streams: FakeStreams,
    base: String,
}

async fn playlist(State(fake): State<Fake>) -> String {
    let mut text = format!("#EXTM3U url-tvg=\"{}/guide.xml\"\n", fake.base);
    for (n, c) in fake.lineup.lock().unwrap().iter().enumerate() {
        let mut attrs = String::new();
        if let Some(id) = c.guide_id {
            attrs.push_str(&format!(" tvg-id=\"{id}\""));
        }
        if let Some(number) = c.number {
            attrs.push_str(&format!(" tvg-chno=\"{number}\""));
        }
        if let Some(group) = c.group {
            attrs.push_str(&format!(" group-title=\"{group}\""));
        }
        // Each channel's address is its name's, so it stays as the order changes.
        let key: String = c.name.chars().filter(char::is_ascii_alphanumeric).collect();
        text.push_str(&format!("#EXTINF:-1{attrs},{}\n{}/live/user/secret/{key}.ts\n", c.name, fake.base));
        let _ = n;
    }
    text
}

async fn stream(State(fake): State<Fake>, Path(_name): Path<String>) -> Response {
    match fake.streams.start() {
        Some(stream) => Body::from_stream(stream).into_response(),
        // As IPTV panels say it.
        None => StatusCode::FORBIDDEN.into_response(),
    }
}

struct M3uFixture {
    fake: Fake,
    provider: Arc<dyn LiveProvider>,
    _dir: tempfile::TempDir,
}

impl Fixture for M3uFixture {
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

async fn connections(dir: &tempfile::TempDir) -> Connections {
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(M3u)).unwrap();
    Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"))
}

async fn open(connections: &Connections, settings: serde_json::Value) -> Arc<dyn LiveProvider> {
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let info = connections.store().create(m3u.as_ref(), "IPTV", &[Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    provider_of(connections.get(info.id).unwrap().as_ref()).unwrap()
}

async fn start() -> Fake {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let fake = Fake { lineup: Arc::default(), streams: FakeStreams::new(2), base };
    let app = Router::new()
        .route("/playlist.m3u", get(playlist))
        .route("/live/user/secret/{name}", get(stream))
        .with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    fake
}

#[tokio::test]
async fn the_provider_passes_the_suite() {
    let fake = start().await;
    let dir = tempfile::tempdir().unwrap();
    let connections = connections(&dir).await;
    *fake.lineup.lock().unwrap() = vec![FakeChannel { name: "First", number: None, group: None, guide_id: None }];
    let provider = open(&connections, serde_json::json!({ "address": format!("{}/playlist.m3u", fake.base) })).await;
    let lineup = provider.lineup().await.unwrap();
    assert_eq!(lineup.guide.map(|g| g.to_string()), Some(format!("{}/guide.xml", fake.base)), "the header's guide");
    live_api::conformance::run(&M3uFixture { fake, provider, _dir: dir }).await;
}

#[tokio::test]
async fn a_playlist_is_read_from_a_file_and_test_says_what_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("list.m3u");
    std::fs::write(&file, "#EXTM3U\n#EXTINF:-1 group-title=\"News\",One\nhttp://127.0.0.1:9/1.ts\n#EXTINF:-1 group-title=\"Sport\",Two\nhttp://127.0.0.1:9/2.ts\n").unwrap();
    let connections = connections(&dir).await;
    let summary = connections.test("m3u", None, serde_json::json!({ "file": file.to_string_lossy() })).await.unwrap();
    let fact = &summary.facts[0];
    assert_eq!(
        (fact.key.as_str(), fact.values["channels"].as_str(), fact.values["groups"].as_str()),
        ("live.lineup", "2", "2")
    );

    for elsewhere in ["//host/share/list.m3u", "list.m3u"] {
        let err = connections.test("m3u", None, serde_json::json!({ "file": elsewhere })).await.unwrap_err();
        assert!(err.to_string().contains("couldn't open"), "{elsewhere}: {err}");
    }
    let not_a_playlist = dir.path().join("passwd");
    std::fs::write(&not_a_playlist, "root:x:0:0").unwrap();
    let err = connections
        .test("m3u", None, serde_json::json!({ "file": not_a_playlist.to_string_lossy() }))
        .await
        .unwrap_err();
    match err {
        integrations::OpenFailed::Open(open) => assert_eq!(open.reason.key, "live.not_a_playlist"),
        other => panic!("{other}"),
    }
}
