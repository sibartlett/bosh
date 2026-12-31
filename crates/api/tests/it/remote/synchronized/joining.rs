//! Independent protocol connections joining ordinary and grouped playback.
use super::*;
use cast::airplay::player::fake::Receivers;
use context::{Clock, SystemClock};
use targets::joining::{Connection, Current, Error, Membership};
use targets::{Command, SyncMode, SyncReading, SyncState};
use tokio::sync::watch;

async fn caller(s: &Server, device: u128, name: &str, viewer: Viewer) -> (Connection, watch::Receiver<()>) {
    let sign_in = device_of(name);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO sessions (id,token_hash,account_id,profile_id,created,last_used) VALUES (?1,?1,?2,?3,0,0)")
        .bind(sign_in).bind(viewer.account).bind(viewer.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (changed, watch) = watch::channel(());
    (
        Connection {
            who: targets::Who { account: viewer.account, profile: viewer.profile },
            sign_in,
            device: Uuid::from_u128(device),
            extra_prepare_ms: 0,
            resume_ms: 0,
            changed,
        },
        watch,
    )
}

async fn open(s: &Server, name: &str, tab: u128) -> Socket {
    let mut socket = connect(s, name).await;
    say(
        &mut socket,
        json!({"type":"hello","device":Uuid::from_u128(11),"tab":Uuid::from_u128(tab),
        "name":"Window","can":["play","pause","stop","seek"],"synchronized":true,"attachment":true}),
    )
    .await;
    next_of(&mut socket, "announced").await;
    socket
}

async fn ordinary(s: &Server) -> (Socket, Value) {
    play_here(s, open(s, "sam", 31).await).await
}

async fn play_here(s: &Server, mut socket: Socket) -> (Socket, Value) {
    let body = json!({"device":Uuid::from_u128(11),"tab":Uuid::from_u128(31),"profile":crate::queue::browser(),"work":s.films[0],"start_ms":90000});
    let (status, play) = call(s, "sam", "POST", "/api/v1/play", Some(body)).await;
    assert_eq!(status, 200, "{play}");
    let report = format!("/api/v1/playback/{}/report", play["session"].as_str().unwrap());
    assert_eq!(call(s, "sam", "POST", &report, Some(json!({"state":"playing","position_ms":90000}))).await.0, 200);
    say(&mut socket, json!({"type":"state","state":{"playing":"playing","work":s.films[0],"position_ms":90000}})).await;
    loop {
        let msg = next_of(&mut socket, "target").await;
        if msg["target"]["state"]["work"] == json!(s.films[0]) {
            break;
        }
    }
    (socket, play)
}

async fn sample(socket: &mut Socket, at: i64) {
    sample_position(socket, at, 90000 + at).await;
}

async fn sample_position(socket: &mut Socket, at: i64, position: i64) {
    let mut query = next_of(socket, "sample").await;
    query["position_ms"] = json!(position);
    query["at_ms"] = json!(at);
    say(socket, query).await;
}

async fn plan(socket: &mut Socket) -> Value {
    next_of(socket, "sync").await["plan"].clone()
}

async fn load(s: &Server, c: &Connection, p: &Current) -> Uuid {
    let body =
        json!({"device":c.device,"profile":crate::queue::browser(),"work":p.plan.work,"sync_ticket":p.plan.ticket});
    let (status, play) = call(s, "sam-too", "POST", "/api/v1/play", Some(body)).await;
    assert_eq!(status, 200, "{play}");
    play["session"].as_str().unwrap().parse().unwrap()
}

fn reading(p: &Current, id: Uuid, state: SyncState, at: i64) -> SyncReading {
    SyncReading {
        session: p.plan.session,
        ticket: p.plan.ticket.unwrap(),
        revision: p.plan.revision,
        playback: Some(id),
        state,
        at_ms: at,
        position_ms: p.plan.position_ms,
        rate_per_mille: Some(1000),
        delay_ms: None,
    }
}

async fn attach(s: &Server, socket: &mut Socket, c: &Connection) -> (Membership, Value) {
    let api = s.api.joining();
    let offer = api.list(c).await.unwrap().remove(0);
    let (joined, ()) = tokio::join!(api.join(c, offer.id), sample(socket, 0));
    (joined.unwrap(), plan(socket).await)
}

#[tokio::test]
async fn extra_preparation_does_not_move_the_first_frame_to_the_end() {
    // The source is 600 seconds long. Keep the normal one-second
    // projection if the extra time would skip its last frames.
    for (position, expected) in [(598_749, 599_999), (598_750, 599_750), (599_100, 600_000)] {
        let s = setup().await;
        let (mut socket, _) = ordinary(&s).await;
        let (mut c, _rx) = caller(&s, 21, "sam-too", SAM).await;
        c.extra_prepare_ms = 250;
        let api = s.api.joining();
        let offer = api.list(&c).await.unwrap().remove(0);
        let (joined, ()) = tokio::join!(api.join(&c, offer.id), sample_position(&mut socket, 0, position));
        let current = api.current(&c, joined.unwrap()).await.unwrap();
        assert_eq!(current.plan.position_ms, expected);
    }
}

#[tokio::test]
async fn concurrent_joins_share_one_queue_and_return_the_active_stream() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let old = play["session"].as_str().unwrap();
    add_next(&s, old).await;
    let before = up_next(&s, old).await;
    let api = s.api.joining();
    let (a, _a) = caller(&s, 21, "sam-too", SAM).await;
    let (mut b, _b) = caller(&s, 22, "sam-too", SAM).await;
    b.extra_prepare_ms = 250;
    let (child, _child) = caller(&s, 23, "child", SAMS_CHILD).await;
    assert!(api.list(&child).await.unwrap().is_empty());
    let mut own = a.clone();
    own.device = Uuid::from_u128(11);
    assert!(api.list(&own).await.unwrap().is_empty());
    let offer = api.list(&a).await.unwrap().remove(0);
    assert_eq!(offer.name, "Window");
    assert_eq!(sessions(&s, "sam").await, json!([]));
    let (one, two, ()) = tokio::join!(api.join(&a, offer.id), api.join(&b, offer.id), sample(&mut socket, 0));
    let (one, two) = (one.unwrap(), two.unwrap());
    let original = plan(&mut socket).await;
    assert_eq!(original["attached"], play["session"]);
    assert_eq!(original["mode"], "play");
    assert_eq!(api.join(&a, offer.id).await.unwrap(), one);
    assert!(api.current(&b, one).await.is_err());
    let (other, _other) = caller(&s, 21, "sam-too", SAM).await;
    assert!(api.current(&other, one).await.is_err());
    assert!(api.join(&other, offer.id).await.is_err());
    let p = api.current(&a, one).await.unwrap();
    assert_eq!(p.plan.mode, SyncMode::Prepare);
    assert_eq!(p.plan.position_ms, 91000);
    let second = api.current(&b, two).await.unwrap();
    assert_eq!(second.plan.position_ms, 91250);
    assert_eq!(p.plan.session, second.plan.session);
    let list = sessions(&s, "sam").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 3);
    assert_eq!(up_next(&s, &p.plan.session.to_string()).await, before);
    assert!(api.control(&a, one, p.entry, Command::Pause).await.is_err());
    let id = load(&s, &a, &p).await;
    api.report(&a, one, reading(&p, id, SyncState::Ready, 0)).await.unwrap();
    let scheduled = api.current(&a, one).await.unwrap();
    assert_eq!(scheduled.plan.at_ms, 500);
    assert!(api.report(&a, one, reading(&p, id, SyncState::Playing, 0)).await.is_err());
    s.clock.advance(Duration::from_millis(500));
    api.report(&a, one, reading(&scheduled, id, SyncState::Playing, 500)).await.unwrap();
    api.control(&a, one, p.entry, Command::Pause).await.unwrap();
    assert_eq!(api.current(&b, two).await.unwrap().plan.mode, SyncMode::Pause);
    let paused = api.current(&b, two).await.unwrap();
    let second = load(&s, &b, &paused).await;
    api.report(&b, two, reading(&paused, second, SyncState::Ready, 500)).await.unwrap();
    assert!(api.current(&b, two).await.unwrap().confirmed);
    api.leave(&b, two);
    api.control(&a, one, p.entry, Command::Seek { position_ms: 43000 }).await.unwrap();
    api.leave(&a, one);
    assert!(api.current(&a, one).await.is_err());
    assert_eq!(sessions(&s, "sam").await, json!([]));
    let released = loop {
        let p = plan(&mut socket).await;
        if p["release"] == true {
            break p;
        }
    };
    assert_eq!(released["ticket"], original["ticket"]);
    assert_eq!(released["mode"], "pause");
    assert_eq!(released["position_ms"], 43000);
    assert_eq!(up_next(&s, old).await, before);
    assert_eq!(call(&s, "sam", "GET", play["url"].as_str().unwrap(), None).await.0, 200);
    assert_eq!(report_status(&s, &json!(id)).await, 410);
    assert_eq!(report_status(&s, &play["session"]).await, 200);
    assert_eq!(api.list(&a).await.unwrap()[0].id, offer.id);
    let (again, ()) = tokio::join!(api.join(&a, offer.id), sample(&mut socket, 500));
    assert_ne!(again.unwrap(), one);
    assert!(api.report(&a, one, reading(&scheduled, id, SyncState::Playing, 500)).await.is_err());
}

