//! Converted downloads and the download queue
//! (playback.md#converted-downloads): asking for downloads for a device
//! (`/conversions`), the account's devices (`/devices`, every signed-in
//! browser's and Jellyfin app's record, playback.md#an-accounts-devices), a
//! device's check-in and its reports (`/devices/{id}/…`), what it played offline,
//! and the files at keyed addresses (`/downloads/{key}/…`). The queue is
//! `playback`'s; these routes only translate it.
//!
//! The profile's limits are read again at every check-in and every fetch:
//! a profile that may no longer download, or see the work, gets
//! `not_found`, and its device is told to remove the copy.

use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
mod prefix;

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use playback::Cut;
use playback::downloads::{
    Action, Ask, Asker, CheckIn, Collect, Decodes, Device, DeviceChange, DeviceRemoved, Download, DownloadError,
    Downloads, Holder, Keyed, Naming, OnDevice, PlayedOffline, Reported, Size, State as Kept,
};
use serde::{Deserialize, Serialize};
use targets::{AccountDevice, Who};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::play::{file_answer, keyed_cors, wanted};
use crate::works::{DownloadLanguagesInfo, DownloadSizeInfo, UsualSubtitlesInfo};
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
    /// The copy, for one work; left out, the one the server takes for the
    /// size, among those with the `audio` asked for where any has it, then
    /// with the `subtitles`: as the work says (`downloads_for`).
    copy: Option<Uuid>,
    /// The size, from the ladder, never bigger than the copy; or
    /// `original`, the copy's video as it is, where it can be copied (else
    /// the ladder's largest within it).
    size: DownloadSize,
    /// The audio track's language; left out or not in the copy, for each
    /// work the profile's audio language as playback chooses
    /// (playback.md#audio), else the copy's default.
    audio: Option<String>,
    /// Subtitles' languages: a text track comes beside the file as WebVTT,
    /// a picture one is burned in (the first asked for); `[]`, none. Left
    /// out, the usual: for each work, the track that shows as it plays, the
    /// profile's choice for it, else its subtitle setting, else the file's
    /// flags (playback.md#subtitles), so a season's episodes follow the
    /// profile one by one.
    subtitles: Option<Vec<String>>,
    /// The device it's for, one of the account's that keeps downloads,
    /// and that the profile's limits let it download to.
    device: Uuid,
    /// The device asking, its own id: one for itself takes the profile's
    /// leave to download there; one for another device, its leave to send
    /// downloads too. Left out, it's for another device.
    from: Option<Uuid>,
}

/// A size from the ladder, or `original`: the copy's video as it is,
/// only its audio converted.
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy)]
pub(crate) enum DownloadSize {
    #[serde(rename = "original")]
    Original,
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
            Self::Original => Size::Original,
            Self::P1080 => Size::P1080,
            Self::P720 => Size::P720,
            Self::P540 => Size::P540,
            Self::P360 => Size::P360,
        }
    }

    pub(crate) fn of(size: Size) -> Self {
        match size {
            Size::Original => Self::Original,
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
    /// Its device has it, until it's removed.
    OnDevice,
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
    /// The device it's for.
    device: Uuid,
    size: DownloadSize,
    state: DownloadState,
    /// Of its conversion, 0 to 1, while converting.
    progress: Option<f64>,
    /// About how long its conversion has left, in milliseconds, at the
    /// rate it has gone since it first reported progress; null until
    /// that's known (it has come 1% more).
    left_ms: Option<i64>,
    /// The file's size in bytes, once made.
    bytes: Option<u64>,
    /// Why it failed: `conversion`; `gave_up` (its conversion was tried
    /// for about 3 days, the transcoder away, say); `no_room` (the server's
    /// disk can't hold it); `copy_gone`; `not_allowed` (the profile may no
    /// longer see the work, or download); `device` (its device couldn't
    /// collect it, or lost it).
    error: Option<String>,
    /// Its device removes it at its next check-in.
    removing: bool,
    /// How far its device has fetched, in bytes, while collecting: as of
    /// its last chunk asked for.
    fetched_bytes: Option<u64>,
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
            size: DownloadSize::of(d.size),
            state: DownloadState::of(d.state),
            progress: d.progress,
            left_ms: d.left_ms,
            bytes: d.bytes,
            error: d.error,
            removing: d.removing,
            fetched_bytes: d.fetched,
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

/// The profile's converted downloads, and for one that manages the
/// account's downloads, every other profile's.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadListView {
    /// The profile's own, the latest asked first.
    downloads: Vec<DownloadView>,
    /// For a manager, the account's other profiles', by profile name, each
    /// the latest asked first; empty for anyone else.
    others: Vec<OtherDownloadView>,
}

/// Another profile's download, as a manager sees it.
#[derive(Serialize, ToSchema)]
pub(crate) struct OtherDownloadView {
    profile: Uuid,
    /// The profile's name.
    profile_name: String,
    download: DownloadView,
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

/// Whether `effective` lets a profile of `account` make converted
/// downloads: [`allowed`], and, with chosen devices, one of them not a
/// Jellyfin app's, as a list of apps' alone allows their files as they
/// are and nothing of Bosh's (accounts.md#downloads).
pub(crate) async fn makes(
    state: &AppState,
    account: Uuid,
    effective: &limits::Effective,
) -> Result<bool, Box<Response>> {
    Ok(allowed(effective) && !only_apps(state, account, effective).await?)
}

/// Whether `effective`'s chosen devices are only Jellyfin apps': as off,
/// for Bosh's own downloads (accounts.md#downloads).
async fn only_apps(state: &AppState, account: Uuid, effective: &limits::Effective) -> Result<bool, Box<Response>> {
    let Some(chosen) = effective.downloading.devices.as_deref() else { return Ok(false) };
    let Some(downloads) = state.downloads.get() else { return Ok(true) };
    let apps = downloads.app_ids(account).await.map_err(|err| Box::new(unreadable(err)))?;
    Ok(!not_only_apps(chosen, &apps))
}

/// Whether some of `chosen` isn't one of the account's apps' devices.
fn not_only_apps(chosen: &[Uuid], apps: &HashSet<Uuid>) -> bool {
    chosen.iter().any(|id| !apps.contains(id))
}

fn failed(err: &DownloadError) -> Response {
    match err {
        DownloadError::NotFound => ApiError::not_found().into_response(),
        DownloadError::Works => ApiError::invalid("works", "downloads.works").into_response(),
        DownloadError::CopyOfOne => ApiError::invalid("copy", "downloads.copyOfOne").into_response(),
        DownloadError::DeviceName => ApiError::invalid("name", "downloads.deviceName").into_response(),
        DownloadError::ChosenName => ApiError::invalid("name", "downloads.chosenName").into_response(),
        DownloadError::NotOffered(why) => ApiError::new(ErrorCode::NotPlayable, "downloads.notOffered")
            .with_details(serde_json::json!({ "reasons": [why] }))
            .into_response(),
        DownloadError::LimitReached => ApiError::new(ErrorCode::LimitReached, "downloads.limit")
            .with_details(serde_json::json!({ "limit": "downloads" }))
            .into_response(),
        DownloadError::TooManyDevices => ApiError::new(ErrorCode::Conflict, "downloads.tooManyDevices").into_response(),
        DownloadError::NotNow => ApiError::new(ErrorCode::Conflict, "downloads.notNow").into_response(),
        DownloadError::NotThere => forbidden("downloads.notThere", "not_there"),
        DownloadError::NotSent => forbidden("downloads.notSent", "not_sent"),
        DownloadError::NotYours => forbidden("downloads.notYours", "not_yours"),
        DownloadError::Db(_) | DownloadError::Catalog(_) => {
            internal_error!("downloads.unreadable", "converted downloads can't be read or written: {err}")
        }
    }
}

/// 403 with `reason` for clients to decide by (`details.reason`).
fn forbidden(message: &'static str, reason: &'static str) -> Response {
    ApiError::new(ErrorCode::Forbidden, message).with_details(serde_json::json!({ "reason": reason })).into_response()
}

pub(crate) fn unreadable(err: impl std::fmt::Display) -> Response {
    internal_error!("downloads.unreadable", "converted downloads can't be read or written: {err}")
}

/// `viewer` as it asks for downloads: what its limits let it.
async fn asker(state: &AppState, viewer: &Viewer) -> Result<Asker, Box<Response>> {
    let effective = crate::profile_limits::effective(state, viewer).await?;
    Ok(Asker {
        account: viewer.account,
        profile: viewer.profile,
        allowed: makes(state, viewer.account, &effective).await?,
        access: effective.access,
        devices: effective.downloading.devices,
        send: effective.downloading.send,
    })
}

/// Asks for converted downloads for a device: one per work, all or none.
/// Each is an MP4 of H.264 and stereo AAC at the size asked for, HDR
/// mapped to SDR. Downloads of the same copy at the same size, with the
/// same audio and picture subtitle, share one file, converted once. The
/// profile's failed downloads of those works for that device go as the new
/// ones are made.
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
        (status = 403, description = "`details.reason`: `not_there`, the profile's limits don't let it download to the device; `not_sent`, it's for another device than the one asking, and the profile doesn't send downloads", body = ApiError),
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
    let asker = take!(asker(&state, &viewer).await);
    let ask = Ask {
        works: body.works,
        copy: body.copy,
        size: body.size.size(),
        audio: body.audio,
        subtitles: body.subtitles,
        device: body.device,
        from: body.from,
    };
    made(downloads.ask(&asker, ask).await)
}

/// Where a failed download is asked for again from.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadAgainBody {
    /// The device asking, its own id, as asking for one names it. Left out,
    /// the download is for another device.
    from: Option<Uuid>,
}

