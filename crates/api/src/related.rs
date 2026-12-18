//! A work's related works, "More like this" on its page
//! (catalog.md#more-like-this, web.md#a-works-page): the catalog's one
//! ranking, which the Jellyfin-compatible API's Similar uses too, apart
//! from a film's box set, as the poster cards Home's rows show. The box
//! set is left out here, where Similar puts it first: the page shows it in
//! its own row, Part of.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::collections::in_order;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::WorkInfo;
use crate::works::internal;

/// How many a work's page lists unless asked.
const RELATED_SHOWN: u32 = 20;

/// How many related works to list.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RelatedQuery {
    /// 1 to 60; 20 unless asked.
    #[param(minimum = 1, maximum = 60)]
    limit: Option<u32>,
}

/// A work's related works.
#[derive(Serialize, ToSchema)]
pub(crate) struct RelatedWorks {
    /// The best first; none for a work that isn't a movie or a show.
    items: Vec<WorkInfo>,
    /// TMDB's recommendations that aren't here, in its order, after the
    /// ranking and apart from it, for a profile shown them
    /// (automation.md#titles-that-arent-here); at most `limit`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_here: Vec<crate::not_here::NotHereCard>,
}

/// Movies like a movie, or shows like a show, that the profile sees, best
/// first: what TMDB recommends with it that's here, then its similar
/// titles, then the rest by what they share (a collection, people,
/// genres, years). A film's box set is left out, as its page shows it in a
/// row of its own; a hidden one's films rank as any others. For a profile
/// shown titles that aren't here, TMDB's recommendations that aren't here
/// follow, apart: kept with the refresh's own call, and asked for again
/// when shown a week after.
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
    let effective = take!(crate::profile_limits::seen(&state, &viewer, work).await);
    let access = &effective.access;
    let like = match state.catalog.works_like(access, work, limit, catalog::BoxSetFilms::LeftOut).await {
        Ok(like) => like,
        Err(err) => return internal(&err),
    };
    let ids: Vec<Uuid> = like.iter().map(|w| w.id).collect();
    let items = match in_order(&state, viewer.profile, access, &ids).await {
        Ok(items) => items,
        Err(err) => return internal(&err),
    };
    let not_here = if crate::not_here::shown_beside(&state, &viewer, access).await {
        match recommended_not_here(&state, work, limit).await {
            Ok(not_here) => not_here,
            Err(err) => return internal(&err),
        }
    } else {
        Vec::new()
    };
    Json(RelatedWorks { items, not_here }).into_response()
}

/// Up to `limit` of `work`'s recommendations that aren't here, asked for
/// again first when they're due.
async fn recommended_not_here(
    state: &AppState,
    work: Uuid,
    limit: u32,
) -> Result<Vec<crate::not_here::NotHereCard>, catalog::CatalogError> {
    let titles = metadata::not_here::recommended(&state.catalog, &state.connections, work).await?;
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    Ok(titles.into_iter().take(limit).map(crate::not_here::card).collect())
}