#[tokio::test]
async fn a_missed_start_or_a_failed_load_releases_only_the_newcomer() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, _) = attach(&s, &mut socket, &c).await;
    let p = api.current(&c, m).await.unwrap();
    let id = load(&s, &c, &p).await;
    api.report(&c, m, reading(&p, id, SyncState::Failed, 0)).await.unwrap();
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(plan(&mut socket).await["release"], true);
    let (m, _) = attach(&s, &mut socket, &c).await;
    s.clock.advance(Duration::from_secs(10));
    assert!(api.current(&c, m).await.is_err());
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(report_status(&s, &play["session"]).await, 200);
}

#[tokio::test]
async fn an_existing_session_keeps_its_original_plan_and_retires_the_offer_on_next() {
    let s = setup().await;
    let (mut a, mut b, id) = pair(&s, "sam").await;
    let api = s.api.joining();
    let (c, rx) = caller(&s, 21, "sam-too", SAM).await;
    assert!(api.list(&c).await.unwrap().is_empty());
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    add_next(&s, &id).await;
    let offered = api.list(&c).await.unwrap().remove(0);
    let m = api.join(&c, offered.id).await.unwrap();
    let p = api.current(&c, m).await.unwrap();
    assert_eq!(p.plan.session.to_string(), id);
    assert_eq!(sessions(&s, "sam").await[0]["at_ms"], 800);
    let media = load(&s, &c, &p).await;
    api.report(&c, m, reading(&p, media, SyncState::Ready, 1000)).await.unwrap();
    let p = api.current(&c, m).await.unwrap();
    s.clock.advance(Duration::from_millis(500));
    api.report(&c, m, reading(&p, media, SyncState::Playing, 1500)).await.unwrap();
    api.control(&c, m, p.entry, Command::Next).await.unwrap();
    let next = api.current(&c, m).await.unwrap();
    assert_ne!(next.entry, p.entry);
    assert_eq!(api.join(&c, offered.id).await, Err(Error::Changed));
    assert_ne!(next.plan.ticket, p.plan.ticket);
    assert_eq!(next.plan.work, Some(s.films[2]));
    assert!(api.control(&c, m, p.entry, Command::Next).await.is_err());
    let (d, _other) = caller(&s, 22, "sam-too", SAM).await;
    assert_eq!(api.join(&d, offered.id).await, Err(Error::NotFound));
    drop(rx);
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_ordinary_airplay_item_needs_no_second_load_or_preflight() {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Screens(screens.clone())).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let tv = cast::target_id("airplay:tv");
    let (play, offer) = cast_offer(&s, &c, tv).await;
    let _clock = airplay::pause();
    // The ordinary five-second status request falls inside the sample.
    airplay::advance(&s, 48).await;
    let before = screens.screen("tv").positions.len();
    let m = sample_cast(&s, &screens, api.join(&c, offer)).await.unwrap();
    let screen = screens.screen("tv");
    assert!(screen.positions[before].0 < 5000 && screen.positions[before + 2].0 > 5000);
    assert_eq!(screen.loads, [90000]);
    assert_eq!(screen.rates.len(), 1);
    let current = api.current(&c, m).await.unwrap();
    let id = current.plan.session;
    assert_eq!(s.api.targets().session_of(&c.who, tv), Some(id));
    assert_eq!(control(&s, "sam", &id.to_string(), json!({"action":"pause"})).await, 204);
    airplay::advance(&s, 8).await;
    api.leave(&c, m);
    airplay::advance(&s, 5).await;
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(screens.screen("tv").rates.last().unwrap().1, 0);
    assert_eq!(screens.screen("tv").stopped, 0);
    assert_eq!(screens.screen("tv").loads, [90000]);
    assert_eq!(s.api.targets().session_of(&c.who, tv), Some(play["session"].as_str().unwrap().parse().unwrap()));
}

