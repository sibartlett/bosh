//! Requests and wants ([automation.md](../../../specs/automation.md#the-api)):
//! a profile whose Wanting limit lets it asks for a movie, or a show's
//! seasons, all of it or its coming episodes, into a library with an
//! import target; it goes straight to Radarr or Sonarr. The profile's own
//! requests and wants, or everyone's for administrators; a member sees
//! only itself among who asked. Administrators set where each library's
//! requests go: its import target, a Radarr or Sonarr connection and a
//! root folder there.

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{Asked, RequestRow, WantListed};
use i18n::Text;
use integrations::Role;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::events::{Audience, Event, EventType, Hub};
use crate::{AppState, Viewer};

/// The most wants one answer lists.
const WANTS_AT_MOST: u32 = 1000;

/// A request (`POST /requests`): a work here, by its id, or a title that
/// isn't here, by TMDB's id and its kind. A movie, a show (with `seasons`,
/// or `episodes`), or a show's season.
#[derive(Deserialize, ToSchema)]
pub(crate) struct RequestBody {
    /// The movie, show or season asked for.
    work: Option<Uuid>,
    /// Instead of `work`, a title that isn't here: TMDB's id for it, as its
    /// card gives it (automation.md#titles-that-arent-here).
    tmdb: Option<String>,
    /// With `tmdb`: `movie` or `show`.
    kind: Option<String>,
    /// For a show: the seasons asked for.
    seasons: Option<Vec<u32>>,
    /// For a show, without `seasons`: `all` (the whole show, the default)
    /// or `coming` (only episodes still to air).
    episodes: Option<String>,
    /// The library it goes to; needed when more than one could take it.
    library: Option<Uuid>,
}

/// A request, with how it's going. In the profile's own list, every count
/// and state is of the episodes the profile sees now.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestView {
    id: Uuid,
    /// The movie or show.
    work: Uuid,
    /// `movie` or `show`.
    kind: String,
    title: String,
    year: Option<i64>,
    /// Its poster, where it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<crate::artwork::PictureInfo>,
    /// TMDB's id for it, where it's known: how a box set's film that
    /// isn't here knows it's been asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    tmdb: Option<String>,
    library: Uuid,
    /// `all` (a movie, or the whole show), `coming`, or `seasons`.
    episodes: &'static str,
    /// The seasons asked for (with `seasons`, or besides `coming`), or the
    /// specials (0) besides `all`.
    seasons: Vec<u32>,
    /// The profile that made it.
    profile: Uuid,
    /// Everyone who asked for what it wants, for administrators; a
    /// member, only itself.
    by: Vec<Uuid>,
    /// Their names, in `by`'s order ("Requested by Simon and you"); empty
    /// for a profile that's gone.
    names: Vec<String>,
    /// When it was made, in milliseconds since 1970.
    made: i64,
    /// `requested` (which covers a title not yet out or not yet found),
    /// `searching`, `downloading`, `importing`, `available`, `gone` (all of
    /// what it asked for came, and none of it is here any more) or `failed`.
    state: &'static str,
    /// Why it failed: `download_failed`, `import_blocked`, `ignored`,
    /// `removed` (taken out of Radarr or Sonarr), `not_searched` (it never
    /// took the search).
    failure: Option<String>,
    /// While importing, `not_found` once Radarr or Sonarr has had the file a
    /// while and the library's scans haven't found it in its folders (its
    /// root folder isn't one of them).
    note: Option<String>,
    /// While downloading, how much is done, 0 to 1.
    progress: Option<f64>,
    /// While downloading, when it's expected done, in milliseconds since
    /// 1970.
    done_at: Option<i64>,
    /// How many works it wants (a movie, or a show's episodes), and how
    /// many of them came and are still here.
    wanted: u32,
    here: u32,
    /// Whether it still waits for a copy of an episode that's out, of
    /// `seasons` or of the whole show, not only for what's still to air.
    seasons_waiting: bool,
    /// What it asks for that isn't here and that it doesn't want any more,
    /// as it came and has gone: to ask for again.
    gone: Vec<RequestGoneView>,
    /// Whether its profile has watched all it asked for: the film, or
    /// every episode of the seasons asked for. Never for a whole show or
    /// its coming episodes. A watched request leaves the profile's own
    /// lists (web.md#requests-and-the-calendar).
    watched: bool,
    /// For administrators listing everyone's (`all=true`): of `by`, those
    /// that have watched all it asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    watched_by: Option<Vec<Uuid>>,
    /// Once it's available, when it became so (its last want met), in
    /// milliseconds since 1970: Ready to watch's "Since 4 days ago", and
    /// its order.
    #[serde(skip_serializing_if = "Option::is_none")]
    ready_at: Option<i64>,
    /// Once it's available, whether anything it asked for plays now: not
    /// while its files can't be reached, or are missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    plays: Option<bool>,
}

/// A film, or a season's episodes that are out or have no date, to ask for
/// again: asking for them wants them anew on the request there is. Not one
/// whose file is only missing for now.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestGoneView {
    /// `null` for a film.
    season: Option<i64>,
    /// Whether the request still has others of the season on their way.
    waiting: bool,
}

