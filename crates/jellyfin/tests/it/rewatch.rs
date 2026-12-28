//! A title seen before, played again and stopped part way
//! (catalog.md#next-up), as Jellyfin's apps are given it: played and with
//! its place, in Continue Watching and under `IsResumable`.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use axum::http::Method;
use serde_json::{Value, json};

use crate::swiftfin::{Server, TICKS_PER_MS, film, hex, names, server, work};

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

const END: i64 = 100_000_000;

/// An app playing an episode that has counted as watched once.
struct App<'a> {
    s: &'a Server,
    token: String,
    user: String,
    work: uuid::Uuid,
}

impl App<'_> {
    /// Asks to play from `at`; the play's id.
    async fn asks(&self, at: i64) -> String {
        let uri = format!("/Items/{}/PlaybackInfo?UserId={}", hex(self.work), self.user);
        let body = json!({ "StartTimeTicks": at * TICKS_PER_MS });
        let answer = self.s.send(Method::POST, &uri, Some(body), Some(&self.token)).await;
        crate::swiftfin::json(answer).await["PlaySessionId"].as_str().unwrap().to_owned()
    }

    /// Reports `at` to `path`, of `play` where it names one, 10 seconds on.
    async fn says(&self, path: &str, play: Option<&str>, at: i64) {
        self.s.clock.advance(Duration::from_secs(10));
        let mut body = json!({ "ItemId": hex(self.work), "PositionTicks": at * TICKS_PER_MS });
        if let Some(play) = play {
            body["PlaySessionId"] = json!(play);
        }
        self.s.send(Method::POST, &format!("/Sessions/Playing{path}"), Some(body), Some(&self.token)).await;
    }

    async fn data(&self) -> Value {
        self.s.get(&self.token, &format!("/Users/{}/Items/{}", self.user, hex(self.work))).await["UserData"].clone()
    }

    /// How often it was played, and its place in milliseconds.
    async fn played(&self) -> (i64, i64) {
        let data = self.data().await;
        (data["PlayCount"].as_i64().unwrap(), data["PlaybackPositionTicks"].as_i64().unwrap() / TICKS_PER_MS)
    }

    /// No report for as long as ends a session.
    async fn goes_quiet(&self) {
        self.s.clock.advance(Duration::from_secs(90));
        self.s.playback.tick().await;
        assert_eq!(self.s.playback.sessions(), 0);
    }
}

async fn app(s: &Server) -> App<'_> {
    let (token, user) = s.sign_in().await;
    let work = work(&s.db, "episode", "Good News About Hell").await;
    App { s, token, user, work }
}

#[tokio::test]
async fn a_play_ended_after_the_server_closed_its_session_counts_once() {
    let s = server().await;
    let app = app(&s).await;
    let play = app.asks(0).await;
    for at in [0, END, 400_000] {
        app.says("/Progress", Some(&play), at).await;
    }
    assert_eq!(app.played().await, (1, 400_000));
    app.goes_quiet().await;
    app.says("/Stopped", Some(&play), END).await;
    assert_eq!(app.played().await, (1, 0));
    // Sent again, late: nothing more.
    app.says("/Stopped", Some(&play), END).await;
    assert_eq!(app.played().await, (1, 0));
    // From the start, it's another.
    let again = app.asks(0).await;
    for (path, at) in [("", 0), ("/Progress", 400_000), ("/Stopped", END)] {
        app.says(path, Some(&again), at).await;
    }
    assert_eq!(app.played().await, (2, 0));
}

#[tokio::test]
async fn another_track_in_an_app_after_going_back_counts_once() {
    // Its session live as it asks, or closed by the server.
    for quiet in [false, true] {
        let s = server().await;
        let app = app(&s).await;
        let play = app.asks(0).await;
        for at in [0, END, 400_000] {
            app.says("/Progress", Some(&play), at).await;
        }
        if quiet {
            app.goes_quiet().await;
        }
        let changed = app.asks(400_000).await;
        app.says("/Progress", Some(&changed), 410_000).await;
        // The one it changed to is closed too before the app says it ended.
        if quiet {
            app.goes_quiet().await;
        }
        app.says("/Stopped", Some(&changed), END).await;
        assert_eq!(app.played().await, (1, 0), "{quiet}");
    }
}

#[tokio::test]
async fn a_play_counted_with_no_session_goes_on_counted_in_the_next() {
    let s = server().await;
    let app = app(&s).await;
    let play = app.asks(0).await;
    app.says("/Progress", Some(&play), 400_000).await;
    app.goes_quiet().await;
    // It ends and goes back while no session is there, then changes a track.
    app.says("/Progress", Some(&play), END).await;
    app.says("/Progress", Some(&play), 400_000).await;
    assert_eq!(app.played().await, (1, 400_000));
    let changed = app.asks(400_000).await;
    app.says("/Progress", Some(&changed), 410_000).await;
    app.says("/Stopped", Some(&changed), END).await;
    assert_eq!(app.played().await, (1, 0));
}

