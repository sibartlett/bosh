//! Needs a match ([scanning.md](../../../specs/scanning.md#needs-a-match)),
//! for administrators: the copies a search couldn't match on its own, each
//! with its path, what its name says, and its best candidates with their
//! posters, years and why they scored as they did; and making one the
//! owner's own. Beside them, the close calls: works matched without a
//! clear lead, with what settled each and the runners-up, until the owner
//! fixes the match (a work page's Fix the match) or says it's right.
//!
//! Searching again, entering an id and choosing are shared with a work
//! page's Fix the match: `/metadata/candidates` and `/works/{id}/match`
//! ([`crate::manage`]), which takes the works named alike in the same
//! folder too, when asked.

use std::time::UNIX_EPOCH;

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{Closed, Waiting};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{manager, publish};
use crate::manage::CandidateInfo;
use crate::paging;
use crate::time::rfc3339;

/// A library, as a work waiting names it.
#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryName {
    id: Uuid,
    name: String,
}

impl LibraryName {
    pub(crate) fn new(id: Uuid, name: String) -> Self {
        Self { id, name }
    }
}

/// What a file's name says (scanning.md#names).
#[derive(Serialize, ToSchema)]
pub(crate) struct ParsedName {
    title: String,
    year: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edition: Option<String>,
    /// Its disc's number, in a stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    part: Option<u32>,
    /// An id the name gave: TMDB's, then IMDb's.
    #[serde(skip_serializing_if = "Option::is_none")]
    tmdb_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    imdb_id: Option<String>,
}

/// A work waiting for a match.
#[derive(Serialize, ToSchema)]
pub(crate) struct WaitingInfo {
    /// The work's id: it's in its library meanwhile, titled as its files'
    /// names say, and plays like any other.
    id: Uuid,
    library: LibraryName,
    /// As its files' names say.
    title: String,
    year: Option<i64>,
    /// Its first file, by its whole path.
    path: String,
    /// What that file's name says.
    parsed: ParsedName,
    /// How many files its copies have.
    files: i64,
    /// When the provider was last asked.
    tried: String,
    /// The best candidates, best first; none when the provider found
    /// nothing like it.
    candidates: Vec<CandidateInfo>,
    /// How many other works waiting are in the same folder, named alike: a
    /// choice can be theirs too.
    alike: usize,
}

/// A page of the works waiting for a match, newest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct WaitingList {
    items: Vec<WaitingInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every work waiting.
    total: usize,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct WaitingQuery {
    /// Only this library's.
    library: Option<Uuid>,
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`: the page after it.
    after: Option<String>,
}

/// A page of a list the newest first: its size, and where the page before
/// ended (a time and an id).
type Page = (usize, Option<(i64, Uuid)>);

/// The page `query` asks for.
fn page_of(query: &WaitingQuery) -> Result<Page, Box<Response>> {
    let limit = paging::limit(query.limit)?;
    let after = paging::after::<i64>(query.after.as_deref())?.map(|(id, at)| (at, id));
    Ok((usize::try_from(limit).unwrap_or(usize::MAX), after))
}

pub(crate) fn whole_path(root: &str, path: &str) -> String {
    if root.ends_with('/') { format!("{root}{path}") } else { format!("{root}/{path}") }
}

/// The latest year a name's year may be, as the scanner reads names.
fn max_year(state: &AppState) -> i32 {
    let secs = state.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let years = i32::try_from(secs / 31_556_952).unwrap_or(0);
    1970_i32.saturating_add(years).saturating_add(1)
}

fn info(state: &AppState, waiting: Waiting) -> WaitingInfo {
    let name = scan::names::parse_movie(&waiting.path, max_year(state));
    let provider = waiting.provider.clone();
    WaitingInfo {
        id: waiting.work.id,
        library: LibraryName { id: waiting.library, name: waiting.library_name },
        title: waiting.work.title,
        year: waiting.work.year,
        path: whole_path(&waiting.root, &waiting.path),
        parsed: ParsedName {
            title: name.title,
            year: name.year,
            edition: name.edition,
            part: name.part,
            tmdb_id: name.tmdb_id,
            imdb_id: name.imdb_id,
        },
        files: waiting.files,
        tried: rfc3339(waiting.tried),
        candidates: waiting.candidates.into_iter().map(|c| CandidateInfo::kept(&provider, c)).collect(),
        alike: waiting.alike.len(),
    }
}

/// The copies waiting for a match, in every library or one, newest first,
/// a page at a time.
#[utoipa::path(
    get,
    path = "/libraries/needs-match",
    operation_id = "list_needs_match",
    tag = "libraries",
    params(WaitingQuery),
    responses(
        (status = 200, description = "A page of the works waiting", body = WaitingList),
        (status = 400, description = "`library` isn't an id, or `limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<WaitingQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "needsMatch.badLibrary").into_response();
    };
    let (limit, after) = match page_of(&query) {
        Ok(page) => page,
        Err(response) => return *response,
    };
    match state.catalog.waiting_works_after(query.library, after, limit).await {
        Ok(list) => Json(WaitingList {
            total: list.total,
            next: list.next.map(|(at, id)| paging::write_keys(id, &at)),
            items: list.items.into_iter().map(|w| info(&state, w)).collect(),
        })
        .into_response(),
        Err(err) => internal(&err.to_string()),
    }
}

