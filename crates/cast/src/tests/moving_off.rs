//! What follows a title cast to a device, as it starts there: it goes along
//! with the title moved off just then, within the limits as they are by then.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use playback::{Playback, Who};
use uuid::Uuid;

use super::cast_device::fake_device;
use super::{SAM, cast_device, setup};
use crate::{Cast, Casting};

/// Reads limits as playback does each time it checks what a queue may hold,
/// and moves the title cast to a browser at the first read after a device is
/// seen to play it: the person is as quick as the server lets them be.
struct MovesAtOnce {
    playback: Playback,
    casting: Casting,
    work: Uuid,
    moved: Mutex<Option<Uuid>>,
    asked: AtomicBool,
}

impl MovesAtOnce {
    /// Moves it, unless it was moved or doesn't play on a device yet.
    async fn moves(&self) {
        let Some(session) = self.casting.sessions(SAM.account).first().map(|there| there.session) else { return };
        if self.asked.swap(true, Ordering::SeqCst) {
            return;
        }
        let queued = playback::Queued { queue_from: Some(session), ..Default::default() };
        let request = playback::PlayRequest { queued, ..super::browsers(self.work) };
        let who = Who { profile: SAM.profile, device: Uuid::from_u128(77) };
        let here = self.playback.play(who, request).await.unwrap().session;
        *self.moved.lock().unwrap() = Some(here);
    }
}

impl playback::LimitsNow for MovesAtOnce {
    fn access<'a>(&'a self, _: Uuid) -> Pin<Box<dyn Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        Box::pin(async move {
            self.moves().await;
            Ok(catalog::Access::everything())
        })
    }
}

/// The rest of a list goes with its first title, however soon that moves
/// off the device (#482).
#[tokio::test]
async fn a_lists_rest_goes_with_a_title_moved_off_as_soon_as_it_plays() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let moves = Arc::new(MovesAtOnce {
        playback: s.playback.clone(),
        casting: s.casting.clone(),
        work: s.work,
        moved: Mutex::default(),
        asked: AtomicBool::default(),
    });
    s.playback.set_limits(moves.clone());
    let cast = Cast { then: Some(vec![s.work, s.work]), ..s.cast(&tv) };
    let there = s.casting.cast(SAM, cast).await.unwrap().session;
    super::next(&mut sent, "LOAD").await;
    moves.moves().await;
    let here = moves.moved.lock().unwrap().expect("it moved");
    assert_ne!(here, there);
    let queue = s.playback.queue(here).await.unwrap();
    assert_eq!(queue.next.iter().map(|e| (e.work, e.from_list)).collect::<Vec<_>>(), vec![(s.work, true); 2]);
}

/// Everything, until a device plays; nothing from then on.
struct TightenedAsItPlays(Casting);

impl playback::LimitsNow for TightenedAsItPlays {
    fn access<'a>(&'a self, _: Uuid) -> Pin<Box<dyn Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        let plays = !self.0.sessions(SAM.account).is_empty();
        let access = if plays { catalog::Access::nothing() } else { catalog::Access::everything() };
        Box::pin(std::future::ready(Ok(access)))
    }
}

/// Limits changed while the device started hide the titles read before.
#[tokio::test]
async fn a_lists_rest_is_hidden_when_the_limits_change_as_the_device_starts() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.playback.set_limits(Arc::new(TightenedAsItPlays(s.casting.clone())));
    let cast = Cast { then: Some(vec![s.work, s.work]), ..s.cast(&tv) };
    let there = s.casting.cast(SAM, cast).await.unwrap().session;
    super::next(&mut sent, "LOAD").await;
    let summary = s.playback.queue_summary(there).unwrap();
    assert_eq!((summary.count, summary.first.is_none()), (0, true));
}
