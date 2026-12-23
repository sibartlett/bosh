//! Tuning (live.md#tuning): watching a channel. A viewer's session joins
//! the channel's running tuner, or starts one on the best feed with a
//! connection free; every viewer of a channel shares its tuner, its one
//! connection and its pause buffer. A feed that fails gives way to the
//! next; a feed that gives nothing is offline until it plays, tried again
//! in the background.
//!
//! A session lives while its stream is read or its player reports: one
//! that goes quiet for [`Timings::linger`] ends. A tuner with no viewers
//! lingers as long, then stops; one whose last viewer left on purpose
//! stops at once.

mod buffer;
pub mod connections;
mod feeds;
mod tuner;

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use context::Context;
use live_api::{LiveProvider, Quality, provider_of};
use playback::quality::QualityId;
use playback::{Client, LiveChange, PlayState, StopNote, Transcoder, Transcoders};
use tokio::sync::{Notify, broadcast, watch};
use uuid::Uuid;

pub use buffer::{Bounds, From};
use buffer::{Buffer, Reader};
use connections::{Decision, Holder, InUse, Watcher, decide, may_take_over};
use feeds::FeedRow;
pub(crate) use feeds::OnAir;
pub use feeds::{ChannelRow, Now};
use tuner::{Hls, Tuner, TunerState};

use crate::{ConnectionHolder, ConnectionUse, Live, Seeing};

/// How long tuning waits, and how often it tries.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// A session no one reads or reports for this long ends; a tuner no
    /// one watches for this long stops.
    pub linger: Duration,
    /// A connection that sends nothing for this long is made again.
    pub stall: Duration,
    /// How long a provider may take to answer a tune.
    pub tune_wait: Duration,
    /// How long a new viewer waits for a starting feed's first bytes.
    pub first_bytes: Duration,
    /// The wait before a broken connection is made again, doubled each
    /// time.
    pub backoff: Duration,
    /// Connections made to a feed before the next is tried.
    pub attempts: u32,
    /// How often sessions and tuners are looked over.
    pub sweep_every: Duration,
    /// How often feeds that didn't play are tried again.
    pub retry_every: Duration,
    /// How long a provider's connection limit is kept.
    pub limit_for: Duration,
    /// How soon a provider whose limit couldn't be asked is asked again:
    /// meanwhile, the last limit it gave is kept.
    pub limit_retry: Duration,
    /// How often sessions are checked against their profiles' Live TV
    /// access and groups ([`Tuning::set_allowed`]).
    pub allowed_every: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            linger: Duration::from_secs(20),
            stall: Duration::from_secs(15),
            tune_wait: Duration::from_secs(15),
            first_bytes: Duration::from_secs(15),
            backoff: Duration::from_millis(500),
            attempts: 5,
            sweep_every: Duration::from_secs(1),
            retry_every: Duration::from_secs(600),
            limit_for: Duration::from_secs(60),
            limit_retry: Duration::from_secs(5),
            allowed_every: Duration::from_secs(10),
        }
    }
}

/// How long a session choosing a tuner's live channel waits for the
/// picture another of its live channels is reading, and how often it asks.
const PICTURE_WAIT: Duration = Duration::from_secs(5);
const PICTURE_EVERY: Duration = Duration::from_millis(100);

/// How long a smaller live channel the transcoder had no slot for isn't
/// made again: its sessions read the channel's own meanwhile.
const NO_SLOT_FOR: Duration = Duration::from_secs(60);

/// How long a feed that didn't play is given to send, tried again.
const RETRY_WAIT: Duration = Duration::from_secs(5);

/// The most lines a picture has whose player asked for a smaller one
/// ([`Tuning::smaller`]).
pub const SMALLER: u32 = 1080;

/// Ended sessions remembered, so their player learns why.
const ENDED_KEPT: usize = 512;
const ENDED_FOR: Duration = Duration::from_secs(600);
/// A session counts for the home's Watched most once it has lasted this
/// long: a quick flick through the channels doesn't.
const PLAYED_AFTER: Duration = Duration::from_secs(60);
/// Sessions ended uncounted kept for [`Tuning::count_plays`] at most.
const TO_COUNT_AT_MOST: usize = 4096;

/// Who watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub account: Uuid,
    pub profile: Uuid,
    pub admin: bool,
    /// The profile's name, for whoever it takes a connection from.
    pub name: String,
}

/// What a device plays, for choosing how a channel is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plays {
    /// It plays MPEG-TS as it comes.
    pub ts: bool,
    /// The codecs it plays, by FFmpeg's names (`h264`, `aac`).
    pub video: Vec<String>,
    pub audio: Vec<String>,
    /// The most lines its screen shows.
    pub max_height: Option<u32>,
    /// What its network carries, kbit/s, where that's known: the network's
    /// memory away from home, or what a Jellyfin app says it streams at
    /// most.
    pub max_kbps: Option<u32>,
}

impl Plays {
    /// The most lines a feed chosen for it should have: no more than its
    /// screen shows, nor than its network carries at the fixed qualities'
    /// bitrates (playback.md#quality), 480 where it carries less than
    /// all of them.
    fn fits_lines(&self) -> Option<u32> {
        let carried = self
            .max_kbps
            .map(|kbps| QualityId::ALL.iter().filter(|q| q.kbps() <= kbps).map(|q| q.lines()).max().unwrap_or(480));
        [self.max_height, carried].into_iter().flatten().min()
    }
}

/// What of a channel the device doesn't play as it comes, by FFmpeg's
/// names (`eac3`): nothing known where the device takes no raw stream or
/// the channel's codecs haven't come yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unplayed {
    pub video: Option<&'static str>,
    pub audio: Option<&'static str>,
}

impl Unplayed {
    fn of(plays: &Plays, codecs: Option<live_api::ts::Codecs>) -> Self {
        let Some(codecs) = codecs.filter(|_| plays.ts) else {
            return Self::default();
        };
        let unplayed = |codec: Option<&'static str>, plays: &[String]| codec.filter(|c| !plays.iter().any(|p| p == c));
        Self { video: unplayed(codecs.video, &plays.video), audio: unplayed(codecs.audio, &plays.audio) }
    }
}

/// Asking to watch a channel.
#[derive(Debug, Clone)]
pub struct Watch {
    pub viewer: Viewer,
    pub channel: Uuid,
    /// The device: one thing plays on it at a time.
    pub device: Uuid,
    pub client: Client,
    pub address: Option<IpAddr>,
    /// The small player (live.md#the-small-player).
    pub small: bool,
    pub plays: Plays,
    /// A connection to take over, from [`TuneError::NoConnectionFree`].
    pub take_over: Option<Uuid>,
    /// A session of the same profile's this one takes the place of: a cast
    /// changing channel, or a channel moving to a device. Its connection
    /// counts as free when only it holds it, and it goes on until the
    /// caller ends it with [`Tuning::replaced`], once this one plays. Where
    /// its connection had to be let go for this one, it ends as this one
    /// starts: it can't go on.
    pub replaces: Option<Uuid>,
    /// The profile's streams at once (accounts.md#limits), which this
    /// session counts against with its other live sessions and its plays
    /// ([`Tuning::set_plays`]); `None` where the caller counted them
    /// itself.
    pub streams: Option<usize>,
    /// The profile's sessions and plays not counted against its streams:
    /// those that end as this one plays (a cast's moving to its device).
    pub uncounted: Vec<Uuid>,
}

/// What a profile sees of Live TV now, for ending sessions it may no
/// longer watch: the profiles' limits, but in tests.
pub trait Allowed: Send + Sync + 'static {
    /// `profile`'s groups now, as the household has its role now;
    /// `Ok(None)` when it may no longer watch Live TV. An error leaves its
    /// sessions playing: a limit that can't be read isn't one revoked.
    fn seeing<'a>(&'a self, profile: Uuid)
    -> Pin<Box<dyn Future<Output = Result<Option<Seeing>, String>> + Send + 'a>>;
}

/// How a session's channel is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The raw MPEG-TS, from the buffer.
    Ts,
    /// HLS, the transcoder's, made from the buffer.
    Hls,
}

/// A session started.
#[derive(Debug, Clone)]
pub struct Watching {
    pub session: Uuid,
    /// The stream's key: whoever holds it reads the stream.
    pub key: String,
    pub delivery: Delivery,
    /// Whether HLS can be had, as the fallback of a raw stream.
    pub hls: bool,
    pub channel: ChannelRow,
    /// The feed is H.264 and AAC, as its PMT says: HLS made of it copies
    /// them rather than converting. False while that isn't known.
    pub h264_aac: bool,
}

/// A session as its player sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub session: Uuid,
    pub channel: ChannelRow,
    pub delivery: Delivery,
    pub state: PlayState,
    /// How far behind live it plays, in milliseconds.
    pub behind_ms: u64,
    /// What the buffer holds.
    pub bounds: Bounds,
    pub now: Option<Now>,
    /// Its feed failed and the next is being tried.
    pub failing_over: bool,
    /// The provider sends now.
    pub connected: bool,
}

/// What a player reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub state: PlayState,
    /// How far behind live it plays, in milliseconds: what it paused.
    pub behind_ms: Option<u64>,
    /// It plays in the small player (live.md#the-small-player), or no
    /// longer does; `None` leaves it as it was.
    pub small: Option<bool>,
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// Its viewer stopped it.
    Left,
    /// Its player went quiet.
    Gone,
    /// Someone took its connection over (live.md#taking-over-among-local-viewers):
    /// their profile's name, its id, and the device they took it on, with
    /// the provider whose connections were all in use and its limit.
    TakenOver { by: String, by_profile: Uuid, channel: String, device: String, provider: String, limit: u32 },
    /// An administrator stopped it in Activity.
    Stopped(StopNote),
    /// Every feed of its channel failed.
    Offline,
    /// Something else started on its device.
    Replaced,
    /// A recording took its connection.
    Recording { channel: String },
    /// Its viewer may no longer watch the channel.
    NotAllowed,
}

impl EndReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Gone => "gone",
            Self::TakenOver { .. } => "taken_over",
            Self::Stopped(_) => "stopped",
            Self::Offline => "offline",
            Self::Replaced => "replaced",
            Self::Recording { .. } => "recording",
            Self::NotAllowed => "not_allowed",
        }
    }
}

/// A session ended, for its viewer's events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    pub session: Uuid,
    pub profile: Uuid,
    pub reason: EndReason,
}

