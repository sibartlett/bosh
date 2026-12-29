//! Playing (jellyfin.md#playing, jellyfin.md#watch-state):
//! `PlaybackInfo` as the server's own decision, the streams apps open, and
//! the players' reports, which keep the same progress as the server's own
//! players.
//!
//! `PlaybackInfo` asks playback to play, which starts a playback session
//! and chooses the copy; its answer is that copy as a media source, played
//! as it is or with a `TranscodingUrl` to the session's HLS stream. Apps
//! then open the file at `/Videos/{id}/stream` (with their token, or the
//! media source's id that stands for it) or the HLS stream at its keyed
//! address, and report with the `PlaySessionId` they were given, which
//! names the session. A report or a stream with no session alive (one that
//! ended while the app was paused, or an app that never asked
//! `PlaybackInfo`) starts one, so progress is always kept by playback's
//! rules.
//!
//! Subtitles are the session's: the track `SubtitleStreamIndex` names (or
//! the server's choice) shows as playback decides, from the file, beside
//! the stream as WebVTT at its `DeliveryUrl` or named in its playlist, or
//! drawn in. The copy's other text tracks come the same way, beside the
//! stream, unless the one shown is drawn in; another track is chosen by
//! asking `PlaybackInfo` again, as apps do for subtitles drawn in.

mod user;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::Body as HttpBody;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use i18n::Text;
use playback::subtitled;
use playback::{
    Asked, Delivery, Limit, PlayError, PlayRequest, PlayState, Played, PlayedSubtitles, Report, StreamAnswer,
    StreamError, SubtitlesAsked, SubtitlesAt, Unplayable, Who,
};
use serde::Serialize;
use sources_api::{Source, SourceError, SourcePath};
use uuid::Uuid;

use crate::client::{Body, Q};
use crate::erased::{delete, erased, get, post};
use crate::ids::{hex, parse, same};
use crate::items::{MediaSource, TICKS_PER_MS, media_source};
use crate::profile::{self, device_profile};
use crate::sessionless::{Last, Unknown, keep};
use crate::sessions::{AppReport, AppReported};
use crate::{Caller, Jellyfin, JfError, JfResult, MaybeCaller, cues};

/// Plays remembered at most; past that, the oldest are forgotten (their
/// sessions have long ended).
pub(crate) const PLAYS_AT_MOST: usize = 4096;
/// Media sources given out remembered at most, for players that open a
/// stream with one alone.
const SOURCES_AT_MOST: usize = 65_536;
/// A first report this near the start, from an app that started at a
/// resume point, is from before it went there.
const BEFORE_RESUMING_MS: i64 = 5_000;

/// The most bytes `/Playback/BitrateTest` sends: Swiftfin's largest test.
/// A size above is cut to it, which `Content-Length` says.
const BITRATE_TEST_AT_MOST: u64 = 10_000_000;
/// Jellyfin's default request size, before it rounds up to a pooled buffer.
const BITRATE_TEST_UNSAID: u64 = 102_400;
/// The bytes it sends, again and again: made once, and not compressible,
/// so a proxy that compresses doesn't make the line seem faster.
const BITRATE_CHUNK: usize = 64 * 1024;
/// The most subtitle text sent to an app, and how many reads in a row,
/// every [`SUBTITLES_EVERY`] while the transcoder reads a track out, may
/// bring nothing new before the rest is given up, and how many in all:
/// apps load a subtitle file once.
const SUBTITLES_AT_MOST: usize = 16 * 1024 * 1024;
const SUBTITLES_WAITED: u32 = 600;
const SUBTITLES_READS: u32 = 3600;
/// Reads that waited on a part the play is still in, apart from those in
/// all: four hours, longer than a disc of a film plays, so a part waited
/// for doesn't run out the next parts' reads, and the wait still ends.
const SUBTITLES_PART_WAITED: u32 = 4 * 3600;
const SUBTITLES_EVERY: Duration = Duration::from_secs(1);

/// Reports and what answers at once, which take the API's time limit.
pub(crate) fn quick_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/videos/activeencodings", delete(stop_encodings))
        .route("/sessions/playing", post(playing))
        .route("/sessions/playing/progress", post(progress))
        .route("/sessions/playing/stopped", post(stopped))
        .route("/sessions/playing/ping", post(ping))
        .route("/mediasegments/{id}", get(media_segments))
}

/// Starting a play, which waits on the transcoder, and streams, which run
/// as long as they take.
pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/items/{id}/playbackinfo", get(playback_info).post(erased(playback_info)))
        .route("/playback/bitratetest", get(bitrate_test))
        .route("/videos/{id}/hls1/{key}/{file}", get(hls))
        .route("/videos/{id}/{file}", get(video_file).head(erased(video_file)))
        .route("/videos/{id}/{source}/subtitles/{index}/{file}", get(subtitles).head(erased(subtitles)))
        .route(
            "/videos/{id}/{source}/subtitles/{index}/{ticks}/{file}",
            get(subtitles_from).head(erased(subtitles_from)),
        )
        .route("/items/{id}/download", get(download).head(erased(download)))
}

/// A play started through this API: what its `PlaySessionId` names.
#[derive(Debug, Clone)]
pub(crate) struct Play {
    id: String,
    /// The order it was started in among plays, or last started again
    /// ([`Plays::insert`]): a report naming an older one than the app last
    /// started came late.
    number: u64,
    token: Uuid,
    // A cast receiver uses the sender's token but names its own device.
    device_id: String,
    profile: Uuid,
    work: Uuid,
    copy: Uuid,
    /// Playback's session, and its stream's key and first file.
    session: Uuid,
    key: String,
    entry: String,
    direct: bool,
    /// The subtitles that show, and the formats the app showed itself, for
    /// a direct play started again.
    subtitles: Option<PlayedSubtitles>,
    shows: Vec<String>,
    /// The text tracks the session sends beside its stream when asked
    /// ([`Played::beside`]), by stream index: none when the one shown is
    /// drawn in, which would show with them.
    beside: Vec<i64>,
    /// The text subtitles named in the stream's playlist, for an app that
    /// shows only those (`Hls`): what each is called, by stream index. Empty
    /// for a play of the file as it is, or one whose subtitles are drawn in.
    named: Vec<(i64, subtitled::Named)>,
    /// How long the copy is, for its subtitles' playlists.
    duration_ms: Option<i64>,
    start_ms: i64,
    /// Where the last report put it.
    position_ms: i64,
    paused: bool,
    /// When it was asked for, in milliseconds since 1970.
    asked: i64,
    /// No report yet.
    unreported: bool,
    /// A report named its own version, so the app says which it plays:
    /// some name the first listed, whichever they were given.
    told_version: bool,
    /// The app reported it stopped: a play asked for after is a new one.
    stopped: bool,
    /// Its viewing, shared with its session: what a report with no session
    /// alive writes is counted with it.
    viewing: catalog::Viewing,
}

/// A media source given out: the sign-in it stands for.
#[derive(Debug, Clone, Copy)]
struct Given {
    token: Uuid,
    work: Uuid,
    copy: Uuid,
}

/// The plays and media sources this API has given out, in memory: a
/// restart ends playback's sessions with them, and apps ask again.
#[derive(Default)]
pub(crate) struct Plays {
    plays: HashMap<String, Play>,
    order: VecDeque<String>,
    /// By their id, each with the number it was last given out as.
    sources: HashMap<Uuid, (Given, u64)>,
    /// Each time one was given out, the latest last: an id's earlier times
    /// are passed over.
    sources_order: VecDeque<(Uuid, u64)>,
    sources_given: u64,
    /// The number the next new play is given.
    next: u64,
    /// The viewings of plays it doesn't know.
    pub(crate) unknown: Unknown,
}

impl Plays {
    /// Remembers a play, as the newest, numbered after every other: one
    /// played on goes to the back, and is numbered again, as the app went
    /// back to it. Answers its number.
    fn insert(&mut self, mut play: Play) -> u64 {
        if self.plays.contains_key(&play.id) {
            self.order.retain(|id| *id != play.id);
        }
        self.next += 1;
        play.number = self.next;
        let number = play.number;
        self.order.push_back(play.id.clone());
        self.plays.insert(play.id.clone(), play);
        while self.order.len() > PLAYS_AT_MOST {
            if let Some(old) = self.order.pop_front() {
                self.plays.remove(&old);
            }
        }
        number
    }

    /// The token whose play is playback's session `session`.
    pub(crate) fn token_of(&self, session: Uuid) -> Option<Uuid> {
        self.plays.values().find(|p| p.session == session).map(|p| p.token)
    }

    /// The play `id`, if it's the token's and for `work`.
    fn named(&self, id: &str, token: Uuid, work: Option<Uuid>) -> Option<&Play> {
        self.plays.get(id).filter(|p| p.token == token && work.is_none_or(|w| p.work == w))
    }

    /// The token's latest play of `work` (in `copy`, if named), of a direct
    /// play only if `direct`.
    fn latest(&self, token: Uuid, work: Uuid, copy: Option<Uuid>, direct: bool) -> Option<Play> {
        self.order
            .iter()
            .rev()
            .filter_map(|id| self.plays.get(id))
            .find(|p| p.token == token && p.work == work && copy.is_none_or(|c| c == p.copy) && (!direct || p.direct))
            .cloned()
    }

    /// The play of `item` a report naming no play is of, and whether it came
    /// late, with another version playing now. By the item's own id it's of
    /// the title's latest play, unless its media source, `source`, is of
    /// another version it played, and the latest is one the app names
    /// rightly, or was asked for just now (in [`MOVING_ON_MS`] of `now`) and
    /// hasn't begun (`started` says it does with this).
    fn reported_on(
        &self,
        token: Uuid,
        item: Named,
        source: Option<&str>,
        started: bool,
        now: i64,
    ) -> (Option<Play>, bool) {
        let latest = self.latest(token, item.id, None, false);
        let of_version =
            self.version_of(token, item, source).and_then(|copy| self.latest(token, item.id, Some(copy), false));
        let play = match (&latest, of_version) {
            // Asked by a version's id, a play of that version: a place in one
            // isn't counted against another's length.
            (_, of_version) if item.copy.is_some() => of_version,
            (Some(latest), Some(play)) => {
                let moving_on = latest.unreported && !started && now - latest.asked < MOVING_ON_MS && !play.stopped;
                Some(if latest.told_version || moving_on { play } else { latest.clone() })
            }
            _ => latest.clone(),
        };
        let late = play.as_ref().zip(latest).is_some_and(|(p, l)| p.id != l.id && l.told_version && !l.stopped);
        (play, late)
    }

