//! Playing a scanned and probed movie: the decision, the session and its
//! streams, reports and the progress they leave, and the limits, with a
//! fake transcoder, against a real catalog.

#![allow(clippy::unwrap_used)]

use crate::common;

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, MarkerKind, NewLibrary, NewLocation};
use common::Fake;
use context::{Context, ManualClock, SeededRandom};
use futures_util::TryStreamExt;
use playback::profile::{DeviceProfile, Hdr, Hls, Segments, VideoDecoder};
use playback::{
    Delivery, Limit, Lowered, Measures, Method, PlayError, PlayRequest, PlayState, Playback, Played, Prober, Quality,
    QualityId, Reason, Report, Reported, StreamAnswer, StreamError, SubtitlesAsked, SubtitlesAt, Transcoder,
    Transcoders, Unplayable, Who,
};
use reqwest::Url;
use transcoder_api::OutputRange;
use uuid::Uuid;

pub(crate) const TOKEN: &str = "a-token-long-enough-to-take";
const SAM: Uuid = Uuid::from_u128(1);
const ALEX: Uuid = Uuid::from_u128(2);
const TV: Uuid = Uuid::from_u128(10);
const PHONE: Uuid = Uuid::from_u128(11);
const LAPTOP: Uuid = Uuid::from_u128(12);
/// The fake's probe: an hour.
const HOUR: i64 = 3_600_000;

pub(crate) struct Setup {
    _dir: tempfile::TempDir,
    media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    catalog: Catalog,
    pub(crate) playback: Playback,
    transcoders: Transcoders,
    fake: Option<Fake>,
    work: Uuid,
    bytes: Vec<u8>,
}

/// A movie, scanned and probed (an hour of HEVC and AAC in Matroska), and
/// playback with the fake transcoder, or none.
pub(crate) async fn setup(transcoder: Option<Fake>) -> Setup {
    setup_with(transcoder, &[]).await
}

/// The setup, with `beside` (subtitle files) beside the movie.
async fn setup_with(transcoder: Option<Fake>, beside: &[&str]) -> Setup {
    setup_files(transcoder, &["Heat (1995).mkv"], beside).await
}

/// The setup, the movie's folder holding `files` (each the same hour), with
/// `beside` (subtitle files) beside the first.
async fn setup_files(transcoder: Option<Fake>, files: &[&str], beside: &[&str]) -> Setup {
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
    let bytes: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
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

    // Probed by a fake, which then stays the transcoder or goes: alike,
    // to the videos it's given.
    let videos = transcoder.as_ref().map(|f| f.videos.clone()).unwrap_or_default();
    let audios = transcoder.as_ref().map(|f| f.audios.clone()).unwrap_or_default();
    let prober_fake = Fake { videos, audios, ..Fake::new(TOKEN) };
    let addr = prober_fake.clone().serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    let probing = Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap());
    let prober = Prober::new(catalog.clone(), connections.clone(), probing);
    assert_eq!(prober.probe(None, || false).await.unwrap().probed, files.len());
    prober.recount_durations().await.unwrap();

    let transcoders = match &transcoder {
        Some(fake) => {
            let addr = fake.clone().serve().await;
            let url = Url::parse(&format!("http://{addr}/")).unwrap();
            Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap())
        }
        None => Transcoders::new(),
    };
    let playback = Playback::new(context, db.clone(), catalog.clone(), connections, transcoders.clone());
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    Setup { _dir: dir, media, clock, db, catalog, playback, transcoders, fake: transcoder, work, bytes }
}

/// A player that plays the file as it is.
fn plays_it_all() -> DeviceProfile {
    DeviceProfile {
        containers: vec!["mkv".into()],
        video: vec![VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() }],
        audio_decode: vec!["aac".into()],
        audio_channels: 2,
        hls: Some(Hls { segments: vec![Segments::Ts], variants: false, subtitles: false, ..Hls::default() }),
        ..DeviceProfile::default()
    }
}

/// A browser: MP4 and H.264 only, so the HEVC is converted.
pub(crate) fn browser() -> DeviceProfile {
    DeviceProfile {
        containers: vec!["mp4".into()],
        video: vec![VideoDecoder { codec: "h264".into(), ..VideoDecoder::default() }],
        audio_decode: vec!["aac".into()],
        audio_channels: 2,
        hls: Some(Hls {
            segments: vec![Segments::Ts, Segments::Fmp4],
            variants: true,
            subtitles: false,
            audio: Vec::new(),
            ..Hls::default()
        }),
        ..DeviceProfile::default()
    }
}

impl Setup {
    pub(crate) fn request(&self, profile: DeviceProfile) -> PlayRequest {
        PlayRequest {
            no_copy: playback::NoCopy::default(),
            work: self.work,
            copy: None,
            profile,
            start_ms: None,
            audio: None,
            asked: None,
            replaces: None,
            keep_previous: false,
            carries: None,
            quality: None,
            choose_quality: false,
            address: None,
            subtitles: SubtitlesAsked::Unasked,
            choose_subtitles: false,
            direct_only: false,
            client: playback::Client::default(),
            limits: playback::PlayLimits::default(),
            queued: Default::default(),
        }
    }

    async fn play(&self, who: Who, profile: DeviceProfile) -> Result<Played, PlayError> {
        self.playback.play(who, self.request(profile)).await
    }

    async fn report(&self, who: Who, played: &Played, position_ms: i64, state: PlayState) -> Result<(), PlayError> {
        self.playback
            .report(
                who.profile,
                played.session,
                Report { position_ms, state, measures: Measures::default(), touched: false },
            )
            .await
            .map(|_| ())
    }

    fn later(&self, secs: u64) {
        self.clock.advance(Duration::from_secs(secs));
    }

    async fn resume_point(&self, profile: Uuid) -> Option<i64> {
        self.catalog.progress(profile, self.work, "").await.unwrap().map(|p| p.position)
    }

    pub(crate) async fn body(&self, played: &Played, file: &str) -> Result<String, StreamError> {
        match self.playback.stream(&played.key, file).await? {
            StreamAnswer::Hls { body, .. } => {
                let chunks: Vec<bytes::Bytes> = body.try_collect().await.unwrap();
                Ok(String::from_utf8(chunks.concat()).unwrap())
            }
            StreamAnswer::Subtitles { body, .. } => {
                let chunks: Vec<bytes::Bytes> = body.try_collect().await.unwrap();
                Ok(String::from_utf8(chunks.concat()).unwrap())
            }
            StreamAnswer::File { .. } => panic!("a file, not a stream"),
            StreamAnswer::Picture { .. } => panic!("a picture, not a stream"),
        }
    }
}

impl Setup {
    /// A second copy of the movie, older than the first: the same probe,
    /// in an MP4.
    async fn older_mp4(&self) -> Uuid {
        let path = "Heat (1995)/Heat (1995) - older.mp4";
        std::fs::write(self.media.path().join(path), &self.bytes).unwrap();
        let (file, copy) = (Uuid::from_u128(500), Uuid::from_u128(501));
        let mut tx = self.db.write().await.unwrap();
        for sql in [
            "CREATE TEMP TABLE another AS SELECT * FROM files",
            "UPDATE another SET id = ?1, path = ?2, container = 'mp4'",
            "INSERT INTO files SELECT * FROM another",
            "DROP TABLE another",
        ] {
            sqlx::query(sql).bind(file).bind(path).execute(&mut *tx).await.unwrap();
        }
        sqlx::query(
            "INSERT INTO copies (id, work_id, origin, duration, added, seq) VALUES (?1, ?2, 'scanned', ?3, 0, 0)",
        )
        .bind(copy)
        .bind(self.work)
        .bind(HOUR)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 0, ?2)")
            .bind(copy)
            .bind(file)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        copy
    }

    async fn times_watched(&self) -> i64 {
        sqlx::query_scalar("SELECT times_watched FROM work_states WHERE profile_id = ?1")
            .bind(SAM)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }
}

pub(crate) fn sam_on(device: Uuid) -> Who {
    Who { profile: SAM, device }
}

#[tokio::test]
async fn a_file_the_device_plays_is_read_as_it_is_and_resumed_where_it_was_left() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(played.method, Method::Direct);
    assert_eq!((played.entry.as_str(), played.start_ms, played.duration_ms), ("file.mkv", 0, Some(HOUR)));
    assert_eq!(played.key.len(), 64);
    // The hold is sent from a task of its own (hold_background), so the
    // fake counts it some time after play() returns.
    tokio::time::timeout(Duration::from_secs(5), async {
        while *s.fake.as_ref().unwrap().holds.lock().unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a direct play holds background work");

    let StreamAnswer::File { source, path, size, content_type, .. } =
        s.playback.stream(&played.key, "file.mkv").await.unwrap()
    else {
        panic!("not the file")
    };
    assert_eq!((size, content_type), (s.bytes.len() as u64, "video/x-matroska"));
    let read: Vec<bytes::Bytes> = source.read(&path, Some(10..20)).await.unwrap().try_collect().await.unwrap();
    assert_eq!(read.concat(), s.bytes[10..20]);
    assert!(matches!(s.playback.stream(&played.key, "index.m3u8").await, Err(StreamError::NotFound)));
    assert!(matches!(s.playback.stream("not-a-key", "file.mkv").await, Err(StreamError::NotFound)));

    s.report(sam_on(TV), &played, 1_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, None, "within the first minute, nothing is kept");
    s.later(5);
    s.report(sam_on(TV), &played, 125_000, PlayState::Paused).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(125_000), "a pause is written at once");

    s.later(1);
    let again = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(again.start_ms, 125_000, "played again, it resumes");
    assert!(matches!(s.playback.stream(&played.key, "file.mkv").await, Err(StreamError::Gone)), "one per device");
    assert!(matches!(s.report(sam_on(TV), &played, 0, PlayState::Playing).await, Err(PlayError::Gone)));
}

#[tokio::test]
async fn watching_counts_people_not_sessions() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    assert_eq!(s.playback.watching(), 0);
    let tv = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
    assert_eq!((s.playback.sessions(), s.playback.watching()), (2, 1), "one person, on two devices");
    s.play(Who { profile: ALEX, device: Uuid::from_u128(12) }, plays_it_all()).await.unwrap();
    assert_eq!(s.playback.watching(), 2);
    s.report(sam_on(TV), &tv, 0, PlayState::Stopped).await.unwrap();
    assert_eq!((s.playback.sessions(), s.playback.watching()), (2, 2), "still on the phone");
}

#[tokio::test]
async fn reading_ahead_reads_the_file_that_would_play_from_where_it_would_start_and_starts_nothing() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let mut request = s.request(browser());
    request.start_ms = Some(600_000);
    assert!(s.playback.read_ahead(sam_on(PHONE), request.clone()).await.unwrap());
    // Read in the background.
    for _ in 0..500 {
        if !fake.prefetched.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let read = fake.prefetched.lock().unwrap().clone();
    assert_eq!(read.len(), 1);
    assert!(read[0].0.ends_with("Heat (1995).mkv"), "{read:?}");
    assert_eq!(read[0].1, Some(600_000));
    assert!(fake.indexed.lock().unwrap().is_empty(), "its video is converted: no keyframes to cut at");
    assert!(fake.jobs.lock().unwrap().is_empty() && s.playback.sessions() == 0, "no stream, no session");
    // Asked again (Play pointed at), it's read already.
    assert!(!s.playback.read_ahead(sam_on(PHONE), request.clone()).await.unwrap());
    // From elsewhere, it's read too.
    let mut start = request.clone();
    start.start_ms = Some(0);
    assert!(s.playback.read_ahead(sam_on(PHONE), start).await.unwrap());
    // A read the transcoder put off (a playback was starting) may be asked
    // again at once.
    *fake.puts_off_reads.lock().unwrap() = true;
    let mut later = request.clone();
    later.start_ms = Some(1_200_000);
    assert!(s.playback.read_ahead(sam_on(PHONE), later.clone()).await.unwrap());
    // Once the transcoder has answered (counted with plays: ten a second).
    let mut again = false;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        if fake.prefetched.lock().unwrap().len() == 3
            && matches!(s.playback.read_ahead(sam_on(PHONE), later.clone()).await, Ok(true))
        {
            again = true;
            break;
        }
    }
    assert!(again, "asked again once put off");
}

#[tokio::test]
async fn a_file_the_device_doesnt_play_is_converted_by_the_transcoder() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let mut request = s.request(browser());
    request.start_ms = Some(600_000);
    let played = s.playback.play(sam_on(PHONE), request).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    assert!(played.reasons.contains(&Reason::VideoCodec) && played.reasons.contains(&Reason::Container));
    assert_eq!((played.entry.as_str(), played.start_ms, played.audio), ("master.m3u8", 600_000, Some(1)));

    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs.len(), 1);
    let (_, job) = &jobs[0];
    assert!(job.input.ends_with("Heat (1995).mkv"), "read by its path: {}", job.input);
    assert_eq!(job.start_ms, Some(600_000));
    assert_eq!(job.segment_seconds, Some(4.0), "short segments: the first picture waits for one");
    assert!(job.media.is_some(), "the probe is passed on");
    assert_eq!(job.video.as_ref().unwrap().codec, transcoder_api::VideoCodec::H264);

    assert_eq!(s.body(&played, "master.m3u8").await.unwrap(), "#EXTM3U\nindex.m3u8\n");
    assert_eq!(s.body(&played, "0.ts").await.unwrap(), "segment 0.ts");
    for name in ["../info", "a/b.ts", "x.json", ".ts"] {
        assert!(matches!(s.playback.stream(&played.key, name).await, Err(StreamError::NotFound)), "{name}");
    }

    s.report(sam_on(PHONE), &played, 700_000, PlayState::Stopped).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(700_000), "a stop is written");
    assert!(fake.running.lock().unwrap().is_empty(), "its job ends with it");
    assert!(matches!(s.playback.stream(&played.key, "0.ts").await, Err(StreamError::Gone)));
}

/// What a job read of the file's video that its probe didn't say
/// (Rockchip's details) is kept with the probe, so no job reads it again.
#[tokio::test]
async fn what_a_job_reads_of_the_file_is_kept_with_its_probe() {
    let fake = Fake::new(TOKEN);
    let learned = transcoder_api::LearnedVideo { index: 0, sample_aspect_ratio: Some("32:27".into()), mirrored: None };
    fake.learns.lock().unwrap().push(learned);
    let s = setup(Some(fake.clone())).await;
    let file: Uuid = sqlx::query_scalar("SELECT id FROM files").fetch_one(s.db.read()).await.unwrap();
    let first = s.playback.play(sam_on(PHONE), s.request(browser())).await.unwrap();
    let video = |probe: &str| {
        let media: transcoder_api::MediaInfo = serde_json::from_str(probe).unwrap();
        media.video().cloned().unwrap()
    };
    let mut kept = None;
    for _ in 0..200 {
        let probe: String = sqlx::query_scalar("SELECT probe FROM files WHERE id = ?1")
            .bind(file)
            .fetch_one(s.db.read())
            .await
            .unwrap();
        if video(&probe).rockchip_details {
            kept = Some(video(&probe));
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let kept = kept.expect("kept with the probe");
    assert_eq!(kept.sample_aspect_ratio.as_deref(), Some("32:27"));
    // The next job is given it, and has nothing new to say. The first
    // stops: with few cores the default allows one video conversion.
    fake.learns.lock().unwrap().clear();
    s.report(sam_on(PHONE), &first, 0, PlayState::Stopped).await.unwrap();
    s.playback.play(sam_on(LAPTOP), s.request(browser())).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().clone();
    let media = jobs.last().unwrap().1.media.clone().unwrap();
    assert!(media.video().unwrap().rockchip_details, "{media:?}");
}

#[tokio::test]
async fn a_job_the_transcoder_lost_answers_gone() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    fake.running.lock().unwrap().clear();
    assert!(matches!(s.playback.stream(&played.key, "0.ts").await, Err(StreamError::Gone)));
}

#[tokio::test]
async fn progress_is_written_every_ten_seconds_and_watched_at_ninety_percent() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.playback.play(sam_on(TV), PlayRequest { start_ms: Some(190_000), ..s.request(plays_it_all()) });
    let played = played.await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &played, 190_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(190_000), "starting to play is written");
    s.later(10);
    s.report(sam_on(TV), &played, 200_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(190_000), "playing on is held");
    s.playback.tick().await;
    assert_eq!(s.resume_point(SAM).await, Some(200_000), "and written with the next tick");

    s.later(10);
    s.report(sam_on(TV), &played, HOUR * 95 / 100, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    assert_eq!(s.resume_point(SAM).await, None, "watched: no resume point");
    let (watched, times): (bool, i64) =
        sqlx::query_as("SELECT watched, times_watched FROM work_states WHERE profile_id = ?1")
            .bind(SAM)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!((watched, times), (true, 1));
    s.later(10);
    s.report(sam_on(TV), &played, HOUR * 96 / 100, PlayState::Stopped).await.unwrap();
    let times: i64 = sqlx::query_scalar("SELECT times_watched FROM work_states WHERE profile_id = ?1")
        .bind(SAM)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(times, 1, "watched once a session");
}

#[tokio::test]
async fn a_session_without_reports_ends_and_is_forgotten() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    s.later(60);
    s.playback.tick().await;
    assert!(s.body(&played, "0.ts").await.is_ok(), "still within 90 seconds");
    s.later(31);
    s.playback.tick().await;
    assert!(matches!(s.playback.stream(&played.key, "0.ts").await, Err(StreamError::Gone)));
    assert!(fake.running.lock().unwrap().is_empty());
    s.later(15 * 60);
    s.playback.tick().await;
    assert!(matches!(s.playback.stream(&played.key, "0.ts").await, Err(StreamError::NotFound)));
    assert!(matches!(s.report(sam_on(PHONE), &played, 0, PlayState::Playing).await, Err(PlayError::NotFound)));
}

#[tokio::test]
async fn a_profile_plays_three_streams_at_once() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let mut sessions = Vec::new();
    for device in 1..=3 {
        sessions.push(s.play(sam_on(Uuid::from_u128(100 + device)), plays_it_all()).await.unwrap().session);
    }
    let Err(PlayError::LimitReached { limit, sessions: holding }) = s.play(sam_on(PHONE), plays_it_all()).await else {
        panic!("a fourth plays")
    };
    assert_eq!(limit, Limit::Streams);
    assert_eq!(holding.len(), 3);
    assert!(s.play(Who { profile: ALEX, device: PHONE }, plays_it_all()).await.is_ok(), "another profile plays");
    // Replacing one of its own doesn't count.
    let mut request = s.request(plays_it_all());
    request.replaces = Some(sessions[0]);
    assert!(s.playback.play(sam_on(PHONE), request).await.is_ok());
}

