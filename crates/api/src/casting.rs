//! Casting to the network's Google Cast and AirPlay devices
//! ([casting.md](../../../specs/casting.md)): the devices to cast to, a
//! cast, AirPlay pairing, the casts playing and their commands, and an
//! AirPlay cast's subtitled playlists.
//!
//! Who may cast: the profiles of the household's accounts, the owner's and
//! those marked home (casting.md#who-may-cast). Any other account sees no
//! devices and casts to none.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use cast::{CastError, Caster, Casting};
use playback::SubtitlesAsked;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::live_watch::LiveChannelBrief;
use crate::settings::present;
use crate::{AppState, Viewer};

/// Whether devices can be cast to, and why not.
#[derive(Serialize, ToSchema)]
pub(crate) struct NetworkStatus {
    /// Casting is turned on (Settings → Network).
    casting: bool,
    /// The server listens on an address devices may reach: not while it
    /// listens only on its own computer.
    reachable: bool,
    /// The server runs on a container's bridge network, which discovery
    /// doesn't cross: use the host network. Not so when the container has
    /// an address of its own on the home network.
    docker_bridge: bool,
}

impl From<cast::Status> for NetworkStatus {
    fn from(status: cast::Status) -> Self {
        Self { casting: status.casting, reachable: status.reachable, docker_bridge: status.docker_bridge }
    }
}

/// A device to cast to.
#[derive(Serialize, ToSchema)]
pub(crate) struct CastDevice {
    /// Its id: its protocol, a colon, and the id it announces.
    id: String,
    /// The name its owner gave it.
    name: String,
    /// `cast` or `airplay`.
    protocol: &'static str,
    model: Option<String>,
    /// An AirPlay device the server may play on without a PIN: paired, or
    /// open to everyone on the network. False until it's known; null for
    /// a Google Cast device.
    paired: Option<bool>,
    /// The digits of the PIN an AirPlay device shows, where known.
    pin_digits: Option<u8>,
    /// Added by address by an administrator.
    added: bool,
}

impl From<cast::Device> for CastDevice {
    fn from(device: cast::Device) -> Self {
        Self {
            id: device.found.key(),
            name: device.found.name,
            protocol: device.found.protocol.word(),
            model: device.found.model,
            paired: device.paired,
            pin_digits: device.pin_digits,
            added: device.added,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct CastDevices {
    status: NetworkStatus,
    devices: Vec<CastDevice>,
}

/// What to cast, and where.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CastBody {
    /// A UUID of the caller's making that names this cast, to give it up by
    /// (`DELETE /cast/{id}`).
    id: Option<Uuid>,
    /// The device's id, as the device list gives it, or its id as a target
    /// of the device menu.
    device: String,
    /// A movie, episode or home video.
    work: Uuid,
    /// Where it starts, in milliseconds; left out, the resume point.
    start_ms: Option<i64>,
    /// The copy chosen on the work's page; left out, the server chooses.
    copy: Option<Uuid>,
    /// The audio track, by stream index; left out, the profile's choice.
    audio: Option<i64>,
    /// The subtitle track, by stream index, or null for none; left out,
    /// the profile's choice.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    subtitles: Option<Option<i64>>,
    /// The playback session whose queue goes with the cast: what plays
    /// here moving to the device (playback.md#the-queue). The profile's own
    /// only. Where a limit has no room for both, it ends for the cast to
    /// start.
    queue_from: Option<Uuid>,
}

/// A cast that plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct CastStarted {
    /// Its playback session.
    session: Uuid,
    device: String,
    /// `direct`, `remux`, `audio` or `transcode`.
    method: &'static str,
    /// An AirPlay device plays without the subtitles asked for: no stream
    /// naming them could start.
    subtitles_left_out: bool,
}

/// A PIN typed.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PairingBody {
    /// The PIN the device shows (an Apple TV's has 4 digits), or the
    /// password set in a TV's settings.
    pin: String,
}

/// The casting service, and who casts: a profile of a home account.
async fn caster(state: &AppState, headers: &HeaderMap) -> Result<(Casting, Viewer), Box<Response>> {
    let Some(viewer) = state.auth.viewer(headers).await else {
        return Err(Box::new(ApiError::unauthorized().into_response()));
    };
    let Some(casting) = state.casting.get().cloned() else {
        return Err(Box::new(unavailable()));
    };
    match state.accounts.is_home(viewer.account).await {
        Ok(true) => Ok((casting, viewer)),
        Ok(false) => Err(Box::new(ApiError::new(ErrorCode::Forbidden, "casting.forHousehold").into_response())),
        Err(err) => {
            tracing::error!("an account couldn't be read: {err}");
            Err(Box::new(ApiError::new(ErrorCode::Internal, "casting.accountUnreadable").into_response()))
        }
    }
}

