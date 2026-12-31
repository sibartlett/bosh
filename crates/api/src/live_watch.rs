//! Watching Live TV (web.md#live-tv, live.md#tuning): a session on a
//! channel, its stream, its reports and its end. A channel is sent as the
//! raw MPEG-TS from its tuner's pause buffer where the device plays it,
//! else as the transcoder's HLS made from the same buffer. Either way the
//! server reads the provider: neither the transcoder nor the player ever
//! sees a provider's address or credentials.
//!
//! Every route but the stream's applies the profile's Live TV access and
//! groups; the stream's key is its session's, made once those were.

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use i18n::Text;
use live::tuning::{
    Busy, ChannelRow, Delivery, EndReason, Ending, Gone, Now, Report, SessionState, TuneError, Tuning, Unplayed,
    Viewer, Watch,
};
use playback::PlayState;
use serde::{Deserialize, Serialize};
use transcoder_api::codec_display_name;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::activity::Names;
use crate::auth::PeerAddress;
use crate::error::{ApiError, ErrorCode};
use crate::events::{Audience, Event, EventType, Hub};
use crate::live_tv::{failed, seeing, unavailable};
use crate::play::ProfileBody;
use crate::{AppState, Viewer as Caller};

/// Asking to watch a channel.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WatchBody {
    /// The player's own id for the device it runs on: one thing plays on a
    /// device at a time, so what played there ends.
    device: Uuid,
    /// What the device plays: `ts` among its containers, with the
    /// channel's codecs, gets the raw stream; else HLS.
    profile: ProfileBody,
    /// The small player (live.md#the-small-player).
    #[serde(default)]
    small: bool,
    /// A connection to take over, from `no_connection_free`'s details.
    take_over: Option<Uuid>,
}

/// How a channel is sent.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeliveryName {
    /// MPEG-TS as it comes, from the buffer's last keyframe.
    Ts,
    /// The transcoder's live HLS.
    Hls,
}

impl DeliveryName {
    fn of(delivery: Delivery) -> Self {
        match delivery {
            Delivery::Ts => Self::Ts,
            Delivery::Hls => Self::Hls,
        }
    }
}

/// A channel, as a session names it.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct LiveChannelBrief {
    id: Uuid,
    name: String,
    number: Option<String>,
}

impl From<cast::OnChannel> for LiveChannelBrief {
    fn from(channel: cast::OnChannel) -> Self {
        Self { id: channel.id, name: channel.name, number: channel.number }
    }
}

impl LiveChannelBrief {
    pub(crate) fn of(channel: &ChannelRow) -> Self {
        Self { id: channel.id, name: channel.name.clone(), number: channel.number.clone() }
    }
}

/// The program on now.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct LiveProgramBrief {
    title: String,
    subtitle: Option<String>,
    /// RFC 3339.
    start: String,
    stop: String,
}