/// Asks again for one of the profile's failed downloads, for the same
/// device, with what it was first asked with: the copy where one was named
/// (while the work has it), the size, the audio and the subtitles, or the
/// usual ones where none were named. Checked as a new ask is; the failed
/// one goes once the new one is made.
#[utoipa::path(
    post,
    path = "/conversions/{id}/again",
    operation_id = "ask_download_again",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The failed download's id")),
    request_body = DownloadAgainBody,
    responses(
        (status = 201, description = "Asked for: the download made", body = DownloadsView),
        (status = 400, description = "The body isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`details.reason`: `not_there`, the profile's limits don't let it download to the device; `not_sent`, it's for another device than the one asking, and the profile doesn't send downloads", body = ApiError),
        (status = 404, description = "No such download of the profile's, its work or device is gone, or the profile may not download", body = ApiError),
        (status = 409, description = "It hasn't failed", body = ApiError),
        (status = 422, description = "`not_playable`: no copy of the work can be downloaded, `details.reasons` says why", body = ApiError),
        (status = 429, description = "`limit_reached`: the profile has 20 downloads waiting or kept on the server", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn ask_again(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<DownloadAgainBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notARequest").into_response();
    };
    let downloads = take!(downloads_of(&state));
    let asker = take!(asker(&state, &viewer).await);
    made(downloads.ask_again(&asker, id, body.from).await)
}

/// The downloads an ask made, or why it made none.
fn made(asked: Result<Vec<Download>, DownloadError>) -> Response {
    match asked {
        Ok(made) => {
            (StatusCode::CREATED, Json(DownloadsView { downloads: made.into_iter().map(DownloadView::of).collect() }))
                .into_response()
        }
        Err(err) => failed(&err),
    }
}

/// Which downloads' usual subtitles are asked about.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct UsualSubtitlesQuery {
    /// The works, 1 to 100, their ids with commas between.
    works: String,
    /// The size they'd be asked for at, which decides each one's copy, with
    /// the audio.
    size: DownloadSize,
    /// The audio's language they'd be asked for with; left out, the usual.
    audio: Option<String>,
    /// The device they'd be for, and the one asking, as it says: an
    /// original's copy can depend on it. Left out, any.
    device: Option<Uuid>,
    from: Option<Uuid>,
}

/// Which work's downloads, and for which device, sizes are asked about.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DownloadSizesQuery {
    work: Uuid,
    /// The device they'd be for.
    device: Uuid,
    /// The device asking, as it says.
    from: Option<Uuid>,
}

/// The sizes a work's download can be made at for one device.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadSizesView {
    /// As the work's, with an `original` of the video this device says it
    /// plays.
    downloads: Vec<DownloadSizeInfo>,
    /// As the work's.
    downloads_for: Vec<DownloadLanguagesInfo>,
}

/// The sizes a work's download can be made at for one device, one the
/// profile may download to. Not every device plays every video, so one can
/// have an `original` where another has none.
#[utoipa::path(
    get,
    path = "/conversions/sizes",
    operation_id = "get_download_sizes",
    tag = "playback",
    params(DownloadSizesQuery),
    responses(
        (status = 200, description = "The sizes", body = DownloadSizesView),
        (status = 400, description = "The query isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile may not download to that device (`not_there`), or send to another (`not_sent`)", body = ApiError),
        (status = 404, description = "No such work or device, or the profile may not download", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn sizes(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<DownloadSizesQuery>, QueryRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notARequest").into_response();
    };
    let downloads = take!(downloads_of(&state));
    let asker = take!(asker(&state, &viewer).await);
    match downloads.offered_for(&asker, query.work, query.device, query.from).await {
        Ok(offered) => Json(DownloadSizesView {
            downloads: offered.sizes.into_iter().map(Into::into).collect(),
            downloads_for: offered.languages.into_iter().map(Into::into).collect(),
        })
        .into_response(),
        Err(err) => failed(&err),
    }
}

/// The subtitles that come with downloads of several works, a season's say,
/// with none asked for.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadsUsualView {
    /// Those of the first work that has any; null where none of them has.
    subtitles: Option<UsualSubtitlesInfo>,
}

