//! The M3U integration against a local stand-in for an IPTV provider: the
//! conformance suite, and a playlist by file.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use context::Context;
use futures_util::StreamExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live_api::conformance::{FakeChannel, FakeStreams, Fixture};
use live_api::{LiveProvider, Place, provider_of};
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
    let db = db::migrated(&dir.path().join("bosh.db")).await;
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

/// What each address was asked for as: its path, then the user agent.
type Agents = Arc<Mutex<Vec<(String, String)>>>;

/// A server that answers by `answer` and keeps who asked.
async fn hls(agents: Agents, answer: impl Fn(&str) -> Option<String> + Clone + Send + Sync + 'static) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(move |uri: Uri, headers: HeaderMap| async move {
        let agent = headers.get("user-agent").map(|a| a.to_str().unwrap().to_owned()).unwrap_or_default();
        agents.lock().unwrap().push((uri.path().to_owned(), agent));
        answer(uri.path()).ok_or(StatusCode::NOT_FOUND)
    });
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

#[tokio::test]
async fn a_channels_user_agent_goes_with_all_that_its_hls_asks_for() {
    let agents = Agents::default();
    // As providers do, the playlists and segments are another server's.
    let media = hls(agents.clone(), |path| match path {
        "/video.m3u8" | "/sound.m3u8" => {
            let name = path.trim_start_matches('/').trim_end_matches(".m3u8");
            Some(format!(
                "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MAP:URI=\"{name}.init\"\n#EXTINF:2,\n{name}.ts\n#EXT-X-ENDLIST\n"
            ))
        }
        // Its tables, in MPEG-TS.
        path if path.ends_with(".init") => Some("G".repeat(188)),
        path if path.ends_with(".ts") => Some("G".repeat(376)),
        _ => None,
    })
    .await;
    let master = format!(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"a\",DEFAULT=YES,URI=\"{media}/sound.m3u8\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\n{media}/video.m3u8\n"
    );
    let list = Arc::new(Mutex::new(String::new()));
    let channel = hls(agents.clone(), {
        let list = list.clone();
        move |path| Some(if path == "/list.m3u" { list.lock().unwrap().clone() } else { master.clone() })
    })
    .await;

    let dir = tempfile::tempdir().unwrap();
    let connections = connections(&dir).await;
    for (option, expected) in
        [("#EXTVLCOPT:http-user-agent=Player/3.0\n", "Player/3.0"), ("", integrations::outside::USER_AGENT)]
    {
        *list.lock().unwrap() = format!("#EXTM3U\n#EXTINF:-1,One\n{option}{channel}/one.m3u8\n");
        let provider = open(&connections, serde_json::json!({ "address": format!("{channel}/list.m3u") })).await;
        let feed = provider.lineup().await.unwrap().feeds.remove(0).id;
        agents.lock().unwrap().clear();
        let place = Place::default();
        let mut tuned = provider.tune(&feed, None, &place).await.unwrap();
        let mut stream = tuned.stream.take().unwrap();
        while let Some(got) = stream.next().await {
            got.unwrap();
        }
        let mut asked = std::mem::take(&mut *agents.lock().unwrap());
        asked.sort();
        asked.dedup();
        let paths = ["/one.m3u8", "/sound.init", "/sound.m3u8", "/sound.ts", "/video.init", "/video.m3u8", "/video.ts"];
        assert_eq!(asked, paths.map(|path| (path.to_owned(), expected.to_owned())));
    }
}
