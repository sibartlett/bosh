//! One stream per participating profile and one conversion per compatible set.

use crate::common::Fake;
use crate::play::{TOKEN, browser, sam_on, setup};
use playback::{Limit, PlayError};
use uuid::Uuid;

#[tokio::test]
async fn different_outputs_need_separate_slots_even_on_one_profile() {
    let s = setup(Some(Fake { max_jobs: 1, ..Fake::new(TOKEN) })).await;
    let group = Uuid::from_u128(91);
    let mut request = s.request(browser());
    request.limits.streams = 1;
    let a = sam_on(Uuid::from_u128(11));
    let b = sam_on(Uuid::from_u128(12));
    let first = s.playback.reserve_player(group, a, request.work, 0);
    let second = s.playback.reserve_player(group, b, request.work, 0);
    let played = s.playback.play_synchronized(a, request.clone(), first).await.unwrap();
    request.profile.hls.as_mut().unwrap().segments = vec![playback::profile::Segments::Fmp4];
    request.profile.hls.as_mut().unwrap().variants = false;
    let refused = s.playback.play_synchronized(b, request.clone(), second).await;
    assert!(
        matches!(refused, Err(PlayError::LimitReached {limit: Limit::VideoConversions, sessions}) if sessions == [played.session])
    );
    s.playback.release_player(first);
    assert!(s.playback.play_synchronized(b, request, second).await.is_ok());
}

#[tokio::test]
async fn a_newer_reservation_wins_during_startup_and_a_channel_revokes_it() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let request = s.request(browser());
    let who = sam_on(Uuid::from_u128(33));
    let play = s.playback.play(who, request.clone());
    tokio::pin!(play);
    // Let playback record the intent and begin reading the catalog.
    assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(play.as_mut().poll(cx).is_pending())).await);
    let ticket = s.playback.reserve_player(Uuid::from_u128(71), who, request.work, 0);
    assert!(matches!(play.await, Err(PlayError::Gone)));
    assert_eq!(s.playback.reserved_session(ticket), Some(None));
    s.playback.end_device(who.profile, who.device).await;
    assert!(matches!(s.playback.play_synchronized(who, request, ticket).await, Err(PlayError::NotFound)));
}

#[tokio::test]
async fn only_an_explicit_replacement_can_take_over_after_first_play() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let mut request = s.request(browser());
    let who = sam_on(Uuid::from_u128(39));
    let ticket = s.playback.reserve_player(Uuid::from_u128(72), who, request.work, 0);
    let first = s.playback.play_synchronized(who, request.clone(), ticket).await.unwrap();
    let retry = s.playback.play_synchronized(who, request.clone(), ticket);
    tokio::pin!(retry);
    assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(retry.as_mut().poll(cx).is_pending())).await);
    assert!(s.playback.started_player(ticket, Some(first.session)));
    assert!(matches!(retry.await, Err(PlayError::Gone)));
    assert_eq!(s.playback.reserved_session(ticket), Some(Some(first.session)));
    request.replaces = Some(first.session);
    assert!(s.playback.play_synchronized(who, request, ticket).await.is_ok());
}

#[tokio::test]
async fn an_independent_remote_list_is_staged_on_the_device_while_it_is_grouped() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let request = s.request(browser());
    let who = sam_on(Uuid::from_u128(40));
    let ticket = s.playback.reserve_player(Uuid::from_u128(73), who, request.work, 0);
    s.playback.play_synchronized(who, request.clone(), ticket).await.unwrap();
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

#[tokio::test]
async fn a_disconnect_on_either_end_of_a_move_releases_both_plans_before_the_queue_moves() {
    for destination_first in [false, true] {
        let s = setup(Some(Fake::new(TOKEN))).await;
        let p = &s.playback;
        // Keep both players' old and new conversions alive regardless of the runner's CPU count.
        p.set_settings(playback::Settings { streams: Some(4), video_conversions: Some(4), ..Default::default() })
            .await
            .unwrap();
        let request = s.request(browser());
        let a = sam_on(Uuid::from_u128(41));
        let b = sam_on(Uuid::from_u128(42));
        let source = Uuid::from_u128(74);
        let destination = Uuid::from_u128(75);
        let mut tickets = vec![];
        for group in [source, destination] {
            let access = request.limits.access.clone();
            let play = p.group_play(group, a, request.work, access, None, None).await.unwrap();
            let first = p.reserve_player(group, a, request.work, 0);
            let second = p.reserve_player(group, b, request.work, 0);
            p.prepare_group_queue(play);
            let one = p.play_synchronized(a, request.clone(), first).await.unwrap();
            let two = p.play_synchronized(b, request.clone(), second).await.unwrap();
            assert!(p.started_player(second, Some(two.session)));
            if group == source {
                assert!(p.started_player(first, Some(one.session)));
                let changer = playback::Changer::Own { device: "Remote".into() };
                p.queue_add(source, &changer, &[request.work], playback::At::Last).await.unwrap();
            }
            tickets.push(first);
        }
        assert!(tickets.iter().all(|&ticket| matches!(p.reserved_session(ticket), Some(Some(_)))));
        p.disconnect_player(tickets[usize::from(destination_first)]);
        p.settle_group_moves();
        p.disconnect_player(tickets[usize::from(!destination_first)]);
        p.end_group_queue(source);
        assert!(tickets.iter().all(|&ticket| p.reserved_session(ticket).is_none()));
        assert!(p.group_queue_version(source).is_none());
        assert_eq!(p.queue(destination).await.unwrap().next.len(), 1);
    }
}

#[tokio::test]
async fn a_guarded_disconnect_rechecks_the_retained_stream_under_the_playback_lock() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let p = &s.playback;
    let group = Uuid::from_u128(81);
    let a = sam_on(Uuid::from_u128(51));
    let b = sam_on(Uuid::from_u128(52));
    let mut request = s.request(browser());
    let departing = p.reserve_player(group, a, request.work, 0);
    let retained = p.reserve_player(group, b, request.work, 0);
    let stream = p.play_synchronized(b, request.clone(), retained).await.unwrap().session;
    assert!(p.started_player(retained, Some(stream)));
    // The coordinator last saw this stream, but a retry wins the lock.
    assert_eq!(p.reserved_session(retained), Some(Some(stream)));
    request.replaces = Some(stream);
    let replacement = p.play_synchronized(b, request.clone(), retained).await.unwrap().session;
    assert!(!p.disconnect_if_current(departing, retained, stream));
    assert_eq!(p.reserved_session(departing), Some(None));
    let unrelated = p.reserve_player(Uuid::from_u128(82), a, request.work, 0);
    assert!(!p.disconnect_if_current(unrelated, retained, replacement));
    assert_eq!(p.reserved_session(unrelated), Some(None));
    let same_device = p.reserve_player(group, b, request.work, 0);
    assert!(!p.disconnect_if_current(same_device, retained, replacement));
    assert_eq!(p.reserved_session(same_device), Some(None));
    assert_eq!(p.reserved_session(retained), Some(Some(replacement)));
    p.release_player(retained);
    assert!(!p.disconnect_if_current(departing, retained, replacement));
    assert_eq!(p.reserved_session(departing), Some(None));
}
