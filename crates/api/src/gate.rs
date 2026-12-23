//! What the server answers while it waits for a backup's keys
//! ([ops.md](../../../specs/ops.md#restoring)): started from a backup
//! copied to `bosh.db` by hand, with the key files missing and the backup
//! holding keys, it serves only the web client, what it is, and
//! `/auth/setup/keys`, where the setup code from its log and the backup's
//! passphrase (or the choice to go on without the keys) let it start.
//! Every other route answers `503`.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use backups::restore::{Gate, GateError, RestoreError};
use backups::{Checked, Passphrase};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use utoipa::ToSchema;

use crate::backups::BackupFacts;
use crate::error::{ApiError, ErrorCode};
use crate::{API_VERSIONS, AppState};

/// The wait for a backup's keys.
pub struct KeysGate {
    data: std::path::PathBuf,
    checked: Checked,
    gate: Gate,
    /// The commit the server was built from, if the build knew it.
    commit: Option<&'static str>,
    /// Sent `true` once the keys are dealt with: the program starts.
    done: watch::Sender<bool>,
    /// Held while an answer is checked, so two can't both go on.
    unlocking: tokio::sync::Mutex<()>,
}

impl KeysGate {
    /// The wait for the keys of the backup `checked`, in the data folder
    /// `data`, with `gate`'s setup code; `commit` is the server's build, as
    /// [`crate::Api::with_commit`] takes it; `done` is sent `true` once it's
    /// over.
    pub fn new(
        data: std::path::PathBuf,
        checked: Checked,
        gate: Gate,
        commit: Option<&'static str>,
        done: watch::Sender<bool>,
    ) -> Self {
        Self { data, checked, gate, commit, done, unlocking: tokio::sync::Mutex::new(()) }
    }
}

/// Whether the server waits for a backup's keys, and the backup's facts
/// when it does.
#[derive(Serialize, ToSchema)]
pub(crate) struct KeysState {
    needed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    backup: Option<BackupFacts>,
}

/// The answer to the wait.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct KeysRequest {
    /// The setup code printed in the server's log.
    code: String,
    /// The backup's passphrase.
    passphrase: Option<String>,
    /// Start without the backup's keys: the server makes new ones, and
    /// every pairing, connection secret and two-step sign-in is set up
    /// again.
    #[serde(default)]
    without_keys: bool,
}

/// Whether the server waits for a backup's keys before it starts.
#[utoipa::path(
    get,
    path = "/auth/setup/keys",
    operation_id = "get_setup_keys",
    tag = "auth",
    responses((status = 200, description = "Whether it waits", body = KeysState)),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn keys_state(State(_): State<AppState>) -> Json<KeysState> {
    Json(KeysState { needed: false, backup: None })
}

