//! Live TV (jellyfin.md#live-tv), over the server's one Live TV area
//! (live.md): its channels as `TvChannel`s, paged, with their logos as
//! pictures and what's on now; the guide as `Program`s, asked for by
//! channels and a window of time; and a channel played through
//! `PlaybackInfo` and `/LiveStreams/Open`, as a tuning session
//! (live.md#tuning) sent as the raw MPEG-TS or the transcoder's HLS, both
//! read from the tuner's pause buffer: no app ever sees a provider's
//! address.
//!
//! Every route applies the profile's Live TV access and groups: a profile
//! that doesn't watch Live TV sees no channel and plays none, and hidden
//! channels and groups are never sent. Which channels the apps list is
//! Settings → Live TV's (`live::AppChannels`).
//!
//! Programs carry their recording, as a timer (`crate::recordings`), and
//! their matched work's picture and watch state.
//!
//! A program's id is keyed from its channel and start, and remembered as
//! it's listed, so an app can ask for one again; one listed before a
//! restart is listed again under the same id.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use axum::body::Body as HttpBody;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use catalog::{Having, PeopleData};
use i18n::Text;
use live::recordings::{Asker, ProgramMark, RecordingState, RecordingView, RuleKind};
use live::tuning::{Delivery, EndReason, Ending, Gone, Plays, Report, TuneError, Tuning, Viewer, Watch};
use live::{
    AppChannel, AppChannelQuery, AppChannels, AppProgram, ChannelSort, Kind, NameBounds, ProgramChannels, ProgramKinds,
    ProgramQuery, ProgramSort, Seeing, Sorted,
};
use playback::PlayState;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::browse;
use crate::client::{Body, Q};
use crate::erased::{erased, get, post};
use crate::ids::{hex, parse, same};
use crate::items::{self, QueryResult, TICKS_PER_MS, Traits, check_user};
use crate::profile::{self, AUDIO_CODECS, VIDEO_CODECS, device_profile};
use crate::users::iso;
use crate::{Caller, Jellyfin, JfError, JfResult, MaybeCaller};

/// Live streams playing remembered at most (each ended one is forgotten as
/// it ends); past that, the oldest whose session has ended, else the
/// oldest, whose session is left.
const LIVE_PLAYS_AT_MOST: usize = 1024;
/// Plays forgotten past the most as ended, kept a little longer: their
/// ending may not have been told yet.
const ENDED_KEPT: usize = 64;
/// Programs listed remembered at least, for apps that ask for one again;
/// twice as many at most. One listed again is kept again.
const PROGRAMS_AT_MOST: usize = 131_072;
/// Recommended programs, unless `Limit` says.
const RECOMMENDED: u32 = 20;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/info", get(info))
        .route("/livetv/guideinfo", get(guide_info))
        .route("/livetv/channels", get(channels))
        .route("/livetv/channels/{id}", get(channel))
        .merge(program_routes())
        .merge(crate::recordings::routes())
        .merge(stream_routes())
}

fn program_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/programs", get(programs).post(erased(posted_programs)))
        .route("/livetv/programs/recommended", get(recommended))
        .route("/livetv/programs/{id}", get(program))
}

fn stream_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livestreams/open", post(open_stream))
        .route("/livestreams/close", post(close_stream))
        .route("/videos/{id}/live/{key}/{file}", get(hls).head(erased(hls)))
}

/// A live stream opened through this API: what its `LiveStreamId` (also
/// its `PlaySessionId`) names. The id is 128 random bits, the server's: it
/// opens the stream for the token it was given to, as a media source's id
/// does.
#[derive(Debug, Clone)]
pub(crate) struct LivePlay {
    id: String,
    /// The play session id the app chose, if it named one: its reports
    /// may name it, but it opens no stream.
    alias: Option<String>,
    token: Uuid,
    profile: Uuid,
    channel: Uuid,
    /// Tuning's session, and its stream's key.
    session: Uuid,
    key: String,
    delivery: Delivery,
    paused: bool,
    /// The app's language when it opened, from its `Accept-Language`, for
    /// what it's told when the channel ends; the server's without one.
    language: Option<&'static str>,
}

/// The live streams and programs this API has given out, in memory: a
/// restart ends tuning's sessions with them, and apps ask again.
#[derive(Default)]
pub(crate) struct LiveState {
    plays: HashMap<String, LivePlay>,
    order: VecDeque<String>,
    /// Plays forgotten as ended, the newest last, so their endings are
    /// still told ([`ENDED_KEPT`]).
    ended: VecDeque<LivePlay>,
    /// Programs listed lately (channel, start, and the work matched), and
    /// before that: when `programs` is full, it's `earlier`, and the
    /// earlier ones go.
    programs: HashMap<Uuid, Listed>,
    earlier: HashMap<Uuid, Listed>,
}

/// A program listed: its channel, its start, and the work it was matched
/// to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Listed {
    channel: Uuid,
    start: i64,
    work: Option<Uuid>,
    /// The work a recording of it matched, which the guide's own matching
    /// may not have: kept while the airing is the same program.
    recorded: Option<Uuid>,
    /// Its title's key, hashed: what tells whether the guide still has
    /// the same program at this airing.
    title: u64,
}

/// What a program was listed as: the guide's program, or a recording's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListedBy {
    Guide,
    Recording,
}

/// A title's key, hashed, as [`Listed::title`] keeps it.
fn title_hash(title: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    live::recordings::title_key(title).hash(&mut hasher);
    hasher.finish()
}

impl LiveState {
    /// Remembers `play`. Past [`LIVE_PLAYS_AT_MOST`], the oldest whose
    /// session has ended (`alive` says not) is forgotten; if every one is
    /// alive, the oldest is, and returned, for its session to be left:
    /// one still playing that's forgotten would find its stream gone.
    /// Either is kept among the ended, so its ending finds it.
    fn insert(&mut self, play: LivePlay, alive: impl Fn(&LivePlay) -> bool) -> Vec<LivePlay> {
        // An id used again is the newest.
        if self.plays.insert(play.id.clone(), play.clone()).is_some() {
            self.order.retain(|o| *o != play.id);
        }
        self.order.push_back(play.id);
        let mut dropped = Vec::new();
        while self.order.len() > LIVE_PLAYS_AT_MOST {
            // Never the one just remembered.
            let older = self.order.len() - 1;
            let ended = self.order.iter().take(older).position(|id| self.plays.get(id).is_none_or(|p| !alive(p)));
            let Some(old) = self.order.remove(ended.unwrap_or(0)) else { break };
            let Some(old) = self.plays.remove(&old) else { continue };
            if ended.is_none() {
                dropped.push(old.clone());
            }
            if self.ended.len() >= ENDED_KEPT {
                self.ended.pop_front();
            }
            self.ended.push_back(old);
        }
        dropped
    }

    fn remove(&mut self, id: &str) -> Option<LivePlay> {
        let play = self.plays.remove(id)?;
        self.order.retain(|o| o != id);
        Some(play)
    }

    /// The token's play `id`, by its id or the one its app chose (the
    /// newest with it).
    fn named(&self, id: &str, token: Uuid) -> Option<LivePlay> {
        let id = id.to_ascii_lowercase();
        let by_id = self.plays.get(&id).filter(|p| p.token == token);
        let by_alias = || {
            self.order
                .iter()
                .rev()
                .filter_map(|o| self.plays.get(o))
                .find(|p| p.token == token && p.alias.as_deref() == Some(id.as_str()))
        };
        by_id.or_else(by_alias).cloned()
    }

    /// The token's latest play of `channel`.
    fn latest(&self, token: Uuid, channel: Uuid) -> Option<LivePlay> {
        self.order
            .iter()
            .rev()
            .filter_map(|id| self.plays.get(id))
            .find(|p| p.token == token && p.channel == channel)
            .cloned()
    }

    #[cfg(test)]
    fn by_session(&self, session: Uuid) -> Option<LivePlay> {
        self.plays.values().find(|p| p.session == session).cloned()
    }

    /// Forgets the play of tuning's session `session`, if it's still that
    /// session's (an id an app uses again names its newer play).
    fn remove_session(&mut self, session: Uuid) -> Option<LivePlay> {
        if let Some(at) = self.ended.iter().position(|p| p.session == session) {
            return self.ended.remove(at);
        }
        let id = self.plays.values().find(|p| p.session == session)?.id.clone();
        self.remove(&id)
    }

    /// Forgets every play, and every one kept as ended, whose session no
    /// longer plays (`alive` says not): for endings missed.
    fn remove_ended(&mut self, mut alive: impl FnMut(&LivePlay) -> bool) -> Vec<LivePlay> {
        let mut gone: Vec<LivePlay> = Vec::new();
        self.ended.retain(|p| {
            let keep = alive(p);
            if !keep {
                gone.push(p.clone());
            }
            keep
        });
        let ended: Vec<String> =
            self.order.iter().filter(|id| self.plays.get(*id).is_some_and(|p| !alive(p))).cloned().collect();
        gone.extend(ended.iter().filter_map(|id| self.remove(id)));
        gone
    }

    fn paused(&mut self, id: &str, paused: bool) {
        if let Some(play) = self.plays.get_mut(id) {
            play.paused = paused;
        }
    }

    /// Remembers program `id`, titled `title`, with the work `work` that
    /// matching found for it, as the guide lists it or as a recording's.
    /// While it's the same program at this airing (the same title), a
    /// work a recording matched stays when the guide has none, and a
    /// recording with none keeps the work known; a different program
    /// there drops both.
    fn program_listed(
        &mut self,
        id: Uuid,
        (channel, start): (Uuid, i64),
        title: &str,
        work: Option<Uuid>,
        by: ListedBy,
    ) {
        let title = title_hash(title);
        let known = self.program(id).filter(|known| known.title == title);
        let recorded = match by {
            ListedBy::Recording => work.or(known.and_then(|k| k.recorded)),
            ListedBy::Guide => known.and_then(|k| k.recorded),
        };
        let work = match by {
            ListedBy::Recording => work.or(known.and_then(|k| k.work)),
            ListedBy::Guide => work.or(recorded),
        };
        if self.programs.len() >= PROGRAMS_AT_MOST && !self.programs.contains_key(&id) {
            self.earlier = std::mem::take(&mut self.programs);
        }
        self.programs.insert(id, Listed { channel, start, work, recorded, title });
    }

    /// The work a recording of program `id` matched, while the guide has
    /// the same program there, titled `title`.
    fn recorded_of(&self, id: Uuid, title: &str) -> Option<Uuid> {
        self.program(id).filter(|known| known.title == title_hash(title)).and_then(|known| known.recorded)
    }

    fn program(&self, id: Uuid) -> Option<Listed> {
        self.programs.get(&id).or_else(|| self.earlier.get(&id)).copied()
    }
}

impl Jellyfin {
    /// Plays channels with `tuning` (live.md#tuning), its lineup and guide
    /// its `live`'s: without it, there's no Live TV here. Called before the
    /// API answers anything.
    pub fn with_live(self, tuning: Tuning) -> Self {
        let _ = self.inner.tuning.set(tuning);
        self
    }

    pub(crate) fn tuning(&self) -> Option<&Tuning> {
        self.inner.tuning.get()
    }

    fn live(&self) -> std::sync::MutexGuard<'_, LiveState> {
        self.inner.live.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Ends what `profile` watches on `device`: a film started there.
    pub(crate) fn end_live_on(&self, profile: Uuid, device: Uuid) {
        if let Some(tuning) = self.tuning() {
            tuning.end_device(profile, device);
        }
    }