#[tokio::test]
async fn a_play_the_server_doesnt_know_leaves_no_place_at_its_end() {
    let s = server().await;
    let app = app(&s).await;
    // As after a restart: the id it names is of no play here.
    let unknown = "f".repeat(32);
    let mut after = Vec::new();
    for (path, at) in [("/Progress", END), ("/Progress", 400_000), ("/Progress", 410_000), ("/Stopped", END)] {
        app.says(path, Some(&unknown), at).await;
        after.push(app.played().await);
    }
    assert_eq!(after, [(1, 0), (1, 400_000), (1, 410_000), (1, 0)]);

    // A place made elsewhere since stays, whatever comes late or again.
    app.says("/Progress", Some(&unknown), 400_000).await;
    let elsewhere = catalog::PlayedTo {
        profile: uuid::Uuid::parse_str(&app.user).unwrap(),
        work: app.work,
        copy: uuid::Uuid::nil(),
        edition_key: String::new(),
        position: 300_000,
        duration: None,
        credits: None,
    };
    s.catalog.played_to(&elsewhere).await.unwrap();
    for _ in 0..2 {
        app.says("/Stopped", Some(&unknown), END).await;
        assert_eq!(app.played().await, (1, 300_000));
    }
}

#[tokio::test]
async fn the_date_last_played_is_a_rewatchs_once_it_keeps_a_place_as_the_sort_has_it() {
    let s = server().await;
    let app = app(&s).await;
    let other = work(&s.db, "episode", "Half Loop").await;
    for seen in [app.work, other] {
        s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(seen)), None, Some(&app.token)).await;
        s.clock.advance(Duration::from_secs(60));
    }
    let order = async || -> Vec<String> {
        let uri =
            "/Items?Recursive=true&IncludeItemTypes=Episode&Filters=IsPlayed&SortBy=DatePlayed&SortOrder=Descending";
        let items = s.items(&app.token, uri).await;
        // The date and the sort agree.
        let dates: Vec<&str> = items.iter().map(|i| i["UserData"]["LastPlayedDate"].as_str().unwrap()).collect();
        assert!(dates.is_sorted_by(|a, b| a >= b), "{dates:?}");
        names(&items).into_iter().map(str::to_owned).collect()
    };
    let finished = app.data().await["LastPlayedDate"].clone();
    assert_eq!(order().await, ["Half Loop", "Good News About Hell"]);

    // Barely begun, it isn't played yet.
    let play = app.asks(0).await;
    app.says("", Some(&play), 0).await;
    assert_eq!(app.data().await["LastPlayedDate"], finished);
    app.says("/Stopped", Some(&play), 400_000).await;
    let data = app.data().await;
    assert!(data["LastPlayedDate"].as_str() > finished.as_str(), "{data}");
    assert_eq!((data["Played"].as_bool(), data["PlayCount"].as_i64()), (Some(true), Some(1)), "not another play yet");
    assert_eq!(order().await, ["Good News About Hell", "Half Loop"]);
}

#[tokio::test]
async fn a_file_opened_again_long_after_going_back_goes_on_with_its_play() {
    let s = server().await;
    let app = app(&s).await;
    let play = app.asks(0).await;
    for at in [0, END, 400_000] {
        app.says("/Progress", Some(&play), at).await;
    }
    // Paused till the server has forgotten its session, then played on.
    app.goes_quiet().await;
    s.clock.advance(Duration::from_secs(3_600));
    s.playback.tick().await;
    let file = format!("/Videos/{}/stream?static=true&PlaySessionId={play}", hex(app.work));
    s.send(Method::GET, &file, None, Some(&app.token)).await;
    assert_eq!(s.playback.sessions(), 1);
    app.says("/Progress", Some(&play), 410_000).await;
    app.says("/Stopped", Some(&play), END).await;
    assert_eq!(app.played().await, (1, 0));
}

#[tokio::test]
async fn a_title_played_again_in_an_app_long_after_its_end_counts_again() {
    // From a copy the app keeps, its reports naming no play; or its stream's
    // address opened again long after. It had stopped at its end, or was cut
    // off there, or had gone back and stopped.
    for (kept, then) in [(true, "/Stopped"), (false, "/Stopped"), (false, "/Progress"), (true, "back")] {
        let s = server().await;
        let app = app(&s).await;
        let play = app.asks(0).await;
        for (path, at) in [("", 0), ("/Progress", 400_000), (if then == "back" { "/Progress" } else { then }, END)] {
            app.says(path, Some(&play), at).await;
        }
        if then == "back" {
            app.says("/Stopped", Some(&play), 400_000).await;
        } else {
            // Sent again, naming none: the same viewing.
            app.says("/Stopped", None, END).await;
        }
        assert_eq!(app.played().await.0, 1);
        s.clock.advance(Duration::from_secs(7 * 24 * 3_600));
        s.playback.tick().await;
        if then == "/Stopped" {
            // Said late, it's still the same.
            app.says("/Stopped", None, END).await;
            assert_eq!(app.played().await, (1, 0));
        }
        let named = if kept {
            None
        } else {
            let file = format!("/Videos/{}/stream?static=true&PlaySessionId={play}", hex(app.work));
            s.send(Method::GET, &file, None, Some(&app.token)).await;
            Some(play.as_str())
        };
        for (path, at) in [("/Progress", 100_000), ("/Progress", 400_000), ("/Stopped", END), ("/Stopped", END)] {
            app.says(path, named, at).await;
        }
        assert_eq!(app.played().await, (2, 0), "{kept}, {then}");
    }
}

