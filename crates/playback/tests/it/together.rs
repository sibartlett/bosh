//! One stream per participating profile. The converter still has to
//! produce separate streams even when two players share a clock.

use crate::common::Fake;
use crate::play::{TOKEN, browser, sam_on, setup};
use playback::{Limit, PlayError};
use uuid::Uuid;

#[tokio::test]
async fn each_conversion_needs_a_job_even_when_the_players_count_as_one_stream() {
    let s = setup(Some(Fake { max_jobs: 1, ..Fake::new(TOKEN) })).await;
    let group = Uuid::from_u128(91);
    let mut request = s.request(browser());
    request.limits.streams = 1;
    let a = sam_on(Uuid::from_u128(11));
    let b = sam_on(Uuid::from_u128(12));
    let first = s.playback.reserve_player(group, a, request.work, 0);
    let second = s.playback.reserve_player(group, b, request.work, 0);
    let played = s.playback.play_together(a, request.clone(), first).await.unwrap();
    let refused = s.playback.play_together(b, request.clone(), second).await;
    assert!(
        matches!(refused, Err(PlayError::LimitReached {limit: Limit::VideoConversions, sessions}) if sessions == [played.session])
    );
    s.playback.release_player(first);
    assert!(s.playback.play_together(b, request, second).await.is_ok());
}

#[tokio::test]
async fn a_newer_reservation_wins_during_startup_and_a_channel_revokes_it() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let request = s.request(browser());
    let who = sam_on(Uuid::from_u128(33));
    let play = s.playback.play(who, request.clone());
    tokio::pin!(play);
    // Let playback record the intent and begin reading the catalog.
    assert!(futures_util::poll!(&mut play).is_pending());
    let ticket = s.playback.reserve_player(Uuid::from_u128(71), who, request.work, 0);
    assert!(matches!(play.await, Err(PlayError::Gone)));
    assert_eq!(s.playback.reserved_session(ticket), Some(None));
    s.playback.end_device(who.profile, who.device).await;
    assert!(matches!(s.playback.play_together(who, request, ticket).await, Err(PlayError::NotFound)));
}

#[tokio::test]
async fn only_an_explicit_replacement_can_take_over_after_first_play() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let mut request = s.request(browser());
    let who = sam_on(Uuid::from_u128(39));
    let ticket = s.playback.reserve_player(Uuid::from_u128(72), who, request.work, 0);
    let first = s.playback.play_together(who, request.clone(), ticket).await.unwrap();
    let retry = s.playback.play_together(who, request.clone(), ticket);
    tokio::pin!(retry);
    assert!(futures_util::poll!(&mut retry).is_pending());
    assert!(s.playback.started_player(ticket, Some(first.session)));
    assert!(matches!(retry.await, Err(PlayError::Gone)));
    assert_eq!(s.playback.reserved_session(ticket), Some(Some(first.session)));
    request.replaces = Some(first.session);
    assert!(s.playback.play_together(who, request, ticket).await.is_ok());
}

#[tokio::test]
async fn an_independent_remote_list_is_staged_on_the_device_while_it_is_grouped() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let request = s.request(browser());
    let who = sam_on(Uuid::from_u128(40));
    let ticket = s.playback.reserve_player(Uuid::from_u128(73), who, request.work, 0);
    s.playback.play_together(who, request.clone(), ticket).await.unwrap();
    let access = request.limits.access.clone();
    let works = [request.work, request.work];
    let (_, change) =
        s.playback.queue_shuffled_for_device(who.profile, who.device, "Remote", &works, access.clone()).await.unwrap();
    s.playback.queue_undo(change);
    let _ = s
        .playback
        .queue_for_device(who.profile, who.device, "Remote", &works[..1], access, playback::At::Next)
        .await
        .unwrap();
    let single = s.playback.play(who, request).await.unwrap();
    let queue = s.playback.queue(single.session).await.unwrap();
    assert_eq!(queue.next.len(), 1);
    assert_eq!(queue.next[0].work, works[0]);
}
