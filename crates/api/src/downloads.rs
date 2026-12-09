//! Converted downloads and the download queue
//! (playback.md#converted-downloads): asking for downloads for a device
//! (`/conversions`), the account's devices that keep them, a device's
//! check-in and its reports (`/devices/{id}/…`), what it played offline,
//! and the files at keyed addresses (`/downloads/{key}/…`). The queue is
//! `playback`'s; these routes only translate it.
//!
//! The profile's limits are read again at every check-in and every fetch:
//! a profile that may no longer download, or see the work, gets
//! `not_found`, and its device is told to remove the copy.

use std::io::SeekFrom;

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use playback::downloads::{
    Action, Ask, Asker, CheckIn, Download, DownloadError, Downloads, Keyed, PlayedOffline, Reported, Size,
    State as Kept, Target,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::play::{file_answer, keyed_cors, wanted};
use crate::{AppState, Viewer};
use tokio_util::io::ReaderStream;

/// Where the keyed addresses of downloads' files start.
const FILES: &str = "/api/v1/downloads";

/// A request for converted downloads, one per work.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadAskBody {
    /// A work, or a season's or a playlist's episodes: 1 to 100.
    works: Vec<Uuid>,
    /// The copy, for one work; left out, the newest offered.
    copy: Option<Uuid>,
    /// The size, from the ladder; never bigger than the copy.
    size: DownloadSize,
    /// The audio track's language; left out, the copy's default.
    audio: Option<String>,
    /// Subtitles' languages: a text track comes beside the file as WebVTT,
    /// a picture one is burned in (the first asked for).
    #[serde(default)]
    subtitles: Vec<String>,
    /// The device it's for, one of the account's that keeps downloads, or
    /// `any`: the first of them to check in collects it.
    device: String,
}

/// A size from the ladder.
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy)]
pub(crate) enum DownloadSize {
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "540p")]
    P540,
    #[serde(rename = "360p")]
    P360,
}

impl DownloadSize {
    fn size(self) -> Size {
        match self {
            Self::P1080 => Size::P1080,
            Self::P720 => Size::P720,
            Self::P540 => Size::P540,
            Self::P360 => Size::P360,
        }
    }

    pub(crate) fn of(size: Size) -> Self {
        match size {
            Size::P1080 => Self::P1080,
            Size::P720 => Self::P720,
            Size::P540 => Self::P540,
            Size::P360 => Self::P360,
        }
    }
}

/// Where a download is.
#[derive(Serialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DownloadState {
    /// Its conversion hasn't started.
    Queued,
    Converting,
    /// Made, for its device to collect.
    Ready,
    /// Its device is fetching it.
    Collecting,
    /// Its device has it.
    OnDevice,
    /// Its device let it go, or its time there ran out.
    Expired,
    /// Its file went before its device collected it: made again when the
    /// device next checks in.
    Waiting,
    /// See `error`.
    Failed,
}

impl DownloadState {
    pub(crate) fn of(state: Kept) -> Self {
        match state {
            Kept::Queued => Self::Queued,
            Kept::Converting => Self::Converting,
            Kept::Ready => Self::Ready,
            Kept::Collecting => Self::Collecting,
            Kept::OnDevice => Self::OnDevice,
            Kept::Expired => Self::Expired,
            Kept::Waiting => Self::Waiting,
            Kept::Failed => Self::Failed,
        }
    }
}

/// A converted download.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadView {
    id: Uuid,
    work: Uuid,
    /// The work's title.
    title: String,
    copy: Uuid,
    /// The device it's for; null for any of the account's.
    device: Option<Uuid>,
    /// For any: the device that took it.
    collector: Option<Uuid>,
    size: DownloadSize,
    state: DownloadState,
    /// Of its conversion, 0 to 1, while converting.
    progress: Option<f64>,
    /// The file's size in bytes, once made.
    bytes: Option<u64>,
    /// Why it failed: `conversion`, `copy_gone`, `not_allowed` (the profile
    /// may no longer see the work, or download) or `device`.
    error: Option<String>,
    /// Its device removes it at its next check-in.
    removing: bool,
    /// Milliseconds since 1970.
    asked: i64,
    ready: Option<i64>,
    collected: Option<i64>,
}