/// Live TV sessions, as the test sets them: each with its device.
struct Channels(Vec<(Uuid, Uuid, Uuid)>);

impl playback::OtherStreams for Channels {
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        self.0.iter().filter(|(p, d, _)| *p == profile && *d != device).map(|(.., s)| *s).collect()
    }
}

#[tokio::test]
async fn a_profiles_channels_count_with_its_plays() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let (news, films) = (Uuid::from_u128(800), Uuid::from_u128(801));
    s.playback.set_other_streams(Arc::new(Channels(vec![
        (SAM, Uuid::from_u128(101), news),
        (SAM, Uuid::from_u128(102), films),
        (ALEX, Uuid::from_u128(103), Uuid::from_u128(802)),
    ])));
    let played = s.play(sam_on(Uuid::from_u128(104)), plays_it_all()).await.unwrap();
    // Two channels and a play are three: a fourth is refused, naming them.
    let Err(PlayError::LimitReached { limit, sessions: holding }) = s.play(sam_on(PHONE), plays_it_all()).await else {
        panic!("a fourth plays")
    };
    assert_eq!(limit, Limit::Streams);
    assert_eq!(holding, vec![played.session, news, films]);
    // The channel on the device it starts on doesn't count: it ends.
    assert!(s.play(sam_on(Uuid::from_u128(101)), plays_it_all()).await.is_ok());
    // What Live TV counts: the plays but the one on the device.
    assert_eq!(s.playback.streams_of(SAM, Uuid::from_u128(101)).len(), 1);
    assert_eq!(s.playback.streams_of(SAM, PHONE).len(), 2);
}

#[tokio::test]
async fn the_server_converts_as_many_streams_as_the_transcoder_takes() {
    let s = setup(Some(Fake { max_jobs: 1, ..Fake::new(TOKEN) })).await;
    s.play(sam_on(PHONE), browser()).await.unwrap();
    let Err(PlayError::LimitReached { limit, sessions }) = s.play(Who { profile: ALEX, device: TV }, browser()).await
    else {
        panic!("a second conversion")
    };
    assert_eq!(limit, Limit::VideoConversions, "past both limits, the one fewer sessions make room in");
    assert!(sessions.is_empty(), "only the profile's own are named");
    assert!(
        s.play(Who { profile: ALEX, device: TV }, plays_it_all()).await.is_ok(),
        "a direct play counts against none"
    );
    assert!(s.play(sam_on(PHONE), browser()).await.is_ok(), "the device's own is replaced");
}

#[tokio::test]
async fn what_doesnt_play_says_why() {
    let s = setup(None).await;
    assert!(matches!(
        s.playback.play(sam_on(TV), PlayRequest { work: Uuid::from_u128(9), ..s.request(browser()) }).await,
        Err(PlayError::NotFound)
    ));
    // A copy that isn't one (or is out of reach) leaves the choice to the
    // server, which says so.
    let other = PlayRequest { copy: Some(Uuid::from_u128(9)), ..s.request(plays_it_all()) };
    let played = s.playback.play(sam_on(TV), other).await.unwrap();
    assert_eq!(played.reasons.first(), Some(&Reason::CopyUnreachable));
    s.report(sam_on(TV), &played, 0, PlayState::Stopped).await.unwrap();
    let mut no_hls = browser();
    no_hls.hls = None;
    let Err(PlayError::NotPlayable(reasons)) = s.play(sam_on(TV), no_hls).await else { panic!("it played") };
    assert!(reasons.contains(&Reason::VideoCodec) && reasons.contains(&Reason::NoStreams), "{reasons:?}");
    assert!(
        matches!(s.play(sam_on(TV), browser()).await, Err(PlayError::Unavailable(_))),
        "a stream without a transcoder"
    );
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert!(
        matches!(
            s.playback
                .report(
                    ALEX,
                    played.session,
                    Report { position_ms: 0, state: PlayState::Playing, measures: Measures::default(), touched: false }
                )
                .await,
            Err(PlayError::NotFound)
        ),
        "another profile's session"
    );
}

#[tokio::test]
async fn a_device_asks_to_play_ten_times_a_second_at_most() {
    let s = setup(None).await;
    for _ in 0..10 {
        s.play(sam_on(TV), plays_it_all()).await.unwrap();
    }
    assert!(matches!(s.play(sam_on(TV), plays_it_all()).await, Err(PlayError::TooMany)));
    s.later(1);
    assert!(s.play(sam_on(TV), plays_it_all()).await.is_ok());
}

#[tokio::test]
async fn the_server_stopping_writes_every_position() {
    let s = setup(None).await;
    let played = s.playback.play(sam_on(TV), PlayRequest { start_ms: Some(290_000), ..s.request(plays_it_all()) });
    let played = played.await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &played, 290_000, PlayState::Playing).await.unwrap();
    s.later(10);
    s.report(sam_on(TV), &played, 300_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(290_000));
    s.playback.end_all().await;
    assert_eq!(s.resume_point(SAM).await, Some(300_000));
    assert!(matches!(s.playback.stream(&played.key, "file.mkv").await, Err(StreamError::Gone)));
}

#[tokio::test]
async fn a_copy_played_as_it_is_plays_when_no_stream_can_start() {
    let s = setup(None).await;
    let older = s.older_mp4().await;
    let mut mp4 = plays_it_all();
    mp4.containers = vec!["mp4".into()];
    // The newer copy, in Matroska, needs a stream, and there's no transcoder.
    let played = s.play(sam_on(TV), mp4).await.unwrap();
    assert_eq!((played.copy, played.method), (older, Method::Direct));
}

#[tokio::test]
async fn a_paused_stream_keeps_its_job_and_a_restarted_transcoder_ends_it() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    s.later(5);
    s.report(sam_on(PHONE), &played, 0, PlayState::Paused).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while *fake.touches.lock().unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the job is touched");

    // The same transcoder again, at a new address.
    let addr = fake.clone().serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    s.transcoders.set(Some(Transcoder::connect(url, TOKEN).await.unwrap()));
    assert!(matches!(s.playback.stream(&played.key, "0.ts").await, Err(StreamError::Gone)));
}

#[tokio::test]
async fn reports_changing_state_quickly_are_written_with_the_tick() {
    let s = setup(None).await;
    let request = PlayRequest { start_ms: Some(290_000), ..s.request(plays_it_all()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &played, 290_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(290_000));
    for state in [PlayState::Paused, PlayState::Playing, PlayState::Paused] {
        s.report(sam_on(TV), &played, 291_000, state).await.unwrap();
    }
    assert_eq!(s.resume_point(SAM).await, Some(290_000), "not at once, within a second");
    s.playback.tick().await;
    assert_eq!(s.resume_point(SAM).await, Some(291_000));
}

#[tokio::test]
async fn play_requests_are_counted_by_profile_whatever_the_device() {
    let s = setup(None).await;
    for device in 0..10 {
        s.play(sam_on(Uuid::from_u128(1_000 + device)), plays_it_all()).await.ok();
    }
    assert!(matches!(s.play(sam_on(Uuid::from_u128(2_000)), plays_it_all()).await, Err(PlayError::TooMany)));
    assert!(s.play(Who { profile: ALEX, device: TV }, plays_it_all()).await.is_ok(), "another profile plays");
}

#[tokio::test]
async fn taking_up_a_watched_session_again_isnt_watching_twice() {
    let s = setup(None).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &played, HOUR * 95 / 100, PlayState::Paused).await.unwrap();
    assert_eq!(s.times_watched().await, 1);
    // The player retries from where it was.
    let request =
        PlayRequest { start_ms: Some(HOUR * 95 / 100), replaces: Some(played.session), ..s.request(plays_it_all()) };
    let again = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &again, HOUR * 96 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!(s.times_watched().await, 1);
}

#[tokio::test]
async fn a_retry_of_a_session_past_ninety_percent_not_yet_written_isnt_watching_twice() {
    let s = setup(None).await;
    let late = Some(HOUR * 95 / 100);
    let played = s.playback.play(sam_on(TV), PlayRequest { start_ms: late, ..s.request(plays_it_all()) });
    let played = played.await.unwrap();
    // Within the second: held, not written.
    s.report(sam_on(TV), &played, HOUR * 95 / 100, PlayState::Playing).await.unwrap();
    let request = PlayRequest { start_ms: late, replaces: Some(played.session), ..s.request(plays_it_all()) };
    let again = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(s.times_watched().await, 1, "the replaced session is written as it ends");
    s.later(2);
    s.report(sam_on(TV), &again, HOUR * 96 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!(s.times_watched().await, 1);
}

#[tokio::test]
async fn another_devices_session_past_ninety_percent_doesnt_stop_this_one_counting() {
    let s = setup(None).await;
    let late = |at| PlayRequest { start_ms: Some(at), ..s.request(plays_it_all()) };
    let tv = s.playback.play(sam_on(TV), late(HOUR * 95 / 100)).await.unwrap();
    // Within the second: held, not written.
    s.report(sam_on(TV), &tv, HOUR * 95 / 100, PlayState::Playing).await.unwrap();
    let phone = s.playback.play(sam_on(PHONE), late(HOUR * 92 / 100)).await.unwrap();
    s.later(2);
    s.report(sam_on(PHONE), &phone, HOUR * 93 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!(s.times_watched().await, 1, "the phone's viewing counts");
}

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
    assert_eq!(s.times_watched().await, 1, "and past 90 % again isn't watched twice");
}

/// A browser that plays one size at a time: its HEVC is converted, at the
/// server's own quality for the copy (12 Mbps 1080p, for its 8).
fn one_size() -> DeviceProfile {
    DeviceProfile {
        hls: Some(Hls { segments: vec![Segments::Ts], variants: false, subtitles: false, ..Hls::default() }),
        seamless_switch: true,
        ..browser()
    }
}

/// A wait of 3 seconds for data, with nothing ahead.
fn waited() -> Measures {
    Measures {
        waits: vec![playback::Wait { duration_ms: 3_000, ahead_ms: Some(0) }],
        buffered_ms: Some(0),
        ..Measures::default()
    }
}

/// A network away from home (a public address), where Automatic starts
/// at what the network carried last time.
const AWAY: &str = "203.0.113.9";
/// The home network (a local address), where Automatic starts at the
/// Original.
const HOME: &str = "192.168.1.20";

impl Setup {
    /// A request at `quality`, from away.
    fn at(&self, profile: DeviceProfile, quality: Option<Quality>) -> PlayRequest {
        PlayRequest { quality, choose_quality: true, address: Some(AWAY.parse().unwrap()), ..self.request(profile) }
    }

    async fn measured(&self, who: Who, played: &Played, position_ms: i64, measures: Measures) -> Reported {
        let report = Report { position_ms, state: PlayState::Playing, measures, touched: false };
        self.playback.report(who.profile, played.session, report).await.unwrap()
    }
}

#[tokio::test]
async fn a_quality_below_the_copy_is_converted_at_and_kept_for_the_device() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    // An hour of 1080p HEVC at 8 Mbps offers 4 Mbps 720p and 2 Mbps 480p.
    let played = s.playback.play(sam_on(TV), s.at(plays_it_all(), Some(Quality::Original))).await.unwrap();
    assert_eq!(played.method, Method::Direct);
    let offered: Vec<_> = played.quality.offered.iter().map(|o| (o.id, o.kbps, o.lines)).collect();
    assert_eq!(offered, [(QualityId::M4, 4_000, Some(720)), (QualityId::M2, 2_000, Some(480))]);
    assert_eq!((played.quality.playing, played.quality.server_choice), (None, None));

    let request =
        PlayRequest { replaces: Some(played.session), ..s.at(plays_it_all(), Some(Quality::Fixed(QualityId::M4))) };
    let lower = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!((lower.method, lower.quality.playing), (Method::Transcode, Some(QualityId::M4)));
    assert_eq!(lower.reasons, [Reason::Quality]);
    let (_, job) = fake.jobs.lock().unwrap().last().cloned().unwrap();
    let video = job.video.unwrap();
    assert_eq!((video.max_width, video.max_height, video.max_bitrate_kbps), (Some(1280), Some(720), Some(3_808)));

    // Asked again with no quality: the one chosen on this device.
    let again = s.playback.play(sam_on(TV), s.request(plays_it_all())).await.unwrap();
    assert_eq!((again.quality.chosen, again.quality.playing), (Quality::Fixed(QualityId::M4), Some(QualityId::M4)));
    // Another device has its own: Automatic, at the Original.
    let phone = s.playback.play(sam_on(PHONE), s.request(plays_it_all())).await.unwrap();
    assert_eq!((phone.quality.chosen, phone.method), (Quality::Auto, Method::Direct));
    // One the copy doesn't offer plays the Original.
    let high = s.playback.play(sam_on(TV), s.at(plays_it_all(), Some(Quality::Fixed(QualityId::M20)))).await.unwrap();
    assert_eq!((high.method, high.quality.playing), (Method::Direct, None));
}

#[tokio::test]
async fn the_original_converted_comes_at_the_servers_quality_in_several_sizes() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let played = s.playback.play(sam_on(PHONE), s.at(browser(), Some(Quality::Original))).await.unwrap();
    assert_eq!((played.method, played.quality.server_choice), (Method::Transcode, Some(QualityId::M12)));
    assert!(played.adaptive, "the browser moves between sizes");
    let (_, job) = fake.jobs.lock().unwrap().last().cloned().unwrap();
    assert_eq!(job.video.unwrap().max_bitrate_kbps, Some(11_808));
    let sizes: Vec<_> = job.variants.iter().map(|v| (v.max_height, v.max_bitrate_kbps)).collect();
    assert_eq!(
        sizes,
        [(Some(1080), Some(8_000)), (Some(720), Some(4_000)), (Some(540), Some(2_000)), (Some(360), Some(700))]
    );
}

#[tokio::test]
async fn automatic_steps_down_and_the_player_moves_over_on_the_old_streams_last_picture() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let who = sam_on(PHONE);
    let first = s.playback.play(who, s.at(one_size(), Some(Quality::Auto))).await.unwrap();
    assert_eq!((first.quality.chosen, first.quality.playing), (Quality::Auto, None));
    assert!(!first.adaptive);
    s.later(30);
    // A long wait for data: 12 × 1 × 0.75 = 9, so 4 Mbps 720p.
    let answer = s.measured(who, &first, 0, waited()).await;
    let change = answer.change.unwrap();
    assert_eq!((change.quality, change.reason), (Some(QualityId::M4), Some(Lowered::Network)));
    s.later(2);
    assert_eq!(s.measured(who, &first, 2_000, Measures::default()).await.change, Some(change), "said until it moves");

    let request = PlayRequest {
        replaces: Some(first.session),
        keep_previous: true,
        carries: None,
        start_ms: Some(2_000),
        ..s.at(one_size(), Some(Quality::Auto))
    };
    let second = s.playback.play(who, request).await.unwrap();
    assert_eq!(second.quality.playing, Some(QualityId::M4));
    assert_eq!(second.reasons.last(), Some(&Reason::LoweredNetwork));
    assert_eq!(s.body(&first, "0.ts").await.unwrap(), "segment 0.ts", "the old one plays on meanwhile");
    assert_eq!(fake.running.lock().unwrap().len(), 2);
    s.later(1);
    s.report(who, &second, 2_000, PlayState::Playing).await.unwrap();
    assert!(matches!(s.playback.stream(&first.key, "0.ts").await, Err(StreamError::Gone)), "ended once it plays");
    tokio::time::timeout(Duration::from_secs(5), async {
        while fake.running.lock().unwrap().len() > 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("its job ends");

    // A stall within 20 s of the change isn't a step yet; after, down again.
    s.later(10);
    assert_eq!(s.measured(who, &second, 12_000, waited()).await.change, None);
    s.later(15);
    let change = s.measured(who, &second, 27_000, waited()).await.change.unwrap();
    assert_eq!(change.quality, Some(QualityId::M2));

    // The next title on this network starts where the network was found
    // to be: 4 × 1 × 0.75 = 3 Mbps, so 2 Mbps 480p.
    s.later(5);
    let next = s.playback.play(who, s.request(one_size()).with_address(AWAY)).await.unwrap();
    assert_eq!((next.quality.chosen, next.quality.playing), (Quality::Auto, Some(QualityId::M2)));
    // Said as where it started, not a step during this title.
    assert_eq!(next.reasons.last(), Some(&Reason::StartedNetwork));
    assert!(!next.reasons.contains(&Reason::LoweredNetwork));
    // Elsewhere, it doesn't.
    let away = s.playback.play(who, s.request(one_size()).with_address("198.51.100.7")).await.unwrap();
    assert_eq!(away.quality.playing, None);
    // Picking Automatic over another quality forgets the network.
    let original = s.playback.play(who, s.at(one_size(), Some(Quality::Original))).await.unwrap();
    let picked = PlayRequest { replaces: Some(original.session), ..s.at(one_size(), Some(Quality::Auto)) };
    assert_eq!(s.playback.play(who, picked).await.unwrap().quality.playing, None);
    let fresh = s.playback.play(who, s.request(one_size()).with_address(AWAY)).await.unwrap();
    assert_eq!(fresh.quality.playing, None, "forgotten");
}

#[tokio::test]
async fn at_home_automatic_starts_the_next_title_at_the_original() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let who = sam_on(PHONE);
    let home = |quality| PlayRequest { address: Some(HOME.parse().unwrap()), ..s.at(one_size(), quality) };
    let first = s.playback.play(who, home(Some(Quality::Auto))).await.unwrap();
    s.later(30);
    let change = s.measured(who, &first, 0, waited()).await.change.unwrap();
    assert_eq!(change.quality, Some(QualityId::M4), "it still steps down on play issues");
    let request = PlayRequest { replaces: Some(first.session), start_ms: Some(2_000), ..home(Some(Quality::Auto)) };
    let second = s.playback.play(who, request).await.unwrap();
    assert_eq!(second.quality.playing, Some(QualityId::M4));
    assert_eq!(second.reasons.last(), Some(&Reason::LoweredNetwork), "lowered during this title");
    // The next title at home: the Original, whatever the step was.
    s.later(5);
    let next = s.playback.play(who, home(None)).await.unwrap();
    assert_eq!((next.quality.chosen, next.quality.playing), (Quality::Auto, None));
    assert!(!next.reasons.contains(&Reason::StartedNetwork));
}

