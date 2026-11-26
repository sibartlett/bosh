//! Needs a match ([scanning.md](../../../specs/scanning.md#needs-a-match)),
//! for administrators: the copies a search couldn't match on its own, each
//! with its path, what its name says, and its best candidates with their
//! posters, years and why they scored as they did; and choosing one,
//! searching again with another title or year, entering an id, or making it
//! the owner's own. A choice goes to the works named alike in the same
//! folder too, when asked.
//!
//! These act only on works waiting here. Matching a work already matched
//! (a work page's "Fix the match") would use the same matcher
//! ([`metadata::Matcher::choose`]), unmatching it first.

use std::time::UNIX_EPOCH;

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{MatchCandidate, Waiting, Written};
use jobs::Class;
use metadata::picture::Format;
use metadata::{Chosen, MatchError, Matcher, Searched};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::artwork::{IMMUTABLE, PictureBytes, answer};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, invalid, publish};
use crate::time::rfc3339;

/// The most characters a title searched for may have.
const TITLE_AT_MOST: usize = 500;
/// The most characters an id entered may have.
const ID_AT_MOST: usize = 32;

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

/// Why a candidate scored as it did.
#[derive(Serialize, ToSchema)]
pub(crate) struct ReasonInfo {
    /// `title_same`, `title_partly`, `title_different`, `year_same`,
    /// `year_one_off`, `year_off`, `year_unknown`, or `entered` for one
    /// looked up by its id. More may come: a client shows one it doesn't
    /// know by `good` alone, or not at all.
    kind: String,
    /// Whether it counts for the candidate.
    good: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    years_off: Option<i64>,
}

/// A candidate for a work waiting.
#[derive(Serialize, ToSchema)]
pub(crate) struct CandidateInfo {
    /// The provider: `tmdb`.
    provider: String,
    /// The provider's id for it, to choose it by.
    id: String,
    title: String,
    year: Option<i64>,
    /// 0 to 100, about: how well it matched what was searched for.
    score: i64,
    /// Where its poster is, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<String>,
    /// Why it scored as it did.
    reasons: Vec<ReasonInfo>,
}

impl CandidateInfo {
    fn new(work: Uuid, provider: &str, candidate: MatchCandidate) -> Self {
        let poster = (candidate.poster.is_some() || candidate.poster_blob.is_some())
            .then(|| format!("/api/v1/libraries/needs-match/{work}/candidates/{}/poster", hex(&candidate.id)));
        Self {
            provider: provider.to_owned(),
            score: candidate.score.clamp(0, 100),
            poster,
            reasons: candidate
                .reasons
                .into_iter()
                .map(|r| ReasonInfo { kind: r.kind, good: r.good, years_off: r.years_off })
                .collect(),
            id: candidate.id,
            title: candidate.title,
            year: candidate.year,
        }
    }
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

/// The works waiting for a match, newest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct WaitingList {
    items: Vec<WaitingInfo>,
    /// Every work waiting: more than are listed when there are over 100.
    total: usize,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct WaitingQuery {
    /// Only this library's.
    library: Option<Uuid>,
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
    let work = waiting.work.id;
    let provider = waiting.provider.clone();
    WaitingInfo {
        id: work,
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
        candidates: waiting.candidates.into_iter().map(|c| CandidateInfo::new(work, &provider, c)).collect(),
        alike: waiting.alike.len(),
    }
}

/// The copies waiting for a match, in every library or one, newest first,
/// at most 100.
#[utoipa::path(
    get,
    path = "/libraries/needs-match",
    operation_id = "list_needs_match",
    tag = "libraries",
    params(WaitingQuery),
    responses(
        (status = 200, description = "The works waiting", body = WaitingList),
        (status = 400, description = "`library` isn't an id", body = ApiError),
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
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "`library` must be a library's id.").into_response();
    };
    match state.catalog.waiting_works(query.library).await {
        Ok(list) => {
            Json(WaitingList { total: list.total, items: list.items.into_iter().map(|w| info(&state, w)).collect() })
                .into_response()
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
        Ok(None) => Err(Box::new(
            ApiError::new(ErrorCode::NotFound, "That isn't waiting for a match: it may have been matched meanwhile.")
                .into_response(),
        )),
        Err(err) => Err(Box::new(internal(&err.to_string()))),
    }
}