/// The subtitles that come with downloads of several works asked for at
/// once with none named, as each has its own.
#[utoipa::path(
    get,
    path = "/conversions/usual",
    operation_id = "get_usual_download_subtitles",
    tag = "playback",
    params(UsualSubtitlesQuery),
    responses(
        (status = 200, description = "The first of them that has any", body = DownloadsUsualView),
        (status = 400, description = "The query isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile may not download to that device (`not_there`), or send to another (`not_sent`)", body = ApiError),
        (status = 404, description = "The profile may not download, or no such device", body = ApiError),
        (status = 422, description = "`invalid`: none, too many, or not ids", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn usual_subtitles(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<UsualSubtitlesQuery>, QueryRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notARequest").into_response();
    };
    let Ok(works) = query.works.split(',').map(Uuid::parse_str).collect::<Result<Vec<_>, _>>() else {
        return failed(&DownloadError::Works);
    };
    let downloads = take!(downloads_of(&state));
    let asker = take!(asker(&state, &viewer).await);
    let device = query.device.map(|device| (device, query.from));
    match downloads.usual_subtitles(&asker, &works, query.size.size(), query.audio.as_deref(), device).await {
        Ok(usual) => Json(DownloadsUsualView { subtitles: usual.map(Into::into) }).into_response(),
        Err(err) => failed(&err),
    }
}

/// The profile's converted downloads, with their states and progress: for
/// every device, the latest asked first. A profile that manages the
/// account's downloads sees every other profile's too.
#[utoipa::path(
    get,
    path = "/conversions",
    operation_id = "list_downloads",
    tag = "playback",
    responses(
        (status = 200, description = "The downloads", body = DownloadListView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let downloads = take!(downloads_of(&state));
    let manage = take!(manages(&state, &viewer).await);
    let own = match downloads.list(viewer.profile).await {
        Ok(own) => own,
        Err(err) => return unreadable(err),
    };
    let others = if manage {
        match downloads.list_others(viewer.account, viewer.profile).await {
            Ok(others) => others,
            Err(err) => return unreadable(err),
        }
    } else {
        Vec::new()
    };
    Json(DownloadListView {
        downloads: own.into_iter().map(DownloadView::of).collect(),
        others: others
            .into_iter()
            .map(|(profile, profile_name, d)| OtherDownloadView {
                profile,
                profile_name,
                download: DownloadView::of(d),
            })
            .collect(),
    })
    .into_response()
}

/// Which downloads a cancel is for.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Coming {
    /// Only while it's still on its way to its device: one there already,
    /// or that failed, stays. Any, unless said.
    #[serde(default)]
    coming: bool,
}

/// Cancels one of the profile's converted downloads, or for a profile that
/// manages the account's downloads, any of the account's; one on a device
/// is removed from it at its next check-in.
#[utoipa::path(
    delete,
    path = "/conversions/{id}",
    operation_id = "cancel_download",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The download's id"), Coming),
    responses(
        (status = 204, description = "Cancelled"),
        (status = 400, description = "The query isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such download of the profile's", body = ApiError),
        (status = 409, description = "With `coming`, it's on its device already or it failed: it stays", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    asked: Result<Query<Coming>, QueryRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(Coming { coming })) = asked else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notARequest").into_response();
    };
    let downloads = take!(downloads_of(&state));
    let manage = take!(manages(&state, &viewer).await);
    match downloads.cancel(viewer.account, viewer.profile, manage, id, coming).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// Cancels `removed`, and `coming` where they're still on their way, as
/// [`cancel`] would for `viewer`, whose session has gone on to another
/// profile. One it can't is let be: the request it came with goes on. At
/// most 500 of each.
pub(crate) async fn cancel_all(state: AppState, viewer: Viewer, removed: Vec<Uuid>, coming: Vec<Uuid>) {
    let Some(downloads) = state.downloads.get().filter(|_| !(removed.is_empty() && coming.is_empty())) else { return };
    // Its own still go when what it manages can't be read.
    let manage = manages(&state, &viewer).await.unwrap_or(false);
    for (ids, coming) in [(removed, false), (coming, true)] {
        for id in ids.into_iter().take(500) {
            match downloads.cancel(viewer.account, viewer.profile, manage, id, coming).await {
                Ok(()) | Err(DownloadError::NotFound) => {}
                // It got there first: it stays.
                Err(DownloadError::NotNow) if coming => {}
                Err(err) => tracing::warn!("a download removed before a switch of profile wasn't canceled: {err}"),
            }
        }
    }
}

/// What a device of the account's is.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AccountDeviceKind {
    /// A browser (later, a native app): one that keeps converted
    /// downloads where `keeps_downloads` says so.
    Browser,
    /// A Jellyfin app's device: one a profile's downloads may be limited
    /// to, for the app's own downloads of files as they are. It never
    /// checks in or collects converted downloads (jellyfin.md#downloads).
    App,
}

impl AccountDeviceKind {
    /// A Jellyfin app's device, or a browser's.
    pub(crate) fn of(device: &Device) -> Self {
        if device.app.is_some() { Self::App } else { Self::Browser }
    }
}

/// A device of the account's.
#[derive(Serialize, ToSchema)]
pub(crate) struct AccountDeviceView {
    id: Uuid,
    kind: AccountDeviceKind,
    /// The app, as it names itself, for an app's device ("Swiftfin").
    app: Option<String>,
    /// As the person sees it: the name chosen for it, else its own.
    name: String,
    /// As it says it ("iPhone · Bosh app"), whatever it's been renamed.
    own_name: String,
    /// When it was last used (a tab of it in use, its last check-in, or
    /// when it last said what it is): milliseconds since 1970. Tells two
    /// of one name apart.
    seen: i64,
    /// It keeps downloads, as it says: a target for them.
    keeps_downloads: bool,
    /// It removes a download once it's watched there.
    remove_watched: bool,
    /// This profile's limits let it download to it: from it, or, with
    /// `may_send`, from another device; on an app's device, the app's
    /// downloads of files as they are.
    may_download: bool,
    /// How many downloads are on it or coming to it, and their bytes, by
    /// profile: every profile's for a manager, the asker's own first, then
    /// by name; the asker's alone for anyone else. What ends if it's
    /// removed, and the space each takes there.
    downloads: Vec<DownloadsOnDeviceView>,
}

