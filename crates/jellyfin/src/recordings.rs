//! Recordings and timers (jellyfin.md#live-tv), over the server's
//! recordings (live.md#recordings):
//!
//! - A **timer** is a recording on the schedule: its id is the
//!   recording's, which stays the same when a conflict moves it to
//!   another airing. Making one makes a one-program rule; canceling one
//!   takes its recording off the schedule, and a one-program rule with
//!   it. Its status is the recording's: a conflict, a move, a miss.
//! - A **series timer** is a series rule, or a new-episodes-only one.
//! - A **recording** is a finished recording's work, the same item the
//!   libraries list, which plays through the items' routes. One under way
//!   is its program.
//!
//! A member sees and changes only its own profile's; an administrator
//! everyone's. A profile that doesn't record (its limits' `live_tv.record`)
//! reads empty lists, so apps hide recording, and is refused changes.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use live::recordings::{
    Asker, KEEP_AT_MOST, Keep, NewRule, PADDING_AT_MOST, Priority, RecordingState, RecordingView, Recordings, Rule,
    RuleAiring, RuleChange, RuleKind,
};
use serde::Serialize;
use uuid::Uuid;

use crate::client::{Body, Q};
use crate::ids::{hex, parse};
use crate::items::{Item, QueryResult, TICKS_PER_MS, check_user};
use crate::live_tv::{
    Asked, LiveItem, failed, moment, program_airing, recording_program, seeing, series_timer, status,
};
use crate::users::{iso, now_ms};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// How far ahead timers are listed: the longest guide, and then some.
const AHEAD: i64 = 15 * 86_400_000;
/// Recordings listed at most a page.
const PAGE_AT_MOST: usize = 500;
/// Every day, as a series timer records.
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new().merge(timer_routes()).merge(series_routes()).merge(recording_routes())
}

fn timer_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/timers", get(timers).post(add_timer))
        .route("/livetv/timers/defaults", get(defaults))
        .route("/livetv/timers/{id}", get(timer).post(change_timer).delete(cancel_timer))
}

fn series_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/seriestimers", get(series_timers).post(add_series_timer))
        .route("/livetv/seriestimers/{id}", get(series_timer_of).post(change_series_timer).delete(cancel_series_timer))
}

fn recording_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/recordings", get(recordings))
        .route("/livetv/recordings/series", get(none))
        .route("/livetv/recordings/groups", get(none))
        .route("/livetv/recordings/folders", get(none))
        .route("/livetv/recordings/{id}", get(recording).delete(delete_recording))
}

impl Jellyfin {
    /// Records programs with `recordings` (live.md#recordings): without
    /// it, apps see no recordings and make no timers. Called before the
    /// API answers anything.
    pub fn with_recordings(self, recordings: Recordings) -> Self {
        let _ = self.inner.recordings.set(recordings);
        self
    }
}

/// Recordings, for a caller who records, and the caller as who asks.
pub(crate) struct Recorder {
    pub(crate) recordings: Recordings,
    pub(crate) asker: Asker,
}

/// The caller's recordings, if the server records and the caller may:
/// an administrator, or a profile that watches Live TV and records.
pub(crate) fn recorder(jellyfin: &Jellyfin, caller: &Caller) -> Option<Recorder> {
    let recordings = jellyfin.inner.recordings.get()?.clone();
    let admin = caller.token.role.is_admin();
    may_record(jellyfin, admin, &caller.limits)
        .then(|| Recorder { recordings, asker: Asker { profile: caller.token.profile, admin } })
}

/// Whether a profile with `limits` records here, for its user's policy
/// too: as the server's own routes have it.
pub(crate) fn may_record(jellyfin: &Jellyfin, admin: bool, limits: &limits::Effective) -> bool {
    jellyfin.inner.recordings.get().is_some() && (admin || (limits.live.watch && limits.live.record))
}

/// A change refused by the server's rules, as Jellyfin answers it.
fn refused(err: live::LiveError) -> JfError {
    match err {
        live::LiveError::NotFound(_) => JfError::NotFound,
        live::LiveError::Invalid { why, .. } => JfError::BadRequest(why),
        err => failed(err),
    }
}

/// Recordings, timers and recording rules that have no place here.
async fn none(_caller: Caller) -> Json<QueryResult<()>> {
    Json(QueryResult::new(Vec::new(), 0, 0))
}

