//! A provider with one connection, a synthetic live output and in-memory TVs.
use super::*;
use axum::{
    Json, Router,
    body::Body,
    http::StatusCode,
    routing::{get, post, put},
};
use cast::airplay::player::fake::Receivers;
use transcoder_api::{LiveCreated, LivePlan, LiveState, LiveStatus, TranscoderInfo};

pub(in crate::remote) async fn serve(
    api: Api,
    context: Context,
    db: db::Db,
    connections: integrations::Connections,
    dir: &std::path::Path,
    barrier: Option<Arc<tokio::sync::Barrier>>,
) -> Api {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let playlist = crate::live_watch::PLAYLIST.replace("BASE", &base);
    let mut output = String::from("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:40\n");
    for n in 40..70 {
        output.push_str(&format!("#EXTINF:2,\ns{n}.ts\n"));
    }
    let ids = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/list.m3u", get(move || std::future::ready(playlist.clone())))
        .route("/live/secret-token/{feed}", get(crate::live_watch::feed))
        .route(
            "/v1/info",
            get(|| async {
                Json(TranscoderInfo {
                    name: "bosh-transcoder".into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                    api_version: transcoder_api::API_VERSION,
                    ..Default::default()
                })
            }),
        )
        .route(
            "/v1/live",
            post(move || {
                let n = ids.fetch_add(1, Ordering::SeqCst);
                let barrier = barrier.clone();
                async move {
                    if n == 1
                        && let Some(gate) = barrier
                    {
                        gate.wait().await;
                        gate.wait().await;
                    }
                    Json(LiveCreated { id: format!("live{n}") })
                }
            }),
        )
        .route(
            "/v1/live/{id}/input",
            put(|body: Body| async {
                let mut stream = body.into_data_stream();
                while let Some(Ok(_)) = stream.next().await {}
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/v1/live/{id}",
            get(|axum::extract::Path(id): axum::extract::Path<String>| async {
                Json(LiveStatus {
                    id,
                    state: LiveState::Running,
                    plan: Some(LivePlan { video: "copy".into(), audio: "copy".into(), ..Default::default() }),
                    ..Default::default()
                })
            })
            .delete(|| async { StatusCode::NO_CONTENT }),
        )
        .route("/v1/live/{id}/index.m3u8", get(move || std::future::ready(output.clone())));
    tokio::spawn(async move { axum::serve(listener, app).await });
    let url = url::Url::parse(&format!("{base}/")).unwrap();
    let transcoder = playback::Transcoder::connect(url, "a-token-long-enough-to-take").await.unwrap();
    let live = live::Live::with(context, db, connections, None, Vec::new());
    let tuning = live::tuning::Tuning::new(
        live.clone(),
        dir.join("cache/live"),
        Some(playback::Transcoders::fixed(transcoder)),
        Default::default(),
    );
    let connections = live.connections();
    let m3u = connections.registry().get("m3u").unwrap().clone();
    let settings = json!({"address":format!("{base}/list.m3u")});
    let info =
        connections.store().create(m3u.as_ref(), "IPTV", &[integrations::Role::LiveProvider], settings).await.unwrap();
    connections.open(info.id).await.unwrap();
    live.adopt().await.unwrap();
    live.refresh(info.id).await.unwrap();
    live.change_provider(info.id, live::ProviderChange { connection_limit: Some(1), ..Default::default() })
        .await
        .unwrap();
    api.with_live(live).with_tuning(tuning)
}

async fn rooms() -> (Server, Receivers, Value) {
    rooms_with(None).await
}

async fn rooms_with(barrier: Option<Arc<tokio::sync::Barrier>>) -> (Server, Receivers, Value) {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Channels(screens.clone(), barrier)).await;
    let (status, channels) = call(&s, "sam", "GET", "/api/v1/live/channels", None).await;
    assert_eq!(status, 200, "{channels}");
    let channel = channels["items"][0]["id"].clone();
    assert!(channel.is_string(), "{channels}");
    (s, screens, channel)
}

#[tokio::test]
async fn two_live_tvs_share_a_connection_and_start_at_the_same_media_time() {
    let (s, screens, channel) = rooms().await;
    let members = [cast::target_id("airplay:tv"), cast::target_id("airplay:den")];
    let (status, group) = call(&s, "sam", "POST", GROUPS, Some(json!({"name":"Rooms","members":members}))).await;
    assert_eq!(status, 201, "{group}");
    let body = json!({"members":members,"group":group["id"],"version":1,"channel":channel});
    let (status, session) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap();
    let _clock = airplay::pause();
    airplay::advance(&s, 55).await;
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["live"]["edge_ms"], 54000, "{list}");
    let at = list[0]["at_ms"].as_i64().unwrap();
    for (i, name) in ["tv", "den"].iter().enumerate() {
        let screen = screens.screen(name);
        assert_eq!(screen.loads, [54000], "{list}");
        assert_eq!(screen.live_sequences, [40]);
        assert_eq!(list[0]["members"][i]["status"], "in_sync", "{list}");
        assert!(screen.positions.iter().all(|(t, p)| (*p - 54000 - (*t - at).max(0)).abs() <= 10));
    }
    tokio::time::resume();
    drop(_clock);
    let sam = targets::Who { account: SAM.account, profile: SAM.profile };
    let alex = targets::Who { account: ALEX.account, profile: ALEX.profile };
    // Group members have no solo channel remote on a second browser.
    assert!(s.api.targets().find(&sam, members[0]).unwrap().state.channel.is_none());
    let other = json!({"members":members,"channel":channel});
    assert_eq!(call(&s, "alex", "POST", SESSIONS, Some(other)).await.0, 409);
    assert_eq!(screens.screen("tv").loads.len(), 1);
    s.api.targets().send(&alex, members[0], targets::Command::Stop).await.unwrap();
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 1);
    assert_eq!(list[0]["members"][0]["target"], json!(members[1]));
    assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
}

