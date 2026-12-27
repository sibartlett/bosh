//! Casting Live TV channels (casting.md#live-tv) to a fake Cast device,
//! against M3U playlists and streams served locally and a fake
//! transcoder's live channels: joining a tuner, no connection free, taking
//! over and casting in one step, channel up and down, why a cast stops,
//! and the profile's access and limits.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use catalog::Catalog;
use context::{Context, ManualClock, SeededRandom};
use futures_util::StreamExt;
use integrations::{Connections, Registry, Role, SecretKey};
use live::tuning::{Allowed, EndReason, Gone, Plays, Timings, TuneError, Tuning, Viewer, Watch};
use live::{Filter, Live, ProviderChange, Seeing};
use live_api::ts::fake;
use playback::{Playback, StopNote, Transcoder, Transcoders};
use reqwest::Url;
use serde_json::json;
use targets::{Command, Refusal, TargetError};
use uuid::Uuid;

use super::cast_device::{Sent, closed, fake_device, left_open, never_closed, next, status};
use super::{FakeLook, SAM, Seen, cast_device, here};
use crate::casts::Noted;
use crate::channels::{Changing, ChannelCast, ChannelCaster, ChannelError, LiveLimit, LiveRules, StopReason};
use crate::devices::Found;
use crate::{CastError, Caster, Casting, Options};

/// A member of another account.
const ALEX: Caster = Caster { account: Uuid::from_u128(7), profile: Uuid::from_u128(8) };

const TOKEN: &str = "a-token-long-enough-to-take";

/// Streams sending now, and whether each feed fails, by feed.
#[derive(Default)]
struct Feeds {
    lists: Mutex<HashMap<String, String>>,
    failing: Mutex<HashMap<String, bool>>,
    /// Feeds whose streams open and send nothing, while they're here.
    held: Mutex<HashSet<String>>,
    /// Whether the transcoder refuses to make a channel.
    unmade: AtomicBool,
    open: Mutex<HashMap<String, Arc<AtomicUsize>>>,
}

type Shared = Arc<Feeds>;

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn list(State(feeds): State<Shared>, Path(name): Path<String>) -> String {
    feeds.lists.lock().unwrap().get(name.trim_end_matches(".m3u")).cloned().unwrap_or_default()
}

async fn stream(State(feeds): State<Shared>, Path(name): Path<String>) -> Response {
    let key = name.trim_end_matches(".ts").to_owned();
    if feeds.failing.lock().unwrap().get(&key).copied().unwrap_or(false) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let open = feeds.open.lock().unwrap().entry(key.clone()).or_default().clone();
    open.fetch_add(1, Ordering::SeqCst);
    let guard = Open(open);
    let body = futures_util::stream::unfold((guard, 0u8), move |(guard, n)| {
        let (feeds, key) = (feeds.clone(), key.clone());
        async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            while feeds.held.lock().unwrap().contains(&key) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            if feeds.failing.lock().unwrap().get(&key).copied().unwrap_or(false) {
                return None;
            }
            Some((Ok::<_, std::io::Error>(bytes::Bytes::from(fake::gop(n, 3))), (guard, n.wrapping_add(1))))
        }
    });
    ([("content-type", "video/mp2t")], Body::from_stream(body)).into_response()
}

/// A transcoder that makes live channels, as far as casting asks of one.
#[derive(Clone, Default)]
struct LiveTranscoder {
    made: Arc<AtomicUsize>,
    feeds: Shared,
}

async fn info() -> Response {
    axum::Json(transcoder_api::TranscoderInfo {
        name: "bosh-transcoder".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: transcoder_api::API_VERSION,
        capabilities: transcoder_api::Capabilities::default(),
        ..transcoder_api::TranscoderInfo::default()
    })
    .into_response()
}

async fn create_live(State(fake): State<LiveTranscoder>) -> Response {
    if fake.feeds.unmade.load(Ordering::SeqCst) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let n = fake.made.fetch_add(1, Ordering::SeqCst);
    axum::Json(json!({ "id": format!("live-{n}") })).into_response()
}

async fn feed_live(body: Body) -> StatusCode {
    let mut body = body.into_data_stream();
    while let Some(Ok(_)) = body.next().await {}
    StatusCode::NO_CONTENT
}

async fn live_file(Path((_, file)): Path<(String, String)>) -> Response {
    if file == "index.m3u8" {
        return ([("content-type", "application/vnd.apple.mpegurl")], "#EXTM3U\n#EXT-X-TARGETDURATION:2\n")
            .into_response();
    }
    ([("content-type", "video/mp2t")], fake::gop(0, 3)).into_response()
}

/// Each profile's Live TV limits, as the test sets them; none by default.
#[derive(Default, Clone)]
struct Rules(Arc<Mutex<HashMap<Uuid, LiveLimit>>>);

impl LiveRules for Rules {
    fn live_limit<'a>(&'a self, profile: Uuid, _: bool) -> Pin<Box<dyn Future<Output = LiveLimit> + Send + 'a>> {
        let limit = self.0.lock().unwrap().get(&profile).cloned().unwrap_or_else(LiveLimit::none);
        Box::pin(std::future::ready(limit))
    }
}

impl Allowed for Rules {
    fn seeing<'a>(
        &'a self,
        profile: Uuid,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Seeing>, String>> + Send + 'a>> {
        Box::pin(async move {
            let limit = self.live_limit(profile, false).await;
            Ok(limit.watch.then_some(Seeing { profile, groups: limit.groups }))
        })
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    live: Live,
    tuning: Tuning,
    casting: Casting,
    feeds: Shared,
    rules: Rules,
    base: String,
    seen: Arc<Seen>,
}

/// Live TV's side: its providers' and transcoder's servers, and what tunes.
struct Lineup {
    live: Live,
    tuning: Tuning,
    feeds: Shared,
    base: String,
    connections: Connections,
    transcoders: Transcoders,
}

async fn lineup(dir: &std::path::Path, db: &db::Db, context: &Context) -> Lineup {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let feeds = Shared::default();
    let app = Router::new().route("/{name}", get(list)).route("/s/{name}", get(stream)).with_state(feeds.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let transcoder = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let transcoder_url = Url::parse(&format!("http://{}/", transcoder.local_addr().unwrap())).unwrap();
    let app = Router::new()
        .route("/v1/info", get(info))
        .route("/v1/live", post(create_live))
        .route("/v1/live/{id}/input", put(feed_live))
        .route("/v1/live/{id}/{file}", get(live_file))
        .route("/v1/live/{id}", axum::routing::delete(|| async { StatusCode::NO_CONTENT }))
        .with_state(LiveTranscoder { feeds: feeds.clone(), ..LiveTranscoder::default() });
    tokio::spawn(async move { axum::serve(transcoder, app).await });

    let mut registry = Registry::new();
    registry.register(Arc::new(live_m3u::M3u)).unwrap();
    let connections =
        Connections::new(context.clone(), db.clone(), registry, SecretKey::derive(&[3; 32]), dir.join("cache"));
    let transcoders = Transcoders::fixed(Transcoder::connect(transcoder_url, TOKEN).await.unwrap());
    let live = Live::new(context.clone(), db.clone(), connections.clone());
    let timings = Timings {
        tune_wait: Duration::from_secs(3),
        first_bytes: Duration::from_secs(3),
        backoff: Duration::from_millis(5),
        attempts: 2,
        sweep_every: Duration::from_secs(3600),
        retry_every: Duration::from_secs(3600),
        ..Timings::default()
    };
    let tuning = Tuning::new(live.clone(), dir.join("cache/live"), Some(transcoders.clone()), timings);
    Lineup { live, tuning, feeds, base, connections, transcoders }
}

async fn setup() -> Setup {
    setup_within(crate::CAST_WITHIN).await
}

/// As [`setup`], casts given `cast_within` to start.
async fn setup_within(cast_within: Duration) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_800_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(9)));
    let Lineup { live, tuning, feeds, base, connections, transcoders } = lineup(dir.path(), &db, &context).await;
    let catalog = Catalog::new(context.clone(), db.clone());
    let playback = Playback::new(context.clone(), db.clone(), catalog.clone(), connections, transcoders);
    let seen = Arc::new(Seen::default());
    let rules = Rules::default();
    tuning.set_allowed(Arc::new(rules.clone()));
    let options = Options {
        listening: here(),
        setup_port: 9,
        look: Box::new(FakeLook(seen.clone())),
        docker_bridge: false,
        cast_within,
        sees: None,
        seer: None,
        live_rules: Some(Box::new(rules.clone())),
    };
    let casting = Casting::new(context, db, catalog, playback, &[3; 32], options);
    casting.load().await.unwrap();
    casting.set_casting(true).await.unwrap();
    casting.serve_live(tuning.clone());
    Setup { _dir: dir, clock, live, tuning, casting, feeds, rules, base, seen }
}

/// A film's setup and its casting's channels: Seven, of a provider with one
/// connection.
async fn setup_with_a_film() -> (super::Setup, Setup, Uuid) {
    let film = super::setup().await;
    let dir = tempfile::tempdir().unwrap();
    let context = film.casting.inner.context.clone();
    let Lineup { live, tuning, feeds, base, .. } = lineup(dir.path(), &film.db, &context).await;
    film.casting.serve_live(tuning.clone());
    let (clock, casting, seen) = (film.clock.clone(), film.casting.clone(), film.seen.clone());
    let s = Setup { _dir: dir, clock, live, tuning, casting, feeds, rules: Rules::default(), base, seen };
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    (film, s, seven)
}

impl Setup {
    /// A provider of `channels`, in their order, with `limit` connections.
    async fn provider(&self, name: &str, channels: &[&str], limit: i64) -> Uuid {
        let mut text = String::from("#EXTM3U\n");
        for channel in channels {
            let key: String = channel.chars().filter(char::is_ascii_alphanumeric).collect();
            let _ =
                writeln!(text, "#EXTINF:-1 tvg-id=\"{key}\" group-title=\"All\",{channel}\n{}/s/{key}.ts", self.base);
        }
        self.feeds.lists.lock().unwrap().insert(name.into(), text);
        let connections = self.live.connections();
        let m3u = connections.registry().get("m3u").unwrap().clone();
        let settings = json!({ "address": format!("{}/{name}.m3u", self.base) });
        let info = connections.store().create(m3u.as_ref(), name, &[Role::LiveProvider], settings).await.unwrap();
        connections.open(info.id).await.unwrap();
        self.live.adopt().await.unwrap();
        self.live.refresh(info.id).await.unwrap();
        let change = ProviderChange { connection_limit: Some(limit), reserve: Some(0), ..Default::default() };
        self.live.change_provider(info.id, change).await.unwrap();
        info.id
    }

    async fn channel(&self, name: &str) -> Uuid {
        let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
        let page = self.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap();
        page.items.into_iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no channel {name}")).id
    }

    fn open(&self, feed: &str) -> usize {
        self.feeds.open.lock().unwrap().get(feed).map_or(0, |o| o.load(Ordering::SeqCst))
    }

    /// A fake Cast device the server finds.
    async fn device(&self) -> (Found, Sent, super::cast_device::Say) {
        let (tv, sent, say, _) = self.device_and_knobs().await;
        (tv, sent, say)
    }

    /// A device, with what it does set by the test.
    async fn device_and_knobs(
        &self,
    ) -> (Found, Sent, super::cast_device::Say, std::sync::Arc<super::cast_device::Knobs>) {
        self.device_of("Chromecast").await
    }

    async fn device_of(
        &self,
        model: &str,
    ) -> (Found, Sent, super::cast_device::Say, std::sync::Arc<super::cast_device::Knobs>) {
        let (address, sent, say, knobs) = fake_device().await;
        let tv = Found { name: "Kitchen TV".into(), ..cast_device(address, model) };
        self.seen.devices.lock().unwrap().push(tv.clone());
        (tv, sent, say, knobs)
    }

