//! What administrators do to a work from its page (web.md#a-works-page):
//! fix its match, edit its details, choose its artwork and scan its folder.
//!
//! Searching a provider for candidates is its own route,
//! `/metadata/candidates`, shared with Needs a match, as are the
//! candidates' posters, `/metadata/posters/...`, served through Bosh; and
//! matching a work by hand, `/works/{id}/match`, takes a work waiting in
//! Needs a match (and the works named alike beside it) as well as one
//! matched already.

use std::collections::BTreeMap;

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{CatalogError, Edit, FieldValue, MatchCandidate};
use jobs::Class;
use metadata::fix::{FixError, Fixed};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::artwork::{LogoTone, PictureBytes, answer, serve_blob};
use crate::error::{ApiError, ErrorCode};
use crate::events::{Audience, Event, EventType};
use crate::libraries::{invalid, manager};

/// The kinds of picture a work's page offers to choose.
const CHOOSABLE: &[&str] = &["poster", "backdrop", "logo"];

/// The kinds of picture a work may have none of, by the owner's choice: a
/// work with no logo shows its title as text.
const MAY_BE_NONE: &[&str] = &["logo"];

fn internal(err: &dyn std::fmt::Display) -> Response {
    internal_error!("errors.internal", "a work can't be changed: {err}")
}

// ---- Fix the match --------------------------------------------------------

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct CandidatesQuery {
    /// The title to search for; or, instead, `provider` and `id`.
    title: Option<String>,
    /// Only works of about this year, when given.
    year: Option<i32>,
    /// Looks a work up by its id instead of searching: `tmdb`, or `imdb`
    /// (looked up on TMDB), or for a show `tvdb` too.
    provider: Option<String>,
    /// The provider's id: `949`, or `tt0113277`.
    id: Option<String>,
    /// The library whose language and country the provider is asked in;
    /// the server's when not given.
    library: Option<Uuid>,
    /// What's searched for: `movie` (when not given) or `show`.
    kind: Option<String>,
}

/// Works a provider has that may be the one searched for.
#[derive(Serialize, ToSchema)]
pub(crate) struct CandidateList {
    /// Best first.
    items: Vec<CandidateInfo>,
}

/// A work a provider has, and how well it matches the search.
#[derive(Serialize, ToSchema)]
pub(crate) struct CandidateInfo {
    /// `tmdb`.
    provider: String,
    /// The provider's id for it: what `/works/{id}/match` takes.
    id: String,
    /// `movie` or `show`.
    kind: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i32>,
    /// 0 to 100.
    score: u8,
    /// Its title, or original title, is the one searched for, folded for
    /// case, accents, punctuation and articles.
    same_title: bool,
    /// How many years off the year searched for it is, when both are known.
    #[serde(skip_serializing_if = "Option::is_none")]
    years_off: Option<u32>,
    /// Its poster, small, served through Bosh, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<String>,
    /// Why it scored as it did, signal by signal.
    reasons: Vec<ReasonInfo>,
    /// How many have rated it on the provider, where matching kept it: what
    /// tells namesakes apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    votes: Option<u32>,
    /// Its runtime in minutes, where matching asked for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime: Option<u32>,
    /// Whether that runtime is near the copy's, where both were known when
    /// matching decided.
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_agrees: Option<bool>,
    /// The copy's runtime ruled it out, whatever else it has (its votes,
    /// say): what set it apart was its runtime. Omitted when it didn't.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    ruled_out: bool,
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
    years_off: Option<u32>,
}

impl CandidateInfo {
    fn found(c: metadata::fix::Candidate, kind: &str, entered: bool) -> Self {
        let mut reasons: Vec<ReasonInfo> = c
            .reasons
            .iter()
            .map(|r| ReasonInfo { kind: r.name().to_owned(), good: r.good(), years_off: r.years_off() })
            .collect();
        if entered {
            reasons.push(ReasonInfo { kind: "entered".into(), good: true, years_off: None });
        }
        Self {
            poster: c.poster.as_deref().and_then(|url| poster_address(c.provider, url)),
            provider: c.provider.to_owned(),
            id: c.id,
            kind: kind.into(),
            title: c.title,
            original_title: c.original_title,
            year: c.year,
            score: c.score,
            same_title: c.same_title,
            years_off: c.years_off,
            reasons,
            votes: None,
            runtime: None,
            runtime_agrees: None,
            ruled_out: false,
        }
    }

