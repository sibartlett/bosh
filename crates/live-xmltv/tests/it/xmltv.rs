//! The XMLTV integration: a guide by address (gzipped or not) and by file,
//! read as a guide source; and what it refuses.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::sync::Arc;

use axum::Router;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use context::Context;
use futures_util::StreamExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live_api::{GuideChannelId, GuideSource, guide_source_of};
use live_xmltv::Xmltv;
use serde_json::json;

const GUIDE: &str = r#"<?xml version="1.0"?><tv>
<channel id="bbc1.uk"><display-name>BBC One</display-name><icon src="https://example.com/bbc1.png"/></channel>
<channel id="itv.uk"><display-name>ITV</display-name><icon src="file:///etc/passwd"/></channel>
<programme start="20261127200000 +0000" stop="20261127210000 +0000" channel="bbc1.uk"><title>EastEnders</title><episode-num system="xmltv_ns">39.11.</episode-num></programme>
<programme start="20261128200000 +0000" stop="20261128210000 +0000" channel="bbc1.uk"><title>Tomorrow</title></programme>
<programme start="20261127200000 +0000" stop="20261127210000 +0000" channel="itv.uk"><title>Emmerdale</title></programme>
</tv>"#;

/// 2026-11-27T00:00:00Z.
const DAY: i64 = 1_795_737_600_000;

fn gzipped() -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(GUIDE.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

async fn serve() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/guide.xml", get(|| async { GUIDE }))
        .route("/guide.xml.gz", get(|| async { gzipped() }))
        .route("/missing.xml", get(|| async { StatusCode::NOT_FOUND.into_response() }))
        .route("/cut.xml", get(|| async { GUIDE.split_once("ITV</display-name>").unwrap().0 }))
        .route("/page.html", get(|| async { "<html><body>Not a guide</body></html>" }));
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

async fn connections(dir: &tempfile::TempDir) -> Connections {
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut registry = Registry::new();
    registry.register(Arc::new(Xmltv)).unwrap();
    Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"))
}

async fn open(connections: &Connections, settings: serde_json::Value) -> Arc<dyn GuideSource> {
    let xmltv = connections.registry().get("xmltv").unwrap().clone();
    let info = connections.store().create(xmltv.as_ref(), "Guide", &[Role::GuideSource], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    guide_source_of(connections.get(info.id).unwrap().as_ref()).unwrap()
}

async fn titles(guide: &dyn GuideSource, channel: &str) -> Vec<String> {
    guide
        .programs(&[GuideChannelId(channel.into())], ts(DAY)..ts(DAY + 86_400_000))
        .map(|p| p.unwrap().title)
        .collect()
        .await
}

#[tokio::test]
async fn a_guide_is_read_by_address_gzipped_or_not() {
    let base = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let connections = connections(&dir).await;
    for path in ["guide.xml", "guide.xml.gz"] {
        let guide = open(&connections, json!({ "address": format!("{base}/{path}") })).await;
        let channels = guide.guide_channels().await.unwrap();
        assert_eq!(channels.iter().map(|c| c.id.0.as_str()).collect::<Vec<_>>(), ["bbc1.uk", "itv.uk"], "{path}");
        assert!(channels[0].logo.is_some(), "a logo on the web");
        assert_eq!(channels[1].logo, None, "never a file");
        assert_eq!(titles(&*guide, "bbc1.uk").await, ["EastEnders"], "{path}: the day's alone");
    }
}

#[tokio::test]
async fn a_guide_is_read_by_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("guide.xml");
    std::fs::write(&file, GUIDE).unwrap();
    let connections = connections(&dir).await;
    let summary = connections.test("xmltv", None, json!({ "file": file.to_string_lossy() })).await.unwrap();
    assert_eq!(summary.facts[0].key, "live.guide");
    assert_eq!(summary.facts[0].values["channels"], "2");
    let guide = open(&connections, json!({ "file": file.to_string_lossy() })).await;
    assert_eq!(titles(&*guide, "itv.uk").await, ["Emmerdale"]);
}

#[tokio::test]
async fn what_isnt_a_guide_is_refused() {
    let base = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let connections = connections(&dir).await;
    let reason = |settings: serde_json::Value| {
        let connections = &connections;
        async move {
            match connections.test("xmltv", None, settings).await.unwrap_err() {
                integrations::OpenFailed::Open(open) => open.reason.key,
                other => panic!("{other}"),
            }
        }
    };
    assert_eq!(reason(json!({ "address": format!("{base}/missing.xml") })).await, "live.not_found");
    assert_eq!(reason(json!({ "address": format!("{base}/page.html") })).await, "live.not_a_guide");
    assert_eq!(reason(json!({ "address": format!("{base}/cut.xml") })).await, "live.guide_cut_off", "its channels");
    assert_eq!(reason(json!({ "address": "file:///etc/passwd" })).await, "live.address_not_web");
    assert_eq!(reason(json!({ "file": "//host/share/guide.xml" })).await, "live.file_elsewhere");
    assert_eq!(reason(json!({})).await, "live.address_or_file");
}

fn ts(ms: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_millisecond(ms).unwrap()
}

/// The guide cut just after its first programme, as a download that broke
/// off: plain, and gzipped with its stream cut there too.
fn cut_off() -> [(&'static str, Vec<u8>); 2] {
    let at = GUIDE.find("</programme>").unwrap() + "</programme>".len();
    // Stored rather than packed, so the stream's cut falls where the text's
    // does: its header (10 bytes) and its block's (5) before the text.
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
    encoder.write_all(GUIDE.as_bytes()).unwrap();
    let gz = encoder.finish().unwrap();
    [("plain", GUIDE.as_bytes()[..at].to_vec()), ("gzipped", gz[..15 + at].to_vec())]
}

#[tokio::test]
async fn a_guide_cut_off_before_its_end_gives_an_error_after_what_came() {
    let dir = tempfile::tempdir().unwrap();
    let connections = connections(&dir).await;
    for (kind, bytes) in cut_off() {
        let file = dir.path().join(format!("cut-{kind}"));
        std::fs::write(&file, bytes).unwrap();
        let guide = open(&connections, json!({ "file": file.to_string_lossy() })).await;
        // Its channels come first, so they're whole.
        assert_eq!(guide.guide_channels().await.unwrap().len(), 2, "{kind}");
        let read: Vec<_> =
            guide.programs(&[GuideChannelId("bbc1.uk".into())], ts(DAY)..ts(DAY + 86_400_000)).collect().await;
        assert!(matches!(read.first(), Some(Ok(p)) if p.title == "EastEnders"), "{kind}: what came is read");
        assert!(matches!(read.last(), Some(Err(live_api::GuideError::CutOff(_)))), "{kind}: {read:?}");
    }
}
