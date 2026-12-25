//! Settings → Libraries → Background work (scanning.md#background-work,
//! DESIGN.md#background-work): each kind's files done of those it applies
//! to, what it's doing or why it waits, the space it takes, the libraries
//! it's off for and the files that failed, with quiet hours, Make them
//! now, Try again, and removing what was made for a library with the kind
//! off. For confirmed administrators.
//!
//! Seek previews are the one kind built; markers, chapter pictures and
//! subtitle extraction add theirs as they are.

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::CatalogError;
use context::time::rfc3339;
use jobs::{Class, Retried, Why};
use playback::previews::PREVIEWS;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching, publish};
use crate::needs_match::path_in;
use crate::task_runs::NotTriedReason;

/// Failed files listed at most.
const FAILED_AT_MOST: u32 = 200;
/// How far back the pace is measured: a week of quiet hours.
const PACE_OVER_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// A kind of background work, as routes name it.
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackgroundKindName {
    /// Seek previews: sprite sheets for the seek bar.
    Previews,
}

impl BackgroundKindName {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "previews" => Some(Self::Previews),
            _ => None,
        }
    }
}

/// Background work as Settings shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundAnswer {
    quiet_hours: QuietHoursView,
    /// Each kind built, in the order they were.
    kinds: Vec<BackgroundKind>,
}

/// When work that can wait runs.
#[derive(Serialize, ToSchema)]
pub(crate) struct QuietHoursView {
    /// Learned from when things play (the four quietest hours in a row),
    /// rather than set.
    learned: bool,
    /// From this hour until `to` (not included), on the server's clock,
    /// 0 to 23: as set, or as learned now.
    from: u8,
    to: u8,
    /// The server's time zone, by its name.
    zone: String,
    /// It's quiet hours now.
    now: bool,
}

/// A kind of background work: how far it's got and what it's doing.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundKind {
    kind: BackgroundKindName,
    /// The files it applies to: videos in the libraries that have it on,
    /// but those that get none whatever the switch (`.strm` copies, copies
    /// in several files, and those not in a folder on this server).
    files: u64,
    /// Of them, those it's done for.
    done: u64,
    /// Those still to do.
    to_go: u64,
    /// Those it couldn't do: listed at `/libraries/background/{kind}/failed`.
    failed: u64,
    /// The bytes what it made takes on disk, measured.
    bytes: i64,
    /// Done in the last week, for the pace.
    done_last_week: u64,
    /// How many nights' quiet hours what's left should take at the last
    /// week's pace; null when nothing is left or there's no pace yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    nights_left: Option<u64>,
    /// The libraries that can have it but have it off, in the shared order.
    off_for: Vec<BackgroundLibrary>,
    /// What it's doing now.
    state: BackgroundState,
    /// The files being done now, while `making`.
    making: Vec<BackgroundMaking>,
    /// The files being tried again (Try again), in the order asked, until
    /// each is made or fails again; those made leave `failed`'s count, and
    /// those that fail again come back to it.
    retrying: Vec<BackgroundRetrying>,
    /// Why it waits, while `waiting`.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting: Option<BackgroundWaiting>,
    /// Who paused it in Activity → Tasks, and when, while `paused`.
    #[serde(skip_serializing_if = "Option::is_none")]
    paused: Option<BackgroundPaused>,
    /// An administrator asked for it now (Make them now): until it's done,
    /// it's asked back to quiet hours, or a restart.
    asked_now: bool,
    /// Make them now is offered: there's work left, it isn't asked for or
    /// paused, and it isn't waiting on playback or the processors, which
    /// it would wait for just the same.
    can_make_now: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundLibrary {
    id: Uuid,
    name: String,
}

/// What a kind is doing.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackgroundState {
    /// Nothing done yet, and work to do: it starts in quiet hours.
    NeverRun,
    /// Doing it now (`making`).
    Making,
    /// Work to do, and waiting (`waiting` says why).
    Waiting,
    /// Paused in Activity → Tasks (`paused`).
    Paused,
    /// Every file it applies to is done (but those that `failed`).
    Done,
    /// Off in every library that could have it.
    Off,
}

/// Why a kind waits.
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackgroundWaiting {
    /// Something plays, or did within the last minute.
    Playback,
    /// Quiet hours haven't come.
    QuietHours,
    /// The processors or the transcoder's slots are busy.
    Busy,
    /// The transcoder isn't running, or makes none of this kind.
    Transcoder,
    /// Its next look is due shortly.
    Queued,
}