/// A connection in use, as "No connection free" says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Busy {
    /// The connection: what [`Watch::take_over`] names.
    pub connection: Uuid,
    pub provider: String,
    pub channel: ChannelRow,
    pub recording: bool,
    pub viewers: Vec<BusyViewer>,
    /// Whether the one asking may take it over.
    pub can_take_over: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyViewer {
    pub account: Uuid,
    pub profile: Uuid,
    pub name: String,
    pub admin: bool,
    /// What it's watched on, as it was named when it started: a device of
    /// the account's own has the name it has now in its record.
    pub client: playback::Client,
    pub small: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TuneError {
    #[error("there's no such channel")]
    NotFound,
    /// No feed of the channel plays.
    #[error("the channel is offline")]
    Offline,
    #[error("no connection is free")]
    NoConnectionFree(Vec<Busy>),
    /// The profile plays as many streams as its limit lets it: these, its
    /// live sessions and plays.
    #[error("the profile's streams are in use")]
    StreamsLimit(Vec<Uuid>),
    /// The connection asked for can't be taken over by them.
    #[error("that connection can't be taken over")]
    NotYours,
    /// The device plays no raw stream, and there's no transcoder for HLS:
    /// the channel's codecs it doesn't play, where they're known.
    #[error("there's no transcoder to send the channel")]
    NoTranscoder(Unplayed),
    /// The device plays the channel as HLS, which the transcoder couldn't
    /// make: why.
    #[error("the transcoder can't make the channel's HLS: {0}")]
    NotConverted(String),
    /// A later change of channel on the device played first: it stays.
    #[error("a later channel took the device")]
    Replaced,
    #[error(transparent)]
    Live(#[from] crate::LiveError),
    #[error("the pause buffer: {0}")]
    Io(#[from] std::io::Error),
}

/// Why a tuner's HLS wasn't made.
#[derive(Debug, thiserror::Error)]
enum HlsError {
    /// The tuner stopped: the channel went off air, or no one watches.
    #[error("the channel's tuner stopped")]
    Stopped,
    /// The transcoder refused it.
    #[error("{0}")]
    Transcoder(String),
}

/// A session's end, as a request for it answers.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Gone {
    #[error("there's no such session")]
    NotFound,
    #[error("the session ended")]
    Ended(EndReason),
}

/// A live session, as Activity shows it.
#[derive(Debug, Clone)]
pub struct LiveSession {
    pub id: Uuid,
    pub profile: Uuid,
    pub channel: ChannelRow,
    pub now: Option<Now>,
    pub client: Client,
    pub state: PlayState,
    pub started_ms: i64,
    pub address: Option<IpAddr>,
    pub delivery: Delivery,
    pub small: bool,
    pub behind_ms: u64,
    /// The moment it plays, in ms since 1970: now, less how far behind.
    pub at_ms: i64,
    /// What the provider sends, kbit/s.
    pub kbps: Option<u32>,
}

struct Session {
    id: Uuid,
    key: String,
    viewer: Viewer,
    device: Uuid,
    client: Client,
    address: Option<IpAddr>,
    small: bool,
    tuner: Arc<Tuner>,
    delivery: Delivery,
    started_ms: i64,
    /// When it started, by the clock's elapsed time.
    since: Duration,
    /// It counted for the home's Watched most ([`PLAYED_AFTER`]).
    counted: bool,
    /// When its player last said it was playing.
    last_played: Duration,
    last_seen: Duration,
    /// When its stream was last read: a playlist or segment fetched, or a
    /// raw stream opened or closed.
    last_read: Duration,
    readers: usize,
    /// Dropped with the session, which ends its raw streams' responses: a
    /// reader left going would play uncounted, past its profile's streams
    /// limit or its access, for as long as anyone else watched the channel.
    ends: watch::Sender<()>,
    /// Where its last reader is, in bytes.
    position: Arc<AtomicU64>,
    state: PlayState,
    reported_behind: u64,
    /// The most lines its screen shows and its network carries
    /// ([`Plays::fits_lines`]), for the HLS it reads.
    fits: Option<u32>,
    /// The live channel its HLS reads, by the most lines it makes
    /// ([`Tuner::hls`]): `Some(None)` the channel's own; `None` not chosen
    /// yet. Chosen as it first reads HLS ([`Inner::choose_hls`]), and again
    /// when its player asks for a smaller picture.
    hls: Option<Option<u32>>,
    /// Its player asked for a smaller picture and was given one
    /// ([`Tuning::smaller`]): asked again, it has it.
    asked_smaller: bool,
    /// The session of the profile's it takes the place of, while that
    /// goes on ([`Watch::replaces`]).
    replaces: Option<Uuid>,
    /// When its watch was asked, in order: of two on a device, the later
    /// stays.
    zap: u64,
    /// Since when what it reads holds the channel, where that's later than
    /// the pause buffer's start: the start of the live channel its HLS
    /// reads, or of the 1080p feed its tuner moved to for it.
    held_from: Option<Duration>,
    /// Its tuner moved to the channel's own 1080p feed for it
    /// ([`Tuning::smaller`]): asked again, it has it.
    own_smaller: bool,
}

impl Session {
    /// It's been watched [`PLAYED_AFTER`] and isn't counted yet: up to
    /// the last its stream was read or its player said it played, so a
    /// player gone, or a cast that never loaded, isn't counted for the
    /// time it's kept.
    fn due(&self, now: Duration) -> bool {
        let watched_to = if self.readers > 0 { now } else { self.last_read.max(self.last_played) };
        !self.counted && watched_to.saturating_sub(self.since) >= PLAYED_AFTER
    }
}

#[derive(Default)]
struct State {
    tuners: HashMap<Uuid, Arc<Tuner>>,
    sessions: HashMap<Uuid, Session>,
    /// Sessions ended, by id and key, so their player learns why.
    ended: VecDeque<(Uuid, String, Uuid, EndReason, Duration)>,
    /// Each provider's own limit, where it says.
    limits: HashMap<Uuid, KnownLimit>,
    /// Providers whose limit is being asked in the background.
    asking: std::collections::HashSet<Uuid>,
    /// Each provider's ask for its limit, one at a time.
    asked: HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>,
    /// Recordings holding each tuner (wave 3's hook).
    recordings: HashMap<Uuid, usize>,
    /// Viewers and recordings joining each tuner, not yet holding it: it
    /// isn't idle meanwhile.
    joining: HashMap<Uuid, usize>,
    /// The provider a feed that didn't play is being tried again on: its
    /// connection is held meanwhile.
    retrying: Option<Uuid>,
    /// Each profile's device's latest change of channel to play, and when
    /// (the clock's elapsed time): one asked before it never plays after,
    /// though the later one was stopped first. Kept [`ZAP_KEPT_FOR`].
    played_zaps: HashMap<(Uuid, Uuid), (u64, Duration)>,
    /// The channels of sessions that ended after [`PLAYED_AFTER`] before
    /// they were counted, for [`Tuning::count_plays`].
    to_count: Vec<Played>,
}

/// A channel watched, to count: by the feed its tuner plays as well, for
/// the channel it's in by then (a merge moves it).
struct Played {
    channel: Uuid,
    feed: Option<(Uuid, live_api::FeedId)>,
}

impl Played {
    fn of(tuner: &Tuner) -> Self {
        let playing = tuner.state().feed;
        let feed = tuner.feeds.get(playing).map(|f| (f.provider, f.feed.clone()));
        Self { channel: tuner.channel.id, feed }
    }
}

/// How long a device's latest change of channel to play is kept: longer
/// than an earlier one can take to start.
const ZAP_KEPT_FOR: Duration = Duration::from_secs(5 * 60);

impl State {
    /// Whether a change of channel asked after `zap` played on `profile`'s
    /// `device`: it stays, whichever played first, even once it ended.
    fn later_zap(&self, profile: Uuid, device: Uuid, zap: u64) -> bool {
        self.sessions.values().any(|s| s.viewer.profile == profile && s.device == device && s.zap > zap)
            || self.played_zaps.get(&(profile, device)).is_some_and(|(played, _)| *played > zap)
    }
}

/// The tuners holding a provider's connections, and who holds each.
type Holding = Vec<(Arc<Tuner>, InUse)>;

/// Tuning. Cheap to clone.
#[derive(Clone)]
pub struct Tuning(Arc<Inner>);

pub(crate) struct Inner {
    live: Live,
    context: Context,
    cache: PathBuf,
    timings: Timings,
    transcoders: Option<Transcoders>,
    state: Mutex<State>,
    /// One tuner started at a time, so two viewers of a channel share one.
    starting: tokio::sync::Mutex<()>,
    changes: broadcast::Sender<LiveChange>,
    endings: broadcast::Sender<Ending>,
    woken: Notify,
    /// Feeds that didn't play are being tried again.
    retrying: std::sync::atomic::AtomicBool,
    /// Watches asked, numbering each ([`Session::zap`]).
    zaps: AtomicU64,
    /// Profiles' Live TV access now, checked every
    /// [`Timings::allowed_every`].
    allowed: std::sync::OnceLock<Arc<dyn Allowed>>,
    /// Profiles' plays, counted with their sessions against their streams.
    plays: std::sync::OnceLock<Arc<dyn playback::OtherStreams>>,
}

impl Tuning {
    /// Tuning for `live`, its buffers in `cache`, sending HLS through
    /// `transcoders` where a device plays no raw stream.
    pub fn new(live: Live, cache: PathBuf, transcoders: Option<Transcoders>, timings: Timings) -> Self {
        let context = live.0.context.clone();
        // Buffers a stop that didn't finish left behind, before any tuner
        // starts, which makes a folder of a new id beside them.
        clear_left_behind(&cache);
        Self(Arc::new(Inner {
            live,
            context,
            cache,
            timings,
            transcoders,
            state: Mutex::new(State::default()),
            retrying: std::sync::atomic::AtomicBool::new(false),
            zaps: AtomicU64::new(0),
            allowed: std::sync::OnceLock::new(),
            plays: std::sync::OnceLock::new(),
            starting: tokio::sync::Mutex::new(()),
            changes: broadcast::channel(256).0,
            endings: broadcast::channel(256).0,
            woken: Notify::new(),
        }))
    }

    pub fn live(&self) -> &Live {
        &self.0.live
    }

    /// Checks sessions against their profiles' Live TV access and groups
    /// through `allowed` every [`Timings::allowed_every`] from now on, so a
    /// revoked one ends though its player never reports. Set once.
    pub fn set_allowed(&self, allowed: Arc<dyn Allowed>) {
        if self.0.allowed.set(allowed).is_err() {
            tracing::warn!("tuning's Live TV access was set twice: the first stays");
        }
    }

    /// Counts each profile's `plays` (films and episodes) with its sessions
    /// against its streams, from now on: read as each session starts, in
    /// one look with holding it. Set once; without it, sessions alone count.
    pub fn set_plays(&self, plays: Arc<dyn playback::OtherStreams>) {
        if self.0.plays.set(plays).is_err() {
            tracing::warn!("tuning's plays were set twice: the first stay");
        }
    }

    /// A channel, as a session names it.
    pub async fn channel(&self, id: Uuid) -> Result<Option<ChannelRow>, TuneError> {
        Ok(self.0.live.channel_row(id).await?)
    }

    /// Watches a channel: joins its tuner, or starts one.
    pub async fn watch(&self, watch: Watch) -> Result<Watching, TuneError> {
        let inner = &self.0;
        let channel = inner.live.channel_row(watch.channel).await?.ok_or(TuneError::NotFound)?;
        // Within the profile's streams, before anything ends for it.
        if let Some(most) = watch.streams {
            inner.check_streams(&inner.state(), &watch, most)?;
        }
        // One thing at a time on a device: the channel it watched ends,
        // once this one plays, so a zap that fails leaves it playing.
        // Meanwhile it gives way as a session this replaces does: its
        // connection counts as free when only it holds it. Zaps are
        // numbered as they're asked, so of two at once on a device the
        // later one asked stays, whichever plays first.
        let zap = inner.zaps.fetch_add(1, Ordering::SeqCst);
        let on_device = {
            let state = inner.state();
            state
                .sessions
                .values()
                .find(|s| s.viewer.profile == watch.viewer.profile && s.device == watch.device)
                .map(|s| s.id)
        };
        let choosing = Watch { replaces: watch.replaces.or(on_device), ..watch.clone() };
        let (tuner, _joining) = inner.tuner_for(&choosing, &channel).await?;
        // A tuner just started: its first bytes, to know what it sends.
        if !tuner.buffer.has_data() {
            let mut stop = tuner.stop.subscribe();
            let wait = async {
                loop {
                    if tuner.buffer.codecs().is_some() || tuner.state().ended {
                        break;
                    }
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(50)) => {}
                        _ = stop.changed() => break,
                    }
                }
            };
            let _ = tokio::time::timeout(inner.timings.first_bytes, wait).await;
        }
        if tuner.state().offline || !tuner.is_live() {
            return Err(TuneError::Offline);
        }
        let transcoder = inner.transcoder();
        // What the channel carries is known from its PMT; not known yet,
        // HLS where there's a transcoder, which plays anything.
        let codecs = tuner.buffer.codecs();
        let unplayed = Unplayed::of(&watch.plays, codecs.clone());
        let plays_raw = watch.plays.ts
            && match codecs {
                Some(_) => unplayed == Unplayed::default(),
                None => transcoder.is_none(),
            };
        let delivery = if plays_raw {
            Delivery::Ts
        } else if transcoder.is_some() {
            Delivery::Hls
        } else {
            inner.linger_if_unwatched(&tuner);
            return Err(TuneError::NoTranscoder(unplayed));
        };
        // The channel plays: a film on the device ends now, before the
        // channel's HLS needs the transcoder its conversion holds (a box
        // with one hardware session). Not where it would be refused anyway
        // (a later zap on the device, the streams limit), which leaves the
        // film playing; a channel whose HLS can't be made then has ended it.
        if delivery == Delivery::Hls
            && let Some(plays) = inner.plays.get()
        {
            let refused = {
                let state = inner.state();
                if state.later_zap(watch.viewer.profile, watch.device, zap) {
                    Some(TuneError::Replaced)
                } else {
                    watch.streams.and_then(|most| inner.check_streams(&state, &watch, most).err())
                }
            };
            if let Some(err) = refused {
                inner.linger_if_unwatched(&tuner);
                return Err(err);
            }
            plays.end_device(watch.viewer.profile, watch.device).await;
        }
        // The live channel its HLS reads: the channel's own, or a smaller
        // one where its screen or network fits less than the picture.
        // Sizes are taken a rung down the ladder, so screens of nearly the
        // same size share one.
        let fits = watch.plays.fits_lines().map(rung);
        let mut hls = None;
        if delivery == Delivery::Hls
            && let Some(transcoder) = &transcoder
        {
            // Given back however this ends before the session holds it, a
            // dropped request among them.
            let reading = inner.choose_hls(&tuner, fits).await;
            let (reading, read) = inner.read_chosen(&tuner, transcoder, reading).await;
            match read {
                Ok(made) => {
                    let since = made.map_or_else(
                        || inner.now(),
                        |(made, fresh)| {
                            if fresh {
                                inner.made_again(&tuner, reading.hls, made.since);
                            }
                            made.since
                        },
                    );
                    hls = Some((reading, since));
                }
                Err(err) => {
                    tracing::warn!(channel = %channel.id, "the transcoder can't make the channel's HLS: {err}");
                    drop(reading);
                    inner.linger_if_unwatched(&tuner);
                    return Err(match err {
                        HlsError::Stopped => TuneError::Offline,
                        HlsError::Transcoder(why) => TuneError::NotConverted(why),
                    });
                }
            }
        }
        let id = inner.context.new_id();
        let key = stream_key(&inner.context);
        let now = inner.now();
        let session = Session {
            id,
            key: key.clone(),
            viewer: watch.viewer.clone(),
            device: watch.device,
            client: watch.client.clone().bounded(),
            address: watch.address,
            small: watch.small,
            tuner: tuner.clone(),
            delivery,
            started_ms: inner.context.now_ms(),
            since: now,
            counted: false,
            last_played: now,
            last_seen: now,
            last_read: now,
            readers: 0,
            ends: watch::channel(()).0,
            position: Arc::new(AtomicU64::new(0)),
            state: PlayState::Buffering,
            reported_behind: 0,
            fits,
            hls: hls.as_ref().map(|(reading, _)| reading.hls),
            asked_smaller: false,
            replaces: watch.replaces,
            zap,
            // Its live channel holds what came since it was made.
            held_from: hls.as_ref().map(|(_, since)| *since),
            own_smaller: false,
        };
        let (profile, device) = (watch.viewer.profile, watch.device);
        let on_it = |s: &Session| s.viewer.profile == profile && s.device == device && s.id != id;
        {
            // Checked again in one look with holding it: two starting at
            // once may both have passed. A film starting meanwhile is
            // counted in the same hold of the count playback shares.
            let count = inner.plays.get().and_then(|plays| plays.counting());
            let _counting = count.as_ref().map(playback::StreamsCount::hold);
            let mut state = inner.state();
            let refused = if state.later_zap(profile, device, zap) {
                // A later zap on the device played first: it stays.
                Some(TuneError::Replaced)
            } else {
                watch.streams.and_then(|most| inner.check_streams(&state, &watch, most).err())
            };
            if let Some(err) = refused {
                drop(state);
                drop(hls);
                inner.linger_if_unwatched(&tuner);
                return Err(err);
            }
            state.sessions.insert(id, session);
            if let Some((reading, _)) = hls {
                reading.keep();
            }
            state.played_zaps.insert((profile, device), (zap, now));
        }
        inner.end_where(|s| on_it(s) && s.zap < zap, &EndReason::Replaced);
        // Recently watched now; the home's Watched most once it has lasted
        // a minute ([`Tuning::count_plays`]).
        if let Err(err) = inner.live.watched(watch.viewer.profile, channel.id).await {
            tracing::warn!("what was watched can't be kept: {err}");
        }
        let _ = inner.changes.send(LiveChange::Started { session: id, profile: watch.viewer.profile });
        let h264_aac = tuner.buffer.codecs().is_some_and(|c| {
            c.video.is_none_or(|v| v == "h264")
                && c.audio.is_none_or(|a| a == "aac")
                && (c.video, c.audio) != (None, None)
        });
        Ok(Watching { session: id, key, delivery, hls: transcoder.is_some(), channel, h264_aac })
    }

    /// The raw stream of the session with `key`, from live or `behind`
    /// milliseconds behind it. Reading it keeps the session; each read
    /// counts apart (a TV's player opens it twice as it starts, and keeps
    /// either), and every one ends as the session does.
    pub fn stream(&self, key: &str, behind_ms: Option<u64>) -> Result<LiveStream, Gone> {
        let inner = &self.0;
        let mut state = inner.state();
        let now = inner.now();
        let Some(session) = state.sessions.values_mut().find(|s| same_key(&s.key, key)) else {
            return Err(gone_by_key(&state, key));
        };
        session.readers += 1;
        session.last_seen = now;
        session.last_read = now;
        // Streams take no sign-in: what's sent counts for the session's
        // profile and device (Activity's network).
        playback::traffic::name(session.viewer.profile, || Some(playback::traffic::Device::from(&session.client)));
        if session.state != PlayState::Playing {
            session.state = PlayState::Playing;
            let _ = inner.changes.send(LiveChange::Changed { session: session.id, profile: session.viewer.profile });
        }
        let from = match behind_ms {
            Some(ms) if ms > 0 => From::Behind(ms),
            _ => From::Live,
        };
        let reader = session.tuner.buffer.reader(from);
        session.position.store(reader.position(), Ordering::Relaxed);
        Ok(LiveStream {
            reader,
            ended: session.ends.subscribe(),
            guard: ReadGuard { inner: self.0.clone(), session: session.id, position: session.position.clone() },
        })
    }

    /// The transcoder and live channel of the session with `key`, for its
    /// HLS: made now for a raw stream's session falling back to it. The
    /// session is seen once what's asked was read ([`Tuning::seen`]).
    pub async fn hls(&self, key: &str) -> Result<(Transcoder, String), Gone> {
        let (id, tuner, fits, chosen) = {
            let state = self.0.state();
            match state.sessions.values().find(|s| same_key(&s.key, key)) {
                Some(session) => {
                    // What the HLS sends counts for who's watching, as the
                    // raw stream's does.
                    playback::traffic::name(session.viewer.profile, || {
                        Some(playback::traffic::Device::from(&session.client))
                    });
                    (session.id, session.tuner.clone(), session.fits, session.hls)
                }
                None => return Err(gone_by_key(&state, key)),
            }
        };
        let transcoder = self.0.transcoder().ok_or(Gone::NotFound)?;
        // A raw stream's session falling back to HLS: its channel is chosen
        // now, as a session sent HLS has its chosen as it starts.
        let (mut hls, just_chosen) = match chosen {
            Some(hls) => (hls, false),
            None => {
                let reading = self.0.choose_hls(&tuner, fits).await;
                let mut state = self.0.state();
                match state.sessions.get_mut(&id) {
                    Some(session) if session.hls.is_none() => {
                        let hls = reading.keep();
                        session.hls = Some(hls);
                        (hls, true)
                    }
                    // Chosen meanwhile, by another read or its player asking
                    // for a smaller picture; or it ended: this one's given back.
                    other => (other.and_then(|session| session.hls).ok_or(Gone::NotFound)?, false),
                }
            }
        };
        let (mut retried, mut fell_back) = (false, false);
        let (made, fresh) = loop {
            match self.0.read_hls(&tuner, &transcoder, hls).await {
                Ok(Some(made)) => break made,
                // No one reads it now: its session ended, or moved to a
                // smaller one meanwhile (once a session), read instead.
                Ok(None) => match self.0.state().sessions.get(&id).and_then(|session| session.hls) {
                    Some(now) if now != hls && !retried => {
                        hls = now;
                        retried = true;
                    }
                    _ => return Err(Gone::NotFound),
                },
                // The channel's own in place of a smaller one, chosen for its
                // screen or network ([`Inner::falls_back`]). Not for a player
                // that asked for a smaller picture: it can't show the
                // channel's.
                Err(err)
                    if !fell_back
                        && !self.0.state().sessions.get(&id).is_some_and(|s| s.asked_smaller)
                        && self.0.falls_back(&tuner, hls, &err).await =>
                {
                    fell_back = true;
                    {
                        let mut state = self.0.state();
                        match state.sessions.get_mut(&id) {
                            Some(session) if session.hls == Some(hls) => session.hls = Some(None),
                            _ => return Err(Gone::NotFound),
                        }
                    }
                    self.0.let_go(&tuner, hls);
                    hls = None;
                }
                Err(err) => {
                    tracing::warn!(channel = %tuner.channel.id, "the transcoder can't make the channel's HLS: {err}");
                    return Err(Gone::NotFound);
                }
            }
        };
        // A channel holds what came since it was made: its readers are told
        // as it's made again, and a session as it chooses it.
        if fresh {
            self.0.made_again(&tuner, hls, made.since);
        } else if (just_chosen || fell_back)
            && let Some(session) = self.0.state().sessions.get_mut(&id)
        {
            session.held_from = session.held_from.max(Some(made.since));
        }
        Ok((made.transcoder, made.id))
    }

    /// `profile`'s session `id`'s player can't show the channel's picture
    /// as big as the transcoder makes it (a browser that can't decode 4K
    /// H.264): its HLS has at most [`SMALLER`] lines from now (fewer where
    /// its screen or network fits fewer), from a smaller channel the
    /// sessions reading that size share, while others watching keep
    /// theirs; asked again, `true` still. `false` where there's nothing
    /// smaller to give: the picture it reads isn't known to be taller (a
    /// radio channel has none).
    pub async fn smaller(&self, profile: Uuid, id: Uuid) -> Result<bool, Gone> {
        let (tuner, asked, fits, reads) = {
            let state = self.0.state();
            match state.sessions.get(&id).filter(|s| s.viewer.profile == profile) {
                Some(session) => {
                    // Moved to the 1080p feed for it, while it's still on one (a failover may have left it).
                    let on_own = session.own_smaller && {
                        let feed = session.tuner.state().feed;
                        session.tuner.feeds.get(feed).is_some_and(|f| f.quality == Some(Quality::Fhd))
                    };
                    (session.tuner.clone(), session.asked_smaller || on_own, session.fits, session.hls.flatten())
                }
                None => return Err(gone_by_id(&state, profile, id)),
            }
        };
        if self.0.transcoder().is_none() {
            return Ok(false);
        }
        // Asked already (its answer lost, asked again): it has it.
        if asked {
            return Ok(true);
        }
        // The lines of the picture it reads: the channel's, or fewer where
        // its channel is smaller.
        let made =
            self.0.picture(&tuner).await.map(|picture| reads.map_or(picture, |lines| picture.min(i64::from(lines))));
        // At most 1080 lines, fewer where its screen or network fits fewer.
        let lines = fits.map_or(SMALLER, |fits| fits.min(SMALLER));
        if !made.is_some_and(|made| made > i64::from(lines)) {
            return Ok(false);
        }
        // The channel's own 1080p feed, where it has one and its provider a
        // connection free: the picture comes from the source, and the
        // transcoder does far less. Only for a tuner no one else uses.
        if lines == SMALLER && self.0.to_own_smaller(&tuner, id).await {
            let mut state = self.0.state();
            let now = self.0.now();
            return match state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
                Some(session) => {
                    session.held_from = Some(now);
                    Ok(true)
                }
                None => Err(gone_by_id(&state, profile, id)),
            };
        }
        let now = self.0.now();
        let left = {
            let mut state = self.0.state();
            match state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
                Some(session) if !session.asked_smaller => {
                    let left = session.hls.replace(Some(lines));
                    session.asked_smaller = true;
                    // Its channel holds only what comes from now.
                    session.held_from = Some(now);
                    tuner.ask(lines, true);
                    tracing::info!(channel = %tuner.channel.id, session = %id, "a player asked for the channel at {lines}p");
                    left
                }
                Some(_) => None,
                None => return Err(gone_by_id(&state, profile, id)),
            }
        };
        // The channel it read before: counted after the new one, so one
        // it reads still isn't ended.
        if let Some(left) = left {
            self.0.let_go(&tuner, left);
        }
        // A channel of that size made already holds what came since then.
        let made = tuner.hls.lock().await.get(&Some(lines)).map(|made| made.since);
        if let Some(since) = made
            && let Some(session) = self.0.state().sessions.get_mut(&id)
            && session.hls == Some(Some(lines))
        {
            session.held_from = Some(since);
        }
        Ok(true)
    }

    /// Whether the session with `key` is live, without seeing it.
    pub fn check(&self, key: &str) -> Result<(), Gone> {
        self.tuner_of(key).map(drop)
    }

    fn tuner_of(&self, key: &str) -> Result<Arc<Tuner>, Gone> {
        let state = self.0.state();
        match state.sessions.values().find(|s| same_key(&s.key, key)) {
            Some(session) => Ok(session.tuner.clone()),
            None => Err(gone_by_key(&state, key)),
        }
    }

    /// The session with `key` was read from: it's seen.
    pub fn seen(&self, key: &str) {
        let now = self.0.now();
        if let Some(session) = self.0.state().sessions.values_mut().find(|s| same_key(&s.key, key)) {
            session.last_seen = now;
            session.last_read = now;
        }
    }

    /// Keeps `profile`'s session `id` as a report would: a cast's follower,
    /// while its device plays, with the device's state when it says one.
    /// Whether it's there.
    pub fn keep(&self, profile: Uuid, id: Uuid, playing: Option<PlayState>) -> Result<(), Gone> {
        let now = self.0.now();
        let mut state = self.0.state();
        match state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
            Some(session) => {
                session.last_seen = now;
                if playing == Some(PlayState::Playing) {
                    session.last_played = now;
                }
                if let Some(playing) = playing
                    && session.state != playing
                {
                    session.state = playing;
                    let _ = self.0.changes.send(LiveChange::Changed { session: id, profile });
                }
                Ok(())
            }
            None => Err(gone_by_id(&state, profile, id)),
        }
    }

    /// `profile`'s session `old` gives way to one that plays in its place
    /// ([`Watch::replaces`]).
    pub fn replaced(&self, profile: Uuid, old: Uuid) {
        let theirs = self.0.state().sessions.get(&old).is_some_and(|s| s.viewer.profile == profile);
        if theirs {
            self.0.end(old, EndReason::Replaced);
        }
    }

    /// How long since `profile`'s session `id`'s stream was read: a raw
    /// stream being read is read now.
    pub fn read_ago(&self, profile: Uuid, id: Uuid) -> Result<Duration, Gone> {
        let now = self.0.now();
        let state = self.0.state();
        match state.sessions.get(&id).filter(|s| s.viewer.profile == profile) {
            Some(session) if session.readers > 0 => Ok(Duration::ZERO),
            Some(session) => Ok(now.saturating_sub(session.last_read)),
            None => Err(gone_by_id(&state, profile, id)),
        }
    }

    /// `profile`'s sessions now.
    pub fn sessions_of(&self, profile: Uuid) -> Vec<Uuid> {
        self.0.state().sessions.values().filter(|s| s.viewer.profile == profile).map(|s| s.id).collect()
    }

    /// `profile`'s sessions as its streams count them, but the one on
    /// `device`, which a film starting there ends, and one another of its
    /// sessions takes the place of while that starts: what playback counts
    /// with its plays, and a cast with its own.
    pub fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        self.0.streams_of(&self.0.state(), profile, device, None)
    }

    /// Whether one more session of `profile`'s on `device` fits its `most`
    /// streams, its plays counted: for a caller that ends what plays on
    /// the device before watching, so it ends nothing over the limit.
    /// Watching checks again.
    pub fn fits(&self, profile: Uuid, device: Uuid, most: usize) -> Result<(), TuneError> {
        self.0.fits(&self.0.state(), (profile, device), None, &[], most)
    }

    /// Ends the sessions of channels their profiles may no longer watch:
    /// Live TV turned off for them, or the channel's group no longer
    /// theirs. Without [`Tuning::set_allowed`], none. How many ended.
    pub async fn end_revoked(&self) -> usize {
        let inner = &self.0;
        let Some(allowed) = inner.allowed.get() else { return 0 };
        let sessions: Vec<(Uuid, Uuid, Uuid)> =
            inner.state().sessions.values().map(|s| (s.id, s.viewer.profile, s.tuner.channel.id)).collect();
        // Each profile's, read once a pass; `Err` where it can't be.
        let mut seeing: HashMap<Uuid, Result<Option<Seeing>, ()>> = HashMap::new();
        let mut ended = 0;
        for (id, profile, channel) in sessions {
            if let std::collections::hash_map::Entry::Vacant(entry) = seeing.entry(profile) {
                entry.insert(allowed.seeing(profile).await.map_err(|err| {
                    tracing::warn!(%profile, "a profile's Live TV access can't be read: its sessions go on: {err}");
                }));
            }
            let sees = match seeing.get(&profile) {
                Some(Ok(Some(seeing))) => match inner.live.sees_channel(seeing, channel).await {
                    Ok(sees) => sees,
                    Err(err) => {
                        tracing::warn!(%channel, "whether a channel is seen can't be read: its sessions go on: {err}");
                        true
                    }
                },
                Some(Ok(None)) => false,
                Some(Err(())) | None => true,
            };
            if !sees && inner.end(id, EndReason::NotAllowed) {
                ended += 1;
            }
        }
        ended
    }

    /// Where `profile`'s session `id` is watched from now, as its player's
    /// report arrived, for Activity.
    pub fn seen_from(&self, profile: Uuid, id: Uuid, address: IpAddr, path_home: Option<bool>) {
        if let Some(session) = self.0.state().sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
            session.address = Some(address);
            session.client.path_home = path_home;
        }
    }

    /// A player's report: the session is seen.
    pub fn report(&self, profile: Uuid, id: Uuid, report: Report) -> Result<SessionState, Gone> {
        {
            let mut state = self.0.state();
            let now = self.0.now();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) else {
                return Err(gone_by_id(&state, profile, id));
            };
            session.last_seen = now;
            let changed = session.state != report.state || report.small.is_some_and(|small| small != session.small);
            if report.state == PlayState::Playing {
                session.last_played = now;
            }
            session.state = report.state;
            if let Some(small) = report.small {
                session.small = small;
            }
            if let Some(behind) = report.behind_ms {
                session.reported_behind = behind;
            }
            if changed {
                let _ = self.0.changes.send(LiveChange::Changed { session: id, profile });
            }
        }
        self.state_of(profile, id)
    }

    /// A session's state, without seeing it.
    pub fn state_of(&self, profile: Uuid, id: Uuid) -> Result<SessionState, Gone> {
        let state = self.0.state();
        let Some(session) = state.sessions.get(&id).filter(|s| s.viewer.profile == profile) else {
            return Err(gone_by_id(&state, profile, id));
        };
        Ok(self.0.session_state(session))
    }

    /// The program now on a session's channel.
    pub async fn now_on(&self, channel: Uuid) -> Option<Now> {
        self.0.live.now_on(channel, self.0.context.now_ms()).await.ok().flatten()
    }

    /// Stops a session; `on_purpose`, its tuner stops at once when no one
    /// else watches, freeing its connection.
    pub fn leave(&self, profile: Uuid, id: Uuid, on_purpose: bool) -> Result<(), Gone> {
        let inner = &self.0;
        let tuner = {
            let state = inner.state();
            let Some(session) = state.sessions.get(&id).filter(|s| s.viewer.profile == profile) else {
                return Err(gone_by_id(&state, profile, id));
            };
            session.tuner.clone()
        };
        inner.end(id, EndReason::Left);
        if on_purpose && inner.unwatched(&tuner) {
            tuner.halt();
        }
        Ok(())
    }

    /// Stops `profile`'s sessions on `device` on purpose, as its player
    /// would: a switch of profile on the device, once it's made. How many.
    pub fn leave_device(&self, profile: Uuid, device: Uuid) -> usize {
        let ids: Vec<Uuid> = {
            let state = self.0.state();
            state
                .sessions
                .values()
                .filter(|s| s.viewer.profile == profile && s.device == device)
                .map(|s| s.id)
                .collect()
        };
        ids.into_iter().filter(|id| self.leave(profile, *id, true).is_ok()).count()
    }

    /// Ends what `profile` watches on `device`: a film started there.
    pub fn end_device(&self, profile: Uuid, device: Uuid) -> bool {
        self.0.end_where(|s| s.viewer.profile == profile && s.device == device, &EndReason::Replaced) > 0
    }

    /// Ends `profile`'s sessions of channels it may no longer watch.
    pub fn end_not_allowed(&self, profile: Uuid, allowed: impl Fn(&ChannelRow) -> bool) -> usize {
        self.0.end_where(|s| s.viewer.profile == profile && !allowed(&s.tuner.channel), &EndReason::NotAllowed)
    }

    /// Stops a session for an administrator, with a message.
    pub fn stop(&self, id: Uuid, note: StopNote) -> bool {
        let profile = {
            let state = self.0.state();
            match state.sessions.get(&id) {
                Some(session) => session.viewer.profile,
                None => return false,
            }
        };
        let _ = self.0.changes.send(LiveChange::Stopped { session: id, profile, note: note.clone() });
        self.0.end(id, EndReason::Stopped(note))
    }

    /// The live sessions now, newest first, for Activity.
    pub async fn activity(&self) -> Vec<LiveSession> {
        let now = self.0.now();
        let now_ms = self.0.context.now_ms();
        let mut sessions: Vec<LiveSession> = {
            let state = self.0.state();
            state
                .sessions
                .values()
                .map(|s| LiveSession {
                    id: s.id,
                    profile: s.viewer.profile,
                    channel: s.tuner.channel.clone(),
                    now: None,
                    client: s.client.clone(),
                    state: s.state,
                    started_ms: s.started_ms,
                    address: s.address,
                    delivery: s.delivery,
                    small: s.small,
                    behind_ms: self.0.behind(s),
                    at_ms: now_ms.saturating_sub(i64::try_from(self.0.behind(s)).unwrap_or(0)),
                    kbps: u32::try_from(s.tuner.kbps(now)).ok().filter(|k| *k > 0),
                })
                .collect()
        };
        // The program where each plays, which a session far behind live
        // may still be in.
        for session in &mut sessions {
            session.now = self.0.live.now_on(session.channel.id, session.at_ms).await.ok().flatten();
        }
        sessions.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then_with(|| b.id.cmp(&a.id)));
        sessions
    }

    /// The profile of each session [`Tuning::activity`] lists, for counting
    /// them without reading what's on.
    pub fn activity_profiles(&self) -> Vec<Uuid> {
        self.0.state().sessions.values().map(|s| s.viewer.profile).collect()
    }

    /// Sessions starting, changing, ending and stopped, for Activity.
    pub fn changes(&self) -> broadcast::Receiver<LiveChange> {
        self.0.changes.subscribe()
    }

    /// Sessions ended, for their viewers' events.
    pub fn endings(&self) -> broadcast::Receiver<Ending> {
        self.0.endings.subscribe()
    }

    /// The sessions now.
    pub fn sessions(&self) -> usize {
        self.0.state().sessions.len()
    }

    /// Why session `id` ended, while that's remembered (ten minutes, the
    /// last 512): for a listener that missed its [`Ending`].
    pub fn ended_why(&self, id: Uuid) -> Option<EndReason> {
        self.0.state().ended.iter().rev().find(|e| e.0 == id).map(|e| e.3.clone())
    }

    /// The ids of the sessions now.
    pub fn session_ids(&self) -> std::collections::HashSet<Uuid> {
        self.0.state().sessions.keys().copied().collect()
    }

    /// The tuners running now.
    pub fn tuners(&self) -> usize {
        self.0.state().tuners.values().filter(|t| t.is_live()).count()
    }

    /// A provider's connections: `set` by hand (its `connection_limit`),
    /// else its own where it says, else 1.
    pub async fn limit(&self, provider: Uuid, set: Option<i64>) -> u32 {
        self.0.provider_limit(provider, set).await
    }

    /// Each provider's own limit, where it says, and its connections in
    /// use now, with who holds each, filled into `providers`. The limit is
    /// the one last asked, never waited on: one not yet known, or due
    /// again, is asked in the background, and null until it's known.
    pub fn fill(&self, providers: &mut [crate::ProviderView]) {
        for provider in providers {
            provider.own_limit = self.0.known_limit(provider.id).map(i64::from);
            provider.in_use = self.in_use(provider.id);
        }
    }

    /// A provider's connections in use now, and who holds each: its
    /// tuners', by channel, and a background retry's last.
    pub fn in_use(&self, provider: Uuid) -> Vec<ConnectionUse> {
        let state = self.0.state();
        let mut tuners: Vec<&Arc<Tuner>> = state.tuners.values().filter(|t| t.holds(provider)).collect();
        tuners.sort_by(|a, b| (&a.channel.name, a.id).cmp(&(&b.channel.name, b.id)));
        let mut out: Vec<ConnectionUse> = tuners
            .into_iter()
            .map(|t| {
                // Each profile once, by its id: two may share a name.
                let mut watching: Vec<(&str, Uuid)> = Vec::new();
                for s in state.sessions.values().filter(|s| s.tuner.id == t.id) {
                    if !watching.iter().any(|(_, p)| *p == s.viewer.profile) {
                        watching.push((&s.viewer.name, s.viewer.profile));
                    }
                }
                watching.sort_unstable();
                let viewers: Vec<String> = watching.into_iter().map(|(name, _)| name.to_owned()).collect();
                let holder = if state.recordings.contains_key(&t.id) {
                    ConnectionHolder::Recording
                } else if !viewers.is_empty() || state.joining.contains_key(&t.id) {
                    ConnectionHolder::Viewers
                } else {
                    ConnectionHolder::Idle
                };
                ConnectionUse { channel: Some(t.channel.name.clone()), holder, viewers }
            })
            .collect();
        if state.retrying == Some(provider) {
            out.push(ConnectionUse { channel: None, holder: ConnectionHolder::Retry, viewers: Vec::new() });
        }
        out
    }

    /// Claims a connection for a local recording of `channel` (wave 3's
    /// hook): it comes before every viewer, and is never taken over. A
    /// local viewer's connection is taken when no other is free, its
    /// viewers told. Held while the claim is.
    pub async fn record(&self, channel: Uuid) -> Result<Recording, TuneError> {
        let inner = &self.0;
        let row = inner.live.channel_row(channel).await?.ok_or(TuneError::NotFound)?;
        let (tuner, _joining) = inner.tuner_with(&row, Holder::LocalRecording, None, None).await?;
        *inner.state().recordings.entry(tuner.id).or_default() += 1;
        let reader = tuner.buffer.reader(From::Live);
        Ok(Recording { inner: inner.clone(), tuner, reader: Some(reader) })
    }

    /// Looks sessions and tuners over: those gone quiet end, stalled
    /// connections are made again. [`Tuning::run`] does it every
    /// [`Timings::sweep_every`]; tests call it with their clock moved on.
    pub fn sweep(&self) {
        let inner = &self.0;
        let now = inner.now();
        let linger = inner.timings.linger;
        let quiet: Vec<Uuid> = {
            let mut state = inner.state();
            state.played_zaps.retain(|_, (_, at)| now.saturating_sub(*at) < ZAP_KEPT_FOR);
            state
                .sessions
                .values()
                .filter(|s| s.readers == 0 && now.saturating_sub(s.last_seen) >= linger)
                .map(|s| s.id)
                .collect()
        };
        for id in quiet {
            inner.end(id, EndReason::Gone);
        }
        let tuners: Vec<Arc<Tuner>> = inner.state().tuners.values().cloned().collect();
        for tuner in tuners {
            if !tuner.is_live() {
                continue;
            }
            let (last_activity, last_byte) = {
                let state = tuner.state();
                (state.last_activity, state.last_byte)
            };
            if inner.unwatched(&tuner) && now.saturating_sub(last_activity) >= linger {
                tracing::debug!(channel = %tuner.channel.id, "a live tuner no one watches stops");
                tuner.halt();
            } else if now.saturating_sub(last_byte) >= inner.timings.stall {
                tuner.kick.notify_waiters();
            }
        }
        // Providers whose limit couldn't be asked are asked again when due,
        // in the background: tunes don't wait on them, and a provider that
        // answers again is known to within a retry.
        let failed: Vec<Uuid> = inner
            .state()
            .limits
            .iter()
            .filter(|(_, known)| known.failed && now >= known.due)
            .map(|(id, _)| *id)
            .collect();
        for id in failed.into_iter().filter(|id| inner.provider(*id).is_some()) {
            inner.known_limit(id);
        }
    }

    /// Counts for the home's Watched most each session that has lasted
    /// [`PLAYED_AFTER`], once: those watching still, and those that ended
    /// since. [`Tuning::run`] does it with each sweep; tests call it with
    /// their clock moved on.
    pub async fn count_plays(&self) {
        let inner = &self.0;
        let now = inner.now();
        let played: Vec<Played> = {
            let mut state = inner.state();
            let mut played = std::mem::take(&mut state.to_count);
            for session in state.sessions.values_mut() {
                if session.due(now) {
                    session.counted = true;
                    played.push(Played::of(&session.tuner));
                }
            }
            played
        };
        for Played { channel, feed } in played {
            if let Err(err) = inner.live.played(channel, feed.as_ref().map(|(p, f)| (*p, f.0.as_str()))).await {
                tracing::warn!("a channel watched can't be counted: {err}");
            }
        }
    }

    /// Tries feeds that didn't play again, one each of providers with a
    /// connection free: one that sends is online again.
    pub async fn retry_offline(&self) {
        let inner = &self.0;
        if inner.retrying.swap(true, Ordering::SeqCst) {
            return;
        }
        // Let go however it ends, a panic or a cancel among them.
        struct Done<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done(&inner.retrying);
        self.retry_feeds().await;
    }

    async fn retry_feeds(&self) {
        let inner = &self.0;
        let feeds = match inner.live.unplayable_feeds(8).await {
            Ok(feeds) => feeds,
            Err(err) => {
                tracing::warn!("feeds that didn't play can't be read: {err}");
                return;
            }
        };
        for (provider_id, feed) in feeds {
            // Tried now, whatever comes of it: the next round tries others.
            if let Err(err) = inner.live.mark_retried(provider_id, &feed).await {
                tracing::warn!("a feed's retry can't be noted: {err}");
            }
            // As a tuner starting does, so no viewer's tuner meets the
            // connection this holds; a few seconds at most.
            let _starting = inner.starting.lock().await;
            let Some(provider) = inner.provider(provider_id) else { continue };
            // Counted as a connection held, so a tuner failing over doesn't
            // take the provider for free meanwhile: claimed in one look with
            // seeing no tuner on it, as failing over moves a tuner in one
            // look with seeing no claim.
            if !inner.claim_retry(provider_id) {
                continue;
            }
            // Let go however the try ends, a panic or a cancel among them.
            struct Held<'a>(&'a Inner);
            impl Drop for Held<'_> {
                fn drop(&mut self) {
                    self.0.state().retrying = None;
                }
            }
            let held = Held(inner);
            let plays = async {
                let tuned = provider.tune(&feed, None, &live_api::Place::default()).await.ok()?;
                let mut stream = tuned.stream?;
                let _lease = tuned.lease;
                futures_util::StreamExt::next(&mut stream).await?.ok().filter(|b| !b.is_empty())
            };
            let wait = inner.timings.tune_wait.min(RETRY_WAIT);
            let played = tokio::time::timeout(wait, plays).await.ok().flatten().is_some();
            drop(held);
            if played {
                tracing::info!(provider = %provider_id, "a feed that didn't play plays again");
                if let Err(err) = inner.live.mark_played(provider_id, &feed).await {
                    tracing::warn!("a feed can't be marked online: {err}");
                }
            }
        }
    }

    /// Sweeps until `stopping`, trying offline feeds now and then, then
    /// stops every tuner.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let mut retrying: Option<tokio::task::JoinHandle<()>> = None;
        let mut checking: Option<tokio::task::JoinHandle<()>> = None;
        let mut counting: Option<tokio::task::JoinHandle<()>> = None;
        let mut sweep = tokio::time::interval(self.0.timings.sweep_every);
        sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut retry = tokio::time::interval(self.0.timings.retry_every);
        retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        retry.tick().await;
        let mut allowed = tokio::time::interval(self.0.timings.allowed_every);
        allowed.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        allowed.tick().await;
        loop {
            tokio::select! {
                _ = sweep.tick() => {
                    self.sweep();
                    // Apart, one at a time, as it writes.
                    if counting.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
                        let tuning = self.clone();
                        counting = Some(tokio::spawn(async move { tuning.count_plays().await }));
                    }
                }
                // Apart, one at a time, so a slow read never holds the sweep.
                _ = allowed.tick(), if checking.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) => {
                    let tuning = self.clone();
                    checking = Some(tokio::spawn(async move {
                        let _ = tuning.end_revoked().await;
                    }));
                }
                // One at a time: a retry still under way is the one held.
                _ = retry.tick(), if retrying.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) => {
                    let tuning = self.clone();
                    retrying = Some(tokio::spawn(async move { tuning.retry_offline().await }));
                }
                () = self.0.woken.notified() => self.sweep(),
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
        }
        // A retry under way lets its connection go.
        if let Some(retrying) = retrying {
            retrying.abort();
            let _ = retrying.await;
        }
        if let Some(checking) = checking {
            checking.abort();
            let _ = checking.await;
        }
        if let Some(counting) = counting {
            let _ = counting.await;
        }
        self.stop_all().await;
        // What ended with the stop counts too.
        self.count_plays().await;
    }

    /// Ends every session and stops every tuner: at the server's stop.
    pub async fn stop_all(&self) {
        let inner = &self.0;
        let ids: Vec<Uuid> = inner.state().sessions.keys().copied().collect();
        for id in ids {
            inner.end(id, EndReason::Gone);
        }
        let tuners: Vec<Arc<Tuner>> = inner.state().tuners.values().cloned().collect();
        futures_util::future::join_all(tuners.iter().map(|t| inner.halt(t))).await;
    }
}

