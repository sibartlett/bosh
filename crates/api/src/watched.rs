//! The profile's marks on a work (catalog.md#peoples-data,
//! web.md#a-works-page, web.md#home): watched or unwatched, and taken off
//! Continue Watching, each with Undo by sending the state before it back.
//! The Jellyfin-compatible API marks by the same catalog path, so the two
//! agree; each change goes out on the event stream as `work_changed`, to
//! the profile alone.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{CatalogError, Mark, WatchedMark};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::ResumeInfo;

/// What to make a work's watched mark.
#[derive(Deserialize, ToSchema)]
pub(crate) struct WatchedChange {
    /// Watched, or not seen. Marking a work watched that already is
    /// changes nothing.
    watched: bool,
    /// Undo: an earlier answer's `undo`, sent back to put the mark exactly
    /// as it was before that change. `watched` must be what it was.
    #[serde(default)]
    restore: Option<String>,
}

/// A work's watched state for the profile, after a mark.
#[derive(Serialize, ToSchema)]
pub(crate) struct WatchedState {
    watched: bool,
    /// Where the profile may resume it now, if anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<ResumeInfo>,
    /// Its place from before it was marked watched, held: marking it
    /// unwatched makes it `resume` again.
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<ResumeInfo>,
    /// The mark before this change, to send back as `restore` with its
    /// `watched` for Undo. Opaque.
    undo: String,
    /// `watched` as it was before this change: what Undo sends.
    was_watched: bool,
}

/// Marks a work watched or unwatched for the signed-in profile, or puts
/// its mark back for Undo. A work marked watched part way through keeps
/// its place, held: off Continue Watching until it's marked unwatched or
/// played again. Marking isn't a play: history is untouched.
#[utoipa::path(
    put,
    path = "/works/{id}/watched",
    operation_id = "mark_work_watched",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = WatchedChange,
    responses(
        (status = 200, description = "Marked", body = WatchedState),
        (status = 400, description = "The body isn't a mark, or its `restore` can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn mark(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<WatchedChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "The body isn't a watched mark.").into_response();
    };
    let mark = match request.restore.as_deref() {
        None if request.watched => Mark::Watched,
        None => Mark::Unwatched,
        Some(token) => match from_undo(token) {
            Some(mark) if mark.watched == request.watched => Mark::Restore(mark),
            _ => {
                return ApiError::new(ErrorCode::BadRequest, "That Undo can't be read: mark it again instead.")
                    .into_response();
            }
        },
    };
    let catalog = &state.catalog;
    let marked = match catalog.mark_watched(viewer.profile, work, mark).await {
        Ok(Some((was, _))) => was,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return failed(&err),
    };
    match catalog.people_data(viewer.profile, &[work]).await {
        Ok(mut data) => {
            let data = data.remove(&work).unwrap_or_default();
            Json(WatchedState {
                watched: data.watched,
                resume: data.resume.map(ResumeInfo::from),
                held: data.held.map(ResumeInfo::from),
                undo: undo(marked),
                was_watched: marked.watched,
            })
            .into_response()
        }
        Err(err) => failed(&err),
    }
}

/// Whether to take a work off Continue Watching.
#[derive(Deserialize, ToSchema)]
pub(crate) struct HiddenChange {
    /// Off Continue Watching until it's played again; false puts it back
    /// (Undo).
    hidden: bool,
}

/// Whether a work is off the profile's Continue Watching, after a change.
#[derive(Serialize, ToSchema)]
pub(crate) struct HiddenState {
    hidden: bool,
    /// As it was before: what Undo sends.
    was_hidden: bool,
}

/// Takes a work off the signed-in profile's Continue Watching, without
/// marking it watched: it stays off until it's played again. Its progress
/// and watched mark stay. `hidden: false` puts it back, for Undo.
#[utoipa::path(
    put,
    path = "/works/{id}/hidden",
    operation_id = "hide_work_from_continue_watching",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = HiddenChange,
    responses(
        (status = 200, description = "Changed", body = HiddenState),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn hide(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<HiddenChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "The body isn't a change to Continue Watching.").into_response();
    };
    match state.catalog.hide_from_continue(viewer.profile, work, request.hidden).await {
        Ok(Some(was)) => Json(HiddenState { hidden: request.hidden, was_hidden: was }).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// A mark as Undo carries it: `w1.3.1795000000123`, watched or not, times
/// watched, and when last (`-` for never), to the millisecond, as a place
/// held is told from a rewatch by it.
fn undo(mark: WatchedMark) -> String {
    let last = mark.last_watched.map_or_else(|| "-".to_owned(), |t| t.to_string());
    format!("w{}.{}.{last}", u8::from(mark.watched), mark.times_watched)
}

fn from_undo(token: &str) -> Option<WatchedMark> {
    let mut parts = token.strip_prefix('w')?.split('.');
    let watched = match parts.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let times_watched: i64 = parts.next()?.parse().ok().filter(|n| *n >= 0)?;
    let last_watched = match parts.next()? {
        "-" => None,
        t => Some(t.parse::<i64>().ok().filter(|t| *t >= 0)?),
    };
    if parts.next().is_some() {
        return None;
    }
    Some(WatchedMark { watched, times_watched, last_watched })
}

fn failed(err: &CatalogError) -> Response {
    if let CatalogError::Invalid { why, .. } = err {
        return ApiError::new(ErrorCode::BadRequest, why.to_string()).into_response();
    }
    tracing::error!("a mark can't be kept: {err}");
    ApiError::new(ErrorCode::Internal, "The mark couldn't be kept.").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_reads_back_what_it_wrote() {
        for mark in [
            WatchedMark::default(),
            WatchedMark { watched: true, times_watched: 3, last_watched: Some(1_795_000_000_123) },
        ] {
            assert_eq!(from_undo(&undo(mark)), Some(mark));
        }
        for bad in ["", "w", "w2.0.-", "w1.-1.-", "w1.1.-5", "w1.1.-.x", "x1.1.-", "w1.1"] {
            assert_eq!(from_undo(bad), None, "{bad}");
        }
    }
}