impl DownloadView {
    fn of(d: Download) -> Self {
        Self {
            id: d.id,
            work: d.work,
            title: d.title,
            copy: d.copy,
            device: d.device,
            collector: d.collector,
            size: DownloadSize::of(d.size),
            state: DownloadState::of(d.state),
            progress: d.progress,
            bytes: d.bytes,
            error: d.error,
            removing: d.removing,
            asked: d.asked,
            ready: d.ready,
            collected: d.collected,
        }
    }
}

/// The profile's converted downloads.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadsView {
    /// The latest asked first.
    downloads: Vec<DownloadView>,
}

fn downloads_of(state: &AppState) -> Result<&Downloads, Box<Response>> {
    state
        .downloads
        .get()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "downloads.notYet").into_response()))
}

async fn viewer(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    state.auth.viewer(headers).await.ok_or_else(|| Box::new(ApiError::unauthorized().into_response()))
}

/// Whether the profile's limits allow converted downloads: downloads and
/// conversion both (accounts.md#limits).
pub(crate) fn allowed(effective: &limits::Effective) -> bool {
    effective.playing.downloads && effective.playing.conversion
}

fn failed(err: &DownloadError) -> Response {
    match err {
        DownloadError::NotFound => ApiError::not_found().into_response(),
        DownloadError::Works => ApiError::invalid("works", "downloads.works").into_response(),
        DownloadError::CopyOfOne => ApiError::invalid("copy", "downloads.copyOfOne").into_response(),
        DownloadError::DeviceName => ApiError::invalid("name", "downloads.deviceName").into_response(),
        DownloadError::NotOffered(why) => ApiError::new(ErrorCode::NotPlayable, "downloads.notOffered")
            .with_details(serde_json::json!({ "reasons": [why] }))
            .into_response(),
        DownloadError::LimitReached => ApiError::new(ErrorCode::LimitReached, "downloads.limit")
            .with_details(serde_json::json!({ "limit": "downloads" }))
            .into_response(),
        DownloadError::TooManyDevices => ApiError::new(ErrorCode::Conflict, "downloads.tooManyDevices").into_response(),
        DownloadError::NotNow => ApiError::new(ErrorCode::Conflict, "downloads.notNow").into_response(),
        DownloadError::Db(_) | DownloadError::Catalog(_) => {
            internal_error!("downloads.unreadable", "converted downloads can't be read or written: {err}")
        }
    }
}

pub(crate) fn unreadable(err: impl std::fmt::Display) -> Response {
    internal_error!("downloads.unreadable", "converted downloads can't be read or written: {err}")
}