/// A file being done now.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundMaking {
    file: Uuid,
    /// What it's of: its work's title and year, or its show's and its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// Why now: `opened` (someone opened it, so it goes first, whatever the
    /// hour), `asked` (Make them now), or `quiet_hours`.
    why: BackgroundMakingWhy,
    /// Since when (RFC 3339).
    since: String,
    /// How far the transcoder has read the file, 0 to 100: only this
    /// file's, starting again for the next; absent until it says, and from
    /// transcoders that don't.
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<u8>,
}

/// A file being tried again.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundRetrying {
    file: Uuid,
    /// What it's of, as `making` says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// It's being made now (else it's in line).
    making: bool,
    /// How far, 0 to 100, while it's being made and the transcoder says.
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<u8>,
}

#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackgroundMakingWhy {
    Opened,
    Asked,
    QuietHours,
}

/// Who paused a kind, and when.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundPaused {
    /// When (RFC 3339).
    since: String,
    /// The profile's name; null when not known.
    by: Option<String>,
}

/// The server's quiet hours: learned, or from and to.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuietHoursRequest {
    /// Learn them from when things play; `from` and `to` are then left out.
    #[serde(default)]
    learned: bool,
    /// From this hour (0 to 23), on the server's clock.
    from: Option<u8>,
    /// Until this hour (0 to 23, not included), not `from`.
    to: Option<u8>,
}

/// The files a kind couldn't be done for, and those tried again since.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundFailedList {
    /// The latest first failure first, at most 200.
    items: Vec<BackgroundFailedFile>,
    /// How many in all.
    total: u64,
}

/// A file a kind couldn't be done for.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundFailedFile {
    file: Uuid,
    library: BackgroundLibrary,
    /// The file's path in its location, and the location's folder.
    root: String,
    path: String,
    /// Why, for the client to say plainly: `unreadable` (its video couldn't
    /// be read: damaged, most likely), `refused` (the transcoder wouldn't:
    /// it found no video, or no length), `answer_unreadable` (the
    /// transcoder's answer couldn't be read).
    reason: String,
    /// The transcoder's own words.
    said: String,
    /// When (RFC 3339): when it first failed, if it was tried again since.
    failed: String,
    /// Try again, since: absent if it wasn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    retry: Option<BackgroundRetry>,
}

/// Try again on a file that failed, and what came of it.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundRetry {
    /// `waiting` (in line: it goes ahead of the backlog), `making` (with
    /// `progress`), `made` (at `ended`), or `failed` again (at `ended`;
    /// `reason` and `said` are the new failure's).
    state: BackgroundRetryState,
    /// How far, 0 to 100, while `making` and the transcoder says.
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<u8>,
    /// When it was made or failed again (RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    ended: Option<String>,
    /// For `failed`: for the reason it first did.
    same_way: bool,
}

#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackgroundRetryState {
    Waiting,
    Making,
    Made,
    Failed,
}

/// What removing a library's made work freed.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundRemoved {
    /// Bytes freed.
    bytes: i64,
}

fn no_previews() -> Response {
    ApiError::new(ErrorCode::Unavailable, "libraries.noBackgroundWork").into_response()
}

fn internal(err: &dyn std::fmt::Display) -> Response {
    internal_error!("libraries.unreadable", "background work can't be read or written: {err}")
}