    /// One kept for a work waiting in Needs a match, or for a close call.
    pub(crate) fn kept(provider: &str, show: bool, c: MatchCandidate) -> Self {
        let years_off = c.reasons.iter().find_map(|r| match r.kind.as_str() {
            "year_same" => Some(0),
            "year_one_off" | "year_off" => r.years_off.and_then(|y| u32::try_from(y).ok()),
            _ => None,
        });
        Self {
            poster: c.poster.as_deref().and_then(|url| poster_address(provider, url)),
            provider: provider.to_owned(),
            same_title: c.reasons.iter().any(|r| r.kind == "title_same"),
            years_off,
            reasons: c
                .reasons
                .into_iter()
                .map(|r| ReasonInfo {
                    kind: r.kind,
                    good: r.good,
                    years_off: r.years_off.and_then(|y| u32::try_from(y).ok()),
                })
                .collect(),
            id: c.id,
            kind: if show { "show" } else { "movie" }.into(),
            title: c.title,
            original_title: None,
            year: c.year.and_then(|y| i32::try_from(y).ok()),
            score: u8::try_from(c.score.clamp(0, 100)).unwrap_or(0),
            votes: c.votes.and_then(|v| u32::try_from(v).ok()),
            runtime: c.runtime.and_then(|r| u32::try_from(r).ok()),
            runtime_agrees: c.runtime_agrees,
            ruled_out: c.ruled_out,
        }
    }
}

/// Where Bosh serves the poster `provider` keeps at `url`.
pub fn poster_address(provider: &str, url: &str) -> Option<String> {
    let file = metadata::picture_file(url)?;
    poster_file_ok(file).then(|| format!("/api/v1/metadata/posters/{provider}/{file}"))
}

/// A picture's name as a provider gives it: letters, digits, `_`, `-` and
/// a `.` before its extension.
fn poster_file_ok(file: &str) -> bool {
    (1..=99).contains(&file.len())
        && !file.starts_with('.')
        && file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Searches the movie libraries' provider (TMDB) for movies that may be
/// the one titled so, scored as matching scores them, with why; or, given
/// `provider` and `id`, looks the one movie up. For Fix the match on a
/// work's page and Needs a match alike.
#[utoipa::path(
    get,
    path = "/metadata/candidates",
    operation_id = "search_candidates",
    tag = "libraries",
    params(CandidatesQuery),
    responses(
        (status = 200, description = "The candidates", body = CandidateList),
        (status = 400, description = "The search can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "The title, year, provider or id can't be used, or the provider has no work with that id; `details.fields` says which", body = ApiError),
        (status = 503, description = "There's no provider to ask, or it can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn candidates(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<CandidatesQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "manage.badSearch").into_response();
    };
    if query.year.is_some_and(|y| !(1870..=9999).contains(&y)) {
        return invalid("year", "manage.badYear");
    }
    let (wanted, kind) = match query.kind.as_deref() {
        None | Some("movie") => (metadata::fix::Wanted::Movie, "movie"),
        Some("show") => (metadata::fix::Wanted::Show, "show"),
        Some(_) => return invalid("kind", "manage.badKind"),
    };
    let looked_up = match (&query.provider, &query.id) {
        (Some(provider), Some(id)) => {
            let id = id.trim();
            if let Err(response) = id_shaped(provider, id, wanted) {
                return *response;
            }
            Some((provider.as_str(), id))
        }
        (None, None) => None,
        _ => return invalid("id", "manage.providerAndId"),
    };
    let title = query.title.as_deref().map(str::trim).unwrap_or_default();
    if looked_up.is_none() && (title.is_empty() || title.chars().count() > 500) {
        return invalid("title", "manage.needsTitle");
    }
    let (language, country) = match language_of(&state, query.library).await {
        Ok(found) => found,
        Err(err) => return internal(&err),
    };
    let language = metadata::provider_language(&language, &country);
    let found = match looked_up {
        Some((provider, id)) => {
            match metadata::fix::look_up(&state.connections, wanted, provider, id, &language).await {
                Ok(Some(found)) => vec![CandidateInfo::found(found, kind, true)],
                Ok(None) => return not_found_by_id(provider, wanted),
                Err(err) => return fix_failed(&err),
            }
        }
        None => match metadata::fix::candidates(&state.connections, wanted, title, query.year, &language).await {
            Ok(found) => found.into_iter().map(|c| CandidateInfo::found(c, kind, false)).collect(),
            Err(err) => return fix_failed(&err),
        },
    };
    Json(CandidateList { items: found }).into_response()
}

/// Whether `id` is shaped as `provider`'s ids are, or the answer to give.
fn id_shaped(provider: &str, id: &str, wanted: metadata::fix::Wanted) -> Result<(), Box<Response>> {
    let digits = !id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit());
    let shaped = match provider {
        "tmdb" => digits,
        "tvdb" if wanted == metadata::fix::Wanted::Show => digits,
        "imdb" => {
            id.strip_prefix("tt").is_some_and(|d| (1..=12).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()))
        }
        _ => return Err(Box::new(invalid("provider", "manage.badProvider"))),
    };
    if shaped { Ok(()) } else { Err(Box::new(invalid("id", "manage.badId"))) }
}