    /// `who` watching `channel` in a browser of theirs.
    async fn watch_here(&self, who: &ChannelCaster, channel: Uuid, take_over: Option<Uuid>) -> Result<Uuid, TuneError> {
        self.watch_as(who, self.casting.inner.context.new_id(), channel, take_over).await
    }

    /// `who` watching `channel` on `device`.
    async fn watch_as(
        &self,
        who: &ChannelCaster,
        device: Uuid,
        channel: Uuid,
        take_over: Option<Uuid>,
    ) -> Result<Uuid, TuneError> {
        let watch = Watch {
            viewer: viewer(who),
            channel,
            device,
            client: playback::Client::default(),
            address: None,
            small: false,
            plays: Plays {
                ts: true,
                video: vec!["h264".into()],
                audio: vec!["aac".into()],
                max_height: None,
                max_kbps: None,
            },
            take_over,
            replaces: None,
            streams: None,
            uncounted: Vec::new(),
            asked: None,
        };
        self.tuning.watch(watch).await.map(|w| w.session)
    }

    async fn cast(
        &self,
        who: &ChannelCaster,
        tv: &Found,
        channel: Uuid,
    ) -> Result<crate::ChannelStarted, ChannelError> {
        let cast = ChannelCast {
            id: None,
            device: tv.key(),
            channel,
            take_over: None,
            replaces: None,
            moves_from: Vec::new(),
        };
        self.casting.cast_channel(who.clone(), cast).await
    }

    /// Saves Sam's account and profile, which a remote's commands read.
    async fn save_sam(&self) {
        let mut tx = self.casting.inner.db.write().await.unwrap();
        for sql in [
            "INSERT INTO accounts (id, name, created) SELECT ?1, 'Sam', 0 WHERE ?2 = ?2",
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?2, ?1, 'Sam', 1, 1, 0)",
        ] {
            sqlx::query(sql).bind(SAM.account).bind(SAM.profile).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// The device menu's Stop, from `who`: what a channel's remote sends.
    async fn stop(&self, who: &ChannelCaster, tv: &Found) -> Result<(), TargetError> {
        super::sends(&self.casting, tv, who.caster, Command::Stop).await
    }

    /// Waits until `feed` has `n` connections open.
    async fn opens_become(&self, feed: &str, n: usize) {
        for _ in 0..500 {
            if self.open(feed) == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{feed}'s connections never became {n}: {}", self.open(feed));
    }

    /// Nothing is left of Sam's cast that was stopped: no viewer, nothing
    /// in Activity, no connection of `feed`'s, no cast.
    async fn nothing_left(&self, feed: &str) {
        self.casts_become(0).await;
        self.opens_become(feed, 0).await;
        assert!(self.tuning.sessions_of(SAM.profile).is_empty());
        assert!(self.tuning.activity().await.is_empty());
        let state = self.casting.state();
        assert!(state.pending.is_empty() && state.starting.is_empty() && state.changing.is_empty());
    }

    /// Waits until the casts playing are `n`.
    async fn casts_become(&self, n: usize) {
        for _ in 0..250 {
            if self.casting.state().sessions.len() == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the casts playing never became {n}");
    }
}

fn sam() -> ChannelCaster {
    ChannelCaster { caster: SAM, admin: true, name: "Sam".into() }
}

fn alex() -> ChannelCaster {
    ChannelCaster { caster: ALEX, admin: false, name: "Alex".into() }
}

fn viewer(who: &ChannelCaster) -> Viewer {
    Viewer { account: who.caster.account, profile: who.caster.profile, admin: who.admin, name: who.name.clone() }
}

/// The next channel cast to stop, within a while.
async fn stopped(receiver: &mut tokio::sync::broadcast::Receiver<crate::ChannelStopped>) -> crate::ChannelStopped {
    tokio::time::timeout(Duration::from_secs(20), receiver.recv()).await.expect("a cast stopped").unwrap()
}

#[tokio::test]
async fn a_channel_cast_joins_the_tuner_its_caster_watches_and_the_device_never_sees_the_provider() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say) = s.device().await;
    let here = s.watch_here(&sam(), seven, None).await.unwrap();

    // Moving it from the browser: the device's viewer joins the same
    // tuner, and the browser's ends as it starts.
    let cast = ChannelCast {
        id: None,
        device: tv.key(),
        channel: seven,
        take_over: None,
        replaces: Some(here),
        moves_from: Vec::new(),
    };
    let started = s.casting.cast_channel(sam(), cast).await.unwrap();
    assert_eq!((started.channel.name.as_str(), started.device.key()), ("Seven", tv.key()));
    let (_, load) = next(&mut sent, "LOAD").await;
    let url = load["media"]["contentUrl"].as_str().unwrap();
    assert!(url.starts_with("http://127.0.0.1:8096/api/v1/live/streams/") && url.ends_with("/index.m3u8"), "{url}");
    assert_eq!(load["media"]["contentType"], "application/x-mpegurl");
    assert_eq!(load["media"]["streamType"], "LIVE");
    assert!(!load.to_string().contains(&s.base), "the provider's address: {load}");
    assert_eq!(s.tuning.tuners(), 1, "one tuner");
    assert_eq!(s.open("Seven"), 1, "one connection");
    assert_eq!(s.tuning.sessions_of(SAM.profile), [started.session], "the browser's viewer ended");
    assert!(matches!(s.tuning.state_of(SAM.profile, here), Err(Gone::Ended(EndReason::Replaced))));

    // The device menu shows the channel, with no pause or seek; its volume
    // goes to the device.
    let state = s.casting.target_state(&tv.key(), Some(SAM.profile));
    assert_eq!(state.channel.as_ref().map(|c| c.name.as_str()), Some("Seven"));
    assert_eq!(state.work, None);
    // Its session goes to its caster alone.
    let session = started.session;
    assert_eq!(state.channel.and_then(|c| c.session), Some(session));
    assert_eq!(s.casting.target_state(&tv.key(), Some(ALEX.profile)).channel, None);
    assert!(matches!(s.casting.control(session, crate::casts::Control::Pause).await, Err(CastError::NotCastable)));
    s.casting.control(session, crate::casts::Control::Volume(40)).await.unwrap();
    next(&mut sent, "SET_VOLUME").await;

    // Stopped by its caster: the device stops, its connection goes at
    // once, and no one is told why.
    let mut told = s.casting.channels_stopped();
    s.casting.control(session, crate::casts::Control::Stop).await.unwrap();
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
    assert!(matches!(s.tuning.state_of(SAM.profile, session), Err(Gone::Ended(EndReason::Left))));
    assert!(told.try_recv().is_err());
}

#[tokio::test]
async fn a_cast_whose_caster_ends_its_session_stops_the_device() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let (tv, mut sent, _say) = s.device().await;
    let started = s.cast(&sam(), &tv, s.channel("Seven").await).await.unwrap();
    next(&mut sent, "LOAD").await;
    let mut told = s.casting.channels_stopped();
    // Its remote's Stop, with no connection to the device menu.
    s.tuning.leave(SAM.profile, started.session, true).unwrap();
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
    assert!(told.try_recv().is_err());
}

#[tokio::test]
async fn a_cast_whose_caster_ends_its_session_leaves_the_device_to_one_loading_there() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let started = s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    // Alex's is loading in the same app for as long as this goes on.
    knobs.silent.store(true, Ordering::SeqCst);
    let theirs = alex();
    let ended = async {
        next(&mut sent, "LOAD").await;
        s.tuning.leave(SAM.profile, started.session, true).unwrap();
        s.casts_become(0).await;
    };
    tokio::select! {
        _ = s.cast(&theirs, &tv, nine) => panic!("the device never answers"),
        () = ended => {}
    }
    never_closed(&mut sent);
}

#[tokio::test]
async fn with_no_connection_free_a_cast_answers_what_holds_them_and_takes_one_over_and_casts_in_one_step() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 1).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say) = s.device().await;
    let (other, _, _) = s.device().await;
    let theirs = s.watch_here(&alex(), nine, None).await.unwrap();

    let Err(ChannelError::NoConnectionFree { channel, busy }) = s.cast(&sam(), &tv, seven).await else {
        panic!("one connection, Alex's")
    };
    assert_eq!(channel.name, "Seven");
    assert_eq!(busy.len(), 1);
    assert_eq!((busy[0].channel.name.as_str(), busy[0].viewers[0].name.as_str()), ("Nine", "Alex"));
    assert!(busy[0].can_take_over, "an administrator, from a member");
    assert_eq!(s.tuning.sessions_of(SAM.profile).len(), 0, "never taken over unasked");
    assert!(s.tuning.state_of(ALEX.profile, theirs).is_ok());

    // Take over: the connection taken and the channel cast, in one call.
    let cast = ChannelCast {
        id: None,
        device: tv.key(),
        channel: seven,
        take_over: Some(busy[0].connection),
        replaces: None,
        moves_from: Vec::new(),
    };
    let started = s.casting.cast_channel(sam(), cast).await.unwrap();
    next(&mut sent, "LOAD").await;
    assert_eq!(started.channel.name, "Seven");
    let ended = s.tuning.state_of(ALEX.profile, theirs);
    assert!(
        matches!(&ended, Err(Gone::Ended(EndReason::TakenOver { by, by_profile, .. })) if by == "Sam" && *by_profile == SAM.profile),
        "{ended:?}"
    );

    // A member can't take over an administrator's.
    let got = s.cast(&alex(), &other, nine).await;
    let Err(ChannelError::NoConnectionFree { busy, .. }) = got else { panic!("Sam's, now: {got:?}") };
    assert!(!busy[0].can_take_over);
    let cast = ChannelCast {
        id: None,
        device: other.key(),
        channel: nine,
        take_over: Some(busy[0].connection),
        replaces: None,
        moves_from: Vec::new(),
    };
    assert!(matches!(s.casting.cast_channel(alex(), cast).await, Err(ChannelError::Tune(TuneError::NotYours))));
}

#[tokio::test]
async fn channel_up_and_down_follow_the_channel_order_round_at_the_ends_on_one_connection() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie"], 1).await;
    let (alpha, charlie) = (s.channel("Alpha").await, s.channel("Charlie").await);
    let (tv, mut sent, _say) = s.device().await;
    let first = s.cast(&sam(), &tv, charlie).await.unwrap();
    next(&mut sent, "LOAD").await;

    // Up from the last is the first: the old viewer ends as the new one
    // starts, freeing the one connection.
    let up = s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await.unwrap();
    assert_eq!(up.channel.name, "Alpha");
    let (_, load) = next(&mut sent, "LOAD").await;
    assert!(load["media"]["contentUrl"].as_str().unwrap().ends_with("/index.m3u8"));
    assert!(matches!(s.tuning.state_of(SAM.profile, first.session), Err(Gone::Ended(EndReason::Replaced))));
    assert_eq!(s.tuning.sessions_of(SAM.profile), [up.session]);
    s.casts_become(1).await;
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(_, c)| c.id), Some(alpha));

    // Down from the first is the last.
    let down = s.casting.step_channel(sam(), &tv.key(), false, None, None, None).await.unwrap();
    assert_eq!(down.channel.name, "Charlie");
    next(&mut sent, "LOAD").await;
    let down = s.casting.step_channel(sam(), &tv.key(), false, None, None, None).await.unwrap();
    assert_eq!(down.channel.name, "Bravo");
    next(&mut sent, "LOAD").await;
    s.casts_become(1).await;
    assert_eq!(s.tuning.tuners(), 1);

    // Only who cast it changes its channel.
    assert!(matches!(
        s.casting.step_channel(alex(), &tv.key(), true, None, None, None).await,
        Err(ChannelError::Cast(CastError::NotFound))
    ));
}

