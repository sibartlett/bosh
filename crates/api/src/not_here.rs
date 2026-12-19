//! Titles that aren't here (automation.md#titles-that-arent-here): movies
//! and shows the server has no copy of, as TMDB references, for a profile
//! that may be shown them ([`shown`]): Search everywhere, a title's page
//! and its poster, and My List holding one. A person's other work and More
//! like this give them too ([`card`]), in the people and related routes.
//!
//! A title the server has, whether or not the profile sees it, is never
//! given as one that isn't here: TMDB's ids are matched to works first.
//! None of this reaches the Jellyfin-compatible API.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::TitleNotHere;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::artwork::{PictureQuery, serve_blob};
use crate::error::{ApiError, ErrorCode};
use crate::my_list::{ListChange, ListState};
use crate::works::internal;
use crate::{AppState, Viewer};

/// A title that isn't here, as a card shows it: a work's card without the
/// library, marked by its kind and TMDB's id.
#[derive(Serialize, ToSchema)]
pub(crate) struct NotHereCard {
    /// `movie` or `show`.
    kind: String,
    /// TMDB's id for it: its page's address, and what a request names.
    tmdb: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    /// Its poster, through the server; none when TMDB has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<NotHerePoster>,
}

/// Where a title's poster is, through the server.
#[derive(Serialize, ToSchema)]
pub(crate) struct NotHerePoster {
    /// Where to fetch it; with `v` once it's been fetched, kept a year.
    address: String,
    /// Its SHA-256, once it's been fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
}

/// A title as a card shows it.
pub(crate) fn card(title: TitleNotHere) -> NotHereCard {
    let poster = title.has_poster.then(|| {
        let address = format!("/api/v1/not-here/{}/{}/poster", title.kind, title.tmdb);
        match title.poster {
            Some(hash) => NotHerePoster { address: format!("{address}?v={hash}"), hash: Some(hash) },
            None => NotHerePoster { address, hash: None },
        }
    });
    NotHereCard { kind: title.kind, tmdb: title.tmdb, title: title.title, year: title.year, poster }
}

/// Whether `viewer`, with `access`, is shown titles that aren't here: a
/// profile whose access is the whole server (every library, and no age or
/// label limit of its own or its main profile's), that may request, once a
/// library takes requests (a Radarr or Sonarr connection its import target).
pub(crate) async fn shown(state: &AppState, viewer: &Viewer, access: &catalog::Access) -> Result<bool, Box<Response>> {
    Ok(!shown_kinds(state, viewer, access).await?.is_empty())
}

/// The kinds of titles that aren't here (`movie`, `show`) `viewer` is
/// shown, by [`shown`]'s rule: those a library it sees takes requests for;
/// none when it isn't shown them.
pub(crate) async fn shown_kinds(
    state: &AppState,
    viewer: &Viewer,
    access: &catalog::Access,
) -> Result<Vec<&'static str>, Box<Response>> {
    if !access.is_everything() || !crate::requests::may(state, viewer).await? {
        return Ok(Vec::new());
    }
    let places = crate::requests::places(state, viewer.profile, access).await?;
    let mut kinds: Vec<&str> = places
        .iter()
        .map(|p| match p.kind {
            automation_api::Kind::Movies => "movie",
            automation_api::Kind::Shows => "show",
        })
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    Ok(kinds)
}

/// Whether TMDB is connected; taken as connected when that can't be read.
pub(crate) async fn tmdb_connected(state: &AppState) -> bool {
    match metadata::provider(&state.connections).await {
        Ok(provider) => provider.is_some(),
        Err(err) => {
            tracing::warn!("whether TMDB is connected can't be read: {err}");
            true
        }
    }
}

/// [`shown`], on a page that gives them beside what's here: what can't be
/// read is logged, and the page shows what's here alone.
pub(crate) async fn shown_beside(state: &AppState, viewer: &Viewer, access: &catalog::Access) -> bool {
    match shown(state, viewer, access).await {
        Ok(shown) => shown,
        Err(_) => {
            tracing::warn!("whether a profile is shown titles that aren't here can't be told: shown none");
            false
        }
    }
}

/// The viewer, when it's shown titles that aren't here: 404 for one that
/// isn't, as if there were none.
async fn shown_viewer(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    let (viewer, access) = crate::profile_limits::viewer_and_access(state, headers).await?;
    if shown(state, &viewer, &access).await? {
        Ok(viewer)
    } else {
        Err(Box::new(ApiError::not_found().into_response()))
    }
}