fn not_found_by_id(provider: &str, wanted: metadata::fix::Wanted) -> Response {
    let why = match (wanted, provider) {
        (metadata::fix::Wanted::Movie, "imdb") => "manage.noMovieWithImdbId",
        (metadata::fix::Wanted::Movie, _) => "manage.noMovieWithId",
        (metadata::fix::Wanted::Show, "imdb") => "manage.noShowWithImdbId",
        (metadata::fix::Wanted::Show, "tvdb") => "manage.noShowWithTvdbId",
        (metadata::fix::Wanted::Show, _) => "manage.noShowWithId",
    };
    invalid("id", why)
}

/// A candidate's poster, small: fetched from the provider through Bosh,
/// from the public internet only, and kept in the blob store.
#[utoipa::path(
    get,
    path = "/metadata/posters/{provider}/{file}",
    operation_id = "get_candidate_poster",
    tag = "libraries",
    params(
        ("provider" = String, Path, description = "The provider: `tmdb`"),
        ("file" = String, Path, description = "The picture's name, as a candidate's `poster` address has it"),
    ),
    responses(
        (status = 200, description = "The poster", content_type = "image/*", body = PictureBytes),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such poster, or it can't be fetched now", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn candidate_poster(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path((provider_name, file))) = path else {
        return ApiError::not_found().into_response();
    };
    if !poster_file_ok(&file) {
        return ApiError::not_found().into_response();
    }
    let Some(blobs) = state.blobs.get() else {
        return ApiError::not_found().into_response();
    };
    // Kept once served: read from the blob store, even with the provider
    // offline.
    let kept = match state.catalog.candidate_poster(&provider_name, &file).await {
        Ok(kept) => kept,
        Err(err) => return internal(&err),
    };
    let mut bytes = None;
    if let Some(hash) = &kept {
        match blobs.read(hash).await {
            Ok(found) => bytes = found.map(|b| (hash.clone(), b)),
            Err(err) => return internal(&err),
        }
    }
    let (hash, bytes) = match bytes {
        Some(found) => found,
        None => {
            let provider = match metadata::provider(&state.connections).await {
                Ok(Some(provider)) if provider.provider() == provider_name => provider,
                Ok(_) => return ApiError::not_found().into_response(),
                Err(err) => return internal(&err),
            };
            let (Some(url), Some(http)) = (provider.small_picture(&file), state.pictures()) else {
                return ApiError::not_found().into_response();
            };
            let hash = match metadata::keep_picture(http, blobs, &url).await {
                Ok(hash) => hash,
                Err(why) => {
                    tracing::debug!("a candidate's poster can't be fetched: {why}");
                    return ApiError::not_found().into_response();
                }
            };
            if let Err(err) = state.catalog.keep_candidate_poster(&provider_name, &file, &hash).await {
                tracing::warn!("a candidate's poster can't be kept: {err}");
            }
            match blobs.read(&hash).await {
                Ok(Some(bytes)) => (hash, bytes),
                Ok(None) => return ApiError::not_found().into_response(),
                Err(err) => return internal(&err),
            }
        }
    };
    let Some(format) = metadata::picture::Format::of(&bytes) else {
        return ApiError::not_found().into_response();
    };
    answer(StatusCode::OK, &format!("\"{hash}\""), metadata::blobs::KEPT, Some(format), Body::from(bytes))
}

/// The language and country a library fetches in, or the server's.
async fn language_of(state: &AppState, library: Option<Uuid>) -> Result<(String, String), CatalogError> {
    if let Some(library) = library
        && let Some(detail) = state.catalog.library(library).await?
    {
        return Ok((detail.language, detail.country));
    }
    let defaults = state.catalog.defaults().await?;
    Ok((defaults.language, defaults.country))
}

pub(crate) fn fix_failed(err: &FixError) -> Response {
    match err {
        FixError::NoProvider => ApiError::new(ErrorCode::Unavailable, "manage.noTmdb").into_response(),
        FixError::Provider(err) => {
            tracing::info!("the provider can't be asked: {err}");
            ApiError::new(ErrorCode::Unavailable, "manage.tmdbUnreachable").into_response()
        }
        err => internal(err),
    }
}

/// Which work a work is, by a provider's id.
#[derive(Deserialize, ToSchema)]
pub(crate) struct MatchRequest {
    /// `tmdb`, or `imdb` (looked up on TMDB), or for a show `tvdb` too.
    provider: String,
    /// The provider's id: `949`, or `tt0113277`.
    id: String,
    /// For a work waiting in Needs a match: the works named alike in its
    /// folder, also waiting, are that work too.
    #[serde(default)]
    alike: bool,
}

/// What a match made by hand did.
#[derive(Serialize, ToSchema)]
pub(crate) struct MatchResult {
    /// The work it is now: the same one, or the work it was merged into,
    /// which already was the one chosen.
    work: Uuid,
    /// The work went into another.
    merged: bool,
    /// How many works named alike went with it.
    alike: usize,
}

