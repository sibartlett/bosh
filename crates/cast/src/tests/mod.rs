//! Casting against fake devices on this computer and a real catalog and
//! playback, with a fake transcoder: finding devices, casts and their
//! sessions, pairing, and reaching the server. Nothing goes on the network.

mod cast_device;
mod channels;
mod giving_up;
mod moving_off;
mod transcoder;

use std::collections::HashMap;
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use playback::{Playback, Prober, SubtitlesAsked, Transcoder, Transcoders, Who};
use reqwest::Url;
use serde_json::json;
use targets::{Command, Refusal, Target as _, TargetError};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use self::cast_device::{closed, fake_device, never_closed, next, setup_api, status};
use self::transcoder::Fake;
use crate::airplay::connection::Channel;
use crate::airplay::pairing::tests::FakeDevice;
use crate::airplay::tlv;
use crate::casts::Control;
use crate::devices::{Found, Protocol};
use crate::{Cast, CastError, Caster, Casting, Listening, Look, Options};
use playback::subtitled::Named;

const TOKEN: &str = "a-token-long-enough-to-take";
/// The owner's profile.
const SAM: Caster = Caster { account: Uuid::from_u128(1), profile: Uuid::from_u128(2) };
/// Another profile of the owner's account, whose limits hide the movie.
const KID: Caster = Caster { account: Uuid::from_u128(1), profile: Uuid::from_u128(3) };
/// A friend's account elsewhere.
const FRIEND: Caster = Caster { account: Uuid::from_u128(4), profile: Uuid::from_u128(5) };

fn who(caster: Caster) -> targets::Who {
    targets::Who { account: caster.account, profile: caster.profile }
}

/// The devices a look finds, counted.
#[derive(Default)]
struct Seen {
    devices: Mutex<Vec<Found>>,
    looks: AtomicUsize,
}

struct FakeLook(Arc<Seen>);

impl Look for FakeLook {
    fn look<'a>(&'a self, _: &'a [Ipv4Addr]) -> Pin<Box<dyn Future<Output = Vec<Found>> + Send + 'a>> {
        self.0.looks.fetch_add(1, Ordering::SeqCst);
        let devices = self.0.devices.lock().unwrap().clone();
        Box::pin(async move { devices })
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    _media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    db: db::Db,
    catalog: Catalog,
    playback: Playback,
    casting: Casting,
    targets: targets::Targets,
    seen: Arc<Seen>,
    work: Uuid,
}

/// A movie, scanned and probed (an hour of HEVC and AAC, or of H.264, which
/// every device plays, for a `file` ending `.mp4`, with English subtitles as
/// text), playback with a fake transcoder, and casting listening as
/// `listening` says, casting turned on.
async fn setup_with(file: &str, listening: Listening, setup_port: u16) -> Setup {
    setup_within(file, listening, setup_port, crate::CAST_WITHIN).await
}

/// As [`setup_with`], casts given `cast_within` to start.
async fn setup_within(file: &str, listening: Listening, setup_port: u16, cast_within: Duration) -> Setup {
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
    let path = media.path().join("Heat (1995)").join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, vec![7u8; 100_000]).unwrap();
    let written = std::fs::File::options().write(true).open(&path).unwrap();
    written.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(added.locations[0].id, || false).await.unwrap();
    let fake =
        Fake { videos: Arc::new(Mutex::new(vec![(".mp4".into(), "h264".into(), 1920, 1080)])), ..Fake::new(TOKEN) };
    let addr = fake.clone().serve().await;
    let url = Url::parse(&format!("http://{addr}/")).unwrap();
    let transcoders = Transcoders::fixed(Transcoder::connect(url, TOKEN).await.unwrap());
    let prober = Prober::new(catalog.clone(), connections.clone(), transcoders.clone());
    prober.probe(None, || false).await.unwrap();
    prober.recount_durations().await.unwrap();
    let playback = Playback::new(context.clone(), db.clone(), catalog.clone(), connections, transcoders);
    let work: Uuid = sqlx::query_scalar("SELECT id FROM works").fetch_one(db.read()).await.unwrap();
    let mut tx = db.write().await.unwrap();
    for (account, name) in [(SAM.account, "sam"), (FRIEND.account, "friend")] {
        sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, ?2, 0)")
            .bind(account)
            .bind(name)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    for (caster, role, main) in [(SAM, 1, 1), (KID, 3, 0), (FRIEND, 3, 1)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, 'p', ?3, ?4, 0)")
            .bind(caster.profile)
            .bind(caster.account)
            .bind(role)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    // The kid's limits (accounts.md#limits): up to 12, unrated works
    // hidden, so the movie, which has no rating, is hidden from it.
    let limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    limits.set(KID.profile, kids).await.unwrap();
    let seer = limits::Seer::new(limits, Arc::new(limits::NoHousehold));
    let seen = Arc::new(Seen::default());
    let options = Options {
        listening,
        setup_port,
        look: Box::new(FakeLook(seen.clone())),
        docker_bridge: false,
        cast_within,
        // The catalog's own rule, within the profiles' limits (#131).
        sees: None,
        seer: Some(seer),
        live_rules: None,
    };
    let casting = Casting::new(context, db.clone(), catalog.clone(), playback.clone(), &[3; 32], options);
    casting.load().await.unwrap();
    let targets = targets::Targets::new();
    casting.serve_targets(targets.clone());
    casting.set_casting(true).await.unwrap();
    let s = Setup { _dir: dir, _media: media, clock, db, catalog, playback, casting, targets, seen, work };
    // Room for every cast of a test that sets no limit of its own.
    s.conversions_at_most(8, 4).await;
    s
}

/// The server as tests run it: on this computer, devices here taken as
/// reachable.
fn here() -> Listening {
    Listening { address: "127.0.0.1:8096".parse().unwrap(), loopback: true }
}

/// A setup API that answers at once, for tests whose casts have little
/// time: where none listens, Windows refuses slowly, and asking can take
/// all of `setup::ASK_WITHIN` (a second) before the cast connects.
async fn quick_setup_api() -> u16 {
    setup_api(json!({"name": "Living room", "device_info": {"model_name": "Chromecast"}})).await.port()
}

async fn setup() -> Setup {
    setup_with("Heat (1995).mkv", here(), 9).await
}

fn cast_device(address: SocketAddr, model: &str) -> Found {
    Found {
        id: format!("tv{}", address.port()),
        name: "Living room".into(),
        model: Some(model.into()),
        address,
        video: true,
        protocol: Protocol::Cast,
    }
}

/// What a browser asks for to play `work`.
fn browsers(work: Uuid) -> playback::PlayRequest {
    playback::PlayRequest {
        no_copy: playback::NoCopy::default(),
        work,
        copy: None,
        profile: crate::profiles::Model::CastBasic.profile(),
        start_ms: None,
        audio: None,
        asked: None,
        replaces: None,
        keep_previous: false,
        carries: None,
        quality: None,
        choose_quality: false,
        address: None,
        subtitles: SubtitlesAsked::Off,
        choose_subtitles: false,
        direct_only: false,
        client: playback::Client::default(),
        limits: playback::PlayLimits::default(),
        queued: Default::default(),
    }
}

impl Setup {
    fn sees(&self, devices: Vec<Found>) {
        *self.seen.devices.lock().unwrap() = devices;
    }

    fn cast(&self, device: &Found) -> Cast {
        Cast {
            id: None,
            device: device.key(),
            work: self.work,
            start_ms: None,
            copy: None,
            audio: None,
            subtitles: SubtitlesAsked::Unasked,
            queue_from: None,
            from: None,
            then: None,
        }
    }

    /// Limits the owner's profile to `streams` streams at once.
    async fn streams_at_most(&self, streams: u32) {
        let limits = limits::ProfileLimits::new(self.casting.inner.context.clone(), self.db.clone());
        let limited = limits::Limits { streams, ..limits::Limits::default() };
        limits.set(SAM.profile, limited).await.unwrap();
    }

    /// Has the server make `streams` streams at once, `videos` of them
    /// converting video. Left to the computer's cores, it's 2 and 1 with
    /// fewer than 8, and a test would go another way there.
    async fn conversions_at_most(&self, streams: u32, videos: u32) {
        let settings = playback::Settings {
            streams: Some(streams),
            video_conversions: Some(videos),
            ..playback::Settings::default()
        };
        self.playback.set_settings(settings).await.unwrap();
    }

    async fn resume_point(&self) -> Option<i64> {
        self.catalog.progress(SAM.profile, self.work, "").await.unwrap().map(|p| p.position)
    }

    /// Plays the film in a browser of the owner's profile: its session.
    async fn in_a_browser(&self) -> playback::Played {
        let who = Who { profile: SAM.profile, device: Uuid::from_u128(77) };
        self.playback.play(who, browsers(self.work)).await.unwrap()
    }

    /// Leaves a resume point at `position_ms`, from a session in a browser.
    async fn watched_to(&self, position_ms: i64) {
        let played = self.in_a_browser().await;
        for state in [playback::PlayState::Playing, playback::PlayState::Stopped] {
            let report = playback::Report { position_ms, state, measures: Default::default(), touched: false };
            self.playback.report(SAM.profile, played.session, report).await.unwrap();
            self.clock.advance(Duration::from_secs(2));
        }
        assert_eq!(self.resume_point().await, Some(position_ms));
    }

    /// Waits until no cast is starting, for well over a cast's time.
    async fn none_starting(&self) {
        for _ in 0..500 {
            if self.casting.state().pending.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("a cast is still starting");
    }

    /// Waits until the casts playing are `n`.
    async fn casts_become(&self, n: usize) {
        for _ in 0..200 {
            if self.casting.sessions(SAM.account).len() == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the casts playing never became {n}");
    }
}

#[tokio::test]
async fn devices_are_looked_for_while_casting_is_on_at_most_every_30_seconds_and_kept_5_minutes() {
    let s = setup().await;
    let tv = cast_device("127.0.0.1:8009".parse().unwrap(), "Chromecast");
    s.sees(vec![tv.clone()]);
    let listed = s.casting.devices().await.unwrap();
    assert_eq!(listed.iter().map(|d| d.found.key()).collect::<Vec<_>>(), [tv.key()]);
    assert_eq!((listed[0].paired, listed[0].added), (None, false));
    s.casting.devices().await.unwrap();
    assert_eq!(s.seen.looks.load(Ordering::SeqCst), 1, "a look is good for 30 seconds");
    // It stops answering: kept for 5 minutes, then gone.
    s.sees(Vec::new());
    s.clock.advance(Duration::from_secs(31));
    assert_eq!(s.casting.devices().await.unwrap().len(), 1);
    assert_eq!(s.seen.looks.load(Ordering::SeqCst), 2);
    s.clock.advance(Duration::from_secs(5 * 60));
    assert!(s.casting.devices().await.unwrap().is_empty());

    // Off, there's no look and no device, nor a cast.
    s.sees(vec![tv.clone()]);
    s.casting.set_casting(false).await.unwrap();
    s.clock.advance(Duration::from_secs(31));
    assert!(s.casting.devices().await.unwrap().is_empty());
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::NotFound)));
    assert_eq!(s.seen.looks.load(Ordering::SeqCst), 3);
    assert!(!s.casting.status().await.unwrap().casting);
}