/// One profile's downloads on a device, or coming to it.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadsOnDeviceView {
    profile: Uuid,
    /// The profile's name.
    name: String,
    count: u32,
    /// What they take there, or will once collected (those not yet
    /// converted count as nothing).
    bytes: u64,
}

impl AccountDeviceView {
    fn of(d: Device, on: &[OnDevice], may_download: bool) -> Self {
        let downloads = on
            .iter()
            .filter(|o| o.device == d.id)
            .map(|o| DownloadsOnDeviceView { profile: o.profile, name: o.name.clone(), count: o.count, bytes: o.bytes })
            .collect();
        Self {
            id: d.id,
            kind: AccountDeviceKind::of(&d),
            app: d.app,
            name: d.name,
            own_name: d.own_name,
            seen: d.seen,
            keeps_downloads: d.keeps,
            remove_watched: d.remove_watched,
            may_download,
            downloads,
        }
    }
}

/// The account's devices that keep downloads.
#[derive(Serialize, ToSchema)]
pub(crate) struct AccountDevicesView {
    /// The last seen first.
    devices: Vec<AccountDeviceView>,
    /// Whether this profile may download on any device that keeps them,
    /// rather than only on chosen ones: a device not listed yet among them.
    any_device: bool,
    /// Whether this profile sends downloads to devices other than the one
    /// it's on (those `may_download` allows).
    may_send: bool,
    /// Whether this profile manages the account's downloads and devices:
    /// sees and removes every profile's downloads, renames and removes
    /// devices, and says whether they remove downloads once watched.
    may_manage: bool,
    /// For a manager, the account's profiles that download only on
    /// chosen devices, with those devices: what removing one leaves each
    /// with. Empty for anyone else.
    chosen: Vec<ChosenDevicesView>,
}

/// A profile that downloads only on chosen devices.
#[derive(Serialize, ToSchema)]
pub(crate) struct ChosenDevicesView {
    profile: Uuid,
    /// The profile's name.
    name: String,
    /// The devices chosen, those of the account's still there.
    devices: Vec<Uuid>,
}

/// The account's profiles that download only on chosen devices, by name:
/// those a removed device is taken from. Empty where they can't be read.
async fn chosen_lists(state: &AppState, account: Uuid, known: &[Uuid]) -> Vec<ChosenDevicesView> {
    let read = async {
        let profiles = state.accounts.profile_names_in(account).await.map_err(|err| err.to_string())?;
        let ids: Vec<Uuid> = profiles.iter().map(|(id, _)| *id).collect();
        let mut chosen = state.seer.limits().chosen_devices(&ids).await.map_err(|err| err.to_string())?;
        Ok::<_, String>(
            profiles
                .into_iter()
                .filter_map(|(profile, name)| {
                    let devices = chosen.remove(&profile)?.into_iter().filter(|id| known.contains(id)).collect();
                    Some(ChosenDevicesView { profile, name, devices })
                })
                .collect(),
        )
    };
    read.await.unwrap_or_else(|err| {
        tracing::warn!("the account's chosen devices can't be read: {err}");
        Vec::new()
    })
}

/// Whether `viewer` manages the account's downloads and devices
/// (accounts.md#limits).
async fn manages(state: &AppState, viewer: &Viewer) -> Result<bool, Box<Response>> {
    Ok(downloading(state, viewer).await?.downloading.manage)
}

/// The profiles of `account` other than `profile` that manage its
/// downloads, so see `profile`'s too: none where it has no other profile,
/// or they can't be read (said in the log).
pub(crate) async fn managers_of(state: &AppState, account: Uuid, profile: Uuid) -> Vec<Uuid> {
    let others = match state.accounts.profile_ids(account).await {
        Ok(ids) => ids.into_iter().filter(|id| *id != profile).collect::<Vec<_>>(),
        Err(err) => {
            tracing::warn!("the profiles told of a download's change can't be read: {err}");
            return Vec::new();
        }
    };
    let mut managers = Vec::new();
    for other in others {
        let admin = match state.seer.who(other).await {
            Ok(who) => who.admin,
            Err(err) => {
                tracing::warn!("the profiles told of a download's change can't be read: {err}");
                continue;
            }
        };
        let viewer = Viewer { account, profile: other, admin };
        if manages(state, &viewer).await.is_ok_and(|manages| manages) {
            managers.push(other);
        }
    }
    managers
}

/// What applies to `viewer` for downloads: its limits, but an
/// administrator's profile that isn't its account's main one manages the
/// account's downloads and devices no more than any other profile there
/// does, its limits being none (accounts.md#roles); and one whose chosen
/// devices are only Jellyfin apps' neither sends nor manages, as off.
async fn downloading(state: &AppState, viewer: &Viewer) -> Result<limits::Effective, Box<Response>> {
    let mut effective = crate::profile_limits::effective(state, viewer).await?;
    if (effective.downloading.send || effective.downloading.manage)
        && only_apps(state, viewer.account, &effective).await?
    {
        (effective.downloading.send, effective.downloading.manage) = (false, false);
    }
    if viewer.admin && effective.downloading.manage {
        let who =
            state.seer.who(viewer.profile).await.map_err(|err| Box::new(crate::profile_limits::unreadable(err)))?;
        effective.downloading.manage = who.is_main();
    }
    Ok(effective)
}

/// 403 for a profile that doesn't manage the account's downloads and
/// devices (`details.reason`: `not_manager`).
async fn may_manage(state: &AppState, viewer: &Viewer) -> Result<(), Box<Response>> {
    if manages(state, viewer).await? {
        return Ok(());
    }
    Err(Box::new(forbidden("downloads.notManager", "not_manager")))
}

