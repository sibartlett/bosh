//! A title seen before, played again and stopped part way
//! (catalog.md#next-up), as Jellyfin's apps are given it: played and with
//! its place, in Continue Watching and under `IsResumable`.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::http::Method;
use serde_json::{Value, json};

use crate::swiftfin::{TICKS_PER_MS, film, hex, names, server, work};

#[tokio::test]
async fn a_rewatch_stopped_part_way_carries_its_place_to_apps() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let second = work(&s.db, "episode", "Half Loop").await;
    let alpha = film(&s, 90, "Alpha", 2005).await;
    for seen in [first, second, alpha] {
        s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(seen)), None, Some(&token)).await;
        s.clock.advance(Duration::from_secs(60));
    }
    let opened = async |id| s.get(&token, &format!("/Users/{user}/Items/{}", hex(id))).await["UserData"].clone();
    let found = async |uri: &str| -> Vec<String> {
        names(&s.items(&token, uri).await).into_iter().map(str::to_owned).collect()
    };
    let place = |data: &Value| {
        let ticks = data["PlaybackPositionTicks"].as_i64().unwrap();
        (data["Played"].as_bool().unwrap(), data["PlayCount"].as_i64().unwrap(), ticks / TICKS_PER_MS)
    };
    assert_eq!(place(&opened(first).await), (true, 1, 0));
    assert!(found("/UserItems/Resume").await.is_empty());

    s.play(&token, &user, first, 330_000).await;
    assert_eq!(place(&opened(first).await), (true, 1, 330_000), "played, and part way");
    assert_eq!(found("/UserItems/Resume").await, ["Good News About Hell"]);
    for filter in ["Filters=IsResumable", "IsResumable=true", "Filters=IsResumable,IsPlayed"] {
        assert_eq!(found(&format!("/Items?Recursive=true&{filter}")).await, ["Good News About Hell"], "{filter}");
    }
    assert!(!found("/Items?Recursive=true&Filters=IsUnplayed").await.contains(&"Good News About Hell".to_owned()));
    // What comes after the last one watched is still what's next.
    assert_eq!(found("/Shows/NextUp").await, ["In Perpetuity"]);

    // Taken off in the web client, by its show; played again, it's back.
    let profile = uuid::Uuid::parse_str(&user).unwrap();
    s.catalog.hide_from_continue(profile, first, true).await.unwrap();
    assert!(found("/UserItems/Resume").await.is_empty());
    s.play(&token, &user, first, 400_000).await;
    assert_eq!(found("/UserItems/Resume").await, ["Good News About Hell"]);

    // Finished, back in the same viewing, and at the end again: counted
    // once, and the place it went back to goes.
    let mut after = Vec::new();
    for at in [100_000_000, 400_000, 100_000_000] {
        let stopped = json!({ "ItemId": hex(first), "PositionTicks": at * TICKS_PER_MS });
        s.send(Method::POST, "/Sessions/Playing/Stopped", Some(stopped), Some(&token)).await;
        after.push(place(&opened(first).await));
        s.clock.advance(Duration::from_secs(10));
    }
    assert_eq!(after, [(true, 2, 0), (true, 2, 400_000), (true, 2, 0)]);
    assert!(found("/UserItems/Resume").await.is_empty());
    s.play(&token, &user, first, 400_000).await;

    // Marked played again: held, as any place is.
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(first)), None, Some(&token)).await;
    assert_eq!(place(&opened(first).await), (true, 2, 0));
    assert!(found("/UserItems/Resume").await.is_empty());
}
