//! What background work did, for Activity → Tasks (web.md#activity): each
//! kind summed up, the runs kept (overview.md#work-and-the-scheduler), a
//! page at a time, a run's items and trying those that failed again, each
//! kind's numbers over a window, and the minutes background work ran
//! against the minutes something played. For confirmed administrators'
//! web-client sessions only, as the queue is.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use jobs::{Again, Bucket, Item, KindState, KindStats, Outcome, Retried, RetryError, Run, RunFilter, StopWhy};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::needs_match::path_in;
use crate::paging;
use crate::tasks::{ClassName, KIND_NAME_AT_MOST, SubjectView, Subjects, admin, internal, watching};

/// Days the stats cover unless asked.
const STATS_DAYS: u32 = 7;
/// The most days the stats cover: as long as runs are kept.
const STATS_DAYS_AT_MOST: u32 = 30;
/// Reads of the runs kept a page of failures makes at most, passing over
/// those whose failures were all named again.
const READS_AT_MOST: usize = 10;

/// Where a page of runs starts: when the run before it ended, and its id.
type Before = Option<(i64, Uuid)>;

/// How a run ended.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutcomeName {
    /// It did all it had to (or all it could for now, to look again later).
    Finished,
    /// It stopped to go on later: `stopped_for` says why.
    Stopped,
    /// It can't go on until what it needs comes (a provider to ask).
    Waiting,
    /// It failed, and tries again later.
    Failed,
    /// It failed for good.
    GaveUp,
    /// Someone canceled it.
    Canceled,
}

impl From<Outcome> for OutcomeName {
    fn from(o: Outcome) -> Self {
        match o {
            Outcome::Finished => Self::Finished,
            Outcome::Stopped => Self::Stopped,
            Outcome::Waiting => Self::Waiting,
            Outcome::Failed => Self::Failed,
            Outcome::GaveUp => Self::GaveUp,
            Outcome::Canceled => Self::Canceled,
        }
    }
}

/// Why a run stopped to go on later.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StoppedForName {
    /// Quiet hours ended: the backlog waits for the next.
    QuietHours,
    /// Something started playing.
    Playback,
    /// The queue asked: a job that goes first wanted what it held, or the
    /// server was stopping.
    Asked,
}

impl From<StopWhy> for StoppedForName {
    fn from(w: StopWhy) -> Self {
        match w {
            StopWhy::QuietHours => Self::QuietHours,
            StopWhy::Playback => Self::Playback,
            StopWhy::Asked => Self::Asked,
        }
    }
}

/// One run of a job.
#[derive(Serialize, ToSchema)]
pub(crate) struct RunView {
    id: Uuid,
    /// The queue's job it was a run of: a backlog's nights share it.
    job: Uuid,
    kind: String,
    class: ClassName,
    subject: Option<SubjectView>,
    /// For a run that read a Live TV guide or lineup, the connection it
    /// read: one may have both. Left out for every other kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    connection: Option<Uuid>,
    /// When it started and ended (RFC 3339).
    started: String,
    ended: String,
    outcome: OutcomeName,
    /// For `stopped`, why.
    stopped_for: Option<StoppedForName>,
    /// Items done, failed and left for later, as the kind counts them
    /// (sets of seek previews made, files probed, works matched); 0 for a
    /// kind that doesn't count.
    done: u64,
    failed: u64,
    skipped: u64,
    /// In a list of runs, for seek previews: of `done` and `failed`, the
    /// items a later run of the same job named again the same night, noon to
    /// noon in the server's time zone, so what a night did can count each
    /// once. Left out for none; counted from the items kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    done_again: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_again: Option<u64>,
    /// A short line on what it did, in English, where the kind says one.
    summary: Option<String>,
    /// For `failed` and `gave_up`, why. For `finished`, a key for why its
    /// one thing couldn't be done, where kept: a guide's or a lineup's
    /// `refresh_error`, or a download's `error`.
    error: Option<String>,
    /// For `waiting`, what it waits for, as its kind names it: `files`
    /// (new libraries' files to be scanned), `plex` (to answer), `sign_in` (to
    /// Plex), `backup` (another to finish), `provider` (a metadata
    /// provider to be set up), `sources` (artwork sites to answer),
    /// `disk_space` (room on the server's disk), `space_for_downloads` (room
    /// in the space for downloads); none where it said nothing.
    waiting_for: Option<String>,
    /// In a kind's `failing`, for a location that was scanned but for some
    /// folders: how many can't be read now, whichever scan found each. Left
    /// out for one that couldn't be read at all, and everywhere else.
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_now: Option<u64>,
}