/// A work matched by a close call (scanning.md#needs-a-match).
#[derive(Serialize, ToSchema)]
pub(crate) struct CloseCallInfo {
    /// The work's id: it plays and browses as matched.
    id: Uuid,
    library: LibraryName,
    /// Its title and year, as matched.
    title: String,
    year: Option<i64>,
    /// Its first file, by its whole path, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    /// What that file's name says.
    #[serde(skip_serializing_if = "Option::is_none")]
    parsed: Option<ParsedName>,
    /// When it was matched.
    matched: String,
    /// What settled it: `score` (it scored best, but not by much),
    /// `runtime` (only its runtime is near the copy's), `votes`,
    /// `popularity` or `order` (the provider's); or, taken by its title
    /// alone with a year more than one off (`chosen.years_off` says how
    /// far), `title` (the only one with it) or `year` (the nearest year of
    /// those with it), as well as `runtime` and the rest. More may come.
    settled: String,
    /// The candidate taken.
    chosen: CandidateInfo,
    /// The others that came near, best first.
    runners_up: Vec<CandidateInfo>,
}

/// A page of the close calls, the latest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct CloseCallList {
    items: Vec<CloseCallInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every close call.
    total: usize,
}

fn close_info(state: &AppState, closed: Closed) -> CloseCallInfo {
    let provider = closed.provider.clone();
    let parsed = closed.path.as_deref().map(|path| {
        let name = scan::names::parse_movie(path, max_year(state));
        ParsedName {
            title: name.title,
            year: name.year,
            edition: name.edition,
            part: name.part,
            tmdb_id: name.tmdb_id,
            imdb_id: name.imdb_id,
        }
    });
    CloseCallInfo {
        id: closed.work,
        library: LibraryName { id: closed.library, name: closed.library_name },
        title: closed.title,
        year: closed.year,
        path: closed.root.as_deref().zip(closed.path.as_deref()).map(|(root, path)| whole_path(root, path)),
        parsed,
        matched: rfc3339(closed.decided),
        settled: closed.call.settled,
        chosen: CandidateInfo::kept(&provider, closed.call.chosen),
        runners_up: closed.call.runners_up.into_iter().map(|c| CandidateInfo::kept(&provider, c)).collect(),
    }
}