/// Live sessions count with plays against a profile's streams.
impl playback::OtherStreams for Tuning {
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        Tuning::streams_of(self, profile, device)
    }

    fn counting(&self) -> Option<playback::StreamsCount> {
        self.0.plays.get().and_then(|plays| plays.counting())
    }
}

/// A raw stream being read: dropped, its session's reader closes.
pub struct LiveStream {
    reader: Reader,
    /// Closed as its session ends.
    ended: watch::Receiver<()>,
    guard: ReadGuard,
}

impl LiveStream {
    /// The next bytes; `None` once the tuner stopped and everything was
    /// read, or once its session ended.
    pub async fn next(&mut self) -> Option<std::io::Result<Bytes>> {
        // Nothing is ever sent: only its session going wakes this.
        let next = tokio::select! {
            biased;
            _ = self.ended.changed() => None,
            next = self.reader.next() => next,
        };
        self.guard.position.store(self.reader.position(), Ordering::Relaxed);
        next
    }

    /// As a stream of bytes, for a response's body.
    pub fn into_stream(self) -> impl futures_util::Stream<Item = std::io::Result<Bytes>> + Send + 'static {
        futures_util::stream::unfold(self, |mut stream| async move { stream.next().await.map(|item| (item, stream)) })
    }
}

struct ReadGuard {
    inner: Arc<Inner>,
    session: Uuid,
    position: Arc<AtomicU64>,
}