/// Asks for converted downloads for a device: one per work, all or none.
/// Each is an MP4 of H.264 and stereo AAC at the size asked for, HDR
/// mapped to SDR. Downloads of the same copy at the same size, with the
/// same audio and picture subtitle, share one file, converted once.
#[utoipa::path(
    post,
    path = "/conversions",
    operation_id = "ask_downloads",
    tag = "playback",
    request_body = DownloadAskBody,
    responses(
        (status = 201, description = "Asked for: the downloads made", body = DownloadsView),
        (status = 400, description = "The body isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such work or device, or the profile may not download", body = ApiError),
        (status = 422, description = "`invalid`: too many works, or a copy named for several; `not_playable`: no copy of a work can be downloaded, `details.reasons` says why", body = ApiError),
        (status = 429, description = "`limit_reached`: the profile has 20 downloads waiting or kept on the server", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn ask(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<DownloadAskBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notARequest").into_response();
    };
    let downloads = take!(downloads_of(&state));
    let device = match body.device.as_str() {
        "any" => Target::Any,
        id => match Uuid::parse_str(id) {
            Ok(id) => Target::Device(id),
            Err(_) => return ApiError::bad_field("device", "downloads.notARequest").into_response(),
        },
    };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let asker = Asker {
        account: viewer.account,
        profile: viewer.profile,
        allowed: allowed(&effective),
        access: effective.access,
    };
    let ask = Ask {
        works: body.works,
        copy: body.copy,
        size: body.size.size(),
        audio: body.audio,
        subtitles: body.subtitles,
        device,
    };
    match downloads.ask(&asker, ask).await {
        Ok(made) => {
            (StatusCode::CREATED, Json(DownloadsView { downloads: made.into_iter().map(DownloadView::of).collect() }))
                .into_response()
        }
        Err(err) => failed(&err),
    }
}

/// The profile's converted downloads, with their states and progress: for
/// every device, the latest asked first.
#[utoipa::path(
    get,
    path = "/conversions",
    operation_id = "list_downloads",
    tag = "playback",
    responses(
        (status = 200, description = "The downloads", body = DownloadsView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let downloads = take!(downloads_of(&state));
    match downloads.list(viewer.profile).await {
        Ok(list) => Json(DownloadsView { downloads: list.into_iter().map(DownloadView::of).collect() }).into_response(),
        Err(err) => unreadable(err),
    }
}

/// Cancels one of the profile's converted downloads; one on a device, or
/// being collected, is removed from it at its next check-in.
#[utoipa::path(
    delete,
    path = "/conversions/{id}",
    operation_id = "cancel_download",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The download's id")),
    responses(
        (status = 204, description = "Cancelled"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such download of the profile's", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let downloads = take!(downloads_of(&state));
    match downloads.cancel(viewer.profile, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// A device of the account's.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadDeviceView {
    id: Uuid,
    /// As the person sees it: "iPhone, Safari".
    name: String,
    /// Milliseconds since 1970.
    seen: i64,
}

/// The account's devices that keep downloads.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadDevicesView {
    /// The last seen first.
    devices: Vec<DownloadDeviceView>,
}

/// The account's devices that keep downloads: the targets a download can
/// be asked for.
#[utoipa::path(
    get,
    path = "/devices",
    operation_id = "list_download_devices",
    tag = "playback",
    responses(
        (status = 200, description = "The devices", body = DownloadDevicesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn devices(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let downloads = take!(downloads_of(&state));
    match downloads.devices(viewer.account).await {
        Ok(devices) => Json(DownloadDevicesView {
            devices: devices.into_iter().map(|d| DownloadDeviceView { id: d.id, name: d.name, seen: d.seen }).collect(),
        })
        .into_response(),
        Err(err) => unreadable(err),
    }
}

/// What a device says it is.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadDeviceBody {
    /// As the person sees it: "iPhone, Safari". 1 to 80 characters.
    name: String,
    /// Whether it keeps downloads: the web client on a secure address with
    /// its service worker running (on iPhone and iPad, opened from the Home
    /// Screen).
    keeps_downloads: bool,
}

/// Says what this device is called and whether it keeps downloads: it's a
/// target for downloads while it does. The id is the device's own, the one
/// it plays with.
#[utoipa::path(
    put,
    path = "/devices/{id}",
    operation_id = "set_download_device",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    request_body = DownloadDeviceBody,
    responses(
        (status = 204, description = "Kept"),
        (status = 400, description = "The body isn't a device", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 409, description = "The account has as many devices as it may (64)", body = ApiError),
        (status = 422, description = "The name isn't 1 to 80 characters", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<DownloadDeviceBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notADevice").into_response();
    };
    let downloads = take!(downloads_of(&state));
    match downloads.set_device(viewer.account, id, &body.name, body.keeps_downloads).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// What a device does with a download.
#[derive(Serialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DownloadAction {
    /// Fetch its file (`file`).
    Collect,
    /// Not made yet.
    Wait,
    /// Keep it, playable until `keep_until`.
    Keep,
    /// Remove it, and report it removed.
    Remove,
    /// Nothing: it failed or ended.
    None,
}

/// A download's file, to collect.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadFileView {
    /// The file, at a keyed address that takes `Range`: no cookie needed.
    url: String,
    /// When the address ends, in milliseconds since 1970; the next
    /// check-in gives a new one.
    expires: i64,
    /// Its size, checked once it's all there.
    bytes: u64,
    /// The chunks it's fetched and checked in.
    chunk_bytes: u64,
    /// Each chunk's SHA-256, in lowercase hex, in order: a chunk that
    /// doesn't match is fetched again.
    chunks: Vec<String>,
    /// The text subtitles asked for, as WebVTT beside it.
    subtitles: Vec<DownloadSubtitleView>,
}

/// A text subtitle track beside a download.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadSubtitleView {
    /// The copy's track.
    track: i64,
    /// Its language, as an ISO 639 code, when it says.
    language: Option<String>,
    /// Its WebVTT, keyed as the file is.
    url: String,
}

/// A download at a check-in.
#[derive(Serialize, ToSchema)]
pub(crate) struct CheckedInDownloadView {
    download: DownloadView,
    action: DownloadAction,
    /// For `collect`.
    file: Option<DownloadFileView>,
}

/// A device's check-in.
#[derive(Serialize, ToSchema)]
pub(crate) struct CheckInView {
    /// Its downloads for the profile, the oldest asked first: collect them
    /// in that order, one at a time.
    downloads: Vec<CheckedInDownloadView>,
    /// What's on the device stays playable until this (milliseconds since
    /// 1970), unless a later check-in renews it.
    keep_until: i64,
}

impl CheckInView {
    fn of(check_in: CheckIn) -> Self {
        Self {
            downloads: check_in
                .downloads
                .into_iter()
                .map(|c| CheckedInDownloadView {
                    download: DownloadView::of(c.download),
                    action: match c.action {
                        Action::Collect => DownloadAction::Collect,
                        Action::Wait => DownloadAction::Wait,
                        Action::Keep => DownloadAction::Keep,
                        Action::Remove => DownloadAction::Remove,
                        Action::None => DownloadAction::None,
                    },
                    file: c.collect.map(|f| DownloadFileView {
                        url: format!("{FILES}/{}/file", f.key),
                        expires: f.key_expires,
                        bytes: f.bytes,
                        chunk_bytes: f.chunk_bytes,
                        chunks: f.chunks,
                        subtitles: f
                            .subtitles
                            .into_iter()
                            .map(|(track, language)| DownloadSubtitleView {
                                track,
                                language,
                                url: format!("{FILES}/{}/subtitles/{track}", f.key),
                            })
                            .collect(),
                    }),
                })
                .collect(),
            keep_until: check_in.keep_until,
        }
    }
}

/// A device's check-in, as it opens, comes back online or is shown: its
/// downloads for the signed-in profile, each with what to do. Those the
/// profile may no longer reach fail, and any on the device are to be
/// removed. A download for any of the account's devices is taken by the
/// first to check in.
#[utoipa::path(
    get,
    path = "/devices/{id}/downloads",
    operation_id = "check_in_downloads",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    responses(
        (status = 200, description = "What to do", body = CheckInView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "The device isn't one of the account's (`PUT /devices/{id}` first)", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn check_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(device)) = id else { return ApiError::not_found().into_response() };
    let downloads = take!(downloads_of(&state));
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let allowed = allowed(&effective);
    match downloads.check_in(viewer.account, viewer.profile, device, &effective.access, allowed).await {
        Ok(check_in) => {
            // What was waiting for this profile here is told no more
            // (notifications.md#downloads-by-web-push).
            if let Some(push) = state.push.get()
                && let Err(err) = push.checked_in(viewer.profile, device).await
            {
                tracing::warn!("a device's check-in can't be kept for its notifications: {err}");
            }
            Json(CheckInView::of(check_in)).into_response()
        }
        Err(err) => failed(&err),
    }
}

/// What a device says of a download.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadReportBody {
    state: DownloadReported,
}

#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DownloadReported {
    /// The whole file is on the device, its size and chunks checked.
    OnDevice,
    /// Removed, as asked or as the person did.
    Removed,
    /// Its time on the device ran out, or the browser cleared it.
    Expired,
    /// It couldn't be collected.
    Failed,
}

