//! Activity → Tasks (web.md#activity): the server's job queue
//! (overview.md#work-and-the-scheduler), what runs, what waits by class
//! and kind and why, what waits out a failure, and what the scheduler runs
//! next; pausing and resuming a kind, running a job now, and cancelling
//! one. For confirmed administrators' web-client sessions only.
//!
//! Tasks never names who caused a job, only who paused a kind. A job's
//! subject is said as what it's for (a library, a location's folder, a
//! guide's or a lineup's connection by its name); no
//! kind yet is caused by a profile's playback, so none is left without its
//! subject or hidden from Run now and Cancel ([`hidden`]).

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use jobs::{Class, JobInfo, Why};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{error, session};
use crate::error::{ApiError, ErrorCode};

/// Jobs waiting out a failure listed at most.
const RETRYING_AT_MOST: u32 = 50;
/// A kind's jobs listed at most.
const KIND_AT_MOST: u32 = 20;
/// The longest kind named in a path.
pub(crate) const KIND_NAME_AT_MOST: usize = 64;

/// The queue, as Tasks shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct JobsAnswer {
    /// What runs now, the oldest first.
    running: Vec<RunningView>,
    /// What waits, by class in order, each with its kinds.
    waiting: Vec<KindView>,
    /// What waits out a failure, the soonest try first (50 at most).
    retrying: Vec<JobView>,
    /// How many wait out a failure in all.
    retrying_total: u64,
    /// The scheduler's next runs, the soonest first.
    coming: Vec<ComingView>,
    /// With `?kind=`, that kind's jobs waiting, in the order they'll run.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<KindJobs>,
}

/// A job's class.
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ClassName {
    Waiting,
    Live,
    New,
    Upkeep,
    Idle,
}

impl From<Class> for ClassName {
    fn from(c: Class) -> Self {
        match c {
            Class::Waiting => Self::Waiting,
            Class::Live => Self::Live,
            Class::New => Self::New,
            Class::Upkeep => Self::Upkeep,
            Class::Idle => Self::Idle,
        }
    }
}

impl From<ClassName> for Class {
    fn from(c: ClassName) -> Self {
        match c {
            ClassName::Waiting => Self::Waiting,
            ClassName::Live => Self::Live,
            ClassName::New => Self::New,
            ClassName::Upkeep => Self::Upkeep,
            ClassName::Idle => Self::Idle,
        }
    }
}

/// What a job is for.
#[derive(Serialize, ToSchema, Default)]
pub(crate) struct SubjectView {
    /// The library it's for.
    library: Option<String>,
    /// The location's folder it's for.
    path: Option<String>,
    /// The name of the connection whose Live TV guide or lineup it reads,
    /// for as long as there is one.
    connection: Option<String>,
}

/// A job running.
#[derive(Serialize, ToSchema)]
pub(crate) struct RunningView {
    id: Uuid,
    /// Its kind: `scan.location`, `metadata.match`, …
    kind: String,
    class: ClassName,
    subject: Option<SubjectView>,
    /// What it holds: its turn with a service, a disk's slot, the
    /// processor (`cpu`), named by resource.
    holds: Vec<String>,
    /// When it started (RFC 3339).
    started: String,
    /// Items it has done so far, and that failed, as its kind counts them.
    done: u64,
    failed: u64,
}

/// Why a kind's jobs wait.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WhyName {
    /// Someone paused the kind.
    Paused,
    /// No part of this server runs it.
    NotRun,
    /// Each waits for a later time (`until`).
    Later,
    /// Idle work gives way to playback.
    Playback,
    /// Idle work waits for quiet hours.
    Quiet,
    /// Its turn with a resource in use (`resource`).
    Turn,
    /// Nothing holds it back: it starts in a moment.
    Ready,
}

/// Who paused a kind, and when.
#[derive(Serialize, ToSchema)]
pub(crate) struct PausedView {
    /// When (RFC 3339).
    since: String,
    /// The profile's name; null when not known (a profile since deleted).
    by: Option<String>,
}

/// A kind's jobs waiting in a class.
#[derive(Serialize, ToSchema)]
pub(crate) struct KindView {
    class: ClassName,
    kind: String,
    count: u64,
    why: WhyName,
    /// For `turn`, the resource it waits for.
    #[serde(skip_serializing_if = "Option::is_none")]
    resource: Option<String>,
    /// For `later`, when the first may run (RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<String>,
    /// Set while the kind is paused.
    paused: Option<PausedView>,
}