async fn confirm(s: &Server, c: &Connection, m: Membership) -> (Current, Uuid) {
    let api = s.api.joining();
    let p = api.current(c, m).await.unwrap();
    let id = load(s, c, &p).await;
    api.report(c, m, reading(&p, id, SyncState::Ready, 0)).await.unwrap();
    let p = api.current(c, m).await.unwrap();
    assert!(api.report(c, m, reading(&p, id, SyncState::Playing, 0)).await.is_err());
    s.clock.advance(Duration::from_millis(500));
    let mut wrong = reading(&p, id, SyncState::Playing, 500);
    wrong.position_ms += 101;
    assert!(api.report(c, m, wrong).await.is_err());
    api.report(c, m, reading(&p, id, SyncState::Playing, 500)).await.unwrap();
    (p, id)
}

async fn returning(s: &Server, tab: u128, original: &Value) -> Socket {
    let mut socket = open(s, "sam", tab).await;
    say(
        &mut socket,
        json!({"type":"reconnect","ticket":original["ticket"],"playback":original["attached"],"work":original["work"]}),
    )
    .await;
    socket
}

#[tokio::test]
async fn only_the_same_tab_can_recover_its_clock_or_receive_a_release() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, original) = attach(&s, &mut socket, &c).await;
    confirm(&s, &c, m).await;
    socket.close(None).await.unwrap();
    drop(socket);
    let mut other = returning(&s, 32, &original).await;
    assert_eq!(next_of(&mut other, "detached").await["playback"], play["session"]);
    let mut reconnect = returning(&s, 31, &original).await;
    let back = plan(&mut reconnect).await;
    assert_eq!(back["ticket"], original["ticket"]);
    assert_eq!(back["attached"], play["session"]);
    assert_eq!(back["position_ms"], 90500);
    assert!(api.current(&c, m).await.unwrap().confirmed);
    reconnect.close(None).await.unwrap();
    drop(reconnect);
    api.leave(&c, m);
    let mut back = returning(&s, 31, &original).await;
    assert_eq!(plan(&mut back).await["release"], true);
    assert_eq!(report_status(&s, &play["session"]).await, 200);
}

