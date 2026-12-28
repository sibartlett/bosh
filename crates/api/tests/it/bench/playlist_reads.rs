//! Run through tools/playlist-reads.py, one test process per measurement.

use super::{
    Call, Context, ManualClock, NOW_SECS, OTHERS, SeededRandom, Size, api, libraries, many_playlists, metadata, ok,
    send, titles,
};
use axum::http::Method;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::ConnectOptions;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use tracing_subscriber::prelude::*;

#[tokio::test]
#[ignore = "makes the synthetic database for playlist browsing"]
async fn seed() {
    let dir = PathBuf::from(std::env::var_os("BOSH_PLAYLIST_DIR").unwrap());
    assert!(!dir.join("bosh.db").exists());
    let mut lib = libraries(&dir).await;
    let size =
        Size { movies: 300, shows: 50, seasons: 4, episodes: 12, people: 64, channels: 0, programs: 0, history: 0 };
    titles(&mut lib, size).await;
    metadata(&lib, size).await;
    let mut tx = lib.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO artwork(id, work_id, kind, source, blob, width, height, chosen)
         SELECT id, id, 'poster', 'provider', 'blob:' || printf('%064x',seq), 200, 300, 1
         FROM works WHERE parent_id IS NULL AND seq % 7 <> 0",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (db, app, _, _) = api(&dir, &lib.context).await;
    let router = app.router();
    many_playlists(&router, &lib).await;
    ok(
        &router,
        &Call {
            method: Method::PUT,
            body: Some(json!({"age":{"how":"age","age":12}, "libraries":[lib.films, lib.tv]})),
            ..Call::get("limits", format!("/api/v1/profiles/{}/limits", OTHERS[1].profile)).by(1)
        },
    )
    .await;
    db.close().await;
    lib.db.gather_statistics().await.unwrap();
    lib.db.close().await;
}

struct Queries(Arc<AtomicUsize>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Queries {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[tokio::test]
#[ignore = "local timings on a synthetic library"]
async fn measure() {
    let dir = PathBuf::from(std::env::var_os("BOSH_PLAYLIST_DIR").unwrap());
    let runs: usize = std::env::var("BOSH_PLAYLIST_RUNS").unwrap().parse().unwrap();
    let who: usize = std::env::var("BOSH_PLAYLIST_WHO").unwrap().parse().unwrap();
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(NOW_SECS)), Arc::new(SeededRandom::new(7)));
    let (db, app, _, _) = api(&dir, &context).await;
    let router = app.router();
    let queries = Arc::new(AtomicUsize::new(0));
    if runs == 0 {
        // Count separately. Only new connections pick up the pool's logging options.
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Queries(queries.clone()))).unwrap();
        let pool = db.read();
        pool.set_connect_options(
            pool.connect_options()
                .as_ref()
                .clone()
                .log_slow_statements("debug".parse().unwrap(), std::time::Duration::ZERO),
        );
        for _ in 0..pool.size() {
            pool.acquire().await.unwrap().close().await.unwrap();
        }
    }
    let call = Call::get("playlists", "/api/v1/playlists".into()).by(who);
    let (status, expected) = send(&router, &call).await;
    assert!(status.is_success());
    let mut samples = Vec::new();
    for _ in 0..runs.max(1) {
        queries.store(0, Ordering::Relaxed);
        let start = Instant::now();
        let (status, body) = send(&router, &call).await;
        samples.push(start.elapsed().as_micros());
        assert!(status.is_success() && body == expected);
    }
    let count = queries.load(Ordering::Relaxed);
    let response: Value = serde_json::from_slice(&expected).unwrap();
    let items = response["items"].as_array().unwrap();
    let hash: String = Sha256::digest(expected).iter().map(|b| format!("{b:02x}")).collect();
    let result = json!({
        "lists": items.len(), "entries": items.iter().map(|i| i["count"].as_u64().unwrap()).sum::<u64>(),
        "covers": items.iter().map(|i| i["covers"].as_array().unwrap().len()).sum::<usize>(),
        "sha256": hash, "queries": count, "us": samples
    });
    println!("result={result}");
    db.close().await;
}
