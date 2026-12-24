//! What apps built for Jellyfin list and change (specs/jellyfin.md).

#![allow(clippy::unwrap_used)]

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::swiftfin::{Server, hex, hiding, json as body_of, limit, names, run, server, work};

/// A collection or a playlist made as apps make one: its id.
async fn made(s: &Server, token: &str, uri: &str) -> String {
    let made = s.send(Method::POST, uri, None, Some(token)).await;
    assert_eq!(made.status(), StatusCode::OK, "{uri}");
    body_of(made).await["Id"].as_str().unwrap().to_owned()
}

/// A playlist changed by an app is changed whole or not at all.
#[tokio::test]
async fn a_playlist_refused_a_name_keeps_its_entries() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={}", hex(severance))).await;
    made(&s, &token, "/Playlists?name=Taken").await;
    let change = async |body: Value| {
        s.send(Method::POST, &format!("/Playlists/{playlist}"), Some(body), Some(&token)).await.status()
    };
    let is = async |name: &str, holds: &[&str]| {
        let lists = s.items(&token, "/Items?Recursive=true&IncludeItemTypes=Playlist").await;
        assert!(names(&lists).contains(&name), "{:?}", names(&lists));
        assert_eq!(names(&s.items(&token, &format!("/Playlists/{playlist}/Items")).await), holds);
    };
    let long = "x".repeat(1000);
    for name in ["taken", " ", long.as_str()] {
        assert_eq!(change(json!({ "Name": name, "Ids": [hex(bluey)] })).await, StatusCode::BAD_REQUEST, "{name}");
        is("Mine", &["Severance"]).await;
    }
    assert_eq!(change(json!({ "Name": "Ours", "Ids": [hex(bluey), hex(severance)] })).await, StatusCode::NO_CONTENT);
    is("Ours", &["Bluey", "Severance"]).await;
    assert_eq!(change(json!({ "Name": "Mine" })).await, StatusCode::NO_CONTENT);
    is("Mine", &["Bluey", "Severance"]).await;
    // What its profile no longer sees stays in it, whatever else changes.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    assert_eq!(change(json!({ "Name": "taken", "Ids": [] })).await, StatusCode::BAD_REQUEST);
    is("Mine", &["Bluey"]).await;
    assert_eq!(change(json!({ "Name": "Ours", "Ids": [] })).await, StatusCode::NO_CONTENT);
    is("Ours", &[]).await;
    limit(&s, &user, limits::Limits::default()).await;
    is("Ours", &["Severance"]).await;
}
