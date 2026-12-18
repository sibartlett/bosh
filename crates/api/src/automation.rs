//! Radarr's and Sonarr's connections
//! ([automation.md](../../../specs/automation.md#the-api)): the webhook
//! they call, by the connection's own key and without a token; and, for
//! administrators, a connection's webhook address (made again on asking)
//! and the root folders and quality profiles it can add titles in.
//!
//! A webhook's body is never read: a call with the right key only marks
//! the connection due a read of its API ([`automation::Hooks`]). An unknown
//! connection or key, or one not as the server makes them, answers 404,
//! the same as no such route.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use integrations::Role;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};

/// A webhook from Radarr or Sonarr: the connection is read again soon.
#[utoipa::path(
    post,
    path = "/automation/hooks/{connection}/{key}",
    operation_id = "receive_automation_hook",
    tag = "automation",
    params(
        ("connection" = Uuid, Path, description = "The connection's id"),
        ("key" = String, Path, description = "The connection's webhook key"),
    ),
    responses(
        (status = 204, description = "Taken: the connection is read again soon; what was sent isn't read"),
        (status = 404, description = "No such connection, or not its key", body = ApiError),
    ),
    extensions(("x-access" = json!("key"))),
)]
pub(crate) async fn receive(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
) -> Response {
    let Ok(Path((connection, key))) = path else {
        return ApiError::not_found().into_response();
    };
    let (Ok(connection), Some(hooks)) = (Uuid::parse_str(&connection), state.hooks.get()) else {
        return ApiError::not_found().into_response();
    };
    match hooks.received(connection, &key).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal_error!("connections.unreadable", "a webhook's key can't be read: {err}"),
    }
}

/// The connection, after checking the viewer is an administrator and the
/// connection takes the `Fulfiller` role.
async fn fulfiller_connection(
    state: &AppState,
    headers: &HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Uuid, Box<Response>> {
    crate::libraries::admin(state, headers).await?;
    let Ok(Path(id)) = id else {
        return Err(Box::new(ApiError::not_found().into_response()));
    };
    match state.connections.store().get(id).await {
        Ok(Some(info)) if info.roles.contains(&Role::Fulfiller) => Ok(id),
        Ok(_) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(crate::connections::unreadable(&err))),
    }
}

/// Where Radarr or Sonarr calls, for its Connect settings' webhook.
#[derive(Serialize, ToSchema)]
pub(crate) struct WebhookView {
    /// The address's path on this server, with its key:
    /// `/api/v1/automation/hooks/{connection}/{key}`.
    path: String,
    /// The whole address, by the server's own address on the way to the
    /// service's (automation.md#the-api); none when the server can't be
    /// reached there by one, as when it listens only on this computer
    /// behind a reverse proxy.
    address: Option<String>,
}

async fn webhook(state: &AppState, id: Uuid, made: Result<String, automation::HookError>) -> Response {
    match made {
        Ok(key) => {
            let path = format!("/api/v1/automation/hooks/{id}/{key}");
            let address = reached_by(state, id).await.map(|base| format!("{base}{path}"));
            Json(WebhookView { path, address }).into_response()
        }
        Err(err) => internal_error!("connections.unreadable", "a webhook's key can't be kept: {err}"),
    }
}

/// Whether `ip` is in the range Docker's bridge networks take (172.16.0.0/12).
fn in_bridge(ip: std::net::IpAddr) -> bool {
    matches!(ip, std::net::IpAddr::V4(v4) if v4.octets()[0] == 172 && (v4.octets()[1] & 0xf0) == 16)
}

/// `http://` and the server's own address on the way to connection `id`'s
/// service, on the port it listens on, as casting gives devices
/// ([`cast::Listening::base_url`]): `None` when its address can't be read
/// or found, or the server doesn't listen where the service would call.
/// For a service at this computer's own address, the server's address on
/// its network (on the way to a documentation address, which nothing
/// answers: no packet is sent, only the route is looked up).
async fn reached_by(state: &AppState, id: Uuid) -> Option<String> {
    let listening = *state.listening.get()?;
    let info = state.connections.store().get(id).await.ok()??;
    let address = url::Url::parse(info.config.get("address")?.as_str()?.trim()).ok()?;
    let host = address.host_str()?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = address.port_or_known_default()?;
    // A name that doesn't answer soon gives no address, not a wait.
    let found = tokio::time::timeout(std::time::Duration::from_secs(2), tokio::net::lookup_host((host, port)));
    let service = found.await.ok()?.ok()?.next()?;
    // In Docker's bridge network, the server's own address there is
    // reached only from the same network: from elsewhere, the host's port
    // is, which the server can't know.
    if cast::docker_bridge() && !in_bridge(service.ip()) {
        return None;
    }
    let listening = cast::Listening { address: listening, loopback: true };
    // A service reached on this computer's own address may be in a
    // container whose port is published here, where that address is the
    // container's own: it's given the server's address on its network
    // instead, which this computer's programs reach too. Only a server
    // listening on this computer alone is given this computer's address.
    if service.ip().is_loopback() {
        let network = match service {
            SocketAddr::V4(_) => SocketAddr::from(([192, 0, 2, 1], 9)),
            SocketAddr::V6(_) => SocketAddr::new("2001:db8::1".parse().ok()?, 9),
        };
        if let Some(base) = listening.base_url(network) {
            return Some(base);
        }
    }
    listening.base_url(service)
}

