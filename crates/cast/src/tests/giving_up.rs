//! A cast given up by the name its caster gave it: that one alone, whenever
//! it's heard of, and whatever else plays on the device plays on (#482).

use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::net::TcpListener;
use uuid::Uuid;

use super::cast_device::{closed, fake_device, never_closed, next};
use super::{FRIEND, SAM, cast_device, here, setup, setup_with};
use crate::{Cast, CastError};

const NAMED: Uuid = Uuid::from_u128(4_821);

#[tokio::test]
async fn a_cast_given_up_before_its_heard_of_never_starts_and_what_plays_there_plays_on() {
    for theirs in [FRIEND, SAM] {
        let s = setup().await;
        let (address, mut sent, _say, _) = fake_device().await;
        let tv = cast_device(address, "Chromecast");
        s.sees(vec![tv.clone()]);
        let plays = s.casting.cast(theirs, s.cast(&tv)).await.unwrap();
        next(&mut sent, "LOAD").await;

        s.casting.give_up_cast(SAM.profile, NAMED);
        let late = s.casting.cast(SAM, Cast { id: Some(NAMED), ..s.cast(&tv) }).await;
        assert!(matches!(late, Err(CastError::Stopped)), "{late:?}");
        assert_eq!(s.casting.sessions(theirs.account)[0].session, plays.session);
        never_closed(&mut sent);

        // Only that one, of that profile's: the next goes on.
        s.casting.cast(SAM, Cast { id: Some(Uuid::from_u128(1)), ..s.cast(&tv) }).await.unwrap();
        s.casting.cast(FRIEND, Cast { id: Some(NAMED), ..s.cast(&tv) }).await.unwrap();
    }
}

#[tokio::test]
async fn a_cast_given_up_as_it_starts_leaves_what_plays_there() {
    for theirs in [FRIEND, SAM] {
        // The device's setup API is asked as a cast there starts, and holds it.
        let setup_api = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = setup_with("Heat (1995).mp4", here(), setup_api.local_addr().unwrap().port()).await;
        let (address, mut sent, _say, _) = fake_device().await;
        let tv = cast_device(address, "Chromecast");
        s.sees(vec![tv.clone()]);
        let (plays, asked) = tokio::join!(s.casting.cast(theirs, s.cast(&tv)), setup_api.accept());
        drop(asked);
        let plays = plays.unwrap();
        s.clock.advance(crate::ASK_SETUP_AGAIN);
        let (got, _asked) = tokio::join!(s.casting.cast(SAM, Cast { id: Some(NAMED), ..s.cast(&tv) }), async {
            let asked = setup_api.accept().await.unwrap();
            s.casting.give_up_cast(SAM.profile, NAMED);
            asked
        });
        assert!(matches!(got, Err(CastError::Stopped)), "{got:?}");
        s.none_starting().await;
        assert_eq!(s.casting.sessions(theirs.account)[0].session, plays.session);
        never_closed(&mut sent);
    }
}

#[tokio::test]
async fn a_cast_given_up_once_its_stream_was_sent_or_it_plays_stops_the_device() {
    for plays in [false, true] {
        let s = setup().await;
        let (address, mut sent, _say, knobs) = fake_device().await;
        let tv = cast_device(address, "Chromecast");
        s.sees(vec![tv.clone()]);
        knobs.silent.store(!plays, Ordering::SeqCst);
        let cast = Cast { id: Some(NAMED), ..s.cast(&tv) };
        let give_up = || s.casting.give_up_cast(SAM.profile, NAMED);
        if plays {
            s.casting.cast(SAM, cast).await.unwrap();
            // Nobody else's, by the same name.
            s.casting.give_up_cast(FRIEND.profile, NAMED);
            assert_eq!(s.casting.sessions(SAM.account).len(), 1);
            give_up();
        } else {
            let (got, ()) = tokio::join!(s.casting.cast(SAM, cast), async {
                next(&mut sent, "LOAD").await;
                give_up();
            });
            assert!(matches!(got, Err(CastError::Stopped)), "{got:?}");
        }
        closed(&mut sent).await;
        s.casts_become(0).await;
        assert!(s.playback.live().is_empty());
    }
}

#[tokio::test]
async fn what_was_given_up_is_forgotten_in_time_and_kept_to_a_number_for_each_profile() {
    let s = setup().await;
    let named = |n: u128| Uuid::from_u128(n);
    let kept = || s.casting.state().given_up.len();
    s.casting.give_up_cast(FRIEND.profile, named(0));
    for n in 0..100 {
        s.casting.give_up_cast(SAM.profile, named(n));
    }
    assert_eq!(kept(), 33, "the last of Sam's, and the other profile's own");
    s.clock.advance(Duration::from_secs(300));
    s.casting.give_up_cast(SAM.profile, named(100));
    assert_eq!(kept(), 1);
}
