//! What the web client's watching pages read (web.md#home,
//! web.md#a-works-page): Home's rows as the server composes them
//! (catalog.md#home-and-rows), and a work with its copies and what each
//! offers to choose before it plays.
//!
//! Home has Continue Watching and each library's Recently Added so far; My
//! List, Live TV and the collections administrators pin join as they come.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::CatalogError;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::artwork::PictureInfo;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{ResumeInfo, WorkInfo, cards};
use crate::play::SubtitleTrackInfo;

/// How many works Continue Watching holds.
const CONTINUE_AT_MOST: u32 = 20;
/// How many works a row of a collection holds (catalog.md#pinned-rows).
const ROW_AT_MOST: u32 = 30;

/// Home: its rows, in order, empty ones left out.
#[derive(Serialize, ToSchema)]
pub(crate) struct Home {
    rows: Vec<HomeRow>,
}

/// A row of Home.
#[derive(Serialize, ToSchema)]
pub(crate) struct HomeRow {
    /// What the row is: a list that grows, and a client skips a kind it
    /// doesn't know.
    kind: RowKind,
    /// Its title, in the request's language.
    title: String,
    /// The library whose works it holds, for a library's row: its whole
    /// list is that library.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<Uuid>,
    /// Its first works; Continue Watching's with their backdrops, where
    /// they have one, as the hero shows the first.
    items: Vec<WorkInfo>,
}

/// The kinds of Home's rows.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RowKind {
    /// Works part way through, the most recent first.
    ContinueWatching,
    /// A library's works, the latest to arrive first.
    RecentlyAdded,
}

/// Home's rows for the signed-in profile (catalog.md#home-and-rows):
/// Continue Watching, then each library's Recently Added, in the
/// libraries' order. Rows with nothing in them are left out.
#[utoipa::path(
    get,
    path = "/home",
    operation_id = "get_home",
    tag = "libraries",
    responses(
        (status = 200, description = "Home's rows", body = Home),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn home(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    match rows(&state, viewer.profile).await {
        Ok(rows) => Json(Home { rows }).into_response(),
        Err(err) => internal(&err),
    }
}

async fn rows(state: &AppState, profile: Uuid) -> Result<Vec<HomeRow>, CatalogError> {
    let mut rows = Vec::new();
    let resumable = state.catalog.resumable(profile, CONTINUE_AT_MOST).await?;
    let mut found = state.catalog.work_summaries(&resumable).await?;
    let works = resumable.iter().filter_map(|id| found.remove(id)).collect();
    let items = cards(state, profile, works, true).await?;
    if !items.is_empty() {
        rows.push(HomeRow { kind: RowKind::ContinueWatching, title: "Continue Watching".into(), library: None, items });
    }
    for library in state.catalog.libraries().await? {
        let works = state.catalog.recently_added(library.id, ROW_AT_MOST).await?;
        let items = cards(state, profile, works, false).await?;
        if !items.is_empty() {
            rows.push(HomeRow {
                kind: RowKind::RecentlyAdded,
                title: format!("Recently Added in {}", library.name),
                library: Some(library.id),
                items,
            });
        }
    }
    Ok(rows)
}

/// A work, as its page shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkDetail {
    id: Uuid,
    /// `movie`, `show`, `artist`, `book`, `podcast` or `video_group`.
    kind: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    /// Its title in its own language, once matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// `provider` once matched online, `unidentified` while it's titled
    /// as its files' names say, or `owners_own`.
    origin: String,
    /// Whether one of its copies plays now.
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backdrop: Option<PictureInfo>,
    /// The first library it's in, in the libraries' order: where its page
    /// goes back to.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<WorkLibrary>,
    /// Whether the profile has watched it.
    watched: bool,
    /// Where the profile may resume it, if anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<ResumeInfo>,
    /// How long it runs: its newest copy's duration that's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Its copies, newest first.
    copies: Vec<CopyInfo>,
}

/// A library a work is in.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkLibrary {
    id: Uuid,
    name: String,
    kind: String,
}

