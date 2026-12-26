//! Tuning against M3U playlists and streams served locally, its clock
//! moved on by hand: a tuner shared, connections counted and taken over,
//! the reserve, failing over, a stall, an HLS feed that stands still (under
//! the same numbers or others), lacks a segment or has its sound apart, the
//! pause buffer, a tuner lingering or stopping at once, two changes of
//! channel at once on a device, and a raw stream read twice, as a TV's
//! player opens it, and ended with its session.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use context::{Context, ManualClock, SystemRandom};
use integrations::{
    BoxFuture, Config, Connection, ConnectionContext, Health, Integration, OpenError, Opened, Role, RoleHandle, Secrets,
};
use live::tuning::{
    Allowed, Delivery, EndReason, Gone, LiveStream, Plays, Report, Timings, TuneError, Tuning, Viewer, Watch, Watching,
};
use live::{ConnectionHolder, ConnectionUse, Filter, Live, ProviderChange, Seeing};
use live_api::ts::{self, fake};
use live_api::{
    ConnectionStatus, FeedId, LiveCapabilities, LiveProvider, LiveResult, Place, Quality, Tuned, provider_handle,
    provider_of,
};
use playback::{Client, PlayState};
use uuid::Uuid;

use crate::common::{Home, connect, serve, until};

/// How a feed's address answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Play,
    /// Answers 404.
    Fail,
    /// Answers 403, as a provider with no connection free may.
    Refuse,
    /// Sends a second's worth, then nothing.
    Stall,
    /// Answers, then sends nothing.
    Hang,
    /// Answers, then holds its first bytes until the test sets the feed to
    /// play: a feed slow to start. A file isn't answered for till then.
    Slow,
}

#[derive(Default)]
struct Feeds {
    modes: Mutex<HashMap<String, Mode>>,
    /// Streams sending now, by feed.
    open: Mutex<HashMap<String, Arc<AtomicUsize>>>,
    /// Times each was asked for.
    asked: Mutex<HashMap<String, usize>>,
    lists: Mutex<HashMap<String, String>>,
    files: Mutex<HashMap<String, Vec<u8>>>,
}

type Shared = Arc<Feeds>;

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn list(State(feeds): State<Shared>, Path(name): Path<String>) -> String {
    let name = name.trim_end_matches(".m3u");
    feeds.lists.lock().unwrap().get(name).cloned().unwrap_or_default()
}

async fn file(State(feeds): State<Shared>, Path(name): Path<String>) -> Response {
    *feeds.asked.lock().unwrap().entry(name.clone()).or_default() += 1;
    if feeds.modes.lock().unwrap().get(&name) == Some(&Mode::Refuse) {
        return StatusCode::FORBIDDEN.into_response();
    }
    while feeds.modes.lock().unwrap().get(&name) == Some(&Mode::Slow) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    match feeds.files.lock().unwrap().get(&name).cloned() {
        Some(body) => {
            let kind = if name.ends_with(".m3u8") { "application/vnd.apple.mpegurl" } else { "video/mp2t" };
            ([("content-type", kind)], body).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn stream(State(feeds): State<Shared>, Path(name): Path<String>) -> Response {
    let key = name.trim_end_matches(".ts").to_owned();
    *feeds.asked.lock().unwrap().entry(key.clone()).or_default() += 1;
    let mode = feeds.modes.lock().unwrap().get(&key).copied().unwrap_or(Mode::Play);
    match mode {
        Mode::Fail => return StatusCode::NOT_FOUND.into_response(),
        Mode::Refuse => return StatusCode::FORBIDDEN.into_response(),
        Mode::Play | Mode::Stall | Mode::Hang | Mode::Slow => {}
    }
    let open = feeds.open.lock().unwrap().entry(key).or_default().clone();
    open.fetch_add(1, Ordering::SeqCst);
    let guard = Open(open);
    let (feeds, key) = (feeds.clone(), name.trim_end_matches(".ts").to_owned());
    let body = futures_util::stream::unfold((guard, 0u8), move |(guard, n)| {
        let failed = matches!(feeds.modes.lock().unwrap().get(&key), Some(Mode::Fail | Mode::Refuse));
        let (feeds, key) = (feeds.clone(), key.clone());
        async move {
            // A feed that fails ends what it's sending.
            if failed {
                return None;
            }
            if (mode == Mode::Stall && n >= 10) || mode == Mode::Hang {
                std::future::pending::<()>().await;
            }
            while mode == Mode::Slow && n == 0 && feeds.modes.lock().unwrap().get(&key) == Some(&Mode::Slow) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            let chunk = fake::gop(n, 3);
            Some((Ok::<_, std::io::Error>(bytes::Bytes::from(chunk)), (guard, n.wrapping_add(1))))
        }
    });
    ([("content-type", "video/mp2t")], Body::from_stream(body)).into_response()
}

/// The connections [`Says`] says its provider has.
const SAYS: u32 = 4;

/// Times a [`Says`] provider was asked its connections.
static SAYS_ASKED: AtomicUsize = AtomicUsize::new(0);

/// The [`Says`] providers that fail when asked, by connection.
static SAYS_FAILING: Mutex<Vec<Uuid>> = Mutex::new(Vec::new());

/// The [`Says`] providers that don't answer till they're taken off, by
/// connection.
static SAYS_HELD: Mutex<Vec<Uuid>> = Mutex::new(Vec::new());

/// Each ask of a [`Says`] provider's connections, by connection: a test's
/// own, whatever others run beside it.
static SAYS_ASKED_BY: Mutex<Vec<Uuid>> = Mutex::new(Vec::new());

/// An M3U playlist whose provider says how many connections it has, as an
/// Xtream server does.
struct Says;

impl Integration for Says {
    fn id(&self) -> &'static str {
        "says"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::LiveProvider]
    }

    fn config_schema(&self) -> schemars::Schema {
        live_m3u::M3u.config_schema()
    }

    fn address(&self, config: &Config, secrets: &Secrets) -> Option<url::Url> {
        live_m3u::M3u.address(config, secrets)
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let id = cx.id;
            let opened = live_m3u::M3u.open(cx, config, secrets).await?;
            let inner = provider_of(opened.connection.as_ref()).expect("a provider");
            let capabilities = LiveCapabilities { limit_known: true, ..*inner.capabilities() };
            let provider = Arc::new(SaysProvider { inner, capabilities, id });
            Ok(Opened { connection: Arc::new(SaysConnection(provider)), summary: opened.summary })
        })
    }
}

struct SaysConnection(Arc<SaysProvider>);

impl Connection for SaysConnection {
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(std::future::ready(Health::Online))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::LiveProvider).then(|| provider_handle(self.0.clone()))
    }
}

struct SaysProvider {
    inner: Arc<dyn LiveProvider>,
    capabilities: LiveCapabilities,
    /// Its connection, for [`SAYS_FAILING`].
    id: Uuid,
}

impl LiveProvider for SaysProvider {
    fn capabilities(&self) -> &LiveCapabilities {
        &self.capabilities
    }

    fn lineup(&self) -> BoxFuture<'_, LiveResult<live_api::Lineup>> {
        self.inner.lineup()
    }

    /// A slow answer, as a far server's is.
    fn connections(&self) -> BoxFuture<'_, LiveResult<ConnectionStatus>> {
        SAYS_ASKED.fetch_add(1, Ordering::SeqCst);
        SAYS_ASKED_BY.lock().unwrap().push(self.id);
        let failing = SAYS_FAILING.lock().unwrap().contains(&self.id);
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            while SAYS_HELD.lock().unwrap().contains(&self.id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if failing {
                return Err(live_api::LiveError::Unavailable("down".into()));
            }
            Ok(ConnectionStatus { limit: Some(SAYS), in_use: None, subscription: None })
        })
    }

    fn tune<'a>(
        &'a self,
        feed: &'a FeedId,
        quality: Option<Quality>,
        place: &'a Place,
    ) -> BoxFuture<'a, LiveResult<Tuned>> {
        self.inner.tune(feed, quality, place)
    }
}

struct Setup {
    _home: Option<Home>,
    db: db::Db,
    clock: Arc<ManualClock>,
    live: Live,
    tuning: Tuning,
    feeds: Shared,
    base: String,
}

fn timings() -> Timings {
    Timings {
        tune_wait: Duration::from_secs(3),
        first_bytes: Duration::from_secs(3),
        backoff: Duration::from_millis(5),
        attempts: 2,
        sweep_every: Duration::from_secs(3600),
        retry_every: Duration::from_secs(3600),
        ..Timings::default()
    }
}

async fn setup() -> Setup {
    setup_with(None).await
}

async fn setup_with(transcoders: Option<playback::Transcoders>) -> Setup {
    setup_timed(transcoders, timings()).await
}

async fn setup_timed(transcoders: Option<playback::Transcoders>, timings: Timings) -> Setup {
    let feeds = Shared::default();
    let base = serve(|_| {
        Router::new()
            .route("/{name}", get(list))
            .route("/s/{name}", get(stream))
            .route("/h/{name}", get(file))
            .with_state(feeds.clone())
    })
    .await;
    let home = Home::new(Context::system(), vec![Arc::new(live_m3u::M3u), Arc::new(Says)]).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_800_000_000));
    let context = Context::new(clock.clone(), Arc::new(SystemRandom));
    let live = Live::new(context, home.db.clone(), home.connections.clone());
    let tuning = Tuning::new(live.clone(), home.dir.path().join("cache/live"), transcoders, timings);
    Setup { db: home.db.clone(), _home: Some(home), clock, live, tuning, feeds, base }
}

impl Setup {
    /// A provider serving `entries` (name, guide id), each feed's address
    /// named after it.
    async fn provider(&self, name: &str, entries: &[(&str, &str)]) -> Uuid {
        let mut text = String::from("#EXTM3U\n");
        for (feed, id) in entries {
            let key: String = feed.chars().filter(char::is_ascii_alphanumeric).collect();
            let _ = writeln!(text, "#EXTINF:-1 tvg-id=\"{id}\" group-title=\"All\",{feed}\n{}/s/{key}.ts", self.base);
        }
        self.serve_list(name, &text).await
    }

    async fn serve_list(&self, name: &str, text: &str) -> Uuid {
        self.serve_as("m3u", name, text).await
    }

    /// A provider of `integration`'s serving the playlist `text`.
    async fn serve_as(&self, integration: &str, name: &str, text: &str) -> Uuid {
        self.feeds.lists.lock().unwrap().insert(name.into(), text.into());
        let id = connect(&self.live, integration, name, &format!("{}/{name}.m3u", self.base)).await;
        self.live.adopt().await.unwrap();
        self.live.refresh(id).await.unwrap();
        id
    }

    /// An HLS playlist `name` of the segments numbered `shown`, each at
    /// `<name><number>.ts` with `body` in it, but for the one `lacked`.
    fn hls(&self, name: &str, shown: std::ops::Range<u64>, body: &[u8], lacked: Option<u64>) {
        let mut text = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{}\n", shown.start);
        let mut files = self.feeds.files.lock().unwrap();
        for n in shown {
            let _ = write!(text, "#EXTINF:1,\n{name}{n}.ts\n");
            if Some(n) != lacked {
                files.insert(format!("{name}{n}.ts"), body.to_vec());
            }
        }
        files.insert(format!("{name}.m3u8"), text.into_bytes());
    }

    /// A provider `name` whose one channel, News, is the HLS playlist
    /// `playlist` of [`Feeds::files`].
    async fn hls_provider(&self, name: &str, playlist: &str) -> Uuid {
        let text = format!("#EXTM3U\n#EXTINF:-1 tvg-id=\"news.uk\",News\n{}/h/{playlist}\n", self.base);
        self.serve_list(name, &text).await
    }

    async fn limit(&self, provider: Uuid, limit: i64, reserve: i64) {
        let change = ProviderChange { connection_limit: Some(limit), reserve: Some(reserve), ..Default::default() };
        self.live.change_provider(provider, change).await.unwrap();
    }

    fn mode(&self, feed: &str, mode: Mode) {
        self.feeds.modes.lock().unwrap().insert(feed.into(), mode);
    }

    fn open(&self, feed: &str) -> usize {
        self.feeds.open.lock().unwrap().get(feed).map_or(0, |o| o.load(Ordering::SeqCst))
    }

    fn asked(&self, feed: &str) -> usize {
        self.feeds.asked.lock().unwrap().get(feed).copied().unwrap_or(0)
    }

    async fn channel(&self, name: &str) -> Uuid {
        let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
        let page = self.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap();
        page.items.into_iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no channel {name}")).id
    }

    /// Whether the channel `name` is shown as offline.
    async fn is_offline(&self, name: &str) -> bool {
        let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
        let page = self.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap();
        page.items.into_iter().any(|c| c.name == name && c.offline)
    }

    async fn watch(&self, who: &Viewer, channel: Uuid, device: u128) -> Result<Watching, TuneError> {
        self.tuning.watch(watch(who, channel, device)).await
    }

    /// Two minutes on, ten seconds at a time, the sessions reporting.
    async fn two_minutes_on(&self, sessions: &[(&Viewer, Uuid)]) {
        for _ in 0..12 {
            for (who, id) in sessions {
                let report = Report { state: PlayState::Playing, behind_ms: None, small: None };
                self.tuning.report(who.profile, *id, report).unwrap();
            }
            self.clock.advance(Duration::from_secs(10));
            futures_util::future::join_all(sessions.iter().map(|(who, id)| self.wrote(who, *id))).await;
            self.tuning.sweep();
        }
    }

    /// Waits until the feed `session` watches has written since the clock
    /// moved: twice, as the first may have begun before it did.
    async fn wrote(&self, who: &Viewer, session: Uuid) {
        let held = || self.tuning.state_of(who.profile, session).unwrap().bounds.bytes;
        for _ in 0..2 {
            let before = held();
            until("the feed wrote", || held() > before).await;
        }
    }

    /// Moves the clock on, lets bytes come, and sweeps.
    async fn later(&self, by: Duration) {
        self.clock.advance(by);
        tokio::time::sleep(Duration::from_millis(100)).await;
        self.tuning.sweep();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(crate) fn watch(who: &Viewer, channel: Uuid, device: u128) -> Watch {
    Watch {
        viewer: who.clone(),
        channel,
        device: Uuid::from_u128(device),
        client: Client { device: format!("Device {device}"), ..Client::default() },
        address: None,
        small: false,
        plays: Plays {
            ts: true,
            video: vec!["h264".into()],
            audio: vec!["aac".into()],
            max_height: Some(1080),
            max_kbps: None,
        },
        take_over: None,
        replaces: None,
        streams: None,
        uncounted: Vec::new(),
        asked: None,
    }
}

pub(crate) fn viewer(n: u128, admin: bool, name: &str) -> Viewer {
    Viewer { account: Uuid::from_u128(n), profile: Uuid::from_u128(100 + n), admin, name: name.into() }
}

/// Whether `stream` ends within a few seconds: its response closes.
async fn ends(stream: &mut LiveStream) -> bool {
    tokio::time::timeout(Duration::from_secs(3), async { while stream.next().await.is_some() {} }).await.is_ok()
}

#[tokio::test]
async fn viewers_of_a_channel_share_one_tuner_and_connection() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    let first = s.watch(&sam, news, 1).await.unwrap();
    let second = s.watch(&kid, news, 2).await.unwrap();
    assert_ne!(first.session, second.session);
    assert_eq!(first.delivery, Delivery::Ts);
    assert_eq!(s.tuning.tuners(), 1);
    assert_eq!(s.open("News"), 1, "one connection for both");
    assert_eq!(s.asked("News"), 1);

    // Both read the same stream, from its last keyframe, tables first.
    for key in [&first.key, &second.key] {
        let mut stream = s.tuning.stream(key, None).unwrap();
        let chunk = stream.next().await.unwrap().unwrap();
        assert_eq!(ts::packet_pid(&chunk[..188]), 0, "the PAT first");
    }
}

#[tokio::test]
async fn a_session_replaced_gives_way_only_to_its_own_profile_and_only_when_told() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    let held = s.watch(&sam, news, 1).await.unwrap();