#[tokio::test]
async fn an_interruption_before_confirmation_cancels_the_join_and_restores_the_queue() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let old = play["session"].as_str().unwrap();
    add_next(&s, old).await;
    let before = up_next(&s, old).await;
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, original) = attach(&s, &mut socket, &c).await;
    socket.close(None).await.unwrap();
    drop(socket);
    tokio::time::timeout(Duration::from_secs(3), async {
        while s.api.joining().current(&c, m).await.is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(up_next(&s, old).await, before);
    let mut socket = returning(&s, 31, &original).await;
    assert_eq!(plan(&mut socket).await["release"], true);
    assert_eq!(report_status(&s, &play["session"]).await, 200);
}

#[tokio::test]
async fn a_confirmed_peer_keeps_the_queue_and_one_progress_writer_after_expiry() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let old = play["session"].as_str().unwrap();
    add_next(&s, old).await;
    let before = up_next(&s, old).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, original) = attach(&s, &mut socket, &c).await;
    let (p, id) = confirm(&s, &c, m).await;
    socket.close(None).await.unwrap();
    drop(socket);
    let (second, _other) = caller(&s, 22, "sam-too", SAM).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while !api.list(&second).await.unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    s.clock.advance(Duration::from_secs(10));
    let current = api.current(&c, m).await.unwrap();
    assert_eq!(current.plan.session, p.plan.session);
    let mut r = reading(&current, id, SyncState::Playing, 10500);
    r.position_ms = 100500;
    api.report(&c, m, r).await.unwrap();
    assert_eq!(up_next(&s, &p.plan.session.to_string()).await, before);
    let mut socket = returning(&s, 31, &original).await;
    assert_eq!(next_of(&mut socket, "detached").await["playback"], play["session"]);
    assert_eq!(report_status(&s, &play["session"]).await, 410);
    api.leave(&c, m);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let rows: Vec<i64> =
                sqlx::query_scalar("SELECT position FROM history WHERE work_id = ?1 AND ended IS NOT NULL")
                    .bind(s.films[0])
                    .fetch_all(s.db.read())
                    .await
                    .unwrap();
            let resume: Option<i64> = sqlx::query_scalar("SELECT position FROM resume_places WHERE work_id = ?1")
                .bind(s.films[0])
                .fetch_optional(s.db.read())
                .await
                .unwrap();
            if resume == Some(100500) && !rows.is_empty() {
                assert_eq!(rows, [100500]);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stale_measurements_and_declined_attachments_do_not_displace_playback() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let api = s.api.joining();
    let offer = api.list(&c).await.unwrap().remove(0);
    let (result, ()) = tokio::join!(api.join(&c, offer.id), sample(&mut socket, -1));
    assert_eq!(result, Err(Error::Changed));
    let (result, ()) = tokio::join!(api.join(&c, offer.id), async {
        let mut query = next_of(&mut socket, "sample").await;
        let url = format!("/api/v1/playback/{}/report", play["session"].as_str().unwrap());
        for state in ["paused", "playing"] {
            assert_eq!(call(&s, "sam", "POST", &url, Some(json!({"position_ms":90000,"state":state}))).await.0, 200);
        }
        query["at_ms"] = json!(0);
        query["position_ms"] = json!(90000);
        say(&mut socket, query).await;
    });
    assert_eq!(result, Err(Error::Changed));
    let (m, original) = attach(&s, &mut socket, &c).await;
    say(
        &mut socket,
        json!({"type":"decline","ticket":original["ticket"],"session":original["session"],"playback":play["session"]}),
    )
    .await;
    assert_eq!(plan(&mut socket).await["release"], true);
    assert!(api.current(&c, m).await.is_err());
    assert_eq!(report_status(&s, &play["session"]).await, 200);
    let (_new, another) = ordinary(&s).await;
    assert_ne!(play["session"], another["session"]);
    assert_eq!(api.join(&c, offer.id).await, Err(Error::NotFound));
}

