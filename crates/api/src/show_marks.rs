//! Marking a whole season, or a whole show, watched or unwatched
//! (web.md#a-works-page, catalog.md#next-up): its aired episodes with a copy
//! here that the profile sees, at once, with Undo. A season's mark covers its
//! episodes (Specials' its specials); a show's, its own episodes, specials
//! apart. Missing episodes are marked only by their own toggle
//! (`PUT /works/{id}/watched`), and still-to-air ones never.
//!
//! Each episode's mark is kept as a work's is, and Undo puts each back as
//! it was, leaving any whose mark has changed since (a play that finished
//! it, another mark) as it is now: Undo never takes back what happened
//! after.

use std::collections::HashSet;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{Access, Mark, Marked};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::watched::{failed, from_undo, undo};
use crate::works::internal;

/// Episodes one mark, and so one Undo, may cover: more than any show has,
/// and its Undo (85 bytes an episode at most) still fits a request's
/// body.
const UNDO_AT_MOST: usize = 12_000;

/// What to make a season's or a show's episodes' marks.
#[derive(Deserialize, ToSchema)]
pub(crate) struct EpisodesChange {
    /// Watched, or not seen: needed without `restore`, ignored with it.
    #[serde(default)]
    watched: Option<bool>,
    /// Undo: an earlier answer's `undo`, sent back to put each episode's
    /// mark back as it was before that change. An episode whose mark has
    /// changed since is left as it is now.
    #[serde(default)]
    restore: Option<String>,
}

/// An episode's mark, after a change.
#[derive(Serialize, ToSchema)]
pub(crate) struct EpisodeMark {
    id: Uuid,
    watched: bool,
}

/// What a season's or a show's mark did.
#[derive(Serialize, ToSchema)]
pub(crate) struct EpisodesMarked {
    /// The episodes it covered, in order, each with its mark now.
    episodes: Vec<EpisodeMark>,
    /// To send back as `restore` for Undo. Opaque.
    undo: String,
}

/// Marks a show's own episodes (specials apart, unless they're all it has
/// here) watched or unwatched for the signed-in profile: those aired with
/// a copy here that it sees. Or
/// puts their marks back, for Undo. Marking isn't a play: history is
/// untouched.
#[utoipa::path(
    put,
    path = "/shows/{id}/watched",
    operation_id = "mark_show_watched",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The show's id")),
    request_body = EpisodesChange,
    responses(
        (status = 200, description = "Marked", body = EpisodesMarked),
        (status = 400, description = "The body isn't a mark, its `restore` can't be read, or it covers too many episodes", body = ApiError),
        (status = 422, description = "The `restore` is out of date, or doesn't name what it would put back", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such show", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn mark_show(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<EpisodesChange>, JsonRejection>,
) -> Response {
    let Ok(Path(show)) = id else {
        return ApiError::not_found().into_response();
    };
    mark(&state, &headers, show, None, request).await
}

/// Marks a season's episodes watched or unwatched for the signed-in
/// profile ("Mark season 5 as watched"; season 0, "Mark specials as
/// watched"): those aired with a copy here that it sees. Or puts their
/// marks back, for Undo.
#[utoipa::path(
    put,
    path = "/shows/{id}/seasons/{number}/watched",
    operation_id = "mark_season_watched",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The show's id"),
        ("number" = i64, Path, description = "The season's number: 0 for specials"),
    ),
    request_body = EpisodesChange,
    responses(
        (status = 200, description = "Marked", body = EpisodesMarked),
        (status = 400, description = "The body isn't a mark, its `restore` can't be read, or it covers too many episodes", body = ApiError),
        (status = 422, description = "The `restore` is out of date, or doesn't name what it would put back", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such show or season", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn mark_season(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, i64)>, PathRejection>,
    request: Result<Json<EpisodesChange>, JsonRejection>,
) -> Response {
    let Ok(Path((show, number))) = path else {
        return ApiError::not_found().into_response();
    };
    mark(&state, &headers, show, Some(number), request).await
}

async fn mark(
    state: &AppState,
    headers: &HeaderMap,
    show: Uuid,
    season: Option<i64>,
    request: Result<Json<EpisodesChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "watched.notAMark").into_response();
    };
    let effective = take!(crate::profile_limits::effective(state, &viewer).await);
    let access = &effective.access;
    match covered(state, access, viewer.profile, show, season).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let marks: Vec<(Uuid, Mark)> = match request.restore.as_deref() {
        None => {
            let episodes = match state.catalog.episodes_to_mark(access, viewer.profile, show, season).await {
                Ok(episodes) => episodes,
                Err(err) => return internal(&err),
            };
            if episodes.len() > UNDO_AT_MOST {
                return ApiError::new(ErrorCode::BadRequest, "watched.tooMany").into_response();
            }
            let mark = match request.watched {
                Some(true) => Mark::Watched,
                Some(false) => Mark::Unwatched,
                None => return ApiError::new(ErrorCode::BadRequest, "watched.notAMark").into_response(),
            };
            episodes.into_iter().map(|e| (e, mark)).collect()
        }
        Some(token) => {
            let Some(restores) = from_token(token) else {
                return ApiError::new(ErrorCode::BadRequest, "catalog.invalid.undoUnreadable").into_response();
            };
            // Only episodes of the show (and season) it sees.
            let seen: HashSet<Uuid> = match state.catalog.show_episodes(access, viewer.profile, show).await {
                Ok(episodes) => {
                    episodes.into_iter().filter(|e| season.is_none_or(|n| e.season == n)).map(|e| e.id).collect()
                }
                Err(err) => return internal(&err),
            };
            // One gone, or hidden since, is left out: the rest go back.
            restores.into_iter().filter(|(e, _)| seen.contains(e)).collect()
        }
    };
    let marked = match state.catalog.mark_many(viewer.profile, &marks).await {
        Ok(marked) => marked,
        Err(err) => return failed(&err),
    };
    let undo = to_token(&marked, &[]);
    let episodes = marked.into_iter().map(|(id, m)| EpisodeMark { id, watched: m.now.watched }).collect();
    Json(EpisodesMarked { episodes, undo }).into_response()
}