    // Someone else's session can't be named to free its connection.
    let mut asking = watch(&kid, films, 2);
    asking.replaces = Some(held.session);
    assert!(matches!(s.tuning.watch(asking).await, Err(TuneError::NoConnectionFree(_))));
    assert!(s.tuning.stream(&held.key, None).is_ok(), "Sam's goes on");

    // Sam's own changes channel on its one connection: let go for the new
    // one, the old one can't go on, and ends as the new one starts.
    let mut changing = watch(&sam, films, 2);
    changing.replaces = Some(held.session);
    let new = s.tuning.watch(changing).await.unwrap();
    assert_eq!(new.channel.name, "Films");
    assert!(matches!(s.tuning.stream(&held.key, None), Err(Gone::Ended(EndReason::Replaced))));

    // With a connection free, the old one goes only once its caller says
    // the new one plays.
    s.limit(p, 2, 0).await;
    let mut back = watch(&sam, news, 3);
    back.replaces = Some(new.session);
    let newer = s.tuning.watch(back).await.unwrap();
    assert_eq!(newer.channel.name, "News");
    assert!(s.tuning.sessions_of(sam.profile).contains(&new.session));
    s.tuning.replaced(sam.profile, new.session);
    assert!(matches!(s.tuning.stream(&new.key, None), Err(Gone::Ended(EndReason::Replaced))));
}

#[tokio::test]
async fn no_connection_free_says_what_holds_them_and_who_may_take_one_over() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid, owner) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"), viewer(3, true, "Owner"));
    s.tuning.set_allowed(Arc::new(Access::default()));
    let mut ended = s.tuning.endings();
    let held = s.watch(&sam, news, 1).await.unwrap();

    // Someone else: the connection is Sam's, and they can't take it.
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&kid, films, 2).await else { panic!("a connection free") };
    assert_eq!(busy.len(), 1);
    assert_eq!(busy[0].channel.name, "News");
    assert_eq!(busy[0].viewers.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Sam"]);
    assert_eq!(busy[0].viewers[0].client.device, "Device 1");
    assert!(!busy[0].can_take_over && !busy[0].recording);
    let mut asking = watch(&kid, films, 2);
    asking.take_over = Some(busy[0].connection);
    assert!(matches!(s.tuning.watch(asking).await, Err(TuneError::NotYours)));

    // Sam on another device may; so may an administrator.
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&sam, films, 9).await else { panic!() };
    assert!(busy[0].can_take_over, "only they watch it");
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&owner, films, 3).await else { panic!() };
    assert!(busy[0].can_take_over, "an administrator, from a member");
    let mut taking = watch(&owner, films, 3);
    taking.take_over = Some(busy[0].connection);
    let taken = s.tuning.watch(taking).await.unwrap();
    assert_eq!(taken.channel.name, "Films");

    // Sam is told who took it, and their stream answers why.
    let ending = ended.recv().await.unwrap();
    assert_eq!(ending.session, held.session);
    assert_eq!(
        ending.reason,
        EndReason::TakenOver {
            by: "Owner".into(),
            by_profile: owner.profile,
            channel: Some("Films".into()),
            device: "Device 3".into(),
            provider: "a".into(),
            limit: 1,
        }
    );
    assert!(matches!(s.tuning.stream(&held.key, None), Err(Gone::Ended(EndReason::TakenOver { .. }))));
    until("News's connection closed", || s.open("News") == 0).await;
    assert_eq!(s.open("Films"), 1);
}

#[tokio::test]
async fn a_recording_comes_first_and_is_never_taken_over() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, owner) = (viewer(1, false, "Sam"), viewer(3, true, "Owner"));
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let recording = s.tuning.record(films).await.unwrap();
    assert!(matches!(s.tuning.stream(&watching.key, None), Err(Gone::Ended(EndReason::Recording { .. }))));
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&owner, news, 3).await else { panic!() };
    assert!(busy[0].recording && !busy[0].can_take_over, "never a recording");
    drop(recording);
    s.later(Duration::from_secs(21)).await;
    until("the recording's tuner stopped", || s.tuning.tuners() == 0).await;
    s.watch(&owner, news, 3).await.unwrap();
}

#[tokio::test]
async fn an_idle_tuner_lets_its_connection_go() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let first = s.watch(&sam, news, 1).await.unwrap();
    s.tuning.leave(sam.profile, first.session, false).unwrap();
    assert_eq!(s.tuning.tuners(), 1, "it lingers");
    // Another viewer on another device: the lingering tuner goes.
    let kid = viewer(2, false, "Kid");
    s.watch(&kid, films, 2).await.unwrap();
    until("News's connection closed", || s.open("News") == 0).await;
}

#[tokio::test]
async fn the_reserve_is_kept_from_paired_claimants_only() {
    // Local viewers use every connection, the reserve's among them.
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 2, 1).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    s.watch(&viewer(1, false, "Sam"), news, 1).await.unwrap();
    s.watch(&viewer(2, false, "Kid"), films, 2).await.unwrap();
    assert_eq!(s.tuning.tuners(), 2);
}

