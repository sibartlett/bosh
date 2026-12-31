use super::*;

/// A movie, scanned and probed (an hour of HEVC and AAC in Matroska), and
/// playback with the fake transcoder, or none.
pub(crate) async fn setup(transcoder: Option<Fake>) -> Setup {
    setup_with(transcoder, &[]).await
}

/// The setup, with `beside` (subtitle files) beside the movie.
pub(super) async fn setup_with(transcoder: Option<Fake>, beside: &[&str]) -> Setup {
    setup_files(transcoder, &["Heat (1995).mkv"], beside).await
}

/// The setup, the movie's folder holding `files` (each the same hour), with
/// `beside` (subtitle files) beside the first.
pub(super) async fn setup_files(transcoder: Option<Fake>, files: &[&str], beside: &[&str]) -> Setup {
    with_input(transcoder, files, beside, None).await
}

pub(super) async fn with_input(
    transcoder: Option<Fake>,
    files: &[&str],
    beside: &[&str],
    real: Option<(Transcoder, Vec<u8>)>,
) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let full = media.path().join("Heat (1995)").join(files[0]);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    let (service, bytes) = match real {
        None => (None, (0..200_000u32).map(|n| (n % 251) as u8).collect()),
        Some((service, bytes)) => (Some(service), bytes),
    };
    for name in files {
        let path = full.with_file_name(name);
        std::fs::write(&path, &bytes).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    }
    for name in beside {
        let path = full.with_file_name(name);
        std::fs::write(&path, b"1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    }
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(added.locations[0].id, || false).await.unwrap();

    let probing = if let Some(service) = &service {
        Transcoders::fixed(service.clone())
    } else {
        let given = transcoder.as_ref().map(|f| (f.videos.clone(), f.audios.clone(), f.ends.clone()));
        let (videos, audios, ends) = given.unwrap_or_default();
        let prober_fake = Fake {
            videos,
            audios,
            ends,
            second_audio: transcoder.as_ref().is_some_and(|f| f.second_audio),
            ..Fake::new(TOKEN)
        };
        let addr = prober_fake.clone().serve().await;
        let url = Url::parse(&format!("http://{addr}/")).unwrap();
        Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap())
    };
    let prober = Prober::new(catalog.clone(), connections.clone(), probing);
    assert_eq!(prober.probe(None, || false).await.unwrap().probed, files.len());
    prober.recount_durations().await.unwrap();

    let transcoders = match &transcoder {
        Some(fake) => {
            let addr = fake.clone().serve().await;
            let url = Url::parse(&format!("http://{addr}/")).unwrap();
            Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap())
        }
        None => service.map(Transcoders::fixed).unwrap_or_default(),
    };
    let playback = Playback::new(context, db.clone(), catalog.clone(), connections, transcoders.clone());
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    Setup { _dir: dir, media, clock, db, catalog, playback, transcoders, fake: transcoder, work, bytes }
}

pub(super) async fn start_player(p: &Playback, who: Who, request: &PlayRequest, ticket: Uuid) -> Played {
    let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
    assert!(p.started_player(ticket, Some(played.session)));
    played
}

pub(super) async fn capacity(p: &Playback, n: u32) {
    p.set_settings(playback::Settings { streams: Some(n), video_conversions: Some(n), ..Default::default() })
        .await
        .unwrap();
}
