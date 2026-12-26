//! Live TV's recordings ([live.md](../../../specs/live.md#recordings)):
//! recording rules, the schedule with its conflicts, and the recordings
//! made. A member sees and changes only its own profile's, and another's
//! only as "another recording" in a conflict; administrators see and
//! change everyone's. Each route asks that the profile watches Live TV and
//! records (its limits' `live_tv.record`, accounts.md#live-tv), unless
//! it's an administrator's.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use live::recordings::{Asker, NewRule, RecordingChange, RecordingView, Recordings, Rule, RuleChange};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::events::{Audience, Event, EventType, Hub};
use crate::live_tv::{failed, unavailable};
use crate::paging;
use crate::{AppState, profile_limits};

/// The longest window of the schedule asked for at once: 15 days.
const WINDOW_AT_MOST: i64 = 15 * 86_400_000;

/// Recordings, who asks, and what their limits let them see.
async fn recording(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Recordings, Asker, limits::Effective), Box<Response>> {
    let viewer = state.auth.viewer(headers).await.ok_or_else(|| Box::new(ApiError::unauthorized().into_response()))?;
    let effective = profile_limits::effective(state, &viewer).await?;
    if !viewer.admin && !(effective.live.watch && effective.live.record) {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "liveTv.notRecording").into_response()));
    }
    let recordings = state.recordings.get().cloned().ok_or_else(|| Box::new(unavailable()))?;
    Ok((recordings, Asker { profile: viewer.profile, admin: viewer.admin }, effective))
}

fn not_a_body() -> Response {
    ApiError::new(ErrorCode::BadRequest, "liveTv.notABody").into_response()
}

fn answer<T: Serialize>(result: Result<T, live::LiveError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(err) => failed(err),
    }
}