#[tokio::test]
async fn a_failing_feed_gives_way_to_the_next_keeping_the_buffer() {
    let s = setup().await;
    let a = s.provider("a", &[("News", "news.uk")]).await;
    let b = s.provider("b", &[("News Two", "news.uk")]).await;
    s.limit(a, 1, 0).await;
    s.limit(b, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    assert_eq!(s.open("News"), 1, "the first provider's feed first");
    let mut stream = s.tuning.stream(&watching.key, None).unwrap();
    stream.next().await.unwrap().unwrap();

    // It fails: connections made again, then the next feed.
    s.mode("News", Mode::Fail);
    until("the next feed", || s.open("NewsTwo") == 1).await;
    // The viewer reads on, the same session.
    let chunk = tokio::time::timeout(Duration::from_secs(3), stream.next()).await.unwrap();
    assert!(chunk.unwrap().is_ok());
    assert!(s.tuning.state_of(sam.profile, watching.session).is_ok());
    // The feed that gave nothing after it failed isn't offline: it played.
    // One that never plays is.
    s.tuning.leave(sam.profile, watching.session, true).unwrap();
    until("stopped", || s.tuning.tuners() == 0).await;
}

#[tokio::test]
async fn a_feed_that_never_plays_is_offline_and_tried_again_later() {
    let s = setup().await;
    let a = s.provider("a", &[("News", "news.uk")]).await;
    let b = s.provider("b", &[("News Two", "news.uk")]).await;
    s.limit(a, 1, 0).await;
    s.limit(b, 1, 0).await;
    s.mode("News", Mode::Fail);
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    assert_eq!(s.asked("News"), 1, "not there, it's asked for once");
    assert_eq!(s.open("NewsTwo"), 1);
    s.tuning.leave(sam.profile, watching.session, true).unwrap();
    until("stopped", || s.tuning.tuners() == 0).await;

    // Offline now: the other provider's is chosen first.
    let again = s.watch(&sam, news, 1).await.unwrap();
    assert_eq!(s.asked("News"), 1, "the offline feed isn't asked");
    s.tuning.leave(sam.profile, again.session, true).unwrap();
    until("stopped", || s.tuning.tuners() == 0).await;

    // It plays again: tried in the background, it's online.
    s.mode("News", Mode::Play);
    s.tuning.retry_offline().await;
    let third = s.watch(&sam, news, 1).await.unwrap();
    until("the first provider's feed", || s.open("News") == 1).await;
    s.tuning.leave(sam.profile, third.session, true).unwrap();

    // Every feed failing: offline, and the session ends saying so.
    until("stopped", || s.tuning.tuners() == 0).await;
    s.mode("News", Mode::Fail);
    s.mode("NewsTwo", Mode::Fail);
    assert!(matches!(s.watch(&sam, news, 1).await, Err(TuneError::Offline)));
}

/// The waits between tries as they are, for what a person waits; no sweep.
fn as_waited() -> Timings {
    Timings { sweep_every: Duration::from_secs(3600), retry_every: Duration::from_secs(3600), ..Timings::default() }
}

#[tokio::test]
async fn a_channel_that_isnt_there_is_offline_at_once() {
    let s = setup_timed(None, as_waited()).await;
    let a = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    let b = s.provider("b", &[("Films Two", "films.uk")]).await;
    s.limit(a, 2, 0).await;
    s.limit(b, 2, 0).await;
    s.mode("News", Mode::Fail);
    s.mode("Films", Mode::Fail);
    let sam = viewer(1, false, "Sam");
    let news = s.channel("News").await;
    // Said as it's asked for, not once it seemed to play.
    assert!(matches!(s.watch(&sam, news, 1).await, Err(TuneError::Offline)));
    assert_eq!(s.asked("News"), 1);
    assert!(s.is_offline("News").await);
    // Its other feed plays at once.
    s.watch(&sam, s.channel("Films").await, 1).await.unwrap();
    assert_eq!((s.asked("Films"), s.open("FilmsTwo")), (1, 1));
}

#[tokio::test]
async fn a_playlist_that_isnt_there_yet_is_waited_for() {
    // An encoder started as it's asked for: 404 until its first segments
    // are made; the playlist itself, or the one its master names.
    for master in [false, true] {
        let s = setup_timed(None, Timings { backoff: Duration::from_millis(50), ..timings() }).await;
        if master {
            let text = b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nnews.m3u8\n".to_vec();
            s.feeds.files.lock().unwrap().insert("master.m3u8".into(), text);
        }
        let a = s.hls_provider("a", if master { "master.m3u8" } else { "news.m3u8" }).await;
        // Another feed is tried at once, and isn't there: back to the first.
        let b = s.provider("b", &[("News Two", "news.uk")]).await;
        s.limit(a, 1, 0).await;
        s.limit(b, 1, 0).await;
        s.mode("NewsTwo", Mode::Fail);
        let news = s.channel("News").await;
        let sam = viewer(1, false, "Sam");
        let (watching, ()) = tokio::join!(s.watch(&sam, news, 1), async {
            until("the other was tried", || s.asked("NewsTwo") == 1).await;
            assert_eq!(s.asked("news.m3u8"), 1);
            s.hls("news", 0..3, &fake::gop(0, 3), None);
        });
        let mut stream = s.tuning.stream(&watching.unwrap().key, None).unwrap();
        stream.next().await.unwrap().unwrap();
        assert_eq!(s.asked("NewsTwo"), 1, "one that's nowhere isn't asked again");
    }
}

#[tokio::test]
async fn a_playlist_that_never_comes_is_offline() {
    let s = setup().await;
    let a = s.hls_provider("a", "news.m3u8").await;
    s.limit(a, 1, 0).await;
    let news = s.channel("News").await;
    assert!(matches!(s.watch(&viewer(1, false, "Sam"), news, 1).await, Err(TuneError::Offline)));
    assert_eq!(s.asked("news.m3u8"), 6, "asked for a few times");
    assert!(s.is_offline("News").await);
}

#[tokio::test]
async fn a_playlist_not_answered_for_in_time_is_said_not_to_be_there() {
    let waits = Timings { first_bytes: Duration::from_secs(1), backoff: Duration::from_millis(100), ..timings() };
    let s = setup_timed(None, waits).await;
    s.hls_provider("a", "news.m3u8").await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let (watching, ()) = tokio::join!(s.watch(&sam, news, 1), async {
        until("it isn't there", || s.asked("news.m3u8") == 1).await;
        // The next try's answer comes only once the viewer has stopped waiting.
        s.mode("news.m3u8", Mode::Slow);
    });
    assert!(matches!(watching, Err(TuneError::Offline)), "{watching:?}");
    // That answer is the last: nobody waits for another.
    let asked = s.asked("news.m3u8");
    s.mode("news.m3u8", Mode::Play);
    until("it stopped", || s.tuning.tuners() == 0).await;
    assert_eq!(s.asked("news.m3u8"), asked);
    assert!(s.is_offline("News").await);
}

#[tokio::test]
async fn a_playlist_isnt_asked_for_again_once_its_viewer_has_stopped_waiting() {
    // The next try would come just after the viewer hears.
    let waits = Timings { first_bytes: Duration::from_millis(500), backoff: Duration::from_millis(400), ..timings() };
    let s = setup_timed(None, waits).await;
    s.hls_provider("a", "news.m3u8").await;
    let news = s.channel("News").await;
    assert!(matches!(s.watch(&viewer(1, false, "Sam"), news, 1).await, Err(TuneError::Offline)));
    until("it stopped", || s.tuning.tuners() == 0).await;
    assert_eq!(s.asked("news.m3u8"), 1);
    assert!(s.is_offline("News").await);
}

#[tokio::test]
async fn a_recording_still_waits_for_a_playlist_its_viewer_has_stopped_waiting_for() {
    let waits = Timings { first_bytes: Duration::from_millis(500), backoff: Duration::from_millis(400), ..timings() };
    let s = setup_timed(None, waits).await;
    s.hls_provider("a", "news.m3u8").await;
    let news = s.channel("News").await;
    let _recording = s.tuning.record(news).await.unwrap();
    assert!(matches!(s.watch(&viewer(1, false, "Sam"), news, 1).await, Err(TuneError::Offline)));
    // There at last, it's watched beside the recording: heard once that it
    // wasn't there, that isn't said again.
    s.hls("news", 0..3, &fake::gop(0, 3), None);
    until("it's read", || s.asked("news2.ts") >= 1).await;
    s.watch(&viewer(1, false, "Sam"), news, 1).await.unwrap();
}

#[tokio::test]
async fn a_playlist_that_isnt_there_is_said_so_though_another_feed_broke_after_it() {
    let waits = Timings { first_bytes: Duration::from_millis(500), backoff: Duration::from_secs(30), ..timings() };
    let s = setup_timed(None, waits).await;
    s.hls_provider("a", "news.m3u8").await;
    s.provider("b", &[("News Two", "news.uk")]).await;
    s.mode("NewsTwo", Mode::Refuse);
    let news = s.channel("News").await;
    let watching = s.watch(&viewer(1, false, "Sam"), news, 1).await;
    assert!(matches!(watching, Err(TuneError::Offline)), "{watching:?}");
    assert_eq!((s.asked("news.m3u8"), s.asked("NewsTwo")), (1, 1));
}

#[tokio::test]
async fn a_playlist_waited_for_that_plays_isnt_left_said_to_be_offline() {
    let s = setup_timed(None, Timings { backoff: Duration::from_millis(50), ..timings() }).await;
    let a = s.hls_provider("a", "news.m3u8").await;
    s.limit(a, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let (watching, ()) = tokio::join!(s.watch(&sam, news, 1), async {
        until("it isn't there", || s.asked("news.m3u8") == 1).await;
        // There, but empty, for longer than a feed that breaks is tried.
        s.hls("news", 0..0, &[], None);
        until("it was given up on", || s.asked("news.m3u8") >= 5).await;
        s.hls("news", 0..3, &fake::gop(0, 3), None);
    });
    let mut stream = s.tuning.stream(&watching.unwrap().key, None).unwrap();
    stream.next().await.unwrap().unwrap();
    assert!(!s.is_offline("News").await);
}

#[tokio::test]
async fn a_feed_that_played_and_isnt_there_a_moment_goes_on() {
    let s = setup_timed(None, Timings { backoff: Duration::from_millis(50), ..timings() }).await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    s.mode("News", Mode::Fail);
    until("asked for again", || s.asked("News") == 2).await;
    s.mode("News", Mode::Play);
    until("it plays again", || s.open("News") == 1).await;
    let state = || s.tuning.state_of(sam.profile, watching.session).unwrap();
    until("the same session goes on", || state().connected).await;
    assert!(!state().failing_over);

    // Gone for good, it's off.
    s.mode("News", Mode::Fail);
    until("it ended", || s.tuning.state_of(sam.profile, watching.session).is_err()).await;
    assert!(matches!(s.tuning.stream(&watching.key, None), Err(Gone::Ended(EndReason::Offline))));
}

#[tokio::test]
async fn a_playlist_waited_for_and_then_refused_isnt_said_to_be_offline() {
    let s = setup_timed(None, Timings { backoff: Duration::from_millis(50), ..timings() }).await;
    s.hls_provider("a", "news.m3u8").await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let (watching, ()) = tokio::join!(s.watch(&sam, news, 1), async {
        until("it isn't there", || s.asked("news.m3u8") == 1).await;
        s.mode("news.m3u8", Mode::Refuse);
    });
    assert!(matches!(watching, Err(TuneError::Offline)));
    assert!(!s.is_offline("News").await, "its provider may only be busy");
}

#[tokio::test]
async fn a_playlist_waited_for_isnt_said_to_be_offline_while_its_provider_is_busy() {
    let s = setup_timed(None, Timings { backoff: Duration::from_millis(50), ..timings() }).await;
    let list = format!(
        "#EXTM3U\n#EXTINF:-1 tvg-id=\"news.uk\",News\n{0}/h/news.m3u8\n#EXTINF:-1 tvg-id=\"films.uk\",Films\n{0}/s/Films.ts\n",
        s.base
    );
    let a = s.serve_list("a", &list).await;
    s.limit(a, 1, 0).await;
    s.provider("b", &[("News Two", "news.uk")]).await;
    s.mode("NewsTwo", Mode::Fail);
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    let (watching, ()) = tokio::join!(s.watch(&sam, news, 1), async {
        until("the other was tried", || s.asked("NewsTwo") == 1).await;
        // Its provider's one connection goes to another between two asks.
        while s.watch(&kid, films, 2).await.is_err() {}
    });
    assert!(matches!(watching, Err(TuneError::Offline)));
    assert!(!s.is_offline("News").await);
}

#[tokio::test]
async fn a_feed_that_played_is_waited_for_though_another_isnt_there() {
    let s = setup_timed(None, Timings { backoff: Duration::from_millis(50), ..timings() }).await;
    s.provider("a", &[("News", "news.uk")]).await;
    s.provider("b", &[("News Two", "news.uk")]).await;
    s.mode("NewsTwo", Mode::Fail);
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    s.mode("News", Mode::Fail);
    until("it was waited for twice", || s.asked("News") >= 4).await;
    assert_eq!(s.asked("NewsTwo"), 1, "one that's nowhere isn't asked again");
    s.mode("News", Mode::Play);
    until("the same session goes on", || {
        s.open("News") == 1 && s.tuning.state_of(sam.profile, watching.session).unwrap().connected
    })
    .await;
    assert!(!s.is_offline("News").await);
}

#[tokio::test]
async fn a_feed_left_for_another_is_tried_again_once_that_one_has_played_a_while() {
    let s = setup_timed(None, Timings { retry_every: Duration::from_secs(600), ..timings() }).await;
    s.provider("a", &[("News", "news.uk")]).await;
    s.provider("b", &[("News Two", "news.uk")]).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let state = || s.tuning.state_of(sam.profile, watching.session);
    // Refused: one not there is waited for besides.
    let fails_over = async |from: &str, to: &str| {
        s.mode(from, Mode::Refuse);
        until("the other plays", || s.open(to) == 1 && state().is_ok_and(|s| s.connected)).await;
        s.mode(from, Mode::Play);
    };

    // Each plays ten minutes and fails: the other is there again, both ways.
    for (from, to) in [("News", "NewsTwo"), ("NewsTwo", "News"), ("News", "NewsTwo")] {
        s.clock.advance(Duration::from_secs(600));
        s.wrote(&sam, watching.session).await;
        fails_over(from, to).await;
    }

    // With less played since one was left, it isn't moved to again, however
    // long ago that was: they'd take turns without end.
    s.clock.advance(Duration::from_secs(590));
    s.wrote(&sam, watching.session).await;
    let asked = s.asked("News");
    s.mode("NewsTwo", Mode::Refuse);
    until("it ended", || matches!(state(), Err(Gone::Ended(EndReason::Offline)))).await;
    assert_eq!(s.asked("News"), asked);
}

#[tokio::test]
async fn a_feed_not_tried_yet_comes_before_one_left() {
    let s = setup_timed(None, Timings { retry_every: Duration::from_secs(600), ..timings() }).await;
    for (provider, name) in [("a", "News"), ("b", "News Two"), ("c", "News Three")] {
        s.provider(provider, &[(name, "news.uk")]).await;
    }
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    for (from, to) in [("News", "NewsTwo"), ("NewsTwo", "NewsThree")] {
        s.clock.advance(Duration::from_secs(600));
        s.wrote(&sam, watching.session).await;
        s.mode(from, Mode::Refuse);
        until("the next plays", || s.open(to) == 1).await;
        s.mode(from, Mode::Play);
    }
    assert_eq!(s.asked("News"), 2, "once as it was refused, and not since");
}

#[tokio::test]
async fn a_stalled_connection_is_made_again() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    s.mode("News", Mode::Stall);
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let mut stream = s.tuning.stream(&watching.key, None).unwrap();
    stream.next().await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    s.mode("News", Mode::Play);
    // Nothing for the stall's time: the connection is made again.
    s.clock.advance(Duration::from_secs(16));
    s.tuning.sweep();
    until("connected again", || s.asked("News") == 2).await;
    until("one connection", || s.open("News") == 1).await;
    let chunk = tokio::time::timeout(Duration::from_secs(3), stream.next()).await.unwrap();
    assert!(chunk.unwrap().is_ok());
}

/// A channel watched whose first feed is an HLS playlist, `stuck.m3u8`, of
/// segments 1 to 3 that stands still, listed as `list` says for each
/// connection from 1: read until the channel's next feed, NewsTwo, sends.
/// How often each segment was asked for.
async fn stuck_feed_gives_way(list: impl Fn(usize) -> String) -> [usize; 3] {
    let s = setup().await;
    // Its segments are more than a connection that worked sends.
    let gop = fake::gop(1, 3);
    let segment = gop.repeat((3 << 19) / gop.len() + 1);
    let serve = |name: &str, body: Vec<u8>| s.feeds.files.lock().unwrap().insert(name.to_owned(), body);
    for n in 1..=3 {
        serve(&format!("{n}.ts"), [fake::keyframe(n), segment.clone()].concat());
    }
    serve("stuck.m3u8", list(1).into_bytes());
    // Asked for once a connection.
    serve("news.m3u8", b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nstuck.m3u8\n".to_vec());
    let a = s.hls_provider("a", "news.m3u8").await;
    let b = s.provider("b", &[("News Two", "news.uk")]).await;
    s.limit(a, 1, 0).await;
    s.limit(b, 1, 0).await;
    let news = s.channel("News").await;
    let watching = s.watch(&viewer(1, false, "Sam"), news, 1).await.unwrap();
    let _stream = s.tuning.stream(&watching.key, None).unwrap();
    let playlist = || s.asked("stuck.m3u8");
    let mut read = 0;
    for connection in 1..=2 {
        // It has read all there is once it reads the playlist again.
        until("the playlist read", || playlist() > read).await;
        read = playlist();
        until("the playlist read again", || playlist() > read).await;
        serve("stuck.m3u8", list(connection + 1).into_bytes());
        // Nothing for the stall's time.
        until("the connection made again, or the next feed", || {
            let moved = s.asked("news.m3u8") > connection || s.open("NewsTwo") == 1;
            if !moved {
                s.clock.advance(Duration::from_secs(16));
                s.tuning.sweep();
            }
            moved
        })
        .await;
        read = playlist();
    }
    until("the next feed", || s.open("NewsTwo") == 1).await;
    assert_eq!(s.asked("news.m3u8"), 2, "as many as the attempts there are");
    [1, 2, 3].map(|n| s.asked(&format!("{n}.ts")))
}

/// [`stuck_feed_gives_way`]'s playlist, numbered `number` if it says.
fn stuck_list(number: Option<usize>) -> String {
    let number = number.map_or(String::new(), |n| format!("#EXT-X-MEDIA-SEQUENCE:{n}\n"));
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n{number}#EXTINF:1,\n1.ts\n#EXTINF:1,\n2.ts\n#EXTINF:1,\n3.ts\n")
}

#[tokio::test]
async fn an_hls_feed_that_stands_still_isnt_replayed_and_gives_way_to_the_next() {
    let asked = stuck_feed_gives_way(|_| stuck_list(Some(1))).await;
    assert_eq!(asked, [1; 3], "nothing twice");
}

#[tokio::test]
async fn an_hls_feed_stuck_under_no_numbers_gives_way_to_the_next() {
    stuck_feed_gives_way(|_| stuck_list(None)).await;
}

#[tokio::test]
async fn an_hls_feed_stuck_under_other_numbers_gives_way_to_the_next() {
    stuck_feed_gives_way(|connection| stuck_list(Some(connection * 100))).await;
}

#[tokio::test]
async fn an_hls_segment_the_provider_lacks_is_passed_over() {
    let s = setup().await;
    let segment = fake::gop(1, 3);
    // The last there is so far.
    s.hls("gap", 0..3, &segment, Some(2));
    let p = s.hls_provider("a", "gap.m3u8").await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let watching = s.watch(&viewer(1, false, "Sam"), news, 1).await.unwrap();
    let _stream = s.tuning.stream(&watching.key, None).unwrap();
    // Asked for as long as nothing comes after it, on the connection made
    // again: a third would be past the attempts there are.
    until("it asked for again", || s.asked("gap2.ts") >= 3).await;
    s.hls("gap", 0..4, &segment, Some(2));
    until("the one after it", || s.asked("gap3.ts") > 0).await;
    let lacked = s.asked("gap2.ts");
    s.hls("gap", 0..5, &segment, Some(2));
    until("the next one", || s.asked("gap4.ts") > 0).await;
    assert_eq!(s.asked("gap2.ts"), lacked, "passed over");
    assert_eq!([0, 1, 3, 4].map(|n| s.asked(&format!("gap{n}.ts"))), [1; 4], "the others once");
}

#[tokio::test]
async fn the_buffer_rewinds_and_goes_back_to_live() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let mut live = s.tuning.stream(&watching.key, None).unwrap();
    // A minute of the feed, a second at a time. The feed comes in real
    // time, not by the clock, so each second waits for it, to have a
    // keyframe however slow the machine.
    for _ in 0..60 {
        s.clock.advance(Duration::from_secs(1));
        s.wrote(&sam, watching.session).await;
        while let Ok(Some(_)) = tokio::time::timeout(Duration::from_millis(1), live.next()).await {}
    }
    let state = s.tuning.state_of(sam.profile, watching.session).unwrap();
    assert!(state.bounds.held_ms >= 55_000, "held {}", state.bounds.held_ms);
    // A reader that reads what came is live. A millisecond a second may
    // not have read it all where files are slow to read (Windows): read on
    // until it has, not for a fixed time.
    let caught_up = async {
        loop {
            let state = s.tuning.state_of(sam.profile, watching.session).unwrap();
            if state.behind_ms < 2_000 {
                return;
            }
            live.next().await.unwrap().unwrap();
        }
    };
    if tokio::time::timeout(Duration::from_secs(5), caught_up).await.is_err() {
        let state = s.tuning.state_of(sam.profile, watching.session).unwrap();
        panic!("never live: {}", state.behind_ms);
    }
    drop(live);

    // Paused 30 s, then on from there.
    let mut back = s.tuning.stream(&watching.key, Some(30_000)).unwrap();
    back.next().await.unwrap().unwrap();
    let state = s.tuning.state_of(sam.profile, watching.session).unwrap();
    assert!((28_000..=32_000).contains(&state.behind_ms), "behind {}", state.behind_ms);
    drop(back);

    // Back to live.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut live = s.tuning.stream(&watching.key, None).unwrap();
    live.next().await.unwrap().unwrap();
    let state = s.tuning.state_of(sam.profile, watching.session).unwrap();
    assert!(state.behind_ms < 2_000, "live again: {}", state.behind_ms);

    // Someone joining starts at live.
    let kid = viewer(2, false, "Kid");
    let joined = s.watch(&kid, news, 2).await.unwrap();
    let mut theirs = s.tuning.stream(&joined.key, None).unwrap();
    theirs.next().await.unwrap().unwrap();
    assert!(s.tuning.state_of(kid.profile, joined.session).unwrap().behind_ms < 2_000);
}

#[tokio::test]
async fn a_tuner_lingers_20_seconds_and_stops_at_once_on_purpose() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let mut ended = s.tuning.endings();

    // A player that goes quiet: its session ends after 20 s, then its tuner.
    let watching = s.watch(&sam, news, 1).await.unwrap();
    s.later(Duration::from_secs(10)).await;
    s.tuning
        .report(sam.profile, watching.session, Report { state: PlayState::Playing, behind_ms: None, small: None })
        .unwrap();
    s.later(Duration::from_secs(15)).await;
    assert_eq!(s.tuning.sessions(), 1, "a report keeps it");
    s.later(Duration::from_secs(6)).await;
    assert_eq!(s.tuning.sessions(), 0);
    assert_eq!(ended.recv().await.unwrap().reason, EndReason::Gone);
    assert!(matches!(
        s.tuning.report(
            sam.profile,
            watching.session,
            Report { state: PlayState::Playing, behind_ms: None, small: None }
        ),
        Err(Gone::Ended(EndReason::Gone))
    ));
    assert_eq!(s.tuning.tuners(), 1, "the tuner lingers");
    assert_eq!(s.open("News"), 1);
    s.later(Duration::from_secs(19)).await;
    assert_eq!(s.tuning.tuners(), 1);
    s.later(Duration::from_secs(2)).await;
    until("the tuner stopped", || s.tuning.tuners() == 0 && s.open("News") == 0).await;

    // A reader keeps a session without reports.
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let reading = s.tuning.stream(&watching.key, None).unwrap();
    s.later(Duration::from_secs(60)).await;
    assert_eq!(s.tuning.sessions(), 1);
    drop(reading);

    // Left on purpose: stopped at once.
    s.tuning.leave(sam.profile, watching.session, true).unwrap();
    until("stopped at once", || s.tuning.tuners() == 0 && s.open("News") == 0).await;
}

#[tokio::test]
async fn changing_channel_ends_the_last_and_a_film_ends_the_channel() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 2, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let first = s.watch(&sam, news, 1).await.unwrap();
    let second = s.watch(&sam, films, 1).await.unwrap();
    assert!(matches!(s.tuning.stream(&first.key, None), Err(Gone::Ended(EndReason::Replaced))));
    assert_eq!(s.tuning.sessions(), 1);
    assert!(s.tuning.end_device(sam.profile, Uuid::from_u128(1)));
    assert!(matches!(s.tuning.stream(&second.key, None), Err(Gone::Ended(EndReason::Replaced))));
}

