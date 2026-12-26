//! What the areas' tests share: a server on a local port, a database with
//! connections of the integrations a test names, and a connection made.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use context::Context;
use integrations::{Connections, Integration, Registry, Role, SecretKey};
use live::Live;
use uuid::Uuid;

/// Serves the router `app` makes, given the address it's served at
/// (`http://127.0.0.1:…`), on a local port; that address.
pub async fn serve(app: impl FnOnce(&str) -> Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = app(&base);
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

/// A database in a folder of its own, migrated, and connections of
/// `integrations` over it, by `context`'s clock.
pub struct Home {
    pub dir: tempfile::TempDir,
    pub db: db::Db,
    pub connections: Connections,
}

impl Home {
    pub async fn new(context: Context, integrations: Vec<Arc<dyn Integration>>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let mut registry = Registry::new();
        for integration in integrations {
            registry.register(integration).unwrap();
        }
        let connections =
            Connections::new(context, db.clone(), registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
        Self { dir, db, connections }
    }
}

/// A live provider of `integration`'s at `address`, named `name`, made
/// and opened: adopted and read by the caller.
pub async fn connect(live: &Live, integration: &str, name: &str, address: &str) -> Uuid {
    let connections = live.connections();
    let integration = connections.registry().get(integration).unwrap().clone();
    let settings = serde_json::json!({ "address": address });
    let info = connections.store().create(integration.as_ref(), name, &[Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    info.id
}

/// Waits until `check` holds, for a few seconds at most.
pub async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..300 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

/// Polls `change` up to where it waits for the one writer, which the test
/// holds: every read it makes before its write is done, and none it makes
/// after has begun.
pub async fn until_it_writes<T>(db: &db::Db, mut change: std::pin::Pin<&mut impl Future<Output = T>>) {
    loop {
        let polled = std::future::poll_fn(|cx| std::task::Poll::Ready(change.as_mut().poll(cx))).await;
        assert!(polled.is_pending(), "it waits for the writer");
        if db.waiting_to_write() > 0 {
            return;
        }
        tokio::task::yield_now().await;
    }
}