/// A title's kind and TMDB's id, from its address: `None` for any other.
fn title_key(path: Result<Path<(String, String)>, PathRejection>) -> Option<(String, String)> {
    let Ok(Path((kind, tmdb))) = path else { return None };
    (matches!(kind.as_str(), "movie" | "show") && is_tmdb_id(&tmdb)).then_some((kind, tmdb))
}

/// Whether `tmdb` is written as TMDB writes its ids: digits, with no
/// leading zero, which no kept id has.
pub(crate) fn is_tmdb_id(tmdb: &str) -> bool {
    !tmdb.is_empty() && tmdb.len() <= 12 && tmdb.bytes().all(|b| b.is_ascii_digit()) && !tmdb.starts_with('0')
}

/// 409 for a title that's here, naming its work, when the profile sees
/// it; else 404.
async fn here(state: &AppState, viewer: &Viewer, kind: &str, tmdb: &str) -> Result<(), Box<Response>> {
    let found = state.catalog.work_by_tmdb(kind, tmdb).await.map_err(|err| Box::new(internal(&err)))?;
    let Some(work) = found else { return Ok(()) };
    if crate::profile_limits::seen(state, viewer, work).await.is_ok() {
        return Err(Box::new(
            ApiError::new(ErrorCode::Conflict, "notHere.here")
                .with_details(serde_json::json!({ "work": work }))
                .into_response(),
        ));
    }
    Err(Box::new(ApiError::not_found().into_response()))
}