/// Makes a work the one a provider's id names: its details, artwork and
/// credits replaced by that work's, what was edited by hand kept. A work
/// waiting in Needs a match is matched the same way, and with `alike` the
/// works named alike beside it too. Another work that's already the one
/// named takes this one's copies. The choice is the owner's: later scans
/// and matches keep it.
#[utoipa::path(
    post,
    path = "/works/{id}/match",
    operation_id = "match_work",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = MatchRequest,
    responses(
        (status = 200, description = "Matched", body = MatchResult),
        (status = 400, description = "The body isn't a match", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
        (status = 409, description = "The work changed meanwhile, or is kept apart from the one named", body = ApiError),
        (status = 422, description = "The provider has no work with that id; `details.fields` says so", body = ApiError),
        (status = 503, description = "There's no provider to ask, or it can't be reached", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn match_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<MatchRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "manage.notAMatch").into_response();
    };
    let result = match match_by_hand(&state, work, None, request.alike, &request.provider, &request.id).await {
        Ok((Fixed::Merged { into }, went)) => MatchResult { work: into, merged: true, alike: went },
        Ok((_, went)) => MatchResult { work, merged: false, alike: went },
        Err(response) => return *response,
    };
    Json(result).into_response()
}

/// Makes `work` (its movie `copy` alone, when given: a close call's) the
/// one `provider`'s `id` names, and with `alike`, the works named alike
/// beside it, for `/works/{id}/match` and a close call's choice: what
/// became of it, matched or merged, or the answer to give otherwise.
pub(crate) async fn match_by_hand(
    state: &AppState,
    work: Uuid,
    copy: Option<Uuid>,
    alike: bool,
    provider: &str,
    id: &str,
) -> Result<(Fixed, usize), Box<Response>> {
    let given = id.trim();
    let wanted = match state.catalog.work_kind(work).await {
        // A season or an episode is matched with its show.
        Ok(Some(kind)) => match metadata::fix::Wanted::of(&kind) {
            Some(wanted) => wanted,
            None => return Err(Box::new(ApiError::not_found().into_response())),
        },
        Ok(None) => return Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => return Err(Box::new(internal(&err))),
    };
    id_shaped(provider, given, wanted)?;
    // The works named alike beside it, still waiting.
    let mut alike_works = Vec::new();
    if alike {
        match state.catalog.waiting_work(work).await {
            Ok(Some(waiting)) => {
                for other in waiting.alike {
                    match state.catalog.waiting_work(other).await {
                        Ok(Some(other)) => alike_works.push((other.work.id, other.work.revision)),
                        Ok(None) => {}
                        Err(err) => return Err(Box::new(internal(&err))),
                    }
                }
            }
            Ok(None) => {}
            Err(err) => return Err(Box::new(internal(&err))),
        }
    }
    // The libraries told it changed: its own and the works alike's, read
    // now, as once matched they may be gone, and then the one it merges
    // into's.
    let works: Vec<Uuid> = std::iter::once(work).chain(alike_works.iter().map(|&(other, _)| other)).collect();
    let libraries = match state.catalog.libraries_holding(&works).await {
        Ok(holding) => holding.libraries,
        Err(err) => return Err(Box::new(internal(&err))),
    };
    // In a task of its own, so a client gone meanwhile doesn't stop what
    // follows a write: what plays is still checked, and the libraries told.
    let fixing = tokio::spawn({
        let state = state.clone();
        let (provider, given) = (provider.to_owned(), given.to_owned());
        async move { fix_and_tell(&state, work, copy, &alike_works, &provider, &given, libraries).await }
    });
    let fixed = match fixing.await {
        Ok(fixed) => fixed,
        Err(err) => return Err(Box::new(internal(&err))),
    };
    match fixed {
        Ok(fixed @ (Fixed::Matched | Fixed::Merged { .. }, _)) => Ok(fixed),
        Ok((Fixed::NotFound, _)) => Err(Box::new(not_found_by_id(provider, wanted))),
        Ok((Fixed::KeptApart, _)) => {
            Err(Box::new(ApiError::new(ErrorCode::Conflict, "manage.keptApart").into_response()))
        }
        Ok((Fixed::Stale, _)) => {
            Err(Box::new(ApiError::new(ErrorCode::Conflict, "manage.changedMeanwhile").into_response()))
        }
        Err(err) => Err(Box::new(fix_failed(&err))),
    }
}