#[tokio::test]
async fn automatic_remembers_a_slow_connection_through_an_unnamed_proxy() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let who = sam_on(PHONE);
    let proxied = || {
        let mut request = s.at(one_size(), None).with_address(HOME);
        request.client.path_home = Some(false);
        request
    };
    let first = s.playback.play(who, proxied()).await.unwrap();
    s.later(30);
    assert!(s.measured(who, &first, 0, waited()).await.change.is_some());
    s.later(5);
    let next = s.playback.play(who, proxied()).await.unwrap();
    assert_eq!(next.reasons.last(), Some(&Reason::StartedNetwork));
    let direct = s.playback.play(who, s.at(one_size(), None).with_address(HOME)).await.unwrap();
    assert_eq!(direct.quality.playing, None);
}

#[tokio::test]
async fn activity_follows_a_player_that_leaves_home() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let who = sam_on(PHONE);
    let (home, away) = (HOME.parse().unwrap(), "203.0.113.9".parse().unwrap());
    let mut request = s.at(one_size(), None).with_address(HOME);
    request.client.path_home = Some(true);
    let played = s.playback.play(who, request).await.unwrap();
    let shown = || {
        let live = s.playback.live();
        (live[0].address, live[0].client.path_home)
    };
    assert_eq!(shown(), (Some(home), Some(true)));
    s.playback.seen_from(who.profile, played.session, away, None);
    assert_eq!(shown(), (Some(away), None));
    // Another profile's word isn't taken.
    s.playback.seen_from(Uuid::from_u128(99), played.session, home, Some(true));
    assert_eq!(shown(), (Some(away), None));
}

#[tokio::test]
async fn a_stream_says_what_it_sends() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    // Converted for a browser: H.264 at the server's own 12 Mbps 1080p.
    let played = s.playback.play(sam_on(PHONE), s.at(one_size(), Some(Quality::Original))).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    let output = played.output.unwrap();
    let video = output.video.unwrap();
    assert_eq!((video.copied, video.codec.as_str(), video.kbps), (false, "h264", Some(11_808)));
    assert_eq!((video.width, video.height), (Some(1920), Some(1080)));
    assert!(!video.tone_mapped);
    assert_eq!(output.segments, transcoder_api::SegmentFormat::Ts);
    // Played as it is, nothing is sent but the file.
    let direct = s.playback.play(sam_on(TV), s.at(plays_it_all(), Some(Quality::Original))).await.unwrap();
    assert_eq!((direct.method, direct.output), (Method::Direct, None));
}

#[tokio::test]
async fn a_session_kept_for_its_replacement_ends_after_thirty_seconds_and_counts_as_it() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let who = sam_on(PHONE);
    let first = s.playback.play(who, s.at(one_size(), Some(Quality::Auto))).await.unwrap();
    let request = PlayRequest { replaces: Some(first.session), keep_previous: true, ..s.request(one_size()) };
    let second = s.playback.play(who, request).await.unwrap();
    // Two more streams fit the profile's three: the kept one isn't counted.
    s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.play(sam_on(Uuid::from_u128(12)), plays_it_all()).await.unwrap();
    assert!(matches!(
        s.play(sam_on(Uuid::from_u128(13)), plays_it_all()).await,
        Err(PlayError::LimitReached { limit: Limit::Streams, .. })
    ));
    s.later(31);
    s.playback.tick().await;
    assert!(matches!(s.playback.stream(&first.key, "0.ts").await, Err(StreamError::Gone)));
    assert_eq!(s.body(&second, "0.ts").await.unwrap(), "segment 0.ts");
}

#[tokio::test]
async fn a_player_that_goes_black_between_streams_isnt_stepped() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let who = sam_on(PHONE);
    let profile = DeviceProfile { seamless_switch: false, ..one_size() };
    let played = s.playback.play(who, s.at(profile, Some(Quality::Auto))).await.unwrap();
    s.later(30);
    assert_eq!(s.measured(who, &played, 0, waited()).await.change, None);
}

#[tokio::test]
async fn a_session_is_kept_only_on_its_own_device_and_gives_its_automatic_on() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let who = sam_on(PHONE);
    let first = s.playback.play(who, s.at(one_size(), Some(Quality::Auto))).await.unwrap();
    s.later(30);
    assert_eq!(s.measured(who, &first, 0, waited()).await.change.unwrap().quality, Some(QualityId::M4));
    let step = |replaces: Uuid| PlayRequest {
        replaces: Some(replaces),
        keep_previous: true,
        carries: None,
        ..s.at(one_size(), Some(Quality::Auto))
    };
    let second = s.playback.play(who, step(first.session)).await.unwrap();
    // Asked again before the second plays, from the one still showing: it
    // carries on the Automatic the second took.
    let third = s.playback.play(who, step(first.session)).await.unwrap();
    assert_eq!(third.quality.playing, Some(QualityId::M4));
    assert!(matches!(s.playback.stream(&second.key, "0.ts").await, Err(StreamError::Gone)));
    assert_eq!(s.body(&first, "0.ts").await.unwrap(), "segment 0.ts", "still kept");
    // The one it gave its Automatic to stops (it didn't get ready): asked
    // again, the kept one gives on what it had.
    s.report(who, &third, 0, PlayState::Stopped).await.unwrap();
    // Meanwhile it measures again, and steps on from there.
    s.later(25);
    let change = s.measured(who, &first, 25_000, waited()).await.change.unwrap();
    assert_eq!(change.quality, Some(QualityId::M2));
    let fourth = s.playback.play(who, step(first.session)).await.unwrap();
    assert_eq!(fourth.quality.playing, Some(QualityId::M2));
    let third = fourth;
    // Taken over on another device: none is kept.
    s.playback.play(sam_on(TV), step(third.session)).await.unwrap();
    assert!(matches!(s.playback.stream(&third.key, "0.ts").await, Err(StreamError::Gone)));
}

#[tokio::test]
async fn a_quality_is_kept_for_the_device_only_once_its_session_starts() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let mut others = Vec::new();
    for device in [TV, Uuid::from_u128(12), Uuid::from_u128(13)] {
        others.push(s.play(sam_on(device), plays_it_all()).await.unwrap());
    }
    let asked = s.at(plays_it_all(), Some(Quality::Fixed(QualityId::M4)));
    assert!(matches!(
        s.playback.play(sam_on(PHONE), asked).await,
        Err(PlayError::LimitReached { limit: Limit::Streams, .. })
    ));
    s.report(sam_on(TV), &others[0], 0, PlayState::Stopped).await.unwrap();
    let played = s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
    assert_eq!(played.quality.chosen, Quality::Auto);
}

#[tokio::test]
async fn a_report_too_soon_for_its_position_still_counts_what_it_measured() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let who = sam_on(PHONE);
    let played = s.playback.play(who, s.at(one_size(), Some(Quality::Auto))).await.unwrap();
    s.later(30);
    let waiting =
        |ms| Measures { waiting: Some(playback::Wait { duration_ms: ms, ahead_ms: Some(0) }), ..Measures::default() };
    assert_eq!(s.measured(who, &played, 0, waiting(1_500)).await.change, None);
    assert!(s.measured(who, &played, 0, waiting(2_500)).await.change.is_some());
}

#[tokio::test]
async fn without_a_transcoder_a_quality_plays_the_original() {
    let s = setup(None).await;
    let played = s.playback.play(sam_on(TV), s.at(plays_it_all(), Some(Quality::Fixed(QualityId::M4)))).await.unwrap();
    assert_eq!((played.method, played.quality.playing), (Method::Direct, None));
}

trait FromAddress {
    fn with_address(self, address: &str) -> Self;
}

impl FromAddress for PlayRequest {
    fn with_address(self, address: &str) -> Self {
        Self { address: Some(address.parse().unwrap()), ..self }
    }
}

/// A player that plays the file as it is and shows WebVTT beside it.
fn shows_webvtt() -> DeviceProfile {
    DeviceProfile { subtitles: vec!["webvtt".into()], ..plays_it_all() }
}

#[tokio::test]
async fn text_subtitles_come_beside_the_file_as_webvtt_and_the_choice_is_kept() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let played = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!(played.subtitles, None, "no track is flagged to show");
    let tracks: Vec<(i64, bool)> = played.subtitle_tracks.iter().map(|t| (t.index, t.text)).collect();
    assert_eq!(tracks, [(2, true), (3, false)]);
    assert!(matches!(s.playback.stream(&played.key, "subtitles.vtt").await, Err(StreamError::NotFound)));

    let chosen = PlayRequest {
        copy: Some(played.copy),
        subtitles: SubtitlesAsked::Track(2),
        choose_subtitles: true,
        replaces: Some(played.session),
        ..s.request(shows_webvtt())
    };
    let played = s.playback.play(sam_on(TV), chosen).await.unwrap();
    assert_eq!(played.method, Method::Direct, "text beside the file plays it as it is");
    let subtitles = played.subtitles.clone().unwrap();
    assert_eq!((subtitles.track, subtitles.delivery, subtitles.file), (2, Delivery::Beside, Some("subtitles.vtt")));
    assert!(s.body(&played, "subtitles.vtt").await.unwrap().starts_with("WEBVTT"));
    let StreamAnswer::Subtitles { complete, .. } = s.playback.stream(&played.key, "subtitles.vtt").await.unwrap()
    else {
        panic!("not subtitles")
    };
    assert!(!complete, "the cues so far, the rest asked for again");
    let asked = fake.subtitles.lock().unwrap().last().cloned().unwrap();
    assert!(asked.path.ends_with("Heat (1995).mkv") && asked.partial && asked.urgent, "{asked:?}");

    // Asked again without a choice: the one kept, by what the track is like.
    s.later(1);
    let again = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!(again.subtitles.map(|s| s.track), Some(2));
    let off = PlayRequest { subtitles: SubtitlesAsked::Off, choose_subtitles: true, ..s.request(shows_webvtt()) };
    assert_eq!(s.playback.play(sam_on(TV), off).await.unwrap().subtitles, None);
    assert_eq!(s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles, None, "off is kept too");
    assert_eq!(s.play(Who { profile: ALEX, device: PHONE }, shows_webvtt()).await.unwrap().subtitles, None, "Sam's");
}

const ONE: &str = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nOne\n\n";
const TWO: &str = "00:00:03.000 --> 00:00:04.000\nTwo\n\n";

/// Sets the track read out so far of files ending `end`.
fn track(fake: &Fake, end: &str, text: &str, whole: bool) {
    let mut tracks = fake.tracks.lock().unwrap();
    tracks.retain(|(e, ..)| e != end);
    tracks.push((end.into(), text.into(), whole));
}

/// Subtitles still being read are read on from what was given: the
/// transcoder is asked for what's past it alone, and an answer that sends
/// them all (a subtitle file's) has the rest left out here.
#[tokio::test]
async fn subtitles_being_read_are_read_on_from_what_was_given() {
    for ignores_after in [false, true] {
        let fake = Fake { ignores_after, ..Fake::new(TOKEN) };
        let s = setup(Some(fake.clone())).await;
        track(&fake, "Heat (1995).mkv", ONE, false);
        let request = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..s.request(shows_webvtt()) };
        let played = s.playback.play(sam_on(TV), request).await.unwrap();

        let first = s.playback.subtitles_on(&played.key, SubtitlesAt::default()).await.unwrap();
        assert_eq!((first.text.as_str(), first.complete), (ONE, false));
        assert_eq!(first.next, SubtitlesAt { part: 0, bytes: ONE.len() as u64 });
        // Nothing new yet: nothing, from the same place.
        let none = s.playback.subtitles_on(&played.key, first.next).await.unwrap();
        assert_eq!((none.text.as_str(), none.next, none.complete), ("", first.next, false));

        track(&fake, "Heat (1995).mkv", &format!("{ONE}{TWO}"), true);
        let rest = s.playback.subtitles_on(&played.key, first.next).await.unwrap();
        assert_eq!((rest.text.as_str(), rest.complete), (TWO, true), "ignoring after: {ignores_after}");
        assert_eq!(rest.next, SubtitlesAt { part: 1, bytes: 0 });
        let asked = fake.subtitles.lock().unwrap().last().cloned().unwrap();
        assert_eq!(asked.after, ONE.len() as u64);

        // An end that isn't where a cue ends is never taken.
        let wrong = SubtitlesAt { part: 0, bytes: 3 };
        if ignores_after {
            assert!(matches!(s.playback.subtitles_on(&played.key, wrong).await, Err(StreamError::Unavailable(_))));
        }
    }
}

/// A copy of two parts has its parts' subtitles read one after the other:
/// the second's come once the first's are whole, moved to where it starts.
#[tokio::test]
async fn subtitles_of_parts_are_read_one_part_after_the_other() {
    let fake = Fake::new(TOKEN);
    track(&fake, "cd1.mkv", ONE, false);
    track(&fake, "cd2.mkv", ONE, true);
    let s = two_parts(&fake).await;
    let request = PlayRequest {
        subtitles: SubtitlesAsked::Track(2),
        ..s.request(DeviceProfile { subtitles: vec!["webvtt".into()], ..plays_it_all() })
    };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    let first = s.playback.subtitles_on(&played.key, SubtitlesAt::default()).await.unwrap();
    assert_eq!((first.text.as_str(), first.complete), (ONE, false), "the second part's wait");
    assert!(fake.subtitles.lock().unwrap().iter().all(|r| r.path.ends_with("cd1.mkv")), "nor asked for yet");

    track(&fake, "cd1.mkv", &format!("{ONE}{TWO}"), true);
    let rest = s.playback.subtitles_on(&played.key, first.next).await.unwrap();
    assert_eq!(rest.text, format!("{TWO}\n01:00:01.000 --> 01:00:02.000\nOne\n\n"));
    assert_eq!((rest.next, rest.complete), (SubtitlesAt { part: 2, bytes: 0 }, true));

    // A first part's last cue that ends with one line end alone: a blank
    // line before the next part's.
    track(&fake, "cd1.mkv", "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nOne\n", true);
    let joined = s.playback.subtitles_on(&played.key, SubtitlesAt::default()).await.unwrap();
    assert_eq!(joined.text, "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nOne\n\n01:00:01.000 --> 01:00:02.000\nOne\n\n");

    // The first part's unreadable for now: the header, and read again later.
    fake.unreadable_subtitles.lock().unwrap().push("cd1.mkv".into());
    let stuck = s.playback.subtitles_on(&played.key, SubtitlesAt::default()).await.unwrap();
    assert_eq!(
        (stuck.text.as_str(), stuck.next, stuck.complete, stuck.failed, stuck.passed),
        ("WEBVTT\n\n", SubtitlesAt::default(), false, true, false),
        "the play is in it: still wanted"
    );
    // The play moved on to the second part: the first's are no longer wanted.
    s.report(sam_on(TV), &played, 3_600_500, PlayState::Playing).await.unwrap();
    let moved = s.playback.subtitles_on(&played.key, SubtitlesAt::default()).await.unwrap();
    assert_eq!((moved.failed, moved.passed), (true, true));
    // Read past it, the second part's follow.
    let past = s.playback.subtitles_on(&played.key, SubtitlesAt { part: 1, bytes: 0 }).await.unwrap();
    assert_eq!((past.text.as_str(), past.complete), ("\n01:00:01.000 --> 01:00:02.000\nOne\n\n", true));
}

/// A session sends any of the copy's text tracks beside its stream when
/// asked, shown or not: a player picks another without a new session.
/// Pictures never come so.
#[tokio::test]
async fn text_tracks_not_shown_come_beside_the_stream_when_asked() {
    let fake = Fake::new(TOKEN);
    track(&fake, "Heat (1995).mkv", ONE, true);
    let s = setup(Some(fake.clone())).await;
    let played = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!((played.subtitles, played.beside.as_slice()), (None, [2].as_slice()));
    let read = s.playback.track_subtitles_on(&played.key, Some(2), SubtitlesAt::default()).await.unwrap();
    assert_eq!((read.text.as_str(), read.complete), (ONE, true));
    assert!(matches!(s.playback.subtitles_on(&played.key, SubtitlesAt::default()).await, Err(StreamError::NotFound)));
    let pictures = s.playback.track_subtitles_on(&played.key, Some(3), SubtitlesAt::default()).await;
    assert!(matches!(pictures, Err(StreamError::NotFound)));

    // A copy of two parts: each part's own track like it, one after the
    // other.
    let fake = Fake::new(TOKEN);
    track(&fake, "cd1.mkv", ONE, true);
    track(&fake, "cd2.mkv", ONE, true);
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!(played.subtitles, None);
    let read = s.playback.track_subtitles_on(&played.key, Some(2), SubtitlesAt::default()).await.unwrap();
    assert_eq!(read.text, format!("{ONE}\n01:00:01.000 --> 01:00:02.000\nOne\n\n"));
    assert!(read.complete);
}

#[tokio::test]
async fn picture_subtitles_are_burned_in_which_transcodes() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(3), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    assert_eq!(played.reasons, [Reason::SubtitlePictures]);
    assert_eq!(played.subtitles.as_ref().map(|s| (s.track, s.delivery, s.file)), Some((3, Delivery::Burned, None)));
    let (_, job) = fake.jobs.lock().unwrap().last().cloned().unwrap();
    assert_eq!(job.subtitle.and_then(|s| s.stream_index), Some(3));
    assert_eq!(job.video.unwrap().mode, transcoder_api::VideoMode::Transcode);
    assert!(matches!(s.playback.stream(&played.key, "subtitles.vtt").await, Err(StreamError::NotFound)));
    // Not asked to keep: nothing kept.
    s.later(1);
    assert_eq!(s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles, None);
}

#[tokio::test]
async fn subtitles_nothing_can_draw_in_are_left_out() {
    let s = setup(None).await;
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(3), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!((played.method, played.subtitles), (Method::Direct, None));
    assert_eq!(played.reasons, [Reason::SubtitlesLeftOut]);
    // Nor text beside it: nothing reads it out.
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(
        (played.method, played.subtitles, played.reasons),
        (Method::Direct, None, vec![Reason::SubtitlesLeftOut])
    );
}

#[tokio::test]
async fn a_copy_plays_without_subtitles_drawn_in_when_their_conversion_cant_start() {
    let s = setup(Some(Fake { max_jobs: 1, ..Fake::new(TOKEN) })).await;
    s.play(Who { profile: ALEX, device: PHONE }, browser()).await.unwrap();
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(3), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!((played.method, played.subtitles), (Method::Direct, None));
    assert_eq!(played.reasons, [Reason::SubtitlesLeftOut]);
    // The file as it is, not the conversion it would have been.
    assert_eq!((played.quality.playing, played.quality.server_choice), (None, None));
}

