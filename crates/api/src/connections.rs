//! Connections ([integrations.md](../../../specs/integrations.md)): for
//! administrators, the integrations this build has, and the connections
//! with their health; adding one or changing it (opened at once, as "Test"
//! does, and kept only if it opens), and removing one. Secrets are never
//! sent back: only which are set, and their last four characters. So far
//! for TMDB's key; the integrations' settings' forms come with the other
//! connections.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::collections::BTreeMap;
use std::sync::Arc;

use i18n::Text;
use integrations::{ConnectionInfo, Connections, Health, Integration, OpenFailed, Role, SettingsError, StoreError};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::set_by::SetBy;
use crate::{AppState, Viewer};

/// A connection, never with its secrets' values.
#[derive(Serialize, ToSchema)]
pub(crate) struct ConnectionView {
    id: Uuid,
    /// The integration it's of: `local`, `tmdb`.
    integration: String,
    name: String,
    /// The roles it takes: `source`, `metadata_provider`…
    roles: Vec<String>,
    /// Its settings that aren't secret.
    #[schema(value_type = Object)]
    config: serde_json::Map<String, serde_json::Value>,
    /// The names of the secrets it has saved.
    secrets_set: Vec<String>,
    /// The last four characters of the secrets its integration marks as
    /// shown by their ending (TMDB's key), by name, so people can tell
    /// which they set; none for a short one, and none of any other secret.
    secret_endings: BTreeMap<String, String>,
    health: Option<HealthView>,
    /// What sets it outside Settings, which then can't change or remove
    /// it; none when Settings does.
    set_by: Option<SetBy>,
    /// When its name or settings were last saved, though as they were:
    /// milliseconds since 1970. The same as before, nobody saved it since.
    /// 0 for one the server's environment sets.
    updated: i64,
}

/// How a connection is.
#[derive(Serialize, ToSchema)]
pub(crate) struct HealthView {
    /// `online`, `degraded` or `offline`.
    state: &'static str,
    /// Why it isn't online, as a key the client words (`cant_connect`,
    /// `tmdb.key_refused`, `rate_limited`…).
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// What goes in the reason's words, by name (`rate_limited`'s
    /// `seconds`); none when it has nothing.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    reason_values: BTreeMap<String, String>,
}

impl HealthView {
    fn new(health: Health) -> Self {
        let (state, reason) = match health {
            Health::Online => return Self { state: "online", reason: None, reason_values: BTreeMap::new() },
            Health::Degraded { reason } => ("degraded", reason),
            Health::Offline { reason, .. } => ("offline", reason),
        };
        // The last check may predate DNS recovery. The connection still
        // needs its own retry before we can call it online.
        if reason.key == "dns_down" && !integrations::outside::dns_down() {
            return Self { state, reason: None, reason_values: BTreeMap::new() };
        }
        Self { state, reason: Some(reason.key), reason_values: reason.values }
    }
}