impl Drop for ReadGuard {
    fn drop(&mut self) {
        let now = self.inner.now();
        let mut state = self.inner.state();
        if let Some(session) = state.sessions.get_mut(&self.session) {
            session.readers = session.readers.saturating_sub(1);
            session.last_seen = now;
            session.last_read = now;
            if session.readers == 0 && session.delivery == Delivery::Ts && session.state != PlayState::Paused {
                session.state = PlayState::Paused;
                let _ = self
                    .inner
                    .changes
                    .send(LiveChange::Changed { session: session.id, profile: session.viewer.profile });
            }
        }
    }
}

/// A connection held for a local recording (wave 3). Dropped, it lets the
/// connection go, as a viewer leaving does.
pub struct Recording {
    inner: Arc<Inner>,
    tuner: Arc<Tuner>,
    reader: Option<Reader>,
}

impl Recording {
    /// The channel's stream, from live.
    pub async fn next(&mut self) -> Option<std::io::Result<Bytes>> {
        match &mut self.reader {
            Some(reader) => reader.next().await,
            None => None,
        }
    }

    pub fn connection(&self) -> Uuid {
        self.tuner.id
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.reader = None;
        let now = self.inner.now();
        let mut state = self.inner.state();
        if let Some(count) = state.recordings.get_mut(&self.tuner.id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.recordings.remove(&self.tuner.id);
            }
        }
        self.tuner.state().last_activity = now;
    }
}

