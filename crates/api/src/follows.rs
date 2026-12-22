//! Explicit follow choices belong to the signed-in profile.
use crate::{AppState, error::ApiError, works::internal};
use axum::{
    extract::{Path, State, rejection::PathRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use uuid::Uuid;

/// Follow a show even after it leaves My List or its last watch expires.
#[utoipa::path(
    put, path = "/works/{id}/follow", operation_id = "follow_show", tag = "libraries",
    params(("id" = Uuid, Path, description = "The show's id")),
    responses(
        (status = 204, description = "Choice saved"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
        (status = 422, description = "Only shows can be followed", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn follow(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    change(state, headers, id, true).await
}

/// Stop following a show until the profile explicitly follows it again.
#[utoipa::path(
    delete, path = "/works/{id}/follow", operation_id = "unfollow_show", tag = "libraries",
    params(("id" = Uuid, Path, description = "The show's id")),
    responses(
        (status = 204, description = "Choice saved"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
        (status = 422, description = "Only shows can be followed", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn unfollow(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    change(state, headers, id, false).await
}

async fn change(state: AppState, headers: HeaderMap, id: Result<Path<Uuid>, PathRejection>, follow: bool) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(show)) = id else { return ApiError::not_found().into_response() };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, show).await {
        return *response;
    }
    match state.catalog.set_following(viewer.profile, show, follow).await {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => ApiError::refused_or(&err, || internal(&err)),
    }
}