#[tokio::test]
async fn a_stream_read_twice_stays_watched_while_either_is_read() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");

    // As a TV's player starts: the stream opened twice, one read on, the
    // other let go; either may be the one kept.
    for keep_first in [true, false] {
        let watching = s.watch(&sam, news, 1).await.unwrap();
        let mut first = s.tuning.stream(&watching.key, None).unwrap();
        let mut second = s.tuning.stream(&watching.key, None).unwrap();
        assert!(first.next().await.is_some() && second.next().await.is_some());
        let (mut kept, other) = if keep_first { (first, second) } else { (second, first) };
        drop(other);
        // The read kept holds the session, and with it the connection,
        // with no report, long past when a quiet one ends.
        s.later(Duration::from_secs(60)).await;
        let state = s.tuning.state_of(sam.profile, watching.session).unwrap();
        assert_eq!(state.state, PlayState::Playing, "keep_first: {keep_first}");
        assert!(kept.next().await.is_some());
        assert_eq!(s.open("News"), 1);
        drop(kept);
        s.later(Duration::from_secs(21)).await;
        assert!(matches!(s.tuning.state_of(sam.profile, watching.session), Err(Gone::Ended(EndReason::Gone))));
    }
}

#[tokio::test]
async fn asking_to_watch_ends_what_the_device_watched_before() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 3, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    let tv = s.watch(&sam, news, 1).await.unwrap();
    let phone = s.watch(&sam, news, 2).await.unwrap();
    let kids = s.watch(&kid, news, 1).await.unwrap();
    let mut tv_reading = s.tuning.stream(&tv.key, None).unwrap();
    let mut phone_reading = s.tuning.stream(&phone.key, None).unwrap();
    let mut kids_reading = s.tuning.stream(&kids.key, None).unwrap();

    // The TV changes channel: what it read ends with its session, though
    // others still watch the channel, rather than play on uncounted. The
    // phone's and another profile's on a device of the same id stay.
    let changed = s.watch(&sam, films, 1).await.unwrap();
    assert!(matches!(s.tuning.state_of(sam.profile, tv.session), Err(Gone::Ended(EndReason::Replaced))));
    assert!(ends(&mut tv_reading).await);
    assert!(phone_reading.next().await.is_some());
    assert!(kids_reading.next().await.is_some());
    assert!(s.tuning.state_of(sam.profile, changed.session).is_ok());

    // Stopped from Activity, the phone's read ends too.
    let note = playback::StopNote { by: "Owner".into(), message: None };
    assert!(s.tuning.stop(phone.session, note));
    assert!(ends(&mut phone_reading).await);
    assert!(kids_reading.next().await.is_some(), "the kid's goes on");
}

#[tokio::test]
async fn a_zap_that_fails_leaves_the_channel_playing() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 2, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let first = s.watch(&sam, news, 1).await.unwrap();

    // Films is offline: News goes on, on the device.
    s.mode("Films", Mode::Fail);
    assert!(matches!(s.watch(&sam, films, 1).await, Err(TuneError::Offline)));
    assert!(s.tuning.stream(&first.key, None).is_ok(), "the channel it watched goes on");
    assert_eq!(s.tuning.sessions_of(sam.profile), vec![first.session]);

    // Films plays, with one connection: the device's is let go for it, and
    // News ends as Films starts.
    s.limit(p, 1, 0).await;
    s.mode("Films", Mode::Play);
    let second = s.watch(&sam, films, 1).await.unwrap();
    assert_eq!(second.channel.name, "Films");
    assert!(matches!(s.tuning.stream(&first.key, None), Err(Gone::Ended(EndReason::Replaced))));
    assert_eq!(s.tuning.sessions_of(sam.profile), vec![second.session]);
}

#[tokio::test]
async fn of_two_channel_changes_at_once_on_a_device_the_later_one_asked_stays() {
    // Only a failing test waits this long: a feed slow to start is let go
    // by the test, not by tuning's waits.
    let long = Duration::from_secs(60);
    let s = setup_timed(None, Timings { first_bytes: long, stall: long, tune_wait: long, ..timings() }).await;
    let entries = [("News", "news.uk"), ("Films", "films.uk"), ("Sport", "sport.uk"), ("Kids", "kids.uk")];
    let p = s.provider("a", &entries).await;
    s.limit(p, 4, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sport, kids) = (s.channel("Sport").await, s.channel("Kids").await);
    let sam = viewer(1, false, "Sam");
    let tuning = || s.tuning.clone();

    // The later one plays first: the earlier one, slow to start, is
    // refused when it does, and leaves the later one playing.
    s.mode("News", Mode::Slow);
    let earlier = tokio::spawn({
        let tuning = tuning();
        let asked = watch(&sam, news, 1);
        async move { tuning.watch(asked).await }
    });
    until("News was asked for", || s.asked("News") == 1).await;
    let later = s.watch(&sam, films, 1).await.unwrap();
    assert!(!earlier.is_finished(), "News hasn't started");
    s.mode("News", Mode::Play);
    assert!(matches!(earlier.await.unwrap(), Err(TuneError::Ended(EndReason::Replaced))));
    assert_eq!(s.tuning.sessions_of(sam.profile), vec![later.session]);
    assert!(s.tuning.stream(&later.key, None).is_ok(), "Films goes on");

    // The earlier one plays first: it's ended as the later one plays.
    s.mode("Sport", Mode::Slow);
    s.mode("Kids", Mode::Slow);
    let watching = |channel| {
        let tuning = tuning();
        let asked = watch(&sam, channel, 1);
        tokio::spawn(async move { tuning.watch(asked).await })
    };
    let earlier = watching(sport);
    until("Sport was asked for", || s.asked("Sport") == 1).await;
    let later = watching(kids);
    until("Kids was asked for", || s.asked("Kids") == 1).await;
    s.mode("Sport", Mode::Play);
    let earlier = earlier.await.unwrap().unwrap();
    assert_eq!(earlier.channel.name, "Sport");
    assert!(!later.is_finished(), "Kids hasn't started");
    s.mode("Kids", Mode::Play);
    let later = later.await.unwrap().unwrap();
    assert_eq!(later.channel.name, "Kids");
    assert!(matches!(s.tuning.stream(&earlier.key, None), Err(Gone::Ended(EndReason::Replaced))));
    assert_eq!(s.tuning.sessions_of(sam.profile), vec![later.session]);
}

#[tokio::test]
async fn what_a_casts_device_plays_goes_on_as_a_later_change_takes_an_earlier_ones_connection() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk"), ("Sport", "sport.uk")]).await;
    s.limit(p, 2, 0).await;
    let (news, films, sport) = (s.channel("News").await, s.channel("Films").await, s.channel("Sport").await);
    let sam = viewer(1, false, "Sam");
    let plays = s.watch(&sam, news, 1).await.unwrap().session;
    // A change the device is still loading: the caster ends what plays there.
    let change = |channel, uncounted| Watch { replaces: Some(plays), uncounted, ..watch(&sam, channel, 1) };
    let earlier = s.tuning.watch(change(films, vec![plays])).await.unwrap().session;
    assert_eq!(s.tuning.sessions_of(sam.profile).len(), 2);
    let later = s.tuning.watch(change(sport, vec![plays, earlier])).await.unwrap().session;
    assert_eq!(s.tuning.ended_why(earlier), Some(EndReason::Replaced));
    assert_eq!(s.tuning.session_ids(), [plays, later].into());
}

#[tokio::test]
async fn a_change_asked_for_before_the_one_that_plays_gives_way_though_it_comes_to_be_tuned_later() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let (first, second) = (s.tuning.asks(), s.tuning.asks());
    let change = |channel, asked| Watch { asked: Some(asked), ..watch(&sam, channel, 1) };
    let plays = s.tuning.watch(change(films, second)).await.unwrap().session;
    let got = s.tuning.watch(change(news, first)).await;
    assert!(matches!(got, Err(TuneError::Ended(EndReason::Replaced))), "{got:?}");
    assert_eq!(s.tuning.sessions_of(sam.profile), [plays]);
}

#[tokio::test]
async fn a_channel_still_starting_lets_its_connection_go_to_something_else_asked_for_later_there() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, alex) = (viewer(1, false, "Sam"), viewer(2, false, "Alex"));
    s.mode("News", Mode::Hang);
    s.mode("Films", Mode::Hang);
    let (first, film) = (s.tuning.asks(), s.tuning.asks());
    let change = |channel| Watch { asked: Some(first), ..watch(&sam, channel, 1) };
    let (got, ()) = tokio::join!(s.tuning.watch(change(news)), async {
        until("it's starting", || s.open("News") == 1).await;
        // Another's, on another device, isn't the film's to end.
        s.tuning.give_way(alex.profile, Uuid::from_u128(1), film, None).await;
        s.tuning.give_way(sam.profile, Uuid::from_u128(2), film, None).await;
        assert_eq!(s.open("News"), 1);
        s.tuning.give_way(sam.profile, Uuid::from_u128(1), film, None).await;
        until("its connection is let go", || s.open("News") == 0).await;
    });
    assert!(matches!(got, Err(TuneError::Ended(EndReason::Replaced))), "{got:?}");
    // One asked for before it, and heard of after, takes no connection.
    let got = s.tuning.watch(change(films)).await;
    assert!(matches!(got, Err(TuneError::Ended(EndReason::Replaced))), "{got:?}");
    assert_eq!(s.asked("Films"), 0);
    assert_eq!(s.tuning.tuners(), 0);
}

#[tokio::test]
async fn what_gives_way_on_a_device_ends_its_sessions_there_at_once_but_the_one_it_plays() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")]).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let there = s.tuning.watch(watch(&sam, news, 1)).await.unwrap().session;
    let elsewhere = s.tuning.watch(watch(&sam, news, 2)).await.unwrap().session;
    let film = s.tuning.asks();
    s.tuning.give_way(sam.profile, Uuid::from_u128(1), film, Some(there)).await;
    assert_eq!(s.tuning.ended_why(there), None);
    let gone = s.tuning.give_way(sam.profile, Uuid::from_u128(1), film, None);
    // Out of the profile's streams before its connection is let go.
    assert_eq!(s.tuning.sessions_of(sam.profile), [elsewhere]);
    gone.await;
    assert_eq!(s.open("News"), 1, "still watched elsewhere");
}

#[tokio::test]
async fn a_later_change_of_channel_stopped_first_still_keeps_the_earlier_one_from_playing() {
    let long = Duration::from_secs(60);
    let s = setup_timed(None, Timings { first_bytes: long, stall: long, tune_wait: long, ..timings() }).await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 4, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    s.mode("News", Mode::Slow);
    let earlier = tokio::spawn({
        let tuning = s.tuning.clone();
        let asked = watch(&sam, news, 1);
        async move { tuning.watch(asked).await }
    });
    until("News was asked for", || s.asked("News") == 1).await;
    // The later one plays, and the viewer stops it, before News starts.
    let later = s.watch(&sam, films, 1).await.unwrap();
    s.tuning.leave(sam.profile, later.session, true).unwrap();
    s.mode("News", Mode::Play);
    assert!(matches!(earlier.await.unwrap(), Err(TuneError::Ended(EndReason::Replaced))), "stopped means stopped");
    assert!(s.tuning.sessions_of(sam.profile).is_empty());
    // Another device of the profile's isn't held back by it.
    s.watch(&sam, news, 2).await.unwrap();
}

#[tokio::test]
async fn activity_shows_live_sessions_with_their_channel() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let mut changes = s.tuning.changes();
    let watching = s.watch(&sam, news, 1).await.unwrap();
    assert_eq!(changes.recv().await.unwrap().session(), watching.session);
    let sessions = s.tuning.activity().await;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].channel.name, "News");
    assert_eq!(sessions[0].profile, sam.profile);
    assert_eq!(sessions[0].client.device, "Device 1");
    let note = playback::StopNote { by: "Owner".into(), message: Some("Bedtime".into()) };
    assert!(s.tuning.stop(watching.session, note.clone()));
    assert!(matches!(s.tuning.stream(&watching.key, None), Err(Gone::Ended(EndReason::Stopped(n))) if n == note));
    assert!(s.tuning.activity().await.is_empty());
}

/// An HLS feed whose sound is a rendition of its own: what's tuned has
/// both, the sound joined into the picture's stream.
#[tokio::test]
async fn an_hls_feed_with_its_sound_apart_is_joined() {
    let s = setup().await;
    let video_pmt = video_only_pmt();
    let segment = [fake::pat(), video_pmt, fake::keyframe(1), fake::frame(), fake::frame()].concat();
    let audio = [id3(90_000), adts(&[1; 200]), adts(&[2; 200])].concat();
    let media = |ext: &str| {
        let mut text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n".to_owned();
        for n in 1..=3 {
            let _ = write!(text, "#EXTINF:2,\n{ext}{n}.{}\n", if ext == "v" { "ts" } else { "aac" });
        }
        text.into_bytes()
    };
    let mut files = HashMap::new();
    files.insert(
        "master.m3u8".to_owned(),
        b"#EXTM3U\n\
          #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aac\",NAME=\"English\",DEFAULT=YES,URI=\"audio.m3u8\"\n\
          #EXT-X-STREAM-INF:BANDWIDTH=2000000,AUDIO=\"aac\"\n\
          video.m3u8\n"
            .to_vec(),
    );
    files.insert("video.m3u8".to_owned(), media("v"));
    files.insert("audio.m3u8".to_owned(), media("a"));
    for n in 1..=3 {
        files.insert(format!("v{n}.ts"), segment.clone());
        files.insert(format!("a{n}.aac"), audio.clone());
    }
    s.feeds.files.lock().unwrap().extend(files);
    let p = s.hls_provider("hls", "master.m3u8").await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let mut stream = s.tuning.stream(&watching.key, None).unwrap();
    // The tables, then the last segment from its keyframe.
    let mut got = Vec::new();
    while got.len() < 188 * 6 {
        let chunk = tokio::time::timeout(Duration::from_secs(15), stream.next()).await.unwrap().unwrap().unwrap();
        got.extend_from_slice(&chunk);
    }
    let sound = got
        .as_chunks::<188>()
        .0
        .iter()
        .filter(|p| ts::packet_pid(*p) != fake::VIDEO_PID && ts::packet_pid(*p) > fake::PMT_PID)
        .any(|p| ts::payload(p).is_some_and(|pes| pes.starts_with(&[0, 0, 1, 0xc0])));
    assert!(sound, "the rendition's sound is in the stream");
}

/// A PMT naming H.264 video alone.
fn video_only_pmt() -> Vec<u8> {
    let [vh, vl] = fake::VIDEO_PID.to_be_bytes();
    let body = [0, 1, 0xc1, 0, 0, 0xe0 | vh, vl, 0xf0, 0, 0x1b, 0xe0 | vh, vl, 0xf0, 0];
    let length = u8::try_from(body.len() + 4).unwrap();
    let mut section = vec![0, 2, 0xb0, length];
    section.extend(body);
    let crc = crc32(&section[1..]);
    section.extend(crc.to_be_bytes());
    fake::packet(fake::PMT_PID, true, None, &section)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04c1_1db7 } else { crc << 1 };
        }
    }
    crc
}

fn adts(payload: &[u8]) -> Vec<u8> {
    let length = 7 + payload.len();
    let mut frame = vec![
        0xff,
        0xf1,
        0x40 | (3 << 2),
        0x80 | u8::try_from(length >> 11).unwrap(),
        u8::try_from((length >> 3) & 0xff).unwrap(),
        (u8::try_from(length & 7).unwrap() << 5) | 0x1f,
        0xfc,
    ];
    frame.extend_from_slice(payload);
    frame
}

fn id3(pts: u64) -> Vec<u8> {
    let mut frame = b"com.apple.streaming.transportStreamTimestamp\0".to_vec();
    frame.extend_from_slice(&pts.to_be_bytes());
    let mut tag = b"ID3\x04\0\0".to_vec();
    let size = u8::try_from(10 + frame.len()).unwrap();
    tag.extend_from_slice(&[0, 0, 0, size]);
    tag.extend_from_slice(b"PRIV");
    tag.extend_from_slice(&[0, 0, 0, u8::try_from(frame.len()).unwrap(), 0, 0]);
    tag.extend_from_slice(&frame);
    tag
}