// ---- What's sent ----

/// A timer, as Jellyfin's apps read a `TimerInfoDto`.
#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct TimerDto {
    id: String,
    #[serde(rename = "Type")]
    kind: &'static str,
    server_id: String,
    channel_id: String,
    channel_name: String,
    program_id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    start_date: String,
    end_date: String,
    service_name: &'static str,
    priority: i64,
    pre_padding_seconds: i64,
    post_padding_seconds: i64,
    is_pre_padding_required: bool,
    is_post_padding_required: bool,
    keep_until: &'static str,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_timer_id: Option<String>,
    run_time_ticks: i64,
    program_info: LiveItem,
}

/// A series timer, as Jellyfin's apps read a `SeriesTimerInfoDto`; also
/// the defaults a new timer starts from.
#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct SeriesTimerDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(rename = "Type")]
    kind: &'static str,
    server_id: String,
    channel_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_name: Option<String>,
    program_id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    start_date: String,
    end_date: String,
    service_name: &'static str,
    priority: i64,
    pre_padding_seconds: i64,
    post_padding_seconds: i64,
    is_pre_padding_required: bool,
    is_post_padding_required: bool,
    keep_until: &'static str,
    record_any_time: bool,
    skip_episodes_in_library: bool,
    record_any_channel: bool,
    keep_up_to: i64,
    record_new_only: bool,
    days: [&'static str; 7],
    day_pattern: &'static str,
    image_tags: BTreeMap<&'static str, String>,
}

/// A rule's priority as a number, normal 0, higher first.
fn priority_number(priority: Priority) -> i64 {
    match priority {
        Priority::Lowest => -2,
        Priority::Low => -1,
        Priority::Normal => 0,
        Priority::High => 1,
        Priority::Highest => 2,
    }
}

fn priority_of(number: i64) -> Priority {
    match number {
        ..=-2 => Priority::Lowest,
        -1 => Priority::Low,
        0 => Priority::Normal,
        1 => Priority::High,
        _ => Priority::Highest,
    }
}

fn keep_until(keep: Option<Keep>) -> &'static str {
    if keep == Some(Keep::Watched) { "UntilWatched" } else { "UntilDeleted" }
}

fn timer_dto(jellyfin: &Jellyfin, view: &RecordingView, rule: Option<&Rule>) -> TimerDto {
    let kind = rule.map(|r| r.kind);
    TimerDto {
        id: hex(view.id),
        kind: "Timer",
        server_id: jellyfin.server_id(),
        channel_id: hex(view.channel),
        channel_name: view.channel_name.clone(),
        program_id: hex(jellyfin.inner.keys.program(view.channel, view.program_start)),
        name: view.title.clone(),
        overview: view.description.clone(),
        start_date: iso(view.program_start),
        end_date: iso(view.program_stop),
        service_name: crate::SERVER_NAME,
        priority: rule.map_or(0, |r| priority_number(r.priority)),
        pre_padding_seconds: ((view.program_start - view.start) / 1000).max(0),
        post_padding_seconds: ((view.stop - view.program_stop) / 1000).max(0),
        is_pre_padding_required: false,
        is_post_padding_required: false,
        keep_until: keep_until(rule.map(|r| r.keep)),
        status: status(view.state, view.moved_from.is_some()),
        series_timer_id: series_timer(view.rule.zip(kind)),
        run_time_ticks: (view.program_stop - view.program_start).max(0).saturating_mul(TICKS_PER_MS),
        program_info: recording_program(jellyfin, view, kind),
    }
}

