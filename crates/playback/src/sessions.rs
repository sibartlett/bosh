//! Playback sessions (playback.md#sessions): asking to play a work, the
//! copy chosen and how it plays, the session the server holds for it, its
//! streams (playback.md#streams), and the progress its reports carry
//! (playback.md#progress-and-markers).
//!
//! Sessions live in memory: a restart ends them, and players ask again.
//! Progress is held with them and written every 10 seconds, and at once on
//! a pause, a seek, a stop and the session's end (overview.md#data).
//!
//! A session's stream is reached by a key in its address, made for the
//! session alone: anyone holding the address gets that session's media,
//! nothing else, until the session ends; then it answers `gone`.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use catalog::{Catalog, CatalogError, CopyToPlay, Kept, PlayedTo, WATCHED_AT, WorkToPlay};
use context::Context;
use futures_util::stream::BoxStream;
use integrations::Connections;
use sources_api::{Locator, Reader, Source, SourceError, SourcePath};
use tokio::sync::watch;
use transcoder_api::{JobRequest, MediaInfo};
use uuid::Uuid;

use crate::decide::{Asked, Converter, Decision, Input, Method, NotPlayable, Reason, decide};
use crate::profile::DeviceProfile;
use crate::transcoder::{Transcoder, TranscoderError, Transcoders};

/// Streams a profile plays at once (accounts.md#limits); per profile with
/// profiles' limits.
pub const PROFILE_STREAMS: usize = 3;
/// How often held progress is written, and ended sessions looked at.
pub const WRITE_EVERY: Duration = Duration::from_secs(10);
/// A session with no report for this long ends.
pub const QUIET_FOR: Duration = Duration::from_secs(90);
/// An ended session's addresses answer `gone` for this long, then it's
/// forgotten.
pub const FORGOTTEN_AFTER: Duration = Duration::from_secs(15 * 60);
/// Reports a session sends a second at most; more are answered as the last
/// was, unless they change its state. Nor is a position written at once
/// more often: a change of state sooner is written with the next tick.
const REPORT_EVERY: Duration = Duration::from_secs(1);
/// Play requests a profile sends a second at most. Counted by profile, not
/// by the device the request names: a client chooses that.
const PLAYS_A_SECOND: usize = 10;
/// Profiles whose play requests are counted at most.
const PROFILES_AT_MOST: usize = 4096;
/// A position this far from where the last report and the time since put
/// it is a seek, written at once.
const SEEK_AT_LEAST_MS: i64 = 30_000;
/// HLS segments' length the transcoder is asked for (playback.md#streams).
const SEGMENT_SECONDS: f64 = 6.0;
/// How long a direct play holds the transcoder's background work, renewed
/// with each report while it plays.
const HOLD_MS: u64 = 60_000;
/// Bytes of a stream key: 256 bits.
const KEY_BYTES: usize = 32;

/// Plays works and holds their sessions. Cheap to clone.
#[derive(Clone)]
pub struct Playback {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    catalog: Catalog,
    connections: Connections,
    transcoders: Transcoders,
    state: Mutex<State>,
    /// One write of progress at a time, each taken as it is then, so a
    /// later position is never overwritten by an earlier one.
    writing: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    sessions: HashMap<Uuid, Session>,
    /// Stream keys to their sessions.
    keys: HashMap<String, Uuid>,
    /// Each profile's play requests in the last second.
    plays: HashMap<Uuid, VecDeque<Duration>>,
}

struct Session {
    id: Uuid,
    key: String,
    profile: Uuid,
    device: Uuid,
    work: Uuid,
    copy: Uuid,
    edition_key: String,
    duration: Option<i64>,
    method: Method,
    stream: Stream,
    position: i64,
    state: PlayState,
    /// A position not yet written.
    dirty: bool,
    /// Marked watched in this session: nothing more is written.
    watched: bool,
    last_report: Duration,
    ended: Option<Duration>,
}

/// What a session sends.
#[derive(Clone)]
enum Stream {
    /// The file, read from its source.
    File { source: Arc<dyn Source>, path: SourcePath, size: u64, content_type: &'static str, name: String },
    /// An HLS job of the transcoder's.
    Hls { transcoder: Transcoder, job: String },
}

/// Who asks to play: a profile, on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    pub profile: Uuid,
    pub device: Uuid,
}

/// A play request (playback.md#asking-to-play).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayRequest {
    pub work: Uuid,
    /// Left out: the server chooses (playback.md#choosing-a-copy).
    pub copy: Option<Uuid>,
    pub profile: DeviceProfile,
    /// Left out: the resume point.
    pub start_ms: Option<i64>,
    /// The audio track, by stream index; left out: the server chooses.
    pub audio: Option<i64>,
    pub asked: Option<Asked>,
    /// The session this one takes over from.
    pub replaces: Option<Uuid>,
}

