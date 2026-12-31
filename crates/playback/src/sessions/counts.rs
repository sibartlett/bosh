//! How much plays at once: a profile's streams, counted with its Live TV
//! sessions, and the server's conversions (playback.md#sessions).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use uuid::Uuid;

use super::conversions::Conversion;
use super::{Limit, PlayError, Playback, Session, State, Who, is_replaced};
use crate::decide::Method;
use crate::settings::Settings;

/// A profile's streams that playback doesn't hold, counted with its plays
/// against its streams limit: its Live TV sessions. Given as the server
/// starts (`Api::with_tuning`); without it, plays alone count.
pub trait OtherStreams: Send + Sync + 'static {
    /// `profile`'s streams but the one on `device`, which a play starting
    /// there ends.
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid>;

    /// Live TV can replace several plays at once. Exclude them before
    /// picking one representative of each shared title.
    fn streams_except(&self, profile: Uuid, device: Option<Uuid>, replaced: &[Uuid]) -> Vec<Uuid> {
        self.streams_of(profile, device.unwrap_or_default()).into_iter().filter(|id| !replaced.contains(id)).collect()
    }

    /// The count both sides hold while they count a profile's streams and
    /// start one, so a film and a channel starting at the same moment
    /// can't both get past the limit: playback's own. `None` where there's
    /// none to share.
    fn counting(&self) -> Option<StreamsCount> {
        None
    }

    /// Ends what plays for `profile` on `device` (its film), for a channel
    /// that plays there now and needs the film's transcoder. Nothing where
    /// there's none to end.
    fn end_device<'a>(
        &'a self,
        profile: Uuid,
        device: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        let _ = (profile, device);
        Box::pin(async {})
    }
}

/// Plays count with Live TV's sessions against a profile's streams.
impl OtherStreams for Playback {
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        Playback::streams_of(self, profile, device)
    }

    fn streams_except(&self, profile: Uuid, device: Option<Uuid>, replaced: &[Uuid]) -> Vec<Uuid> {
        profile_streams(&self.state(), profile, None, |s| Some(s.device) == device || replaced.contains(&s.id))
    }

    fn counting(&self) -> Option<StreamsCount> {
        Some(self.inner.counting.clone())
    }

    fn end_device<'a>(
        &'a self,
        profile: Uuid,
        device: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            Playback::end_device(self, profile, device).await;
        })
    }
}

/// One count of a profile's streams, plays and Live TV's sessions
/// together: held while a stream is counted and started, by whichever
/// starts it. Always taken before either side's own state. Cheap to clone.
#[derive(Clone, Default)]
pub struct StreamsCount(Arc<Mutex<()>>);

impl StreamsCount {
    /// Holds the count until the guard drops: never across an await.
    pub fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Playback {
    /// `who`'s streams outside playback, but the one on its device.
    pub(super) fn other_streams(&self, who: Who) -> Vec<Uuid> {
        self.inner.other_streams.get().map(|o| o.streams_of(who.profile, who.device)).unwrap_or_default()
    }

    /// `profile`'s plays but the one on `device`, which a channel starting
    /// there ends: its streams, as Live TV counts them with its sessions.
    pub fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        let state = self.state();
        profile_streams(&state, profile, None, |s| s.device == device)
    }

    pub(super) fn check_streams(
        &self,
        who: Who,
        replaces: Option<Uuid>,
        streams: usize,
        group: Option<Uuid>,
    ) -> Result<(), PlayError> {
        let other = self.other_streams(who);
        streams_limit(&self.state(), who, replaces, streams, &other, group).map(drop)
    }

    /// The server's conversions, `(streams, video conversions)`: what an
    /// administrator set, else the [defaults](Self::default_limits), within
    /// the transcoder's own limit.
    pub fn conversion_limits(&self) -> Option<(usize, usize)> {
        self.conversion_limits_with(self.settings())
    }

    /// The conversions `settings` would give, as [`Self::conversion_limits`].
    pub fn conversion_limits_with(&self, settings: Settings) -> Option<(usize, usize)> {
        let transcoder = self.inner.transcoders.current()?;
        let (streams, videos) = self.default_limits()?;
        let set = |n: Option<u32>, default: usize| n.map_or(default, |n| usize::try_from(n).unwrap_or(usize::MAX));
        let jobs = usize::try_from(transcoder.info().limits.max_jobs).unwrap_or(usize::MAX).max(1);
        Some((set(settings.streams, streams).min(jobs), set(settings.video_conversions, videos).min(jobs)))
    }

    /// The conversions' defaults (playback.md#the-transcoder),
    /// `(streams, video conversions)`: with a hardware video encoder 4
    /// video conversions, else 1 for every 4 cores, at least 1; all streams
    /// twice that, within the transcoder's own limit. The cores are this
    /// computer's: the managed transcoder runs beside the server. `None`
    /// without a transcoder.
    pub fn default_limits(&self) -> Option<(usize, usize)> {
        let transcoder = self.inner.transcoders.current()?;
        let info = transcoder.info();
        let videos = if info.capabilities.encoders.iter().any(|e| e.hardware) {
            4
        } else {
            std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).max(1))
        };
        let jobs = usize::try_from(info.limits.max_jobs).unwrap_or(usize::MAX).max(1);
        Some(((videos * 2).min(jobs), videos.min(jobs)))
    }

    /// Count a conversion once, from startup until its last consumer leaves.
    pub fn conversions_now(&self) -> (usize, usize) {
        count_conversions(&self.state(), |_| true)
    }

    /// Whether ending `session` leaves room for another conversion where a
    /// play reached `limit`, one of the server's.
    pub fn frees_a_conversion(&self, session: Uuid, limit: Limit) -> bool {
        let Some((streams, videos)) = self.conversion_limits() else { return false };
        let state = self.state();
        let Some(job) = state.sessions.get(&session).and_then(|s| s.conversion.as_ref()) else { return false };
        if job.lost() || !(limit == Limit::Conversions || limit == Limit::VideoConversions && job.video()) {
            return false;
        }
        let (others, video) = count_conversions(&state, |s| s.id != session);
        // Past the streams' limit, the play converts no video or has room to.
        let (running, _) = count_conversions(&state, |_| true);
        others < running && others < streams && (limit == Limit::Conversions || video < videos)
    }
}