/// A viewer or recording joining a tuner: until dropped, the tuner isn't
/// idle.
struct Joining {
    inner: Arc<Inner>,
    tuner: Uuid,
}

impl Drop for Joining {
    fn drop(&mut self) {
        let now = self.inner.now();
        let mut state = self.inner.state();
        if let Some(count) = state.joining.get_mut(&self.tuner) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.joining.remove(&self.tuner);
            }
        }
        if let Some(tuner) = state.tuners.get(&self.tuner) {
            tuner.state().last_activity = now;
        }
    }
}

/// A provider's limit asked in the background, while this is held.
struct Asking<'a>(&'a Inner, Uuid);

/// A provider's own limit as last asked.
#[derive(Debug, Clone, Copy)]
struct KnownLimit {
    /// What it said, or the last it said while it can't be asked.
    limit: Option<u32>,
    /// When it was asked.
    at: Duration,
    /// When it's asked again: a [`Timings::limit_for`] after an answer, a
    /// [`Timings::limit_retry`] after an ask that failed.
    due: Duration,
    /// The last ask failed: `limit` is what it said before.
    failed: bool,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.state().asking.remove(&self.1);
    }
}

/// A provider's limit asked, while this is held: its own hold of the ask
/// let go under the state's lock, the provider's entry goes when no one
/// else holds it.
struct AskGone<'a>(&'a Inner, Uuid, Option<Arc<tokio::sync::Mutex<()>>>);

impl Drop for AskGone<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        drop(self.2.take());
        if state.asked.get(&self.1).is_some_and(|a| Arc::strong_count(a) == 1) {
            state.asked.remove(&self.1);
        }
    }
}

/// The most a tuner's pause buffer holds, in bytes: `megabytes` (the
/// setting), held to a quarter of the space `free` where the cache is
/// (less what the buffers running may still take), so that a small disk
/// isn't filled, though never below the setting's least. A quarter leaves
/// the rest to recordings and the cache's other files.
fn buffer_bytes(megabytes: u32, free: Option<u64>) -> u64 {
    let set = u64::from(megabytes.max(1)) << 20;
    let least = u64::from(crate::BUFFER_MEGABYTES_AT_LEAST) << 20;
    free.map_or(set, |free| set.min((free / 4).max(least)))
}

/// Takes away what a stop that didn't finish left in `cache`: the folders
/// there now, in the background, so the server starts without waiting on a
/// large buffer's files. A tuner started meanwhile has a folder of a new
/// id, which isn't among them.
fn clear_left_behind(cache: &Path) -> Option<std::thread::JoinHandle<()>> {
    let left: Vec<PathBuf> = std::fs::read_dir(cache).ok()?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    if left.is_empty() {
        return None;
    }
    let spawned = std::thread::Builder::new().name("live-cache".into()).spawn(move || {
        for path in left {
            let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            if let Err(err) = removed
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(path = %path.display(), "a pause buffer left behind can't be taken away: {err}");
            }
        }
    });
    spawned.inspect_err(|err| tracing::warn!("pause buffers left behind can't be taken away: {err}")).ok()
}

/// The lines of a channel's picture, as a live channel's plan reads its
/// input: 0 for radio; none while not known.
fn picture_of(plan: &transcoder_api::LivePlan) -> Option<i64> {
    if plan.video == "none" { Some(0) } else { plan.height }
}

/// A live channel of a tuner's counted as read by a session not holding it
/// yet ([`Inner::choose_hls`]): given back as it's dropped, unless kept.
struct Reading<'a> {
    inner: &'a Inner,
    tuner: Arc<Tuner>,
    hls: Option<u32>,
    kept: bool,
}

impl Reading<'_> {
    /// Its session holds it now: given back as that ends.
    fn keep(mut self) -> Option<u32> {
        self.kept = true;
        self.hls
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.inner.let_go(&self.tuner, self.hls);
        }
    }
}

/// A live channel just made, not kept yet: ended in the background should
/// what made it be dropped first.
struct Orphan(Option<(Transcoder, String)>);

impl Orphan {
    fn id(&self) -> &str {
        self.0.as_ref().map_or("", |(_, id)| id)
    }

    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Orphan {
    fn drop(&mut self) {
        if let (Some((transcoder, id)), Ok(runtime)) = (self.0.take(), tokio::runtime::Handle::try_current()) {
            runtime.spawn(async move {
                end_live(&transcoder, &id).await;
            });
        }
    }
}

/// The lines a session's screen and network fit, a rung down the ladder
/// of sizes live channels are made at (480, 720, 1080, 1440, 2160): so
/// screens of nearly the same size share one; 480 at least (a size the
/// encoders take), and over 2160 as it is.
fn rung(lines: u32) -> u32 {
    const RUNGS: [u32; 5] = [480, 720, 1080, 1440, 2160];
    if lines > 2160 { lines } else { RUNGS.iter().rev().copied().find(|rung| *rung <= lines).unwrap_or(480) }
}

/// Ends the live channel `id` on `transcoder`; what fails is logged.
async fn end_live(transcoder: &Transcoder, id: &str) {
    if let Err(err) = transcoder.delete_live(id).await {
        tracing::warn!("the transcoder's live channel can't be ended: {err}");
    }
}

/// Ends every live channel the transcoder makes of the tuner, each on the
/// transcoder that made it.
async fn end_hls(tuner: &Tuner) {
    let made: Vec<Hls> = tuner.hls.lock().await.drain().map(|(_, made)| made).collect();
    for made in made {
        end_live(&made.transcoder, &made.id).await;
    }
}

/// 256 random bits, as hex.
fn stream_key(context: &Context) -> String {
    let mut bytes = [0u8; 32];
    context.random().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether two stream keys are the same, compared in the same time
/// whatever matches: a key is all a stream's address asks for.
fn same_key(a: &str, b: &str) -> bool {
    subtle::ConstantTimeEq::ct_eq(a.as_bytes(), b.as_bytes()).into()
}

fn gone_by_key(state: &State, key: &str) -> Gone {
    state.ended.iter().find(|e| same_key(&e.1, key)).map_or(Gone::NotFound, |e| Gone::Ended(e.3.clone()))
}

fn gone_by_id(state: &State, profile: Uuid, id: Uuid) -> Gone {
    state.ended.iter().find(|e| e.0 == id && e.2 == profile).map_or(Gone::NotFound, |e| Gone::Ended(e.3.clone()))
}

/// Where a feed's quality sits for a screen: the closest at or under what
/// it shows first, then larger ones, then those that don't say.
fn quality_fit(quality: Option<Quality>, max_height: Option<u32>) -> u32 {
    let rank = |q: Quality| match q {
        Quality::Sd => 0u32,
        Quality::Hd => 1,
        Quality::Fhd => 2,
        Quality::Uhd => 3,
    };
    let wanted = match max_height {
        Some(h) if h <= 576 => 0,
        Some(h) if h <= 720 => 1,
        Some(h) if h <= 1080 => 2,
        _ => 3,
    };
    match quality.map(rank) {
        Some(q) if q <= wanted => wanted - q,
        Some(q) => 4 + (q - wanted),
        None => 3,
    }
}

impl Inner {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn now(&self) -> Duration {
        self.context.clock().elapsed()
    }

    fn transcoder(&self) -> Option<Transcoder> {
        self.transcoders.as_ref().and_then(Transcoders::current)
    }

    fn provider(&self, id: Uuid) -> Option<Arc<dyn LiveProvider>> {
        let connection = self.live.0.connections.get(id)?;
        provider_of(connection.as_ref())
    }

    fn behind(&self, session: &Session) -> u64 {
        if session.readers > 0 {
            session.tuner.buffer.behind_ms(session.position.load(Ordering::Relaxed))
        } else {
            session.reported_behind
        }
    }

    fn session_state(&self, session: &Session) -> SessionState {
        let tuner = session.tuner.state();
        let mut bounds = session.tuner.buffer.bounds();
        if let Some(from) = session.held_from {
            let since = u64::try_from(self.now().saturating_sub(from).as_millis()).unwrap_or(u64::MAX);
            bounds.held_ms = bounds.held_ms.min(since);
        }
        SessionState {
            session: session.id,
            channel: session.tuner.channel.clone(),
            delivery: session.delivery,
            state: session.state,
            behind_ms: self.behind(session),
            bounds,
            now: None,
            failing_over: tuner.failing_over,
            connected: tuner.connected,
        }
    }

    /// No viewer or recording holds the tuner.
    fn unwatched(&self, tuner: &Tuner) -> bool {
        let state = self.state();
        !state.sessions.values().any(|s| s.tuner.id == tuner.id)
            && !state.recordings.contains_key(&tuner.id)
            && !state.joining.contains_key(&tuner.id)
    }

    fn linger_if_unwatched(&self, tuner: &Tuner) {
        if self.unwatched(tuner) {
            tuner.state().last_activity = self.now();
        }
    }

    /// Ends a session, remembering why. Whether there was one.
    fn end(&self, id: Uuid, reason: EndReason) -> bool {
        let now = self.now();
        let session = {
            let mut state = self.state();
            let Some(session) = state.sessions.remove(&id) else { return false };
            // The last of the sessions reading a smaller picture: its
            // channel goes, while the channel's own stays for the others.
            if let Some(hls) = session.hls {
                self.let_go(&session.tuner, hls);
            }
            if session.due(now) && state.to_count.len() < TO_COUNT_AT_MOST {
                state.to_count.push(Played::of(&session.tuner));
            }
            state.ended.push_back((id, session.key.clone(), session.viewer.profile, reason.clone(), now));
            while state.ended.len() > ENDED_KEPT
                || state.ended.front().is_some_and(|e| now.saturating_sub(e.4) > ENDED_FOR)
            {
                state.ended.pop_front();
            }
            session
        };
        session.tuner.state().last_activity = now;
        let profile = session.viewer.profile;
        let _ = self.changes.send(LiveChange::Ended { session: id, profile });
        let _ = self.endings.send(Ending { session: id, profile, reason });
        true
    }

    /// Which of the tuner's live channels a session reads whose screen and
    /// network fit `fits` lines ([`Inner::hls_key`]), counted as read by
    /// it before it's made, so it isn't ended as no one's: given back with
    /// [`Inner::let_go`] as the [`Reading`] is dropped, unless its session
    /// keeps it.
    async fn choose_hls<'a>(&'a self, tuner: &Arc<Tuner>, fits: Option<u32>) -> Reading<'a> {
        let hls = self.hls_key(tuner, fits).await;
        if let Some(lines) = hls {
            tuner.ask(lines, true);
        }
        Reading { inner: self, tuner: tuner.clone(), hls, kept: false }
    }

