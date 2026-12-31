//! Real session and cast paths up to the paired connection. The TV on
//! the other side of the in-memory connection reads the binary commands.

use super::*;
use cast::airplay::player::fake::Receivers;
use context::{Clock, SystemClock};
use targets::{Command, Who};

async fn rooms() -> (Server, Receivers, Uuid, Uuid) {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Screens(screens.clone())).await;
    (s, screens, cast::target_id("airplay:tv"), cast::target_id("airplay:den"))
}

async fn until(condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

/// Stops Tokio's clock until it's advanced. Left idle, a paused clock skips
/// ahead by itself, and the database answers on threads Tokio doesn't wait
/// for: a slow answer would meet the pool's time limit at once. It doesn't
/// skip while a blocking task runs, so one does until this is dropped.
#[must_use]
pub(super) fn pause() -> std::sync::mpsc::Sender<()> {
    let (held, dropped) = std::sync::mpsc::channel();
    tokio::task::spawn_blocking(move || dropped.recv());
    tokio::time::pause();
    held
}

/// Moves both clocks on, a tenth of a second a step. They wait for the
/// database's answers, which take no time by them however slow its threads.
pub(super) async fn advance(s: &Server, steps: usize) {
    for _ in 0..steps * 20 {
        let duration = Duration::from_millis(5);
        s.clock.advance(duration);
        tokio::time::advance(duration).await;
        let watchdog = SystemClock::new();
        loop {
            for _ in 0..6 {
                tokio::task::yield_now().await;
            }
            if !s.db.busy() {
                break;
            }
            assert!(watchdog.elapsed() < Duration::from_secs(30), "the database is still busy");
        }
    }
}

#[tokio::test]
async fn two_tvs_share_the_clock_queue_and_control_but_visitors_can_only_stop_their_tv() {
    let (s, screens, tv, den) = rooms().await;
    let save = json!({"name":"Rooms","members":[tv,den]});
    let (status, group) = call(&s, "sam", "POST", GROUPS, Some(save)).await;
    assert_eq!(status, 201, "{group}");
    assert_eq!(group["members"][0]["synchronized"], true);
    assert!(screens.screen("tv").rates.is_empty());
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000,"group":group["id"],"version":1});
    let (status, session) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap();
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 55).await;
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["members"][0]["status"], "in_sync", "{list} {:?}", screens.screen("tv").rates);
    assert_eq!(list[0]["members"][1]["status"], "in_sync");
    let at = list[0]["at_ms"].as_i64().unwrap();
    for name in ["tv", "den"] {
        let screen = screens.screen(name);
        assert_eq!(screen.loads, [90000]);
        assert!(screen.rates.last().is_some_and(|(t, r)| *r == 1000 && (*t - at).abs() <= 10), "{:?}", screen.rates);
        assert!(screen.positions.iter().all(|(t, p)| (*p - 90000 - (*t - at).max(0)).abs() <= 10));
    }
    // A temporary error in one room must never change the other TV's
    // speed or the anchor. Allow time for three seconds back at 1x.
    let original = screens.screen("den").rates;
    screens.update("tv", |s| s.shift = -125);
    advance(&s, 75).await;
    let recovered = screens.screen("tv");
    assert!(recovered.rates.iter().any(|(_, r)| *r == 1050), "{:?}", recovered.rates);
    assert_eq!(recovered.rates.last().unwrap().1, 1000);
    assert_eq!(screens.screen("den").rates, original);
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["at_ms"], at);
    assert_eq!(list[0]["members"][0]["status"], "in_sync", "{list} {:?}", recovered.rates);
    let who = Who { account: SAM.account, profile: SAM.profile };
    let other = Who { account: ALEX.account, profile: ALEX.profile };
    assert_eq!(sessions(&s, "alex").await, json!([]));
    assert_eq!(s.api.targets().session_of(&who, tv), Some(id.parse().unwrap()));
    assert_eq!(s.api.targets().session_of(&other, tv), None);
    let queue = format!("/api/v1/playback/{id}/queue");
    let add = json!({"works":[s.films[1]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &queue, Some(add)).await.0, 200);
    assert_eq!(call(&s, "alex", "GET", &queue, None).await.0, 404);
    assert!(s.api.targets().send(&other, tv, Command::Seek { position_ms: 0 }).await.is_err());
    s.api.targets().send(&who, tv, Command::Pause).await.unwrap();
    advance(&s, 6).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "pause");
    for name in ["tv", "den"] {
        assert_eq!(screens.screen(name).rates.last().unwrap().1, 0);
    }
    assert_eq!(control(&s, "sam", id, json!({"action":"seek","position_ms":18000})).await, 204);
    advance(&s, 6).await;
    s.api.targets().send(&who, den, Command::Resume).await.unwrap();
    advance(&s, 25).await;
    for name in ["tv", "den"] {
        assert_eq!(screens.screen(name).loads.last(), Some(&18000));
        assert_eq!(screens.screen(name).rates.last().unwrap().1, 1000);
    }
    s.api.targets().send(&other, tv, Command::Stop).await.unwrap();
    advance(&s, 2).await;
    assert_eq!(screens.screen("tv").stopped, 1);
    assert_eq!(screens.screen("den").stopped, 0);
    assert_eq!(sessions(&s, "sam").await[0]["members"][0]["target"], json!(den));
    assert_eq!(control(&s, "sam", id, json!({"action":"next"})).await, 204);
    tokio::time::resume();
    until(|| screens.screen("den").loads.last() == Some(&0)).await;
    assert_eq!(sessions(&s, "sam").await[0]["work"], json!(s.films[1]));
    s.api.targets().send(&who, den, Command::Stop).await.unwrap();
    until(|| screens.screen("den").stopped == 2).await;
    assert_eq!(sessions(&s, "sam").await, json!([]));
}