/// A player that shows text only as a stream's playlist names it gets a
/// stream for it, copying the file; when that can't start, the file as
/// it is without them.
#[tokio::test]
async fn text_named_in_a_streams_playlist_makes_a_stream_or_is_left_out() {
    let named = || DeviceProfile {
        hls: Some(Hls { segments: vec![Segments::Ts], variants: false, subtitles: true, ..Hls::default() }),
        ..plays_it_all()
    };
    let s = setup(Some(Fake { max_jobs: 1, ..Fake::new(TOKEN) })).await;
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..s.request(named()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(played.method, Method::Remux);
    assert_eq!(played.subtitles.map(|s| (s.track, s.delivery)), Some((2, Delivery::Beside)));
    // The transcoder busy: as it is, without them.
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..s.request(named()) };
    let played = s.playback.play(Who { profile: ALEX, device: PHONE }, request).await.unwrap();
    assert_eq!((played.method, played.subtitles), (Method::Direct, None));
    assert_eq!(played.reasons, [Reason::SubtitlesLeftOut]);
}

#[tokio::test]
async fn a_track_asked_for_without_its_copy_isnt_kept() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let request =
        PlayRequest { subtitles: SubtitlesAsked::Track(2), choose_subtitles: true, ..s.request(shows_webvtt()) };
    assert_eq!(s.playback.play(sam_on(TV), request).await.unwrap().subtitles.map(|s| s.track), Some(2));
    s.later(1);
    assert_eq!(s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles, None);
}

impl Setup {
    /// A second English SubRip track in the movie's file, as the first in
    /// every way a choice keeps, at stream index 4.
    async fn twin_subtitles(&self) {
        let probe: String = sqlx::query_scalar("SELECT probe FROM files WHERE path LIKE '%.mkv'")
            .fetch_one(self.db.read())
            .await
            .unwrap();
        let mut probe: serde_json::Value = serde_json::from_str(&probe).unwrap();
        let streams = probe["streams"].as_array_mut().unwrap();
        let mut twin = streams.iter().find(|s| s["index"] == 2).cloned().unwrap();
        twin["index"] = 4.into();
        streams.push(twin);
        let mut tx = self.db.write().await.unwrap();
        sqlx::query("UPDATE files SET probe = ?1 WHERE path LIKE '%.mkv'")
            .bind(probe.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn a_retry_on_the_same_copy_keeps_its_track_and_another_copy_gets_the_one_most_like_it() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    s.twin_subtitles().await;
    let first = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    let chosen = PlayRequest {
        copy: Some(first.copy),
        subtitles: SubtitlesAsked::Track(4),
        choose_subtitles: true,
        replaces: Some(first.session),
        ..s.request(shows_webvtt())
    };
    let played = s.playback.play(sam_on(TV), chosen).await.unwrap();
    assert_eq!(played.subtitles.as_ref().map(|s| s.track), Some(4));

    // Asked again after a failure, naming neither copy nor track: the same
    // copy plays, and the same track, not the first like it.
    s.later(1);
    let retry = PlayRequest { replaces: Some(played.session), ..s.request(shows_webvtt()) };
    let retried = s.playback.play(sam_on(TV), retry).await.unwrap();
    assert_eq!((retried.copy, retried.subtitles.as_ref().map(|s| s.track)), (played.copy, Some(4)));
    s.later(1);
    let fresh = s.play(sam_on(PHONE), shows_webvtt()).await.unwrap();
    assert_eq!(fresh.subtitles.map(|s| s.track), Some(2), "a new play: the track most like the choice");

    // Another copy: the track most like the choice there.
    let older = s.older_mp4().await;
    s.later(1);
    let elsewhere = PlayRequest { copy: Some(older), replaces: Some(retried.session), ..s.request(shows_webvtt()) };
    let moved = s.playback.play(sam_on(TV), elsewhere).await.unwrap();
    assert_eq!((moved.copy, moved.subtitles.map(|s| s.track)), (older, Some(2)));
}

#[tokio::test]
async fn a_copy_with_only_its_height_known_isnt_ranked_by_it() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let older = s.older_mp4().await;
    // The older copy's video is 2160 tall, its width not known: perhaps a
    // portrait video 1215 wide, so not taken for 4K.
    let probe: String = sqlx::query_scalar("SELECT probe FROM files WHERE id = ?1")
        .bind(Uuid::from_u128(500))
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let mut probe: serde_json::Value = serde_json::from_str(&probe).unwrap();
    let video = probe["streams"].as_array_mut().unwrap().iter_mut().find(|s| s["index"] == 0).unwrap();
    video["height"] = 2160.into();
    video.as_object_mut().unwrap().remove("width");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?1, width = NULL, height = 2160 WHERE id = ?2")
        .bind(probe.to_string())
        .bind(Uuid::from_u128(500))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let both = DeviceProfile { containers: vec!["mkv".into(), "mp4".into()], ..plays_it_all() };
    let played = s.play(sam_on(TV), both.clone()).await.unwrap();
    assert_ne!(played.copy, older, "the 1080p copy, of known size, first");
    let asked = PlayRequest { copy: Some(older), ..s.request(both) };
    s.later(1);
    let played = s.playback.play(sam_on(TV), asked).await.unwrap();
    assert!(played.quality.offered.iter().all(|o| o.lines.is_none()), "{:?}", played.quality.offered);
}

#[tokio::test]
async fn a_retry_keeps_a_track_picked_while_the_old_stream_played_on() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    s.twin_subtitles().await;
    let first = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    let english = PlayRequest {
        copy: Some(first.copy),
        subtitles: SubtitlesAsked::Track(4),
        choose_subtitles: true,
        replaces: Some(first.session),
        ..s.request(shows_webvtt())
    };
    let a = s.playback.play(sam_on(TV), english).await.unwrap();
    // French picked: its stream gets ready beside A, which plays on.
    s.later(1);
    let french = PlayRequest {
        copy: Some(a.copy),
        subtitles: SubtitlesAsked::Track(3),
        choose_subtitles: true,
        replaces: Some(a.session),
        keep_previous: true,
        carries: None,
        ..s.request(shows_webvtt())
    };
    let b = s.playback.play(sam_on(TV), french).await.unwrap();
    assert_eq!(b.subtitles.map(|s| s.track), Some(3));
    // A fails before B is ready, and the player asks again for A.
    s.later(1);
    let retry = PlayRequest { replaces: Some(a.session), ..s.request(shows_webvtt()) };
    let retried = s.playback.play(sam_on(TV), retry).await.unwrap();
    assert_eq!(retried.subtitles.map(|s| s.track), Some(3), "French, as just picked");
}

#[tokio::test]
async fn a_retry_keeps_a_track_asked_for_but_not_kept() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let asked = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), asked).await.unwrap();
    assert_eq!(played.subtitles.as_ref().map(|s| s.track), Some(2));
    s.later(1);
    let retry = PlayRequest { replaces: Some(played.session), ..s.request(shows_webvtt()) };
    let retried = s.playback.play(sam_on(TV), retry).await.unwrap();
    assert_eq!(retried.subtitles.map(|s| s.track), Some(2), "no choice kept, but the same track");
    s.later(1);
    assert_eq!(s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles, None, "a new play: the file's flags");
}

#[tokio::test]
async fn a_retry_keeps_a_track_asked_for_over_the_choice_kept() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let first = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    let english = PlayRequest {
        copy: Some(first.copy),
        subtitles: SubtitlesAsked::Track(2),
        choose_subtitles: true,
        replaces: Some(first.session),
        ..s.request(shows_webvtt())
    };
    let kept = s.playback.play(sam_on(TV), english).await.unwrap();
    // French asked for without its copy: shown, not kept.
    s.later(1);
    let french =
        PlayRequest { subtitles: SubtitlesAsked::Track(3), replaces: Some(kept.session), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), french).await.unwrap();
    assert_eq!(played.subtitles.as_ref().map(|s| s.track), Some(3));
    s.later(1);
    let retry = PlayRequest { replaces: Some(played.session), ..s.request(shows_webvtt()) };
    let retried = s.playback.play(sam_on(TV), retry).await.unwrap();
    assert_eq!(retried.subtitles.as_ref().map(|s| s.track), Some(3), "French still, not the English kept");
    // Retried again: still French, asked for by name.
    s.later(1);
    let retry = PlayRequest { replaces: Some(retried.session), ..s.request(shows_webvtt()) };
    assert_eq!(s.playback.play(sam_on(TV), retry).await.unwrap().subtitles.map(|s| s.track), Some(3));
    s.later(1);
    assert_eq!(s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles.map(|s| s.track), Some(2), "kept");
}

#[tokio::test]
async fn a_retry_after_off_kept_follows_a_choice_made_since() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let off = PlayRequest { subtitles: SubtitlesAsked::Off, choose_subtitles: true, ..s.request(shows_webvtt()) };
    s.playback.play(sam_on(TV), off).await.unwrap();
    s.later(1);
    // Off by the choice kept, not asked for by name.
    let a = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!(a.subtitles, None);
    // English chosen on the phone.
    s.later(1);
    let english = PlayRequest {
        copy: Some(a.copy),
        subtitles: SubtitlesAsked::Track(2),
        choose_subtitles: true,
        ..s.request(shows_webvtt())
    };
    s.playback.play(sam_on(PHONE), english).await.unwrap();
    s.later(1);
    let retry = PlayRequest { replaces: Some(a.session), ..s.request(shows_webvtt()) };
    assert_eq!(s.playback.play(sam_on(TV), retry).await.unwrap().subtitles.map(|s| s.track), Some(2));
}

#[tokio::test]
async fn a_retry_doesnt_ask_for_a_track_the_copy_no_longer_has() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    s.twin_subtitles().await;
    let first = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    let chosen = PlayRequest {
        copy: Some(first.copy),
        subtitles: SubtitlesAsked::Track(4),
        choose_subtitles: true,
        replaces: Some(first.session),
        ..s.request(shows_webvtt())
    };
    let played = s.playback.play(sam_on(TV), chosen).await.unwrap();
    // Probed again, without the twin.
    let probe: String = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    let mut probe: serde_json::Value = serde_json::from_str(&probe).unwrap();
    probe["streams"].as_array_mut().unwrap().retain(|s| s["index"] != 4);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?1").bind(probe.to_string()).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.later(1);
    let retry = PlayRequest { replaces: Some(played.session), ..s.request(shows_webvtt()) };
    let retried = s.playback.play(sam_on(TV), retry).await.unwrap();
    assert_eq!((retried.subtitles.map(|s| s.track), retried.reasons), (Some(2), vec![]), "the one like the choice");
}

#[tokio::test]
async fn subtitle_files_beside_the_movie_play_as_its_tracks() {
    let fake = Fake::new(TOKEN);
    let s = setup_with(Some(fake.clone()), &["Heat (1995).en.sdh.srt", "Heat (1995).fr.forced.sup"]).await;
    let played = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    let tracks: Vec<(Option<String>, bool, bool, bool)> =
        played.subtitle_tracks.iter().map(|t| (t.language.clone(), t.text, t.hearing_impaired, t.external)).collect();
    assert_eq!(
        tracks,
        [
            (Some("eng".into()), true, false, false),
            (Some("fre".into()), false, false, false),
            (Some("en".into()), true, true, true),
            (Some("fr".into()), false, false, true)
        ]
    );
    let (srt, sup) = (played.subtitle_tracks[2].index, played.subtitle_tracks[3].index);
    assert!(srt >= 1000 && sup >= 1000);

    // Text beside the file, read from its own.
    let chosen = PlayRequest {
        copy: Some(played.copy),
        subtitles: SubtitlesAsked::Track(srt),
        replaces: Some(played.session),
        ..s.request(shows_webvtt())
    };
    let played = s.playback.play(sam_on(TV), chosen).await.unwrap();
    assert_eq!(played.method, Method::Direct, "beside, the file plays as it is");
    assert_eq!(played.subtitles.as_ref().map(|s| (s.track, s.delivery)), Some((srt, Delivery::Beside)));
    assert!(s.body(&played, "subtitles.vtt").await.unwrap().starts_with("WEBVTT"));
    let asked = fake.subtitles.lock().unwrap().last().cloned().unwrap();
    assert!(asked.path.ends_with("Heat (1995).en.sdh.srt") && asked.stream_index.is_none(), "{asked:?}");

    // Pictures drawn in, from the file.
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(sup), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(played.subtitles.as_ref().map(|s| (s.track, s.delivery)), Some((sup, Delivery::Burned)));
    let (_, job) = fake.jobs.lock().unwrap().last().cloned().unwrap();
    let burned = job.subtitle.unwrap();
    assert_eq!(burned.stream_index, None);
    assert!(burned.external_path.unwrap().ends_with("Heat (1995).fr.forced.sup"));
    assert!(job.media.unwrap().streams.iter().all(|s| !s.external), "the file's own streams only");

    // Gone since the scan: the video plays without it, as it is where
    // only the subtitles converted it, else converted all the same.
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).fr.forced.sup")).unwrap();
    let jobs = fake.jobs.lock().unwrap().len();
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(sup), ..s.request(shows_webvtt()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!((played.method, played.subtitles), (Method::Direct, None));
    assert_eq!(fake.jobs.lock().unwrap().len(), jobs, "no conversion started");
    let request = PlayRequest { subtitles: SubtitlesAsked::Track(sup), ..s.request(browser()) };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(played.subtitles, None);
    let (_, job) = fake.jobs.lock().unwrap().last().cloned().unwrap();
    assert!(job.subtitle.is_none());
}

#[tokio::test]
async fn the_limits_an_administrator_sets_hold_over_the_hardwares() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let defaults = s.playback.default_limits().unwrap();
    assert_eq!(s.playback.conversion_limits(), Some(defaults), "the defaults until one is set");
    let set = playback::Settings {
        video_conversions: Some(1),
        streams: Some(5),
        conversions_budget_gb: 200,
        ..playback::Settings::default()
    };
    s.playback.set_settings(set).await.unwrap();
    assert_eq!(s.playback.conversion_limits(), Some((5, 1)));
    let other = playback::Settings { streams: Some(2), ..set };
    assert_eq!(s.playback.conversion_limits_with(other), Some((2, 1)), "what other settings would give");
    s.play(sam_on(PHONE), browser()).await.unwrap();
    let Err(PlayError::LimitReached { limit, .. }) = s.play(Who { profile: ALEX, device: TV }, browser()).await else {
        panic!("a second video conversion")
    };
    assert_eq!(limit, Limit::VideoConversions);

    // Kept: read again at the next start.
    let again = Playback::new(
        Context::new(s.clock.clone(), Arc::new(SeededRandom::new(8))),
        s.db.clone(),
        s.catalog.clone(),
        integrations::Connections::new(
            Context::new(s.clock.clone(), Arc::new(SeededRandom::new(9))),
            s.db.clone(),
            integrations::Registry::new(),
            integrations::SecretKey::derive(&[1; 32]),
            s.media.path().join("cache"),
        ),
        s.transcoders.clone(),
    );
    assert_eq!(again.settings(), playback::Settings::default(), "the defaults until read");
    assert_eq!(again.load_settings().await.unwrap(), set);
    assert_eq!(again.conversion_limits(), Some((5, 1)));

    let wrong = playback::Settings { video_conversions: Some(0), ..set };
    assert!(matches!(s.playback.set_settings(wrong).await, Err(playback::SettingsError::Invalid { .. })));
    let wrong = playback::Settings { streams: Some(65), ..set };
    assert!(matches!(s.playback.set_settings(wrong).await, Err(playback::SettingsError::Invalid { .. })));
    // The space for converted downloads: 1 GB to 100 TB.
    for gb in [0, 100_001] {
        let wrong = playback::Settings { conversions_budget_gb: gb, ..set };
        let refused = s.playback.set_settings(wrong).await;
        assert!(matches!(refused, Err(playback::SettingsError::Invalid { field: "conversions_budget_gb", .. })));
    }
    assert_eq!(playback::Settings::default().conversions_budget(), 50_000_000_000, "50 GB unless set");
    assert_eq!(s.playback.settings(), set, "nothing wrong is kept");

    // Two changes close together: each changes what the other saved.
    let (a, b) = tokio::join!(
        s.playback.change_settings(|now| now.video_conversions = Some(3)),
        s.playback.change_settings(|now| now.convert_video = false),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    let both = playback::Settings { video_conversions: Some(3), convert_video: false, ..set };
    assert!(a == both || b == both, "the later one holds both");
    assert_eq!(s.playback.settings(), both);
    assert_eq!(playback::Settings::read(&s.db).await.unwrap(), both, "as saved");
}

#[tokio::test]
async fn with_video_conversion_off_only_what_plays_as_it_is_plays() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let off = playback::Settings { convert_video: false, ..playback::Settings::default() };
    s.playback.set_settings(off).await.unwrap();
    let Err(PlayError::LimitReached { limit, sessions }) = s.play(sam_on(PHONE), browser()).await else {
        panic!("the video is converted")
    };
    assert_eq!(limit, Limit::NoVideoConversion);
    assert!(sessions.is_empty(), "stopping nothing would help");
    let played = s.play(sam_on(TV), plays_it_all()).await.expect("a copy that plays as it is still does");
    assert!(played.quality.offered.is_empty(), "no lower quality offered, none could be made");
    s.playback.set_settings(playback::Settings::default()).await.unwrap();
    assert!(s.play(sam_on(PHONE), browser()).await.is_ok(), "on again, it converts");
}

#[tokio::test]
async fn ending_a_session_frees_a_conversion_only_where_that_leaves_room() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let limits = playback::Settings { streams: Some(2), video_conversions: Some(1), ..playback::Settings::default() };
    s.playback.set_settings(limits).await.unwrap();
    let converts = s.play(sam_on(PHONE), browser()).await.unwrap();
    let named = Hls { segments: vec![Segments::Ts], variants: false, subtitles: true, ..Hls::default() };
    let copies = DeviceProfile { hls: Some(named), ..plays_it_all() };
    let copied = PlayRequest { subtitles: SubtitlesAsked::Track(2), ..s.request(copies) };
    let copied = s.playback.play(sam_on(TV), copied).await.unwrap();
    assert_eq!((converts.method.converts_video(), copied.method), (true, Method::Remux));
    // Past both limits, a play that converts video needs a video conversion ended.
    let Err(PlayError::LimitReached { limit, .. }) = s.play(Who { profile: ALEX, device: TV }, browser()).await else {
        panic!("a third")
    };
    assert_eq!(limit, Limit::VideoConversions);
    assert!(s.playback.frees_a_conversion(converts.session, limit));
    assert!(!s.playback.frees_a_conversion(copied.session, limit));
    // One that converts none needs any of them ended.
    assert!(s.playback.frees_a_conversion(converts.session, Limit::Conversions));
    assert!(s.playback.frees_a_conversion(copied.session, Limit::Conversions));
    assert!(!s.playback.frees_a_conversion(copied.session, Limit::Streams), "not the server's");
}