    /// As [`Inner::read_hls`], of the live channel `reading` chose, or the
    /// channel's own in its place ([`Inner::falls_back`]).
    async fn read_chosen<'a>(
        &'a self,
        tuner: &Arc<Tuner>,
        transcoder: &Transcoder,
        reading: Reading<'a>,
    ) -> (Reading<'a>, Result<Option<(Hls, bool)>, HlsError>) {
        let read = self.read_hls(tuner, transcoder, reading.hls).await;
        if let Err(err) = &read
            && self.falls_back(tuner, reading.hls, err).await
        {
            drop(reading);
            let own = Reading { inner: self, tuner: tuner.clone(), hls: None, kept: false };
            let read = self.read_hls(tuner, transcoder, None).await;
            return (own, read);
        }
        (reading, read)
    }

    /// Whether a read of the tuner's live channel of at most `hls` lines
    /// that failed with `err` reads the channel's own instead: a smaller one
    /// the transcoder can't make (its slots all busy, say), where the
    /// channel's own is made already, or the transcoder said just now it has
    /// no slot for one.
    async fn falls_back(&self, tuner: &Tuner, hls: Option<u32>, err: &HlsError) -> bool {
        let (Some(lines), HlsError::Transcoder(why)) = (hls, err) else { return false };
        let no_slot = tuner.had_no_slot(lines, self.now().saturating_sub(NO_SLOT_FOR));
        if !no_slot && !tuner.hls.lock().await.contains_key(&None) {
            return false;
        }
        tracing::info!(channel = %tuner.channel.id, "a {lines}p channel can't be made, so the channel's own is read: {why}");
        true
    }

    /// The tuner's live channel of at most `hls` lines was made (again)
    /// at `since`: its readers hold no more than came since. A later bound
    /// (the feed a session's tuner moved to) stays.
    fn made_again(&self, tuner: &Tuner, hls: Option<u32>, since: Duration) {
        let mut state = self.state();
        for session in state.sessions.values_mut().filter(|s| s.tuner.id == tuner.id && s.hls == Some(hls)) {
            session.held_from = session.held_from.max(Some(since));
        }
    }

    /// One fewer session reads the tuner's live channel of at most `hls`
    /// lines: the last gone, that channel ends. The channel's own (`None`)
    /// stays while the tuner does.
    fn let_go(&self, tuner: &Arc<Tuner>, hls: Option<u32>) {
        if let Some(lines) = hls
            && tuner.ask(lines, false) == 0
        {
            self.end_smaller(tuner, lines);
        }
    }

    /// Ends the tuner's live channel made smaller of at most `lines`, in
    /// the background, unless a session reads it again meanwhile.
    /// Ended on the transcoder that made it, connected now or not.
    fn end_smaller(&self, tuner: &Arc<Tuner>, lines: u32) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let tuner = tuner.clone();
        runtime.spawn(async move {
            let made = {
                let mut hls = tuner.hls.lock().await;
                if tuner.asking(lines) > 0 { None } else { hls.remove(&Some(lines)) }
            };
            if let Some(made) = made {
                end_live(&made.transcoder, &made.id).await;
            }
        });
    }

    fn end_where(&self, matches: impl Fn(&Session) -> bool, reason: &EndReason) -> usize {
        let ids: Vec<Uuid> = self.state().sessions.values().filter(|s| matches(s)).map(|s| s.id).collect();
        ids.into_iter().filter(|id| self.end(*id, reason.clone())).count()
    }

    /// The limit of a provider's connections: set by hand, else what it
    /// says, else one; kept a while.
    async fn limit_of(self: &Arc<Self>, feed: &FeedRow) -> u32 {
        self.provider_limit(feed.provider, feed.limit).await
    }

    /// A provider's connections: `set` by hand, else its own where it
    /// says, else 1. While its last ask failed, the limit it gave before
    /// (else 1) is used at once, and it's asked again in the background
    /// ([`Tuning::sweep`]): a tune doesn't wait on a provider that isn't
    /// answering.
    async fn provider_limit(self: &Arc<Self>, provider_id: Uuid, set: Option<i64>) -> u32 {
        if let Some(limit) = set.filter(|l| *l > 0) {
            return u32::try_from(limit).unwrap_or(u32::MAX);
        }
        let failed = self.state().limits.get(&provider_id).is_some_and(|known| known.failed);
        let limit = if failed { self.known_limit(provider_id) } else { self.own_limit(provider_id).await };
        limit.unwrap_or(1).max(1)
    }

    /// A provider's own limit as last asked, without asking: asked in the
    /// background when it isn't known or is due again.
    fn known_limit(self: &Arc<Self>, provider_id: Uuid) -> Option<u32> {
        let now = self.now();
        let cached = {
            let mut state = self.state();
            let cached = state.limits.get(&provider_id).copied();
            let due = cached.is_none_or(|known| now >= known.due);
            // One ask at a time: a slow provider isn't asked again meanwhile.
            if due && state.asking.insert(provider_id) {
                let inner = self.clone();
                tokio::spawn(async move {
                    // Let go however the ask ends.
                    let _asking = Asking(&inner, provider_id);
                    inner.own_limit(provider_id).await;
                });
            }
            cached
        };
        cached.and_then(|known| known.limit)
    }

    /// A provider's own limit, where it says: asked at most once a
    /// [`Timings::limit_for`]. While it can't be asked, the last it said is
    /// kept (`None` if it never said), and it's asked again a
    /// [`Timings::limit_retry`] on.
    async fn own_limit(&self, provider_id: Uuid) -> Option<u32> {
        let fresh = || {
            let now = self.now();
            self.state().limits.get(&provider_id).copied().filter(|known| now < known.due).map(|known| known.limit)
        };
        if let Some(limit) = fresh() {
            return limit;
        }
        // One ask of a provider at a time: a tune meeting the background's
        // ask waits for its answer rather than asking again.
        // However this ends: no one else waiting, the provider's ask goes,
        // so one removed leaves nothing behind. Let go after the lock.
        let gone = AskGone(self, provider_id, Some(self.state().asked.entry(provider_id).or_default().clone()));
        let _held = match &gone.2 {
            Some(asking) => Some(asking.lock().await),
            None => None,
        };
        if let Some(limit) = fresh() {
            return limit;
        }
        let now = self.now();
        // `None` where the ask failed: no provider, an error, no answer.
        let answer = match self.provider(provider_id) {
            Some(provider) if !provider.capabilities().limit_known => Some(None),
            Some(provider) => match tokio::time::timeout(self.timings.tune_wait, provider.connections()).await {
                Ok(Ok(status)) => Some(status.limit),
                _ => None,
            },
            None => None,
        };
        // Due again counted from the answer: a slow ask isn't due at once.
        let answered = self.now();
        // An answer asked for later, already kept, isn't overwritten.
        let mut state = self.state();
        let before = state.limits.get(&provider_id).copied();
        let known = match answer {
            Some(limit) => KnownLimit { limit, at: now, due: answered + self.timings.limit_for, failed: false },
            None => KnownLimit {
                limit: before.and_then(|known| known.limit),
                at: now,
                due: answered + self.timings.limit_retry,
                failed: true,
            },
        };
        if before.is_none_or(|known| known.at <= now) {
            state.limits.insert(provider_id, known);
        }
        known.limit
    }

    /// The tuners holding a provider's connections, and who holds each,
    /// with the session `replaced` not counted as watching: a viewer
    /// changing channel lets its own connection go.
    fn in_use_but(&self, provider: Uuid, replaced: Option<Uuid>) -> Holding {
        holding(&self.state(), provider, None, replaced)
    }

    /// What the rules see of a provider's connections: its tuners', and the
    /// one a background retry holds, last, which nothing takes.
    fn uses(&self, holding: &Holding, provider: Uuid) -> Vec<InUse> {
        uses(&self.state(), holding, provider)
    }

    /// Claims `provider`'s connection for a background retry, unless a
    /// tuner holds one of its: in one look, so a tuner failing over to it
    /// meanwhile is seen, or sees the claim.
    fn claim_retry(&self, provider: Uuid) -> bool {
        let mut state = self.state();
        if state.tuners.values().any(|t| t.holds(provider)) {
            return false;
        }
        state.retrying = Some(provider);
        true
    }

    /// `profile`'s live sessions as its streams count them: but the one on
    /// `device`, which what starts there ends, the one `replaces`, and one
    /// another session of the profile's takes the place of, while that
    /// starts (a cast changing channel: one stream).
    fn streams_of(&self, state: &State, profile: Uuid, device: Uuid, replaces: Option<Uuid>) -> Vec<Uuid> {
        let mine = || state.sessions.values().filter(|s| s.viewer.profile == profile);
        let giving_way: Vec<Uuid> = mine().filter_map(|s| s.replaces).collect();
        mine()
            .filter(|s| s.device != device && Some(s.id) != replaces && !giving_way.contains(&s.id))
            .map(|s| s.id)
            .collect()
    }

    /// Whether one more session of `watch`'s fits its profile's `most`
    /// streams, its plays read now.
    fn check_streams(&self, state: &State, watch: &Watch, most: usize) -> Result<(), TuneError> {
        self.fits(state, (watch.viewer.profile, watch.device), watch.replaces, &watch.uncounted, most)
    }

    /// Whether one more session of `profile`'s on `device`, taking the
    /// place of `replaces`, fits its `most` streams, its plays read now,
    /// but those `uncounted`.
    fn fits(
        &self,
        state: &State,
        (profile, device): (Uuid, Uuid),
        replaces: Option<Uuid>,
        uncounted: &[Uuid],
        most: usize,
    ) -> Result<(), TuneError> {
        let mut holding = self.streams_of(state, profile, device, replaces);
        if let Some(plays) = self.plays.get() {
            holding.extend(plays.streams_of(profile, device));
        }
        holding.retain(|id| !uncounted.contains(id));
        if holding.len() >= most {
            return Err(TuneError::StreamsLimit(holding));
        }
        Ok(())
    }
}

/// The tuners holding a provider's connections, and who holds each: but
/// the tuner `except`, and with the session `replaced` not counted as
/// watching.
fn holding(state: &State, provider: Uuid, except: Option<Uuid>, replaced: Option<Uuid>) -> Holding {
    state
        .tuners
        .values()
        .filter(|t| Some(t.id) != except && t.holds(provider))
        .map(|t| {
            let recording = state.recordings.contains_key(&t.id);
            let watched = state.sessions.values().any(|s| s.tuner.id == t.id && Some(s.id) != replaced)
                || state.joining.contains_key(&t.id);
            let holder = if recording { Holder::LocalRecording } else { Holder::LocalViewers };
            (t.clone(), InUse { holder, idle: !recording && !watched })
        })
        .collect()
}

/// What the rules see of a provider's connections: its tuners', and the one
/// a background retry holds, last, which nothing takes.
fn uses(state: &State, holding: &Holding, provider: Uuid) -> Vec<InUse> {
    let mut uses: Vec<InUse> = holding.iter().map(|(_, u)| *u).collect();
    if state.retrying == Some(provider) {
        uses.push(InUse { holder: Holder::LocalRecording, idle: false });
    }
    uses
}

impl Inner {
    /// The connection taking it over would free, and who watches it.
    fn busy(&self, tuner: &Tuner, asking: &Viewer) -> Busy {
        let state = self.state();
        let recording = state.recordings.contains_key(&tuner.id);
        let viewers: Vec<BusyViewer> = state
            .sessions
            .values()
            .filter(|s| s.tuner.id == tuner.id)
            .map(|s| BusyViewer {
                account: s.viewer.account,
                profile: s.viewer.profile,
                name: s.viewer.name.clone(),
                admin: s.viewer.admin,
                client: s.client.clone(),
                small: s.small,
            })
            .collect();
        let watchers: Vec<Watcher> = viewers.iter().map(|v| Watcher { account: v.account, admin: v.admin }).collect();
        let can_take_over = !viewers.is_empty() && may_take_over(asking.account, asking.admin, recording, &watchers);
        Busy {
            connection: tuner.id,
            provider: tuner.state().provider_name.clone(),
            channel: tuner.channel.clone(),
            recording,
            viewers,
            can_take_over,
        }
    }

    /// The running tuner of a viewer's channel, or a new one.
    async fn tuner_for(
        self: &Arc<Self>,
        watch: &Watch,
        channel: &ChannelRow,
    ) -> Result<(Arc<Tuner>, Joining), TuneError> {
        self.tuner_with(channel, Holder::LocalViewers, Some(&watch.viewer), Some(watch)).await
    }