    /// Tells apps whose channel ended other than by their own player (taken
    /// over, taken for a recording, gone offline, no longer allowed) why,
    /// after stopping it, until `endings` ends: run beside the server.
    /// Every play ended is forgotten here, however it ended, so those kept
    /// are those still playing.
    pub async fn tell_live_endings(self, mut endings: tokio::sync::broadcast::Receiver<Ending>) {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            let ending = match endings.recv().await {
                Ok(ending) => ending,
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!("{missed} Live TV endings were missed; those of plays no longer playing are told");
                    self.tell_missed_endings().await;
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            let play = self.live().remove_session(ending.session);
            let Some(play) = play else { continue };
            self.tell_live_ended(&play, &ending.reason).await;
        }
    }

    /// Endings missed: every play remembered whose session no longer
    /// plays is forgotten, and its app told why where tuning remembers.
    /// The live sessions are read in one look with the plays, so one
    /// opened meanwhile is among them.
    async fn tell_missed_endings(&self) {
        let Some(tuning) = self.tuning() else { return };
        let mut why = HashMap::new();
        let gone = {
            let mut live = self.live();
            let alive = tuning.session_ids();
            live.remove_ended(|p| {
                if alive.contains(&p.session) {
                    return true;
                }
                if let Some(reason) = tuning.ended_why(p.session) {
                    why.insert(p.session, reason);
                }
                false
            })
        };
        for play in gone {
            if let Some(reason) = why.get(&play.session) {
                self.tell_live_ended(&play, reason).await;
            }
        }
    }

    /// Tells `play`'s app its channel ended, other than by its own player.
    async fn tell_live_ended(&self, play: &LivePlay, reason: &EndReason) {
        let text = match reason {
            EndReason::TakenOver { by, channel: Some(channel), .. } => {
                Text::new("jellyfin.liveTakenOver").with("by", by).with("channel", channel)
            }
            EndReason::TakenOver { by, channel: None, .. } => Text::new("jellyfin.liveTakenOverUnnamed").with("by", by),
            EndReason::Recording { channel: Some(name) } => Text::new("jellyfin.liveRecording").with("channel", name),
            EndReason::Recording { channel: None } => Text::new("jellyfin.liveRecordingUnnamed"),
            EndReason::Offline => Text::new("jellyfin.liveOffline"),
            EndReason::NotAllowed => Text::new("jellyfin.liveNotAllowed"),
            EndReason::Stopped(note) => {
                // Stopped in Activity: said as a film's stop is.
                let Some(target) = self.apps().target(play.token) else { return };
                if let Err(err) = target.stopped(&note.by, note.message.as_deref()) {
                    tracing::info!("a Jellyfin app stopped from Activity couldn't be told: {err:?}");
                }
                return;
            }
            EndReason::Left | EndReason::Gone | EndReason::Replaced => return, // Its own player knows.
        };
        let Some(target) = self.apps().target(play.token) else { return };
        let language = match play.language {
            Some(language) => language,
            None => self.language(None).await,
        };
        let header = Text::new("jellyfin.liveTv").render(language);
        if let Err(err) = target.live_ended(&header, &text.render(language)) {
            tracing::info!("a Jellyfin app whose channel ended couldn't be told: {err:?}");
        }
    }
}

/// Who's looking, if the caller's profile watches Live TV.
pub(crate) fn seeing(caller: &Caller) -> Option<Seeing> {
    seeing_of(caller.token.profile, &caller.limits)
}

/// Who's looking, if `profile`, under `limits`, watches Live TV.
fn seeing_of(profile: Uuid, limits: &limits::Effective) -> Option<Seeing> {
    limits.live.watch.then(|| Seeing { profile, groups: limits.live.groups.clone() })
}

pub(crate) fn failed(err: live::LiveError) -> JfError {
    tracing::error!("the Jellyfin-compatible API can't read Live TV: {err}");
    JfError::Internal
}

/// Whether the caller has Live TV here: the server has it, the profile
/// watches it, and it's listed a channel (under the setting for which).
pub(crate) async fn has_live(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<bool> {
    lists_a_channel(jellyfin, seeing(caller)).await
}

/// Whether the server has Live TV and lists `seeing` a channel (under the
/// setting for which); `None` for a profile that doesn't watch it.
async fn lists_a_channel(jellyfin: &Jellyfin, seeing: Option<Seeing>) -> JfResult<bool> {
    let (Some(tuning), Some(seeing)) = (jellyfin.tuning(), seeing) else { return Ok(false) };
    let query = AppChannelQuery { limit: 1, chosen_only: chosen_only(tuning).await?, ..AppChannelQuery::default() };
    Ok(tuning.live().app_channels(&seeing, &query).await.map_err(failed)?.total > 0)
}

/// Whether `id` is a channel shown. A read that fails says no, so a
/// film's picture, playing or stream, asked for by the same routes, isn't
/// failed by Live TV's trouble.
async fn is_channel(tuning: &Tuning, id: Uuid) -> bool {
    tuning.live().is_channel(id).await.unwrap_or_else(|err| {
        tracing::warn!("the Jellyfin-compatible API couldn't tell if {id} is a channel: {err}");
        false
    })
}

/// Whether the server has Live TV for this API.
pub(crate) fn has_tuning(jellyfin: &Jellyfin) -> bool {
    jellyfin.tuning().is_some()
}

/// Whether `profile` has Live TV here (as [`has_live`] says), and whether
/// it records, for its user's policy.
pub(crate) async fn watches_live(
    jellyfin: &Jellyfin,
    profile: Uuid,
    admin: bool,
    effective: &limits::Effective,
) -> (bool, bool) {
    if jellyfin.tuning().is_none() {
        return (false, false);
    }
    let record = crate::recordings::may_record(jellyfin, admin, effective);
    (lists_a_channel(jellyfin, seeing_of(profile, effective)).await.unwrap_or(false), record)
}

/// The view apps open Live TV from, when the caller has it.
pub(crate) fn view_id(jellyfin: &Jellyfin) -> Uuid {
    jellyfin.inner.keys.live_view()
}

// ---- What's sent ----

/// A channel or a program, as Jellyfin's apps read a `BaseItemDto`.
#[derive(Serialize, Debug, Clone, Default)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct LiveItem {
    name: String,
    server_id: String,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(rename = "Type")]
    kind: &'static str,
    media_type: &'static str,
    is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    location_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_access: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_primary_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episode_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    official_rating: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_series: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_movie: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_news: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_kids: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_sports: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_live: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_premiere: Option<bool>,
    /// A program's recording, and its rule where that's a series'.
    #[serde(skip_serializing_if = "Option::is_none")]
    timer_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_timer_id: Option<String>,
    /// The recording's state, as a timer's (`InProgress` while it records).
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_data: Option<LiveUserData>,
    image_tags: BTreeMap<&'static str, String>,
    backdrop_image_tags: [(); 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    current_program: Option<Box<LiveItem>>,
    /// A channel's, opened by id: what `PlaybackInfo` gives before it's
    /// opened. Swiftfin plays a channel from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    media_sources: Option<Vec<LiveSource>>,
}

impl LiveItem {
    /// Jellyfin's `Type`: `TvChannel` or `Program`.
    pub(crate) fn kind(&self) -> &'static str {
        self.kind
    }

    /// Its id, as apps are given it.
    pub(crate) fn hex_id(&self) -> &str {
        &self.id
    }
}

/// A channel's watch state, only whether it's a favorite; a program's,
/// its matched work's.
#[derive(Serialize, Debug, Clone, Default)]
#[serde(rename_all = "PascalCase")]
struct LiveUserData {
    playback_position_ticks: i64,
    play_count: i64,
    is_favorite: bool,
    played: bool,
    key: String,
    item_id: String,
}

fn channel_item(jellyfin: &Jellyfin, channel: &AppChannel, now: Option<LiveItem>) -> LiveItem {
    let id = hex(channel.id);
    let tag = channel.logo.as_deref().map(|v| jellyfin.inner.keys.logo_tag(channel.id, v));
    let mut image_tags = BTreeMap::new();
    if let Some(tag) = &tag {
        image_tags.insert("Primary", tag.clone());
    }
    LiveItem {
        name: channel.name.clone(),
        server_id: jellyfin.server_id(),
        etag: Some(id.clone()),
        kind: "TvChannel",
        media_type: "Video",
        is_folder: false,
        location_type: Some("Remote"),
        play_access: Some("Full"),
        channel_type: Some("TV"),
        number: channel.number.clone(),
        channel_number: channel.number.clone(),
        channel_primary_image_tag: tag,
        user_data: Some(LiveUserData {
            playback_position_ticks: 0,
            play_count: 0,
            is_favorite: channel.favorite,
            played: false,
            key: id.clone(),
            item_id: id.clone(),
        }),
        image_tags,
        current_program: now.map(Box::new),
        id,
        ..LiveItem::default()
    }
}

/// What programs carry beside the guide's own: each one's recording by
/// the caller's own profile, as a timer, the series timers recording its
/// series, and each matched work's picture and watch state, where the
/// caller sees the work. An administrator's guide marks only its own
/// recordings: apps take a program's timer as "recording this", and
/// cancel it from the same button.
#[derive(Default)]
pub(crate) struct Extras {
    marks: HashMap<(Uuid, i64), ProgramMark>,
    /// The profile's series rules, oldest first, and where to look for
    /// them: by the guide's series id, and by title in lower case.
    series: Vec<SeriesRule>,
    by_series_id: HashMap<String, Vec<usize>>,
    by_title: HashMap<String, Vec<usize>>,
    /// Each program's matched work, by its airing: the guide's, else one a
    /// recording of the same program matched.
    matched: HashMap<(Uuid, i64), Uuid>,
    works: HashMap<Uuid, WorkExtras>,
}

/// A series rule, as the guide marks the programs it records.
struct SeriesRule {
    id: Uuid,
    /// The guide's series id it records by, where it has one.
    series_id: Option<String>,
    /// Its title, as the guide had it.
    title: String,
    /// The channel it's kept to.
    only: Option<Uuid>,
    /// New episodes only.
    new: bool,
}

impl Extras {
    /// The series timer recording `program`'s series, if any: by the
    /// guide's series id where both have one, else by title, as the
    /// schedule matches them.
    fn series_timer_of(&self, program: &AppProgram) -> Option<String> {
        if !program.series {
            return None;
        }
        let by_id = program.series_id.as_ref().and_then(|s| self.by_series_id.get(s));
        let by_title = self.by_title.get(&program.title.to_ascii_lowercase());
        let mut candidates: Vec<usize> = by_id.into_iter().chain(by_title).flatten().copied().collect();
        candidates.sort_unstable();
        candidates
            .into_iter()
            .map(|n| &self.series[n])
            .find(|r| {
                r.only.is_none_or(|c| c == program.channel)
                    && (!r.new || program.new)
                    && live::recordings::same_series(
                        r.series_id.as_deref(),
                        &r.title,
                        program.series_id.as_deref(),
                        &program.title,
                    )
            })
            .map(|r| hex(r.id))
    }

    fn add_series(&mut self, rule: SeriesRule) {
        let n = self.series.len();
        if let Some(series_id) = rule.series_id.clone().filter(|s| !s.is_empty()) {
            self.by_series_id.entry(series_id).or_default().push(n);
        }
        self.by_title.entry(rule.title.to_ascii_lowercase()).or_default().push(n);
        self.series.push(rule);
    }
}

struct WorkExtras {
    /// The tag of the work's picture, which the program's `Primary` is.
    primary: Option<String>,
    data: Option<PeopleData>,
}