/// A page of the profile's requests, or everyone's.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestList {
    /// The newest first.
    requests: Vec<RequestView>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

/// A want, as listed.
#[derive(Serialize, ToSchema)]
pub(crate) struct WantView {
    id: Uuid,
    /// A movie or an episode.
    work: Uuid,
    /// `movie` or `episode`.
    kind: String,
    title: String,
    /// An episode's show; a movie itself.
    show: Uuid,
    show_title: String,
    season: Option<i64>,
    number: Option<i64>,
    library: Uuid,
    /// `recording`, `request` or `fulfiller` (a title Radarr or Sonarr
    /// monitors that no request covers).
    reason: String,
    /// `wanted`, `recording`, `searching`, `downloading`, `importing`,
    /// `met`, `missed` or `failed`.
    state: String,
    /// Why it was missed or failed.
    failure: Option<String>,
    /// While importing, `not_found`, as a request's `note` says.
    note: Option<String>,
    progress: Option<f64>,
    done_at: Option<i64>,
    /// When it was made, and when it stops being wanted, in milliseconds
    /// since 1970.
    since: i64,
    until: Option<i64>,
    /// Who asked: everyone, for administrators; a member, only itself.
    by: Vec<Uuid>,
}

/// Wants, newest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct WantList {
    wants: Vec<WantView>,
    /// There were more than were listed.
    more: bool,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RequestsQuery {
    /// Everyone's: for administrators.
    all: Option<bool>,
    /// How many, 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// Where the page before ended: its `next`.
    after: Option<String>,
    /// Only those in this state: `requested`, `searching`, `downloading`,
    /// `importing`, `available`, `gone` or `failed`.
    state: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct WantedQuery {
    /// Everyone's: for administrators. Without it (or `work`), the
    /// profile's own.
    all: Option<bool>,
    /// Every want of this work (a movie, or a show's or season's
    /// episodes) the profile sees, whoever asked.
    work: Option<Uuid>,
    state: Option<String>,
    /// `recording`, `request` or `fulfiller`.
    reason: Option<String>,
    library: Option<Uuid>,
    /// How many, 1 to 1000; 200 unless asked.
    limit: Option<u32>,
}

/// Whether the viewer may request: an administrator's main profile
/// always, its other profiles never, anyone else by its Wanting limit
/// (accounts.md#limits).
async fn may_request(state: &AppState, viewer: &Viewer) -> Result<(), Box<Response>> {
    if may(state, viewer).await? {
        Ok(())
    } else {
        Err(Box::new(ApiError::new(ErrorCode::Forbidden, "requests.notAllowed").into_response()))
    }
}

/// Whether the viewer may request, as [`may_request`] tells.
pub(crate) async fn may(state: &AppState, viewer: &Viewer) -> Result<bool, Box<Response>> {
    let unreadable = |err| Box::new(crate::profile_limits::unreadable(err));
    let who = state.seer.who(viewer.profile).await.map_err(unreadable)?;
    let who = limits::Who { admin: viewer.admin, ..who };
    let own = state.seer.limits().of(viewer.profile).await.map_err(unreadable)?;
    Ok(limits::may_request(&who, &own))
}

/// Where a profile with `access` can send requests
/// ([`::automation::Automation::places`]): nowhere without automation.
pub(crate) async fn places(
    state: &AppState,
    profile: Uuid,
    access: &catalog::Access,
) -> Result<Vec<::automation::Place>, Box<Response>> {
    let Some(automation) = state.automation.get() else { return Ok(Vec::new()) };
    let asker = ::automation::Asker { profile, access: access.clone() };
    automation.places(&asker).await.map_err(|err| Box::new(refused(err)))
}

/// Has the requests that went with a profile or library just deleted
/// released in Radarr or Sonarr soon, rather than at their next read.
pub(crate) async fn release_soon(state: &AppState) {
    if let Some(automation) = state.automation.get() {
        automation.release_soon().await;
    }
}

fn automation(state: &AppState) -> Result<&::automation::Automation, Box<Response>> {
    state
        .automation
        .get()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "requests.off").into_response()))
}

/// A refusal as its answer.
fn refused(err: ::automation::RequestError) -> Response {
    use ::automation::RequestError;
    match err {
        RequestError::NotFound => ApiError::not_found().into_response(),
        RequestError::Invalid { field, why } => ApiError::invalid(field, why).into_response(),
        RequestError::NoLibrary => ApiError::new(ErrorCode::NoLibrary, "requests.noLibrary").into_response(),
        RequestError::AlreadyHere => ApiError::new(ErrorCode::AlreadyHere, "requests.alreadyHere").into_response(),
        RequestError::ConnectionDown { connection, name, failing } => {
            let words = if failing {
                Text::new("requests.connectionFailing").with("name", name)
            } else {
                Text::new("requests.connectionDown").with("name", name)
            };
            ApiError::new(ErrorCode::ConnectionDown, words)
                .with_details(serde_json::json!({ "connection": connection }))
                .into_response()
        }
        RequestError::Failed(err) => internal_error!("requests.unreadable", "a request can't be made or read: {err}"),
    }
}