/// Reports a download collected, removed, expired or failed on this
/// device.
#[utoipa::path(
    put,
    path = "/devices/{id}/downloads/{download}",
    operation_id = "report_download",
    tag = "playback",
    params(
        ("id" = Uuid, Path, description = "The device's own id"),
        ("download" = Uuid, Path, description = "The download's id"),
    ),
    request_body = DownloadReportBody,
    responses(
        (status = 204, description = "Kept"),
        (status = 400, description = "The body isn't a report", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such download of the profile's for this device", body = ApiError),
        (status = 409, description = "It can't be on the device: it isn't ready, or is being removed", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
    body: Result<Json<DownloadReportBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path((device, download))) = ids else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notAReport").into_response();
    };
    let downloads = take!(downloads_of(&state));
    let reported = match body.state {
        DownloadReported::OnDevice => Reported::OnDevice,
        DownloadReported::Removed => Reported::Removed,
        DownloadReported::Expired => Reported::Expired,
        DownloadReported::Failed => Reported::Failed,
    };
    match downloads.report(viewer.profile, device, download, reported).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// What was played offline.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct OfflinePlaysBody {
    /// At most 500.
    plays: Vec<OfflinePlayBody>,
}

/// One work played offline.
#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub(crate) struct OfflinePlayBody {
    work: Uuid,
    /// The download's copy.
    copy: Uuid,
    /// Where it got to, in milliseconds.
    position_ms: i64,
    /// How long it played, in milliseconds.
    #[serde(default)]
    played_ms: i64,
    /// When it was watched, in milliseconds since 1970: a time ahead of
    /// the server's clock is taken as now.
    at: i64,
}