/// The account's devices: those that keep downloads (`kind: browser`),
/// the targets a download can be asked for, and Jellyfin apps' (`kind:
/// app`), which keep their own and are never targets.
#[utoipa::path(
    get,
    path = "/devices",
    operation_id = "list_devices",
    tag = "playback",
    responses(
        (status = 200, description = "The devices", body = AccountDevicesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn devices(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let downloads = take!(downloads_of(&state));
    let effective = take!(downloading(&state, &viewer).await);
    let may_manage = effective.downloading.manage;
    // A manager sees every profile's counts; the rest, their own.
    let whose = (!may_manage).then_some(viewer.profile);
    let (devices, on) = match tokio::try_join!(
        downloads.devices(viewer.account),
        downloads.on_devices(viewer.account, whose, viewer.profile)
    ) {
        Ok(both) => both,
        Err(err) => return unreadable(err),
    };
    let chosen = if may_manage {
        chosen_lists(&state, viewer.account, &devices.iter().map(|d| d.id).collect::<Vec<_>>()).await
    } else {
        Vec::new()
    };
    let devices = devices
        .into_iter()
        .map(|d| {
            let may_download = may_download(&effective, &d);
            AccountDeviceView::of(d, &on, may_download)
        })
        .collect();
    Json(AccountDevicesView {
        devices,
        any_device: allowed(&effective) && effective.downloading.devices.is_none(),
        may_send: effective.downloading.send,
        may_manage,
        chosen,
    })
    .into_response()
}

/// Whether `effective` lets a profile download on `device`: converted
/// downloads on a browser, files as they are in an app.
fn may_download(effective: &limits::Effective, device: &Device) -> bool {
    let at_all = if device.app.is_some() { effective.playing.downloads } else { allowed(effective) };
    at_all && effective.downloading.to(device.id)
}

/// One of the account's devices, whether or not it keeps downloads: the
/// browser asking, for its name under Account. Any of the account's
/// profiles may.
#[utoipa::path(
    get,
    path = "/devices/{id}",
    operation_id = "get_device",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    responses(
        (status = 200, description = "The device", body = AccountDeviceView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "The device isn't one of the account's", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn device(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let downloads = take!(downloads_of(&state));
    let effective = take!(downloading(&state, &viewer).await);
    let device = match downloads.device(viewer.account, id).await {
        Ok(Some(device)) => device,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return unreadable(err),
    };
    device_view(downloads, &viewer, &effective, device).await
}

/// `device` as `viewer` sees it: what's on it is only their own unless
/// they manage the account's downloads.
async fn device_view(
    downloads: &Downloads,
    viewer: &Viewer,
    effective: &limits::Effective,
    device: Device,
) -> Response {
    let whose = (!effective.downloading.manage).then_some(viewer.profile);
    let may_download = may_download(effective, &device);
    match downloads.on_devices(viewer.account, whose, viewer.profile).await {
        Ok(on) => Json(AccountDeviceView::of(device, &on, may_download)).into_response(),
        Err(err) => unreadable(err),
    }
}

/// What a device says it is.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountDeviceBody {
    /// As the person sees it: "iPhone, Safari". 1 to 80 characters.
    name: String,
    /// Whether it keeps downloads: the web client on a secure address with
    /// its service worker running (on iPhone and iPad, opened from the Home
    /// Screen).
    keeps_downloads: bool,
    /// The video it plays from a file it keeps, beyond the H.264 every
    /// browser does, in MP4 tagged `hvc1`: what an `original` can be of
    /// there. Left out, none.
    #[serde(default)]
    #[schema(max_items = 2)]
    decodes: Vec<DecodedVideo>,
}

/// Video a device plays from a file it keeps.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DecodedVideo {
    /// HEVC in 8 bits (Main), up to level 5.1.
    Hevc,
    /// HEVC in 10 bits (Main 10), up to level 5.1.
    Hevc10,
}

/// The names a device says, at most: each once.
const DECODES_AT_MOST: usize = 2;

/// Says what this device is called and whether it keeps downloads: it's a
/// target for downloads while it does. The id is the device's own, the one
/// it plays with.
#[utoipa::path(
    put,
    path = "/devices/{id}",
    operation_id = "set_device",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    request_body = AccountDeviceBody,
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
    body: Result<Json<AccountDeviceBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notADevice").into_response();
    };
    if body.decodes.len() > DECODES_AT_MOST {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notADevice").into_response();
    }
    let decodes = Decodes {
        hevc: body.decodes.contains(&DecodedVideo::Hevc),
        hevc10: body.decodes.contains(&DecodedVideo::Hevc10),
    };
    let downloads = take!(downloads_of(&state));
    match downloads.set_device(viewer.account, id, &body.name, body.keeps_downloads, decodes).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// The person's choices for a device: each left out stays as it is.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountDeviceChangeBody {
    /// A name of its own, at most 40 characters, spaces run together; null,
    /// empty or the device's own name goes back to the device's own. The
    /// device's `PUT` never replaces it.
    #[serde(default, deserialize_with = "crate::collections::present")]
    #[schema(value_type = Option<String>)]
    name: Option<Option<String>>,
    /// It removes a download once it's watched there; off unless set.
    remove_watched: Option<bool>,
}

/// Renames one of the account's devices, or says whether it removes
/// downloads once they're watched there. A profile that doesn't manage
/// the account's devices only renames the browser it's using: one with a
/// tab of the profile's connected to the remote socket now.
#[utoipa::path(
    patch,
    path = "/devices/{id}",
    operation_id = "change_device",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    request_body = AccountDeviceChangeBody,
    responses(
        (status = 200, description = "Changed: the device now", body = AccountDeviceView),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`not_manager`: the profile doesn't manage the account's downloads and devices, and this isn't only renaming the browser it's using", body = ApiError),
        (status = 404, description = "The device isn't one of the account's", body = ApiError),
        (status = 422, description = "The name is over 40 characters", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<AccountDeviceChangeBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "downloads.notADevice").into_response();
    };
    let downloads = take!(downloads_of(&state));
    let effective = take!(downloading(&state, &viewer).await);
    let browser = crate::remote::browser_id(viewer.account, id);
    let manage = effective.downloading.manage;
    // Any profile names the browser it's using, and changes nothing else.
    let own = body.remove_watched.is_none()
        && body.name.is_some()
        && state.targets.uses_browser(&Who { account: viewer.account, profile: viewer.profile }, browser);
    if !manage && !own {
        return forbidden("downloads.notManager", "not_manager");
    }
    // An app's device is never a browser's, whatever a socket says it is.
    if !manage {
        match downloads.device(viewer.account, id).await {
            Ok(Some(Device { app: Some(_), .. })) => return forbidden("downloads.notManager", "not_manager"),
            Ok(_) => {}
            Err(err) => return unreadable(err),
        }
    }
    let change = DeviceChange { name: body.name, remove_watched: body.remove_watched };
    let (device, naming) = match downloads.change_device(viewer.account, id, change).await {
        Ok(changed) => changed,
        Err(err) => return failed(&err),
    };
    if let Some(naming) = naming {
        let named = AccountDevice { account: viewer.account, id, app: device.app.is_some() };
        renamed(&state, named, naming).await;
    }
    device_view(downloads, &viewer, &effective, device).await
}

/// What's connected on `device`, and what plays there, is listed by its new
/// name.
async fn renamed(state: &AppState, device: AccountDevice, naming: Naming) {
    state.targets.name_device(device, naming.chosen, naming.version);
    crate::activity::device_renamed(state, device.account, device.id).await;
}