#[tokio::test]
async fn the_tenth_reservation_excludes_another_and_one_departure_frees_it() {
    let s = setup().await;
    let (mut socket, _) = ordinary(&s).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, _) = attach(&s, &mut socket, &c).await;
    let mut peers = vec![];
    for device in 22..30 {
        let (peer, rx) = caller(&s, device, "sam-too", SAM).await;
        api.join(&peer, m.offer).await.unwrap();
        peers.push(rx);
    }
    let (last, _last) = caller(&s, 30, "sam-too", SAM).await;
    assert!(api.list(&last).await.unwrap().is_empty());
    assert!(api.join(&last, m.offer).await.is_err());
    api.leave(&c, m);
    assert!(api.join(&last, m.offer).await.is_ok());
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 10);
}

#[tokio::test]
async fn a_revoked_sign_in_loses_updates_and_control_but_can_leave() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, _) = attach(&s, &mut socket, &c).await;
    let (p, _) = confirm(&s, &c, m).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM sessions WHERE id = ?1").bind(c.sign_in).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(api.list(&c).await, Err(Error::NotFound));
    assert!(api.current(&c, m).await.is_err());
    assert_eq!(api.control(&c, m, p.entry, Command::Stop).await, Err(Error::NotFound));
    api.leave(&c, m);
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(report_status(&s, &play["session"]).await, 200);
}

#[tokio::test]
async fn a_pending_stream_cannot_hold_the_group_or_outlive_its_release_deadline() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, _) = attach(&s, &mut socket, &c).await;
    let p = api.current(&c, m).await.unwrap();
    let id = load(&s, &c, &p).await;
    api.report(&c, m, reading(&p, id, SyncState::Buffering, 0)).await.unwrap();
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    s.clock.advance(Duration::from_secs(1));
    api.report(&c, m, reading(&p, id, SyncState::Ready, 1000)).await.unwrap();
    let released = api.current(&c, m).await.unwrap();
    assert_eq!(released.plan.at_ms, 1500);
    s.clock.advance(Duration::from_millis(12499));
    assert!(!api.current(&c, m).await.unwrap().confirmed);
    s.clock.advance(Duration::from_millis(1));
    assert!(api.current(&c, m).await.is_err());
    assert_eq!(report_status(&s, &json!(id)).await, 410);
    assert_eq!(report_status(&s, &play["session"]).await, 200);
}

#[tokio::test]
async fn the_same_profile_shares_one_allowance_but_rechecks_a_lower_limit() {
    let s = setup().await;
    let (mut a, mut b, _) = pair(&s, "child").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    let (c, _rx) = caller(&s, 21, "child", SAMS_CHILD).await;
    let api = s.api.joining();
    let offer = api.list(&c).await.unwrap().remove(0);
    let other = json!({"device":Uuid::from_u128(44),"work":s.films[1],"profile":crate::queue::browser()});
    let (status, play) = call(&s, "child", "POST", "/api/v1/play", Some(other)).await;
    assert_eq!(status, 200, "{play}");
    s.api.seer().limits().set(SAMS_CHILD.profile, limits::Limits { streams: 1, ..Default::default() }).await.unwrap();
    assert!(api.list(&c).await.unwrap().is_empty());
    assert!(api.join(&c, offer.id).await.is_err());
    let url = format!("/api/v1/playback/{}/report", play["session"].as_str().unwrap());
    assert_eq!(call(&s, "child", "POST", &url, Some(json!({"position_ms":2000,"state":"stopped"}))).await.0, 200);
    let m = api.join(&c, offer.id).await.unwrap();
    let p = api.current(&c, m).await.unwrap();
    let body =
        json!({"device":c.device,"profile":crate::queue::browser(),"work":p.plan.work,"sync_ticket":p.plan.ticket});
    assert_eq!(call(&s, "child", "POST", "/api/v1/play", Some(body)).await.0, 200);
    hide_from_child(&s, s.films[0]).await;
    assert!(api.current(&c, m).await.is_err());
    api.leave(&c, m);
}