#[tokio::test]
async fn mixed_selection_rechecks_access_and_a_sleeping_member_catches_up_without_a_second_play() {
    let (s, screens, tv, den) = rooms().await;
    let mut web = Player::open(&s, "sam", 11).await;
    let start = json!({"members":[web.id,tv],"work":s.films[0],"start_ms":90000});
    for bad in ["airplay:unpaired", "airplay:old-key", "cast:cast", "airplay:receiver"] {
        let mut invalid = start.clone();
        invalid["members"] = json!([tv, cast::target_id(bad)]);
        assert_eq!(call(&s, "sam", "POST", SESSIONS, Some(invalid)).await.0, 422);
    }
    groups::home(&s.db, false).await;
    assert_eq!(call(&s, "sam", "POST", SESSIONS, Some(start.clone())).await.0, 422);
    groups::home(&s.db, true).await;
    assert!(screens.screen("tv").rates.is_empty());
    screens.update("tv", |s| s.sleeping = true);
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    let id = group["id"].as_str().unwrap();
    web.load(&s).await;
    web.read("ready", 0, 90000).await;
    until(|| !screens.screen("tv").loads.is_empty()).await;
    s.clock.advance(Duration::from_secs(10));
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    web.expect("play").await;
    assert_eq!(web.plan["at_ms"], 10800);
    assert!(!screens.screen("tv").rates.iter().any(|(_, rate)| *rate == 1000));
    let _clock = pause();
    advance(&s, 15).await;
    web.read("playing", 11500, 90700).await;
    screens.update("tv", |s| s.sleeping = false);
    advance(&s, 20).await;
    web.read("playing", 13500, 92700).await;
    let tv_play = screens.screen("tv");
    assert!(tv_play.loads.last().is_some_and(|p| *p > 90000), "{:?}", tv_play.loads);
    assert_eq!(tv_play.rates.last().unwrap().1, 1000);
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["at_ms"], 10800);
    assert_eq!(list[0]["members"][1]["confirmed"], true);
    tokio::time::resume();
    groups::home(&s.db, false).await;
    assert!(!sessions(&s, "sam").await.to_string().contains(&tv.to_string()));
    for retained in [tv, den] {
        let leave = json!({"action":"leave","target":web.id,"if_confirmed":retained});
        assert_eq!(control(&s, "sam", id, leave).await, 409);
    }
    assert_eq!(sessions(&s, "sam").await[0]["members"][0]["target"], web.id);
    assert_eq!(control(&s, "sam", id, json!({"action":"join","target":den})).await, 422);
    for action in [json!({"action":"pause"}), json!({"action":"leave","target":tv}), json!({"action":"stop"})] {
        assert_eq!(control(&s, "sam", id, action).await, 404);
    }
    assert_eq!(screens.screen("tv").stopped, 0);
    groups::home(&s.db, true).await;
    assert_eq!(control(&s, "sam", id, json!({"action":"leave","target":tv})).await, 204);
    until(|| screens.screen("tv").stopped == 1).await;
    screens.update("den", |s| s.reject_rates = true);
    assert_eq!(control(&s, "sam", id, json!({"action":"join","target":den})).await, 204);
    until(|| screens.screen("den").stopped == 1).await;
    assert!(screens.screen("den").loads.is_empty());
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 1);
    assert_eq!(control(&s, "sam", id, json!({"action":"join","target":tv})).await, 204);
    until(|| screens.screen("tv").loads.len() > tv_play.loads.len()).await;
    s.api.targets().send(&Who { account: SAM.account, profile: SAM.profile }, tv, Command::Stop).await.unwrap();
    web.expect("stop").await;
    assert_eq!(sessions(&s, "sam").await, json!([]));
}