/// Removes one of the account's devices: its downloads end, those under
/// way canceled and those on it removed when it next checks in, where it's
/// added again as a new device.
#[utoipa::path(
    delete,
    path = "/devices/{id}",
    operation_id = "remove_device",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The device's own id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`not_manager`: the profile doesn't manage the account's downloads and devices", body = ApiError),
        (status = 404, description = "The device isn't one of the account's", body = ApiError),
        (status = 503, description = "Downloads aren't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let downloads = take!(downloads_of(&state));
    take!(may_manage(&state, &viewer).await);
    let removed = match remove_and_sign_out(&state, downloads, viewer.account, id).await {
        Ok(removed) => removed,
        Err(answer) => return *answer,
    };
    // Its name goes with it: should it connect again, it's new.
    let gone = AccountDevice { account: viewer.account, id, app: removed.app_device_id.is_some() };
    renamed(&state, gone, removed.naming.clone()).await;
    unchoose(&state, viewer.account, id).await;
    downloads.device_removed(removed).await;
    StatusCode::NO_CONTENT.into_response()
}

/// Removes `account`'s device `id`, and signs an app out there, as ending
/// it in Apps and devices does (jellyfin.md#downloads): both or neither, so
/// one that fails can be asked again.
async fn remove_and_sign_out(
    state: &AppState,
    downloads: &Downloads,
    account: Uuid,
    id: Uuid,
) -> Result<DeviceRemoved, Box<Response>> {
    let write = |err: db::DbError| Box::new(failed(&DownloadError::Db(err)));
    let mut tx = state.db.write().await.map_err(write)?;
    let removed = downloads.remove_device(&mut tx, account, id).await.map_err(|err| Box::new(failed(&err)))?;
    if let Some(device_id) = &removed.app_device_id {
        let ended = state.accounts.end_jellyfin_device(&mut tx, account, device_id).await;
        ended.map_err(|err| Box::new(crate::auth::error(err)))?;
    }
    tx.commit().await.map_err(|err| write(err.into()))?;
    if removed.app_device_id.is_some() {
        state.accounts.sign_ins_may_have_ended();
    }
    Ok(removed)
}

/// Takes a removed device out of each of the account's profiles' chosen
/// devices, so it's none of theirs should it come back as new
/// (accounts.md#limits). One that can't be read or written now is
/// dropped when its profile's limits are next saved.
async fn unchoose(state: &AppState, account: Uuid, device: Uuid) {
    let profiles = match state.accounts.profile_ids(account).await {
        Ok(profiles) => profiles,
        Err(err) => {
            tracing::warn!("a removed device can't be taken from its account's limits: {err}");
            return;
        }
    };
    for profile in profiles {
        let mut limits = match state.seer.limits().of(profile).await {
            Ok(limits) => limits,
            Err(err) => {
                tracing::warn!("a removed device can't be taken from a profile's limits: {err}");
                continue;
            }
        };
        let Some(chosen) = limits.download_devices.as_mut() else { continue };
        if !chosen.contains(&device) {
            continue;
        }
        chosen.retain(|id| *id != device);
        if let Err(err) = state.seer.limits().set(profile, limits).await {
            tracing::warn!("a removed device can't be taken from a profile's limits: {err}");
        }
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
    /// Keep it; with `play_until`, it plays until then.
    Keep,
    /// Remove it, and report it removed.
    Remove,
    /// Nothing: it failed or ended.
    None,
}

impl DownloadAction {
    fn of(action: Action) -> Self {
        match action {
            Action::Collect => Self::Collect,
            Action::Wait => Self::Wait,
            Action::Keep => Self::Keep,
            Action::Remove => Self::Remove,
            Action::None => Self::None,
        }
    }
}

impl DownloadFileView {
    fn of(f: Collect) -> Self {
        Self {
            attempt: f.attempt,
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
        }
    }
}

/// A download's file, to collect.
#[derive(Serialize, ToSchema)]
pub(crate) struct DownloadFileView {
    /// Discard partial data when this changes, even for the same download.
    attempt: Uuid,
    /// The file, at a keyed address that takes `Range`: no cookie needed.
    url: String,
    /// When the address ends, in milliseconds since 1970; the next
    /// check-in gives a new one.
    expires: i64,
    /// Bytes covered by these hashes. Final size only for `collect`.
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
    /// During `wait`, complete chunks to verify now. Never playable until `collect`.
    #[serde(skip_serializing_if = "Option::is_none")]
    prefix: Option<DownloadFileView>,
    /// Where this device removes downloads once watched: the position, in
    /// milliseconds, past which it counts as watched (the credits, or most
    /// of its length). Played there past it, it's removed and reported so.
    watched_from: Option<i64>,
    /// For `collect`: what the device keeps beside it to show it offline.
    about: Option<OfflineAboutView>,
    /// For `collect` and `keep`: what the profile has seen of it, for where
    /// it starts offline.
    viewing: Option<OfflineViewingView>,
}

/// What a profile has seen of a download, kept with it on its device.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct OfflineViewingView {
    /// Where the profile has got to, in milliseconds.
    resume_ms: Option<i64>,
    /// Whether the profile has watched it.
    watched: bool,
    /// Whether a queue begins it though it has that place, as the title's
    /// page says it (`begins_in_turn`).
    begins_in_turn: bool,
    /// The position past which it counts as watched, in milliseconds (the
    /// credits, or most of its length).
    watched_from_ms: Option<i64>,
}

/// What a device keeps beside a download to show it offline.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct OfflineAboutView {
    /// For an episode, its show, season and number.
    show: Option<OfflineShowView>,
    /// Its newest copy's length, in milliseconds.
    duration_ms: Option<i64>,
    /// The picture kept with it, to fetch: a film's poster; an episode's
    /// still, else its backdrop.
    picture: Option<String>,
    /// For an episode, its show's poster, to fetch.
    show_poster: Option<String>,
}

/// An episode's show, as a device keeps it.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct OfflineShowView {
    id: Uuid,
    title: String,
    season: Option<i64>,
    number: Option<i64>,
    /// The numbers of the others in its row, for two episodes in one file
    /// ("S1 E1–2").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    also_numbers: Vec<i64>,
}

/// What `profile` has seen of each of `works`, by work, but for where each
/// counts as watched, which its copy says; none where it can't be read, the
/// device keeping what it was last told.
async fn offline_viewing(
    catalog: &catalog::Catalog,
    profile: Uuid,
    access: &catalog::Access,
    works: &[Uuid],
) -> HashMap<Uuid, OfflineViewingView> {
    let read = async {
        let data = catalog.people_data(profile, works).await?;
        let begin = catalog.begin_in_turn(access, profile, &data).await?;
        let viewing = |&work: &Uuid| {
            let data = data.get(&work);
            let view = OfflineViewingView {
                resume_ms: data.and_then(|d| d.resume.as_ref()).map(|r| r.position),
                watched: data.is_some_and(|d| d.watched),
                begins_in_turn: begin.contains(&work),
                watched_from_ms: None,
            };
            (work, view)
        };
        Ok::<_, catalog::CatalogError>(works.iter().map(viewing).collect())
    };
    read.await.unwrap_or_else(|err| {
        tracing::warn!("what a profile has seen of its downloads can't be read: {err}");
        HashMap::new()
    })
}