// The catalog and sign-in checks run on database threads. If we advance
// both clocks before the first position request, those checks can use up
// the entire window and all three samples see the same manual time.
async fn sample_cast<T>(s: &Server, screens: &Receivers, sample: impl Future<Output = T>) -> T {
    let before = screens.screen("tv").positions.len();
    let advance = async {
        let watchdog = SystemClock::new();
        while screens.screen("tv").positions.len() == before {
            assert!(watchdog.elapsed() < Duration::from_secs(5), "no AirPlay position request");
            tokio::task::yield_now().await;
        }
        airplay::advance(s, 10).await;
    };
    let (result, ()) = tokio::join!(sample, advance);
    result
}

async fn cast_offer(s: &Server, c: &Connection, tv: Uuid) -> (Value, Uuid) {
    let api = s.api.joining();
    let (status, play) =
        call(s, "sam", "POST", "/api/v1/cast", Some(json!({"device":tv,"work":s.films[0],"start_ms":90000}))).await;
    assert_eq!(status, 200, "{play}");
    let offer = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(item) = api.list(c).await.unwrap().pop() {
                break item;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    (play, offer.id)
}

#[tokio::test]
async fn a_motionless_cast_cannot_be_promoted_and_a_stall_after_adoption_holds_once() {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Screens(screens.clone())).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let tv = cast::target_id("airplay:tv");
    let (play, offer) = cast_offer(&s, &c, tv).await;
    let _clock = airplay::pause();
    // A sleeping receiver reports buffering, which hides the offer on
    // the next ordinary status poll. Keep it ready and freeze only motion.
    screens.update("tv", |s| s.frozen = true);
    let before = screens.screen("tv").positions.len();
    let refused = sample_cast(&s, &screens, api.join(&c, offer)).await;
    assert_eq!(refused, Err(Error::Changed));
    let screen = screens.screen("tv");
    let samples = &screen.positions[before..];
    assert!(samples.len() >= 3 && samples.iter().all(|(_, p)| *p == samples[0].1));
    assert_eq!(screen.loads, [90000]);
    assert_eq!(screen.rates.len(), 1);
    assert_eq!(s.api.targets().session_of(&c.who, tv), Some(play["session"].as_str().unwrap().parse().unwrap()));
    // Cross a five-second status poll before retrying the same offer.
    airplay::advance(&s, 51).await;
    screens.update("tv", |s| s.frozen = false);
    let m = sample_cast(&s, &screens, api.join(&c, offer)).await.unwrap();
    screens.update("tv", |s| s.sleeping = true);
    airplay::advance(&s, 22).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "prepare");
    screens.update("tv", |s| s.sleeping = false);
    airplay::advance(&s, 22).await;
    assert_eq!(sessions(&s, "sam").await[0]["mode"], "play");
    let id = api.current(&c, m).await.unwrap().plan.session;
    assert_eq!(control(&s, "sam", &id.to_string(), json!({"action":"seek","position_ms":42200})).await, 204);
    api.leave(&c, m);
    airplay::advance(&s, 5).await;
    let screen = screens.screen("tv");
    assert_eq!(screen.stopped, 0);
    assert_eq!(screen.rates.last().unwrap().1, 1000);
    assert!(screen.loads.last().unwrap().abs_diff(42200) < 500);
}

#[tokio::test]
async fn reload_releases_the_original_ticket_and_leaves_the_queue_with_the_peer() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let old = play["session"].as_str().unwrap();
    add_next(&s, old).await;
    let before = up_next(&s, old).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, original) = attach(&s, &mut socket, &c).await;
    let (p, _) = confirm(&s, &c, m).await;
    let report = format!("/api/v1/playback/{old}/report");
    assert_eq!(call(&s, "sam", "POST", &report, Some(json!({"state":"stopped","position_ms":90500}))).await.0, 200);
    assert_eq!(sessions(&s, "sam").await[0]["members"].as_array().unwrap().len(), 1);
    socket.close(None).await.unwrap();
    drop(socket);
    let mut fresh = returning(&s, 31, &original).await;
    assert_eq!(next_of(&mut fresh, "detached").await["playback"], play["session"]);
    let body = json!({"device":Uuid::from_u128(11),"tab":Uuid::from_u128(31),"profile":crate::queue::browser(),"work":s.films[0]});
    let (status, after) = call(&s, "sam", "POST", "/api/v1/play", Some(body)).await;
    assert_eq!(status, 200, "{after}");
    assert_ne!(after["session"], play["session"]);
    assert_eq!(up_next(&s, &p.plan.session.to_string()).await, before);
    assert!(api.current(&c, m).await.unwrap().confirmed);
}