fn series_dto(jellyfin: &Jellyfin, rule: &Rule, airing: Option<&RuleAiring>) -> SeriesTimerDto {
    let channel = airing.and_then(|a| a.channel).or(rule.channel).unwrap_or_default();
    let start = airing.and_then(|a| a.start).or(rule.next).unwrap_or(rule.created);
    SeriesTimerDto {
        id: Some(hex(rule.id)),
        kind: "SeriesTimer",
        server_id: jellyfin.server_id(),
        channel_id: hex(channel),
        channel_name: airing.and_then(|a| a.channel_name.clone()),
        program_id: hex(jellyfin.inner.keys.program(channel, start)),
        name: rule.title.clone(),
        overview: None,
        start_date: iso(start),
        end_date: iso(start),
        service_name: crate::SERVER_NAME,
        priority: priority_number(rule.priority),
        pre_padding_seconds: i64::from(rule.padding_before),
        post_padding_seconds: i64::from(rule.padding_after),
        is_pre_padding_required: false,
        is_post_padding_required: false,
        keep_until: keep_until(Some(rule.keep)),
        record_any_time: true,
        skip_episodes_in_library: true,
        record_any_channel: rule.channel.is_none(),
        keep_up_to: rule.keep_latest.map(i64::from).unwrap_or(0),
        record_new_only: rule.kind == RuleKind::New,
        days: DAYS,
        day_pattern: "Daily",
        image_tags: BTreeMap::new(),
    }
}

// ---- What's asked ----

/// The airing a timer is asked for: its `ProgramId`, as listed, else its
/// `ChannelId` and `StartDate`.
fn airing_of(jellyfin: &Jellyfin, body: &Body, q: &Q) -> JfResult<(Uuid, i64)> {
    let asked = Asked { q, body: Some(body) };
    if let Some(program) = asked.str("ProgramId").and_then(|id| parse(&id)) {
        return program_airing(jellyfin, program).ok_or(JfError::NotFound);
    }
    let channel = asked.str("ChannelId").and_then(|id| parse(&id));
    let start = asked.str("StartDate").and_then(|at| moment(&at));
    channel.zip(start).ok_or(JfError::BadRequest("jellyfin.noProgram"))
}

/// Padding asked for, in seconds, within the server's bounds.
fn padding(body: &Body, name: &str) -> Option<u32> {
    body.number(name).map(|s| u32::try_from(s.clamp(0, i64::from(PADDING_AT_MOST))).unwrap_or(0))
}

/// How a rule keeps its recordings, as asked: until watched, the latest
/// `KeepUpTo`, or all; `None` when neither is said.
fn keep_of(body: &Body) -> Option<(Keep, Option<u32>)> {
    let until = body.str("KeepUntil");
    if until.is_some_and(|k| k.eq_ignore_ascii_case("UntilWatched")) {
        return Some((Keep::Watched, None));
    }
    match body.number("KeepUpTo") {
        Some(n) if n > 0 => Some((Keep::Latest, Some(u32::try_from(n.min(i64::from(KEEP_AT_MOST))).unwrap_or(1)))),
        Some(_) => Some((Keep::All, None)),
        None => until.map(|_| (Keep::All, None)),
    }
}

/// Checks the caller may record the program at `start` on `channel`: its
/// channel is one the profile sees, and the guide has it. Whether it's a
/// movie.
async fn check_airing(recorder: &Recorder, caller: &Caller, channel: Uuid, start: i64) -> JfResult<bool> {
    let seeing = seeing(caller).ok_or(JfError::NotFound)?;
    if !recorder.recordings.live().sees_channel(&seeing, channel).await.map_err(failed)? {
        return Err(JfError::NotFound);
    }
    recorder.recordings.airing_is_movie(channel, start).await.map_err(failed)?.ok_or(JfError::NotFound)
}

/// The library a timer made here records into: the first movies library
/// the caller's profile sees for a movie, the first shows library for the
/// rest. Jellyfin's apps have no way to choose one.
async fn library_for(jellyfin: &Jellyfin, caller: &Caller, movie: bool) -> JfResult<Uuid> {
    let kind = if movie { "movies" } else { "shows" };
    let seen = jellyfin.inner.catalog.libraries_seen(&caller.limits.access).await?;
    seen.into_iter().find(|l| l.kind == kind).map(|l| l.id).ok_or(JfError::BadRequest("jellyfin.noRecordingLibrary"))
}

/// The rules the asker sees, by id.
async fn rules_of(recorder: &Recorder) -> JfResult<HashMap<Uuid, Rule>> {
    let rules = recorder.recordings.rules(&recorder.asker).await.map_err(failed)?;
    Ok(rules.into_iter().map(|r| (r.id, r)).collect())
}

