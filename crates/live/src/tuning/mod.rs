//! Tuning (live.md#tuning): watching a channel. A viewer's session joins
//! the channel's running tuner, or starts one on the best feed with a
//! connection free; every viewer of a channel shares its tuner, its one
//! connection and its pause buffer. A feed that fails gives way to the
//! next; one that gives nothing is offline, tried again until it plays.
//!
//! A session lives while its stream is read or its player reports: one
//! that goes quiet for [`Timings::linger`] ends. A tuner with no viewers
//! lingers as long, then stops; one whose last viewer left on purpose
//! stops at once.
//!
//! Here is what the parts share: the running tuners and sessions, under
//! one lock, and how long things wait. `types` is what callers ask with
//! and are told. `sessions` starts and ends a viewer's session, `sign_ins`
//! those of a sign-in that ended, and `taken` those whose connection goes
//! to another channel. `starting` finds or starts a channel's tuner, moves
//! it to another feed and stops it, by the rules in `connections` and the
//! counts in `limits`; `feeds` reads the channels and their feeds. `tuner`
//! pulls a feed into its `buffer`, which `stream` and `hls` send. `upkeep`
//! is what runs on its own.

mod buffer;
pub mod connections;
mod feeds;
mod hls;
mod limits;
mod sessions;
mod sign_ins;
mod starting;
mod stream;
mod taken;
mod timeline;
mod tuner;
mod types;
mod upkeep;
pub use timeline::{Range, Timeline};

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use context::Context;
use live_api::{LiveProvider, provider_of};
use playback::{Client, LiveChange, PlayState, Transcoder, Transcoders};
use tokio::sync::{Notify, broadcast, watch};
use uuid::Uuid;

pub use buffer::{Bounds, From};
pub(crate) use feeds::OnAir;
pub use feeds::{ChannelRow, Now};
pub use hls::SMALLER;
pub use stream::{LiveStream, Recording};
use tuner::Tuner;
pub use types::{
    Allowed, Busy, BusyViewer, Delivery, EndReason, Ending, Gone, LiveSession, Plays, Report, SessionState, TuneError,
    Unplayed, Viewer, Watch, Watching,
};

use crate::Live;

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

/// A session counts for the home's Watched most once it has lasted this
/// long: a quick flick through the channels doesn't.
const PLAYED_AFTER: Duration = Duration::from_secs(60);

struct Session {
    bound: Option<timeline::Bound>,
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
    /// Viewers and recordings joining a tuner, not yet holding it, each
    /// under an id of its own: the tuner isn't idle meanwhile.
    joining: HashMap<Uuid, starting::Joiner>,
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

    /// The tuners running now.
    pub fn tuners(&self) -> usize {
        self.0.state().tuners.values().filter(|t| t.is_live()).count()
    }
}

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

    /// No viewer or recording holds the tuner.
    fn unwatched(&self, tuner: &Tuner) -> bool {
        let state = self.state();
        !state.records(tuner.id) && state.viewers_on(tuner.id).next().is_none()
    }
}