/// What `profile`'s device keeps beside each of `works` to show it
/// offline, by work; a work that can't be read is left out, its device
/// keeping it untitled until it's told.
async fn offline_about(state: &AppState, access: &catalog::Access, works: &[Uuid]) -> HashMap<Uuid, OfflineAboutView> {
    if works.is_empty() {
        return HashMap::new();
    }
    let catalog = &state.catalog;
    let read = async {
        let (shows, durations, posters, stills, backdrops) = tokio::try_join!(
            catalog.episode_places(access, works),
            catalog.durations(access, works),
            catalog.chosen_pictures(works, "poster"),
            catalog.chosen_pictures(works, "thumb"),
            catalog.chosen_pictures(works, "backdrop"),
        )?;
        let show_ids: Vec<Uuid> = shows.values().map(|s| s.show).collect();
        let show_posters = catalog.chosen_pictures(&show_ids, "poster").await?;
        let address = crate::artwork::work_address;
        Ok::<_, catalog::CatalogError>(
            works
                .iter()
                .map(|&work| {
                    let show = shows.get(&work);
                    let picture = match show {
                        None => posters.get(&work),
                        Some(_) => stills.get(&work).or_else(|| backdrops.get(&work)),
                    };
                    let about = OfflineAboutView {
                        show: show.map(|s| OfflineShowView {
                            id: s.show,
                            title: s.show_title.clone(),
                            season: s.season,
                            number: s.number,
                            also_numbers: s.also.iter().map(|also| also.number).collect(),
                        }),
                        duration_ms: durations.get(&work).copied(),
                        picture: picture.map(|p| address(work, p)),
                        show_poster: show.and_then(|s| show_posters.get(&s.show).map(|p| address(s.show, p))),
                    };
                    (work, about)
                })
                .collect(),
        )
    };
    read.await.unwrap_or_else(|err| {
        tracing::warn!("what a device keeps beside its downloads can't be read: {err}");
        HashMap::new()
    })
}

/// Another profile's download for this device: kept here for that
/// profile alone, shown only to it. Only what keeping it needs: no title.
#[derive(Serialize, ToSchema)]
pub(crate) struct OtherCheckedInView {
    id: Uuid,
    /// Whose it is.
    profile: Uuid,
    work: Uuid,
    size: DownloadSize,
    action: DownloadAction,
    /// For `collect`.
    file: Option<DownloadFileView>,
    /// During `wait`, complete chunks to verify now. Never playable until `collect`.
    #[serde(skip_serializing_if = "Option::is_none")]
    prefix: Option<DownloadFileView>,
    /// As for the profile's own (`watched_from`).
    watched_from: Option<i64>,
    /// Its profile's offline limit, as `play_until` is the asker's.
    play_until: Option<i64>,
    /// The days its profile's offline limit gives at a time, as
    /// `offline_days` is the asker's.
    offline_days: Option<u32>,
}

/// A device's check-in.
#[derive(Serialize, ToSchema)]
pub(crate) struct CheckInView {
    /// Its downloads for the profile, the oldest asked first: collect them
    /// in that order, one at a time.
    downloads: Vec<CheckedInDownloadView>,
    /// The account's other profiles' downloads meant for this device, the
    /// oldest asked first: a device collects for every profile of its
    /// account. From this profile's session it reports them only
    /// `on_device`; failing or removing one is for its own profile's.
    others: Vec<OtherCheckedInView>,
    /// The bytes the account's other profiles' downloads take on this
    /// device, or will once collected, those waiting to be removed
    /// included: one total, for its count of its space.
    others_bytes: u64,
    /// For a profile with an offline limit: what's on the device plays
    /// until this (milliseconds since 1970), then not until a later
    /// check-in renews it. Null: as long as it's kept.
    play_until: Option<i64>,
    /// The days the profile's offline limit gives at a time, that
    /// `play_until` is counted with; null without one.
    offline_days: Option<u32>,
    /// This device removes a download once it's watched there.
    remove_watched: bool,
}

impl CheckInView {
    /// `check_in`, for `profile`, with each profile's offline limit's days,
    /// and what its device keeps beside those it's to collect.
    fn of(
        check_in: CheckIn,
        profile: Uuid,
        holders: &HashMap<Uuid, Holder>,
        about: HashMap<Uuid, OfflineAboutView>,
        viewing: HashMap<Uuid, OfflineViewingView>,
    ) -> Self {
        let days = |profile: &Uuid| holders.get(profile).and_then(|h| h.offline_days);
        Self {
            downloads: check_in
                .downloads
                .into_iter()
                .map(|c| CheckedInDownloadView {
                    about: c.collect.as_ref().and_then(|_| about.get(&c.download.work).cloned()),
                    viewing: viewing
                        .get(&c.download.work)
                        .filter(|_| matches!(c.action, Action::Collect | Action::Keep))
                        .map(|v| OfflineViewingView { watched_from_ms: c.watched_from, ..v.clone() }),
                    prefix: c.prefix.map(DownloadFileView::of),
                    download: DownloadView::of(c.download),
                    action: DownloadAction::of(c.action),
                    file: c.collect.map(DownloadFileView::of),
                    watched_from: c.watched_from.filter(|_| check_in.remove_watched),
                })
                .collect(),
            others: check_in
                .others
                .into_iter()
                .map(|o| OtherCheckedInView {
                    id: o.id,
                    profile: o.profile,
                    work: o.work,
                    size: DownloadSize::of(o.size),
                    action: DownloadAction::of(o.action),
                    prefix: o.prefix.map(DownloadFileView::of),
                    file: o.collect.map(DownloadFileView::of),
                    watched_from: o.watched_from,
                    play_until: o.play_until,
                    offline_days: days(&o.profile),
                })
                .collect(),
            others_bytes: check_in.others_bytes,
            play_until: check_in.play_until,
            offline_days: days(&profile),
            remove_watched: check_in.remove_watched,
        }
    }
}