/// Makes `work` (its movie `copy` alone, when given) the one `provider`'s
/// `id` names, with the works `alike`, and follows what it wrote: what plays is checked against the ratings it
/// may have changed, and once the work is matched or merged, `libraries`
/// and the library of the work it went into are told, search refreshed,
/// and the new pictures and people's photos fetched. A work in no library
/// yet is matched for the first of `libraries`.
pub(crate) async fn fix_and_tell(
    state: &AppState,
    work: Uuid,
    copy: Option<Uuid>,
    alike: &[(Uuid, i64)],
    provider: &str,
    id: &str,
    mut libraries: Vec<Uuid>,
) -> Result<(Fixed, usize), FixError> {
    // Its rating (and the works alike's, and a work it merges into) may
    // change with the match: told once the provider has answered, before
    // it's written.
    let (catalog, connections) = (&state.catalog, &state.connections);
    let (fixed, changing) = metadata::fix::rematch_telling(
        catalog,
        connections,
        work,
        copy,
        libraries.first().copied(),
        alike,
        provider,
        id,
        || crate::profile_limits::changing(state, playback::LimitsChange::Everything),
    )
    .await;
    // Writing was begun: what it may have changed is checked against what
    // plays, whatever came of it.
    if let Some(changing) = changing {
        crate::profile_limits::end_what_isnt_seen(state, changing).await;
    }
    // A show and its seasons are one write, so a fix that failed or
    // was kept apart wrote nothing to tell.
    if !matches!(fixed, Ok((Fixed::Matched | Fixed::Merged { .. }, _))) {
        return fixed;
    }
    if let Ok((Fixed::Merged { into }, _)) = fixed {
        match state.catalog.libraries_holding(&[into]).await {
            Ok(holding) => libraries.extend(holding.libraries),
            Err(err) => tracing::warn!(%into, "the libraries of the work merged into can't be read: {err}"),
        }
    }
    libraries.sort_unstable();
    libraries.dedup();
    state.hub.works_settled(&libraries);
    state.search.refresh();
    if let Err(err) = metadata::artwork::queue(&state.jobs, Class::Waiting).await {
        tracing::warn!("fetching pictures can't be queued: {err}");
    }
    fixed
}

/// Has open pages, and Jellyfin apps, read again what shows `work`, whose
/// details, labels or pictures were just edited, and the lists its rating or
/// labels brought it into or took it out of (a limited profile's, a smart
/// collection's): every page, and no app, when its libraries can't be read.
pub(crate) async fn edited(state: &AppState, work: Uuid) {
    match state.catalog.libraries_seen_by(work).await {
        Ok(libraries) => state.hub.works_edited(&libraries),
        Err(err) => {
            tracing::warn!(%work, "an edited work's libraries can't be read, so every page is told: {err}");
            // Naming no libraries: works in any may have changed.
            state.hub.publish(Event::new(EventType::WorksChanged, Audience::Everyone, serde_json::Map::new()));
        }
    }
}

// ---- Edit details ---------------------------------------------------------

/// A work's details that can be edited, with where each came from.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkFields {
    /// The provider it's matched to (`tmdb`), whose values a field that
    /// isn't edited takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    /// In the order a form shows them.
    fields: Vec<FieldInfo>,
}

/// One field of a work's details.
#[derive(Serialize, ToSchema)]
pub(crate) struct FieldInfo {
    /// `title`, `sort_title`, `original_title`, `date`, `content_rating`,
    /// `genres`, `tagline` or `summary`.
    field: String,
    /// Text, a list of text for `genres`, or null.
    #[schema(value_type = Object)]
    value: serde_json::Value,
    /// `owner` for an edit, else where the value came from: `local`,
    /// `embedded`, `provider` or `generated`.
    source: String,
    /// The country a `content_rating` is for (ISO 3166-1), where it's known:
    /// for an edit, the server's.
    #[serde(skip_serializing_if = "Option::is_none")]
    country: Option<String>,
    /// For an edit, the value it replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    replaced: Option<ReplacedInfo>,
}

/// The value an edit replaced: where a field goes back to.
#[derive(Serialize, ToSchema)]
pub(crate) struct ReplacedInfo {
    #[schema(value_type = Object)]
    value: serde_json::Value,
    source: String,
    /// The country a `content_rating` was for, where it's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    country: Option<String>,
    /// When the edit was made, in milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    on: Option<i64>,
}

fn work_fields(fields: Vec<FieldValue>, provider: Option<String>) -> WorkFields {
    WorkFields {
        provider,
        fields: fields
            .into_iter()
            .map(|f| FieldInfo {
                field: f.field.to_owned(),
                value: f.value,
                source: f.source,
                country: f.country,
                replaced: f.replaced.map(|r| ReplacedInfo {
                    value: r.value,
                    source: r.source,
                    country: r.country,
                    on: r.on,
                }),
            })
            .collect(),
    }
}

async fn provider_of(state: &AppState, work: Uuid) -> Result<Option<String>, CatalogError> {
    let facts = state.catalog.work_facts(&[work]).await?.remove(&work);
    Ok(facts.and_then(|f| f.ids.into_iter().map(|(p, _)| p).find(|p| p == "tmdb")))
}