#[tokio::test]
async fn with_no_connection_free_for_the_next_channel_the_device_stays_on_its_own() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha"], 1).await;
    s.provider("Cable", &["Bravo", "Charlie"], 1).await;
    let (alpha, charlie) = (s.channel("Alpha").await, s.channel("Charlie").await);
    let (tv, mut sent, _say) = s.device().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;
    s.watch_here(&alex(), charlie, None).await.unwrap();
    let got = s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await;
    let Err(ChannelError::NoConnectionFree { channel, busy }) = got else {
        panic!("Cable's one connection is Alex's: {got:?}")
    };
    assert_eq!((channel.name.as_str(), busy[0].channel.name.as_str()), ("Bravo", "Charlie"));
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(_, c)| c.name), Some("Alpha".into()));
    assert_eq!(s.tuning.sessions_of(SAM.profile).len(), 1);
}

#[tokio::test]
async fn a_cast_whose_connection_is_taken_over_stops_and_its_caster_is_told_who() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 1).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    let started = s.cast(&alex(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    let Err(TuneError::NoConnectionFree(busy)) = s.watch_here(&sam(), nine, None).await else { panic!("Alex's cast") };
    assert_eq!(busy[0].viewers[0].client.device, "Kitchen TV", "listed by the device");
    s.watch_here(&sam(), nine, Some(busy[0].connection)).await.unwrap();
    let stop = stopped(&mut told).await;
    assert_eq!((stop.profile, stop.session, stop.device_name.as_str()), (ALEX.profile, started.session, "Kitchen TV"));
    let limited = Some(("Antenna".into(), 1));
    assert_eq!(
        stop.reason,
        StopReason::TakenOver { by: "Sam".into(), you: false, channel: Some("Nine".into()), on: None, limited }
    );
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
}

#[tokio::test]
async fn what_a_stopped_cast_says_goes_by_the_channels_its_profile_sees() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 1).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&alex(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    s.rules.0.lock().unwrap().insert(ALEX.profile, LiveLimit { groups: Some(Vec::new()), ..LiveLimit::none() });
    let Err(TuneError::NoConnectionFree(busy)) = s.watch_here(&sam(), nine, None).await else { panic!("Alex's cast") };
    s.watch_here(&sam(), nine, Some(busy[0].connection)).await.unwrap();
    let stop = stopped(&mut told).await;
    let StopReason::TakenOver { by, channel, .. } = stop.reason else { panic!("{:?}", stop.reason) };
    assert_eq!((by.as_str(), channel), ("Sam", None));
}

#[tokio::test]
async fn a_cast_taken_over_by_its_caster_elsewhere_says_it_was_them() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 1).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    let Err(TuneError::NoConnectionFree(busy)) = s.watch_here(&sam(), nine, None).await else { panic!("the cast's") };
    s.watch_here(&sam(), nine, Some(busy[0].connection)).await.unwrap();
    let stop = stopped(&mut told).await;
    assert!(matches!(stop.reason, StopReason::TakenOver { you: true, .. }), "{:?}", stop.reason);
}

#[tokio::test]
async fn a_channel_going_off_air_stops_the_cast() {
    let s = setup().await;
    s.provider("Antenna", &["Racing"], 1).await;
    let racing = s.channel("Racing").await;
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, racing).await.unwrap();
    next(&mut sent, "LOAD").await;
    s.feeds.failing.lock().unwrap().insert("Racing".into(), true);
    let stop = stopped(&mut told).await;
    assert_eq!(stop.reason, StopReason::OffAir);
    assert_eq!(stop.channel.name, "Racing");
    next(&mut sent, "STOP").await;
}

#[tokio::test]
async fn a_device_that_stops_playing_or_fetches_nothing_is_lost() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 2).await;
    let seven = s.channel("Seven").await;
    let mut told = s.casting.channels_stopped();

    // Turned off, or another app took its screen.
    let (tv, mut sent, say) = s.device().await;
    let started = s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    say.send(status(&json!(0), "IDLE", 0.0)).unwrap();
    let stop = stopped(&mut told).await;
    assert_eq!((stop.reason, stop.session), (StopReason::Lost, started.session));
    s.casts_become(0).await;
    assert!(s.tuning.state_of(SAM.profile, started.session).is_err(), "its viewer let go");

    // Nothing fetched for 45 seconds.
    let started = s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    s.clock.advance(Duration::from_secs(46));
    let stop = stopped(&mut told).await;
    assert_eq!((stop.reason, stop.session), (StopReason::Lost, started.session));
}

#[tokio::test]
async fn an_administrators_stop_in_activity_stops_the_device_and_says_who() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    let started = s.cast(&alex(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    // Activity lists it as the caster's live session, on the device.
    let listed = s.tuning.activity().await;
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].profile, listed[0].client.device.as_str()), (ALEX.profile, "Kitchen TV"));
    assert_eq!(listed[0].client.kind, playback::ClientKind::Cast);
    let note = StopNote { by: "Sam".into(), message: Some("Bedtime".into()) };
    assert!(s.tuning.stop(started.session, note.clone()));
    assert_eq!(stopped(&mut told).await.reason, StopReason::Stopped(note));
    next(&mut sent, "STOP").await;
}

#[tokio::test]
async fn a_cast_keeps_to_the_profiles_live_tv_access_groups_and_limits() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say) = s.device().await;
    let limit = |l: LiveLimit| s.rules.0.lock().unwrap().insert(ALEX.profile, l);

    limit(LiveLimit { watch: false, ..LiveLimit::none() });
    assert!(matches!(s.cast(&alex(), &tv, seven).await, Err(ChannelError::NotAllowed)));

    // A group it doesn't see: the channel isn't there.
    limit(LiveLimit { groups: Some(Vec::new()), ..LiveLimit::none() });
    assert!(matches!(s.cast(&alex(), &tv, seven).await, Err(ChannelError::Cast(CastError::NotFound))));

    // One stream, already watched in a browser: no cast, unless it moves
    // that one here.
    limit(LiveLimit { streams: 1, conversion: false, ..LiveLimit::none() });
    let here = s.watch_here(&alex(), nine, None).await.unwrap();
    assert!(matches!(
        s.cast(&alex(), &tv, seven).await,
        Err(ChannelError::Cast(CastError::Failed("casting.failed.streamsInUse")))
    ));
    // H.264 and AAC need no converting.
    let cast = ChannelCast {
        id: None,
        device: tv.key(),
        channel: nine,
        take_over: None,
        replaces: Some(here),
        moves_from: Vec::new(),
    };
    s.casting.cast_channel(alex(), cast).await.unwrap();
    next(&mut sent, "LOAD").await;
    assert_eq!(s.tuning.sessions_of(ALEX.profile).len(), 1);
}

#[tokio::test]
async fn at_its_streams_limit_a_channel_cast_to_another_device_moves_there() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (kitchen, mut kitchen_sent, _k) = s.device().await;
    let (den, mut den_sent, _d) = s.device().await;
    s.rules.0.lock().unwrap().insert(ALEX.profile, LiveLimit { streams: 1, ..LiveLimit::none() });
    let mut told = s.casting.channels_stopped();
    let first = s.cast(&alex(), &kitchen, seven).await.unwrap();
    next(&mut kitchen_sent, "LOAD").await;

    // Another channel is another stream: refused.
    assert!(matches!(
        s.cast(&alex(), &den, nine).await,
        Err(ChannelError::Cast(CastError::Failed("casting.failed.streamsInUse")))
    ));
    // The same one moves: it plays on the den, and the kitchen stops.
    s.cast(&alex(), &den, seven).await.unwrap();
    next(&mut den_sent, "LOAD").await;
    next(&mut kitchen_sent, "STOP").await;
    s.casts_become(1).await;
    assert_eq!(s.tuning.sessions_of(ALEX.profile).len(), 1);
    // The kitchen's caster is told why: they took it to the den.
    let stop = stopped(&mut told).await;
    assert_eq!(stop.session, first.session);
    assert_eq!(stop.channel.name, "Seven");
    let moved = StopReason::TakenOver {
        by: "Alex".into(),
        you: true,
        channel: Some("Seven".into()),
        on: Some(den.name),
        limited: None,
    };
    assert_eq!(stop.reason, moved);
}

#[tokio::test]
async fn a_film_cast_at_the_streams_limit_takes_the_place_of_the_devices_channel() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    let started = s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    // A film's play counts the channel among the profile's streams.
    let playback = s.casting.inner.playback.clone();
    playback.set_other_streams(Arc::new(s.tuning.clone()));
    assert_eq!(s.tuning.streams_of(SAM.profile, Uuid::from_u128(77)), vec![started.session]);
    // At the limit, the device's channel makes room: its viewer ends, and
    // the device is left to the film, its caster told nothing.
    assert!(
        !s.casting.make_room(&tv.key(), playback::Limit::Streams, &[Uuid::from_u128(5)]).await,
        "not one holding it"
    );
    assert!(s.casting.make_room(&tv.key(), playback::Limit::Streams, &[started.session]).await);
    assert!(s.tuning.sessions_of(SAM.profile).is_empty());
    s.casts_become(0).await;
    assert!(tokio::time::timeout(Duration::from_millis(300), told.recv()).await.is_err());
}

#[tokio::test]
async fn a_change_of_channel_on_one_connection_that_doesnt_start_stops_the_device_and_says_why() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
    let alpha = s.channel("Alpha").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    let first = s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;

    // Up to Bravo takes Alpha's one connection, and the device refuses it.
    knobs.refuse.store(1, std::sync::atomic::Ordering::SeqCst);
    assert!(s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await.is_err());
    let stop = stopped(&mut told).await;
    assert_eq!(stop.session, first.session);
    assert_eq!(stop.reason, StopReason::ChangeFailed { to: Some("Bravo".into()) });
    assert_eq!(stop.channel.name, "Alpha");
    // Not left on a stream that no longer plays.
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
    assert!(s.tuning.sessions_of(SAM.profile).is_empty());
}

/// The device was sent no message of `kind` since what was read of it.
fn never_sent(sent: &mut Sent, kind: &str) {
    while let Ok((_, payload)) = sent.try_recv() {
        assert_ne!(payload["type"], kind);
    }
}

/// A cast that Stop ended before it played.
fn was_stopped(got: &Result<crate::ChannelStarted, ChannelError>) {
    assert!(matches!(got, Err(ChannelError::Cast(CastError::Stopped))), "{got:?}");
}

/// A cast that a later one on its device took the place of.
fn was_overtaken(got: &Result<crate::ChannelStarted, ChannelError>) {
    assert!(matches!(got, Err(ChannelError::Cast(CastError::Superseded))), "{got:?}");
}

#[tokio::test]
async fn stop_while_the_device_starts_a_channel_gives_the_cast_up_and_closes_its_player() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    knobs.silent.store(true, Ordering::SeqCst);
    let sam = sam();
    let (got, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
        next(&mut sent, "LOAD").await;
        s.stop(&sam, &tv).await.unwrap();
        // Pressed again before it has gone: the same.
        s.stop(&sam, &tv).await.unwrap();
    });
    was_stopped(&got);
    // The device has the stream: its player is closed.
    next(&mut sent, "STOP").await;
    s.nothing_left("Seven").await;
    assert!(told.try_recv().is_err(), "its caster stopped it");
    // Nothing is left to stop.
    assert!(matches!(s.stop(&sam, &tv).await, Err(TargetError::Said(Refusal::NotNow, _))));
    // The device casts again.
    knobs.silent.store(false, Ordering::SeqCst);
    s.cast(&sam, &tv, seven).await.unwrap();
}