impl LiveProgramBrief {
    fn of(now: Now) -> Self {
        Self { title: now.title, subtitle: now.subtitle, start: rfc3339(now.start), stop: rfc3339(now.stop) }
    }
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LivePlayState {
    Playing,
    Paused,
    Buffering,
}

/// A live session's state, for its player.
#[derive(Serialize, ToSchema)]
pub(crate) struct LiveSessionState {
    session: Uuid,
    channel: LiveChannelBrief,
    delivery: DeliveryName,
    state: LivePlayState,
    /// How far behind live it plays, in milliseconds.
    behind_ms: u64,
    /// How far back the pause buffer goes, in milliseconds behind live.
    held_ms: u64,
    /// What's on now; null without a guide.
    now: Option<LiveProgramBrief>,
    /// Its feed failed and the next is being tried: the picture may stop
    /// a moment.
    failing_over: bool,
    /// The provider sends now.
    connected: bool,
}

fn state_view(state: SessionState, now: Option<Now>) -> LiveSessionState {
    LiveSessionState {
        session: state.session,
        channel: LiveChannelBrief::of(&state.channel),
        delivery: DeliveryName::of(state.delivery),
        state: match state.state {
            PlayState::Playing => LivePlayState::Playing,
            PlayState::Paused => LivePlayState::Paused,
            PlayState::Buffering | PlayState::Stopped => LivePlayState::Buffering,
        },
        behind_ms: state.behind_ms,
        held_ms: state.bounds.held_ms,
        now: now.map(LiveProgramBrief::of),
        failing_over: state.failing_over,
        connected: state.connected,
    }
}

/// A session started.
#[derive(Serialize, ToSchema)]
pub(crate) struct Watching {
    session: Uuid,
    delivery: DeliveryName,
    /// The stream's address, as `delivery` says: its key is its access, so
    /// a player plays it without the sign-in.
    stream: String,
    /// The HLS address, the fallback of a raw stream where there's a
    /// transcoder; null otherwise.
    hls: Option<String>,
    state: LiveSessionState,
}

/// What holds a connection, as `no_connection_free` says it.
#[derive(Serialize, ToSchema)]
pub(crate) struct BusyConnection {
    /// What `take_over` names.
    connection: Uuid,
    provider: String,
    /// Null where the caller's profile doesn't see the channel, and isn't
    /// an administrator's.
    channel: Option<LiveChannelBrief>,
    /// A recording holds it: it's never taken over.
    recording: bool,
    /// Its viewers: names to administrators and to whoever it is; for
    /// others, how many.
    viewers: Vec<BusyViewerView>,
    people: u32,
    /// The caller watches it.
    yours: bool,
    can_take_over: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct BusyViewerView {
    /// Null where the caller may not see who.
    name: Option<String>,
    device: Option<String>,
    small: bool,
    /// The channel is still starting: nothing plays there yet.
    starting: bool,
}

/// What holds each connection, as `caller` may see it: a device by the name
/// it has now, as Activity calls it, and a channel only where they see it.
pub(crate) async fn busy_views(state: &AppState, busy: Vec<Busy>, caller: &Caller) -> Vec<BusyConnection> {
    let accounts = busy.iter().flat_map(|b| b.viewers.iter().map(|v| v.account)).collect();
    let names = Names::read(state, caller.account, accounts).await;
    let sight = sight(state, caller).await;
    let mut views = Vec::with_capacity(busy.len());
    for held in busy {
        let sees = match &sight {
            Some((live, seeing)) => live.names_channel(caller.admin, Some(seeing), held.channel.id).await,
            None => caller.admin,
        };
        views.push(busy_view(held, sees, caller, &names));
    }
    views
}

/// What the caller's profile sees of Live TV; none where that can't be read,
/// so that nothing is named to them.
async fn sight<'a>(state: &'a AppState, caller: &Caller) -> Option<(&'a live::Live, live::Seeing)> {
    let effective = crate::profile_limits::effective(state, caller).await.ok()?;
    Some((state.live.get()?, live::Seeing { profile: caller.profile, groups: effective.live.groups }))
}

fn busy_view(busy: Busy, sees: bool, caller: &Caller, names: &Names) -> BusyConnection {
    let yours = busy.viewers.iter().any(|v| v.account == caller.account);
    let people = busy.viewers.iter().map(|v| v.profile).collect::<std::collections::HashSet<_>>().len();
    let viewers = busy
        .viewers
        .into_iter()
        .map(|v| {
            let shown = caller.admin || v.account == caller.account;
            let device = names.of(Some(v.account), v.client.kind, v.client.account_device, v.client.device);
            BusyViewerView {
                name: shown.then_some(v.name),
                device: device.filter(|_| shown),
                small: v.small,
                starting: v.starting,
            }
        })
        .collect();
    BusyConnection {
        connection: busy.connection,
        provider: busy.provider,
        channel: sees.then(|| LiveChannelBrief::of(&busy.channel)),
        recording: busy.recording,
        viewers,
        people: u32::try_from(people).unwrap_or(u32::MAX),
        yours,
        can_take_over: busy.can_take_over,
    }
}

fn tuning(state: &AppState) -> Result<Tuning, Box<Response>> {
    state.tuning.get().cloned().ok_or_else(|| Box::new(unavailable()))
}

/// A channel the device can't play as it comes, with nothing to convert
/// it: what it can't play, where that's one track, named in the message,
/// and in `details` by FFmpeg's names.
fn no_transcoder(unplayed: Unplayed) -> ApiError {
    let message = match (unplayed.video, unplayed.audio) {
        (None, Some(audio)) => Text::new("liveTv.noTranscoderSound").with("codec", codec_display_name(audio)),
        (Some(video), None) => Text::new("liveTv.noTranscoderPicture").with("codec", codec_display_name(video)),
        _ => Text::new("liveTv.noTranscoder"),
    };
    let error = ApiError::new(ErrorCode::NotPlayable, message);
    if unplayed == Unplayed::default() {
        return error;
    }
    error.with_details(serde_json::json!({ "video": unplayed.video, "audio": unplayed.audio }))
}

pub(crate) async fn tune_error(state: &AppState, err: TuneError, caller: &Caller) -> Response {
    match err {
        TuneError::NotFound => ApiError::not_found().into_response(),
        // Marked, so a client tells it from the server having no Live TV, or stopping.
        TuneError::Offline => ApiError::new(ErrorCode::Unavailable, "liveTv.offline")
            .with_details(serde_json::json!({ "reason": "offline" }))
            .into_response(),
        TuneError::NoConnectionFree(busy) => {
            let busy = busy_views(state, busy, caller).await;
            ApiError::new(ErrorCode::NoConnectionFree, "liveTv.noConnectionFree")
                .with_details(serde_json::json!({ "connections": busy }))
                .into_response()
        }
        // As a play over the limit says it.
        TuneError::StreamsLimit(sessions) => ApiError::new(ErrorCode::LimitReached, "play.limit.streams")
            .with_details(serde_json::json!({ "limit": "streams", "sessions": sessions }))
            .into_response(),
        TuneError::NotYours => ApiError::new(ErrorCode::Forbidden, "liveTv.notYours").into_response(),
        TuneError::NoTranscoder(unplayed) => no_transcoder(unplayed).into_response(),
        // As a play's stream the transcoder can't make says it.
        TuneError::NotConverted(_) => ApiError::new(ErrorCode::Unavailable, "play.streamNotMade").into_response(),
        // As its session would have ended.
        TuneError::Ended(reason) => {
            let words = reason.words().unwrap_or_else(|| Text::new("liveTv.sessionEnded"));
            ApiError::new(ErrorCode::Gone, words).with_details(reason_details(&reason)).into_response()
        }
        TuneError::Live(err) => failed(err),
        TuneError::Io(err) => {
            tracing::error!("a channel's pause buffer can't be made: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}

/// What a session's end says: why, and who.
fn reason_details(reason: &EndReason) -> serde_json::Value {
    let mut details = serde_json::json!({ "reason": reason.as_str() });
    match reason {
        EndReason::TakenOver { by, channel, provider, limit, .. } => {
            details["by"] = by.clone().into();
            details["channel"] = channel.clone().into();
            details["provider"] = provider.clone().into();
            details["provider_limit"] = (*limit).into();
        }
        EndReason::Recording { channel } => details["channel"] = channel.clone().into(),
        EndReason::Stopped(note) => {
            // As a play session's stop says it.
            details["stopped_by"] = note.by.clone().into();
            details["message"] = note.message.clone().into();
        }
        _ => {}
    }
    details
}

fn gone(err: Gone) -> Response {
    match err {
        Gone::NotFound => ApiError::not_found().into_response(),
        Gone::Ended(reason) => {
            ApiError::new(ErrorCode::Gone, "liveTv.sessionEnded").with_details(reason_details(&reason)).into_response()
        }
    }
}

fn stream_address(key: &str, delivery: Delivery) -> String {
    match delivery {
        Delivery::Ts => format!("/api/v1/live/streams/{key}/stream.ts"),
        Delivery::Hls => format!("/api/v1/live/streams/{key}/index.m3u8"),
    }
}

/// Watches a channel: joins its tuner, or starts one on the best feed with
/// a connection free (live.md#tuning). What the device played ends once
/// it plays. With
/// none free, `no_connection_free` says what holds each, and whether the
/// caller may take one over (`take_over`).
#[utoipa::path(
    post, path = "/live/channels/{id}/watch", operation_id = "watch_live_channel", tag = "live",
    params(("id" = Uuid, Path, description = "The channel's id")),
    request_body = WatchBody,
    responses(
        (status = 201, description = "Watching", body = Watching),
        (status = 400, description = "The body isn't a watch", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV, or can't take that connection over", body = ApiError),
        (status = 404, description = "No such channel the profile sees", body = ApiError),
        (status = 409, description = "No connection free: `details.connections` says what holds each", body = ApiError),
        (status = 410, description = "It didn't start: the device asked for another channel since, or its connection went to another channel meanwhile (`details.reason`: `replaced`, `taken_over`, `recording`)", body = ApiError),
        (status = 422, description = "The device plays no raw stream and there's no transcoder", body = ApiError),
        (status = 429, description = "The profile plays as many streams as its limit lets it, its channels and plays together (`limit_reached`, `details.limit`: `streams`)", body = ApiError),
        (status = 503, description = "The server has no Live TV, the channel is offline (`details.reason`: `offline`), or the transcoder can't make its HLS", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn watch(
    State(state): State<AppState>,
    headers: HeaderMap,
    address: PeerAddress,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<WatchBody>, JsonRejection>,
) -> Response {
    let Some((caller, sign_in)) = state.auth.signed_in(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let tuning = take!(tuning(&state));
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else { return ApiError::new(ErrorCode::BadRequest, "liveTv.notABody").into_response() };
    match live.sees_channel(&seeing, id).await {
        Ok(true) => {}
        Ok(false) => return ApiError::not_found().into_response(),
        Err(err) => return failed(err),
    }
    let name = match state.accounts.household_profile(caller.profile).await {
        Ok(Some(profile)) => profile.name,
        Ok(None) => return ApiError::unauthorized().into_response(),
        Err(err) => return crate::auth::error(err),
    };
    // Its channels and plays count together against its streams, but the
    // film on the device, which this ends.
    let effective = take!(crate::profile_limits::effective(&state, &caller).await);
    let streams = effective.playing.streams_at_once();
    if let Err(err) = tuning.fits(caller.profile, body.device, streams) {
        return tune_error(&state, err, &caller).await;
    }
    let named = crate::history::chosen_name(&state, caller.account, body.device).await;
    let who = playback::Who { profile: caller.profile, device: body.device };
    crate::history::describe_browser(&state, &headers, who, named.clone()).await;
    // A feed no bigger than its network carries, away from home.
    let mut plays = body.profile.live_plays();
    plays.max_kbps = state
        .playback
        .get()
        .zip(address.ip)
        .and_then(|(playback, at)| playback.network_carries(caller.profile, body.device, at, address.path_home));
    let request = Watch {
        viewer: Viewer { account: caller.account, profile: caller.profile, admin: caller.admin, name },
        channel: id,
        device: body.device,
        client: playback::Client {
            path_home: address.path_home,
            device: named.unwrap_or_default(),
            account_device: Some(body.device),
            user_agent: headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).map(str::to_owned),
            sign_in,
            ..playback::Client::default()
        },
        address: address.ip,
        small: body.small,
        plays,
        take_over: body.take_over,
        replaces: None,
        streams: Some(streams),
        uncounted: Vec::new(),
        asked: None,
    };
    let watching = match tuning.watch(request).await {
        Ok(watching) => watching,
        Err(err) => return tune_error(&state, err, &caller).await,
    };
    // One thing plays on a device: its film ends once the channel plays, so
    // a channel that fails to start leaves the film playing (as a change of
    // channel leaves the one before, live.md#tuning). A channel through the
    // transcoder ended it already, before its HLS took the film's slot.
    if let Some(playback) = state.playback.get() {
        playback.end_device(caller.profile, body.device).await;
    }
    let session = match tuning.state_of(caller.profile, watching.session) {
        Ok(session) => session,
        Err(err) => return gone(err),
    };
    let now = tuning.now_on(id).await;
    let answer = Watching {
        session: watching.session,
        delivery: DeliveryName::of(watching.delivery),
        stream: stream_address(&watching.key, watching.delivery),
        hls: watching.hls.then(|| stream_address(&watching.key, Delivery::Hls)),
        state: state_view(session, now),
    };
    (StatusCode::CREATED, Json(answer)).into_response()
}

/// A live session's state: behind live, the buffer, what's on, a
/// failover.
#[utoipa::path(
    get, path = "/live/sessions/{id}", operation_id = "get_live_session", tag = "live",
    params(("id" = Uuid, Path, description = "The session")),
    responses(
        (status = 200, description = "Its state", body = LiveSessionState),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "No such session of the profile's", body = ApiError),
        (status = 410, description = "It ended: `details.reason` says why", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (_, seeing) = take!(seeing(&state, &headers).await);
    let tuning = take!(tuning(&state));
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match tuning.state_of(seeing.profile, id) {
        Ok(session) => {
            let now = tuning.now_on(session.channel.id).await;
            Json(state_view(session, now)).into_response()
        }
        Err(err) => gone(err),
    }
}

/// A live player's report.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LiveReportBody {
    state: LivePlayState,
    /// How far behind live it plays, in milliseconds: what it paused or
    /// went back. An HLS player says it; a raw stream's is known.
    behind_ms: Option<u64>,
    /// It plays in the small player now, or no longer does: "No
    /// connection free" says so to whoever it's in the way of. Left out,
    /// it stays as it was.
    small: Option<bool>,
}

/// A live player's report: the session is seen, so it lives while its
/// player plays from what it already has. Answers its state.
#[utoipa::path(
    post, path = "/live/sessions/{id}/report", operation_id = "report_live_session", tag = "live",
    params(("id" = Uuid, Path, description = "The session")),
    request_body = LiveReportBody,
    responses(
        (status = 200, description = "Its state", body = LiveSessionState),
        (status = 400, description = "The body isn't a report", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "No such session of the profile's", body = ApiError),
        (status = 410, description = "It ended: `details.reason` says why", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn report(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<LiveReportBody>, JsonRejection>,
) -> Response {
    let (live, seeing) = take!(seeing(&state, &headers).await);
    let tuning = take!(tuning(&state));
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else { return ApiError::new(ErrorCode::BadRequest, "play.notAReport").into_response() };
    // The profile's groups as they are now: a channel no longer its ends.
    if let Ok(session) = tuning.state_of(seeing.profile, id)
        && let Ok(false) = live.sees_channel(&seeing, session.channel.id).await
    {
        tuning.end_not_allowed(seeing.profile, |c| c.id != session.channel.id);
    }
    let report = Report {
        state: match body.state {
            LivePlayState::Playing => PlayState::Playing,
            LivePlayState::Paused => PlayState::Paused,
            LivePlayState::Buffering => PlayState::Buffering,
        },
        behind_ms: body.behind_ms,
        small: body.small,
    };
    if let Some(ip) = address.ip {
        tuning.seen_from(seeing.profile, id, ip, address.path_home);
    }
    match tuning.report(seeing.profile, id, report) {
        Ok(session) => {
            let now = tuning.now_on(session.channel.id).await;
            Json(state_view(session, now)).into_response()
        }
        Err(err) => gone(err),
    }
}

/// Whether a session's player gets a smaller picture.
#[derive(Serialize, ToSchema)]
pub(crate) struct Smaller {
    /// Its HLS, read again, has at most 1080 lines from now, apart from
    /// what others watching read; false where there's nothing smaller to
    /// give.
    smaller: bool,
}

/// The session's player can't show the channel's picture as big as the
/// transcoder makes it (a browser that can't decode 4K H.264): its HLS,
/// read again, has at most 1080 lines (fewer where its screen or network
/// fits fewer), from a smaller channel the sessions of that size share,
/// while others watching keep theirs; asked again, `smaller` is true
/// still. It's false where the picture it reads isn't known to be taller.
#[utoipa::path(
    post, path = "/live/sessions/{id}/smaller", operation_id = "make_live_session_smaller", tag = "live",
    params(("id" = Uuid, Path, description = "The session")),
    responses(
        (status = 200, description = "Whether it gets a smaller picture", body = Smaller),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "No such session of the profile's", body = ApiError),
        (status = 410, description = "It ended: `details.reason` says why", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn smaller(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (_, seeing) = take!(seeing(&state, &headers).await);
    let tuning = take!(tuning(&state));
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match tuning.smaller(seeing.profile, id).await {
        Ok(smaller) => Json(Smaller { smaller }).into_response(),
        Err(err) => gone(err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct StopQuery {
    /// The viewer stopped it (closed the player, pressed stop): its
    /// connection is let go at once when no one else watches. Left out,
    /// the tuner lingers 20 seconds, for a page reloading.
    on_purpose: Option<bool>,
}

/// Stops a live session.
#[utoipa::path(
    delete, path = "/live/sessions/{id}", operation_id = "stop_live_session", tag = "live",
    params(("id" = Uuid, Path, description = "The session"), StopQuery),
    responses(
        (status = 204, description = "Stopped"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "No such session of the profile's", body = ApiError),
        (status = 410, description = "It had ended: `details.reason` says why", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn stop(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<StopQuery>, QueryRejection>,
) -> Response {
    let Some(caller) = state.auth.viewer(&headers).await else { return ApiError::unauthorized().into_response() };
    let tuning = take!(tuning(&state));
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let on_purpose = query.ok().and_then(|q| q.0.on_purpose).unwrap_or(false);
    // Stopping needs no access: a profile whose Live TV was turned off
    // still lets its connection go.
    match tuning.leave(caller.profile, id, on_purpose) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => gone(err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct StreamQuery {
    /// For `stream.ts`: from this far behind live, in milliseconds, at the
    /// keyframe before it (rewinding, or playing on after a pause). Left
    /// out, from the buffer's last keyframe: live.
    behind_ms: Option<u64>,
}

/// A live session's stream: `stream.ts`, the raw MPEG-TS from the buffer,
/// read for as long as the player stays, or until its session ends; or
/// `index.m3u8` and its segments, the transcoder's HLS. The key in the
/// address is its access. Reading it keeps the session.
#[utoipa::path(
    get, path = "/live/streams/{key}/{file}", operation_id = "get_live_stream", tag = "live",
    params(
        ("key" = String, Path, description = "The session's stream key"),
        ("file" = String, Path, description = "`stream.ts`, `index.m3u8`, or a segment it names"),
        StreamQuery,
    ),
    responses(
        (status = 200, description = "The stream, playlist or segment", content_type = "video/mp2t"),
        (status = 404, description = "No such stream", body = ApiError),
        (status = 410, description = "Its session ended: `details.reason` says why", body = ApiError),
        (status = 503, description = "The server has no Live TV, or the transcoder can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("key"))),
)]
pub(crate) async fn stream(
    State(state): State<AppState>,
    method: Method,
    path: Result<Path<(String, String)>, PathRejection>,
    query: Result<Query<StreamQuery>, QueryRejection>,
) -> Response {
    let mut response = match path {
        Ok(Path((key, file))) => serve(&state, &method, &key, &file, query.ok().and_then(|q| q.0.behind_ms)).await,
        Err(_) => ApiError::not_found().into_response(),
    };
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A name the transcoder's live channel gives its files: letters, digits,
/// `-`, `_` and one `.`, never a path.
pub fn is_file_name(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 64
        && file.matches('.').count() == 1
        && !file.starts_with('.')
        && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

async fn serve(state: &AppState, method: &Method, key: &str, file: &str, behind_ms: Option<u64>) -> Response {
    let Ok(tuning) = tuning(state) else { return unavailable() };
    // A stream key is 64 hex digits.
    if key.len() != 64 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return ApiError::not_found().into_response();
    }
    if matches!(file, "stream.ts" | "index.m3u8") && tuning.group_stream(key) {
        return ApiError::not_found().into_response();
    }
    if file == "stream.ts" {
        // A HEAD reads nothing: it's no reader.
        if method == Method::HEAD {
            return match tuning.check(key) {
                Ok(()) => ([(header::CONTENT_TYPE, "video/mp2t")], Body::empty()).into_response(),
                Err(err) => gone(err),
            };
        }
        let stream = match tuning.stream(key, behind_ms) {
            Ok(stream) => stream,
            Err(err) => return gone(err),
        };
        return ([(header::CONTENT_TYPE, "video/mp2t")], Body::from_stream(stream.into_stream())).into_response();
    }
    if !is_file_name(file) {
        return ApiError::not_found().into_response();
    }
    if file.starts_with('g') && file.ends_with(".m3u8") {
        let Some(text) = tuning.group_playlist(key, file, method == Method::HEAD) else {
            return ApiError::not_found().into_response();
        };
        if method != Method::HEAD {
            tuning.seen(key);
        }
        return ([(header::CONTENT_TYPE, "application/vnd.apple.mpegurl"), (header::CACHE_CONTROL, "no-store")], text)
            .into_response();
    }
    let (transcoder, id) = match tuning.hls(key).await {
        Ok(found) => found,
        Err(err) => return gone(err),
    };
    match transcoder.live_file(&id, file).await {
        Ok(answer) => {
            // Read: the session is seen. A failed read isn't, so a player
            // polling a channel that's gone doesn't keep it.
            tuning.seen(key);
            let content_type = answer
                .headers()
                .get(header::CONTENT_TYPE)
                .cloned()
                .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
            let body = if method == Method::HEAD { Body::empty() } else { Body::from_stream(answer.bytes_stream()) };
            ([(header::CONTENT_TYPE, content_type)], body).into_response()
        }
        Err(playback::TranscoderError::Refused { status: 404, .. }) => ApiError::not_found().into_response(),
        Err(err) => {
            tracing::warn!("the transcoder's live channel can't be read: {err}");
            ApiError::new(ErrorCode::Unavailable, "play.streamNotMade").into_response()
        }
    }
}

/// Tells each profile its live sessions that ended other than by its own
/// player: taken over, stopped for a recording, offline, or no longer
/// allowed. Until `endings` ends.
pub(crate) async fn send_endings(mut endings: tokio::sync::broadcast::Receiver<Ending>, hub: Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let ending = match endings.recv().await {
            Ok(ending) => ending,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        // Its own player knows; Activity's stop is told as a play's is.
        if matches!(ending.reason, EndReason::Left | EndReason::Gone | EndReason::Replaced | EndReason::Stopped(_)) {
            continue;
        }
        let mut data = serde_json::Map::new();
        data.insert("session".into(), ending.session.to_string().into());
        if let serde_json::Value::Object(details) = reason_details(&ending.reason) {
            data.extend(details);
        }
        hub.publish(Event::new(EventType::LiveSessionEnded, Audience::Profile(ending.profile), data));
    }
}
