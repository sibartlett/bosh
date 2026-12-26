//! An episode seen before, played again and stopped part way
//! (catalog.md#next-up): it stands for its show while it's the show's last
//! play, with what was watched as it was.

use super::*;

/// The one card of `who`'s Continue Watching: its episode, whether it's the
/// next one, and its place.
async fn card(s: &Server, who: &str) -> Option<(Uuid, bool, Option<i64>)> {
    let cards = s.continuing(who).await;
    assert!(cards.len() < 2, "a show once: {cards:?}");
    cards.first().map(|card| {
        let id = card["id"].as_str().unwrap().parse().unwrap();
        (id, card["episode"]["next"] == true, card["resume"]["position_ms"].as_i64())
    })
}

#[tokio::test]
async fn an_episode_played_again_and_stopped_is_resumed_and_stays_watched() {
    let s = server().await;
    let [s1e1, s1e3, s1e5] = [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(1, 5).await];
    for episode in [s1e1, s1e3] {
        s.watched(SAM.profile, episode).await;
    }
    assert_eq!(card(&s, "sam").await, Some((s1e5, true, None)));
    let before = s.catalog.people_data(SAM.profile, &[s1e3]).await.unwrap()[&s1e3].clone();

    // Its first minute keeps no place.
    s.played(SAM.profile, s1e3, 59_000).await;
    assert_eq!(card(&s, "sam").await, Some((s1e5, true, None)));

    s.played(SAM.profile, s1e3, 300_000).await;
    assert_eq!(card(&s, "sam").await, Some((s1e3, false, Some(300_000))));
    let page = s.show_page("sam").await;
    assert_eq!((page["next"]["id"].clone(), page["next"]["why"].clone()), (json!(s1e3), json!("resume")));
    assert_eq!(page["next"]["resume"]["position_ms"], 300_000);
    // Played from there, and from the start where that's asked.
    assert_eq!(s.play(s1e3, json!({})).await["start_ms"], 300_000);
    assert_eq!(s.play(s1e3, json!({ "start_ms": 0 })).await["start_ms"], 0);

    // Still watched, when and as often as it was.
    let after = s.catalog.people_data(SAM.profile, &[s1e3]).await.unwrap()[&s1e3].clone();
    assert_eq!(
        (after.watched, after.times_watched, after.last_watched),
        (true, before.times_watched, before.last_watched)
    );
    assert_eq!(page["watched_episodes"], 3);
    let season = s.get("sam", &format!("/api/v1/shows/{}/seasons/1", s.show)).await;
    let row = season["episodes"].as_array().unwrap().iter().find(|e| e["id"] == s1e3.to_string()).unwrap();
    assert_eq!((row["watched"].clone(), row["resume"]["position_ms"].clone()), (json!(true), json!(300_000)));

    // Another profile of the account has none of it.
    assert_eq!(card(&s, "kid").await, None);

    // Finished: watched once more, and on to where the show had gotten to.
    s.watched(SAM.profile, s1e3).await;
    assert_eq!(card(&s, "sam").await, Some((s1e5, true, None)));
}

#[tokio::test]
async fn an_old_rewatch_doesnt_hold_its_show_back() {
    let s = server().await;
    let [s1e1, s1e3, s1e5, s2e1] =
        [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(1, 5).await, s.episode(2, 1).await];
    s.watched(SAM.profile, s1e1).await;
    s.played(SAM.profile, s1e1, 200_000).await;
    assert_eq!(card(&s, "sam").await, Some((s1e1, false, Some(200_000))));
    // An episode watched since: the show goes on, and the place is still the episode's.
    s.watched(SAM.profile, s1e3).await;
    assert_eq!(card(&s, "sam").await, Some((s1e5, true, None)));
    assert_eq!(s.play(s1e1, json!({})).await["start_ms"], 200_000);
    // One stopped part way since: that one.
    s.played(SAM.profile, s1e5, 100_000).await;
    assert_eq!(card(&s, "sam").await, Some((s1e5, false, Some(100_000))));
    // Watched to the end, nothing is left: the old place doesn't bring the show back.
    s.watched(SAM.profile, s1e5).await;
    s.watched(SAM.profile, s2e1).await;
    assert_eq!(card(&s, "sam").await, None);
    // Started again from its first, it's back.
    s.played(SAM.profile, s1e1, 90_000).await;
    assert_eq!(card(&s, "sam").await, Some((s1e1, false, Some(90_000))));
}

