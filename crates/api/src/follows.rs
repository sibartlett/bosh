//! Explicit follow choices belong to the signed-in profile.
use crate::{
    AppState,
    error::{ApiError, ErrorCode},
    works::internal,
};
use axum::{
    Json,
    extract::{
        Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Whether to follow a show.
#[derive(Deserialize, ToSchema)]
pub(crate) struct FollowChange {
    /// True follows and false stops, each until changed by hand. Null
    /// leaves it to My List, what's watched and recording rules.
    #[serde(default, deserialize_with = "crate::my_list::present")]
    #[schema(value_type = Option<bool>, required = true)]
    following: Option<Option<bool>>,
}

/// The profile's own choice for a show, after a change.
#[derive(Serialize, ToSchema)]
pub(crate) struct FollowState {
    /// Null with no choice of its own.
    following: Option<bool>,
    /// As it was before: what Undo sends.
    was_following: Option<bool>,
}

/// Follow a show, stop following it, or leave it to the automatic rules.
#[utoipa::path(
    put, path = "/works/{id}/follow", operation_id = "follow_show", tag = "libraries",
    params(("id" = Uuid, Path, description = "The show's id")),
    request_body = FollowChange,
    responses(
        (status = 200, description = "Choice saved", body = FollowState),
        (status = 400, description = "The body doesn't say whether to follow", body = ApiError),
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
    request: Result<Json<FollowChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(show)) = id else { return ApiError::not_found().into_response() };
    let Some(following) = request.ok().and_then(|Json(request)| request.following) else {
        return ApiError::new(ErrorCode::BadRequest, "follows.notAChoice").into_response();
    };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, show).await {
        return *response;
    }
    match state.catalog.set_following(viewer.profile, show, following).await {
        Ok(Some(was_following)) => Json(FollowState { following, was_following }).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => ApiError::refused_or(&err, || internal(&err)),
    }
}