    /// The version a report names, of those this sign-in was given: its
    /// media source's, else the one its item's id is.
    fn version_of(&self, token: Uuid, item: Named, source: Option<&str>) -> Option<Uuid> {
        let given = source.and_then(|id| self.source(id)).filter(|g| g.token == token && g.work == item.id);
        given.map(|g| g.copy).or(item.copy)
    }

    /// Notes that a report of the play `id` named `version`.
    fn told(&mut self, id: &str, version: Option<Uuid>) {
        if let Some(play) = self.plays.get_mut(id).filter(|p| Some(p.copy) == version) {
            play.told_version = true;
        }
    }

    /// The token's latest play of `work` (in `copy`, if named) whose
    /// session sends track `index` beside its stream: the one shown, or
    /// another.
    fn with_subtitles(&self, token: Uuid, work: Uuid, copy: Option<Uuid>, index: i64) -> Option<Play> {
        self.order
            .iter()
            .rev()
            .filter_map(|id| self.plays.get(id))
            .find(|p| {
                p.token == token
                    && p.work == work
                    && copy.is_none_or(|c| c == p.copy)
                    && (p.beside.contains(&index)
                        || p.subtitles.as_ref().is_some_and(|s| s.track == index && s.delivery == Delivery::Beside))
            })
            .cloned()
    }

    fn by_key(&self, key: &str) -> Option<Play> {
        self.plays.values().find(|p| same(&p.key, key)).cloned()
    }

    fn reported(&mut self, id: &str, position_ms: i64, paused: bool) {
        if let Some(play) = self.plays.get_mut(id) {
            play.position_ms = position_ms;
            play.paused = paused;
            play.unreported = false;
        }
    }

    fn stopped(&mut self, id: &str) {
        if let Some(play) = self.plays.get_mut(id) {
            play.stopped = true;
        }
    }

    /// The token's play of `work` going on: its latest, unless the app
    /// reported it stopped. One whose session ended as the app paused goes
    /// on.
    fn playing(&self, token: Uuid, work: Uuid) -> Option<Play> {
        self.latest(token, work, None, false).filter(|p| !p.stopped)
    }

    /// Remembers that media source `id` was given to `token`, as the last
    /// given out, though it may have been before.
    pub(crate) fn source_given(&mut self, id: &str, token: Uuid, work: Uuid, copy: Uuid) {
        let Some(id) = parse(id) else { return };
        self.sources_given += 1;
        self.sources.insert(id, (Given { token, work, copy }, self.sources_given));
        self.sources_order.push_back((id, self.sources_given));
        let latest = |sources: &HashMap<Uuid, (Given, u64)>, (id, n): &(Uuid, u64)| {
            sources.get(id).is_some_and(|(_, last)| last == n)
        };
        while self.sources.len() > SOURCES_AT_MOST {
            let Some(old) = self.sources_order.pop_front() else { break };
            if latest(&self.sources, &old) {
                self.sources.remove(&old.0);
            }
        }
        if self.sources_order.len() > 2 * SOURCES_AT_MOST {
            let sources = &self.sources;
            self.sources_order.retain(|given| latest(sources, given));
        }
    }

    /// The sign-in, work and copy media source `id` was given for, `id`
    /// read as any id is ([`parse`]).
    fn source(&self, id: &str) -> Option<Given> {
        self.sources.get(&parse(id)?).map(|(given, _)| *given)
    }
}

/// What an item's id names ([`Jellyfin::item_named`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) id: Uuid,
    /// The version it's asked for as, where the id was its media source's.
    pub(crate) copy: Option<Uuid>,
}

impl Jellyfin {
    /// The item `id` names for the sign-in `token`: the item's own id, or a
    /// media source's given to that sign-in, which names its work and that
    /// version of it. In Jellyfin a version is an item, its source's id the
    /// item's, and players such as Moonfin on Roku send one for the other
    /// (jellyfin.md#ids). Another sign-in's source is read as an id no item
    /// has. Whether the profile sees the item is the caller's to check, as
    /// for any id.
    pub(crate) fn item_named(&self, token: Uuid, id: &str) -> Option<Named> {
        let item = parse(id)?;
        let given = self.plays().source(id).filter(|given| given.token == token);
        Some(given.map_or(Named { id: item, copy: None }, |given| Named { id: given.work, copy: Some(given.copy) }))
    }

    /// The work whose pictures media source `id` opens without a token:
    /// while its sign-in works, and its profile sees the work. `None` for an
    /// id that isn't a source's.
    pub(crate) async fn source_pictured(&self, id: &str) -> JfResult<Option<Uuid>> {
        let Some(given) = self.plays().source(id) else { return Ok(None) };
        let token = self.inner.accounts.jellyfin_token_by_id(given.token).await?.ok_or(JfError::NotFound)?;
        let access = self.limits_of(&token).await?.access;
        if !self.inner.catalog.sees(&access, given.work).await? {
            return Err(JfError::NotFound);
        }
        Ok(Some(given.work))
    }
}

/// A new `PlaySessionId`: 128 random bits.
fn new_play_id(jellyfin: &Jellyfin) -> String {
    let mut bytes = [0u8; 16];
    jellyfin.inner.context.random().fill(&mut bytes);
    hex(Uuid::from_bytes(bytes))
}

/// The device a token's app plays on, for playback: one session at a time.
fn device_of(jellyfin: &Jellyfin, token: &accounts::TokenViewer) -> Uuid {
    jellyfin.inner.keys.device(token.id, &token.device_id)
}

/// Asks playback to play `work` for `token`, within its profile's
/// `effective` limits, and remembers the play: a new
/// one, or `continues` played on under its id, so the app's reports with
/// its `PlaySessionId` reach the new session.
async fn start(
    jellyfin: &Jellyfin,
    token: &accounts::TokenViewer,
    device_id: Option<String>,
    effective: limits::Effective,
    request: PlayRequest,
    continues: Option<&Play>,
) -> Result<(Play, Played), PlayError> {
    let device = device_of(jellyfin, token);
    let work = request.work;
    let shows = request.profile.subtitles.clone();
    let names = request.profile.hls.as_ref().is_some_and(|hls| hls.subtitles);
    let request = PlayRequest {
        limits: effective.into(),
        client: jellyfin.client_of(token, request.client.path_home),
        ..request
    };
    // Named for History as the app names itself and its device.
    let about = playback::DeviceAbout {
        kind: playback::DeviceKind::Jellyfin,
        name: if token.device.trim().is_empty() { token.app.clone() } else { token.device.clone() },
        app: token.app.clone(),
        version: token.version.clone(),
    };
    let who = Who { profile: token.profile, device };
    if let Err(err) = jellyfin.inner.playback.describe_device(who, &about).await {
        tracing::warn!("a Jellyfin app's device can't be named for History: {err}");
    }
    let played = jellyfin.inner.playback.play(who, request).await?;
    // One thing plays on a device: its channel ends.
    jellyfin.end_live_on(token.profile, device);
    // Played on under its id from part way, it's the same viewing, however
    // long ago its session ended. One stopped, or left at its end, is as any
    // session after another.
    if let Some(play) = continues.filter(|play| !play.stopped && !play.viewing.at_end()) {
        jellyfin.inner.playback.goes_on_with(played.session, &play.viewing);
    }
    let viewing = jellyfin.inner.playback.viewing_of(played.session);
    let play = Play {
        id: continues.map_or_else(|| new_play_id(jellyfin), |p| p.id.clone()),
        // Given as it's remembered.
        number: 0,
        token: token.id,
        device_id: device_id.unwrap_or_else(|| token.device_id.clone()),
        profile: token.profile,
        work,
        copy: played.copy,
        session: played.session,
        key: played.key.clone(),
        entry: played.entry.clone(),
        direct: played.method == playback::Method::Direct,
        subtitles: played.subtitles.clone(),
        shows,
        beside: if burned_in(&played) { Vec::new() } else { played.beside.clone() },
        // Named in a stream's playlist, over its video.
        named: if names && played.output.as_ref().is_some_and(|o| o.video.is_some()) {
            named_subtitles(&played)
        } else {
            Vec::new()
        },
        duration_ms: played.duration_ms,
        start_ms: played.start_ms,
        position_ms: played.start_ms,
        paused: false,
        asked: jellyfin.inner.context.now_ms(),
        unreported: continues.is_none(),
        told_version: continues.is_some_and(|c| c.told_version && c.copy == played.copy),
        stopped: false,
        viewing,
    };
    let mut play = play;
    play.number = jellyfin.plays().insert(play.clone());
    Ok((play, played))
}

/// Whether the subtitles that show are drawn in.
fn burned_in(played: &Played) -> bool {
    played.subtitles.as_ref().is_some_and(|s| s.delivery == Delivery::Burned)
}

/// The text tracks a stream's playlist names, for an app that shows only
/// those: the one shown beside the stream and the others sent beside it,
/// in the copy's order; none when the one shown is drawn in, which would
/// show with them.
fn named_subtitles(played: &Played) -> Vec<(i64, subtitled::Named)> {
    if burned_in(played) {
        return Vec::new();
    }
    let shown = played.subtitles.as_ref().filter(|s| s.delivery == Delivery::Beside).map(|s| s.track);
    played
        .subtitle_tracks
        .iter()
        .filter(|t| Some(t.index) == shown || played.beside.contains(&t.index))
        .map(|t| (t.index, subtitled::Named::of(t)))
        .collect()
}

/// What every play request of a Jellyfin app asks besides: the Original,
/// never Automatic, since the apps choose their own bitrate
/// (`MaxStreamingBitrate`, which bounds the device's decoders), and nothing
/// kept as the device's choice (jellyfin.md#playing).
fn original() -> PlayRequest {
    PlayRequest {
        no_copy: playback::NoCopy::default(),
        work: Uuid::nil(),
        copy: None,
        profile: playback::DeviceProfile::default(),
        start_ms: None,
        audio: None,
        asked: None,
        replaces: None,
        keep_previous: false,
        carries: None,
        quality: Some(playback::Quality::Original),
        choose_quality: false,
        address: None,
        // The app's choice, set where it makes one; nothing is kept.
        subtitles: SubtitlesAsked::Off,
        choose_subtitles: false,
        direct_only: false,
        // Set from the token as it starts.
        limits: playback::PlayLimits::default(),
        client: playback::Client::default(),
        // The app keeps its own queue, and reports it.
        queued: playback::Queued { app: true, ..playback::Queued::default() },
    }
}