#[tokio::test]
async fn a_channel_cast_stops_as_its_casters_account_goes_and_anothers_stays() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (theirs, mut sent, _say) = s.device().await;
    let (mine, mut sent_mine, _say_mine) = s.device().await;
    // Sam's account and profile, and none of Alex's.
    s.save_sam().await;
    let (home_changed, changes) = tokio::sync::watch::channel(());
    s.casting.follow_home(changes);
    s.cast(&sam(), &mine, seven).await.unwrap();
    s.cast(&alex(), &theirs, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    next(&mut sent_mine, "LOAD").await;
    home_changed.send_replace(());
    next(&mut sent, "STOP").await;
    s.casts_become(1).await;
    assert!(s.tuning.sessions_of(ALEX.profile).is_empty());
    // Both were looked at at once: Sam's was let be.
    assert_eq!(s.tuning.sessions_of(SAM.profile).len(), 1);
    never_sent(&mut sent_mine, "STOP");
    // Nothing of either holds the connection once Sam's stops too.
    s.stop(&sam(), &mine).await.unwrap();
    s.nothing_left("Seven").await;
}

#[tokio::test]
async fn stop_while_a_channel_is_tuned_gives_the_cast_up_and_the_device_never_hears_of_it() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say) = s.device().await;
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let sam = sam();
    let (got, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
        s.opens_become("Seven", 1).await;
        s.stop(&sam, &tv).await.unwrap();
        s.feeds.held.lock().unwrap().clear();
    });
    was_stopped(&got);
    s.nothing_left("Seven").await;
    assert!(sent.try_recv().is_err(), "the device was never asked");
}

#[tokio::test]
async fn stop_while_a_device_changes_channel_stops_it_and_doesnt_say_the_change_failed() {
    // On one connection, which the change takes; and with one to spare. The device's Stop, or the change given up by name.
    for (connections, id) in [(1, None), (2, None), (1, Some(Uuid::from_u128(1))), (2, Some(Uuid::from_u128(1)))] {
        let s = setup().await;
        s.provider("Antenna", &["Alpha", "Bravo"], connections).await;
        let alpha = s.channel("Alpha").await;
        let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
        let mut told = s.casting.channels_stopped();
        let sam = sam();
        s.cast(&sam, &tv, alpha).await.unwrap();
        next(&mut sent, "LOAD").await;
        knobs.silent.store(true, Ordering::SeqCst);
        let key = tv.key();
        let (got, ()) = tokio::join!(s.casting.step_channel(sam.clone(), &key, true, None, None, id), async {
            next(&mut sent, "LOAD").await;
            match id {
                Some(id) => s.casting.give_up_cast(sam.caster.profile, id),
                None => s.stop(&sam, &tv).await.unwrap(),
            }
        });
        was_stopped(&got);
        next(&mut sent, "STOP").await;
        s.nothing_left("Alpha").await;
        s.nothing_left("Bravo").await;
        assert!(told.try_recv().is_err(), "its caster stopped it");
    }
}

#[tokio::test]
async fn stop_while_the_channel_changed_to_is_tuned_stops_the_device() {
    for (connections, id) in [(1, None), (2, None), (1, Some(Uuid::from_u128(1))), (2, Some(Uuid::from_u128(1)))] {
        let s = setup().await;
        s.provider("Antenna", &["Alpha", "Bravo"], connections).await;
        let alpha = s.channel("Alpha").await;
        let (tv, mut sent, _say) = s.device().await;
        let mut told = s.casting.channels_stopped();
        let sam = sam();
        s.cast(&sam, &tv, alpha).await.unwrap();
        next(&mut sent, "LOAD").await;
        s.feeds.held.lock().unwrap().insert("Bravo".into());
        let key = tv.key();
        let (got, ()) = tokio::join!(s.casting.step_channel(sam.clone(), &key, true, None, None, id), async {
            s.opens_become("Bravo", 1).await;
            match id {
                Some(id) => s.casting.give_up_cast(sam.caster.profile, id),
                None => s.stop(&sam, &tv).await.unwrap(),
            }
            next(&mut sent, "STOP").await;
            s.feeds.held.lock().unwrap().clear();
        });
        was_stopped(&got);
        s.nothing_left("Alpha").await;
        s.nothing_left("Bravo").await;
        never_sent(&mut sent, "LOAD");
        assert!(told.try_recv().is_err(), "its caster stopped it");
    }
}

#[tokio::test]
async fn stop_never_gives_up_a_cast_another_profile_is_starting() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, _sent, _say) = s.device().await;
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let alex = alex();
    let (got, ()) = tokio::join!(s.cast(&alex, &tv, seven), async {
        s.opens_become("Seven", 1).await;
        let refused = s.stop(&sam(), &tv).await;
        assert!(matches!(refused, Err(TargetError::Said(Refusal::NotNow, _))), "{refused:?}");
        s.feeds.held.lock().unwrap().clear();
    });
    assert_eq!(got.unwrap().channel.name, "Seven");
}

#[tokio::test]
async fn stop_of_a_cast_starting_leaves_what_another_profile_plays_on_the_device() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say) = s.device().await;
    let theirs = s.cast(&alex(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    s.feeds.held.lock().unwrap().insert("Nine".into());
    let sam = sam();
    let (got, ()) = tokio::join!(s.cast(&sam, &tv, nine), async {
        s.opens_become("Nine", 1).await;
        s.stop(&sam, &tv).await.unwrap();
        // Pressed again, its feed still silent: not a Stop of theirs.
        s.stop(&sam, &tv).await.unwrap();
        s.feeds.held.lock().unwrap().clear();
    });
    was_stopped(&got);
    s.opens_become("Nine", 0).await;
    assert!(s.tuning.sessions_of(SAM.profile).is_empty());
    assert_eq!(s.casting.channel_on(&tv.key(), ALEX.profile).map(|(session, _)| session), Some(theirs.session));
    assert!(s.tuning.state_of(ALEX.profile, theirs.session).is_ok());
    never_sent(&mut sent, "STOP");
}

#[tokio::test]
async fn stop_of_what_plays_leaves_the_device_to_another_profiles_cast_loading_there() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let sam = sam();
    s.cast(&sam, &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.silent.store(true, Ordering::SeqCst);
    let theirs = alex();
    let stopped = async {
        next(&mut sent, "LOAD").await;
        s.stop(&sam, &tv).await.unwrap();
        s.casts_become(0).await;
    };
    tokio::select! {
        _ = s.cast(&theirs, &tv, nine) => panic!("the device never answers"),
        () = stopped => {}
    }
    never_closed(&mut sent);
}

#[tokio::test]
async fn a_channel_stopped_while_its_feed_never_comes_was_stopped_not_off_air() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, _sent, _say) = s.device().await;
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let sam = sam();
    let (got, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
        s.opens_become("Seven", 1).await;
        s.stop(&sam, &tv).await.unwrap();
        // It ends, having sent nothing.
        s.feeds.failing.lock().unwrap().insert("Seven".into(), true);
        s.feeds.held.lock().unwrap().clear();
    });
    was_stopped(&got);
    s.nothing_left("Seven").await;
}

#[tokio::test]
async fn stop_of_a_channel_gives_up_a_film_of_its_casters_starting_there_and_no_one_elses() {
    // The device menu's Stop; and its remote's without a connection, which
    // ends the live session.
    for (caster, menu) in [(SAM, true), (SAM, false), (ALEX, true), (ALEX, false)] {
        let s = setup().await;
        s.provider("Antenna", &["Seven"], 1).await;
        let seven = s.channel("Seven").await;
        let (tv, mut sent, _say) = s.device().await;
        let sam = sam();
        let started = s.cast(&sam, &tv, seven).await.unwrap();
        next(&mut sent, "LOAD").await;
        let film = Noted::title(&s.casting, &tv.key(), caster.profile, None);
        s.casting.state().pending.insert(tv.key(), (u64::MAX, film.given_up.child_token()));
        if menu {
            s.stop(&sam, &tv).await.unwrap();
        } else {
            s.tuning.leave(SAM.profile, started.session, true).unwrap();
        }
        s.casts_become(0).await;
        if caster == SAM {
            closed(&mut sent).await;
        } else {
            never_closed(&mut sent);
        }
        assert_eq!(film.given_up.is_cancelled(), caster == SAM);
    }
}

/// `channel` moving from one device to another, as `who`.
fn moving(channel: Uuid, from: &Found, to: &Found) -> ChannelCast {
    ChannelCast { id: None, device: to.key(), channel, take_over: None, replaces: None, moves_from: vec![from.key()] }
}

#[tokio::test]
async fn a_channel_moving_to_another_device_stops_at_the_first_once_it_plays_at_the_second() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (kitchen, mut kitchen_sent, _k) = s.device().await;
    let (den, mut den_sent, _d, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    let first = s.cast(&sam(), &kitchen, seven).await.unwrap();
    next(&mut kitchen_sent, "LOAD").await;

    // Refused there, it plays on at the first.
    knobs.refuse.store(1, Ordering::SeqCst);
    assert!(s.casting.cast_channel(sam(), moving(seven, &kitchen, &den)).await.is_err());
    assert_eq!(s.tuning.sessions_of(SAM.profile), [first.session]);
    never_sent(&mut kitchen_sent, "STOP");
    closed(&mut den_sent).await;

    let second = s.casting.cast_channel(sam(), moving(seven, &kitchen, &den)).await.unwrap();
    closed(&mut kitchen_sent).await;
    s.casts_become(1).await;
    assert_eq!(s.tuning.sessions_of(SAM.profile), [second.session]);
    never_closed(&mut den_sent);
    assert!(told.try_recv().is_err(), "its caster moved it");
}

#[tokio::test]
async fn stop_while_a_channel_moves_stops_it_at_the_first_device_too() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (kitchen, mut kitchen_sent, _k) = s.device().await;
    let (den, mut den_sent, _d, knobs) = s.device_and_knobs().await;
    let sam = sam();
    s.cast(&sam, &kitchen, seven).await.unwrap();
    next(&mut kitchen_sent, "LOAD").await;
    knobs.silent.store(true, Ordering::SeqCst);
    let (got, ()) = tokio::join!(s.casting.cast_channel(sam.clone(), moving(seven, &kitchen, &den)), async {
        next(&mut den_sent, "LOAD").await;
        s.stop(&sam, &den).await.unwrap();
    });
    was_stopped(&got);
    closed(&mut kitchen_sent).await;
    closed(&mut den_sent).await;
    s.nothing_left("Seven").await;
}

#[tokio::test]
async fn a_channel_moved_back_before_it_has_moved_plays_on_and_the_second_device_is_given_up() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (kitchen, mut kitchen_sent, _k) = s.device().await;
    let (den, mut den_sent, _d, knobs) = s.device_and_knobs().await;
    let sam = sam();
    let first = s.cast(&sam, &kitchen, seven).await.unwrap();
    next(&mut kitchen_sent, "LOAD").await;
    knobs.silent.store(true, Ordering::SeqCst);
    let (got, back) = tokio::join!(s.casting.cast_channel(sam.clone(), moving(seven, &kitchen, &den)), async {
        next(&mut den_sent, "LOAD").await;
        s.casting.cast_channel(sam.clone(), moving(seven, &den, &kitchen)).await
    });
    was_stopped(&got);
    assert_eq!(back.unwrap().session, first.session, "it played on");
    closed(&mut den_sent).await;
    s.casts_become(1).await;
    never_sent(&mut kitchen_sent, "LOAD");

    // Moved, it's cast again, and the second device stops.
    knobs.silent.store(false, Ordering::SeqCst);
    s.casting.cast_channel(sam.clone(), moving(seven, &kitchen, &den)).await.unwrap();
    s.casting.cast_channel(sam.clone(), moving(seven, &den, &kitchen)).await.unwrap();
    next(&mut kitchen_sent, "LOAD").await;
    closed(&mut den_sent).await;
    s.casts_become(1).await;
    assert!(s.casting.channel_on(&kitchen.key(), SAM.profile).is_some());
}