/// A copy of a work, with what it offers to choose before it plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct CopyInfo {
    /// What a play request's `copy` names.
    id: Uuid,
    /// Its edition (`Director's Cut`), if it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    edition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Whether it plays now: every file of it there, and readable.
    available: bool,
    /// Its picture's size, once known.
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg` or `dolby_vision`, once read.
    #[serde(skip_serializing_if = "Option::is_none")]
    dynamic_range: Option<String>,
    /// Its audio tracks; none until it's read.
    audio_tracks: Vec<AudioTrackInfo>,
    /// Its subtitle tracks, in the file and beside it.
    subtitle_tracks: Vec<SubtitleTrackInfo>,
    /// The file's default audio, by stream index: what plays unless
    /// another is asked for, where the device plays it (one that can't
    /// may get another as it plays).
    #[serde(skip_serializing_if = "Option::is_none")]
    audio: Option<i64>,
    /// The subtitles that show unless others are asked for: the profile's
    /// choice for the work, else the file's flags. Null for none.
    subtitles: Option<i64>,
}

/// An audio track of a copy.
#[derive(Serialize, ToSchema)]
pub(crate) struct AudioTrackInfo {
    /// Its stream index: what a play request's `audio` names.
    id: i64,
    /// FFprobe's name: `aac`, `ac3`, `eac3`, `truehd`, `dts`…
    codec: String,
    /// As the file names it (`eng`, `fre`…); null when undetermined.
    language: Option<String>,
    title: Option<String>,
    channels: Option<i64>,
    /// The file marks it to play.
    default: bool,
}

/// A work with its copies, and the profile's place in it.
#[utoipa::path(
    get,
    path = "/works/{id}",
    operation_id = "get_work",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "The work", body = WorkDetail),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    match detail(&state, viewer.profile, id).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

async fn detail(state: &AppState, profile: Uuid, id: Uuid) -> Result<Option<WorkDetail>, CatalogError> {
    let catalog = &state.catalog;
    let Some(work) = catalog.work_to_play(id).await? else {
        return Ok(None);
    };
    let Some(facts) = catalog.work_facts(&[id]).await?.remove(&id) else {
        return Ok(None);
    };
    let data = catalog.people_data(profile, &[id]).await?.remove(&id).unwrap_or_default();
    let chosen = catalog.subtitles_chosen(profile, id).await?;
    let library = catalog.libraries_of(id).await?.into_iter().next();
    let copies: Vec<CopyInfo> = work
        .copies
        .iter()
        .map(|copy| {
            let offer = playback::offered::offer(copy, chosen.clone());
            CopyInfo {
                id: copy.id,
                edition: copy.edition.clone(),
                duration_ms: copy.duration,
                available: copy.reachable(),
                width: offer.width,
                height: offer.height,
                dynamic_range: offer.dynamic_range,
                audio_tracks: offer
                    .audio
                    .into_iter()
                    .map(|a| AudioTrackInfo {
                        id: a.index,
                        codec: a.codec,
                        language: a.language,
                        title: a.title,
                        channels: a.channels,
                        default: a.default,
                    })
                    .collect(),
                subtitle_tracks: offer.subtitles.iter().map(SubtitleTrackInfo::from).collect(),
                audio: offer.audio_plays,
                subtitles: offer.subtitles_show,
            }
        })
        .collect();
    Ok(Some(WorkDetail {
        id: work.id,
        kind: work.kind,
        title: work.title,
        year: work.year,
        original_title: facts.original_title,
        summary: facts.summary,
        origin: facts.origin,
        available: copies.iter().any(|c| c.available),
        poster: catalog.chosen_picture(id, "poster").await?.map(|p| PictureInfo::new(id, p)),
        backdrop: catalog.chosen_picture(id, "backdrop").await?.map(|p| PictureInfo::new(id, p)),
        library: library.map(|l| WorkLibrary { id: l.id, name: l.name, kind: l.kind }),
        watched: data.watched,
        resume: data.resume.map(ResumeInfo::from),
        duration_ms: work.copies.iter().find_map(|c| c.duration),
        copies,
    }))
}

fn internal(err: &CatalogError) -> Response {
    tracing::error!("the catalog can't be read: {err}");
    ApiError::new(ErrorCode::Internal, "The catalog couldn't be read.").into_response()
}
