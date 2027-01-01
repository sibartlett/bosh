//! Needs a match ([scanning.md](../../../specs/scanning.md#needs-a-match)),
//! for administrators: the movies and shows a search couldn't match on its own, each
//! with its path, what its name says, and its best candidates with their
//! posters, years and why they scored as they did; and making one the
//! owner's own. Beside them, the close calls: matches taken without a
//! clear lead (a movie's per copy, a show's whole), with what settled each
//! and the runners-up, until the owner fixes the match (a work page's Fix
//! the match), chooses another for the copy, or says it's right.
//!
//! Searching again, entering an id and choosing are shared with a work
//! page's Fix the match: `/metadata/candidates` and `/works/{id}/match`
//! ([`crate::manage`]), which takes the works named alike in the same
//! folder too, when asked.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{Closed, Waiting};
use context::time::rfc3339;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::manager;
use crate::manage::CandidateInfo;
use crate::paging;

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
    /// TheTVDB's, a show's alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    tvdb_id: Option<i64>,
}

/// Where a work is kept, by its first file at `path` under `root`, and what
/// that says of it: a movie's file and its name; a show's folder and its
/// name there, or its first file's path where that alone says which show it is.
fn named(state: &AppState, show: bool, root: &str, path: &str) -> (String, ParsedName) {
    let max_year = context::time::max_year(state.context.clock().now());
    if show {
        let name = scan::episodes::parse_episode_in(root, path, max_year);
        // Without a folder of its own, the location is the show, unless its
        // file says which it is: then others may be kept there too.
        let own_name = !scan::episodes::parse_episode(path, max_year).show.is_empty();
        let by_file = name.show_folder.is_empty() && own_name;
        let kept = if by_file { whole_path(root, path) } else { show_path(root, &name.show_folder) };
        let parsed = ParsedName {
            year: name.year,
            edition: None,
            part: None,
            tmdb_id: name.tmdb_id,
            imdb_id: name.imdb_id,
            tvdb_id: name.tvdb_id,
            title: name.show,
        };
        return (kept, parsed);
    }
    let name = scan::names::parse_movie(path, max_year);
    let parsed = ParsedName {
        title: name.title,
        year: name.year,
        edition: name.edition,
        part: name.part,
        tmdb_id: name.tmdb_id,
        imdb_id: name.imdb_id,
        tvdb_id: None,
    };
    (whole_path(root, path), parsed)
}

/// The whole path of a show kept in `folder` of a location's `root`:
/// without a folder of its own, the location is the show.
pub fn show_path(root: &str, folder: &str) -> String {
    if folder.is_empty() { root.to_owned() } else { whole_path(root, folder) }
}