async fn live_pair() -> (Server, Receivers, std::sync::mpsc::Sender<()>) {
    let (s, screens, channel) = rooms().await;
    let members = [cast::target_id("airplay:tv"), cast::target_id("airplay:den")];
    let body = json!({"members":members,"channel":channel});
    let (status, session) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap();
    let clock = airplay::pause();
    airplay::advance(&s, 20).await;
    // Leave room for the experiment before the static playlist ends.
    assert_eq!(control(&s, "sam", id, json!({"action":"seek","position_ms":8000})).await, 204);
    airplay::advance(&s, 55).await;
    (s, screens, clock)
}

async fn learn_switch_cost(s: &Server, screens: &Receivers) {
    // First let both receivers measure the time they lose switching speeds.
    for name in ["tv", "den"] {
        screens.update(name, |t| {
            t.delays = [0, 0, 0, 65, 65];
            t.shift = -120;
        });
    }
    airplay::advance(s, 95).await;
    for name in ["tv", "den"] {
        assert!(screens.screen(name).rates.iter().any(|&(_, rate)| rate == 1050));
    }
}

async fn set_pair_offsets(s: &Server, screens: &Receivers, offsets: [i64; 2]) {
    let at = sessions(s, "sam").await[0]["at_ms"].as_i64().unwrap();
    for (name, gap) in ["tv", "den"].into_iter().zip(offsets) {
        screens.update(name, |t| {
            assert_eq!(t.rates.last().unwrap().1, 1000);
            let &(time, position) = t.positions.last().unwrap();
            t.shift = t.loads.last().unwrap() + time - at + gap - position;
        });
    }
}

#[tokio::test]
async fn close_live_tvs_avoid_costly_rate_changes_across_the_clock_tolerance() {
    let (s, screens, _clock) = live_pair().await;
    learn_switch_cost(&s, &screens).await;
    // The pair is only 2 ms apart. One TV has crossed 20 ms from the
    // clock, but switching speeds would leave it much further behind.
    set_pair_offsets(&s, &screens, [19, 21]).await;
    let rates = || ["tv", "den"].map(|name| screens.screen(name).rates);
    let before = rates();
    airplay::advance(&s, 40).await;
    assert_eq!(rates(), before);
    expect_pair_status(&s, "in_sync").await;

    // Let the readings expire without running either receiver. Returning
    // at the same offsets still requires three new seconds of evidence.
    s.clock.advance(Duration::from_millis(2100));
    expect_pair_status(&s, "waiting").await;
    airplay::advance(&s, 20).await;
    expect_pair_status(&s, "catching_up").await;
    airplay::advance(&s, 25).await;
    expect_pair_status(&s, "in_sync").await;

    // A real separation clears the shared status before the correction.
    screens.update("den", |t| t.shift = -80);
    airplay::advance(&s, 8).await;
    expect_pair_status(&s, "catching_up").await;
    assert_eq!(rates(), before);
    airplay::advance(&s, 12).await;
    assert_eq!(screens.screen("den").rates[before[1].len()].1, 1050);
}