#[tokio::test]
async fn paused_admission_survives_a_solo_resume_and_the_next_title_waits_for_the_player() {
    let s = setup().await;
    let (mut socket, play) = ordinary(&s).await;
    let old = play["session"].as_str().unwrap();
    add_next(&s, old).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let (m, original) = attach(&s, &mut socket, &c).await;
    let group = original["session"].as_str().unwrap();
    assert_eq!(control(&s, "sam", group, json!({"action":"pause"})).await, 204);
    let p = api.current(&c, m).await.unwrap();
    let media = load(&s, &c, &p).await;
    api.report(&c, m, reading(&p, media, SyncState::Ready, 0)).await.unwrap();
    let report = format!("/api/v1/playback/{old}/report");
    assert_eq!(call(&s, "sam", "POST", &report, Some(json!({"state":"stopped","position_ms":90000}))).await.0, 200);
    s.clock.advance(Duration::from_secs(20));
    assert!(api.current(&c, m).await.unwrap().confirmed);
    api.report(&c, m, reading(&p, media, SyncState::Buffering, 20000)).await.unwrap();
    assert!(!api.current(&c, m).await.unwrap().confirmed);
    s.clock.advance(Duration::from_millis(1));
    api.report(&c, m, reading(&p, media, SyncState::Ready, 20001)).await.unwrap();
    api.control(&c, m, p.entry, Command::Resume).await.unwrap();
    let p = api.current(&c, m).await.unwrap();
    assert_eq!(p.plan.mode, SyncMode::Prepare);
    api.report(&c, m, reading(&p, media, SyncState::Ready, 20001)).await.unwrap();
    let p = api.current(&c, m).await.unwrap();
    s.clock.advance(Duration::from_millis(500));
    api.report(&c, m, reading(&p, media, SyncState::Playing, 20501)).await.unwrap();
    let (second, _other) = caller(&s, 22, "sam-too", SAM).await;
    assert_eq!(api.list(&second).await.unwrap()[0].name, "Player");
    api.control(&c, m, p.entry, Command::Next).await.unwrap();
    let next = api.current(&c, m).await.unwrap();
    assert_ne!(next.entry, p.entry);
    let media = load(&s, &c, &next).await;
    let mut ready = reading(&next, media, SyncState::Ready, 20501);
    ready.delay_ms = Some(1400);
    api.report(&c, m, ready).await.unwrap();
    let release = api.current(&c, m).await.unwrap();
    assert_eq!(release.plan.at_ms, 22001);
    s.clock.advance(Duration::from_millis(1500));
    let mut playing = reading(&release, media, SyncState::Playing, 22001);
    playing.position_ms += 210;
    api.report(&c, m, playing).await.unwrap();
    assert!(api.current(&c, m).await.unwrap().confirmed);
}

#[tokio::test]
async fn the_queue_advances_for_the_remaining_players_when_a_joining_sign_in_is_revoked() {
    let s = setup().await;
    let (mut a, mut b, id) = pair(&s, "sam").await;
    ready(&mut a, &mut b, 0).await;
    s.clock.advance(Duration::from_secs(1));
    a.read("playing", 1000, 90200).await;
    b.read("playing", 1000, 90200).await;
    add_next(&s, &id).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let offer = api.list(&c).await.unwrap().remove(0);
    let m = api.join(&c, offer.id).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM sessions WHERE id = ?1").bind(c.sign_in).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(control(&s, "sam", &id, json!({"action":"next"})).await, 204);
    let list = sessions(&s, "sam").await;
    assert_eq!(list[0]["members"].as_array().unwrap().len(), 2);
    assert_eq!(list[0]["work"], json!(s.films[2]));
    assert!(api.current(&c, m).await.is_err());
}

