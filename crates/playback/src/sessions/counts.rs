//! How much plays at once: a profile's streams, counted with its Live TV
//! sessions, and the server's conversions (playback.md#sessions).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use uuid::Uuid;

use super::{Limit, PlayError, Playback, Session, State, Who, is_live, is_replaced};
use crate::decide::Method;
use crate::settings::Settings;

/// A profile's streams that playback doesn't hold, counted with its plays
/// against its streams limit: its Live TV sessions. Given as the server
/// starts (`Api::with_tuning`); without it, plays alone count.
pub trait OtherStreams: Send + Sync + 'static {
    /// `profile`'s streams but the one on `device`, which a play starting
    /// there ends.
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid>;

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
        profile_streams(&state, Who { profile, device }, None, None)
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

    /// The server's conversions; none to check without a transcoder, which
    /// starting the stream then says.
    pub(super) fn check_conversions(&self, who: Who, replaces: Option<Uuid>, method: Method) -> Result<(), PlayError> {
        if method.converts_video() && !self.settings().convert_video {
            return Err(PlayError::LimitReached { limit: Limit::NoVideoConversion, sessions: Vec::new() });
        }
        match self.conversion_limits() {
            Some(limits) => conversions_limit(&self.state(), who, replaces, method, limits),
            None => Ok(()),
        }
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

    /// The live sessions through the transcoder now, and of them those
    /// converting video, for Activity's numbers. A session kept playing
    /// while the one replacing it gets ready counts as that one.
    pub fn conversions_now(&self) -> (usize, usize) {
        count_conversions(converting(&self.state()))
    }

    /// Whether ending `session` leaves room for another conversion where a
    /// play reached `limit`, one of the server's.
    pub fn frees_a_conversion(&self, session: Uuid, limit: Limit) -> bool {
        let Some((streams, videos)) = self.conversion_limits() else { return false };
        let state = self.state();
        let holds = |s: &Session| match limit {
            Limit::Conversions => true,
            Limit::VideoConversions => s.method.converts_video(),
            _ => false,
        };
        // Room made meanwhile by another that ended isn't this one's doing.
        if !converting(&state).any(|s| s.id == session && holds(s)) {
            return false;
        }
        let (others, video) = count_conversions(converting(&state).filter(|s| s.id != session));
        // Past the streams' limit, the play converts no video or has room to.
        others < streams && (limit == Limit::Conversions || video < videos)
    }
}

/// The profile's live sessions but those a new one of `who` ends.
/// A session kept while its replacement gets ready counts as the one that
/// replaces it.
fn others(state: &State, who: Who, replaces: Option<Uuid>) -> impl Iterator<Item = &Session> {
    state.sessions.values().filter(move |s| {
        s.ended.is_none() && s.kept.is_none_or(|(by, _)| !is_live(state, by)) && !is_replaced(s, who, replaces)
    })
}

/// The live sessions through the transcoder. One kept playing while the one
/// replacing it gets ready counts as that one.
fn converting(state: &State) -> impl Iterator<Item = &Session> {
    state
        .sessions
        .values()
        .filter(|s| s.ended.is_none() && s.kept.is_none_or(|(by, _)| !is_live(state, by)) && s.method.is_stream())
}

/// How many there are, and how many of them convert video.
fn count_conversions<'a>(converting: impl Iterator<Item = &'a Session>) -> (usize, usize) {
    converting.fold((0, 0), |(streams, video), s| (streams + 1, video + usize::from(s.method.converts_video())))
}

// Keep a real session id for the limit answer. A group counts even when
// the device that first joined it leaves. Conversions still use all sessions.
fn profile_streams(state: &State, who: Who, replaces: Option<Uuid>, joining: Option<Uuid>) -> Vec<Uuid> {
    let mut counted: HashSet<_> = joining.into_iter().collect();
    state
        .sessions
        .values()
        .filter(|s| s.profile == who.profile && s.ended.is_none() && !is_replaced(s, who, replaces))
        .filter(|s| {
            // A kept device and its replacement count once unless the
            // new group can continue playing when this device returns.
            let Some(next) = s.kept.and_then(|(id, _)| state.sessions.get(&id)).filter(|n| n.ended.is_none()) else {
                return true;
            };
            next.synchronized.is_some_and(|b| joining == Some(b.group) || b.peer(state, who.profile, next.id).is_some())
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
    let mut own = profile_streams(state, who, replaces, group);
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

/// A new stream replacing a play may keep it only if both fit.
pub(super) fn fits_alongside(state: &State, method: Method, limits: Option<(usize, usize)>) -> bool {
    let Some((streams, videos)) = limits.filter(|_| method.is_stream()) else { return true };
    let (running, video) = count_conversions(converting(state));
    running < streams && (!method.converts_video() || video < videos)
}

/// Whether another stream of `method` fits the server's conversions,
/// `(streams, video conversions)`; a direct play counts against neither.
pub(super) fn conversions_limit(
    state: &State,
    who: Who,
    replaces: Option<Uuid>,
    method: Method,
    (streams, videos): (usize, usize),
) -> Result<(), PlayError> {
    let running: Vec<&Session> = others(state, who, replaces).filter(|s| s.method.is_stream()).collect();
    let own = |video: bool| -> Vec<Uuid> {
        running
            .iter()
            .filter(|s| s.profile == who.profile && (!video || s.method.converts_video()))
            .map(|s| s.id)
            .collect()
    };
    // The narrower first: past both, only a video conversion's end makes room.
    if method.converts_video() && running.iter().filter(|s| s.method.converts_video()).count() >= videos {
        return Err(PlayError::LimitReached { limit: Limit::VideoConversions, sessions: own(true) });
    }
    if running.len() >= streams {
        return Err(PlayError::LimitReached { limit: Limit::Conversions, sessions: own(false) });
    }
    Ok(())
}
