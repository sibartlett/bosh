use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::testing::language::Lang;
use api::testing::remote::pace::{BURST, Pace, Refusals, peek_command_id};
use api::testing::remote::player::{ANSWER_ON_ITS_WAY_PART, ANSWER_WITHIN, COMMANDS_QUEUED, Owned, SocketPlayer};
use api::testing::remote::{RemoteOut, SENT_WITHIN, TargetInfo, player_id, same_origin, send_within};
use axum::extract::ws::Message;
use axum::http::HeaderMap;
use futures_util::Sink;
use i18n::Text;
use serde_json::json;
use targets::{Capability, Command, Description, Reason, Refusal, Target, TargetError, TargetKind, TargetState, Who};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::headers;

#[test]
fn a_targets_problem_is_written_beside_its_state_in_the_sockets_language() {
    let listed = targets::Listed {
        id: Uuid::nil(),
        description: Description {
            name: "Living room TV".into(),
            kind: TargetKind::GoogleCast,
            can: vec![Capability::Play],
            profile: None,
            device: None,
            browser: None,
            system: None,
            app: None,
            on_tv: false,
        },
        named: false,
        state: TargetState { problem: Some(Text::new("remote.notCastable")), ..TargetState::default() },
        reachable: true,
        used: None,
    };
    let info = serde_json::to_value(TargetInfo::new(Lang("en"), listed)).unwrap();
    assert_eq!(info["problem"], "That device doesn't play this.");
    assert!(info["state"].get("problem").is_none(), "{info}");
}

#[test]
fn a_targets_own_refusals_have_the_codes_http_gives() {
    let refused = |err: TargetError| serde_json::to_value(RemoteOut::refused(Lang("en"), Some(1), &err)).unwrap();
    let wait =
        refused(TargetError::Said(Refusal::TooMany(Duration::from_millis(1500)), Text::new("casting.tooManyTries")));
    assert_eq!((wait["code"].clone(), wait["retry_after_s"].clone()), (json!("too_many_requests"), json!(2)));
    let unseen = refused(TargetError::Said(Refusal::NotFound, Text::new("casting.said.notFound")));
    assert_eq!(unseen["code"], "not_found");
    assert!(unseen.get("retry_after_s").is_none(), "{unseen}");
    let broken = refused(TargetError::Said(Refusal::Broken, Text::new("casting.unreadable")));
    assert_eq!(broken["code"], "internal");
    assert!(broken.get("reason").is_none(), "{broken}");
    let stopped = refused(TargetError::Said(Refusal::Stopped, Text::new("casting.failed.stopped")));
    assert_eq!((&stopped["code"], &stopped["reason"]), (&json!("cast_failed"), &json!("stopped")));
}

#[test]
fn a_players_id_is_its_accounts_devices_and_tabs() {
    let (sam, alex, device, tab) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4));
    assert_eq!(player_id(sam, device, Some(tab)), player_id(sam, device, Some(tab)));
    assert_ne!(player_id(sam, device, Some(tab)), player_id(alex, device, Some(tab)));
    assert_ne!(player_id(sam, device, Some(tab)), player_id(sam, device, None));
}

/// The socket's same-origin check, for a request from `peer` with a
/// proxy named at 127.0.0.1.
fn same_origin_from(peer: &str, headers: &HeaderMap) -> bool {
    let trusted = proxies::Trusted::parse("127.0.0.1").unwrap();
    same_origin(headers, &proxies::Client::of(Some(peer.parse().unwrap()), headers, &trusted))
}

#[test]
fn only_this_servers_pages_open_it() {
    let direct = |pairs| same_origin_from("192.168.1.20", &headers(pairs));
    assert!(direct(&[("host", "bosh.local:8096"), ("origin", "http://bosh.local:8096")]));
    assert!(direct(&[("host", "Bosh.Local"), ("origin", "https://bosh.local")]));
    assert!(direct(&[("host", "bosh.local:8096")]), "not a browser's page");
    assert!(!direct(&[("host", "bosh.local:8096"), ("origin", "http://evil.example")]));
    assert!(!direct(&[("host", "bosh.local:8096"), ("origin", "http://bosh.local:9000")]));
    assert!(!direct(&[("host", "bosh.local"), ("origin", "null")]));
}