/// The works matched by a close call, in every library or one, the latest
/// first, a page at a time: matched, and listed for the owner to check.
#[utoipa::path(
    get,
    path = "/libraries/close-calls",
    operation_id = "list_close_calls",
    tag = "libraries",
    params(WaitingQuery),
    responses(
        (status = 200, description = "A page of the close calls", body = CloseCallList),
        (status = 400, description = "`library` isn't an id, or `limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn close_calls(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<WaitingQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "needsMatch.badLibrary").into_response();
    };
    let (limit, after) = match page_of(&query) {
        Ok(page) => page,
        Err(response) => return *response,
    };
    match state.catalog.close_calls_after(query.library, after, limit).await {
        Ok(list) => Json(CloseCallList {
            total: list.total,
            next: list.next.map(|(at, id)| paging::write_keys(id, &at)),
            items: list.items.into_iter().map(|c| close_info(&state, c)).collect(),
        })
        .into_response(),
        Err(err) => internal(&err.to_string()),
    }
}

/// Says a close call is right: it leaves the list, and the work keeps its
/// match as the owner's, never second-guessed by a scan or a match after.
/// Fixing the match from the work's page takes it off too.
#[utoipa::path(
    post,
    path = "/libraries/close-calls/{work}/right",
    operation_id = "close_call_right",
    tag = "libraries",
    params(("work" = Uuid, Path, description = "The work matched by a close call")),
    responses(
        (status = 204, description = "It's off the list"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "The work has no close call", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn close_call_right(
    State(state): State<AppState>,
    headers: HeaderMap,
    work: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = work else {
        return ApiError::not_found().into_response();
    };
    match state.catalog.close_call_right(work).await {
        Ok(None) => ApiError::new(ErrorCode::NotFound, "needsMatch.noCloseCall").into_response(),
        Ok(Some(libraries)) => {
            // Its libraries' works changed: other pages showing them, and
            // the close calls, are read again, once.
            if let Some(event) = crate::events::Event::works_changed(&libraries, false) {
                state.hub.publish(event);
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(err) => internal(&err.to_string()),
    }
}

/// The work waiting, or the answer to give when it isn't.
async fn waiting(state: &AppState, work: Result<Path<Uuid>, PathRejection>) -> Result<Waiting, Box<Response>> {
    let Ok(Path(work)) = work else {
        return Err(Box::new(ApiError::not_found().into_response()));
    };
    match state.catalog.waiting_work(work).await {
        Ok(Some(waiting)) => Ok(waiting),
        Ok(None) => Err(Box::new(ApiError::new(ErrorCode::NotFound, "needsMatch.notWaiting").into_response())),
        Err(err) => Err(Box::new(internal(&err.to_string()))),
    }
}

/// Makes a work waiting the owner's own: a home video, a concert, anything
/// no provider has. It keeps the name its files gave, and isn't asked of
/// providers again.
#[utoipa::path(
    post,
    path = "/libraries/needs-match/{work}/own",
    operation_id = "own_needs_match",
    tag = "libraries",
    params(("work" = Uuid, Path, description = "The work waiting")),
    responses(
        (status = 204, description = "It's the owner's own"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "The work isn't waiting for a match", body = ApiError),
        (status = 409, description = "It changed meanwhile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own(
    State(state): State<AppState>,
    headers: HeaderMap,
    work: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let waiting = match waiting(&state, work).await {
        Ok(waiting) => waiting,
        Err(response) => return *response,
    };
    match state.catalog.make_owners_own(&waiting.work).await {
        Ok(true) => {
            publish(&state, waiting.library);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => changed(),
        Err(err) => internal(&err.to_string()),
    }
}

fn changed() -> Response {
    ApiError::new(ErrorCode::Conflict, "needsMatch.changedMeanwhile").into_response()
}

fn internal(err: &str) -> Response {
    tracing::error!("Needs a match can't be read or written: {err}");
    ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_whole_path_is_its_root_and_its_path() {
        assert_eq!(whole_path("/media/Movies", "Heat (1995)/Heat.mkv"), "/media/Movies/Heat (1995)/Heat.mkv");
        assert_eq!(whole_path("/", "Heat.mkv"), "/Heat.mkv");
    }
}