/// A device's check-in, as it opens, comes back online or is shown: its
/// downloads for the signed-in profile, each with what to do. Those the
/// profile may no longer reach fail, and any on the device are to be
/// removed. The account's other profiles' downloads for this
/// device come too (`others`), each judged by its own profile's limits.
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
    let Some((viewer, session)) = state.auth.signed_in(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(device)) = id else { return ApiError::not_found().into_response() };
    let downloads = take!(downloads_of(&state));
    // Each profile's downloads under its own limits, whoever checks in.
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let apps = match downloads.app_ids(viewer.account).await {
        Ok(apps) => apps,
        Err(err) => return unreadable(err),
    };
    let mut holders = HashMap::from([(viewer.profile, holder(effective, &apps))]);
    let others = match downloads.others_here(viewer.account, viewer.profile, device).await {
        Ok(others) => others,
        Err(err) => return unreadable(err),
    };
    for other in others {
        let effective = take!(
            crate::profile_limits::effective(&state, &Viewer { account: viewer.account, profile: other, admin: false })
                .await
        );
        holders.insert(other, holder(effective, &apps));
    }
    let reader = |profile| prefix::reader_access(&state, viewer.account, profile, device, session, None);
    match downloads.check_in(session, viewer.account, viewer.profile, device, &holders, reader).await {
        Ok(check_in) => {
            // What was waiting here is told no more, to whichever of the
            // account's profiles is subscribed: the device collects for each
            // (notifications.md#downloads-by-web-push).
            if let Some(push) = state.push.get() {
                let profiles = state.accounts.profile_ids(viewer.account).await.unwrap_or_else(|err| {
                    tracing::warn!("an account's profiles can't be read for its notifications: {err}");
                    vec![viewer.profile]
                });
                // The profile's own subscription here ends with the sign-in
                // it checked in with.
                for profile in profiles {
                    let session = session.filter(|_| profile == viewer.profile);
                    if let Err(err) = push.checked_in(profile, device, session).await {
                        tracing::warn!("a device's check-in can't be kept for its notifications: {err}");
                    }
                }
            }
            // What the device keeps beside those it's to collect, to show them
            // offline, and what's been seen of every one.
            let works = |collect: bool| -> Vec<Uuid> {
                check_in.downloads.iter().filter(|c| !collect || c.collect.is_some()).map(|c| c.download.work).collect()
            };
            let (about, viewing) = match holders.get(&viewer.profile) {
                Some(own) => tokio::join!(async { offline_about(&state, &own.access, &works(true)).await }, async {
                    offline_viewing(&state.catalog, viewer.profile, &own.access, &works(false)).await
                }),
                None => Default::default(),
            };
            Json(CheckInView::of(check_in, viewer.profile, &holders, about, viewing)).into_response()
        }
        Err(err) => failed(&err),
    }
}

/// What applies to a profile's downloads at a check-in.
fn holder(effective: limits::Effective, apps: &HashSet<Uuid>) -> Holder {
    let allowed =
        allowed(&effective) && effective.downloading.devices.as_deref().is_none_or(|c| not_only_apps(c, apps));
    Holder { allowed, offline_days: effective.playing.offline_days, access: effective.access }
}

/// What a device says of a download.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadReportBody {
    state: DownloadReported,
    /// For `on_device`, the finished file verified by this device. Older clients omit it.
    attempt: Option<Uuid>,
}

#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DownloadReported {
    /// The whole file is on the device, its size and chunks checked.
    OnDevice,
    /// Removed, as asked or as the person did.
    Removed,
    /// It couldn't be collected, or the browser lost it on its own: it's
    /// listed failed (`device`), to be asked for again.
    Failed,
}

/// Reports a download collected, removed or failed on this device.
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
        DownloadReported::OnDevice => Reported::OnDevice(body.attempt),
        DownloadReported::Removed => Reported::Removed,
        DownloadReported::Failed => Reported::Failed,
    };
    let manage = take!(manages(&state, &viewer).await);
    match downloads.report(viewer.account, viewer.profile, manage, device, download, reported).await {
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
    if !plays.is_empty() {
        let named = crate::history::chosen_name(&state, viewer.account, device).await;
        let who = playback::Who { profile: viewer.profile, device };
        crate::history::describe_browser(&state, &headers, who, named).await;
    }
    match downloads.played_offline(viewer.profile, device, &effective.access, &plays).await {
        Ok(kept) => Json(OfflinePlaysView { kept }).into_response(),
        Err(err) => failed(&err),
    }
}

/// The download a key opens, once the profile's limits allow it still:
/// one they don't is refused, and its device told to remove the copy at
/// its next check-in. A key whose sign-in ended opens nothing: its device
/// is given another as it checks in signed in again. With what cuts its
/// file off as the sign-in ends.
async fn keyed(state: &AppState, key: &str) -> Result<(Downloads, Keyed, Cut), Box<Response>> {
    let downloads = downloads_of(state)?.clone();
    let keyed = match downloads.by_key(key).await {
        Ok(Some(keyed)) => keyed,
        Ok(None) => return Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => return Err(Box::new(unreadable(err))),
    };
    // Held before its sign-in is checked, so its end meanwhile isn't missed.
    let cut = keyed.sign_in.map_or_else(Cut::never, |sign_in| state.sent_to.to(sign_in));
    if let Some(sign_in) = keyed.sign_in
        && !state.accounts.sign_in_holds(sign_in).await.map_err(|err| Box::new(crate::auth::error(err)))?
    {
        return Err(Box::new(ApiError::not_found().into_response()));
    }
    let effective = state.seer.effective(keyed.profile, false).await.map_err(|err| Box::new(unreadable(err)))?;
    // As check-in judges it: a copy hidden for its day is kept.
    let sees = state
        .catalog
        .keeps_all(&effective.access, &[keyed.work])
        .await
        .map_err(|err| Box::new(unreadable(err)))?
        .contains(&keyed.work);
    let out_of_reach = state
        .catalog
        // A file from a copy gone, for a profile limited to some libraries,
        // isn't served: which library it came from can't be told.
        .copies_out_of_reach(&effective.access, &[keyed.copy], true)
        .await
        .map_err(|err| Box::new(unreadable(err)))?
        .contains(&keyed.copy);
    if !makes(state, keyed.account, &effective).await? || !sees || out_of_reach {
        if let Err(err) = downloads.refuse(&keyed).await {
            tracing::warn!("a download the profile may no longer reach can't be marked so: {err}");
        }
        return Err(Box::new(ApiError::not_found().into_response()));
    }
    Ok((downloads, keyed, cut))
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
    if key.matches('.').count() == 2 {
        return prefix::serve(state, method, headers, key).await;
    }
    let (downloads, keyed, cut) = take!(keyed(state, key).await);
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
        if let Err(err) = downloads.fetching(&keyed, start, start + length).await {
            tracing::warn!("a download being collected can't be marked so: {err}");
        }
        Body::from_stream(cut.guard(ReaderStream::with_capacity(file.take(length), 256 * 1024)))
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
    let (downloads, keyed, _) = take!(keyed(state, key).await);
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
pub fn percent(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
