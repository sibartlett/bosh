//! Moving in from Plex, for administrators in the web client's own session
//! ([moving-in.md](../../../specs/moving-in.md#the-api), Settings → Moving
//! in): signing in with Plex, choosing the server, the plan the dry run
//! makes, checking a folder, starting the move, its progress and report,
//! and stopping it. Undo is a restore of the backup the state names
//! (`POST /server/backups/restore`).
//!
//! The Plex token goes no further than the move: it's never in an answer,
//! an error, an event or the log.

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use i18n::Text;
use moving_in::{
    FolderCheck, MoveError, MoveState, MovingIn, PlanAnswer, ServerInfo, SignInStarted, SignInState, StartRequest,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::has_bearer;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching};
use crate::{AppState, Audience, Event, EventType, Viewer};

/// How to sign in: with nothing, Plex's PIN flow starts; with a token, it
/// signs in with that.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
#[schema(as = PlexSignInRequest)]
pub(crate) struct SignInRequest {
    /// A Plex token, typed. Never kept, logged or shown again.
    token: Option<String>,
    /// With `token`: the server's address, chosen too (one plex.tv doesn't
    /// list, or can't reach).
    address: Option<String>,
}

/// The sign-in: Plex's PIN flow started, or signed in with a token.
#[derive(Serialize, ToSchema)]
#[serde(untagged)]
pub(crate) enum SignInAnswer {
    Started(SignInStarted),
    State(SignInState),
}

/// The server to move in from.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerRequest {
    /// One of the account's servers, by its id.
    id: Option<String>,
    /// Or its address, as this server reaches it.
    address: Option<String>,
}

/// One of Plex's folders, and where this server sees it.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FolderRequest {
    /// The folder as Plex sees it, from the plan.
    plex_path: String,
    /// Its whole path as this server sees it.
    path: String,
}

/// A Home user's Plex PIN, to check with Plex.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = PlexPinRequest)]
pub(crate) struct PinRequest {
    /// Plex's id for them, from the plan.
    plex_user: String,
    /// Their Plex PIN, as typed. Never kept, logged or shown again.
    pin: String,
}

/// The move started.
#[derive(Serialize, ToSchema)]
pub(crate) struct Started {
    /// The run's id.
    run: Uuid,
}

fn moving_in(state: &AppState) -> Result<&MovingIn, Box<Response>> {
    state
        .moving_in
        .get()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "errors.cantAnswerNow").into_response()))
}

/// An administrator in the web client's own session, never a token: the
/// move signs in to another service with the household's own account.
async fn admin_session(state: &AppState, headers: &HeaderMap) -> Result<(Viewer, MovingIn), Box<Response>> {
    own_session(headers)?;
    let viewer = admin(state, headers).await?;
    let mi = tabs(state, headers, &viewer)?;
    Ok((viewer, mi))
}

/// As [`admin_session`], for what the page asks again by itself.
async fn watching(state: &AppState, headers: &HeaderMap) -> Result<MovingIn, Box<Response>> {
    own_session(headers)?;
    let viewer = admin_watching(state, headers).await?;
    tabs(state, headers, &viewer)
}

fn own_session(headers: &HeaderMap) -> Result<(), Box<Response>> {
    if has_bearer(headers) {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "movingIn.ownSessionOnly").into_response()));
    }
    Ok(())
}

/// The move, as the request's browser tab sees its wizard.
fn tabs(state: &AppState, headers: &HeaderMap, viewer: &Viewer) -> Result<MovingIn, Box<Response>> {
    // Older clients share a wizard only within their own administrator account.
    let tab = headers
        .get("x-bosh-plex-tab")
        .and_then(|value| value.to_str().ok())
        .and_then(|id| Uuid::parse_str(id).ok())
        .unwrap_or_default();
    Ok(moving_in(state)?.for_tab(viewer.account, tab))
}

/// The answer for what the move couldn't do.
fn failed(err: MoveError) -> Response {
    let error = match err {
        MoveError::SignedOut => ApiError::new(ErrorCode::PlexSignedOut, "movingIn.signedOut"),
        MoveError::Refused => ApiError::new(ErrorCode::PlexRefused, "movingIn.refused"),
        MoveError::NotOwned => ApiError::new(ErrorCode::PlexNotOwned, "movingIn.notOwned"),
        MoveError::Unreachable => ApiError::new(ErrorCode::PlexUnreachable, "movingIn.unreachable"),
        MoveError::Running => ApiError::new(ErrorCode::MoveRunning, "movingIn.running"),
        MoveError::NoServer => ApiError::new(ErrorCode::Conflict, "movingIn.noServer"),
        MoveError::NotFound => ApiError::not_found(),
        MoveError::Invalid { field, why, about } => {
            let error = ApiError::invalid(field, Text::new(why));
            // Which Plex person or library it's about, by Plex's id.
            match about {
                Some(about) => error.with_details(json!({ "about": about })),
                None => error,
            }
        }
        MoveError::Internal(err) => {
            tracing::error!("moving in from Plex failed: {err}");
            ApiError::new(ErrorCode::Internal, "movingIn.failed")
        }
    };
    error.into_response()
}