#[tokio::test]
async fn a_cast_plays_as_the_casters_session_and_keeps_its_place() {
    let s = setup().await;
    let (address, mut sent, say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let started = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    assert_eq!(started.device, tv);
    let (_, load) = next(&mut sent, "LOAD").await;
    let url = load["media"]["contentUrl"].as_str().unwrap();
    assert!(url.starts_with("http://127.0.0.1:8096/api/v1/streams/") && url.ends_with("/master.m3u8"), "{url}");
    assert_eq!(load["media"]["contentType"], "application/x-mpegurl");
    // The basic Cast row: HEVC is converted, in MPEG-TS.
    assert_eq!(load["media"].get("hlsSegmentFormat"), None);
    assert_eq!(started.method, playback::Method::Transcode);
    let playing = s.casting.sessions(SAM.account);
    assert_eq!((playing.len(), playing[0].session, playing[0].title.as_str()), (1, started.session, "Heat"));
    assert!(s.casting.sessions(Uuid::from_u128(99)).is_empty(), "another account's casts aren't listed");

    // The device plays on to 10 minutes, then is stopped from Bosh: its
    // place is kept.
    say.send(status(&json!(0), "PLAYING", 600.0)).unwrap();
    for _ in 0..100 {
        if s.casting.sessions(SAM.account)[0].position_ms == 600_000 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(s.casting.sessions(SAM.account)[0].position_ms, 600_000);
    s.casting.control(started.session, Control::Pause).await.unwrap();
    next(&mut sent, "PAUSE").await;
    assert!(matches!(s.casting.control(Uuid::from_u128(99), Control::Stop).await, Err(CastError::NotFound)));
    s.casting.control(started.session, Control::Stop).await.unwrap();
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
    assert_eq!(s.resume_point().await, Some(600_000));
}

#[tokio::test]
async fn a_cast_with_subtitles_sends_them_beside_the_stream() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let cast = Cast { subtitles: SubtitlesAsked::Track(2), ..s.cast(&tv) };
    s.casting.cast(SAM, cast).await.unwrap();
    let (_, load) = next(&mut sent, "LOAD").await;
    let track = &load["media"]["tracks"][0];
    assert!(track["trackContentId"].as_str().unwrap().ends_with("/subtitles.vtt"), "{track}");
    assert_eq!((track["language"].as_str(), load["activeTrackIds"].clone()), (Some("en"), json!([1])));
}

#[tokio::test]
async fn a_device_that_refuses_its_stream_gets_the_basic_one_and_its_model_keeps_it() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast Ultra");
    s.sees(vec![tv.clone()]);
    knobs.refuse.store(1, Ordering::SeqCst);
    let started = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    let (_, first) = next(&mut sent, "LOAD").await;
    assert_eq!(first["media"]["hlsSegmentFormat"], "fmp4", "its own row first");
    let (_, second) = next(&mut sent, "LOAD").await;
    assert_eq!(second["media"].get("hlsSegmentFormat"), None, "then the basic one");
    assert!(s.casting.state().refused.contains("chromecast ultra"));
    // The next cast gets the basic one at once.
    let again = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    assert_ne!(again.session, started.session);
    let (_, third) = next(&mut sent, "LOAD").await;
    assert_eq!(third["media"].get("hlsSegmentFormat"), None);
}

#[tokio::test]
async fn sound_alone_is_cast_in_mpeg_ts_to_a_device_whose_own_row_takes_only_fmp4() {
    let s = setup().await;
    let probe: String = sqlx::query_scalar("SELECT probe FROM files").fetch_one(s.db.read()).await.unwrap();
    let mut media: transcoder_api::MediaInfo = serde_json::from_str(&probe).unwrap();
    media.streams.retain(|stream| stream.kind == transcoder_api::StreamKind::Audio);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET probe = ?1")
        .bind(serde_json::to_string(&media).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast Ultra");
    s.sees(vec![tv.clone()]);
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    let (_, load) = next(&mut sent, "LOAD").await;
    assert_eq!(load["media"].get("hlsSegmentFormat"), None);
    // The device refused nothing: its own row stays its own.
    assert!(s.casting.state().refused.is_empty());
}

#[tokio::test]
async fn a_new_cast_to_a_device_ends_the_one_before_once_it_plays() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let first = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let second = s.casting.cast(SAM, Cast { start_ms: Some(60_000), ..s.cast(&tv) }).await.unwrap();
    let (_, load) = next(&mut sent, "LOAD").await;
    assert_eq!(load["currentTime"], 60.0);
    s.casts_become(1).await;
    assert_eq!(s.casting.sessions(SAM.account)[0].session, second.session);
    // The first's session ended in playback: reports to it are refused.
    let report = playback::Report {
        position_ms: 0,
        state: playback::PlayState::Playing,
        measures: Default::default(),
        touched: false,
    };
    assert!(s.playback.report(SAM.profile, first.session, report).await.is_err());
}

#[tokio::test]
async fn the_same_title_cast_again_to_its_device_is_the_same_play_in_history() {
    cast_again_is_the_same_play(2).await;
}

#[tokio::test]
async fn the_same_title_cast_again_is_the_same_play_where_the_first_cast_must_end_to_make_room() {
    // One video conversion: the cast before ends for the next to start.
    cast_again_is_the_same_play(1).await;
}

#[tokio::test]
async fn the_same_title_cast_again_is_the_same_play_for_a_profile_limited_to_one_stream() {
    let s = setup().await;
    s.streams_at_most(1).await;
    casts_again_are_the_same_play(s, "Chromecast", 0).await;
}

/// The first try ends the cast playing to make room; the device refuses
/// it, and the basic one carries the same play on.
#[tokio::test]
async fn a_second_try_after_the_first_made_room_is_the_same_play_too() {
    let s = setup().await;
    s.streams_at_most(1).await;
    casts_again_are_the_same_play(s, "Chromecast Ultra", 1).await;
}

/// The same title cast again to the device it plays on, on a server
/// converting `videos` videos at once: one play in History, carried on.
async fn cast_again_is_the_same_play(videos: u32) {
    let s = setup().await;
    s.conversions_at_most(2 * videos, videos).await;
    casts_again_are_the_same_play(s, "Chromecast", 0).await;
}

/// The same, to a device of `model` that refuses the next `refuses` streams
/// sent to it.
async fn casts_again_are_the_same_play(s: Setup, model: &str, refuses: usize) {
    let (address, mut sent, say, knobs) = fake_device().await;
    let tv = cast_device(address, model);
    s.sees(vec![tv.clone()]);
    let plays = async || -> Vec<(Uuid, i64, Option<i64>)> {
        s.playback.tick().await;
        sqlx::query_as("SELECT id, played, ended FROM history").fetch_all(s.casting.inner.db.read()).await.unwrap()
    };
    // Said again until it's heard: the connection of the cast before may
    // take one while it closes.
    let at = async |ms: i64| {
        for _ in 0..100 {
            if s.casting.sessions(SAM.account).first().is_some_and(|c| c.position_ms == ms) {
                return;
            }
            say.send(status(&json!(0), "PLAYING", ms as f64 / 1000.0)).unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the cast never reached {ms} ms");
    };
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    at(60_000).await;
    let first = plays().await;
    assert_eq!(first.len(), 1, "{first:?}");

    // Sent again from where it is: the same play, carried on.
    knobs.refuse.store(refuses, Ordering::SeqCst);
    let again = s.casting.cast(SAM, Cast { start_ms: Some(60_000), ..s.cast(&tv) }).await.unwrap();
    for _ in 0..=refuses {
        next(&mut sent, "LOAD").await;
    }
    assert_eq!(s.casting.sessions(SAM.account)[0].session, again.session);
    s.clock.advance(Duration::from_secs(5));
    at(65_000).await;
    let now = plays().await;
    assert_eq!(now.len(), 1, "one play: {now:?}");
    assert_eq!(now[0].0, first[0].0);
    assert_eq!(now[0].2, None, "it plays on: {now:?}");
}

#[tokio::test]
async fn a_server_that_listens_only_on_its_own_computer_answers_cast_unreachable() {
    let s = setup_with("Heat (1995).mkv", Listening { address: "127.0.0.1:8096".parse().unwrap(), loopback: false }, 9)
        .await;
    let tv = cast_device("192.0.2.20:8009".parse().unwrap(), "Chromecast");
    s.sees(vec![tv.clone()]);
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::Unreachable)));
    assert!(s.casting.devices().await.unwrap().is_empty(), "no look while unreachable");
    assert_eq!(s.seen.looks.load(Ordering::SeqCst), 0);
    assert!(!s.casting.status().await.unwrap().reachable);
}

#[tokio::test]
async fn ten_casts_a_second_reach_one_device_at_most() {
    let s = setup().await;
    for _ in 0..10 {
        s.casting.count_cast("cast:tv").unwrap();
    }
    assert!(matches!(s.casting.count_cast("cast:tv"), Err(CastError::TooMany(_))));
    s.casting.count_cast("cast:other").unwrap();
    s.clock.advance(Duration::from_secs(1));
    s.casting.count_cast("cast:tv").unwrap();
}

/// An AirPlay device on this computer that pairs with `pin`.
async fn airplay_device(pin: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let device = Arc::new(tokio::sync::Mutex::new(FakeDevice::new(pin)));
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let device = device.clone();
            tokio::spawn(async move {
                let mut channel = Channel::over(tcp);
                while let Ok(request) = channel.read().await {
                    let path = request.first.split_whitespace().nth(1).unwrap_or_default().to_owned();
                    let body = if path == "/pair-pin-start" {
                        Vec::new()
                    } else {
                        device.lock().await.answer(&path, &request.body)
                    };
                    if channel.reply("HTTP/1.1 200 OK", &[], &body).await.is_err() {
                        return;
                    }
                    // Verified, or paired for this connection alone
                    // (transient), what's sent next is sealed: this fake
                    // plays nothing, so it hangs up rather than leave Bosh
                    // waiting out its answer (15 s).
                    let state = tlv::get(&tlv::read(&body), tlv::STATE).and_then(|s| s.first().copied());
                    let transient = request.header("x-apple-hkp") == Some("4");
                    let refused = tlv::get(&tlv::read(&body), tlv::ERROR).is_some();
                    if state == Some(4) && !refused && (path == "/pair-verify" || (path == "/pair-setup" && transient))
                    {
                        return;
                    }
                }
            });
        }
    });
    address
}