/// The show, when `access` sees it and has the season asked for: `None` as
/// if there were none otherwise.
async fn covered(
    state: &AppState,
    access: &Access,
    profile: Uuid,
    show: Uuid,
    season: Option<i64>,
) -> Result<Option<Uuid>, catalog::CatalogError> {
    let seen = state.catalog.work_summaries(access, &[show]).await?.get(&show).is_some_and(|w| w.kind == "show");
    if !seen {
        return Ok(None);
    }
    match season {
        None => Ok(Some(show)),
        Some(number) => {
            let seasons = state.catalog.show_seasons(access, profile, show).await?;
            Ok(seasons.iter().any(|s| s.number == number).then_some(show))
        }
    }
}

/// The Undo of works marked together: each changed one (and those of
/// `always`, changed or not) as `<work>:<a work's undo>`, joined by commas.
pub(crate) fn to_token(marked: &[(Uuid, Marked)], always: &[Uuid]) -> String {
    marked
        .iter()
        .filter(|(w, m)| m.was != m.now || always.contains(w))
        .map(|(e, m)| format!("{}:{}", e.simple(), undo(m.was, m.now, m.changes)))
        .collect::<Vec<_>>()
        .join(",")
}

/// An Undo's works and the marks to put back: `None` when it can't be
/// read. Each is `<work>:<a work's undo>`, joined by commas.
pub(crate) fn from_token(token: &str) -> Option<Vec<(Uuid, Mark)>> {
    if token.is_empty() {
        return Some(Vec::new());
    }
    let mut marks = Vec::new();
    for one in token.split(',') {
        if marks.len() >= UNDO_AT_MOST {
            return None;
        }
        let (episode, rest) = one.split_once(':')?;
        let episode = Uuid::try_parse(episode).ok()?;
        // One written before the count was carried can't be told unchanged.
        let (mark, after, changes) = from_undo(rest)?;
        marks.push((episode, Mark::Restore { mark, after, changes: changes.unwrap_or(-1) }));
    }
    Some(marks)
}

#[cfg(test)]
mod tests {
    use catalog::WatchedMark;

    use super::*;

    #[test]
    fn an_undo_reads_back_its_episodes() {
        let one = Uuid::from_u128(7);
        let watched = WatchedMark { watched: true, times_watched: 1, last_watched: Some(5) };
        let token = format!("{}:{}", one.simple(), undo(WatchedMark::default(), watched, 1));
        let read = from_token(&token).unwrap();
        assert_eq!(read, vec![(one, Mark::Restore { mark: WatchedMark::default(), after: watched, changes: 1 })]);
        assert_eq!(from_token(""), Some(Vec::new()));
        for bad in ["x", "nope:w0.0.-.w0.0.-.0", &format!("{}:w9", one.simple()), &format!("{}", one.simple())] {
            assert_eq!(from_token(bad), None, "{bad}");
        }
    }
}