/// Why a connection didn't open, for an error's `details`: `reason`, a key
/// the client words, and `reason_values`, what goes in its words, when it
/// has any.
fn why_not_open(err: &OpenFailed) -> serde_json::Value {
    let (key, values) = match err {
        OpenFailed::Open(open) => (open.reason.key.clone(), open.reason.values.clone()),
        _ => ("cant_connect".to_owned(), BTreeMap::new()),
    };
    if values.is_empty() {
        serde_json::json!({ "reason": key })
    } else {
        serde_json::json!({ "reason": key, "reason_values": values })
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ConnectionList {
    items: Vec<ConnectionView>,
    /// The last failed name lookup also failed for a known internet name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    dns_down: bool,
}

fn role_name(role: Role) -> String {
    match serde_json::to_value(role) {
        Ok(serde_json::Value::String(name)) => name,
        _ => String::new(),
    }
}

async fn view(state: &AppState, language: Lang, info: ConnectionInfo) -> ConnectionView {
    let shown = state.connections.registry().get(&info.integration).map(|i| i.secrets_shown_by_ending()).unwrap_or(&[]);
    let secret_endings = state.connections.store().secret_endings(info.id, shown).await.unwrap_or_else(|err| {
        tracing::warn!(connection = %info.id, "a connection's secrets can't be read: {err}");
        BTreeMap::new()
    });
    ConnectionView {
        secret_endings,
        health: state.connections.health().get(info.id).map(HealthView::new),
        id: info.id,
        // This computer's and the mail server's are the server's own, not
        // typed: said in the request's language.
        name: match info.integration.as_str() {
            "local" => language.t("connections.thisComputer"),
            smtp::ID => language.t("connections.mailServer"),
            // Added by the server under its id: with its key, or the
            // environment's.
            "tmdb" if info.name == "tmdb" => "TMDB".to_owned(),
            _ => info.name,
        },
        integration: info.integration,
        roles: info.roles.into_iter().map(role_name).collect(),
        config: info.config,
        secrets_set: info.secrets_set,
        set_by: info.configured.then_some(SetBy::Environment),
        updated: info.updated,
    }
}

/// The connections to what's outside the server, by name.
#[utoipa::path(
    get,
    path = "/connections",
    operation_id = "list_connections",
    tag = "connections",
    responses(
        (status = 200, description = "The connections", body = ConnectionList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, language: Lang, headers: HeaderMap) -> Response {
    if let Err(response) = crate::libraries::admin_watching(&state, &headers).await {
        return *response;
    }
    match state.connections.store().list().await {
        Ok(infos) => {
            let mut items = Vec::with_capacity(infos.len());
            for info in infos {
                items.push(view(&state, language, info).await);
            }
            Json(ConnectionList { items, dns_down: integrations::outside::dns_down() }).into_response()
        }
        Err(err) => internal(&err),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct NewConnectionRequest {
    /// The integration: `tmdb`.
    integration: String,
    /// As administrators see it; the integration's id if not sent. The mail
    /// server takes none.
    name: Option<String>,
    /// Its settings, secrets included (a secret is never sent back); none
    /// if not sent.
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    settings: Option<serde_json::Value>,
}

/// A connection added: what it is, and what opening it found.
#[derive(Serialize, ToSchema)]
pub(crate) struct AddedConnection {
    connection: ConnectionView,
    /// What opening it found, as keys with values that the client words
    /// (`tmdb.key` with `which`: `own` or `project`).
    #[schema(value_type = Vec<Object>)]
    facts: Vec<integrations::Fact>,
}

/// Adds a connection, taking every role its integration offers, and opens
/// it: one that doesn't open (a key refused, a service that can't be
/// reached) isn't kept, and the answer says why. A metadata provider starts
/// matching what's waiting in the libraries. Once asked, it's added and
/// opened whether or not the client waits for the answer.
#[utoipa::path(
    post,
    path = "/connections",
    operation_id = "add_connection",
    tag = "connections",
    request_body = NewConnectionRequest,
    responses(
        (status = 201, description = "Added and open", body = AddedConnection),
        (status = 400, description = "The body isn't a connection", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 409, description = "There's a mail server already, or the server's environment sets it", body = ApiError),
        (status = 422, description = "A field can't be used, or it didn't open; `details.reason` says why it didn't, as a key the client words, with `details.reason_values`", body = ApiError),
        (status = 429, description = "Too many tests of a mail server; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    request: Result<Json<NewConnectionRequest>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "connections.notAConnection").into_response();
    };
    // This computer's connection is the server's own, made once.
    let integration = match state.connections.registry().get(&request.integration) {
        Some(integration)
            if integration.id() != "local" && notifications::notifier::Service::from_id(integration.id()).is_none() =>
        {
            integration.clone()
        }
        _ => return invalid("integration", "connections.noSuchIntegration"),
    };
    if state.connections.store().configured(integration.id()).is_some() {
        return set_by_environment();
    }
    if integration.id() == smtp::ID {
        if request.name.is_some() {
            return invalid("name", "connections.mailServersName");
        }
        return mail(state, language, viewer.account, None, request.settings).await;
    }
    let name = request.name.unwrap_or_else(|| integration.id().to_owned());
    let settings = request.settings.unwrap_or_else(|| serde_json::json!({}));
    // Saved, opened, and removed if it doesn't open, in a task of its own,
    // so a request dropped meanwhile (the client gone, the time limit)
    // never leaves one saved that didn't open.
    let adding = tokio::spawn({
        let (connections, jobs) = (state.connections.clone(), state.jobs.clone());
        async move {
            let added = add_and_open(&connections, integration, &name, settings).await?;
            if added.0.roles.contains(&Role::MetadataProvider)
                && let Err(err) = metadata::queue_all(&jobs, jobs::Class::Waiting).await
            {
                tracing::error!("matching can't be queued: {err}");
            }
            Ok::<_, Box<Response>>(added)
        }
    });
    let (info, summary) = match adding.await {
        Ok(Ok(added)) => added,
        Ok(Err(response)) => return *response,
        Err(err) => {
            tracing::error!("adding a connection failed: {err}");
            return ApiError::new(ErrorCode::Internal, "connections.notAdded").into_response();
        }
    };
    // A guide (XMLTV, Schedules Direct) is Live TV's at once, and read now,
    // rather than at the next due check: Settings → Live TV lists it as added.
    if info.roles.contains(&Role::GuideSource)
        && let Some(live) = state.live.get()
    {
        match live.adopt().await {
            Ok(_) => {
                if let Err(err) = state.jobs.queue(live::GUIDE, &info.id.to_string(), jobs::Class::Waiting, true).await
                {
                    tracing::warn!("a new guide's first read can't be queued: {err}");
                }
            }
            Err(err) => tracing::warn!("a new guide isn't taken up yet: {err}"),
        }
    }
    let added = AddedConnection { connection: view(&state, language, info).await, facts: summary.facts };
    (StatusCode::CREATED, Json(added)).into_response()
}

/// Saves a connection of `integration` and opens it; one that doesn't open
/// is removed, and the answer says why.
pub(crate) async fn add_and_open(
    connections: &Connections,
    integration: Arc<dyn Integration>,
    name: &str,
    settings: serde_json::Value,
) -> Result<(ConnectionInfo, integrations::Summary), Box<Response>> {
    let roles = integration.roles();
    let info = match connections.store().create(integration.as_ref(), name, roles, settings).await {
        Ok(info) => info,
        Err(StoreError::Name) => return Err(Box::new(invalid("name", name_length()))),
        Err(StoreError::Settings(err)) => {
            return Err(Box::new(invalid("settings", settings_refused(&err))));
        }
        Err(err) => return Err(Box::new(internal(&err))),
    };
    match connections.open(info.id).await {
        Ok(summary) => Ok((info, summary)),
        Err(err) => {
            let reason = why_not_open(&err);
            tracing::info!(connection = %info.id, integration = info.integration, "a new connection didn't open: {err}");
            // Gone from the store first, so no open that starts after can
            // find it; closing then lets go of any still opening.
            // One that can't be deleted stays saved, offline and retried.
            match connections.store().delete(info.id).await {
                Ok(_) => {
                    connections.close(info.id).await;
                    connections.remove_cache(info.id).await;
                }
                Err(err) => {
                    tracing::error!(connection = %info.id, "a connection that didn't open can't be removed: {err}");
                }
            }
            Err(Box::new(
                ApiError::new(ErrorCode::Invalid, "connections.didntOpen").with_details(reason).into_response(),
            ))
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectionChangeRequest {
    /// As administrators see it; kept if not sent. The mail server takes
    /// none.
    name: Option<String>,
    /// Its settings. One not sent keeps its value, and one sent as null is
    /// removed (TMDB then uses the project's key, where the build has
    /// one).
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    settings: Option<serde_json::Value>,
}

/// Changes a connection, and opens it with the change, as "Test" does: one
/// that doesn't open goes back to what it had, and the answer says why.
/// For SMTP, omit settings to test the saved connection without sending
/// mail. Replacement requires every setting, including both credentials.
#[utoipa::path(
    patch,
    path = "/connections/{id}",
    operation_id = "change_connection",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The connection's id")),
    request_body = ConnectionChangeRequest,
    responses(
        (status = 200, description = "Changed and open", body = AddedConnection),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such connection", body = ApiError),
        (status = 409, description = "It's this computer's, which doesn't change, a mail server replaced meanwhile, or one the server's environment sets", body = ApiError),
        (status = 422, description = "A field can't be used, or it didn't open; `details.reason` says why it didn't, as a key the client words, with `details.reason_values`", body = ApiError),
        (status = 429, description = "Too many tests of a mail server; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<ConnectionChangeRequest>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "connections.notAChange").into_response();
    };
    match state.connections.store().get(id).await {
        Ok(Some(info)) if notifications::notifier::Service::from_id(&info.integration).is_some() => {
            return invalid("integration", "connections.noSuchIntegration");
        }
        Ok(Some(info)) if info.integration == "local" => {
            return ApiError::new(ErrorCode::Conflict, "connections.thisComputersDoesntChange").into_response();
        }
        Ok(Some(info)) if info.configured && (request.settings.is_some() || request.name.is_some()) => {
            return set_by_environment();
        }
        Ok(Some(info)) if info.integration == smtp::ID => {
            if request.name.is_some() {
                return invalid("name", "connections.mailServersName");
            }
            return mail(state, language, viewer.account, Some(id), request.settings).await;
        }
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let settings = request.settings.unwrap_or_else(|| serde_json::json!({}));
    let nothing_sent = request.name.is_none() && settings == serde_json::json!({});
    // In a task of its own, as adding is: a request dropped meanwhile never
    // leaves a change saved that didn't open.
    let changing = tokio::spawn({
        let (connections, jobs) = (state.connections.clone(), state.jobs.clone());
        async move {
            let changed = connections.change(id, request.name.as_deref(), settings).await;
            if let Ok((info, _)) = &changed
                && info.roles.contains(&Role::MetadataProvider)
                && let Err(err) = metadata::queue_all(&jobs, jobs::Class::Waiting).await
            {
                tracing::error!("matching can't be queued: {err}");
            }
            changed
        }
    });
    match changing.await {
        Ok(Ok((info, summary))) => {
            Json(AddedConnection { connection: view(&state, language, info).await, facts: summary.facts })
                .into_response()
        }
        Ok(Err(OpenFailed::NotFound)) => ApiError::not_found().into_response(),
        Ok(Err(OpenFailed::Store(StoreError::Name))) => invalid("name", name_length()),
        Ok(Err(OpenFailed::Store(StoreError::Settings(err)))) => invalid("settings", settings_refused(&err)),
        Ok(Err(OpenFailed::Store(err))) => internal(&err),
        Ok(Err(err)) => {
            let reason = why_not_open(&err);
            tracing::info!(connection = %id, "a changed connection didn't open: {err}");
            let words = if nothing_sent { "connections.didntOpen" } else { "connections.changeDidntOpen" };
            ApiError::new(ErrorCode::Invalid, words).with_details(reason).into_response()
        }
        Err(err) => {
            tracing::error!("changing a connection failed: {err}");
            ApiError::new(ErrorCode::Internal, "connections.notChanged").into_response()
        }
    }
}

/// An integration this build has: a kind of connection.
#[derive(Serialize, ToSchema)]
pub(crate) struct IntegrationView {
    /// `local`, `tmdb`…
    id: &'static str,
    /// The roles its connections take.
    roles: Vec<String>,
    /// The secrets this build carries for it, by name (TMDB's project key:
    /// `api_key`), used when a connection has none of its own. Never their
    /// values.
    built_in: Vec<&'static str>,
    /// Its connections' settings as JSON Schema, secrets marked
    /// `"writeOnly": true`, with each `title` and `description` in the
    /// request's language: what a connection's form is drawn from.
    #[schema(value_type = Object)]
    settings_schema: serde_json::Value,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct IntegrationList {
    items: Vec<IntegrationView>,
}

/// The integrations this build has, and the secrets it carries for them.
#[utoipa::path(
    get,
    path = "/integrations",
    operation_id = "list_integrations",
    tag = "connections",
    responses(
        (status = 200, description = "The integrations", body = IntegrationList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn integrations(State(state): State<AppState>, language: Lang, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let mut items: Vec<IntegrationView> = state
        .connections
        .registry()
        .all()
        .map(|integration| IntegrationView {
            id: integration.id(),
            roles: integration.roles().iter().copied().map(role_name).collect(),
            built_in: integration.built_in_secrets(),
            settings_schema: worded(integration.config_schema().to_value(), language),
        })
        .collect();
    items.sort_by_key(|i| i.id);
    Json(IntegrationList { items }).into_response()
}

/// `schema`, an integration's, with each `title` and `description` (keys of
/// the catalogs) in `language`'s words; one that isn't a key stays as it is.
fn worded(schema: serde_json::Value, language: Lang) -> serde_json::Value {
    match schema {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(name, value)| match value {
                    serde_json::Value::String(key) if name == "title" || name == "description" => {
                        let words = language.t(&key);
                        (name, serde_json::Value::String(words))
                    }
                    other => (name, worded(other, language)),
                })
                .collect(),
        ),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(|item| worded(item, language)).collect())
        }
        other => other,
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct RemoveQuery {
    /// The connection's `updated`, to remove it only if nobody saved it
    /// since and no library sends its requests to it.
    updated: Option<i64>,
}

/// Removes a connection and its secrets. This computer's connection is the
/// server's own, and stays.
#[utoipa::path(
    delete,
    path = "/connections/{id}",
    operation_id = "remove_connection",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The connection's id"), RemoveQuery),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such connection", body = ApiError),
        (status = 409, description = "It's this computer's, which stays, the server's environment sets it, or it was saved since `updated` or a library sends its requests to it", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<RemoveQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Query(RemoveQuery { updated })) = query else {
        return crate::paging::bad_query();
    };
    match state.connections.store().get(id).await {
        Ok(Some(info)) if notifications::notifier::Service::from_id(&info.integration).is_some() => {
            return invalid("integration", "connections.noSuchIntegration");
        }
        Ok(Some(info)) if info.integration == "local" => {
            return ApiError::new(ErrorCode::Conflict, "connections.thisComputersStays").into_response();
        }
        Ok(Some(info)) if info.configured => return set_by_environment(),
        Ok(Some(info)) if updated.is_some_and(|updated| updated != info.updated) => return saved_since(),
        Ok(Some(info)) if info.integration == smtp::ID => {
            return match tokio::spawn(async move { state.mail.disconnect(id).await }).await {
                Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
                // Replaced or disconnected since it was read.
                Ok(Err(smtp::Failure::Unavailable)) => ApiError::not_found().into_response(),
                Ok(Err(e)) => mail_failure(e),
                Err(err) => mail_stopped(&err),
            };
        }
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    if updated.is_some() {
        match state.catalog.import_targets().await {
            Ok(targets) if targets.iter().any(|(_, target)| target.connection == id) => return saved_since(),
            Ok(_) => {}
            Err(err) => {
                return internal_error!("connections.unreadable", "the libraries' import targets can't be read: {err}");
            }
        }
    }
    // Gone from the store first, so no open that starts after can find it;
    // closing then lets go of any still opening.
    // One that can't be deleted stays open.
    match state.connections.store().delete_as_saved(id, updated).await {
        Ok(true) => {
            state.connections.close(id).await;
            state.connections.remove_cache(id).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => {
            state.connections.close(id).await;
            ApiError::not_found().into_response()
        }
        Err(StoreError::SavedSince) => saved_since(),
        Err(err) => internal(&err),
    }
}

/// Not removed, as it isn't as it was: saved, or sent requests, since.
fn saved_since() -> Response {
    ApiError::new(ErrorCode::Conflict, "connections.notChanged").into_response()
}

// Finish the store write and live connection swap together even if the browser leaves.
async fn mail(
    state: AppState,
    language: Lang,
    admin: Uuid,
    id: Option<Uuid>,
    settings: Option<serde_json::Value>,
) -> Response {
    let task = tokio::spawn(async move {
        let info = state.mail.configure(admin, id, settings).await?;
        Ok::<_, smtp::Failure>(AddedConnection { connection: view(&state, language, info).await, facts: vec![] })
    });
    match task.await {
        Ok(Ok(answer)) => {
            (if id.is_some() { StatusCode::OK } else { StatusCode::CREATED }, Json(answer)).into_response()
        }
        Ok(Err(e)) => mail_failure(e),
        Err(err) => mail_stopped(&err),
    }
}

fn mail_failure(e: smtp::Failure) -> Response {
    use smtp::Failure;
    let code = match e {
        Failure::Storage => ErrorCode::Internal,
        Failure::Limited => ErrorCode::TooManyRequests,
        Failure::AlreadyConnected | Failure::Unavailable => ErrorCode::Conflict,
        _ => ErrorCode::Invalid,
    };
    let mut response =
        ApiError::new(code, "mail.failed").with_details(serde_json::json!({"reason":e.reason().key})).into_response();
    if e == Failure::Limited {
        response.headers_mut().insert(axum::http::header::RETRY_AFTER, smtp::LIMITED_FOR.as_secs().into());
    }
    response
}

fn mail_stopped(err: &tokio::task::JoinError) -> Response {
    tracing::error!("changing the mail server failed: {err}");
    mail_failure(smtp::Failure::Storage)
}

fn set_by_environment() -> Response {
    ApiError::new(ErrorCode::Conflict, "connections.setByEnvironment").into_response()
}

async fn admin(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    crate::libraries::admin(state, headers).await
}

fn invalid(field: &'static str, why: impl Into<Text>) -> Response {
    ApiError::invalid(field, why).into_response()
}

fn name_length() -> Text {
    Text::new("connections.nameLength").with("most", integrations::NAME_AT_MOST)
}

/// JSON Schema's types, as `SettingsError::WrongType` gives them ("string
/// or null"), for people.
fn types(expected: &str) -> Text {
    expected
        .split(" or ")
        .map(|name| match name {
            "string" => Text::new("connections.settings.types.string"),
            "number" => Text::new("connections.settings.types.number"),
            "integer" => Text::new("connections.settings.types.integer"),
            "boolean" => Text::new("connections.settings.types.boolean"),
            "null" => Text::new("connections.settings.types.null"),
            "object" => Text::new("connections.settings.types.object"),
            "array" => Text::new("connections.settings.types.array"),
            // A type JSON Schema hasn't: shown as it's named.
            other => Text::new("connections.settings.types.other").with("name", other),
        })
        .reduce(|one, other| Text::new("connections.settings.either").with_words("one", one).with_words("other", other))
        // `split` always gives one.
        .unwrap_or_else(|| Text::new("connections.settings.types.other").with("name", expected))
}

/// Why settings are refused, for people.
fn settings_refused(err: &SettingsError) -> Text {
    match err {
        SettingsError::NotAnObject => Text::new("connections.settings.notAnObject"),
        SettingsError::Unknown(name) => Text::new("connections.settings.unknown").with("name", name),
        SettingsError::Missing(name) => Text::new("connections.settings.missing").with("name", name),
        SettingsError::WrongType { name, expected } => {
            Text::new("connections.settings.wrongType").with("name", name).with_words("expected", types(expected))
        }
        SettingsError::SecretNotText(name) => Text::new("connections.settings.secretNotText").with("name", name),
    }
}

fn internal(err: &StoreError) -> Response {
    unreadable(err)
}

/// The connections can't be read or written.
pub(crate) fn unreadable(err: &StoreError) -> Response {
    internal_error!("connections.unreadable", "the connections can't be read or written: {err}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_comes_with_what_goes_in_its_words() {
        let limited = Health::Degraded { reason: integrations::Reason::new("rate_limited").with("seconds", "30") };
        let view = serde_json::to_value(HealthView::new(limited)).unwrap_or_default();
        assert_eq!(
            view,
            serde_json::json!({ "state": "degraded", "reason": "rate_limited", "reason_values": { "seconds": "30" } })
        );
        let online = serde_json::to_value(HealthView::new(Health::Online)).unwrap_or_default();
        assert_eq!(online, serde_json::json!({ "state": "online" }));
    }

    #[test]
    fn a_connection_awaiting_retry_doesnt_report_a_past_dns_outage() {
        let health = Health::offline(integrations::Reason::new("dns_down"));
        let view = serde_json::to_value(HealthView::new(health)).unwrap_or_default();
        assert_eq!(view, serde_json::json!({ "state": "offline" }));
    }

    #[test]
    fn a_schemas_titles_and_descriptions_are_worded() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "api_key": { "title": "connections.integrations.tmdb.apiKey", "description": "not a key" },
                "title": { "type": "string" },
            },
        });
        let worded = worded(schema, Lang("en"));
        assert_eq!(worded["properties"]["api_key"]["title"], "API key");
        assert_eq!(worded["properties"]["api_key"]["description"], "not a key", "words that aren't a key stay");
        assert_eq!(worded["properties"]["title"], serde_json::json!({ "type": "string" }), "a setting called title");
    }
}