fn airplay(address: SocketAddr) -> Found {
    Found {
        id: "aabbccddeeff".into(),
        name: "Den".into(),
        model: Some("AppleTV14,1".into()),
        address,
        video: true,
        protocol: Protocol::AirPlay,
    }
}

#[tokio::test]
async fn an_airplay_device_that_wants_a_pin_is_paired_with_five_wrong_pins_in_15_minutes_at_most() {
    let s = setup().await;
    let tv = airplay(airplay_device("4821").await);
    s.sees(vec![tv.clone()]);
    let listed = s.casting.devices().await.unwrap();
    assert_eq!((listed[0].paired, listed[0].pin_digits), (Some(false), Some(4)));
    // Named, for a client whose list of devices never came.
    let refused = s.casting.cast(SAM, s.cast(&tv)).await;
    assert!(matches!(refused, Err(CastError::PairingNeeded { device }) if device == "Den"));

    // A PIN shown at most every 3 seconds.
    s.casting.ask_for_pin(&tv.key()).await.unwrap();
    assert!(matches!(s.casting.ask_for_pin(&tv.key()).await, Err(CastError::TooMany(_))));
    s.clock.advance(Duration::from_secs(3));
    s.casting.ask_for_pin(&tv.key()).await.unwrap();

    for _ in 0..5 {
        assert!(matches!(s.casting.pair(SAM.account, &tv.key(), "1111").await, Err(CastError::WrongPin)));
    }
    assert!(
        matches!(s.casting.pair(SAM.account, &tv.key(), "4821").await, Err(CastError::TooMany(_))),
        "even the right one"
    );
    assert!(matches!(s.casting.pair(SAM.account, &tv.key(), "").await, Err(CastError::Invalid(_))));
    s.clock.advance(Duration::from_secs(15 * 60));
    s.casting.pair(SAM.account, &tv.key(), "4821").await.unwrap();
    let pairings = s.casting.pairings().await.unwrap();
    assert_eq!(
        pairings.iter().map(|p| (p.device_id.as_str(), p.name.as_str())).collect::<Vec<_>>(),
        [("aabbccddeeff", "Den")]
    );
    assert_eq!(s.casting.devices().await.unwrap()[0].paired, Some(true));
    // Paired, a cast is no longer refused for a PIN (this fake plays
    // nothing).
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::Failed(_))));
    assert!(s.casting.forget_pairing("aabbccddeeff").await.unwrap());
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::PairingNeeded { .. })));
}

#[tokio::test]
async fn an_airplay_device_open_to_everyone_needs_no_pin() {
    let s = setup().await;
    let tv = airplay(airplay_device("3939").await);
    s.sees(vec![tv.clone()]);
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::Failed(_))));
    assert_eq!(s.casting.devices().await.unwrap()[0].paired, Some(true));
    assert!(s.casting.pairings().await.unwrap().is_empty(), "nothing to keep");
}

#[tokio::test]
async fn pin_and_pairing_are_for_airplay_devices_only() {
    let s = setup().await;
    let tv = cast_device("127.0.0.1:8009".parse().unwrap(), "Chromecast");
    s.sees(vec![tv.clone()]);
    assert!(matches!(s.casting.ask_for_pin(&tv.key()).await, Err(CastError::NotFound)));
    assert!(matches!(s.casting.pair(SAM.account, &tv.key(), "1234").await, Err(CastError::NotFound)));
    assert!(matches!(s.casting.pair(SAM.account, "airplay:nothere", "1234").await, Err(CastError::NotFound)));
}

#[tokio::test]
async fn a_device_is_added_by_address_once_it_answers_as_one() {
    let setup_port = setup_api(json!({
        "name": "Bedroom",
        "ssdp_udn": "9F8E0000-1111-2222-3333-444455556666",
        "device_info": {"model_name": "Chromecast", "product_name": "sabrina", "capabilities": {"cast_connect_supported": true}},
    }))
    .await
    .port();
    let s = setup_with("Heat (1995).mkv", here(), setup_port).await;
    let (address, _sent, _say, _) = fake_device().await;
    let (id, found) = s.casting.add(&address.to_string()).await.unwrap();
    assert_eq!(
        (found.name.as_str(), found.model.as_deref(), found.protocol, found.id.as_str()),
        ("Bedroom", Some("Chromecast"), Protocol::Cast, "9f8e0000111122223333444455556666")
    );
    let listed = s.casting.devices().await.unwrap();
    assert_eq!((listed.len(), listed[0].added), (1, true));
    assert_eq!(s.casting.added().await.unwrap(), [(id, found.clone())]);
    // Only local addresses, and only where a device answers.
    assert!(matches!(s.casting.add("8.8.8.8").await, Err(CastError::Invalid(_))));
    assert!(matches!(s.casting.add("not an address").await, Err(CastError::Invalid(_))));
    let nothing = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    assert!(matches!(s.casting.add(&nothing.to_string()).await, Err(CastError::Invalid(_))));
    // A look that finds it at a new address keeps it there.
    let moved = Found { address: SocketAddr::new(address.ip(), address.port() + 1), ..found.clone() };
    s.sees(vec![moved.clone()]);
    s.clock.advance(crate::devices::LOOK_AGAIN);
    s.casting.devices().await.unwrap();
    assert_eq!(s.casting.added().await.unwrap(), [(id, moved)], "kept at its new address");
    assert!(s.casting.forget_added(id).await.unwrap());
    // Still found by the look, but no longer added.
    assert!(s.casting.devices().await.unwrap().iter().all(|d| !d.added));
}

#[tokio::test]
async fn an_airplay_casts_playlists_name_its_subtitles() {
    let s = setup().await;
    let request = playback::PlayRequest {
        profile: crate::profiles::Model::AirPlayOther.profile(),
        subtitles: SubtitlesAsked::Track(2),
        ..browsers(s.work)
    };
    let played = s.playback.play(Who { profile: SAM.profile, device: Uuid::from_u128(5) }, request).await.unwrap();
    assert!(played.method.is_stream());
    s.casting.state().subtitled.insert(
        played.key.clone(),
        crate::casts::Subbed {
            base: "http://192.0.2.1:8096".into(),
            entry: played.entry.clone(),
            duration_ms: 3_600_000,
            named: Named { name: "English".into(), language: Some("en".into()) },
        },
    );
    let playlist = s.casting.subtitled(&played.key, "subtitled.m3u8").await.unwrap();
    let media = format!(
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,AUTOSELECT=YES,\
         FORCED=NO,URI=\"http://192.0.2.1:8096/api/v1/cast/streams/{}/subtitles.m3u8\"",
        played.key
    );
    assert!(playlist.contains(&media), "{playlist}");
    assert!(playlist.contains(&format!("http://192.0.2.1:8096/api/v1/streams/{}/", played.key)), "{playlist}");
    let subtitles = s.casting.subtitled(&played.key, "subtitles.m3u8").await.unwrap();
    assert!(subtitles.contains(&format!("http://192.0.2.1:8096/api/v1/streams/{}/subtitles.vtt", played.key)));
    assert_eq!(s.casting.subtitled(&played.key, "other.m3u8").await, None);
    assert_eq!(s.casting.subtitled("another-key", "subtitled.m3u8").await, None);
}

#[tokio::test]
async fn shows_and_other_kinds_arent_cast() {
    let s = setup().await;
    let (address, _sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    assert!(matches!(
        s.casting.cast(SAM, Cast { work: Uuid::from_u128(77), ..s.cast(&tv) }).await,
        Err(CastError::NotFound)
    ));
    assert!(matches!(
        s.casting.cast(SAM, Cast { device: "cast:nothere".into(), ..s.cast(&tv) }).await,
        Err(CastError::NotFound)
    ));
}

#[tokio::test]
async fn a_cast_that_doesnt_play_in_time_keeps_the_resume_point() {
    let s = setup_within("Heat (1995).mkv", here(), quick_setup_api().await, Duration::from_millis(1500)).await;
    s.watched_to(2_520_000).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    knobs.silent.store(true, Ordering::SeqCst);
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::Failed(_))));
    let (_, load) = next(&mut sent, "LOAD").await;
    assert_eq!(load["currentTime"], 2520.0, "from the resume point");
    assert_eq!(s.resume_point().await, Some(2_520_000));
    assert!(s.casting.sessions(SAM.account).is_empty());
}

#[tokio::test]
async fn a_cast_of_a_film_seen_before_goes_on_from_its_rewatch() {
    let s = setup_within("Heat (1995).mkv", here(), quick_setup_api().await, Duration::from_millis(1500)).await;
    s.catalog.mark_watched(SAM.profile, s.work, catalog::Mark::Watched).await.unwrap();
    s.clock.advance(Duration::from_secs(60));
    s.watched_to(2_520_000).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    knobs.silent.store(true, Ordering::SeqCst);
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    assert!(matches!(s.casting.cast(SAM, s.cast(&tv)).await, Err(CastError::Failed(_))));
    assert_eq!(next(&mut sent, "LOAD").await.1["currentTime"], 2520.0);
}

#[tokio::test]
async fn a_cast_its_caller_gives_up_on_still_ends_what_it_started() {
    let s = setup_within("Heat (1995).mkv", here(), quick_setup_api().await, Duration::from_millis(1500)).await;
    s.watched_to(2_520_000).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    knobs.silent.store(true, Ordering::SeqCst);
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let cast = s.cast(&tv);
    let given_up = tokio::time::timeout(Duration::from_millis(100), s.casting.cast(SAM, cast)).await;
    assert!(given_up.is_err());
    next(&mut sent, "LOAD").await;
    s.none_starting().await;
    assert_eq!(s.resume_point().await, Some(2_520_000));
}