/// A work's details that can be edited, with where each value came from.
#[utoipa::path(
    get,
    path = "/works/{id}/fields",
    operation_id = "get_work_fields",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Its details", body = WorkFields),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn get_fields(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let fields = match state.catalog.work_fields(work).await {
        Ok(Some(fields)) => fields,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match provider_of(&state, work).await {
        Ok(provider) => Json(work_fields(fields, provider)).into_response(),
        Err(err) => internal(&err),
    }
}

/// Changes to a work's details.
#[derive(Deserialize, ToSchema)]
pub(crate) struct FieldsChange {
    /// Fields to set, each becoming the owner's: text, a list of text for
    /// `genres`, or null for none.
    #[serde(default)]
    #[schema(value_type = Object)]
    set: BTreeMap<String, serde_json::Value>,
    /// Fields to take back to the value their edit replaced.
    #[serde(default)]
    revert: Vec<String>,
}

/// Edits a work's details: each field set becomes the owner's and stays
/// through refreshes; one reverted takes back the value it replaced.
#[utoipa::path(
    patch,
    path = "/works/{id}/fields",
    operation_id = "change_work_fields",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = FieldsChange,
    responses(
        (status = 200, description = "Changed", body = WorkFields),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
        (status = 422, description = "A field can't be used; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn change_fields(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<FieldsChange>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "manage.notAChange").into_response();
    };
    let mut edits: Vec<(String, Edit)> = request.set.into_iter().map(|(f, v)| (f, Edit::Set(v))).collect();
    edits.extend(request.revert.into_iter().map(|f| (f, Edit::Revert)));
    // A rating changed: told before it's written, to plays in its
    // libraries.
    let change = crate::profile_limits::of_work(&state, work).await;
    let changing = crate::profile_limits::changing(&state, change);
    let fields = match state.catalog.edit_work(work, &edits).await {
        Ok(Some(fields)) => fields,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return ApiError::refused_or(&err, || internal(&err)),
    };
    state.search.refresh();
    // A rating changed changes who may see the work, now playing too.
    crate::profile_limits::end_what_isnt_seen(&state, changing).await;
    if !edits.is_empty() {
        edited(&state, work).await;
    }
    match provider_of(&state, work).await {
        Ok(provider) => Json(work_fields(fields, provider)).into_response(),
        Err(err) => internal(&err),
    }
}

// ---- Choose artwork -------------------------------------------------------

/// A work's pictures to choose from, by kind.
#[derive(Serialize, ToSchema)]
pub(crate) struct ArtworkChoices {
    /// Posters, then backdrops, then logos.
    kinds: Vec<ArtworkKind>,
}

/// The pictures of one kind.
#[derive(Serialize, ToSchema)]
pub(crate) struct ArtworkKind {
    /// `poster`, `backdrop` or `logo`.
    kind: String,
    /// Chosen by an administrator, rather than as the server chooses.
    by_owner: bool,
    /// An administrator chose none of this kind (a logo: the title shows
    /// as text); then no option is chosen.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    none: bool,
    /// In the order the server would choose them: local first, then the
    /// provider's best.
    options: Vec<ArtworkOptionInfo>,
}

/// A picture to choose.
#[derive(Serialize, ToSchema)]
pub(crate) struct ArtworkOptionInfo {
    /// What a choice names.
    id: Uuid,
    /// `local` (beside the file), `embedded`, `provider` or `generated`; `owner`
    /// for a choice whose picture the work no longer lists.
    source: String,
    /// The language of its text; none without any.
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    /// Where to see it: fetched as it's asked for, the first time.
    address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    /// A logo's tone, once read: over dark art a client shows the title as
    /// text in place of a `dark` one.
    #[serde(skip_serializing_if = "Option::is_none")]
    tone: Option<LogoTone>,
    /// Shown now.
    chosen: bool,
}

/// A work's posters, backdrops and logos to choose from.
#[utoipa::path(
    get,
    path = "/works/{id}/artwork",
    operation_id = "list_work_artwork",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Its pictures", body = ArtworkChoices),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn artwork(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    match state.catalog.work_revision(work).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let (options, none) = match state.catalog.artwork_choices(work, CHOOSABLE).await {
        Ok(choices) => choices,
        Err(err) => return internal(&err),
    };
    let kinds = CHOOSABLE
        .iter()
        .map(|kind| {
            let of_kind: Vec<_> = options.iter().filter(|o| o.kind == *kind).collect();
            let none = none.iter().any(|k| k == kind);
            ArtworkKind {
                kind: (*kind).to_owned(),
                by_owner: none || of_kind.iter().any(|o| o.by_owner),
                none,
                options: of_kind
                    .into_iter()
                    .map(|o| ArtworkOptionInfo {
                        id: o.id,
                        source: o.source.clone(),
                        language: o.language.clone(),
                        address: match &o.hash {
                            Some(hash) => format!("/api/v1/works/{work}/artwork/options/{}?v={hash}", o.id),
                            None => format!("/api/v1/works/{work}/artwork/options/{}", o.id),
                        },
                        width: o.width,
                        height: o.height,
                        tone: LogoTone::named(o.tone.as_deref()),
                        chosen: o.chosen,
                    })
                    .collect(),
            }
        })
        .collect();
    Json(ArtworkChoices { kinds }).into_response()
}