fn matcher(state: &AppState) -> std::sync::Arc<Matcher> {
    Matcher::new(state.context.clone(), state.catalog.clone(), state.connections.clone())
}

/// Candidates found again.
#[derive(Serialize, ToSchema)]
pub(crate) struct CandidateList {
    /// Best first; none when nothing was found.
    candidates: Vec<CandidateInfo>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchRequest {
    /// The title to search for: 1 to 500 characters.
    title: String,
    /// Only works from about this year, when given.
    year: Option<i32>,
}

/// Searches the provider again for a work waiting, by another title or
/// year; what's found becomes its candidates, scored against what was
/// searched for.
#[utoipa::path(
    post,
    path = "/libraries/needs-match/{work}/search",
    operation_id = "search_needs_match",
    tag = "libraries",
    params(("work" = Uuid, Path, description = "The work waiting")),
    request_body = SearchRequest,
    responses(
        (status = 200, description = "What was found", body = CandidateList),
        (status = 400, description = "The body isn't a search", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "The work isn't waiting for a match", body = ApiError),
        (status = 409, description = "It changed meanwhile", body = ApiError),
        (status = 422, description = "The title or year can't be used", body = ApiError),
        (status = 503, description = "There's no provider to ask, or it can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    work: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<SearchRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "The body isn't a search.").into_response();
    };
    let title = request.title.trim();
    if title.is_empty() || title.chars().count() > TITLE_AT_MOST {
        return invalid("title", "Enter a title to search for.");
    }
    if request.year.is_some_and(|y| !(1870..=9999).contains(&y)) {
        return invalid("year", "Enter a year like 1995, or leave it out.");
    }
    let waiting = match waiting(&state, work).await {
        Ok(waiting) => waiting,
        Err(response) => return *response,
    };
    let searched = matcher(&state).search_again(waiting.library, &waiting.work, title, request.year).await;
    found(&waiting, searched)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LookUpRequest {
    /// `tmdb` or `imdb`.
    provider: String,
    /// The provider's id: `577922` on TMDB, `tt6723592` on IMDb.
    id: String,
}

/// Looks up a work waiting by the id a provider knows it by; what's found
/// becomes its one candidate, and none is found for an id the provider
/// doesn't know.
#[utoipa::path(
    post,
    path = "/libraries/needs-match/{work}/lookup",
    operation_id = "look_up_needs_match",
    tag = "libraries",
    params(("work" = Uuid, Path, description = "The work waiting")),
    request_body = LookUpRequest,
    responses(
        (status = 200, description = "What was found", body = CandidateList),
        (status = 400, description = "The body isn't a look-up", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "The work isn't waiting for a match", body = ApiError),
        (status = 409, description = "It changed meanwhile", body = ApiError),
        (status = 422, description = "The provider or id can't be used, or the provider doesn't know it", body = ApiError),
        (status = 503, description = "There's no provider to ask, or it can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn look_up(
    State(state): State<AppState>,
    headers: HeaderMap,
    work: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<LookUpRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "The body isn't a look-up.").into_response();
    };
    let id = request.id.trim();
    let id_ok = match request.provider.as_str() {
        "tmdb" => is_digits(id),
        "imdb" => id.strip_prefix("tt").is_some_and(is_digits),
        _ => return invalid("provider", "Choose TMDB or IMDb."),
    };
    if !id_ok {
        return invalid("id", "Enter the id from the work's address: like 577922 on TMDB, or tt6723592 on IMDb.");
    }
    let waiting = match waiting(&state, work).await {
        Ok(waiting) => waiting,
        Err(response) => return *response,
    };
    let searched = matcher(&state).look_up(waiting.library, &waiting.work, &request.provider, id).await;
    if matches!(searched, Ok(Searched::NotFound)) && request.provider == "imdb" {
        return invalid("id", "TMDB has no movie with that IMDb id.");
    }
    found(&waiting, searched)
}

fn is_digits(id: &str) -> bool {
    (1..=ID_AT_MOST).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn found(waiting: &Waiting, searched: Result<Searched, MatchError>) -> Response {
    match searched {
        Ok(Searched::Found(candidates)) => Json(CandidateList {
            candidates: candidates.into_iter().map(|c| CandidateInfo::new(waiting.work.id, "tmdb", c)).collect(),
        })
        .into_response(),
        Ok(Searched::NoProvider) => no_provider(),
        Ok(Searched::Stale) => changed(),
        Ok(Searched::NotFound) => invalid("id", "TMDB has no movie with that id."),
        Err(err) => matching_failed(&err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChooseRequest {
    /// The provider's id of the work it is: a candidate's, or any.
    id: String,
    /// Whether the works named alike in its folder are that work too.
    #[serde(default)]
    alike: bool,
}

/// What a choice did.
#[derive(Serialize, ToSchema)]
pub(crate) struct ChoiceInfo {
    /// The work it's in now: itself, or one it was merged into, as another
    /// copy.
    work: Uuid,
    /// How many works named alike went with it.
    alike: usize,
}

/// Matches a work waiting to the work the provider knows by `id`, as the
/// owner's choice, which later scans and matches keep; with `alike`, the
/// works named alike in its folder too. Its details are fetched at once,
/// and its pictures follow.
#[utoipa::path(
    post,
    path = "/libraries/needs-match/{work}/choose",
    operation_id = "choose_needs_match",
    tag = "libraries",
    params(("work" = Uuid, Path, description = "The work waiting")),
    request_body = ChooseRequest,
    responses(
        (status = 200, description = "Matched", body = ChoiceInfo),
        (status = 400, description = "The body isn't a choice", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "The work isn't waiting for a match", body = ApiError),
        (status = 409, description = "It changed meanwhile, or it's kept apart from that work", body = ApiError),
        (status = 422, description = "The provider has no such work", body = ApiError),
        (status = 503, description = "There's no provider to ask, or it can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn choose(
    State(state): State<AppState>,
    headers: HeaderMap,
    work: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<ChooseRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "The body isn't a choice.").into_response();
    };
    let id = request.id.trim();
    if !is_digits(id) {
        return invalid("id", "Choose a candidate, or enter TMDB's id.");
    }
    let waiting = match waiting(&state, work).await {
        Ok(waiting) => waiting,
        Err(response) => return *response,
    };
    let mut alike = Vec::new();
    if request.alike {
        for other in &waiting.alike {
            match state.catalog.waiting_work(*other).await {
                Ok(Some(other)) => alike.push(other.work),
                Ok(None) => {}
                Err(err) => return internal(&err.to_string()),
            }
        }
    }
    match matcher(&state).choose(waiting.library, &waiting.work, id, &alike).await {
        Ok(Chosen::Written { written, alike }) => {
            let into = match written {
                Written::Matched => waiting.work.id,
                Written::Merged { into } => into,
                Written::KeptApart => {
                    return ApiError::new(
                        ErrorCode::Conflict,
                        "That work is kept apart from this one: it was split off it before.",
                    )
                    .into_response();
                }
                Written::Stale => return changed(),
            };
            publish(&state, waiting.library);
            if let Err(err) = metadata::artwork::queue(&state.jobs, Class::Waiting).await {
                tracing::warn!("fetching a chosen work's pictures can't be queued: {err}");
            }
            Json(ChoiceInfo { work: into, alike }).into_response()
        }
        Ok(Chosen::Unknown) => invalid("id", "TMDB has no movie with that id."),
        Ok(Chosen::NoProvider) => no_provider(),
        Err(err) => matching_failed(&err),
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
    if let Err(response) = admin(&state, &headers).await {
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

/// A candidate's poster, small, fetched from the provider the first time
/// it's asked for and kept.
#[utoipa::path(
    get,
    path = "/libraries/needs-match/{work}/candidates/{candidate}/poster",
    operation_id = "get_needs_match_poster",
    tag = "libraries",
    params(
        ("work" = Uuid, Path, description = "The work waiting"),
        ("candidate" = String, Path, description = "The candidate's id, as its `poster` address has it"),
    ),
    responses(
        (status = 200, description = "The poster", content_type = "image/*", body = PictureBytes),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such candidate, or it has no poster that can be fetched", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn poster(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((work, candidate))) = path else {
        return ApiError::not_found().into_response();
    };
    let Some(candidate) = unhex(&candidate) else {
        return ApiError::not_found().into_response();
    };
    let Some(blobs) = state.blobs.get() else {
        return ApiError::not_found().into_response();
    };
    let waiting = match state.catalog.waiting_work(work).await {
        Ok(Some(waiting)) => waiting,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err.to_string()),
    };
    let Some(found) = waiting.candidates.into_iter().find(|c| c.id == candidate) else {
        return ApiError::not_found().into_response();
    };
    let hash = match (found.poster_blob, found.poster) {
        (Some(hash), _) => hash,
        (None, Some(url)) => {
            let Some(http) = state.pictures() else {
                return ApiError::not_found().into_response();
            };
            match metadata::keep_picture(http, blobs, &url).await {
                Ok(hash) => {
                    if let Err(err) = state.catalog.set_candidate_poster(work, &candidate, &hash).await {
                        tracing::warn!(%work, "a candidate's poster can't be kept: {err}");
                    }
                    hash
                }
                Err(why) => {
                    tracing::debug!(%work, "a candidate's poster can't be fetched: {why}");
                    return ApiError::not_found().into_response();
                }
            }
        }
        (None, None) => return ApiError::not_found().into_response(),
    };
    let bytes = match blobs.read(&hash).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!(%work, "can't read a candidate's poster from the blob store: {err}");
            return ApiError::new(ErrorCode::Internal, "Something went wrong in the server.").into_response();
        }
    };
    let Some(format) = Format::of(&bytes) else {
        return ApiError::not_found().into_response();
    };
    answer(StatusCode::OK, &format!("\"{hash}\""), IMMUTABLE, Some(format), Body::from(bytes))
}

/// A candidate's id in an address: hex, so any provider's id fits a path
/// segment.
fn hex(id: &str) -> String {
    id.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    if !text.len().is_multiple_of(2) || text.len() > 2 * ID_AT_MOST * 2 {
        return None;
    }
    let bytes: Vec<u8> =
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect::<Option<_>>()?;
    String::from_utf8(bytes).ok()
}

fn no_provider() -> Response {
    ApiError::new(
        ErrorCode::Unavailable,
        "There's no TMDB connection to ask. Add TMDB's key in Settings → Connections.",
    )
    .into_response()
}

fn changed() -> Response {
    ApiError::new(ErrorCode::Conflict, "It changed meanwhile: a scan or a match may have reached it first.")
        .into_response()
}

fn matching_failed(err: &MatchError) -> Response {
    match err {
        MatchError::Provider(err) => {
            tracing::warn!("the provider can't be asked: {err}");
            ApiError::new(ErrorCode::Unavailable, "TMDB can't be reached just now. Try again in a moment.")
                .into_response()
        }
        err => internal(&err.to_string()),
    }
}

fn internal(err: &str) -> Response {
    tracing::error!("Needs a match can't be read or written: {err}");
    ApiError::new(ErrorCode::Internal, "Something went wrong in the server.").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_candidates_id_reads_as_it_was_written() {
        assert_eq!(unhex(&hex("577922")).as_deref(), Some("577922"));
        assert_eq!(unhex(&hex("tt0113277")).as_deref(), Some("tt0113277"));
        for bad in ["0", "zz", &"00".repeat(200)] {
            assert_eq!(unhex(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_files_whole_path_is_its_root_and_its_path() {
        assert_eq!(whole_path("/media/Movies", "Heat (1995)/Heat.mkv"), "/media/Movies/Heat (1995)/Heat.mkv");
        assert_eq!(whole_path("/", "Heat.mkv"), "/Heat.mkv");
    }
}