pub(crate) fn unavailable() -> Response {
    ApiError::new(ErrorCode::Unavailable, "casting.unavailable").into_response()
}

pub fn cast_error(err: CastError) -> Response {
    match err {
        CastError::NotFound => ApiError::new(ErrorCode::NotFound, "casting.notHere").into_response(),
        CastError::NotCastable => ApiError::new(ErrorCode::NotCastable, "casting.notCastable").into_response(),
        CastError::KeepsVolume => ApiError::new(ErrorCode::NotCastable, "casting.keepsVolume").into_response(),
        CastError::PairingNeeded { device } => ApiError::new(ErrorCode::PairingNeeded, "casting.pairingNeeded")
            .with_details(serde_json::json!({ "device": { "name": device } }))
            .into_response(),
        CastError::Unreachable => ApiError::new(ErrorCode::CastUnreachable, "casting.unreachable").into_response(),
        CastError::Superseded => ApiError::new(ErrorCode::CastFailed, "casting.didntPlay").into_response(),
        // Not a failure: its caster's Stop, from any of their remotes.
        CastError::Stopped => ApiError::new(ErrorCode::CastFailed, "casting.didntPlay")
            .with_details(serde_json::json!({ "reason": "stopped" }))
            .into_response(),
        CastError::Failed(why) => {
            tracing::info!("a cast didn't play: {}", i18n::Text::new(why));
            ApiError::new(ErrorCode::CastFailed, "casting.didntPlay").into_response()
        }
        CastError::WrongPin => ApiError::new(ErrorCode::WrongPin, "casting.wrongPin").into_response(),
        CastError::TooMany(wait) => {
            let mut response = ApiError::new(ErrorCode::TooManyRequests, "casting.tooManyTries").into_response();
            let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds.max(1)));
            response
        }
        CastError::Invalid(why) => crate::libraries::invalid("address", i18n::Text::new(why)),
        CastError::Store(err) => {
            tracing::error!("casting's settings can't be read or written: {err}");
            ApiError::new(ErrorCode::Internal, "casting.unreadable").into_response()
        }
    }
}

fn device_path(path: Result<Path<String>, PathRejection>) -> Option<String> {
    path.ok().map(|Path(id)| id).filter(|id| id.len() <= 200)
}