#[tokio::test]
async fn live_pair_respects_the_clock_limit_even_when_the_tvs_stay_close() {
    let (s, screens, _clock) = live_pair().await;
    learn_switch_cost(&s, &screens).await;
    let before = screens.screen("den").rates;
    set_pair_offsets(&s, &screens, [80, 100]).await;
    airplay::advance(&s, 40).await;
    expect_pair_status(&s, "in_sync").await;
    assert_eq!(screens.screen("den").rates, before);

    // Cross the clock limit while keeping the pair only 1 ms apart.
    set_pair_offsets(&s, &screens, [100, 101]).await;
    airplay::advance(&s, 6).await;
    expect_pair_status(&s, "catching_up").await;
    assert!(screens.screen("den").rates.len() > before.len());
}

#[tokio::test]
async fn a_live_pair_still_corrects_during_the_first_three_seconds_after_a_seek() {
    let (s, screens, _clock) = live_pair().await;
    learn_switch_cost(&s, &screens).await;
    let session = &sessions(&s, "sam").await[0];
    let id = session["id"].as_str().unwrap();
    assert_eq!(control(&s, "sam", id, json!({"action":"seek","position_ms":18000})).await, 204);
    airplay::advance(&s, 15).await;
    let at = sessions(&s, "sam").await[0]["at_ms"].as_i64().unwrap();
    let before = screens.screen("den").rates.len();
    set_pair_offsets(&s, &screens, [19, 21]).await;
    airplay::advance(&s, 20).await;
    let (time, speed) = screens.screen("den").rates[before];
    assert!((at..at + 3000).contains(&time));
    assert_eq!(speed, 1050);
}

#[tokio::test]
async fn a_movie_keeps_both_tvs_on_the_clock() {
    let (s, screens, _) = rooms().await;
    let members = [cast::target_id("airplay:tv"), cast::target_id("airplay:den")];
    let body = json!({"members":members,"work":s.films[0],"start_ms":8000});
    let (status, session) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{session}");
    let _clock = airplay::pause();
    airplay::advance(&s, 55).await;
    learn_switch_cost(&s, &screens).await;
    let before = screens.screen("den").rates.len();
    set_pair_offsets(&s, &screens, [19, 21]).await;
    airplay::advance(&s, 20).await;
    expect_pair_status(&s, "catching_up").await;
    assert_eq!(screens.screen("den").rates[before].1, 1050);
}

async fn expect_pair_status(s: &Server, expected: &str) {
    let list = sessions(s, "sam").await;
    for i in 0..2 {
        assert_eq!(list[0]["members"][i]["status"], expected, "{list}");
    }
}