#[tokio::test]
async fn a_channel_moved_back_keeps_its_device_from_one_asked_for_there_before() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (kitchen, _kitchen_sent, _k) = s.device().await;
    let (den, mut den_sent, _d, knobs) = s.device_and_knobs().await;
    let sam = sam();
    let plays = s.cast(&sam, &kitchen, seven).await.unwrap().session;
    s.feeds.held.lock().unwrap().insert("Nine".into());
    knobs.silent.store(true, Ordering::SeqCst);
    let (before, moved, back) = tokio::join!(
        s.cast(&sam, &kitchen, nine),
        async {
            s.opens_become("Nine", 1).await;
            s.casting.cast_channel(sam.clone(), moving(seven, &kitchen, &den)).await
        },
        async {
            next(&mut den_sent, "LOAD").await;
            let back = s.casting.cast_channel(sam.clone(), moving(seven, &den, &kitchen)).await;
            s.feeds.held.lock().unwrap().clear();
            back
        }
    );
    was_overtaken(&before);
    was_stopped(&moved);
    assert_eq!(back.unwrap().session, plays);
    assert_eq!(s.casting.channel_on(&kitchen.key(), SAM.profile).map(|(on, _)| on), Some(plays));
}

#[tokio::test]
async fn at_the_streams_limit_another_channel_takes_the_place_of_one_still_starting_on_the_device() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    s.rules.0.lock().unwrap().insert(ALEX.profile, LiveLimit { streams: 1, ..LiveLimit::none() });
    knobs.silent.store(true, Ordering::SeqCst);
    let alex = alex();
    let (first, second) = tokio::join!(s.cast(&alex, &tv, seven), async {
        next(&mut sent, "LOAD").await;
        knobs.silent.store(false, Ordering::SeqCst);
        s.cast(&alex, &tv, nine).await
    });
    was_overtaken(&first);
    assert_eq!(s.tuning.sessions_of(ALEX.profile), [second.unwrap().session]);
}

#[tokio::test]
async fn a_remote_ending_its_channels_session_gives_up_no_channel_chosen_there_since() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let sam = sam();
    let first = s.cast(&sam, &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.opening.send_replace(true);
    let (second, ()) = tokio::join!(s.cast(&sam, &tv, nine), async {
        next(&mut sent, "LAUNCH").await;
        s.tuning.leave(SAM.profile, first.session, true).unwrap();
        s.casts_become(0).await;
        knobs.opening.send_replace(false);
    });
    assert_eq!(s.tuning.sessions_of(SAM.profile), [second.unwrap().session]);
}

#[tokio::test]
async fn at_the_streams_limit_a_channel_still_starting_at_one_device_moves_to_another() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (kitchen, mut kitchen_sent, _k, knobs) = s.device_and_knobs().await;
    let (den, mut den_sent, _d) = s.device().await;
    s.rules.0.lock().unwrap().insert(ALEX.profile, LiveLimit { streams: 1, ..LiveLimit::none() });
    knobs.silent.store(true, Ordering::SeqCst);
    let alex = alex();
    let (first, moved) = tokio::join!(s.cast(&alex, &kitchen, seven), async {
        next(&mut kitchen_sent, "LOAD").await;
        s.casting.cast_channel(alex.clone(), moving(seven, &kitchen, &den)).await
    });
    was_stopped(&first);
    let moved = moved.unwrap();
    closed(&mut kitchen_sent).await;
    assert_eq!(s.tuning.sessions_of(ALEX.profile), [moved.session]);
    never_closed(&mut den_sent);
}

#[tokio::test]
async fn a_move_at_the_streams_limit_stops_the_device_it_moves_from_and_no_other() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (kitchen, mut kitchen_sent, _k) = s.device().await;
    let (den, mut den_sent, _d) = s.device().await;
    let (attic, mut attic_sent, _a) = s.device().await;
    s.rules.0.lock().unwrap().insert(ALEX.profile, LiveLimit { streams: 2, ..LiveLimit::none() });
    s.cast(&alex(), &kitchen, seven).await.unwrap();
    s.cast(&alex(), &den, seven).await.unwrap();
    next(&mut den_sent, "LOAD").await;
    s.casting.cast_channel(alex(), moving(seven, &den, &attic)).await.unwrap();
    next(&mut attic_sent, "LOAD").await;
    closed(&mut den_sent).await;
    s.casts_become(2).await;
    never_closed(&mut kitchen_sent);
    never_closed(&mut attic_sent);
}

#[tokio::test]
async fn casting_turned_off_as_googles_player_opens_closes_it_once_it_has() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    knobs.running.store(false, Ordering::SeqCst);
    knobs.opening.send_replace(true);
    let sam = sam();
    let (got, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
        next(&mut sent, "LAUNCH").await;
        s.casting.set_casting(false).await.unwrap();
        knobs.opening.send_replace(false);
        closed(&mut sent).await;
    });
    assert!(matches!(got, Err(ChannelError::Cast(CastError::Failed("casting.failed.turnedOff")))), "{got:?}");
    s.nothing_left("Seven").await;
}

#[tokio::test]
async fn a_move_gives_up_what_was_starting_at_the_first_device_but_nothing_asked_there_since() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (kitchen, mut kitchen_sent, _k, kitchen_knobs) = s.device_and_knobs().await;
    let (den, mut den_sent, _d) = s.device().await;
    let sam = sam();
    kitchen_knobs.silent.store(true, Ordering::SeqCst);
    let (first, moved) = tokio::join!(s.cast(&sam, &kitchen, seven), async {
        next(&mut kitchen_sent, "LOAD").await;
        s.casting.cast_channel(sam.clone(), moving(seven, &kitchen, &den)).await
    });
    was_stopped(&first);
    moved.unwrap();
    closed(&mut kitchen_sent).await;
    next(&mut den_sent, "LOAD").await;

    // Back again, and another channel sent to the den while it moves.
    kitchen_knobs.silent.store(false, Ordering::SeqCst);
    kitchen_knobs.opening.send_replace(true);
    let (moved, after) = tokio::join!(s.casting.cast_channel(sam.clone(), moving(seven, &den, &kitchen)), async {
        next(&mut kitchen_sent, "LAUNCH").await;
        let after = s.cast(&sam, &den, nine).await;
        kitchen_knobs.opening.send_replace(false);
        after
    });
    moved.unwrap();
    let on_den = s.casting.channel_on(&den.key(), SAM.profile).map(|(session, _)| session);
    assert_eq!(on_den, Some(after.unwrap().session));
    never_closed(&mut den_sent);
}

#[tokio::test]
async fn stop_as_googles_player_opens_closes_it_once_it_has() {
    // Before the device has opened it, and as it has.
    for opened_first in [false, true] {
        let s = setup().await;
        s.provider("Antenna", &["Seven"], 1).await;
        let seven = s.channel("Seven").await;
        let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
        knobs.running.store(false, Ordering::SeqCst);
        knobs.opening.send_replace(true);
        let sam = sam();
        let (got, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
            next(&mut sent, "LAUNCH").await;
            s.stop(&sam, &tv).await.unwrap();
            if !opened_first {
                // The server looks for the player before it's there.
                next(&mut sent, "GET_STATUS").await;
            }
            knobs.opening.send_replace(false);
            closed(&mut sent).await;
        });
        was_stopped(&got);
        s.nothing_left("Seven").await;
        never_sent(&mut sent, "LOAD");
    }
}

#[tokio::test]
async fn stop_as_the_player_is_joined_leaves_what_it_plays() {
    let s = setup().await;
    s.provider("Antenna", &["Seven"], 1).await;
    let seven = s.channel("Seven").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    // Another sender's, or an older cast's: the launch joins it.
    knobs.loaded.store(true, Ordering::SeqCst);
    knobs.opening.send_replace(true);
    let sam = sam();
    let (got, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
        next(&mut sent, "LAUNCH").await;
        s.stop(&sam, &tv).await.unwrap();
    });
    was_stopped(&got);
    s.nothing_left("Seven").await;
    left_open(&mut sent).await;
}

/// Nothing more is said of a stop, once the device was left or closed.
async fn told_nothing_more(told: &mut tokio::sync::broadcast::Receiver<crate::ChannelStopped>) {
    assert!(tokio::time::timeout(Duration::from_millis(600), told.recv()).await.is_err());
}

#[tokio::test]
async fn a_device_that_dropped_its_channel_for_one_it_refuses_is_closed_and_its_caster_told_once() {
    let s = setup().await;
    // A connection to spare: the old channel's viewer never had to end.
    s.provider("Antenna", &["Alpha", "Bravo"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    let first = s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;

    knobs.drops.store(true, Ordering::SeqCst);
    knobs.refuse.store(1, Ordering::SeqCst);
    assert!(s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await.is_err());
    closed(&mut sent).await;
    let stop = stopped(&mut told).await;
    assert_eq!((stop.session, stop.channel.name.as_str()), (first.session, "Alpha"));
    assert_eq!(stop.reason, StopReason::ChangeFailed { to: Some("Bravo".into()) });
    s.nothing_left("Alpha").await;
    told_nothing_more(&mut told).await;
}

#[tokio::test]
async fn a_device_that_keeps_its_channel_as_it_refuses_another_plays_it_on() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    let first = s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;

    knobs.refuse.store(1, Ordering::SeqCst);
    assert!(s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await.is_err());
    left_open(&mut sent).await;
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(session, _)| session), Some(first.session));
    told_nothing_more(&mut told).await;
}

#[tokio::test]
async fn a_channel_that_played_on_past_a_refusal_was_lost_when_it_later_stops() {
    // One heard at once may be from before the device let its channel go.
    let dropped = StopReason::ChangeFailed { to: Some("Bravo".into()) };
    for (later, reason) in [(5, StopReason::Lost), (0, dropped)] {
        let s = setup().await;
        s.provider("Antenna", &["Alpha", "Bravo"], 2).await;
        let alpha = s.channel("Alpha").await;
        let (tv, mut sent, say, knobs) = s.device_and_knobs().await;
        let mut told = s.casting.channels_stopped();
        s.cast(&sam(), &tv, alpha).await.unwrap();
        next(&mut sent, "LOAD").await;
        knobs.refuse.store(1, Ordering::SeqCst);
        let got = s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await;
        assert!(matches!(&got, Err(ChannelError::DidntPlay { channel, .. }) if channel.name == "Bravo"), "{got:?}");
        left_open(&mut sent).await;
        s.clock.advance(Duration::from_secs(later));
        say.send(status(&json!(0), "PLAYING", 0.0)).unwrap();
        say.send(status(&json!(0), "IDLE", 0.0)).unwrap();
        assert_eq!(stopped(&mut told).await.reason, reason, "{later} seconds on");
    }
}

#[tokio::test]
async fn a_step_onto_a_channel_off_air_says_whether_the_devices_own_had_to_stop_for_it() {
    for (connections, stops) in [(1, true), (2, false)] {
        let s = setup().await;
        s.provider("Antenna", &["Alpha", "Bravo"], connections).await;
        s.feeds.failing.lock().unwrap().insert("Bravo".into(), true);
        let alpha = s.channel("Alpha").await;
        let (tv, _sent, _say) = s.device().await;
        let mut told = s.casting.channels_stopped();
        let first = s.cast(&sam(), &tv, alpha).await.unwrap();
        let got = s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await;
        assert!(matches!(&got, Err(ChannelError::OffAir { stopped, .. }) if *stopped == stops), "{got:?}");
        if stops {
            assert_eq!(stopped(&mut told).await.session, first.session);
        } else {
            assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(on, _)| on), Some(first.session));
        }
    }
}

