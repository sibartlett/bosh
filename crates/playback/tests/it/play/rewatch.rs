//! What a session writes after it's counted as watched
//! (catalog.md#peoples-data): the place it went back to, and its end again.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use super::*;

#[tokio::test]
async fn a_session_marked_watched_still_keeps_a_position_before_ninety_percent() {
    let s = setup(None).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &played, HOUR * 95 / 100, PlayState::Playing).await.unwrap();
    assert_eq!(s.times_watched().await, 1);
    s.later(2);
    s.report(sam_on(TV), &played, 1_800_000, PlayState::Paused).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(1_800_000), "seeked back, the position is kept");
    s.later(2);
    s.report(sam_on(TV), &played, HOUR * 97 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!((s.times_watched().await, s.resume_point(SAM).await), (1, None), "not watched twice, nor part way");
}

#[tokio::test]
async fn a_session_left_at_its_end_leaves_a_place_another_device_kept_since() {
    let s = setup(None).await;
    let tv = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &tv, HOUR * 96 / 100, PlayState::Paused).await.unwrap();
    let phone = s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(PHONE), &phone, 1_800_000, PlayState::Stopped).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &tv, HOUR * 97 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(1_800_000));
}

#[tokio::test]
async fn the_end_reached_in_a_session_carrying_it_on_takes_the_place_away_too() {
    let s = setup(None).await;
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    for at in [HOUR * 95 / 100, 1_800_000] {
        s.later(2);
        s.report(sam_on(TV), &first, at, PlayState::Paused).await.unwrap();
    }
    assert_eq!(s.resume_point(SAM).await, Some(1_800_000));
    // Another track chosen, from the end.
    let request =
        PlayRequest { replaces: Some(first.session), start_ms: Some(HOUR * 95 / 100), ..s.request(plays_it_all()) };
    let next = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &next, HOUR * 97 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!((s.times_watched().await, s.resume_point(SAM).await), (1, None));
}

#[tokio::test]
async fn a_session_its_sign_out_ends_writes_its_last_place_and_nothing_after() {
    // Signed out having gone back, then having reached the end again, each
    // a report after the last one written at once.
    for (back, last, kept) in [(1_800_000, 1_802_000, Some(1_802_000)), (3_239_000, 3_241_000, None)] {
        let s = setup(None).await;
        let sign_in = Uuid::from_u128(71);
        let mut request = s.request(plays_it_all());
        request.client.sign_in = Some(sign_in);
        let tv = s.playback.play(sam_on(TV), request).await.unwrap();
        for at in [HOUR * 95 / 100, back, last] {
            s.later(2);
            s.report(sam_on(TV), &tv, at, PlayState::Playing).await.unwrap();
        }
        assert_eq!(s.resume_point(SAM).await, Some(back), "the last report waits to be written");
        assert_eq!(s.playback.end_signed_out(&HashSet::from([sign_in])), 1);
        // Written in a task of its own.
        let written = async {
            while s.resume_point(SAM).await != kept {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), written).await.unwrap();

        let phone = s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
        s.later(2);
        s.report(sam_on(PHONE), &phone, 600_000, PlayState::Stopped).await.unwrap();
        let late = s.report(sam_on(TV), &tv, HOUR * 97 / 100, PlayState::Stopped).await;
        assert!(matches!(late, Err(PlayError::Gone)));
        s.playback.tick().await;
        assert_eq!((s.times_watched().await, s.resume_point(SAM).await), (1, Some(600_000)));
    }
}