/// Gives a backup copied into place its keys' passphrase, or chooses to
/// start without them, with the setup code; the server then starts.
#[utoipa::path(
    post,
    path = "/auth/setup/keys",
    operation_id = "unlock_setup_keys",
    tag = "auth",
    request_body = KeysRequest,
    responses(
        (status = 202, description = "The server starts now"),
        (status = 400, description = "Neither a passphrase nor without_keys", body = ApiError),
        (status = 403, description = "The setup code is wrong", body = ApiError),
        (status = 409, description = "The server isn't waiting for keys", body = ApiError),
        (status = 422, description = "`wrong_passphrase`", body = ApiError),
        (status = 429, description = "Too many wrong codes", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn unlock(State(_): State<AppState>, _: Result<Json<KeysRequest>, JsonRejection>) -> Response {
    ApiError::new(ErrorCode::Conflict, "setupKeys.notWaiting").into_response()
}

async fn gate_state(State(gate): State<Arc<KeysGate>>) -> Json<KeysState> {
    Json(KeysState { needed: true, backup: Some(crate::backups::facts(&gate.checked)) })
}

async fn gate_unlock(State(gate): State<Arc<KeysGate>>, request: Result<Json<KeysRequest>, JsonRejection>) -> Response {
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "setupKeys.notAnswer").into_response();
    };
    let Ok(_unlocking) = gate.unlocking.try_lock() else {
        return ApiError::new(ErrorCode::Conflict, "setupKeys.checking").into_response();
    };
    if *gate.done.borrow() {
        return ApiError::new(ErrorCode::Conflict, "setupKeys.starting").into_response();
    }
    match gate.gate.check(&request.code) {
        Ok(()) => {}
        Err(GateError::Wrong) => {
            return ApiError::new(ErrorCode::Forbidden, "auth.wrongSetupCode").into_response();
        }
        Err(GateError::Locked) => {
            return ApiError::new(ErrorCode::TooManyRequests, "auth.setupLocked").into_response();
        }
    }
    let passphrase = match (request.passphrase, request.without_keys) {
        (Some(p), false) => Some(Passphrase::new(p)),
        (None, true) => None,
        _ => {
            return ApiError::new(ErrorCode::BadRequest, "setupKeys.passphraseOrWithout").into_response();
        }
    };
    match backups::restore::unlock(&gate.data, &gate.checked, passphrase).await {
        Ok(()) => {
            gate.done.send_replace(true);
            StatusCode::ACCEPTED.into_response()
        }
        Err(RestoreError::WrongPassphrase(_)) => {
            ApiError::new(ErrorCode::WrongPassphrase, "serverBackups.wrongPassphrase").into_response()
        }
        Err(err) => {
            tracing::error!("the backup's keys couldn't be put in place: {err}");
            ApiError::new(ErrorCode::Internal, "setupKeys.cantPlace").into_response()
        }
    }
}

#[derive(Serialize)]
struct GateServer {
    name: Option<String>,
    version: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<&'static str>,
    api_versions: &'static [&'static str],
}

async fn gate_server(State(gate): State<Arc<KeysGate>>) -> Json<GateServer> {
    Json(GateServer {
        name: gate.checked.info.server_name.clone(),
        version: env!("CARGO_PKG_VERSION"),
        commit: gate.commit,
        api_versions: API_VERSIONS,
    })
}

async fn gate_setup() -> Json<crate::auth::SetupState> {
    Json(crate::auth::SetupState { needed: false, keys_needed: true, docker: crate::setup::in_container() })
}

async fn waiting(request: Request) -> Response {
    if crate::layers::is_api(request.uri().path()) {
        ApiError::new(ErrorCode::Unavailable, "setupKeys.waiting").into_response()
    } else {
        crate::web::serve(request).await
    }
}

/// The router served while the server waits for a backup's keys.
pub fn router(gate: Arc<KeysGate>) -> Router {
    Router::new()
        .route("/health/live", get(|| async { StatusCode::OK }))
        .route("/health/ready", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .route("/api/v1/server", get(gate_server))
        .route("/api/v1/auth/setup", get(gate_setup))
        .route("/api/v1/auth/setup/keys", get(gate_state).post(gate_unlock))
        .route_layer(middleware::from_fn(only_from_this_site))
        .fallback(waiting)
        .layer(axum::extract::DefaultBodyLimit::max(crate::BODY_LIMIT))
        .layer(middleware::from_fn(headers))
        .with_state(gate)
}

async fn only_from_this_site(request: Request, next: Next) -> Response {
    if !crate::layers::from_this_site(&request) {
        return ApiError::new(ErrorCode::Forbidden, "errors.notFromThisSite").into_response();
    }
    next.run(request).await
}

async fn headers(request: Request, next: Next) -> Response {
    let api = crate::layers::is_api(request.uri().path());
    // No database is open yet, so only the request says the language.
    let language = request
        .headers()
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .and_then(i18n::from_accept_language)
        .unwrap_or(i18n::ENGLISH);
    let mut response = next.run(request).await;
    if api {
        response =
            crate::language::localized(crate::layers::in_the_error_shape(response), crate::language::Lang(language));
    }
    let headers = response.headers_mut();
    for (name, value) in crate::layers::HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    response
}