#[tokio::test]
async fn a_cast_starting_as_casting_is_turned_off_gives_up() {
    let s = setup_within("Heat (1995).mkv", here(), quick_setup_api().await, Duration::from_secs(30)).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    knobs.silent.store(true, Ordering::SeqCst);
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let casting = s.casting.clone();
    let cast = s.cast(&tv);
    let starting = tokio::spawn(async move { casting.cast(SAM, cast).await });
    next(&mut sent, "LOAD").await;
    // Off and on again at once: it still gives up.
    s.casting.set_casting(false).await.unwrap();
    s.casting.set_casting(true).await.unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(5), starting).await.unwrap().unwrap();
    assert!(matches!(answer, Err(CastError::Failed("casting.failed.turnedOff"))), "{answer:?}");
    assert!(s.casting.sessions(SAM.account).is_empty());
    // Google's player it opened is closed.
    let (to, stop) = next(&mut sent, "STOP").await;
    assert_eq!((to.as_str(), stop["sessionId"].as_str()), ("receiver-0", Some("s-1")));
}

#[tokio::test]
async fn pins_tried_at_once_count_toward_the_limit_together() {
    let s = setup().await;
    // A device that takes the connection and never answers: every try
    // stays under way.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tv = airplay(listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((tcp, _)) = listener.accept().await {
            held.push(tcp);
        }
    });
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let mut tries: Vec<_> = (0..10)
        .map(|_| {
            let (casting, key) = (s.casting.clone(), tv.key());
            tokio::spawn(async move { casting.pair(SAM.account, &key, "1111").await })
        })
        .collect();
    let mut refused = 0;
    for _ in 0..200 {
        let (done, under_way): (Vec<_>, Vec<_>) = tries.into_iter().partition(|t| t.is_finished());
        tries = under_way;
        for answer in done {
            assert!(matches!(answer.await.unwrap(), Err(CastError::TooMany(_))));
            refused += 1;
        }
        if refused == 5 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!((refused, tries.len()), (5, 5), "five under way, five refused");
    // Given up, the tries under way are taken back: none was a wrong PIN.
    for t in &tries {
        t.abort();
    }
    for t in tries {
        let _ = t.await;
    }
    assert!(s.casting.state().wrong.get(&tv.key()).is_none_or(|w| w.is_empty()));
}

#[tokio::test]
async fn a_playing_apple_tv_takes_no_volume_and_stays_in_group_choices() {
    let s = setup().await;
    let tv = airplay("127.0.0.1:7000".parse().unwrap());
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    s.casting.state().open.insert(tv.key());
    let (commands, mut received) = tokio::sync::mpsc::channel(4);
    let session = Uuid::from_u128(40);
    s.casting.state().sessions.insert(
        session,
        crate::casts::Live {
            airplay: None,
            playback_device: None,
            caster: SAM,
            asked: 0,
            named: None,
            device: tv.clone(),
            work: s.work,
            title: "Heat".into(),
            duration_ms: None,
            state: crate::PlayerState::Playing,
            position_ms: 0,
            volume: None,
            subtitles_left_out: false,
            commands: Some(commands),
            stop: tokio_util::sync::CancellationToken::new(),
            shown_to: Arc::default(),
            channel: None,
            stepped: crate::casts::Stepped::default(),
        },
    );
    assert!(matches!(s.casting.control(session, Control::Volume(30)).await, Err(CastError::KeepsVolume)));
    s.casting.control(session, Control::Pause).await.unwrap();
    assert_eq!(received.recv().await, Some(Control::Pause));
    s.clock.advance(Duration::from_secs(6 * 60));
    s.casting.sync_targets().await;
    let id = crate::target_id(&tv.key());
    assert_eq!(s.casting.group_tvs().await.unwrap().unwrap().get(&id), Some(&true));
    s.casting.state().sessions.remove(&session);
    s.casting.sync_targets().await;
    assert!(s.casting.group_tvs().await.unwrap().unwrap().is_empty());
}

/// A device's count stays whatever else is tried, even while the device
/// isn't listed: 256 others used to make it go (#482).
#[tokio::test]
async fn a_devices_wrong_pins_stay_counted_however_many_others_are_tried() {
    let s = setup().await;
    let tv = airplay(airplay_device("4821").await);
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    for _ in 0..4 {
        assert!(matches!(s.casting.pair(SAM.account, &tv.key(), "1111").await, Err(CastError::WrongPin)));
    }
    // Gone from the network, while others come and are tried.
    s.sees(Vec::new());
    s.clock.advance(Duration::from_secs(6 * 60));
    let others: Vec<Found> = (0..300)
        .map(|n| Found {
            id: format!("other{n}"),
            address: SocketAddr::from(([10, 0, 9, 1], 7000 + n as u16)),
            ..tv.clone()
        })
        .collect();
    for (n, other) in others.into_iter().enumerate() {
        let who = Uuid::from_u128(1000 + n as u128);
        s.casting.try_pin(who, &other.key()).unwrap().keep();
        s.casting.state().kept.add(other);
    }
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    // Its fifth wrong PIN, then no more; nor were the others a reason to
    // refuse it.
    assert!(matches!(s.casting.pair(SAM.account, &tv.key(), "1111").await, Err(CastError::WrongPin)));
    let Err(CastError::TooMany(wait)) = s.casting.pair(FRIEND.account, &tv.key(), "4821").await else { panic!() };
    assert_eq!(wait, Duration::from_secs(9 * 60), "until its first try expires");
    s.clock.advance(wait);
    s.casting.pair(FRIEND.account, &tv.key(), "4821").await.unwrap();
}

/// An account that types wrong PINs for one device after another is
/// refused, and it alone.
#[tokio::test]
async fn an_account_past_its_own_wrong_pins_locks_no_one_else_out() {
    let s = setup().await;
    let address = airplay_device("4821").await;
    let tv = |n: usize| Found { id: format!("tv{n}"), ..airplay(address) };
    s.sees((0..6).map(tv).collect());
    s.casting.devices().await.unwrap();
    for n in 0..6 {
        s.casting.state().kept.add(tv(n));
    }
    for n in 0..20 {
        assert!(
            matches!(s.casting.pair(FRIEND.account, &tv(n % 5).key(), "1111").await, Err(CastError::WrongPin)),
            "try {n}"
        );
    }
    let real = tv(5).key();
    assert!(matches!(s.casting.pair(FRIEND.account, &real, "4821").await, Err(CastError::TooMany(_))));
    s.casting.pair(SAM.account, &real, "4821").await.unwrap();
    s.clock.advance(Duration::from_secs(15 * 60));
    s.casting.state().kept.add(tv(0));
    s.casting.pair(FRIEND.account, &tv(0).key(), "4821").await.unwrap();
}

/// The device menu's target for `device`, as `caster` sees it.
async fn listed(s: &Setup, caster: Caster, device: &Found) -> Option<targets::Listed> {
    s.targets.find(&who(caster), crate::menu::target_id(&device.key()))
}

