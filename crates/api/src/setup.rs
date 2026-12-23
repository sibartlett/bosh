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

/// Whether the server runs in a container (Docker, Podman, Kubernetes,
/// containerd, LXC, systemd-nspawn): where its log, and so the setup code,
/// is found, and why it sees only what's mounted. Not a toolbox or
/// distrobox, which shares the host's folders. Learned once.
pub(crate) fn in_container() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let exists = |p: &str| std::path::Path::new(p).exists();
        let set = |v: &str| std::env::var_os(v).is_some();
        if exists("/run/.toolboxenv") || set("TOOLBOX_PATH") || set("DISTROBOX_ENTER_PATH") {
            return false;
        }
        let marked = ["/.dockerenv", "/run/.containerenv", "/run/systemd/container"].into_iter().any(exists);
        // Kubernetes gives every pod the first; LXC and systemd-nspawn set `container`.
        let told = ["KUBERNETES_SERVICE_HOST", "container"].into_iter().any(set);
        let grouped = std::fs::read_to_string("/proc/1/cgroup")
            .is_ok_and(|c| ["docker", "kubepods", "containerd", "lxc"].iter().any(|k| c.contains(k)));
        marked || told || grouped
    })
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

/// How far setup's later steps got, as it's kept.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupProgressChange {
    /// Only these steps change their done or skipped state. Omit to replace all steps.
    changed: Option<Vec<String>>,
    /// The step last open, where coming back resumes: `server`, `start`,
    /// `libraries`, `plex` or `playback`.
    at: String,
    /// The steps done.
    done: Vec<String>,
    /// The steps skipped: one also done is done.
    skipped: Vec<String>,
    /// Whether setup finished: it doesn't resume. Once finished, it stays
    /// finished.
    finished: bool,
}

/// How far setup's later steps got, and what setup shows beside it.
#[derive(Serialize, ToSchema)]
pub(crate) struct SetupView {
    /// The step last open, where coming back resumes: `server`, `start`,
    /// `libraries`, `plex` or `playback`.
    at: &'static str,
    /// The steps done, in order.
    done: Vec<&'static str>,
    /// The steps skipped, in order: none that's done.
    skipped: Vec<&'static str>,
    /// Whether setup finished: it doesn't resume.
    finished: bool,
    /// Whether the server runs in a container (Docker), which sees only
    /// the folders mounted into it.
    docker: bool,
}

fn view(progress: &SetupProgress) -> SetupView {
    let names = |steps: &[SetupStep]| steps.iter().map(|s| s.as_str()).collect();
    SetupView {
        at: progress.at.as_str(),
        done: names(&progress.done),
        skipped: names(&progress.skipped),
        finished: progress.finished,
        docker: in_container(),
    }
}

/// The progress sent, or the field that names a step setup hasn't.
fn parse(sent: &SetupProgressChange) -> Result<(SetupProgress, Option<Vec<SetupStep>>), &'static str> {
    let steps =
        |field, names: &[String]| names.iter().map(|n| SetupStep::parse(n)).collect::<Option<Vec<_>>>().ok_or(field);
    let progress = SetupProgress {
        at: SetupStep::parse(&sent.at).ok_or("at")?,
        done: steps("done", &sent.done)?,
        skipped: steps("skipped", &sent.skipped)?,
        finished: sent.finished,
    };
    let changed = sent.changed.as_deref().map(|names| steps("changed", names)).transpose()?;
    Ok((progress, changed))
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
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn get_progress(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    match state.accounts.setup_progress().await {
        Ok(progress) => {
            let progress = progress.unwrap_or_else(SetupProgress::fresh);
            Json(view(&progress)).into_response()
        }
        Err(err) => error(err),
    }
}

/// Keeps how far setup's later steps got. A step both done and skipped is
/// done; setup once finished stays finished.
#[utoipa::path(
    put,
    path = "/server/setup",
    operation_id = "set_setup_progress",
    tag = "server",
    request_body = SetupProgressChange,
    responses(
        (status = 200, description = "Kept, as kept", body = SetupView),
        (status = 400, description = "The body isn't setup's progress", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A step isn't one of setup's; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn set_progress(
    State(state): State<AppState>,
    headers: HeaderMap,
    sent: Result<Json<SetupProgressChange>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Json(sent)) = sent else {
        return ApiError::new(ErrorCode::BadRequest, "settings.notSetupProgress").into_response();
    };
    let (progress, changed) = match parse(&sent) {
        Ok(progress) => progress,
        Err(field) => return ApiError::invalid(field, "settings.notASetupStep").into_response(),
    };
    if let Err(err) = state.accounts.set_setup_progress(&progress, changed.as_deref()).await {
        return error(err);
    }
    match state.accounts.setup_progress().await {
        Ok(kept) => {
            let kept = kept.unwrap_or(progress);
            Json(view(&kept)).into_response()
        }
        Err(err) => error(err),
    }
}