/// The decision, with its session.
#[derive(Debug, Clone, PartialEq)]
pub struct Played {
    pub session: Uuid,
    pub copy: Uuid,
    pub method: Method,
    /// The stream's key, and the file in it to open first.
    pub key: String,
    pub entry: String,
    pub start_ms: i64,
    pub duration_ms: Option<i64>,
    pub audio: Option<i64>,
    pub reasons: Vec<Reason>,
}

/// Where a player is, as it reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub position_ms: i64,
    pub state: PlayState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    Paused,
    Buffering,
    Stopped,
}

/// The limits a session can reach (playback.md#sessions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The profile's streams.
    Streams,
    /// The server's streams through the transcoder.
    Conversions,
    /// The server's video conversions.
    VideoConversions,
}

impl Limit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streams => "streams",
            Self::Conversions => "conversions",
            Self::VideoConversions => "video_conversions",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlayError {
    /// A work or copy that isn't there, or a session that isn't the
    /// profile's.
    #[error("there's no such work, copy or session")]
    NotFound,
    #[error("no copy plays on this device")]
    NotPlayable(Vec<Reason>),
    /// Every copy's location is offline, or a stream is needed and no
    /// transcoder answers.
    #[error("it can't play now: {0}")]
    Unavailable(&'static str),
    /// The profile's own sessions holding the limit, which it may stop.
    #[error("the {} limit is reached", .limit.as_str())]
    LimitReached { limit: Limit, sessions: Vec<Uuid> },
    /// The session ended.
    #[error("the session ended")]
    Gone,
    /// More play requests from the device than it may send.
    #[error("too many play requests")]
    TooMany,
    #[error(transparent)]
    Catalog(#[from] CatalogError),
}

/// What a stream's address answers.
pub enum StreamAnswer {
    /// The file, from its source: the caller reads the range asked for.
    File { source: Arc<dyn Source>, path: SourcePath, size: u64, content_type: &'static str },
    /// A playlist or segment from the transcoder.
    Hls { content_type: String, length: Option<u64>, body: BoxStream<'static, Result<Bytes, io::Error>> },
}

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("there's no such stream")]
    NotFound,
    #[error("the session ended")]
    Gone,
    #[error("the stream can't be made now: {0}")]
    Unavailable(String),
}

/// What ending a session leaves to do once the lock is let go.
struct Ended {
    id: Uuid,
    job: Option<(Transcoder, String)>,
}

/// Why trying a copy didn't start it.
enum NotStarted {
    /// This copy can't start: the next is tried.
    NextCopy(&'static str),
    /// No stream can start now: the next copy is tried, as one played as
    /// it is may, and this is the answer if none does.
    NoStream(PlayError),
    /// None will.
    Fail(PlayError),
}

impl Playback {
    pub fn new(context: Context, catalog: Catalog, connections: Connections, transcoders: Transcoders) -> Self {
        Self {
            inner: Arc::new(Inner {
                context,
                catalog,
                connections,
                transcoders,
                state: Mutex::default(),
                writing: tokio::sync::Mutex::new(()),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    /// Asks to play a work (playback.md#asking-to-play): chooses the copy,
    /// decides how it plays on the device, checks the limits, and starts
    /// its session, ending the device's previous one.
    pub async fn play(&self, who: Who, request: PlayRequest) -> Result<Played, PlayError> {
        self.count_play(who.profile)?;
        let profile = request.profile.clone().bounded();
        let work = self.inner.catalog.work_to_play(request.work).await?.ok_or(PlayError::NotFound)?;
        if let Some(copy) = request.copy
            && !work.copies.iter().any(|c| c.id == copy)
        {
            return Err(PlayError::NotFound);
        }
        let converter = self.converter();
        let candidates = candidates(&work, &request, &profile, converter)?;
        self.check_streams(who, request.replaces)?;
        let mut why = "its source can't be read";
        let mut no_stream = None;
        // Once the transcoder can't start a stream, no other copy's stream
        // is asked of it: each may wait a minute. Copies played as they
        // are still are.
        let mut transcoder_failed = false;
        for candidate in candidates {
            if candidate.decision.method.is_stream() && transcoder_failed {
                continue;
            }
            if candidate.decision.method.is_stream()
                && let Err(err) = self.check_conversions(who, request.replaces, candidate.decision.method)
            {
                keep_first_limit(&mut no_stream, err);
                continue;
            }
            match self.start(who, &work, &candidate, request.start_ms).await {
                Ok(started) => {
                    let mut played = self.register(who, request.replaces, started).await?;
                    played.audio = candidate.decision.audio;
                    played.reasons = candidate.decision.reasons.clone();
                    return Ok(played);
                }
                Err(NotStarted::NextCopy(reason)) => {
                    tracing::debug!(copy = %candidate.copy.id, "a copy didn't start: {reason}");
                    why = reason;
                }
                Err(NotStarted::NoStream(err)) => {
                    transcoder_failed = true;
                    keep_first_limit(&mut no_stream, err);
                }
                Err(NotStarted::Fail(err)) => return Err(err),
            }
        }
        Err(no_stream.unwrap_or(PlayError::Unavailable(why)))
    }

    /// Counts a play request from `profile`: ten a second at most.
    fn count_play(&self, profile: Uuid) -> Result<(), PlayError> {
        let now = self.now();
        let mut state = self.state();
        if state.plays.len() >= PROFILES_AT_MOST && !state.plays.contains_key(&profile) {
            state.plays.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < REPORT_EVERY));
            if state.plays.len() >= PROFILES_AT_MOST {
                return Err(PlayError::TooMany);
            }
        }
        let times = state.plays.entry(profile).or_default();
        while times.front().is_some_and(|t| now.saturating_sub(*t) >= Duration::from_secs(1)) {
            times.pop_front();
        }
        if times.len() >= PLAYS_A_SECOND {
            return Err(PlayError::TooMany);
        }
        times.push_back(now);
        Ok(())
    }

    /// What the transcoder now running can do, for the decision.
    fn converter(&self) -> Converter {
        self.inner.transcoders.current().map_or_else(Converter::default, |t| {
            let caps = &t.info().capabilities;
            let hevc = || caps.encoders.iter().filter(|e| e.hardware && e.codec == transcoder_api::VideoCodec::Hevc);
            Converter {
                hevc_hardware: hevc().next().is_some(),
                fmp4_segments: caps.fmp4_segments,
                hdr_hevc: caps.hdr_transcode && hevc().any(|e| e.main10),
            }
        })
    }

    fn check_streams(&self, who: Who, replaces: Option<Uuid>) -> Result<(), PlayError> {
        streams_limit(&self.state(), who, replaces)
    }

    /// The server's conversions; none to check without a transcoder, which
    /// starting the stream then says.
    fn check_conversions(&self, who: Who, replaces: Option<Uuid>, method: Method) -> Result<(), PlayError> {
        match self.conversion_limits() {
            Some(limits) => conversions_limit(&self.state(), who, replaces, method, limits),
            None => Ok(()),
        }
    }

    /// The server's conversions (playback.md#the-transcoder): with a
    /// hardware video encoder 4 video conversions, else 1 for every 4
    /// cores, at least 1; all streams twice that, within the transcoder's
    /// own limit. The cores are this computer's: the managed transcoder
    /// runs beside the server.
    pub fn conversion_limits(&self) -> Option<(usize, usize)> {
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

    /// Starts a copy: opens its file for a direct play, or makes its
    /// transcoder job.
    async fn start(
        &self,
        who: Who,
        work: &WorkToPlay,
        candidate: &Candidate<'_>,
        start_ms: Option<i64>,
    ) -> Result<Session, NotStarted> {
        let copy = candidate.copy;
        let Some(part) = copy.parts.first() else { return Err(NotStarted::NextCopy("it has no file")) };
        let Some(open) = self.inner.connections.get(part.connection) else {
            return Err(NotStarted::NextCopy("its connection isn't open"));
        };
        let Some(backend) = sources_api::source_of(open.as_ref()) else {
            return Err(NotStarted::NextCopy("its connection isn't a source"));
        };
        let (Ok(source), Ok(path)) = (backend.at(&part.root), SourcePath::new(&part.path)) else {
            return Err(NotStarted::NextCopy("its location can't be opened"));
        };
        let duration = copy.duration.or(candidate.media.as_ref().and_then(|m| m.duration_ms)).filter(|d| *d > 0);
        let start = self.start_at(who, work, copy, duration, start_ms).await.map_err(NotStarted::Fail)?;
        let decision = &candidate.decision;
        let (stream, duration) = match &decision.stream {
            None => {
                let size = match source.stat(&path).await {
                    Ok(Some(entry)) => entry.size,
                    Ok(None) | Err(SourceError::NotFound | SourceError::Offline(_)) => {
                        return Err(NotStarted::NextCopy("its file can't be found"));
                    }
                    Err(err) => {
                        tracing::warn!(copy = %copy.id, "a copy's file can't be read: {err}");
                        return Err(NotStarted::NextCopy("its file can't be read"));
                    }
                };
                let (extension, content_type) = file_type(part.container.as_deref());
                let name = format!("file.{extension}");
                (Stream::File { source, path, size, content_type, name }, duration)
            }
            Some(plan) => {
                let Some(transcoder) = self.inner.transcoders.current() else {
                    return Err(NotStarted::NoStream(PlayError::Unavailable("the transcoder isn't running")));
                };
                let input = match source.locate(&path, Reader::Transcoder).await {
                    Ok(Locator::Path(path)) => path.into_os_string().into_string().ok(),
                    Ok(Locator::Url { url, .. }) if url.scheme() == "http" => Some(url.to_string()),
                    // The read proxy isn't built: no backend needs it yet.
                    Ok(_) => None,
                    Err(SourceError::NotFound | SourceError::Offline(_)) => {
                        return Err(NotStarted::NextCopy("its file can't be found"));
                    }
                    Err(err) => {
                        tracing::warn!(copy = %copy.id, "a copy can't be located for the transcoder: {err}");
                        None
                    }
                };
                let Some(input) = input else {
                    return Err(NotStarted::NextCopy("the transcoder can't read its file"));
                };
                let request = JobRequest {
                    input,
                    media: candidate.media.clone(),
                    label: Some(match work.year {
                        Some(year) => format!("{} ({year})", work.title),
                        None => work.title.clone(),
                    }),
                    video: plan.video.clone(),
                    audio: plan.audio.clone(),
                    segment_seconds: Some(SEGMENT_SECONDS),
                    start_ms: Some(start),
                    segment_format: plan.segments,
                    ..JobRequest::default()
                };
                let created = match transcoder.create_job(&request).await {
                    Ok(created) => created,
                    // The transcoder can't read this file: another copy may.
                    Err(err @ TranscoderError::Refused { status: 400 | 404 | 500, .. }) => {
                        tracing::warn!(copy = %copy.id, "the transcoder can't make a copy's stream: {err}");
                        return Err(NotStarted::NextCopy("the transcoder can't make its stream"));
                    }
                    Err(err) => {
                        tracing::warn!("the transcoder can't make a stream: {err}");
                        return Err(NotStarted::NoStream(PlayError::Unavailable(
                            "the transcoder can't make streams now",
                        )));
                    }
                };
                let duration = Some(created.duration_ms).filter(|d| *d > 0).or(duration);
                (Stream::Hls { transcoder, job: created.id }, duration)
            }
        };
        let now = self.now();
        Ok(Session {
            id: self.inner.context.new_id(),
            key: self.new_key(),
            profile: who.profile,
            device: who.device,
            work: work.id,
            copy: copy.id,
            edition_key: copy.edition_key.clone(),
            duration,
            method: decision.method,
            stream,
            position: start,
            state: PlayState::Buffering,
            dirty: false,
            watched: false,
            last_report: now,
            ended: None,
        })
    }

    /// Where the session starts: where asked, else the resume point in
    /// this copy's edition; never past the end.
    async fn start_at(
        &self,
        who: Who,
        work: &WorkToPlay,
        copy: &CopyToPlay,
        duration: Option<i64>,
        asked: Option<i64>,
    ) -> Result<i64, PlayError> {
        let start = match asked {
            Some(start) => start,
            None => self
                .inner
                .catalog
                .progress(who.profile, work.id, &copy.edition_key)
                .await?
                .map_or(0, |p| p.position_in(copy.id, duration)),
        };
        let start = start.max(0);
        Ok(match duration {
            Some(duration) if start >= duration => 0,
            _ => start,
        })
    }

    fn new_key(&self) -> String {
        let mut bytes = [0u8; KEY_BYTES];
        self.inner.context.random().fill(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Holds the started session, checking the limits again now that it's
    /// running: two requests at once may both have passed them.
    async fn register(&self, who: Who, replaces: Option<Uuid>, mut session: Session) -> Result<Played, PlayError> {
        let id = session.id;
        let conversions = self.conversion_limits();
        let played = Played {
            session: id,
            copy: session.copy,
            method: session.method,
            key: session.key.clone(),
            entry: match &session.stream {
                Stream::File { name, .. } => name.clone(),
                Stream::Hls { .. } => "master.m3u8".to_owned(),
            },
            start_ms: session.position,
            duration_ms: session.duration,
            audio: None,
            reasons: Vec::new(),
        };
        let (hold, job) = match &session.stream {
            Stream::File { .. } => (self.inner.transcoders.current(), None),
            Stream::Hls { transcoder, job } => (None, Some((transcoder.clone(), job.clone()))),
        };
        let ended: Result<Vec<Ended>, PlayError> = {
            let now = self.now();
            let mut state = self.state();
            // Checked again with the session running, in one look with
            // holding it: two requests at once may both have passed.
            let limits = streams_limit(&state, who, replaces).and_then(|()| match conversions {
                Some(conversions) if session.method.is_stream() => {
                    conversions_limit(&state, who, replaces, session.method, conversions)
                }
                _ => Ok(()),
            });
            match limits {
                Err(err) => Err(err),
                Ok(()) => {
                    // Taking up past 90 % a session this replaces (a retry,
                    // another track, played again from there) that is, or
                    // will be, marked watched: not watched twice.
                    if past_watched(session.position, session.duration) {
                        session.watched = state.sessions.values().any(|s| {
                            is_replaced(s, who, replaces)
                                && s.work == session.work
                                && (s.watched || past_watched(s.position, s.duration))
                        });
                    }
                    let replaced: Vec<Uuid> = state
                        .sessions
                        .values()
                        .filter(|s| s.ended.is_none() && is_replaced(s, who, replaces))
                        .map(|s| s.id)
                        .collect();
                    let ended = replaced.into_iter().filter_map(|id| end(&mut state, id, now)).collect();
                    state.keys.insert(played.key.clone(), id);
                    state.sessions.insert(id, session);
                    Ok(ended)
                }
            }
        };
        let ended = match ended {
            Ok(ended) => ended,
            Err(err) => {
                if let Some((transcoder, job)) = job {
                    end_job(&transcoder, &job).await;
                }
                return Err(err);
            }
        };
        if let Some(transcoder) = hold {
            hold_background(transcoder);
        }
        for ended in ended {
            self.finish(ended).await;
        }
        Ok(played)
    }

    /// A player's report (playback.md#sessions): where it is and whether
    /// it plays. The position is written at once on a change of state or a
    /// seek, if the last report was a second or more before, else with the
    /// next tick; a stop ends the session, and is always written.
    pub async fn report(&self, profile: Uuid, id: Uuid, report: Report) -> Result<(), PlayError> {
        let now = self.now();
        let (write, ended, hold, touch) = {
            let mut state = self.state();
            let session = state.sessions.get_mut(&id).filter(|s| s.profile == profile).ok_or(PlayError::NotFound)?;
            if session.ended.is_some() {
                return Err(PlayError::Gone);
            }
            let since = now.saturating_sub(session.last_report);
            if since < REPORT_EVERY && report.state == session.state {
                return Ok(());
            }
            let position = match session.duration {
                Some(duration) => report.position_ms.clamp(0, duration),
                None => report.position_ms.max(0),
            };
            let expected = match session.state {
                PlayState::Playing => {
                    session.position.saturating_add(i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
                }
                _ => session.position,
            };
            let seek = (position - expected).abs() >= SEEK_AT_LEAST_MS;
            let changed = report.state != session.state;
            session.dirty |= position != session.position || changed;
            session.position = position;
            session.state = report.state;
            session.last_report = now;
            let hold = match (&session.stream, report.state) {
                (Stream::File { .. }, PlayState::Playing) => self.inner.transcoders.current(),
                _ => None,
            };
            // A paused player asks the transcoder for nothing: its job is
            // kept from expiring.
            let touch = match (&session.stream, report.state) {
                (Stream::Hls { transcoder, job }, PlayState::Paused | PlayState::Buffering) => {
                    Some((transcoder.clone(), job.clone()))
                }
                _ => None,
            };
            // At once at most once a second: more often waits for the tick.
            let write = (changed || seek) && since >= REPORT_EVERY;
            let ended = if report.state == PlayState::Stopped { end(&mut state, id, now) } else { None };
            (write, ended, hold, touch)
        };
        if let Some(transcoder) = hold {
            hold_background(transcoder);
        }
        if let Some((transcoder, job)) = touch {
            tokio::spawn(async move {
                if let Err(err) = transcoder.touch_job(&job).await {
                    tracing::debug!("a paused stream's job can't be kept: {err}");
                }
            });
        }
        match ended {
            Some(ended) => self.finish(ended).await,
            None if write => self.write(id).await,
            None => {}
        }
        Ok(())
    }

    /// What a stream's address answers: the session's file, or a playlist
    /// or segment of its transcoder job. `file` is checked: a direct play
    /// answers only its file's name, a stream only names a job's playlists
    /// give.
    pub async fn stream(&self, key: &str, file: &str) -> Result<StreamAnswer, StreamError> {
        let stream = {
            let state = self.state();
            let session = state.keys.get(key).and_then(|id| state.sessions.get(id)).ok_or(StreamError::NotFound)?;
            if session.ended.is_some() {
                return Err(StreamError::Gone);
            }
            session.stream.clone()
        };
        match stream {
            Stream::File { source, path, size, content_type, name } if name == file => {
                Ok(StreamAnswer::File { source, path, size, content_type })
            }
            Stream::File { .. } => Err(StreamError::NotFound),
            Stream::Hls { transcoder, job } => {
                if !is_job_file(file) {
                    return Err(StreamError::NotFound);
                }
                // The transcoder restarted, at a new address: its jobs went
                // with it, and the player asks to play again.
                if !self.inner.transcoders.current().is_some_and(|now| now.same_as(&transcoder)) {
                    return Err(StreamError::Gone);
                }
                let response = match transcoder.job_file(&job, file).await {
                    Ok(response) => response,
                    // The transcoder lost the job (a restart): the player
                    // asks to play again from where it is.
                    Err(TranscoderError::Refused { status: 404, code, .. }) if code == "job_not_found" => {
                        return Err(StreamError::Gone);
                    }
                    Err(TranscoderError::Refused { status: 404 | 400, .. }) => return Err(StreamError::NotFound),
                    Err(err) => return Err(StreamError::Unavailable(err.to_string())),
                };
                let content_type = response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/octet-stream")
                    .to_owned();
                let length = response.content_length();
                Ok(StreamAnswer::Hls { content_type, length, body: body_of(response) })
            }
        }
    }

    /// Ends sessions with no report for [`QUIET_FOR`], writes the progress
    /// held, and forgets sessions ended [`FORGOTTEN_AFTER`] ago. Run every
    /// [`WRITE_EVERY`].
    pub async fn tick(&self) {
        let now = self.now();
        let (ended, dirty) = {
            let mut state = self.state();
            let quiet: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| s.ended.is_none() && now.saturating_sub(s.last_report) >= QUIET_FOR)
                .map(|s| s.id)
                .collect();
            let ended: Vec<Ended> = quiet.into_iter().filter_map(|id| end(&mut state, id, now)).collect();
            let forgotten: Vec<(Uuid, String)> = state
                .sessions
                .values()
                .filter(|s| s.ended.is_some_and(|at| now.saturating_sub(at) >= FORGOTTEN_AFTER))
                .map(|s| (s.id, s.key.clone()))
                .collect();
            for (id, key) in forgotten {
                state.sessions.remove(&id);
                state.keys.remove(&key);
            }
            state.plays.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < REPORT_EVERY));
            // Ended ones too: a write that failed as one ended is tried
            // again.
            let dirty: Vec<Uuid> = state.sessions.values().filter(|s| s.dirty).map(|s| s.id).collect();
            (ended, dirty)
        };
        for ended in ended {
            self.finish(ended).await;
        }
        for id in dirty {
            self.write(id).await;
        }
    }

    /// Ends every session, writing their progress: at the server's stop.
    pub async fn end_all(&self) {
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            let live: Vec<Uuid> = state.sessions.values().filter(|s| s.ended.is_none()).map(|s| s.id).collect();
            live.into_iter().filter_map(|id| end(&mut state, id, now)).collect()
        };
        // Every position first, then the jobs, together: a slow transcoder
        // doesn't keep a later session's position from being written.
        let mut jobs = Vec::new();
        for ended in ended {
            self.write_now(ended.id).await;
            jobs.extend(ended.job);
        }
        futures_util::future::join_all(jobs.iter().map(|(transcoder, job)| end_job(transcoder, job))).await;
    }

    /// Ticks every [`WRITE_EVERY`] until `stopping`, then ends every
    /// session.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let mut every = tokio::time::interval(WRITE_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => self.tick().await,
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
        }
        self.end_all().await;
    }

    /// The live sessions now, for the profile's limits and administrators.
    pub fn sessions(&self) -> usize {
        self.state().sessions.values().filter(|s| s.ended.is_none()).count()
    }

    /// After a session ends: its position written, its job ended. In a
    /// task of its own, so a request given up on doesn't leave it undone.
    async fn finish(&self, ended: Ended) {
        let this = self.clone();
        let done = tokio::spawn(async move {
            this.write_now(ended.id).await;
            if let Some((transcoder, job)) = ended.job {
                end_job(&transcoder, &job).await;
            }
        });
        if let Err(err) = done.await {
            tracing::warn!("ending a session failed: {err}");
        }
    }

    /// Writes a session's position, in a task of its own as
    /// [`Self::finish`] does.
    async fn write(&self, id: Uuid) {
        let this = self.clone();
        if let Err(err) = tokio::spawn(async move { this.write_now(id).await }).await {
            tracing::warn!("writing a position failed: {err}");
        }
    }

    /// Writes a session's position, if it changed since the last write and
    /// the work isn't marked watched in it already.
    async fn write_now(&self, id: Uuid) {
        let _one_at_a_time = self.inner.writing.lock().await;
        let played = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id) else { return };
            // Marked watched, nothing more is written past 90 %; back
            // before it (a seek), the position is.
            if !session.dirty || (session.watched && past_watched(session.position, session.duration)) {
                return;
            }
            session.dirty = false;
            PlayedTo {
                profile: session.profile,
                work: session.work,
                copy: session.copy,
                edition_key: session.edition_key.clone(),
                position: session.position,
                duration: session.duration,
            }
        };
        match self.inner.catalog.played_to(&played).await {
            Ok(Kept::Watched) => {
                if let Some(session) = self.state().sessions.get_mut(&id) {
                    session.watched = true;
                }
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(session = %id, "a position can't be written: {err}");
                // Tried again with the next write.
                if let Some(session) = self.state().sessions.get_mut(&id) {
                    session.dirty = true;
                }
            }
        }
    }
}

/// Whether `position` is past where a work counts as watched.
fn past_watched(position: i64, duration: Option<i64>) -> bool {
    duration.is_some_and(|d| d > 0 && position as f64 >= d as f64 * WATCHED_AT)
}

/// Keeps why no stream started: a limit reached, which names the sessions
/// to stop, rather than a later copy's failure.
fn keep_first_limit(kept: &mut Option<PlayError>, err: PlayError) {
    if !matches!(kept, Some(PlayError::LimitReached { .. })) {
        *kept = Some(err);
    }
}

/// Whether `session` is one a new session of `who` ends: the device's
/// own, or the one it replaces, the profile's.
fn is_replaced(session: &Session, who: Who, replaces: Option<Uuid>) -> bool {
    session.profile == who.profile && (session.device == who.device || Some(session.id) == replaces)
}

/// The profile's live sessions but those a new one of `who` ends.
fn others(state: &State, who: Who, replaces: Option<Uuid>) -> impl Iterator<Item = &Session> {
    state.sessions.values().filter(move |s| s.ended.is_none() && !is_replaced(s, who, replaces))
}

/// The profile's streams (playback.md#sessions): a session a new one ends
/// doesn't count.
fn streams_limit(state: &State, who: Who, replaces: Option<Uuid>) -> Result<(), PlayError> {
    let own: Vec<Uuid> = others(state, who, replaces).filter(|s| s.profile == who.profile).map(|s| s.id).collect();
    if own.len() >= PROFILE_STREAMS {
        return Err(PlayError::LimitReached { limit: Limit::Streams, sessions: own });
    }
    Ok(())
}

/// Whether another stream of `method` fits the server's conversions,
/// `(streams, video conversions)`; a direct play counts against neither.
fn conversions_limit(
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
    if running.len() >= streams {
        return Err(PlayError::LimitReached { limit: Limit::Conversions, sessions: own(false) });
    }
    if method.converts_video() && running.iter().filter(|s| s.method.converts_video()).count() >= videos {
        return Err(PlayError::LimitReached { limit: Limit::VideoConversions, sessions: own(true) });
    }
    Ok(())
}

/// Ends a live session: its addresses answer `gone` from now on.
fn end(state: &mut State, id: Uuid, now: Duration) -> Option<Ended> {
    let session = state.sessions.get_mut(&id).filter(|s| s.ended.is_none())?;
    session.ended = Some(now);
    let job = match &session.stream {
        Stream::Hls { transcoder, job } => Some((transcoder.clone(), job.clone())),
        Stream::File { .. } => None,
    };
    Some(Ended { id, job })
}

async fn end_job(transcoder: &Transcoder, job: &str) {
    if let Err(err) = transcoder.delete_job(job).await {
        tracing::warn!("a stream's job can't be ended: {err}");
    }
}

/// Holds the transcoder's background work for a direct play, without
/// waiting for it.
fn hold_background(transcoder: Transcoder) {
    tokio::spawn(async move {
        if let Err(err) = transcoder.hold(HOLD_MS).await {
            tracing::debug!("the transcoder's background work can't be held: {err}");
        }
    });
}

/// A copy that plays here, with its decision.
struct Candidate<'a> {
    copy: &'a CopyToPlay,
    media: Option<MediaInfo>,
    decision: Decision,
}