fn done(result: Result<(), live::LiveError>) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct RuleList {
    items: Vec<Rule>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct RecordingList {
    items: Vec<RecordingView>,
}

/// A page of the recordings that have ended.
#[derive(Serialize, ToSchema)]
pub(crate) struct RecordingPage {
    /// The latest first.
    items: Vec<RecordingView>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every one the profile sees.
    total: i64,
}

/// A page of the recordings that have ended.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RecordingsQuery {
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`: the page after it.
    after: Option<String>,
}

/// The recording rules the profile sees: its own, or everyone's for an
/// administrator.
#[utoipa::path(
    get, path = "/live/rules", operation_id = "list_recording_rules", tag = "live",
    responses(
        (status = 200, description = "The rules", body = RuleList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list_rules(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    answer(recordings.rules(&asker).await.map(|items| RuleList { items }))
}

/// Makes a recording rule from an airing in the guide, for the profile,
/// into one of the libraries it sees; the schedule is worked out again.
#[utoipa::path(
    post, path = "/live/rules", operation_id = "add_recording_rule", tag = "live",
    request_body = NewRule,
    responses(
        (status = 201, description = "Made", body = Rule),
        (status = 400, description = "The body isn't a rule", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such airing on a channel the profile sees", body = ApiError),
        (status = 422, description = "A field can't be used: a library it doesn't see, or of the wrong kind", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<NewRule>, JsonRejection>,
) -> Response {
    let (recordings, asker, effective) = take!(recording(&state, &headers).await);
    let Ok(Json(new)) = request else { return not_a_body() };
    if !effective.access.sees_library(new.library) {
        return ApiError::invalid("library", "liveTv.invalid.library").into_response();
    }
    let seeing = live::Seeing { profile: asker.profile, groups: effective.live.groups.clone() };
    match recordings.live().sees_channel(&seeing, new.channel).await {
        Ok(true) => {}
        Ok(false) => return ApiError::not_found().into_response(),
        Err(err) => return failed(err),
    }
    match recordings.add_rule(&asker, new).await {
        Ok(rule) => (StatusCode::CREATED, Json(rule)).into_response(),
        Err(err) => failed(err),
    }
}

/// A rule the profile sees.
#[utoipa::path(
    get, path = "/live/rules/{id}", operation_id = "get_recording_rule", tag = "live",
    params(("id" = Uuid, Path, description = "The rule's id")),
    responses(
        (status = 200, description = "The rule", body = Rule),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such rule the profile sees", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    answer(recordings.rule(&asker, id).await)
}

/// Changes a rule the profile sees: its library, channel, padding,
/// keeping or priority. The schedule is worked out again.
#[utoipa::path(
    patch, path = "/live/rules/{id}", operation_id = "change_recording_rule", tag = "live",
    params(("id" = Uuid, Path, description = "The rule's id")),
    request_body = RuleChange,
    responses(
        (status = 200, description = "Changed", body = Rule),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such rule the profile sees", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<RuleChange>, JsonRejection>,
) -> Response {
    let (recordings, asker, effective) = take!(recording(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(change)) = request else { return not_a_body() };
    if let Some(library) = change.library
        && !effective.access.sees_library(library)
    {
        return ApiError::invalid("library", "liveTv.invalid.library").into_response();
    }
    answer(recordings.change_rule(&asker, id, change).await)
}

/// Removes a rule the profile sees: what it scheduled goes; what it
/// recorded, and what records now, stays.
#[utoipa::path(
    delete, path = "/live/rules/{id}", operation_id = "remove_recording_rule", tag = "live",
    params(("id" = Uuid, Path, description = "The rule's id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such rule the profile sees", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    done(recordings.remove_rule(&asker, id).await)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Window {
    /// From, in ms since 1970; now when left out.
    from: Option<i64>,
    /// To, in ms since 1970, at most 15 days after `from`; 15 days on
    /// when left out.
    to: Option<i64>,
}

/// The schedule the profile sees: what will record, what records now,
/// and what's in conflict with what, worked out as soon as the guide
/// shows it.
#[utoipa::path(
    get, path = "/live/schedule", operation_id = "recording_schedule", tag = "live",
    params(Window),
    responses(
        (status = 200, description = "The schedule, by start", body = RecordingList),
        (status = 400, description = "The window can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 422, description = "The window is backwards or too long", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn schedule(
    State(state): State<AppState>,
    headers: HeaderMap,
    window: Result<Query<Window>, QueryRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Query(window)) = window else {
        return ApiError::new(ErrorCode::BadRequest, "liveTv.notABody").into_response();
    };
    let now = state.context.now_ms();
    let from = window.from.unwrap_or(now);
    let to = window.to.unwrap_or(from.saturating_add(WINDOW_AT_MOST));
    if to.checked_sub(from).is_none_or(|long| long <= 0 || long > WINDOW_AT_MOST) {
        return ApiError::invalid("to", "liveTv.invalid.scheduleWindow").into_response();
    }
    answer(recordings.schedule_of(&asker, from, to).await.map(|items| RecordingList { items }))
}

/// The recordings the profile sees that have ended (recorded, missed and
/// failed), the latest first, a page at a time.
#[utoipa::path(
    get, path = "/live/recordings", operation_id = "list_recordings", tag = "live",
    params(RecordingsQuery),
    responses(
        (status = 200, description = "A page of the recordings", body = RecordingPage),
        (status = 400, description = "`limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list_recordings(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<RecordingsQuery>, QueryRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = take!(paging::limit(query.limit));
    // Where the page before ended: its last recording's start, and its id.
    let after = take!(paging::after::<i64>(query.after.as_deref())).map(|(id, at)| (at, id));
    answer(recordings.recordings_after(&asker, after, i64::from(limit)).await.map(|page| RecordingPage {
        items: page.items,
        next: page.next.map(|(at, id)| paging::write_keys(id, &at)),
        total: page.total,
    }))
}

/// A recording the profile sees.
#[utoipa::path(
    get, path = "/live/recordings/{id}", operation_id = "get_recording", tag = "live",
    params(("id" = Uuid, Path, description = "The recording's id")),
    responses(
        (status = 200, description = "The recording", body = RecordingView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such recording the profile sees", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get_recording(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    answer(recordings.recording_detail(&asker, id).await)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Removal {
    /// Deletes the recording though it has ended: with its file and its
    /// copy, if it was recorded. Left out, one that has ended is refused, so
    /// stopping one never deletes it finished.
    ended: Option<bool>,
}

/// Stops, skips or deletes a recording the profile sees: one scheduled
/// comes off the schedule, and one under way stops and what it wrote goes.
/// Its rule doesn't record the program again: one for one program or movie
/// goes too, all in one change. One that has ended is deleted only with
/// `ended`, which leaves its rule.
#[utoipa::path(
    delete, path = "/live/recordings/{id}", operation_id = "remove_recording", tag = "live",
    params(("id" = Uuid, Path, description = "The recording's id"), Removal),
    responses(
        (status = 200, description = "Stopped, skipped or deleted", body = StoppedRecording),
        (status = 400, description = "`ended` can't be read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such recording the profile sees", body = ApiError),
        (status = 422, description = "It has ended (`details.reason`: `recording_ended`), and `ended` wasn't asked: it stays", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove_recording(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<Removal>, QueryRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(removal)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    let rule = if removal.ended == Some(true) {
        recordings.remove_recording(&asker, id).await.map(|()| None)
    } else {
        recordings.stop_recording(&asker, id).await
    };
    answer(rule.map(|rule| StoppedRecording { rule }))
}

/// What stopping a recording answers.
#[derive(Serialize, ToSchema)]
pub(crate) struct StoppedRecording {
    /// The rule that went with it, to be made again with `add_recording_rule`; null where none
    /// did.
    rule: Option<Rule>,
}

/// What putting a recording back answers.
#[derive(Serialize, ToSchema)]
pub(crate) struct RestoredRecording {
    /// The recording the schedule has for the program now; null when it
    /// didn't put one back (the guide no longer has it, the library does,
    /// or an earlier recording of it was kept), or the schedule waits to be
    /// worked out: `schedule_changed` says when it's back.
    recording: Option<RecordingView>,
}

/// Puts back a recording the profile skipped or stopped, while its program
/// is still to end: its rule may record the program again, and the
/// schedule is worked out again. A stopped one records what's left.
#[utoipa::path(
    post, path = "/live/recordings/{id}/restore", operation_id = "restore_recording", tag = "live",
    params(("id" = Uuid, Path, description = "The skipped or stopped recording's id")),
    responses(
        (status = 200, description = "Put back", body = RestoredRecording),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "The profile doesn't record", body = ApiError),
        (status = 404, description = "There's no such recording the profile sees", body = ApiError),
        (status = 422, description = "It wasn't skipped or stopped, or its program has ended; or its stop is still finishing (`details.reason`: `still_stopping`), which a moment later it may not be", body = ApiError),
        (status = 503, description = "The server has no Live TV", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn restore_recording(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (recordings, asker, _) = take!(recording(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match recordings.restore_recording(&asker, id).await {
        Ok(recording) => Json(RestoredRecording { recording }).into_response(),
        Err(err) => failed(err),
    }
}

/// Tells recordings' and schedules' changes to the event stream, each to
/// its profile and the administrators, and a library's new folder and the
/// titles they came to or left to those who see the library, until
/// `changes` ends.
pub(crate) async fn send_changes(mut changes: tokio::sync::broadcast::Receiver<RecordingChange>, hub: Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let change = match changes.recv().await {
            Ok(change) => change,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        match change {
            RecordingChange::Changed { recording, profile, state } => {
                let mut data = serde_json::Map::new();
                data.insert("recording".into(), recording.to_string().into());
                data.insert("state".into(), state.as_str().into());
                hub.publish(Event::new(EventType::RecordingChanged, Audience::Recording(profile), data));
            }
            RecordingChange::Folder { library } => {
                hub.publish(Event::library_files_changed(library));
            }
            RecordingChange::Copies { libraries } => {
                if let Some(event) = Event::works_changed(&libraries, false) {
                    hub.publish(event);
                }
            }
            RecordingChange::Schedule { profiles } => {
                for profile in profiles {
                    hub.publish(Event::new(
                        EventType::ScheduleChanged,
                        Audience::Recording(profile),
                        serde_json::Map::new(),
                    ));
                }
            }
        }
    }
}