#[test]
fn behind_a_named_proxy_the_address_asked_for_counts() {
    // nginx's default rewrites Host; the address asked for comes beside.
    let proxied =
        |name, value| headers(&[("host", "127.0.0.1:2674"), (name, value), ("origin", "https://media.example.org")]);
    let named = |name, value| same_origin_from("127.0.0.1", &proxied(name, value));
    assert!(named("x-forwarded-host", "media.example.org"));
    assert!(named("x-forwarded-host", "media.example.org:443"), "the default port");
    assert!(named("x-forwarded-host", "media.example.org, 10.0.0.2"), "the first of a chain");
    assert!(named("forwarded", "for=192.0.2.60;proto=https;host=media.example.org"));
    assert!(named("forwarded", "for=192.0.2.60;host=\"media.example.org\", for=127.0.0.1;host=inner"));
    assert!(!named("x-forwarded-host", "10.0.0.2, media.example.org"), "only the first");
    assert!(!same_origin_from(
        "127.0.0.1",
        &headers(&[("host", "127.0.0.1:2674"), ("origin", "https://media.example.org")])
    ));
    // From anyone else, the forwarded host isn't read (#116).
    assert!(!same_origin_from("192.0.2.60", &proxied("x-forwarded-host", "media.example.org")));
    assert!(!same_origin_from("192.0.2.60", &proxied("forwarded", "host=media.example.org")));
}

#[test]
fn a_burst_then_the_pace() {
    let mut pace = Pace { tokens: BURST, at: Duration::ZERO };
    let allowed = (0..100).filter(|_| pace.allows(Duration::ZERO)).count();
    assert_eq!(allowed as f64, BURST);
    assert!(pace.allows(Duration::from_millis(100)), "refilled as time goes");
}

#[test]
fn refusals_are_forgiven_with_time() {
    let mut refusals = Refusals::default();
    let at = Duration::from_secs;
    // The first of a run is said; then not, until one is let through.
    assert_eq!(refusals.refused(at(0)), Some(true));
    assert_eq!(refusals.refused(at(0)), Some(false));
    refusals.allowed(at(0));
    assert_eq!(refusals.refused(at(0)), Some(true));
    // 99 at once: the next is one too many...
    for _ in 3..98 {
        refusals.refused(at(0));
    }
    assert_eq!(refusals.refused(at(0)), Some(false));
    assert_eq!(refusals.refused(at(0)), None);
    // ...but after a quiet while it starts afresh.
    let mut later = Refusals::default();
    for _ in 0..95 {
        later.refused(at(0));
    }
    later.allowed(at(60));
    assert!(later.refused(at(60)).is_some() && later.count < 2.0);
}