    /// The channel's running tuner, or a new one, held by the one asking
    /// until its session or claim does.
    async fn tuner_with(
        self: &Arc<Self>,
        channel: &ChannelRow,
        claimant: Holder,
        viewer: Option<&Viewer>,
        watch: Option<&Watch>,
    ) -> Result<(Arc<Tuner>, Joining), TuneError> {
        let _starting = self.starting.lock().await;
        let tuner = self.choose_tuner(channel, claimant, viewer, watch).await?;
        let now = self.now();
        tuner.state().last_activity = now;
        *self.state().joining.entry(tuner.id).or_default() += 1;
        let joining = Joining { inner: self.clone(), tuner: tuner.id };
        Ok((tuner, joining))
    }

    async fn choose_tuner(
        self: &Arc<Self>,
        channel: &ChannelRow,
        claimant: Holder,
        viewer: Option<&Viewer>,
        watch: Option<&Watch>,
    ) -> Result<Arc<Tuner>, TuneError> {
        let running = self.state().tuners.values().find(|t| t.channel.id == channel.id && t.is_live()).cloned();
        if let Some(tuner) = running {
            return Ok(tuner);
        }
        let feeds = self.live.feeds_of(channel.id).await?;
        if feeds.is_empty() {
            return Err(TuneError::Offline);
        }
        let max_height = watch.and_then(|w| w.plays.fits_lines());
        // Each provider's decision, once.
        let mut decisions: HashMap<Uuid, (Decision, Holding)> = HashMap::new();
        let mut limits: HashMap<Uuid, u32> = HashMap::new();
        for feed in &feeds {
            if decisions.contains_key(&feed.provider) || self.provider(feed.provider).is_none() {
                continue;
            }
            let limit = self.limit_of(feed).await;
            limits.insert(feed.provider, limit);
            // Only a session of the asking profile's own gives way.
            let replaced = watch.and_then(|w| {
                let old = w.replaces?;
                let state = self.state();
                state.sessions.get(&old).is_some_and(|s| s.viewer.profile == w.viewer.profile).then_some(old)
            });
            let in_use = self.in_use_but(feed.provider, replaced);
            let uses = self.uses(&in_use, feed.provider);
            let reserve = u32::try_from(feed.reserve.max(0)).unwrap_or(0);
            decisions.insert(feed.provider, (decide(claimant, limit, reserve, &uses), in_use));
        }
        let free = |feed: &FeedRow| {
            decisions.get(&feed.provider).is_some_and(|(d, _)| matches!(d, Decision::Free | Decision::LetGo(_)))
        };
        let mut order: Vec<usize> = (0..feeds.len()).filter(|i| decisions.contains_key(&feeds[*i].provider)).collect();
        order.sort_by_key(|i| {
            let f = &feeds[*i];
            (f.offline(), !free(f), quality_fit(f.quality, max_height), f.position, *i)
        });
        if order.is_empty() {
            return Err(TuneError::Offline);
        }
        // A feed with a connection free, or one let go, or taken back.
        let chosen = order.iter().copied().find(|i| free(&feeds[*i]));
        if let Some(index) = chosen {
            if let Some((Decision::LetGo(at), in_use)) = decisions.get(&feeds[index].provider) {
                let halted = &in_use[*at].0;
                self.halt(halted).await;
                // The session this replaces can't go on without its
                // connection: it ends now, whether or not this one starts.
                if let Some(old) = watch.and_then(|w| w.replaces) {
                    let on_it = self.state().sessions.get(&old).is_some_and(|s| {
                        s.tuner.id == halted.id && watch.is_some_and(|w| s.viewer.profile == w.viewer.profile)
                    });
                    if on_it {
                        self.end(old, EndReason::Replaced);
                    }
                }
            }
            return self.start(channel, feeds, index).await;
        }
        if claimant == Holder::LocalRecording {
            for index in order.iter().copied() {
                if let Some((Decision::Record(at), in_use)) = decisions.get(&feeds[index].provider) {
                    let taken = in_use[*at].0.clone();
                    let reason = EndReason::Recording { channel: channel.name.clone() };
                    self.end_where(|s| s.tuner.id == taken.id, &reason);
                    self.halt(&taken).await;
                    return self.start(channel, feeds, index).await;
                }
            }
            return Err(TuneError::NoConnectionFree(Vec::new()));
        }
        let viewer = viewer.ok_or(TuneError::NoConnectionFree(Vec::new()))?;
        // Taking one over, where they may.
        if let Some(connection) = watch.and_then(|w| w.take_over) {
            let target = order.iter().copied().find_map(|i| {
                let (_, in_use) = decisions.get(&feeds[i].provider)?;
                in_use.iter().find(|(t, _)| t.id == connection).map(|(t, _)| (i, t.clone()))
            });
            let Some((index, taken)) = target else { return Err(TuneError::NotYours) };
            if !self.busy(&taken, viewer).can_take_over {
                return Err(TuneError::NotYours);
            }
            // The viewer's own session this gives way to ends as replaced,
            // not taken over by themselves.
            if let Some(old) = watch.and_then(|w| w.replaces) {
                let theirs = self
                    .state()
                    .sessions
                    .get(&old)
                    .is_some_and(|s| s.tuner.id == taken.id && s.viewer.profile == viewer.profile);
                if theirs {
                    self.end(old, EndReason::Replaced);
                }
            }
            let reason = EndReason::TakenOver {
                by: viewer.name.clone(),
                by_profile: viewer.profile,
                channel: channel.name.clone(),
                device: watch.map(|w| w.client.device.clone()).unwrap_or_default(),
                provider: taken.state().provider_name.clone(),
                limit: limits.get(&feeds[index].provider).copied().unwrap_or(1),
            };
            self.end_where(|s| s.tuner.id == taken.id, &reason);
            self.halt(&taken).await;
            return self.start(channel, feeds, index).await;
        }
        // What holds each connection the channel could use.
        let mut busy = Vec::new();
        let mut seen = Vec::new();
        for index in order {
            let provider = feeds[index].provider;
            if seen.contains(&provider) {
                continue;
            }
            seen.push(provider);
            if let Some((_, in_use)) = decisions.get(&provider) {
                busy.extend(in_use.iter().map(|(t, _)| self.busy(t, viewer)));
            }
        }
        Err(TuneError::NoConnectionFree(busy))
    }

    /// Starts a tuner of `channel` on `feeds[index]`.
    async fn start(
        self: &Arc<Self>,
        channel: &ChannelRow,
        feeds: Vec<FeedRow>,
        index: usize,
    ) -> Result<Arc<Tuner>, TuneError> {
        let feed = &feeds[index];
        let provider = self.provider(feed.provider).ok_or(TuneError::Offline)?;
        let name = self.live.provider_name(feed.provider).await;
        let settings = self.live.settings().await?;
        let id = self.context.new_id();
        let minutes = u64::from(settings.buffer_minutes.max(1));
        let cache = self.cache.clone();
        let free = tokio::task::spawn_blocking(move || {
            // Made first: a folder not there yet has no space to read.
            let _ = std::fs::create_dir_all(&cache);
            playback::machine::free_space(&cache)
        })
        .await
        .ok()
        .flatten();
        // What the buffers running may still take isn't free for this one.
        // Tuners start one at a time (`starting`), each among the running
        // before the next starts, so two asked at once count each other's.
        let running: Vec<Arc<Tuner>> = self.state().tuners.values().filter(|t| t.is_live()).cloned().collect();
        let promised: u64 = running.iter().map(|t| t.buffer.room()).sum();
        let (buffer, writer) = Buffer::new(
            self.cache.join(id.simple().to_string()),
            self.context.clone(),
            Duration::from_secs(minutes * 60),
            buffer_bytes(settings.buffer_megabytes, free.map(|free| free.saturating_sub(promised))),
        )
        .await?;
        let now = self.now();
        let tuner = Arc::new(Tuner {
            id,
            channel: channel.clone(),
            feeds,
            buffer,
            state: Mutex::new(TunerState {
                feed: index,
                provider,
                provider_name: name,
                tried: vec![index],
                connected: false,
                failing_over: false,
                offline: false,
                ended: false,
                error: None,
                bytes_in: 0,
                last_byte: now,
                last_activity: now,
                rate: (now, 0, 0),
                switch_to: None,
                leaving: None,
                picture: None,
                moves: 0,
            }),
            stop: watch::channel(false).0,
            kick: Notify::new(),
            switch: Notify::new(),
            done: watch::channel(false).0,
            hls: tokio::sync::Mutex::default(),
            making: Mutex::default(),
            asked: Mutex::default(),
            no_slot: Mutex::default(),
        });
        self.state().tuners.insert(id, tuner.clone());
        tokio::spawn(tuner::pull(self.clone(), tuner.clone(), writer));
        Ok(tuner)
    }