/// What was kept of what was played offline.
#[derive(Serialize, ToSchema)]
pub(crate) struct OfflinePlaysView {
    /// How many were newer than what the profile had, and kept.
    kept: usize,
}

/// Sends what this device played offline, once the server answers again:
/// each kept as a progress report at its time where it's newer than what
/// the profile has (by when it was watched, not when it arrived), and each
/// that passed watched as a play in History, on this device. One for a
/// work the profile no longer sees is dropped.
#[utoipa::path(
    post,
    path = "/devices/{id}/played",
    operation_id = "played_offline",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    request_body = OfflinePlaysBody,
    responses(
        (status = 200, description = "Taken", body = OfflinePlaysView),
        (status = 400, description = "The body isn't a report", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 422, description = "Over 500 plays", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn played(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<OfflinePlaysBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(device)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notAReport").into_response();
    };
    if body.plays.len() > playback::downloads::PLAYED_AT_MOST {
        return ApiError::invalid("plays", "downloads.tooManyPlays").into_response();
    }
    let downloads = take!(downloads_of(&state));
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let plays: Vec<PlayedOffline> = body
        .plays
        .iter()
        .map(|p| PlayedOffline { work: p.work, copy: p.copy, position: p.position_ms, played: p.played_ms, at: p.at })
        .collect();
    match downloads.played_offline(viewer.profile, device, &effective.access, &plays).await {
        Ok(kept) => Json(OfflinePlaysView { kept }).into_response(),
        Err(err) => failed(&err),
    }
}

/// The download a key opens, once the profile's limits allow it still:
/// one they don't is refused, and its device told to remove the copy at
/// its next check-in.
async fn keyed(state: &AppState, key: &str) -> Result<(Downloads, Keyed), Box<Response>> {
    let downloads = downloads_of(state)?.clone();
    let keyed = match downloads.by_key(key).await {
        Ok(Some(keyed)) => keyed,
        Ok(None) => return Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => return Err(Box::new(unreadable(err))),
    };
    let effective = state.seer.effective(keyed.profile, false).await.map_err(|err| Box::new(unreadable(err)))?;
    let sees = state.catalog.sees(&effective.access, keyed.work).await.map_err(|err| Box::new(unreadable(err)))?;
    let out_of_reach = state
        .catalog
        // A file from a copy gone, for a profile limited to some libraries,
        // isn't served: which library it came from can't be told.
        .copies_out_of_reach(&effective.access, &[keyed.copy], true)
        .await
        .map_err(|err| Box::new(unreadable(err)))?
        .contains(&keyed.copy);
    if !allowed(&effective) || !sees || out_of_reach {
        if let Err(err) = downloads.refuse(&keyed).await {
            tracing::warn!("a download the profile may no longer reach can't be marked so: {err}");
        }
        return Err(Box::new(ApiError::not_found().into_response()));
    }
    Ok((downloads, keyed))
}

/// A download's file, with ranges, at its keyed address: fetched in chunks
/// a device checks against the check-in's hashes. Opens only that file,
/// while the key lasts and the profile may still download it.
#[utoipa::path(
    get,
    path = "/downloads/{key}/file",
    operation_id = "get_download_file",
    tag = "playback",
    params(
        ("key" = String, Path, description = "The key the check-in gave"),
        ("Range" = Option<String>, Header, description = "One range of bytes"),
    ),
    responses(
        (status = 200, description = "The file", content_type = "video/mp4", body = Vec<u8>),
        (status = 206, description = "The range asked for", content_type = "video/mp4", body = Vec<u8>),
        (status = 404, description = "No such key, it ended, or the profile may no longer download this", body = ApiError),
        (status = 416, description = "The range is past the end", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("key"))),
)]
pub(crate) async fn file(
    State(state): State<AppState>,
    method: Method,
    headers: HeaderMap,
    key: Result<Path<String>, PathRejection>,
) -> Response {
    let mut response = match key {
        Ok(Path(key)) => serve_file(&state, &method, &headers, &key).await,
        Err(_) => ApiError::not_found().into_response(),
    };
    // Every answer, errors too, so a page can read why.
    keyed_cors(response.headers_mut());
    response
}