/// What asking TMDB came to, as an answer.
pub(crate) fn provider_failed(err: &metadata::not_here::NotHereError) -> Response {
    use metadata::not_here::NotHereError;
    match err {
        NotHereError::NoProvider => ApiError::new(ErrorCode::Unavailable, "notHere.noTmdb").into_response(),
        NotHereError::Catalog(err) => internal(err),
        NotHereError::Connections(err) => crate::connections::unreadable(err),
        err => {
            tracing::info!("TMDB can't be asked about titles that aren't here: {err}");
            ApiError::new(ErrorCode::Unavailable, "notHere.tmdbUnreachable").into_response()
        }
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct EverywhereQuery {
    /// What to find, 1 to 200 characters.
    q: String,
}

/// Titles that aren't here.
#[derive(Serialize, ToSchema)]
pub(crate) struct NotHereList {
    /// In TMDB's order.
    items: Vec<NotHereCard>,
}

/// Search everywhere: movies and shows TMDB finds for `q` that aren't
/// here, in its order. Only now is the query sent to TMDB, once each time;
/// the libraries' own results are `/search`'s.
#[utoipa::path(
    get,
    path = "/search/everywhere",
    operation_id = "search_everywhere",
    tag = "libraries",
    params(EverywhereQuery),
    responses(
        (status = 200, description = "What TMDB found that isn't here", body = NotHereList),
        (status = 400, description = "`q` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile isn't shown titles that aren't here", body = ApiError),
        (status = 503, description = "There's no TMDB connection, or TMDB can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<EverywhereQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let q = match &query {
        Ok(Query(query)) => query.q.trim(),
        Err(_) => "",
    };
    if q.is_empty() || q.chars().count() > catalog::QUERY_AT_MOST {
        return ApiError::new(ErrorCode::BadRequest, "notHere.badQuery").into_response();
    }
    if !take!(shown(&state, &viewer, &access).await) {
        return ApiError::new(ErrorCode::Forbidden, "notHere.notShown").into_response();
    }
    let found = match metadata::not_here::search(&state.catalog, &state.connections, q).await {
        Ok(found) => found,
        Err(err) => return provider_failed(&err),
    };
    let keys: Vec<(&str, &str)> = found.iter().map(|(kind, tmdb)| (kind.as_str(), tmdb.as_str())).collect();
    match state.catalog.titles_not_here(&keys).await {
        Ok(titles) => Json(NotHereList { items: titles.into_iter().map(card).collect() }).into_response(),
        Err(err) => internal(&err),
    }
}

/// A title that isn't here, as its page shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct NotHerePage {
    #[serde(flatten)]
    card: NotHereCard,
    /// Its first release, `YYYY-MM-DD`; a show's first episode's.
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    /// A show's seasons, by number, specials left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    seasons: Option<Vec<u32>>,
    /// Whether it's in the profile's My List.
    my_list: bool,
}

/// A title that isn't here, for its page: fetched from TMDB when it isn't
/// kept, or was over a week ago, or a show's seasons aren't known. `409`
/// naming the work when the server has it and the profile sees it.
#[utoipa::path(
    get,
    path = "/not-here/{kind}/{tmdb}",
    operation_id = "get_title_not_here",
    tag = "libraries",
    params(
        ("kind" = String, Path, description = "`movie` or `show`"),
        ("tmdb" = String, Path, description = "TMDB's id for it"),
    ),
    responses(
        (status = 200, description = "The title", body = NotHerePage),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such title for the profile", body = ApiError),
        (status = 409, description = "It's here: `details.work` is its work", body = ApiError),
        (status = 503, description = "It isn't kept, and TMDB can't be asked now", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
) -> Response {
    let viewer = take!(shown_viewer(&state, &headers).await);
    let Some((kind, tmdb)) = title_key(path) else {
        return ApiError::not_found().into_response();
    };
    take!(here(&state, &viewer, &kind, &tmdb).await);
    let title = match metadata::not_here::fetch_title(&state.catalog, &state.connections, &kind, &tmdb).await {
        Ok(Some(title)) => title,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return provider_failed(&err),
    };
    let my_list = match state.catalog.title_listed(viewer.profile, &kind, &tmdb).await {
        Ok(listed) => listed,
        Err(err) => return internal(&err),
    };
    let (date, overview, seasons) = (title.date.clone(), title.overview.clone(), title.seasons.clone());
    Json(NotHerePage { card: card(title), date, overview, seasons, my_list }).into_response()
}

/// A title's poster, as TMDB has it, or made smaller as `width` asks:
/// fetched by the server the first time it's asked for, never by the
/// browser from TMDB.
#[utoipa::path(
    get,
    path = "/not-here/{kind}/{tmdb}/poster",
    operation_id = "get_title_not_here_poster",
    tag = "libraries",
    params(
        ("kind" = String, Path, description = "`movie` or `show`"),
        ("tmdb" = String, Path, description = "TMDB's id for it"),
        PictureQuery,
    ),
    responses(
        (status = 200, description = "The poster", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The poster is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such title for the profile, or no poster of it now", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn poster(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    take!(shown_viewer(&state, &headers).await);
    let Some((kind, tmdb)) = title_key(path) else {
        return ApiError::not_found().into_response();
    };
    let (Some(blobs), Some(http)) = (state.blobs.get(), state.pictures()) else {
        return ApiError::not_found().into_response();
    };
    match metadata::not_here::poster(&state.catalog, blobs, http, &kind, &tmdb).await {
        Ok(Some(hash)) => serve_blob(&state, &headers, &hash, &PictureQuery::of(query)).await,
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Puts a title that isn't here in the signed-in profile's My List, or
/// takes it out. Once it's here, its work is in My List in its place,
/// keeping when it was added. `409` naming the work when it's here already.
/// Put in, it's fetched from TMDB first when it isn't kept, or is due, as
/// its page would be.
#[utoipa::path(
    put,
    path = "/not-here/{kind}/{tmdb}/my-list",
    operation_id = "set_title_not_here_in_my_list",
    tag = "libraries",
    params(
        ("kind" = String, Path, description = "`movie` or `show`"),
        ("tmdb" = String, Path, description = "TMDB's id for it"),
    ),
    request_body = ListChange,
    responses(
        (status = 200, description = "Changed", body = ListState),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such title for the profile", body = ApiError),
        (status = 409, description = "It's here: `details.work` is its work", body = ApiError),
        (status = 422, description = "My List holds as many titles that aren't here as it may", body = ApiError),
        (status = 503, description = "Put in, it isn't kept, and TMDB can't be asked now", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_listed(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
    request: Result<Json<ListChange>, JsonRejection>,
) -> Response {
    let viewer = take!(shown_viewer(&state, &headers).await);
    let Some((kind, tmdb)) = title_key(path) else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "myList.notAChange").into_response();
    };
    take!(here(&state, &viewer, &kind, &tmdb).await);
    // It's fetched and kept first, as its page would be (a title no list
    // has named yet isn't kept): My List shows what it holds as kept.
    if request.listed {
        match metadata::not_here::fetch_title(&state.catalog, &state.connections, &kind, &tmdb).await {
            Ok(Some(_)) => {}
            Ok(None) => return ApiError::not_found().into_response(),
            Err(err) => return provider_failed(&err),
        }
    }
    match state.catalog.set_title_listed(viewer.profile, &kind, &tmdb, request.listed).await {
        Ok(Some(changed)) => Json(ListState::new(changed)).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => ApiError::refused_or(&err, || internal(&err)),
    }
}