    /// Stops a tuner, and waits for its connection to close.
    async fn halt(&self, tuner: &Tuner) {
        tuner.halt();
        let mut done = tuner.done.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(5), done.wait_for(|done| *done)).await;
        self.take_away(tuner).await;
    }

    /// Takes a stopped tuner away: its buffer's files, its HLS.
    pub(crate) async fn take_away(&self, tuner: &Tuner) {
        self.state().tuners.remove(&tuner.id);
        tuner.buffer.remove().await;
        end_hls(tuner).await;
    }

    /// Which of the tuner's live channels a session reads whose screen and
    /// network fit `fits` lines (`None`: any): the channel's own where they
    /// fit its picture (or one already made that makes all of it); else one
    /// of that many lines. The picture is known once a live channel of the
    /// tuner's has read it, waited for while one is made; till then, a
    /// screen's own size is asked for. A size the transcoder had no slot for
    /// a minute ago or less reads the channel's own.
    async fn hls_key(&self, tuner: &Tuner, fits: Option<u32>) -> Option<u32> {
        // Any screen reads the channel's own once it's made: nothing to wait for.
        if fits.is_none() && tuner.hls.lock().await.contains_key(&None) {
            return None;
        }
        // A smaller one the transcoder said just now it has no slot for:
        // the channel's own, rather than failing again.
        if fits.is_some_and(|lines| tuner.had_no_slot(lines, self.now().saturating_sub(NO_SLOT_FOR))) {
            return None;
        }
        match (fits, self.picture_awaited(tuner).await) {
            (Some(fits), Some(picture)) if i64::from(fits) < picture => Some(fits),
            // The channel's own where it's made, so all who see the whole
            // picture share one.
            (_, Some(picture)) => {
                let made = tuner.hls.lock().await;
                if made.contains_key(&None) {
                    None
                } else {
                    made.keys().copied().find(|made| made.is_some_and(|l| i64::from(l) >= picture)).flatten()
                }
            }
            (fits, None) => fits,
        }
    }

    /// The lines of the channel's picture, as one of the tuner's live
    /// channels read it (its own first): 0 for radio; none while none has.
    /// Kept on the tuner once known, till it moves to another feed.
    async fn picture(&self, tuner: &Tuner) -> Option<i64> {
        let moves = {
            let state = tuner.state();
            if let Some(picture) = state.picture {
                return Some(picture);
            }
            state.moves
        };
        let made: Vec<Hls> = {
            let hls = tuner.hls.lock().await;
            let mut made: Vec<_> = hls.iter().collect();
            made.sort_by_key(|(lines, _)| lines.is_some());
            made.into_iter().map(|(_, hls)| hls.clone()).collect()
        };
        for made in made {
            match made.transcoder.live_status(&made.id).await {
                Ok(status) => {
                    if let Some(picture) = status.plan.as_ref().and_then(picture_of) {
                        // Kept only where read of a channel made since the
                        // tuner last moved: one made before reads the feed
                        // before.
                        let mut state = tuner.state();
                        if state.moves == moves && made.moves == moves {
                            state.picture = Some(picture);
                        }
                        return Some(picture);
                    }
                }
                Err(err) => {
                    tracing::warn!(channel = %tuner.channel.id, "the transcoder's live channel can't be read: {err}");
                }
            }
        }
        None
    }

    /// The channel's picture, waited for a while ([`PICTURE_WAIT`]) where
    /// the tuner has a live channel made or being made, which reads it as
    /// its input comes: in a tuner's first seconds a second session would
    /// make a second channel where it could share the first's. None where
    /// it's still not known.
    async fn picture_awaited(&self, tuner: &Tuner) -> Option<i64> {
        let mut known = None;
        let wait = async {
            loop {
                known = self.picture(tuner).await;
                if known.is_some() {
                    return;
                }
                let making = !tuner.hls.lock().await.is_empty() || tuner.is_making();
                if !making || !tuner.is_live() {
                    return;
                }
                tokio::time::sleep(PICTURE_EVERY).await;
            }
        };
        let _ = tokio::time::timeout(PICTURE_WAIT, wait).await;
        known
    }

    /// The transcoder's live channel of a tuner of at most `smaller` lines
    /// (`None`: the channel's own, at its own size), made the first time,
    /// and whether it was made now; none where no session reads it any
    /// more.
    async fn read_hls(
        &self,
        tuner: &Arc<Tuner>,
        transcoder: &Transcoder,
        smaller: Option<u32>,
    ) -> Result<Option<(Hls, bool)>, HlsError> {
        // Made one at a time for each key; the map isn't held meanwhile,
        // so every other viewer's reads go on.
        let making = tuner.making(smaller);
        let _making = making.lock().await;
        // No session reads it any more (one asked for a smaller picture
        // meanwhile): none is made or handed out.
        if smaller.is_some_and(|lines| tuner.asking(lines) == 0) {
            return Ok(None);
        }
        if let Some(made) = tuner.hls.lock().await.get(&smaller) {
            return Ok(Some((made.clone(), false)));
        }
        // Never over a buffer no longer written: nothing would end it.
        if !tuner.is_live() {
            return Err(HlsError::Stopped);
        }
        if let Some(lines) = smaller
            && tuner.had_no_slot(lines, self.now().saturating_sub(NO_SLOT_FOR))
        {
            return Err(HlsError::Transcoder("every transcode slot was taken".into()));
        }
        let minutes = self.live.settings().await.map_or(5, |s| s.buffer_minutes);
        let request = transcoder_api::LiveRequest {
            label: Some(tuner.channel.name.clone()),
            max_height: smaller,
            window_seconds: Some(minutes.max(1) * 60),
            ..transcoder_api::LiveRequest::default()
        };
        // Made apart from the read, which may be dropped meanwhile (its
        // request canceled): one made for no one then is ended at once,
        // not left to the transcoder's idle stop.
        // It's sent as an [`Orphan`], so one never received is ended too.
        let (made_tx, made_rx) = tokio::sync::oneshot::channel();
        let making_on = transcoder.clone();
        tokio::spawn(async move {
            let created = making_on.create_live(&request).await;
            let _ = made_tx.send(created.map(|created| Orphan(Some((making_on, created.id)))));
        });
        // Ended should the read be dropped before it's kept.
        let orphan = made_rx
            .await
            .map_err(|_| HlsError::Transcoder("the live channel's making stopped".into()))?
            .map_err(|err| HlsError::Transcoder(err.to_string()))?;
        let created_id = orphan.id().to_owned();
        let mut hls = tuner.hls.lock().await;
        // The tuner stopped meanwhile, or the sessions that asked for a
        // smaller one ended: it goes.
        let unread = smaller.is_some_and(|lines| tuner.asking(lines) == 0);
        if !tuner.is_live() || unread {
            drop(hls);
            // Ended before another's made in its place.
            end_live(transcoder, &created_id).await;
            orphan.keep();
            // No one asking isn't a failure: the read finds none, as its session ended.
            return if unread { Ok(None) } else { Err(HlsError::Stopped) };
        }
        let reader = tuner.buffer.reader(From::Live);
        let input = futures_util::stream::unfold(reader, |mut r| async move { r.next().await.map(|item| (item, r)) });
        let (feeding, id) = (transcoder.clone(), created_id.clone());
        let (fed, context) = (tuner.clone(), self.context.clone());
        tokio::spawn(async move {
            // Ended by the tuner stopping, it's ended where the tuner is
            // taken away. Ended otherwise (the transcoder restarted, stopped
            // it idle, or FFmpeg stopped), the next HLS request makes another.
            if let Err(err) = feeding.feed_live(&id, input).await {
                tracing::info!(channel = %fed.channel.id, "a live channel's input to the transcoder ended: {err}");
                // A smaller one it had no slot for (they're taken as its
                // input's read): not made again a while. The answer saying
                // so can be lost, as the transcoder closes the connection
                // with the input unread (Windows drops what came before the
                // reset) or garbled: the channel's status says it too.
                if let Some(lines) = smaller {
                    let code = match err.code() {
                        Some(code) if code != "unknown" => Some(code.to_owned()),
                        _ => feeding.live_status(&id).await.ok().and_then(|status| status.error_code),
                    };
                    if code.as_deref() == Some("busy") {
                        fed.no_slot_for(lines, context.clock().elapsed());
                    }
                }
            }
            if fed.is_live() {
                let mut hls = fed.hls.lock().await;
                if hls.get(&smaller).is_some_and(|made| made.id == id) {
                    hls.remove(&smaller);
                    drop(hls);
                    end_live(&feeding, &id).await;
                }
            }
        });
        let moves = tuner.state().moves;
        let made = Hls { id: created_id, transcoder: transcoder.clone(), since: self.now(), moves };
        hls.insert(smaller, made.clone());
        orphan.keep();
        Ok(Some((made, true)))
    }

    // What the tuner's pull tells.

    pub(crate) async fn unplayable(&self, feed: &FeedRow) {
        if let Err(err) = self.live.mark_unplayable(feed.provider, &feed.feed).await {
            tracing::warn!("a feed can't be marked offline: {err}");
        }
    }

    pub(crate) async fn played(&self, feed: &FeedRow) {
        if feed.unplayable
            && let Err(err) = self.live.mark_played(feed.provider, &feed.feed).await
        {
            tracing::warn!("a feed can't be marked online: {err}");
        }
    }

    /// Its sessions' players learn of a failover through their state.
    pub(crate) fn tuner_changed(&self, tuner: &Tuner) {
        let state = self.state();
        for session in state.sessions.values().filter(|s| s.tuner.id == tuner.id) {
            let _ = self.changes.send(LiveChange::Changed { session: session.id, profile: session.viewer.profile });
        }
    }

    /// The pull ended: offline, its sessions end.
    pub(crate) fn tuner_ended(&self, tuner: &Tuner) {
        if tuner.state().offline {
            self.end_where(|s| s.tuner.id == tuner.id, &EndReason::Offline);
        }
        self.woken.notify_one();
    }

    /// Moves `tuner`, which only the session `id` watches, to the
    /// channel's own 1080p feed (as its feed's name says) where that feed's
    /// provider has a connection free, and waits for it to play. Decided and
    /// moved in one look, as [`Inner::next_feed`] does, so the connection is
    /// counted taken at once. Its HLS is then made again from it, if still
    /// no one else watches. Whether it plays from that feed now.
    async fn to_own_smaller(self: &Arc<Self>, tuner: &Arc<Tuner>, id: Uuid) -> bool {
        let current = tuner.state().feed;
        if tuner.feeds.get(current).is_some_and(|f| f.quality == Some(Quality::Fhd)) {
            return false;
        }
        let mut order: Vec<usize> = (0..tuner.feeds.len())
            .filter(|i| *i != current && tuner.feeds[*i].quality == Some(Quality::Fhd) && !tuner.feeds[*i].offline())
            .collect();
        order.sort_by_key(|i| (tuner.feeds[*i].position, *i));
        let mut chosen = None;
        for index in order {
            let feed = &tuner.feeds[index];
            let Some(provider) = self.provider(feed.provider) else { continue };
            let limit = self.limit_of(feed).await;
            let name = self.live.provider_name(feed.provider).await;
            let reserve = u32::try_from(feed.reserve.max(0)).unwrap_or(0);
            let mut held = self.state();
            if !self.alone(&held, tuner, id) {
                return false;
            }
            // The tuner's own connection counts as free: it lets it go.
            let in_use = uses(&held, &holding(&held, feed.provider, Some(tuner.id), None), feed.provider);
            if decide(Holder::LocalViewers, limit, reserve, &in_use) == Decision::Free {
                let mut state = tuner.state();
                let left = tuner.feeds[state.feed].provider;
                state.leaving = (left != feed.provider).then_some(left);
                state.moved_to(index);
                state.provider = provider;
                state.provider_name = name;
                state.tried = vec![index];
                state.connected = false;
                state.switch_to = Some(index);
                drop(state);
                if let Some(session) = held.sessions.get_mut(&id) {
                    session.own_smaller = true;
                }
                chosen = Some(index);
                break;
            }
        }
        let Some(index) = chosen else { return false };
        // A permit, kept if the pull isn't reading just now.
        tuner.switch.notify_one();
        let mut stop = tuner.stop.subscribe();
        let wait = async {
            loop {
                {
                    let state = tuner.state();
                    if state.ended || state.feed != index || (state.switch_to.is_none() && state.connected) {
                        break;
                    }
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(50)) => {}
                    _ = stop.changed() => break,
                }
            }
        };
        let _ = tokio::time::timeout(self.timings.first_bytes, wait).await;
        let moved = {
            let state = tuner.state();
            !state.ended && state.feed == index && state.switch_to.is_none() && state.connected
        };
        if !moved {
            // Not playing it in time: the pull goes on with it, and the picture is made smaller too.
            return false;
        }
        tracing::info!(channel = %tuner.channel.id, session = %id, "a player that can't decode the picture moved to the channel's 1080p feed");
        // The tuner's HLS was made from the bigger picture: made again from
        // this one at the next read, unless someone joined meanwhile and
        // reads it. Alone, every live channel it has is the session's.
        if !self.alone(&self.state(), tuner, id) {
            return true;
        }
        end_hls(tuner).await;
        true
    }

    /// Whether only the session `id` uses `tuner`: no other session, no
    /// recording, no one joining.
    fn alone(&self, state: &State, tuner: &Tuner, id: Uuid) -> bool {
        state.sessions.values().all(|s| s.tuner.id != tuner.id || s.id == id)
            && !state.recordings.contains_key(&tuner.id)
            && !state.joining.contains_key(&tuner.id)
    }

    /// The next feed a failing tuner moves to: one not tried yet, whose
    /// provider has a connection free, the tuner's own counted free.
    /// The tuner is moved to it at once, nothing awaited between deciding
    /// and moving, so a background retry sees its provider taken.
    pub(crate) async fn next_feed(self: &Arc<Self>, tuner: &Tuner) -> Option<()> {
        let tried = tuner.state().tried.clone();
        let mut order: Vec<usize> = (0..tuner.feeds.len()).filter(|i| !tried.contains(i)).collect();
        order.sort_by_key(|i| (tuner.feeds[*i].offline(), tuner.feeds[*i].position, *i));
        for index in order {
            let feed = &tuner.feeds[index];
            let Some(provider) = self.provider(feed.provider) else { continue };
            let limit = self.limit_of(feed).await;
            let name = self.live.provider_name(feed.provider).await;
            let reserve = u32::try_from(feed.reserve.max(0)).unwrap_or(0);
            // Decided and moved in one look, so a background retry's claim
            // is seen, or sees the tuner on it.
            let held = self.state();
            let in_use = uses(&held, &holding(&held, feed.provider, Some(tuner.id), None), feed.provider);
            if decide(Holder::LocalViewers, limit, reserve, &in_use) == Decision::Free {
                let mut state = tuner.state();
                state.moved_to(index);
                state.provider = provider;
                state.provider_name = name;
                state.tried.push(index);
                // Failed over: a move asked for meanwhile is over, and the
                // connection it left closed.
                state.switch_to = None;
                state.leaving = None;
                return Some(());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_buffer_is_held_to_a_quarter_of_the_space_free() {
        const MB: u64 = 1 << 20;
        assert_eq!(buffer_bytes(4096, None), 4096 * MB, "the setting, where free space can't be read");
        assert_eq!(buffer_bytes(4096, Some(1 << 40)), 4096 * MB, "a large disk: the setting");
        assert_eq!(buffer_bytes(4096, Some(2000 * MB)), 500 * MB, "a small one: a quarter of what's free");
        assert_eq!(buffer_bytes(4096, Some(100 * MB)), 64 * MB, "never below the setting's least");
        assert_eq!(buffer_bytes(64, Some(0)), 64 * MB);
    }

    #[test]
    fn a_screen_is_taken_a_rung_down_the_ladder() {
        assert_eq!(
            [300, 480, 768, 900, 1080, 1350, 1600, 2160, 4320].map(rung),
            [480, 480, 720, 720, 1080, 1080, 1440, 2160, 4320]
        );
    }

    #[test]
    fn a_channels_picture_is_read_from_a_live_channels_plan() {
        let uhd = transcoder_api::LivePlan { height: Some(2160), video: "h264_nvenc".into(), ..Default::default() };
        assert_eq!(picture_of(&uhd), Some(2160));
        assert_eq!(picture_of(&transcoder_api::LivePlan { video: "copy".into(), ..uhd.clone() }), Some(2160));
        // Radio has none; a picture not read yet isn't known.
        assert_eq!(picture_of(&transcoder_api::LivePlan { video: "none".into(), ..uhd.clone() }), Some(0));
        assert_eq!(picture_of(&transcoder_api::LivePlan { height: None, ..uhd }), None);
    }

    /// A provider that's never asked anything.
    struct Idle(live_api::LiveCapabilities);

    impl LiveProvider for Idle {
        fn capabilities(&self) -> &live_api::LiveCapabilities {
            &self.0
        }

        fn lineup(&self) -> integrations::BoxFuture<'_, live_api::LiveResult<live_api::Lineup>> {
            unreachable!()
        }

        fn connections(&self) -> integrations::BoxFuture<'_, live_api::LiveResult<live_api::ConnectionStatus>> {
            unreachable!()
        }

        fn tune<'a>(
            &'a self,
            _: &'a live_api::FeedId,
            _: Option<Quality>,
            _: &'a live_api::Place,
        ) -> integrations::BoxFuture<'a, live_api::LiveResult<live_api::Tuned>> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn the_connection_a_tuner_moves_off_is_held_till_it_lets_it_go() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let feed = |provider: Uuid, name: &str| FeedRow {
            provider,
            feed: live_api::FeedId(name.into()),
            name: name.into(),
            quality: None,
            unplayable: false,
            withdrawn: false,
            position: 0,
            limit: Some(1),
            reserve: 0,
        };
        let (buffer, _writer) =
            Buffer::new(dir.path().join("b"), Context::system(), Duration::from_secs(60), 1 << 30).await.unwrap();
        let tuner = Arc::new(Tuner {
            id: Uuid::from_u128(9),
            channel: ChannelRow {
                id: Uuid::from_u128(8),
                name: "Sport".into(),
                number: None,
                group: None,
                shown: true,
            },
            feeds: vec![feed(old, "uhd"), feed(new, "fhd")],
            buffer,
            state: Mutex::new(TunerState {
                // Moved to the 1080p feed, still reading the 4K one.
                feed: 1,
                provider: Arc::new(Idle(live_api::LiveCapabilities::default())),
                provider_name: String::new(),
                tried: vec![1],
                connected: false,
                failing_over: false,
                offline: false,
                ended: false,
                error: None,
                bytes_in: 0,
                last_byte: Duration::ZERO,
                last_activity: Duration::ZERO,
                rate: (Duration::ZERO, 0, 0),
                switch_to: Some(1),
                leaving: Some(old),
                picture: None,
                moves: 0,
            }),
            stop: watch::channel(false).0,
            kick: Notify::new(),
            switch: Notify::new(),
            done: watch::channel(false).0,
            hls: tokio::sync::Mutex::default(),
            making: Mutex::default(),
            asked: Mutex::default(),
            no_slot: Mutex::default(),
        });
        let mut state = State::default();
        state.tuners.insert(tuner.id, tuner.clone());
        // Watched: not idle, so its connections aren't let go.
        state.joining.insert(tuner.id, 1);
        // Both connections are held: neither provider's one is free.
        for provider in [old, new] {
            let held = uses(&state, &holding(&state, provider, None, None), provider);
            assert_eq!(held.len(), 1, "{provider} holds one");
            assert_eq!(decide(Holder::LocalViewers, 1, 0, &held), Decision::Full, "{provider}'s isn't free");
        }
        // Let go: only the new one's is.
        tuner.state().leaving = None;
        assert!(holding(&state, old, None, None).is_empty());
        assert_eq!(holding(&state, new, None, None).len(), 1);
    }
}