/// A job waiting.
#[derive(Serialize, ToSchema)]
pub(crate) struct JobView {
    id: Uuid,
    kind: String,
    class: ClassName,
    subject: Option<SubjectView>,
    /// When it was queued (RFC 3339).
    queued: String,
    /// Failures so far.
    attempts: u32,
    /// The last failure's reason.
    error: Option<String>,
    /// When it may run next, waiting out a failure or a later time (RFC
    /// 3339); null for as soon as it can.
    next: Option<String>,
}

/// One of the scheduler's next runs, or a kind's own next time (the
/// daily backup's, quiet hours' start for seek previews, a guide's next
/// refresh).
#[derive(Serialize, ToSchema)]
pub(crate) struct ComingView {
    /// The job it queues.
    kind: String,
    subject: Option<SubjectView>,
    /// When (RFC 3339).
    at: String,
    /// A frequent check for work (every few minutes, every hour), not
    /// something worth saying: Coming up leaves it out.
    check: bool,
}

/// A kind's jobs waiting, in the order they'll run.
#[derive(Serialize, ToSchema)]
pub(crate) struct KindJobs {
    kind: String,
    /// The class they wait in, when one was asked for.
    class: Option<ClassName>,
    items: Vec<JobView>,
    /// How many wait in all.
    total: u64,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct JobsQuery {
    /// A kind whose jobs waiting to list.
    kind: Option<String>,
    /// With `kind`, only its jobs waiting in this class: a kind may wait
    /// in two.
    class: Option<ClassName>,
}

/// Libraries, locations and connections by id, to say what a job is for.
pub(crate) struct Subjects {
    libraries: HashMap<Uuid, String>,
    locations: HashMap<Uuid, (String, String)>,
    /// Their names only: never an address or an account.
    connections: HashMap<Uuid, String>,
}

impl Subjects {
    pub(crate) async fn read(state: &AppState) -> Self {
        let mut libraries = HashMap::new();
        let mut locations = HashMap::new();
        match state.catalog.libraries().await {
            Ok(list) => {
                for library in list {
                    if let Ok(Some(detail)) = state.catalog.library(library.id).await {
                        for location in detail.locations {
                            locations.insert(location.id, (library.name.clone(), location.root));
                        }
                    }
                    libraries.insert(library.id, library.name);
                }
            }
            Err(err) => tracing::warn!("Tasks can't read the libraries: {err}"),
        }
        let connections = match state.connections.store().list().await {
            Ok(list) => list.into_iter().map(|c| (c.id, c.name)).collect(),
            Err(err) => {
                tracing::warn!("Tasks can't read the connections: {err}");
                HashMap::new()
            }
        };
        Self { libraries, locations, connections }
    }