/// What `SubtitleStreamIndex` asks: a track, or none at `-1`; left out,
/// the server's choice.
fn subtitles_asked(index: Option<i64>) -> SubtitlesAsked {
    match index {
        Some(index) if index >= 0 => SubtitlesAsked::Track(index),
        Some(_) => SubtitlesAsked::Off,
        None => SubtitlesAsked::Unasked,
    }
}

/// What `SubtitleStreamIndex` asks, given the play of the work going on
/// (`playing`, [`Plays::playing`]): the forced or flagged track it shows,
/// given back as its `DefaultSubtitleStreamIndex` and sent back as apps
/// do, in the same copy (`copy`, none named meaning the play's), is taken
/// as none asked, so it's found again as the file's, over the audio asked
/// now, never kept as the person's choice nor drawn in as theirs.
fn subtitles_sent_back(playing: Option<&Play>, copy: Option<Uuid>, asked: SubtitlesAsked) -> SubtitlesAsked {
    match asked {
        SubtitlesAsked::Track(index)
            if playing.is_some_and(|play| {
                copy.is_none_or(|c| c == play.copy)
                    && play.subtitles.as_ref().is_some_and(|s| s.track == index && !s.theirs)
            }) =>
        {
            SubtitlesAsked::Unasked
        }
        asked => asked,
    }
}

/// The audio track `AudioStreamIndex` asks for as a play of the work
/// starts: none where it's the one the copy's media source gives as its
/// `DefaultAudioStreamIndex` in a listing, which knows nothing of the
/// device and which apps send back unchosen. The server then chooses for the device: of the profile's
/// language, a track it plays as it is before one converted
/// (playback.md#audio). The copy is the one named, else the first, as
/// the item's own tracks are.
async fn audio_asked(
    jellyfin: &Jellyfin,
    caller: &Caller,
    found: &catalog::WorkToPlay,
    copy: Option<Uuid>,
    asked: Option<i64>,
) -> Option<i64> {
    let index = asked?;
    let Some(copy) = copy.and_then(|id| found.copies.iter().find(|c| c.id == id)).or(found.copies.first()) else {
        return asked;
    };
    let wanted = jellyfin.inner.catalog.tracks_wanted(caller.token.profile).await;
    let languages = wanted.audio.languages(found.original_language.as_deref());
    let listed = playback::offered::offer(
        copy,
        &playback::subtitles::Wanted::Off,
        &languages,
        found.original_language.as_deref(),
    )
    .audio_plays;
    (listed != Some(index)).then_some(index)
}