#[tokio::test]
async fn a_device_stuck_on_the_channel_it_dropped_another_for_is_closed() {
    let s = setup_within(Duration::from_secs(4)).await;
    s.provider("Antenna", &["Alpha", "Bravo"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.drops.store(true, Ordering::SeqCst);
    knobs.silent.store(true, Ordering::SeqCst);
    assert!(s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await.is_err());
    closed(&mut sent).await;
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: Some("Bravo".into()) });
}

#[tokio::test]
async fn a_film_the_device_refuses_over_a_channel_closes_its_player_or_leaves_the_channel_playing() {
    for drops in [true, false] {
        let (film, s, seven) = setup_with_a_film().await;
        let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
        let mut told = s.casting.channels_stopped();
        let started = s.cast(&sam(), &tv, seven).await.unwrap();
        next(&mut sent, "LOAD").await;
        knobs.drops.store(drops, Ordering::SeqCst);
        // In each stream it could be sent.
        knobs.refuse.store(2, Ordering::SeqCst);
        assert!(matches!(s.casting.cast(SAM, film.cast(&tv)).await, Err(CastError::Failed(_))));
        if drops {
            closed(&mut sent).await;
            let stop = stopped(&mut told).await;
            assert_eq!(stop.session, started.session);
            assert_eq!(stop.reason, StopReason::ChangeFailed { to: Some("Heat".into()) });
            s.casts_become(0).await;
            s.opens_become("Seven", 0).await;
        } else {
            left_open(&mut sent).await;
            assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(on, _)| on), Some(started.session));
        }
        told_nothing_more(&mut told).await;
    }
}

#[tokio::test]
async fn a_film_whose_second_stream_never_reached_the_device_is_still_what_the_channel_went_for() {
    let (film, s, seven) = setup_with_a_film().await;
    // One sent a stream of its own first, then the basic one.
    let (tv, mut sent, _say, knobs) = s.device_of("Chromecast Ultra").await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    // The film's first stream takes the channel's place and is refused; the
    // device is lost as it's asked for the player to play the second in.
    knobs.drops.store(true, Ordering::SeqCst);
    knobs.refuse.store(1, Ordering::SeqCst);
    knobs.hangs_up.store(true, Ordering::SeqCst);
    assert!(matches!(s.casting.cast(SAM, film.cast(&tv)).await, Err(CastError::Failed(_))));
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: Some("Heat".into()) });
    closed(&mut sent).await;
    told_nothing_more(&mut told).await;
}

#[tokio::test]
async fn a_channel_the_device_refuses_over_a_film_closes_its_player_or_leaves_the_film_playing() {
    for drops in [true, false] {
        let (film, s, seven) = setup_with_a_film().await;
        let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
        let started = s.casting.cast(SAM, film.cast(&tv)).await.unwrap();
        next(&mut sent, "LOAD").await;
        knobs.drops.store(drops, Ordering::SeqCst);
        knobs.refuse.store(1, Ordering::SeqCst);
        assert!(s.cast(&sam(), &tv, seven).await.is_err());
        if drops {
            closed(&mut sent).await;
            s.casts_become(0).await;
            assert!(film.playback.live().is_empty());
        } else {
            left_open(&mut sent).await;
            assert_eq!(s.casting.sessions(SAM.account)[0].session, started.session);
        }
        s.opens_become("Seven", 0).await;
    }
}

#[tokio::test]
async fn what_took_a_channels_place_and_didnt_play_is_named_only_to_who_may_see_it() {
    let s = setup().await;
    s.provider("Antenna", &["Seven", "Nine"], 2).await;
    let (seven, nine) = (s.channel("Seven").await, s.channel("Nine").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, seven).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.drops.store(true, Ordering::SeqCst);
    knobs.refuse.store(1, Ordering::SeqCst);
    assert!(s.cast(&alex(), &tv, nine).await.is_err());
    closed(&mut sent).await;
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: None });
}

#[tokio::test]
async fn a_step_from_a_channel_off_air_goes_on_past_it_whatever_the_device_plays() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    for off in ["Bravo", "Charlie"] {
        s.feeds.failing.lock().unwrap().insert(off.into(), true);
    }
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, _sent, _say) = s.device().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    let off_air = |got: Result<crate::ChannelStarted, ChannelError>| match got {
        Err(ChannelError::OffAir { channel, stopped: false }) => channel,
        got => panic!("it's off air: {got:?}"),
    };
    let step = async |from| s.casting.step_channel(sam(), &tv.key(), true, from, None, None).await;
    assert_eq!(off_air(step(None).await).id, bravo);
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(_, c)| c.id), Some(alpha), "it stays on its own");
    // Each press goes one on, off air too.
    let charlie = off_air(step(Some(bravo)).await);
    assert_eq!(charlie.name, "Charlie");
    assert_eq!(step(Some(charlie.id)).await.unwrap().channel.name, "Delta");

    // Round to the one it plays, which plays on.
    let plays = s.casting.channel_on(&tv.key(), SAM.profile).unwrap().0;
    let before = s.channel("Charlie").await;
    let round = step(Some(before)).await.unwrap();
    assert_eq!((round.session, round.channel.name.as_str()), (plays, "Delta"));

    // With nothing playing there too, round at the end.
    s.stop(&sam(), &tv).await.unwrap();
    s.casts_become(0).await;
    let delta = s.channel("Delta").await;
    assert!(matches!(step(None).await, Err(ChannelError::Cast(CastError::NotFound))));
    assert_eq!(step(Some(delta)).await.unwrap().channel.id, alpha);
}

#[tokio::test]
async fn a_change_of_channel_takes_the_connection_of_one_still_starting_on_the_device() {
    // The earlier one is still tuned, or the device is loading it.
    for loading in [false, true] {
        let s = setup().await;
        s.provider("Antenna", &["Alpha", "Bravo", "Charlie"], 1).await;
        let (alpha, charlie) = (s.channel("Alpha").await, s.channel("Charlie").await);
        let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
        let mut told = s.casting.channels_stopped();
        s.cast(&sam(), &tv, alpha).await.unwrap();
        next(&mut sent, "LOAD").await;
        if loading {
            knobs.silent.store(true, Ordering::SeqCst);
        } else {
            s.feeds.held.lock().unwrap().insert("Bravo".into());
        }
        let key = tv.key();
        let (first, second) = tokio::join!(s.casting.step_channel(sam(), &key, true, None, None, None), async {
            if loading {
                next(&mut sent, "LOAD").await;
                knobs.silent.store(false, Ordering::SeqCst);
            } else {
                s.opens_become("Bravo", 1).await;
            }
            s.cast(&sam(), &tv, charlie).await
        });
        assert_eq!(second.unwrap().channel.name, "Charlie");
        was_overtaken(&first);
        s.opens_become("Bravo", 0).await;
        s.casts_become(1).await;
        assert_eq!(s.casting.channel_on(&key, SAM.profile).map(|(_, c)| c.id), Some(charlie));
        assert_eq!(s.tuning.tuners(), 1);
        told_nothing_more(&mut told).await;
    }
}

#[tokio::test]
async fn a_change_given_up_holds_no_connection_against_the_next_on_its_device() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, _sent, _say) = s.device().await;
    s.feeds.held.lock().unwrap().insert("Alpha".into());
    let sam = sam();
    let (first, second) = tokio::join!(s.cast(&sam, &tv, alpha), async {
        s.opens_become("Alpha", 1).await;
        s.stop(&sam, &tv).await.unwrap();
        // Its feed still sends nothing.
        s.cast(&sam, &tv, bravo).await
    });
    assert_eq!(second.unwrap().channel.name, "Bravo");
    was_stopped(&first);
    s.opens_become("Alpha", 0).await;
}

#[tokio::test]
async fn a_change_takes_no_connection_of_another_device_or_profile_starting_there() {
    // Sam's own cast on another device; and Alex's, on the same one.
    for (who, elsewhere) in [(sam(), true), (alex(), false)] {
        let s = setup().await;
        s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
        let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
        let (tv, _sent, _say) = s.device().await;
        let (other, _sent, _say) = s.device().await;
        s.feeds.held.lock().unwrap().insert("Alpha".into());
        let on = if elsewhere { &other } else { &tv };
        let (first, second) = tokio::join!(s.cast(&who, on, alpha), async {
            s.opens_become("Alpha", 1).await;
            let got = s.cast(&sam(), &tv, bravo).await;
            s.feeds.held.lock().unwrap().clear();
            got
        });
        let Err(ChannelError::NoConnectionFree { busy, .. }) = second else { panic!("it's in use: {second:?}") };
        assert!(busy[0].viewers[0].starting);
        assert_eq!(first.unwrap().channel.name, "Alpha");
    }
}

#[tokio::test]
async fn a_change_the_device_refuses_after_another_still_starting_leaves_its_channel_playing() {
    let s = setup().await;
    // Its channel's connection, and one for the changes.
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie"], 2).await;
    let (alpha, charlie) = (s.channel("Alpha").await, s.channel("Charlie").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    let plays = s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.silent.store(true, Ordering::SeqCst);
    let key = tv.key();
    let (first, second) = tokio::join!(s.casting.step_channel(sam(), &key, true, None, None, None), async {
        next(&mut sent, "LOAD").await;
        knobs.silent.store(false, Ordering::SeqCst);
        knobs.refuse.store(1, Ordering::SeqCst);
        s.cast(&sam(), &tv, charlie).await
    });
    was_overtaken(&first);
    assert!(matches!(&second, Err(ChannelError::DidntPlay { channel, .. }) if channel.name == "Charlie"), "{second:?}");
    assert_eq!(s.casting.channel_on(&key, SAM.profile).map(|(session, _)| session), Some(plays.session));
    assert_eq!(s.tuning.sessions_of(SAM.profile), [plays.session]);
    told_nothing_more(&mut told).await;
}

#[tokio::test]
async fn a_channel_that_played_as_a_later_change_was_asked_for_is_stopped_only_if_that_fails() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    let plays = s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;
    // Asked for before Alpha played, as far as it knows; its viewer then takes Alpha's connection.
    let later = Noted::channel(&s.casting, &tv.key(), SAM.profile, None, Vec::new());
    s.watch_as(&sam(), crate::menu::target_id(&tv.key()), bravo, None).await.unwrap();
    assert_eq!(s.tuning.ended_why(plays.session), Some(EndReason::Replaced));
    told_nothing_more(&mut told).await;
    never_sent(&mut sent, "STOP");
    // It didn't play.
    drop(later);
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: None });
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
}

#[tokio::test]
async fn a_change_that_gave_way_leaves_the_player_open_for_the_later_one_still_tuned() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie"], 1).await;
    let (alpha, charlie) = (s.channel("Alpha").await, s.channel("Charlie").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;
    // As most do, the device drops Alpha for a stream it's sent.
    knobs.drops.store(true, Ordering::SeqCst);
    knobs.silent.store(true, Ordering::SeqCst);
    s.feeds.held.lock().unwrap().insert("Charlie".into());
    let (sam, key) = (sam(), tv.key());
    let (sent_since, second) = tokio::join!(
        async {
            was_overtaken(&s.casting.step_channel(sam.clone(), &key, true, None, None, None).await);
            // Bravo's stream was sent; Charlie's feed sends nothing yet.
            let closes = tokio::time::timeout(Duration::from_millis(600), closed(&mut sent)).await;
            knobs.silent.store(false, Ordering::SeqCst);
            s.feeds.held.lock().unwrap().clear();
            assert!(closes.is_err(), "its player was closed");
            sent
        },
        async {
            s.opens_become("Bravo", 1).await;
            while !knobs.loading.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            s.cast(&sam, &tv, charlie).await
        }
    );
    assert_eq!(second.unwrap().channel.name, "Charlie");
    never_closed(&mut { sent_since });
}

