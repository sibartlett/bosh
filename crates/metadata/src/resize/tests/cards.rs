use super::*;

pub(super) async fn check_cards(resizer: &Resizer, original: &[u8]) -> u64 {
    let hash = hash_of(original);
    let mut bytes = 0;
    for width in CARD_WIDTHS {
        let ask = ask(*width);
        let card = resizer.made(&hash, &ask, unread()).await.unwrap().unwrap();
        let fresh = Resizer::uncached().bytes(original.to_vec(), &ask).await.unwrap();
        assert_eq!(picture::read(&card.bytes).map(|(_, w, _)| w), Some(*width));
        assert_eq!(card, fresh);
        bytes += card.bytes.len() as u64;
    }
    bytes
}

#[tokio::test]
async fn both_cards_keep_orientation_and_alpha() {
    for poster in [on_its_side(&jpeg_of(900, 600)), png_of(640, 320, true)] {
        let dir = tempfile::tempdir().unwrap();
        let resizer = Resizer::new(context(), dir.path(), CpuPool::new(2));
        let original = poster.clone();
        resizer.prepare(&hash_of(&poster), seen_size(&poster).unwrap(), CARD_WIDTHS, move || async move {
            Ok(Some(original))
        });
        resizer.prepared().await;
        check_cards(&resizer, &poster).await;
    }
}

#[tokio::test]
async fn only_missing_cards_are_made_even_when_a_request_finishes_during_load() {
    let dir = tempfile::tempdir().unwrap();
    let resizer = Resizer::new(context(), dir.path(), CpuPool::new(2));
    let poster = jpeg_of(640, 960);
    let hash = hash_of(&poster);
    let original = poster.clone();
    let (started, loading) = tokio::sync::oneshot::channel();
    let (finish, resume) = tokio::sync::oneshot::channel();
    resizer.prepare(&hash, (640, 960), CARD_WIDTHS, move || async move {
        started.send(()).unwrap();
        resume.await.unwrap();
        Ok(Some(original))
    });
    loading.await.unwrap();
    let large = resizer.bytes(poster.clone(), &ask(480)).await.unwrap();
    finish.send(()).unwrap();
    resizer.prepared().await;
    let written = check_cards(&resizer, &poster).await;
    assert_eq!(resizer.inner.written.load(Ordering::Relaxed), written);

    std::fs::remove_file(resizer.path_of(large.variant.as_ref().unwrap()).unwrap()).unwrap();
    let original = poster.clone();
    resizer.prepare(&hash, (640, 960), CARD_WIDTHS, move || async move { Ok(Some(original)) });
    resizer.prepared().await;
    assert_eq!(check_cards(&resizer, &poster).await, written);
    assert_eq!(resizer.inner.written.load(Ordering::Relaxed), written + large.bytes.len() as u64);

    let (read, loaded) = tokio::sync::oneshot::channel();
    resizer.prepare(&hash, (640, 960), CARD_WIDTHS, move || async move {
        let _ = read.send(());
        Ok(None)
    });
    resizer.prepared().await;
    assert!(loaded.await.is_err(), "no read with both already cached");
}

#[tokio::test]
async fn bad_cards_fall_back_individually_and_release_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let resizer = Resizer::new(context(), dir.path(), CpuPool::new(2));
    let poster = jpeg_of(640, 960);
    let hash = hash_of(&poster);
    let (read, loaded) = tokio::sync::oneshot::channel();
    resizer.prepare(&hash, (6000, 4001), CARD_WIDTHS, move || async move {
        let _ = read.send(());
        Ok(None)
    });
    resizer.prepared().await;
    assert!(loaded.await.is_err(), "over the pixel limit");

    for bad in [poster[..400].to_vec(), panicking(640, 960)] {
        let original = bad.clone();
        let hash = hash_of(&bad);
        resizer.prepare(&hash, (640, 960), CARD_WIDTHS, move || async move { Ok(Some(original)) });
        resizer.prepared().await;
        for width in CARD_WIDTHS {
            assert!(resizer.has_failed(&format!("{hash}-w{width}-q90-b0-a")));
            assert_eq!(resizer.bytes(bad.clone(), &ask(*width)).await.unwrap(), Made::stored(bad.clone()));
        }
    }
    assert_eq!(resizer.inner.permits.available_permits(), AT_ONCE);
    assert_eq!(resizer.inner.written.load(Ordering::Relaxed), 0);

    // A request already has the other turn. Both widths still get made.
    let _busy = resizer.inner.permits.acquire().await.unwrap();
    let original = poster.clone();
    resizer.prepare(&hash, (640, 960), CARD_WIDTHS, move || async move { Ok(Some(original)) });
    resizer.prepared().await;
    check_cards(&resizer, &poster).await;
}

#[test]
fn a_second_card_must_fit_beside_the_first_output() {
    let plan = plan(640, 960, &ask(480)).unwrap();
    let limit = MAX_HELD - held(0, (480, 720), true);
    let size = |used| target((640, 960), Orientation::NoTransforms, plan, used, true);
    assert_eq!(size(limit).unwrap(), (480, 720));
    assert!(matches!(size(limit + 1), Err(RenderError::TooLarge)));
}

#[tokio::test]
async fn canceled_requests_leave_unread_posters_and_free_their_turns() {
    use futures_util::FutureExt;

    // Without a disk cache the only waits are for a read or resize turn.
    let resizer = Resizer::uncached();
    let poster = jpeg_of(640, 960);
    let hash = hash_of(&poster);
    resizer.remember(&hash, Size { width: 640, height: 960, written: false });
    let held = resizer.inner.permits.acquire_many(2).await.unwrap();
    let reads = AtomicUsize::new(0);
    let load = || async {
        reads.fetch_add(1, Ordering::Relaxed);
        Ok(Some(poster.clone()))
    };
    let widths = [ask(160), ask(240), ask(480)];
    let mut waiting = widths.iter().map(|width| Box::pin(resizer.made(&hash, width, load()))).collect::<Vec<_>>();
    for request in &mut waiting {
        assert!(request.now_or_never().is_none());
    }
    assert_eq!(reads.load(Ordering::Relaxed), 2);
    drop(waiting);
    drop(held);
    assert_eq!(resizer.inner.reading.available_permits(), 2);
    assert_eq!(resizer.inner.permits.available_permits(), 2);
    assert!(resizer.made(&hash, &ask(480), unread()).await.is_err());
    assert_eq!(resizer.made(&hash, &ask(480), async { Ok(None) }).await.unwrap(), None);
    let made = resizer.made(&hash, &ask(480), load()).await.unwrap().unwrap();
    assert_eq!(reads.load(Ordering::Relaxed), 3);
    assert_eq!(picture::read(&made.bytes), Some((Format::Jpeg, 480, 720)));
}
