//! What plays with a sign-in ends with it (accounts.md#what-ends-with-a-sign-in):
//! a stream the transcoder makes. What's sent as a file is in the API's
//! tests.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use playback::{Settings, StreamError};
use uuid::Uuid;

use crate::common::Fake;
use crate::play::{TOKEN, browser, sam_on, setup};

const SIGN_IN: Uuid = Uuid::from_u128(71);
const ANOTHER: Uuid = Uuid::from_u128(72);

#[tokio::test]
async fn a_converted_stream_ends_with_the_sign_in_that_plays_it() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    // Two at once, however few this computer would be given.
    let limits = Settings { video_conversions: Some(2), streams: Some(4), ..Settings::default() };
    s.playback.set_settings(limits).await.unwrap();
    let play = async |device: u128, sign_in| {
        let mut request = s.request(browser());
        request.client.sign_in = sign_in;
        let played = s.playback.play(sam_on(Uuid::from_u128(device)), request).await.unwrap();
        assert_eq!(s.body(&played, "0.ts").await.unwrap(), "segment 0.ts");
        played
    };
    let ends = play(20, Some(SIGN_IN)).await;
    // The same profile's, signed in elsewhere.
    let elsewhere = play(21, Some(ANOTHER)).await;
    assert_eq!(s.playback.sign_ins(), HashSet::from([SIGN_IN, ANOTHER]));

    assert_eq!(s.playback.end_signed_out(&HashSet::from([SIGN_IN])), 1);
    assert!(matches!(s.body(&ends, "0.ts").await, Err(StreamError::Gone)));
    assert_eq!(s.body(&elsewhere, "0.ts").await.unwrap(), "segment 0.ts");
    assert_eq!(s.playback.sign_ins(), HashSet::from([ANOTHER]));
    // Its conversion stops too, in a task of its own.
    let stops = async {
        while fake.running.lock().unwrap().len() > 1 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), stops).await.unwrap();

    // A cast is no sign-in's.
    let cast = play(22, None).await;
    assert_eq!(s.playback.end_signed_out(&HashSet::from([SIGN_IN, ANOTHER])), 1);
    assert_eq!(s.body(&cast, "0.ts").await.unwrap(), "segment 0.ts");
}