/// A movie on two files, each an hour.
async fn two_parts(fake: &Fake) -> Setup {
    setup_files(Some(fake.clone()), &["Heat (1995) - cd1.mkv", "Heat (1995) - cd2.mkv"], &[]).await
}

/// A player that plays files as they are, a list of them one after the
/// other.
fn plays_lists() -> DeviceProfile {
    DeviceProfile { part_lists: true, ..plays_it_all() }
}

fn parts_of(played: &Played) -> Vec<(Option<&str>, i64, Option<i64>)> {
    played.parts.iter().map(|p| (p.file.as_deref(), p.start_ms, p.duration_ms)).collect()
}

#[tokio::test]
async fn a_copy_of_two_parts_streams_as_one_joining_both_parts_jobs() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    assert_eq!(played.duration_ms, Some(2 * HOUR));
    assert_eq!(parts_of(&played), [(None, 0, Some(HOUR)), (None, HOUR, Some(HOUR))]);
    assert!(!played.reasons.contains(&Reason::SeveralParts), "it streams anyway");

    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs.len(), 2, "a job per part");
    assert!(jobs[0].1.input.ends_with("cd1.mkv") && jobs[1].1.input.ends_with("cd2.mkv"));
    assert_eq!((jobs[0].1.start_ms, jobs[0].1.deferred), (Some(0), false), "the first starts at once");
    assert_eq!((jobs[1].1.start_ms, jobs[1].1.deferred), (None, true), "the second when the player gets there");

    assert_eq!(s.body(&played, "master.m3u8").await.unwrap(), "#EXTM3U\nindex.m3u8\n");
    let index = s.body(&played, "index.m3u8").await.unwrap();
    assert!(
        index.ends_with("#EXTINF:6.000,\np1-0.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:6.000,\np2-0.ts\n#EXT-X-ENDLIST\n"),
        "{index}"
    );
    assert_eq!(s.body(&played, "p2-0.ts").await.unwrap(), "segment 0.ts");
    for name in ["0.ts", "p3-0.ts", "p0-0.ts", "p1-index.m3u8", "v1.m3u8", "p1-../info"] {
        assert!(matches!(s.playback.stream(&played.key, name).await, Err(StreamError::NotFound)), "{name}");
    }

    // Played into the second part: the position is in the whole movie.
    s.later(10);
    s.report(sam_on(PHONE), &played, HOUR + 600_000, PlayState::Stopped).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(HOUR + 600_000));
    assert!(fake.running.lock().unwrap().is_empty(), "both jobs end with it");

    // Resumed in the second part: its job is made first and starts there,
    // the first's waits.
    s.later(1);
    let again = s.play(sam_on(PHONE), browser()).await.unwrap();
    assert_eq!(again.start_ms, HOUR + 600_000);
    let jobs = fake.jobs.lock().unwrap().clone();
    assert!(jobs[2].1.input.ends_with("cd2.mkv") && jobs[3].1.input.ends_with("cd1.mkv"));
    assert_eq!((jobs[2].1.start_ms, jobs[2].1.deferred), (Some(600_000), false));
    assert_eq!((jobs[3].1.start_ms, jobs[3].1.deferred), (None, true));
    assert_eq!(s.body(&again, "p2-0.ts").await.unwrap(), "segment 0.ts", "the jobs in the parts' order");
}

#[tokio::test]
async fn a_copy_of_two_parts_is_watched_at_ninety_percent_of_both() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    s.later(10);
    s.report(sam_on(PHONE), &played, HOUR + 60_000, PlayState::Paused).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(HOUR + 60_000), "past the first part, not watched");
    s.later(10);
    s.report(sam_on(PHONE), &played, 2 * HOUR * 9 / 10, PlayState::Stopped).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, None, "watched");
}

#[tokio::test]
async fn a_copy_of_two_parts_gives_each_parts_markers_where_the_part_starts() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let files: Vec<Uuid> =
        sqlx::query_scalar("SELECT file_id FROM copy_parts ORDER BY position").fetch_all(s.db.read()).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    for (file, kind, start, end) in [(files[0], "intro", 30_000, 90_000), (files[1], "credits", 2_000_000, 3_500_000)] {
        sqlx::query(r#"INSERT INTO markers (file_id, kind, start, "end", source) VALUES (?1, ?2, ?3, ?4, 'owner')"#)
            .bind(file)
            .bind(kind)
            .bind(start)
            .bind(end)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let played = s.playback.play(sam_on(TV), s.request(plays_lists())).await.unwrap();
    let markers: Vec<(MarkerKind, i64, i64)> = played.markers.iter().map(|m| (m.kind, m.start, m.end)).collect();
    assert_eq!(
        markers,
        [(MarkerKind::Intro, 30_000, 90_000), (MarkerKind::Credits, HOUR + 2_000_000, HOUR + 3_500_000)]
    );

    // Before the second part's credits, at 76 % of the whole, a resume
    // point; past them, at 78 %, watched.
    s.later(2);
    s.report(sam_on(TV), &played, HOUR + 1_900_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    assert_eq!(s.resume_point(SAM).await, Some(HOUR + 1_900_000));
    s.later(10);
    s.report(sam_on(TV), &played, HOUR + 2_010_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    assert_eq!(s.resume_point(SAM).await, None, "watched at the credits");
}

#[tokio::test]
async fn a_player_of_lists_plays_the_parts_as_they_are_one_after_the_other() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let mut request = s.request(plays_lists());
    request.start_ms = Some(HOUR + 5_000);
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(played.method, Method::Direct);
    assert_eq!(
        (played.entry.as_str(), played.start_ms, played.duration_ms),
        ("part1.mkv", HOUR + 5_000, Some(2 * HOUR))
    );
    assert_eq!(parts_of(&played), [(Some("part1.mkv"), 0, Some(HOUR)), (Some("part2.mkv"), HOUR, Some(HOUR))]);
    assert!(fake.jobs.lock().unwrap().is_empty());
    let StreamAnswer::File { path, .. } = s.playback.stream(&played.key, "part2.mkv").await.unwrap() else {
        panic!("not the file")
    };
    assert!(path.as_str().ends_with("cd2.mkv"), "{}", path.as_str());
    for name in ["file.mkv", "part3.mkv", "index.m3u8"] {
        assert!(matches!(s.playback.stream(&played.key, name).await, Err(StreamError::NotFound)), "{name}");
    }
}

#[tokio::test]
async fn a_player_of_one_file_gets_parts_it_plays_as_they_are_joined_in_a_remux() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(played.method, Method::Remux);
    assert_eq!(played.reasons, [Reason::SeveralParts]);
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);

    // Without a stream it takes, it doesn't play, and says why.
    let no_hls = DeviceProfile { hls: None, ..plays_it_all() };
    match s.play(sam_on(TV), no_hls).await {
        Err(PlayError::NotPlayable(reasons)) => {
            assert!(reasons.contains(&Reason::SeveralParts) && reasons.contains(&Reason::NoStreams), "{reasons:?}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_file_asked_for_where_there_is_none_ends_none_of_the_devices_sessions() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let playing = s.play(sam_on(TV), browser()).await.unwrap();
    s.report(sam_on(TV), &playing, 60_000, PlayState::Playing).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().len();

    // A Jellyfin app asks the same device for the file: there's none, only
    // the stream joining both parts (#51).
    let file = PlayRequest { asked: Some(playback::Asked::Direct), direct_only: true, ..s.request(plays_it_all()) };
    match s.playback.play(sam_on(TV), file).await {
        Err(PlayError::NotPlayable(reasons)) => assert!(reasons.contains(&Reason::SeveralParts), "{reasons:?}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(fake.jobs.lock().unwrap().len(), jobs, "no stream started");
    s.later(10);
    s.report(sam_on(TV), &playing, 70_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.body(&playing, "p1-0.ts").await.unwrap(), "segment 0.ts", "it plays on");
}

#[tokio::test]
async fn subtitles_beside_a_copy_of_two_parts_are_both_parts_in_one_timeline() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let request = PlayRequest {
        subtitles: SubtitlesAsked::Track(2),
        ..s.request(DeviceProfile { subtitles: vec!["webvtt".into()], ..plays_it_all() })
    };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert_eq!(played.subtitles.as_ref().map(|s| (s.track, s.delivery)), Some((2, Delivery::Beside)));
    let text = s.body(&played, "subtitles.vtt").await.unwrap();
    assert_eq!(text, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nHello\n\n01:00:00.000 --> 01:00:01.000\nHello\n\n");
    let asked = fake.subtitles.lock().unwrap().clone();
    assert!(asked[0].path.ends_with("cd1.mkv") && asked[1].path.ends_with("cd2.mkv"), "{asked:?}");
}

/// Waits for the fake's touches to come to `n`.
async fn touched(fake: &Fake, n: usize) -> Vec<String> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let touched = fake.touched.lock().unwrap().clone();
            if touched.len() >= n {
                return touched;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_part_left_behind_lets_its_job_go_and_one_ahead_is_kept() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    s.later(10);
    s.report(sam_on(PHONE), &played, 1_000, PlayState::Playing).await.unwrap();
    assert_eq!(touched(&fake, 1).await, ["job2"], "the part ahead, not the one playing");

    // Read ahead into the second part, and paused in the first: both kept.
    s.body(&played, "p2-0.ts").await.unwrap();
    s.later(10);
    s.report(sam_on(PHONE), &played, HOUR - 5_000, PlayState::Paused).await.unwrap();
    let mut both = touched(&fake, 3).await;
    both[1..].sort();
    assert_eq!(both, ["job2", "job1", "job2"]);

    // Played into the second part, the first's, left behind, isn't kept.
    s.later(10);
    s.report(sam_on(PHONE), &played, HOUR + 1_000, PlayState::Playing).await.unwrap();
    s.later(10);
    s.report(sam_on(PHONE), &played, HOUR + 2_000, PlayState::Paused).await.unwrap();
    assert_eq!(touched(&fake, 4).await[3..], ["job2"]);
}

#[tokio::test]
async fn a_session_ended_unplayed_leaves_no_progress_and_no_jobs() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    // Started ten minutes in, which a stop would keep.
    let mut request = s.request(browser());
    request.start_ms = Some(600_000);
    let played = s.playback.play(sam_on(PHONE), request).await.unwrap();
    s.later(10);
    s.playback.discard(SAM, played.session).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fake.running.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(s.resume_point(SAM).await, None);
    assert!(matches!(s.playback.stream(&played.key, "index.m3u8").await, Err(StreamError::Gone)));
    let written: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM progress").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(written, 0, "nothing written");
}

#[tokio::test]
async fn subtitles_no_part_can_read_now_are_an_error_as_for_one() {
    let fake = Fake::new(TOKEN);
    for end in ["cd1.mkv", "cd2.mkv"] {
        fake.unreadable_subtitles.lock().unwrap().push(end.into());
    }
    let s = two_parts(&fake).await;
    let request = PlayRequest {
        subtitles: SubtitlesAsked::Track(2),
        ..s.request(DeviceProfile { subtitles: vec!["webvtt".into()], ..plays_it_all() })
    };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    assert!(matches!(s.playback.stream(&played.key, "subtitles.vtt").await, Err(StreamError::Unavailable(_))));
}

#[tokio::test]
async fn parts_converted_for_each_other_tell_automatic_the_original_is_converted() {
    let fake = Fake::new(TOKEN);
    fake.videos.lock().unwrap().push(("cd1.mkv".into(), "h264".into(), 1920, 1080));
    let s = two_parts(&fake).await;
    let lower = s.at(browser(), Some(Quality::Fixed(QualityId::M4)));
    let played = s.playback.play(sam_on(PHONE), lower).await.unwrap();
    assert_eq!(played.quality.playing, Some(QualityId::M4));
    assert_eq!(played.quality.server_choice, Some(QualityId::M12), "the H.264 part is converted at the Original too");
}

#[tokio::test]
async fn parts_that_would_stream_unalike_are_all_converted() {
    let fake = Fake::new(TOKEN);
    fake.videos.lock().unwrap().push(("cd2.mkv".into(), "h264".into(), 1920, 1080));
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    assert!(played.reasons.contains(&Reason::SeveralParts), "{:?}", played.reasons);
    let jobs = fake.jobs.lock().unwrap().clone();
    let modes: Vec<_> = jobs.iter().map(|(_, j)| j.video.as_ref().map(|v| v.mode)).collect();
    assert_eq!(
        modes,
        [Some(transcoder_api::VideoMode::Transcode), Some(transcoder_api::VideoMode::Transcode)],
        "the H.264 isn't copied"
    );
    assert_eq!(jobs[0].1.segment_format, jobs[1].1.segment_format);
}

#[tokio::test]
async fn parts_alike_stream_alike_without_converting_more() {
    let fake = Fake::new(TOKEN);
    for end in ["cd1.mkv", "cd2.mkv"] {
        fake.videos.lock().unwrap().push((end.into(), "h264".into(), 1920, 1080));
    }
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    assert_eq!(played.method, Method::Remux);
    assert!(!played.reasons.contains(&Reason::SeveralParts), "{:?}", played.reasons);
}

#[tokio::test]
async fn parts_of_other_sizes_stream_in_one_size() {
    let fake = Fake::new(TOKEN);
    fake.videos.lock().unwrap().push(("cd2.mkv".into(), "hevc".into(), 1280, 720));
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    let jobs = fake.jobs.lock().unwrap().clone();
    assert!(jobs.iter().all(|(_, j)| j.variants.is_empty()), "no sizes to move between");

    // Alike, each part's job makes the same sizes.
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    s.play(sam_on(PHONE), browser()).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().clone();
    assert!(!jobs[0].1.variants.is_empty());
    assert_eq!(jobs[0].1.variants, jobs[1].1.variants);
}

#[tokio::test]
async fn each_part_of_a_stream_says_what_it_sends() {
    let fake = Fake::new(TOKEN);
    fake.videos.lock().unwrap().push(("cd2.mkv".into(), "hevc".into(), 1280, 720));
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    let size = |out: &Option<playback::StreamOut>| {
        let video = out.as_ref().unwrap().video.clone().unwrap();
        (video.copied, video.width, video.height)
    };
    let sizes: Vec<_> = played.parts.iter().map(|p| size(&p.output)).collect();
    assert_eq!(sizes[1], (false, Some(1280), Some(720)), "the second its own size");
    assert_ne!(sizes[0], sizes[1]);
    assert_eq!(size(&played.output), sizes[0], "it starts in the first");

    // Resumed in the second, that's what it sends first.
    s.later(10);
    s.report(sam_on(PHONE), &played, HOUR + 600_000, PlayState::Stopped).await.unwrap();
    s.later(1);
    let again = s.play(sam_on(PHONE), browser()).await.unwrap();
    assert_eq!(again.parts.iter().map(|p| size(&p.output)).collect::<Vec<_>>(), sizes);
    assert_eq!(size(&again.output), sizes[1]);

    // Played as they are, and of one file, the parts say nothing more.
    let as_they_are = s.play(sam_on(TV), plays_lists()).await.unwrap();
    assert_eq!(as_they_are.method, Method::Direct);
    assert!(as_they_are.parts.iter().all(|p| p.output.is_none()));
    let one = setup(Some(Fake::new(TOKEN))).await;
    let played = one.play(sam_on(PHONE), browser()).await.unwrap();
    assert!(played.output.is_some() && played.parts.iter().all(|p| p.output.is_none()));
}

#[tokio::test]
async fn activity_shows_the_part_playing() {
    let fake = Fake::new(TOKEN);
    fake.videos.lock().unwrap().push(("cd2.mkv".into(), "hevc".into(), 1280, 720));
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "ac3".into(), 6, None));
    let s = two_parts(&fake).await;
    // What goes in, what comes out and at what bitrate.
    let shown = || {
        let live = s.playback.live().remove(0);
        let source = live.source.unwrap();
        let (video, audio) = (source.video.unwrap(), source.audio.unwrap());
        let out = live.output.map(|o| o.video.unwrap()).map(|v| (v.height, v.kbps));
        ((video.height, audio.codec), out, live.kbps)
    };
    let original = |profile| s.playback.play(sam_on(PHONE), s.at(profile, Some(Quality::Original)));
    let played = original(browser()).await.unwrap();
    let said = |part: &playback::PlayedPart| {
        let source = part.source.clone().unwrap();
        (source.video.unwrap().height, source.audio.unwrap().codec)
    };
    assert_eq!(said(&played.parts[1]), (Some(720), "ac3".to_owned()), "the decision says each part's file");
    let of = |n: usize| {
        let video = played.parts[n].output.clone().unwrap().video.unwrap();
        (said(&played.parts[n]), Some((video.height, video.kbps)), video.kbps)
    };
    assert_ne!(of(0), of(1));
    s.report(sam_on(PHONE), &played, HOUR - 5_000, PlayState::Playing).await.unwrap();
    assert_eq!(shown(), of(0));
    // Played on past the join, before the next report says so.
    s.later(6);
    assert_eq!(shown(), of(1));
    // Sought back.
    s.report(sam_on(PHONE), &played, 60_000, PlayState::Playing).await.unwrap();
    assert_eq!(shown(), of(0));
    s.report(sam_on(PHONE), &played, 60_000, PlayState::Stopped).await.unwrap();

    // Played as they are, one after the other.
    let takes_all =
        DeviceProfile { audio_decode: vec!["aac".into(), "ac3".into()], audio_channels: 6, ..plays_lists() };
    let played = original(takes_all).await.unwrap();
    assert_eq!(played.method, Method::Direct);
    s.report(sam_on(PHONE), &played, HOUR + 5_000, PlayState::Playing).await.unwrap();
    assert_eq!(shown().0, (Some(720), "ac3".to_owned()));
}

#[tokio::test]
async fn one_parts_subtitles_unreadable_for_now_leave_the_others_showing() {
    let fake = Fake::new(TOKEN);
    fake.unreadable_subtitles.lock().unwrap().push("cd2.mkv".into());
    let s = two_parts(&fake).await;
    let request = PlayRequest {
        subtitles: SubtitlesAsked::Track(2),
        ..s.request(DeviceProfile { subtitles: vec!["webvtt".into()], ..plays_it_all() })
    };
    let played = s.playback.play(sam_on(TV), request).await.unwrap();
    let StreamAnswer::Subtitles { complete, .. } = s.playback.stream(&played.key, "subtitles.vtt").await.unwrap()
    else {
        panic!("not subtitles")
    };
    assert!(!complete, "the second part's are asked for again");
    let text = s.body(&played, "subtitles.vtt").await.unwrap();
    assert_eq!(text, "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nHello\n\n");
}

#[tokio::test]
async fn parts_converted_alike_but_for_their_range_are_all_made_sdr() {
    let fake = Fake { hdr_hardware: true, ..Fake::new(TOKEN) };
    fake.videos.lock().unwrap().push(("cd1.mkv".into(), "hevc-hdr10".into(), 1920, 1080));
    fake.videos.lock().unwrap().push(("cd2.mkv".into(), "h264".into(), 1920, 1080));
    let s = two_parts(&fake).await;
    // A TV that shows HDR10 in HEVC and plays no H.264.
    let tv = DeviceProfile {
        hdr: vec![Hdr::Hdr10],
        hls: Some(Hls { segments: vec![Segments::Fmp4], variants: false, subtitles: false, ..Hls::default() }),
        ..plays_it_all()
    };
    let played = s.play(sam_on(TV), tv).await.unwrap();
    assert_eq!(played.method, Method::Transcode);
    let jobs = fake.jobs.lock().unwrap().clone();
    let videos: Vec<_> =
        jobs.iter().map(|(_, j)| j.video.as_ref().map(|v| (v.mode, v.codec, v.dynamic_range))).collect();
    let sdr = Some((transcoder_api::VideoMode::Transcode, transcoder_api::VideoCodec::Hevc, OutputRange::Sdr));
    assert_eq!(videos, [sdr, sdr], "the first part's HDR isn't kept for the second's SDR");
}

#[tokio::test]
async fn a_part_whose_job_expired_is_made_again_when_sought_back_to() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(PHONE), browser()).await.unwrap();
    // Played into the second part long enough for the first's job to
    // expire.
    s.body(&played, "p2-0.ts").await.unwrap();
    fake.running.lock().unwrap().retain(|job| job != "job1");

    // Sought back: the first part's job is made again, to start when
    // asked, and the player's playlist still names its files.
    assert_eq!(s.body(&played, "p1-0.ts").await.unwrap(), "segment 0.ts");
    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs.len(), 3);
    let (id, again) = &jobs[2];
    assert_eq!(id, "job3");
    assert!(again.input.ends_with("cd1.mkv"));
    assert_eq!((again.start_ms, again.deferred), (None, true));
    assert_eq!(again.video, jobs[0].1.video);
    let index = s.body(&played, "index.m3u8").await.unwrap();
    assert!(index.contains("p1-0.ts") && index.contains("p2-0.ts"), "{index}");
    assert_eq!(fake.jobs.lock().unwrap().len(), 3, "made once");

    // The session's end ends it.
    s.later(10);
    s.report(sam_on(PHONE), &played, 60_000, PlayState::Stopped).await.unwrap();
    assert!(fake.running.lock().unwrap().is_empty(), "{:?}", fake.running.lock().unwrap());
}

