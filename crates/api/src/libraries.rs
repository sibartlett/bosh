//! The libraries a profile sees ([catalog.md](../../../specs/catalog.md#libraries)).

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};

/// A library, as a list shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryInfo {
    id: Uuid,
    name: String,
    /// `movies`, `shows`, `music`, `audiobooks`, `podcasts` or `videos`.
    kind: String,
}

/// The libraries, in the profile's order.
#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryList {
    items: Vec<LibraryInfo>,
}

/// The libraries the profile sees, in its order. Until profiles' limits
/// (phase 1b), every profile sees every library, in the shared order.
#[utoipa::path(
    get,
    path = "/libraries",
    operation_id = "list_libraries",
    tag = "libraries",
    responses(
        (status = 200, description = "The libraries", body = LibraryList),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if state.auth.viewer(&headers).await.is_none() {
        return ApiError::unauthorized().into_response();
    }
    match state.catalog.libraries().await {
        Ok(libraries) => {
            let items = libraries
                .into_iter()
                .map(|library| LibraryInfo { id: library.id, name: library.name, kind: library.kind })
                .collect();
            Json(LibraryList { items }).into_response()
        }
        Err(err) => {
            tracing::error!("can't list the libraries: {err}");
            ApiError::new(ErrorCode::Internal, "The libraries couldn't be read.").into_response()
        }
    }
}