#[tokio::test]
async fn a_channel_replaced_by_a_change_thats_over_already_is_stopped_and_its_caster_told() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, mut sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, alpha).await.unwrap();
    s.watch_as(&sam(), crate::menu::target_id(&tv.key()), bravo, None).await.unwrap();
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: None });
    next(&mut sent, "STOP").await;
    s.casts_become(0).await;
}

#[tokio::test]
async fn a_channel_dropped_for_a_change_is_told_so_however_long_the_later_one_takes_to_fail() {
    let s = setup().await;
    // Its channel's connection, and one for the changes.
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie"], 2).await;
    let (alpha, charlie) = (s.channel("Alpha").await, s.channel("Charlie").await);
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, alpha).await.unwrap();
    next(&mut sent, "LOAD").await;
    knobs.drops.store(true, Ordering::SeqCst);
    knobs.silent.store(true, Ordering::SeqCst);
    s.feeds.held.lock().unwrap().insert("Charlie".into());
    let (sam, key) = (sam(), tv.key());
    let (_, second) = tokio::join!(
        async {
            was_overtaken(&s.casting.step_channel(sam.clone(), &key, true, None, None, None).await);
            s.opens_become("Charlie", 1).await;
            s.clock.advance(Duration::from_secs(15));
            s.feeds.failing.lock().unwrap().insert("Charlie".into(), true);
            s.feeds.held.lock().unwrap().clear();
        },
        async {
            next(&mut sent, "LOAD").await;
            // Alpha hears the interruption on a separate connection. Wait for
            // it before starting Charlie's first-byte timeout.
            tokio::time::timeout(Duration::from_secs(5), s.casting.inner.channel_media_ended.notified())
                .await
                .expect("Alpha's follower heard the interruption");
            s.cast(&sam, &tv, charlie).await
        }
    );
    assert!(matches!(&second, Err(ChannelError::OffAir { .. })), "{second:?}");
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: Some("Bravo".into()) });
}

#[tokio::test]
async fn a_change_marked_after_a_later_one_is_over_is_the_one_named() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, _sent, _say) = s.device().await;
    let mut told = s.casting.channels_stopped();
    s.cast(&sam(), &tv, alpha).await.unwrap();
    drop(Changing::mark(&s.casting, &tv.key(), SAM.profile, "Charlie", 9));
    let earlier = Changing::mark(&s.casting, &tv.key(), SAM.profile, "Bravo", 8);
    s.watch_as(&sam(), crate::menu::target_id(&tv.key()), bravo, None).await.unwrap();
    drop(earlier);
    assert_eq!(stopped(&mut told).await.reason, StopReason::ChangeFailed { to: Some("Bravo".into()) });
}

#[tokio::test]
async fn a_step_round_to_a_channel_whose_viewer_has_ended_doesnt_say_it_plays_on() {
    let s = setup().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 1).await;
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, _sent, _say) = s.device().await;
    let plays = s.cast(&sam(), &tv, alpha).await.unwrap();
    let step = Noted::channel(&s.casting, &tv.key(), SAM.profile, None, Vec::new());
    let stays = || s.casting.stays_on(&tv.key(), SAM.profile, alpha, &step).map(|(session, _)| session);
    assert_eq!(stays(), Some(plays.session));
    s.watch_as(&sam(), crate::menu::target_id(&tv.key()), bravo, None).await.unwrap();
    assert_eq!(stays(), None);
}

/// The channel Sam's cast plays on the device.
fn on_air(s: &Setup, tv: &Found) -> String {
    s.casting.channel_on(&tv.key(), SAM.profile).unwrap().1.name
}

/// Channel up or down on `tv`, from a remote that only sends commands. A
/// second on, as a device takes only so many casts in one.
async fn presses(s: &Setup, tv: &Found, command: Command) -> Result<(), TargetError> {
    s.clock.advance(Duration::from_secs(1));
    super::sends(&s.casting, tv, SAM, command).await
}

#[tokio::test]
async fn a_remote_that_only_sends_commands_goes_on_past_each_channel_the_device_refused() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say, knobs) = s.device_and_knobs().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    // One refused, one off air.
    knobs.refuse.store(1, Ordering::SeqCst);
    s.feeds.failing.lock().unwrap().insert("Charlie".into(), true);
    assert!(presses(&s, &tv, Command::Next).await.is_err());
    assert!(presses(&s, &tv, Command::Next).await.is_err());
    assert_eq!(on_air(&s, &tv), "Alpha");
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Delta");
    // It plays: down counts from it, off air as Charlie is.
    assert!(presses(&s, &tv, Command::Previous).await.is_err());
    presses(&s, &tv, Command::Previous).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Bravo");
}

#[tokio::test]
async fn the_other_way_and_a_channel_that_plays_count_from_what_plays_again() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    let (alpha, bravo) = (s.channel("Alpha").await, s.channel("Bravo").await);
    let (tv, _sent, _say, knobs) = s.device_and_knobs().await;
    let refused = async |command| {
        knobs.refuse.store(1, Ordering::SeqCst);
        assert!(presses(&s, &tv, command).await.is_err());
        assert_eq!(knobs.refuse.load(Ordering::SeqCst), 0);
    };

    // Down after a refused up: from Alpha, round to Delta. Refused too, up is from Alpha again.
    s.cast(&sam(), &tv, alpha).await.unwrap();
    refused(Command::Next).await;
    refused(Command::Previous).await;
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Bravo");

    // Cast anew, the same channel counts from itself.
    s.cast(&sam(), &tv, alpha).await.unwrap();
    refused(Command::Next).await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Bravo");

    // A remote that says where it counts from is heard, and what it had refused is remembered.
    s.cast(&sam(), &tv, alpha).await.unwrap();
    refused(Command::Next).await;
    knobs.refuse.store(1, Ordering::SeqCst);
    let step = async |from| s.casting.step_channel(sam(), &tv.key(), true, from, None, None).await;
    let got = step(None).await;
    assert!(matches!(&got, Err(ChannelError::DidntPlay { channel, .. }) if channel.id == bravo), "{got:?}");
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Charlie");
}

#[tokio::test]
async fn a_remote_that_only_sends_commands_comes_round_to_the_channel_playing() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo"], 2).await;
    s.feeds.failing.lock().unwrap().insert("Bravo".into(), true);
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say) = s.device().await;
    let plays = s.cast(&sam(), &tv, alpha).await.unwrap();
    assert!(presses(&s, &tv, Command::Next).await.is_err());
    // Past the one off air, it's Alpha, which plays on.
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(on, _)| on), Some(plays.session));
    // And then from Alpha: Bravo is tried again.
    s.feeds.failing.lock().unwrap().clear();
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Bravo");
}

#[tokio::test]
async fn a_step_over_after_a_later_one_says_nothing_of_where_the_next_goes_on_from() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say, knobs) = s.device_and_knobs().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    s.feeds.held.lock().unwrap().insert("Bravo".into());
    let ((), ()) = tokio::join!(
        async { assert!(presses(&s, &tv, Command::Next).await.is_err(), "it gave way to Delta") },
        async {
            s.opens_become("Bravo", 1).await;
            knobs.refuse.store(1, Ordering::SeqCst);
            // Said where it counts from, the one playing, not the one still tried.
            let got = s.casting.step_channel(sam(), &tv.key(), false, None, None, None).await;
            assert!(matches!(&got, Err(ChannelError::DidntPlay { channel, .. }) if channel.name == "Delta"), "{got:?}");
        }
    );
    presses(&s, &tv, Command::Previous).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Charlie");
}

#[tokio::test]
async fn a_step_refused_once_another_channel_plays_says_nothing_of_where_that_one_goes_on_from() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta", "Echo"], 3).await;
    let (alpha, delta) = (s.channel("Alpha").await, s.channel("Delta").await);
    let (tv, _sent, _say, knobs) = s.device_and_knobs().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    s.feeds.held.lock().unwrap().extend(["Bravo".into(), "Delta".into()]);
    let sam = sam();
    let (chosen, stepped, ()) = tokio::join!(
        s.cast(&sam, &tv, delta),
        async {
            s.opens_become("Delta", 1).await;
            s.casting.step_channel(sam.clone(), &tv.key(), true, None, None, None).await
        },
        async {
            s.opens_become("Bravo", 1).await;
            s.feeds.held.lock().unwrap().remove("Delta");
            while on_air(&s, &tv) != "Delta" {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            knobs.refuse.store(1, Ordering::SeqCst);
            s.feeds.held.lock().unwrap().clear();
        }
    );
    chosen.unwrap();
    assert!(matches!(&stepped, Err(ChannelError::DidntPlay { channel, .. }) if channel.name == "Bravo"), "{stepped:?}");
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Echo");
}

#[tokio::test]
async fn a_remote_that_only_sends_commands_counts_from_what_plays_once_the_refused_channel_is_hidden() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    let (bravo, charlie) = (s.channel("Bravo").await, s.channel("Charlie").await);
    let (tv, _sent, _say) = s.device().await;
    s.cast(&sam(), &tv, bravo).await.unwrap();
    s.feeds.failing.lock().unwrap().insert("Charlie".into(), true);
    assert!(presses(&s, &tv, Command::Next).await.is_err());
    s.live.change_channel(charlie, live::ChannelChange { hidden: Some(true), ..Default::default() }).await.unwrap();
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Delta");
}

#[tokio::test]
async fn a_remote_that_only_sends_commands_goes_on_past_a_channel_that_cant_be_converted() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say) = s.device().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    s.feeds.unmade.store(true, Ordering::SeqCst);
    let got = s.casting.step_channel(sam(), &tv.key(), true, None, None, None).await;
    assert!(matches!(&got, Err(ChannelError::NotMade { channel }) if channel.name == "Bravo"), "{got:?}");
    s.feeds.unmade.store(false, Ordering::SeqCst);
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Charlie");
}

/// Sam's film plays on `tv`, and nothing is left of the channel before it.
async fn only_the_film_plays(film: &super::Setup, s: &Setup, tv: &Found, plays: Uuid) {
    s.opens_become("Seven", 0).await;
    assert!(s.tuning.sessions_of(SAM.profile).is_empty());
    let playing = s.casting.sessions(SAM.account);
    assert_eq!(playing.iter().map(|p| (p.session, p.device.key())).collect::<Vec<_>>(), [(plays, tv.key())]);
    assert_eq!(film.playback.live().iter().map(|p| p.id).collect::<Vec<_>>(), [plays]);
    let state = s.casting.state();
    assert!(state.pending.is_empty() && state.starting.is_empty() && state.asked_for.is_empty());
}

#[tokio::test]
async fn a_film_cast_right_after_a_channel_still_tuned_plays_and_the_channel_gives_its_connection_up() {
    let (film, s, seven) = setup_with_a_film().await;
    let (tv, mut sent, _say) = s.device().await;
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let sam = sam();
    let (first, plays) = tokio::join!(s.cast(&sam, &tv, seven), async {
        s.opens_become("Seven", 1).await;
        let plays = s.casting.cast(SAM, film.cast(&tv)).await.unwrap().session;
        // At once: its feed still sends nothing.
        s.opens_become("Seven", 0).await;
        s.feeds.held.lock().unwrap().clear();
        plays
    });
    was_overtaken(&first);
    only_the_film_plays(&film, &s, &tv, plays).await;
    next(&mut sent, "LOAD").await;
    never_sent(&mut sent, "LOAD");
}