/// A work waiting for a match: a movie, or a show, whole.
#[derive(Serialize, ToSchema)]
pub(crate) struct WaitingInfo {
    /// The work's id: it's in its library meanwhile, titled as its files'
    /// names say, and plays like any other.
    id: Uuid,
    /// `movie` or `show`. More may come.
    kind: String,
    library: LibraryName,
    /// As its files' names say.
    title: String,
    year: Option<i64>,
    /// Its first file, by its whole path; a show's folder, where it has one.
    path: String,
    /// What that file's name, or that folder's, says.
    parsed: ParsedName,
    /// How many files its copies in that library have; a show's, its
    /// episodes'.
    files: i64,
    /// When the provider was last asked.
    tried: String,
    /// The best candidates, best first; none when the provider found
    /// nothing like it.
    candidates: Vec<CandidateInfo>,
    /// How many other movies waiting are in the same folder, named alike: a
    /// choice can be theirs too. None for a show.
    alike: usize,
    /// What it waits for besides the owner's choice: `provider` while no
    /// metadata provider is set up (Settings → Connections), so nothing
    /// looks it up. More may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_for: Option<&'static str>,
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

/// Whether `root` is a location's on Windows. Only one there starts with a
/// drive or a share (`\\nas`, or `//nas` if typed so: elsewhere a root has
/// one `/`), and only there does a backslash part names.
fn on_windows(root: &str) -> bool {
    !root.starts_with('/') || root.starts_with("//")
}

/// The whole path of a file, for showing: its location's `root` and its
/// `path` there ([`path_in`]).
pub fn whole_path(root: &str, path: &str) -> String {
    if on_windows(root) {
        return format!("{}\\{}", root.trim_end_matches(['\\', '/']), path_in(root, path));
    }
    format!("{}/{path}", root.trim_end_matches('/'))
}

/// A file's `path` in its location, for showing: it's kept with `/` between
/// its names whatever the system, and written as the `root`'s writes paths.
pub fn path_in(root: &str, path: &str) -> String {
    if on_windows(root) { path.replace('/', "\\") } else { path.to_owned() }
}

fn info(state: &AppState, waiting: Waiting, waiting_for: Option<&'static str>) -> WaitingInfo {
    let show = waiting.work.kind == "show";
    let (path, parsed) = named(state, show, &waiting.root, &waiting.path);
    let provider = waiting.provider.clone();
    WaitingInfo {
        id: waiting.work.id,
        kind: waiting.work.kind,
        library: LibraryName { id: waiting.library, name: waiting.library_name },
        title: waiting.work.title,
        year: waiting.work.year,
        path,
        parsed,
        files: waiting.files,
        tried: rfc3339(waiting.tried),
        candidates: waiting.candidates.into_iter().map(|c| CandidateInfo::kept(&provider, show, c)).collect(),
        alike: waiting.alike.len(),
        waiting_for,
    }
}

/// The movies and shows waiting for a match, in every library or one, newest first,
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
    extensions(("x-access" = json!("manager_session"))),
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
    let (limit, after) = take!(page_of(&query));
    match state.catalog.waiting_works_after(query.library, after, limit).await {
        Ok(list) => {
            // Nothing looks them up without a metadata provider.
            let none = list.items.is_empty() || crate::not_here::tmdb_connected(&state).await;
            let waiting_for = (!none).then_some("provider");
            Json(WaitingList {
                total: list.total,
                next: list.next.map(|(at, id)| paging::write_keys(id, &at)),
                items: list.items.into_iter().map(|w| info(&state, w, waiting_for)).collect(),
            })
            .into_response()
        }
        Err(err) => internal(&err.to_string()),
    }
}

/// A match taken by a close call (scanning.md#needs-a-match): a movie's
/// copy, or a show.
#[derive(Serialize, ToSchema)]
pub(crate) struct CloseCallInfo {
    /// The close call's id: what `…/close-calls/{call}/right` and
    /// `…/close-calls/{call}/match` take.
    call: Uuid,
    /// The work's id: it plays and browses as matched.
    id: Uuid,
    library: LibraryName,
    /// Its title and year, as matched.
    title: String,
    year: Option<i64>,
    /// The copy's first file, by its whole path, or a show's folder, when it
    /// has a file.
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    /// What that file's name, or that folder's, says.
    #[serde(skip_serializing_if = "Option::is_none")]
    parsed: Option<ParsedName>,
    /// When it was matched.
    matched: String,
    /// What settled it: `score` (it scored best, but not by much),
    /// `runtime` (only its runtime is near the copy's), `accents` (only its
    /// title is spelled as the file's name is, with its accents and letters
    /// such as `ø`), `votes`, `popularity` or `order` (the provider's); or,
    /// taken by its title alone with a year more than one off
    /// (`chosen.years_off` says how far), `title` (the only one with it) or
    /// `year` (the nearest year of those with it), as well as `runtime` and
    /// the rest. More may come.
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
    // A show is matched whole, a movie by its copy.
    let show = closed.copy.is_none();
    let (path, parsed) =
        closed.root.as_deref().zip(closed.path.as_deref()).map(|(root, path)| named(state, show, root, path)).unzip();
    CloseCallInfo {
        call: closed.id,
        id: closed.work,
        library: LibraryName { id: closed.library, name: closed.library_name },
        title: closed.title,
        year: closed.year,
        path,
        parsed,
        matched: rfc3339(closed.decided),
        settled: closed.call.settled,
        chosen: CandidateInfo::kept(&provider, show, closed.call.chosen),
        runners_up: closed.call.runners_up.into_iter().map(|c| CandidateInfo::kept(&provider, show, c)).collect(),
    }
}