/// Starts Plex's PIN flow (`{ code, url }`: the administrator allows the
/// server at `url`, where `code` is shown), or signs in with a token
/// (`{ signed_in, … }`). A sign-in before is forgotten.
#[utoipa::path(
    post,
    path = "/moving-in/plex/sign-in",
    operation_id = "sign_in_with_plex",
    tag = "moving_in",
    request_body(content = Option<SignInRequest>),
    responses(
        (status = 200, description = "The PIN flow started, or signed in", body = SignInAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 422, description = "Plex refused the token (plex_refused), or it isn't one", body = ApiError),
        (status = 503, description = "Plex can't be reached (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn sign_in(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    let (viewer, mi) = take!(admin_session(&state, &headers).await);
    // No body starts the PIN flow.
    let request = if body.iter().all(u8::is_ascii_whitespace) {
        SignInRequest::default()
    } else {
        match serde_json::from_slice::<SignInRequest>(&body) {
            Ok(request) => request,
            Err(_) => return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response(),
        }
    };
    match request.token {
        Some(token) => match mi.sign_in_with_token(viewer.account, &token, request.address.as_deref()).await {
            Ok(state) => Json(SignInAnswer::State(state)).into_response(),
            Err(err) => failed(err),
        },
        None => match mi.start_sign_in().await {
            Ok(started) => Json(SignInAnswer::Started(started)).into_response(),
            Err(err) => failed(err),
        },
    }
}

/// Whether the sign-in is allowed yet: asked every few seconds until
/// `signed_in`.
#[utoipa::path(
    get,
    path = "/moving-in/plex/sign-in",
    operation_id = "get_plex_sign_in",
    tag = "moving_in",
    responses(
        (status = 200, description = "The sign-in", body = SignInState),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 503, description = "Plex can't be reached (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn sign_in_state(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let mi = take!(watching(&state, &headers).await);
    match mi.sign_in_state().await {
        Ok(state) => Json(state).into_response(),
        Err(err) => failed(err),
    }
}

/// The account's Plex servers: those it owns can be chosen.
#[utoipa::path(
    get,
    path = "/moving-in/plex/servers",
    operation_id = "list_plex_servers",
    tag = "moving_in",
    responses(
        (status = 200, description = "The servers", body = Vec<ServerInfo>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 409, description = "Not signed in with Plex (plex_signed_out)", body = ApiError),
        (status = 503, description = "Plex can't be reached (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn servers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_, mi) = take!(admin_session(&state, &headers).await);
    match mi.servers().await {
        Ok(servers) => Json(servers).into_response(),
        Err(err) => failed(err),
    }
}

/// Chooses the server, by its id or its address, and starts looking
/// through it: the dry run, which writes nothing.
#[utoipa::path(
    post,
    path = "/moving-in/plex/server",
    operation_id = "choose_plex_server",
    tag = "moving_in",
    request_body = ServerRequest,
    responses(
        (status = 200, description = "The server chosen", body = ServerInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 409, description = "Not signed in with Plex (plex_signed_out)", body = ApiError),
        (status = 422, description = "Not the account's own server (plex_not_owned), or no server named", body = ApiError),
        (status = 503, description = "The server can't be reached at any address (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn choose_server(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ServerRequest>, JsonRejection>,
) -> Response {
    let (viewer, mi) = take!(admin_session(&state, &headers).await);
    let Ok(Json(request)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    match mi.choose_server(viewer.account, request.id.as_deref(), request.address.as_deref()).await {
        Ok(server) => Json(server).into_response(),
        Err(err) => failed(err),
    }
}

/// What the dry run found, and the plan it makes; while it's still
/// looking, how far it has got (`ready` false).
#[utoipa::path(
    get,
    path = "/moving-in/plex/plan",
    operation_id = "get_plex_plan",
    tag = "moving_in",
    responses(
        (status = 200, description = "The plan, or how far looking has got", body = PlanAnswer),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 409, description = "No server chosen, or not signed in with Plex", body = ApiError),
        (status = 503, description = "Plex can't be reached (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn plan(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let mi = take!(watching(&state, &headers).await);
    match mi.plan().await {
        Ok(plan) => Json(plan).into_response(),
        Err(err) => failed(err),
    }
}

/// Checks where this server sees one of Plex's folders: taken when Plex's
/// files are there with their sizes; the other folders not found yet are
/// looked for from it.
#[utoipa::path(
    post,
    path = "/moving-in/plex/folder",
    operation_id = "check_plex_folder",
    tag = "moving_in",
    request_body = FolderRequest,
    responses(
        (status = 200, description = "What was found there", body = FolderCheck),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 409, description = "No server chosen, or not signed in with Plex", body = ApiError),
        (status = 422, description = "Not one of Plex's folders, or not a whole path", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn check_folder(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<FolderRequest>, JsonRejection>,
) -> Response {
    let (_, mi) = take!(admin_session(&state, &headers).await);
    let Ok(Json(request)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    match mi.check_folder(&request.plex_path, &request.path).await {
        Ok(check) => Json(check).into_response(),
        Err(err) => failed(err),
    }
}

/// Checks a Home user's Plex PIN with Plex ("Check with Plex"), before
/// the move starts, which checks it again: nothing is written.
#[utoipa::path(
    post,
    path = "/moving-in/plex/pin",
    operation_id = "check_plex_pin",
    tag = "moving_in",
    request_body = PinRequest,
    responses(
        (status = 204, description = "Plex took the PIN"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 409, description = "No server chosen, or not signed in with Plex", body = ApiError),
        (status = 422, description = "Plex says the PIN is wrong, it isn't 4 to 6 digits, or not one of the Home's people", body = ApiError),
        (status = 503, description = "Plex can't be reached (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn check_pin(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<PinRequest>, JsonRejection>,
) -> Response {
    let (_, mi) = take!(admin_session(&state, &headers).await);
    let Ok(Json(request)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    match mi.check_pin(&request.plex_user, &request.pin).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

/// Starts the move with the choices: a backup first, then each step in
/// the background. With `again`, Move in again: picks up a stopped move,
/// or catches up with the last move's choices.
#[utoipa::path(
    post,
    path = "/moving-in/plex/start",
    operation_id = "start_moving_in",
    tag = "moving_in",
    request_body = StartRequest,
    responses(
        (status = 202, description = "Started", body = Started),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 409, description = "A move is running (move_running), no server chosen, or not signed in with Plex", body = ApiError),
        (status = 422, description = "A choice can't be used; `details.about` names the Plex person or library. With `again`, the Plex account signed in doesn't own the last move's server (plex_not_owned)", body = ApiError),
        (status = 503, description = "Plex can't be reached (plex_unreachable)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<StartRequest>, JsonRejection>,
) -> Response {
    let (viewer, mi) = take!(admin_session(&state, &headers).await);
    let Ok(Json(request)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response();
    };
    match mi.start(viewer.account, viewer.profile, request).await {
        Ok(run) => (StatusCode::ACCEPTED, Json(Started { run })).into_response(),
        Err(err) => failed(err),
    }
}

/// The move as it is: running (on which step, how far), waiting for Plex
/// or a sign-in, stopped, or finished; with the backup Undo restores.
#[utoipa::path(
    get,
    path = "/moving-in/plex",
    operation_id = "get_moving_in",
    tag = "moving_in",
    responses(
        (status = 200, description = "The move", body = MoveState),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let mi = take!(watching(&state, &headers).await);
    match mi.state().await {
        Ok(state) => Json(state).into_response(),
        Err(err) => failed(err),
    }
}

/// The last move's report, for a week after it ended: per library, titles
/// found and not (listed, with `why`: `file_not_here`, `not_identified`
/// or `nothing_to_find_by`, more may come); per person, their profile,
/// limits not kept, and what came over; each step and how long it took.
#[utoipa::path(
    get,
    path = "/moving-in/plex/report",
    operation_id = "get_moving_in_report",
    tag = "moving_in",
    responses(
        (status = 200, description = "The report", body = Object),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
        (status = 404, description = "No report, or it's over a week old", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn report(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_, mi) = take!(admin_session(&state, &headers).await);
    match mi.report().await {
        Ok(Some(report)) => Json(report).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(err),
    }
}

/// Stops the move, keeping what came over, and forgets the sign-in. Move
/// in again picks it up.
#[utoipa::path(
    delete,
    path = "/moving-in/plex",
    operation_id = "stop_moving_in",
    tag = "moving_in",
    responses(
        (status = 204, description = "Stopped, and the sign-in forgotten"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or not the web client's own session", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn stop(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (_, mi) = take!(admin_session(&state, &headers).await);
    match mi.stop().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(err),
    }
}

/// Each change to the move on the event stream, to administrators:
/// `moving_in_changed` with its `state` and `step`. Never the token.
pub async fn send_changes(mut changes: tokio::sync::broadcast::Receiver<moving_in::Change>, hub: crate::Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let change = match changes.recv().await {
            Ok(change) => change,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let mut data = serde_json::Map::new();
        if let Ok(state) = serde_json::to_value(change.state) {
            data.insert("state".into(), state);
        }
        if let Some(step) = change.step {
            data.insert("step".into(), step.into());
        }
        hub.publish(Event::new(EventType::MovingInChanged, Audience::Administrators, data));
    }
}