#[tokio::test]
async fn a_chapter_played_after_an_end_reached_with_no_session_is_another_viewing() {
    let s = server().await;
    let app = app(&s).await;
    let play = app.asks(0).await;
    app.says("/Progress", Some(&play), 400_000).await;
    app.goes_quiet().await;
    app.says("/Stopped", Some(&play), END).await;
    assert_eq!(app.played().await, (1, 0));
    let again = app.asks(300_000).await;
    app.says("/Progress", Some(&again), 310_000).await;
    app.says("/Stopped", Some(&again), END).await;
    assert_eq!(app.played().await, (2, 0));
}

#[tokio::test]
async fn a_file_read_once_more_after_its_play_stopped_isnt_another_viewing() {
    let s = server().await;
    let app = app(&s).await;
    let late = 1_450_000;
    let play = app.asks(0).await;
    app.says("/Progress", Some(&play), 400_000).await;
    app.says("/Stopped", Some(&play), late).await;
    let file = format!("/Videos/{}/stream?static=true&PlaySessionId={play}", hex(app.work));
    s.send(Method::GET, &file, None, Some(&app.token)).await;
    assert_eq!(s.playback.sessions(), 1);
    app.says("/Stopped", Some(&play), late).await;
    assert_eq!(app.played().await, (1, 0));
}

#[tokio::test]
async fn a_mark_answers_even_for_the_second_episode_of_a_double_file() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let fourth = work(&s.db, "episode", "The You You Are").await;
    let mark = format!("/UserPlayedItems/{}?datePlayed=20240504093015", hex(fourth));
    let answer = s.send(Method::POST, &mark, None, Some(&token)).await;
    assert_eq!(answer.status(), axum::http::StatusCode::OK);
    let data = s.get(&token, &format!("/UserItems/{}/UserData", hex(fourth))).await;
    assert_eq!(data["PlayCount"], 1);
    assert_eq!(data["LastPlayedDate"], "2024-05-04T09:30:15.0000000Z");
}

#[tokio::test]
async fn a_direct_show_update_leaves_the_episodes_alone() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let show = work(&s.db, "show", "Severance").await;
    let uri = format!("/UserItems/{}/UserData", hex(show));
    let patch = json!({"Played":true,"PlayCount":7,"LastPlayedDate":"2020-05-06"});
    let answer = s.send(Method::POST, &uri, Some(patch), Some(&token)).await;
    let data = crate::swiftfin::json(answer).await;
    assert_eq!(data["PlayCount"], 7);
    assert_eq!(data["Played"], false);
    assert_eq!(data["PlayedPercentage"], 0.0);
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let data = s.get(&token, &format!("/UserItems/{}/UserData", hex(first))).await;
    assert_eq!(data["Played"], false);
    assert_eq!(data["PlayCount"], 0);
    assert!(data["LastPlayedDate"].is_null());
}

#[tokio::test]
async fn apps_and_native_history_agree_at_both_playback_boundaries() {
    for named in [false, true] {
        let s = server().await;
        let app = app(&s).await;
        let profile = uuid::Uuid::parse_str(&app.user).unwrap();
        let play = if named { Some(app.asks(0).await) } else { None };
        let id = play.as_deref();
        app.says("", id, 0).await;
        // This episode lasts 25 minutes. At 22:30 it has reached 90%.
        for (path, ms, count, position) in [
            ("/Progress", 59_999, 0, None),
            ("/Progress", 60_000, 0, Some(60_000)),
            ("/Progress", 1_349_999, 0, Some(1_349_999)),
            ("/Stopped", 1_350_000, 1, None),
            ("/Stopped", 1_350_000, 1, None),
            ("/Progress", 120_000, 1, Some(120_000)),
            ("/Stopped", 1_350_000, 1, None),
        ] {
            app.says(path, id, ms).await;
            s.playback.tick().await;
            let data = s.catalog.people_data(profile, &[app.work]).await.unwrap();
            let native = &data[&app.work];
            assert_eq!(native.watched, count != 0);
            assert_eq!(native.times_watched, count);
            assert_eq!(native.resume.map(|r| r.position), position);
            assert_eq!(app.played().await, (count, position.unwrap_or(0)));
        }
    }
}