#[tokio::test]
async fn a_session_counts_against_its_profiles_streams_with_its_plays() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 3, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let limited =
        |device: u128, channel: Uuid, most: usize| Watch { streams: Some(most), ..watch(&sam, channel, device) };
    // A film plays on device 9, read as each session starts.
    let film = Uuid::from_u128(900);
    s.tuning.set_plays(Arc::new(Films(vec![(sam.profile, Uuid::from_u128(9), film)])));
    let first = s.tuning.watch(limited(1, news, 3)).await.unwrap();

    // A channel and a film are two: a third is refused, naming them.
    let Err(TuneError::StreamsLimit(holding)) = s.tuning.watch(limited(2, films, 2)).await else {
        panic!("over the limit")
    };
    assert_eq!(holding, vec![first.session, film]);
    assert!(s.tuning.stream(&first.key, None).is_ok(), "what plays goes on");
    assert_eq!(s.tuning.tuners(), 1, "no tuner started for it");
    // Asked before anything ends for it, the same.
    assert!(
        matches!(s.tuning.fits(sam.profile, Uuid::from_u128(2), 2), Err(TuneError::StreamsLimit(h)) if h.len() == 2)
    );
    assert!(s.tuning.fits(sam.profile, Uuid::from_u128(9), 2).is_ok(), "the film on the device ends");
    // The film on the device it starts on doesn't count: it ends.
    s.tuning.watch(limited(9, films, 2)).await.unwrap();

    // The channel on the device it starts on doesn't count: it ends.
    let changed = s.tuning.watch(limited(1, films, 3)).await.unwrap();
    // Nor does the session it replaces, nor that one while it goes on.
    let moved = s.tuning.watch(Watch { replaces: Some(changed.session), ..limited(2, news, 3) }).await.unwrap();
    assert_eq!(s.tuning.sessions_of(sam.profile).len(), 3, "the one replaced goes on");

    // What playback counts: the sessions but the one on the device and the
    // one giving way.
    assert_eq!(
        s.tuning.streams_of(sam.profile, Uuid::from_u128(2)),
        vec![
            s.tuning
                .sessions_of(sam.profile)
                .into_iter()
                .find(|id| *id != moved.session && *id != changed.session)
                .unwrap()
        ]
    );
    assert_eq!(s.tuning.streams_of(sam.profile, Uuid::from_u128(3)).len(), 2);
    assert!(s.tuning.streams_of(Uuid::from_u128(5), Uuid::from_u128(3)).is_empty());
}

#[tokio::test]
async fn what_ends_as_a_session_plays_is_left_out_of_its_count() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 3, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let film = Uuid::from_u128(900);
    s.tuning.set_plays(Arc::new(Films(vec![(sam.profile, Uuid::from_u128(9), film)])));
    let first = s.tuning.watch(watch(&sam, news, 1)).await.unwrap();
    // A cast: a device of its own, counted again as it starts with the
    // film, but what moves to it.
    let cast = |uncounted: Vec<Uuid>| Watch { streams: Some(2), uncounted, ..watch(&sam, films, 7) };
    let Err(TuneError::StreamsLimit(holding)) = s.tuning.watch(cast(Vec::new())).await else {
        panic!("over the limit")
    };
    assert_eq!(holding, vec![first.session, film]);
    s.tuning.watch(cast(vec![first.session])).await.unwrap();
}

/// Plays, as the test sets them: each with its device.
struct Films(Vec<(Uuid, Uuid, Uuid)>);

impl playback::OtherStreams for Films {
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        self.0.iter().filter(|(p, d, _)| *p == profile && *d != device).map(|(.., s)| *s).collect()
    }
}

/// Playback's count, held by the test as a film starting would.
struct Counted(playback::StreamsCount);

impl playback::OtherStreams for Counted {
    fn streams_of(&self, _: Uuid, _: Uuid) -> Vec<Uuid> {
        Vec::new()
    }

    fn counting(&self) -> Option<playback::StreamsCount> {
        Some(self.0.clone())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_starts_in_the_count_it_shares_with_plays() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let count = playback::StreamsCount::default();
    s.tuning.set_plays(Arc::new(Counted(count.clone())));
    // A film counting and starting, a second long: the channel waits for it.
    let (held, holding) = std::sync::mpsc::channel();
    let counted = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let film = {
        let (count, counted) = (count.clone(), counted.clone());
        std::thread::spawn(move || {
            let _held = count.hold();
            held.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(1));
            counted.store(true, Ordering::SeqCst);
        })
    };
    holding.recv().unwrap();
    s.tuning.watch(Watch { streams: Some(3), ..watch(&sam, news, 1) }).await.unwrap();
    assert!(counted.load(Ordering::SeqCst), "started once the film was counted");
    film.join().unwrap();
    assert_eq!(s.tuning.sessions(), 1);
}

/// What each profile sees of Live TV, as the test sets it.
#[derive(Default)]
struct Access(Mutex<HashMap<Uuid, Result<Option<Seeing>, String>>>);

impl Allowed for Access {
    fn seeing<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Seeing>, String>> + Send + 'a>> {
        let now = self.0.lock().unwrap().get(&profile).cloned().unwrap_or(Ok(Some(Seeing { profile, groups: None })));
        Box::pin(std::future::ready(now))
    }
}

#[tokio::test]
async fn a_session_its_profile_may_no_longer_watch_ends_though_its_player_never_reports() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 2, 0).await;
    let news = s.channel("News").await;
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    assert_eq!(s.tuning.end_revoked().await, 0, "none without the profiles' access");
    let access = Arc::new(Access::default());
    s.tuning.set_allowed(access.clone());
    let sams = s.watch(&sam, news, 1).await.unwrap();
    let kids = s.watch(&kid, news, 2).await.unwrap();
    // Read, never reported.
    let mut reading = s.tuning.stream(&sams.key, None).unwrap();
    assert_eq!(s.tuning.end_revoked().await, 0, "both allowed");

    // Unreadable, it goes on: a limit that can't be read isn't revoked.
    access.0.lock().unwrap().insert(sam.profile, Err("the database is busy".into()));
    assert_eq!(s.tuning.end_revoked().await, 0);
    // Live TV turned off for Sam: Sam's ends, the kid's goes on.
    access.0.lock().unwrap().insert(sam.profile, Ok(None));
    assert_eq!(s.tuning.end_revoked().await, 1);
    assert!(matches!(s.tuning.stream(&sams.key, None), Err(Gone::Ended(EndReason::NotAllowed))));
    assert!(s.tuning.state_of(kid.profile, kids.session).is_ok());
    // What Sam was reading ends too, though the kid keeps the channel.
    assert!(ends(&mut reading).await);
    // The channel's group no longer the kid's.
    access.0.lock().unwrap().insert(kid.profile, Ok(Some(Seeing { profile: kid.profile, groups: Some(Vec::new()) })));
    assert_eq!(s.tuning.end_revoked().await, 1);
    assert!(matches!(s.tuning.state_of(kid.profile, kids.session), Err(Gone::Ended(EndReason::NotAllowed))));
}

#[tokio::test]
async fn whats_said_as_a_channel_ends_goes_by_the_channels_the_profile_sees() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let access = Arc::new(Access::default());
    s.tuning.set_allowed(access.clone());
    // Sam's profile sees every group and Kim's none; Ned's can't be read.
    // The owner's is an administrator's; Eve's no longer is.
    let (sam, kim, ned) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"), viewer(4, false, "Ned"));
    let (owner, eve) = (viewer(3, true, "Owner"), viewer(6, true, "Eve"));
    {
        let mut access = access.0.lock().unwrap();
        access.insert(kim.profile, Ok(Some(Seeing { profile: kim.profile, groups: Some(Vec::new()) })));
        access.insert(ned.profile, Err("the database is busy".into()));
        access.insert(eve.profile, Ok(Some(Seeing { profile: eve.profile, groups: Some(Vec::new()) })));
    }
    let watchers = [(&sam, Some("Films")), (&kim, None), (&ned, None), (&owner, Some("Films")), (&eve, None)];
    let hold = async |watchers: &[(&Viewer, Option<&str>)]| {
        let mut held = Vec::new();
        for (n, (who, _)) in watchers.iter().enumerate() {
            held.push(s.watch(who, news, n as u128 + 1).await.unwrap().session);
        }
        held
    };
    let check = |held: &[Uuid], watchers: &[(&Viewer, Option<&str>)]| {
        for (session, (who, named)) in held.iter().zip(watchers) {
            match s.tuning.state_of(who.profile, *session) {
                Err(Gone::Ended(EndReason::TakenOver { channel, .. } | EndReason::Recording { channel })) => {
                    assert_eq!(channel.as_deref(), *named, "{}", who.name);
                }
                state => panic!("{}: {state:?}", who.name),
            }
        }
    };

    // Taken over by an administrator, which nobody may do to another.
    let held = hold(&watchers[..3]).await;
    let ana = viewer(5, true, "Ana");
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&ana, films, 9).await else { panic!("a connection free") };
    let mut taking = watch(&ana, films, 9);
    taking.take_over = Some(busy[0].connection);
    let taken = s.tuning.watch(taking).await.unwrap();
    check(&held, &watchers[..3]);

    // Taken for a recording.
    s.tuning.leave(ana.profile, taken.session, true).unwrap();
    let held = hold(&watchers).await;
    let _recording = s.tuning.record(films).await.unwrap();
    check(&held, &watchers);
}

/// Lets a session go as the first profile's access is read.
struct LeavesAsRead(Mutex<Option<(Tuning, Uuid, Uuid)>>);

impl Allowed for LeavesAsRead {
    fn seeing<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Seeing>, String>> + Send + 'a>> {
        if let Some((tuning, who, session)) = self.0.lock().unwrap().take() {
            tuning.leave(who, session, true).unwrap();
        }
        Box::pin(std::future::ready(Ok(Some(Seeing { profile, groups: None }))))
    }
}

#[tokio::test]
async fn a_connection_let_go_as_its_taken_over_is_the_takers() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, ana) = (viewer(1, false, "Sam"), viewer(2, true, "Ana"));
    let held = s.watch(&sam, news, 1).await.unwrap();
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&ana, films, 2).await else { panic!("a connection free") };
    s.tuning.set_allowed(Arc::new(LeavesAsRead(Mutex::new(Some((s.tuning.clone(), sam.profile, held.session))))));
    let mut taking = watch(&ana, films, 2);
    taking.take_over = Some(busy[0].connection);
    s.tuning.watch(taking).await.unwrap();
}

#[tokio::test]
async fn a_connection_someone_is_still_joining_isnt_anyones_to_take() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    s.tuning.set_allowed(Arc::new(Access::default()));
    s.mode("News", Mode::Hang);
    let joining = tokio::spawn({
        let (tuning, taking) = (s.tuning.clone(), watch(&viewer(3, true, "Owner"), news, 1));
        async move { tuning.watch(taking).await }
    });
    until("the owner's joining", || s.open("News") == 1).await;
    let sam = viewer(1, false, "Sam");
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&sam, films, 2).await else { panic!("a connection free") };
    let mut taking = watch(&sam, films, 2);
    taking.take_over = Some(busy[0].connection);
    assert!(matches!(s.tuning.watch(taking).await, Err(TuneError::NotYours)));
    assert!(!joining.is_finished());
    joining.abort();
}

/// Asks for each channel at once, on a device of its own each, and waits
/// until `feed`'s connection is open: none has its session yet.
async fn starting(
    s: &Setup,
    provider: Uuid,
    feed: &str,
    watches: Vec<Watch>,
) -> Vec<tokio::task::JoinHandle<Result<Watching, TuneError>>> {
    s.mode(feed, Mode::Slow);
    let count = watches.len();
    let asked: Vec<_> = watches
        .into_iter()
        .map(|watch| {
            let tuning = s.tuning.clone();
            tokio::spawn(async move { tuning.watch(watch).await })
        })
        .collect();
    until("the channel is starting for each", || {
        s.open(feed) == 1 && s.tuning.in_use(provider).iter().any(|c| c.viewers.len() == count)
    })
    .await;
    asked
}

#[tokio::test]
async fn a_connection_a_channel_is_still_starting_on_is_said_and_taken_over_as_one_watched() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid, owner) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"), viewer(3, true, "Owner"));
    // Kid may no longer watch: no channel is named to them.
    let access = Access::default();
    access.0.lock().unwrap().insert(kid.profile, Ok(None));
    s.tuning.set_allowed(Arc::new(access));
    let started = starting(&s, p, "News", vec![watch(&sam, news, 1), watch(&kid, news, 2)]).await;

    // Held for both, who are said to be starting, and no member's to take.
    let ana = viewer(4, false, "Ana");
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&ana, films, 4).await else { panic!("a connection free") };
    let mut said: Vec<_> = busy[0].viewers.iter().map(|v| (v.name.as_str(), v.starting)).collect();
    said.sort_unstable();
    assert_eq!(said, [("Kid", true), ("Sam", true)]);
    assert!(!busy[0].can_take_over && !busy[0].recording);
    let mut taking = watch(&ana, films, 4);
    taking.take_over = Some(busy[0].connection);
    assert!(matches!(s.tuning.watch(taking).await, Err(TuneError::NotYours)));

    // An administrator may, and each is told who did, and what for where
    // their profile sees it.
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&owner, films, 3).await else { panic!("a connection free") };
    assert!(busy[0].can_take_over, "an administrator, from members");
    let mut taking = watch(&owner, films, 3);
    taking.take_over = Some(busy[0].connection);
    assert_eq!(s.tuning.watch(taking).await.unwrap().channel.name, "Films");
    for (start, named) in started.into_iter().zip([Some("Films"), None]) {
        match start.await.unwrap() {
            Err(TuneError::Ended(EndReason::TakenOver { by, channel, .. })) => {
                assert_eq!((by.as_str(), channel.as_deref()), ("Owner", named));
            }
            other => panic!("{other:?}"),
        }
    }
    until("News's connection closed", || s.open("News") == 0).await;
    assert_eq!(s.tuning.sessions(), 1, "only the owner's");
}

#[tokio::test]
async fn a_channel_still_starting_gives_way_to_a_recording_and_to_its_own_viewer() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    s.tuning.set_allowed(Arc::new(Access::default()));
    let sam = viewer(1, false, "Sam");

    // Their own start on another device is theirs to take, and told so.
    let started = starting(&s, p, "News", vec![watch(&sam, news, 1)]).await;
    let Err(TuneError::NoConnectionFree(busy)) = s.watch(&sam, films, 2).await else { panic!("free") };
    assert!(busy[0].can_take_over, "only they hold it");
    let mut taking = watch(&sam, films, 2);
    taking.take_over = Some(busy[0].connection);
    let taken = s.tuning.watch(taking).await.unwrap();
    for start in started {
        match start.await.unwrap() {
            Err(TuneError::Ended(why)) => assert_eq!(why.as_str(), "taken_over"),
            other => panic!("{other:?}"),
        }
    }
    s.tuning.leave(sam.profile, taken.session, true).unwrap();
    until("every connection closed", || s.open("News") == 0 && s.open("Films") == 0).await;

    let started = starting(&s, p, "News", vec![watch(&sam, news, 1)]).await;
    let _recording = s.tuning.record(films).await.unwrap();
    for start in started {
        match start.await.unwrap() {
            Err(TuneError::Ended(EndReason::Recording { channel })) => assert_eq!(channel.as_deref(), Some("Films")),
            other => panic!("{other:?}"),
        }
    }
}