/// Requests a work: a movie, or a show's seasons, all of it or its coming
/// episodes; or a title that isn't here, by TMDB's id. It goes straight to
/// Radarr or Sonarr; asking again for what failed sends it again.
#[utoipa::path(
    post,
    path = "/requests",
    operation_id = "request_work",
    tag = "automation",
    request_body = RequestBody,
    responses(
        (status = 201, description = "Requested, or the profile's request widened", body = RequestView),
        (status = 400, description = "The body can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile's Wanting limit is off; or, for `tmdb`, the profile isn't shown titles that aren't here", body = ApiError),
        (status = 404, description = "No such work the profile sees; for `tmdb`, no such title kept, or TMDB no longer has it", body = ApiError),
        (status = 409, description = "`already_here`: nothing to get, or the profile asked already; for `tmdb`, a work here, which `details.work` names", body = ApiError),
        (status = 422, description = "`invalid` (`seasons` and `episodes` together, either on a movie, more than one library to pick from, `tmdb` without a `kind` of `movie` or `show`, or not an id), or `no_library`", body = ApiError),
        (status = 503, description = "`connection_down`: Radarr or Sonarr can't be reached, or is busy or failing, `details.connection` names it; for `tmdb`, `unavailable`: TMDB can't be asked", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn request(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<RequestBody>, JsonRejection>,
) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    take!(may_request(&state, &viewer).await);
    let automation = take!(automation(&state));
    let episodes = match body.episodes.as_deref() {
        None => None,
        Some("all") => Some(::automation::EpisodesAsked::All),
        Some("coming") => Some(::automation::EpisodesAsked::Coming),
        Some(_) => return ApiError::invalid("episodes", "requests.invalid.episodes").into_response(),
    };
    let asker = ::automation::Asker { profile: viewer.profile, access };
    // A work here, by its id; a title that isn't here, by TMDB's id
    // (automation.md#titles-that-arent-here).
    let requested = match (body.work, body.tmdb) {
        (Some(_), Some(_)) => return ApiError::invalid("tmdb", "requests.invalid.workAndTmdb").into_response(),
        (Some(work), None) => {
            let ask = ::automation::Ask { work, seasons: body.seasons, episodes, library: body.library };
            automation.request(&asker, &ask).await
        }
        (None, Some(tmdb)) => {
            let title = Title { kind: body.kind, tmdb, seasons: body.seasons, episodes, library: body.library };
            take!(request_title(&state, &viewer, automation, &asker, title).await)
        }
        (None, None) => return ApiError::invalid("work", "requests.invalid.noWork").into_response(),
    };
    match requested {
        Ok(made) => {
            let row = match state.catalog.request(made.request).await {
                Ok(Some(row)) => row,
                Ok(None) => return ApiError::not_found().into_response(),
                Err(err) => return internal_error!("requests.unreadable", "a request can't be read: {err}"),
            };
            match views(&state, &viewer, &asker.access, false, vec![row]).await {
                Ok(mut views) => match views.pop() {
                    Some(view) => (StatusCode::CREATED, Json(view)).into_response(),
                    None => ApiError::not_found().into_response(),
                },
                Err(response) => *response,
            }
        }
        Err(err) => refused(err),
    }
}

/// A request for a title that isn't here, as asked.
struct Title {
    kind: Option<String>,
    tmdb: String,
    seasons: Option<Vec<u32>>,
    episodes: Option<::automation::EpisodesAsked>,
    library: Option<Uuid>,
}

/// Requests a title that isn't here (automation.md#titles-that-arent-here).
/// Refused for a profile not shown such titles before anything is matched
/// against works, so the answer says nothing of what the server holds;
/// one that's here answers `already_here` with its work, unless it's here
/// by a request alone: its work is then requested. Else its work is
/// made from the reference in the library the request goes to, matched to
/// TMDB's id at once (a show's seasons and episodes with it), and
/// requested; a request that fails takes back the work it made.
async fn request_title(
    state: &AppState,
    viewer: &Viewer,
    automation: &::automation::Automation,
    asker: &::automation::Asker,
    title: Title,
) -> Result<Result<::automation::Requested, ::automation::RequestError>, Box<Response>> {
    let invalid = |field, why| Box::new(ApiError::invalid(field, why).into_response());
    let Some(kind) = title.kind.as_deref() else { return Err(invalid("kind", "requests.invalid.noKind")) };
    let goes_to = match kind {
        "movie" => automation_api::Kind::Movies,
        "show" => automation_api::Kind::Shows,
        _ => return Err(invalid("kind", "requests.invalid.kind")),
    };
    if !crate::not_here::is_tmdb_id(&title.tmdb) {
        return Err(invalid("tmdb", "requests.invalid.tmdb"));
    }
    if !crate::not_here::shown(state, viewer, &asker.access).await? {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "notHere.notShown").into_response()));
    }
    let failed = |err: &catalog::CatalogError| Box::new(crate::works::internal(err));
    if let Some(work) = state.catalog.work_by_tmdb(kind, &title.tmdb).await.map_err(|err| failed(&err))? {
        // A card or a box set can still ask by TMDB's id for a work whose
        // last file has gone.
        if !state.catalog.on_record(work).await.map_err(|err| failed(&err))? {
            let Title { seasons, episodes, library, .. } = title;
            let ask = ::automation::Ask { work, seasons, episodes, library };
            let requested = automation.request(asker, &ask).await;
            use ::automation::RequestError::{AlreadyHere, NotFound};
            if !matches!(requested, Err(AlreadyHere | NotFound)) {
                return Ok(requested);
            }
        }
        return Err(Box::new(
            ApiError::new(ErrorCode::AlreadyHere, "requests.alreadyHere")
                .with_details(serde_json::json!({ "work": work }))
                .into_response(),
        ));
    }
    // What a request would refuse anyway, before a work is made for it.
    if title.seasons.is_some() && title.episodes.is_some() {
        return Err(invalid("seasons", "requests.invalid.seasonsAndEpisodes"));
    }
    if kind == "movie" && (title.seasons.is_some() || title.episodes.is_some()) {
        return Err(invalid("seasons", "requests.invalid.movieParts"));
    }
    if title.seasons.as_ref().is_some_and(|s| s.is_empty() || s.len() > ::automation::SEASONS_AT_MOST) {
        return Err(invalid("seasons", "requests.invalid.seasons"));
    }
    let library = match automation.library_for_title(asker, goes_to, title.library).await {
        Ok(library) => library,
        Err(err) => return Ok(Err(err)),
    };
    // Kept, or fetched now: a box set's missing film is named by TMDB's id
    // alone, with no reference kept for it.
    match metadata::not_here::fetch_title(&state.catalog, &state.connections, kind, &title.tmdb).await {
        Ok(Some(_)) => {}
        Ok(None) => return Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => return Err(Box::new(crate::not_here::provider_failed(&err))),
    }
    let made = state.catalog.work_for_title(kind, &title.tmdb, library).await.map_err(|err| failed(&err))?;
    let Some((work, made)) = made else { return Err(Box::new(ApiError::not_found().into_response())) };
    let take_back = || async {
        if made && let Err(err) = automation.take_back_title(work, kind, &title.tmdb).await {
            tracing::warn!(%work, "a work made for a request that failed can't be taken back: {err}");
        }
    };
    let matched = crate::manage::fix_and_tell(state, work, None, &[], "tmdb", &title.tmdb, vec![library]).await;
    let work = match matched.map(|(fixed, _)| fixed) {
        Ok(metadata::fix::Fixed::Merged { into }) => into,
        Ok(metadata::fix::Fixed::NotFound) => {
            take_back().await;
            return Err(Box::new(ApiError::not_found().into_response()));
        }
        Ok(_) => work,
        Err(err) => {
            take_back().await;
            return Err(Box::new(crate::manage::fix_failed(&err)));
        }
    };
    let ask = ::automation::Ask { work, seasons: title.seasons, episodes: title.episodes, library: Some(library) };
    let requested = automation.request(asker, &ask).await;
    if requested.is_err() {
        take_back().await;
    }
    Ok(requested)
}