#[tokio::test]
async fn a_channel_tuned_as_a_later_film_still_starts_leaves_the_device_to_the_film() {
    let (film, s, seven) = setup_with_a_film().await;
    let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
    knobs.running.store(false, Ordering::SeqCst);
    knobs.opening.send_replace(true);
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let sam = sam();
    let mut film_there = async || {
        s.opens_become("Seven", 1).await;
        let (plays, ()) = tokio::join!(s.casting.cast(SAM, film.cast(&tv)), async {
            next(&mut sent, "LAUNCH").await;
            // The channel's feed sends, as the film waits for the player.
            s.feeds.held.lock().unwrap().clear();
            while s.casting.state().asked_for.len() > 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            knobs.opening.send_replace(false);
        });
        plays.unwrap().session
    };
    let (first, plays) = tokio::join!(s.cast(&sam, &tv, seven), film_there());
    was_overtaken(&first);
    only_the_film_plays(&film, &s, &tv, plays).await;
}

#[tokio::test]
async fn a_list_that_plays_the_devices_film_on_keeps_it_from_a_channel_still_tuned() {
    let (film, s, seven) = setup_with_a_film().await;
    let (tv, _sent, _say) = s.device().await;
    let plays = s.casting.cast(SAM, film.cast(&tv)).await.unwrap().session;
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let sam = sam();
    let (first, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
        s.opens_become("Seven", 1).await;
        let list = Command::Play {
            work: film.work,
            start_ms: Some(0),
            title: None,
            copy: None,
            audio: None,
            subtitles: None,
            queue_from: None,
            from: None,
            then: Some(vec![film.work]),
        };
        super::sends(&s.casting, &tv, SAM, list).await.unwrap();
        s.feeds.held.lock().unwrap().clear();
    });
    was_overtaken(&first);
    only_the_film_plays(&film, &s, &tv, plays).await;
}

#[tokio::test]
async fn a_film_asked_for_before_the_channel_that_plays_doesnt_take_its_place() {
    let (film, s, seven) = setup_with_a_film().await;
    let (tv, _sent, _say) = s.device().await;
    // The film's work and limits are still read.
    let asked = Noted::title(&s.casting, &tv.key(), SAM.profile, None);
    let plays = s.cast(&sam(), &tv, seven).await.unwrap();
    let got = s.casting.cast_noted(SAM, film.cast(&tv), asked).await;
    assert!(matches!(got, Err(CastError::Superseded)), "{got:?}");
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(session, _)| session), Some(plays.session));
}

#[tokio::test]
async fn at_the_streams_limit_a_film_and_a_channel_each_take_the_place_of_the_other_still_starting() {
    for channel_first in [true, false] {
        let (film, s, seven) = setup_with_a_film().await;
        film.streams_at_most(1).await;
        film.playback.set_other_streams(Arc::new(s.tuning.clone()));
        s.tuning.set_plays(Arc::new(film.playback.clone()));
        let (tv, mut sent, _say, knobs) = s.device_and_knobs().await;
        // Asked once before, its setup API isn't waited for.
        s.casting.cast(SAM, film.cast(&tv)).await.unwrap();
        s.stop(&sam(), &tv).await.unwrap();
        film.casts_become(0).await;
        s.clock.advance(Duration::from_secs(1));
        while sent.try_recv().is_ok() {}
        knobs.silent.store(true, Ordering::SeqCst);
        let loading = async {
            next(&mut sent, "LOAD").await;
            knobs.silent.store(false, Ordering::SeqCst);
        };
        // An administrator has no limits of Live TV's.
        let sam = ChannelCaster { admin: false, ..sam() };
        if channel_first {
            let (first, second) = tokio::join!(s.cast(&sam, &tv, seven), async {
                loading.await;
                s.casting.cast(SAM, film.cast(&tv)).await
            });
            was_overtaken(&first);
            only_the_film_plays(&film, &s, &tv, second.unwrap().session).await;
        } else {
            let (first, second) = tokio::join!(s.casting.cast(SAM, film.cast(&tv)), async {
                loading.await;
                s.cast(&sam, &tv, seven).await
            });
            assert!(matches!(first, Err(CastError::Superseded)), "{first:?}");
            assert_eq!(s.tuning.sessions_of(SAM.profile), [second.unwrap().session]);
            assert!(film.playback.live().is_empty());
        }
    }
}

#[tokio::test]
async fn a_channel_still_tuned_gives_way_to_no_film_of_another_profiles() {
    let (film, s, seven) = setup_with_a_film().await;
    let (tv, _sent, _say) = s.device().await;
    s.feeds.held.lock().unwrap().insert("Seven".into());
    let sam = sam();
    let (first, second) = tokio::join!(s.cast(&sam, &tv, seven), async {
        s.opens_become("Seven", 1).await;
        let got = s.casting.cast(super::FRIEND, film.cast(&tv)).await;
        s.feeds.held.lock().unwrap().clear();
        got
    });
    second.unwrap();
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(on, _)| on), Some(first.unwrap().session));
}

#[tokio::test]
async fn quick_presses_of_a_remote_that_only_sends_commands_each_go_one_further() {
    // On the channel's own connection, and with one for each.
    for connections in [1, 5] {
        let s = setup().await;
        s.save_sam().await;
        s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta", "Echo"], connections).await;
        let alpha = s.channel("Alpha").await;
        let (tv, _sent, _say) = s.device().await;
        let mut told = s.casting.channels_stopped();
        s.cast(&sam(), &tv, alpha).await.unwrap();
        s.feeds.held.lock().unwrap().extend(["Bravo".into(), "Charlie".into()]);
        let (first, second, third) = tokio::join!(
            presses(&s, &tv, Command::Next),
            async {
                s.opens_become("Bravo", 1).await;
                presses(&s, &tv, Command::Next).await
            },
            async {
                s.opens_become("Charlie", 1).await;
                // Each lets its connection go to the next, though neither has sent anything.
                s.opens_become("Bravo", 0).await;
                presses(&s, &tv, Command::Next).await
            }
        );
        assert!(first.is_err() && second.is_err(), "{first:?} {second:?}");
        third.unwrap();
        assert_eq!(on_air(&s, &tv), "Delta");
        s.opens_become("Charlie", 0).await;
        s.casts_become(1).await;
        assert_eq!(s.tuning.sessions_of(SAM.profile).len(), 1);
        told_nothing_more(&mut told).await;
    }
}

#[tokio::test]
async fn presses_all_at_once_each_count_though_none_has_come_to_its_channel_yet() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta", "Echo"], 5).await;
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say) = s.device().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    // Neither plays before the next is worked out.
    s.feeds.held.lock().unwrap().extend(["Bravo".into(), "Charlie".into()]);
    let press = || presses(&s, &tv, Command::Next);
    let (first, second, third) = tokio::join!(press(), press(), press());
    assert!(first.is_err() && second.is_err(), "{first:?} {second:?}");
    third.unwrap();
    assert_eq!(on_air(&s, &tv), "Delta");
}

#[tokio::test]
async fn a_press_the_other_way_goes_back_from_the_channel_still_tried() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    let bravo = s.channel("Bravo").await;
    let (tv, mut sent, _say) = s.device().await;
    let plays = s.cast(&sam(), &tv, bravo).await.unwrap().session;
    next(&mut sent, "LOAD").await;
    s.feeds.held.lock().unwrap().insert("Charlie".into());
    let (first, second) = tokio::join!(presses(&s, &tv, Command::Next), async {
        s.opens_become("Charlie", 1).await;
        presses(&s, &tv, Command::Previous).await
    });
    assert!(first.is_err());
    second.unwrap();
    // It plays on, as it did.
    assert_eq!(s.casting.channel_on(&tv.key(), SAM.profile).map(|(on, _)| on), Some(plays));
    s.opens_become("Charlie", 0).await;
    never_sent(&mut sent, "LOAD");
}

#[tokio::test]
async fn at_the_streams_limit_a_film_whose_session_starts_as_a_later_channel_is_tuned_is_not_counted() {
    // Still loading as the channel comes, and playing by then.
    for loads in [false, true] {
        let (film, s, seven) = setup_with_a_film().await;
        film.streams_at_most(1).await;
        film.playback.set_other_streams(Arc::new(s.tuning.clone()));
        s.tuning.set_plays(Arc::new(film.playback.clone()));
        let (tv, _sent, _say, knobs) = s.device_and_knobs().await;
        knobs.silent.store(!loads, Ordering::SeqCst);
        s.feeds.held.lock().unwrap().insert("Seven".into());
        let sam = ChannelCaster { admin: false, ..sam() };
        let until = async |so: &dyn Fn() -> bool| {
            while !so() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        // Its setup API is still asked: it has no session yet.
        let (_, second) = tokio::join!(s.casting.cast(SAM, film.cast(&tv)), async {
            until(&|| s.casting.state().pending.contains_key(&tv.key())).await;
            let (second, ()) = tokio::join!(s.cast(&sam, &tv, seven), async {
                s.opens_become("Seven", 1).await;
                until(&|| !film.playback.live().is_empty()).await;
                if loads {
                    until(&|| !s.casting.sessions(SAM.account).is_empty()).await;
                }
                knobs.silent.store(false, Ordering::SeqCst);
                s.feeds.held.lock().unwrap().clear();
            });
            second
        });
        assert_eq!(s.tuning.sessions_of(SAM.profile), [second.unwrap().session]);
        film.casts_become(1).await;
        assert!(film.playback.live().is_empty());
    }
}

#[tokio::test]
async fn a_second_quick_press_the_device_refuses_is_where_the_next_goes_on_from() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 3).await;
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say, knobs) = s.device_and_knobs().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    s.feeds.held.lock().unwrap().insert("Bravo".into());
    let (first, second) = tokio::join!(presses(&s, &tv, Command::Next), async {
        s.opens_become("Bravo", 1).await;
        knobs.refuse.store(1, Ordering::SeqCst);
        presses(&s, &tv, Command::Next).await
    });
    assert!(first.is_err() && second.is_err());
    assert_eq!(knobs.refuse.load(Ordering::SeqCst), 0);
    assert_eq!(on_air(&s, &tv), "Alpha");
    presses(&s, &tv, Command::Next).await.unwrap();
    assert_eq!(on_air(&s, &tv), "Delta");
}

#[tokio::test]
async fn a_press_past_as_many_as_a_device_takes_leaves_the_one_still_tried() {
    let s = setup().await;
    s.save_sam().await;
    s.provider("Antenna", &["Alpha", "Bravo", "Charlie", "Delta"], 2).await;
    let alpha = s.channel("Alpha").await;
    let (tv, _sent, _say) = s.device().await;
    s.cast(&sam(), &tv, alpha).await.unwrap();
    s.feeds.held.lock().unwrap().insert("Bravo".into());
    let (first, ()) = tokio::join!(presses(&s, &tv, Command::Next), async {
        s.opens_become("Bravo", 1).await;
        while s.casting.count_cast(&tv.key()).is_ok() {}
        let refused = super::sends(&s.casting, &tv, SAM, Command::Next).await;
        assert!(matches!(refused, Err(TargetError::Said(Refusal::TooMany(_), _))), "{refused:?}");
        assert_eq!(s.casting.counts_from(&tv.key(), SAM.profile, true, u64::MAX).await, Some(s.channel("Bravo").await));
        s.feeds.held.lock().unwrap().clear();
    });
    first.unwrap();
    assert_eq!(on_air(&s, &tv), "Bravo");
}
