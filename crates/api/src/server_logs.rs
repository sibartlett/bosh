//! Settings → Logs, for administrators ([ops.md](../../../specs/ops.md#logs),
//! [web.md](../../../specs/web.md#administration)): the server's log and
//! the transcoder's read back a page at a time from the newest, followed
//! as server-sent events, one request's lines from both, copied with
//! placeholders for a support request, and an area logging more for an
//! hour.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use ::logs::read::{self, Filters, Pos, Shown, Tail};
use ::logs::{Level, Levels, Log};
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use utoipa::{IntoParams, ToSchema};

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::admin;
use crate::places::{PlaceView, place_of_ip};

/// Lines in a page, unless asked for fewer.
const PAGE: usize = 200;
/// Lines in a page, at most.
const PAGE_AT_MOST: usize = 1000;
/// Lines copied at once, at most.
const COPY_AT_MOST: usize = 10_000;
/// How often a followed log is read again.
const FOLLOW_EVERY: Duration = Duration::from_secs(1);
/// Lines sent at a time while following, at most.
const FOLLOW_AT_MOST: usize = 500;
/// How often a follower is checked to still be a confirmed administrator.
const CHECK_EVERY: Duration = Duration::from_secs(30);

/// Where the logs are, and their levels: set once by the server.
pub(crate) struct LogsState {
    pub(crate) data_dir: PathBuf,
    pub(crate) levels: Levels,
}

/// One line of a log.
#[derive(Serialize, ToSchema)]
pub(crate) struct LogLineView {
    /// Its place in the log, for copying from or to it.
    at: String,
    /// `server` or `transcoder`.
    log: String,
    /// UTC, to the millisecond.
    time: String,
    /// `error`, `warn`, `info`, `debug` or `trace`.
    level: String,
    /// Its area's id (`scan`, `streams`, …).
    area: String,
    message: String,
    /// The event's own fields, as written.
    #[schema(value_type = Object)]
    fields: serde_json::Map<String, serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request: Option<String>,
    /// The request's method and route.
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<String>,
    /// Where the line's `address` field is (ops.md#places-for-addresses),
    /// looked up as it's read; the line stays as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<PlaceView>,
}

impl LogLineView {
    /// With the place of the client's address it names, when it names
    /// one: `from` or `client`, else `address`. The server's own addresses
    /// (unspecified, loopback or its own, as a listener's) have none.
    fn placed(mut self, state: &AppState) -> Self {
        let home = state.places.get().map(::places::Places::home);
        self.place = ["from", "client", "address"]
            .iter()
            .filter_map(|key| self.fields.get(*key).and_then(|v| v.as_str()))
            .filter_map(::places::parse_address)
            .find(|ip| !ip.is_unspecified() && !ip.is_loopback() && !home.as_ref().is_some_and(|h| h.is_own(*ip)))
            .map(|ip| place_of_ip(state, ip));
        self
    }
}

impl From<Shown> for LogLineView {
    fn from(shown: Shown) -> Self {
        Self {
            at: shown.at.to_string(),
            log: shown.log.as_str().to_owned(),
            time: shown.line.time,
            level: shown.line.level.as_str().to_owned(),
            area: shown.line.area,
            message: shown.line.message,
            fields: shown.line.fields,
            request: shown.line.request,
            route: shown.line.route,
            place: None,
        }
    }
}

/// The window's errors and warnings, and every line in it, whatever the
/// level.
#[derive(Serialize, ToSchema)]
pub(crate) struct CountsView {
    errors: u64,
    warnings: u64,
    all: u64,
}

/// A page of a log, oldest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct LogPage {
    lines: Vec<LogLineView>,
    /// For the page before, if there's more.
    #[serde(skip_serializing_if = "Option::is_none")]
    earlier: Option<String>,
    /// The log's end now: `from` for following it.
    end: String,
    /// When the log's oldest line was written.
    #[serde(skip_serializing_if = "Option::is_none")]
    reaches: Option<String>,
    /// On the first page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    counts: Option<CountsView>,
    /// The log's file in the data folder.
    file: String,
    /// Whether the log has a file yet.
    exists: bool,
    /// The transcoder's log only: whether the server reaches a transcoder.
    #[serde(skip_serializing_if = "Option::is_none")]
    transcoder_connected: Option<bool>,
}