/// What the profile may request, and where requests go
/// (automation.md#the-api): what the web client draws Request by.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestOptions {
    /// Whether it may request: its Wanting limit lets it, and a library it
    /// sees takes requests.
    may: bool,
    /// Whether it's shown titles that aren't here, to request
    /// (automation.md#titles-that-arent-here): Search everywhere, Requests'
    /// rows. Said once here, TMDB's connection with it, so each agrees.
    not_here: NotHere,
    /// The libraries it sees that take requests, movies' first; none when
    /// it may not request, but for an administrator.
    libraries: Vec<RequestPlace>,
    /// Whether it has requests it sees now (by its current Access), made
    /// while it could, that it hasn't watched; for an administrator,
    /// whether anyone has: its Requests page stays while it has them,
    /// whether or not it may make more.
    requests: bool,
}

/// Whether a profile is shown titles that aren't here.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[schema(as = TitlesNotHere)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NotHere {
    /// Not shown them: its access isn't the whole server, or it may not
    /// request.
    Off,
    /// It would be, but TMDB, which they come from, isn't connected.
    NoTmdb,
    /// Shown them.
    On,
}

/// A library that takes requests.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestPlace {
    library: Uuid,
    /// The library's name.
    name: String,
    /// `movies` or `shows`.
    kind: &'static str,
}

