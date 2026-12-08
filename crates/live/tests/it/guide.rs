//! A guide's refresh: one cut off before its end (a download that broke
//! off) is refused, and the programs read before stay.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use context::Context;
use integrations::{Connections, Registry, Role, SecretKey};
use live::Live;

/// A programme on each of two channels, from an hour on.
fn guide_text() -> String {
    let at = |hours: i64| {
        let now = jiff::Timestamp::try_from(Context::system().clock().now()).unwrap();
        let time = now + jiff::SignedDuration::from_hours(hours);
        time.strftime("%Y%m%d%H%M%S +0000").to_string()
    };
    let (one, two) = (at(1), at(2));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
<channel id="first.uk"><display-name>First</display-name></channel>
<channel id="second.uk"><display-name>Second</display-name></channel>
<programme start="{one}" stop="{two}" channel="first.uk"><title>Morning</title></programme>
<programme start="{one}" stop="{two}" channel="second.uk"><title>Evening</title></programme>
</tv>"#
    )
}

#[derive(Clone)]
struct Served {
    base: String,
    guide: Arc<Mutex<String>>,
}

async fn playlist(State(served): State<Served>) -> String {
    let base = served.base;
    format!(
        "#EXTM3U url-tvg=\"{base}/guide.xml\"\n\
         #EXTINF:-1 tvg-id=\"first.uk\" group-title=\"UK\",First\n{base}/s/first.ts\n\
         #EXTINF:-1 tvg-id=\"second.uk\" group-title=\"UK\",Second\n{base}/s/second.ts\n"
    )
}

async fn guide(State(served): State<Served>) -> ([(&'static str, &'static str); 1], String) {
    ([("content-type", "application/xml")], served.guide.lock().unwrap().clone())
}

#[tokio::test]
async fn a_guide_cut_off_before_its_end_keeps_the_programs_it_had() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let whole = guide_text();
    let served = Arc::new(Mutex::new(whole.clone()));
    let app = Router::new()
        .route("/list.m3u", get(playlist))
        .route("/guide.xml", get(guide))
        .with_state(Served { base: base.clone(), guide: served.clone() });
    tokio::spawn(async move { axum::serve(listener, app).await });
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    registry.register(Arc::new(live_xmltv::Xmltv)).unwrap();
    let connections = Connections::new(
        Context::system(),
        db.clone(),
        registry,
        SecretKey::derive(&[3; 32]),
        dir.path().join("cache"),
    );
    let live = Live::new(Context::system(), db.clone(), connections.clone());
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = serde_json::json!({ "address": format!("{base}/list.m3u") });
    let info = connections.store().create(m3u.as_ref(), "IPTV", &[Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    let guides = live.guides().await.unwrap();
    assert_eq!(guides.len(), 1);
    let id = guides[0].id;
    let titles = || async {
        sqlx::query_scalar::<_, String>("SELECT title FROM live_programs ORDER BY title")
            .fetch_all(db.read())
            .await
            .unwrap()
    };

    live.refresh_guide(id).await.unwrap();
    assert_eq!(titles().await, ["Evening", "Morning"]);

    // Cut after the first channel's programme: read as whole, the second's
    // would go.
    let at = whole.find("</programme>").unwrap() + "</programme>".len();
    *served.lock().unwrap() = whole[..at].to_owned();
    assert!(live.refresh_guide(id).await.is_err(), "a guide cut off is refused");
    assert_eq!(titles().await, ["Evening", "Morning"], "the programs it had stay");
    let guides = live.guides().await.unwrap();
    assert_eq!(guides[0].refresh_error.as_deref(), Some("live.malformed"), "the reason shows");

    // Whole again, it's read as before.
    *served.lock().unwrap() = whole;
    live.refresh_guide(id).await.unwrap();
    assert_eq!(titles().await, ["Evening", "Morning"]);
    assert_eq!(live.guides().await.unwrap()[0].refresh_error, None);
}
