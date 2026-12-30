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
