use super::*;

#[tokio::test]
async fn a_source_with_the_joined_prefix_may_be_a_title_or_a_known_copy() {
    let (_dir, _db, j, token, _) = crate::tests::signed_in().await;
    let id = "b0570000000000000000000000000000";
    let play = Some("ordinary");
    let title = parse(id);
    let other = Uuid::from_u128(1);
    assert_eq!(joined::play_id(&j, &token, title, play, Some(id)).await.unwrap(), play);
    // With no matching copy or title it may be an evicted joined
    // stream. Don't fall back to an ordinary play.
    assert!(joined::play_id(&j, &token, Some(other), play, Some(id)).await.is_err());
    assert_eq!(joined::play_id(&j, &token, Some(other), None, Some(id)).await.unwrap(), Some(id));
    j.plays().source_given(id, token.id, other, Uuid::from_u128(2));
    assert_eq!(joined::play_id(&j, &token, Some(other), play, Some(id)).await.unwrap(), play);
}

#[tokio::test]
async fn with_video_conversion_off_an_app_hears_no_copy_plays_not_too_many() {
    let off = || PlayError::LimitReached { limit: Limit::NoVideoConversion, sessions: Vec::new() };
    let answer = play_info_error(off()).unwrap();
    let body = axum::body::to_bytes(answer.into_body(), 4096).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["ErrorCode"], "NoCompatibleStream");
    let busy = PlayError::LimitReached { limit: Limit::VideoConversions, sessions: Vec::new() };
    let body = axum::body::to_bytes(play_info_error(busy).unwrap().into_body(), 4096).await.unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["ErrorCode"], "RateLimitExceeded");
    let JfError::Unavailable(said) = stream_error(off()) else { panic!("unavailable") };
    assert!(said.to_string().contains("doesn't convert video"), "{said}");
}

#[test]
fn ranges_of_one_part_are_taken() {
    assert_eq!(range(b"bytes=0-499", 1000), Ranged::Part(0..500));
    assert_eq!(range(b"bytes=500-", 1000), Ranged::Part(500..1000));
    assert_eq!(range(b"bytes=-200", 1000), Ranged::Part(800..1000));
    assert_eq!(range(b"bytes=1000-", 1000), Ranged::Past);
    assert_eq!(range(b"bytes=0-1,5-9", 1000), Ranged::Whole);
}

fn play(id: &str, token: u128, work: u128, direct: bool) -> Play {
    Play {
        joined: None,
        id: id.into(),
        number: 0,
        token: Uuid::from_u128(token),
        device_id: "player".into(),
        profile: Uuid::from_u128(9),
        work: Uuid::from_u128(work),
        copy: Uuid::from_u128(7),
        session: Uuid::from_u128(6),
        key: format!("key-{id}"),
        entry: "file.mp4".into(),
        direct,
        subtitles: None,
        shows: Vec::new(),
        beside: Vec::new(),
        named: Vec::new(),
        duration_ms: None,
        start_ms: 0,
        position_ms: 0,
        paused: false,
        asked: 0,
        unreported: true,
        told_version: false,
        stopped: false,
        viewing: catalog::Viewing::default(),
    }
}

/// Two versions of a title, the first asked for at 0 and the second at
/// 100 seconds, with their sources' ids `aa…` and `bb…`.
fn two_versions() -> (Plays, String, String) {
    let mut plays = Plays::default();
    let (a, b) = ("a".repeat(32), "b".repeat(32));
    for (id, source, copy, asked) in [("a", &a, 7, 0), ("b", &b, 8, 100_000)] {
        plays.source_given(source, Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(copy));
        plays.insert(Play { copy: Uuid::from_u128(copy), asked, ..play(id, 1, 2, true) });
    }
    (plays, a, b)
}

/// The play a report naming `source` is of, `copy` if its item's id is a
/// version's, and whether it's late.
fn of(plays: &Plays, copy: Option<u128>, source: &str, started: bool, now: i64) -> (String, bool) {
    let item = Named { id: Uuid::from_u128(2), copy: copy.map(Uuid::from_u128) };
    let (play, late) = plays.reported_on(Uuid::from_u128(1), item, Some(source), started, now);
    (play.unwrap().id, late)
}

#[test]
fn a_report_is_of_the_version_left_only_as_the_app_moves_on() {
    let (mut plays, a, _) = two_versions();
    assert_eq!(of(&plays, None, &a, false, 110_000), ("a".into(), false));
    assert_eq!(of(&plays, None, &a, true, 110_000), ("b".into(), false), "its start is the latest's");
    // Its start never came: what's reported for so long is of the latest.
    assert_eq!(of(&plays, None, &a, false, 100_000 + MOVING_ON_MS), ("b".into(), false));
    plays.stopped("a");
    assert_eq!(of(&plays, None, &a, false, 110_000), ("b".into(), false), "stopped already");
}