#[tokio::test]
async fn parts_whose_sound_differs_are_all_converted_to_one_sound() {
    let fake = Fake::new(TOKEN);
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "ac3".into(), 6, None));
    let s = two_parts(&fake).await;
    // It decodes both, in 5.1: each part's could be copied.
    let surround =
        DeviceProfile { audio_decode: vec!["aac".into(), "ac3".into()], audio_channels: 6, ..plays_it_all() };
    let played = s.play(sam_on(TV), surround).await.unwrap();
    assert_eq!(played.method, Method::Audio);
    assert!(played.reasons.contains(&Reason::SeveralParts), "{:?}", played.reasons);
    let jobs = fake.jobs.lock().unwrap().clone();
    let sounds: Vec<_> =
        jobs.iter().map(|(_, j)| j.audio.as_ref().map(|a| (a.mode, a.codec, a.channels, a.stream_index))).collect();
    let aac = Some((transcoder_api::AudioMode::Transcode, transcoder_api::AudioCodec::Aac, Some(2), Some(1)));
    assert_eq!(sounds, [aac, aac], "AAC, as the stereo part has it, in its channels");
    assert!(jobs.iter().all(|(_, j)| j.video.as_ref().is_some_and(|v| v.mode == transcoder_api::VideoMode::Copy)));
}

#[tokio::test]
async fn a_part_whose_sound_is_converted_for_the_others_gives_its_video_what_that_frees() {
    let fake = Fake::new(TOKEN);
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "ac3".into(), 6, None));
    let s = two_parts(&fake).await;
    // The second part's AC-3 would be copied, at 640 kbit/s.
    let surround = DeviceProfile { audio_decode: vec!["aac".into(), "ac3".into()], audio_channels: 6, ..browser() };
    s.playback.play(sam_on(PHONE), s.at(surround, Some(Quality::Fixed(QualityId::M4)))).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().clone();
    let kbps: Vec<_> = jobs.iter().map(|(_, j)| j.video.as_ref().and_then(|v| v.max_bitrate_kbps)).collect();
    assert_eq!(kbps, [Some(4_000 - 192), Some(4_000 - 192)], "both beside stereo AAC");
}

#[tokio::test]
async fn parts_joined_in_aac_keep_to_the_channels_it_decodes_of_aac() {
    let fake = Fake::new(TOKEN);
    fake.audios.lock().unwrap().push(("cd1.mkv".into(), "eac3".into(), 6, None));
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "ac3".into(), 6, None));
    let s = two_parts(&fake).await;
    // A 5.1 receiver, AAC decoded in stereo only, retried with the sound
    // converted: the first part becomes AC-3 (not E-AC-3 again), the
    // second E-AC-3 (not AC-3 again), so the two are joined in AAC, in
    // stereo.
    let receiver = DeviceProfile {
        audio_decode: vec!["aac".into()],
        audio_decode_channels: [("aac".to_owned(), 2)].into(),
        audio_passthrough: vec!["eac3".into(), "ac3".into()],
        audio_channels: 6,
        ..plays_it_all()
    };
    let request = PlayRequest { no_copy: playback::NoCopy { video: false, audio: true }, ..s.request(receiver) };
    s.playback.play(sam_on(TV), request).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().clone();
    let sounds: Vec<_> = jobs.iter().map(|(_, j)| j.audio.as_ref().map(|a| (a.codec, a.channels))).collect();
    let aac = Some((transcoder_api::AudioCodec::Aac, Some(2)));
    assert_eq!(sounds, [aac, aac]);
}

/// Two parts streamed, played into the second long enough for the first's
/// job to expire.
async fn first_part_expired(fake: &Fake, s: &Setup, profile: DeviceProfile) -> Played {
    let played = s.play(sam_on(PHONE), profile).await.unwrap();
    s.body(&played, "index.m3u8").await.unwrap();
    s.body(&played, &format!("p2-0.{}", segment_extension(fake))).await.unwrap();
    fake.running.lock().unwrap().retain(|job| job != "job1");
    played
}

fn segment_extension(fake: &Fake) -> &'static str {
    match fake.jobs.lock().unwrap().first().map(|(_, j)| j.segment_format) {
        Some(transcoder_api::SegmentFormat::Fmp4) => "m4s",
        _ => "ts",
    }
}

#[tokio::test]
async fn a_part_expired_is_made_again_only_for_its_own_files() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = first_part_expired(&fake, &s, browser()).await;
    // The playlists are the ones read before: nothing is made for them.
    let index = s.body(&played, "index.m3u8").await.unwrap();
    assert!(index.contains("p1-0.ts"), "{index}");
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_part_made_otherwise_than_before_plays_again() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let played = first_part_expired(&fake, &s, browser()).await;
    *fake.segment_count.lock().unwrap() = 601;
    assert!(matches!(s.playback.stream(&played.key, "p1-0.ts").await, Err(StreamError::Gone)));
    assert_eq!(fake.jobs.lock().unwrap().len(), 3);
    assert!(!fake.running.lock().unwrap().contains(&"job3".to_owned()), "the job made otherwise ends");
    // Asked again, it isn't made again.
    assert!(matches!(s.playback.stream(&played.key, "p1-1.ts").await, Err(StreamError::Gone)));
    assert_eq!(fake.jobs.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn a_part_whose_copy_was_converted_is_converted_again() {
    let fake = Fake::new(TOKEN);
    *fake.copies_converted.lock().unwrap() = true;
    let s = two_parts(&fake).await;
    let played = first_part_expired(&fake, &s, plays_it_all()).await;
    assert_eq!(s.body(&played, "p1-0.ts").await.unwrap(), "segment 0.ts");
    let (_, again) = fake.jobs.lock().unwrap()[2].clone();
    assert_eq!(again.video.map(|v| v.mode), Some(transcoder_api::VideoMode::Transcode));
}

#[tokio::test]
async fn a_part_converted_in_fmp4_isnt_made_again_its_init_the_encoders_of_the_time() {
    let fake = Fake::new(TOKEN);
    let s = two_parts(&fake).await;
    let fmp4 = DeviceProfile {
        hls: Some(Hls { segments: vec![Segments::Fmp4], variants: false, subtitles: false, ..Hls::default() }),
        ..browser()
    };
    let played = first_part_expired(&fake, &s, fmp4).await;
    assert!(matches!(s.playback.stream(&played.key, "p1-0.m4s").await, Err(StreamError::Gone)));
    assert_eq!(fake.jobs.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn parts_whose_sound_differs_only_in_its_rate_are_converted_at_one() {
    let fake = Fake::new(TOKEN);
    fake.audios.lock().unwrap().push(("cd1.mkv".into(), "aac".into(), 2, Some(44_100)));
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "aac".into(), 2, Some(48_000)));
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(played.method, Method::Audio);
    let jobs = fake.jobs.lock().unwrap().clone();
    let rates: Vec<_> = jobs.iter().map(|(_, j)| j.audio.as_ref().and_then(|a| a.sample_rate)).collect();
    assert_eq!(rates, [Some(48_000), Some(48_000)]);
}

#[tokio::test]
async fn parts_at_two_rates_without_a_transcoder_wait_for_it() {
    let fake = Fake::new(TOKEN);
    fake.audios.lock().unwrap().push(("cd1.mkv".into(), "aac".into(), 2, Some(44_100)));
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "aac".into(), 2, Some(48_000)));
    let s = two_parts(&fake).await;
    s.transcoders.set(None);
    // Not "no copy plays here": it plays once the transcoder is back.
    match s.play(sam_on(TV), plays_it_all()).await {
        Err(PlayError::Unavailable(_)) => {}
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_part_without_sound_leaves_the_others_sound_as_it_is() {
    let fake = Fake::new(TOKEN);
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "none".into(), 0, None));
    let s = two_parts(&fake).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(played.method, Method::Remux);
    let (_, first) = fake.jobs.lock().unwrap()[0].clone();
    assert_eq!(first.audio.map(|a| a.mode), Some(transcoder_api::AudioMode::Copy));
}

#[tokio::test]
async fn parts_converted_from_a_rate_not_known_are_converted_at_one() {
    let fake = Fake::new(TOKEN);
    // A browser converts both parts' AC-3; the first's rate is known.
    fake.audios.lock().unwrap().push(("cd1.mkv".into(), "ac3".into(), 2, Some(48_000)));
    fake.audios.lock().unwrap().push(("cd2.mkv".into(), "ac3".into(), 2, None));
    let s = two_parts(&fake).await;
    s.play(sam_on(PHONE), browser()).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().clone();
    let rates: Vec<_> = jobs.iter().map(|(_, j)| j.audio.as_ref().and_then(|a| a.sample_rate)).collect();
    assert_eq!(rates, [Some(48_000), Some(48_000)]);
}

#[tokio::test]
async fn parts_converted_from_rates_none_knows_are_converted_at_one() {
    let fake = Fake::new(TOKEN);
    for end in ["cd1.mkv", "cd2.mkv"] {
        fake.audios.lock().unwrap().push((end.into(), "ac3".into(), 2, None));
    }
    let s = two_parts(&fake).await;
    s.play(sam_on(PHONE), browser()).await.unwrap();
    let jobs = fake.jobs.lock().unwrap().clone();
    let rates: Vec<_> = jobs.iter().map(|(_, j)| j.audio.as_ref().and_then(|a| a.sample_rate)).collect();
    assert_eq!(rates, [Some(48_000), Some(48_000)]);
}

/// Limits read now: the access a test sets, whatever a request carried.
struct Now(std::sync::Mutex<Result<catalog::Access, String>>);

impl playback::LimitsNow for Now {
    fn access<'a>(
        &'a self,
        _: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        let now = self.0.lock().unwrap().clone();
        Box::pin(std::future::ready(now))
    }
}

#[tokio::test]
async fn limits_changed_while_a_play_starts_end_it() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let now = Arc::new(Now(std::sync::Mutex::new(Ok(catalog::Access::everything()))));
    s.playback.set_limits(now.clone());
    s.play(sam_on(TV), plays_it_all()).await.unwrap();
    // The request's limits let it through, read before they changed: no
    // library now.
    *now.0.lock().unwrap() = Ok(catalog::Access::nothing());
    let refused = s.play(sam_on(PHONE), plays_it_all()).await;
    assert!(matches!(refused, Err(PlayError::NotFound)), "{refused:?}");
    assert_eq!(s.playback.sessions(), 1, "the one that started before, on the TV");
    // Limits that can't be read refuse it too.
    *now.0.lock().unwrap() = Err("unreadable".into());
    let unread = s.play(sam_on(PHONE), plays_it_all()).await;
    assert!(matches!(unread, Err(PlayError::Unavailable(Unplayable::LimitsUnreadable))), "its own reason: {unread:?}");
    // Refused, the device's own session plays on.
    *now.0.lock().unwrap() = Ok(catalog::Access::nothing());
    assert!(matches!(s.play(sam_on(TV), plays_it_all()).await, Err(PlayError::NotFound)));
    assert_eq!(s.playback.sessions(), 1, "the TV's, left alone");
}

#[tokio::test]
async fn a_queue_whose_limits_cant_be_read_says_so() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let now = Arc::new(Now(std::sync::Mutex::new(Ok(catalog::Access::everything()))));
    s.playback.set_limits(now.clone());
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert!(s.playback.queue(played.session).await.is_ok());
    *now.0.lock().unwrap() = Err("unreadable".into());
    let queue = s.playback.queue(played.session).await;
    assert!(matches!(queue, Err(playback::QueueError::LimitsUnreadable(_))), "its own reason: {queue:?}");
}

/// Limits read now that change once, as a play's session starts: the
/// first `before` reads let everything through, and the change lands just
/// after the last of them, before the session is held (`then` from there).
struct ChangingAsItStarts {
    playback: std::sync::OnceLock<Playback>,
    reads: std::sync::atomic::AtomicUsize,
    before: usize,
    then: std::sync::Mutex<catalog::Access>,
    /// What the change may touch.
    change: playback::LimitsChange,
}

impl playback::LimitsNow for ChangingAsItStarts {
    fn access<'a>(
        &'a self,
        _: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        let read = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if read + 1 == self.before {
            // Saved as this read is answered: the API then checks what plays.
            self.playback.get().unwrap().limits_changed(self.change.clone());
        }
        let now = if read < self.before { catalog::Access::everything() } else { self.then.lock().unwrap().clone() };
        Box::pin(std::future::ready(Ok(now)))
    }
}

async fn changing_as_it_starts(then: catalog::Access) -> (Setup, Arc<ChangingAsItStarts>) {
    let s = setup(Some(Fake::new(TOKEN))).await;
    // The TV's first play reads them twice; the next, twice more before
    // its session is held.
    let limits = Arc::new(ChangingAsItStarts {
        playback: std::sync::OnceLock::new(),
        reads: std::sync::atomic::AtomicUsize::new(0),
        before: 4,
        then: std::sync::Mutex::new(then),
        change: playback::LimitsChange::Everything,
    });
    let _ = limits.playback.set(s.playback.clone());
    s.playback.set_limits(limits.clone());
    (s, limits)
}

#[tokio::test]
async fn limits_changed_just_before_a_session_is_held_leave_the_devices_playing() {
    let (s, limits) = changing_as_it_starts(catalog::Access::nothing()).await;
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    // Played again on the TV, its limits change once both reads passed:
    // read again, they refuse it before the TV's session is ended.
    let refused = s.play(sam_on(TV), plays_it_all()).await;
    assert!(matches!(refused, Err(PlayError::NotFound)), "{refused:?}");
    assert_eq!(limits.reads.load(std::sync::atomic::Ordering::SeqCst), 5, "read again once");
    assert_eq!(s.playback.sessions(), 1, "the TV's first, playing on");
    assert!(s.playback.stream(&first.key, "file.mkv").await.is_ok(), "still the TV's");
}

#[tokio::test]
async fn a_stream_its_limits_refuse_before_its_held_has_its_jobs_ended() {
    let fake = Fake::new(TOKEN);
    let s = setup(Some(fake.clone())).await;
    let limits = Arc::new(ChangingAsItStarts {
        playback: std::sync::OnceLock::new(),
        reads: std::sync::atomic::AtomicUsize::new(0),
        before: 2,
        then: std::sync::Mutex::new(catalog::Access::nothing()),
        change: playback::LimitsChange::Everything,
    });
    let _ = limits.playback.set(s.playback.clone());
    s.playback.set_limits(limits.clone());
    // A browser's stream, its job started, then refused as its limits are
    // read again.
    let refused = s.play(sam_on(PHONE), browser()).await;
    assert!(matches!(refused, Err(PlayError::NotFound)), "{refused:?}");
    assert!(!fake.jobs.lock().unwrap().is_empty(), "its stream was started");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fake.running.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("its jobs end");
}

#[tokio::test]
async fn limits_changed_just_before_a_session_is_held_that_still_let_it_play() {
    let (s, limits) = changing_as_it_starts(catalog::Access::everything()).await;
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    let again = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(limits.reads.load(std::sync::atomic::Ordering::SeqCst), 5, "read again once");
    assert_eq!(s.playback.sessions(), 1, "the new one, in the first's place");
    assert!(matches!(s.playback.stream(&first.key, "file.mkv").await, Err(StreamError::Gone)));
    assert!(s.playback.stream(&again.key, "file.mkv").await.is_ok());
}