#[tokio::test]
async fn browsers_require_live_support_and_get_separate_private_streams() {
    let (s, _, channel) = rooms().await;
    let mut a = Player::announce(&s, "sam", 11, true).await;
    let mut b = Player::announce(&s, "sam", 12, true).await;
    let old = Player::open(&s, "sam", 13).await;
    let body = json!({"members":[a.id,old.id],"channel":channel});
    assert_ne!(call(&s, "sam", "POST", SESSIONS, Some(body)).await.0, 201);
    let body = json!({"members":[a.id,b.id],"channel":channel});
    let (status, session) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap();
    for p in [&mut a, &mut b] {
        p.expect("prepare").await;
        p.playback = p.plan["live"]["playback"].clone();
        assert!(p.playback.is_string());
        assert_eq!(p.plan["live"]["first"], 40);
        p.read("ready", 0, 54000).await;
    }
    // The measured cost of a rate switch can exceed the gap. Two
    // readings rounded to 10 ms on opposite sides still need a correction.
    a.until("mode", json!("play")).await;
    b.until("mode", json!("play")).await;
    let release = a.plan["at_ms"].as_i64().unwrap();
    s.clock.advance(Duration::from_millis(1000));
    for at in [1200, 1400, 1600] {
        s.clock.advance(Duration::from_millis(200));
        let expected = 54000 + at - release;
        a.sample("playing", at, expected - 10, 1000, 30).await;
        b.sample("playing", at, expected + 10, 1000, 24).await;
    }
    b.until("rate_per_mille", json!(970)).await;
    assert_eq!(a.plan["rate_per_mille"], 1000);
    let base = a.plan["live"]["stream"].as_str().unwrap();
    let load = format!("{base}g40-{}.m3u8", Uuid::from_u128(13));
    for wrong in ["stream.ts", "index.m3u8", "g14-stale.m3u8"] {
        assert_eq!(call(&s, "sam", "HEAD", &format!("{base}{wrong}"), None).await.0, 404);
    }
    assert_eq!(call(&s, "sam", "GET", &load, None).await.0, 200);
    assert_ne!(a.playback, b.playback);
    assert_ne!(a.plan["live"]["stream"], b.plan["live"]["stream"]);
    assert!(!session.to_string().contains("streams/"));
    assert_eq!(sessions(&s, "alex").await, json!([]));
    assert_eq!(control(&s, "alex", id, json!({"action":"pause"})).await, 404);
    s.clock.advance(Duration::from_millis(200));
    a.read("failed", 1800, 55000).await;
    a.until("mode", json!("unavailable")).await;
    assert!(a.plan["live"].is_null());
    assert_eq!(call(&s, "sam", "GET", &load, None).await.0, 404);
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 1);
    assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
    assert_eq!(call(&s, "sam", "GET", &load, None).await.0, 404);
}

#[tokio::test]
async fn mixed_live_play_observes_limits_and_access_and_seeks_on_the_shared_clock() {
    let (s, screens, channel) = rooms().await;
    let tv = cast::target_id("airplay:tv");
    let mut web = Player::announce(&s, "sam", 11, true).await;
    let start = json!({"members":[web.id,tv],"channel":channel});
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    limits.set(SAM.profile, limits::Limits { streams: 1, ..Default::default() }).await.unwrap();
    assert_ne!(call(&s, "sam", "POST", SESSIONS, Some(start.clone())).await.0, 201);
    assert!(screens.screen("tv").loads.is_empty());
    limits.set(SAM.profile, limits::Limits { streams: 2, ..Default::default() }).await.unwrap();
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    let id = group["id"].as_str().unwrap();
    web.expect("prepare").await;
    web.playback = web.plan["live"]["playback"].clone();
    web.read("ready", 0, 54000).await;
    let clock = airplay::pause();
    airplay::advance(&s, 20).await;
    web.expect("play").await;
    assert_eq!(control(&s, "sam", id, json!({"action":"resume"})).await, 204);
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    let at = web.plan["at_ms"].as_i64().unwrap();
    web.read("playing", 2000, 54000 + 2000 - at).await;
    assert_eq!(screens.screen("tv").live_sequences, [40]);
    assert_eq!(control(&s, "sam", id, json!({"action":"pause"})).await, 204);
    web.expect("pause").await;
    assert_eq!(control(&s, "sam", id, json!({"action":"seek","position_ms":8000})).await, 204);
    web.until("position_ms", json!(8000)).await;
    airplay::advance(&s, 10).await;
    assert_eq!(screens.screen("tv").loads.last(), Some(&8000));
    assert_eq!(control(&s, "sam", id, json!({"action":"live"})).await, 204);
    web.expect("prepare").await;
    assert_eq!(web.plan["position_ms"], 54000);
    tokio::time::resume();
    drop(clock);
    let no_tv = limits::Limits { live_tv: limits::LiveTv { watch: false, record: false }, ..Default::default() };
    limits.set(SAM.profile, no_tv).await.unwrap();
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(control(&s, "sam", id, json!({"action":"resume"})).await, 404);
    assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
}