/// Whether a start gave way to a later change of channel on its device.
fn gave_way(start: &Result<Watching, TuneError>) -> bool {
    matches!(start, Err(TuneError::Ended(EndReason::Replaced)))
}

#[tokio::test]
async fn a_devices_own_start_gives_way_to_the_channel_it_changes_to() {
    let s = setup().await;
    let entries = [("News", "news.uk"), ("Films", "films.uk"), ("Sport", "sport.uk")];
    let p = s.provider("a", &entries).await;
    s.limit(p, 1, 0).await;
    let (news, films, sport) = (s.channel("News").await, s.channel("Films").await, s.channel("Sport").await);
    let sam = viewer(1, false, "Sam");

    // Two changes in a row, neither channel started: only the last plays, on
    // the one connection.
    let first = starting(&s, p, "News", vec![watch(&sam, news, 1)]).await.remove(0);
    let second = starting(&s, p, "Films", vec![watch(&sam, films, 1)]).await.remove(0);
    let playing = s.watch(&sam, sport, 1).await.unwrap();
    assert!(gave_way(&first.await.unwrap()) && gave_way(&second.await.unwrap()));
    until("the others' connections closed", || s.open("News") + s.open("Films") == 0).await;
    assert_eq!(s.tuning.sessions_of(sam.profile), [playing.session]);
    assert_eq!((s.tuning.tuners(), s.tuning.in_use(p).len(), s.open("Sport")), (1, 1, 1));
    s.tuning.leave(sam.profile, playing.session, true).unwrap();
    until("the connection is back", || s.tuning.in_use(p).is_empty()).await;
}

#[tokio::test]
async fn a_start_gives_way_only_to_its_own_device_and_only_when_no_one_else_holds_it() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    // The same account's other profile.
    let other = Viewer { profile: Uuid::from_u128(999), ..sam.clone() };
    let refused = async |who: &Viewer, device| {
        let answer = s.watch(who, films, device).await.map(|w| w.session);
        assert!(matches!(answer, Err(TuneError::NoConnectionFree(_))), "{} {device}: {answer:?}", who.profile);
    };

    let alone = starting(&s, p, "News", vec![watch(&sam, news, 1)]).await;
    refused(&sam, 2).await;
    refused(&other, 1).await;
    refused(&kid, 1).await;
    // Another starts it too: Sam's device no longer holds it alone.
    let joined = starting(&s, p, "News", vec![watch(&kid, news, 2)]).await;
    until("Kid waits for it too", || s.tuning.in_use(p)[0].viewers.len() == 2).await;
    refused(&sam, 1).await;
    s.mode("News", Mode::Play);
    for start in alone.into_iter().chain(joined) {
        start.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn a_start_that_finishes_just_as_it_gives_way_ends_with_its_connection() {
    let s = setup().await;
    let a = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(a, 1, 0).await;
    // Films' other feed, whose provider is asked its connections once the
    // first's are looked at.
    let list = format!("#EXTM3U\n#EXTINF:-1 tvg-id=\"films.uk\",Films Two\n{}/s/FilmsTwo.ts\n", s.base);
    let b = s.serve_as("says", "b", &list).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let first = starting(&s, a, "News", vec![watch(&sam, news, 1)]).await.remove(0);

    SAYS_HELD.lock().unwrap().push(b);
    let second = tokio::spawn({
        let (tuning, asked) = (s.tuning.clone(), watch(&sam, films, 1));
        async move { tuning.watch(asked).await }
    });
    until("News was looked at", || SAYS_ASKED_BY.lock().unwrap().contains(&b)).await;
    s.mode("News", Mode::Play);
    let first = first.await.unwrap().unwrap();
    SAYS_HELD.lock().unwrap().retain(|held| *held != b);

    let second = second.await.unwrap().unwrap();
    assert!(matches!(s.tuning.state_of(sam.profile, first.session), Err(Gone::Ended(EndReason::Replaced))));
    until("News's connection closed", || s.open("News") == 0).await;
    assert_eq!(s.tuning.sessions_of(sam.profile), [second.session]);
    assert_eq!((s.tuning.tuners(), s.tuning.in_use(a).len() + s.tuning.in_use(b).len()), (1, 1));
}

#[tokio::test]
async fn a_start_gives_way_before_the_channel_the_device_still_watches() {
    let s = setup().await;
    let entries = [("News", "news.uk"), ("Films", "films.uk"), ("Sport", "sport.uk")];
    let p = s.provider("a", &entries).await;
    s.limit(p, 2, 0).await;
    let (news, films, sport) = (s.channel("News").await, s.channel("Films").await, s.channel("Sport").await);
    let sam = viewer(1, false, "Sam");
    let watched = s.watch(&sam, news, 1).await.unwrap();
    s.mode("Sport", Mode::Fail);
    // Which of the two is found first isn't settled: tried a few times.
    for _ in 0..8 {
        let start = starting(&s, p, "Films", vec![watch(&sam, films, 1)]).await.remove(0);
        // The channel it changes to isn't on air: News goes on.
        assert!(matches!(s.watch(&sam, sport, 1).await, Err(TuneError::Offline)));
        assert!(gave_way(&start.await.unwrap()));
        assert_eq!(s.tuning.sessions_of(sam.profile), [watched.session]);
        until("Films' connection closed", || s.open("Films") == 0).await;
    }
}

#[tokio::test]
async fn a_tuner_failing_over_never_takes_the_connection_a_background_retry_holds() {
    let s = setup().await;
    let a = s.provider("a", &[("News", "news.uk")]).await;
    let b = s.provider("b", &[("News Two", "news.uk")]).await;
    s.limit(a, 1, 0).await;
    s.limit(b, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    // Both offline, then the first plays again.
    s.mode("News", Mode::Fail);
    s.mode("NewsTwo", Mode::Fail);
    assert!(matches!(s.watch(&sam, news, 1).await, Err(TuneError::Offline)));
    s.mode("News", Mode::Play);
    let watching = s.watch(&sam, news, 1).await.unwrap();
    assert_eq!(s.open("News"), 1);

    // The second's feed is tried again in the background, holding its
    // provider's one connection while it waits for bytes.
    s.mode("NewsTwo", Mode::Hang);
    let asked = s.asked("NewsTwo");
    let retrying = tokio::spawn({
        let tuning = s.tuning.clone();
        async move { tuning.retry_offline().await }
    });
    until("the retry holds it", || s.open("NewsTwo") == 1).await;
    // The first fails meanwhile: there's no connection to move to.
    s.mode("News", Mode::Fail);
    until("offline", || {
        matches!(s.tuning.state_of(sam.profile, watching.session), Err(Gone::Ended(EndReason::Offline)))
    })
    .await;
    assert_eq!(s.asked("NewsTwo"), asked + 1, "only the retry asked it");
    retrying.await.unwrap();
    until("let go after", || s.open("NewsTwo") == 0).await;
}

#[tokio::test]
async fn buffers_left_behind_are_taken_away_without_holding_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("live");
    for n in 0..3 {
        let left = cache.join(format!("left-{n}"));
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join("0.ts"), vec![0u8; 4096]).unwrap();
    }
    std::fs::write(cache.join("stray"), b"x").unwrap();
    let s = setup().await;
    let _tuning = Tuning::new(s.live.clone(), cache.clone(), None, timings());
    until("taken away", || std::fs::read_dir(&cache).unwrap().next().is_none()).await;
    assert!(cache.is_dir(), "the folder itself stays");
    // Nothing there, nothing to do.
    let _again = Tuning::new(s.live.clone(), dir.path().join("none"), None, timings());
}

#[tokio::test]
async fn a_player_says_when_it_plays_in_the_small_player() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    s.limit(p, 1, 0).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let (sam, kid) = (viewer(1, false, "Sam"), viewer(2, false, "Kid"));
    let watching = s.watch(&sam, news, 1).await.unwrap();
    let small_now = || async {
        let Err(TuneError::NoConnectionFree(busy)) = s.watch(&kid, films, 2).await else { panic!("a connection free") };
        let activity = s.tuning.activity().await;
        assert_eq!(activity[0].small, busy[0].viewers[0].small, "Activity says it as the busy card does");
        busy[0].viewers[0].small
    };
    assert!(!small_now().await);

    let mut changes = s.tuning.changes();
    let report = |small| Report { state: PlayState::Playing, behind_ms: None, small };
    s.tuning.report(sam.profile, watching.session, report(Some(true))).unwrap();
    assert_eq!(changes.recv().await.unwrap().session(), watching.session, "a change Activity hears");
    assert!(small_now().await, "the small player, said after it started");
    s.tuning.report(sam.profile, watching.session, report(None)).unwrap();
    assert!(small_now().await, "left out, it stays");
    s.tuning.report(sam.profile, watching.session, report(Some(false))).unwrap();
    assert!(!small_now().await);
}