/// Background work: quiet hours, and each kind's numbers and state.
#[utoipa::path(
    get,
    path = "/libraries/background",
    operation_id = "get_background_work",
    tag = "libraries",
    responses(
        (status = 200, description = "Background work", body = BackgroundAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin_watching(&state, &headers).await {
        return *response;
    }
    let Some(made) = state.previews.get() else { return no_previews() };
    let now = state.context.now_ms();
    let zone = state.context.zone();
    let set = match made.quiet_hours().await {
        Ok(set) => set,
        Err(err) => return internal(&err),
    };
    let (quiet_now, (from, to)) = match made.in_quiet_hours(now, &zone).await {
        Ok(found) => found,
        Err(err) => return internal(&err),
    };
    let quiet_hours = QuietHoursView { learned: set.is_none(), from, to, zone: zone.name().to_owned(), now: quiet_now };
    // Who paused a kind is said by name, as Tasks says it, when the
    // caller signed in with a session (as the web does).
    let names: HashMap<Uuid, String> = match crate::auth::session(&state, &headers).await {
        Ok(viewer) => match state.accounts.profile_names(&viewer).await {
            Ok(names) => names.into_iter().collect(),
            Err(err) => return internal(&err),
        },
        Err(_) => HashMap::new(),
    };
    match previews_view(&state, made, now, &names).await {
        Ok(kind) => Json(BackgroundAnswer { quiet_hours, kinds: vec![kind] }).into_response(),
        Err(err) => internal(&err),
    }
}

async fn previews_view(
    state: &AppState,
    made: &playback::Previews,
    now: i64,
    names: &HashMap<Uuid, String>,
) -> Result<BackgroundKind, CatalogError> {
    let version = made.version();
    // Copies that can't have them (not in a folder the transcoder reads)
    // aren't counted: their own rows say why.
    let without = made.without_previews().await?;
    let counts = state.catalog.preview_counts(version.unwrap_or(0), &without).await?;
    let done_last_week = state.catalog.previews_made_since(now.saturating_sub(PACE_OVER_MS)).await?;
    let off_for: Vec<BackgroundLibrary> = state
        .catalog
        .libraries_without_previews()
        .await?
        .into_iter()
        .map(|l| BackgroundLibrary { id: l.id, name: l.name })
        .collect();
    let libraries = state.catalog.libraries_for_previews().await?;
    let mut making = Vec::new();
    for m in made.making() {
        let title = state.catalog.title_of_file(m.file).await?;
        let why = if m.opened {
            BackgroundMakingWhy::Opened
        } else if made.asked_now() {
            BackgroundMakingWhy::Asked
        } else {
            BackgroundMakingWhy::QuietHours
        };
        making.push(BackgroundMaking { file: m.file, title, why, since: rfc3339(m.since), progress: m.progress });
    }
    // Their titles in one read: Try them again may have asked for many.
    let tried = made.retrying().await?;
    let ids: Vec<Uuid> = tried.iter().map(|(file, _)| *file).collect();
    let mut named = state.catalog.files_named(&ids).await?;
    let retrying: Vec<BackgroundRetrying> = tried
        .into_iter()
        .map(|(file, m)| BackgroundRetrying {
            file,
            title: named.remove(&file).and_then(|n| n.title),
            making: m.is_some(),
            progress: m.and_then(|m| m.progress),
        })
        .collect();
    let paused_kinds = state.jobs.paused_kinds().await.map_err(CatalogError::Write)?;
    let paused = paused_kinds
        .into_iter()
        .find(|p| p.kind == PREVIEWS)
        .map(|p| BackgroundPaused { since: rfc3339(p.since), by: p.by.and_then(|id| names.get(&id).cloned()) });
    let overview = state.jobs.overview(0).await.map_err(CatalogError::Write)?;
    let (playing, quiet) = state.jobs.gates();
    let idle_why = overview.waiting.iter().find(|k| k.kind == PREVIEWS && k.class == Class::Idle).map(|k| &k.why);
    let asked_now = made.asked_now() && counts.to_go > 0;
    let left = counts.to_go > 0;
    let state_now = if libraries > 0 && off_for.len() as u64 >= libraries {
        BackgroundState::Off
    // Tries again still to end wait while it's paused too: it says so.
    } else if paused.is_some() && (left || !retrying.is_empty()) {
        BackgroundState::Paused
    } else if !making.is_empty() {
        BackgroundState::Making
    } else if !left {
        BackgroundState::Done
    } else if counts.made == 0 && counts.failed == 0 && !asked_now {
        BackgroundState::NeverRun
    } else {
        BackgroundState::Waiting
    };
    let waiting = match state_now {
        BackgroundState::Waiting | BackgroundState::NeverRun => Some(if version.is_none() {
            BackgroundWaiting::Transcoder
        } else if playing {
            BackgroundWaiting::Playback
        } else if matches!(idle_why, Some(Why::Turn(_))) {
            BackgroundWaiting::Busy
        } else if !quiet && !asked_now {
            BackgroundWaiting::QuietHours
        } else {
            BackgroundWaiting::Queued
        }),
        _ => None,
    };
    let can_make_now = left
        && !asked_now
        && paused.is_none()
        && state_now != BackgroundState::Off
        && !matches!(
            waiting,
            Some(BackgroundWaiting::Playback | BackgroundWaiting::Busy | BackgroundWaiting::Transcoder)
        );
    // At the last week's pace, a night a day.
    let per_night = done_last_week / 7;
    let nights_left = (left && per_night > 0).then(|| counts.to_go.div_ceil(per_night));
    Ok(BackgroundKind {
        kind: BackgroundKindName::Previews,
        files: counts.files,
        done: counts.made.min(counts.files),
        to_go: counts.to_go,
        failed: counts.failed,
        bytes: counts.bytes,
        done_last_week,
        nights_left,
        off_for,
        state: state_now,
        making,
        retrying,
        waiting,
        paused,
        asked_now,
        can_make_now,
    })
}

/// Sets the server's quiet hours: learned from when things play, or from
/// and to on its clock.
#[utoipa::path(
    put,
    path = "/libraries/background/hours",
    operation_id = "set_quiet_hours",
    tag = "libraries",
    request_body = QuietHoursRequest,
    responses(
        (status = 204, description = "Set"),
        (status = 400, description = "The body isn't quiet hours", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "The hours can't be used: `from` and `to` 0 to 23, and not the same", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_hours(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<QuietHoursRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "libraries.notQuietHours").into_response();
    };
    let Some(made) = state.previews.get() else { return no_previews() };
    let hours = match (request.learned, request.from, request.to) {
        (true, None, None) => None,
        (false, Some(from), Some(to)) if from < 24 && to < 24 && from != to => Some((from, to)),
        _ => return ApiError::invalid("hours", "libraries.badQuietHours").into_response(),
    };
    if let Err(err) = made.set_quiet_hours(hours).await {
        return internal(&err);
    }
    // Taken up at once rather than at the next minute's look.
    let now = state.context.now_ms();
    if let Ok((quiet, _)) = made.in_quiet_hours(now, &state.context.zone()).await {
        state.jobs.quiet_hours(quiet);
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Make them now: a kind's backlog, for every library that has it, at once
/// rather than in quiet hours. It still waits while anything plays and for
/// a minute after, and takes one file at a time from each disk; it ends
/// when the backlog does, at `DELETE` (Back to quiet hours), or at a
/// restart.
#[utoipa::path(
    post,
    path = "/libraries/background/{kind}/now",
    operation_id = "make_background_work_now",
    tag = "libraries",
    params(("kind" = BackgroundKindName, Path, description = "The kind")),
    responses(
        (status = 202, description = "Asked for"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such kind", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn make_now(
    State(state): State<AppState>,
    headers: HeaderMap,
    kind: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Some(BackgroundKindName::Previews) = kind.ok().and_then(|Path(k)| BackgroundKindName::parse(&k)) else {
        return ApiError::not_found().into_response();
    };
    let Some(made) = state.previews.get() else { return no_previews() };
    match made.make_now(&state.jobs).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => internal(&err),
    }
}

/// Back to quiet hours: a kind's backlog asked for now waits for them
/// again.
#[utoipa::path(
    delete,
    path = "/libraries/background/{kind}/now",
    operation_id = "back_to_quiet_hours",
    tag = "libraries",
    params(("kind" = BackgroundKindName, Path, description = "The kind")),
    responses(
        (status = 204, description = "Back to quiet hours"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such kind", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn back_to_quiet_hours(
    State(state): State<AppState>,
    headers: HeaderMap,
    kind: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Some(BackgroundKindName::Previews) = kind.ok().and_then(|Path(k)| BackgroundKindName::parse(&k)) else {
        return ApiError::not_found().into_response();
    };
    let Some(made) = state.previews.get() else { return no_previews() };
    match made.back_to_quiet_hours(&state.jobs).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => internal(&err),
    }
}

/// The files a kind couldn't be done for, in the libraries that have it
/// on: each with its reason and the transcoder's own words. They still
/// play; Bosh tries again when a file changes, or at Try again, which each
/// keeps until it ends, and then what came of it for 30 days: being tried,
/// made, or failed again.
#[utoipa::path(
    get,
    path = "/libraries/background/{kind}/failed",
    operation_id = "list_background_failures",
    tag = "libraries",
    params(("kind" = BackgroundKindName, Path, description = "The kind")),
    responses(
        (status = 200, description = "The files", body = BackgroundFailedList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such kind", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn failed(
    State(state): State<AppState>,
    headers: HeaderMap,
    kind: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(response) = admin_watching(&state, &headers).await {
        return *response;
    }
    let Some(BackgroundKindName::Previews) = kind.ok().and_then(|Path(k)| BackgroundKindName::parse(&k)) else {
        return ApiError::not_found().into_response();
    };
    let making: HashMap<Uuid, playback::previews::Making> =
        state.previews.get().map(|made| made.making().into_iter().map(|m| (m.file, m)).collect()).unwrap_or_default();
    match state.catalog.failed_previews(FAILED_AT_MOST).await {
        Ok((items, total)) => Json(BackgroundFailedList {
            items: items
                .into_iter()
                .map(|f| {
                    let retry = f.retry.map(|r| {
                        let now = making.get(&f.file);
                        let state = match (r.ended, r.made, now) {
                            (Some(_), true, _) => BackgroundRetryState::Made,
                            (Some(_), false, _) => BackgroundRetryState::Failed,
                            (None, _, Some(_)) => BackgroundRetryState::Making,
                            (None, _, None) => BackgroundRetryState::Waiting,
                        };
                        BackgroundRetry {
                            state,
                            progress: now.and_then(|m| m.progress).filter(|_| r.ended.is_none()),
                            ended: r.ended.map(rfc3339),
                            same_way: r.same_way,
                        }
                    });
                    BackgroundFailedFile {
                        file: f.file,
                        library: BackgroundLibrary { id: f.library, name: f.library_name },
                        path: path_in(&f.root, &f.path),
                        root: f.root,
                        reason: f.code,
                        said: f.said,
                        failed: rfc3339(f.failed),
                        retry,
                    }
                })
                .collect(),
            total,
        })
        .into_response(),
        Err(err) => internal(&err),
    }
}

/// Try again: a file the kind couldn't be done for is done again at once,
/// ahead of the backlog. Its failure stays listed, being tried, until it's
/// made or fails again, which it then says. One that can't be tried now is
/// refused with why, its failure left as it was.
#[utoipa::path(
    post,
    path = "/libraries/background/{kind}/failed/{file}/retry",
    operation_id = "retry_background_failure",
    tag = "libraries",
    params(
        ("kind" = BackgroundKindName, Path, description = "The kind"),
        ("file" = Uuid, Path, description = "The file, as the failures list it"),
    ),
    responses(
        (status = 202, description = "Trying again"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such kind, or the file isn't among those it couldn't do: it's gone, or was done since", body = ApiError),
        (status = 409, description = "It can't be tried now: `details.reason` is a `NotTriedReason`", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn retry(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(String, Uuid)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((kind, file))) = path else { return ApiError::not_found().into_response() };
    let Some(BackgroundKindName::Previews) = BackgroundKindName::parse(&kind) else {
        return ApiError::not_found().into_response();
    };
    let Some(made) = state.previews.get() else { return no_previews() };
    let retried = match made.try_again(&state.jobs, file).await {
        Ok(retried) => retried,
        Err(err) => return internal(&err),
    };
    let (code, why) = match retried {
        Retried::Queued => return StatusCode::ACCEPTED.into_response(),
        Retried::Settled => (ErrorCode::NotFound, "libraries.retrySettled"),
        Retried::NoTranscoder => (ErrorCode::Conflict, "libraries.retryNoTranscoder"),
        Retried::Offline => (ErrorCode::Conflict, "libraries.retryOffline"),
        Retried::Off => (ErrorCode::Conflict, "libraries.retryOff"),
        Retried::Unread => (ErrorCode::Conflict, "libraries.retryUnread"),
    };
    ApiError::new(code, why).with_details(serde_json::json!({ "reason": NotTriedReason::of(retried) })).into_response()
}

/// Removes what a kind made for a library that has it off, but what
/// another library with it on uses; the media folders aren't touched, and
/// turning it on again makes it again. Asked for once the client has asked
/// the administrator.
#[utoipa::path(
    delete,
    path = "/libraries/{id}/background/{kind}",
    operation_id = "remove_background_work",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The library's id"),
        ("kind" = BackgroundKindName, Path, description = "The kind"),
    ),
    responses(
        (status = 200, description = "BackgroundRemoved: what it freed", body = BackgroundRemoved),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "There's no such library or kind", body = ApiError),
        (status = 409, description = "The kind is on for the library: turn it off first", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((library, kind))) = path else { return ApiError::not_found().into_response() };
    let Some(BackgroundKindName::Previews) = BackgroundKindName::parse(&kind) else {
        return ApiError::not_found().into_response();
    };
    let Some(made) = state.previews.get() else { return no_previews() };
    match state.catalog.library_background(library).await {
        Ok(Some(background)) if background.previews => {
            return ApiError::new(ErrorCode::Conflict, "libraries.backgroundStillOn").into_response();
        }
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    match made.remove_for_library(library).await {
        Ok(bytes) => {
            publish(&state, library);
            Json(BackgroundRemoved { bytes }).into_response()
        }
        Err(err) => internal(&err),
    }
}

/// Each copy's seek previews, as Copies and files shows them.
#[derive(Serialize, ToSchema)]
pub(crate) struct CopyPreviewsList {
    /// The work's copies in libraries that have them, in no order; one that
    /// can't be told (not a video) isn't there.
    items: Vec<CopyPreviewsView>,
}

/// A copy's seek previews.
#[derive(Serialize, ToSchema)]
pub(crate) struct CopyPreviewsView {
    /// The copy, as the work names it.
    copy: Uuid,
    /// Its file, for Try again; the first of several.
    file: Uuid,
    /// `none` (it gets none: `strm`, `several_files`, or not in a folder on
    /// this server), `off` (for `library`), `offline`, `made`, `making`,
    /// `waiting` (in line, a job of its own queued), `later` (for the
    /// backlog, in quiet hours), `no_transcoder`, or `failed`.
    state: CopyPreviewsState,
    /// For `none`: it's a `.strm` copy, or one in several files (else its
    /// location isn't a folder on this server).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    strm: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    several_files: bool,
    /// For `off`: the library that has them off.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<BackgroundLibrary>,
    /// For `made`: its sheets, and their bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    sheets: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
    /// For `making`: how far, 0 to 100, when the transcoder says; and
    /// whether because its title was opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<u8>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    opened: bool,
    /// For `making` and `waiting`: by Try again. For `made` and `failed`:
    /// when Try again made them or they failed again (RFC 3339).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tried_again: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    ended: Option<String>,
    /// For `failed`: why, as the failures list says it, and the
    /// transcoder's words; after Try again, whether the same way.
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    said: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    same_way: bool,
}

#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CopyPreviewsState {
    None,
    Off,
    Offline,
    Made,
    Making,
    Waiting,
    Later,
    NoTranscoder,
    Failed,
}

impl CopyPreviewsView {
    fn new(copy: Uuid, file: Uuid, state: CopyPreviewsState) -> Self {
        Self {
            copy,
            file,
            state,
            strm: false,
            several_files: false,
            library: None,
            sheets: None,
            bytes: None,
            progress: None,
            opened: false,
            tried_again: false,
            ended: None,
            reason: None,
            said: None,
            same_way: false,
        }
    }

    fn of(copy: Uuid, file: Uuid, previews: playback::previews::CopyPreviews) -> Self {
        use playback::previews::CopyPreviews as P;
        match previews {
            P::None { strm } => Self { strm, ..Self::new(copy, file, CopyPreviewsState::None) },
            P::Off { library, name } => Self {
                library: Some(BackgroundLibrary { id: library, name }),
                ..Self::new(copy, file, CopyPreviewsState::Off)
            },
            P::Offline => Self::new(copy, file, CopyPreviewsState::Offline),
            P::Made { sheets, bytes, tried_again } => Self {
                sheets: Some(sheets),
                bytes: Some(bytes),
                tried_again: tried_again.is_some(),
                ended: tried_again.map(rfc3339),
                ..Self::new(copy, file, CopyPreviewsState::Made)
            },
            P::Making(m, tried_again) => Self {
                progress: m.progress,
                opened: m.opened,
                tried_again,
                ..Self::new(copy, file, CopyPreviewsState::Making)
            },
            P::Waiting(tried_again) => Self { tried_again, ..Self::new(copy, file, CopyPreviewsState::Waiting) },
            P::Later => Self::new(copy, file, CopyPreviewsState::Later),
            P::NoTranscoder => Self::new(copy, file, CopyPreviewsState::NoTranscoder),
            P::Failed { code, said, again } => Self {
                reason: Some(code),
                said: Some(said),
                tried_again: again.is_some(),
                ended: again.map(|(at, _)| rfc3339(at)),
                same_way: again.is_some_and(|(_, same)| same),
                ..Self::new(copy, file, CopyPreviewsState::Failed)
            },
        }
    }
}

/// A work's copies' seek previews, for Copies and files: made, being made
/// and how far, in line, couldn't be made (with Try again's
/// `/libraries/background/previews/failed/{file}/retry`), off for its
/// library, offline, or none for a copy that can't have them. For
/// administrators; asked again every few seconds while any is being made.
#[utoipa::path(
    get,
    path = "/works/{id}/previews",
    operation_id = "get_work_previews",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Its copies' seek previews", body = CopyPreviewsList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
        (status = 503, description = "The server makes no background work", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn work(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = take!(crate::libraries::manager(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Some(made) = state.previews.get() else { return no_previews() };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let work = match state.catalog.work_to_play(&effective.access, id).await {
        Ok(Some(work)) => work,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    let ids: Vec<Uuid> = work.copies.iter().filter_map(|c| c.parts.first()).map(|part| part.file).collect();
    let mut states = match made.copies(&ids).await {
        Ok(states) => states,
        Err(err) => return internal(&err),
    };
    let items = work
        .copies
        .iter()
        .filter_map(|copy| {
            let file = copy.parts.first()?.file;
            let view = CopyPreviewsView::of(copy.id, file, states.remove(&file)?);
            // A copy in several files gets none yet, whatever was made for
            // each (playback.md#progress-and-markers).
            Some(if copy.parts.len() > 1 && view.state != CopyPreviewsState::None {
                let none = CopyPreviewsView::new(copy.id, file, CopyPreviewsState::None);
                CopyPreviewsView { several_files: true, ..none }
            } else {
                view
            })
        })
        .collect();
    Json(CopyPreviewsList { items }).into_response()
}

/// Someone opened `work`: its files with no probe yet are probed at once
/// (their seek previews follow), its matching goes ahead of other
/// work if its title is yet to be matched, and its seek previews are made at
/// once, if they aren't yet (scanning.md#the-order). Never fails what was
/// asked for.
pub(crate) async fn opened(state: &AppState, work: Uuid) {
    if let Err(err) = playback::probe::opened(&state.jobs, &state.catalog, work).await {
        tracing::warn!(work = %work, "probes can't be queued for a work opened: {err}");
    }
    let tried_before = state.context.now_ms().saturating_sub(context::ms(metadata::TRY_AGAIN_AFTER));
    match state.catalog.libraries_to_match(work, tried_before).await {
        Ok(libraries) if !libraries.is_empty() => {
            // One waiting out a failure (the provider down) keeps its wait:
            // a page opened isn't a reason to ask again sooner.
            let subjects: Vec<String> =
                libraries.into_iter().flat_map(|l| [l.to_string(), metadata::match_subject(l, work)]).collect();
            let failing = match state.jobs.failing(metadata::MATCH, &subjects).await {
                Ok(failing) => failing,
                // Not known: none is asked sooner, rather than one waiting
                // out a failure.
                Err(err) => {
                    tracing::warn!(work = %work, "matching's queue can't be read: {err}");
                    subjects.clone()
                }
            };
            for [library, subject] in subjects.as_chunks::<2>().0 {
                if failing.contains(library) || failing.contains(subject) {
                    continue;
                }
                if let Err(err) = state.jobs.queue(metadata::MATCH, subject, Class::Waiting, false).await {
                    tracing::warn!(work = %work, "matching can't be queued for a work opened: {err}");
                }
            }
        }
        Ok(_) => {}
        Err(err) => tracing::warn!(work = %work, "whether a work opened is matched can't be read: {err}"),
    }
    let Some(made) = state.previews.get() else { return };
    if let Err(err) = made.opened(work).await {
        tracing::warn!(work = %work, "seek previews can't be queued for a work opened: {err}");
    }
}

/// The play answer's seek previews, from what's made: their sheets at the
/// session's stream key, cached for a day by their address, which carries
/// when the set was made.
pub(crate) fn previews_answer(stream: &str, key: &str, set: &catalog::PreviewSet) -> crate::play::PreviewsAnswer {
    crate::play::PreviewsAnswer {
        width: set.width,
        height: set.height,
        interval_ms: set.interval_ms,
        columns: set.columns,
        rows: set.rows,
        count: set.count,
        // When it was made, so a set made again isn't one cached before.
        sheets: (0..set.sheets)
            .map(|n| format!("{stream}/{key}/{}?v={}", playback::preview_sheet(n), set.made))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_named() {
        assert_eq!(BackgroundKindName::parse("previews"), Some(BackgroundKindName::Previews));
        assert_eq!(BackgroundKindName::parse("markers"), None);
    }
}
