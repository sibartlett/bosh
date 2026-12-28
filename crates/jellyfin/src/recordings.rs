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
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use live::recordings::{
    Asker, Generation, KEEP_AT_MOST, Keep, NewRule, PADDING_AT_MOST, Priority, RECORDING_ENDED, RecordingState,
    RecordingView, Recordings, Rule, RuleAiring, RuleChange, RuleKind,
};
use serde::Serialize;
use uuid::Uuid;

use crate::client::{Body, Q};
use crate::erased::{erased, get};
use crate::ids::{hex, parse};
use crate::items::{Item, QueryResult, TICKS_PER_MS, check_user};
use crate::live_tv::{
    Asked, LiveItem, failed, moment, program_airing, recording_program, seeing, series_timer, status,
};
use crate::users::iso;
use crate::{Caller, Jellyfin, JfError, JfResult};

/// How far ahead timers are listed: the longest guide, and then some.
const AHEAD: i64 = 15 * 86_400_000;
/// Recordings listed at most a page.
const PAGE_AT_MOST: usize = 500;
/// How long a list of recordings is kept for its next pages, in ms.
const LIST_KEPT_FOR: i64 = 60_000;
// The changes a list is checked against are told at least as long.
const _: () = assert!(LIST_KEPT_FOR < live::recordings::CHANGES_KEPT_FOR_MS);
/// The most lists of recordings kept for a token, and for everyone.
const LISTS_A_TOKEN: usize = 4;
const LISTS_AT_MOST: usize = 64;
/// Every day, as a series timer records.
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new().merge(timer_routes()).merge(series_routes()).merge(recording_routes())
}

fn timer_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/timers", get(timers).post(erased(add_timer)))
        .route("/livetv/timers/defaults", get(defaults))
        .route("/livetv/timers/{id}", get(timer).post(erased(change_timer)).delete(erased(cancel_timer)))
}

fn series_routes() -> Router<Jellyfin> {
    Router::new().route("/livetv/seriestimers", get(series_timers).post(erased(add_series_timer))).route(
        "/livetv/seriestimers/{id}",
        get(series_timer_of).post(erased(change_series_timer)).delete(erased(cancel_series_timer)),
    )
}

fn recording_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/livetv/recordings", get(recordings))
        .route("/livetv/recordings/series", get(none))
        .route("/livetv/recordings/groups", get(none))
        .route("/livetv/recordings/folders", get(none))
        .route("/livetv/recordings/{id}", get(recording).delete(erased(delete_recording)))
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

/// Recordings, timers and recording rules that have no place here, and what
/// else is listed empty.
pub(crate) async fn none(_caller: Caller) -> Json<QueryResult<()>> {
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
    #[serde(skip_serializing_if = "Option::is_none")]
    program_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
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

/// Which of `libraries` are movies libraries: a rule records a movie into
/// one, and everything else into a shows library, so a recording's
/// library says whether it's a movie.
async fn movie_libraries(jellyfin: &Jellyfin, libraries: Vec<Uuid>) -> JfResult<HashSet<Uuid>> {
    let mut asked = HashSet::new();
    let mut movies = HashSet::new();
    for library in libraries {
        if asked.insert(library)
            && let Some(detail) = jellyfin.inner.catalog.library(library).await?
            && detail.library.kind == "movies"
        {
            movies.insert(library);
        }
    }
    Ok(movies)
}

fn timer_dto(jellyfin: &Jellyfin, view: &RecordingView, rule: Option<&Rule>, movie: bool) -> TimerDto {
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
        program_info: recording_program(jellyfin, view, kind, movie),
    }
}