/// The extras of `programs`, for `caller`.
pub(crate) async fn extras(jellyfin: &Jellyfin, caller: &Caller, programs: &[&AppProgram]) -> JfResult<Extras> {
    let mut extras = Extras::default();
    if programs.is_empty() {
        return Ok(extras);
    }
    if let Some(recorder) = crate::recordings::recorder(jellyfin, caller) {
        let own = Asker { profile: recorder.asker.profile, admin: false };
        let keys: Vec<(Uuid, i64)> = programs.iter().map(|p| (p.channel, p.start)).collect();
        extras.marks = recorder.recordings.marks(&own, &keys).await.map_err(failed)?;
        let mut airings = recorder.recordings.rule_airings(&own).await.map_err(failed)?;
        for rule in recorder.recordings.rules(&own).await.map_err(failed)? {
            if matches!(rule.kind, RuleKind::Series | RuleKind::New) {
                extras.add_series(SeriesRule {
                    id: rule.id,
                    series_id: airings.remove(&rule.id).and_then(|a| a.series_id),
                    title: rule.title,
                    only: rule.channel,
                    new: rule.kind == RuleKind::New,
                });
            }
        }
    }
    {
        let live = jellyfin.live();
        for program in programs {
            let id = jellyfin.inner.keys.program(program.channel, program.start);
            if let Some(work) = program.work.or_else(|| live.recorded_of(id, &program.title)) {
                extras.matched.insert((program.channel, program.start), work);
            }
        }
    }
    let mut works: Vec<Uuid> = extras.matched.values().copied().collect();
    works.sort_unstable();
    works.dedup();
    let catalog = &jellyfin.inner.catalog;
    let seen = catalog.sees_all(&caller.limits.access, &works).await?;
    let seen: Vec<Uuid> = works.into_iter().filter(|w| seen.contains(w)).collect();
    if seen.is_empty() {
        return Ok(extras);
    }
    let posters = catalog.chosen_pictures(&seen, "poster").await?;
    let thumbs = catalog.chosen_pictures(&seen, "thumb").await?;
    let parents = catalog.parents(&seen).await?;
    let mut data = catalog.people_data(caller.token.profile, &seen).await?;
    for work in seen {
        // As `/Items/{id}/Images/Primary` serves it: an episode's still
        // where it has no poster.
        let episode = parents.get(&work).is_some_and(|(parent, show)| parent != show);
        let picture = posters.get(&work).or_else(|| if episode { thumbs.get(&work) } else { None });
        let primary = picture.map(|p| crate::items::tag(&p.hash));
        extras.works.insert(work, WorkExtras { primary, data: data.remove(&work) });
    }
    Ok(extras)
}

/// A recording's state as Jellyfin's `RecordingStatus`: one moved to
/// another airing by a conflict still records, `ConflictedOk`; one that
/// won't is `ConflictedNotOk`.
pub(crate) fn status(state: RecordingState, moved: bool) -> &'static str {
    match state {
        RecordingState::Scheduled if moved => "ConflictedOk",
        RecordingState::Scheduled => "New",
        RecordingState::Conflict => "ConflictedNotOk",
        RecordingState::Recording => "InProgress",
        RecordingState::Recorded => "Completed",
        RecordingState::Canceled | RecordingState::Deleted => "Cancelled",
        RecordingState::Missed | RecordingState::Failed => "Error",
    }
}

/// The id of a rule's series timer: a series' or its new episodes'.
pub(crate) fn series_timer(rule: Option<(Uuid, RuleKind)>) -> Option<String> {
    rule.filter(|(_, kind)| matches!(kind, RuleKind::Series | RuleKind::New)).map(|(id, _)| hex(id))
}

/// What `/Items` asks of the channels and programs it names by `Ids` or
/// lists, judged by what each one's item says: a channel is of no kind,
/// is never watched, has no season, genre, year or age rating, and no
/// picture but its logo; a program is no favorite.
pub(crate) struct Asks<'a> {
    q: &'a Q,
    favorite: Option<bool>,
    played: Option<bool>,
    resumable: bool,
    genres: HashSet<String>,
    years: HashSet<i64>,
    ratings: HashSet<String>,
    age_at_most: Option<u8>,
    age_at_least: Option<u8>,
    rated: Option<bool>,
    season: Option<i64>,
    pictured: bool,
    except: HashSet<Uuid>,
    /// Where a program's name is, as a title's sort name.
    names: NameBounds,
    /// Where a channel is, by its number and name.
    channel_names: NameBounds,
    /// The server's country, which the guide's age ratings are read by;
    /// `None` where nothing is asked of them.
    country: Option<String>,
}

impl<'a> Asks<'a> {
    /// `None` when `q` asks for what no channel or program has, so that
    /// none is listed rather than every one.
    pub(crate) async fn of(jellyfin: &Jellyfin, q: &'a Q) -> JfResult<Option<Self>> {
        // Nothing but Live TV's own view holds them. Roku's app names a
        // blank one for its channel grid.
        let parent = q.get("ParentId").filter(|parent| !parent.trim().is_empty());
        let elsewhere = parent.is_some_and(|parent| parse(parent) != Some(view_id(jellyfin)));
        // Nor are they liked, nor folders.
        let Traits { played, resumable, favorite, likes, dislikes, favorite_or_likes } = Traits::of(q);
        let both = favorite_or_likes && favorite == Some(false);
        let never = likes || dislikes || both || items::of_folders(q) == Some(true);
        let years: HashSet<i64> = q.list("Years").iter().filter_map(|y| y.parse().ok()).collect();
        let unread = years.is_empty() && !q.list("Years").is_empty();
        if elsewhere || never || unread || items::of_works_only(q) {
            return Ok(None);
        }
        // Every field by name: one left out would list everything.
        let Some(Having {
            age_at_most,
            age_at_least,
            rated,
            season,
            to_come: None,
            pictures,
            // Asked for, these are of works only; asked false, nothing.
            audience_from: _,
            critics_from: _,
            released_from: _,
            released_by: _,
            statuses: _,
            sizes: _,
            subtitles: _,
        }) = browse::having_of(q)
        else {
            return Ok(None);
        };
        let pictured = !pictures.is_empty();
        if pictured && !pictures.iter().any(|kind| kind == "poster") {
            return Ok(None);
        }
        let by_age = age_at_most.is_some() || age_at_least.is_some() || rated.is_some();
        let country = if by_age { Some(jellyfin.inner.catalog.defaults().await?.country) } else { None };
        Ok(Some(Self {
            q,
            favorite: if favorite_or_likes { Some(true) } else { favorite },
            played,
            resumable,
            genres: q.names("Genres").iter().map(|g| catalog::alike(g)).collect(),
            years,
            ratings: q.names("OfficialRatings").into_iter().collect(),
            age_at_most,
            age_at_least,
            rated,
            season,
            pictured,
            except: crate::lists::ids_of(q, "ExcludeItemIds").into_iter().collect(),
            names: items::name_bounds(q),
            channel_names: items::channel_bounds(q),
            country,
        }))
    }

    /// Whether `item` is all it asks for.
    pub(crate) fn keep(&self, item: &LiveItem) -> bool {
        let named = if item.kind == "TvChannel" {
            self.channel_names.keep_channel(item.number.as_deref(), &item.name)
        } else {
            self.names.keep(&catalog::sort_title(&item.name))
        };
        named && self.keep_unnamed(item)
    }

    /// Whether `item` is all it asks for but its name, which a list reads
    /// Live TV by. An age rating that can't be read is none, as a title's
    /// is: within any limit.
    fn keep_unnamed(&self, item: &LiveItem) -> bool {
        let flags = [
            ("IsMovie", item.is_movie),
            ("IsSeries", item.is_series),
            ("IsNews", item.is_news),
            ("IsKids", item.is_kids),
            ("IsSports", item.is_sports),
        ];
        let kind = if item.is_movie == Some(true) { "movie" } else { "show" };
        let age = self.country.as_deref().zip(item.official_rating.as_deref());
        let age = age.and_then(|(country, rating)| catalog::ratings::age_of(rating, None, country, kind));
        let data = item.user_data.as_ref();
        let genre = |g: &String| self.genres.contains(&catalog::alike(g));
        flags.iter().all(|(name, is)| self.q.flag(name).is_none_or(|asked| is.unwrap_or(false) == asked))
            && self.favorite.is_none_or(|asked| data.is_some_and(|d| d.is_favorite) == asked)
            && self.played.is_none_or(|asked| data.is_some_and(|d| d.played) == asked)
            && (!self.resumable || data.is_some_and(|d| d.playback_position_ticks > 0))
            && (self.genres.is_empty() || item.genres.iter().flatten().any(genre))
            && (self.years.is_empty() || item.production_year.is_some_and(|y| self.years.contains(&y)))
            && (self.ratings.is_empty() || item.official_rating.as_ref().is_some_and(|r| self.ratings.contains(r)))
            && self.age_at_most.zip(age).is_none_or(|(most, age)| age <= most)
            && self.age_at_least.zip(age).is_none_or(|(least, age)| age >= least)
            && self.rated.is_none_or(|rated| age.is_some() == rated)
            && self.season.is_none_or(|season| item.parent_index_number == Some(season))
            && (!self.pictured || item.image_tags.contains_key("Primary"))
            && !parse(&item.id).is_some_and(|id| self.except.contains(&id))
    }

    /// Whether it asks more of a program than its kinds, which the guide is
    /// read by, and to be no favorite, as none is.
    fn beyond_kinds(&self) -> bool {
        self.of_works()
            || self.country.is_some()
            || self.season.is_some()
            || !(self.genres.is_empty() && self.years.is_empty() && self.ratings.is_empty() && self.except.is_empty())
    }

    /// Whether it asks for what a program has from the work it was matched
    /// to: its picture and watch state.
    fn of_works(&self) -> bool {
        self.pictured || self.resumable || self.played.is_some()
    }
}

/// A program as an item, remembered so an app can ask for it again.
fn program_item(jellyfin: &Jellyfin, program: &AppProgram, extras: &Extras) -> LiveItem {
    let id = jellyfin.inner.keys.program(program.channel, program.start);
    let airing = (program.channel, program.start);
    jellyfin.live().program_listed(id, airing, &program.title, program.work, ListedBy::Guide);
    described(jellyfin, program, extras)
}

/// What a program's item says.
fn described(jellyfin: &Jellyfin, program: &AppProgram, extras: &Extras) -> LiveItem {
    let id = jellyfin.inner.keys.program(program.channel, program.start);
    let tag = program.channel_logo.as_deref().map(|v| jellyfin.inner.keys.logo_tag(program.channel, v));
    let mark = extras.marks.get(&(program.channel, program.start));
    let work = extras.matched.get(&(program.channel, program.start)).and_then(|w| extras.works.get(w));
    let mut image_tags = BTreeMap::new();
    if let Some(primary) = work.and_then(|w| w.primary.clone()) {
        image_tags.insert("Primary", primary);
    }
    let user_data = work.map(|w| {
        let data = w.data.as_ref();
        LiveUserData {
            playback_position_ticks: data
                .and_then(|d| d.resume)
                .map(|r| r.position.saturating_mul(TICKS_PER_MS))
                .unwrap_or(0),
            play_count: data.map(|d| d.times_watched).unwrap_or(0),
            is_favorite: false,
            played: data.is_some_and(|d| d.watched),
            key: hex(id),
            item_id: hex(id),
        }
    });
    LiveItem {
        name: program.title.clone(),
        server_id: jellyfin.server_id(),
        id: hex(id),
        etag: Some(hex(id)),
        kind: "Program",
        media_type: "Video",
        is_folder: false,
        location_type: Some("Remote"),
        play_access: Some("Full"),
        channel_id: Some(hex(program.channel)),
        channel_name: Some(program.channel_name.clone()),
        channel_number: program.channel_number.clone(),
        channel_primary_image_tag: tag,
        start_date: Some(iso(program.start)),
        end_date: Some(iso(program.stop)),
        run_time_ticks: Some((program.stop - program.start).max(0).saturating_mul(TICKS_PER_MS)),
        overview: program.description.clone(),
        episode_title: program.subtitle.clone(),
        parent_index_number: program.season,
        index_number: program.episode,
        production_year: program.year,
        official_rating: program.rating.clone(),
        genres: Some(program.categories.clone()),
        is_series: Some(program.series),
        is_movie: Some(program.movie),
        is_news: Some(program.news),
        is_kids: Some(program.kids),
        is_sports: Some(program.sports),
        is_live: Some(program.live),
        is_premiere: Some(program.new),
        timer_id: mark.map(|m| hex(m.recording)),
        series_timer_id: mark.and_then(|m| series_timer(m.rule)).or_else(|| extras.series_timer_of(program)),
        status: mark.map(|m| status(m.state, m.moved)),
        user_data,
        image_tags,
        ..LiveItem::default()
    }
}

