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
use catalog::{CatalogError, Mark, PeopleData, WatchedMark};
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
    /// as it was before that change. `watched` must be what it was. It's
    /// refused once the mark has changed since (another mark, a play that
    /// finished it), even back to what it was, so Undo never takes back
    /// what happened after.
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
    /// The mark is kept, but its places couldn't be read back: `resume`
    /// and `held` say nothing, so keep what was shown and ask again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    partial: bool,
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
        (status = 400, description = "The body isn't a mark", body = ApiError),
        (status = 422, description = "The `restore` can't be read, is out of date (the mark has changed since) or is out of bounds", body = ApiError),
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
        return ApiError::new(ErrorCode::BadRequest, "watched.notAMark").into_response();
    };
    let effective = take!(crate::profile_limits::seen(&state, &viewer, work).await);
    let catalog = &state.catalog;
    // An episode sharing a file with another (a double episode) is marked
    // with it: they play as one.
    let with = match catalog.played_with_seen(&effective.access, work).await {
        Ok(with) => with,
        Err(err) => return failed(&err),
    };
    let restore_many = request.restore.as_deref().filter(|t| t.contains(':'));
    if !with.is_empty() || restore_many.is_some() {
        return mark_with(&state, viewer.profile, work, &with, &request).await;
    }
    let mark = match request.restore.as_deref() {
        None if request.watched => Mark::Watched,
        None => Mark::Unwatched,
        Some(token) => match from_undo(token) {
            // One written before the count was carried: its mark may have
            // changed since, so it's refused as one that has.
            Some((mark, after, changes)) if mark.watched == request.watched => {
                Mark::Restore { mark, after, changes: changes.unwrap_or(-1) }
            }
            _ => return undo_unreadable(),
        },
    };
    let marked = match catalog.mark_watched(viewer.profile, work, mark).await {
        Ok(Some(marked)) => marked,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return failed(&err),
    };
    answer(&state, viewer.profile, work, marked.was, marked.now, undo(marked.was, marked.now, marked.changes)).await
}

/// Marks `work` and the episodes it shares a file with (`with`) together,
/// all or none, or puts their marks back: the Undo carries each one's, as
/// a season's does, `work`'s always. An Undo is refused, nothing put back,
/// once any of their marks has changed since, as a single work's is.
async fn mark_with(state: &AppState, profile: Uuid, work: Uuid, with: &[Uuid], request: &WatchedChange) -> Response {
    let together: Vec<Uuid> = std::iter::once(work).chain(with.iter().copied()).collect();
    let marks: Vec<(Uuid, Mark)> = match request.restore.as_deref() {
        None => {
            let mark = if request.watched { Mark::Watched } else { Mark::Unwatched };
            together.iter().map(|w| (*w, mark)).collect()
        }
        // One from before it shared a file: its own mark alone.
        Some(token) if !token.contains(':') => match from_undo(token) {
            Some((mark, after, changes)) if mark.watched == request.watched => {
                vec![(work, Mark::Restore { mark, after, changes: changes.unwrap_or(-1) })]
            }
            _ => return undo_unreadable(),
        },
        Some(token) => {
            let names_it = |marks: &Vec<(Uuid, Mark)>| {
                marks.iter().any(|(w, m)| {
                    *w == work && matches!(m, Mark::Restore { mark, .. } if mark.watched == request.watched)
                })
            };
            let Some(marks) = crate::show_marks::from_token(token).filter(names_it) else {
                return undo_unreadable();
            };
            // Only the works marked together.
            marks.into_iter().filter(|(w, _)| together.contains(w)).collect()
        }
    };
    let marked = match state.catalog.mark_together(profile, &marks).await {
        Ok(marked) => marked,
        Err(err) => return failed(&err),
    };
    let Some((_, own)) = marked.iter().find(|(w, _)| *w == work) else {
        return ApiError::not_found().into_response();
    };
    let (was, now) = (own.was, own.now);
    // Each half named, changed or not, so a change to either since refuses
    // the Undo.
    let token = crate::show_marks::to_token(&marked, &together);
    answer(state, profile, work, was, now, token).await
}