#[tokio::test]
async fn devices_are_the_households_targets_and_go_when_casting_does() {
    let s = setup().await;
    let (address, _sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    // At another address: a TV with both is listed once, as Cast.
    let den = airplay("127.0.0.2:7000".parse().unwrap());
    s.sees(vec![tv.clone(), den.clone()]);
    s.casting.devices().await.unwrap();
    let mine = listed(&s, SAM, &tv).await.unwrap();
    assert_eq!((mine.description.kind, mine.reachable), (targets::TargetKind::GoogleCast, true));
    assert!(mine.description.can.contains(&targets::Capability::Volume));
    let den = listed(&s, KID, &den).await.unwrap();
    assert_eq!(den.description.kind, targets::TargetKind::Airplay);
    assert!(!den.description.can.contains(&targets::Capability::Volume), "AirPlay keeps its volume");
    assert!(s.targets.list(&who(FRIEND)).is_empty(), "a friend's account never sees them");
    let id = crate::menu::target_id(&tv.key());
    assert_eq!(s.targets.send(&who(FRIEND), id, targets::Command::Stop).await, Err(targets::TargetError::NotFound));
    s.casting.set_casting(false).await.unwrap();
    assert!(s.targets.list(&who(SAM)).is_empty());
}

#[tokio::test]
async fn a_change_of_home_changes_who_reaches_the_devices_at_once() {
    let s = setup().await;
    let (home_changed, changes) = tokio::sync::watch::channel(());
    s.casting.follow_home(changes);
    let tv = cast_device("127.0.0.1:8009".parse().unwrap(), "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    assert!(listed(&s, SAM, &tv).await.is_some());
    assert!(listed(&s, FRIEND, &tv).await.is_none());
    let mut told = s.targets.changes();

    // The friend's account is handed the server.
    let mut tx = s.casting.inner.db.write().await.unwrap();
    for (profile, role) in [(SAM.profile, 2), (FRIEND.profile, 1)] {
        sqlx::query("UPDATE profiles SET role = ?2 WHERE id = ?1")
            .bind(profile)
            .bind(role)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    home_changed.send_replace(());
    let id = crate::menu::target_id(&tv.key());
    let changed = tokio::time::timeout(Duration::from_secs(5), told.recv()).await.unwrap().unwrap();
    assert_eq!(changed, targets::Change::Changed(id), "remotes are told");
    assert!(listed(&s, FRIEND, &tv).await.is_some(), "the new owner's account reaches it");
    assert!(listed(&s, SAM, &tv).await.is_none());

    // A read begun before a change noted since isn't kept.
    {
        let mut state = s.casting.state();
        let read_at = state.home_read.wrapping_sub(1);
        crate::menu::set_home(&mut state, read_at, vec![SAM.account]);
        assert_eq!(state.home, [FRIEND.account].into_iter().collect());
    }

    // A change the sync finds by itself is told too.
    let mut tx = s.casting.inner.db.write().await.unwrap();
    for (profile, role) in [(FRIEND.profile, 2), (SAM.profile, 1)] {
        sqlx::query("UPDATE profiles SET role = ?2 WHERE id = ?1")
            .bind(profile)
            .bind(role)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    while told.try_recv().is_ok() {}
    s.casting.sync_targets().await;
    assert_eq!(told.try_recv().unwrap(), targets::Change::Changed(id));
    assert!(listed(&s, SAM, &tv).await.is_some());
}

/// Accounts marked home cast as the owner's does, within each profile's own
/// limits; one no longer marked, or disabled, doesn't (#482).
#[tokio::test]
async fn an_account_marked_home_casts_within_its_profiles_limits() {
    let s = setup().await;
    let (home_changed, changes) = tokio::sync::watch::channel(());
    s.casting.follow_home(changes);
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let mut told = s.targets.changes();
    let id = crate::menu::target_id(&tv.key());
    let play = targets::Command::Play {
        work: s.work,
        start_ms: None,
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: None,
        then: None,
    };
    let mark = async |home: i64, disabled: i64| {
        let sql = format!("UPDATE accounts SET home = {home}, disabled = {disabled} WHERE id = ?1 AND ?2 = ?2");
        friend_changes(&s, &home_changed, &sql).await;
    };
    assert_eq!(s.targets.send(&who(FRIEND), id, play.clone()).await, Err(targets::TargetError::NotFound));

    mark(1, 0).await;
    tokio::time::timeout(Duration::from_secs(5), told.recv()).await.unwrap().unwrap();
    assert!(listed(&s, FRIEND, &tv).await.is_some());
    assert!(listed(&s, SAM, &tv).await.is_some(), "the owner's account is always home");

    // Limits that hide the movie: it can't be cast.
    let limits = limits::ProfileLimits::new(s.casting.inner.context.clone(), s.db.clone());
    let kids = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    limits.set(FRIEND.profile, kids).await.unwrap();
    assert!(matches!(
        s.targets.send(&who(FRIEND), id, play.clone()).await,
        Err(targets::TargetError::Said(targets::Refusal::NotFound, _))
    ));
    limits.set(FRIEND.profile, limits::Limits::default()).await.unwrap();
    s.targets.send(&who(FRIEND), id, play.clone()).await.unwrap();
    next(&mut sent, "LOAD").await;
    let playing = s.casting.sessions(FRIEND.account);
    assert_eq!(playing[0].profile, FRIEND.profile, "it plays as the sender's profile");

    for (home, disabled) in [(0, 0), (1, 1)] {
        mark(1, 0).await;
        reached(&s, &tv, true).await;
        mark(home, disabled).await;
        reached(&s, &tv, false).await;
        assert_eq!(s.targets.send(&who(FRIEND), id, play.clone()).await, Err(targets::TargetError::NotFound));
    }
}

/// Changes the friend's account by `sql` (its id `?1`, its profile's `?2`),
/// and says so as the accounts do.
async fn friend_changes(s: &Setup, changed: &tokio::sync::watch::Sender<()>, sql: &str) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(sql)).bind(FRIEND.account).bind(FRIEND.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    changed.send_replace(());
}

/// What ends an account's casts: disabled or deleted, or the profile that
/// casts deleted.
const GONE: [&str; 3] = [
    "UPDATE accounts SET disabled = 1 WHERE id = ?1 AND ?2 = ?2",
    "DELETE FROM accounts WHERE id = ?1 AND ?2 = ?2",
    "DELETE FROM profiles WHERE account_id = ?1 AND id = ?2",
];

/// What an account cast stops as its own Stop would once it's disabled or
/// gone, and what another cast plays on (#482).
#[tokio::test]
async fn a_cast_stops_as_its_casters_account_is_disabled_or_goes_and_anothers_stays() {
    for gone in GONE {
        let s = setup_with("Heat (1995).mp4", here(), 9).await;
        let (home_changed, changes) = tokio::sync::watch::channel(());
        s.casting.follow_home(changes);
        let (theirs, mut sent, _say, _) = fake_device().await;
        let (mine, mut sent_mine, _say_mine, _) = fake_device().await;
        let theirs = cast_device(theirs, "Chromecast");
        let mine = Found { id: "mine".into(), name: "Bedroom".into(), ..cast_device(mine, "Chromecast") };
        s.sees(vec![theirs.clone(), mine.clone()]);
        s.casting.cast(FRIEND, s.cast(&theirs)).await.unwrap();
        s.casting.cast(SAM, s.cast(&mine)).await.unwrap();
        next(&mut sent, "LOAD").await;

        // No longer of the household, it casts no more, but what plays stays.
        friend_changes(&s, &home_changed, "UPDATE accounts SET home = 0 WHERE id = ?1 AND ?2 = ?2").await;
        reached(&s, &theirs, false).await;
        assert_eq!(s.casting.sessions(FRIEND.account).len(), 1);
        never_closed(&mut sent);

        friend_changes(&s, &home_changed, gone).await;
        closed(&mut sent).await;
        s.casts_become(1).await;
        assert_eq!(s.casting.sessions(SAM.account).len(), 1, "{gone}");
        never_closed(&mut sent_mine);
    }
}

/// One still starting is given up, and the one it would have replaced plays on.
#[tokio::test]
async fn a_cast_starting_is_given_up_as_its_casters_account_is_disabled_or_goes() {
    for gone in GONE {
        let setup_api = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = setup_with("Heat (1995).mp4", here(), setup_api.local_addr().unwrap().port()).await;
        let (home_changed, changes) = tokio::sync::watch::channel(());
        s.casting.follow_home(changes);
        let (address, mut sent, _say, _) = fake_device().await;
        let tv = cast_device(address, "Chromecast");
        s.sees(vec![tv.clone()]);
        let (mine, asked) = tokio::join!(s.casting.cast(SAM, s.cast(&tv)), setup_api.accept());
        drop(asked);
        mine.unwrap();
        next(&mut sent, "LOAD").await;
        s.clock.advance(crate::ASK_SETUP_AGAIN);
        let (got, _asked) = tokio::join!(s.casting.cast(FRIEND, s.cast(&tv)), async {
            let asked = setup_api.accept().await.unwrap();
            friend_changes(&s, &home_changed, gone).await;
            asked
        });
        assert!(matches!(got, Err(CastError::Stopped)), "{gone}: {got:?}");
        assert_eq!(s.casting.sessions(SAM.account).len(), 1, "{gone}");
        never_closed(&mut sent);
    }
}

/// Waits until the friend's account reaches `device`, or no longer does.
async fn reached(s: &Setup, device: &Found, reaches: bool) {
    let mut told = s.targets.changes();
    tokio::time::timeout(Duration::from_secs(5), async {
        while listed(s, FRIEND, device).await.is_some() != reaches {
            told.recv().await.unwrap();
        }
    })
    .await
    .unwrap();
}

/// Play from a playlist, sent from a remote: the cast's queue carries on
/// through the playlist, from the place played (#362).
#[tokio::test]
async fn play_from_a_list_sent_to_a_cast_carries_on_through_the_list() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let id = crate::menu::target_id(&tv.key());
    let list = s
        .catalog
        .add_playlist(&catalog::Access::everything(), SAM.profile, "Mine", None, &[s.work, s.work])
        .await
        .unwrap();
    let play = targets::Command::Play {
        work: s.work,
        start_ms: Some(0),
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: Some(targets::PlayedFrom { kind: targets::FromKind::Playlist, id: list.id, at: Some(0) }),
        then: None,
    };
    s.targets.send(&who(SAM), id, play).await.unwrap();
    next(&mut sent, "LOAD").await;
    let session = s.casting.sessions(SAM.account)[0].session;
    let queue = s.playback.queue(session).await.unwrap();
    let source = queue.source.expect("the playlist is the queue's source");
    assert_eq!((source.kind, source.id), (playback::SourceKind::Playlist, list.id));
    // Played from its first place: its second comes next.
    assert_eq!(source.next.iter().map(|e| e.work).collect::<Vec<_>>(), [s.work]);
}

/// A list shuffled, or played in another order than its own, sent from a
/// remote: what follows goes in the cast's Up next, within the limits of who
/// cast it (#482).
#[tokio::test]
async fn titles_sent_to_follow_a_cast_go_in_its_up_next() {
    assert_eq!(targets::THEN_AT_MOST, playback::ADD_AT_MOST);
    let gone = Uuid::from_u128(77);
    // In order; as many as a queue takes at once; one that's gone left out
    // alone.
    for (sent_after, gone_first, follow) in [(2, false, 2), (150, false, targets::THEN_AT_MOST), (1, true, 1)] {
        let s = setup().await;
        let (address, mut sent, _say, _) = fake_device().await;
        let tv = cast_device(address, "Chromecast");
        s.sees(vec![tv.clone()]);
        s.casting.devices().await.unwrap();
        let mut then = vec![s.work; sent_after];
        if gone_first {
            then.insert(0, gone);
        }
        let play = targets::Command::Play {
            work: s.work,
            start_ms: Some(0),
            title: None,
            copy: None,
            audio: None,
            subtitles: None,
            queue_from: None,
            from: None,
            then: Some(then),
        };
        s.targets.send(&who(SAM), crate::menu::target_id(&tv.key()), play).await.unwrap();
        next(&mut sent, "LOAD").await;
        let session = s.casting.sessions(SAM.account)[0].session;
        let queue = s.playback.queue(session).await.unwrap();
        assert_eq!(queue.next.iter().map(|e| e.work).collect::<Vec<_>>(), vec![s.work; follow]);
    }
}

/// A list whose first title the device plays already, for the same profile,
/// plays it on from where it is: the list's titles take the old one's place,
/// and those a list before it put in (#482).
#[tokio::test]
async fn a_list_that_starts_with_the_title_a_device_plays_plays_it_on() {
    // Played as it is: converted, it would take the only conversion a small
    // computer has, which another profile's cast can't make room in.
    let s = setup_with("Heat (1995).mp4", here(), 9).await;
    let (address, mut sent, say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let id = crate::menu::target_id(&tv.key());
    let list = s
        .catalog
        .add_playlist(&catalog::Access::everything(), SAM.profile, "Mine", None, &[s.work, s.work])
        .await
        .unwrap();
    let play = |from, then, start_ms| targets::Command::Play {
        work: s.work,
        start_ms: Some(start_ms),
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from,
        then,
    };
    let from = targets::PlayedFrom { kind: targets::FromKind::Playlist, id: list.id, at: Some(0) };
    s.targets.send(&who(SAM), id, play(Some(from), None, 0)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let session = s.casting.sessions(SAM.account)[0].session;
    let sam = playback::Changer::Own { device: "Laptop".into() };
    let by_hand = s.playback.queue_add(session, &sam, &[s.work], playback::At::Last).await.unwrap().next[0].id;
    say.send(status(&json!(0), "PAUSED", 600.0)).unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while s.casting.sessions(SAM.account)[0].position_ms != 600_000 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    // With one title that can play, nothing follows it.
    for follow in [2, 1, 0] {
        s.clock.advance(Duration::from_secs(1));
        s.targets.send(&who(SAM), id, play(None, Some(vec![s.work; follow]), 0)).await.unwrap();
        // The next thing it's sent but asking where it is: neither loaded nor moved.
        let (_, told) = loop {
            let told = tokio::time::timeout(Duration::from_secs(15), sent.recv()).await.unwrap().unwrap();
            if told.1["type"] != "GET_STATUS" {
                break told;
            }
        };
        assert_eq!(told["type"], "PLAY", "paused, it plays");
        let playing = s.casting.sessions(SAM.account);
        assert_eq!((playing[0].session, playing[0].position_ms), (session, 600_000));
        let queue = s.playback.queue(session).await.unwrap();
        assert!(queue.source.is_none(), "the playlist doesn't come back after");
        assert_eq!((queue.next.len(), queue.next[0].id), (1 + follow, by_hand));
        assert_eq!(queue.next.iter().map(|e| e.from_list).filter(|l| *l).count(), follow);
    }

    // The cast ends with the command to play on unread: it's cast again.
    let (commands, unread) = tokio::sync::mpsc::channel(16);
    s.casting.state().sessions.get_mut(&session).unwrap().commands = Some(commands);
    tokio::spawn(async move {
        while unread.is_empty() {
            tokio::task::yield_now().await;
        }
    });
    s.targets.send(&who(SAM), id, play(None, Some(vec![s.work]), 0)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let session = s.casting.sessions(SAM.account)[0].session;

    // Another profile's play of it, and a place chosen, are casts of their own.
    s.targets.send(&who(SAM), id, play(None, Some(vec![s.work]), 60_000)).await.unwrap();
    let (_, load) = next(&mut sent, "LOAD").await;
    assert_eq!(load["currentTime"], 60.0);
    let placed = s.casting.sessions(SAM.account)[0].session;
    assert_ne!(placed, session);
    // One whose only title is cast anew takes that list's place too.
    s.targets.send(&who(SAM), id, play(None, Some(Vec::new()), 60_000)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let queue = s.playback.queue(s.casting.sessions(SAM.account)[0].session).await.unwrap();
    assert!(queue.next.iter().all(|e| !e.from_list), "{:?}", queue.next);
    let limits = limits::ProfileLimits::new(s.casting.inner.context.clone(), s.db.clone());
    limits.set(KID.profile, limits::Limits::default()).await.unwrap();
    s.targets.send(&who(KID), id, play(None, Some(vec![s.work]), 0)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let playing = s.casting.sessions(SAM.account);
    assert_eq!((playing.len(), playing[0].profile), (1, KID.profile));
}

/// The basic one takes the queue, once the device refuses the first try.
#[tokio::test]
async fn a_queue_moved_to_a_cast_stays_with_it_when_the_first_stream_is_refused() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast Ultra");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let list = s
        .catalog
        .add_playlist(&catalog::Access::everything(), SAM.profile, "Mine", None, &[s.work, s.work])
        .await
        .unwrap();
    let from = targets::PlayedFrom { kind: targets::FromKind::Playlist, id: list.id, at: Some(0) };
    let play = |queue_from, from| targets::Command::Play {
        work: s.work,
        start_ms: Some(0),
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from,
        from,
        then: None,
    };
    let id = crate::menu::target_id(&tv.key());
    s.targets.send(&who(SAM), id, play(None, Some(from))).await.unwrap();
    next(&mut sent, "LOAD").await;
    let first = s.casting.sessions(SAM.account)[0].session;

    knobs.refuse.store(1, Ordering::SeqCst);
    s.targets.send(&who(SAM), id, play(Some(first), None)).await.unwrap();
    next(&mut sent, "LOAD").await;
    next(&mut sent, "LOAD").await;
    let second = s.casting.sessions(SAM.account)[0].session;
    assert_ne!(second, first);
    let queue = s.playback.queue(second).await.unwrap();
    let source = queue.source.expect("the playlist is still the queue's source");
    assert_eq!(source.next.iter().map(|e| e.work).collect::<Vec<_>>(), [s.work]);
}

/// A cast the device refuses in every stream takes nothing from the one still
/// playing there: its queue is as it was, while the tries go on and after.
#[tokio::test]
async fn a_cast_refused_in_every_stream_leaves_the_one_playing_its_queue() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast Ultra");
    s.sees(vec![tv.clone()]);
    let list = s
        .catalog
        .add_playlist(&catalog::Access::everything(), SAM.profile, "Mine", None, &[s.work, s.work])
        .await
        .unwrap();
    let from = playback::SourceRef { kind: playback::SourceKind::Playlist, id: list.id, at: Some(0) };
    let first = s.casting.cast(SAM, Cast { from: Some(from), ..s.cast(&tv) }).await.unwrap();
    next(&mut sent, "LOAD").await;
    let sam = playback::Changer::Own { device: "Laptop".into() };
    s.playback.queue_add(first.session, &sam, &[s.work], playback::At::Last).await.unwrap();
    let before = s.playback.queue(first.session).await.unwrap();
    assert_eq!((before.next.len(), before.source.is_some()), (1, true), "{before:?}");

    // The same profile's, its own stream and the basic one refused.
    knobs.refuse.store(2, Ordering::SeqCst);
    let refused = s.casting.cast(SAM, Cast { start_ms: Some(0), ..s.cast(&tv) }).await;
    assert!(matches!(refused, Err(CastError::Failed(_))), "{refused:?}");
    assert_eq!(knobs.refuse.load(Ordering::SeqCst), 0, "both streams were refused");
    assert_eq!(s.casting.sessions(SAM.account)[0].session, first.session, "the first plays on");
    assert_eq!(s.playback.queue(first.session).await.unwrap(), before);

    // Changed since, it goes as it is with the next cast that plays.
    s.playback.queue_add(first.session, &sam, &[s.work], playback::At::Last).await.unwrap();
    let second = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    let after = s.playback.queue(second.session).await.unwrap();
    assert_eq!((after.next.len(), after.source.map(|s| s.id)), (2, Some(list.id)));
    assert!(matches!(s.playback.queue(first.session).await, Err(playback::QueueError::NotFound)));
}

/// Another account's cast to the device, refused or not, takes nothing of the
/// queue of the one playing there, though it names it.
#[tokio::test]
async fn anothers_cast_never_takes_the_queue_of_the_one_playing() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast Ultra");
    s.sees(vec![tv.clone()]);
    let first = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let sam = playback::Changer::Own { device: "Laptop".into() };
    s.playback.queue_add(first.session, &sam, &[s.work], playback::At::Last).await.unwrap();
    let before = s.playback.queue(first.session).await.unwrap();

    let theirs = || Cast { queue_from: Some(first.session), ..s.cast(&tv) };
    knobs.refuse.store(2, Ordering::SeqCst);
    assert!(s.casting.cast(FRIEND, theirs()).await.is_err());
    assert_eq!(s.playback.queue(first.session).await.unwrap(), before);
    assert_eq!(s.playback.queue_owner(first.session), Some(SAM.profile));

    let taken = s.casting.cast(FRIEND, theirs()).await.unwrap();
    assert_eq!(s.playback.queue_owner(taken.session), Some(FRIEND.profile));
    assert!(s.playback.queue(taken.session).await.unwrap().next.is_empty());
}

/// With the catalog's own rule and real limits: a kid whose age limit hides
/// the movie isn't shown what casts, and can't cast it (#131).
#[tokio::test]
async fn play_from_the_menu_casts_as_the_sender_and_shows_the_work_only_to_who_may_see_it() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let id = crate::menu::target_id(&tv.key());
    let play = targets::Command::Play {
        work: s.work,
        start_ms: Some(60_000),
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: None,
        then: None,
    };
    s.targets.send(&who(SAM), id, play).await.unwrap();
    let (_, load) = next(&mut sent, "LOAD").await;
    assert_eq!(load["currentTime"], 60.0);
    let playing = s.casting.sessions(SAM.account);
    assert_eq!(playing[0].profile, SAM.profile, "it plays as the sender's profile");

    let mine = listed(&s, SAM, &tv).await.unwrap().state;
    assert_eq!((mine.work, mine.title.as_deref()), (Some(s.work), Some("Heat")));
    // The kid's limits hide the movie: only that something plays.
    let kids = listed(&s, KID, &tv).await.unwrap().state;
    assert_eq!(
        kids,
        targets::TargetState { playing: kids.playing, ..targets::TargetState::default() },
        "nor its volume, which it may not change"
    );
    assert_ne!(kids.playing, targets::Playing::Idle);
    // And a kid can't cast it.
    let play = targets::Command::Play {
        work: s.work,
        start_ms: None,
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: None,
        then: None,
    };
    // As one the profile may not see: not found, as over HTTP.
    assert!(matches!(
        s.targets.send(&who(KID), id, play).await,
        Err(targets::TargetError::Said(targets::Refusal::NotFound, _))
    ));

    // The kid may pause or stop it, not move it, and isn't offered to.
    let kids = listed(&s, KID, &tv).await.unwrap().description.can;
    assert_eq!(kids, vec![targets::Capability::Play, targets::Capability::Pause, targets::Capability::Stop]);
    let mine = listed(&s, SAM, &tv).await.unwrap().description.can;
    assert!(mine.contains(&targets::Capability::Seek) && mine.contains(&targets::Capability::Volume));
    let seek = targets::Command::Seek { position_ms: 0 };
    assert!(matches!(
        s.targets.send(&who(KID), id, seek).await,
        Err(targets::TargetError::Said(targets::Refusal::NotAllowed, _))
    ));
    let mute = targets::Command::Volume { level: Some(40), muted: Some(true) };
    assert!(matches!(
        s.targets.send(&who(SAM), id, mute).await,
        Err(targets::TargetError::Said(targets::Refusal::NotSupported, _))
    ));
    // A level, unmuted, is one Cast sets.
    let level = targets::Command::Volume { level: Some(40), muted: Some(false) };
    s.targets.send(&who(SAM), id, level).await.unwrap();
    let (_, volume) = next(&mut sent, "SET_VOLUME").await;
    assert_eq!(volume["volume"]["level"], 0.4);
    // Playing, it stays listed long after the last look.
    s.clock.advance(Duration::from_secs(6 * 60));
    s.casting.sync_targets().await;
    assert!(listed(&s, SAM, &tv).await.is_some());

    s.targets.send(&who(SAM), id, targets::Command::Pause).await.unwrap();
    next(&mut sent, "PAUSE").await;
    s.targets.send(&who(KID), id, targets::Command::Stop).await.unwrap();
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
    s.casting.sync_targets().await;
    assert!(listed(&s, SAM, &tv).await.is_none(), "stopped, it goes with the look that found it");
}

#[tokio::test]
async fn a_device_playing_and_added_by_address_too_is_listed_once() {
    let setup_port = setup_api(json!({
        "name": "Bedroom",
        "ssdp_udn": "9F8E0000-1111-2222-3333-444455556666",
        "device_info": {"model_name": "Chromecast", "product_name": "sabrina", "capabilities": {"cast_connect_supported": true}},
    }))
    .await
    .port();
    let s = setup_with("Heat (1995).mkv", here(), setup_port).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let id = crate::menu::target_id(&tv.key());
    let play = targets::Command::Play {
        work: s.work,
        start_ms: None,
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: None,
        then: None,
    };
    s.targets.send(&who(SAM), id, play).await.unwrap();
    next(&mut sent, "LOAD").await;
    let (_, added) = s.casting.add(&address.to_string()).await.unwrap();
    assert_ne!(added.key(), tv.key(), "found two ways");
    s.clock.advance(Duration::from_secs(6 * 60));
    s.casting.sync_targets().await;
    let listed = s.targets.list(&who(SAM));
    assert_eq!(listed.iter().map(|t| t.id).collect::<Vec<_>>(), [id], "the one it plays on, once");
}

#[tokio::test]
async fn an_airplay_device_wanting_a_pin_says_so_to_the_menu() {
    let s = setup().await;
    let tv = airplay(airplay_device("4821").await);
    s.sees(vec![tv.clone()]);
    s.casting.devices().await.unwrap();
    let id = crate::menu::target_id(&tv.key());
    let play = targets::Command::Play {
        work: s.work,
        start_ms: None,
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: None,
        then: None,
    };
    assert_eq!(s.targets.send(&who(SAM), id, play).await, Err(targets::TargetError::PairingNeeded));
    // The PIN routes know it by its target id too.
    assert_eq!(s.casting.device_key(&id.to_string()), tv.key());
}

#[tokio::test]
async fn two_devices_added_by_address_that_swapped_are_kept_swapped() {
    let s = setup().await;
    let at = |n: u8| SocketAddr::from(([10, 0, 5, n], 8009));
    let (one, two) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let tv = |id: &str, n: u8| Found { id: id.into(), address: at(n), ..cast_device(at(n), "Chromecast") };
    crate::store::add(&s.casting.inner.db, one, &tv("one", 20), 0).await.unwrap();
    crate::store::add(&s.casting.inner.db, two, &tv("two", 21), 0).await.unwrap();
    crate::store::add(&s.casting.inner.db, Uuid::from_u128(3), &tv("three", 22), 0).await.unwrap();
    let moved = [crate::store::Moved { id: one, to: at(21) }, crate::store::Moved { id: two, to: at(20) }];
    assert!(crate::store::move_added(&s.casting.inner.db, &moved).await.unwrap().is_empty());
    // One onto an address another still holds stays where it was, and so
    // does one onto the address that one didn't leave after all.
    let four = Uuid::from_u128(4);
    crate::store::add(&s.casting.inner.db, four, &tv("four", 23), 0).await.unwrap();
    let blocked = [crate::store::Moved { id: one, to: at(22) }, crate::store::Moved { id: four, to: at(21) }];
    assert_eq!(crate::store::move_added(&s.casting.inner.db, &blocked).await.unwrap(), [one, four]);
    let kept: HashMap<Uuid, SocketAddr> =
        s.casting.added().await.unwrap().into_iter().map(|(id, found)| (id, found.address)).collect();
    assert_eq!((kept[&one], kept[&two], kept[&four]), (at(21), at(20), at(23)), "four's way was held by one");
}

/// Play, as a remote sends it.
fn play(work: Uuid) -> Command {
    Command::Play {
        work,
        start_ms: None,
        title: None,
        copy: None,
        audio: None,
        subtitles: None,
        queue_from: None,
        from: None,
        then: None,
    }
}

/// The device menu's command, from `caster`.
async fn sends(casting: &Casting, device: &Found, caster: Caster, command: Command) -> Result<(), TargetError> {
    let casting = Arc::downgrade(&casting.inner);
    let target = crate::menu::CastTarget { casting, key: device.key(), found: device.clone() };
    target.send(command, who(caster)).await
}

/// Nothing is left of the casts: none starts or plays, and playback has no
/// session.
async fn nothing_left(s: &Setup) {
    s.none_starting().await;
    s.casts_become(0).await;
    assert!(s.playback.live().is_empty(), "nothing plays or converts");
    let state = s.casting.state();
    assert!(state.starting.is_empty() && state.asked_for.is_empty() && state.playing.is_empty());
}

#[tokio::test]
async fn stop_while_the_device_starts_a_film_gives_the_cast_up_and_closes_its_player() {
    let s = setup().await;
    s.watched_to(2_520_000).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    knobs.silent.store(true, Ordering::SeqCst);
    let (got, ()) = tokio::join!(s.casting.cast(SAM, s.cast(&tv)), async {
        next(&mut sent, "LOAD").await;
        sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
        // Pressed again before it has gone: the same.
        sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
    });
    assert!(matches!(got, Err(CastError::Stopped)), "{got:?}");
    closed(&mut sent).await;
    nothing_left(&s).await;
    assert_eq!(s.resume_point().await, Some(2_520_000));
    // Nothing is left to stop, and the device casts again.
    let refused = sends(&s.casting, &tv, SAM, Command::Stop).await;
    assert!(matches!(refused, Err(TargetError::Said(Refusal::NotNow, _))), "{refused:?}");
    knobs.silent.store(false, Ordering::SeqCst);
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
}

#[tokio::test]
async fn stop_before_a_film_reaches_its_device_gives_it_up_and_the_device_never_hears_of_it() {
    // Its setup API is asked first, and answers nothing.
    let setup_api = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let s = setup_with("Heat (1995).mkv", here(), setup_api.local_addr().unwrap().port()).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let (got, _asked) = tokio::join!(s.casting.cast(SAM, s.cast(&tv)), async {
        let asked = setup_api.accept().await.unwrap();
        sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
        asked
    });
    assert!(matches!(got, Err(CastError::Stopped)), "{got:?}");
    nothing_left(&s).await;
    assert!(sent.try_recv().is_err(), "the device was never asked");
}

#[tokio::test]
async fn stop_gives_up_a_film_starting_on_an_airplay_device() {
    let s = setup().await;
    // It takes the connection, and never answers.
    let device = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tv = airplay(device.local_addr().unwrap());
    s.sees(vec![tv.clone()]);
    let gives_up = async {
        tokio::join!(s.casting.cast(SAM, s.cast(&tv)), async {
            let connected = device.accept().await.unwrap();
            sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
            connected
        })
    };
    // At once, not once the device's time to answer is over (15 s).
    let (got, _) = tokio::time::timeout(Duration::from_secs(10), gives_up).await.expect("given up at once");
    assert!(matches!(got, Err(CastError::Stopped)), "{got:?}");
    nothing_left(&s).await;
}

#[tokio::test]
async fn a_film_sent_by_a_remote_that_left_and_then_stopped_is_no_problem_of_the_devices() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    knobs.silent.store(true, Ordering::SeqCst);
    tokio::select! {
        _ = sends(&s.casting, &tv, SAM, play(s.work)) => panic!("the device never answers"),
        _ = next(&mut sent, "LOAD") => {}
    }
    sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
    closed(&mut sent).await;
    nothing_left(&s).await;
    assert_eq!(s.casting.target_state(&tv.key(), Some(SAM.profile)).problem, None);
}

#[tokio::test]
async fn why_a_film_didnt_play_is_the_reason_alone_to_who_sent_it_and_said_whole_under_the_device() {
    let s = setup_within("Heat (1995).mkv", here(), 9, Duration::from_secs(4)).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    // Whoever sent it says first that it can't play there.
    knobs.refuse.store(1, Ordering::SeqCst);
    match sends(&s.casting, &tv, SAM, play(s.work)).await {
        Err(TargetError::Said(Refusal::Failed, why)) => {
            assert_eq!(why.to_string(), "The device refused it or lost it.");
        }
        got => panic!("it's refused: {got:?}"),
    }
    knobs.silent.store(true, Ordering::SeqCst);
    tokio::select! {
        _ = sends(&s.casting, &tv, SAM, play(s.work)) => panic!("the device never answers"),
        () = async { for _ in 0..2 { next(&mut sent, "LOAD").await; } } => {}
    }
    s.none_starting().await;
    let problem = async {
        loop {
            if let Some(problem) = s.casting.target_state(&tv.key(), None).problem {
                return problem;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let problem = tokio::time::timeout(Duration::from_secs(10), problem).await.expect("said under the device");
    assert_eq!(problem.to_string(), "It didn't play. The device refused it or lost it.");
}

#[tokio::test]
async fn stop_never_gives_up_a_film_another_profile_is_starting() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    knobs.silent.store(true, Ordering::SeqCst);
    tokio::select! {
        _ = s.casting.cast(FRIEND, s.cast(&tv)) => panic!("the device never answers"),
        () = async {
            next(&mut sent, "LOAD").await;
            let refused = sends(&s.casting, &tv, SAM, Command::Stop).await;
            assert!(matches!(refused, Err(TargetError::Said(Refusal::NotNow, _))), "{refused:?}");
        } => {}
    }
    assert!(!s.casting.state().pending.is_empty(), "it goes on starting");
    never_closed(&mut sent);
}

#[tokio::test]
async fn stop_of_a_film_starting_leaves_what_another_profile_plays_on_the_device() {
    // The device's setup API is asked as a cast there starts, and holds it.
    let setup_api = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let s = setup_with("Heat (1995).mp4", here(), setup_api.local_addr().unwrap().port()).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let (theirs, asked) = tokio::join!(s.casting.cast(FRIEND, s.cast(&tv)), setup_api.accept());
    drop(asked);
    let theirs = theirs.unwrap();
    next(&mut sent, "LOAD").await;
    s.clock.advance(crate::ASK_SETUP_AGAIN);
    let (got, _asked) = tokio::join!(s.casting.cast(SAM, s.cast(&tv)), async {
        let asked = setup_api.accept().await.unwrap();
        sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
        // Pressed again before it has gone: not a Stop of theirs.
        sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
        asked
    });
    assert!(matches!(got, Err(CastError::Stopped)), "{got:?}");
    s.none_starting().await;
    assert_eq!(s.casting.sessions(FRIEND.account)[0].session, theirs.session);
    assert_eq!(s.playback.live().len(), 1);
    never_closed(&mut sent);
}

#[tokio::test]
async fn stopping_a_film_leaves_the_player_to_another_profiles_cast_loading_there() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.silent.store(true, Ordering::SeqCst);
    tokio::select! {
        _ = s.casting.cast(FRIEND, s.cast(&tv)) => panic!("the device never answers"),
        () = async {
            next(&mut sent, "LOAD").await;
            sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
            s.casts_become(0).await;
        } => {}
    }
    never_closed(&mut sent);
    assert!(!s.casting.state().pending.is_empty(), "theirs goes on starting");
}

#[tokio::test]
async fn stop_of_a_film_that_gave_way_to_another_profiles_cast_leaves_that_one_loading() {
    let s = setup().await;
    // Room for one of them: Sam's ends for the other to start.
    s.conversions_at_most(2, 1).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.silent.store(true, Ordering::SeqCst);
    tokio::select! {
        _ = s.casting.cast(FRIEND, s.cast(&tv)) => panic!("the device never answers"),
        () = async {
            next(&mut sent, "LOAD").await;
            s.casts_become(0).await;
            let refused = sends(&s.casting, &tv, SAM, Command::Stop).await;
            assert!(matches!(refused, Err(TargetError::Said(Refusal::NotNow, _))), "{refused:?}");
        } => {}
    }
    never_closed(&mut sent);
    assert!(!s.casting.state().pending.is_empty(), "theirs goes on starting");
    assert_eq!(s.playback.live().len(), 1, "theirs alone");
}

#[tokio::test]
async fn a_film_stopped_while_another_cast_starts_there_stops_at_once_and_its_player_closes_if_that_one_fails() {
    let s = setup().await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    // Another's, which hasn't reached the device: a channel being tuned.
    let starting = CancellationToken::new();
    s.casting.state().pending.insert(tv.key(), (u64::MAX, starting.clone()));
    sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
    assert_eq!(next(&mut sent, "STOP").await.0, "web-5", "the stream stops, not the player");
    s.casts_become(0).await;
    // Stopped as well, before it reached the player.
    starting.cancel();
    never_closed(&mut sent);
    s.casting.state().pending.clear();
    closed(&mut sent).await;
}

#[tokio::test]
async fn a_film_loaded_for_nothing_as_another_cast_took_its_place_closes_its_player_if_that_one_never_reached_it() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    knobs.silent.store(true, Ordering::SeqCst);
    let (got, ()) = tokio::join!(s.casting.cast(SAM, s.cast(&tv)), async {
        next(&mut sent, "LOAD").await;
        // Another of theirs, whose stream is still being made.
        let mut state = s.casting.state();
        let newer = (u64::MAX, CancellationToken::new());
        state.pending.insert(tv.key(), newer).unwrap().1.cancel();
    });
    assert!(matches!(got, Err(CastError::Superseded)), "{got:?}");
    never_closed(&mut sent);
    s.casting.state().pending.clear();
    closed(&mut sent).await;
}

#[tokio::test]
async fn play_is_told_apart_as_stopped_by_its_sender() {
    let s = setup().await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    knobs.silent.store(true, Ordering::SeqCst);
    let (got, ()) = tokio::join!(sends(&s.casting, &tv, SAM, play(s.work)), async {
        next(&mut sent, "LOAD").await;
        sends(&s.casting, &tv, SAM, Command::Stop).await.unwrap();
    });
    assert!(matches!(got, Err(TargetError::Said(targets::Refusal::Stopped, _))), "{got:?}");
}

#[tokio::test]
async fn another_profiles_cast_takes_the_device_over_though_the_one_there_holds_the_only_conversion() {
    let s = setup().await;
    s.conversions_at_most(2, 1).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let theirs = s.casting.cast(FRIEND, s.cast(&tv)).await.unwrap();
    assert_eq!(theirs.method, playback::Method::Transcode);
    next(&mut sent, "LOAD").await;
    let mine = s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    assert_eq!(mine.method, playback::Method::Transcode);
    next(&mut sent, "LOAD").await;
    let playing: Vec<Uuid> = s.playback.live().iter().map(|p| p.id).collect();
    assert_eq!(playing, [mine.session]);
    assert_eq!(s.casting.sessions(SAM.account)[0].session, mine.session);
    never_closed(&mut sent);
}

#[tokio::test]
async fn a_cast_takes_no_conversion_from_what_plays_anywhere_else() {
    let s = setup().await;
    s.conversions_at_most(4, 1).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    let (address, mut other_sent, _say, other_knobs) = fake_device().await;
    // It plays the film's own video, and refuses the next stream like it.
    let other = Found { name: "Kitchen TV".into(), ..cast_device(address, "Chromecast Ultra") };
    s.sees(vec![tv.clone(), other.clone()]);
    let converting = s.casting.cast(FRIEND, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let copied = s.casting.cast(FRIEND, s.cast(&other)).await.unwrap();
    assert!(!copied.method.converts_video(), "{:?}", copied.method);
    next(&mut other_sent, "LOAD").await;
    other_knobs.refuse.store(1, Ordering::SeqCst);
    let refused = s.casting.cast(SAM, s.cast(&other)).await;
    assert!(matches!(refused, Err(CastError::Failed("casting.failed.streamsInUse"))), "{refused:?}");
    // Ending what the device plays wouldn't have made room: it plays on too.
    let mut playing: Vec<Uuid> = s.playback.live().iter().map(|p| p.id).collect();
    playing.sort();
    let mut both = [converting.session, copied.session];
    both.sort();
    assert_eq!(playing, both);
    never_closed(&mut sent);
}

#[tokio::test]
async fn a_cast_that_made_room_for_a_stream_its_device_refuses_leaves_the_device_stopped() {
    let s = setup().await;
    s.conversions_at_most(2, 1).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    let (address, mut other_sent, _say, other_knobs) = fake_device().await;
    let other = Found { name: "Kitchen TV".into(), ..cast_device(address, "Chromecast Ultra") };
    s.sees(vec![tv.clone(), other.clone()]);
    let converting = s.casting.cast(FRIEND, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    s.casting.cast(FRIEND, s.cast(&other)).await.unwrap();
    next(&mut other_sent, "LOAD").await;
    other_knobs.refuse.store(1, Ordering::SeqCst);
    // Its first stream, the film's own video, fits only once the device's
    // old one ends. The device refuses it, and the only video conversion is
    // the other device's.
    let refused = s.casting.cast(SAM, s.cast(&other)).await;
    assert!(matches!(refused, Err(CastError::Failed("casting.failed.streamsInUse"))), "{refused:?}");
    next(&mut other_sent, "LOAD").await;
    closed(&mut other_sent).await;
    let playing: Vec<Uuid> = s.playback.live().iter().map(|p| p.id).collect();
    assert_eq!(playing, [converting.session], "the other device plays on");
    never_closed(&mut sent);
}

#[tokio::test]
async fn a_cast_that_made_room_and_then_doesnt_play_leaves_nothing_playing() {
    let s = setup().await;
    s.conversions_at_most(2, 1).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.cast(FRIEND, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.refuse.store(2, Ordering::SeqCst);
    let refused = s.casting.cast(SAM, s.cast(&tv)).await;
    assert!(matches!(refused, Err(CastError::Failed("casting.failed.didntPlay"))), "{refused:?}");
    closed(&mut sent).await;
    nothing_left(&s).await;
}

/// What plays in a browser and moves to a device plays on there until the
/// device plays it.
#[tokio::test]
async fn what_moves_to_a_device_plays_on_until_it_plays_there() {
    let s = setup().await;
    s.conversions_at_most(4, 2).await;
    let (address, mut sent, _say, knobs) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    let here = s.in_a_browser().await.session;
    let moving = || Cast { start_ms: Some(60_000), queue_from: Some(here), ..s.cast(&tv) };
    knobs.refuse.store(1, Ordering::SeqCst);
    assert!(s.casting.cast(SAM, moving()).await.is_err());
    assert!(s.playback.live().iter().any(|p| p.id == here), "refused there, it plays on here");
    s.casting.cast(SAM, moving()).await.unwrap();
    next(&mut sent, "LOAD").await;
    assert!(s.playback.live().iter().any(|p| p.id == here), "its browser ends it, once told");
}

/// With no room for both, what moves gives way to the cast, its place and
/// its queue kept.
#[tokio::test]
async fn what_moves_to_a_device_gives_way_where_a_limit_has_no_room_for_both() {
    for profiles_limit in [true, false] {
        let s = setup().await;
        if profiles_limit {
            s.streams_at_most(1).await
        } else {
            s.conversions_at_most(2, 1).await
        }
        let (address, mut sent, _say, _) = fake_device().await;
        let tv = cast_device(address, "Chromecast");
        s.sees(vec![tv.clone()]);
        let here = s.in_a_browser().await.session;
        let sam = playback::Changer::Own { device: "Laptop".into() };
        s.playback.queue_add(here, &sam, &[s.work], playback::At::Last).await.unwrap();
        // Not named as what moves, it keeps its place.
        let refused = s.casting.cast(SAM, Cast { start_ms: Some(60_000), ..s.cast(&tv) }).await;
        assert!(matches!(refused, Err(CastError::Failed("casting.failed.streamsInUse"))), "{refused:?}");
        // Nor for another profile's cast that names it.
        if !profiles_limit {
            let theirs = Cast { start_ms: Some(0), queue_from: Some(here), ..s.cast(&tv) };
            let refused = s.casting.cast(FRIEND, theirs).await;
            assert!(matches!(refused, Err(CastError::Failed("casting.failed.streamsInUse"))), "{refused:?}");
        }
        let moving = Cast { start_ms: Some(60_000), queue_from: Some(here), ..s.cast(&tv) };
        let there = s.casting.cast(SAM, moving).await.unwrap().session;
        let (_, load) = next(&mut sent, "LOAD").await;
        assert_eq!(load["currentTime"], 60.0);
        assert_eq!(s.playback.live().iter().map(|p| p.id).collect::<Vec<_>>(), [there]);
        assert_eq!(s.playback.queue(there).await.unwrap().next.len(), 1);
    }
}

/// Where neither ending is enough, what the device plays gives way too.
#[tokio::test]
async fn what_moves_to_a_device_and_what_plays_there_both_give_way_where_a_limit_needs_it() {
    let s = setup().await;
    s.conversions_at_most(8, 4).await;
    let (address, mut sent, _say, _) = fake_device().await;
    let tv = cast_device(address, "Chromecast");
    s.sees(vec![tv.clone()]);
    s.casting.cast(SAM, s.cast(&tv)).await.unwrap();
    next(&mut sent, "LOAD").await;
    let here = s.in_a_browser().await.session;
    // Lowered with both playing: the limit has room for neither.
    s.streams_at_most(1).await;
    let moving = Cast { start_ms: Some(60_000), queue_from: Some(here), ..s.cast(&tv) };
    let there = s.casting.cast(SAM, moving).await.unwrap().session;
    next(&mut sent, "LOAD").await;
    assert_eq!(s.playback.live().iter().map(|p| p.id).collect::<Vec<_>>(), [there]);
}