#[tokio::test]
async fn providers_say_their_own_limit_and_who_holds_each_connection() {
    let s = setup().await;
    let a = s.provider("a", &[("News", "news.uk"), ("Films", "films.uk"), ("Kids", "kids.uk")]).await;
    s.limit(a, 3, 0).await;
    let b = s
        .serve_as("says", "b", &format!("#EXTM3U\n#EXTINF:-1 tvg-id=\"sport.uk\",Sport\n{}/s/Sport.ts\n", s.base))
        .await;
    let (news, films, kids) = (s.channel("News").await, s.channel("Films").await, s.channel("Kids").await);
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    s.watch(&sam, news, 1).await.unwrap();
    s.watch(&kim, news, 2).await.unwrap();
    s.watch(&sam, news, 3).await.unwrap();
    // Another profile of the same name is another viewer.
    s.watch(&viewer(5, false, "Kim"), news, 5).await.unwrap();
    let _recording = s.tuning.record(films).await.unwrap();
    // Left, it lingers: no one watches it.
    let kids_watched = s.watch(&kim, kids, 4).await.unwrap();
    s.tuning.leave(kim.profile, kids_watched.session, false).unwrap();

    // A provider's own limit is never waited on: null until asked.
    let before = SAYS_ASKED.load(Ordering::SeqCst);
    let mut providers = s.live.providers().await.unwrap();
    s.tuning.fill(&mut providers);
    assert_eq!(providers.iter().find(|p| p.id == b).unwrap().own_limit, None, "not yet asked");
    // A tune asking meanwhile waits for the background's answer.
    assert_eq!(s.tuning.limit(b, None).await, SAYS);
    for _ in 0..200 {
        s.tuning.fill(&mut providers);
        if providers.iter().any(|p| p.id == b && p.own_limit.is_some()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(SAYS_ASKED.load(Ordering::SeqCst) - before, 1, "asked once, though listed and tuned while it answered");
    let of = |id: Uuid| providers.iter().find(|p| p.id == id).unwrap();
    let uses = |channel: &str, holder, viewers: &[&str]| ConnectionUse {
        channel: Some(channel.into()),
        holder,
        viewers: viewers.iter().map(|v| (*v).to_owned()).collect(),
    };
    assert_eq!(
        of(a).in_use,
        [
            uses("Films", ConnectionHolder::Recording, &[]),
            uses("Kids", ConnectionHolder::Idle, &[]),
            uses("News", ConnectionHolder::Viewers, &["Kim", "Kim", "Sam"]),
        ]
    );
    assert_eq!((of(a).own_limit, of(a).connection_limit), (None, Some(3)), "an M3U playlist says none");
    assert_eq!((of(b).own_limit, of(b).connection_limit), (Some(i64::from(SAYS)), None));
    assert!(of(b).in_use.is_empty());
    // Its own is what's used, with none set by hand.
    assert_eq!(s.tuning.limit(b, None).await, SAYS);
    assert_eq!(s.tuning.limit(b, Some(2)).await, 2);
    assert_eq!(s.tuning.limit(a, None).await, 1, "one, where neither says");
}

#[tokio::test]
async fn a_provider_that_cant_be_asked_keeps_its_last_limit_and_is_asked_again_soon() {
    let s = setup().await;
    let b = s
        .serve_as("says", "keeps", &format!("#EXTM3U\n#EXTINF:-1 tvg-id=\"sport.uk\",Sport\n{}/s/Sport.ts\n", s.base))
        .await;
    let asked = || SAYS_ASKED_BY.lock().unwrap().iter().filter(|a| **a == b).count();
    assert_eq!(s.tuning.limit(b, None).await, SAYS);

    // Due again, the ask fails: the last limit is kept, not one.
    SAYS_FAILING.lock().unwrap().push(b);
    s.clock.advance(Timings::default().limit_for);
    let before = asked();
    assert_eq!(s.tuning.limit(b, None).await, SAYS, "the last limit it gave");
    assert_eq!(asked() - before, 1);
    // Not asked again at once, but soon.
    s.clock.advance(Duration::from_secs(1));
    assert_eq!(s.tuning.limit(b, None).await, SAYS);
    assert_eq!(asked() - before, 1, "not asked again within the retry");
    s.clock.advance(Timings::default().limit_retry);
    SAYS_FAILING.lock().unwrap().retain(|a| *a != b);
    // Due again while its last ask failed, a tune doesn't wait for it: the
    // last limit, and it's asked again in the background.
    let kept = tokio::time::timeout(Duration::from_millis(190), s.tuning.limit(b, None)).await;
    assert_eq!(kept.expect("not waited on: the provider takes 200 ms"), SAYS);
    for _ in 0..100 {
        if asked() - before == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(asked() - before, 2, "asked again a retry on");
    // Answered (in 200 ms), it's kept the full while again.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    s.clock.advance(Timings::default().limit_retry);
    assert_eq!(s.tuning.limit(b, None).await, SAYS);
    assert_eq!(asked() - before, 2, "an answer is kept a minute");
}

#[tokio::test]
async fn a_provider_that_never_gave_a_limit_is_asked_again_in_the_background() {
    let s = setup().await;
    let c = s
        .serve_as("says", "never", &format!("#EXTM3U\n#EXTINF:-1 tvg-id=\"film.uk\",Film\n{}/s/Film.ts\n", s.base))
        .await;
    SAYS_FAILING.lock().unwrap().push(c);
    assert_eq!(s.tuning.limit(c, None).await, 1, "one, while it has never said");
    // Answering again, it's asked within a retry, with no tune needed.
    SAYS_FAILING.lock().unwrap().retain(|a| *a != c);
    s.clock.advance(Timings::default().limit_retry);
    s.tuning.sweep();
    let mut limit = 0;
    for _ in 0..150 {
        limit = s.tuning.limit(c, None).await;
        if limit == SAYS {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(limit, SAYS, "its own, once it answers: not one");
}

/// A transcoder that makes live channels, as far as tuning asks of one:
/// each picture 2160 lines, made at most as tall as it was asked.
#[derive(Clone, Default)]
struct LiveMaker {
    /// The most lines each live channel was asked for, in the order made.
    made: Arc<Mutex<Vec<Option<u32>>>>,
    /// The live channels ended.
    ended: Arc<Mutex<Vec<String>>>,
    /// Whether it refuses to make one.
    refuses: Arc<AtomicBool>,
    /// Whether it has no slot for a smaller one: found, as the transcoder
    /// does, once its input's read.
    busy: Arc<AtomicBool>,
    /// Whether its answer saying so is lost, as Windows loses one that came
    /// before the connection's reset: its status says it then.
    lost: Arc<AtomicBool>,
    /// The live channels it had no slot for.
    no_slot: Arc<Mutex<Vec<String>>>,
    /// Live channels asked for, made or not.
    asked: Arc<AtomicUsize>,
    /// Held by a test, making a live channel waits for it.
    gate: Arc<tokio::sync::Mutex<()>>,
    /// How often a live channel's state was asked.
    statuses: Arc<AtomicUsize>,
    /// Whether its live channels haven't read the picture yet.
    unread: Arc<AtomicBool>,
    /// Live channels whose input it ends.
    cut: Arc<Mutex<Vec<String>>>,
}

async fn live_maker() -> (playback::Transcoders, LiveMaker) {
    use axum::routing::{post, put};
    use transcoder_api::{LiveCreated, LivePlan, LiveRequest, LiveState, LiveStatus};
    let maker = LiveMaker::default();
    let info = || async {
        axum::Json(transcoder_api::TranscoderInfo {
            name: "bosh-transcoder".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            api_version: transcoder_api::API_VERSION,
            capabilities: transcoder_api::Capabilities::default(),
            ..transcoder_api::TranscoderInfo::default()
        })
    };
    let create = |State(maker): State<LiveMaker>, axum::Json(asked): axum::Json<LiveRequest>| async move {
        maker.asked.fetch_add(1, Ordering::SeqCst);
        drop(maker.gate.lock().await);
        if maker.refuses.load(Ordering::Relaxed) {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        let mut made = maker.made.lock().unwrap();
        made.push(asked.max_height);
        Ok(axum::Json(LiveCreated { id: format!("live{}", made.len()) }))
    };
    let feed = |State(maker): State<LiveMaker>, Path(id): Path<String>, body: Body| async move {
        use futures_util::StreamExt;
        let n: usize = id.trim_start_matches("live").parse().unwrap();
        let smaller = maker.made.lock().unwrap()[n - 1].is_some();
        if smaller && maker.busy.load(Ordering::SeqCst) {
            maker.no_slot.lock().unwrap().push(id);
            if maker.lost.load(Ordering::SeqCst) {
                let cut =
                    futures_util::stream::once(async { Err::<axum::body::Bytes, _>(std::io::Error::other("reset")) });
                return (StatusCode::SERVICE_UNAVAILABLE, Body::from_stream(cut)).into_response();
            }
            let error = serde_json::json!({ "code": "busy", "message": "every transcode slot is taken" });
            return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(error)).into_response();
        }
        let mut body = body.into_data_stream();
        loop {
            tokio::select! {
                item = body.next() => if !matches!(item, Some(Ok(_))) { break },
                () = tokio::time::sleep(Duration::from_millis(20)) => {
                    if maker.cut.lock().unwrap().contains(&id) {
                        break;
                    }
                }
            }
        }
        StatusCode::NO_CONTENT.into_response()
    };
    let status = |State(maker): State<LiveMaker>, Path(id): Path<String>| async move {
        maker.statuses.fetch_add(1, Ordering::SeqCst);
        let read = !maker.unread.load(Ordering::SeqCst);
        let no_slot = maker.no_slot.lock().unwrap().contains(&id);
        axum::Json(LiveStatus {
            id,
            state: if no_slot { LiveState::Failed } else { LiveState::Running },
            error_code: no_slot.then(|| "busy".into()),
            plan: read.then(|| LivePlan {
                video_codec: Some("hevc".into()),
                width: Some(3840),
                height: Some(2160),
                video: "h264_nvenc".into(),
                audio: "aac".into(),
                ..LivePlan::default()
            }),
            ..LiveStatus::default()
        })
    };
    let app = Router::new()
        .route("/v1/info", get(info))
        .route("/v1/live", post(create))
        .route("/v1/live/{id}/input", put(feed))
        .route(
            "/v1/live/{id}",
            get(status).delete(|State(maker): State<LiveMaker>, Path(id): Path<String>| async move {
                maker.ended.lock().unwrap().push(id);
                StatusCode::NO_CONTENT
            }),
        )
        .with_state(maker.clone());
    let base = serve(|_| app).await;
    let url = url::Url::parse(&format!("{base}/")).unwrap();
    let transcoder = playback::Transcoder::connect(url, "a-token-long-enough-to-take").await.unwrap();
    (playback::Transcoders::fixed(transcoder), maker)
}

/// A browser's watch: no raw stream, so HLS, at the screen's size.
fn watch_hls(who: &Viewer, channel: Uuid, device: u128, max_height: Option<u32>) -> Watch {
    Watch {
        plays: Plays { ts: false, video: vec![], audio: vec![], max_height, max_kbps: None },
        ..watch(who, channel, device)
    }
}

/// HLS the transcoder can't make says so, not that there's no transcoder.
#[tokio::test]
async fn hls_the_transcoder_cant_make_is_its_failure() {
    let (transcoders, maker) = live_maker().await;
    maker.refuses.store(true, Ordering::Relaxed);
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let result = s.tuning.watch(watch_hls(&viewer(1, false, "Sam"), channel, 1, None)).await;
    assert!(matches!(result, Err(TuneError::NotConverted(_))), "{result:?}");
}

#[tokio::test]
async fn a_player_that_cant_decode_the_picture_gets_a_smaller_one_apart() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    let browser = s.tuning.watch(watch_hls(&sam, channel, 1, None)).await.unwrap();
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    assert_eq!((browser.delivery, tv.delivery), (Delivery::Hls, Delivery::Hls));
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [None]);

    // Someone else's session isn't theirs to change.
    assert_eq!(s.tuning.smaller(kim.profile, browser.session).await, Err(Gone::NotFound));
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    // Asked again (its answer lost): it has it still.
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));

    // The browser's HLS is a 1080p channel of its own; the TV keeps the channel's.
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live2");
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live2");
    assert_eq!(*maker.made.lock().unwrap(), [None, Some(1080)]);

    // The browser leaves: its smaller channel ends, the TV's plays on.
    s.tuning.leave(sam.profile, browser.session, true).unwrap();
    until("the smaller channel ended", || *maker.ended.lock().unwrap() == ["live2"]).await;
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    // The TV leaves too: the tuner stops, and the channel's own ends.
    s.tuning.leave(kim.profile, tv.session, true).unwrap();
    until("the channel's own ended", || *maker.ended.lock().unwrap() == ["live2", "live1"]).await;
}

#[tokio::test]
async fn a_smaller_screen_joining_gets_a_picture_no_taller_than_it() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (kim, sam) = (viewer(2, false, "Kim"), viewer(1, false, "Sam"));
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    // The channel's picture is 4K: a 720-line laptop joining reads a 720p channel of its own.
    let laptop = s.tuning.watch(watch_hls(&sam, channel, 1, Some(720))).await.unwrap();
    assert_eq!(s.tuning.hls(&laptop.key).await.unwrap().1, "live2");
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [None, Some(720)]);
    // Nothing smaller to give it than what it has.
    assert_eq!(s.tuning.smaller(sam.profile, laptop.session).await, Ok(false));
    // A screen of nearly the same size shares it.
    let lee = viewer(3, false, "Lee");
    let other = s.tuning.watch(watch_hls(&lee, channel, 3, Some(800))).await.unwrap();
    assert_eq!(s.tuning.hls(&other.key).await.unwrap().1, "live2");
    s.tuning.leave(lee.profile, other.session, true).unwrap();
    // It leaves: its channel ends, the TV's plays on.
    s.tuning.leave(sam.profile, laptop.session, true).unwrap();
    until("the laptop's channel ended", || *maker.ended.lock().unwrap() == ["live2"]).await;
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
}

#[tokio::test]
async fn a_viewer_on_a_slow_network_joining_gets_a_picture_it_carries() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (kim, sam) = (viewer(2, false, "Kim"), viewer(1, false, "Sam"));
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, Some(2160))).await.unwrap();
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    // A 4K screen away from home on 5 Mbps: 720p, made from the same buffer.
    let away = Watch {
        plays: Plays { max_kbps: Some(5_000), ..watch_hls(&sam, channel, 1, Some(2160)).plays },
        ..watch_hls(&sam, channel, 1, Some(2160))
    };
    let phone = s.tuning.watch(away).await.unwrap();
    assert_eq!(s.tuning.hls(&phone.key).await.unwrap().1, "live2");
    assert_eq!(*maker.made.lock().unwrap(), [Some(2160), Some(720)]);
    assert_eq!(s.open("SportUHD"), 1, "one tuner for both");
}

#[tokio::test]
async fn the_shared_picture_isnt_held_to_the_first_screen() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, kim, lee) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"), viewer(3, false, "Lee"));
    // A 720-line phone first: a 720p channel.
    let phone = s.tuning.watch(watch_hls(&sam, channel, 1, Some(720))).await.unwrap();
    assert_eq!(s.tuning.hls(&phone.key).await.unwrap().1, "live1");
    // A 4K TV after it: the channel's own, at its own size.
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, Some(2160))).await.unwrap();
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live2");
    assert_eq!(s.tuning.hls(&phone.key).await.unwrap().1, "live1");
    // A screen taller than the picture reads the TV's: nothing more is made.
    let big = s.tuning.watch(watch_hls(&lee, channel, 3, Some(4320))).await.unwrap();
    assert_eq!(s.tuning.hls(&big.key).await.unwrap().1, "live2");
    assert_eq!(*maker.made.lock().unwrap(), [Some(720), None]);
}

#[tokio::test]
async fn screens_that_fit_the_whole_picture_share_one_channel() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    // The first, before the picture is known: a channel at its screen's size.
    let tv = s.tuning.watch(watch_hls(&sam, channel, 1, Some(2160))).await.unwrap();
    // The picture is 2160 lines: that channel makes all of it, and the next reads it.
    let big = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    assert_eq!(s.tuning.hls(&big.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [Some(2160)]);
}

#[tokio::test]
async fn a_picture_no_taller_than_1080_lines_has_nothing_smaller() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let sam = viewer(1, false, "Sam");
    // Made for a 1080-line screen: the channel's picture is no taller.
    let watching = s.tuning.watch(watch_hls(&sam, channel, 1, Some(1080))).await.unwrap();
    assert_eq!(s.tuning.smaller(sam.profile, watching.session).await, Ok(false));
    assert_eq!(s.tuning.hls(&watching.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [Some(1080)]);
}

#[tokio::test]
async fn without_a_transcoder_there_is_nothing_smaller() {
    let s = setup().await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, channel, 1).await.unwrap();
    assert_eq!(s.tuning.smaller(sam.profile, watching.session).await, Ok(false));
    s.tuning.leave(sam.profile, watching.session, true).unwrap();
    assert!(matches!(s.tuning.smaller(sam.profile, watching.session).await, Err(Gone::Ended(EndReason::Left))));
}

#[tokio::test]
async fn a_player_alone_on_a_channel_moves_to_its_own_1080p_feed() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport"), ("Sport FHD", "sport")]).await;
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
    let page = s.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap();
    assert_eq!(page.items.len(), 1, "one channel of both feeds");
    let channel = page.items[0].id;
    let sam = viewer(1, false, "Sam");
    let browser = s.tuning.watch(watch_hls(&sam, channel, 1, None)).await.unwrap();
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live1");
    until("the 4K feed plays", || s.open("SportUHD") == 1).await;
    s.two_minutes_on(&[(&sam, browser.session)]).await;
    let held = s.tuning.state_of(sam.profile, browser.session).unwrap().bounds.held_ms;
    assert!(held >= 120_000, "the buffer held {held} ms");

    // Alone on the tuner: it moves to the 1080p feed, and nothing is made smaller.
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    until("the 1080p feed plays alone", || s.open("SportFHD") == 1 && s.open("SportUHD") == 0).await;
    until("the channel's HLS of the 4K feed ended", || *maker.ended.lock().unwrap() == ["live1"]).await;
    // Read again, its HLS is made again, the channel's own, from the 1080p feed.
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live2");
    assert_eq!(*maker.made.lock().unwrap(), [None, None]);
    // Its bar holds only what came since.
    let held = s.tuning.state_of(sam.profile, browser.session).unwrap().bounds.held_ms;
    assert!(held < 120_000, "it offers {held} ms its channel doesn't hold");
    // Asked again (its answer lost): it has it, and nothing more is made.
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    assert_eq!(*maker.made.lock().unwrap(), [None, None]);
    assert_eq!(s.open("SportFHD"), 1);
}

#[tokio::test]
async fn a_feed_is_chosen_for_the_network_as_well_as_the_screen() {
    let s = setup().await;
    s.provider("P", &[("Sport UHD", "sport"), ("Sport FHD", "sport"), ("Sport HD", "sport")]).await;
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
    let channel = s.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap().items[0].id;
    let sam = viewer(1, false, "Sam");
    let tv = |max_kbps| {
        let plays = Plays { max_height: Some(2160), max_kbps, ..watch(&sam, channel, 1).plays };
        Watch { plays, ..watch(&sam, channel, 1) }
    };
    // A 4K TV on a network that carries 5 Mbps: the 720p feed.
    let w = s.tuning.watch(tv(Some(5_000))).await.unwrap();
    until("the 720p feed plays", || s.open("SportHD") == 1).await;
    s.tuning.leave(sam.profile, w.session, true).unwrap();
    until("let go", || s.open("SportHD") == 0).await;
    // 10 Mbps carries 1080p.
    let w = s.tuning.watch(tv(Some(10_000))).await.unwrap();
    until("the 1080p feed plays", || s.open("SportFHD") == 1).await;
    s.tuning.leave(sam.profile, w.session, true).unwrap();
    until("let go", || s.open("SportFHD") == 0).await;
    // A network not known: the screen's.
    s.tuning.watch(tv(None)).await.unwrap();
    until("the 4K feed plays", || s.open("SportUHD") == 1).await;
}

#[tokio::test]
async fn a_player_moved_to_the_1080p_feed_gets_a_smaller_picture_once_that_feed_fails_over() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport"), ("Sport FHD", "sport")]).await;
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
    let channel = s.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap().items[0].id;
    let sam = viewer(1, false, "Sam");
    let browser = s.tuning.watch(watch_hls(&sam, channel, 1, None)).await.unwrap();
    until("the 4K feed plays", || s.open("SportUHD") == 1).await;
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    until("the 1080p feed plays", || s.open("SportFHD") == 1 && s.open("SportUHD") == 0).await;
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live2");

    // The 1080p feed fails: the tuner goes back to the 4K one.
    s.mode("SportFHD", Mode::Fail);
    until("back on the 4K feed", || s.open("SportUHD") == 1).await;
    // Asked again, it isn't taken as having its picture: it's made smaller.
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    s.tuning.hls(&browser.key).await.unwrap();
    assert_eq!(maker.made.lock().unwrap().last(), Some(&Some(1080)), "a smaller channel made for it");
}

#[tokio::test]
async fn a_shared_channel_keeps_its_feed_and_makes_the_picture_smaller() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport"), ("Sport FHD", "sport")]).await;
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
    let channel = s.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap().items[0].id;
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    let browser = s.tuning.watch(watch_hls(&sam, channel, 1, None)).await.unwrap();
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    until("the 4K feed plays", || s.open("SportUHD") == 1).await;
    s.two_minutes_on(&[(&sam, browser.session), (&kim, tv.session)]).await;
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live2");
    assert_eq!(*maker.made.lock().unwrap(), [None, Some(1080)]);
    assert_eq!((s.open("SportUHD"), s.asked("SportFHD")), (1, 0), "Kim's picture isn't changed for Sam");
    let held = s.tuning.state_of(sam.profile, browser.session).unwrap().bounds.held_ms;
    assert!(held < 120_000, "the smaller channel holds only what came since: {held} ms");
}