/// A mark's answer: the work's state as kept, read back with its places.
async fn answer(
    state: &AppState,
    profile: Uuid,
    work: Uuid,
    was: WatchedMark,
    now: WatchedMark,
    undo: String,
) -> Response {
    // Kept: it's answered, even if its place can't be read back.
    let (data, partial) = match state.catalog.people_data(profile, &[work]).await {
        Ok(mut data) => (data.remove(&work).unwrap_or_default(), false),
        Err(err) => {
            tracing::warn!("a mark's place can't be read back: {err}");
            (PeopleData { watched: now.watched, ..PeopleData::default() }, true)
        }
    };
    Json(WatchedState {
        watched: data.watched,
        resume: data.resume.map(ResumeInfo::from),
        held: data.held.map(ResumeInfo::from),
        partial,
        undo,
        was_watched: was.watched,
    })
    .into_response()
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
        return ApiError::new(ErrorCode::BadRequest, "watched.notAChange").into_response();
    };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, work).await {
        return *response;
    }
    match state.catalog.hide_from_continue(viewer.profile, work, request.hidden).await {
        Ok(Some(was)) => Json(HiddenState { hidden: request.hidden, was_hidden: was }).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// An Undo that can't be read, or doesn't name the mark it would put
/// back: refused as the catalog refuses one (422), as a value it can't use.
pub(crate) fn undo_unreadable() -> Response {
    ApiError::invalid("restore", "catalog.invalid.undoUnreadable").into_response()
}

/// The marks before and after a change, and how many times the mark had
/// changed after it, as Undo carries them: `w1.3.1795000000123.w0.0.-.4`:
/// each watched or not, times watched, and when last (`-` for never), to
/// the millisecond, as a place held is told from a rewatch by it.
pub(crate) fn undo(was: WatchedMark, after: WatchedMark, changes: i64) -> String {
    let one = |m: WatchedMark| {
        let last = m.last_watched.map_or_else(|| "-".to_owned(), |t| t.to_string());
        format!("w{}.{}.{last}", u8::from(m.watched), m.times_watched)
    };
    format!("{}.{}.{changes}", one(was), one(after))
}

/// `None` for the count of a token written before it was carried.
pub(crate) fn from_undo(token: &str) -> Option<(WatchedMark, WatchedMark, Option<i64>)> {
    let mut parts = token.split('.');
    let mut one = || -> Option<WatchedMark> {
        let watched = match parts.next()? {
            "w0" => false,
            "w1" => true,
            _ => return None,
        };
        let times_watched: i64 = parts.next()?.parse().ok().filter(|n| *n >= 0)?;
        let last_watched = match parts.next()? {
            "-" => None,
            t => Some(t.parse::<i64>().ok().filter(|t| *t >= 0)?),
        };
        Some(WatchedMark { watched, times_watched, last_watched })
    };
    let was = one()?;
    let after = one()?;
    let changes = match parts.next() {
        Some(n) => Some(n.parse().ok().filter(|n: &i64| *n >= 0)?),
        None => None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((was, after, changes))
}

pub(crate) fn failed(err: &CatalogError) -> Response {
    if let Some(refused) = ApiError::from_catalog(err) {
        return refused.into_response();
    }
    tracing::error!("a mark can't be kept: {err}");
    ApiError::new(ErrorCode::Internal, "watched.notKept").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_reads_back_what_it_wrote() {
        let watched = WatchedMark { watched: true, times_watched: 3, last_watched: Some(1_795_000_000_123) };
        for (was, after) in [(WatchedMark::default(), watched), (watched, WatchedMark::default())] {
            assert_eq!(from_undo(&undo(was, after, 4)), Some((was, after, Some(4))));
        }
        for bad in [
            "",
            "w1",
            "w2.0.-.w0.0.-.0",
            "w1.-1.-.w0.0.-.0",
            "w1.1.-5.w0.0.-.0",
            "w1.1.-.w0.0.-.x",
            "w1.1.-.w0.0.-.-1",
            "w1.1.-.w0.0.-.0.0",
            "x1.1.-.w0.0.-.0",
            "w0.0.-",
        ] {
            assert_eq!(from_undo(bad), None, "{bad}");
        }
        // Written before the count was carried.
        assert_eq!(from_undo("w0.0.-.w0.0.-"), Some((WatchedMark::default(), WatchedMark::default(), None)));
    }
}