fn run_view(run: Run, subjects: &Subjects) -> RunView {
    RunView {
        id: run.id,
        job: run.job,
        subject: subjects.of(&run.kind, &run.subject),
        connection: matches!(run.kind.as_str(), live::GUIDE | live::REFRESH)
            .then(|| run.subject.parse().ok())
            .flatten(),
        kind: run.kind,
        class: run.class.into(),
        started: rfc3339(run.started),
        ended: rfc3339(run.ended),
        outcome: run.outcome.into(),
        stopped_for: run.stopped_for.map(StoppedForName::from),
        done: run.done,
        failed: run.failed,
        skipped: run.skipped,
        done_again: None,
        failed_again: None,
        summary: run.summary,
        error: run.error,
        waiting_for: run.waiting_for,
        failed_now: None,
    }
}

/// What a kind is doing.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KindStateName {
    /// A job of it runs.
    Running,
    /// Someone paused it.
    Paused,
    /// A job of it waits out a failure.
    Retrying,
    /// Jobs of it wait their turn, or a later time.
    Waiting,
    /// Nothing of it is in the queue.
    Idle,
}

impl From<KindState> for KindStateName {
    fn from(s: KindState) -> Self {
        match s {
            KindState::Running => Self::Running,
            KindState::Paused => Self::Paused,
            KindState::Retrying => Self::Retrying,
            KindState::Waiting => Self::Waiting,
            KindState::Idle => Self::Idle,
        }
    }
}

/// A kind, summed up.
#[derive(Serialize, ToSchema)]
pub(crate) struct KindSummaryView {
    kind: String,
    state: KindStateName,
    /// Its last run kept, if any is.
    last_run: Option<RunView>,
    /// For a kind that reads each of its sources with runs of its own (Live
    /// TV's guides, its lineups, and libraries' locations): the last run of
    /// each source that couldn't be read, the latest first, empty when all
    /// could. A source is here until it's read again or removed, whichever
    /// others were read since; one that's found offline isn't, as its
    /// library says that, unless its scan has failed since. Left out for every other kind, whose `last_run` says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    failing: Option<Vec<RunView>>,
    /// Its last check that found nothing to do (RFC 3339): such checks
    /// aren't kept as runs.
    last_checked: Option<String>,
    /// When it next does something worth saying (RFC 3339): a scheduled
    /// run that isn't a check, or its own next time (the daily backup's,
    /// quiet hours' start for seek previews, the next guide refresh).
    /// Due now, it's the next check, which does it, unless the kind runs.
    next: Option<String>,
    /// Its next check for work, where a schedule checks (RFC 3339).
    next_check: Option<String>,
}

/// Every kind, summed up.
#[derive(Serialize, ToSchema)]
pub(crate) struct KindSummariesView {
    /// By kind.
    items: Vec<KindSummaryView>,
}