/// A series timer: its next recording's program where one is scheduled,
/// else the airing it was made from.
fn series_dto(
    jellyfin: &Jellyfin,
    rule: &Rule,
    airing: Option<&RuleAiring>,
    next: Option<&RecordingView>,
) -> SeriesTimerDto {
    let (channel, channel_name, start, stop) = match next {
        Some(next) => (next.channel, Some(next.channel_name.clone()), next.program_start, next.program_stop),
        None => {
            let channel = airing.and_then(|a| a.channel).or(rule.channel).unwrap_or_default();
            let start = airing.and_then(|a| a.start).unwrap_or(rule.created);
            (channel, airing.and_then(|a| a.channel_name.clone()), start, start)
        }
    };
    SeriesTimerDto {
        id: Some(hex(rule.id)),
        kind: "SeriesTimer",
        server_id: jellyfin.server_id(),
        channel_id: hex(channel),
        channel_name,
        program_id: Some(hex(jellyfin.inner.keys.program(channel, start))),
        name: Some(rule.title.clone()),
        overview: None,
        start_date: iso(start),
        end_date: iso(stop),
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

/// The airing a timer is asked for: its `ProgramId`, as listed, else (a
/// program listed before a restart) its `ChannelId` and `StartDate`.
fn airing_of(jellyfin: &Jellyfin, body: Option<&Body>, q: &Q) -> JfResult<(Uuid, i64)> {
    let asked = Asked { q, body };
    let program = asked.str("ProgramId").and_then(|id| parse(&id)).filter(|id| !id.is_nil());
    if let Some(airing) = program.and_then(|id| program_airing(jellyfin, id)) {
        return Ok(airing);
    }
    let channel = asked.str("ChannelId").and_then(|id| parse(&id));
    let start = asked.str("StartDate").and_then(|at| moment(&at));
    match channel.zip(start) {
        Some(airing) => Ok(airing),
        None if program.is_some() => Err(JfError::NotFound),
        None => Err(JfError::BadRequest("jellyfin.noProgram")),
    }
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

/// A program the caller may record: on a channel its profile sees, in
/// the guide.
struct Recordable {
    title: String,
    /// The guide's series id, where it gives one.
    series_id: Option<String>,
    /// It's a movie, as a rule reads it.
    movie: bool,
}

/// Checks the caller may record the program at `start` on `channel`.
async fn check_airing(recorder: &Recorder, caller: &Caller, channel: Uuid, start: i64) -> JfResult<Recordable> {
    let seeing = seeing(caller).ok_or(JfError::NotFound)?;
    let live = recorder.recordings.live();
    let program = live.app_program(&seeing, channel, start).await.map_err(failed)?.ok_or(JfError::NotFound)?;
    let movie = recorder.recordings.airing_is_movie(channel, start).await.map_err(failed)?.ok_or(JfError::NotFound)?;
    Ok(Recordable { title: program.title, series_id: program.series_id, movie })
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

/// What the caller's own profile has for the program already: whether a
/// rule records it, so the app's second tap makes no second rule, and the
/// rules a new one replaces. For a series, a rule of the same kind for the
/// same series (by the guide's series id where both have one, else by
/// title, as the schedule matches them) on its channel or any, whether it
/// schedules this airing or not (an episode the library has, a repeat).
/// For one program or a movie, the one-program or movie rule for the same
/// program, from any of its airings, unless its recording was taken off
/// (then a new one replaces it, so the program records again) or it's a
/// one-program rule with nothing else left to record (then it takes up
/// this airing, a repeat).
async fn has_rule(
    recorder: &Recorder,
    kind: RuleKind,
    channel: Uuid,
    start: i64,
    program: &Recordable,
) -> JfResult<(bool, Vec<Uuid>)> {
    let own = Asker { profile: recorder.asker.profile, admin: false };
    if matches!(kind, RuleKind::Series | RuleKind::New) {
        let rules = recorder.recordings.rules(&own).await.map_err(failed)?;
        let airings = recorder.recordings.rule_airings(&own).await.map_err(failed)?;
        let has = rules.iter().any(|r| {
            r.kind == kind
                && r.channel.is_none_or(|only| only == channel)
                && live::recordings::same_series(
                    airings.get(&r.id).and_then(|a| a.series_id.as_deref()),
                    &r.title,
                    program.series_id.as_deref(),
                    &program.title,
                )
        });
        return Ok((has, Vec::new()));
    }
    let Some(made) = recorder.recordings.rule_like(own.profile, kind, (channel, start), false).await.map_err(failed)?
    else {
        return Ok((false, Vec::new()));
    };
    // One whose recording was taken off is replaced; a one-program rule
    // that recorded the program already takes up this airing, a repeat.
    let taken_off = recorder.recordings.taken_off(&own, &[made]).await.map_err(failed)?;
    if taken_off.is_empty() && recorder.recordings.spent(made).await.map_err(failed)? {
        return Ok((false, Vec::new()));
    }
    Ok((taken_off.is_empty(), taken_off))
}

/// Makes a rule of `kind` for the program at `start` on `channel`, as
/// `body` asks, unless the caller's profile has one. Two taps at once make
/// one: the database keeps a profile's rules for one program or series
/// apart, and the second finds the first.
async fn add(
    jellyfin: &Jellyfin,
    caller: &Caller,
    recorder: &Recorder,
    (channel, start): (Uuid, i64),
    program: &Recordable,
    kind: RuleKind,
    body: &Body,
) -> JfResult<()> {
    let (has, replaced) = has_rule(recorder, kind, channel, start, program).await?;
    if has {
        return Ok(());
    }
    let library = library_for(jellyfin, caller, program.movie).await?;
    let keep = keep_of(body);
    let new = NewRule {
        kind,
        channel,
        start,
        library,
        only_this_channel: matches!(kind, RuleKind::Series | RuleKind::New)
            && body.flag("RecordAnyChannel") == Some(false),
        padding_before: padding(body, "PrePaddingSeconds"),
        padding_after: padding(body, "PostPaddingSeconds"),
        keep: keep.map(|k| k.0),
        keep_latest: keep.and_then(|k| k.1),
        priority: body.number("Priority").map(priority_of),
    };
    // The rules it replaces go in the same write: they're for the same
    // program, and stay if it's refused.
    match recorder.recordings.add_rule_replacing(&recorder.asker, new, &replaced).await {
        Ok(_) | Err(live::LiveError::Invalid { why: live::recordings::RULE_EXISTS, .. }) => Ok(()),
        Err(err) => Err(refused(err)),
    }
}

// ---- Timers ----

/// `/LiveTv/Timers`: what's scheduled and what records now, by start
/// ([`live::recordings::SCHEDULE_AT_MOST`] at most),
/// filtered by `ChannelId`, `SeriesTimerId`, `IsActive` (recording now)
/// and `IsScheduled` (still to record, conflicts too).
async fn timers(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<TimerDto>>> {
    let Some(recorder) = recorder(&jellyfin, &caller) else {
        return Ok(Json(QueryResult::new(Vec::new(), 0, 0)));
    };
    let now = jellyfin.inner.context.now_ms();
    let channel = q.get("ChannelId").and_then(parse);
    let series = q.get("SeriesTimerId").and_then(parse);
    // A series timer's, and a channel's, are read on their own, so none
    // are past the most.
    let views =
        recorder.recordings.app_schedule(&recorder.asker, (now, now + AHEAD), series, channel).await.map_err(failed)?;
    let rules = rules_of(&recorder).await?;
    let movies = movie_libraries(&jellyfin, views.iter().map(|v| v.library).collect()).await?;
    let (active, scheduled) = (q.flag("IsActive"), q.flag("IsScheduled"));
    let items: Vec<TimerDto> = views
        .iter()
        .filter(|v| active.is_none_or(|a| (v.state == RecordingState::Recording) == a))
        .filter(|v| {
            scheduled.is_none_or(|s| matches!(v.state, RecordingState::Scheduled | RecordingState::Conflict) == s)
        })
        .map(|v| timer_dto(&jellyfin, v, v.rule.and_then(|r| rules.get(&r)), movies.contains(&v.library)))
        .collect();
    let total = items.len();
    Ok(Json(QueryResult::new(items, total, 0)))
}

/// A timer: the recording its id names, that the caller sees, its rule,
/// and whether it's a movie.
struct TimerOf {
    view: RecordingView,
    rule: Option<Rule>,
    movie: bool,
}

async fn timer_of(jellyfin: &Jellyfin, recorder: &Recorder, id: &str) -> JfResult<TimerOf> {
    let id = parse(id).ok_or(JfError::NotFound)?;
    let view = recorder.recordings.recording(&recorder.asker, id).await.map_err(refused)?;
    let rule = match view.rule {
        Some(rule) => rules_of(recorder).await?.remove(&rule),
        None => None,
    };
    let movie = !movie_libraries(jellyfin, vec![view.library]).await?.is_empty();
    Ok(TimerOf { view, rule, movie })
}

/// `/LiveTv/Timers/{id}`: whatever its recording became, moved, missed or
/// recorded, so an app that made it sees what happened.
async fn timer(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<Json<Option<TimerDto>>> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::NotFound)?;
    match timer_of(&jellyfin, &recorder, &id).await {
        Ok(timer) => Ok(Json(Some(timer_dto(&jellyfin, &timer.view, timer.rule.as_ref(), timer.movie)))),
        // Jellyfin returns JSON null for a missing timer. Another profile's looks the same.
        Err(JfError::NotFound) => Ok(Json(None)),
        Err(err) => Err(err),
    }
}

/// Jellyfin uses an empty channel and the minimum .NET date until an app picks a program.
async fn defaults(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<SeriesTimerDto>> {
    const UNSET: &str = "0001-01-01T00:00:00.0000000Z";
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let mut defaults = SeriesTimerDto {
        id: None,
        kind: "SeriesTimer",
        server_id: jellyfin.server_id(),
        channel_id: hex(Uuid::nil()),
        channel_name: None,
        program_id: None,
        name: None,
        overview: None,
        start_date: UNSET.to_owned(),
        end_date: UNSET.to_owned(),
        service_name: crate::SERVER_NAME,
        priority: 0,
        pre_padding_seconds: 0,
        post_padding_seconds: 0,
        is_pre_padding_required: false,
        is_post_padding_required: false,
        keep_until: "UntilDeleted",
        record_any_time: true,
        skip_episodes_in_library: true,
        record_any_channel: false,
        keep_up_to: 0,
        record_new_only: true,
        days: DAYS,
        day_pattern: "Daily",
        image_tags: BTreeMap::new(),
    };
    if ["ProgramId", "ChannelId", "StartDate"].iter().any(|key| q.get(key).is_some()) {
        let (channel, start) = airing_of(&jellyfin, None, &q)?;
        let seeing = seeing(&caller).ok_or(JfError::NotFound)?;
        let program = recorder.recordings.live().app_program(&seeing, channel, start).await.map_err(failed)?;
        let program = program.ok_or(JfError::NotFound)?;
        defaults.channel_id = hex(channel);
        defaults.channel_name = Some(program.channel_name);
        defaults.program_id = Some(hex(jellyfin.inner.keys.program(channel, start)));
        defaults.name = Some(program.title);
        defaults.overview = program.description;
        defaults.start_date = iso(program.start);
        defaults.end_date = iso(program.stop);
        // Keep Bosh's existing series choices when starting from the guide.
        defaults.record_any_channel = true;
        defaults.record_new_only = false;
    }
    Ok(Json(defaults))
}

/// `POST /LiveTv/Timers`: records one program, as a one-program rule
/// into the caller's first library of its kind. A program the profile
/// has a one-program or movie rule for already is left as it is, unless
/// its recording was taken off: then a new rule replaces it.
async fn add_timer(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, body: Body) -> JfResult<StatusCode> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let airing = airing_of(&jellyfin, Some(&body), &q)?;
    let program = check_airing(&recorder, &caller, airing.0, airing.1).await?;
    add(&jellyfin, &caller, &recorder, airing, &program, RuleKind::Program, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /LiveTv/Timers/{id}`: a one-program timer's padding, priority
/// and keeping. A series' episode has its series timer's, and one whose
/// rule is gone has none: sent unchanged, either is taken as it is;
/// changed, it's refused.
async fn change_timer(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    body: Body,
) -> JfResult<StatusCode> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let TimerOf { view, rule, movie } = timer_of(&jellyfin, &recorder, &id).await?;
    let before = padding(&body, "PrePaddingSeconds");
    let after = padding(&body, "PostPaddingSeconds");
    let priority = body.number("Priority").map(priority_of);
    let Some(rule) = rule.clone().filter(|r| matches!(r.kind, RuleKind::Program | RuleKind::Movie)) else {
        let shown = timer_dto(&jellyfin, &view, rule.as_ref(), movie);
        let same = before.is_none_or(|s| i64::from(s) == shown.pre_padding_seconds)
            && after.is_none_or(|s| i64::from(s) == shown.post_padding_seconds);
        let why = if rule.is_some() { "jellyfin.timerOfSeries" } else { "jellyfin.timerNoRule" };
        return if same { Ok(StatusCode::NO_CONTENT) } else { Err(JfError::BadRequest(why)) };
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
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let TimerOf { view, rule, .. } = timer_of(&jellyfin, &recorder, &id).await?;
    let listed = matches!(view.state, RecordingState::Scheduled | RecordingState::Conflict | RecordingState::Recording);
    match recorder.recordings.stop_recording(&recorder.asker, view.id).await {
        Ok(_) | Err(live::LiveError::Invalid { why: RECORDING_ENDED, .. }) => {}
        Err(err) => return Err(refused(err)),
    }
    // Its rule went with it; ended since it was read, it stays whole, with its rule.
    if listed {
        return Ok(StatusCode::NO_CONTENT);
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

/// Each rule's next recording, scheduled or under way; only `rule`'s
/// when given. Asked of each rule, so the list and one rule opened agree
/// however much is scheduled.
async fn next_of(
    jellyfin: &Jellyfin,
    recorder: &Recorder,
    rule: Option<Uuid>,
) -> JfResult<HashMap<Uuid, RecordingView>> {
    let now = jellyfin.inner.context.now_ms();
    recorder.recordings.next_of_rules(&recorder.asker, now, now + AHEAD, rule).await.map_err(failed)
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
    let next = next_of(&jellyfin, &recorder, None).await?;
    let items: Vec<SeriesTimerDto> =
        rules.iter().map(|r| series_dto(&jellyfin, r, airings.get(&r.id), next.get(&r.id))).collect();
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
    let next = next_of(&jellyfin, &recorder, Some(rule.id)).await?;
    Ok(Json(series_dto(&jellyfin, &rule, airings.get(&rule.id), next.get(&rule.id))))
}

/// `POST /LiveTv/SeriesTimers`: records a series (every episode, or with
/// `RecordNewOnly` those the guide marks new), on any channel unless
/// `RecordAnyChannel` is false; a movie is recorded as a movie, once. Into
/// the caller's first library of its kind. A series the profile records
/// already, by a rule of the same kind, is left as it is.
async fn add_series_timer(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, body: Body) -> JfResult<StatusCode> {
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::Forbidden)?;
    let airing = airing_of(&jellyfin, Some(&body), &q)?;
    let program = check_airing(&recorder, &caller, airing.0, airing.1).await?;
    let kind = if program.movie {
        RuleKind::Movie
    } else if body.flag("RecordNewOnly") == Some(true) {
        RuleKind::New
    } else {
        RuleKind::Series
    };
    add(&jellyfin, &caller, &recorder, airing, &program, kind, &body).await?;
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
/// record, by start, a page of `limit` from `offset`.
pub(crate) async fn programs_of_rule(
    jellyfin: &Jellyfin,
    caller: &Caller,
    rule: &str,
    offset: u32,
    limit: u32,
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
    let now = jellyfin.inner.context.now_ms();
    let views = recorder
        .recordings
        .app_schedule(&recorder.asker, (now, now + AHEAD), Some(rule), None)
        .await
        .map_err(failed)?;
    let views: Vec<&RecordingView> = views.iter().collect();
    let movies = movie_libraries(jellyfin, views.iter().map(|v| v.library).collect()).await?;
    let total = views.len();
    let page: Vec<LiveItem> = views
        .into_iter()
        .skip(start)
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
        .map(|v| recording_program(jellyfin, v, Some(kind), movies.contains(&v.library)))
        .collect();
    Ok(Json(QueryResult::new(page, total, start)))
}

// ---- Recordings ----

/// Whether a recording is of the kind asked, or not of it: `IsMovie` or
/// `IsSeries` by its library (a movie is recorded into a movies library,
/// the rest into shows), `IsKids`, `IsNews` and `IsSports` by its
/// program's categories, as the guide marks programs.
fn of_kind(movie: bool, categories: &[String], q: &Q) -> bool {
    if q.flag("IsMovie").is_some_and(|m| m != movie) || q.flag("IsSeries").is_some_and(|s| s == movie) {
        return false;
    }
    crate::browse::KIND_FLAGS
        .iter()
        .all(|(name, kind)| q.flag(name).is_none_or(|wanted| kind.of_categories(categories) == wanted))
}

/// Each token's lists of finished recordings lately, by what was asked:
/// the works listed, in order, so its next pages build only their own
/// items. A first page is always listed again, and a list is out of date
/// once one of the recordings its token sees has been recorded or deleted
/// since ([`Recordings::generation`]), or a rule removed; once another
/// profile's recording of one of its works was (which can change the
/// libraries that hold it); once what its profile may see has changed;
/// and once a work on the page asked for is gone (the catalog merged it).
/// Every list goes when sign-ins may have ended: a profile deleted takes
/// its recordings with it.
pub(crate) struct Lists {
    /// By token and what was asked.
    lists: HashMap<(Uuid, String), Kept>,
    /// Told when sign-ins may have ended ([`accounts::Accounts::sign_ins_ended`]).
    ended: tokio::sync::watch::Receiver<()>,
}

/// A list kept.
struct Kept {
    /// When it was listed, in ms since 1970.
    at: i64,
    listed_for: ListedFor,
    /// The works it could have listed, before what the profile sees: one
    /// of them recorded or deleted by anyone puts it out of date.
    candidates: HashSet<Uuid>,
    /// The works it listed, in order.
    works: Arc<Vec<Uuid>>,
}

/// What a list was listed for: the generation of the recordings its asker
/// sees, whether the asker was an administrator, and what its profile
/// could see of the libraries.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ListedFor {
    generation: Generation,
    admin: bool,
    access: catalog::Access,
}

impl Lists {
    /// Forgets every list when sign-ins may have ended since the last
    /// look: a profile may have been deleted, and its recordings with it.
    pub(crate) fn new(ended: tokio::sync::watch::Receiver<()>) -> Self {
        Self { lists: HashMap::new(), ended }
    }

    /// Taken as a listing begins: tells, once it's done, whether sign-ins
    /// may have ended meanwhile ([`Lists::put_unless_ended`]).
    fn listing(&self) -> tokio::sync::watch::Receiver<()> {
        self.ended.clone()
    }

    fn forget_if_ended(&mut self) {
        if self.ended.has_changed().unwrap_or(true) {
            self.ended.mark_unchanged();
            self.lists.clear();
        }
    }

    /// The list kept for `token` and `asked`, unless it's out of date:
    /// `changed` tells the works recorded or deleted after a generation
    /// ([`Recordings::works_changed_after`]).
    fn get(
        &self,
        (token, asked): (Uuid, &str),
        now: i64,
        listed_for: &ListedFor,
        changed: impl FnOnce(u64) -> Option<Vec<Uuid>>,
    ) -> Option<Arc<Vec<Uuid>>> {
        let kept = self.lists.get(&(token, asked.to_owned()))?;
        if now.saturating_sub(kept.at) >= LIST_KEPT_FOR || kept.listed_for.generation.seen != listed_for.generation.seen
        {
            return None;
        }
        if kept.listed_for.admin != listed_for.admin || kept.listed_for.access != listed_for.access {
            return None;
        }
        let changed = changed(kept.listed_for.generation.all)?;
        changed.iter().all(|w| !kept.candidates.contains(w)).then(|| kept.works.clone())
    }

    /// Keeps a list unless sign-ins may have ended since its `listing`
    /// began: a profile deleted meanwhile may be in it. Under the lock, so
    /// a sign-out after it is the next look's.
    fn put_unless_ended(
        &mut self,
        listing: &tokio::sync::watch::Receiver<()>,
        token: Uuid,
        asked: String,
        listed: (i64, ListedFor),
        kept: (HashSet<Uuid>, Arc<Vec<Uuid>>),
    ) {
        if !listing.has_changed().unwrap_or(true) {
            self.put(token, asked, listed, kept);
        }
    }

    fn put(
        &mut self,
        token: Uuid,
        asked: String,
        (now, listed_for): (i64, ListedFor),
        (candidates, works): (HashSet<Uuid>, Arc<Vec<Uuid>>),
    ) {
        self.lists.retain(|_, kept| now.saturating_sub(kept.at) < LIST_KEPT_FOR);
        let key = (token, asked);
        if !self.lists.contains_key(&key) {
            let oldest = |lists: &HashMap<(Uuid, String), Kept>, of_token: bool| {
                lists
                    .iter()
                    .filter(|((t, _), _)| !of_token || *t == token)
                    .min_by_key(|(_, kept)| kept.at)
                    .map(|(key, _)| key.clone())
            };
            let full = if self.lists.keys().filter(|(t, _)| *t == token).count() >= LISTS_A_TOKEN {
                oldest(&self.lists, true)
            } else if self.lists.len() >= LISTS_AT_MOST {
                oldest(&self.lists, false)
            } else {
                None
            };
            if let Some(full) = full {
                self.lists.remove(&full);
            }
        }
        self.lists.insert(key, Kept { at: now, listed_for, candidates, works });
    }
}

impl Jellyfin {
    fn lists(&self) -> std::sync::MutexGuard<'_, Lists> {
        let mut lists = self.inner.recorded_lists.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        lists.forget_if_ended();
        lists
    }
}

/// What a list of finished recordings is asked for, as [`Lists`] keeps it.
fn list_asked(q: &Q) -> String {
    let flags = ["IsMovie", "IsSeries", "IsKids", "IsNews", "IsSports"].map(|name| q.flag(name));
    let id = |name: &str| q.get(name).and_then(parse);
    format!("{:?}|{:?}|{flags:?}", id("ChannelId"), id("SeriesTimerId"))
}

/// The works of the finished recordings the caller sees and the
/// libraries list, as asked, the latest first, each once, as listed; and
/// those it could have listed, before what the caller's profile sees.
async fn finished_works(
    jellyfin: &Jellyfin,
    caller: &Caller,
    recorder: &Recorder,
    q: &Q,
) -> JfResult<(Vec<crate::items::Listed>, HashSet<Uuid>)> {
    let channel = q.get("ChannelId").and_then(parse);
    let series = q.get("SeriesTimerId").and_then(parse);
    let finished = recorder.recordings.finished(&recorder.asker).await.map_err(failed)?;
    let movies = movie_libraries(jellyfin, finished.iter().map(|f| f.library).collect()).await?;
    let mut seen = HashSet::new();
    let works: Vec<Uuid> = finished
        .iter()
        .filter(|f| channel.is_none_or(|c| f.channel == c) && series.is_none_or(|s| f.rule == Some(s)))
        .filter(|f| of_kind(movies.contains(&f.library), &f.categories, q))
        .map(|f| f.work)
        .filter(|w| seen.insert(*w))
        .collect();
    let visible = jellyfin.inner.catalog.sees_all(&caller.limits.access, &works).await?;
    let shown: Vec<Uuid> = works.iter().copied().filter(|w| visible.contains(w)).collect();
    Ok((crate::items::named(jellyfin, caller, &shown).await?, seen))
}

/// `/LiveTv/Recordings`: finished recordings, the latest first, as their
/// works' items (each work once), which the libraries list and the items'
/// routes play; with `IsInProgress` (or `Status=InProgress`), those
/// recording now, as their programs. Filtered by `ChannelId`,
/// `SeriesTimerId`, `IsMovie`, `IsSeries`, `IsKids`, `IsNews` and
/// `IsSports`, paged by `StartIndex` and `Limit`. What a first page
/// lists is kept a while for the token's next pages, so they build only
/// their own items.
async fn recordings(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Response> {
    q.check_limit()?;
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let start = crate::items::start_index(&q);
    // `Limit=0` gives none and the total.
    let limit = crate::items::page_limit(&q).min(PAGE_AT_MOST);
    let Some(recorder) = recorder(&jellyfin, &caller) else {
        return Ok(Json(QueryResult::<Item>::new(Vec::new(), 0, start)).into_response());
    };
    let channel = q.get("ChannelId").and_then(parse);
    let series = q.get("SeriesTimerId").and_then(parse);
    let status = q.get("Status");
    let in_progress = q.flag("IsInProgress").or_else(|| status.map(|s| s.eq_ignore_ascii_case("InProgress")));
    if in_progress == Some(true) {
        let now = jellyfin.inner.context.now_ms();
        let views = recorder.recordings.schedule_of(&recorder.asker, now, now + 1).await.map_err(failed)?;
        let views: Vec<&RecordingView> = views
            .iter()
            .filter(|v| v.state == RecordingState::Recording)
            .filter(|v| channel.is_none_or(|c| v.channel == c) && series.is_none_or(|s| v.rule == Some(s)))
            .collect();
        let movies = movie_libraries(&jellyfin, views.iter().map(|v| v.library).collect()).await?;
        let ids: Vec<Uuid> = views.iter().map(|v| v.id).collect();
        let categories = recorder.recordings.categories(&recorder.asker, &ids).await.map_err(failed)?;
        let rules = rules_of(&recorder).await?;
        let all: Vec<LiveItem> = views
            .into_iter()
            .filter(|v| {
                let of = categories.get(&v.id).map_or(&[][..], Vec::as_slice);
                of_kind(movies.contains(&v.library), of, &q)
            })
            .map(|v| {
                let kind = v.rule.and_then(|r| rules.get(&r)).map(|r| r.kind);
                recording_program(&jellyfin, v, kind, movies.contains(&v.library))
            })
            .collect();
        let total = all.len();
        // A 0 gives all of these, as in Jellyfin, which reads no `Limit` here.
        let limit = if limit == 0 { PAGE_AT_MOST } else { limit };
        let page: Vec<LiveItem> = all.into_iter().skip(start).take(limit).collect();
        return Ok(Json(QueryResult::new(page, total, start)).into_response());
    }
    // Those the caller sees and the libraries list, counted before the
    // page is built: listed again for a first page, else as kept.
    // The generation is read first: a change while listing leaves the
    // list kept out of date.
    let (token, asked, now) = (caller.token.id, list_asked(&q), jellyfin.inner.context.now_ms());
    let listed_for = ListedFor {
        generation: recorder.recordings.generation(&recorder.asker),
        admin: recorder.asker.admin,
        access: caller.limits.access.clone(),
    };
    let changed = |all| recorder.recordings.works_changed_after(all);
    // And sign-ins ended as it's read: a profile deleted meanwhile leaves
    // nothing kept.
    let (kept, listing) = {
        let lists = jellyfin.lists();
        let kept = if start == 0 { None } else { lists.get((token, &asked), now, &listed_for, changed) };
        (kept, lists.listing())
    };
    let kept = match kept {
        Some(works) => {
            let page: Vec<Uuid> = works.iter().skip(start).take(limit).copied().collect();
            let named = crate::items::named(&jellyfin, &caller, &page).await?;
            // A work gone (merged into another) puts it out of date.
            (named.len() == page.len()).then_some((works.len(), named))
        }
        None => None,
    };
    let (total, listed) = match kept {
        Some(kept) => kept,
        None => {
            let (listed, candidates) = finished_works(&jellyfin, &caller, &recorder, &q).await?;
            let works = Arc::new(listed.iter().map(|l| l.id).collect::<Vec<Uuid>>());
            jellyfin.lists().put_unless_ended(&listing, token, asked, (now, listed_for), (candidates, works));
            (listed.len(), listed.into_iter().skip(start).take(limit).collect())
        }
    };
    let items = crate::items::build(&jellyfin, &caller, listed, crate::items::Fields::default()).await?;
    Ok(Json(QueryResult::new(items, total, start)).into_response())
}

/// The finished recordings `id` names: the work `id`'s by `by_work`, or
/// the recording `id` that `recorder`'s asker sees, with its view.
async fn recorded_by_id(
    recorder: &Recorder,
    by_work: &Asker,
    id: Uuid,
) -> JfResult<(Vec<Uuid>, Option<RecordingView>)> {
    let of_work = recorder.recordings.recordings_of_work(by_work, id).await.map_err(failed)?;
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
) -> JfResult<Response> {
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let recorder = recorder(&jellyfin, &caller).ok_or(JfError::NotFound)?;
    let id = parse(&id).ok_or(JfError::NotFound)?;
    let (recorded, view) = recorded_by_id(&recorder, &recorder.asker, id).await?;
    let work = match &view {
        Some(view) if view.state == RecordingState::Recording => {
            let kind = match view.rule {
                Some(rule) => rules_of(&recorder).await?.get(&rule).map(|r| r.kind),
                None => None,
            };
            let movie = !movie_libraries(&jellyfin, vec![view.library]).await?.is_empty();
            return Ok(Json(recording_program(&jellyfin, view, kind, movie)).into_response());
        }
        Some(view) if !recorded.is_empty() => view.work,
        None if !recorded.is_empty() => Some(id),
        _ => None,
    };
    let work = work.ok_or(JfError::NotFound)?;
    let listed = crate::items::named(&jellyfin, &caller, &[work]).await?;
    let item = crate::items::build(&jellyfin, &caller, listed, crate::items::Fields::all()).await?.into_iter().next();
    Ok(Json(item.ok_or(JfError::NotFound)?).into_response())
}

/// Deletes the finished recordings `id` names: the work `id`'s by the
/// caller's own profile, or the recording `id` the caller sees (an
/// administrator, anyone's). Their copies and files go, and their rules
/// don't record them again. Whether there were any.
pub(crate) async fn delete_recorded(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<bool> {
    let recorder = recorder(jellyfin, caller).ok_or(JfError::Forbidden)?;
    let own = Asker { profile: recorder.asker.profile, admin: false };
    let (recorded, _) = recorded_by_id(&recorder, &own, id).await?;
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

/// Those of `works` the caller may delete here, for their items'
/// `CanDelete`: its own profile's finished recordings.
pub(crate) async fn deletable(jellyfin: &Jellyfin, caller: &Caller, works: &[Uuid]) -> JfResult<HashSet<Uuid>> {
    let Some(recorder) = recorder(jellyfin, caller) else { return Ok(HashSet::new()) };
    let own = Asker { profile: recorder.asker.profile, admin: false };
    recorder.recordings.recorded_works(&own, works).await.map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed_for(seen: u64) -> ListedFor {
        ListedFor { generation: Generation { seen, all: 10 }, admin: false, access: catalog::Access::everything() }
    }

    #[test]
    fn a_list_is_kept_a_minute_for_its_token_until_what_it_lists_changes() {
        let mut lists = Lists::new(tokio::sync::watch::channel(()).1);
        let (sam, kim) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let (shown, hidden) = (Uuid::from_u128(9), Uuid::from_u128(8));
        let works = Arc::new(vec![shown]);
        let kept = || (HashSet::from([shown, hidden]), works.clone());
        let none = |_| Some(Vec::new());
        lists.put(sam, "all".into(), (0, listed_for(3)), kept());
        assert_eq!(lists.get((sam, "all"), LIST_KEPT_FOR - 1, &listed_for(3), none), Some(works.clone()));
        assert_eq!(lists.get((sam, "all"), LIST_KEPT_FOR, &listed_for(3), none), None, "too old");
        assert_eq!(lists.get((sam, "all"), 0, &listed_for(4), none), None, "one of Sam's changed since");
        assert_eq!(lists.get((sam, "movies"), 0, &listed_for(3), none), None, "asked for otherwise");
        assert_eq!(lists.get((kim, "all"), 0, &listed_for(3), none), None, "another token's");
        let admin = ListedFor { admin: true, ..listed_for(3) };
        assert_eq!(lists.get((sam, "all"), 0, &admin, none), None, "made an administrator since");
        let access = catalog::Access::new(Some(vec![Uuid::from_u128(5)]), Vec::new());
        let fewer = ListedFor { access, ..listed_for(3) };
        assert_eq!(lists.get((sam, "all"), 0, &fewer, none), None, "its libraries changed since");
        // Another profile's recordings: only those of its works count,
        // hidden ones too, from the generation it was listed at.
        let other = |all| {
            assert_eq!(all, 10);
            Some(vec![Uuid::from_u128(7)])
        };
        assert!(lists.get((sam, "all"), 0, &listed_for(3), other).is_some(), "another work's");
        let of_hidden = |_| Some(vec![hidden]);
        assert_eq!(lists.get((sam, "all"), 0, &listed_for(3), of_hidden), None, "a work it holds, hidden");
        assert_eq!(lists.get((sam, "all"), 0, &listed_for(3), |_| None), None, "too long ago to tell");
        // A token keeps a few, the oldest going first.
        for n in 0..=LISTS_A_TOKEN {
            lists.put(sam, n.to_string(), (i64::try_from(n).unwrap(), listed_for(3)), kept());
        }
        assert_eq!(lists.lists.keys().filter(|(t, _)| *t == sam).count(), LISTS_A_TOKEN);
        assert_eq!(lists.get((sam, "0"), 10, &listed_for(3), none), None);
        assert!(lists.get((sam, &LISTS_A_TOKEN.to_string()), 10, &listed_for(3), none).is_some());
        // Everyone's are bounded too.
        for n in 0..LISTS_AT_MOST * 2 {
            lists.put(Uuid::from_u128(100 + n as u128), "all".into(), (20, listed_for(3)), kept());
        }
        assert!(lists.lists.len() <= LISTS_AT_MOST);
    }

    #[test]
    fn a_list_listed_while_sign_ins_ended_isnt_kept() {
        let (signed_out, ended) = tokio::sync::watch::channel(());
        let mut lists = Lists::new(ended);
        let sam = Uuid::from_u128(1);
        let works = Arc::new(vec![Uuid::from_u128(9)]);
        let kept = || (HashSet::from([Uuid::from_u128(9)]), works.clone());
        let none = |_| Some(Vec::new());
        // Listed with no sign-out meanwhile: kept.
        lists.forget_if_ended();
        let listing = lists.listing();
        lists.forget_if_ended();
        lists.put_unless_ended(&listing, sam, "all".into(), (0, listed_for(3)), kept());
        assert!(lists.get((sam, "all"), 0, &listed_for(3), none).is_some());
        // A sign-out (a profile deleted) while the next is listed: the
        // lists go as the lock is taken to keep it, and it isn't kept.
        lists.forget_if_ended();
        let listing = lists.listing();
        signed_out.send_replace(());
        lists.forget_if_ended();
        assert!(lists.lists.is_empty(), "every list went");
        lists.put_unless_ended(&listing, sam, "all".into(), (0, listed_for(3)), kept());
        assert_eq!(lists.get((sam, "all"), 0, &listed_for(3), none), None);
        // Listed after the sign-out: kept again.
        let listing = lists.listing();
        lists.forget_if_ended();
        lists.put_unless_ended(&listing, sam, "all".into(), (0, listed_for(3)), kept());
        assert!(lists.get((sam, "all"), 0, &listed_for(3), none).is_some());
    }

    #[test]
    fn recordings_are_found_by_the_guides_categories() {
        let q = |pairs: &[(&str, &str)]| Q::from_pairs(pairs);
        let drama = ["Drama".to_owned()];
        let kids = ["Children".to_owned(), "Animation".to_owned()];
        assert!(of_kind(false, &kids, &q(&[("IsKids", "true")])));
        assert!(!of_kind(false, &drama, &q(&[("IsKids", "true")])));
        assert!(of_kind(false, &drama, &q(&[("IsKids", "false")])));
        assert!(!of_kind(false, &kids, &q(&[("IsKids", "false")])));
        assert!(!of_kind(false, &kids, &q(&[("IsKids", "true"), ("IsMovie", "true")])));
        assert!(of_kind(false, &[], &q(&[])));
        assert!(!of_kind(false, &[], &q(&[("IsNews", "true")])), "none kept: not news");
    }
}