    /// What a job of `kind` for `subject` is for: a library, a location's
    /// folder in one, or the connection whose guide or lineup it reads;
    /// none for a job of the whole server's, or one whose subject is gone.
    pub(crate) fn of(&self, kind: &str, subject: &str) -> Option<SubjectView> {
        if matches!(kind, live::GUIDE | live::REFRESH) {
            let name = self.connections.get(&subject.parse().ok()?)?;
            return Some(SubjectView { connection: Some(name.clone()), ..SubjectView::default() });
        }
        // One file's job (`{location}/{file}`: an opened title's probe or
        // previews) is for its location's folder.
        let id = subject.split_once('/').map_or(subject, |(location, _)| location).parse::<Uuid>().ok()?;
        if let Some((library, path)) = self.locations.get(&id) {
            return Some(SubjectView {
                library: Some(library.clone()),
                path: Some(path.clone()),
                ..SubjectView::default()
            });
        }
        self.libraries.get(&id).map(|name| SubjectView { library: Some(name.clone()), ..SubjectView::default() })
    }
}

/// Whether a job is hidden from the caller: one caused by a hidden
/// account's playback is counted in its kind with no subject, and its id
/// answers as not there (web.md#activity). No kind is caused by a
/// profile's playback yet (seek previews and markers come later), so none
/// is.
fn hidden(_job: &JobInfo) -> bool {
    false
}

fn job_view(job: JobInfo, subjects: &Subjects) -> JobView {
    JobView {
        id: job.id,
        subject: subjects.of(&job.kind, &job.subject),
        kind: job.kind,
        class: job.class.into(),
        queued: rfc3339(job.queued),
        attempts: job.attempts,
        error: job.last_error,
        next: (job.not_before > 0).then(|| rfc3339(job.not_before)),
    }
}

pub(crate) fn internal(err: db::DbError) -> Response {
    internal_error!("errors.internal", "Tasks can't read or write the queue: {err}")
}

/// Checks the caller is an administrator with administration confirmed,
/// for a change, which is use and extends it; gives their profile.
pub(crate) async fn admin(state: &AppState, headers: &HeaderMap) -> Result<Uuid, Box<Response>> {
    let viewer = session(state, headers).await?;
    match state.accounts.administration(&viewer).await {
        Ok(()) => Ok(viewer.profile),
        Err(err) => Err(Box::new(error(err))),
    }
}

/// For the list, asked again every few seconds: checks administration
/// without extending it, and gives every profile's name by id, not only
/// those whose sessions the caller sees, as who paused a kind is said to
/// every administrator.
pub(crate) async fn watching(state: &AppState, headers: &HeaderMap) -> Result<HashMap<Uuid, String>, Box<Response>> {
    let viewer = session(state, headers).await?;
    match state.accounts.profile_names(&viewer).await {
        Ok(names) => Ok(names.into_iter().collect()),
        Err(err) => Err(Box::new(error(err))),
    }
}

/// The server's job queue: what runs and what it holds; what waits, by
/// class and kind, with how many and why; what waits out a failure; and
/// the scheduler's next runs. With `kind`, that kind's next jobs too.
#[utoipa::path(
    get,
    path = "/jobs",
    operation_id = "list_jobs",
    tag = "activity",
    params(JobsQuery),
    responses(
        (status = 200, description = "The queue", body = JobsAnswer),
        (status = 400, description = "The query isn't one: a `class` that isn't a class", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<JobsQuery>, QueryRejection>,
) -> Response {
    let names = take!(watching(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "activity.notAQuery").into_response();
    };
    let overview = match state.jobs.overview(RETRYING_AT_MOST).await {
        Ok(overview) => overview,
        Err(err) => return internal(err),
    };
    let subjects = Subjects::read(&state).await;
    let kind = match query.kind.filter(|k| !k.is_empty() && k.len() <= KIND_NAME_AT_MOST) {
        Some(kind) => match state.jobs.of_kind(&kind, query.class.map(Class::from), KIND_AT_MOST).await {
            Ok((items, total)) => Some(KindJobs {
                kind,
                class: query.class,
                items: items.into_iter().filter(|j| !hidden(j)).map(|j| job_view(j, &subjects)).collect(),
                total,
            }),
            Err(err) => return internal(err),
        },
        None => None,
    };
    let answer = JobsAnswer {
        running: overview
            .running
            .into_iter()
            .map(|r| RunningView {
                id: r.id,
                subject: subjects.of(&r.kind, &r.subject),
                kind: r.kind,
                class: r.class.into(),
                holds: r.holds,
                started: rfc3339(r.started),
                done: r.done,
                failed: r.failed,
            })
            .collect(),
        waiting: overview
            .waiting
            .into_iter()
            .map(|k| {
                let (why, resource, until) = match k.why {
                    Why::Paused => (WhyName::Paused, None, None),
                    Why::NotRun => (WhyName::NotRun, None, None),
                    Why::Later(at) => (WhyName::Later, None, Some(rfc3339(at))),
                    Why::Playback => (WhyName::Playback, None, None),
                    Why::Quiet => (WhyName::Quiet, None, None),
                    Why::Turn(resource) => (WhyName::Turn, Some(resource).filter(|r| !r.is_empty()), None),
                    Why::Ready => (WhyName::Ready, None, None),
                };
                KindView {
                    class: k.class.into(),
                    kind: k.kind,
                    count: k.count,
                    why,
                    resource,
                    until,
                    paused: k.paused.map(|p| PausedView {
                        since: rfc3339(p.since),
                        by: p.by.and_then(|id| names.get(&id).cloned()),
                    }),
                }
            })
            .collect(),
        retrying: overview.retrying.into_iter().filter(|j| !hidden(j)).map(|j| job_view(j, &subjects)).collect(),
        retrying_total: overview.retrying_total,
        coming: overview
            .coming
            .into_iter()
            .map(|c| ComingView {
                subject: subjects.of(c.kind, &c.subject),
                kind: c.kind.to_owned(),
                at: rfc3339(c.at),
                check: c.check,
            })
            .collect(),
        kind,
    };
    Json(answer).into_response()
}

/// A kind named in a path: one this server runs, else not there.
fn known_kind(state: &AppState, kind: Result<Path<String>, PathRejection>) -> Result<String, Box<Response>> {
    match kind {
        Ok(Path(kind)) if kind.len() <= KIND_NAME_AT_MOST && state.jobs.knows(&kind) => Ok(kind),
        _ => Err(Box::new(ApiError::not_found().into_response())),
    }
}

/// Pauses a kind: its jobs wait, those running finish. The pause is kept,
/// so it holds across restarts until someone resumes it; who paused it and
/// when is said. Pausing one paused already changes nothing.
#[utoipa::path(
    post,
    path = "/jobs/kinds/{kind}/pause",
    operation_id = "pause_job_kind",
    tag = "activity",
    params(("kind" = String, Path, description = "The kind")),
    responses(
        (status = 204, description = "Paused"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such kind", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn pause(
    State(state): State<AppState>,
    headers: HeaderMap,
    kind: Result<Path<String>, PathRejection>,
) -> Response {
    let by = take!(admin(&state, &headers).await);
    let kind = take!(known_kind(&state, kind));
    match state.jobs.pause(&kind, Some(by)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => internal(err),
    }
}

/// Resumes a kind paused: its jobs run again in their turn.
#[utoipa::path(
    post,
    path = "/jobs/kinds/{kind}/resume",
    operation_id = "resume_job_kind",
    tag = "activity",
    params(("kind" = String, Path, description = "The kind")),
    responses(
        (status = 204, description = "Resumed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such kind", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn resume(
    State(state): State<AppState>,
    headers: HeaderMap,
    kind: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    // A kind paused by an older or newer server may be resumed too.
    let kind = match kind {
        Ok(Path(kind)) if kind.len() <= KIND_NAME_AT_MOST => kind,
        _ => return ApiError::not_found().into_response(),
    };
    match state.jobs.resume(&kind).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => internal(err),
    }
}

/// The job `id`, if it's there and the caller may act on it.
async fn visible_job(state: &AppState, id: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, Box<Response>> {
    let Ok(Path(id)) = id else { return Err(Box::new(ApiError::not_found().into_response())) };
    match state.jobs.job(id).await {
        Ok(Some(job)) if !hidden(&job) => Ok(id),
        Ok(_) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(internal(err))),
    }
}

/// Runs a job now: it moves to the front, as what someone is waiting on
/// (Waiting), and one waiting out a failure tries at once.
#[utoipa::path(
    post,
    path = "/jobs/{id}/run-now",
    operation_id = "run_job_now",
    tag = "activity",
    params(("id" = Uuid, Path, description = "The job")),
    responses(
        (status = 204, description = "Moved to the front"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such job (finished, or cancelled)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn run_now(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let id = take!(visible_job(&state, id).await);
    match state.jobs.run_now(id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal(err),
    }
}

/// Cancels a job: one waiting goes; one running stops at its next
/// checkpoint and starts over when it's next needed, as a cancelled job is
/// queued again then.
#[utoipa::path(
    delete,
    path = "/jobs/{id}",
    operation_id = "cancel_job",
    tag = "activity",
    params(("id" = Uuid, Path, description = "The job")),
    responses(
        (status = 204, description = "Cancelled"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such job (finished, or cancelled)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let id = take!(visible_job(&state, id).await);
    // Canceling the move from Plex's job stops its run, as Stop in Moving
    // in does: what came over stays, and Move in again picks it up.
    if let Some(mi) = state.moving_in.get()
        && let Ok(Some(job)) = state.jobs.job(id).await
        && job.kind == moving_in::MOVE
        && let Ok(run) = job.subject.parse::<Uuid>()
    {
        // Stopping it cancels its job too.
        if let Err(err) = mi.stop_run(run).await {
            tracing::error!("the move from Plex couldn't be stopped: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
        return match state.jobs.cancel(id).await {
            Ok(_) => StatusCode::NO_CONTENT.into_response(),
            Err(err) => internal(err),
        };
    }
    match state.jobs.cancel(id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal(err),
    }
}
