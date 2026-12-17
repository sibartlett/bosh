//! A work's related works, "More like this" on its page
//! (catalog.md#more-like-this, web.md#a-works-page): the catalog's one
//! ranking, which the Jellyfin-compatible API's Similar uses too, as the
//! poster cards Home's rows show.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{WorkInfo, cards};
use crate::works::internal;

/// How many a work's page lists unless asked.
const RELATED_SHOWN: u32 = 20;

/// How many related works to list.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RelatedQuery {
    /// 1 to 60; 20 unless asked.
    limit: Option<u32>,
}

/// A work's related works.
#[derive(Serialize, ToSchema)]
pub(crate) struct RelatedWorks {
    /// The best first; none for a work that isn't a movie or a show.
    items: Vec<WorkInfo>,
}

/// Movies like a movie, or shows like a show, that the profile sees, best
/// first: what TMDB recommends with it that's here, then its similar
/// titles, then the rest by what they share (a box set or collection,
/// people, genres, years).
#[utoipa::path(
    get,
    path = "/works/{id}/related",
    operation_id = "list_related_works",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id"), RelatedQuery),
    responses(
        (status = 200, description = "Its related works", body = RelatedWorks),
        (status = 400, description = "`limit` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work for the profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<RelatedQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let limit = match query {
        Ok(Query(RelatedQuery { limit: None })) => RELATED_SHOWN,
        Ok(Query(RelatedQuery { limit: Some(n) })) if (1..=catalog::LIKE_AT_MOST).contains(&n) => n,
        _ => return ApiError::new(ErrorCode::BadRequest, "related.badQuery").into_response(),
    };
    let effective = match crate::profile_limits::seen(&state, &viewer, work).await {
        Ok(effective) => effective,
        Err(response) => return *response,
    };
    let access = &effective.access;
    let like = match state.catalog.works_like(access, work, limit).await {
        Ok(like) => like,
        Err(err) => return internal(&err),
    };
    let ids: Vec<Uuid> = like.iter().map(|w| w.id).collect();
    let mut found = match state.catalog.work_summaries(access, &ids).await {
        Ok(found) => found,
        Err(err) => return internal(&err),
    };
    let works = ids.iter().filter_map(|id| found.remove(id)).collect();
    match cards(&state, viewer.profile, access, works, false).await {
        Ok(items) => Json(RelatedWorks { items }).into_response(),
        Err(err) => internal(&err),
    }
}
