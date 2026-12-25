//! Radarr's and Sonarr's connections
//! ([automation.md](../../../specs/automation.md#the-api)): the webhook
//! they call, by the connection's own key and without a token; and, for
//! administrators, a connection's webhook address (made again on asking),
//! the root folders and quality profiles it can add titles in, and trying
//! one before it's added.
//!
//! A webhook's body is never read: a call with the right key only marks
//! the connection due a read of its API ([`automation::Hooks`]). An unknown
//! connection or key, or one not as the server makes them, answers 404,
//! the same as no such route.

use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use integrations::Role;
use serde::{Deserialize, Serialize};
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

/// `http://` and the server's own address on the way to connection `id`'s
/// service, on the port it listens on
/// ([`cast::Listening::toward_service`]): `None` when its address can't be
/// read or found, or the server can't be reached there by one.
async fn reached_by(state: &AppState, id: Uuid) -> Option<String> {
    let listening = *state.listening.get()?;
    let info = state.connections.store().get(id).await.ok()??;
    let address = url::Url::parse(info.config.get("address")?.as_str()?.trim()).ok()?;
    let host = address.host_str()?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = address.port_or_known_default()?;
    // A name that doesn't answer soon gives no address, not a wait.
    let found = tokio::time::timeout(std::time::Duration::from_secs(2), tokio::net::lookup_host((host, port)));
    let listening = cast::Listening { address: listening, loopback: true };
    let home = crate::places::home(state);
    // `localhost` may give `::1` first, where a server listening on IPv4
    // alone isn't: each address is tried.
    found.await.ok()?.ok()?.find_map(|service| listening.toward_service(service, &home))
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
        (status = 503, description = "The connection isn't open, the service can't be reached, it's busy or failing, or it refuses the key (`connections.fulfiller.keyRefused`, which waiting doesn't mend)", body = ApiError),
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
    match choices_of(fulfiller.as_ref()).await {
        Ok(choices) => Json(choices).into_response(),
        Err(err) => {
            tracing::info!(connection = %id, "a fulfiller's choices can't be read: {err}");
            unreadable(&err)
        }
    }
}

async fn choices_of(
    fulfiller: &dyn automation_api::Fulfiller,
) -> Result<FulfillerChoices, automation_api::FulfillerError> {
    let (folders, profiles) =
        futures_util::future::try_join(fulfiller.root_folders(), fulfiller.quality_profiles()).await?;
    Ok(FulfillerChoices {
        root_folders: folders
            .into_iter()
            .map(|f| RootFolderView { path: f.path, accessible: f.accessible, free_bytes: f.free_bytes })
            .collect(),
        quality_profiles: profiles.into_iter().map(|p| QualityProfileView { id: p.id, name: p.name }).collect(),
    })
}

/// Why a service's choices can't be read, by its message's key.
fn why_unreadable(err: &automation_api::FulfillerError) -> &'static str {
    match err {
        automation_api::FulfillerError::Refused => "connections.fulfiller.keyRefused",
        automation_api::FulfillerError::Failing(_) => "connections.fulfiller.failing",
        _ => "connections.fulfiller.unavailable",
    }
}

fn unreadable(err: &automation_api::FulfillerError) -> Response {
    ApiError::new(ErrorCode::Unavailable, why_unreadable(err)).into_response()
}

/// A Radarr or Sonarr to try, as typed.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FulfillerTest {
    /// `radarr` or `sonarr`.
    integration: String,
    /// Its settings, as adding it takes them.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    settings: serde_json::Value,
}

/// What a Radarr or Sonarr that answered has.
#[derive(Serialize, ToSchema)]
pub(crate) struct TestedFulfiller {
    /// What opening it found, as adding it answers.
    #[schema(value_type = Vec<Object>)]
    facts: Vec<integrations::Fact>,
    choices: FulfillerChoices,
}

/// "Test" before a Radarr or Sonarr is added: opens it with these settings
/// without keeping anything, and says what it found and what titles can be
/// added in.
#[utoipa::path(
    post,
    path = "/connections/fulfiller/test",
    operation_id = "test_fulfiller",
    tag = "connections",
    request_body = FulfillerTest,
    responses(
        (status = 200, description = "It opened", body = TestedFulfiller),
        (status = 400, description = "The body isn't a test", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A field can't be used, or it didn't open; `details.reason` says why it didn't, as a key the client words, with `details.reason_values`", body = ApiError),
        (status = 503, description = "It opened, but what titles can be added in couldn't be read", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn test(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<FulfillerTest>, JsonRejection>,
) -> Response {
    take!(crate::libraries::admin(&state, &headers).await);
    let Ok(Json(FulfillerTest { integration, settings })) = request else {
        return ApiError::new(ErrorCode::BadRequest, "connections.notAConnection").into_response();
    };
    if !state.connections.registry().get(&integration).is_some_and(|i| i.roles().contains(&Role::Fulfiller)) {
        return ApiError::invalid("integration", "connections.noSuchIntegration").into_response();
    }
    let read = |connection: Arc<dyn integrations::Connection>| async move {
        match automation_api::fulfiller_of(connection.as_ref()) {
            Some(fulfiller) => choices_of(fulfiller.as_ref()).await,
            None => Err(automation_api::FulfillerError::Unavailable("it takes no requests".to_owned())),
        }
    };
    match state.connections.test_reading(&integration, None, settings, read).await {
        Ok((summary, Ok(choices))) => Json(TestedFulfiller { facts: summary.facts, choices }).into_response(),
        Ok((_, Err(err))) => {
            // Not in its own words, which could repeat the key.
            tracing::info!(integration, "a tested fulfiller's choices can't be read: {}", why_unreadable(&err));
            unreadable(&err)
        }
        Err(err) => {
            tracing::info!(integration, "a tested connection didn't open: {err}");
            crate::connections::not_opened(&err)
        }
    }
}