#[test]
fn an_app_that_names_the_latest_rightly_is_taken_at_its_word() {
    let (mut plays, a, b) = two_versions();
    plays.reported("b", 0, false);
    plays.told("b", Some(Uuid::from_u128(7)));
    assert_eq!(of(&plays, None, &a, false, 110_000), ("b".into(), false), "named by another's");
    plays.told("b", Some(Uuid::from_u128(8)));
    assert_eq!(of(&plays, None, &a, false, 900_000), ("a".into(), true));
    assert_eq!(of(&plays, None, &b, false, 900_000), ("b".into(), false));
    // Said again once it stopped, too.
    plays.stopped("a");
    assert_eq!(of(&plays, None, &a, false, 900_000), ("a".into(), true));
    assert_eq!(of(&plays, Some(7), &a, false, 900_000), ("a".into(), true), "by the version's id as the item's");
    plays.stopped("b");
    assert_eq!(of(&plays, None, &a, false, 900_000), ("a".into(), false), "nothing plays now");
}

#[test]
fn a_media_source_says_the_version_over_the_items_id() {
    let (plays, _, b) = two_versions();
    assert_eq!(of(&plays, Some(7), &b, false, 110_000), ("b".into(), false));
}

#[test]
fn plays_are_numbered_as_given_out() {
    let mut plays = Plays::default();
    plays.insert(play("a", 1, 2, true));
    plays.insert(play("b", 1, 3, true));
    let number = |plays: &Plays, id: &str| plays.named(id, Uuid::from_u128(1), None).map(|p| p.number);
    assert!(number(&plays, "a") < number(&plays, "b"));
    // Played on, as an app going back to it does, it's the latest.
    plays.insert(play("a", 1, 2, true));
    assert!(number(&plays, "a") > number(&plays, "b"));
}

#[test]
fn plays_are_found_only_by_their_own_token() {
    let mut plays = Plays::default();
    plays.insert(play("a", 1, 2, true));
    plays.insert(play("b", 1, 2, false));
    assert!(plays.named("a", Uuid::from_u128(1), Some(Uuid::from_u128(2))).is_some());
    assert!(plays.named("a", Uuid::from_u128(3), None).is_none(), "another sign-in's");
    assert!(plays.named("a", Uuid::from_u128(1), Some(Uuid::from_u128(4))).is_none(), "another work's");
    assert_eq!(plays.latest(Uuid::from_u128(1), Uuid::from_u128(2), None, false).unwrap().id, "b");
    assert_eq!(plays.latest(Uuid::from_u128(1), Uuid::from_u128(2), None, true).unwrap().id, "a");
    assert_eq!(plays.by_key("KEY-A").map(|p| p.id), Some("a".to_owned()));
}

#[test]
fn a_play_played_on_is_the_newest() {
    let mut plays = Plays::default();
    plays.insert(play("a", 1, 2, true));
    plays.insert(play("b", 1, 2, true));
    plays.insert(play("a", 1, 2, true));
    assert_eq!(plays.latest(Uuid::from_u128(1), Uuid::from_u128(2), None, true).unwrap().id, "a");
    assert_eq!(plays.order, ["b", "a"]);
}

#[test]
fn plays_and_sources_are_bounded() {
    let mut plays = Plays::default();
    for n in 0..PLAYS_AT_MOST + 10 {
        plays.insert(play(&n.to_string(), 1, 2, true));
    }
    assert_eq!(plays.plays.len(), PLAYS_AT_MOST);
    assert!(plays.named("0", Uuid::from_u128(1), None).is_none(), "the oldest went");
    for n in 0..SOURCES_AT_MOST + 10 {
        plays.source_given(&format!("{n:032x}"), Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    }
    assert_eq!(plays.sources.len(), SOURCES_AT_MOST);
    // One given again is as new as any, and its times given are bounded.
    let first = format!("{:032x}", 10);
    assert!(plays.source(&format!("{:032x}", 9)).is_none() && plays.source(&first).is_some());
    for _ in 0..3 * SOURCES_AT_MOST {
        plays.source_given(&first, Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    }
    assert!(plays.sources_order.len() <= 2 * SOURCES_AT_MOST + 1, "{}", plays.sources_order.len());
    for n in 1..SOURCES_AT_MOST {
        let id = format!("{:032x}", SOURCES_AT_MOST * 2 + n);
        plays.source_given(&id, Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    }
    assert_eq!(plays.sources.len(), SOURCES_AT_MOST);
    assert!(plays.source(&first).is_some());
}