#[tokio::test]
async fn a_change_that_cant_touch_the_play_doesnt_have_its_limits_read_again() {
    let none = catalog::Access::nothing();
    for change in [
        playback::LimitsChange::Profiles(vec![Uuid::from_u128(2)]),
        playback::LimitsChange::Libraries(vec![Uuid::from_u128(77)]),
    ] {
        let s = setup(Some(Fake::new(TOKEN))).await;
        let limits = Arc::new(ChangingAsItStarts {
            playback: std::sync::OnceLock::new(),
            reads: std::sync::atomic::AtomicUsize::new(0),
            before: 4,
            then: std::sync::Mutex::new(none.clone()),
            change: change.clone(),
        });
        let _ = limits.playback.set(s.playback.clone());
        s.playback.set_limits(limits.clone());
        s.play(sam_on(TV), plays_it_all()).await.unwrap();
        s.play(sam_on(TV), plays_it_all()).await.unwrap();
        assert_eq!(limits.reads.load(std::sync::atomic::Ordering::SeqCst), 4, "not read again for {change:?}");
    }
    // One in the work's own library is.
    let s = setup(Some(Fake::new(TOKEN))).await;
    let library: Uuid = sqlx::query_scalar("SELECT library_id FROM library_works WHERE work_id = ?1")
        .bind(s.work)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    let limits = Arc::new(ChangingAsItStarts {
        playback: std::sync::OnceLock::new(),
        reads: std::sync::atomic::AtomicUsize::new(0),
        before: 4,
        then: std::sync::Mutex::new(none),
        change: playback::LimitsChange::Libraries(vec![library]),
    });
    let _ = limits.playback.set(s.playback.clone());
    s.playback.set_limits(limits.clone());
    s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert!(matches!(s.play(sam_on(TV), plays_it_all()).await, Err(PlayError::NotFound)));
    assert_eq!(limits.reads.load(std::sync::atomic::Ordering::SeqCst), 5, "read again once");
}

#[tokio::test]
async fn a_play_waits_for_limits_being_saved_and_reads_them_as_saved() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let now = Arc::new(Now(std::sync::Mutex::new(Ok(catalog::Access::everything()))));
    s.playback.set_limits(now.clone());
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    // Told before they're saved: the play reads them once they are.
    let saving = s.playback.limits_changing(playback::LimitsChange::Profiles(vec![SAM]));
    let (refused, ()) = tokio::join!(s.play(sam_on(TV), plays_it_all()), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        *now.0.lock().unwrap() = Ok(catalog::Access::nothing());
        drop(saving);
    });
    assert!(matches!(refused, Err(PlayError::NotFound)), "{refused:?}");
    assert_eq!(s.playback.sessions(), 1, "the TV's first, playing on");
    assert!(s.playback.stream(&first.key, "file.mkv").await.is_ok(), "still the TV's");
}

#[tokio::test]
async fn a_copy_its_limits_no_longer_reach_gives_way_to_one_they_do() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let older = s.older_mp4().await;
    // The older copy's file in a library of its own.
    let (library, location) = (Uuid::from_u128(600), Uuid::from_u128(601));
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "CREATE TEMP TABLE l2 AS SELECT * FROM libraries",
        "UPDATE l2 SET id = ?1, name = 'Elsewhere'",
        "INSERT INTO libraries SELECT * FROM l2",
        "DROP TABLE l2",
        "CREATE TEMP TABLE m2 AS SELECT * FROM locations",
        "UPDATE m2 SET id = ?2, library_id = ?1",
        "INSERT INTO locations SELECT * FROM m2",
        "DROP TABLE m2",
        "UPDATE files SET location_id = ?2 WHERE id = (SELECT file_id FROM copy_parts WHERE copy_id = ?3)",
        "CREATE TEMP TABLE w2 AS SELECT * FROM library_works WHERE work_id = ?4",
        "UPDATE w2 SET library_id = ?1",
        "INSERT INTO library_works SELECT * FROM w2",
        "DROP TABLE w2",
    ] {
        sqlx::query(sql).bind(library).bind(location).bind(older).bind(s.work).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    // Read again as its session starts, they see only the older copy's
    // library: the newer copy is refused, and the older plays.
    let limits = Arc::new(ChangingAsItStarts {
        playback: std::sync::OnceLock::new(),
        reads: std::sync::atomic::AtomicUsize::new(0),
        before: 1,
        then: std::sync::Mutex::new(catalog::Access::new(Some(vec![library]), Vec::new())),
        change: playback::LimitsChange::Everything,
    });
    let _ = limits.playback.set(s.playback.clone());
    s.playback.set_limits(limits.clone());
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    assert_eq!(played.copy, older);
    assert_eq!(s.playback.sessions(), 1);

    // The newer copy asked for by name gives way to the server's choice.
    let newer: Uuid = sqlx::query_scalar("SELECT id FROM copies WHERE work_id = ?1 AND id != ?2")
        .bind(s.work)
        .bind(older)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    limits.reads.store(0, std::sync::atomic::Ordering::SeqCst);
    let named = PlayRequest { copy: Some(newer), ..s.request(plays_it_all()) };
    let played = s.playback.play(sam_on(PHONE), named).await.unwrap();
    assert_eq!(played.copy, older);
    assert!(played.reasons.contains(&playback::Reason::CopyUnreachable), "{:?}", played.reasons);

    // With none they reach, it's refused as a work that isn't there.
    limits.reads.store(0, std::sync::atomic::Ordering::SeqCst);
    *limits.then.lock().unwrap() = catalog::Access::nothing();
    assert!(matches!(s.play(sam_on(PHONE), plays_it_all()).await, Err(PlayError::NotFound)));
}

/// Limits read now that change as each read is answered, from the
/// `from`th read on, and can't be read past `until` reads.
struct ChangingAlways {
    playback: std::sync::OnceLock<Playback>,
    reads: std::sync::atomic::AtomicUsize,
    from: usize,
    until: usize,
}

impl playback::LimitsNow for ChangingAlways {
    fn access<'a>(
        &'a self,
        _: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<catalog::Access, String>> + Send + 'a>> {
        let read = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if read >= self.from {
            self.playback.get().unwrap().limits_changed(playback::LimitsChange::Everything);
        }
        let now = if read < self.until { Ok(catalog::Access::everything()) } else { Err("unreadable".into()) };
        Box::pin(std::future::ready(now))
    }
}

#[tokio::test]
async fn limits_that_keep_changing_and_then_cant_be_read_refuse_the_play() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    // The first play reads them twice; the next once before it starts,
    // three times as they keep changing, once more before it's held as it
    // is, and then again once it runs.
    let limits = Arc::new(ChangingAlways {
        playback: std::sync::OnceLock::new(),
        reads: std::sync::atomic::AtomicUsize::new(0),
        from: 3,
        until: 7,
    });
    let _ = limits.playback.set(s.playback.clone());
    s.playback.set_limits(limits.clone());
    s.play(sam_on(TV), plays_it_all()).await.unwrap();
    let refused = s.play(sam_on(PHONE), plays_it_all()).await;
    assert!(matches!(refused, Err(PlayError::Unavailable(Unplayable::LimitsUnreadable))), "{refused:?}");
    assert_eq!(limits.reads.load(std::sync::atomic::Ordering::SeqCst), 8);
    assert_eq!(s.playback.sessions(), 1, "the TV's alone: the phone's was ended");

    // Unreadable before it's held: refused without holding it.
    let limits = Arc::new(ChangingAlways {
        playback: std::sync::OnceLock::new(),
        reads: std::sync::atomic::AtomicUsize::new(0),
        from: 0,
        until: 1,
    });
    let s = setup(Some(Fake::new(TOKEN))).await;
    let _ = limits.playback.set(s.playback.clone());
    s.playback.set_limits(limits.clone());
    let refused = s.play(sam_on(PHONE), plays_it_all()).await;
    assert!(matches!(refused, Err(PlayError::Unavailable(Unplayable::LimitsUnreadable))), "{refused:?}");
    assert_eq!(limits.reads.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(s.playback.sessions(), 0);
}

#[tokio::test]
async fn a_file_being_sent_stops_once_limits_end_its_session() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    let StreamAnswer::File { source, path, cut, .. } = s.playback.stream(&played.key, "file.mkv").await.unwrap() else {
        panic!("not the file")
    };
    // A file sent whole while the session plays.
    let whole: Vec<bytes::Bytes> = cut
        .clone()
        .guard(source.read(&path, None).await.unwrap().map_err(std::io::Error::other))
        .try_collect()
        .await
        .unwrap();
    assert_eq!(whole.concat(), s.bytes);
    // One being sent as limits end the session stops short, with an error.
    let body = futures_util::stream::pending::<Result<bytes::Bytes, std::io::Error>>();
    let sending = tokio::spawn(cut.guard(body).try_collect::<Vec<bytes::Bytes>>());
    let none = catalog::Access::nothing();
    assert_eq!(s.playback.end_unseen(SAM, &none).await, 1);
    let ended = tokio::time::timeout(Duration::from_secs(5), sending).await.unwrap().unwrap();
    assert!(ended.is_err(), "cut off");
}

#[tokio::test]
async fn a_file_of_a_session_ended_already_stops_too() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    let StreamAnswer::File { cut, .. } = s.playback.stream(&played.key, "file.mkv").await.unwrap() else {
        panic!("not the file")
    };
    // Ended some other way (the player went quiet), its file still being sent.
    s.playback.discard(SAM, played.session).await;
    let sending = tokio::spawn(cut.guard(futures_util::stream::pending()).try_collect::<Vec<bytes::Bytes>>());
    assert_eq!(s.playback.profiles_to_check(), [SAM], "checked as limits change, though none plays");
    let none = catalog::Access::nothing();
    assert_eq!(s.playback.end_unseen(SAM, &none).await, 0, "none to end");
    assert!(s.playback.profiles_to_check().is_empty(), "nothing more to stop");
    let ended = tokio::time::timeout(Duration::from_secs(5), sending).await.unwrap().unwrap();
    assert!(ended.is_err(), "cut off all the same");
}

#[tokio::test]
async fn a_file_still_being_sent_once_its_session_is_forgotten_can_still_be_cut_off() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    let StreamAnswer::File { cut, .. } = s.playback.stream(&played.key, "file.mkv").await.unwrap() else {
        panic!("not the file")
    };
    s.playback.discard(SAM, played.session).await;
    let sending = tokio::spawn(cut.guard(futures_util::stream::pending()).try_collect::<Vec<bytes::Bytes>>());
    // Forgotten, its file still being sent.
    s.later(16 * 60);
    s.playback.tick().await;
    assert!(matches!(s.playback.stream(&played.key, "file.mkv").await, Err(StreamError::NotFound)), "forgotten");
    assert_eq!(s.playback.profiles_to_check(), [SAM], "still checked as limits change");
    // Limits that still reach it leave it be.
    assert_eq!(s.playback.end_unseen(SAM, &catalog::Access::new(None, Vec::new())).await, 0);
    assert_eq!(s.playback.profiles_to_check(), [SAM]);
    let none = catalog::Access::nothing();
    assert_eq!(s.playback.end_unseen(SAM, &none).await, 0, "none to end");
    let ended = tokio::time::timeout(Duration::from_secs(5), sending).await.unwrap().unwrap();
    assert!(ended.is_err(), "cut off");
    assert!(s.playback.profiles_to_check().is_empty(), "nothing more to stop");
}

#[tokio::test]
async fn a_file_sent_whole_after_its_session_is_forgotten_is_let_go() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    let StreamAnswer::File { cut, .. } = s.playback.stream(&played.key, "file.mkv").await.unwrap() else {
        panic!("not the file")
    };
    s.playback.discard(SAM, played.session).await;
    s.later(16 * 60);
    s.playback.tick().await;
    assert_eq!(s.playback.profiles_to_check(), [SAM]);
    drop(cut);
    s.playback.tick().await;
    assert!(s.playback.profiles_to_check().is_empty(), "its response ended");
}

#[tokio::test]
async fn a_work_merged_into_one_out_of_reach_ends_its_sessions() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    // Merged into another, rated 18: the copy is that one's now.
    let other = Uuid::from_u128(900);
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "CREATE TEMP TABLE another AS SELECT * FROM works WHERE id = ?2",
        "UPDATE another SET id = ?1, root_id = ?1, min_age = 18",
        "INSERT INTO works SELECT * FROM another",
        "DROP TABLE another",
        "CREATE TEMP TABLE placed AS SELECT * FROM library_works WHERE work_id = ?2",
        "UPDATE placed SET work_id = ?1, root_id = ?1",
        "INSERT INTO library_works SELECT * FROM placed",
        "DROP TABLE placed",
        "UPDATE copies SET work_id = ?1 WHERE work_id = ?2",
        "DELETE FROM library_works WHERE work_id = ?2",
        "DELETE FROM works WHERE id = ?2",
    ] {
        sqlx::query(sql).bind(other).bind(s.work).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let twelve = catalog::Rule { age: Some(12), ..catalog::Rule::default() };
    assert_eq!(s.playback.end_unseen(SAM, &catalog::Access::new(None, vec![twelve])).await, 1);
    assert!(matches!(s.playback.stream(&played.key, "file.mkv").await, Err(StreamError::Gone)));
}

/// The household History is tested with: an owner, another
/// administrator, and a member, each an account of their own; SAM is
/// the member's main profile.
async fn household(s: &Setup) -> (Uuid, Uuid) {
    let (owner, admin) = (Uuid::from_u128(901), Uuid::from_u128(902));
    let mut tx = s.db.write().await.unwrap();
    for (account, profile, name, role) in [
        (Uuid::from_u128(801), owner, "Simon", 1),
        (Uuid::from_u128(802), admin, "Jordan", 2),
        (Uuid::from_u128(803), SAM, "Sam", 3),
    ] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 1, 0)")
            .bind(profile)
            .bind(account)
            .bind(name)
            .bind(role)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    (owner, admin)
}

async fn history_rows(s: &Setup) -> Vec<(Uuid, String, i64, Option<i64>, String)> {
    sqlx::query_as("SELECT id, device, played, ended, method FROM history ORDER BY started")
        .fetch_all(s.db.read())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_play_is_written_once_it_plays_kept_up_to_date_and_closed_as_it_ends() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let (owner, _) = household(&s).await;
    let about = playback::DeviceAbout {
        kind: playback::DeviceKind::Jellyfin,
        name: "Living Room Apple TV".into(),
        app: "Swiftfin".into(),
        version: "1.3".into(),
    };
    s.playback.describe_device(sam_on(TV), &about).await.unwrap();
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.playback.tick().await;
    assert!(history_rows(&s).await.is_empty(), "asked for, never played: no play");
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(10);
    s.report(sam_on(TV), &played, 10_000, PlayState::Playing).await.unwrap();
    s.later(5);
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].1.as_str(), rows[0].2, rows[0].3, rows[0].4.as_str()),
        ("Living Room Apple TV", 15_000, None, "direct")
    );
    // A pause doesn't count; the stop ends it.
    s.report(sam_on(TV), &played, 15_000, PlayState::Paused).await.unwrap();
    s.later(60);
    s.report(sam_on(TV), &played, 15_000, PlayState::Stopped).await.unwrap();
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].2, 15_000);
    assert!(rows[0].3.is_some(), "ended");
    let page = s.playback.history(owner, &playback::HistoryFilter::default()).await.unwrap();
    let play = &page.plays[0];
    assert_eq!((play.profile_name.as_str(), play.app.as_str(), play.app_version.as_str()), ("Sam", "Swiftfin", "1.3"));
    assert_eq!((play.device_kind.as_str(), play.library.as_ref().map(|l| l.1.as_str())), ("jellyfin", Some("Movies")));
    assert_eq!(play.position_ms, Some(15_000));
}

#[tokio::test]
async fn two_peoples_devices_of_one_id_are_each_named_as_their_own() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let (owner, jordan) = household(&s).await;
    let whose = [(sam_on(TV), "Firefox on Windows"), (Who { profile: jordan, device: TV }, "Safari on iPhone")];
    let mut played = Vec::new();
    for (who, name) in whose {
        let about = playback::DeviceAbout {
            kind: playback::DeviceKind::Browser,
            name: name.into(),
            app: "Bosh".into(),
            version: String::new(),
        };
        s.playback.describe_device(who, &about).await.unwrap();
        played.push(s.play(who, plays_it_all()).await.unwrap());
    }
    // Written as each plays, both described by then.
    for ((who, _), played) in whose.iter().zip(&played) {
        s.report(*who, played, 0, PlayState::Playing).await.unwrap();
        s.later(10);
        s.report(*who, played, 10_000, PlayState::Playing).await.unwrap();
    }
    s.playback.tick().await;
    let page = s.playback.history(owner, &playback::HistoryFilter::default()).await.unwrap();
    let mut named: Vec<_> = page.plays.iter().map(|p| (p.profile_name.as_str(), p.device_name.as_str())).collect();
    named.sort_unstable();
    assert_eq!(named, [("Jordan", "Safari on iPhone"), ("Sam", "Firefox on Windows")]);
}

#[tokio::test]
async fn a_play_whose_copy_a_scan_took_away_still_ends() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(10);
    s.playback.tick().await;
    assert_eq!(history_rows(&s).await.len(), 1);
    // A rescan regroups the files: the copy it played goes.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM copies").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.later(10);
    s.report(sam_on(TV), &played, 20_000, PlayState::Stopped).await.unwrap();
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].2, 20_000);
    assert!(rows[0].3.is_some(), "ended");
}

#[tokio::test]
async fn a_session_replacing_another_on_the_same_work_carries_its_play_on() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(20);
    let request = PlayRequest { start_ms: Some(20_000), replaces: Some(played.session), ..s.request(plays_it_all()) };
    let again = s.playback.play(sam_on(TV), request).await.unwrap();
    s.report(sam_on(TV), &again, 20_000, PlayState::Playing).await.unwrap();
    s.later(10);
    s.report(sam_on(TV), &again, 30_000, PlayState::Stopped).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "one play: {rows:?}");
    assert_eq!(rows[0].2, 30_000);
    assert!(rows[0].3.is_some());
}