/// Whether the profile may request, and the libraries its requests can go
/// to.
#[utoipa::path(
    get,
    path = "/requests/options",
    operation_id = "get_request_options",
    tag = "automation",
    responses(
        (status = 200, description = "What it may request, and where", body = RequestOptions),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn options(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let may = take!(may(&state, &viewer).await);
    // An administrator is told where requests go whether or not it may
    // make them: it lets others.
    let libraries: Vec<RequestPlace> = if may || viewer.admin {
        take!(places(&state, viewer.profile, &access).await)
            .into_iter()
            .map(|p| RequestPlace {
                library: p.library,
                name: p.library_name,
                kind: ::automation::library_kind(p.kind),
            })
            .collect()
    } else {
        Vec::new()
    };
    let may = may && !libraries.is_empty();
    // Only those its limits now let it see count: its own it hasn't
    // watched, or for an administrator anyone's, as its pages list them.
    let (whose, filter) = if viewer.admin {
        (None, catalog::RequestsFilter::default())
    } else {
        (Some(viewer.profile), catalog::RequestsFilter { unwatched: true, ..catalog::RequestsFilter::default() })
    };
    let requests = match state.catalog.requests_page(whose, &access, None, 1, filter).await {
        Ok(some) => !some.is_empty(),
        Err(err) => return internal_error!("requests.unreadable", "requests can't be read: {err}"),
    };
    // As not_here::shown tells it, from what's known; then whether TMDB is
    // there to give them.
    let not_here = if !(may && access.is_everything()) {
        NotHere::Off
    } else if crate::not_here::tmdb_connected(&state).await {
        NotHere::On
    } else {
        NotHere::NoTmdb
    };
    Json(RequestOptions { may, not_here, libraries, requests }).into_response()
}

/// The profile's requests, or everyone's for administrators (`all=true`),
/// a page at a time: only those of titles the profile sees now; with
/// `state`, only those in it.
#[utoipa::path(
    get,
    path = "/requests",
    operation_id = "list_requests",
    tag = "automation",
    params(RequestsQuery),
    responses(
        (status = 200, description = "Requests, the newest first", body = RequestList),
        (status = 400, description = "`limit` or `after` can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`all=true` from someone not an administrator", body = ApiError),
        (status = 422, description = "`state` isn't a request's state", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<RequestsQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let Ok(Query(query)) = query else { return crate::paging::bad_query() };
    let all = query.all.unwrap_or(false);
    if all && !viewer.admin {
        return ApiError::new(ErrorCode::Forbidden, "errors.adminsOnly").into_response();
    }
    let limit = take!(crate::paging::limit(query.limit));
    let after = take!(crate::paging::after::<i64>(query.after.as_deref()))
        .map(|(id, made)| catalog::RequestsAfter { made, id });
    let wanted_state = query.state.as_deref();
    if wanted_state.is_some_and(|wanted| !catalog::REQUEST_STATES.contains(&wanted)) {
        return ApiError::invalid("state", "requests.invalid.state").into_response();
    }
    let profile = (!all).then_some(viewer.profile);
    let filter = catalog::RequestsFilter { state: wanted_state, unwatched: false };
    let mut rows = match state.catalog.requests_page(profile, &access, after, limit + 1, filter).await {
        Ok(rows) => rows,
        Err(err) => return internal_error!("requests.unreadable", "requests can't be read: {err}"),
    };
    let next = (rows.len() > limit as usize).then(|| {
        rows.truncate(limit as usize);
        rows.last().map(|last| crate::paging::write_keys(last.id, &last.made))
    });
    match views(&state, &viewer, &access, all, rows).await {
        Ok(requests) => Json(RequestList { requests, next: next.flatten() }).into_response(),
        Err(response) => *response,
    }
}

/// Removes a request: its profile's, or any for an administrator. Its
/// profile leaves the wants it shares; Radarr or Sonarr stops looking only
/// for what no other request asks for, never for what it looked for before
/// any request. Files are never deleted.
#[utoipa::path(
    delete,
    path = "/requests/{id}",
    operation_id = "remove_request",
    tag = "automation",
    params(("id" = Uuid, Path, description = "The request's id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such request of the profile's", body = ApiError),
        (status = 503, description = "`connection_down`: Radarr or Sonarr can't be reached, or is busy or failing, so nothing changed", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else { return ApiError::unauthorized().into_response() };
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let automation = take!(automation(&state));
    match automation.remove_request(viewer.profile, viewer.admin, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => refused(err),
    }
}

/// Wants: the profile's own, or everyone's for administrators (`all=true`),
/// or every want of a work the profile sees (`work`); filtered by state,
/// reason and library.
#[utoipa::path(
    get,
    path = "/wanted",
    operation_id = "list_wanted",
    tag = "automation",
    params(WantedQuery),
    responses(
        (status = 200, description = "Wants, the newest first", body = WantList),
        (status = 400, description = "A filter can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`all=true` from someone not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn wanted(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<WantedQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = take!(crate::profile_limits::viewer_and_access(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    let all = query.all.unwrap_or(false);
    if all && !viewer.admin {
        return ApiError::new(ErrorCode::Forbidden, "errors.adminsOnly").into_response();
    }
    let limit = query.limit.unwrap_or(200);
    if !(1..=WANTS_AT_MOST).contains(&limit) {
        return ApiError::invalid("limit", "requests.invalid.limit").into_response();
    }
    let filter = catalog::WantsFilter {
        by: (!all && query.work.is_none()).then_some(viewer.profile),
        work: query.work,
        state: query.state,
        reason: query.reason,
        library: query.library,
        access,
        limit: limit + 1,
        recordings_of: (!viewer.admin).then_some(viewer.profile),
    };
    let mut wants = match state.catalog.wants(&filter).await {
        Ok(wants) => wants,
        Err(err) => return internal_error!("requests.unreadable", "wants can't be read: {err}"),
    };
    let more = wants.len() > limit as usize;
    wants.truncate(limit as usize);
    let wants = wants.into_iter().map(|w| want_view(w, &viewer)).collect();
    Json(WantList { wants, more }).into_response()
}

/// Who asked, as `viewer` may see it: everyone for administrators; a
/// member, only itself.
pub fn who_asked(by: Vec<Uuid>, viewer: &Viewer) -> Vec<Uuid> {
    if viewer.admin { by } else { by.into_iter().filter(|p| *p == viewer.profile).collect() }
}

fn want_view(want: WantListed, viewer: &Viewer) -> WantView {
    let importing = want.state == "importing";
    let (failure, note) = if importing { (None, want.note) } else { (want.note, None) };
    WantView {
        id: want.id,
        work: want.work,
        kind: want.kind,
        title: want.title,
        show: want.root,
        show_title: want.root_title,
        season: want.season,
        number: want.number,
        library: want.library,
        reason: want.reason,
        state: want.state,
        failure,
        note,
        progress: want.progress,
        done_at: want.done_at,
        since: want.since,
        until: want.until,
        by: who_asked(want.by, viewer),
    }
}

/// Requests as listed, with how each is going by the episodes `access` sees
/// (an administrator's, every one); listing everyone's (`all`), with who has
/// watched each.
async fn views(
    state: &AppState,
    viewer: &Viewer,
    access: &catalog::Access,
    all: bool,
    rows: Vec<RequestRow>,
) -> Result<Vec<RequestView>, Box<Response>> {
    let failed =
        |err: catalog::CatalogError| Box::new(internal_error!("requests.unreadable", "requests can't be read: {err}"));
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let wants = state.catalog.requests_wants(&ids, access).await.map_err(failed)?;
    let asked: Vec<Uuid> = rows.iter().map(|r| r.work).collect();
    let works = state.catalog.requestables(&asked).await.map_err(failed)?;
    let shown: Vec<Uuid> = works.keys().copied().collect();
    let posters: HashMap<Uuid, crate::artwork::PictureInfo> = state
        .catalog
        .chosen_pictures(&shown, "poster")
        .await
        .map_err(failed)?
        .into_iter()
        .map(|(work, poster)| (work, crate::artwork::PictureInfo::new(work, poster)))
        .collect();
    // Who asked, by name: each profile read once.
    let mut names: HashMap<Uuid, String> = HashMap::new();
    for row in &rows {
        let asked = wants.get(&row.id).into_iter().flatten().flat_map(|w| w.by.iter().copied());
        for profile in who_asked(asked.chain([row.profile]).collect(), viewer) {
            if let std::collections::hash_map::Entry::Vacant(slot) = names.entry(profile) {
                slot.insert(state.accounts.profile_name(profile).await.ok().flatten().unwrap_or_default());
            }
        }
    }
    // Who asked for each, and who of them has watched all it asked for
    // (everyone who asked on Everyone's; otherwise the request's profile).
    let asked_by: HashMap<Uuid, Vec<Uuid>> = rows
        .iter()
        .map(|row| {
            let theirs = wants.get(&row.id).map(Vec::as_slice).unwrap_or_default();
            let mut by: Vec<Uuid> = theirs.iter().flat_map(|w| w.by.iter().copied()).collect();
            by.push(row.profile);
            by.sort();
            by.dedup();
            (row.id, who_asked(by, viewer))
        })
        .collect();
    let asking: Vec<(Uuid, Uuid)> = if all {
        asked_by.iter().flat_map(|(request, by)| by.iter().map(|p| (*request, *p))).collect()
    } else {
        rows.iter().map(|row| (row.id, row.profile)).collect()
    };
    let watched = state.catalog.requests_watched(&asking, access).await.map_err(failed)?;
    let mut gone = state.catalog.requests_gone(&rows, access).await.map_err(failed)?;
    let mut goings: HashMap<Uuid, Going> = wants.iter().map(|(id, wants)| (*id, going(wants))).collect();
    let met = rows.iter().filter(|r| goings.get(&r.id).is_some_and(|going| going.state == "available"));
    let here = state.catalog.requests_here(met, access).await.map_err(failed)?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let theirs = wants.get(&row.id).map(Vec::as_slice).unwrap_or_default();
            let work = works.get(&row.work);
            let (episodes, seasons) = asked_view(&row.asked);
            let by = asked_by.get(&row.id).cloned().unwrap_or_default();
            let watched_by: Vec<Uuid> = by.iter().copied().filter(|p| watched.contains(&(row.id, *p))).collect();
            let plays = here.get(&row.id).copied();
            let mut going = goings.remove(&row.id).unwrap_or_else(|| going(theirs));
            if going.state == "available" && plays.is_none() {
                going.state = "gone";
            }
            RequestView {
                id: row.id,
                work: row.work,
                kind: work.map(|w| w.kind.clone()).unwrap_or_default(),
                title: work.map(|w| w.title.clone()).unwrap_or_default(),
                year: work.and_then(|w| w.year),
                poster: posters.get(&row.work).cloned(),
                tmdb: work.and_then(|w| w.tmdb).map(|id| id.to_string()),
                library: row.library,
                episodes,
                seasons,
                profile: row.profile,
                names: by.iter().map(|p| names.get(p).cloned().unwrap_or_default()).collect(),
                by,
                made: row.made,
                state: going.state,
                failure: going.failure,
                note: going.note,
                progress: going.progress,
                done_at: going.done_at,
                wanted: u32::try_from(theirs.len()).unwrap_or(u32::MAX),
                here: u32::try_from(theirs.iter().filter(|w| w.state == "met" && w.here).count()).unwrap_or(u32::MAX),
                seasons_waiting: seasons_waiting(&row.asked, theirs),
                gone: gone
                    .remove(&row.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|g| RequestGoneView { season: g.season, waiting: g.waiting })
                    .collect(),
                watched: watched.contains(&(row.id, row.profile)),
                watched_by: all.then_some(watched_by),
                ready_at: (going.state == "available").then(|| ready_at(theirs)).flatten(),
                plays,
            }
        })
        .collect())
}

fn asked_view(asked: &Asked) -> (&'static str, Vec<u32>) {
    (asked.episodes(), asked.seasons.iter().copied().collect())
}

/// Whether an episode that's out of the seasons `asked` names, or of the
/// whole show, isn't here yet.
pub fn seasons_waiting(asked: &Asked, wants: &[WantListed]) -> bool {
    wants.iter().any(|w| {
        let asked = w.season.and_then(|n| u32::try_from(n).ok()).is_some_and(|n| asked.asks_season(n));
        asked && !w.to_air && w.state != "met"
    })
}

/// How a request is going, by its wants.
#[derive(Default)]
pub struct Going {
    pub state: &'static str,
    pub failure: Option<String>,
    note: Option<String>,
    pub progress: Option<f64>,
    done_at: Option<i64>,
}

/// A request is available once every want is met; failed while one has
/// failed; else as far as its furthest want has come. Whether what came is
/// still here is told apart from this ([`views`]). The catalog's
/// `requests_by_wants` narrows to a state by the same rule: keep the two
/// alike.
pub fn going(wants: &[WantListed]) -> Going {
    let plain = |state| Going { state, ..Going::default() };
    if wants.is_empty() {
        return plain("requested");
    }
    if wants.iter().all(|w| w.state == "met") {
        return plain("available");
    }
    if let Some(failed) = wants.iter().find(|w| w.state == "failed") {
        return Going { failure: failed.note.clone(), ..plain("failed") };
    }
    if wants.iter().any(|w| w.state == "importing") {
        let note = wants.iter().filter(|w| w.state == "importing").find_map(|w| w.note.clone());
        return Going { note, ..plain("importing") };
    }
    let downloading: Vec<&WantListed> = wants.iter().filter(|w| w.state == "downloading").collect();
    if !downloading.is_empty() {
        #[expect(clippy::cast_precision_loss, reason = "a fraction, shown as a percentage")]
        let progress = downloading.iter().map(|w| w.progress.unwrap_or(0.0)).sum::<f64>() / downloading.len() as f64;
        let done_at = downloading.iter().filter_map(|w| w.done_at).max();
        return Going { progress: Some(progress), done_at, ..plain("downloading") };
    }
    if wants.iter().any(|w| w.state == "searching") {
        return plain("searching");
    }
    plain("requested")
}

/// When a request's last want was met: for one that's available.
fn ready_at(wants: &[WantListed]) -> Option<i64> {
    wants.iter().filter_map(|w| w.ended).max()
}

/// Whether what `arrived` made the profile's request available, by the wants
/// `access` sees: the last of those was met then, not before.
pub(crate) async fn became_ready(
    state: &AppState,
    access: &catalog::Access,
    arrived: &notifications::inbox::Incoming,
) -> Result<bool, catalog::CatalogError> {
    let (Some(work), Ok(library)) = (arrived.subject, Uuid::parse_str(&arrived.detail)) else { return Ok(false) };
    let Some(request) = state.catalog.request_of(arrived.profile, work, library).await? else { return Ok(false) };
    let wants = state.catalog.requests_wants(&[request.id], access).await?.remove(&request.id).unwrap_or_default();
    Ok(going(&wants).state == "available" && ready_at(&wants).is_none_or(|at| at >= arrived.first))
}

/// Publishes wants' changes as events, each to the profiles that asked and
/// see its work and the administrators, until `changes` ends.
pub(crate) async fn send_changes(mut changes: tokio::sync::broadcast::Receiver<::automation::WantChange>, hub: Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let change = match changes.recv().await {
            Ok(change) => change,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let mut data = serde_json::Map::new();
        if !change.want.is_nil() {
            data.insert("want".into(), change.want.to_string().into());
        }
        if !change.work.is_nil() {
            data.insert("work".into(), change.work.to_string().into());
            data.insert("library".into(), change.library.to_string().into());
        }
        data.insert("state".into(), change.state.into());
        let audience =
            Audience::Wanted { profiles: change.profiles.into(), library: change.library, work: change.work };
        hub.publish(Event::new(EventType::WantChanged, audience, data));
    }
}

/// Where a library's requests go.
#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct ImportTargetView {
    /// The Radarr connection, for a movies library, or Sonarr, for shows.
    connection: Uuid,
    /// The root folder there, as the service sees it; null for the
    /// connection's own.
    root_folder: Option<String>,
}