#[derive(Deserialize, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub(crate) struct LogsQuery {
    /// `server` (the default) or `transcoder`.
    log: Option<String>,
    /// This level and those that matter more: `error`, `warn`, `info`,
    /// `debug` or `trace`; every line when none.
    level: Option<String>,
    /// One of the log's areas.
    area: Option<String>,
    /// From this time (RFC 3339).
    since: Option<String>,
    /// Until this time (RFC 3339).
    until: Option<String>,
    /// Words in the line, any case.
    q: Option<String>,
    /// The page before this place (a page's `earlier`).
    before: Option<String>,
    /// Lines in the page: 200 unless asked, 1,000 at most.
    limit: Option<usize>,
    /// `support`: the lines as plain text, with titles, paths, names,
    /// addresses and ids swapped for placeholders.
    #[serde(rename = "as")]
    #[param(rename = "as")]
    as_: Option<String>,
    /// With `as=support`: from this line's place (`at`)…
    from: Option<String>,
    /// …to this one's, both included.
    to: Option<String>,
}

struct Asked {
    log: Log,
    filters: Filters,
}

fn bad(why: &'static str) -> Response {
    ApiError::new(ErrorCode::BadRequest, why).into_response()
}

/// An answer that isn't a success, boxed: a `Response` is large.
type Refused = Box<Response>;

fn refused(why: &'static str) -> Refused {
    Box::new(bad(why))
}

fn asked(
    log: Option<&str>,
    level: Option<&str>,
    area: Option<&str>,
    since: Option<&str>,
    until: Option<&str>,
    q: Option<&str>,
) -> Result<Asked, Refused> {
    let log = match log.filter(|l| !l.is_empty()) {
        None => Log::Server,
        Some(word) => Log::parse(word).ok_or_else(|| refused("logs.badLog"))?,
    };
    let level = match level.filter(|l| !l.is_empty()) {
        None => None,
        Some(word) => Some(Level::parse(word).ok_or_else(|| refused("logs.badLevel"))?),
    };
    let area = area.filter(|a| !a.is_empty()).map(str::to_owned);
    if area.as_deref().is_some_and(|area| !::logs::areas::is_area(log, area)) {
        return Err(refused("logs.badArea"));
    }
    let time = |t: Option<&str>| -> Result<Option<String>, Refused> {
        t.filter(|t| !t.is_empty())
            .map(|t| ::logs::line::normalize_time(t).ok_or_else(|| refused("logs.badTime")))
            .transpose()
    };
    let words = q.map(str::trim).filter(|q| !q.is_empty()).map(str::to_owned);
    Ok(Asked { log, filters: Filters { level, area, since: time(since)?, until: time(until)?, words, request: None } })
}

fn place(text: Option<&str>) -> Result<Option<Pos>, Refused> {
    text.filter(|t| !t.is_empty()).map(|t| read::pos(t).ok_or_else(|| refused("logs.badPlace"))).transpose()
}

fn logs_of(state: &AppState) -> Result<&LogsState, Refused> {
    state.logs.get().ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "logs.noLogs").into_response()))
}

fn support_text(text: String) -> Response {
    let mut response = text.into_response();
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    response
}

/// Runs reading off the async threads.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> std::io::Result<T> + Send + 'static) -> Result<T, Refused> {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => {
            tracing::error!("the log can't be read: {err}");
            Err(Box::new(ApiError::new(ErrorCode::Internal, "errors.internal").into_response()))
        }
        Err(_) => Err(Box::new(ApiError::new(ErrorCode::Internal, "errors.internal").into_response())),
    }
}