/// A recording's program, as a timer's `ProgramInfo` and a recording
/// under way: from what the recording kept, so it reads the same once the
/// guide has moved on. `movie` says it records into a movies library, as
/// only movies do.
pub(crate) fn recording_program(
    jellyfin: &Jellyfin,
    view: &RecordingView,
    rule: Option<RuleKind>,
    movie: bool,
) -> LiveItem {
    let id = jellyfin.inner.keys.program(view.channel, view.program_start);
    let airing = (view.channel, view.program_start);
    jellyfin.live().program_listed(id, airing, &view.title, view.work, ListedBy::Recording);
    let series =
        !movie && (view.season.is_some() || view.episode.is_some() || rule.is_some_and(|k| k != RuleKind::Program));
    LiveItem {
        name: view.title.clone(),
        server_id: jellyfin.server_id(),
        id: hex(id),
        etag: Some(hex(id)),
        kind: "Program",
        media_type: "Video",
        is_folder: false,
        location_type: Some("Remote"),
        play_access: Some("Full"),
        channel_id: Some(hex(view.channel)),
        channel_name: Some(view.channel_name.clone()),
        start_date: Some(iso(view.program_start)),
        end_date: Some(iso(view.program_stop)),
        run_time_ticks: Some((view.program_stop - view.program_start).max(0).saturating_mul(TICKS_PER_MS)),
        overview: view.description.clone(),
        episode_title: view.subtitle.clone(),
        parent_index_number: view.season,
        index_number: view.episode,
        production_year: view.year,
        is_series: Some(series),
        is_movie: Some(movie),
        timer_id: Some(hex(view.id)),
        series_timer_id: series_timer(view.rule.zip(rule)),
        status: Some(status(view.state, view.moved_from.is_some())),
        ..LiveItem::default()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct LiveTvInfo {
    services: Vec<ServiceInfo>,
    is_enabled: bool,
    enabled_users: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ServiceInfo {
    name: &'static str,
    home_page_url: &'static str,
    status: &'static str,
    version: &'static str,
    has_update_available: bool,
    is_visible: bool,
    tuners: [(); 0],
}

/// `/LiveTv/Info`: whether the caller has Live TV.
async fn info(State(jellyfin): State<Jellyfin>, caller: Caller) -> JfResult<Json<LiveTvInfo>> {
    let enabled = has_live(&jellyfin, &caller).await?;
    let services = if jellyfin.tuning().is_some() {
        vec![ServiceInfo {
            name: crate::SERVER_NAME,
            home_page_url: "",
            status: "Ok",
            version: crate::VERSION,
            has_update_available: false,
            is_visible: true,
            tuners: [],
        }]
    } else {
        Vec::new()
    };
    let enabled_users = if enabled { vec![hex(caller.token.profile)] } else { Vec::new() };
    Ok(Json(LiveTvInfo { services, is_enabled: enabled, enabled_users }))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct GuideInfo {
    start_date: String,
    end_date: String,
}

/// `/LiveTv/GuideInfo`: the guide's days, from now.
async fn guide_info(State(jellyfin): State<Jellyfin>, _caller: Caller) -> JfResult<Json<GuideInfo>> {
    let days = match jellyfin.tuning() {
        Some(tuning) => tuning.live().settings().await.map_err(failed)?.days_ahead,
        None => 0,
    };
    let now = jellyfin.inner.context.now_ms();
    Ok(Json(GuideInfo { start_date: iso(now), end_date: iso(now + i64::from(days) * 86_400_000) }))
}

/// The kinds a request asks for (`IsSports`, `IsNews`, `IsKids`,
/// `IsMovie`), for channels.
fn kinds(asked: &Asked) -> Vec<Kind> {
    [("IsSports", Kind::Sports), ("IsNews", Kind::News), ("IsKids", Kind::Kids), ("IsMovie", Kind::Movies)]
        .into_iter()
        .filter(|(name, _)| asked.flag(name) == Some(true))
        .map(|(_, kind)| kind)
        .collect()
}

/// A request's parameters, from its body (`POST`) or its query.
pub(crate) struct Asked<'a> {
    pub(crate) q: &'a Q,
    pub(crate) body: Option<&'a Body>,
}

impl Asked<'_> {
    /// The copies the app turned off as it retries after an error.
    pub(crate) fn no_copy(&self) -> playback::NoCopy {
        playback::NoCopy {
            video: self.flag("AllowVideoStreamCopy") == Some(false),
            audio: self.flag("AllowAudioStreamCopy") == Some(false),
        }
    }

    pub(crate) fn value(&self, name: &str) -> Option<&Value> {
        self.body.and_then(|b| b.get(name))
    }

    pub(crate) fn str(&self, name: &str) -> Option<String> {
        match self.value(name) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => self.q.get(name).map(str::to_owned),
        }
    }

    pub(crate) fn list(&self, name: &str) -> Vec<String> {
        match self.value(name) {
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Some(Value::String(s)) => {
                s.split([',', '|']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect()
            }
            _ => self.q.list(name),
        }
    }

    pub(crate) fn flag(&self, name: &str) -> Option<bool> {
        self.body.and_then(|b| b.flag(name)).or_else(|| self.q.flag(name))
    }

    pub(crate) fn number(&self, name: &str) -> Option<i64> {
        self.body.and_then(|b| b.number(name)).or_else(|| self.q.number(name))
    }

    /// A moment, as apps write them (`2026-11-27T10:00:00.000Z`), in ms
    /// since 1970.
    pub(crate) fn date(&self, name: &str) -> Option<i64> {
        let text = self.str(name)?;
        moment(&text)
    }

    pub(crate) fn offset(&self) -> u32 {
        self.number("StartIndex").and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
    }

    /// The `Limit` asked for: `0` gives none and the total.
    pub(crate) fn limit(&self, at_most: u32) -> u32 {
        self.number("Limit").and_then(|n| u32::try_from(n).ok()).unwrap_or(at_most).min(at_most)
    }
}

/// A moment as apps write it, with its offset or in UTC, in ms since 1970.
pub(crate) fn moment(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Ok(at) = text.parse::<jiff::Timestamp>() {
        return Some(at.as_millisecond());
    }
    let civil = text.parse::<jiff::civil::DateTime>().ok()?;
    jiff::tz::TimeZone::UTC.to_timestamp(civil).ok().map(|at| at.as_millisecond())
}

/// The channels the caller's profile lists in its apps, by the setting.
async fn chosen_only(tuning: &Tuning) -> JfResult<bool> {
    let settings = tuning.live().settings().await.map_err(failed)?;
    Ok(settings.jellyfin_channels == AppChannels::FavoritesAndPins)
}

/// `/LiveTv/Channels`: the channels the profile lists, in Group order, a
/// page at a time (500 at most), with what's on now.
async fn channels(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<LiveItem>>> {
    let asked = Asked { q: &q, body: None };
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let offset = asked.offset();
    let (Some(tuning), Some(seeing)) = (jellyfin.tuning(), seeing(&caller)) else {
        return Ok(Json(QueryResult::new(Vec::new(), 0, usize::try_from(offset).unwrap_or(0))));
    };
    // Radio has no channels here, nor do recordings' views.
    if q.get("Type").is_some_and(|t| t.eq_ignore_ascii_case("radio")) {
        return Ok(Json(QueryResult::new(Vec::new(), 0, usize::try_from(offset).unwrap_or(0))));
    }
    let query = AppChannelQuery {
        chosen_only: chosen_only(tuning).await?,
        favorites: asked.flag("IsFavorite"),
        favorites_first: asked.flag("EnableFavoriteSorting") == Some(true),
        kinds: kinds(&asked),
        offset,
        limit: asked.limit(live::APP_CHANNELS_AT_MOST),
        ..AppChannelQuery::default()
    };
    let with_now = asked.flag("AddCurrentProgram") != Some(false);
    answer_channels(&jellyfin, &caller, tuning, &seeing, &query, with_now).await.map(Json)
}

/// The channels `query` finds, each with what's on now where `with_now`.
async fn answer_channels(
    jellyfin: &Jellyfin,
    caller: &Caller,
    tuning: &Tuning,
    seeing: &Seeing,
    query: &AppChannelQuery,
    with_now: bool,
) -> JfResult<QueryResult<LiveItem>> {
    let page = tuning.live().app_channels(seeing, query).await.map_err(failed)?;
    let items = channel_items(jellyfin, caller, tuning, &page.items, with_now).await?;
    let total = usize::try_from(page.total).unwrap_or(0);
    Ok(QueryResult::new(items, total, usize::try_from(query.offset).unwrap_or(0)))
}

/// `channels` as items, each with what's on now where `with_now`.
async fn channel_items(
    jellyfin: &Jellyfin,
    caller: &Caller,
    tuning: &Tuning,
    channels: &[AppChannel],
    with_now: bool,
) -> JfResult<Vec<LiveItem>> {
    let mut now = if with_now {
        let ids: Vec<Uuid> = channels.iter().map(|c| c.id).collect();
        tuning.live().programs_at(&ids, jellyfin.inner.context.now_ms()).await.map_err(failed)?
    } else {
        HashMap::new()
    };
    let on_now: Vec<&AppProgram> = now.values().collect();
    let extras = extras(jellyfin, caller, &on_now).await?;
    let item = |c: &AppChannel| {
        let on = now.remove(&c.id).map(|p| program_item(jellyfin, &p, &extras));
        channel_item(jellyfin, c, on)
    };
    Ok(channels.iter().map(item).collect())
}

/// The sorts of a list of channels, as Jellyfin's `OrderMapper` reads each
/// of a channel: those channels have something to sort by.
fn channel_sorts(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> Vec<Sorted<ChannelSort>> {
    browse::sorts_by(q, |name| {
        let sort = match name.to_ascii_lowercase().as_str() {
            "sortname" | "airtime" => ChannelSort::Number,
            "name" => ChannelSort::Name,
            "dateplayed" => ChannelSort::Watched,
            "isfavoriteorliked" => ChannelSort::Favorite,
            "datecreated" => ChannelSort::Created,
            "random" => ChannelSort::Random(browse::seed_for(jellyfin, caller, q)),
            _ => return None,
        };
        Some((sort, false))
    })
}

/// The sorts of a list of programs, as [`channel_sorts`] has channels':
/// those the guide says something of. No app is known to shuffle them.
fn program_sorts(q: &Q) -> Vec<Sorted<ProgramSort>> {
    browse::sorts_by(q, |name| {
        let sort = match name.to_ascii_lowercase().as_str() {
            "sortname" | "airtime" | "name" => ProgramSort::Title,
            "startdate" => ProgramSort::Start,
            "premieredate" => ProgramSort::Released,
            "productionyear" => ProgramSort::Year,
            "runtime" => ProgramSort::Length,
            "parentindexnumber" => ProgramSort::Season,
            "indexnumber" => ProgramSort::Episode,
            _ => return None,
        };
        Some((sort, false))
    })
}

/// Programs on now or later, on every channel the profile lists, that have
/// what's searched for in their title and are all `asks` asks for, a page
/// at a time, for `/Items`: none for a profile that doesn't watch Live TV.
///
/// The guide is read by their kinds and names. What else is asked is
/// judged here, of the first [`live::APP_PROGRAMS_AT_MOST`] found.
pub(crate) async fn list_programs(
    jellyfin: &Jellyfin,
    caller: &Caller,
    asks: &Asks<'_>,
) -> JfResult<QueryResult<LiveItem>> {
    let (offset, limit) = items::offset_and_limit(asks.q, items::LIMIT_AT_MOST);
    let start = usize::try_from(offset).unwrap_or(0);
    let (Some(tuning), Some(seeing), false) = (jellyfin.tuning(), seeing(caller), asks.favorite == Some(true)) else {
        return Ok(QueryResult::new(Vec::new(), 0, start));
    };
    let judged = asks.beyond_kinds();
    let query = ProgramQuery {
        channels: ProgramChannels::Listed { chosen_only: chosen_only(tuning).await? },
        aired: Some(false),
        kinds: program_kinds(&Asked { q: asks.q, body: None }),
        offset: if judged { 0 } else { offset },
        limit: if judged { live::APP_PROGRAMS_AT_MOST } else { limit },
        uncounted: judged || asks.q.flag("EnableTotalRecordCount") == Some(false),
        search: items::search_term(asks.q),
        names: asks.names.clone(),
        sorts: program_sorts(asks.q),
        ..ProgramQuery::default()
    };
    if !judged {
        return answer_programs(jellyfin, caller, tuning, &seeing, &query).await;
    }
    let mut found = tuning.live().app_programs(&seeing, &query).await.map_err(failed)?.items;
    // Their works are read for all of them only where asked of.
    let works = if asks.of_works() {
        extras(jellyfin, caller, &found.iter().collect::<Vec<_>>()).await?
    } else {
        Extras::default()
    };
    found.retain(|p| asks.keep_unnamed(&described(jellyfin, p, &works)));
    let total = found.len();
    let page: Vec<AppProgram> = found.into_iter().skip(start).take(limit as usize).collect();
    Ok(QueryResult::new(program_items(jellyfin, caller, &page).await?, total, start))
}

/// Channels that have what's searched for in their name, or as their
/// number, as [`list_programs`] lists programs: `limit` of them from
/// `offset`.
pub(crate) async fn list_channels(
    jellyfin: &Jellyfin,
    caller: &Caller,
    asks: &Asks<'_>,
    (offset, limit): (u32, u32),
) -> JfResult<QueryResult<LiveItem>> {
    let start = usize::try_from(offset).unwrap_or(0);
    // They differ only in being favorites, their logos, their ids and their
    // names, which the lineup is read by: for the rest, one stands for all.
    let any = LiveItem {
        user_data: Some(LiveUserData { is_favorite: asks.favorite == Some(true), ..LiveUserData::default() }),
        image_tags: BTreeMap::from([("Primary", String::new())]),
        ..LiveItem::default()
    };
    let (Some(tuning), Some(seeing), true) = (jellyfin.tuning(), seeing(caller), asks.keep_unnamed(&any)) else {
        return Ok(QueryResult::new(Vec::new(), 0, start));
    };
    let query = AppChannelQuery {
        chosen_only: chosen_only(tuning).await?,
        favorites: asks.favorite,
        offset,
        limit,
        search: items::search_term(asks.q),
        with_logo: asks.pictured,
        except: asks.except.iter().copied().collect(),
        names: asks.channel_names.clone(),
        sorts: channel_sorts(jellyfin, caller, asks.q),
        ..AppChannelQuery::default()
    };
    answer_channels(jellyfin, caller, tuning, &seeing, &query, true).await
}

/// A channel the caller sees, with what's on now, and its media source
/// when `sources`.
async fn seen_channel(jellyfin: &Jellyfin, caller: &Caller, id: Uuid, sources: bool) -> JfResult<Option<LiveItem>> {
    let (Some(tuning), Some(seeing)) = (jellyfin.tuning(), seeing(caller)) else { return Ok(None) };
    let Some(channel) = tuning.live().app_channel(&seeing, id).await.map_err(failed)? else { return Ok(None) };
    let items = channel_items(jellyfin, caller, tuning, std::slice::from_ref(&channel), true).await?;
    let Some(mut item) = items.into_iter().next() else { return Ok(None) };
    if sources {
        item.media_sources = Some(vec![source(jellyfin, caller.token.id, &channel, None, playback::NoCopy::default())]);
    }
    Ok(Some(item))
}

/// `/LiveTv/Channels/{id}`.
async fn channel(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<LiveItem>> {
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let id = parse(&id).ok_or(JfError::NotFound)?;
    seen_channel(&jellyfin, &caller, id, false).await?.map(Json).ok_or(JfError::NotFound)
}

/// A program the caller sees, by the id it was listed with.
async fn seen_program(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<LiveItem>> {
    let (Some(tuning), Some(seeing)) = (jellyfin.tuning(), seeing(caller)) else { return Ok(None) };
    let Some(Listed { channel, start, .. }) = jellyfin.live().program(id) else { return Ok(None) };
    let Some(program) = tuning.live().app_program(&seeing, channel, start).await.map_err(failed)? else {
        return Ok(None);
    };
    let extras = extras(jellyfin, caller, &[&program]).await?;
    Ok(Some(program_item(jellyfin, &program, &extras)))
}

/// The work a program listed was matched to, for its pictures: a program's
/// id opens its work's pictures and nothing else, as a work's does.
pub(crate) fn program_work(jellyfin: &Jellyfin, id: Uuid) -> Option<Uuid> {
    jellyfin.live().program(id).and_then(|listed| listed.work)
}

/// The channel and start of a program listed, by its id.
pub(crate) fn program_airing(jellyfin: &Jellyfin, id: Uuid) -> Option<(Uuid, i64)> {
    jellyfin.live().program(id).map(|listed| (listed.channel, listed.start))
}

/// `/LiveTv/Programs/{id}`.
async fn program(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<LiveItem>> {
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let id = parse(&id).ok_or(JfError::NotFound)?;
    seen_program(&jellyfin, &caller, id).await?.map(Json).ok_or(JfError::NotFound)
}

/// A channel, with its media source, or a program the caller sees, for
/// `/Items/{id}`; `None` when `id` is none of them.
pub(crate) async fn item(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<Response>> {
    if let Some(channel) = seen_channel(jellyfin, caller, id, true).await? {
        return Ok(Some(Json(channel).into_response()));
    }
    Ok(seen_program(jellyfin, caller, id).await?.map(|p| Json(p).into_response()))
}

/// The channels and programs among `ids` the caller sees, for `/Items`
/// with `Ids` (Swiftfin finds a program's channel so), channels with their
/// media source when `sources`. At most [`NAMED_AT_MOST`] are looked for;
/// Live TV that can't be read leaves them out, never failing the works
/// listed with them.
pub(crate) async fn named(
    jellyfin: &Jellyfin,
    caller: &Caller,
    ids: &[Uuid],
    sources: bool,
) -> HashMap<Uuid, LiveItem> {
    let mut found = HashMap::new();
    let Some(tuning) = jellyfin.tuning() else { return found };
    if seeing(caller).is_none() {
        return found;
    }
    for id in ids.iter().take(NAMED_AT_MOST) {
        // A program's id is one this API listed, held in memory.
        let item = match seen_program(jellyfin, caller, *id).await {
            Ok(Some(program)) => Ok(Some(program)),
            Ok(None) if is_channel(tuning, *id).await => seen_channel(jellyfin, caller, *id, sources).await,
            other => other,
        };
        match item {
            Ok(Some(item)) => {
                found.insert(*id, item);
            }
            Ok(None) => {}
            Err(err) => tracing::warn!("a channel or program named by id can't be read: {err:?}"),
        }
    }
    found
}

/// The most ids [`named`] looks for among Live TV's.
const NAMED_AT_MOST: usize = 100;

/// The kinds a request asks programs to be, or not to be.
fn program_kinds(asked: &Asked) -> ProgramKinds {
    ProgramKinds {
        movie: asked.flag("IsMovie"),
        series: asked.flag("IsSeries"),
        news: asked.flag("IsNews"),
        kids: asked.flag("IsKids"),
        sports: asked.flag("IsSports"),
    }
}

/// The channels a guide is read for: those named, else the first the
/// profile lists (favorites first), at most 500.
async fn guide_channels(tuning: &Tuning, seeing: &Seeing, asked: &Asked<'_>) -> JfResult<ProgramChannels> {
    let named: Vec<Uuid> = asked.list("ChannelIds").iter().filter_map(|id| parse(id)).collect();
    if !named.is_empty() {
        let mut unique = Vec::with_capacity(named.len());
        for id in named {
            if !unique.contains(&id) {
                unique.push(id);
            }
            if unique.len() >= live::APP_CHANNELS_AT_MOST as usize {
                break;
            }
        }
        return Ok(ProgramChannels::Named(unique));
    }
    let query = AppChannelQuery {
        chosen_only: chosen_only(tuning).await?,
        favorites_first: true,
        limit: live::APP_CHANNELS_AT_MOST,
        ..AppChannelQuery::default()
    };
    let page = tuning.live().app_channels(seeing, &query).await.map_err(failed)?;
    Ok(ProgramChannels::Named(page.items.into_iter().map(|c| c.id).collect()))
}

/// `/LiveTv/Programs`, asked by query or body: the guide, by channels
/// (`ChannelIds`, 500 at most) and a window of time (`MinStartDate`,
/// `MaxStartDate`, `MinEndDate`, `MaxEndDate`, `HasAired`, `IsAiring`),
/// filtered by kind (`IsMovie`, `IsSeries`, `IsNews`, `IsKids`,
/// `IsSports`), by start.
async fn programs_of(jellyfin: &Jellyfin, caller: &Caller, asked: &Asked<'_>) -> JfResult<Json<QueryResult<LiveItem>>> {
    if let Some(user) = asked.str("UserId") {
        check_user(caller, &user)?;
    }
    let offset = asked.offset();
    let empty = || Ok(Json(QueryResult::new(Vec::new(), 0, usize::try_from(offset).unwrap_or(0))));
    let (Some(tuning), Some(seeing)) = (jellyfin.tuning(), seeing(caller)) else { return empty() };
    // A series timer's programs: those it records.
    if let Some(rule) = asked.str("SeriesTimerId") {
        let limit = asked.limit(live::APP_PROGRAMS_AT_MOST);
        return crate::recordings::programs_of_rule(jellyfin, caller, &rule, offset, limit).await;
    }
    // A library series' programs aren't matched here.
    if asked.str("LibrarySeriesId").is_some() {
        return empty();
    }
    let query = ProgramQuery {
        channels: guide_channels(tuning, &seeing, asked).await?,
        min_start: asked.date("MinStartDate"),
        max_start: asked.date("MaxStartDate"),
        min_end: asked.date("MinEndDate"),
        max_end: asked.date("MaxEndDate"),
        airing: asked.flag("IsAiring"),
        aired: asked.flag("HasAired"),
        kinds: program_kinds(asked),
        by_channel: false,
        uncounted: asked.flag("EnableTotalRecordCount") == Some(false),
        offset,
        limit: asked.limit(live::APP_PROGRAMS_AT_MOST),
        ..ProgramQuery::default()
    };
    answer_programs(jellyfin, caller, tuning, &seeing, &query).await.map(Json)
}

async fn answer_programs(
    jellyfin: &Jellyfin,
    caller: &Caller,
    tuning: &Tuning,
    seeing: &Seeing,
    query: &ProgramQuery,
) -> JfResult<QueryResult<LiveItem>> {
    let page = tuning.live().app_programs(seeing, query).await.map_err(failed)?;
    let items = program_items(jellyfin, caller, &page.items).await?;
    let total = usize::try_from(page.total).unwrap_or(0);
    Ok(QueryResult::new(items, total, usize::try_from(query.offset).unwrap_or(0)))
}

/// `programs` as items.
async fn program_items(jellyfin: &Jellyfin, caller: &Caller, programs: &[AppProgram]) -> JfResult<Vec<LiveItem>> {
    let extras = extras(jellyfin, caller, &programs.iter().collect::<Vec<_>>()).await?;
    Ok(programs.iter().map(|p| program_item(jellyfin, p, &extras)).collect())
}

async fn programs(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<LiveItem>>> {
    programs_of(&jellyfin, &caller, &Asked { q: &q, body: None }).await
}

async fn posted_programs(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    q: Q,
    body: Body,
) -> JfResult<Json<QueryResult<LiveItem>>> {
    programs_of(&jellyfin, &caller, &Asked { q: &q, body: Some(&body) }).await
}

/// `/LiveTv/Programs/Recommended`: what's on (or coming, by `IsAiring` and
/// `HasAired`) on the channels the profile lists, its favorites first,
/// filtered by kind.
async fn recommended(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<LiveItem>>> {
    let asked = Asked { q: &q, body: None };
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let (Some(tuning), Some(seeing)) = (jellyfin.tuning(), seeing(&caller)) else {
        return Ok(Json(QueryResult::new(Vec::new(), 0, 0)));
    };
    let airing = asked.flag("IsAiring");
    let aired = asked.flag("HasAired");
    let query = ProgramQuery {
        channels: guide_channels(tuning, &seeing, &Asked { q: &Q::default(), body: None }).await?,
        airing,
        // Not over, unless asked.
        aired: aired.or(if airing.is_none() { Some(false) } else { None }),
        kinds: program_kinds(&asked),
        // What's on now in the channels' order; what's coming by when.
        by_channel: airing == Some(true),
        uncounted: asked.flag("EnableTotalRecordCount") == Some(false),
        offset: asked.offset(),
        // For what's on now, Jellyfin reads a 0 as no limit said.
        limit: match asked.number("Limit").and_then(|n| u32::try_from(n).ok()) {
            None => RECOMMENDED,
            Some(0) if airing == Some(true) => RECOMMENDED,
            Some(limit) => limit.min(live::APP_CHANNELS_AT_MOST),
        },
        ..ProgramQuery::default()
    };
    answer_programs(&jellyfin, &caller, tuning, &seeing, &query).await.map(Json)
}

/// A channel's logo, for `/Items/{id}/Images/Primary`; `None` when `id`
/// isn't a channel. Apps load pictures without a token, as Jellyfin lets
/// them: a channel's id opens its logo and nothing else. With a token, a
/// channel its profile doesn't see has none.
pub(crate) async fn logo(
    jellyfin: &Jellyfin,
    caller: &MaybeCaller,
    id: Uuid,
    q: &crate::client::Q,
) -> JfResult<Option<Response>> {
    let Some(tuning) = jellyfin.tuning() else { return Ok(None) };
    let live = tuning.live();
    if !is_channel(tuning, id).await {
        return Ok(None);
    }
    if let Some(caller) = &caller.0 {
        let Some(seeing) = seeing(caller) else { return Err(JfError::NotFound) };
        if live.app_channel(&seeing, id).await.map_err(failed)?.is_none() {
            return Err(JfError::NotFound);
        }
    }
    let logo = live.logo(id).await.map_err(failed)?.ok_or(JfError::NotFound)?;
    // At the size asked for, as a work's pictures are.
    let resizer = jellyfin.inner.blobs.as_ref().map(metadata::Blobs::resizer);
    Ok(Some(crate::pictures::untagged(resizer, logo.bytes, logo.content_type, q).await?))
}

// ---- Playing ----

/// A channel as a media source: not yet opened (`RequiresOpening`, opened
/// by `/LiveStreams/Open` with its `OpenToken`), or opened, with its
/// `LiveStreamId` and its stream: the raw MPEG-TS as a direct stream, or
/// the transcoder's HLS as a `TranscodingUrl`.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
struct LiveSource {
    protocol: &'static str,
    id: String,
    path: String,
    #[serde(rename = "Type")]
    kind: &'static str,
    container: &'static str,
    name: String,
    is_remote: bool,
    e_tag: String,
    read_at_native_framerate: bool,
    ignore_dts: bool,
    ignore_index: bool,
    gen_pts_input: bool,
    supports_transcoding: bool,
    supports_direct_stream: bool,
    supports_direct_play: bool,
    is_infinite_stream: bool,
    requires_opening: bool,
    requires_closing: bool,
    requires_looping: bool,
    supports_probing: bool,
    media_streams: [(); 0],
    media_attachments: [(); 0],
    formats: [(); 0],
    required_http_headers: BTreeMap<String, String>,
    transcoding_sub_protocol: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    transcoding_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transcoding_container: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    open_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    live_stream_id: Option<String>,
}

/// A channel's media source; `no_copy`, the copies the app turned off as it
/// retries, said in the HLS address as Jellyfin writes them.
fn source(
    jellyfin: &Jellyfin,
    token: Uuid,
    channel: &AppChannel,
    play: Option<&LivePlay>,
    no_copy: playback::NoCopy,
) -> LiveSource {
    let id = jellyfin.inner.keys.live_source(token, channel.id);
    let channel_id = hex(channel.id);
    let mut source = LiveSource {
        protocol: "Http",
        path: format!("/videos/{channel_id}/stream.ts"),
        kind: "Default",
        container: "ts",
        name: channel.name.clone(),
        is_remote: false,
        e_tag: channel_id.clone(),
        read_at_native_framerate: false,
        ignore_dts: true,
        ignore_index: false,
        gen_pts_input: false,
        supports_transcoding: false,
        supports_direct_stream: false,
        supports_direct_play: false,
        is_infinite_stream: true,
        requires_opening: true,
        requires_closing: true,
        requires_looping: false,
        supports_probing: false,
        media_streams: [],
        media_attachments: [],
        formats: [],
        required_http_headers: BTreeMap::new(),
        transcoding_sub_protocol: "http",
        transcoding_url: None,
        transcoding_container: None,
        open_token: Some(channel_id.clone()),
        live_stream_id: None,
        id,
    };
    if let Some(play) = play {
        source.requires_opening = false;
        source.open_token = None;
        source.live_stream_id = Some(play.id.clone());
        match play.delivery {
            Delivery::Ts => source.supports_direct_stream = true,
            Delivery::Hls => {
                source.supports_transcoding = true;
                source.transcoding_sub_protocol = "hls";
                source.transcoding_container = Some("ts");
                source.transcoding_url = Some(format!(
                    "/videos/{channel_id}/live/{}/index.m3u8{}",
                    play.key,
                    crate::play::copies_off(no_copy)
                ));
            }
        }
    }
    source
}

/// What the app's device plays, for how a channel is sent: its profile,
/// else everything as it comes (an app that sends none plays files as
/// they are); never the raw stream when it asked for a converted one.
fn plays_of(asked: &Asked<'_>) -> Plays {
    let max = profile::Asked {
        max_bitrate: asked.number("MaxStreamingBitrate").filter(|b| *b > 0),
        max_width: asked.number("MaxWidth").filter(|n| *n > 0),
        max_height: asked.number("MaxHeight").filter(|n| *n > 0),
    };
    let max_height = max.max_height.and_then(|h| u32::try_from(h).ok());
    let max_kbps = max.max_bitrate.and_then(|b| u32::try_from(b / 1000).ok());
    let converted = asked.flag("EnableDirectStream") == Some(false)
        || asked.flag("EnableDirectPlay") == Some(false) && asked.flag("EnableDirectStream") != Some(true)
        || asked.flag("AllowVideoStreamCopy") == Some(false)
        || asked.flag("AllowAudioStreamCopy") == Some(false);
    let mut plays = match device_profile(asked.value("DeviceProfile"), max) {
        None => Plays {
            ts: true,
            video: VIDEO_CODECS.iter().map(|c| (*c).to_owned()).collect(),
            audio: AUDIO_CODECS.iter().map(|c| (*c).to_owned()).collect(),
            max_height,
            max_kbps,
        },
        Some(profile) => Plays {
            ts: profile.containers.iter().any(|c| c == "ts"),
            video: profile.video.iter().map(|v| v.codec.clone()).collect(),
            audio: profile.audio_decode.iter().chain(&profile.audio_passthrough).cloned().collect(),
            max_height: profile.screen.as_ref().and_then(|s| u32::try_from(s.height).ok()).or(max_height),
            max_kbps,
        },
    };
    if converted {
        plays.ts = false;
    }
    plays
}

/// Why a channel didn't open, as Jellyfin's apps hear it.
enum NotOpened {
    /// Jellyfin's playback error: no feed plays now, no connection is
    /// free, or no stream this device plays can be made.
    Playback,
    Err(JfError),
}

/// Opens `channel` for the caller: joins its tuner, or starts one
/// (live.md#tuning). What played on the device ends: a film, or the last
/// channel. With no connection free, the app is told so on its socket, as
/// Jellyfin's API has no way to ask to take one over.
async fn open(
    jellyfin: &Jellyfin,
    caller: &Caller,
    tuning: &Tuning,
    channel: Uuid,
    plays: Plays,
    id: Option<&str>,
    headers: &HeaderMap,
) -> Result<LivePlay, NotOpened> {
    let token = &caller.token;
    let me = jellyfin.inner.accounts.me(token.account, token.profile).await.map_err(|e| NotOpened::Err(e.into()))?;
    let me = me.ok_or(NotOpened::Err(JfError::Unauthorized))?;
    let device = jellyfin.inner.keys.device(token.id, &token.device_id);
    // Its channels and plays count together against its streams, but the
    // film on the device, which this ends.
    let effective = jellyfin.inner.seer.effective(token.profile, token.role.is_admin()).await.map_err(|err| {
        tracing::error!("a profile's limits can't be read for its streams: {err}");
        NotOpened::Err(JfError::Internal)
    })?;
    let streams = effective.playing.streams_at_once();
    let watch = Watch {
        viewer: Viewer {
            account: token.account,
            profile: token.profile,
            admin: token.role.is_admin(),
            name: me.profile_name,
        },
        channel,
        device,
        client: jellyfin.client_of(token, caller.path_home),
        address: caller.address,
        small: false,
        plays,
        take_over: None,
        replaces: None,
        streams: Some(streams),
        uncounted: Vec::new(),
    };
    let watching = match tuning.watch(watch).await {
        Ok(watching) => watching,
        Err(TuneError::NotFound) => return Err(NotOpened::Err(JfError::NotFound)),
        Err(TuneError::NoConnectionFree(_)) => {
            tell(jellyfin, token.id, "jellyfin.liveNoConnectionFree", headers).await;
            return Err(NotOpened::Playback);
        }
        Err(TuneError::StreamsLimit(_)) => {
            tell(jellyfin, token.id, "jellyfin.tooManyStreams", headers).await;
            return Err(NotOpened::Playback);
        }
        Err(
            TuneError::Offline
            | TuneError::NoTranscoder(_)
            | TuneError::NotConverted(_)
            | TuneError::NotYours
            | TuneError::Replaced,
        ) => {
            return Err(NotOpened::Playback);
        }
        Err(TuneError::Live(err)) => return Err(NotOpened::Err(failed(err))),
        Err(TuneError::Io(err)) => {
            tracing::error!("a channel's pause buffer can't be made: {err}");
            return Err(NotOpened::Err(JfError::Internal));
        }
    };
    // Always the server's own id: it alone opens the stream. The app's
    // own is kept for its reports.
    let play = LivePlay {
        id: new_id(jellyfin),
        alias: id.and_then(parse).map(hex),
        token: token.id,
        profile: token.profile,
        channel,
        session: watching.session,
        key: watching.key,
        delivery: watching.delivery,
        paused: false,
        language: app_language(headers),
    };
    // The sessions alive, read once, only when past the most.
    let sessions = std::cell::OnceCell::new();
    let alive = |p: &LivePlay| sessions.get_or_init(|| tuning.session_ids()).contains(&p.session);
    // Remembered before waiting on anything, so an ending that comes at
    // once finds it; those dropped are left before it too.
    let dropped = jellyfin.live().insert(play.clone(), alive);
    let mut left = Vec::with_capacity(dropped.len());
    for old in dropped {
        tracing::warn!("over {LIVE_PLAYS_AT_MOST} channels play through Jellyfin's apps; the oldest is left");
        // One that ended meanwhile has its own ending told.
        if tuning.leave(old.profile, old.session, true).is_ok() {
            left.push(old);
        }
    }
    // One thing plays on a device: its film ends, once the channel plays.
    jellyfin.inner.playback.end_device(token.profile, device).await;
    for old in &left {
        too_many(jellyfin, old).await;
    }
    Ok(play)
}

/// Stops the app of a play left because too many play, and tells it why.
async fn too_many(jellyfin: &Jellyfin, play: &LivePlay) {
    let Some(target) = jellyfin.apps().target(play.token) else { return };
    let language = match play.language {
        Some(language) => language,
        None => jellyfin.language(None).await,
    };
    let header = Text::new("jellyfin.liveTv").render(language);
    if let Err(err) = target.live_ended(&header, &Text::new("jellyfin.liveTooMany").render(language)) {
        tracing::info!("a Jellyfin app whose channel was left couldn't be told: {err:?}");
    }
}

/// The app's language, from its `Accept-Language`, where the server has it.
fn app_language(headers: &HeaderMap) -> Option<&'static str> {
    i18n::asked(None, None, headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()))
}

/// Shows the app why it can't play, on its socket, where it takes it.
async fn tell(jellyfin: &Jellyfin, token: Uuid, key: &'static str, headers: &HeaderMap) {
    let Some(target) = jellyfin.apps().target(token) else { return };
    let accept = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    let language = jellyfin.language(accept).await;
    let header = Text::new("jellyfin.liveTv").render(language);
    let text = Text::new(key).render(language);
    if let Err(err) = target.show(&header, &text, Some(10_000)) {
        tracing::debug!("a Jellyfin app couldn't be told it can't play: {err:?}");
    }
}

/// A new live stream id: 128 random bits.
fn new_id(jellyfin: &Jellyfin) -> String {
    let mut bytes = [0u8; 16];
    jellyfin.inner.context.random().fill(&mut bytes);
    hex(Uuid::from_bytes(bytes))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackInfoResponse {
    media_sources: Vec<LiveSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<&'static str>,
}

fn playback_error() -> Response {
    Json(PlaybackInfoResponse {
        media_sources: Vec::new(),
        play_session_id: None,
        error_code: Some("NoCompatibleStream"),
    })
    .into_response()
}

/// `PlaybackInfo` on a channel; `None` when `id` isn't one. With
/// `AutoOpenLiveStream`, as the apps ask when they play, the channel is
/// opened now; else its media source asks to be opened. A `LiveStreamId`
/// of the caller's that's still alive on the channel is given again.
pub(crate) async fn playback_info(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: Uuid,
    q: &Q,
    body: &Body,
    headers: &HeaderMap,
) -> JfResult<Option<Response>> {
    let Some(tuning) = jellyfin.tuning() else { return Ok(None) };
    if !is_channel(tuning, id).await {
        return Ok(None);
    }
    let seeing = seeing(caller).ok_or(JfError::NotFound)?;
    let channel = tuning.live().app_channel(&seeing, id).await.map_err(failed)?.ok_or(JfError::NotFound)?;
    let asked = Asked { q, body: Some(body) };
    let token = caller.token.id;
    let alive = asked
        .str("LiveStreamId")
        .and_then(|id| jellyfin.live().named(&id, token))
        .filter(|p| p.channel == channel.id && tuning.state_of(p.profile, p.session).is_ok());
    let play = match alive {
        Some(play) => Some(play),
        None if asked.flag("AutoOpenLiveStream") == Some(true) => {
            let named = asked.str("PlaySessionId");
            match open(jellyfin, caller, tuning, channel.id, plays_of(&asked), named.as_deref(), headers).await {
                Ok(play) => Some(play),
                Err(NotOpened::Playback) => return Ok(Some(playback_error())),
                Err(NotOpened::Err(err)) => return Err(err),
            }
        }
        None => None,
    };
    let play_session_id = play.as_ref().map_or_else(|| new_id(jellyfin), |p| p.id.clone());
    let answer = PlaybackInfoResponse {
        media_sources: vec![source(jellyfin, token, &channel, play.as_ref(), asked.no_copy())],
        play_session_id: Some(play_session_id),
        error_code: None,
    };
    Ok(Some(Json(answer).into_response()))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct LiveStreamResponse {
    media_source: LiveSource,
}

/// `POST /LiveStreams/Open`: opens the channel its `OpenToken` (or
/// `ItemId`) names, with the device profile of its body.
async fn open_stream(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    q: Q,
    headers: HeaderMap,
    body: Body,
) -> JfResult<Response> {
    let asked = Asked { q: &q, body: Some(&body) };
    if let Some(user) = asked.str("UserId") {
        check_user(&caller, &user)?;
    }
    let tuning = jellyfin.tuning().ok_or(JfError::NotFound)?;
    let channel =
        asked.str("OpenToken").or_else(|| asked.str("ItemId")).and_then(|id| parse(&id)).ok_or(JfError::NotFound)?;
    let seeing = seeing(&caller).ok_or(JfError::NotFound)?;
    let channel = tuning.live().app_channel(&seeing, channel).await.map_err(failed)?.ok_or(JfError::NotFound)?;
    let named = asked.str("PlaySessionId");
    match open(&jellyfin, &caller, tuning, channel.id, plays_of(&asked), named.as_deref(), &headers).await {
        Ok(play) => {
            let media_source = source(&jellyfin, caller.token.id, &channel, Some(&play), asked.no_copy());
            Ok(Json(LiveStreamResponse { media_source }).into_response())
        }
        Err(NotOpened::Playback) => Err(JfError::Unavailable(Text::new("jellyfin.liveNotOpened"))),
        Err(NotOpened::Err(err)) => Err(err),
    }
}

/// Leaves a live stream on purpose: its connection is let go at once when
/// no one else watches (live.md#connections).
fn leave(jellyfin: &Jellyfin, tuning: &Tuning, play: &LivePlay) {
    jellyfin.live().remove_session(play.session);
    match tuning.leave(play.profile, play.session, true) {
        Ok(()) | Err(Gone::NotFound | Gone::Ended(_)) => {}
    }
}

/// `POST /LiveStreams/Close?LiveStreamId=`.
async fn close_stream(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<StatusCode> {
    let Some(tuning) = jellyfin.tuning() else { return Ok(StatusCode::NO_CONTENT) };
    // Found first: the lock is let go before leaving takes it again.
    let play = q.get("LiveStreamId").and_then(|id| jellyfin.live().named(id, caller.token.id));
    if let Some(play) = play {
        leave(&jellyfin, tuning, &play);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The live stream a stream request names: by its `LiveStreamId` (or
/// `PlaySessionId`), which stands for the token it was given to, or the
/// caller's latest of the channel `id`. `None` when it names none and `id`
/// isn't a channel.
async fn stream_play(jellyfin: &Jellyfin, caller: Option<&Caller>, id: Uuid, q: &Q) -> JfResult<Option<LivePlay>> {
    let named = q.get("LiveStreamId").or_else(|| q.get("PlaySessionId"));
    let found = named.and_then(|named| {
        let live = jellyfin.live();
        live.plays.get(&named.to_ascii_lowercase()).filter(|p| p.channel == id).cloned()
    });
    if let Some(play) = found {
        if caller.is_some_and(|c| c.token.id != play.token) {
            return Err(JfError::NotFound);
        }
        // Only while its sign-in works.
        jellyfin.inner.accounts.jellyfin_token_by_id(play.token).await?.ok_or(JfError::Unauthorized)?;
        return Ok(Some(play));
    }
    if let Some(caller) = caller {
        return Ok(jellyfin.live().latest(caller.token.id, id));
    }
    // A media source's id given out for a channel.
    let source = q.get("MediaSourceId");
    let play = source.and_then(|source| {
        let live = jellyfin.live();
        live.order
            .iter()
            .rev()
            .filter_map(|p| live.plays.get(p))
            .find(|p| p.channel == id && same(&jellyfin.inner.keys.live_source(p.token, p.channel), source))
            .cloned()
    });
    if let Some(play) = &play {
        jellyfin.inner.accounts.jellyfin_token_by_id(play.token).await?.ok_or(JfError::Unauthorized)?;
    }
    Ok(play)
}

/// `/Videos/{id}/stream[.ts]` of a channel: its raw MPEG-TS from the
/// tuner's buffer, from live, read for as long as the player stays, or
/// until its session ends. `None` when the request isn't a channel's.
pub(crate) async fn stream(
    jellyfin: &Jellyfin,
    caller: Option<&Caller>,
    id: &str,
    q: &Q,
    method: &Method,
) -> JfResult<Option<Response>> {
    let Some(tuning) = jellyfin.tuning() else { return Ok(None) };
    let Some(id) = parse(id) else { return Ok(None) };
    let play = stream_play(jellyfin, caller, id, q).await?;
    let Some(play) = play else {
        return if is_channel(tuning, id).await { Err(JfError::NotFound) } else { Ok(None) };
    };
    if play.delivery != Delivery::Ts {
        return Err(JfError::NotFound);
    }
    if method == Method::HEAD {
        return match tuning.check(&play.key) {
            Ok(()) => Ok(Some(([(header::CONTENT_TYPE, "video/mp2t")], HttpBody::empty()).into_response())),
            Err(_) => Err(JfError::NotFound),
        };
    }
    match tuning.stream(&play.key, None) {
        Ok(stream) => {
            let mut response =
                ([(header::CONTENT_TYPE, "video/mp2t")], HttpBody::from_stream(stream.into_stream())).into_response();
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Ok(Some(response))
        }
        Err(_) => Err(JfError::NotFound),
    }
}

/// A name the transcoder's live channel gives its files: letters, digits,
/// `-`, `_` and one `.`, never a path.
fn is_file_name(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 64
        && file.matches('.').count() == 1
        && !file.starts_with('.')
        && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `/Videos/{id}/live/{key}/{file}`: a channel's HLS, the transcoder's,
/// which players fetch without a token: the key (256 random bits) is its
/// session's, made once the profile's access was applied, and stands for
/// the token while it works.
async fn hls(
    State(jellyfin): State<Jellyfin>,
    Path((_id, key, file)): Path<(String, String, String)>,
    method: Method,
) -> JfResult<Response> {
    let tuning = jellyfin.tuning().ok_or(JfError::NotFound)?;
    if key.len() != 64 || !key.chars().all(|c| c.is_ascii_hexdigit()) || !is_file_name(&file) {
        return Err(JfError::NotFound);
    }
    let play = {
        let live = jellyfin.live();
        live.plays.values().find(|p| same(&p.key, &key)).cloned()
    };
    let play = play.ok_or(JfError::NotFound)?;
    jellyfin.inner.accounts.jellyfin_token_by_id(play.token).await?.ok_or(JfError::NotFound)?;
    let (transcoder, live_id) = tuning.hls(&play.key).await.map_err(|_| JfError::NotFound)?;
    match transcoder.live_file(&live_id, &file).await {
        Ok(answer) => {
            // Read: the session is seen.
            tuning.seen(&play.key);
            let content_type = answer
                .headers()
                .get(header::CONTENT_TYPE)
                .cloned()
                .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
            let body =
                if method == Method::HEAD { HttpBody::empty() } else { HttpBody::from_stream(answer.bytes_stream()) };
            let mut response = ([(header::CONTENT_TYPE, content_type)], body).into_response();
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Ok(response)
        }
        Err(playback::TranscoderError::Refused { status: 404, .. }) => Err(JfError::NotFound),
        Err(err) => {
            tracing::warn!("the transcoder's live channel can't be read: {err}");
            Err(JfError::Unavailable("play.streamNotMade".into()))
        }
    }
}

/// A player's report on a live stream (`/Sessions/Playing`, `/Progress`,
/// `/Stopped`, `/Ping`), given to its tuning session: playing or paused
/// keeps it, a stop leaves it on purpose, freeing its connection at once.
/// Whether the report was a live stream's.
pub(crate) async fn report(jellyfin: &Jellyfin, caller: &Caller, body: &Body, stopped: bool, ping: bool) -> bool {
    let Some(tuning) = jellyfin.tuning() else { return false };
    let token = caller.token.id;
    let named = body.str("LiveStreamId").or_else(|| body.str("PlaySessionId"));
    let item = body.str("ItemId").and_then(parse);
    // A play named for another item isn't this report's: an app may reuse
    // its play session id for the next channel, or for a film.
    // Named, it's that play or none: a late report for one that ended
    // never reaches a newer one.
    let play = match named {
        Some(id) => jellyfin.live().named(id, token).filter(|p| item.is_none_or(|item| item == p.channel)),
        None => item.and_then(|item| jellyfin.live().latest(token, item)),
    };
    let Some(play) = play else { return false };
    if stopped {
        leave(jellyfin, tuning, &play);
        return true;
    }
    // The profile's access and groups as they are now: a channel no longer
    // its ends.
    // A read that fails keeps it: only the profile's limits end it.
    let visible = match seeing(caller) {
        Some(seeing) => match tuning.live().app_channel(&seeing, play.channel).await {
            Ok(channel) => channel.is_some(),
            Err(err) => {
                tracing::warn!("a live report couldn't check the channel's still the profile's: {err}");
                true
            }
        },
        None => false,
    };
    if !visible {
        // `tell_live_endings` forgets the play once it's told the app.
        tuning.end_not_allowed(play.profile, |c| c.id != play.channel);
        return true;
    }
    let paused = if ping { play.paused } else { body.flag("IsPaused").unwrap_or(false) };
    let report =
        Report { state: if paused { PlayState::Paused } else { PlayState::Playing }, behind_ms: None, small: None };
    if let Some(ip) = caller.address {
        tuning.seen_from(play.profile, play.session, ip, caller.path_home);
    }
    match tuning.report(play.profile, play.session, report) {
        Ok(_) => jellyfin.live().paused(&play.id, paused),
        Err(_) => {
            jellyfin.live().remove_session(play.session);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_read_as_apps_write_them() {
        assert_eq!(moment("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(moment("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(moment("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(moment("1970-01-01T00:00:02"), Some(2000), "no offset: UTC");
        assert_eq!(moment("tomorrow"), None);
    }

    #[test]
    fn a_retry_with_copies_off_gets_no_raw_stream_and_says_so_in_its_address() {
        let q = Q::from_pairs(&[("AllowVideoStreamCopy", "false"), ("AllowAudioStreamCopy", "false")]);
        let asked = Asked { q: &q, body: None };
        assert!(!plays_of(&asked).ts);
        assert_eq!(asked.no_copy(), playback::NoCopy { video: true, audio: true });
        assert_eq!(crate::play::copies_off(asked.no_copy()), "?AllowVideoStreamCopy=false&AllowAudioStreamCopy=false");
        // The sound alone is converted: the raw stream would carry it as it is.
        let q = Q::from_pairs(&[("AllowAudioStreamCopy", "false")]);
        let asked = Asked { q: &q, body: None };
        assert!(!plays_of(&asked).ts);
        assert_eq!(crate::play::copies_off(asked.no_copy()), "?AllowAudioStreamCopy=false");
        let q = Q::from_pairs(&[]);
        let asked = Asked { q: &q, body: None };
        assert!(plays_of(&asked).ts);
        assert_eq!(crate::play::copies_off(asked.no_copy()), "");
    }

    #[test]
    fn only_the_transcoders_own_names_are_files() {
        assert!(is_file_name("index.m3u8"));
        assert!(is_file_name("s000123.ts"));
        for bad in ["", "..", "../index.m3u8", "a/b.ts", "index", ".hidden", "a.b.ts"] {
            assert!(!is_file_name(bad), "{bad}");
        }
    }

    fn play(id: &str, token: u128, channel: u128, session: u128) -> LivePlay {
        LivePlay {
            id: id.into(),
            alias: None,
            token: Uuid::from_u128(token),
            profile: Uuid::from_u128(9),
            channel: Uuid::from_u128(channel),
            session: Uuid::from_u128(session),
            key: format!("key-{id}"),
            delivery: Delivery::Ts,
            paused: false,
            language: None,
        }
    }

    #[test]
    fn the_apps_language_is_kept_where_the_server_has_it() {
        let mut headers = HeaderMap::new();
        assert_eq!(app_language(&headers), None, "the server's, when the channel ends");
        headers.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static("en-GB,en;q=0.9"));
        assert_eq!(app_language(&headers), Some("en"));
        headers.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static("xx-YY"));
        assert_eq!(app_language(&headers), None);
    }

    #[test]
    fn past_the_most_the_ended_go_before_those_playing() {
        let mut state = LiveState::default();
        let all_alive = |_: &LivePlay| true;
        for n in 0..LIVE_PLAYS_AT_MOST {
            assert!(state.insert(play(&n.to_string(), 1, 2, n as u128), all_alive).is_empty());
        }
        // The sixth has ended: it goes, though five are older.
        let ended = Uuid::from_u128(5);
        let dropped = state.insert(play("new", 1, 2, 100_000), |p| p.session != ended);
        assert!(dropped.is_empty(), "none still playing left");
        assert_eq!(state.plays.len(), LIVE_PLAYS_AT_MOST);
        assert!(state.by_session(ended).is_none());
        // Its ending, not yet told, still finds it.
        assert_eq!(state.remove_session(ended).unwrap().id, "5");
        assert!(state.remove_session(ended).is_none());
        assert!(state.by_session(Uuid::from_u128(0)).is_some(), "the oldest, still playing, kept");
        // Every one alive: the oldest goes, and is left.
        let dropped = state.insert(play("newer", 1, 2, 100_001), all_alive);
        assert_eq!(dropped.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["0"]);
        // Its ending (left, or ended meanwhile) still finds it.
        assert_eq!(state.remove_session(Uuid::from_u128(0)).unwrap().id, "0");
        assert_eq!(state.plays.len(), LIVE_PLAYS_AT_MOST);
        assert!(state.named("newer", Uuid::from_u128(1)).is_some());
    }

    #[test]
    fn endings_missed_find_every_play_no_longer_playing() {
        let mut state = LiveState::default();
        for n in 0..LIVE_PLAYS_AT_MOST {
            state.insert(play(&n.to_string(), 1, 2, n as u128), |_| true);
        }
        // Past the most, the oldest is kept among the ended.
        state.insert(play("new", 1, 2, 100_000), |_| true);
        let playing = [Uuid::from_u128(1), Uuid::from_u128(100_000)];
        let mut gone: Vec<Uuid> =
            state.remove_ended(|p| playing.contains(&p.session)).iter().map(|p| p.session).collect();
        gone.sort();
        assert_eq!(gone.len(), LIVE_PLAYS_AT_MOST - 1, "every ended one, the one kept as ended among them");
        assert!(gone.contains(&Uuid::from_u128(0)));
        assert!(!gone.iter().any(|g| playing.contains(g)));
        assert_eq!(state.plays.len(), 2);
        assert_eq!(state.order.len(), 2);
        assert!(state.ended.is_empty());
        // Told once: their endings, if they come after all, find nothing.
        assert!(state.remove_session(Uuid::from_u128(0)).is_none());
        assert!(state.remove_session(Uuid::from_u128(2)).is_none());
    }

    #[test]
    fn live_streams_are_found_only_by_their_own_token_and_bounded() {
        let mut state = LiveState::default();
        state.insert(play("a", 1, 2, 3), |_| true);
        state.insert(play("b", 1, 2, 4), |_| true);
        assert!(state.named("A", Uuid::from_u128(1)).is_some());
        assert!(state.named("a", Uuid::from_u128(5)).is_none(), "another sign-in's");
        assert_eq!(state.latest(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap().id, "b");
        assert_eq!(state.by_session(Uuid::from_u128(3)).unwrap().id, "a");
        state.remove("b");
        assert_eq!(state.latest(Uuid::from_u128(1), Uuid::from_u128(2)).unwrap().id, "a");
        for n in 0..LIVE_PLAYS_AT_MOST + 5 {
            state.insert(play(&n.to_string(), 1, 2, 10 + n as u128), |_| true);
        }
        assert_eq!(state.plays.len(), LIVE_PLAYS_AT_MOST);
        assert_eq!(state.order.len(), LIVE_PLAYS_AT_MOST);
        let program = |n: usize| Uuid::from_u128(n as u128);
        for n in 0..PROGRAMS_AT_MOST {
            state.program_listed(program(n), (Uuid::from_u128(2), 0), "One", None, ListedBy::Guide);
        }
        // The first listed again: kept while the rest go.
        state.program_listed(program(0), (Uuid::from_u128(2), 0), "One", None, ListedBy::Guide);
        for n in PROGRAMS_AT_MOST..PROGRAMS_AT_MOST * 2 + 5 {
            state.program_listed(program(n), (Uuid::from_u128(2), 0), "One", None, ListedBy::Guide);
            if n == PROGRAMS_AT_MOST {
                state.program_listed(program(0), (Uuid::from_u128(2), 0), "One", None, ListedBy::Guide);
            }
        }
        assert!(state.programs.len() + state.earlier.len() <= PROGRAMS_AT_MOST * 2);
        assert!(state.program(program(0)).is_some(), "listed again, kept");
        assert!(state.program(program(1)).is_none(), "the oldest went");
        assert!(state.program(program(PROGRAMS_AT_MOST * 2 + 4)).is_some());
    }

    #[test]
    fn a_recordings_match_stays_while_the_guide_has_the_same_program() {
        let mut state = LiveState::default();
        let (id, airing) = (Uuid::from_u128(1), (Uuid::from_u128(2), 1000));
        let (recorded, guessed) = (Some(Uuid::from_u128(7)), Some(Uuid::from_u128(8)));
        state.program_listed(id, airing, "The Show", recorded, ListedBy::Recording);
        // The guide's listing found no work: the recording's stays.
        state.program_listed(id, airing, "The Show!", None, ListedBy::Guide);
        assert_eq!(state.program(id).unwrap().work, recorded);
        // The guide's own match comes first.
        state.program_listed(id, airing, "The Show", guessed, ListedBy::Guide);
        assert_eq!(state.program(id).unwrap().work, guessed);
        state.program_listed(id, airing, "The Show", None, ListedBy::Guide);
        assert_eq!(state.program(id).unwrap().work, recorded);
        // A recording with no work yet keeps the one known.
        state.program_listed(id, airing, "The Show", None, ListedBy::Recording);
        assert_eq!(state.program(id).unwrap().work, recorded);
        // Another program at the airing drops the recording's.
        state.program_listed(id, airing, "Another Show", None, ListedBy::Guide);
        assert_eq!(state.program(id).unwrap().work, None);
        state.program_listed(id, airing, "The Show", None, ListedBy::Guide);
        assert_eq!(state.program(id).unwrap().work, None, "forgotten, not brought back");
    }
}