/// A play of the file as it is, from the resume point: nothing else, so a
/// copy that can't be played so starts nothing, and ends none of the
/// device's sessions. The subtitles are those asked for, else those of
/// the play it goes on with, shown as they were.
fn direct_request(
    work: Uuid,
    copy: Option<Uuid>,
    start_ms: Option<i64>,
    named: Option<&Play>,
    asked: Option<i64>,
    peer: proxies::Client,
) -> PlayRequest {
    // A forced or flagged track the play showed is found again, not asked.
    let (profile, shown) = match named {
        Some(play) => (
            playback::DeviceProfile { subtitles: play.shows.clone(), ..playback::DeviceProfile::default() },
            play.subtitles.as_ref().map_or(SubtitlesAsked::Off, |s| {
                if s.theirs { SubtitlesAsked::Track(s.track) } else { SubtitlesAsked::Unasked }
            }),
        ),
        None => (profile::as_they_are(), SubtitlesAsked::Off),
    };
    let subtitles = if asked.is_some() { subtitles_sent_back(named, copy, subtitles_asked(asked)) } else { shown };
    PlayRequest {
        work,
        copy,
        profile,
        subtitles,
        start_ms,
        audio: None,
        asked: Some(Asked::Direct),
        replaces: None,
        direct_only: true,
        address: peer.address,
        client: playback::Client { path_home: peer.path_home, ..Default::default() },
        ..original()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackInfoResponse {
    media_sources: Vec<MediaSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<&'static str>,
}

/// The copy of `work` that media source `id` names for `token`.
pub(crate) async fn copy_named(
    jellyfin: &Jellyfin,
    token: &accounts::TokenViewer,
    work: Uuid,
    id: &str,
) -> JfResult<Option<Uuid>> {
    if let Some(given) = jellyfin.plays().source(id)
        && given.token == token.id
        && given.work == work
    {
        return Ok(Some(given.copy));
    }
    let access = jellyfin.limits_of(token).await?.access;
    let Some(found) = jellyfin.inner.catalog.work_to_play(&access, work).await? else { return Ok(None) };
    Ok(source_copy(jellyfin, token.id, &found, id))
}

fn source_copy(jellyfin: &Jellyfin, token: Uuid, found: &catalog::WorkToPlay, id: &str) -> Option<Uuid> {
    let id = hex(parse(id)?);
    found.copies.iter().find(|c| same(&jellyfin.inner.keys.media_source(token, c.id), &id)).map(|c| c.id)
}

/// `/Items/{id}/PlaybackInfo`: the server's decision for the app's device
/// profile (jellyfin.md#playing). It starts a playback session: the copy
/// it chose comes back as the one media source, played as it is
/// (`SupportsDirectPlay`), or with a `TranscodingUrl` to the session's HLS
/// stream. `MaxStreamingBitrate`, `MaxWidth`, `MaxHeight`, `StartTimeTicks`,
/// `AudioStreamIndex`, `SubtitleStreamIndex`, `MediaSourceId`, and
/// `EnableDirectPlay=false` (a stream) apply, from the body or the query.
/// `AllowVideoStreamCopy=false` and `AllowAudioStreamCopy=false`, which
/// apps send as they retry after a playback error (the video first, then
/// the sound too), convert in the stream what it would copy
/// ([`playback::NoCopy`]), and are written into the `TranscodingUrl`, as
/// Jellyfin does: jellyfin-web reads them there to know how far its
/// retries have gone. The first also rules out the file as it is, as it
/// did before; the second leaves that to the rest, as in Jellyfin.
/// Each subtitle track says how it comes ([`deliver_subtitles`]).
async fn playback_info(
    State(jellyfin): State<Jellyfin>,
    mut caller: Caller,
    method: Method,
    Path(id): Path<String>,
    q: Q,
    headers: HeaderMap,
    bytes: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> JfResult<Response> {
    let bytes = bytes.map_err(|_| JfError::BadRequest("jellyfin.bodyTooLarge"))?;
    let body = user::bind(&jellyfin, &mut caller, method, &q, &bytes).await?;
    drop(bytes);
    let item = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?;
    let work = item.id;
    // A channel plays as a live stream (jellyfin.md#live-tv).
    if let Some(answer) = crate::live_tv::playback_info(&jellyfin, &caller, work, &q, &body, &headers).await? {
        return Ok(answer);
    }
    // A retry can override the original body with query parameters.
    let number = |name: &str| q.number(name).or_else(|| body.number(name));
    let flag = |name: &str| q.flag(name).or_else(|| body.flag(name));
    let found = jellyfin.inner.catalog.work_to_play(&caller.limits.access, work).await?.ok_or(JfError::NotFound)?;
    // Some apps send the title's own id for its first source. An unknown
    // source must not start a different copy or replace the playing session.
    let source = q.get("MediaSourceId").or_else(|| body.str("MediaSourceId"));
    let copy = if let Some(id) = source.filter(|s| !s.trim().is_empty() && parse(s) != Some(work)) {
        let Some(copy) = source_copy(&jellyfin, caller.token.id, &found, id) else {
            return play_info_error(PlayError::NotPlayable(Vec::new()));
        };
        Some(copy)
    } else {
        item.copy
    };
    crate::trickplay::opened(&jellyfin, &caller, work);
    // The token's play of the work going on, if one is: a track changed
    // as it plays.
    let playing = jellyfin.plays().playing(caller.token.id, work);
    let device_profile_body = body.get("DeviceProfile");
    let asked = profile::Asked {
        max_bitrate: number("MaxStreamingBitrate")
            .or_else(|| device_profile_body.and_then(profile::max_bitrate))
            .filter(|b| *b > 0),
        max_width: number("MaxWidth").filter(|n| *n > 0),
        max_height: number("MaxHeight").filter(|n| *n > 0),
    };
    let profile = device_profile(device_profile_body, asked);
    let no_copy = playback::NoCopy {
        video: flag("AllowVideoStreamCopy") == Some(false),
        audio: flag("AllowAudioStreamCopy") == Some(false),
    };
    let how = if flag("EnableDirectPlay") == Some(false) || no_copy.video {
        Some(Asked::Stream)
    } else if profile.is_none() {
        Some(Asked::Direct)
    } else {
        None
    };
    let supports_transcoding = profile.as_ref().is_none_or(|p| p.hls.is_some());
    let profile = profile.unwrap_or_else(profile::as_they_are);
    let audio = number("AudioStreamIndex").filter(|i| *i >= 0);
    // Only as a play starts: one asked for while the work plays is picked.
    let audio = if playing.is_none() { audio_asked(&jellyfin, &caller, &found, copy, audio).await } else { audio };
    // Jellyfin's SDKs write `null` for an index left out.
    let subtitles = subtitles_sent_back(playing.as_ref(), copy, subtitles_asked(number("SubtitleStreamIndex")));
    let request = PlayRequest {
        work,
        copy,
        profile: profile.clone(),
        start_ms: number("StartTimeTicks").map(|t| (t / TICKS_PER_MS).max(0)),
        audio,
        asked: how,
        no_copy,
        replaces: None,
        subtitles,
        address: caller.address,
        client: playback::Client { path_home: caller.path_home, ..Default::default() },
        ..original()
    };
    let device_id = crate::Client::of(&headers).device_id;
    let (play, played) = match start(&jellyfin, &caller.token, device_id, caller.limits.clone(), request, None).await {
        Ok(started) => started,
        Err(err) => return play_info_error(err),
    };
    let copy = found.copies.iter().find(|c| c.id == played.copy).ok_or(JfError::NotFound)?;
    // The tracks that play are the source's defaults, set below.
    let mut source = media_source(&jellyfin, &caller, &found, copy, &[], &playback::subtitles::Wanted::Off);
    source.supports_transcoding = supports_transcoding && caller.limits.playing.conversion;
    source.supports_direct_stream &= caller.limits.playing.conversion;
    if !play.direct {
        source.supports_direct_play = false;
        source.supports_direct_stream = false;
        source.transcoding_url =
            Some(format!("/videos/{}/hls1/{}/{}{}", hex(work), play.key, play.entry, copies_off(no_copy)));
        source.transcoding_sub_protocol = "hls";
        source.transcoding_container = played.output.as_ref().map(|out| match out.segments {
            transcoder_api::SegmentFormat::Ts => "ts",
            transcoder_api::SegmentFormat::Fmp4 => "mp4",
        });
    }
    if let Some(audio) = played.audio {
        source.default_audio_stream_index = Some(audio);
    }
    let showable = showable(&jellyfin, caller.limits.playing.conversion);
    deliver_subtitles(&mut source, work, &play, &played, &profile, showable);
    Ok(Json(PlaybackInfoResponse { media_sources: vec![source], play_session_id: Some(play.id), error_code: None })
        .into_response())
}

/// The query a `TranscodingUrl` carries of the copies the app turned off,
/// as Jellyfin writes them: the stream ignores it (its session is decided
/// already), and jellyfin-web reads it to know how far its retries have
/// gone. Empty with none off.
pub(crate) fn copies_off(no_copy: playback::NoCopy) -> String {
    let off: Vec<&str> = [("AllowVideoStreamCopy=false", no_copy.video), ("AllowAudioStreamCopy=false", no_copy.audio)]
        .into_iter()
        .filter_map(|(name, off)| off.then_some(name))
        .collect();
    if off.is_empty() { String::new() } else { format!("?{}", off.join("&")) }
}

/// What could show a track the session doesn't, were it chosen: the
/// transcoder reading text out beside the stream, or drawing subtitles in,
/// which converts the video (playback.md#subtitles).
#[derive(Debug, Clone, Copy, Default)]
struct Showable {
    beside: bool,
    burn_text: bool,
    burn_pictures: bool,
    /// A stream at all, as the profile's limits allow: text named in its
    /// playlist.
    streams: bool,
}

/// What the transcoder running now could do, for a profile whose limits
/// allow conversion or not.
fn showable(jellyfin: &Jellyfin, conversion: bool) -> Showable {
    let playback = &jellyfin.inner.playback;
    let Some(transcoder) = playback.transcoder() else { return Showable::default() };
    let caps = &transcoder.info().capabilities;
    let settings = playback.settings();
    let converts = conversion && settings.convert_video;
    Showable {
        beside: true,
        burn_text: converts && caps.subtitle_burn_text,
        burn_pictures: converts
            && caps.subtitle_burn_image
            && settings.picture_subtitles == playback::PictureSubtitles::Burn,
        streams: conversion,
    }
}

/// How each subtitle track comes to the app (`DeliveryMethod`): the one
/// that shows as the session sends it (`Embed` from the file, `External`
/// beside the stream at its `DeliveryUrl`, `Hls` named in the stream's
/// playlist, `Encode` drawn in), the copy's other text tracks the session
/// sends beside its stream the same way (`External` or `Hls`) unless the
/// one shown is drawn in, and the rest as choosing one would have them:
/// from the file the player plays as it is (`Embed`), else by asking
/// `PlaybackInfo` again with its `SubtitleStreamIndex` (`Encode`, which
/// every app does for it) where the server could show it so, or not at all
/// (`Drop`). The one that shows is the default, so an app that left the
/// choice to the server shows it as chosen; a forced or flagged one sent
/// back isn't taken as asked for ([`subtitles_sent_back`]).
fn deliver_subtitles(
    source: &mut MediaSource,
    work: Uuid,
    play: &Play,
    played: &Played,
    profile: &playback::DeviceProfile,
    showable: Showable,
) {
    let shown = played.subtitles.as_ref();
    let source_id = source.id.clone();
    let url = |index: i64| format!("/Videos/{}/{source_id}/Subtitles/{index}/0/Stream.vtt", hex(work));
    let streams = showable.streams
        && profile.hls.as_ref().is_some_and(|hls| {
            hls.segments.contains(&playback::profile::Segments::Ts)
                || hls.segments.contains(&playback::profile::Segments::Fmp4)
        });
    // Text named in a stream's playlist needs video to show over.
    let video = source.media_streams.iter().any(|s| s.kind == "Video");
    let names = video && profile.hls.as_ref().is_some_and(|hls| hls.subtitles);
    for stream in source.media_streams.iter_mut().filter(|s| s.kind == "Subtitle") {
        let text = stream.is_text_subtitle_stream;
        // Beside a stream the app takes, as playback decides it, were it
        // chosen.
        let beside = text && showable.beside && (profile.shows_subtitles("webvtt") || (names && streams));
        // Drawn into a stream the app takes, as playback decides it.
        let burned = video && streams && if text { showable.burn_text } else { showable.burn_pictures };
        let named = play.named.iter().any(|(index, _)| *index == stream.index);
        let sent = showable.beside && play.beside.contains(&stream.index);
        let (method, url) = match shown.filter(|s| s.track == stream.index).map(|s| s.delivery) {
            Some(Delivery::Embedded) => ("Embed", None),
            Some(Delivery::Beside) if named => ("Hls", None),
            Some(Delivery::Beside) => ("External", Some(url(stream.index))),
            Some(Delivery::Burned) => ("Encode", None),
            None if play.direct
                && !stream.is_external
                && stream.probe_codec != "webvtt"
                && profile.shows_subtitles(&stream.probe_codec) =>
            {
                ("Embed", None)
            }
            None if named => ("Hls", None),
            None if sent && play.named.is_empty() && profile.shows_subtitles("webvtt") => {
                ("External", Some(url(stream.index)))
            }
            None if beside || burned => ("Encode", None),
            None => ("Drop", None),
        };
        // Only those beside the stream answer at an address.
        stream.supports_external_stream = url.is_some();
        stream.delivery_method = Some(method);
        stream.delivery_url = url;
    }
    source.default_subtitle_stream_index = shown.map(|s| s.track);
}

/// Why playing can't start, as `PlaybackInfo` says it: Jellyfin's
/// playback errors where it has one, which apps show.
fn play_info_error(err: PlayError) -> JfResult<Response> {
    let code = match err {
        PlayError::NotFound => return Err(JfError::NotFound),
        PlayError::NotPlayable(_)
        | PlayError::LimitReached { limit: Limit::NoVideoConversion | Limit::NoConversion, .. } => "NoCompatibleStream",
        PlayError::LimitReached { .. } | PlayError::TooMany => "RateLimitExceeded",
        PlayError::Unavailable(why) => return Err(JfError::Unavailable(can_t_play_now(why))),
        PlayError::Gone => return Err(JfError::NotFound),
        PlayError::Catalog(err) => return Err(err.into()),
    };
    Ok(Json(PlaybackInfoResponse { media_sources: Vec::new(), play_session_id: None, error_code: Some(code) })
        .into_response())
}

/// Who opens a stream of the item `id`, and what of it: the caller's token,
/// or the token a media source's id (`source`, else `id`) was given to,
/// while it still works.
async fn stream_caller(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    source: Option<&str>,
    id: &str,
) -> JfResult<(accounts::TokenViewer, Named)> {
    if let Some(Caller { token, .. }) = caller.0 {
        let item = jellyfin.item_named(token.id, id).ok_or(JfError::NotFound)?;
        let copy = version_named(jellyfin, &token, item, source).await?;
        return Ok((token, Named { copy, ..item }));
    }
    let given = given_for(jellyfin, source, id)?;
    if jellyfin.item_named(given.token, id).is_none_or(|item| item.id != given.work) {
        return Err(JfError::NotFound);
    }
    let token = jellyfin.inner.accounts.jellyfin_token_by_id(given.token).await?.ok_or(JfError::Unauthorized)?;
    Ok((token, Named { id: given.work, copy: Some(given.copy) }))
}

/// The media source a request for the item `id` without a token stands on:
/// the one it names, else the one its item's id is.
fn given_for(jellyfin: &Jellyfin, source: Option<&str>, id: &str) -> JfResult<Given> {
    let plays = jellyfin.plays();
    source.and_then(|s| plays.source(s)).or_else(|| plays.source(id)).ok_or(JfError::Unauthorized)
}

/// `/Videos/{id}/stream[.{container}]`: the file as it is, with ranges,
/// from the app's direct play; a play is started if none is alive.
async fn video_file(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    peer: proxies::Client,
    Path((id, file)): Path<(String, String)>,
    q: Q,
    method: Method,
    headers: HeaderMap,
) -> JfResult<Response> {
    if file != "stream" && !file.starts_with("stream.") {
        return Err(JfError::NotFound);
    }
    // A channel's live stream.
    if let Some(answer) = crate::live_tv::stream(&jellyfin, caller.0.as_ref(), &id, &q, &method).await? {
        return Ok(answer);
    }
    direct_file(&jellyfin, caller, peer, &id, &q, &method, &headers).await
}

/// `/Items/{id}/Download`: the file as it is, as a direct play, for a
/// profile whose limits allow downloads on the app's device: any device,
/// or chosen ones that include it (jellyfin.md#downloads).
async fn download(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    peer: proxies::Client,
    Path(id): Path<String>,
    q: Q,
    method: Method,
    headers: HeaderMap,
) -> JfResult<Response> {
    let downloads = match &caller.0 {
        Some(caller) => caller.downloads(),
        // Without a token, the media source given names the sign-in.
        None => {
            let given = given_for(&jellyfin, q.get("MediaSourceId"), &id)?;
            let token =
                jellyfin.inner.accounts.jellyfin_token_by_id(given.token).await?.ok_or(JfError::Unauthorized)?;
            crate::downloads_on(&jellyfin.limits_of(&token).await?, jellyfin.app_device(&token))
        }
    };
    if !downloads {
        return Err(JfError::NotFound);
    }
    direct_file(&jellyfin, caller, peer, &id, &q, &method, &headers).await
}

async fn direct_file(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    peer: proxies::Client,
    id: &str,
    q: &Q,
    method: &Method,
    headers: &HeaderMap,
) -> JfResult<Response> {
    let (token, Named { id: work, copy }) = stream_caller(jellyfin, caller, q.get("MediaSourceId"), id).await?;
    let named_id = q.get("PlaySessionId");
    if let Some(answer) = alive_stream(jellyfin, &token, work, copy, named_id, method, headers).await {
        return answer;
    }
    // One request at a time starts a play; another may have meanwhile.
    let _starting = jellyfin.inner.starting.lock().await;
    if let Some(answer) = alive_stream(jellyfin, &token, work, copy, named_id, method, headers).await {
        return answer;
    }
    // None alive: the app plays on after a pause that ended its session
    // (the play it names goes on from where it was, under its id), or
    // never asked `PlaybackInfo`.
    let named = named_id.and_then(|id| jellyfin.plays().named(id, token.id, Some(work)).cloned());
    let copy = copy.or(named.as_ref().map(|play| play.copy));
    let asked = q.number("SubtitleStreamIndex");
    let start_ms = named.as_ref().map(|play| play.position_ms);
    let request = direct_request(work, copy, start_ms, named.as_ref(), asked, peer);
    let effective = jellyfin.limits_of(&token).await?;
    let (play, _) = match start(jellyfin, &token, None, effective, request, named.as_ref()).await {
        Ok(started) => started,
        // A copy of several parts plays only as the stream that joins them,
        // from `PlaybackInfo`'s `TranscodingUrl`: there's no one file.
        Err(PlayError::NotPlayable(reasons))
            if reasons.contains(&playback::Reason::SeveralParts)
                && only_parts(jellyfin, &token, work, copy).await? =>
        {
            return Err(JfError::NotFound);
        }
        Err(err) => return Err(stream_error(err)),
    };
    match jellyfin.inner.playback.stream(&play.key, &play.entry).await {
        Ok(answer) => serve(answer, method, headers).await,
        Err(StreamError::Unavailable(why)) => {
            tracing::warn!("a stream can't be made: {why}");
            Err(JfError::Unavailable("play.streamNotMade".into()))
        }
        Err(_) => Err(JfError::NotFound),
    }
}

/// Whether the copies a file was asked of (the one named, or every one
/// of the work reachable now) are all of several parts: none is one file.
async fn only_parts(
    jellyfin: &Jellyfin,
    token: &accounts::TokenViewer,
    work: Uuid,
    copy: Option<Uuid>,
) -> JfResult<bool> {
    let access = jellyfin.limits_of(token).await?.access;
    let Some(found) = jellyfin.inner.catalog.work_to_play(&access, work).await? else { return Ok(false) };
    let mut tried = found.copies.iter().filter(|c| c.reachable() && copy.is_none_or(|id| c.id == id));
    Ok(tried.all(|c| c.parts.len() > 1))
}

/// The file from a direct play alive for it: the one named, or the
/// token's latest of the work; `None` if there's none.
async fn alive_stream(
    jellyfin: &Jellyfin,
    token: &accounts::TokenViewer,
    work: Uuid,
    copy: Option<Uuid>,
    named_id: Option<&str>,
    method: &Method,
    headers: &HeaderMap,
) -> Option<JfResult<Response>> {
    let named = named_id.and_then(|id| jellyfin.plays().named(id, token.id, Some(work)).cloned());
    let alive = named.filter(|p| p.direct).or_else(|| jellyfin.plays().latest(token.id, work, None, true));
    let play = alive.filter(|p| copy.is_none_or(|c| c == p.copy))?;
    match jellyfin.inner.playback.stream(&play.key, &play.entry).await {
        Ok(answer) => Some(serve(answer, method, headers).await),
        Err(StreamError::Gone | StreamError::NotFound) => None,
        Err(StreamError::Unavailable(why)) => {
            tracing::warn!("a stream can't be made: {why}");
            Some(Err(JfError::Unavailable("play.streamNotMade".into())))
        }
    }
}

/// "This can't play now", and why.
fn can_t_play_now(why: Unplayable) -> Text {
    Text::new("play.unavailable").with_words("why", Text::new(why.words()))
}

fn stream_error(err: PlayError) -> JfError {
    match err {
        PlayError::NotFound | PlayError::Gone => JfError::NotFound,
        PlayError::NotPlayable(_) => JfError::Unavailable("jellyfin.notPlayable".into()),
        PlayError::Unavailable(why) => JfError::Unavailable(can_t_play_now(why)),
        PlayError::LimitReached { limit: Limit::NoVideoConversion, .. } => {
            JfError::Unavailable("jellyfin.noVideoConversion".into())
        }
        PlayError::LimitReached { limit: Limit::NoConversion, .. } => {
            JfError::Unavailable("jellyfin.noConversion".into())
        }
        PlayError::LimitReached { .. } => JfError::Unavailable("jellyfin.tooManyStreams".into()),
        PlayError::TooMany => JfError::TooMany(1),
        PlayError::Catalog(err) => err.into(),
    }
}

/// `/Videos/{id}/hls1/{key}/{file}`: a session's HLS playlists and
/// segments, which players fetch without a token: the key (256 random
/// bits) stands for the token that started the play, while it works.
async fn hls(
    State(jellyfin): State<Jellyfin>,
    Path((_id, key, file)): Path<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> JfResult<Response> {
    let play = jellyfin.plays().by_key(&key).ok_or(JfError::NotFound)?;
    jellyfin.inner.accounts.jellyfin_token_by_id(play.token).await?.ok_or(JfError::NotFound)?;
    if let Some((index, extension)) = named_file(&file).filter(|(i, _)| play.named.iter().any(|(n, _)| n == i)) {
        if extension == "m3u8" {
            let vtt = format!("subtitles-{index}.vtt");
            return Ok(playlist_response(subtitled::subtitles(&vtt, play.duration_ms.unwrap_or(0)), &method));
        }
        let writer = cues::Writer::new(cues::Format::WebVtt, 0, false);
        return send_subtitles(&jellyfin, play.key, index, writer, &method).await;
    }
    match jellyfin.inner.playback.stream(&play.key, &file).await {
        Ok(StreamAnswer::Hls { body, .. }) if !play.named.is_empty() && file.eq_ignore_ascii_case(&play.entry) => {
            let playlist = subtitled::read_playlist(body).await.ok_or_else(|| {
                tracing::warn!("a stream's playlist can't be read whole");
                JfError::Unavailable("play.streamNotMade".into())
            })?;
            // The transcoder's entry names its variants; one that doesn't
            // (a media playlist) would name itself as one: it's as it is.
            if !playlist.contains("#EXT-X-STREAM-INF") {
                return Ok(playlist_response(playlist, &method));
            }
            let uris: Vec<String> = play.named.iter().map(|(index, _)| format!("subtitles-{index}.m3u8")).collect();
            let shown = play.subtitles.as_ref().filter(|s| s.delivery == Delivery::Beside).map(|s| s.track);
            let renditions: Vec<subtitled::Rendition<'_>> = play
                .named
                .iter()
                .zip(&uris)
                .map(|((index, named), uri)| subtitled::Rendition { named, uri, default: Some(*index) == shown })
                .collect();
            Ok(playlist_response(subtitled::playlist(&playlist, "", &play.entry, &renditions), &method))
        }
        Ok(answer @ StreamAnswer::Hls { .. }) => serve(answer, &method, &headers).await,
        Ok(StreamAnswer::File { .. } | StreamAnswer::Subtitles { .. } | StreamAnswer::Picture { .. })
        | Err(StreamError::NotFound | StreamError::Gone) => Err(JfError::NotFound),
        Err(StreamError::Unavailable(why)) => {
            tracing::warn!("a stream can't be made: {why}");
            Err(JfError::Unavailable("play.streamNotMade".into()))
        }
    }
}

/// The track a file named for subtitles in a stream's playlist is for,
/// and which file: `subtitles-{index}.m3u8` or `subtitles-{index}.vtt`.
fn named_file(file: &str) -> Option<(i64, &str)> {
    let (index, extension) = file.strip_prefix("subtitles-")?.split_once('.')?;
    if !matches!(extension, "m3u8" | "vtt") || index.is_empty() || index.len() > 18 {
        return None;
    }
    if !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((index.parse().ok()?, extension))
}

/// A playlist made here.
fn playlist_response(playlist: String, method: &Method) -> Response {
    let length = playlist.len();
    let mut response =
        Response::new(if *method == Method::HEAD { HttpBody::empty() } else { HttpBody::from(playlist) });
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.apple.mpegurl"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    response
}

/// A stream's answer: a playlist or segment as the transcoder gives it, or
/// the file, with the one range asked for.
async fn serve(answer: StreamAnswer, method: &Method, headers: &HeaderMap) -> JfResult<Response> {
    match answer {
        StreamAnswer::Hls { content_type, length, body } => {
            let mut response =
                Response::new(if method == Method::HEAD { HttpBody::empty() } else { HttpBody::from_stream(body) });
            let headers = response.headers_mut();
            if let Ok(value) = HeaderValue::from_str(&content_type) {
                headers.insert(header::CONTENT_TYPE, value);
            }
            if let Some(length) = length {
                headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
            }
            Ok(response)
        }
        StreamAnswer::File { source, path, size, content_type, cut } => {
            file(source, &path, size, content_type, cut, method, headers).await
        }
        // Subtitles are read whole, and seek previews' sheets, at their own
        // addresses.
        StreamAnswer::Subtitles { .. } | StreamAnswer::Picture { .. } => Err(JfError::NotFound),
    }
}

async fn file(
    source: Arc<dyn Source>,
    path: &SourcePath,
    size: u64,
    content_type: &'static str,
    cut: playback::Cut,
    method: &Method,
    headers: &HeaderMap,
) -> JfResult<Response> {
    let range = headers.get(header::RANGE).map_or(Ranged::Whole, |v| range(v.as_bytes(), size));
    let (status, read, length, content_range) = match range {
        Ranged::Whole => (StatusCode::OK, None, size, None),
        Ranged::Part(part) => {
            let length = part.end - part.start;
            let bytes = format!("bytes {}-{}/{size}", part.start, part.end - 1);
            (StatusCode::PARTIAL_CONTENT, Some(part), length, Some(bytes))
        }
        Ranged::Past => (StatusCode::RANGE_NOT_SATISFIABLE, None, 0, Some(format!("bytes */{size}"))),
    };
    let body = if method == Method::HEAD || status == StatusCode::RANGE_NOT_SATISFIABLE {
        HttpBody::empty()
    } else {
        match source.read(path, read).await {
            // Stopped short once its session is cut off.
            Ok(bytes) => HttpBody::from_stream(cut.guard(bytes.map_err(io::Error::other))),
            Err(SourceError::NotFound) => return Err(JfError::NotFound),
            Err(err) => {
                tracing::warn!("a stream's file can't be read: {err}");
                return Err(JfError::Unavailable("play.fileUnreadable".into()));
            }
        }
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if let Some(bytes) = content_range
        && let Ok(value) = HeaderValue::from_str(&bytes)
    {
        headers.insert(header::CONTENT_RANGE, value);
    }
    Ok(response)
}

/// What a `Range` header asks of a file `size` bytes long.
#[derive(Debug, PartialEq, Eq)]
enum Ranged {
    /// The whole file: no range it can take, which the server may ignore
    /// (RFC 9110).
    Whole,
    /// These bytes, the end exclusive.
    Part(Range<u64>),
    /// It starts past the end.
    Past,
}

/// One range of bytes: `bytes=0-499`, `bytes=500-`, `bytes=-500`.
fn range(value: &[u8], size: u64) -> Ranged {
    let Ok(value) = std::str::from_utf8(value) else { return Ranged::Whole };
    let Some((unit, spec)) = value.trim().split_once('=') else { return Ranged::Whole };
    if !unit.eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return Ranged::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else { return Ranged::Whole };
    let number = |s: &str| -> Option<u64> {
        let s = s.trim();
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) { None } else { s.parse().ok() }
    };
    match (first.trim().is_empty(), last.trim().is_empty()) {
        (true, false) => match number(last) {
            Some(0) => Ranged::Past,
            Some(_) if size == 0 => Ranged::Past,
            Some(n) => Ranged::Part(size.saturating_sub(n)..size),
            None => Ranged::Whole,
        },
        (false, open) => {
            let Some(start) = number(first) else { return Ranged::Whole };
            let end = if open {
                size
            } else {
                match number(last) {
                    Some(last) if last >= start => last.saturating_add(1).min(size),
                    _ => return Ranged::Whole,
                }
            };
            if start >= size { Ranged::Past } else { Ranged::Part(start..end) }
        }
        (true, true) => Ranged::Whole,
    }
}

/// Which report a player sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reported {
    Started,
    Progress,
    Stopped,
    Ping,
}

/// A player's report (`/Sessions/Playing`, `/Progress`, `/Stopped`,
/// `/Ping`): its place, paused or not, stopped, given to playback's session
/// as the server's own players' reports are. Answered `204` whatever
/// becomes of it, as Jellyfin answers them.
async fn report(jellyfin: &Jellyfin, caller: &Caller, body: &Body, reported: Reported) -> JfResult<StatusCode> {
    // A live stream's, given to its tuning session.
    if crate::live_tv::report(jellyfin, caller, body, reported == Reported::Stopped, reported == Reported::Ping).await {
        return Ok(StatusCode::NO_CONTENT);
    }
    let token = &caller.token;
    let item = body.str("ItemId").and_then(|id| jellyfin.item_named(token.id, id));
    let work = item.map(|item| item.id);
    let named = body.str("PlaySessionId").and_then(|id| jellyfin.plays().named(id, token.id, work).cloned());
    // Only a play it named orders its report: the latest of a work may be
    // another viewing.
    let order = named.as_ref().map(|p| p.number);
    let source = body.str("MediaSourceId");
    let (play, late) = match (named, item) {
        (Some(play), _) => (Some(play), false),
        (None, Some(item)) => {
            let now = jellyfin.inner.context.now_ms();
            jellyfin.plays().reported_on(token.id, item, source, reported == Reported::Started, now)
        }
        (None, None) => (None, false),
    };
    if let (Some(play), Some(item)) = (&play, item) {
        let mut plays = jellyfin.plays();
        let version = plays.version_of(token.id, item, source);
        plays.told(&play.id, version);
    }
    let given = body.number("PositionTicks").map(|t| (t / TICKS_PER_MS).max(0));
    let paused = body.flag("IsPaused").unwrap_or(false);
    let Some(work) = work.or(play.as_ref().map(|p| p.work)) else { return Ok(StatusCode::NO_CONTENT) };
    // A stop needs no place for the app's state as a target.
    if reported == Reported::Stopped && given.is_none() && play.is_none() {
        jellyfin.app_reported(caller, None, order, AppReported::Stopped(work, None)).await;
        return Ok(StatusCode::NO_CONTENT);
    }
    let position = match (&play, given) {
        // From before the app went to the resume point it started at.
        (Some(play), Some(at)) if play.unreported && play.start_ms > at && at < BEFORE_RESUMING_MS => play.start_ms,
        (_, Some(at)) => at,
        (Some(play), None) => play.position_ms,
        (None, None) => return Ok(StatusCode::NO_CONTENT),
    };
    if let Some(play) = play.as_ref().filter(|_| reported == Reported::Stopped) {
        jellyfin.plays().stopped(&play.id);
    }
    let state = match reported {
        Reported::Stopped => PlayState::Stopped,
        Reported::Ping => match &play {
            Some(play) if play.paused => PlayState::Paused,
            _ => PlayState::Playing,
        },
        _ if paused => PlayState::Paused,
        _ => PlayState::Playing,
    };
    // The app's state as a target, for the remotes controlling it: what
    // plays now, whatever comes late of what did before.
    if reported != Reported::Ping && !late {
        let copy = play.as_ref().map(|p| p.copy);
        let paused = state == PlayState::Paused;
        let app = match reported {
            Reported::Stopped => AppReported::Stopped(work, Some(position)),
            Reported::Started => AppReported::Started(AppReport::of(body, work, position, paused)),
            _ => AppReported::Progress(AppReport::of(body, work, position, paused)),
        };
        jellyfin.app_reported(caller, copy, order, app).await;
    }
    let report = Report { position_ms: position, state, measures: playback::Measures::default(), touched: false };
    // Only the play named (or, unnamed, its version's or the latest): a
    // report for an old play never reaches a newer one, which may be another
    // viewing. A stream opened again after a session ended goes on under the
    // play's id.
    if let Some(live) = &play {
        // The app's own queue, shown read only: it keeps it itself.
        if let Some(serde_json::Value::Array(queue)) = body.get("NowPlayingQueue") {
            let works: Vec<Uuid> = queue
                .iter()
                .take(playback::QUEUE_AT_MOST + 1)
                .filter_map(|item| crate::client::field(item, "Id").and_then(serde_json::Value::as_str))
                .filter_map(|id| jellyfin.item_named(token.id, id).map(|item| item.id))
                .collect();
            jellyfin.inner.playback.app_queue(live.session, &works, Some(work));
        }
        if let Some(ip) = caller.address {
            jellyfin.inner.playback.seen_from(live.profile, live.session, ip, caller.path_home);
        }
        match jellyfin.inner.playback.report(live.profile, live.session, report).await {
            Ok(_) => {
                jellyfin.plays().reported(&live.id, position, state == PlayState::Paused);
                return Ok(StatusCode::NO_CONTENT);
            }
            Err(PlayError::Gone | PlayError::NotFound) => {}
            Err(err) => {
                tracing::warn!("a Jellyfin app's report can't be kept: {err}");
                return Ok(StatusCode::NO_CONTENT);
            }
        }
    }
    if matches!(reported, Reported::Ping | Reported::Started) {
        return Ok(StatusCode::NO_CONTENT);
    }
    // No session alive (it ended while the app was paused, or the app
    // never asked `PlaybackInfo`): the place is written as playback writes
    // it. No session is started for it, as one would end whatever the
    // device plays now.
    let item = item.unwrap_or(Named { id: work, copy: None });
    // Of the play's version, which the app may name wrongly.
    let copy = match &play {
        Some(play) => Some(play.copy),
        None => version_named(jellyfin, token, item, source).await?,
    };
    let last =
        play.as_ref().map(|p| Last { viewing: p.viewing.clone(), position: p.position_ms, named: order.is_some() });
    match keep(jellyfin, caller, work, copy, position, last).await {
        // Written: the play is where it was written to.
        Ok(true) => {
            if let Some(play) = &play {
                jellyfin.plays().reported(&play.id, position, state == PlayState::Paused);
            }
        }
        Ok(false) => {}
        Err(err) => tracing::warn!("a Jellyfin app's report can't be kept: {err}"),
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The version of `item` a request names: that of its `MediaSourceId`
/// (`source`), else the one its item's id is, else none, for the server to
/// choose. A `source` this sign-in wasn't given (the item's own id, as
/// Jellyfin names a work's only version, or one from an earlier sign-in)
/// names none.
async fn version_named(
    jellyfin: &Jellyfin,
    token: &accounts::TokenViewer,
    item: Named,
    source: Option<&str>,
) -> JfResult<Option<Uuid>> {
    let named = match source {
        Some(source) => copy_named(jellyfin, token, item.id, source).await?,
        None => None,
    };
    Ok(named.or(item.copy))
}

/// How long after a version is asked for the app may still report on the one
/// it leaves, the new one's start not come.
const MOVING_ON_MS: i64 = 30_000;

async fn playing(State(jellyfin): State<Jellyfin>, caller: Caller, body: Body) -> JfResult<StatusCode> {
    report(&jellyfin, &caller, &body, Reported::Started).await
}

async fn progress(State(jellyfin): State<Jellyfin>, caller: Caller, body: Body) -> JfResult<StatusCode> {
    report(&jellyfin, &caller, &body, Reported::Progress).await
}

async fn stopped(State(jellyfin): State<Jellyfin>, caller: Caller, body: Body) -> JfResult<StatusCode> {
    report(&jellyfin, &caller, &body, Reported::Stopped).await
}

/// `/Sessions/Playing/Ping?PlaySessionId=`: the player is still there.
/// Read the body to keep the request limit, but only the query names the play.
async fn ping(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, _body: Body) -> JfResult<StatusCode> {
    let Some(id) = q.get("PlaySessionId").filter(|id| !id.trim().is_empty()) else {
        return Ok(StatusCode::BAD_REQUEST);
    };
    // A stale ping must never fall back to another play named by a body.
    let body = Body(serde_json::json!({ "PlaySessionId": id }));
    report(&jellyfin, &caller, &body, Reported::Ping).await
}

/// Cancel the stream, keeping the play and its viewing for reports that
/// follow. Never fall back to the device's latest play on a retry.
async fn stop_encodings(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, headers: HeaderMap) -> StatusCode {
    let required = |name| q.get(name).filter(|id| !id.trim().is_empty());
    let (Some(device), Some(id)) = (required("DeviceId"), required("PlaySessionId")) else {
        return StatusCode::BAD_REQUEST;
    };
    let session = jellyfin
        .plays()
        .named(id, caller.token.id, None)
        .filter(|p| !p.direct && p.profile == caller.token.profile && p.device_id == device)
        .map(|p| p.session);
    if let Some(session) = session
        && crate::Client::of(&headers).device_id.is_none_or(|said| said == device)
    {
        jellyfin.inner.playback.discard(caller.token.profile, session).await;
    }
    StatusCode::NO_CONTENT
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Segments {
    items: Vec<Segment>,
    total_record_count: usize,
    start_index: usize,
}

/// A `MediaSegmentDto`.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
struct Segment {
    id: String,
    item_id: String,
    /// `Intro` or `Outro`, of Jellyfin's `MediaSegmentType`.
    #[serde(rename = "Type")]
    kind: &'static str,
    start_ticks: i64,
    end_ticks: i64,
}

/// `/MediaSegments/{itemId}`: a work's intro and credits markers
/// (playback.md#progress-and-markers), as `Intro` and `Outro`, of the
/// version its media source's id names, else the copy the app plays (its
/// latest play of it), else the first; only the types
/// in `includeSegmentTypes`, where it's given (repeated or joined by
/// commas, in any case). Anything else (a channel, a work the profile
/// doesn't see, no such item) has none: an empty list, as Jellyfin gives
/// an item without segments, so a live channel's play isn't failed for
/// it, and nothing says whether a hidden work is there.
async fn media_segments(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<Segments>> {
    let none = || Json(Segments { items: Vec::new(), total_record_count: 0, start_index: 0 });
    let Some(Named { id: work, copy: version }) = jellyfin.item_named(caller.token.id, &id) else {
        return Ok(none());
    };
    let Some(found) = jellyfin.inner.catalog.work_to_play(&caller.limits.access, work).await? else {
        return Ok(none());
    };
    let playing = version.or_else(|| jellyfin.plays().latest(caller.token.id, work, None, false).map(|p| p.copy));
    let copy = playing.and_then(|c| found.copies.iter().find(|copy| copy.id == c)).or(found.copies.first());
    let Some(copy) = copy else { return Ok(none()) };
    let timeline = jellyfin.inner.catalog.timeline_of(copy.id, None).await?;
    let asked = q.list("includeSegmentTypes");
    let items: Vec<Segment> = segments(work, &timeline)
        .into_iter()
        .filter(|s| asked.is_empty() || asked.iter().any(|a| a.eq_ignore_ascii_case(s.kind)))
        .collect();
    Ok(Json(Segments { total_record_count: items.len(), items, start_index: 0 }))
}

/// A timeline's markers as Jellyfin's segments: an intro as `Intro`, the
/// credits as `Outro`, each with an id of its own that stays the same
/// while the marker does (Swiftfin remembers segments it skipped by it).
fn segments(work: Uuid, timeline: &catalog::Timeline) -> Vec<Segment> {
    let (high, low) = work.as_u64_pair();
    timeline
        .markers
        .iter()
        .map(|m| {
            let (kind, bit) = match m.kind {
                catalog::MarkerKind::Intro => ("Intro", 0),
                catalog::MarkerKind::Credits => ("Outro", 1),
            };
            let id = Uuid::from_u64_pair(high ^ m.start.cast_unsigned(), low ^ (m.end.cast_unsigned() << 1 | bit));
            Segment {
                id: hex(id),
                item_id: hex(work),
                kind,
                start_ticks: m.start.saturating_mul(TICKS_PER_MS),
                end_ticks: m.end.saturating_mul(TICKS_PER_MS),
            }
        })
        .collect()
}

/// `/Videos/{id}/{mediaSourceId}/Subtitles/{index}/Stream.{format}`: the
/// subtitles a play shows beside its stream, as `PlaybackInfo` gave their
/// `DeliveryUrl` (`vtt`), or as SubRip (`srt`) or ASS (`ass`), from
/// `startPositionTicks` when it's said.
async fn subtitles(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    Path((id, source, index, file)): Path<(String, String, String, String)>,
    q: Q,
    method: Method,
) -> JfResult<Response> {
    let from = q.number("startPositionTicks").unwrap_or(0);
    let asked = SubtitlesAsk { id: &id, source: &source, index: &index, file: &file, from, keep_times: keep_times(&q) };
    subtitle_file(&jellyfin, caller, &asked, &method).await
}

/// The same, from a place in the stream (`{startTicks}`).
async fn subtitles_from(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    Path((id, source, index, ticks, file)): Path<(String, String, String, String, String)>,
    q: Q,
    method: Method,
) -> JfResult<Response> {
    let from = q.number("startPositionTicks").unwrap_or(ticks.parse().map_err(|_| JfError::NotFound)?);
    let asked = SubtitlesAsk { id: &id, source: &source, index: &index, file: &file, from, keep_times: keep_times(&q) };
    subtitle_file(&jellyfin, caller, &asked, &method).await
}

/// Whether subtitles from a place keep their times (`copyTimestamps`), as
/// Jellyfin's do, rather than start from it.
fn keep_times(q: &Q) -> bool {
    q.flag("copyTimestamps") == Some(true)
}

/// The subtitles asked for: the work, media source, track and file, and
/// the place (ticks) they're from.
struct SubtitlesAsk<'a> {
    id: &'a str,
    source: &'a str,
    index: &'a str,
    file: &'a str,
    from: i64,
    keep_times: bool,
}

/// A play's subtitles beside its stream, whole, in the format asked for:
/// the media source's id stands for the token it was given to, as it does
/// for the stream. While the transcoder reads a track out, the cues read so
/// far are sent and the rest follow as they're read (until
/// [`SUBTITLES_WAITED`] reads bring none, or [`SUBTITLES_READS`] are made):
/// apps load the file once. A copy of several parts has its parts' read one
/// after the other, so each part's follow the one before's; a part that
/// can't be read is waited for while the play is in it (up to
/// [`SUBTITLES_PART_WAITED`] reads, not counted in the others).
async fn subtitle_file(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    asked: &SubtitlesAsk<'_>,
    method: &Method,
) -> JfResult<Response> {
    // Paths are routed in lowercase.
    let format = cues::Format::of_file(asked.file).ok_or(JfError::NotFound)?;
    if asked.from < 0 {
        return Err(JfError::NotFound);
    }
    let index: i64 = asked.index.parse().map_err(|_| JfError::NotFound)?;
    let (token, Named { id: work, copy }) = stream_caller(jellyfin, caller, Some(asked.source), asked.id).await?;
    let play = jellyfin.plays().with_subtitles(token.id, work, copy, index).ok_or(JfError::NotFound)?;
    let writer = cues::Writer::new(format, asked.from / TICKS_PER_MS, asked.keep_times);
    send_subtitles(jellyfin, play.key, index, writer, method).await
}

/// Track `index` of the play with the stream key `key`, as `writer` writes
/// it: whole once read, or the cues read so far and the rest as they're
/// read.
async fn send_subtitles(
    jellyfin: &Jellyfin,
    key: String,
    index: i64,
    mut writer: cues::Writer,
    method: &Method,
) -> JfResult<Response> {
    let playback = jellyfin.inner.playback.clone();
    let first = match playback.track_subtitles_on(&key, Some(index), SubtitlesAt::default()).await {
        Ok(first) => first,
        Err(StreamError::NotFound | StreamError::Gone) => return Err(JfError::NotFound),
        Err(StreamError::Unavailable(why)) => {
            tracing::warn!("a play's subtitles can't be read: {why}");
            return Err(JfError::Unavailable("play.streamNotMade".into()));
        }
    };
    let format = writer.format();
    let mut text = writer.write(&first.text);
    cut_to(&mut text, SUBTITLES_AT_MOST);
    let mut response = Response::new(HttpBody::empty());
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(format.content_type()));
    if first.complete {
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(text.len()));
    }
    if *method == Method::HEAD {
        return Ok(response);
    }
    if first.complete {
        *response.body_mut() = HttpBody::from(text);
        return Ok(response);
    }
    let sent = text.len();
    let rest =
        Reading { playback, key, track: index, at: passed_over(&first), writer, sent, idle: 0, reads: 0, waited: 0 };
    let body = futures_util::stream::once(std::future::ready(Ok::<Bytes, io::Error>(Bytes::from(text))))
        .chain(futures_util::stream::unfold(Some(rest), read_on));
    *response.body_mut() = HttpBody::from_stream(body);
    Ok(response)
}

/// `text` cut to `at_most` bytes, at a character, said in the log.
fn cut_to(text: &mut String, at_most: usize) {
    if text.len() > at_most {
        tracing::warn!("a play's subtitles are longer than {at_most} bytes: the rest aren't sent");
        let mut end = at_most;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// Subtitles being read out: where reading has got, and what's sent.
struct Reading {
    playback: playback::Playback,
    key: String,
    track: i64,
    at: SubtitlesAt,
    writer: cues::Writer,
    /// The bytes sent.
    sent: usize,
    /// Reads in a row that brought nothing new, reads in all, and reads
    /// that waited on a part the play is still in.
    idle: u32,
    reads: u32,
    waited: u32,
}

/// Where reading goes on from: past a part of several whose subtitles
/// can't be read now once the play has passed it, so the next parts' show;
/// until then, the same part again, so none is lost while it's wanted (as
/// long as [`read_on`] waits).
fn passed_over(read: &playback::SubtitlesRead) -> SubtitlesAt {
    if read.failed && read.passed {
        tracing::warn!(part = read.next.part + 1, "a part's subtitles couldn't be read before the play passed it");
        SubtitlesAt { part: read.next.part + 1, bytes: 0 }
    } else {
        read.next
    }
}

/// The cues read since those sent, once there are some; `None` once
/// they're all sent, or can't be read on.
async fn read_on(reading: Option<Reading>) -> Option<(Result<Bytes, io::Error>, Option<Reading>)> {
    let mut reading = reading?;
    loop {
        if reading.sent >= SUBTITLES_AT_MOST {
            return None;
        }
        if reading.idle >= SUBTITLES_WAITED
            || reading.reads >= SUBTITLES_READS
            || reading.waited >= SUBTITLES_PART_WAITED
        {
            tracing::warn!("a play's subtitles weren't all read in time: those read were sent");
            return None;
        }
        tokio::time::sleep(SUBTITLES_EVERY).await;
        let read = match reading.playback.track_subtitles_on(&reading.key, Some(reading.track), reading.at).await {
            Ok(read) => read,
            // The transcoder can't read them now: asked again, as a read
            // that brought nothing.
            Err(StreamError::Unavailable(why)) => {
                tracing::debug!("a play's subtitles can't be read on now: {why}");
                reading.idle += 1;
                reading.reads += 1;
                continue;
            }
            // The session ended: what was sent stays.
            Err(StreamError::NotFound | StreamError::Gone) => return None,
        };
        // Reading moved on, though nothing may be sent of it yet (cues
        // before the place asked for).
        let moved = read.next != reading.at || !read.text.is_empty();
        // Waiting on a part the play is in is counted apart.
        if read.failed && !read.passed {
            reading.waited += 1;
        } else {
            reading.reads += 1;
        }
        reading.at = passed_over(&read);
        let mut new = reading.writer.write(&read.text);
        cut_to(&mut new, SUBTITLES_AT_MOST - reading.sent);
        // A part that can't be read is waited for while the play is in
        // it, not given up as idle.
        reading.idle = if moved || read.failed { 0 } else { reading.idle + 1 };
        reading.sent += new.len();
        if read.complete {
            return Some((Ok(Bytes::from(new)), None));
        }
        if !new.is_empty() {
            return Some((Ok(Bytes::from(new)), Some(reading)));
        }
    }
}

/// `/Playback/BitrateTest?size=`: `size` bytes (up to
/// [`BITRATE_TEST_AT_MOST`]), which apps time to choose their bitrate.
/// The same bytes, made once, are sent again and again.
async fn bitrate_test(_caller: Caller, q: Q) -> JfResult<Response> {
    let size = q.bitrate_test_size()?.unwrap_or(BITRATE_TEST_UNSAID).min(BITRATE_TEST_AT_MOST);
    static CHUNK: OnceLock<Bytes> = OnceLock::new();
    let chunk = CHUNK.get_or_init(|| {
        // xorshift: bytes no compression shrinks.
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let bytes: Vec<u8> = (0..BITRATE_CHUNK)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect();
        Bytes::from(bytes)
    });
    let chunk = chunk.clone();
    let whole = chunk.len() as u64;
    let body = futures_util::stream::unfold(size, move |left| {
        let chunk = chunk.clone();
        async move {
            if left == 0 {
                return None;
            }
            let take = usize::try_from(left.min(whole)).unwrap_or(BITRATE_CHUNK);
            Some((Ok::<Bytes, io::Error>(chunk.slice(..take)), left - take as u64))
        }
    });
    let mut response = Response::new(HttpBody::from_stream(body));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn with_video_conversion_off_an_app_hears_no_copy_plays_not_too_many() {
        let off = || PlayError::LimitReached { limit: Limit::NoVideoConversion, sessions: Vec::new() };
        let answer = play_info_error(off()).unwrap();
        let body = axum::body::to_bytes(answer.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["ErrorCode"], "NoCompatibleStream");
        let busy = PlayError::LimitReached { limit: Limit::VideoConversions, sessions: Vec::new() };
        let body = axum::body::to_bytes(play_info_error(busy).unwrap().into_body(), 4096).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["ErrorCode"], "RateLimitExceeded");
        let JfError::Unavailable(said) = stream_error(off()) else { panic!("unavailable") };
        assert!(said.to_string().contains("doesn't convert video"), "{said}");
    }

    #[test]
    fn ranges_of_one_part_are_taken() {
        assert_eq!(range(b"bytes=0-499", 1000), Ranged::Part(0..500));
        assert_eq!(range(b"bytes=500-", 1000), Ranged::Part(500..1000));
        assert_eq!(range(b"bytes=-200", 1000), Ranged::Part(800..1000));
        assert_eq!(range(b"bytes=1000-", 1000), Ranged::Past);
        assert_eq!(range(b"bytes=0-1,5-9", 1000), Ranged::Whole);
    }

    fn play(id: &str, token: u128, work: u128, direct: bool) -> Play {
        Play {
            id: id.into(),
            number: 0,
            token: Uuid::from_u128(token),
            device_id: "player".into(),
            profile: Uuid::from_u128(9),
            work: Uuid::from_u128(work),
            copy: Uuid::from_u128(7),
            session: Uuid::from_u128(6),
            key: format!("key-{id}"),
            entry: "file.mp4".into(),
            direct,
            subtitles: None,
            shows: Vec::new(),
            beside: Vec::new(),
            named: Vec::new(),
            duration_ms: None,
            start_ms: 0,
            position_ms: 0,
            paused: false,
            asked: 0,
            unreported: true,
            told_version: false,
            stopped: false,
            viewing: catalog::Viewing::default(),
        }
    }

    /// Two versions of a title, the first asked for at 0 and the second at
    /// 100 seconds, with their sources' ids `aa…` and `bb…`.
    fn two_versions() -> (Plays, String, String) {
        let mut plays = Plays::default();
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        for (id, source, copy, asked) in [("a", &a, 7, 0), ("b", &b, 8, 100_000)] {
            plays.source_given(source, Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(copy));
            plays.insert(Play { copy: Uuid::from_u128(copy), asked, ..play(id, 1, 2, true) });
        }
        (plays, a, b)
    }

    /// The play a report naming `source` is of, `copy` if its item's id is a
    /// version's, and whether it's late.
    fn of(plays: &Plays, copy: Option<u128>, source: &str, started: bool, now: i64) -> (String, bool) {
        let item = Named { id: Uuid::from_u128(2), copy: copy.map(Uuid::from_u128) };
        let (play, late) = plays.reported_on(Uuid::from_u128(1), item, Some(source), started, now);
        (play.unwrap().id, late)
    }

    #[test]
    fn a_report_is_of_the_version_left_only_as_the_app_moves_on() {
        let (mut plays, a, _) = two_versions();
        assert_eq!(of(&plays, None, &a, false, 110_000), ("a".into(), false));
        assert_eq!(of(&plays, None, &a, true, 110_000), ("b".into(), false), "its start is the latest's");
        // Its start never came: what's reported for so long is of the latest.
        assert_eq!(of(&plays, None, &a, false, 100_000 + MOVING_ON_MS), ("b".into(), false));
        plays.stopped("a");
        assert_eq!(of(&plays, None, &a, false, 110_000), ("b".into(), false), "stopped already");
    }

    #[test]
    fn an_app_that_names_the_latest_rightly_is_taken_at_its_word() {
        let (mut plays, a, b) = two_versions();
        plays.reported("b", 0, false);
        plays.told("b", Some(Uuid::from_u128(7)));
        assert_eq!(of(&plays, None, &a, false, 110_000), ("b".into(), false), "named by another's");
        plays.told("b", Some(Uuid::from_u128(8)));
        assert_eq!(of(&plays, None, &a, false, 900_000), ("a".into(), true));
        assert_eq!(of(&plays, None, &b, false, 900_000), ("b".into(), false));
        // Said again once it stopped, too.
        plays.stopped("a");
        assert_eq!(of(&plays, None, &a, false, 900_000), ("a".into(), true));
        assert_eq!(of(&plays, Some(7), &a, false, 900_000), ("a".into(), true), "by the version's id as the item's");
        plays.stopped("b");
        assert_eq!(of(&plays, None, &a, false, 900_000), ("a".into(), false), "nothing plays now");
    }

    #[test]
    fn a_media_source_says_the_version_over_the_items_id() {
        let (plays, _, b) = two_versions();
        assert_eq!(of(&plays, Some(7), &b, false, 110_000), ("b".into(), false));
    }

    #[test]
    fn plays_are_numbered_as_given_out() {
        let mut plays = Plays::default();
        plays.insert(play("a", 1, 2, true));
        plays.insert(play("b", 1, 3, true));
        let number = |plays: &Plays, id: &str| plays.named(id, Uuid::from_u128(1), None).map(|p| p.number);
        assert!(number(&plays, "a") < number(&plays, "b"));
        // Played on, as an app going back to it does, it's the latest.
        plays.insert(play("a", 1, 2, true));
        assert!(number(&plays, "a") > number(&plays, "b"));
    }

    #[test]
    fn plays_are_found_only_by_their_own_token() {
        let mut plays = Plays::default();
        plays.insert(play("a", 1, 2, true));
        plays.insert(play("b", 1, 2, false));
        assert!(plays.named("a", Uuid::from_u128(1), Some(Uuid::from_u128(2))).is_some());
        assert!(plays.named("a", Uuid::from_u128(3), None).is_none(), "another sign-in's");
        assert!(plays.named("a", Uuid::from_u128(1), Some(Uuid::from_u128(4))).is_none(), "another work's");
        assert_eq!(plays.latest(Uuid::from_u128(1), Uuid::from_u128(2), None, false).unwrap().id, "b");
        assert_eq!(plays.latest(Uuid::from_u128(1), Uuid::from_u128(2), None, true).unwrap().id, "a");
        assert_eq!(plays.by_key("KEY-A").map(|p| p.id), Some("a".to_owned()));
    }

    #[test]
    fn a_play_played_on_is_the_newest() {
        let mut plays = Plays::default();
        plays.insert(play("a", 1, 2, true));
        plays.insert(play("b", 1, 2, true));
        plays.insert(play("a", 1, 2, true));
        assert_eq!(plays.latest(Uuid::from_u128(1), Uuid::from_u128(2), None, true).unwrap().id, "a");
        assert_eq!(plays.order, ["b", "a"]);
    }

    #[test]
    fn plays_and_sources_are_bounded() {
        let mut plays = Plays::default();
        for n in 0..PLAYS_AT_MOST + 10 {
            plays.insert(play(&n.to_string(), 1, 2, true));
        }
        assert_eq!(plays.plays.len(), PLAYS_AT_MOST);
        assert!(plays.named("0", Uuid::from_u128(1), None).is_none(), "the oldest went");
        for n in 0..SOURCES_AT_MOST + 10 {
            plays.source_given(&format!("{n:032x}"), Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        }
        assert_eq!(plays.sources.len(), SOURCES_AT_MOST);
        // One given again is as new as any, and its times given are bounded.
        let first = format!("{:032x}", 10);
        assert!(plays.source(&format!("{:032x}", 9)).is_none() && plays.source(&first).is_some());
        for _ in 0..3 * SOURCES_AT_MOST {
            plays.source_given(&first, Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        }
        assert!(plays.sources_order.len() <= 2 * SOURCES_AT_MOST + 1, "{}", plays.sources_order.len());
        for n in 1..SOURCES_AT_MOST {
            let id = format!("{:032x}", SOURCES_AT_MOST * 2 + n);
            plays.source_given(&id, Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        }
        assert_eq!(plays.sources.len(), SOURCES_AT_MOST);
        assert!(plays.source(&first).is_some());
    }
}