#[tokio::test]
async fn a_late_tv_accounts_for_the_time_its_seek_takes_and_stays_on_the_original_clock() {
    let (s, screens, tv, den) = rooms().await;
    screens.update("tv", |t| {
        t.sleeping = true;
        t.seek_ms = 3000;
    });
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 120).await;
    let at = sessions(&s, "sam").await[0]["at_ms"].as_i64().unwrap();
    screens.update("tv", |t| t.sleeping = false);
    advance(&s, 120).await;
    let screen = screens.screen("tv");
    assert_eq!(screen.loads.len(), 3, "{:?}", screen.loads);
    let (time, position) = *screen.positions.last().unwrap();
    assert!((position - 90000 - (time - at)).abs() <= 10, "{time} {position} {at}");
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["at_ms"], at);
    assert_eq!(list[0]["members"][0]["status"], "in_sync", "{list}");
    assert_eq!(screens.screen("den").loads, [90000]);
}

#[tokio::test]
async fn a_refused_stream_retries_the_basic_profile_under_the_same_ticket() {
    let (s, screens, tv, den) = rooms().await;
    screens.update("tv", |t| t.refuse_once = true);
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| screens.screen("tv").loads.len() == 2 && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 55).await;
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["id"], group["id"]);
    assert_eq!(list[0]["members"][0]["status"], "in_sync", "{list}");
    assert_eq!(screens.screen("tv").stopped, 1);
    assert_eq!(screens.screen("tv").basic, [false, true]);
    tokio::time::resume();
    let id = group["id"].as_str().unwrap();
    let add = json!({"works":[s.films[1]],"at":"last"});
    assert_eq!(call(&s, "sam", "POST", &format!("/api/v1/playback/{id}/queue"), Some(add)).await.0, 200);
    assert_eq!(control(&s, "sam", id, json!({"action":"next"})).await, 204);
    until(|| screens.screen("tv").loads.len() == 3).await;
    assert_eq!(screens.screen("tv").basic, [false, true, true]);
}

#[tokio::test]
async fn an_unready_tv_reports_a_problem_before_the_silent_member_deadline() {
    let (s, screens, tv, den) = rooms().await;
    screens.update("tv", |t| t.sleeping = true);
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 320).await;
    let who = Who { account: SAM.account, profile: SAM.profile };
    assert_eq!(screens.screen("tv").stopped, 1);
    assert!(s.api.targets().find(&who, tv).unwrap().state.problem.is_some());
    assert_eq!(sessions(&s, "sam").await[0]["members"][0]["target"], json!(den));
}

