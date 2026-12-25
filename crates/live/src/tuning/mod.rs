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
mod sign_ins;
mod starting;
mod taken;
mod tuner;
mod types;

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use context::Context;
use live_api::{LiveProvider, provider_of};
use playback::{Client, LiveChange, PlayState, StopNote, Transcoder, Transcoders};
use tokio::sync::{Notify, broadcast, watch};
use uuid::Uuid;

use buffer::Reader;
pub use buffer::{Bounds, From};
use connections::Holder;
pub(crate) use feeds::OnAir;
pub use feeds::{ChannelRow, Now};
pub use hls::SMALLER;
use hls::{HlsError, rung};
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

/// Ended sessions remembered, so their player learns why.
const ENDED_KEPT: usize = 512;
const ENDED_FOR: Duration = Duration::from_secs(600);
/// A session counts for the home's Watched most once it has lasted this
/// long: a quick flick through the channels doesn't.
const PLAYED_AFTER: Duration = Duration::from_secs(60);
/// Sessions ended uncounted kept for [`Tuning::count_plays`] at most.
const TO_COUNT_AT_MOST: usize = 4096;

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
        self.leave_where(|s| s.viewer.profile == profile && s.device == device)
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

    fn end_where(&self, matches: impl Fn(&Session) -> bool, reason: &EndReason) -> usize {
        let ids: Vec<Uuid> = self.state().sessions.values().filter(|s| matches(s)).map(|s| s.id).collect();
        ids.into_iter().filter(|id| self.end(*id, reason.clone())).count()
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