/// The close calls, in every library or one, the latest first, a page at a
/// time: matched, and listed for the owner to check. A movie's are each
/// copy's, in the library of its file.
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
    extensions(("x-access" = json!("manager_session"))),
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
    let (limit, after) = take!(page_of(&query));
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

/// Says a close call is right: it leaves the list, and the copy it matched
/// (a show, matched whole) keeps its match as the owner's, never
/// second-guessed by a scan or a match after; the work's other copies are
/// as they were. Fixing the match from the work's page takes it off too.
#[utoipa::path(
    post,
    path = "/libraries/close-calls/{call}/right",
    operation_id = "close_call_right",
    tag = "libraries",
    params(("call" = Uuid, Path, description = "The close call")),
    responses(
        (status = 204, description = "It's off the list"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such close call", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn close_call_right(
    State(state): State<AppState>,
    headers: HeaderMap,
    call: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(call)) = call else {
        return ApiError::not_found().into_response();
    };
    match state.catalog.close_call_right(call).await {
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

/// Another match for a close call: the movie or show a provider's id
/// names.
#[derive(Deserialize, ToSchema)]
pub(crate) struct CloseCallChoice {
    /// `tmdb`, or `imdb` (looked up on TMDB), or for a show `tvdb` too.
    provider: String,
    /// The provider's id: `949`, or `tt0113277`.
    id: String,
}

/// Chooses another match for a close call (a runner-up, or any by its id):
/// the copy it matched alone becomes that movie, as the owner's, and the
/// close call is settled. The only copy of its work, the work is matched
/// again; else the copy leaves it, and the work's other copies (and what
/// people have of it) stay as they are. A show's is the show's, matched
/// again whole, as Fix the match does. Another work that's already the one
/// named takes the copy.
#[utoipa::path(
    post,
    path = "/libraries/close-calls/{call}/match",
    operation_id = "close_call_match",
    tag = "libraries",
    params(("call" = Uuid, Path, description = "The close call")),
    request_body = CloseCallChoice,
    responses(
        (status = 204, description = "Matched, and off the list"),
        (status = 400, description = "The body isn't a match", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such close call", body = ApiError),
        (status = 409, description = "The work changed meanwhile, or is kept apart from the one named", body = ApiError),
        (status = 422, description = "The provider has no work with that id; `details.fields` says so", body = ApiError),
        (status = 503, description = "There's no provider to ask, or it can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn close_call_match(
    State(state): State<AppState>,
    headers: HeaderMap,
    call: Result<Path<Uuid>, PathRejection>,
    choice: Result<Json<CloseCallChoice>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(call)) = call else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(choice)) = choice else {
        return ApiError::new(ErrorCode::BadRequest, "manage.notAMatch").into_response();
    };
    let of = match state.catalog.close_call_of(call).await {
        Ok(Some(of)) => of,
        Ok(None) => return ApiError::new(ErrorCode::NotFound, "needsMatch.noCloseCall").into_response(),
        Err(err) => return internal(&err.to_string()),
    };
    match crate::manage::match_by_hand(&state, of.work, of.copy, false, &choice.provider, &choice.id).await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => *response,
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
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn own(
    State(state): State<AppState>,
    headers: HeaderMap,
    work: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let waiting = take!(waiting(&state, work).await);
    match state.catalog.make_owners_own(&waiting.work).await {
        Ok(true) => {
            // Every library it's in shows it, not only the one it waits in.
            let holding = state.catalog.libraries_holding(&[waiting.work.id]).await;
            let libraries = holding.map(|h| h.libraries).unwrap_or_else(|err| {
                tracing::warn!(work = %waiting.work.id, "the libraries of the owner's own work can't be read: {err}");
                vec![waiting.library]
            });
            state.hub.works_settled(&libraries);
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
    internal_error!("errors.internal", "Needs a match can't be read or written: {err}")
}