/// A library's import target, if it has one.
#[derive(Serialize, ToSchema)]
pub(crate) struct ImportTargetAnswer {
    /// Null: it takes no requests.
    import_target: Option<ImportTargetView>,
}

async fn library_kind(state: &AppState, id: Uuid) -> Result<String, Box<Response>> {
    match state.catalog.library(id).await {
        Ok(Some(detail)) => Ok(detail.library.kind),
        Ok(None) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(internal_error!("libraries.unreadable", "a library can't be read: {err}"))),
    }
}

/// Where a library's requests go: its import target for automation.
#[utoipa::path(
    get,
    path = "/libraries/{id}/import-target",
    operation_id = "get_import_target",
    tag = "automation",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 200, description = "Its import target, or none", body = ImportTargetAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "No such library", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_import_target(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    take!(crate::libraries::admin(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    take!(library_kind(&state, id).await);
    match state.catalog.import_target(id).await {
        Ok(target) => Json(ImportTargetAnswer {
            import_target: target.map(|t| ImportTargetView { connection: t.connection, root_folder: t.root_folder }),
        })
        .into_response(),
        Err(err) => internal_error!("libraries.unreadable", "a library's import target can't be read: {err}"),
    }
}

/// Sets where a library's requests go: a Radarr connection for a movies
/// library, Sonarr for shows, and the root folder there. Its requests
/// follow the new one.
#[utoipa::path(
    put,
    path = "/libraries/{id}/import-target",
    operation_id = "set_import_target",
    tag = "automation",
    params(("id" = Uuid, Path, description = "The library's id")),
    request_body = ImportTargetView,
    responses(
        (status = 200, description = "Set", body = ImportTargetAnswer),
        (status = 400, description = "The body can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "No such library", body = ApiError),
        (status = 422, description = "A library that takes no requests, a connection that isn't Radarr for movies or Sonarr for shows, or a root folder it doesn't have", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_import_target(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<ImportTargetView>, JsonRejection>,
) -> Response {
    take!(crate::libraries::admin(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    let kind = take!(library_kind(&state, id).await);
    let wanted = match kind.as_str() {
        "movies" => "radarr",
        "shows" => "sonarr",
        _ => return ApiError::invalid("library", "requests.invalid.libraryKind").into_response(),
    };
    match state.connections.store().get(body.connection).await {
        Ok(Some(info)) if info.roles.contains(&Role::Fulfiller) && info.integration == wanted => {}
        Ok(_) => return ApiError::invalid("connection", "requests.invalid.connection").into_response(),
        Err(err) => return internal_error!("connections.unreadable", "the connections can't be read: {err}"),
    }
    let root_folder = body.root_folder.map(|f| f.trim().to_owned()).filter(|f| !f.is_empty());
    if let Some(folder) = &root_folder {
        if folder.chars().count() > automation_api::TEXT_AT_MOST {
            return ApiError::invalid("root_folder", "requests.invalid.rootFolder").into_response();
        }
        // Checked where the service can say; one it can't reach now is
        // taken as given, and its health says when it's gone.
        let fulfiller = state.connections.get(body.connection).as_deref().and_then(automation_api::fulfiller_of);
        if let Some(fulfiller) = fulfiller
            && let Ok(folders) = fulfiller.root_folders().await
            && !folders.iter().any(|f| f.path == *folder)
        {
            return ApiError::invalid("root_folder", "requests.invalid.rootFolder").into_response();
        }
        // It may have been removed while its service was asked.
        match state.connections.store().get(body.connection).await {
            Ok(Some(_)) => {}
            Ok(None) => return ApiError::invalid("connection", "requests.invalid.connection").into_response(),
            Err(err) => return internal_error!("connections.unreadable", "the connections can't be read: {err}"),
        }
    }
    let target = catalog::ImportTarget { connection: body.connection, root_folder };
    match state.catalog.set_import_target(id, Some(&target)).await {
        Ok(true) => Json(ImportTargetAnswer {
            import_target: Some(ImportTargetView { connection: target.connection, root_folder: target.root_folder }),
        })
        .into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal_error!("libraries.unreadable", "a library's import target can't be set: {err}"),
    }
}

/// Clears a library's import target: it takes no more requests. Those made
/// stay, and are followed again once it has one.
#[utoipa::path(
    delete,
    path = "/libraries/{id}/import-target",
    operation_id = "clear_import_target",
    tag = "automation",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 204, description = "Cleared"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "No such library", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn clear_import_target(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    take!(crate::libraries::admin(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match state.catalog.set_import_target(id, None).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal_error!("libraries.unreadable", "a library's import target can't be cleared: {err}"),
    }
}