#[test]
fn a_refused_command_is_peeked_at_for_its_id() {
    assert_eq!(peek_command_id(r#"{"type":"command","id":7,"target":"x","command":{"type":"pause"}}"#), Some(7));
    assert_eq!(peek_command_id(r#"{"type":"state","id":7}"#), None);
    assert_eq!(peek_command_id("not json"), None);
}

/// A player whose socket loop isn't running, for its commands to be
/// taken by hand.
fn bare_player() -> (Arc<SocketPlayer>, mpsc::Receiver<(u64, Command)>, Arc<context::ManualClock>) {
    let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
    let context = context::Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1)));
    let (commands, for_me) = mpsc::channel(COMMANDS_QUEUED);
    let who = Who { account: Uuid::from_u128(1), profile: Uuid::from_u128(1) };
    let player = SocketPlayer {
        owned: Mutex::new(Owned {
            synchronization: None,
            owner: who,
            description: Description {
                name: String::new(),
                kind: TargetKind::Player,
                can: vec![Capability::Pause],
                profile: Some(who.profile),
                device: None,
                browser: None,
                system: None,
                app: None,
                on_tv: false,
            },
        }),
        state: Mutex::new(TargetState::default()),
        commands,
        replaced: tokio::sync::Notify::new(),
        probe: tokio::sync::Notify::new(),
        heard: tokio::sync::Notify::new(),
        gone: tokio::sync::Notify::new(),
        ended: std::sync::atomic::AtomicBool::new(false),
        waiting: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
        context,
        answer_within: ANSWER_WITHIN,
        api: Default::default(),
        browser: Uuid::from_u128(9),
        device: targets::AccountDevice { account: who.account, id: Uuid::from_u128(9), app: false },
        focused: AtomicU64::new(0),
        used: AtomicI64::new(0),
        used_told: AtomicI64::new(0),
        _open: None,
    };
    (Arc::new(player), for_me, clock)
}

#[tokio::test]
async fn a_player_that_goes_says_whether_it_was_given_the_command() {
    let who = Who { account: Uuid::from_u128(1), profile: Uuid::from_u128(1) };
    // Passed on to its socket, then gone: it may have carried it out.
    let (player, mut for_me, _) = bare_player();
    let sent = player.send(Command::Pause, who);
    let (id, _) = for_me.try_recv().unwrap();
    assert!(player.pass(id).is_some());
    player.went();
    assert_eq!(sent.await, Err(TargetError::Lost));
    // Gone with the command still waiting to be passed on: it wasn't.
    let (player, _for_me, _) = bare_player();
    let sent = player.send(Command::Pause, who);
    player.went();
    assert_eq!(sent.await, Err(TargetError::Gone));
    // Switched to another profile once passed on: it may have been.
    let (player, mut for_me, _) = bare_player();
    let sent = player.send(Command::Pause, who);
    let (id, _) = for_me.try_recv().unwrap();
    player.pass(id);
    player.switch(Who { account: who.account, profile: Uuid::from_u128(2) });
    let switched = sent.await.unwrap_err();
    assert!(switched.maybe_done(), "{switched:?}");
    // And its remote is told it's on another profile, not that it went.
    let told = serde_json::to_value(RemoteOut::refused(Lang("en"), Some(1), &switched)).unwrap();
    assert_eq!(told["code"], "other_profile", "{told}");
}

/// A client that takes `each` to take a message in.
fn client_taking(each: Duration) -> std::pin::Pin<Box<impl Sink<Message>>> {
    Box::pin(futures_util::sink::unfold((), move |(), _: Message| async move {
        tokio::time::sleep(each).await;
        Ok::<(), std::convert::Infallible>(())
    }))
}

#[tokio::test(start_paused = true)]
async fn a_client_that_doesnt_read_is_given_up_and_a_slow_one_isnt() {
    for too_long in [SENT_WITHIN + Duration::from_millis(1), Duration::MAX] {
        let mut stuck = client_taking(too_long);
        assert!(!send_within(&mut stuck, Message::Ping(Default::default())).await);
    }
    // Just within it each time, however long it takes them all.
    let mut slow = client_taking(SENT_WITHIN - Duration::from_millis(1));
    for _ in 0..5 {
        assert!(send_within(&mut slow, Message::Ping(Default::default())).await);
    }
}

#[tokio::test]
async fn a_command_too_late_to_pass_on_is_answered_at_once() {
    let who = Who { account: Uuid::from_u128(1), profile: Uuid::from_u128(1) };
    let (player, mut for_me, clock) = bare_player();
    let sent = player.send(Command::Pause, who);
    let (id, _) = for_me.try_recv().unwrap();
    clock.advance(ANSWER_WITHIN - ANSWER_WITHIN / ANSWER_ON_ITS_WAY_PART);
    assert_eq!(player.pass(id), None);
    assert_eq!(sent.await, Err(TargetError::Because(Reason::TooLate)));
}