async fn serve_file(state: &AppState, method: &Method, headers: &HeaderMap, key: &str) -> Response {
    let (downloads, keyed) = take!(keyed(state, key).await);
    let size = keyed.bytes;
    let part = match wanted(headers, size) {
        Ok(part) => part,
        Err(response) => return *response,
    };
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let (start, length) = part.as_ref().map_or((0, size), |p| (p.start, p.end - p.start));
        let mut file = match tokio::fs::File::open(&keyed.path).await {
            Ok(file) => file,
            Err(err) => {
                tracing::warn!("a converted download's file can't be read: {err}");
                return ApiError::new(ErrorCode::Unavailable, "play.fileUnreadable").into_response();
            }
        };
        if let Err(err) = file.seek(SeekFrom::Start(start)).await {
            tracing::warn!("a converted download's file can't be read: {err}");
            return ApiError::new(ErrorCode::Unavailable, "play.fileUnreadable").into_response();
        }
        if let Err(err) = downloads.fetching(&keyed, start + length).await {
            tracing::warn!("a download being collected can't be marked so: {err}");
        }
        Body::from_stream(ReaderStream::with_capacity(file.take(length), 256 * 1024))
    };
    let mut response = file_answer(body, size, part.as_ref(), "video/mp4");
    let response_headers = response.headers_mut();
    // Its address is the download's alone; the device keeps what it fetched.
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let name = format!("{} - {}.mp4", keyed.title, keyed.size.as_str());
    if let Ok(value) = HeaderValue::from_str(&format!("inline; filename*=UTF-8''{}", percent(&name))) {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

/// A text subtitle track the download asked for, as WebVTT, at the
/// download's keyed address.
#[utoipa::path(
    get,
    path = "/downloads/{key}/subtitles/{track}",
    operation_id = "get_download_subtitles",
    tag = "playback",
    params(
        ("key" = String, Path, description = "The key the check-in gave"),
        ("track" = i64, Path, description = "The copy's track, as the check-in names it"),
    ),
    responses(
        (status = 200, description = "The subtitles", content_type = "text/vtt", body = String),
        (status = 404, description = "No such key or track, it ended, or the profile may no longer download this", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("key"))),
)]
pub(crate) async fn subtitles(
    State(state): State<AppState>,
    method: Method,
    path: Result<Path<(String, i64)>, PathRejection>,
) -> Response {
    let mut response = match path {
        Ok(Path((key, track))) => serve_subtitles(&state, &method, &key, track).await,
        Err(_) => ApiError::not_found().into_response(),
    };
    keyed_cors(response.headers_mut());
    response
}

async fn serve_subtitles(state: &AppState, method: &Method, key: &str, track: i64) -> Response {
    let (downloads, keyed) = take!(keyed(state, key).await);
    let Some(path) = keyed.subtitle_path(&downloads, track) else { return ApiError::not_found().into_response() };
    let text = match tokio::fs::read(&path).await {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return ApiError::not_found().into_response(),
        Err(err) => {
            tracing::warn!("a converted download's subtitles can't be read: {err}");
            return ApiError::new(ErrorCode::Unavailable, "play.fileUnreadable").into_response();
        }
    };
    let length = text.len();
    let mut response = Response::new(if method == Method::HEAD { Body::empty() } else { Body::from(text) });
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/vtt; charset=utf-8"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A file's name, percent-encoded for `filename*` (RFC 8187).
fn percent(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_name_is_percent_encoded() {
        assert_eq!(percent("Heat (1995) - 720p.mp4"), "Heat%20%281995%29%20-%20720p.mp4");
        assert_eq!(percent("Amélie"), "Am%C3%A9lie");
    }
}