#[tokio::test]
async fn a_shared_stop_during_handoff_stops_the_tv_in_both_plans_but_neither_peer() {
    let (s, screens, tv, den) = rooms().await;
    let web = Player::open(&s, "sam", 73).await;
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 30).await;
    screens.update("tv", |t| t.shift = -125);
    advance(&s, 10).await;
    assert_eq!(screens.screen("tv").rates.last().unwrap().1, 1050);
    tokio::time::resume();
    let who = Who { account: SAM.account, profile: SAM.profile };
    let other = Who { account: ALEX.account, profile: ALEX.profile };
    let start = json!({"members":[tv,web.id],"work":s.films[1],"start_ms":12000});
    let (status, next) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{next}");
    until(|| screens.screen("tv").loads.len() == 2).await;
    assert_eq!(s.api.targets().session_of(&who, tv), Some(group["id"].as_str().unwrap().parse().unwrap()));
    // The browser withholds Ready for the new selection. The TV's
    // previous stream must finish correcting while it still plays.
    let _clock = pause();
    advance(&s, 40).await;
    tokio::time::resume();
    assert_eq!(screens.screen("tv").rates.last().unwrap().1, 1000);
    let before = screens.screen("tv").rates.len();
    s.api.targets().send(&who, tv, Command::Pause).await.unwrap();
    let _clock = pause();
    advance(&s, 6).await;
    tokio::time::resume();
    assert!(screens.screen("tv").rates[before..].iter().any(|(_, speed)| *speed == 0));
    assert_eq!(screens.screen("den").rates.last().unwrap().1, 0);
    s.api.targets().send(&other, tv, Command::Stop).await.unwrap();
    until(|| screens.screen("tv").stopped == 2).await;
    assert_eq!(screens.screen("den").stopped, 0);
    let list = sessions(&s, "sam").await;
    assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
    assert!(!list.to_string().contains(&tv.to_string()));
    assert_eq!(s.api.targets().session_of(&who, tv), None);
}

#[tokio::test]
async fn a_tv_that_ignores_play_does_not_keep_restarting_its_peer() {
    let (s, screens, tv, den) = rooms().await;
    screens.update("tv", |t| t.ignore_play = true);
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 50).await;
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 2);
    assert_eq!(screens.screen("tv").stopped, 0);
    advance(&s, 115).await;
    assert_eq!(screens.screen("tv").stopped, 1);
    // Membership changed. The remaining player must demonstrate
    // three fresh seconds at normal speed before it is in sync.
    advance(&s, 40).await;
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["members"], json!([{"target":den,"status":"in_sync","confirmed":true}]));
    let screen = screens.screen("den");
    assert_eq!(screen.rates.iter().filter(|(_, rate)| *rate == 1000).count(), 1);
    assert!(screen.positions.last().unwrap().1 > 104000);
}

#[tokio::test]
async fn a_paused_tv_join_only_confirms_when_that_session_owns_the_screen() {
    let (s, screens, tv, den) = rooms().await;
    let mut web = Player::open(&s, "sam", 71).await;
    let start = json!({"members":[tv,web.id],"work":s.films[0]});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    web.load(&s).await;
    web.read("ready", 0, 0).await;
    until(|| !screens.screen("tv").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 30).await;
    assert_eq!(sessions(&s, "sam").await[0]["members"][0]["confirmed"], true);
    tokio::time::resume();

    let (a, _b, id) = pair(&s, "alex").await;
    assert_eq!(control(&s, "alex", &id, json!({"action":"pause"})).await, 204);
    for target in [tv, den] {
        assert_eq!(control(&s, "alex", &id, json!({"action":"join","target":target})).await, 204);
    }
    until(|| screens.screen("tv").loads.len() == 2 && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 30).await;
    let list = sessions(&s, "alex").await;
    assert_eq!(list[0]["members"][2]["confirmed"], false);
    assert_eq!(list[0]["members"][3]["confirmed"], true);
    let leave = |target| json!({"action":"leave","target":a.id,"if_confirmed":target});
    assert_eq!(control(&s, "alex", &id, leave(tv)).await, 409);
    assert_eq!(sessions(&s, "alex").await, list);
    assert_eq!(control(&s, "alex", &id, leave(den)).await, 204);
    assert_eq!(sessions(&s, "sam").await[0]["members"][0]["confirmed"], true);
}