#[tokio::test]
async fn the_home_counts_what_it_watches_for_a_week() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Films", "films.uk"), ("Kids", "kids.uk")]).await;
    let (news, films, kids) = (s.channel("News").await, s.channel("Films").await, s.channel("Kids").await);
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    let most = Filter { watched_most: true, ..Filter::default() };
    let names = |page: live::ChannelPage| page.items.into_iter().map(|c| c.name).collect::<Vec<_>>();
    let seeing = Seeing { profile: Uuid::from_u128(3), groups: None };
    assert!(names(s.live.channels_for(&seeing, &most, None, 4).await.unwrap()).is_empty());
    // Watched two minutes, then left.
    let watched = |who: &Viewer, channel: Uuid| {
        let who = who.clone();
        let s = &s;
        async move {
            let w = s.watch(&who, channel, 1).await.unwrap();
            s.two_minutes_on(&[(&who, w.session)]).await;
            s.tuning.leave(who.profile, w.session, true).unwrap();
            s.tuning.count_plays().await;
        }
    };

    // Two in the home watch Films, one News: the home's count, whoever asks.
    watched(&sam, films).await;
    watched(&kim, films).await;
    watched(&sam, news).await;
    // Kids flicked past, under a minute: not counted.
    let w = s.watch(&kim, kids, 2).await.unwrap();
    s.later(Duration::from_secs(15)).await;
    s.tuning.leave(kim.profile, w.session, true).unwrap();
    s.tuning.count_plays().await;
    let page = s.live.channels_for(&seeing, &most, None, 4).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(names(page), ["Films", "News"], "watched most first, Kids never");

    // A week on, News again: what's older than a week no longer counts.
    s.clock.advance(Duration::from_secs(8 * 86_400));
    watched(&sam, news).await;
    assert_eq!(names(s.live.channels_for(&seeing, &most, None, 4).await.unwrap()), ["News"]);

    // Merged into another channel, its plays count for that one.
    s.live.merge(&[films, news]).await.unwrap();
    let page = s.live.channels_for(&seeing, &most, None, 4).await.unwrap();
    assert_eq!(page.items.iter().map(|c| c.id).collect::<Vec<_>>(), [films]);
}

#[tokio::test]
async fn a_channel_watched_still_counts_once_it_has_lasted_a_minute() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk")]).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let most = Filter { watched_most: true, ..Filter::default() };
    let seeing = Seeing { profile: Uuid::from_u128(3), groups: None };
    let counted = || async { s.live.channels_for(&seeing, &most, None, 4).await.unwrap().total };
    let w = s.watch(&sam, news, 1).await.unwrap();
    s.tuning.count_plays().await;
    assert_eq!(counted().await, 0, "just started");
    s.two_minutes_on(&[(&sam, w.session)]).await;
    s.tuning.count_plays().await;
    assert_eq!(counted().await, 1, "counted while it plays");
    // Once: watching on, and leaving, it isn't counted again.
    s.two_minutes_on(&[(&sam, w.session)]).await;
    s.tuning.leave(sam.profile, w.session, true).unwrap();
    s.tuning.count_plays().await;
    let plays: i64 = sqlx::query_scalar("SELECT SUM(plays) FROM live_plays").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(plays, 1);
}

#[tokio::test]
async fn a_player_gone_is_counted_for_what_it_watched_not_for_how_long_it_was_kept() {
    let s = setup().await;
    s.provider("a", &[("News", "news.uk"), ("Films", "films.uk")]).await;
    let (news, films) = (s.channel("News").await, s.channel("Films").await);
    let sam = viewer(1, false, "Sam");
    let plays = || async {
        sqlx::query_scalar::<_, i64>("SELECT IFNULL(SUM(plays), 0) FROM live_plays")
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    // Played 40 s, then its player went: kept till the sweep ends it, but
    // watched under a minute.
    let w = s.watch(&sam, news, 1).await.unwrap();
    for _ in 0..4 {
        let report = Report { state: PlayState::Playing, behind_ms: None, small: None };
        s.tuning.report(sam.profile, w.session, report).unwrap();
        s.later(Duration::from_secs(10)).await;
    }
    s.later(Duration::from_secs(15)).await;
    s.later(Duration::from_secs(10)).await;
    assert!(s.tuning.state_of(sam.profile, w.session).is_err(), "ended as gone");
    s.tuning.count_plays().await;
    assert_eq!(plays().await, 0);

    // Watched two minutes, and its channel merged into another meanwhile:
    // the play counts for that one.
    let w = s.watch(&sam, films, 2).await.unwrap();
    s.two_minutes_on(&[(&sam, w.session)]).await;
    s.live.merge(&[news, films]).await.unwrap();
    s.tuning.count_plays().await;
    let counted: Vec<(Uuid, i64)> =
        sqlx::query_as("SELECT channel_id, plays FROM live_plays").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(counted, [(news, 1)]);
}

#[tokio::test]
async fn a_play_counts_for_the_channel_of_the_feed_playing() {
    let s = setup().await;
    s.provider("P", &[("Sport UHD", "sport"), ("Sport FHD", "sport")]).await;
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
    let channel = s.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap().items[0].id;
    let sam = viewer(1, false, "Sam");
    let w = s.watch(&sam, channel, 1).await.unwrap();
    until("the 1080p feed plays", || s.open("SportFHD") == 1).await;
    // The 1080p feed fails: the tuner fails over to the 4K one.
    s.mode("SportFHD", Mode::Fail);
    until("the 4K feed plays", || s.open("SportUHD") == 1).await;
    s.two_minutes_on(&[(&sam, w.session)]).await;
    // The 4K feed is split off into a channel of its own meanwhile: the
    // play counts for that one, as it's what played.
    let (provider, feed): (Uuid, String) =
        sqlx::query_as("SELECT provider, feed_id FROM live_feeds WHERE name = 'Sport UHD'")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    let split = s.live.split(provider, &feed).await.unwrap();
    s.tuning.count_plays().await;
    let counted: Vec<(Uuid, i64)> =
        sqlx::query_as("SELECT channel_id, plays FROM live_plays").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(counted, [(split.id, 1)]);
}

#[tokio::test]
async fn a_switch_of_profile_stops_its_channel_on_the_device() {
    let s = setup().await;
    let p = s.provider("a", &[("News", "news.uk")]).await;
    s.limit(p, 1, 0).await;
    let news = s.channel("News").await;
    let sam = viewer(1, false, "Sam");
    let watching = s.watch(&sam, news, 1).await.unwrap();
    until("it plays", || s.open("News") == 1).await;
    assert_eq!(s.tuning.leave_device(sam.profile, Uuid::from_u128(2)), 0, "another device's is left");
    assert_eq!(s.tuning.leave_device(sam.profile, Uuid::from_u128(1)), 1);
    assert!(matches!(s.tuning.state_of(sam.profile, watching.session), Err(Gone::Ended(EndReason::Left))));
    // On purpose: the connection is free at once.
    until("the connection let go", || s.open("News") == 0).await;
}

#[tokio::test]
async fn the_picture_is_asked_once_a_tuner_and_again_once_it_fails_over() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport"), ("Sport 4K", "sport")]).await;
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };
    let channel = s.live.channels_for(&seeing, &Filter::default(), None, 200).await.unwrap().items[0].id;
    let (kim, sam, lee) = (viewer(2, false, "Kim"), viewer(1, false, "Sam"), viewer(3, false, "Lee"));
    s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    until("the first feed plays", || s.open("SportUHD") == 1).await;
    s.tuning.watch(watch_hls(&sam, channel, 1, Some(720))).await.unwrap();
    let asked = maker.statuses.load(Ordering::SeqCst);
    assert!(asked > 0, "asked once a channel's made");
    s.tuning.watch(watch_hls(&lee, channel, 3, Some(720))).await.unwrap();
    assert_eq!(maker.statuses.load(Ordering::SeqCst), asked, "kept on the tuner");

    // Failed over to another feed: its picture may be another's.
    s.mode("SportUHD", Mode::Fail);
    until("on the next feed", || s.open("Sport4K") == 1).await;
    let ann = viewer(4, false, "Ann");
    s.tuning.watch(watch_hls(&ann, channel, 4, Some(720))).await.unwrap();
    assert!(maker.statuses.load(Ordering::SeqCst) > asked, "asked again");
}

#[tokio::test]
async fn a_second_screen_in_a_tuners_first_seconds_waits_for_the_picture_to_share_its_channel() {
    let (transcoders, maker) = live_maker().await;
    maker.unread.store(true, Ordering::SeqCst);
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    let tv = s.tuning.watch(watch_hls(&sam, channel, 1, None)).await.unwrap();
    // The transcoder reads the picture a moment later.
    let unread = maker.unread.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        unread.store(false, Ordering::SeqCst);
    });
    // A 4K screen: the whole picture, from the channel's own.
    let big = s.tuning.watch(watch_hls(&kim, channel, 2, Some(2160))).await.unwrap();
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    assert_eq!(s.tuning.hls(&big.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [None], "no second full-size channel");
}

#[tokio::test]
async fn a_smaller_picture_the_transcoder_cant_make_falls_back_to_the_channels_own() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (kim, sam, lee) = (viewer(2, false, "Kim"), viewer(1, false, "Sam"), viewer(3, false, "Lee"));
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");

    // A 720-line laptop while its slots are all busy: its channel fails as
    // its input's read, and it reads the channel's own.
    maker.busy.store(true, Ordering::SeqCst);
    let laptop = s.tuning.watch(watch_hls(&sam, channel, 1, Some(720))).await.unwrap();
    until("the laptop's channel failed", || maker.ended.lock().unwrap().contains(&"live2".to_owned())).await;
    assert_eq!(s.tuning.hls(&laptop.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [None, Some(720)]);
    // Nor is one of that size made for a while.
    let phone = s.tuning.watch(watch_hls(&lee, channel, 3, Some(720))).await.unwrap();
    assert_eq!(s.tuning.hls(&phone.key).await.unwrap().1, "live1");
    assert_eq!(*maker.made.lock().unwrap(), [None, Some(720)]);

    // A while later, with a slot free, it's made again.
    maker.busy.store(false, Ordering::SeqCst);
    s.clock.advance(Duration::from_secs(61));
    let ann = viewer(4, false, "Ann");
    let tablet = s.tuning.watch(watch_hls(&ann, channel, 4, Some(720))).await.unwrap();
    assert_eq!(s.tuning.hls(&tablet.key).await.unwrap().1, "live3");
}

#[tokio::test]
async fn a_smaller_picture_the_transcoder_cant_make_before_the_channels_own_makes_that() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, lee) = (viewer(1, false, "Sam"), viewer(3, false, "Lee"));
    // Its answer lost, as Windows loses it: the channel's status says why.
    maker.busy.store(true, Ordering::SeqCst);
    maker.lost.store(true, Ordering::SeqCst);
    let laptop = s.tuning.watch(watch_hls(&sam, channel, 1, Some(720))).await.unwrap();
    until("the laptop's channel failed", || maker.ended.lock().unwrap().contains(&"live1".to_owned())).await;
    assert_eq!(s.tuning.hls(&laptop.key).await.unwrap().1, "live2");
    // Another the same size reads it too, rather than failing again.
    let phone = s.tuning.watch(watch_hls(&lee, channel, 3, Some(720))).await.unwrap();
    assert_eq!(s.tuning.hls(&phone.key).await.unwrap().1, "live2");
    assert_eq!(*maker.made.lock().unwrap(), [Some(720), None]);
}

#[tokio::test]
async fn a_live_channel_made_for_a_request_canceled_meanwhile_is_ended() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let sam = viewer(1, false, "Sam");
    let gate = maker.gate.clone().lock_owned().await;
    let tuning = s.tuning.clone();
    let watching = tokio::spawn(async move { tuning.watch(watch_hls(&sam, channel, 1, None)).await });
    until("the live channel is asked for", || maker.asked.load(Ordering::SeqCst) == 1).await;
    watching.abort();
    drop(gate);
    until("the channel made for no one ended", || *maker.ended.lock().unwrap() == ["live1"]).await;
}

#[tokio::test]
async fn a_smaller_channel_ends_with_its_last_viewer_while_no_transcoder_is_connected() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders.clone())).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (kim, sam) = (viewer(2, false, "Kim"), viewer(1, false, "Sam"));
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    let laptop = s.tuning.watch(watch_hls(&sam, channel, 1, Some(720))).await.unwrap();
    assert_eq!(s.tuning.hls(&laptop.key).await.unwrap().1, "live2");

    // The transcoder restarting: none is connected as the laptop leaves.
    let connected = transcoders.current();
    transcoders.set(None);
    s.tuning.leave(sam.profile, laptop.session, true).unwrap();
    until("the laptop's channel ended", || *maker.ended.lock().unwrap() == ["live2"]).await;
    transcoders.set(connected);
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
}

#[tokio::test]
async fn a_read_racing_a_smaller_picture_reads_the_new_channel() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    // A 1440-line screen: a channel of its own, as the picture is 2160.
    let browser = s.tuning.watch(watch_hls(&sam, channel, 1, Some(1440))).await.unwrap();
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live1");
    // Another of that size joins and leaves: the picture is known by now.
    let other = s.tuning.watch(watch_hls(&kim, channel, 2, Some(1440))).await.unwrap();
    s.tuning.leave(kim.profile, other.session, true).unwrap();

    // Its channel's input ends: the next read makes it again, held back.
    maker.cut.lock().unwrap().push("live1".into());
    until("its channel ended", || *maker.ended.lock().unwrap() == ["live1"]).await;
    let gate = maker.gate.clone().lock_owned().await;
    let tuning = s.tuning.clone();
    let key = browser.key.clone();
    let read = tokio::spawn(async move { tuning.hls(&key).await.map(|(_, id)| id) });
    until("made again", || maker.asked.load(Ordering::SeqCst) == 2).await;
    // Meanwhile its player asks for a smaller picture.
    assert_eq!(s.tuning.smaller(sam.profile, browser.session).await, Ok(true));
    drop(gate);
    assert_eq!(read.await.unwrap().unwrap(), "live3", "the read retries the new channel");
    assert_eq!(*maker.made.lock().unwrap(), [Some(1440), Some(1440), Some(1080)]);
    until("the one made for no one ended", || maker.ended.lock().unwrap().contains(&"live2".to_owned())).await;
}

#[tokio::test]
async fn every_reader_of_a_shared_channel_made_again_holds_only_what_came_since() {
    let (transcoders, maker) = live_maker().await;
    let s = setup_with(Some(transcoders)).await;
    s.provider("P", &[("Sport UHD", "sport")]).await;
    let channel = s.channel("Sport UHD").await;
    let (sam, kim) = (viewer(1, false, "Sam"), viewer(2, false, "Kim"));
    let browser = s.tuning.watch(watch_hls(&sam, channel, 1, None)).await.unwrap();
    let tv = s.tuning.watch(watch_hls(&kim, channel, 2, None)).await.unwrap();
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live1");
    until("the feed plays", || s.open("SportUHD") == 1).await;
    s.two_minutes_on(&[(&sam, browser.session), (&kim, tv.session)]).await;
    for (who, id) in [(&sam, browser.session), (&kim, tv.session)] {
        let held = s.tuning.state_of(who.profile, id).unwrap().bounds.held_ms;
        assert!(held >= 120_000, "the buffer held {held} ms");
    }

    // Its input ends, and one read makes it again: both hold what came since.
    maker.cut.lock().unwrap().push("live1".into());
    until("its channel ended", || *maker.ended.lock().unwrap() == ["live1"]).await;
    assert_eq!(s.tuning.hls(&browser.key).await.unwrap().1, "live2");
    for (who, id) in [(&sam, browser.session), (&kim, tv.session)] {
        let held = s.tuning.state_of(who.profile, id).unwrap().bounds.held_ms;
        assert!(held < 120_000, "it offers {held} ms its channel doesn't hold");
    }
    assert_eq!(s.tuning.hls(&tv.key).await.unwrap().1, "live2");
}