/// The copies to try, in order (playback.md#choosing-a-copy): the one
/// asked for alone; else those reachable, then those that play without
/// converting video, then the highest the device's screen shows (not
/// more), then the newest. Copies of several parts don't play yet.
fn candidates<'a>(
    work: &'a WorkToPlay,
    request: &PlayRequest,
    profile: &DeviceProfile,
    converter: Converter,
) -> Result<Vec<Candidate<'a>>, PlayError> {
    let mut reasons = Vec::new();
    let mut reachable = false;
    let mut found = Vec::new();
    for copy in work.copies.iter().filter(|c| request.copy.is_none_or(|asked| asked == c.id)) {
        if !copy.reachable() {
            continue;
        }
        reachable = true;
        let [part] = copy.parts.as_slice() else {
            reasons.push(Reason::SeveralParts);
            continue;
        };
        let media: Option<MediaInfo> = part.probe.as_deref().and_then(|probe| serde_json::from_str(probe).ok());
        let input = Input {
            media: media.as_ref(),
            container: part.container.as_deref(),
            profile,
            audio: request.audio,
            asked: request.asked,
            converter,
        };
        match decide(&input) {
            Ok(decision) => found.push((Candidate { copy, media, decision }, part.height.unwrap_or(0))),
            Err(NotPlayable(why)) => reasons.extend(why),
        }
    }
    if found.is_empty() {
        if !reachable {
            return Err(PlayError::Unavailable("every copy's location is offline"));
        }
        let mut unique = Vec::new();
        for reason in reasons {
            if !unique.contains(&reason) {
                unique.push(reason);
            }
        }
        return Err(PlayError::NotPlayable(unique));
    }
    // Its shorter side, whichever way it's held: a phone's screen is
    // reported upright.
    let screen = profile.screen.map(|s| s.height.min(s.width));
    // Stable: copies come newest first.
    found.sort_by_key(|(c, height)| {
        let over = screen.is_some_and(|s| *height > s);
        (c.decision.method.converts_video(), over, if over { *height } else { -*height })
    });
    Ok(found.into_iter().map(|(c, _)| c).collect())
}

