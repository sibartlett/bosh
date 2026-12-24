//! Files with problems ([scanning.md](../../../specs/scanning.md#errors)),
//! for administrators: the files the probe couldn't read, with the reason,
//! and trying one again now. They never stop the rest of a scan, and each
//! is tried again on the next scan someone asks for (Scan now, Check
//! again).

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{ProblemPlace, RetryProbe};
use context::time::rfc3339;
use jobs::Class;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::manager;
use crate::needs_match::LibraryName;
use crate::paging;

/// A file the probe couldn't read.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProblemInfo {
    /// The file's id.
    id: Uuid,
    library: LibraryName,
    /// Its whole path.
    path: String,
    /// `rejected`: FFprobe read it and found no video or audio it can
    /// play, or found it damaged; `unreadable`: it couldn't be opened just
    /// now (its disk or share asleep, its permissions). More may come.
    kind: String,
    /// Why a `rejected` file couldn't be read, as a code the client words:
    /// `ffprobe` (FFprobe rejected it: `reason` is what it said),
    /// `probe_too_long` (what FFprobe found is more than the catalog keeps),
    /// `answer_unreadable` (the transcoder's answer wasn't a probe) or
    /// `transcoder_refused` (the transcoder wouldn't read it).
    /// More may come. None for an `unreadable` file.
    #[serde(skip_serializing_if = "Option::is_none")]
    cause: Option<String>,
    /// What FFprobe said, as it said it, for a file it rejected.
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// How many times in a row it couldn't be opened.
    tries: i64,
    /// When it's tried again by itself, for one that couldn't be opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_at: Option<String>,
    /// Whether it's being tried again now: it stays listed until the probe
    /// has read it, or failed again.
    retrying: bool,
    /// It would be tried again now, but the server has no transcoder to
    /// read it: it's tried once one is available.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    needs_transcoder: bool,
}

/// A page of the files with problems, by library and path.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProblemList {
    items: Vec<ProblemInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every file with a problem.
    total: i64,
}

/// A page of the files with problems.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ProblemsQuery {
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`: the page after it.
    after: Option<String>,
}

/// The files the probe couldn't read, in every library, by library and
/// path, a page at a time.
#[utoipa::path(
    get,
    path = "/libraries/problems",
    operation_id = "list_problems",
    tag = "libraries",
    params(ProblemsQuery),
    responses(
        (status = 200, description = "A page of the files with problems", body = ProblemList),
        (status = 400, description = "`limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ProblemsQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = match paging::limit(query.limit) {
        Ok(limit) => usize::try_from(limit).unwrap_or(usize::MAX),
        Err(response) => return *response,
    };
    // Where the page before ended: its last file's library's place, its
    // location's, its path and its id.
    let after = match paging::after::<(i64, i64, String)>(query.after.as_deref()) {
        Ok(after) => after.map(|(id, (library, location, path))| ProblemPlace { library, location, path, id }),
        Err(response) => return *response,
    };
    // The prober's version now, as it takes files to probe: none without
    // a transcoder that can probe, when nothing is.
    let version = state
        .playback
        .get()
        .and_then(playback::Playback::transcoder)
        .filter(playback::Transcoder::can_probe)
        .map(|t| t.probe_version());
    match state.catalog.problem_files_after(version, after.as_ref(), limit).await {
        Ok(list) => Json(ProblemList {
            total: list.total,
            next: list.next.map(|p| paging::write_keys(p.id, &(p.library, p.location, p.path))),
            items: list
                .items
                .into_iter()
                .map(|file| ProblemInfo {
                    id: file.id,
                    library: LibraryName::new(file.library, file.library_name),
                    path: crate::needs_match::whole_path(&file.root, &file.path),
                    kind: if file.error.is_some() { "rejected" } else { "unreadable" }.to_owned(),
                    // Only FFprobe's own words are shown as they are: the
                    // server's own (a probe too long) go by their code.
                    reason: file.error.filter(|_| matches!(file.error_code.as_deref(), None | Some("ffprobe"))),
                    cause: file.error_code,
                    tries: file.tries,
                    retry_at: file.retry_at.map(rfc3339),
                    retrying: file.retrying,
                    needs_transcoder: file.waits_for_prober,
                })
                .collect(),
        })
        .into_response(),
        Err(err) => internal(&err),
    }
}

/// Tries a file with a problem again now: it's probed again ahead of other
/// work, and leaves the list once it reads; it stays meanwhile.
#[utoipa::path(
    post,
    path = "/libraries/problems/{file}/retry",
    operation_id = "retry_problem",
    tag = "libraries",
    params(("file" = Uuid, Path, description = "The file's id")),
    responses(
        (status = 202, description = "It's queued to be read again"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "The file has no problem now, or isn't there", body = ApiError),
        (status = 409, description = "Its folder is offline", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn retry(
    State(state): State<AppState>,
    headers: HeaderMap,
    file: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(file)) = file else {
        return ApiError::not_found().into_response();
    };
    match state.catalog.retry_probe(file).await {
        Ok(RetryProbe::Queued(location)) => {
            // The file alone, so a scan of its folder isn't stopped for
            // the folder's whole pass.
            let subject = playback::probe::file_subject(location, file);
            if let Err(err) = state.jobs.queue(playback::PROBE, &subject, Class::Waiting, true).await {
                tracing::error!(%file, "a file's probe can't be queued: {err}");
            }
            StatusCode::ACCEPTED.into_response()
        }
        Ok(RetryProbe::Offline) => ApiError::new(ErrorCode::Conflict, "problems.folderOffline").into_response(),
        Ok(RetryProbe::NoProblem) => ApiError::new(ErrorCode::NotFound, "problems.noProblem").into_response(),
        Err(err) => internal(&err),
    }
}

fn internal(err: &catalog::CatalogError) -> Response {
    internal_error!("errors.internal", "the files with problems can't be read or written: {err}")
}
