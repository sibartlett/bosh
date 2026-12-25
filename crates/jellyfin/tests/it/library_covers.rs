//! Libraries' covers in Jellyfin's apps (jellyfin.md#libraries-covers): where
//! they're listed, how they're served, and whose titles they show.

#![allow(clippy::unwrap_used)]

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::swiftfin::{
    Noted, Server, bytes, choose, film, hex, hiding, jpeg, limit, member, poster_of, run, server,
    shown_without_a_token, size_of, work,
};

/// Bluey and Severance, each with a poster of its own: their ids, and their
/// posters.
async fn shows(s: &Server) -> ([Uuid; 2], [String; 2]) {
    let (bluey, severance) = (work(&s.db, "show", "Bluey").await, work(&s.db, "show", "Severance").await);
    choose(&s.db, &s.blobs, bluey, "poster", jpeg(200, 300), 0xc000).await;
    choose(&s.db, &s.blobs, severance, "poster", jpeg(210, 300), 0xc001).await;
    ([bluey, severance], [poster_of(s, bluey).await, poster_of(s, severance).await])
}

/// The library as `/UserViews` has it.
async fn listed(s: &Server, token: &str) -> Value {
    let views = s.get(token, "/UserViews").await;
    let id = hex(s.library);
    views["Items"].as_array().unwrap().iter().find(|v| v["Id"] == json!(id)).unwrap().clone()
}

fn sorted(mut posters: Vec<String>) -> Vec<String> {
    posters.sort();
    posters
}

#[tokio::test]
async fn a_librarys_cover_is_its_primary_picture_wherever_its_listed() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    shows(&s).await;
    let id = hex(s.library);
    let view = listed(&s, &token).await;
    let tag = view["ImageTags"]["Primary"].as_str().unwrap().to_owned();
    assert_eq!(view["PrimaryImageAspectRatio"], json!(1280.0 / 720.0));
    assert!(view["BackdropImageTags"].as_array().is_none_or(Vec::is_empty));

    // The same everywhere.
    let first = work(&s.db, "episode", "Good News About Hell").await;
    for uri in [
        format!("/Users/{user}/Views"),
        "/Library/MediaFolders".to_owned(),
        "/Items".to_owned(),
        format!("/Items/{}/Ancestors", hex(first)),
    ] {
        let answer = s.get(&token, &uri).await;
        let items = answer["Items"].as_array().or(answer.as_array()).unwrap();
        let view = items.iter().find(|v| v["Id"] == json!(id)).unwrap_or_else(|| panic!("{uri}: {answer}"));
        assert_eq!(view["ImageTags"], json!({ "Primary": tag }), "{uri}");
    }
    assert_eq!(s.get(&token, &format!("/Items/{id}")).await["ImageTags"]["Primary"], json!(tag));

    // As apps ask for it: by its tag, without a token, at a tile's size.
    let uri = format!("/Items/{id}/Images/Primary");
    let answer = s.send(Method::GET, &format!("{uri}?tag={tag}"), None, None).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "image/jpeg");
    assert_eq!(answer.headers()["cache-control"], "private, max-age=31536000, immutable");
    assert_eq!(size_of(&bytes(answer).await), (1280, 720));
    let small = s.send(Method::GET, &format!("{uri}?fillWidth=400&fillHeight=225&tag={tag}"), None, Some(&token)).await;
    let (width, height) = size_of(&bytes(small).await);
    assert!(width < 1280 && width * 9 == height * 16, "{width}x{height}");
    // It has no other picture, as on Jellyfin.
    for kind in ["Thumb", "Backdrop", "Logo", "Banner"] {
        let answer = s.send(Method::GET, &format!("/Items/{id}/Images/{kind}"), None, Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{kind}");
    }
}

#[tokio::test]
async fn a_librarys_covers_tag_changes_with_its_posters() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let ([bluey, _], _) = shows(&s).await;
    let tag = listed(&s, &token).await["ImageTags"]["Primary"].as_str().unwrap().to_owned();
    assert_eq!(listed(&s, &token).await["ImageTags"]["Primary"], json!(tag), "listed again");
    choose(&s.db, &s.blobs, bluey, "poster", jpeg(220, 300), 0xc002).await;
    let new = listed(&s, &token).await["ImageTags"]["Primary"].as_str().unwrap().to_owned();
    assert_ne!(new, tag);
    // The old tag opens it as it is now, to be asked for again.
    let uri = format!("/Items/{}/Images/Primary", hex(s.library));
    let old = s.send(Method::GET, &format!("{uri}?tag={tag}"), None, None).await;
    assert_ne!(old.headers()["cache-control"], "private, max-age=31536000, immutable");
    let new = s.send(Method::GET, &format!("{uri}?tag={new}"), None, None).await;
    assert_eq!(bytes(old).await, bytes(new).await);
}