/// One of a work's pictures to choose from, fetched from the provider the
/// first time it's asked for.
#[utoipa::path(
    get,
    path = "/works/{id}/artwork/options/{option}",
    operation_id = "get_work_artwork_option",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The work's id"),
        ("option" = Uuid, Path, description = "The picture's id, as the work's pictures list it"),
        crate::artwork::PictureQuery,
    ),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such picture, or it can't be fetched now", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn artwork_option(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    query: Result<Query<crate::artwork::PictureQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path((work, option))) = path else {
        return ApiError::not_found().into_response();
    };
    let asked = crate::artwork::PictureQuery::of(query);
    let option = match state.catalog.artwork_option(work, option).await {
        Ok(Some(option)) => option,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    if let Some(hash) = &option.hash {
        return serve_blob(&state, &headers, hash, &asked).await;
    }
    let (Some(url), Some(fetcher)) = (&option.url, state.fetcher.get()) else {
        return ApiError::not_found().into_response();
    };
    match fetcher.fetch_now(url).await {
        Ok((hash, width, height)) => {
            if let Err(err) = state.catalog.option_fetched(work, url, &hash, width, height).await {
                tracing::warn!(%work, "a picture fetched to choose from can't be kept: {err}");
            }
            let asked = crate::artwork::PictureQuery { v: None, ..asked };
            serve_blob(&state, &headers, &hash, &asked).await
        }
        Err(why) => {
            tracing::info!(%work, "a picture to choose from can't be fetched: {why}");
            ApiError::not_found().into_response()
        }
    }
}

/// A choice of picture.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ArtworkChoice {
    /// The picture's id, as the work's pictures list it; null to let the
    /// server choose again (local artwork, then the file's own, then the
    /// provider's best in the library's language).
    option: Option<Uuid>,
}