#[tokio::test]
async fn a_paused_tv_behind_another_cast_cannot_keep_the_original_players_queue() {
    let (s, screens, tv, den) = rooms().await;
    let start = json!({"members":[tv,den],"work":s.films[0]});
    let (status, group) = call(&s, "alex", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 30).await;
    assert_eq!(sessions(&s, "alex").await[0]["members"][0]["confirmed"], true);
    tokio::time::resume();

    let (mut a, mut b, id) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 3000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 4000, 90200).await;
    b.read("playing", 4000, 90200).await;
    add_next(&s, &id).await;
    let expected = up_next(&s, &id).await;
    assert_eq!(control(&s, "sam", &id, json!({"action":"pause"})).await, 204);
    assert_eq!(control(&s, "sam", &id, json!({"action":"join","target":tv})).await, 204);
    until(|| screens.screen("tv").loads.len() == 2).await;
    let _clock = pause();
    advance(&s, 30).await;
    assert_eq!(sessions(&s, "sam").await[0]["members"][2]["confirmed"], false);
    tokio::time::resume();

    let next = select_pair(&s, &mut a, &mut b, s.films[1]).await;
    ready(&mut a, &mut b, 7000).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 8000, 200).await;
    b.read("playing", 8000, 200).await;
    assert_eq!(up_next(&s, &next).await, expected);
}

#[tokio::test]
async fn stopping_a_pending_cast_leaves_another_profiles_play_on_screen() {
    let (s, screens, tv, den) = rooms().await;
    let web = Player::open(&s, "alex", 71).await;
    let start = json!({"members":[tv,den],"work":s.films[0],"start_ms":90000});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 30).await;
    tokio::time::resume();
    let pending = json!({"members":[tv,web.id],"work":s.films[0],"start_ms":12000});
    let (status, next) = call(&s, "alex", "POST", SESSIONS, Some(pending)).await;
    assert_eq!(status, 201, "{next}");
    until(|| screens.screen("tv").loads.len() == 2).await;
    let other = Who { account: ALEX.account, profile: ALEX.profile };
    s.api.targets().send(&other, tv, Command::Stop).await.unwrap();
    until(|| screens.screen("tv").stopped == 1).await;
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 2);
    assert_eq!(sessions(&s, "alex").await[0]["members"][0]["target"], web.id);
    assert!(!sessions(&s, "alex").await.to_string().contains(&tv.to_string()));
}

#[tokio::test]
async fn a_browser_catching_up_does_not_hold_the_tv_waiting_for_its_replacement() {
    let (s, screens, tv, den) = rooms().await;
    let mut web = Player::open(&s, "sam", 75).await;
    let start = json!({"members":[tv,web.id],"work":s.films[0],"start_ms":90000});
    let (status, first) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{first}");
    web.load(&s).await;
    until(|| !screens.screen("tv").loads.is_empty()).await;
    let _clock = pause();
    advance(&s, 120).await;
    tokio::time::resume();
    assert_eq!(screens.screen("tv").rates.last().unwrap().1, 1000);
    screens.update("den", |d| d.sleeping = true);
    let start = json!({"members":[tv,den],"work":s.films[1],"start_ms":12000});
    let (status, second) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{second}");
    until(|| screens.screen("tv").loads.len() == 2).await;
    web.read("ready", 12000, 90000).await;
    web.until("mode", json!("play")).await;
    s.clock.advance(Duration::from_millis(100));
    web.read("buffering", 12100, 90000).await;
    web.until("mode", json!("prepare")).await;
    let list = sessions(&s, "sam").await;
    let original = list.as_array().unwrap().iter().find(|g| g["id"] == first["id"]).unwrap();
    assert_eq!(original["mode"], "play", "{list}");
}

