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
mod tuner;
mod types;

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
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

use crate::{Live, Seeing};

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

/// How long a feed that didn't play is given to send, tried again.
const RETRY_WAIT: Duration = Duration::from_secs(5);

/// A session counts for the home's Watched most once it has lasted this
/// long: a quick flick through the channels doesn't.
const PLAYED_AFTER: Duration = Duration::from_secs(60);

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

    /// The tuners running now.
    pub fn tuners(&self) -> usize {
        self.0.state().tuners.values().filter(|t| t.is_live()).count()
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
        !state.sessions.values().any(|s| s.tuner.id == tuner.id)
            && !state.recordings.contains_key(&tuner.id)
            && !state.joining.contains_key(&tuner.id)
    }
}