/// Chooses a work's picture of a kind, or lets the server choose again. It
/// stays chosen through refreshes.
#[utoipa::path(
    put,
    path = "/works/{id}/artwork/{kind}",
    operation_id = "choose_work_artwork",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The work's id"),
        ("kind" = String, Path, description = "`poster`, `backdrop` or `logo`"),
    ),
    request_body = ArtworkChoice,
    responses(
        (status = 204, description = "Chosen"),
        (status = 400, description = "The body isn't a choice", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work, kind or picture", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn choose_artwork(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    request: Result<Json<ArtworkChoice>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path((work, kind))) = path else {
        return ApiError::not_found().into_response();
    };
    if !CHOOSABLE.contains(&kind.as_str()) {
        return ApiError::not_found().into_response();
    }
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "manage.notAChoice").into_response();
    };
    match state.catalog.choose_artwork(work, &kind, request.option).await {
        Ok(true) => {
            edited(&state, work).await;
            // The picture chosen may not be fetched yet: told again once it is.
            if let Err(err) = metadata::artwork::queue(&state.jobs, Class::Waiting).await {
                tracing::warn!("fetching pictures can't be queued: {err}");
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Choices of picture, of several kinds at once.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ArtworkChange {
    /// Each kind (`poster`, `backdrop`, `logo`) to its picture's id, as the
    /// work's pictures list it, null to let the server choose again, or
    /// `"none"` for no logo (the title shows as text).
    #[schema(value_type = BTreeMap<String, Option<String>>)]
    choose: BTreeMap<String, Option<String>>,
}

impl ArtworkChange {
    /// Each kind and what's chosen for it; `None` if a value isn't one.
    fn choices(&self) -> Option<Vec<(&str, catalog::ArtworkChoice)>> {
        self.choose
            .iter()
            .map(|(kind, value)| {
                let choice = match value.as_deref() {
                    None => catalog::ArtworkChoice::Automatic,
                    Some("none") if MAY_BE_NONE.contains(&kind.as_str()) => catalog::ArtworkChoice::Nothing,
                    Some(id) => catalog::ArtworkChoice::Picture(Uuid::parse_str(id).ok()?),
                };
                Some((kind.as_str(), choice))
            })
            .collect()
    }
}

/// Chooses a work's pictures of several kinds, all or none, as
/// `PUT /works/{id}/artwork/{kind}` does for one: Choose artwork's Save.
#[utoipa::path(
    patch,
    path = "/works/{id}/artwork",
    operation_id = "choose_work_artworks",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = ArtworkChange,
    responses(
        (status = 204, description = "Chosen"),
        (status = 400, description = "The body isn't a choice", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work, kind or picture; nothing is chosen", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn choose_artworks(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<ArtworkChange>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "manage.notAChoice").into_response();
    };
    if request.choose.keys().any(|kind| !CHOOSABLE.contains(&kind.as_str())) {
        return ApiError::not_found().into_response();
    }
    let Some(choices) = request.choices() else {
        return ApiError::new(ErrorCode::BadRequest, "manage.notAChoice").into_response();
    };
    match state.catalog.choose_artworks(work, &choices).await {
        // Nothing chosen: nothing to fetch.
        Ok(true) if choices.is_empty() => StatusCode::NO_CONTENT.into_response(),
        Ok(true) => {
            edited(&state, work).await;
            // A picture chosen may not be fetched yet: told again once it is.
            if let Err(err) = metadata::artwork::queue(&state.jobs, Class::Waiting).await {
                tracing::warn!("fetching pictures can't be queued: {err}");
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

// ---- Scan its folder ------------------------------------------------------

/// Scans the folders a work's files are in now, for changed or new files.
#[utoipa::path(
    post,
    path = "/works/{id}/scan",
    operation_id = "scan_work",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 202, description = "The scan is queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work, or it has no files", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let locations = match state.catalog.work_locations(work).await {
        Ok(locations) if !locations.is_empty() => locations,
        Ok(_) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    if let Err(err) = state.catalog.retry_failed_probes(&locations).await {
        tracing::error!(%work, "files that couldn't be probed can't be tried again: {err}");
    }
    if let Err(err) = playback::probe::queue(&state.jobs, &locations, Class::Waiting).await {
        tracing::error!(%work, "probes can't be queued: {err}");
    }
    match scan::queue(&state.jobs, &locations, Class::Waiting).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => internal(&err),
    }
}

// ---- Forget its files that can't play ------------------------------------

/// A title's files that can't play now: what its Forget forgets.
#[derive(Serialize, ToSchema)]
pub(crate) struct UnplayableInfo {
    /// Those a scan found gone from their folder.
    missing: i64,
    /// Those in a folder the server can't reach now.
    offline: i64,
    /// Its copies with a file that plays now, which Forget leaves.
    playable: i64,
}

/// A title's files that can't play now, its seasons' and episodes' too, in
/// the libraries the profile sees: missing, or in an offline folder (but
/// for a disc of a stack while another of its discs plays).
#[utoipa::path(
    get,
    path = "/works/{id}/unplayable",
    operation_id = "get_unplayable",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Its files that can't play", body = UnplayableInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn unplayable(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(manager(&state, &headers).await);
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let access = take!(crate::profile_limits::seen(&state, &viewer, work).await).access;
    match state.catalog.unplayable_files(&access, work).await {
        Ok(found) => Json(UnplayableInfo { missing: found.missing, offline: found.offline, playable: found.playable })
            .into_response(),
        Err(err) => internal(&err),
    }
}

/// Forgets a title's files that can't play now, as `/unplayable` lists
/// them, offline ones among them: an administrator says they're gone for
/// good (scanning.md#finding-changes). Nothing on disk is touched, and
/// files that play stay. Copies left with no file go, and works with no
/// copy left go as catalog.md#when-works-go says. Can't be undone.
#[utoipa::path(
    post,
    path = "/works/{id}/forget",
    operation_id = "forget_unplayable",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Forgotten", body = crate::libraries::Forgotten),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
        (status = 409, description = "A folder its files are in is being scanned", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn forget(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(manager(&state, &headers).await);
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let access = take!(crate::profile_limits::seen(&state, &viewer, work).await).access;
    // Asked before they go: every library with the title may show it unavailable.
    let mut shown = match state.catalog.libraries_holding(&[work]).await {
        Ok(holding) => holding.libraries,
        Err(err) => return internal(&err),
    };
    // A scan running holds the files it knows: they're forgotten once it's
    // done, if they still can't play then.
    match state
        .catalog
        .forget_unplayable(&access, work, &scan::names(&state.context), |location| {
            crate::libraries::scanning(&state, location)
        })
        .await
    {
        Ok(Some(forgot)) => {
            if !forgot.libraries.is_empty() {
                // One its files were hidden in already, long missing, no longer has it.
                shown.extend(&forgot.libraries);
                shown.sort_unstable();
                shown.dedup();
                crate::libraries::publish_files_left(&state, &forgot.libraries, &shown);
            }
            Json(crate::libraries::Forgotten { files: forgot.files }).into_response()
        }
        Ok(None) => ApiError::new(ErrorCode::Conflict, "libraries.folderBeingChecked").into_response(),
        Err(err) => internal(&err),
    }
}