/// Repeatable, silent timing trial. Read the simulated screens directly,
/// including the time each rate command leaves the picture motionless.
#[tokio::test]
#[ignore = "timing experiment on the manual clock"]
async fn measure_room_spread() {
    // Keep the original one-second browser as a control. A third pass
    // uses the new browser's faster reports but no learned release lead.
    for (mixed, burst) in [(false, false), (true, false), (true, true)] {
        let (s, screens, tv, den) = rooms().await;
        screens.update("tv", |s| s.delays = [260, 67, 270, 83, 75]);
        screens.update("den", |s| s.delays = [120, 42, 90, 0, 0]);
        for run in 0..2 {
            let mut members = json!([tv, den]);
            let mut browser = if mixed {
                let web = Player::open(&s, "sam", 11 + run).await;
                members.as_array_mut().unwrap().push(json!(web.id));
                Some(web)
            } else {
                None
            };
            let start = json!({"members":members,"work":s.films[0],"start_ms":90000});
            let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
            assert_eq!(status, 201, "{group}");
            let id = group["id"].as_str().unwrap();
            if let Some(web) = &mut browser {
                web.load(&s).await;
                web.read("ready", context::ms(s.clock.elapsed()), 90000).await;
            }
            until(|| !screens.screen("tv").loads.is_empty() && !screens.screen("den").loads.is_empty()).await;
            let clock = pause();
            for (action, position) in [("start", 90000), ("resume", 0), ("seek", 180000), ("seek", 48000)] {
                if action == "resume" {
                    assert_eq!(control(&s, "sam", id, json!({"action":"pause"})).await, 204);
                    advance(&s, 10).await;
                    assert_eq!(control(&s, "sam", id, json!({"action":"resume"})).await, 204);
                } else if action == "seek" {
                    assert_eq!(control(&s, "sam", id, json!({"action":"seek","position_ms":position})).await, 204);
                }
                if action != "start"
                    && let Some(web) = &mut browser
                {
                    web.expect("prepare").await;
                    web.read("ready", context::ms(s.clock.elapsed()), web.plan["position_ms"].as_i64().unwrap()).await;
                }
                let mut gaps = Vec::new();
                let mut web_position = 0;
                let mut web_rate = 1000;
                let mut rates = 0;
                for tick in 1..=400 {
                    advance(&s, 1).await;
                    let now = context::ms(s.clock.elapsed());
                    if tick == 5
                        && let Some(web) = &mut browser
                    {
                        web.until("mode", json!("play")).await;
                    }
                    let mut positions = vec![];
                    if let Some(web) = &mut browser {
                        if tick < 5 {
                            continue;
                        }
                        let release = web.plan["at_ms"].as_i64().unwrap();
                        if now < release {
                            continue;
                        }
                        if web_position == 0 {
                            web_position = (web.plan["position_ms"].as_i64().unwrap() + now - release - 35) * 1000;
                        } else {
                            web_position += web_rate * 100;
                        }
                        // Release needn't fall exactly on a 100 ms tick.
                        let elapsed = (now - release) / 100;
                        let extra = burst && (elapsed == 3 || elapsed == 5 || (web_rate != 1000 && elapsed % 2 == 1));
                        if tick % 10 == 0 || extra {
                            web.read_at_rate("playing", now, web_position / 1000, web_rate).await;
                            let next = web.plan["rate_per_mille"].as_i64().unwrap();
                            rates += i32::from(next != web_rate);
                            web_rate = next;
                        }
                        positions.push(web_position / 1000);
                    }
                    for name in ["tv", "den"] {
                        screens.update(name, |screen| {
                            let (at, pos, rate) = screen.motion;
                            if rate > 0 {
                                positions.push((pos + (now - at).max(0) * rate) / 1000);
                            }
                        });
                    }
                    if positions.len() == if mixed { 3 } else { 2 } {
                        gaps.push((tick, positions.iter().max().unwrap() - positions.iter().min().unwrap()));
                    }
                }
                let recovery = gaps
                    .windows(11)
                    .find(|w| w[10].0 - w[0].0 == 10 && w.iter().all(|(_, gap)| *gap <= 20))
                    .map(|w| w[0].0);
                let first = gaps[0].0;
                gaps.sort_by_key(|(_, gap)| *gap);
                println!(
                    "mixed={mixed} burst={burst} session={run} {action} first={first} recovery={recovery:?} samples={} outside={} median={} p95={} max={} web_changes={rates}",
                    gaps.len(),
                    gaps.iter().filter(|(_, g)| *g > 20).count(),
                    gaps[gaps.len() / 2].1,
                    gaps[gaps.len() * 95 / 100].1,
                    gaps.last().unwrap().1
                );
            }
            assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
            advance(&s, 2).await;
            drop(clock);
            tokio::time::resume();
            for name in ["tv", "den"] {
                screens.update(name, |screen| {
                    println!("{name} {:?}", screen.rates);
                    screen.rates.clear();
                    screen.loads.clear();
                });
            }
        }
    }
}