#[tokio::test]
async fn a_rewatch_is_taken_off_marked_and_undone_as_any_place_is() {
    let s = server().await;
    let [s1e1, s1e2, s1e3] = [s.episode(1, 1).await, s.episode(1, 2).await, s.episode(1, 3).await];
    // The double episode seen, then part way through again: one card, its first's.
    s.watched(SAM.profile, s1e1).await;
    s.played(SAM.profile, s1e1, 200_000).await;
    let rewatched = Some((s1e1, false, Some(200_000)));
    assert_eq!(card(&s, "sam").await, rewatched);
    assert_eq!(s.continuing("sam").await[0]["episode"]["also_numbers"], serde_json::json!([2]));

    let hidden = format!("/api/v1/works/{s1e1}/hidden");
    s.put("sam", &hidden, json!({ "hidden": true })).await;
    assert_eq!(card(&s, "sam").await, None);
    s.put("sam", &hidden, json!({ "hidden": false })).await;
    assert_eq!(card(&s, "sam").await, rewatched);

    // Marked watched by its other half: the place is held, the next one follows.
    s.clock.advance(Duration::from_secs(60));
    let watched = format!("/api/v1/works/{s1e1}/watched");
    let marked = s.put("sam", &watched, json!({ "watched": true })).await;
    assert_eq!(marked["held"]["position_ms"], 200_000, "{marked}");
    assert_eq!(card(&s, "sam").await, Some((s1e3, true, None)));
    s.put("sam", &watched, json!({ "watched": true, "restore": marked["undo"] })).await;
    assert_eq!(card(&s, "sam").await, rewatched);

    // Marked unwatched: part way through for the first time, both halves unwatched.
    let unmarked = s.put("sam", &watched, json!({ "watched": false })).await;
    assert_eq!(unmarked["resume"]["position_ms"], 200_000, "{unmarked}");
    assert_eq!(card(&s, "sam").await, rewatched);
    assert!(!s.catalog.people_data(SAM.profile, &[s1e2]).await.unwrap()[&s1e2].watched);
    s.put("sam", &watched, json!({ "watched": true, "restore": unmarked["undo"] })).await;
    assert_eq!(card(&s, "sam").await, rewatched);
    assert_eq!(s.show_page("sam").await["watched_episodes"], 2);

    // Hidden from the profile by a label, it's nowhere.
    s.put("owner", &format!("/api/v1/works/{s1e1}/labels"), json!({ "labels": ["Too sad"] })).await;
    s.watched(KID.profile, s1e3).await;
    s.watched(KID.profile, s1e1).await;
    s.played(KID.profile, s1e1, 200_000).await;
    assert_eq!(card(&s, "kid").await, Some((s1e1, false, Some(200_000))));
    s.put("sam", &format!("/api/v1/profiles/{}/limits", KID.profile), json!({ "hidden": ["too sad"] })).await;
    assert_eq!(card(&s, "kid").await, Some((s.episode(1, 5).await, true, None)));
}

/// A show played as a whole goes on from the rewatch: the episode, then
/// those after it in order, seen or not (playback.md#the-queue).
#[tokio::test]
async fn a_show_queued_whole_goes_on_from_its_rewatch() {
    let s = server().await;
    let [s1e1, s1e3, s1e5, s0e1] =
        [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(1, 5).await, s.episode(0, 1).await];
    for episode in [s1e1, s1e3, s1e5] {
        s.watched(SAM.profile, episode).await;
    }
    s.played(SAM.profile, s1e1, 200_000).await;
    let session = s.play(s0e1, json!({})).await["session"].as_str().unwrap().to_owned();
    let uri = format!("/api/v1/playback/{session}/queue");
    let added = s.send("sam", Method::POST, &uri, Some(json!({ "works": [s.show], "at": "last" }))).await;
    assert_eq!(works(&json(added).await["next"]), [s1e1]);
    let from = json!({ "from": { "kind": "show", "id": s.show } });
    let session = s.play(s1e1, from).await["session"].as_str().unwrap().to_owned();
    assert_eq!(works(&s.queue(&session).await["source"]["next"])[..2], [s1e3, s1e5]);
}
