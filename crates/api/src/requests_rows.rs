//! Requests' rows (catalog.md#requests-rows, web.md#requests-and-the-calendar):
//! rows of titles that aren't here, to request, for a profile that may
//! request them. TMDB's lists are fetched once a day by a job
//! (`metadata::tmdb_lists`); what's here and what's requested is left out
//! on every visit. None of this reaches the Jellyfin-compatible API.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{RequestsRow, RequestsRowKind};
use serde::Serialize;
use utoipa::ToSchema;

use crate::AppState;
use crate::error::ApiError;
use crate::language::Lang;
use crate::not_here::NotHereCard;
use crate::works::internal;

/// Requests' rows.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestsRows {
    /// In order; none for a profile that may not request titles that
    /// aren't here, and while there's nothing to show.
    rows: Vec<RequestsRowView>,
    /// Whether TMDB is connected, which titles that aren't here come from:
    /// without it a page with no rows says so, rather than that its lists
    /// are still to come.
    tmdb: bool,
}

/// A row of titles that aren't here.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestsRowView {
    /// What the row is: a list that grows, and a client skips a kind it
    /// doesn't know.
    kind: RowKind,
    /// Its title, in the request's language.
    title: String,
    /// Its titles, 6 to 20.
    titles: Vec<RowTitle>,
}

/// The kinds of Requests' rows.
#[derive(Serialize, ToSchema)]
#[schema(as = RequestsRowKind)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RowKind {
    /// TMDB's trending this week.
    Trending,
    /// TMDB's popular movies and shows made in the server's language.
    Popular,
    /// Films coming to cinemas, the soonest first, each with `out`.
    Cinemas,
    /// TMDB's recommendations for the profile's latest requests.
    LikeRequested,
}

/// A title that isn't here, on a row.
#[derive(Serialize, ToSchema)]
#[schema(as = RequestsRowTitle)]
pub(crate) struct RowTitle {
    #[serde(flatten)]
    card: NotHereCard,
    /// When it's out, on Coming to cinemas: `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    out: Option<String>,
}

/// Requests' rows for the signed-in profile (catalog.md#requests-rows):
/// Trending this week, Popular, Coming to cinemas and More like what you
/// requested, of titles that aren't here and aren't requested, of the
/// kinds a library the profile sees takes requests for, each with at least
/// 6 titles. None for a profile that may not request titles that aren't
/// here: one whose access isn't the whole server, or that may not request.
#[utoipa::path(
    get,
    path = "/requests/rows",
    operation_id = "get_requests_rows",
    tag = "automation",
    responses(
        (status = 200, description = "Requests' rows", body = RequestsRows),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn rows(State(state): State<AppState>, language: Lang, headers: HeaderMap) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let kinds = take!(crate::not_here::shown_kinds(&state, &viewer, &access).await);
    let tmdb = match metadata::provider(&state.connections).await {
        Ok(provider) => provider.is_some(),
        Err(err) => {
            tracing::warn!("whether TMDB is connected can't be read: {err}");
            true
        }
    };
    if kinds.is_empty() {
        return Json(RequestsRows { rows: Vec::new(), tmdb }).into_response();
    }
    match state.catalog.requests_rows(viewer.profile, &kinds).await {
        Ok(rows) => {
            let rows = rows.into_iter().map(|row| view(language, row)).collect();
            Json(RequestsRows { rows, tmdb }).into_response()
        }
        Err(err) => internal(&err),
    }
}

fn view(language: Lang, row: RequestsRow) -> RequestsRowView {
    let (kind, title) = match row.kind {
        RequestsRowKind::Trending => (RowKind::Trending, "requestsRows.trending"),
        RequestsRowKind::Popular => (RowKind::Popular, "requestsRows.popular"),
        RequestsRowKind::Cinemas => (RowKind::Cinemas, "requestsRows.cinemas"),
        RequestsRowKind::LikeRequested => (RowKind::LikeRequested, "requestsRows.likeRequested"),
    };
    let titles =
        row.titles.into_iter().map(|t| RowTitle { card: crate::not_here::card(t.title), out: t.out }).collect();
    RequestsRowView { kind, title: language.t(title), titles }
}