/// Whether the asker's own profile records the program already, by a rule
/// recording `kinds`.
async fn records_already(recorder: &Recorder, channel: Uuid, start: i64, kinds: &[RuleKind]) -> JfResult<bool> {
    let marks = recorder.recordings.marks(&recorder.asker, &[(channel, start)]).await.map_err(failed)?;
    Ok(marks
        .values()
        .any(|m| m.profile == recorder.asker.profile && m.rule.is_some_and(|(_, kind)| kinds.contains(&kind))))
}

// ---- Timers ----

/// `/LiveTv/Timers`: what's scheduled and what records now, by start,
/// filtered by `ChannelId`, `SeriesTimerId`, `IsActive` (recording now)
/// and `IsScheduled` (still to record, conflicts too).
async fn timers(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<TimerDto>>> {
    let Some(recorder) = recorder(&jellyfin, &caller) else {
        return Ok(Json(QueryResult::new(Vec::new(), 0, 0)));
    };
    let now = now_ms(&jellyfin);
    let views = recorder.recordings.schedule_of(&recorder.asker, now, now + AHEAD).await.map_err(failed)?;
    let rules = rules_of(&recorder).await?;
    let channel = q.get("ChannelId").and_then(parse);
    let series = q.get("SeriesTimerId").and_then(parse);
    let (active, scheduled) = (q.flag("IsActive"), q.flag("IsScheduled"));
    let items: Vec<TimerDto> = views
        .iter()
        .filter(|v| channel.is_none_or(|c| v.channel == c))
        .filter(|v| series.is_none_or(|s| v.rule == Some(s)))
        .filter(|v| active.is_none_or(|a| (v.state == RecordingState::Recording) == a))
        .filter(|v| {
            scheduled.is_none_or(|s| matches!(v.state, RecordingState::Scheduled | RecordingState::Conflict) == s)
        })
        .map(|v| timer_dto(&jellyfin, v, v.rule.and_then(|r| rules.get(&r))))
        .collect();
    let total = items.len();
    Ok(Json(QueryResult::new(items, total, 0)))
}

/// The recording a timer's id names, that the caller sees, and its rule.
async fn timer_of(jellyfin: &Jellyfin, caller: &Caller, id: &str) -> JfResult<(Recorder, RecordingView, Option<Rule>)> {
    let recorder = recorder(jellyfin, caller).ok_or(JfError::NotFound)?;
    let id = parse(id).ok_or(JfError::NotFound)?;
    let view = recorder.recordings.recording(&recorder.asker, id).await.map_err(refused)?;
    let rule = match view.rule {
        Some(rule) => rules_of(&recorder).await?.remove(&rule),
        None => None,
    };
    Ok((recorder, view, rule))
}

/// `/LiveTv/Timers/{id}`: whatever its recording became, moved, missed or
/// recorded, so an app that made it sees what happened.
async fn timer(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>) -> JfResult<Json<TimerDto>> {
    let (_, view, rule) = timer_of(&jellyfin, &caller, &id).await?;
    Ok(Json(timer_dto(&jellyfin, &view, rule.as_ref())))
}

/// `/LiveTv/Timers/Defaults`: what a new timer or series timer starts
/// from, for the program `ProgramId`: the server's defaults (no padding,
/// normal priority, kept until deleted), every episode on any channel.
async fn defaults(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<SeriesTimerDto>> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let (channel, start) = airing_of(&jellyfin, &Body(serde_json::Value::Null), &q)?;
    let seeing = seeing(&caller).ok_or(JfError::NotFound)?;
    let program = recorder.recordings.live().app_program(&seeing, channel, start).await.map_err(failed)?;
    let program = program.ok_or(JfError::NotFound)?;
    Ok(Json(SeriesTimerDto {
        id: None,
        kind: "SeriesTimer",
        server_id: jellyfin.server_id(),
        channel_id: hex(channel),
        channel_name: Some(program.channel_name.clone()),
        program_id: hex(jellyfin.inner.keys.program(channel, start)),
        name: program.title.clone(),
        overview: program.description.clone(),
        start_date: iso(program.start),
        end_date: iso(program.stop),
        service_name: crate::SERVER_NAME,
        priority: 0,
        pre_padding_seconds: 0,
        post_padding_seconds: 0,
        is_pre_padding_required: false,
        is_post_padding_required: false,
        keep_until: "UntilDeleted",
        record_any_time: true,
        skip_episodes_in_library: true,
        record_any_channel: true,
        keep_up_to: 0,
        record_new_only: false,
        days: DAYS,
        day_pattern: "Daily",
        image_tags: BTreeMap::new(),
    }))
}

/// `POST /LiveTv/Timers`: records one program, as a one-program rule
/// into the caller's first library of its kind. A program the profile
/// records already is left as it is.
async fn add_timer(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, body: Body) -> JfResult<StatusCode> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let (channel, start) = airing_of(&jellyfin, &body, &q)?;
    let movie = check_airing(&recorder, &caller, channel, start).await?;
    if records_already(&recorder, channel, start, &[RuleKind::Program, RuleKind::Movie]).await? {
        return Ok(StatusCode::NO_CONTENT);
    }
    let library = library_for(&jellyfin, &caller, movie).await?;
    let keep = keep_of(&body);
    let new = NewRule {
        kind: RuleKind::Program,
        channel,
        start,
        library,
        only_this_channel: false,
        padding_before: padding(&body, "PrePaddingSeconds"),
        padding_after: padding(&body, "PostPaddingSeconds"),
        keep: keep.map(|k| k.0),
        keep_latest: keep.and_then(|k| k.1),
        priority: body.number("Priority").map(priority_of),
    };
    recorder.recordings.add_rule(&recorder.asker, new).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /LiveTv/Timers/{id}`: a one-program timer's padding, priority
/// and keeping. A series' episode has its series timer's: sent unchanged,
/// it's taken as it is; changed, it's refused.
async fn change_timer(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    body: Body,
) -> JfResult<StatusCode> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let (_, view, rule) = timer_of(&jellyfin, &caller, &id).await?;
    let before = padding(&body, "PrePaddingSeconds");
    let after = padding(&body, "PostPaddingSeconds");
    let priority = body.number("Priority").map(priority_of);
    let Some(rule) = rule.filter(|r| matches!(r.kind, RuleKind::Program | RuleKind::Movie)) else {
        let shown = timer_dto(&jellyfin, &view, None);
        let same = before.is_none_or(|s| i64::from(s) == shown.pre_padding_seconds)
            && after.is_none_or(|s| i64::from(s) == shown.post_padding_seconds);
        return if same { Ok(StatusCode::NO_CONTENT) } else { Err(JfError::BadRequest("jellyfin.timerOfSeries")) };
    };
    let keep = keep_of(&body).filter(|(keep, _)| *keep != rule.keep);
    let change = RuleChange {
        padding_before: before,
        padding_after: after,
        priority,
        keep: keep.map(|k| k.0),
        keep_latest: keep.and_then(|k| k.1),
        ..RuleChange::default()
    };
    recorder.recordings.change_rule(&recorder.asker, rule.id, change).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /LiveTv/Timers/{id}`: its recording comes off the schedule, or
/// stops if it records now (what it wrote goes), and a one-program rule
/// goes with it. What it recorded already stays.
async fn cancel_timer(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<StatusCode> {
    if recorder(&jellyfin, &caller).is_none() {
        return Err(JfError::Forbidden);
    }
    let (recorder, view, rule) = timer_of(&jellyfin, &caller, &id).await?;
    if matches!(view.state, RecordingState::Scheduled | RecordingState::Conflict | RecordingState::Recording) {
        recorder.recordings.remove_recording(&recorder.asker, view.id).await.map_err(refused)?;
    }
    if let Some(rule) = rule.filter(|r| matches!(r.kind, RuleKind::Program | RuleKind::Movie)) {
        match recorder.recordings.remove_rule(&recorder.asker, rule.id).await {
            Ok(()) | Err(live::LiveError::NotFound(_)) => {}
            Err(err) => return Err(refused(err)),
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Series timers ----

fn is_series(rule: &Rule) -> bool {
    matches!(rule.kind, RuleKind::Series | RuleKind::New)
}

/// `/LiveTv/SeriesTimers`: the series rules the caller sees, by name.
async fn series_timers(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
) -> JfResult<Json<QueryResult<SeriesTimerDto>>> {
    let Some(recorder) = recorder(&jellyfin, &caller) else {
        return Ok(Json(QueryResult::new(Vec::new(), 0, 0)));
    };
    let mut rules: Vec<Rule> =
        recorder.recordings.rules(&recorder.asker).await.map_err(failed)?.into_iter().filter(is_series).collect();
    rules.sort_by_key(|r| (r.title.to_lowercase(), r.id));
    let airings = recorder.recordings.rule_airings(&recorder.asker).await.map_err(failed)?;
    let items: Vec<SeriesTimerDto> = rules.iter().map(|r| series_dto(&jellyfin, r, airings.get(&r.id))).collect();
    let total = items.len();
    Ok(Json(QueryResult::new(items, total, 0)))
}

/// The series rule `id` names, that the caller sees.
async fn series_rule(jellyfin: &Jellyfin, caller: &Caller, id: &str) -> JfResult<(Recorder, Rule)> {
    let recorder = recorder(jellyfin, caller).ok_or(JfError::NotFound)?;
    let id = parse(id).ok_or(JfError::NotFound)?;
    let rule = recorder.recordings.rule(&recorder.asker, id).await.map_err(refused)?;
    if !is_series(&rule) {
        return Err(JfError::NotFound);
    }
    Ok((recorder, rule))
}

async fn series_timer_of(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<Json<SeriesTimerDto>> {
    let (recorder, rule) = series_rule(&jellyfin, &caller, &id).await?;
    let airings = recorder.recordings.rule_airings(&recorder.asker).await.map_err(failed)?;
    Ok(Json(series_dto(&jellyfin, &rule, airings.get(&rule.id))))
}

/// `POST /LiveTv/SeriesTimers`: records a series (every episode, or with
/// `RecordNewOnly` those the guide marks new), on any channel unless
/// `RecordAnyChannel` is false; a movie is recorded as a movie, once. Into
/// the caller's first library of its kind.
async fn add_series_timer(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, body: Body) -> JfResult<StatusCode> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let (channel, start) = airing_of(&jellyfin, &body, &q)?;
    let movie = check_airing(&recorder, &caller, channel, start).await?;
    let kind = if movie {
        RuleKind::Movie
    } else if body.flag("RecordNewOnly") == Some(true) {
        RuleKind::New
    } else {
        RuleKind::Series
    };
    if records_already(&recorder, channel, start, &[kind]).await? {
        return Ok(StatusCode::NO_CONTENT);
    }
    let library = library_for(&jellyfin, &caller, movie).await?;
    let keep = keep_of(&body);
    let new = NewRule {
        kind,
        channel,
        start,
        library,
        only_this_channel: body.flag("RecordAnyChannel") == Some(false),
        padding_before: padding(&body, "PrePaddingSeconds"),
        padding_after: padding(&body, "PostPaddingSeconds"),
        keep: keep.map(|k| k.0),
        keep_latest: keep.and_then(|k| k.1),
        priority: body.number("Priority").map(priority_of),
    };
    recorder.recordings.add_rule(&recorder.asker, new).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /LiveTv/SeriesTimers/{id}`: its padding, priority, keeping and
/// channel. Whether it records only new episodes stays as it was made.
async fn change_series_timer(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    body: Body,
) -> JfResult<StatusCode> {
    if recorder(&jellyfin, &caller).is_none() {
        return Err(JfError::Forbidden);
    }
    let (recorder, rule) = series_rule(&jellyfin, &caller, &id).await?;
    if body.flag("RecordNewOnly").is_some_and(|new| new != (rule.kind == RuleKind::New)) {
        return Err(JfError::BadRequest("jellyfin.newOnlyFixed"));
    }
    let keep = keep_of(&body);
    let change = RuleChange {
        only_this_channel: body.flag("RecordAnyChannel").map(|any| !any),
        padding_before: padding(&body, "PrePaddingSeconds"),
        padding_after: padding(&body, "PostPaddingSeconds"),
        keep: keep.map(|k| k.0),
        keep_latest: keep.and_then(|k| k.1),
        priority: body.number("Priority").map(priority_of),
        ..RuleChange::default()
    };
    recorder.recordings.change_rule(&recorder.asker, rule.id, change).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /LiveTv/SeriesTimers/{id}`: the rule goes, and what it
/// scheduled; what it recorded stays.
async fn cancel_series_timer(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<StatusCode> {
    if recorder(&jellyfin, &caller).is_none() {
        return Err(JfError::Forbidden);
    }
    let (recorder, rule) = series_rule(&jellyfin, &caller, &id).await?;
    recorder.recordings.remove_rule(&recorder.asker, rule.id).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `/LiveTv/Programs?SeriesTimerId=`: the programs a series timer will
/// record, by start.
pub(crate) async fn programs_of_rule(
    jellyfin: &Jellyfin,
    caller: &Caller,
    rule: &str,
    offset: u32,
) -> JfResult<Json<QueryResult<LiveItem>>> {
    let start = usize::try_from(offset).unwrap_or(0);
    let (Some(recorder), Some(rule)) = (recorder(jellyfin, caller), parse(rule)) else {
        return Ok(Json(QueryResult::new(Vec::new(), 0, start)));
    };
    let kind = match recorder.recordings.rule(&recorder.asker, rule).await {
        Ok(rule) => rule.kind,
        Err(live::LiveError::NotFound(_)) => return Ok(Json(QueryResult::new(Vec::new(), 0, start))),
        Err(err) => return Err(failed(err)),
    };
    let now = now_ms(jellyfin);
    let views = recorder.recordings.schedule_of(&recorder.asker, now, now + AHEAD).await.map_err(failed)?;
    let all: Vec<LiveItem> =
        views.iter().filter(|v| v.rule == Some(rule)).map(|v| recording_program(jellyfin, v, Some(kind))).collect();
    let total = all.len();
    Ok(Json(QueryResult::new(all.into_iter().skip(start).collect(), total, start)))
}

// ---- Recordings ----

/// Whether a finished recording is of the kind asked: `IsMovie` and
/// `IsSeries` by its rule, or its numbers once the rule is gone.
/// Recordings don't keep the guide's categories, so `IsKids`, `IsNews`
/// and `IsSports` find none.
fn of_kind(view: &RecordingView, kind: Option<RuleKind>, q: &Q) -> bool {
    let movie = kind.map_or(view.season.is_none() && view.episode.is_none(), |k| k == RuleKind::Movie);
    if q.flag("IsMovie").is_some_and(|m| m != movie) || q.flag("IsSeries").is_some_and(|s| s == movie) {
        return false;
    }
    !["IsKids", "IsNews", "IsSports"].iter().any(|name| q.flag(name) == Some(true))
}

/// `/LiveTv/Recordings`: finished recordings, the latest first, as their
/// works' items (each work once), which the libraries list and the items'
/// routes play; with `IsInProgress` (or `Status=InProgress`), those
/// recording now, as their programs. Filtered by `ChannelId`,
/// `SeriesTimerId`, `IsMovie` and `IsSeries`, paged by `StartIndex` and
/// `Limit`.
async fn recordings(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<axum::response::Response> {
    use axum::response::IntoResponse;
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let start = q.number("StartIndex").and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let limit = q.number("Limit").and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0).unwrap_or(PAGE_AT_MOST);
    let limit = limit.min(PAGE_AT_MOST);
    let Some(recorder) = recorder(&jellyfin, &caller) else {
        return Ok(Json(QueryResult::<Item>::new(Vec::new(), 0, start)).into_response());
    };
    let rules = rules_of(&recorder).await?;
    let kind_of = |v: &RecordingView| v.rule.and_then(|r| rules.get(&r)).map(|r| r.kind);
    let channel = q.get("ChannelId").and_then(parse);
    let series = q.get("SeriesTimerId").and_then(parse);
    let wanted = |v: &&RecordingView| {
        channel.is_none_or(|c| v.channel == c) && series.is_none_or(|s| v.rule == Some(s)) && of_kind(v, kind_of(v), &q)
    };
    let status = q.get("Status");
    let in_progress = q.flag("IsInProgress").or_else(|| status.map(|s| s.eq_ignore_ascii_case("InProgress")));
    if in_progress == Some(true) {
        let now = now_ms(&jellyfin);
        let views = recorder.recordings.schedule_of(&recorder.asker, now, now + 1).await.map_err(failed)?;
        let all: Vec<LiveItem> = views
            .iter()
            .filter(|v| v.state == RecordingState::Recording)
            .filter(wanted)
            .map(|v| recording_program(&jellyfin, v, kind_of(v)))
            .collect();
        let total = all.len();
        let page: Vec<LiveItem> = all.into_iter().skip(start).take(limit).collect();
        return Ok(Json(QueryResult::new(page, total, start)).into_response());
    }
    let views = recorder.recordings.recordings(&recorder.asker).await.map_err(failed)?;
    let mut seen = HashSet::new();
    let works: Vec<Uuid> = views
        .iter()
        .filter(|v| v.state == RecordingState::Recorded && v.copy.is_some())
        .filter(wanted)
        .filter_map(|v| v.work)
        .filter(|w| seen.insert(*w))
        .collect();
    let listed = crate::items::named(&jellyfin, &caller, &works).await?;
    let total = listed.len();
    let page = listed.into_iter().skip(start).take(limit).collect();
    let items = crate::items::build(&jellyfin, &caller, page, false).await?;
    Ok(Json(QueryResult::new(items, total, start)).into_response())
}

/// The finished recordings `id` names, that the caller sees: those of the
/// work `id`, or the recording `id`.
async fn recorded_by_id(recorder: &Recorder, id: Uuid) -> JfResult<(Vec<Uuid>, Option<RecordingView>)> {
    let of_work = recorder.recordings.recordings_of_work(&recorder.asker, id).await.map_err(failed)?;
    if !of_work.is_empty() {
        return Ok((of_work, None));
    }
    match recorder.recordings.recording(&recorder.asker, id).await {
        Ok(view) if view.state == RecordingState::Recorded && view.copy.is_some() => Ok((vec![view.id], Some(view))),
        Ok(view) => Ok((Vec::new(), Some(view))),
        Err(live::LiveError::NotFound(_)) => Ok((Vec::new(), None)),
        Err(err) => Err(failed(err)),
    }
}

/// `/LiveTv/Recordings/{id}`: a finished recording, as its work's item
/// with its media sources; one recording now, as its program.
async fn recording(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<axum::response::Response> {
    use axum::response::IntoResponse;
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::NotFound)?;
    let id = parse(&id).ok_or(JfError::NotFound)?;
    let (recorded, view) = recorded_by_id(&recorder, id).await?;
    let work = match &view {
        Some(view) if view.state == RecordingState::Recording => {
            let kind = match view.rule {
                Some(rule) => rules_of(&recorder).await?.get(&rule).map(|r| r.kind),
                None => None,
            };
            return Ok(Json(recording_program(&jellyfin, view, kind)).into_response());
        }
        Some(view) if !recorded.is_empty() => view.work,
        None if !recorded.is_empty() => Some(id),
        _ => None,
    };
    let work = work.ok_or(JfError::NotFound)?;
    let listed = crate::items::named(&jellyfin, &caller, &[work]).await?;
    let item = crate::items::build(&jellyfin, &caller, listed, true).await?.into_iter().next();
    Ok(Json(item.ok_or(JfError::NotFound)?).into_response())
}

/// Deletes the finished recordings `id` names (a work's, or one
/// recording) that the caller sees: their copies and files go, and their
/// rules don't record them again. Whether there were any.
pub(crate) async fn delete_recorded(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<bool> {
    let recorder = recorder(jellyfin, caller).ok_or(JfError::Forbidden)?;
    let (recorded, _) = recorded_by_id(&recorder, id).await?;
    for recording in &recorded {
        match recorder.recordings.remove_recording(&recorder.asker, *recording).await {
            Ok(()) | Err(live::LiveError::NotFound(_)) => {}
            Err(err) => return Err(refused(err)),
        }
    }
    Ok(!recorded.is_empty())
}

/// `DELETE /LiveTv/Recordings/{id}`.
async fn delete_recording(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<StatusCode> {
    let id = parse(&id).ok_or(JfError::NotFound)?;
    if delete_recorded(&jellyfin, &caller, id).await? { Ok(StatusCode::NO_CONTENT) } else { Err(JfError::NotFound) }
}

/// Those of `works` the caller may delete here: the finished recordings
/// it sees, for their items' `CanDelete`.
pub(crate) async fn deletable(jellyfin: &Jellyfin, caller: &Caller, works: &[Uuid]) -> JfResult<HashSet<Uuid>> {
    let Some(recorder) = recorder(jellyfin, caller) else { return Ok(HashSet::new()) };
    recorder.recordings.recorded_works(&recorder.asker, works).await.map_err(failed)
}