/// A cast sent again to the device it plays on: each try is a device of
/// its own, carrying the play on from the session that plays there.
#[tokio::test]
async fn a_session_that_carries_another_on_the_same_work_is_the_same_play() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(20);
    s.report(sam_on(TV), &played, 20_000, PlayState::Playing).await.unwrap();
    let request = PlayRequest { start_ms: Some(20_000), carries: Some(played.session), ..s.request(plays_it_all()) };
    // A try that never plays: the play goes back to the one playing on.
    let failed = s.playback.play(sam_on(PHONE), request.clone()).await.unwrap();
    s.report(sam_on(PHONE), &failed, 20_000, PlayState::Stopped).await.unwrap();
    s.later(10);
    s.report(sam_on(TV), &played, 30_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "one play: {rows:?}");
    assert_eq!((rows[0].2, rows[0].3), (30_000, None), "still playing, on the first");

    // One that plays carries it on, with what the first played while it
    // got ready, and the first, ended as it does, writes nothing more.
    let again = s.playback.play(sam_on(PHONE), request).await.unwrap();
    s.later(10);
    s.report(sam_on(TV), &played, 40_000, PlayState::Playing).await.unwrap();
    s.report(sam_on(PHONE), &again, 40_000, PlayState::Playing).await.unwrap();
    s.report(sam_on(TV), &played, 40_000, PlayState::Stopped).await.unwrap();
    s.later(10);
    s.report(sam_on(PHONE), &again, 50_000, PlayState::Stopped).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "one play: {rows:?}");
    assert_eq!(rows[0].2, 50_000, "all it played, on both");
    assert!(rows[0].3.is_some(), "ended");
}

#[tokio::test]
async fn a_play_whose_session_ends_while_a_try_gets_ready_is_written_as_it_ended() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(20);
    s.report(sam_on(TV), &played, 20_000, PlayState::Playing).await.unwrap();
    let request = PlayRequest { start_ms: Some(20_000), carries: Some(played.session), ..s.request(plays_it_all()) };
    // Sent again twice while the first plays on, each try on a device of
    // its own as a cast's are: one play, whichever try.
    s.playback.play(sam_on(LAPTOP), request.clone()).await.unwrap();
    let second = s.playback.play(sam_on(PHONE), request).await.unwrap();
    // It plays on, and ends, before the try does anything.
    s.later(30);
    s.report(sam_on(TV), &played, 50_000, PlayState::Playing).await.unwrap();
    s.report(sam_on(TV), &played, 50_000, PlayState::Stopped).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "one play: {rows:?}");
    assert_eq!(rows[0].2, 50_000, "all it played, not what it had when the try took it");
    assert!(rows[0].3.is_some(), "ended");

    // The try that then plays carries the same play on.
    s.report(sam_on(PHONE), &second, 20_000, PlayState::Playing).await.unwrap();
    s.later(5);
    s.report(sam_on(PHONE), &second, 25_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "one play: {rows:?}");
    assert_eq!((rows[0].2, rows[0].3), (55_000, None), "playing on, on the try");
}

#[tokio::test]
async fn a_try_carrying_another_try_gives_the_play_back_to_the_first_when_it_fails() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(20);
    s.report(sam_on(TV), &played, 20_000, PlayState::Playing).await.unwrap();
    let first = PlayRequest { start_ms: Some(20_000), carries: Some(played.session), ..s.request(plays_it_all()) };
    let first = s.playback.play(sam_on(PHONE), first).await.unwrap();
    // The next names the first try, which it ends; then it fails too.
    let second = PlayRequest { start_ms: Some(20_000), carries: Some(first.session), ..s.request(plays_it_all()) };
    let second = s.playback.play(sam_on(PHONE), second).await.unwrap();
    s.report(sam_on(PHONE), &second, 20_000, PlayState::Stopped).await.unwrap();
    s.later(20);
    s.report(sam_on(TV), &played, 40_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "one play: {rows:?}");
    assert_eq!((rows[0].2, rows[0].3), (40_000, None), "still playing, on the first, all it played");
}

#[tokio::test]
async fn a_session_that_ended_is_not_carried_on() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(20);
    s.report(sam_on(TV), &played, 20_000, PlayState::Stopped).await.unwrap();
    let request = PlayRequest { carries: Some(played.session), ..s.request(plays_it_all()) };
    let again = s.playback.play(sam_on(PHONE), request).await.unwrap();
    s.report(sam_on(PHONE), &again, 0, PlayState::Playing).await.unwrap();
    s.later(5);
    s.report(sam_on(PHONE), &again, 5_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 2, "a play of its own: {rows:?}");
    assert_eq!((rows[0].2, rows[0].3.is_some()), (20_000, true), "the first, ended as it was");
}

#[tokio::test]
async fn a_session_ended_to_make_room_is_carried_on_once_the_one_after_plays() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(20);
    // Ended for the one after it, which names it.
    s.playback.gives_way(SAM, played.session);
    s.report(sam_on(TV), &played, 20_000, PlayState::Stopped).await.unwrap();
    let request = PlayRequest { carries: Some(played.session), ..s.request(plays_it_all()) };
    let again = s.playback.play(sam_on(PHONE), request).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].3.is_some(), "ended until the one after plays: {rows:?}");
    s.report(sam_on(PHONE), &again, 20_000, PlayState::Playing).await.unwrap();
    s.later(5);
    s.report(sam_on(PHONE), &again, 25_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    let now = history_rows(&s).await;
    assert_eq!(now.len(), 1, "the same play: {now:?}");
    assert_eq!((now[0].0, now[0].2, now[0].3), (rows[0].0, 25_000, None), "carried on: {now:?}");
}

#[tokio::test]
async fn plays_left_open_by_a_stop_are_closed_at_the_next_start() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.report(sam_on(TV), &played, 0, PlayState::Playing).await.unwrap();
    s.later(10);
    s.playback.tick().await;
    assert_eq!(history_rows(&s).await[0].3, None);
    // The server stops without ending it: a new run closes it.
    assert_eq!(s.playback.close_open_plays().await.unwrap(), 1);
    assert!(history_rows(&s).await[0].3.is_some());
}

/// A play of `profile`'s, ended `days_ago`.
async fn old_play(s: &Setup, profile: Uuid, days_ago: i64, device: &str) -> Uuid {
    let id = Uuid::from_u128(0x7000 + u128::try_from(days_ago).unwrap() * 16 + u128::from(profile.as_u128() as u8));
    let now = 1_795_000_000_000i64;
    let at = now - days_ago * 86_400_000;
    let insert = sqlx::query(
        "INSERT INTO history (id, profile_id, work_id, device, started, played, ended, updated, method)
         VALUES (?1, ?2, ?3, ?4, ?5, 60000, ?6, ?6, 'transcode')",
    )
    .bind(id)
    .bind(profile)
    .bind(s.work)
    .bind(device)
    .bind(at - 60_000)
    .bind(at);
    let mut tx = s.db.write().await.unwrap();
    insert.execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    id
}

#[tokio::test]
async fn the_owner_sees_every_play_and_another_administrator_only_members_and_their_own() {
    let s = setup(None).await;
    let (owner, admin) = household(&s).await;
    old_play(&s, owner, 1, "Owner's Mac").await;
    old_play(&s, admin, 2, "Jordan's phone").await;
    old_play(&s, SAM, 3, "Kitchen TV").await;
    let names = |page: playback::HistoryPage| page.plays.into_iter().map(|p| p.profile_name).collect::<Vec<_>>();
    let all = playback::HistoryFilter::default();
    assert_eq!(names(s.playback.history(owner, &all).await.unwrap()), ["Simon", "Jordan", "Sam"]);
    assert_eq!(names(s.playback.history(admin, &all).await.unwrap()), ["Jordan", "Sam"]);
    // A filter naming a hidden profile answers as an unknown one does.
    let owners = playback::HistoryFilter { profile: Some(owner), ..playback::HistoryFilter::default() };
    assert!(s.playback.history(admin, &owners).await.unwrap().plays.is_empty());
    let choices = s.playback.history_choices(admin).await.unwrap();
    assert_eq!(choices.profiles.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["Jordan", "Sam"]);
    assert_eq!(choices.devices, ["Jordan's phone", "Kitchen TV"]);
    // A member isn't shown anyone's, their own included: History is for
    // administrators.
    assert!(s.playback.history(SAM, &all).await.unwrap().plays.is_empty());
    assert!(s.playback.history_choices(SAM).await.unwrap().profiles.is_empty());
    // By device.
    let kitchen = playback::HistoryFilter { device: Some("Kitchen TV".into()), ..playback::HistoryFilter::default() };
    assert_eq!(names(s.playback.history(owner, &kitchen).await.unwrap()), ["Sam"]);
}

#[tokio::test]
async fn history_comes_in_pages_newest_first() {
    let s = setup(None).await;
    let (owner, _) = household(&s).await;
    for day in 0..(playback::history::PAGE as i64 + 5) {
        old_play(&s, SAM, day + 1, "Kitchen TV").await;
    }
    let first = s.playback.history(owner, &playback::HistoryFilter::default()).await.unwrap();
    assert_eq!(first.plays.len(), playback::history::PAGE as usize);
    assert!(first.plays.windows(2).all(|w| w[0].started >= w[1].started));
    let next = playback::HistoryFilter { before: first.next, ..playback::HistoryFilter::default() };
    let second = s.playback.history(owner, &next).await.unwrap();
    assert_eq!(second.plays.len(), 5);
    assert_eq!(second.next, None);
}

#[tokio::test]
async fn pruning_removes_plays_older_than_the_setting_and_minutes_older_than_30_days() {
    let s = setup(None).await;
    let (owner, admin) = household(&s).await;
    old_play(&s, SAM, 10, "TV").await;
    old_play(&s, SAM, 200, "TV").await;
    old_play(&s, SAM, 500, "TV").await;
    old_play(&s, owner, 400, "TV").await;
    old_play(&s, SAM, 1000, "TV").await;
    let mut tx = s.db.write().await.unwrap();
    for (minute, days) in [(1, 31), (2, 29)] {
        sqlx::query(
            "INSERT INTO server_minutes (minute, cpu_computer, cpu_bosh, memory_used, memory_total, memory_bosh,
                 streams, video, hardware) VALUES (?1, 1, 1, 1, 1, 1, 0, 0, 0)",
        )
        .bind(1_795_000_000_000i64 - days * 86_400_000 + minute)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    // A year by default.
    assert_eq!(s.playback.history_kept().await.unwrap(), playback::Keep::OneYear);
    assert_eq!(s.playback.plays_kept_out(owner, playback::Keep::OneYear).await.unwrap().plays, Some(3));
    // Another administrator is asked all the same, and told nothing:
    // History doesn't show them the owner's, which go too.
    let told = s.playback.plays_kept_out(admin, playback::Keep::OneYear).await.unwrap();
    assert_eq!((told.plays, told.any), (None, true));
    let pruned = s.playback.prune_history().await.unwrap();
    assert_eq!((pruned.plays, pruned.minutes), (3, 1));
    // Shorter: asked how many go first, then they go.
    assert_eq!(s.playback.plays_kept_out(owner, playback::Keep::ThreeMonths).await.unwrap().plays, Some(1));
    s.playback.set_history_kept(playback::Keep::ThreeMonths, None).await.unwrap();
    assert_eq!(s.playback.prune_history().await.unwrap().plays, 1);
    // Forever removes none, and a play still going never goes.
    s.playback.set_history_kept(playback::Keep::Forever, None).await.unwrap();
    assert_eq!(s.playback.plays_kept_out(owner, playback::Keep::Forever).await.unwrap(), playback::KeptOut::default());
    let told = s.playback.plays_kept_out(admin, playback::Keep::TwoYears).await.unwrap();
    assert_eq!((told.plays, told.any), (None, true), "asked, though none go");
    assert_eq!(history_rows(&s).await.len(), 1);
}

/// Sam's profile, with its own language and its subtitle setting.
async fn sam_watches_in(s: &Setup, language: &str, subtitles: &str, subtitle_language: Option<&str>) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, name, created) VALUES (?1, 'Sam', 0)")
        .bind(Uuid::from_u128(803))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profiles (id, account_id, name, role, main, created, language, subtitles, subtitle_language)
         VALUES (?1, ?2, 'Sam', 3, 1, 0, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET language = excluded.language, subtitles = excluded.subtitles,
             subtitle_language = excluded.subtitle_language",
    )
    .bind(SAM)
    .bind(Uuid::from_u128(803))
    .bind(language)
    .bind(subtitles)
    .bind(subtitle_language)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn with_no_choice_for_the_work_the_profiles_subtitle_setting_chooses() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    // English audio; English SubRip (2) and French PGS (3).
    let shown = async |s: &Setup| {
        s.later(1);
        s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles.map(|t| (t.track, t.delivery))
    };
    sam_watches_in(&s, "en", "always", None).await;
    assert_eq!(shown(&s).await, Some((2, Delivery::Beside)), "always, in Your language");
    sam_watches_in(&s, "en", "off", None).await;
    assert_eq!(shown(&s).await, None, "off");
    sam_watches_in(&s, "en", "foreign", None).await;
    assert_eq!(shown(&s).await, None, "the audio is Sam's language");
    sam_watches_in(&s, "fr", "foreign", Some("en")).await;
    assert_eq!(shown(&s).await, Some((2, Delivery::Beside)), "English audio isn't French: subtitles in English");
    sam_watches_in(&s, "fr", "foreign", None).await;
    let played = s.play(sam_on(TV), shows_webvtt()).await;
    assert_eq!(played.unwrap().subtitles.map(|t| t.track), Some(3), "Your language: French, as pictures");
    sam_watches_in(&s, "en", "always", Some("de")).await;
    assert_eq!(shown(&s).await, None, "no German: the file's flags, which mark none");

    // A session replaced on its copy finds the setting's track again,
    // rather than keeping the one it showed for other settings.
    sam_watches_in(&s, "fr", "foreign", Some("en")).await;
    s.later(1);
    let before = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!(before.subtitles.map(|t| t.track), Some(2));
    sam_watches_in(&s, "en", "foreign", None).await;
    let again = PlayRequest { copy: Some(before.copy), replaces: Some(before.session), ..s.request(shows_webvtt()) };
    s.later(1);
    assert_eq!(s.playback.play(sam_on(TV), again).await.unwrap().subtitles, None, "English is Sam's now");

    // A choice for the work still wins.
    sam_watches_in(&s, "en", "always", None).await;
    let off = PlayRequest { subtitles: SubtitlesAsked::Off, choose_subtitles: true, ..s.request(shows_webvtt()) };
    s.later(1);
    assert_eq!(s.playback.play(sam_on(TV), off).await.unwrap().subtitles, None);
    assert_eq!(shown(&s).await, None, "Off chosen for the work wins over Always");
    let chosen = PlayRequest {
        copy: Some(s.play(sam_on(TV), shows_webvtt()).await.unwrap().copy),
        subtitles: SubtitlesAsked::Track(3),
        choose_subtitles: true,
        ..s.request(shows_webvtt())
    };
    s.later(1);
    s.playback.play(sam_on(TV), chosen).await.unwrap();
    sam_watches_in(&s, "en", "off", None).await;
    assert_eq!(shown(&s).await.map(|t| t.0), Some(3), "French chosen for the work wins over Off");
}

#[tokio::test]
async fn forced_subtitles_in_the_audios_language_show_whatever_the_setting() {
    let s = setup_with(Some(Fake::new(TOKEN)), &["Heat (1995).en.forced.srt"]).await;
    let shown = async |s: &Setup| {
        s.later(1);
        s.play(sam_on(TV), shows_webvtt()).await.unwrap().subtitles.map(|t| t.track)
    };
    let forced = {
        let played = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
        played.subtitle_tracks.iter().find(|t| t.forced).unwrap().index
    };
    for setting in ["off", "foreign"] {
        sam_watches_in(&s, "en", setting, None).await;
        assert_eq!(shown(&s).await, Some(forced), "{setting}: the parts not in English, translated");
    }
    sam_watches_in(&s, "en", "always", None).await;
    assert_eq!(shown(&s).await, Some(2), "always: the whole English track, not the forced one");
    sam_watches_in(&s, "en", "always", Some("de")).await;
    assert_eq!(shown(&s).await, Some(forced), "no German: the file's flags, its forced track");
    // A choice made since a session showed the forced track (on another
    // device, mid-play): the one replacing it on its copy shows the track
    // like the choice, not the forced one it had.
    sam_watches_in(&s, "en", "off", None).await;
    s.later(1);
    let before = s.play(sam_on(TV), shows_webvtt()).await.unwrap();
    assert_eq!(before.subtitles.as_ref().map(|t| (t.track, t.theirs)), Some((forced, false)));
    let english = before.subtitle_tracks.iter().find(|t| t.index == 2).unwrap();
    let like = catalog::TrackLike { language: english.language.clone(), ..catalog::TrackLike::default() };
    s.catalog.choose_subtitles(SAM, s.work, &catalog::SubtitleChoice::Like(like)).await.unwrap();
    let again = PlayRequest { copy: Some(before.copy), replaces: Some(before.session), ..s.request(shows_webvtt()) };
    s.later(1);
    let replaced = s.playback.play(sam_on(TV), again).await.unwrap();
    assert_eq!(replaced.subtitles.map(|t| (t.track, t.theirs)), Some((2, true)), "the choice's");
    // Off chosen for the work hides forced ones too.
    let off = PlayRequest { subtitles: SubtitlesAsked::Off, choose_subtitles: true, ..s.request(shows_webvtt()) };
    s.later(1);
    s.playback.play(sam_on(TV), off).await.unwrap();
    sam_watches_in(&s, "en", "off", None).await;
    assert_eq!(shown(&s).await, None);
}

/// Tracks picked twice in a row while the player goes on: the second try ends
/// the first and takes the play from the session still playing, not from the
/// first's copy of it, made before the last of it was played.
#[tokio::test]
async fn a_second_try_takes_the_play_from_the_session_still_playing_it() {
    let s = setup(Some(Fake::new(TOKEN))).await;
    let sam = sam_on(TV);
    let playing = s.play(sam, plays_it_all()).await.unwrap();
    s.report(sam, &playing, 0, PlayState::Playing).await.unwrap();
    let try_from = async |replaces: Uuid, at: i64| {
        let request = PlayRequest {
            start_ms: Some(at),
            replaces: Some(replaces),
            keep_previous: true,
            ..s.request(plays_it_all())
        };
        s.playback.play(sam, request).await.unwrap()
    };
    let first = try_from(playing.session, 0).await;
    s.later(8);
    s.report(sam, &playing, 8_000, PlayState::Playing).await.unwrap();
    let second = try_from(first.session, 8_000).await;
    s.report(sam, &second, 8_000, PlayState::Playing).await.unwrap();
    s.later(5);
    s.report(sam, &second, 13_000, PlayState::Stopped).await.unwrap();
    s.playback.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].2, 13_000, "all of it was played: {rows:?}");
}