/// A log's lines, oldest first, a page at a time from the newest: filtered
/// by level, area, time and words, with the window's errors and warnings
/// counted on the first page. With `as=support`, the lines from `from` to
/// `to` (or the page) as plain text, with what's personal swapped for
/// placeholders.
#[utoipa::path(
    get,
    path = "/server/logs",
    operation_id = "get_server_logs",
    tag = "server",
    params(LogsQuery),
    responses(
        (status = 200, description = "The page; or with `as=support`, plain text", body = LogPage),
        (status = 400, description = "A filter or place can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server keeps no log files", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn page(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<LogsQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let logs = match logs_of(&state) {
        Ok(logs) => logs,
        Err(response) => return *response,
    };
    let Ok(Query(query)) = query else { return bad("errors.unreadableRequest") };
    let Asked { log, filters } = match asked(
        query.log.as_deref(),
        query.level.as_deref(),
        query.area.as_deref(),
        query.since.as_deref(),
        query.until.as_deref(),
        query.q.as_deref(),
    ) {
        Ok(asked) => asked,
        Err(response) => return *response,
    };
    let (before, from, to) =
        match (place(query.before.as_deref()), place(query.from.as_deref()), place(query.to.as_deref())) {
            (Ok(before), Ok(from), Ok(to)) => (before, from, to),
            (Err(response), _, _) | (_, Err(response), _) | (_, _, Err(response)) => return *response,
        };
    let support = match query.as_.as_deref() {
        None | Some("") => false,
        Some("support") => true,
        Some(_) => return bad("errors.unreadableRequest"),
    };
    let limit = query.limit.unwrap_or(PAGE).clamp(1, PAGE_AT_MOST);
    let path = read::path_of(&logs.data_dir, log);
    if support {
        let lines = blocking(move || match from {
            Some(from) => read::range(&path, log, &filters, from, to, COPY_AT_MOST),
            None => read::page(&path, log, &filters, before, limit, false).map(|page| page.lines),
        })
        .await;
        return match lines {
            Ok(lines) => support_text(::logs::support::text(&lines, false)),
            Err(response) => *response,
        };
    }
    let exists = read::exists(&path);
    let first = before.is_none();
    let page = match blocking(move || read::page(&path, log, &filters, before, limit, first)).await {
        Ok(page) => page,
        Err(response) => return *response,
    };
    let transcoder_connected =
        (log == Log::Transcoder).then(|| state.playback.get().is_some_and(|p| p.transcoder().is_some()));
    Json(LogPage {
        lines: page.lines.into_iter().map(|l| LogLineView::from(l).placed(&state)).collect(),
        earlier: page.earlier.map(|p| p.to_string()),
        end: page.end.to_string(),
        reaches: page.reaches,
        counts: page.counts.map(|c| CountsView { errors: c.errors, warnings: c.warnings, all: c.all }),
        file: log.file_name().to_owned(),
        exists,
        transcoder_connected,
    })
    .into_response()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct FollowQuery {
    /// `server` (the default) or `transcoder`.
    log: Option<String>,
    /// As for a page.
    level: Option<String>,
    area: Option<String>,
    q: Option<String>,
    /// Where to follow from: a page's `end`; the log's end now when none.
    from: Option<String>,
}

/// What a follower is sent: a line, or whether the transcoder is reached.
#[derive(Serialize, ToSchema)]
pub(crate) struct TranscoderReached {
    connected: bool,
}

/// A log's new lines as they're written, as server-sent events: `line`,
/// each a line as a page has them; and on the transcoder's log,
/// `transcoder` when the server reaches it or stops reaching it. A comment
/// line comes every 30 seconds. The stream ends when the server stops, or
/// within 30 seconds of the administrator's confirmation ending.
#[utoipa::path(
    get,
    path = "/server/logs/follow",
    operation_id = "follow_server_logs",
    tag = "server",
    params(FollowQuery),
    responses(
        (status = 200, description = "The stream", content_type = "text/event-stream", body = String),
        (status = 400, description = "A filter or place can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server keeps no log files", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn follow(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<FollowQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let logs = match logs_of(&state) {
        Ok(logs) => logs,
        Err(response) => return *response,
    };
    let Ok(Query(query)) = query else { return bad("errors.unreadableRequest") };
    let Asked { log, filters } = match asked(
        query.log.as_deref(),
        query.level.as_deref(),
        query.area.as_deref(),
        None,
        None,
        query.q.as_deref(),
    ) {
        Ok(asked) => asked,
        Err(response) => return *response,
    };
    let from = match place(query.from.as_deref()) {
        Ok(from) => from,
        Err(response) => return *response,
    };
    let path = read::path_of(&logs.data_dir, log);
    let tail = match from {
        Some(from) => Tail::new(&path, log, from),
        None => match tokio::task::spawn_blocking(move || Tail::at_end(&path, log)).await {
            Ok(tail) => tail,
            Err(_) => return ApiError::new(ErrorCode::Internal, "errors.internal").into_response(),
        },
    };
    let following = Following {
        tail: Some(tail),
        filters,
        log,
        pending: VecDeque::new(),
        every: tokio::time::interval(FOLLOW_EVERY),
        stopping: state.stopping.subscribe(),
        checked: state.context.clock().elapsed(),
        connected: None,
        headers,
        state,
    };
    let mut response =
        Sse::new(lines(following)).keep_alive(KeepAlive::new().interval(Duration::from_secs(30))).into_response();
    // nginx buffers answers unless told not to, which holds lines back.
    response.headers_mut().insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

struct Following {
    tail: Option<Tail>,
    filters: Filters,
    log: Log,
    pending: VecDeque<SseEvent>,
    every: tokio::time::Interval,
    stopping: watch::Receiver<bool>,
    /// When the follower was last checked.
    checked: Duration,
    /// Whether the transcoder was reached, as last sent.
    connected: Option<bool>,
    headers: HeaderMap,
    state: AppState,
}

fn lines(following: Following) -> impl Stream<Item = Result<SseEvent, Infallible>> + Send + 'static {
    futures_util::stream::unfold(following, |mut f| async move {
        loop {
            if let Some(event) = f.pending.pop_front() {
                return Some((Ok(event), f));
            }
            if *f.stopping.borrow() {
                return None;
            }
            tokio::select! {
                _ = f.every.tick() => {}
                _ = f.stopping.changed() => return None,
            }
            let now = f.state.context.clock().elapsed();
            if now.saturating_sub(f.checked) >= CHECK_EVERY {
                f.checked = now;
                if admin(&f.state, &f.headers).await.is_err() {
                    return None;
                }
            }
            if f.log == Log::Transcoder {
                let connected = f.state.playback.get().is_some_and(|p| p.transcoder().is_some());
                if f.connected != Some(connected) {
                    f.connected = Some(connected);
                    let data = serde_json::to_string(&TranscoderReached { connected }).unwrap_or_default();
                    f.pending.push_back(SseEvent::default().event("transcoder").data(data));
                }
            }
            let mut tail = f.tail.take()?;
            let Ok((tail, read)) = tokio::task::spawn_blocking(move || {
                let read = tail.read(FOLLOW_AT_MOST);
                (tail, read)
            })
            .await
            else {
                return None;
            };
            f.tail = Some(tail);
            match read {
                Ok(lines) => {
                    for shown in lines.into_iter().filter(|s| f.filters.matches(&s.line)) {
                        let data =
                            serde_json::to_string(&LogLineView::from(shown).placed(&f.state)).unwrap_or_default();
                        f.pending.push_back(SseEvent::default().event("line").data(data));
                    }
                }
                Err(err) => tracing::warn!("a followed log can't be read: {err}"),
            }
        }
    })
}

/// One request's lines from both logs.
#[derive(Serialize, ToSchema)]
pub(crate) struct RequestLines {
    /// Both logs' lines, merged, oldest first.
    lines: Vec<LogLineView>,
    /// When each log's oldest line was written: a request not found may be
    /// older.
    #[serde(skip_serializing_if = "Option::is_none")]
    server_reaches: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transcoder_reaches: Option<String>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RequestQuery {
    /// `support`: as plain text with placeholders.
    #[serde(rename = "as")]
    #[param(rename = "as")]
    as_: Option<String>,
}

fn is_request_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// One request's lines from the server's log and the transcoder's,
/// merged, oldest first; with `as=support`, as plain text with
/// placeholders.
#[utoipa::path(
    get,
    path = "/server/logs/requests/{id}",
    operation_id = "get_server_logs_request",
    tag = "server",
    params(("id" = String, Path, description = "The request id"), RequestQuery),
    responses(
        (status = 200, description = "Its lines, none when the logs no longer hold it", body = RequestLines),
        (status = 400, description = "Not a request id", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server keeps no log files", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    query: Result<Query<RequestQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let logs = match logs_of(&state) {
        Ok(logs) => logs,
        Err(response) => return *response,
    };
    if !is_request_id(&id) {
        return bad("logs.badRequestId");
    }
    let support = matches!(query, Ok(Query(RequestQuery { as_: Some(ref a) })) if a == "support");
    let (server, transcoder) =
        (read::path_of(&logs.data_dir, Log::Server), read::path_of(&logs.data_dir, Log::Transcoder));
    let found = blocking(move || {
        let mut lines = read::request(&server, Log::Server, &id)?;
        lines.extend(read::request(&transcoder, Log::Transcoder, &id)?);
        // Stable: within a log, the file's order stands.
        lines.sort_by(|a, b| a.line.time.cmp(&b.line.time));
        Ok((lines, read::reaches(&server), read::reaches(&transcoder)))
    })
    .await;
    let (lines, server_reaches, transcoder_reaches) = match found {
        Ok(found) => found,
        Err(response) => return *response,
    };
    if support {
        return support_text(::logs::support::text(&lines, true));
    }
    Json(RequestLines {
        lines: lines.into_iter().map(|l| LogLineView::from(l).placed(&state)).collect(),
        server_reaches,
        transcoder_reaches,
    })
    .into_response()
}

/// An area logging more, until when.
#[derive(Serialize, ToSchema)]
pub(crate) struct RaiseView {
    /// `server` or `transcoder`.
    log: String,
    /// The area's id; none for every area.
    #[serde(skip_serializing_if = "Option::is_none")]
    area: Option<String>,
    /// `debug`, or `trace` for everything.
    level: String,
    until: String,
}

impl RaiseView {
    fn of(raise: &::logs::Raise) -> Self {
        let ms = raise.until.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        Self {
            log: raise.log.as_str().to_owned(),
            area: raise.area.clone(),
            level: raise.level.as_str().to_owned(),
            until: rfc3339(i64::try_from(ms).unwrap_or(i64::MAX)),
        }
    }
}

/// The levels: the config's, and what's raised.
#[derive(Serialize, ToSchema)]
pub(crate) struct LevelsView {
    /// The config's levels, as written (`info,scan=debug`).
    configured: String,
    raised: Vec<RaiseView>,
}

fn levels_view(levels: &Levels) -> LevelsView {
    LevelsView {
        configured: levels.configured().to_owned(),
        raised: levels.raised().iter().map(RaiseView::of).collect(),
    }
}

/// The log's levels: the config's, and the areas logging more for an
/// hour.
#[utoipa::path(
    get,
    path = "/server/logs/levels",
    operation_id = "get_server_logs_levels",
    tag = "server",
    responses(
        (status = 200, description = "The levels", body = LevelsView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server keeps no log files", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_levels(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    match logs_of(&state) {
        Ok(logs) => Json(levels_view(&logs.levels)).into_response(),
        Err(response) => *response,
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct RaiseRequest {
    /// `server` or `transcoder`.
    log: String,
    /// One of the log's areas; none for every area.
    area: Option<String>,
    /// `debug`, or `trace` for everything.
    level: String,
}

/// Logs an area (or every area) of a log in more detail for an hour;
/// raised already, it's another hour. A restart puts it back.
#[utoipa::path(
    post,
    path = "/server/logs/levels",
    operation_id = "raise_server_logs_level",
    tag = "server",
    request_body = RaiseRequest,
    responses(
        (status = 200, description = "The levels now", body = LevelsView),
        (status = 400, description = "Not a log, area or level", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server keeps no log files", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn raise(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<RaiseRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let logs = match logs_of(&state) {
        Ok(logs) => logs,
        Err(response) => return *response,
    };
    let Ok(Json(body)) = body else { return bad("errors.unreadableRequest") };
    let Some(log) = Log::parse(&body.log) else { return bad("logs.badLog") };
    let level = match Level::parse(&body.level) {
        Some(level @ (Level::Debug | Level::Trace)) => level,
        _ => return bad("logs.badRaise"),
    };
    let area = body.area.filter(|a| !a.is_empty());
    if area.as_deref().is_some_and(|area| !::logs::areas::is_area(log, area)) {
        return bad("logs.badArea");
    }
    let raised = logs.levels.raise(log, area.as_deref(), level, state.context.clock().now());
    tracing::info!(
        log = log.as_str(),
        area = area.as_deref().unwrap_or("every"),
        level = level.as_str(),
        until = %RaiseView::of(&raised).until,
        "logging more detail for an hour"
    );
    Json(levels_view(&logs.levels)).into_response()
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct LowerQuery {
    /// `server` or `transcoder`.
    log: String,
    /// The area put back; the every-area raise when none (an area raised
    /// on its own stays raised).
    area: Option<String>,
}

/// Puts an area (or the every-area raise) back to the config's level.
#[utoipa::path(
    delete,
    path = "/server/logs/levels",
    operation_id = "lower_server_logs_level",
    tag = "server",
    params(LowerQuery),
    responses(
        (status = 200, description = "The levels now", body = LevelsView),
        (status = 400, description = "Not a log", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server keeps no log files", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn lower(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<LowerQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let logs = match logs_of(&state) {
        Ok(logs) => logs,
        Err(response) => return *response,
    };
    let Ok(Query(query)) = query else { return bad("logs.badLog") };
    let Some(log) = Log::parse(&query.log) else { return bad("logs.badLog") };
    let area = query.area.filter(|a| !a.is_empty());
    if logs.levels.lower(log, area.as_deref()) {
        tracing::info!(log = log.as_str(), area = area.as_deref().unwrap_or("every"), "back to the config's level");
    }
    (StatusCode::OK, Json(levels_view(&logs.levels))).into_response()
}
