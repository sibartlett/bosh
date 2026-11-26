//! Setup's own routes ([web.md](../../../specs/web.md#first-run-setup)):
//! checking the setup code before the account is asked for, and how far
//! setup's later steps got, kept on the server so setup resumes from any
//! browser.

use std::sync::OnceLock;

use accounts::{SetupProgress, SetupStep};
use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{PeerAddress, device, error};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::manager;

/// Whether the server runs in a container (Docker, Podman): where its log,
/// and so the setup code, is found. Learned once.
pub(crate) fn in_container() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| ["/.dockerenv", "/run/.containerenv"].iter().any(|p| std::path::Path::new(p).exists()))
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct SetupCode {
    /// The code printed in the server's log.
    code: String,
}

/// Checks the setup code without using it up or making anything, so setup
/// can ask for the account once it's right. Wrong codes count as setting
/// up's do.
#[utoipa::path(
    post,
    path = "/auth/setup/code",
    operation_id = "check_setup_code",
    tag = "auth",
    request_body = SetupCode,
    responses(
        (status = 204, description = "The code is right"),
        (status = 400, description = "The body isn't a code", body = ApiError),
        (status = 403, description = "The code is wrong", body = ApiError),
        (status = 409, description = "Already set up", body = ApiError),
        (status = 429, description = "Too many wrong codes", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn check_code(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    request: Result<Json<SetupCode>, JsonRejection>,
) -> Response {
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "auth.notACode").into_response();
    };
    let device = device(&headers, address);
    match state.accounts.check_setup_code(&request.code, &device).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

/// How far setup's later steps got.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupProgressView {
    /// The step last open, where coming back resumes: `server`,
    /// `libraries` or `playback`.
    at: String,
    /// The steps done, in order.
    done: Vec<String>,
    /// The steps skipped, in order: none that's done.
    skipped: Vec<String>,
    /// Whether setup finished: it doesn't resume.
    finished: bool,
}

/// What setup shows, beside its progress.
#[derive(Serialize, ToSchema)]
pub(crate) struct SetupView {
    #[serde(flatten)]
    progress: SetupProgressView,
    /// Whether the server runs in a container (Docker), which sees only
    /// the folders mounted into it.
    docker: bool,
}

fn view(progress: &SetupProgress) -> SetupProgressView {
    let names = |steps: &[SetupStep]| steps.iter().map(|s| s.as_str().to_owned()).collect();
    SetupProgressView {
        at: progress.at.as_str().to_owned(),
        done: names(&progress.done),
        skipped: names(&progress.skipped),
        finished: progress.finished,
    }
}

/// The progress sent, or the field that names a step setup hasn't.
fn parse(sent: &SetupProgressView) -> Result<SetupProgress, &'static str> {
    let steps =
        |field, names: &[String]| names.iter().map(|n| SetupStep::parse(n)).collect::<Option<Vec<_>>>().ok_or(field);
    Ok(SetupProgress {
        at: SetupStep::parse(&sent.at).ok_or("at")?,
        done: steps("done", &sent.done)?,
        skipped: steps("skipped", &sent.skipped)?,
        finished: sent.finished,
    })
}

/// How far setup's later steps got, for administrators: setup resumes
/// there from any browser until it's finished.
#[utoipa::path(
    get,
    path = "/server/setup",
    operation_id = "get_setup_progress",
    tag = "server",
    responses(
        (status = 200, description = "Setup's progress", body = SetupView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get_progress(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    match state.accounts.setup_progress().await {
        Ok(progress) => {
            let progress = progress.unwrap_or_else(SetupProgress::fresh);
            Json(SetupView { progress: view(&progress), docker: in_container() }).into_response()
        }
        Err(err) => error(err),
    }
}

/// Keeps how far setup's later steps got. A step both done and skipped is
/// done.
#[utoipa::path(
    put,
    path = "/server/setup",
    operation_id = "set_setup_progress",
    tag = "server",
    request_body = SetupProgressView,
    responses(
        (status = 200, description = "Kept, as kept", body = SetupView),
        (status = 400, description = "The body isn't setup's progress", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A step isn't one of setup's; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_progress(
    State(state): State<AppState>,
    headers: HeaderMap,
    sent: Result<Json<SetupProgressView>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Json(sent)) = sent else {
        return ApiError::new(ErrorCode::BadRequest, "settings.notSetupProgress").into_response();
    };
    let progress = match parse(&sent) {
        Ok(progress) => progress,
        Err(field) => return ApiError::invalid(field, "settings.notASetupStep").into_response(),
    };
    if let Err(err) = state.accounts.set_setup_progress(&progress).await {
        return error(err);
    }
    match state.accounts.setup_progress().await {
        Ok(kept) => {
            let kept = kept.unwrap_or(progress);
            Json(SetupView { progress: view(&kept), docker: in_container() }).into_response()
        }
        Err(err) => error(err),
    }
}
