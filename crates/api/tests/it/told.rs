//! Reading the server's event streams.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::body::Body;
use http_body_util::BodyExt;

/// What an event stream says until it has said `event`.
pub async fn told_until(body: &mut Body, event: &str) -> String {
    let mut told = String::new();
    while !told.contains(event) {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame()).await.unwrap().unwrap().unwrap();
        told.push_str(&String::from_utf8_lossy(&frame.into_data().unwrap_or_default()));
    }
    told
}