/// The devices to cast to, and whether casting works: the server looks
/// again when its last look is over 30 seconds old. None while casting is
/// off or no device can reach the server.
#[utoipa::path(
    get,
    path = "/cast/devices",
    operation_id = "list_cast_devices",
    tag = "cast",
    responses(
        (status = 200, description = "The devices", body = CastDevices),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn devices(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (casting, _) = take!(caster(&state, &headers).await);
    let status = match casting.status().await {
        Ok(status) => status,
        Err(err) => return cast_error(err),
    };
    match casting.devices().await {
        Ok(devices) => {
            Json(CastDevices { status: status.into(), devices: devices.into_iter().map(CastDevice::from).collect() })
                .into_response()
        }
        Err(err) => cast_error(err),
    }
}

/// Casts a work to a device, as the caller's profile: playback's decision
/// with the device's profile, from the resume point unless told. Answers
/// once the device plays, within 3 minutes; a cast before on the device
/// ends then.
#[utoipa::path(
    post,
    path = "/cast",
    operation_id = "cast",
    tag = "cast",
    request_body = CastBody,
    responses(
        (status = 200, description = "It plays", body = CastStarted),
        (status = 400, description = "The body isn't a cast", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account", body = ApiError),
        (status = 404, description = "No such device or work", body = ApiError),
        (status = 409, description = "`pairing_needed`: the AirPlay device wants a PIN; `details.device` names it", body = ApiError),
        (status = 422, description = "`not_castable`: the device doesn't play it", body = ApiError),
        (status = 429, description = "Too many casts to the device", body = ApiError),
        (status = 503, description = "`cast_unreachable`: the server listens on no address the device can reach; `cast_failed`: it didn't play (`details.reason`: `stopped`, when its caster stopped it)", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn cast(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<CastBody>, JsonRejection>,
) -> Response {
    let (casting, viewer) = take!(caster(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "casting.notACast").into_response();
    };
    let request = cast::Cast {
        id: body.id,
        device: casting.device_key(&body.device),
        work: body.work,
        start_ms: body.start_ms.map(|ms| ms.max(0)),
        copy: body.copy,
        audio: body.audio,
        subtitles: match body.subtitles {
            None => SubtitlesAsked::Unasked,
            Some(None) => SubtitlesAsked::Off,
            Some(Some(track)) => SubtitlesAsked::Track(track),
        },
        queue_from: body.queue_from,
        from: None,
        then: None,
    };
    let caster = Caster { account: viewer.account, profile: viewer.profile };
    match casting.cast(caster, request).await {
        Ok(started) => Json(CastStarted {
            session: started.session,
            device: started.device.key(),
            method: started.method.as_str(),
            subtitles_left_out: started.subtitles_left_out,
        })
        .into_response(),
        // Why, for whoever chose the device: a remote's Play says it too.
        Err(err @ (CastError::Failed(_) | CastError::Superseded)) => {
            let said = cast::said(&err);
            tracing::info!("a cast failed: {said}");
            ApiError::new(ErrorCode::CastFailed, said).into_response()
        }
        Err(err) => cast_error(err),
    }
}

/// Gives up the cast of the caller's profile that it named `id`, a title's or
/// a channel's, and nothing else on the device: stopped if it plays, given up
/// if it's starting (a channel with the profile's it was to replace there).
/// One not heard of yet never starts, as this may get here first: it answers
/// `cast_failed`, with `details.reason` `stopped`.
#[utoipa::path(
    delete,
    path = "/cast/{id}",
    operation_id = "give_up_cast",
    tag = "cast",
    params(("id" = Uuid, Path, description = "The `id` it was, or is to be, cast with")),
    responses(
        (status = 204, description = "It doesn't play, and won't"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account", body = ApiError),
        (status = 404, description = "The id isn't a UUID", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn give_up(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (casting, viewer) = take!(caster(&state, &headers).await);
    let Ok(Path(id)) = path else { return ApiError::not_found().into_response() };
    casting.give_up_cast(viewer.profile, id);
    StatusCode::NO_CONTENT.into_response()
}

/// Has an AirPlay device show a PIN, to pair with: at most every 3
/// seconds.
#[utoipa::path(
    post,
    path = "/cast/devices/{id}/pin",
    operation_id = "show_cast_pin",
    tag = "cast",
    params(("id" = String, Path, description = "The device's id, or its id as a target of the device menu")),
    responses(
        (status = 204, description = "It shows one"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account", body = ApiError),
        (status = 404, description = "No such AirPlay device", body = ApiError),
        (status = 429, description = "Asked less than 3 seconds ago", body = ApiError),
        (status = 503, description = "`cast_failed`: it didn't show one", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn show_pin(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    let (casting, _) = take!(caster(&state, &headers).await);
    let Some(id) = device_path(path).map(|id| casting.device_key(&id)) else {
        return ApiError::not_found().into_response();
    };
    match casting.ask_for_pin(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => cast_error(err),
    }
}

/// Pairs with an AirPlay device, with the PIN it shows: the pairing is the
/// server's, for every cast, until forgotten. In 15 minutes, 5 wrong PINs
/// for the device at most, and 20 of the account's.
#[utoipa::path(
    post,
    path = "/cast/devices/{id}/pairing",
    operation_id = "pair_cast_device",
    tag = "cast",
    params(("id" = String, Path, description = "The device's id, or its id as a target of the device menu")),
    request_body = PairingBody,
    responses(
        (status = 204, description = "Paired"),
        (status = 400, description = "The body isn't a PIN", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account", body = ApiError),
        (status = 404, description = "No such AirPlay device", body = ApiError),
        (status = 422, description = "`wrong_pin`, or `invalid`: not a PIN", body = ApiError),
        (status = 429, description = "Too many wrong PINs", body = ApiError),
        (status = 503, description = "`cast_failed`: pairing didn't finish", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn pair(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<Json<PairingBody>, JsonRejection>,
) -> Response {
    let (casting, viewer) = take!(caster(&state, &headers).await);
    let Some(id) = device_path(path).map(|id| casting.device_key(&id)) else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "casting.notAPin").into_response();
    };
    match casting.pair(viewer.account, &id, &body.pin).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(CastError::Invalid(why)) => crate::libraries::invalid("pin", i18n::Text::new(why)),
        Err(err) => cast_error(err),
    }
}

/// An AirPlay cast's playlists (casting.md#subtitles): `subtitled.m3u8`,
/// the stream's playlist naming its text subtitles, and `subtitles.m3u8`,
/// theirs. Keyed by the cast's stream key, as its stream is; they answer
/// only while the cast starts or plays.
#[utoipa::path(
    get,
    path = "/cast/streams/{key}/{file}",
    operation_id = "get_cast_stream",
    tag = "cast",
    params(
        ("key" = String, Path, description = "The cast's stream key"),
        ("file" = String, Path, description = "`subtitled.m3u8` or `subtitles.m3u8`"),
    ),
    responses(
        (status = 200, description = "The playlist", content_type = "application/vnd.apple.mpegurl", body = String),
        (status = 404, description = "No such cast or file", body = ApiError),
    ),
    extensions(("x-access" = json!("key"))),
)]
pub(crate) async fn stream(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
) -> Response {
    let Ok(Path((key, file))) = path else { return ApiError::not_found().into_response() };
    let Some(casting) = state.casting.get() else { return ApiError::not_found().into_response() };
    if key.len() > 128 {
        return ApiError::not_found().into_response();
    }
    match casting.subtitled(&key, &file).await {
        Some(playlist) => {
            let mut response = playlist.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.apple.mpegurl"));
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
            response
        }
        None => ApiError::not_found().into_response(),
    }
}

/// The devices a channel moves from at most: a remote names those it was on
/// and hasn't left.
const MOVES_FROM_AT_MOST: usize = 16;

/// A Live TV channel to cast, and where (casting.md#live-tv).
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CastChannelBody {
    /// A UUID of the caller's making that names this cast, to give it up by
    /// (`DELETE /cast/{id}`).
    id: Option<Uuid>,
    /// The device's id, as the device list gives it, or its id as a target
    /// of the device menu.
    device: String,
    /// The channel.
    channel: Uuid,
    /// A connection to take over, from `no_connection_free`'s details:
    /// taking it over and casting again in one step.
    take_over: Option<Uuid>,
    /// The caller's own live session the cast takes the place of: the
    /// channel moving from this browser to the device, joining its tuner.
    replaces: Option<Uuid>,
    /// The devices the channel moves from, by their ids or their ids as
    /// targets of the device menu: once this one plays it, the channel the
    /// caller's profile had cast there stops, or is given up while it
    /// starts. At most 16.
    #[serde(default)]
    moves_from: Vec<String>,
}

/// Channel up or down on a device.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChannelStepBody {
    /// A UUID of the caller's making that names this cast, to give it up by
    /// (`DELETE /cast/{id}`).
    id: Option<Uuid>,
    /// The device's id, or its id as a target of the device menu.
    device: String,
    /// `next` (channel up) or `previous` (channel down): the profile's
    /// channel order, round at the ends.
    direction: StepDirection,
    /// The channel to count from, in place of the one playing there: one that
    /// was off air, so that the next is the one after it. The device need play
    /// nothing. One the profile no longer sees counts as the one playing.
    from: Option<Uuid>,
    /// A connection to take over, from `no_connection_free`'s details.
    take_over: Option<Uuid>,
}

#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepDirection {
    Next,
    Previous,
}

/// A channel cast that plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct ChannelCastStarted {
    /// Its live session: the caller's, in Activity and in Live TV's rules.
    session: Uuid,
    /// The device's id as a target of the device menu.
    device: Uuid,
    channel: LiveChannelBrief,
}

/// Who casts a channel: a home account's profile that watches Live TV, by
/// its name.
async fn channel_caster(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Casting, Viewer, cast::ChannelCaster), Box<Response>> {
    let (casting, viewer) = caster(state, headers).await?;
    let effective = crate::profile_limits::effective(state, &viewer).await?;
    if !effective.live.watch {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "liveTv.notAllowed").into_response()));
    }
    if state.tuning.get().is_none() {
        return Err(Box::new(crate::live_tv::unavailable()));
    }
    let name = match state.accounts.household_profile(viewer.profile).await {
        Ok(Some(profile)) => profile.name,
        Ok(None) => return Err(Box::new(ApiError::unauthorized().into_response())),
        Err(err) => return Err(Box::new(crate::auth::error(err))),
    };
    let who = cast::ChannelCaster {
        caster: Caster { account: viewer.account, profile: viewer.profile },
        admin: viewer.admin,
        name,
    };
    Ok((casting, viewer, who))
}

async fn channel_error(state: &AppState, err: cast::ChannelError, viewer: &Viewer) -> Response {
    match err {
        cast::ChannelError::Cast(err) => cast_error(err),
        cast::ChannelError::NotAllowed => ApiError::new(ErrorCode::Forbidden, "liveTv.notAllowed").into_response(),
        cast::ChannelError::NoConnectionFree { channel, busy } => {
            let busy = crate::live_watch::busy_views(state, busy, viewer).await;
            ApiError::new(ErrorCode::NoConnectionFree, "liveTv.noConnectionFree")
                .with_details(serde_json::json!({
                    "connections": busy,
                    "channel": LiveChannelBrief::from(channel),
                }))
                .into_response()
        }
        cast::ChannelError::DidntPlay { channel, why } => didnt_play(channel, why),
        cast::ChannelError::OffAir { channel, stopped } => off_air(channel, stopped),
        cast::ChannelError::NotMade { channel } => not_made(channel),
        cast::ChannelError::Tune(err) => crate::live_watch::tune_error(state, err, viewer).await,
    }
}

/// The device didn't play the channel, which is named, as a step came to it.
pub fn didnt_play(channel: cast::OnChannel, why: &'static str) -> Response {
    tracing::info!("a channel cast didn't play: {}", i18n::Text::new(why));
    ApiError::new(ErrorCode::CastFailed, "casting.didntPlay")
        .with_details(serde_json::json!({ "channel": LiveChannelBrief::from(channel) }))
        .into_response()
}

/// The transcoder can't make the channel's stream: as watching it says, with
/// the channel a step came to.
pub fn not_made(channel: cast::OnChannel) -> Response {
    ApiError::new(ErrorCode::Unavailable, "play.streamNotMade")
        .with_details(serde_json::json!({ "channel": LiveChannelBrief::from(channel) }))
        .into_response()
}

/// The channel is off air: as watching it says, with the channel a step came
/// to, and whether the device's own stopped to make way for it.
pub fn off_air(channel: cast::OnChannel, stopped: bool) -> Response {
    ApiError::new(ErrorCode::Unavailable, "liveTv.offline")
        .with_details(serde_json::json!({
            "reason": "offline",
            "channel": LiveChannelBrief::from(channel),
            "stopped": stopped,
        }))
        .into_response()
}

fn channel_started(started: cast::ChannelStarted) -> Response {
    Json(ChannelCastStarted {
        session: started.session,
        device: cast::target_id(&started.device.key()),
        channel: started.channel.into(),
    })
    .into_response()
}

/// Casts a Live TV channel to a device, as the caller's profile
/// (casting.md#live-tv): a viewer of theirs, by Live TV's rules and their
/// limits, joining the channel's tuner or taking a free connection, never
/// taking one over unless `take_over` names it. The device plays it from
/// live as H.264 and AAC, converted where the feed isn't. Answers once it
/// plays; what played on the device before ends then.
#[utoipa::path(
    post,
    path = "/cast/channel",
    operation_id = "cast_channel",
    tag = "cast",
    request_body = CastChannelBody,
    responses(
        (status = 200, description = "It plays", body = ChannelCastStarted),
        (status = 400, description = "The body isn't a channel to cast", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account, the profile doesn't watch Live TV, or the connection isn't theirs to take over", body = ApiError),
        (status = 404, description = "No such device, or channel the profile sees", body = ApiError),
        (status = 409, description = "`no_connection_free`: `details.connections` says what holds each, and `details.channel` what was asked for; or `pairing_needed`: `details.device` names the device", body = ApiError),
        (status = 410, description = "Its connection went to another channel as it started (`details.reason`: `taken_over`, `recording`)", body = ApiError),
        (status = 422, description = "There's no transcoder to send the channel", body = ApiError),
        (status = 429, description = "Too many casts to the device", body = ApiError),
        (status = 503, description = "`cast_unreachable`, `cast_failed` (`details.reason`: `stopped`, when its caster stopped it; `details.channel`, which the device didn't play), the channel is offline (`details.reason`: `offline`; `details.channel`, which; `details.stopped`, whether what the device played ended for it), or the transcoder can't make its HLS (`details.channel`)", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn cast_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<CastChannelBody>, JsonRejection>,
) -> Response {
    let (casting, viewer, who) = take!(channel_caster(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "casting.notAChannelCast").into_response();
    };
    if body.device.len() > 200 {
        return ApiError::not_found().into_response();
    }
    if body.moves_from.len() > MOVES_FROM_AT_MOST || body.moves_from.iter().any(|from| from.len() > 200) {
        return ApiError::new(ErrorCode::BadRequest, "casting.notAChannelCast").into_response();
    }
    let request = cast::ChannelCast {
        id: body.id,
        device: casting.device_key(&body.device),
        channel: body.channel,
        take_over: body.take_over,
        replaces: body.replaces,
        moves_from: body.moves_from.iter().map(|from| casting.device_key(from)).collect(),
    };
    match casting.cast_channel(who, request).await {
        Ok(started) => channel_started(started),
        Err(err) => channel_error(&state, err, &viewer).await,
    }
}

/// Channel up or down on a device the caller's profile cast a channel to:
/// the next or previous channel in its order, round at the ends, cast in
/// place of the one playing, whose viewer ends as the new one starts. With
/// no connection free for it, the device stays on its channel and
/// `no_connection_free` says what holds each.
#[utoipa::path(
    post,
    path = "/cast/channel/step",
    operation_id = "step_cast_channel",
    tag = "cast",
    request_body = ChannelStepBody,
    responses(
        (status = 200, description = "The next channel plays", body = ChannelCastStarted),
        (status = 400, description = "The body isn't a step", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the household's account, or the profile doesn't watch Live TV", body = ApiError),
        (status = 404, description = "No such device, or no channel the profile cast plays there to count from", body = ApiError),
        (status = 409, description = "`no_connection_free`: the device stays on its channel; or `pairing_needed`: `details.device` names the device", body = ApiError),
        (status = 410, description = "Its connection went to another channel as it started (`details.reason`: `taken_over`, `recording`)", body = ApiError),
        (status = 503, description = "`cast_failed` (`details.reason`: `stopped`, when its caster stopped it; `details.channel`, which the device didn't play), the channel is offline (`details.reason`: `offline`; `details.channel`, which; `details.stopped`, whether what the device played ended for it), or the transcoder can't make its HLS (`details.channel`)", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn step_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ChannelStepBody>, JsonRejection>,
) -> Response {
    let (casting, viewer, who) = take!(channel_caster(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "casting.notAChannelCast").into_response();
    };
    if body.device.len() > 200 {
        return ApiError::not_found().into_response();
    }
    let key = casting.device_key(&body.device);
    let forward = body.direction == StepDirection::Next;
    match casting.step_channel(who, &key, forward, body.from, body.take_over, body.id).await {
        Ok(started) => channel_started(started),
        Err(err) => channel_error(&state, err, &viewer).await,
    }
}

/// Tells each profile its channel casts that stopped other than by its own
/// doing, until `stopped` ends.
pub(crate) async fn send_stops(
    mut stopped: tokio::sync::broadcast::Receiver<cast::ChannelStopped>,
    hub: crate::events::Hub,
) {
    use crate::events::{Audience, Event, EventType};
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let stop = match stopped.recv().await {
            Ok(stop) => stop,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let mut data = serde_json::Map::new();
        data.insert("session".into(), stop.session.to_string().into());
        data.insert("device".into(), cast::target_id(&stop.device).to_string().into());
        data.insert("device_name".into(), stop.device_name.into());
        data.insert(
            "channel".into(),
            serde_json::json!({ "id": stop.channel.id, "name": stop.channel.name, "number": stop.channel.number }),
        );
        data.insert("reason".into(), stop.reason.as_str().into());
        match stop.reason {
            cast::StopReason::TakenOver { by, you, channel, on, limited } => {
                data.insert("by".into(), by.into());
                data.insert("by_you".into(), you.into());
                data.insert("taken_channel".into(), channel.into());
                if let Some(on) = on {
                    data.insert("taken_on".into(), on.into());
                }
                if let Some((provider, limit)) = limited {
                    data.insert("provider".into(), provider.into());
                    data.insert("provider_limit".into(), limit.into());
                }
            }
            cast::StopReason::Recording { channel } => {
                data.insert("taken_channel".into(), channel.into());
            }
            cast::StopReason::ChangeFailed { to } => {
                data.insert("changed_to".into(), to.into());
            }
            cast::StopReason::Stopped(note) => {
                data.insert("stopped_by".into(), note.by.into());
                data.insert("message".into(), note.message.into());
            }
            _ => {}
        }
        hub.publish(Event::new(EventType::CastStopped, Audience::Profile(stop.profile), data));
    }
}