/// A direct play's file name and type, by its container.
fn file_type(container: Option<&str>) -> (&'static str, &'static str) {
    match container {
        Some("mp4") => ("mp4", "video/mp4"),
        Some("m4v") => ("m4v", "video/mp4"),
        Some("mov") => ("mov", "video/quicktime"),
        Some("mkv") => ("mkv", "video/x-matroska"),
        Some("webm") => ("webm", "video/webm"),
        Some("ts") => ("ts", "video/mp2t"),
        Some("avi") => ("avi", "video/x-msvideo"),
        Some("mp3") => ("mp3", "audio/mpeg"),
        Some("flac") => ("flac", "audio/flac"),
        Some("ogg") => ("ogg", "audio/ogg"),
        _ => ("bin", "application/octet-stream"),
    }
}

/// A name a job's playlists give: `master.m3u8`, `index.m3u8`, `v1.m3u8`,
/// `12.ts`, `v1-12.m4s`, `init.mp4`… The transcoder checks it again.
fn is_job_file(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    matches!(extension, "m3u8" | "ts" | "m4s" | "mp4")
        && !stem.is_empty()
        && stem.len() <= 32
        && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A transcoder's answer's body, as it comes.
fn body_of(response: reqwest::Response) -> BoxStream<'static, Result<Bytes, io::Error>> {
    Box::pin(futures_util::stream::unfold(Some(response), |response| async move {
        let mut response = response?;
        match response.chunk().await {
            Ok(Some(chunk)) => Some((Ok(chunk), Some(response))),
            Ok(None) => None,
            Err(err) => Some((Err(io::Error::other(err.without_url())), None)),
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_jobs_names_reach_the_transcoder() {
        for name in ["master.m3u8", "index.m3u8", "v1.m3u8", "12.ts", "v1-12.m4s", "init.mp4", "v2-init.mp4"] {
            assert!(is_job_file(name), "{name}");
        }
        for name in ["", "..", "../info", "a/b.ts", ".ts", "x.json", "%2e%2e.ts", "a b.ts"] {
            assert!(!is_job_file(name), "{name}");
        }
    }

    #[test]
    fn a_direct_plays_name_comes_from_its_container() {
        assert_eq!(file_type(Some("mkv")), ("mkv", "video/x-matroska"));
        assert_eq!(file_type(Some("../../etc")), ("bin", "application/octet-stream"));
        assert_eq!(file_type(None).0, "bin");
    }
}