#[tokio::test]
async fn a_switched_socket_can_attach_again_but_not_during_an_unanswered_start() {
    let s = setup().await;
    let mut socket = open(&s, "sam", 31).await;
    for viewer in [SAMS_CHILD, SAM] {
        s.auth.sign_in("sam", viewer);
        say(&mut socket, json!({"type":"check"})).await;
        assert_eq!(next_of(&mut socket, "profile").await["profile"], json!(viewer.profile));
    }
    let (mut socket, _play) = play_here(&s, socket).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let offer = api.list(&c).await.unwrap().remove(0);
    let mut phone = connect(&s, "sam-too").await;
    let targets = next_of(&mut phone, "targets").await;
    let target = targets["targets"].as_array().unwrap().iter().find(|t| t["name"] == "Window").unwrap();
    say(&mut phone, json!({"type":"command","id":1,"target":target["id"],"command":{"type":"play","work":s.films[1]}}))
        .await;
    let told = next_of(&mut socket, "command").await;
    assert!(api.list(&c).await.unwrap().is_empty());
    assert!(api.join(&c, offer.id).await.is_err());
    say(&mut socket, json!({"type":"answer","id":told["id"],"ok":true})).await;
    next_of(&mut phone, "done").await;
    let decline = async {
        let q = next_of(&mut socket, "sample").await;
        say(&mut socket, q).await;
    };
    let (joined, ()) = tokio::join!(api.join(&c, offer.id), decline);
    assert_eq!(joined, Err(Error::Changed));
}

#[tokio::test]
async fn a_tv_returns_to_ordinary_play_on_the_second_queue_entry() {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Screens(screens.clone())).await;
    let api = s.api.joining();
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let tv = cast::target_id("airplay:tv");
    let (play, offer) = cast_offer(&s, &c, tv).await;
    add_next(&s, play["session"].as_str().unwrap()).await;
    let _clock = airplay::pause();
    let m = sample_cast(&s, &screens, api.join(&c, offer)).await.unwrap();
    let group = api.current(&c, m).await.unwrap().plan.session;
    assert_eq!(control(&s, "sam", &group.to_string(), json!({"action":"next"})).await, 204);
    tokio::time::resume();
    tokio::time::timeout(Duration::from_secs(5), async {
        while screens.screen("tv").loads.len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let _clock = airplay::pause();
    airplay::advance(&s, 20).await;
    let stopped = screens.screen("tv").stopped;
    api.leave(&c, m);
    airplay::advance(&s, 10).await;
    assert_eq!(sessions(&s, "sam").await, json!([]));
    assert_eq!(screens.screen("tv").stopped, stopped);
    assert_eq!(screens.screen("tv").loads, [90000, 0]);
    assert_ne!(s.api.targets().session_of(&c.who, tv).unwrap(), group);
    s.api.targets().send(&c.who, tv, Command::Pause).await.unwrap();
    airplay::advance(&s, 5).await;
    assert_eq!(screens.screen("tv").rates.last().unwrap().1, 0);
}

#[tokio::test]
async fn an_ordinary_pause_after_the_sample_wins_the_transfer() {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Screens(screens.clone())).await;
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let tv = cast::target_id("airplay:tv");
    let (play, _) = cast_offer(&s, &c, tv).await;
    let (casting, playback) = s.receiver.as_ref().unwrap();
    let caster = cast::Caster { account: c.who.account, profile: c.who.profile };
    let source = playback.sources(caster.profile).pop().unwrap();
    let _clock = airplay::pause();
    let sample = sample_cast(&s, &screens, casting.sample_tv(caster, source)).await;
    s.api.targets().send(&c.who, tv, Command::Pause).await.unwrap();
    airplay::advance(&s, 2).await;
    assert!(sample.unwrap().commit(Uuid::nil(), || panic!("must not reserve")).is_none());
    airplay::advance(&s, 5).await;
    assert_eq!(screens.screen("tv").rates.last().unwrap().1, 0);
    assert_eq!(s.api.targets().session_of(&c.who, tv), Some(play["session"].as_str().unwrap().parse().unwrap()));
}

#[tokio::test]
async fn an_adopted_tv_that_refuses_a_rate_keeps_the_same_item_at_normal_speed() {
    let screens = Receivers::default();
    let s = server_made(Duration::from_secs(30), Devices::Screens(screens.clone())).await;
    let (c, _rx) = caller(&s, 21, "sam-too", SAM).await;
    let tv = cast::target_id("airplay:tv");
    let (_, offer) = cast_offer(&s, &c, tv).await;
    let api = s.api.joining();
    let _clock = airplay::pause();
    let m = sample_cast(&s, &screens, api.join(&c, offer)).await.unwrap();
    screens.update("tv", |screen| {
        screen.reject_rates = true;
        screen.shift = -125;
    });
    airplay::advance(&s, 30).await;
    let screen = screens.screen("tv");
    assert!(screen.rates.iter().any(|(_, rate)| *rate > 1000), "{:?}", screen.rates);
    assert_eq!(screen.rates.last().unwrap().1, 1000);
    assert!(api.current(&c, m).await.is_ok());
    assert_eq!(screen.loads, [90000]);
    assert_eq!(screen.stopped, 0);
}
