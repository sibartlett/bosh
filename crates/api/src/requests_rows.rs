//! Requests' rows (catalog.md#requests-rows, web.md#requests-and-the-calendar):
//! rows of titles that aren't here, to request, for a profile that may
//! request them. TMDB's lists are fetched once a day by a job
//! (`metadata::tmdb_lists`); what's here and what's requested is left out
//! on every visit. A row whose list holds more than it shows (`more`)
//! has See all, its whole list ([`list`]). None of this reaches the Jellyfin-compatible API.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{RequestsRow, RequestsRowKind, RequestsRowTitle};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::Viewer;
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
    /// Whether its whole list (`GET /requests/rows/{kind}`) holds more
    /// than `titles`: its See all is offered only then.
    more: bool,
}

/// A row's whole list, for its See all.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestsList {
    kind: RowKind,
    /// Its title, in the request's language, as the row's.
    title: String,
    /// Its titles that aren't here, in the list's order: at most 100 (60
    /// of `like_requested`), and none when every one is here or requested.
    titles: Vec<RowTitle>,
    /// Whether TMDB is connected: without it an empty list says so.
    tmdb: bool,
}

/// The kinds of Requests' rows.
#[derive(Serialize, Deserialize, ToSchema)]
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
    let (viewer, kinds) = take!(viewer_and_kinds(&state, &headers).await);
    let tmdb = tmdb_connected(&state).await;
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

/// A row's whole list, for its See all (catalog.md#requests-rows): by the
/// row's rules (titles that aren't here and aren't requested, of the kinds
/// a library the profile sees takes requests for, only for a profile that
/// may request them), in the list's own order, at most 100 (60 of More
/// like what you requested), however few. Not found for a profile that
/// may not request titles that aren't here, and for a kind there isn't.
#[utoipa::path(
    get,
    path = "/requests/rows/{kind}",
    operation_id = "get_requests_list",
    tag = "automation",
    params(("kind" = String, Path, description = "The row's kind: `trending`, `popular`, `cinemas` or `like_requested`")),
    responses(
        (status = 200, description = "The row's whole list", body = RequestsList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such row, or the profile may not request titles that aren't here", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    kind: Result<Path<RowKind>, PathRejection>,
) -> Response {
    let (viewer, kinds) = take!(viewer_and_kinds(&state, &headers).await);
    let Some(Path(kind)) = kind.ok().filter(|_| !kinds.is_empty()) else {
        return ApiError::not_found().into_response();
    };
    let kind = RequestsRowKind::from(kind);
    let tmdb = tmdb_connected(&state).await;
    match state.catalog.requests_list(viewer.profile, &kinds, kind).await {
        Ok(titles) => {
            let (kind, title) = named(kind);
            let titles = titles.into_iter().map(row_title).collect();
            Json(RequestsList { kind, title: language.t(title), titles, tmdb }).into_response()
        }
        Err(err) => internal(&err),
    }
}

/// The signed-in profile, and the kinds of titles that aren't here it's
/// shown: none when it isn't shown them.
async fn viewer_and_kinds(state: &AppState, headers: &HeaderMap) -> Result<(Viewer, Vec<&'static str>), Box<Response>> {
    let (viewer, access) = crate::profile_limits::viewer_and_access(state, headers).await?;
    let kinds = crate::not_here::shown_kinds(state, &viewer, &access).await?;
    Ok((viewer, kinds))
}

/// Whether TMDB is connected; taken as connected when that can't be read.
async fn tmdb_connected(state: &AppState) -> bool {
    match metadata::provider(&state.connections).await {
        Ok(provider) => provider.is_some(),
        Err(err) => {
            tracing::warn!("whether TMDB is connected can't be read: {err}");
            true
        }
    }
}

impl From<RowKind> for RequestsRowKind {
    fn from(kind: RowKind) -> Self {
        match kind {
            RowKind::Trending => Self::Trending,
            RowKind::Popular => Self::Popular,
            RowKind::Cinemas => Self::Cinemas,
            RowKind::LikeRequested => Self::LikeRequested,
        }
    }
}

/// A row's kind as the API gives it, and its title's message.
fn named(kind: RequestsRowKind) -> (RowKind, &'static str) {
    match kind {
        RequestsRowKind::Trending => (RowKind::Trending, "requestsRows.trending"),
        RequestsRowKind::Popular => (RowKind::Popular, "requestsRows.popular"),
        RequestsRowKind::Cinemas => (RowKind::Cinemas, "requestsRows.cinemas"),
        RequestsRowKind::LikeRequested => (RowKind::LikeRequested, "requestsRows.likeRequested"),
    }
}

fn row_title(title: RequestsRowTitle) -> RowTitle {
    RowTitle { card: crate::not_here::card(title.title), out: title.out }
}

fn view(language: Lang, row: RequestsRow) -> RequestsRowView {
    let (kind, title) = named(row.kind);
    RequestsRowView {
        kind,
        title: language.t(title),
        titles: row.titles.into_iter().map(row_title).collect(),
        more: row.more,
    }
}