/// A cover is the same whoever asks, so it shows only what everyone who sees
/// the library sees.
#[tokio::test]
async fn a_librarys_cover_shows_what_everyone_who_sees_it_sees() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let ([bluey, severance], [light, dark]) = shows(&s).await;
    let uri = format!("/Items/{}/Images/Primary", hex(s.library));
    let both = sorted(vec![light.clone(), dark.clone()]);
    assert_eq!(shown_without_a_token(&s, &uri).await.map(sorted), Some(both.clone()));
    let before = listed(&s, &token).await["ImageTags"]["Primary"].clone();

    // A profile kept from Severance changes everyone's, at once, and an
    // address from before opens it as it is now.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    let child = member(&s, 0xc1, hiding("Gore")).await;
    assert_eq!(shown_without_a_token(&s, &uri).await, Some(vec![light.clone()]));
    assert_ne!(listed(&s, &token).await["ImageTags"]["Primary"], before);
    let old = format!("{uri}?tag={}", before.as_str().unwrap());
    assert_eq!(shown_without_a_token(&s, &old).await, Some(vec![light.clone()]));

    // One that isn't shown the library doesn't count.
    let elsewhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    s.limits.set(child, elsewhere).await.unwrap();
    assert_eq!(shown_without_a_token(&s, &uri).await.map(sorted), Some(both));

    // Nothing that everyone sees: none, nor a tag for one.
    s.limits.set(child, hiding("Gore")).await.unwrap();
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Dogs')", bluey).await;
    member(&s, 0xc2, hiding("Dogs")).await;
    assert_eq!(shown_without_a_token(&s, &uri).await, None);
    let view = listed(&s, &token).await;
    assert!(view["ImageTags"].as_object().is_none_or(serde_json::Map::is_empty), "{view}");
    assert!(view["PrimaryImageAspectRatio"].is_null());
}

/// With a token, a library's cover is for those who see it.
#[tokio::test]
async fn a_librarys_cover_isnt_for_a_profile_kept_from_it() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    shows(&s).await;
    let uri = format!("/Items/{}/Images/Primary", hex(s.library));
    member(&s, 0xc1, limits::Limits::default()).await;
    assert_eq!(s.send(Method::GET, &uri, None, Some(&token)).await.status(), StatusCode::OK);
    let elsewhere = limits::Limits { libraries: Some(Vec::new()), ..limits::Limits::default() };
    limit(&s, &user, elsewhere).await;
    assert_eq!(s.send(Method::GET, &uri, None, Some(&token)).await.status(), StatusCode::NOT_FOUND);
}

/// Libraries with nothing to show, and ones apps aren't shown, have none.
#[tokio::test]
async fn a_library_without_posters_has_no_cover() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    run(&s.db, "UPDATE artwork SET chosen = 0 WHERE ?1 IS NOT NULL", s.library).await;
    film(&s, 0xf1, "No Poster", 2000).await;
    let uri = format!("/Items/{}/Images/Primary", hex(s.library));
    assert!(listed(&s, &token).await["ImageTags"].as_object().is_none_or(serde_json::Map::is_empty));
    assert_eq!(s.send(Method::GET, &uri, None, Some(&token)).await.status(), StatusCode::NOT_FOUND);
    shows(&s).await;
    s.clock.advance(std::time::Duration::from_secs(30));
    assert_eq!(s.send(Method::GET, &uri, None, Some(&token)).await.status(), StatusCode::OK);
    run(&s.db, "UPDATE libraries SET kind = 'music' WHERE id = ?1", s.library).await;
    assert_eq!(s.send(Method::GET, &uri, None, None).await.status(), StatusCode::NOT_FOUND);
}

/// A poster gone from the blob store is fetched again when a cover needs it.
#[tokio::test]
async fn a_librarys_cover_has_a_poster_that_is_gone_fetched_again() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let (_, [light, _]) = shows(&s).await;
    let noted = std::sync::Arc::new(Noted::default());
    s.blobs.on_missing(noted.clone(), context::Context::system());
    std::fs::remove_file(s._dir.path().join("blobs").join(&light[..2]).join(&light)).unwrap();
    let uri = format!("/Items/{}/Images/Primary", hex(s.library));
    assert_eq!(s.send(Method::GET, &uri, None, Some(&token)).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(*noted.0.lock().unwrap(), [light]);
}