#[tokio::test]
async fn rapid_changes_retire_old_playlists_even_when_the_sequence_repeats() {
    let (s, _, channel) = rooms().await;
    let mut a = Player::announce(&s, "sam", 11, true).await;
    let b = Player::announce(&s, "sam", 12, true).await;
    let start = json!({"members":[a.id,b.id],"channel":channel});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
    assert_eq!(status, 201, "{group}");
    let id = group["id"].as_str().unwrap();
    a.expect("prepare").await;
    let base = a.plan["live"]["stream"].as_str().unwrap();
    let load = format!("{base}g40-{}.m3u8", Uuid::from_u128(13));
    assert_eq!(call(&s, "sam", "GET", &load, None).await.0, 200);
    let next = || control(&s, "sam", id, json!({"action":"next"}));
    assert_eq!(tokio::join!(next(), next()), (204, 204));
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["work"], channel, "{list}");
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 2);
    assert_eq!(call(&s, "sam", "GET", &load, None).await.0, 404);
    assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
}

#[tokio::test]
async fn replacing_the_selected_viewers_counts_each_device_once_in_either_order() {
    let (s, _, channel) = rooms().await;
    let a = Player::announce(&s, "sam", 11, true).await;
    let b = Player::announce(&s, "sam", 12, true).await;
    let c = Player::announce(&s, "sam", 13, true).await;
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    limits.set(SAM.profile, limits::Limits { streams: 2, ..Default::default() }).await.unwrap();
    for members in [[&a.id, &b.id], [&b.id, &a.id], [&a.id, &b.id]] {
        let start = json!({"members":members,"channel":channel});
        let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
        assert_eq!(status, 201, "{group}");
        let start = json!({"members":[a.id,c.id],"channel":channel});
        let (status, _) = call(&s, "sam", "POST", SESSIONS, Some(start)).await;
        assert_eq!(status, 429);
        let active = sessions(&s, "sam").await;
        assert_eq!(active[0]["id"], group["id"]);
        assert_eq!(active[0]["members"].as_array().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn a_movie_still_playing_on_another_member_counts_against_a_live_start() {
    let (s, _, channel) = rooms().await;
    let mut players = Vec::new();
    for n in 11..14 {
        players.push(Player::announce(&s, "sam", n, true).await);
    }
    let ids: Vec<_> = players.iter().map(|p| p.id.clone()).collect();
    let body = json!({"members":ids,"work":s.films[0]});
    let (status, movie) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{movie}");
    for p in &mut players {
        p.load(&s).await;
    }
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    limits.set(SAM.profile, limits::Limits { streams: 2, ..Default::default() }).await.unwrap();
    // Every possible representative of the shared queue.
    for i in 0..3 {
        let body = json!({"members":[ids[i],ids[(i+1)%3]],"channel":channel});
        let (status, answer) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
        assert_eq!(status, 429, "{answer}");
    }
    assert_eq!(sessions(&s, "sam").await[0]["id"], movie["id"]);
    assert_eq!(control(&s, "sam", movie["id"].as_str().unwrap(), json!({"action":"stop"})).await, 204);
}

#[tokio::test]
async fn a_shared_tv_can_leave_before_readiness_or_during_a_channel_change() {
    for (changing, movie) in [(false, false), (true, false), (true, true)] {
        let gate = Arc::new(tokio::sync::Barrier::new(2));
        let (s, screens, channel) = rooms_with(Some(gate.clone())).await;
        let tv = cast::target_id("airplay:tv");
        let mut web = Player::announce(&s, "sam", 11, true).await;
        let body = json!({"members":[web.id,tv],"channel":channel});
        let (status, session) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
        assert_eq!(status, 201, "{session}");
        let id = session["id"].as_str().unwrap();
        web.expect("prepare").await;
        let clock = airplay::pause();
        airplay::advance(&s, 10).await;
        assert_eq!(screens.screen("tv").loads.len(), 1);
        tokio::time::resume();
        drop(clock);
        let alex = targets::Who { account: ALEX.account, profile: ALEX.profile };
        let stop = async {
            if changing {
                gate.wait().await;
            }
            if movie {
                let body = json!({"device":web.device,"work":s.films[0],"profile":crate::queue::browser()});
                let (status, title) = call(&s, "sam", "POST", "/api/v1/play", Some(body)).await;
                assert_eq!(status, 200, "{title}");
            }
            s.api.targets().send(&alex, tv, targets::Command::Stop).await.unwrap();
            if changing {
                gate.wait().await;
            }
        };
        if changing {
            let tune = control(&s, "sam", id, json!({"action":"next"}));
            let (status, ()) =
                tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(tune, stop) }).await.unwrap();
            if movie {
                assert_eq!(status, 409);
                let playback = &s.receiver.as_ref().unwrap().1;
                assert_eq!(playback.device_titles(SAM.profile, &[web.device]).len(), 1);
                assert_eq!(sessions(&s, "sam").await, json!([]));
                continue;
            }
            assert_eq!(status, 204);
        } else {
            stop.await;
        }
        let list = sessions(&s, "sam").await;
        assert_eq!(list[0]["members"].as_array().unwrap().len(), 1, "{list}");
        assert_eq!(list[0]["members"][0]["target"], web.id);
        assert_eq!(list[0]["work"] != channel, changing);
        assert_eq!(screens.screen("tv").loads.len(), 1);
        assert_eq!(control(&s, "sam", id, json!({"action":"stop"})).await, 204);
    }
}

#[tokio::test]
async fn a_browser_and_a_tv_with_the_same_tuner_id_cannot_replace_each_other() {
    let (s, screens, channel) = rooms().await;
    let tv = cast::target_id("airplay:tv");
    let mut a = Player::announce(&s, "sam", tv.as_u128(), true).await;
    let b = Player::announce(&s, "sam", 12, true).await;
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    limits.set(SAM.profile, limits::Limits { streams: 2, ..Default::default() }).await.unwrap();
    let body = json!({"members":[a.id,b.id],"channel":channel});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{group}");
    a.expect("prepare").await;
    let load = format!("{}g40-{}.m3u8", a.plan["live"]["stream"].as_str().unwrap(), Uuid::from_u128(55));
    // First a collision within the selection, then with the older viewer.
    for members in [json!([a.id, tv]), json!([b.id, tv]), json!([tv, b.id])] {
        let body = json!({"members":members,"channel":channel});
        let (status, answer) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
        assert_eq!(status, 409, "{answer}");
        let list = sessions(&s, "sam").await;
        assert_eq!(list[0]["id"], group["id"]);
        assert_eq!(list[0]["members"].as_array().unwrap().len(), 2);
        assert_eq!(call(&s, "sam", "GET", &load, None).await.0, 200);
        assert!(screens.screen("tv").loads.is_empty());
    }
    assert_eq!(control(&s, "sam", group["id"].as_str().unwrap(), json!({"action":"stop"})).await, 204);
}

#[tokio::test]
async fn a_tv_does_not_discount_a_browser_title_on_its_tuner_id() {
    let (s, screens, channel) = rooms().await;
    let tv = cast::target_id("airplay:tv");
    let a = Player::announce(&s, "sam", tv.as_u128(), true).await;
    let b = Player::announce(&s, "sam", 12, true).await;
    let limits = limits::ProfileLimits::new(Context::system(), s.db.clone());
    limits.set(SAM.profile, limits::Limits { streams: 2, ..Default::default() }).await.unwrap();
    let body = json!({"device":tv,"work":s.films[0],"profile":crate::queue::browser()});
    let (status, movie) = call(&s, "sam", "POST", "/api/v1/play", Some(body)).await;
    assert_eq!(status, 200, "{movie}");
    let playback = &s.receiver.as_ref().unwrap().1;
    for members in [json!([b.id, tv]), json!([tv, b.id])] {
        let body = json!({"members":members,"channel":channel});
        let (status, answer) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
        assert_eq!(status, 429, "{answer}");
        assert_eq!(json!(playback.device_titles(SAM.profile, &[tv])), json!([movie["session"]]));
        assert_eq!(sessions(&s, "sam").await, json!([]));
        assert!(screens.screen("tv").loads.is_empty());
    }
    // The browser that owns the title can still replace it at the cap.
    let body = json!({"members":[b.id,a.id],"channel":channel});
    let (status, group) = call(&s, "sam", "POST", SESSIONS, Some(body)).await;
    assert_eq!(status, 201, "{group}");
    assert!(playback.device_titles(SAM.profile, &[tv]).is_empty());
    assert_eq!(control(&s, "sam", group["id"].as_str().unwrap(), json!({"action":"stop"})).await, 204);
}