/// The connection's webhook address, its key made if it has none.
#[utoipa::path(
    get,
    path = "/connections/{id}/webhook",
    operation_id = "get_connection_webhook",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Radarr or Sonarr connection's id")),
    responses(
        (status = 200, description = "Its webhook address", body = WebhookView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Radarr or Sonarr connection", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let id = take!(fulfiller_connection(&state, &headers, id).await);
    let Some(hooks) = state.hooks.get() else { return ApiError::not_found().into_response() };
    webhook(&state, id, hooks.key(id).await).await
}

/// Makes the connection's webhook key again: the old address stops
/// working.
#[utoipa::path(
    post,
    path = "/connections/{id}/webhook",
    operation_id = "renew_connection_webhook",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Radarr or Sonarr connection's id")),
    responses(
        (status = 200, description = "Its new webhook address", body = WebhookView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Radarr or Sonarr connection", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn renew_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let id = take!(fulfiller_connection(&state, &headers, id).await);
    let Some(hooks) = state.hooks.get() else { return ApiError::not_found().into_response() };
    webhook(&state, id, hooks.renew(id).await).await
}

/// A folder Radarr or Sonarr can put titles in.
#[derive(Serialize, ToSchema)]
pub(crate) struct RootFolderView {
    /// As the service sees it: the `root_folder` setting's value.
    path: String,
    /// The service can reach it.
    accessible: bool,
    free_bytes: Option<u64>,
}

/// A quality profile Radarr or Sonarr can get titles in.
#[derive(Serialize, ToSchema)]
pub(crate) struct QualityProfileView {
    /// The `quality_profile` setting's value.
    id: i64,
    name: String,
}

/// What a Radarr or Sonarr connection can add titles in.
#[derive(Serialize, ToSchema)]
pub(crate) struct FulfillerChoices {
    root_folders: Vec<RootFolderView>,
    quality_profiles: Vec<QualityProfileView>,
}

/// The root folders and quality profiles the connection's service has, to
/// choose where titles go and in what quality.
#[utoipa::path(
    get,
    path = "/connections/{id}/fulfiller",
    operation_id = "get_connection_fulfiller_choices",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Radarr or Sonarr connection's id")),
    responses(
        (status = 200, description = "Its choices", body = FulfillerChoices),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Radarr or Sonarr connection", body = ApiError),
        (status = 503, description = "The connection isn't open, the service can't be reached, or it refuses the key (`connections.fulfiller.keyRefused`, which waiting doesn't mend)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn choices(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let id = take!(fulfiller_connection(&state, &headers, id).await);
    let Some(fulfiller) = state.connections.get(id).as_deref().and_then(automation_api::fulfiller_of) else {
        return ApiError::new(ErrorCode::Unavailable, "connections.fulfiller.notOpen").into_response();
    };
    let unreachable = |err: automation_api::FulfillerError| {
        tracing::info!(connection = %id, "a fulfiller's choices can't be read: {err}");
        let message = match err {
            automation_api::FulfillerError::Refused => "connections.fulfiller.keyRefused",
            _ => "connections.fulfiller.unavailable",
        };
        ApiError::new(ErrorCode::Unavailable, message).into_response()
    };
    let (folders, profiles) =
        match futures_util::future::try_join(fulfiller.root_folders(), fulfiller.quality_profiles()).await {
            Ok(both) => both,
            Err(err) => return unreachable(err),
        };
    Json(FulfillerChoices {
        root_folders: folders
            .into_iter()
            .map(|f| RootFolderView { path: f.path, accessible: f.accessible, free_bytes: f.free_bytes })
            .collect(),
        quality_profiles: profiles.into_iter().map(|p| QualityProfileView { id: p.id, name: p.name }).collect(),
    })
    .into_response()
}
