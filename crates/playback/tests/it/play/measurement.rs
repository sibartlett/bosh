//! Time from concurrent play requests to a full first segment at each receiver.
use super::*;
use context::{Clock, SystemClock};
use tokio::sync::watch;

#[tokio::test]
#[ignore = "requires a local bosh-transcoder, FFmpeg and FFprobe"]
async fn synchronized_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let movie = dir.path().join("movie.mkv");
    generate(&movie, "640x360", "32");
    let transcoders = Transcoders::new();
    let (stop, stopping) = watch::channel(false);
    let managed = playback::Managed::new(
        std::env::var_os("BOSH_TEST_TRANSCODER").unwrap().into(),
        dir.path().join("work"),
        Arc::new(|_| {}),
    );
    let running = tokio::spawn(managed.run(Context::system(), transcoders.clone(), stopping));
    let mut changes = transcoders.changes();
    tokio::time::timeout(Duration::from_secs(90), changes.wait_for(Option::is_some)).await.unwrap().unwrap();
    let service = transcoders.current().unwrap();
    for expected in [1, 1, 1, 2, 0] {
        // Run before direct play puts background probes on hold.
        if expected == 0 {
            let ladder = dir.path().join("adaptive.mkv");
            generate(&ladder, "960x540", "96");
            for limit in [2, 1] {
                adaptive(&service, &ladder, limit).await;
            }
        }
        let s = fixture::with_input(
            None,
            &["Movie (2000).mkv"],
            &[],
            Some((service.clone(), std::fs::read(&movie).unwrap())),
        )
        .await;
        let p = &s.playback;
        p.set_settings(playback::Settings { streams: Some(4), video_conversions: Some(4), ..Default::default() })
            .await
            .unwrap();
        let before = service.status().await.unwrap().counters;
        let clock = SystemClock::new();
        let read = async |id| {
            let who = sam_on(Uuid::from_u128(id));
            let ticket = p.reserve_player(Uuid::from_u128(77), who, s.work, 0);
            let mut profile = browser();
            let fmp4 = expected == 2 && id == 13;
            profile.hls.as_mut().unwrap().segments = vec![if fmp4 { Segments::Fmp4 } else { Segments::Ts }];
            if expected == 0 {
                profile.containers = vec!["mkv".into()];
                profile.video[0].codec = "mpeg4".into();
            }
            let played = p.play_synchronized(who, s.request(profile), ticket).await.unwrap();
            if expected == 0 {
                assert_eq!(played.method, Method::Direct);
                assert!(matches!(p.stream(&played.key, &played.entry).await.unwrap(), StreamAnswer::File { .. }));
                return None;
            }
            assert!(played.method.converts_video());
            let file = if fmp4 { "0.m4s" } else { "0.ts" };
            let StreamAnswer::Hls { body, .. } = p.stream(&played.key, file).await.unwrap() else { panic!() };
            let chunks: Vec<bytes::Bytes> = body.try_collect().await.unwrap();
            assert!(!chunks.concat().is_empty());
            Some(clock.elapsed().as_millis())
        };
        let times = futures_util::future::join_all([11, 12, 13].map(read)).await;
        let times = times.into_iter().flatten().collect::<Vec<_>>();
        let after = service.status().await.unwrap().counters;
        eprintln!(
            "first segment ms {times:?}, jobs {}, processes {}",
            after.jobs_created - before.jobs_created,
            after.processes_started - before.processes_started
        );
        assert_eq!(after.jobs_created - before.jobs_created, expected);
        assert_eq!(after.processes_started - before.processes_started, expected);
        p.end_all().await;
        assert!(service.status().await.unwrap().jobs.is_empty());
    }
    stop.send(true).unwrap();
    running.await.unwrap();
}

fn generate(movie: &std::path::Path, size: &str, duration: &str) {
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc2=size={size}:rate=24"),
                "-t",
                duration,
                "-c:v",
                "mpeg4",
                "-q:v",
                "3"
            ])
            .arg(movie)
            .status()
            .unwrap()
            .success()
    );
}

async fn adaptive(service: &Transcoder, movie: &std::path::Path, limit: u32) {
    let s =
        fixture::with_input(None, &["Movie (2000).mkv"], &[], Some((service.clone(), std::fs::read(movie).unwrap())))
            .await;
    let p = &s.playback;
    p.set_settings(playback::Settings { streams: Some(limit), video_conversions: Some(limit), ..Default::default() })
        .await
        .unwrap();
    let before = service.status().await.unwrap().counters;
    let start = async |device| {
        let who = sam_on(device);
        let ticket = p.reserve_player(Uuid::from_u128(79), who, s.work, 0);
        let mut profile = browser();
        profile.hls.as_mut().unwrap().segments = vec![Segments::Ts];
        let player = start_player(p, who, &s.request(profile), ticket).await;
        assert!(player.adaptive);
        player
    };
    let (a, b) = tokio::join!(start(TV), start(PHONE));
    let segment = async |player: &Played, file: String| {
        let StreamAnswer::Hls { body, .. } = p.stream(&player.key, &file).await.unwrap() else { panic!() };
        let data: Vec<bytes::Bytes> = body.try_collect().await.unwrap();
        assert!(!data.concat().is_empty());
    };
    let mut peak = 0;
    for n in 0..4 {
        segment(&a, format!("{n}.ts")).await;
        let small = format!("v1-{n}.ts");
        if limit == 1 {
            assert!(matches!(p.stream(&b.key, &small).await, Err(StreamError::Unavailable(_))));
            segment(&b, format!("{n}.ts")).await;
        } else {
            segment(&b, small).await;
        }
        let now = service.status().await.unwrap();
        peak = peak.max(now.running_processes);
        assert_eq!(p.conversions_now(), (limit as usize, limit as usize));
    }
    segment(&b, "4.ts".into()).await;
    assert_eq!(p.conversions_now(), (1, 1));
    // A cached segment can arrive while the obsolete encoder stops.
    let after = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let now = service.status().await.unwrap();
            if now.running_processes <= 1 {
                break now;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let starts = after.counters.processes_started - before.processes_started;
    eprintln!("adaptive slots {limit}, starts {starts}, peak {peak}, after convergence {}", after.running_processes);
    assert_eq!(after.counters.jobs_created - before.jobs_created, 1);
    assert_eq!(starts, u64::from(limit));
    assert_eq!(peak, limit);
    p.discard(SAM, b.session).await;
    segment(&a, "5.ts".into()).await;
    p.end_all().await;
    assert!(service.status().await.unwrap().jobs.is_empty());
}
