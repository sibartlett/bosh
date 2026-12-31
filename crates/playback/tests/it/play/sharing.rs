//! Session ownership and delivery across synchronized receivers.
use super::*;
use playback::ClientKind;

const GROUP: Uuid = Uuid::from_u128(800);
const RECEIVERS: [Uuid; 3] = [TV, PHONE, LAPTOP];

#[tokio::test]
async fn three_receivers_share_one_job_at_capacity_and_leave_independently() {
    let fake = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    let play = async |(device, kind)| {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        let mut r = s.request(browser());
        r.limits.streams = 1;
        r.client.kind = kind;
        let played = start_player(p, who, &r, ticket).await;
        assert_eq!(s.body(&played, "0.ts").await.unwrap(), "segment 0.ts");
        (ticket, played)
    };
    let players = futures_util::future::join_all(
        RECEIVERS.into_iter().zip([ClientKind::Browser, ClientKind::AirPlay, ClientKind::Jellyfin]).map(play),
    )
    .await;
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
    assert_eq!(fake.readers.lock().unwrap().iter().collect::<std::collections::HashSet<_>>().len(), 3);
    assert_eq!(p.conversions_now(), (1, 1));
    let [(a, first), (_, second), (_, third)] = players.as_slice() else { panic!() };
    assert_ne!(first.key, second.key);
    assert!(!p.frees_a_conversion(first.session, Limit::VideoConversions));
    p.disconnect_player(*a);
    assert!(matches!(p.stream(&first.key, "1.ts").await, Err(StreamError::Gone)));
    assert_eq!(s.body(second, "301.ts").await.unwrap(), "segment 301.ts");
    p.cancel_encoding(SAM, third.session).await;
    assert!(matches!(p.stream(&third.key, "1.ts").await, Err(StreamError::Gone)));
    assert_eq!(s.body(second, "2.ts").await.unwrap(), "segment 2.ts");
    assert!(p.frees_a_conversion(second.session, Limit::VideoConversions));
    s.report(sam_on(PHONE), second, 120_000, PlayState::Stopped).await.unwrap();
    assert_eq!(p.conversions_now(), (0, 0));
    assert!(fake.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn all_direct_needs_no_jobs() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    for device in RECEIVERS {
        let who = sam_on(device);
        let ticket = s.playback.reserve_player(GROUP, who, s.work, 0);
        let play = s.playback.play_synchronized(who, s.request(plays_it_all()), ticket).await.unwrap();
        assert_eq!(play.method, Method::Direct);
        assert!(matches!(s.playback.stream(&play.key, &play.entry).await, Ok(StreamAnswer::File { .. })));
    }
    assert_eq!(s.playback.conversions_now(), (0, 0));
    assert!(fake.jobs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn late_joins_tracks_quality_and_separate_groups() {
    let fake = Fake { second_audio: true, ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    capacity(p, 4).await;
    let base = s.request(DeviceProfile { subtitles: vec!["webvtt".into()], ..one_size() });
    let play = async |device, group, at, request| {
        let who = sam_on(device);
        let ticket = p.reserve_player(group, who, s.work, at);
        let played = start_player(p, who, &request, ticket).await;
        (ticket, played)
    };
    let (_, first) = play(TV, GROUP, 0, base.clone()).await;
    let text = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..base.clone() };
    let (ticket, mut late) = play(PHONE, GROUP, 900_000, text).await;
    assert_eq!(late.start_ms, 900_000);
    assert_eq!(late.subtitles.unwrap().delivery, Delivery::Beside);
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
    let small = PlayRequest { quality: Some(Quality::Fixed(QualityId::M2)), choose_quality: true, ..base.clone() };
    let (_, third) = play(LAPTOP, GROUP, 900_000, small.clone()).await;
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
    for (mut request, jobs) in [
        (small, 2),
        (PlayRequest { audio: Some(4), ..base.clone() }, 3),
        (PlayRequest { subtitles: SubtitlesAsked::Track(3), ..base.clone() }, 4),
        (
            PlayRequest {
                subtitles: SubtitlesAsked::Off,
                quality: Some(Quality::Original),
                choose_quality: true,
                ..base.clone()
            },
            4,
        ),
    ] {
        request.replaces = Some(late.session);
        late = start_player(p, sam_on(PHONE), &request, ticket).await;
        assert_eq!(fake.jobs.lock().unwrap().len(), jobs);
        for player in [&first, &third, &late] {
            assert_eq!(s.body(player, "225.ts").await.unwrap(), "segment 225.ts");
        }
    }
    assert_eq!(p.conversions_now(), (2, 2));
    play(Uuid::from_u128(51), Uuid::from_u128(801), 0, base).await;
    assert_eq!(p.conversions_now(), (3, 3));
    p.end_all().await;
    assert!(fake.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn permission_loss_cuts_one_response_and_a_repeat_gets_new_jobs() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    capacity(p, 3).await;
    let who = sam_on(TV);
    let other = Who { profile: ALEX, device: PHONE };
    let a = p.reserve_player(GROUP, who, s.work, 0);
    let b = p.reserve_player(GROUP, other, s.work, 0);
    let first = p.play_synchronized(who, s.request(browser()), a).await.unwrap();
    let second = p.play_synchronized(other, s.request(browser()), b).await.unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
    let StreamAnswer::Hls { body, .. } = p.stream(&second.key, "1.ts").await.unwrap() else { panic!() };
    assert_eq!(p.end_unseen(ALEX, &catalog::Access::nothing()).await, 1);
    assert!(body.try_collect::<Vec<_>>().await.is_err());
    assert!(p.stream(&second.key, "2.ts").await.is_err());
    assert_eq!(s.body(&first, "2.ts").await.unwrap(), "segment 2.ts");
    let c = p.reserve_player(GROUP, sam_on(LAPTOP), s.work, 0);
    let still = p.play_synchronized(sam_on(LAPTOP), s.request(browser()), c).await.unwrap();
    let next = p.renew_player(a, s.work, 0).unwrap();
    let repeated = p.play_synchronized(who, s.request(browser()), next).await.unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
    assert_ne!(repeated.key, first.key);
    assert_eq!(s.body(&still, "599.ts").await.unwrap(), "segment 599.ts");
    let next = p.renew_player(c, s.work, 0).unwrap();
    p.play_synchronized(sam_on(LAPTOP), s.request(browser()), next).await.unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn canceling_the_first_caller_during_creation_does_not_strand_its_job() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let fake = Fake { hold_create: Some(gate.clone()), max_jobs: 1, ..Fake::new(TOKEN) };
    let s = two_parts(&fake).await;
    let p = &s.playback;
    let a = p.reserve_player(GROUP, sam_on(TV), s.work, 0);
    let b = p.reserve_player(GROUP, sam_on(PHONE), s.work, 0);
    let mut first = Box::pin(p.play_synchronized(sam_on(TV), s.request(browser()), a));
    tokio::select! {
        _ = &mut first => panic!("the converter is blocked"),
        _ = async {while p.conversions_now()==(0,0){tokio::task::yield_now().await;}} => {}
    }
    let mut other = s.request(one_size());
    other.limits.streams = 1;
    assert!(matches!(
        p.play_synchronized(sam_on(PHONE), other, b).await,
        Err(PlayError::LimitReached { limit: Limit::VideoConversions, .. })
    ));
    drop(first);
    p.release_player(a);
    gate.add_permits(1);
    tokio::time::timeout(Duration::from_secs(5), async {
        while fake.jobs.lock().unwrap().is_empty() || !fake.running.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 1, "the second part was never posted");
    gate.add_permits(2);
    let second = p.play_synchronized(sam_on(PHONE), s.request(browser()), b).await.unwrap();
    assert_eq!(s.body(&second, "p1-0.ts").await.unwrap(), "segment 0.ts");
    p.discard(SAM, second.session).await;
    assert!(fake.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_joined_app_can_use_the_running_conversion_and_cancel_just_its_stream() {
    let fake = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    let mut request = s.request(browser());
    request.client.kind = ClientKind::AirPlay;
    let original = p.play(sam_on(TV), request.clone()).await.unwrap();
    s.report(sam_on(TV), &original, 90_000, PlayState::Playing).await.unwrap();
    let source = p.sources(SAM)[0];
    let (connection, _socket) = tokio::sync::watch::channel(());
    let sign_in = Uuid::from_u128(90);
    let (ticket, _) = p
        .join_player(GROUP, sam_on(PHONE), sign_in, connection, s.work, source.entry, 1, 90_000, Some((source, 90_000)))
        .unwrap();
    request.client.kind = ClientKind::Jellyfin;
    request.client.sign_in = Some(sign_in);
    let joined = p.play_synchronized(sam_on(PHONE), request.clone(), ticket).await.unwrap();
    p.cancel_encoding(SAM, joined.session).await;
    assert!(p.stream(&joined.key, "0.ts").await.is_err());
    assert_eq!(s.body(&original, "23.ts").await.unwrap(), "segment 23.ts");
    let retry = p.play_synchronized(sam_on(PHONE), request, ticket).await.unwrap();
    assert_ne!(joined.key, retry.key);
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
    assert_eq!(p.end_signed_out(&[sign_in].into_iter().collect()), 1);
    assert!(p.stream(&retry.key, "24.ts").await.is_err());
    assert_eq!(s.body(&original, "24.ts").await.unwrap(), "segment 24.ts");
}

#[tokio::test]
async fn a_lost_job_releases_capacity_before_the_other_player_retries() {
    let fake = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    let [a, b] = [TV, PHONE].map(|d| p.reserve_player(GROUP, sam_on(d), s.work, 0));
    let first = p.play_synchronized(sam_on(TV), s.request(browser()), a).await.unwrap();
    let second = p.play_synchronized(sam_on(PHONE), s.request(browser()), b).await.unwrap();
    fake.running.lock().unwrap().clear();
    assert!(matches!(p.stream(&first.key, "7.ts").await, Err(StreamError::Gone)));
    assert_eq!(p.conversions_now(), (0, 0));
    let retry = p.play_synchronized(sam_on(TV), s.request(browser()), a).await.unwrap();
    assert!(matches!(p.stream(&second.key, "8.ts").await, Err(StreamError::Gone)));
    p.play_synchronized(sam_on(PHONE), s.request(browser()), b).await.unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
    assert_eq!(s.body(&retry, "8.ts").await.unwrap(), "segment 8.ts");
}

#[tokio::test]
async fn a_seek_back_into_an_expired_part_remakes_it_once_for_both_readers() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let p = &s.playback;
    let [a, b] = [TV, PHONE].map(|d| p.reserve_player(GROUP, sam_on(d), s.work, 0));
    let first = p.play_synchronized(sam_on(TV), s.request(one_size()), a).await.unwrap();
    let second = p.play_synchronized(sam_on(PHONE), s.request(one_size()), b).await.unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
    fake.running.lock().unwrap().retain(|id| id != "job1");
    let (one, two) = tokio::join!(s.body(&first, "p1-9.ts"), s.body(&second, "p1-44.ts"));
    assert_eq!(one.unwrap(), "segment 9.ts");
    assert_eq!(two.unwrap(), "segment 44.ts");
    assert_eq!(fake.jobs.lock().unwrap().len(), 3);
    p.release_player(a);
    assert_eq!(s.body(&second, "p1-11.ts").await.unwrap(), "segment 11.ts");
    p.end_all().await;
    assert!(fake.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_restarted_transcoder_rejects_the_old_start_and_keeps_the_new_one() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let old = Fake { hold_create: Some(gate.clone()), max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup(Some(old.clone())).await;
    let p = &s.playback;
    let [a, b] = [TV, PHONE].map(|d| p.reserve_player(GROUP, sam_on(d), s.work, 0));
    let mut start = Box::pin(p.play_synchronized(sam_on(TV), s.request(browser()), a));
    tokio::select! {
        _ = &mut start => panic!("old job is blocked"),
        _ = async { while p.conversions_now() == (0, 0) { tokio::task::yield_now().await; } } => {}
    }
    let new = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let addr = new.clone().serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    s.transcoders.set(Some(Transcoder::connect(url, TOKEN).await.unwrap()));
    let current = p.play_synchronized(sam_on(PHONE), s.request(browser()), b).await.unwrap();
    gate.add_permits(1);
    assert!(matches!(start.await, Err(PlayError::Unavailable(_))));
    let retry = p.play_synchronized(sam_on(TV), s.request(browser()), a).await.unwrap();
    assert_eq!(new.jobs.lock().unwrap().len(), 1);
    for player in [&current, &retry] {
        assert_eq!(s.body(player, "7.ts").await.unwrap(), "segment 7.ts");
    }
}

#[tokio::test]
async fn a_failed_fetch_allows_a_fresh_job_without_cutting_off_a_peer() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    capacity(p, 2).await;
    let [a, b] = [TV, PHONE].map(|d| p.reserve_player(GROUP, sam_on(d), s.work, 0));
    let first = p.play_synchronized(sam_on(TV), s.request(browser()), a).await.unwrap();
    let second = p.play_synchronized(sam_on(PHONE), s.request(browser()), b).await.unwrap();
    assert!(matches!(p.stream(&first.key, "598.ts").await, Err(StreamError::Unavailable(_))));
    let retry = p.play_synchronized(sam_on(TV), s.request(browser()), a).await.unwrap();
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
    assert_eq!(s.body(&second, "7.ts").await.unwrap(), "segment 7.ts");
    assert_eq!(s.body(&retry, "9.ts").await.unwrap(), "segment 9.ts");
    p.end_all().await;
    assert!(fake.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn readers_at_different_sizes_pay_per_producer_and_rejoin_at_capacity() {
    let release = Arc::new(tokio::sync::Barrier::new(2));
    let fake = Fake { hold_release: Some(release.clone()), ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    capacity(p, 2).await;
    let play = async |device| {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        start_player(p, who, &s.request(browser()), ticket).await
    };
    let a = play(TV).await;
    let b = play(PHONE).await;
    s.body(&a, "0.ts").await.unwrap();
    s.body(&b, "v1-0.ts").await.unwrap();
    assert_eq!(p.conversions_now(), (2, 2));
    assert!(p.frees_a_conversion(b.session, Limit::VideoConversions));
    capacity(p, 1).await;
    let c = play(LAPTOP).await;
    assert_eq!(s.body(&c, "v1-1.ts").await.unwrap(), "segment v1-1.ts");
    p.discard(SAM, b.session).await;
    assert_eq!(p.conversions_now(), (2, 2));
    let mut cancel = Box::pin(p.cancel_encoding(SAM, c.session));
    tokio::select! {
        _ = &mut cancel => panic!("the unused size is still running"),
        _ = release.wait() => {}
    }
    assert!(tokio::time::timeout(Duration::from_millis(50), &mut cancel).await.is_err());
    release.wait().await;
    cancel.await;
    assert_eq!(p.conversions_now(), (1, 1));
    assert_eq!(s.body(&a, "1.ts").await.unwrap(), "segment 1.ts");
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_reader_error_does_not_poison_a_working_conversion() {
    let fake = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    for device in RECEIVERS {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        let a = start_player(p, who, &s.request(browser()), ticket).await;
        assert_eq!(s.body(&a, "1.ts").await.unwrap(), "segment 1.ts");
        for file in ["594.ts", "595.ts", "596.ts", "597.ts"] {
            assert!(matches!(p.stream(&a.key, file).await, Err(StreamError::Unavailable(_))));
        }
    }
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn missing_fmp4_parts_only_release_capacity_after_all_are_gone() {
    let fake = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let s = two_parts(&fake).await;
    let p = &s.playback;
    let mut profile = browser();
    profile.hls.as_mut().unwrap().segments = vec![Segments::Fmp4];
    let play = async |device| {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        start_player(p, who, &s.request(profile.clone()), ticket).await
    };
    let a = play(TV).await;
    let b = play(PHONE).await;
    fake.running.lock().unwrap().retain(|id| id != "job1");
    assert!(matches!(p.stream(&a.key, "p1-0.m4s").await, Err(StreamError::Gone)));
    assert_eq!(p.conversions_now(), (1, 1));
    assert_eq!(s.body(&b, "p2-0.m4s").await.unwrap(), "segment 0.m4s");
    fake.running.lock().unwrap().clear();
    assert!(matches!(p.stream(&b.key, "p2-1.m4s").await, Err(StreamError::Gone)));
    assert_eq!(p.conversions_now(), (0, 0));
    let c = play(LAPTOP).await;
    assert_eq!(s.body(&c, "p2-0.m4s").await.unwrap(), "segment 0.m4s");
}

#[tokio::test]
async fn matching_copy_requests_share_only_when_the_transcoder_encodes_video() {
    for encode in [true, false] {
        let fake = Fake { max_jobs: if encode { 1 } else { 2 }, ..Fake::new(TOKEN) };
        *fake.copies_converted.lock().unwrap() = encode;
        let s = setup(Some(fake.clone())).await;
        let p = &s.playback;
        let play = async |device| {
            let who = sam_on(device);
            let ticket = p.reserve_player(GROUP, who, s.work, 0);
            let mut profile = plays_it_all();
            profile.containers.clear();
            let player = start_player(p, who, &s.request(profile), ticket).await;
            assert_eq!(player.method, Method::Remux);
            s.body(&player, "0.ts").await.unwrap();
        };
        tokio::join!(play(TV), play(PHONE));
        assert_eq!(p.conversions_now(), if encode { (1, 1) } else { (2, 0) });
        assert_eq!(fake.jobs.lock().unwrap().len(), if encode { 1 } else { 2 });
    }
}

#[tokio::test]
async fn an_unexpected_encode_can_fall_back_to_a_direct_copy() {
    let fake = Fake::new(TOKEN);
    *fake.copies_converted.lock().unwrap() = true;
    let s = setup(Some(fake.clone())).await;
    let older = s.older_mp4().await;
    s.playback.change_settings(|settings| settings.convert_video = false).await.unwrap();
    let mut profile = plays_it_all();
    profile.containers = vec!["mp4".into()];
    let played = s.play(sam_on(TV), profile).await.unwrap();
    assert_eq!((played.method, played.copy), (Method::Direct, older));
    assert!(fake.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_canceled_start_at_capacity_can_be_replaced_by_its_device() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let fake = Fake { hold_create: Some(gate.clone()), max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    let mut old = Box::pin(s.play(sam_on(TV), browser()));
    tokio::select! {
        _ = &mut old => panic!("creation is blocked"),
        _ = async {while p.conversions_now()==(0,0){tokio::task::yield_now().await;}} => {}
    }
    drop(old);
    let mut next = Box::pin(s.play(sam_on(TV), one_size()));
    assert!(tokio::time::timeout(Duration::from_millis(50), &mut next).await.is_err());
    gate.add_permits(2);
    let new = next.await.unwrap();
    assert_eq!(s.body(&new, "0.ts").await.unwrap(), "segment 0.ts");
    assert_eq!(fake.running.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_failed_shared_start_releases_the_slot_before_both_try_another_copy() {
    let fake = Fake { max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup_files(Some(fake.clone()), &["Heat (1995) - unencodable.mkv"], &[]).await;
    let older = s.older_mp4().await;
    let p = &s.playback;
    let play = async |device| {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        let player = start_player(p, who, &s.request(browser()), ticket).await;
        assert_eq!(player.copy, older);
        assert_eq!(s.body(&player, "0.ts").await.unwrap(), "segment 0.ts");
    };
    tokio::join!(play(TV), play(PHONE));
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_fallback_can_share_the_last_slot_when_a_peer_retries_the_bad_copy() {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let fake = Fake { hold_create: Some(gate.clone()), max_jobs: 1, ..Fake::new(TOKEN) };
    let s = setup_files(Some(fake.clone()), &["Heat (1995) - unencodable.mkv"], &[]).await;
    let older = s.older_mp4().await;
    let p = &s.playback;
    let play = async |device| {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        start_player(p, who, &s.request(browser()), ticket).await
    };
    let mut first = Box::pin(play(TV));
    let mut second = Box::pin(play(PHONE));
    let wait_for = async |n| {
        while p.conversions_now().0 != n {
            tokio::task::yield_now().await;
        }
    };
    // Stop polling the first player while its bad copy fails. Let the
    // second player claim the same slot before the first tries the fallback.
    tokio::select! {
        _ = &mut first => panic!("creation is blocked"),
        _ = wait_for(1) => {}
    }
    gate.add_permits(1);
    tokio::time::timeout(Duration::from_secs(5), wait_for(0)).await.unwrap();
    tokio::select! {
        _ = &mut second => panic!("creation is blocked"),
        _ = wait_for(1) => {}
    }
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut first).await.is_err());
    gate.add_permits(3);
    let (a, b) = tokio::join!(first, second);
    for player in [a, b] {
        assert_eq!(player.copy, older);
        assert_eq!(s.body(&player, "0.ts").await.unwrap(), "segment 0.ts");
    }
    assert_eq!(fake.jobs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_retry_at_capacity_preserves_the_original_until_the_switch_is_confirmed() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let p = &s.playback;
    capacity(p, 2).await;
    let who = sam_on(TV);
    let original = s.play(who, browser()).await.unwrap();
    let ticket = p.reserve_player(GROUP, who, s.work, 0);
    let first = p.play_synchronized(who, s.request(one_size()), ticket).await.unwrap();
    let retry = p.play_synchronized(who, s.request(browser()), ticket).await.unwrap();
    assert!(p.stream(&first.key, "0.ts").await.is_err());
    assert_eq!(s.body(&original, "2.ts").await.unwrap(), "segment 2.ts");
    assert_eq!(s.body(&retry, "0.ts").await.unwrap(), "segment 0.ts");
    assert_eq!(p.conversions_now(), (2, 2));
}

#[tokio::test]
async fn a_retry_during_deletion_waits_for_the_slot() {
    for (device, answered) in [(TV, false), (PHONE, false), (TV, true)] {
        let create = Arc::new(tokio::sync::Semaphore::new(0));
        let release = Arc::new(tokio::sync::Barrier::new(2));
        let fake = Fake {
            hold_create: Some(create.clone()),
            hold_release: Some(release.clone()),
            max_jobs: 1,
            ..Fake::new(TOKEN)
        };
        let s = setup(Some(fake.clone())).await;
        let p = &s.playback;
        *fake.copies_converted.lock().unwrap() = true;
        let mut profile = plays_it_all();
        profile.containers.clear();
        let mut old = Box::pin(s.play(sam_on(TV), if answered { profile } else { browser() }));
        tokio::select! {
            _ = &mut old => panic!("creation is blocked"),
            _ = async {while p.conversions_now()==(0,0){tokio::task::yield_now().await;}} => {}
        }
        if answered {
            // Let the worker publish the effective remux plan without
            // polling the caller through registration.
            create.add_permits(1);
            while p.conversions_now() != (1, 1) {
                tokio::task::yield_now().await;
            }
        }
        drop(old);
        create.add_permits(2);
        release.wait().await;
        if !answered {
            assert_eq!(p.conversions_now(), (1, 1));
        }
        let mut next = Box::pin(s.play(sam_on(device), one_size()));
        assert!(tokio::time::timeout(Duration::from_millis(50), &mut next).await.is_err());
        assert_eq!(fake.jobs.lock().unwrap().len(), 1);
        release.wait().await;
        let new = next.await.unwrap();
        assert_eq!(s.body(&new, "0.ts").await.unwrap(), "segment 0.ts");
        assert_eq!(fake.running.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_solo_quality_switch_keeps_the_playing_stream_until_confirmation() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let p = &s.playback;
    capacity(p, 1).await;
    let who = sam_on(TV);
    let old = s.play(who, browser()).await.unwrap();
    let request = PlayRequest { replaces: Some(old.session), keep_previous: true, ..s.request(one_size()) };
    let next = p.play(who, request).await.unwrap();
    assert_eq!(s.body(&old, "2.ts").await.unwrap(), "segment 2.ts");
    assert_eq!(p.conversions_now(), (2, 2));
    // A different device can replace the new stream, but the original
    // still needs the only slot until the switch is confirmed.
    let takeover = || PlayRequest { replaces: Some(next.session), keep_previous: true, ..s.request(one_size()) };
    assert!(matches!(
        p.play(sam_on(PHONE), takeover()).await,
        Err(PlayError::LimitReached { limit: Limit::VideoConversions, sessions }) if sessions == [old.session]
    ));
    assert_eq!(s.body(&old, "3.ts").await.unwrap(), "segment 3.ts");
    s.report(who, &next, 1000, PlayState::Playing).await.unwrap();
    assert!(p.stream(&old.key, "3.ts").await.is_err());
    assert_eq!(p.conversions_now(), (1, 1));
    let moved = p.play(sam_on(PHONE), takeover()).await.unwrap();
    assert_eq!(s.body(&moved, "0.ts").await.unwrap(), "segment 0.ts");
    assert!(matches!(p.stream(&next.key, "0.ts").await, Err(StreamError::Gone)));
}

#[tokio::test]
async fn cancel_after_a_cached_switch_waits_for_the_old_producer() {
    let release = Arc::new(tokio::sync::Barrier::new(2));
    let fake = Fake { hold_release: Some(release.clone()), ..Fake::new(TOKEN) };
    let s = setup(Some(fake.clone())).await;
    let p = &s.playback;
    capacity(p, 2).await;
    let start = async |device| {
        let who = sam_on(device);
        let ticket = p.reserve_player(GROUP, who, s.work, 0);
        start_player(p, who, &s.request(browser()), ticket).await
    };
    let a = start(TV).await;
    let b = start(PHONE).await;
    s.body(&a, "0.ts").await.unwrap();
    s.body(&b, "v1-0.ts").await.unwrap();
    let request = Context::system().new_request_id();
    request.scope(s.body(&b, "0.ts")).await.unwrap();
    release.wait().await;
    let mut cancel = Box::pin(p.cancel_encoding(SAM, b.session));
    assert!(tokio::time::timeout(Duration::from_millis(50), &mut cancel).await.is_err());
    release.wait().await;
    cancel.await;
    assert_eq!(s.body(&a, "1.ts").await.unwrap(), "segment 1.ts");
    let stop = Context::system().new_request_id();
    let ((), ()) = tokio::join!(stop.scope(p.discard(SAM, a.session)), async {
        release.wait().await;
        release.wait().await;
    });
    assert_eq!(*fake.release_requests.lock().unwrap(), [request.to_string(), stop.to_string()]);
    assert!(fake.running.lock().unwrap().is_empty());
}