/// Each kind of background work summed up: what it's doing, its last run
/// and what it did, its last check that found nothing, and when it next
/// does something worth saying. Every kind this server runs, and any
/// other with runs kept.
#[utoipa::path(
    get,
    path = "/jobs/kinds",
    operation_id = "list_job_kinds",
    tag = "activity",
    responses(
        (status = 200, description = "Every kind", body = KindSummariesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn kinds(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = watching(&state, &headers).await {
        return *response;
    }
    let summaries = match state.jobs.kind_summaries().await {
        Ok(summaries) => summaries,
        Err(err) => return internal(err),
    };
    let subjects = Subjects::read(&state).await;
    let items = summaries
        .into_iter()
        .map(|k| KindSummaryView {
            kind: k.kind,
            state: k.state.into(),
            last_run: k.last_run.map(|r| run_view(r, &subjects)),
            failing: k.failing.map(|failing| {
                failing.into_iter().map(|f| RunView { failed_now: f.unread, ..run_view(f.run, &subjects) }).collect()
            }),
            last_checked: k.last_checked.map(rfc3339),
            next: k.next.map(rfc3339),
            next_check: k.next_check.map(rfc3339),
        })
        .collect();
    Json(KindSummariesView { items }).into_response()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RunsQuery {
    /// Only this kind's runs.
    kind: Option<String>,
    /// Only runs that failed (once or for good), or had items that failed,
    /// but not seek previews' whose failed items were all named again by a
    /// later run of the same job the same night (`failed_again`).
    failures: Option<bool>,
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// The page after this one: an earlier answer's `next`.
    after: Option<String>,
}

/// A page of runs.
#[derive(Serialize, ToSchema)]
pub(crate) struct RunsView {
    /// The newest first, by when they ended.
    items: Vec<RunView>,
    /// Passed as `after`, the next page; none at the end. With `failures`,
    /// a page can come short, even empty, with a next one, where a great
    /// many runs were left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

/// The runs of background work kept (30 days), the newest first, a page at
/// a time, by kind or failures only. A check that found nothing to do
/// isn't a run here: its kind's `last_checked` says when it was.
#[utoipa::path(
    get,
    path = "/jobs/runs",
    operation_id = "list_job_runs",
    tag = "activity",
    params(RunsQuery),
    responses(
        (status = 200, description = "A page of runs", body = RunsView),
        (status = 400, description = "`limit`, `after` or the query can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<RunsQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = watching(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = take!(paging::limit(query.limit));
    // Where the page before ended: its last run's end, and its id.
    let before = match paging::after::<i64>(query.after.as_deref()) {
        Ok(after) => after.map(|(id, at)| (at, id)),
        Err(response) => return *response,
    };
    let kind = match query.kind.filter(|k| !k.is_empty()) {
        Some(kind) if kind.len() > KIND_NAME_AT_MOST => {
            return ApiError::new(ErrorCode::BadRequest, "activity.notAQuery").into_response();
        }
        kind => kind,
    };
    let filter = RunFilter { kind, failures: query.failures.unwrap_or(false), before };
    let (runs, next) = match listed(&state, filter, limit).await {
        Ok(listed) => listed,
        Err(err) => return internal(err),
    };
    let subjects = Subjects::read(&state).await;
    let items = runs
        .into_iter()
        .map(|(run, again)| RunView {
            done_again: Some(again.done).filter(|&n| n > 0),
            failed_again: Some(again.failed).filter(|&n| n > 0),
            ..run_view(run, &subjects)
        })
        .collect();
    let next = next.map(|(ended, id)| paging::write_keys(id, &ended));
    Json(RunsView { items, next }).into_response()
}

/// A page of runs, each with what of it was named again, and where the next
/// page starts, if there's anything on it. With failures only, runs whose
/// failures were all named again are passed over, as the stats' count of
/// failures leaves them out, reading on to fill the page.
async fn listed(
    state: &AppState,
    mut filter: RunFilter,
    limit: u32,
) -> Result<(Vec<(Run, Again)>, Before), db::DbError> {
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut listed: Vec<(Run, Again)> = Vec::new();
    for _ in 0..READS_AT_MOST {
        // One more than the page, to know whether there's another.
        let runs = state.jobs.runs(&filter, limit + 1).await?;
        let last = runs.len() <= page;
        filter.before = runs.last().map(|r| (r.ended, r.id));
        let mut again = state.jobs.named_again(&runs).await?;
        listed.extend(
            runs.into_iter()
                .map(|run| {
                    let again = again.remove(&run.id).unwrap_or_default();
                    (run, again)
                })
                .filter(|(run, again)| !filter.failures || !again.has_every_failure_of(run)),
        );
        if listed.len() > page {
            listed.truncate(page);
            let next = listed.last().map(|(r, _)| (r.ended, r.id));
            return Ok((listed, next));
        }
        if last {
            return Ok((listed, None));
        }
    }
    Ok((listed, filter.before))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct StatsQuery {
    /// Days, today the last: 1 to 30; 7 unless asked.
    days: Option<i64>,
}

/// What a kind did in a day or a night.
#[derive(Serialize, ToSchema)]
pub(crate) struct StatsBucketView {
    /// Its start (RFC 3339).
    start: String,
    runs: u64,
    /// Items done, failed and left for later.
    done: u64,
    failed: u64,
    skipped: u64,
    /// How long its runs took, added up, in milliseconds.
    busy_ms: i64,
    /// Checks for work that found nothing to do, which aren't runs: a
    /// day's; 0 for a night.
    checks: u64,
}

impl From<&Bucket> for StatsBucketView {
    fn from(b: &Bucket) -> Self {
        Self {
            start: rfc3339(b.start),
            runs: b.runs,
            done: b.done,
            failed: b.failed,
            skipped: b.skipped,
            busy_ms: b.busy_ms,
            checks: b.checks,
        }
    }
}

/// What a kind did over the window.
#[derive(Serialize, ToSchema)]
pub(crate) struct KindStatsView {
    kind: String,
    /// Runs, and of them those that failed (once or for good) or had
    /// items that failed; not counting one that only tried an item again,
    /// nor a backlog's whose failed items a later one named again the same
    /// night.
    runs: u64,
    failed_runs: u64,
    /// Items done, failed and left for later.
    done: u64,
    failed: u64,
    skipped: u64,
    /// How long its runs took, added up, in milliseconds.
    busy_ms: i64,
    /// Checks for work that found nothing to do, which aren't runs.
    checks: u64,
    /// The time an item took, on average, in milliseconds: the runs that
    /// did items over the items done. Null with none done.
    per_item_ms: Option<i64>,
    /// Each day of the window, the oldest first (runs count in the day
    /// they started).
    days: Vec<StatsBucketView>,
    /// For a backlog (seek previews'): the last 7 nights, noon to noon, the
    /// oldest first, counting only the backlog's runs, asked to run now or
    /// not, and an item several of them named once. Null for other kinds.
    nights: Option<Vec<StatsBucketView>>,
}

impl From<&KindStats> for KindStatsView {
    fn from(k: &KindStats) -> Self {
        Self {
            kind: k.kind.clone(),
            runs: k.runs,
            failed_runs: k.failed_runs,
            done: k.done,
            failed: k.failed,
            skipped: k.skipped,
            busy_ms: k.busy_ms,
            checks: k.checks,
            per_item_ms: k.per_item_ms,
            days: k.days.iter().map(StatsBucketView::from).collect(),
            nights: k.nights.as_ref().map(|n| n.iter().map(StatsBucketView::from).collect()),
        }
    }
}

/// Each kind's numbers over the window.
#[derive(Serialize, ToSchema)]
pub(crate) struct JobStatsView {
    /// The days covered.
    days: u32,
    /// The server's time zone, whose midnights and noons the days and
    /// nights start at.
    time_zone: String,
    /// By kind; kinds with no runs in the window aren't here.
    items: Vec<KindStatsView>,
}

/// What each kind of background work did over the last few days, in the
/// server's time zone: runs and failures, items done a day, checks that
/// found nothing, the time an item takes on average, and for seek
/// previews' backlog, what each of the last 7 nights did. Runs going now
/// count as far as they've got.
#[utoipa::path(
    get,
    path = "/jobs/stats",
    operation_id = "get_job_stats",
    tag = "activity",
    params(StatsQuery),
    responses(
        (status = 200, description = "Each kind's numbers", body = JobStatsView),
        (status = 400, description = "The query can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "`days` isn't 1 to 30", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<StatsQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = watching(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "activity.notAQuery").into_response();
    };
    let Some(days) = u32::try_from(query.days.unwrap_or(i64::from(STATS_DAYS)))
        .ok()
        .filter(|d| (1..=STATS_DAYS_AT_MOST).contains(d))
    else {
        return ApiError::invalid("days", "activity.notADays").into_response();
    };
    let stats = match state.jobs.stats(days).await {
        Ok(stats) => stats,
        Err(err) => return internal(err),
    };
    Json(JobStatsView {
        days,
        time_zone: state.context.zone().name().to_owned(),
        items: stats.iter().map(KindStatsView::from).collect(),
    })
    .into_response()
}

/// A half hour's minutes.
#[derive(Serialize, ToSchema)]
pub(crate) struct BusySlotView {
    /// Its start (RFC 3339).
    start: String,
    /// Minutes in which background work ran: 30 at most.
    busy_minutes: u32,
    /// Minutes in which something played: 30 at most.
    playing_minutes: u32,
}

/// The last 24 hours by half hour.
#[derive(Serialize, ToSchema)]
pub(crate) struct BusyView {
    /// The server's time zone, whose clock these are on.
    time_zone: String,
    /// The oldest first, the last being this half hour.
    half_hours: Vec<BusySlotView>,
}

/// The last 24 hours by half hour: the minutes in each that background
/// work ran (any job, a check that found nothing too short to count)
/// against the minutes something played, whoever's.
#[utoipa::path(
    get,
    path = "/jobs/busy",
    operation_id = "get_job_busy",
    tag = "activity",
    responses(
        (status = 200, description = "The series", body = BusyView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server reads no numbers", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn busy(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = watching(&state, &headers).await {
        return *response;
    }
    let Some(machine) = state.machine.get() else {
        return ApiError::new(ErrorCode::Unavailable, "activity.noNumbers").into_response();
    };
    let (starts, playing) = match machine.playing_by_half_hour().await {
        Ok(read) => read,
        Err(err) => return internal(err),
    };
    let busy = match state.jobs.busy_minutes(&starts).await {
        Ok(busy) => busy,
        Err(err) => return internal(err),
    };
    let half_hours = starts
        .iter()
        .zip(busy.iter().zip(&playing))
        .map(|(&start, (&busy, &playing))| BusySlotView {
            start: rfc3339(start),
            busy_minutes: busy,
            playing_minutes: playing,
        })
        .collect();
    Json(BusyView { time_zone: state.context.zone().name().to_owned(), half_hours }).into_response()
}

/// An item a run named.
#[derive(Serialize, ToSchema)]
pub(crate) struct RunItemView {
    /// What it was: a file's id.
    item: Uuid,
    /// The file's title (its work's, with its show's or year), where it's
    /// matched.
    title: Option<String>,
    /// Its library, and its path; null for a file gone since.
    library: Option<String>,
    path: Option<String>,
    /// Why it couldn't be done; null for one done.
    error: Option<String>,
    /// It's being tried again, or was since. One asked for that was done
    /// since, or gone, isn't.
    retried: bool,
    /// It still waits on its failure, so trying again tries it if it can be
    /// now: not one done since, or gone, or of a kind that doesn't try items
    /// again.
    still_failed: bool,
    /// For seek previews: a later run of the same job named it again the
    /// same night, so it's one of its run's `done_again` or `failed_again`.
    again: bool,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ItemsQuery {
    /// Only those that failed (`true`), or only those done that no later
    /// run named `again` (`false`); all of them without it.
    failed: Option<bool>,
    /// How many a page has: 1 to 200, 50 unless asked.
    limit: Option<i64>,
    /// Where the page before this one ended: its `next`.
    after: Option<String>,
}

/// A page of a run's items.
#[derive(Serialize, ToSchema)]
pub(crate) struct RunItemsView {
    run: RunView,
    /// Whether its kind tries items that failed again (`POST
    /// /jobs/runs/{id}/retry`).
    retries: bool,
    /// How many of the whole run's items are left to try again: those
    /// `still_failed` and not `retried`. Some may not be possible to try
    /// now, as `POST /jobs/runs/{id}/retry` then says.
    to_try: u64,
    /// In the order the run named them: 10,000 of those done and 500 of
    /// those that failed are kept. Empty for a kind that names none.
    items: Vec<RunItemView>,
    /// Where the next page starts, as its `after`; not there at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

/// A run's items, a page at a time: what it did, file by file (the videos
/// it made seek previews for, the files it read), and what it couldn't do,
/// with why.
#[utoipa::path(
    get,
    path = "/jobs/runs/{id}/items",
    operation_id = "list_job_run_items",
    tag = "activity",
    params(("id" = Uuid, Path, description = "The run"), ItemsQuery),
    responses(
        (status = 200, description = "A page of its items", body = RunItemsView),
        (status = 400, description = "`limit`, `after` or the query can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such run kept", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn items(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ItemsQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = watching(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = usize::try_from(take!(paging::limit(query.limit))).unwrap_or(usize::MAX);
    // Which of the run's items the page before ended with: they don't change once it's ended.
    let from = match take!(paging::after::<usize>(query.after.as_deref())) {
        Some((_, at)) => at.saturating_add(1),
        None => 0,
    };
    let (run, items) = match state.jobs.run_items(id).await {
        Ok(Some(found)) => found,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(err),
    };
    // As the runs' list counts them.
    let again = match state.jobs.named_again([&run]).await {
        Ok(mut again) => again.remove(&run.id).unwrap_or_default(),
        Err(err) => return internal(err),
    };
    let retries = state.jobs.retries_items(&run.kind);
    let failed: Vec<Uuid> = items.iter().filter(|i| i.error.is_some()).map(|i| i.id).collect();
    let still_failed = match state.jobs.still_failed(&run.kind, &failed).await {
        Ok(still_failed) => still_failed,
        Err(err) => {
            tracing::error!(run = %id, "Tasks can't tell which of a run's items can be tried again: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    };
    let to_try = items.iter().filter(|i| !i.retried && still_failed.contains(&i.id)).count();
    let mut page: Vec<(usize, Item)> = items
        .into_iter()
        .enumerate()
        .skip(from)
        .filter(|(_, i)| match query.failed {
            Some(true) => i.error.is_some(),
            Some(false) => i.error.is_none() && !again.items.contains(&i.id),
            None => true,
        })
        .take(limit.saturating_add(1))
        .collect();
    let more = page.len() > limit;
    page.truncate(limit);
    let next = page.last().filter(|_| more).map(|(at, i)| paging::write_keys(i.id, at));
    let ids: Vec<Uuid> = page.iter().map(|(_, i)| i.id).collect();
    let named = match state.catalog.files_named(&ids).await {
        Ok(named) => named,
        Err(err) => {
            tracing::error!("Tasks can't name a run's files: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.catalogUnreadable").into_response();
        }
    };
    let subjects = Subjects::read(&state).await;
    let items = page
        .into_iter()
        .map(|(_, i)| {
            let file = named.get(&i.id);
            RunItemView {
                item: i.id,
                title: file.and_then(|f| f.title.clone()),
                library: file.map(|f| f.library.clone()),
                path: file.map(|f| path_in(&f.root, &f.path)),
                still_failed: still_failed.contains(&i.id),
                error: i.error,
                retried: i.retried,
                again: again.items.contains(&i.id),
            }
        })
        .collect();
    let to_try = u64::try_from(to_try).unwrap_or(u64::MAX);
    Json(RunItemsView { run: run_view(run, &subjects), retries, to_try, items, next }).into_response()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RetryQuery {
    /// Only this item; every one not yet tried again without it.
    item: Option<Uuid>,
}

/// Why an item wasn't tried again.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NotTriedReason {
    /// It was done since, or is gone.
    Settled,
    /// There's no transcoder to do it with.
    NoTranscoder,
    /// Its folder is offline.
    Offline,
    /// Its library has this work turned off.
    Off,
    /// The file hasn't been read yet, or can't be.
    Unread,
}

impl NotTriedReason {
    /// `None` for one that is being tried.
    pub(crate) fn of(retried: Retried) -> Option<Self> {
        Some(match retried {
            Retried::Queued => return None,
            Retried::Settled => Self::Settled,
            Retried::NoTranscoder => Self::NoTranscoder,
            Retried::Offline => Self::Offline,
            Retried::Off => Self::Off,
            Retried::Unread => Self::Unread,
        })
    }
}

/// Items that weren't tried again for one reason.
#[derive(Serialize, ToSchema)]
pub(crate) struct NotTriedView {
    reason: NotTriedReason,
    /// How many.
    files: u64,
}

/// How many items are tried again, and how many aren't.
#[derive(Serialize, ToSchema)]
pub(crate) struct RetriedView {
    retried: u64,
    /// Those that aren't, by why; empty when all are.
    not_tried: Vec<NotTriedView>,
}

/// Tries a run's items that failed again, at once: one, or every one not
/// yet tried again. What comes of it shows in the kind's next run. Those
/// that can't be tried now are counted by why, and stay as they were. For a
/// run that read a guide, a lineup or a location, that's what's read again,
/// if it still couldn't be: `settled` once it's been read since, or is gone.
#[utoipa::path(
    post,
    path = "/jobs/runs/{id}/retry",
    operation_id = "retry_job_run_items",
    tag = "activity",
    params(("id" = Uuid, Path, description = "The run"), RetryQuery),
    responses(
        (status = 202, description = "Trying again those that can be, which may be none", body = RetriedView),
        (status = 400, description = "The query can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such run kept, or no such item that failed in it", body = ApiError),
        (status = 409, description = "Its kind can't try items again", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn retry(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<RetryQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "activity.notAQuery").into_response();
    };
    match state.jobs.retry_items(id, query.item).await {
        Ok(Some(came_of)) => {
            let retried = came_of.get(&Retried::Queued).copied().unwrap_or(0);
            let not_tried = came_of
                .into_iter()
                .filter_map(|(why, files)| Some(NotTriedView { reason: NotTriedReason::of(why)?, files }))
                .collect();
            (StatusCode::ACCEPTED, Json(RetriedView { retried, not_tried })).into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(RetryError::Not) => ApiError::new(ErrorCode::Conflict, "activity.noRetries").into_response(),
        Err(RetryError::Db(err)) => internal(err),
        Err(RetryError::Handler(err)) => {
            tracing::error!(run = %id, "a run's items can't be tried again: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}