/// A conversion counts even before registration. Exclude one being
/// replaced only if no other player still needs it.
pub(super) fn count_conversions(state: &State, keep: impl Fn(&Session) -> bool) -> (usize, usize) {
    // Each start or registered consumer holds one strong reference.
    // Count pending joins too when deciding what a replacement frees.
    let mut excluded = HashMap::new();
    for s in state.sessions.values().filter(|s| !keep(s)) {
        if let Some(c) = &s.conversion {
            *excluded.entry(Arc::as_ptr(c)).or_insert(0usize) += 1;
        }
    }
    state
        .conversions
        .iter()
        .filter(|e| e.conversion.strong_count() > excluded.get(&e.conversion.as_ptr()).copied().unwrap_or(0))
        .filter_map(|e| e.conversion.upgrade())
        .filter(|c| !c.lost())
        .fold((0, 0), |(streams, videos), c| {
            let n = c
                .remake
                .sizes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .count(|id| state.sessions.get(id).is_some_and(&keep));
            (streams + n, videos + n * usize::from(c.video()))
        })
}

// Keep a real session id for the limit answer. A group counts even when
// the device that first joined it leaves.
fn profile_streams(
    state: &State,
    profile: Uuid,
    joining: Option<Uuid>,
    excluded: impl Fn(&Session) -> bool,
) -> Vec<Uuid> {
    let mut counted: HashSet<_> = joining.into_iter().collect();
    state
        .sessions
        .values()
        .filter(|s| s.profile == profile && s.ended.is_none() && !excluded(s))
        .filter(|s| {
            // A kept device and its replacement count once unless the
            // new group can continue playing when this device returns.
            let Some(next) = s.kept.and_then(|(id, _)| state.sessions.get(&id)).filter(|n| n.ended.is_none()) else {
                return true;
            };
            next.synchronized.is_some_and(|b| joining == Some(b.group) || b.peer(state, profile, next.id).is_some())
        })
        .filter(|s| counted.insert(s.queue_id()))
        .map(|s| s.id)
        .collect()
}

/// The profile's streams (playback.md#sessions), its `other` ones (Live TV
/// sessions) among them: a session a new one ends doesn't count.
pub(super) fn streams_limit(
    state: &State,
    who: Who,
    replaces: Option<Uuid>,
    streams: usize,
    other: &[Uuid],
    group: Option<Uuid>,
) -> Result<Option<Uuid>, PlayError> {
    let mut own = profile_streams(state, who.profile, group, |s| is_replaced(s, who, replaces));
    own.extend(other.iter().copied());
    if own.len() < streams {
        return Ok(None);
    }
    // Only a complete transfer can release a stream. Give it up at
    // registration when the limit has no room to keep both.
    if own.len() == streams
        && let Some(source) = group.and_then(|g| state.transfer(g, &own))
    {
        return Ok(Some(source));
    }
    Err(PlayError::LimitReached { limit: Limit::Streams, sessions: own })
}

/// A synchronized stream may keep the original play only if both fit.
pub(super) fn fits_alongside(
    state: &State,
    session: &Session,
    replaces: Option<Uuid>,
    limits: Option<(usize, usize)>,
) -> bool {
    let (Some((streams, videos)), Some(c)) = (limits, &session.conversion) else { return true };
    let (running, video) = count_conversions(state, |s| {
        // A synchronized retry ends the previous attempt but keeps the
        // original play.
        let same = s.profile == session.profile && s.device == session.device;
        !same || Some(s.id) != replaces
    });
    running <= streams && (!c.video() || video <= videos)
}

/// Whether another stream of `method` fits the server's conversions,
/// `(streams, video conversions)`; a direct play counts against neither.
pub(super) fn conversions_limit(
    state: &State,
    who: Who,
    replaces: Option<Uuid>,
    method: Method,
    (streams, videos): (usize, usize),
    started: Option<&Arc<Conversion>>,
) -> Result<(), PlayError> {
    // Joining a live conversion requires no capacity even if the
    // administrator has since lowered the limits.
    if started.is_some_and(|c| {
        state.sessions.values().any(|s| s.conversion.as_ref().is_some_and(|held| Arc::ptr_eq(c, held)))
    }) {
        return Ok(());
    }
    let keep = |s: &Session| !is_replaced(s, who, replaces);
    let (running, video) = count_conversions(state, keep);
    let additional = usize::from(started.is_none());
    let own = |video: bool| -> Vec<Uuid> {
        state
            .sessions
            .values()
            .filter(|s| {
                s.conversion.as_ref().is_some_and(|c| !c.lost() && (!video || c.video()))
                    && keep(s)
                    && s.profile == who.profile
            })
            .map(|s| s.id)
            .collect()
    };
    // The narrower first: past both, only a video conversion's end makes room.
    if started.map_or(method.converts_video(), |c| c.video()) && video + additional > videos {
        return Err(PlayError::LimitReached { limit: Limit::VideoConversions, sessions: own(true) });
    }
    if running + additional > streams {
        return Err(PlayError::LimitReached { limit: Limit::Conversions, sessions: own(false) });
    }
    Ok(())
}
