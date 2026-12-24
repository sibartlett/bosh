//! Personal destinations and administrator policy have separate request
//! types. Neither endpoint accepts message text.
use super::*;
use integrations::Integration;
use notifications::{
    delivery::Outcome,
    notifier::{self, Target},
    routes::{self, ServiceView},
};
use serde_json::json;
use std::sync::{Mutex, PoisonError};

#[utoipa::path(get,path="/notifications/destinations",operation_id="notification_destinations",tag="notifications",
 responses((status=200,description="Available and paused channels",body=Vec<ServiceView>),(status=401,description="Session required",body=ApiError)),extensions(("x-access"=json!("session"))))]
pub(crate) async fn personal(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    Json(take!(routes::services(&state.db, viewer.profile, false).await.map_err(failed))).into_response()
}
#[utoipa::path(get,path="/server/notifications",operation_id="notification_services",tag="notifications",
 responses((status=200,description="Notification services",body=Vec<ServiceView>),(status=403,description="Administration required",body=ApiError)),extensions(("x-access"=json!("admin_session"))))]
pub(crate) async fn admin(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(crate::libraries::admin_watching(&state, &headers).await);
    Json(take!(routes::services(&state.db, viewer.profile, true).await.map_err(failed))).into_response()
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotificationPolicy {
    service: String,
    audience: String,
    origin: Option<String>,
    revision: Option<String>,
    #[serde(default)]
    confirm: bool,
}
#[utoipa::path(put,path="/server/notifications",operation_id="configure_notifications",tag="notifications",request_body=NotificationPolicy,
 responses((status=204,description="Saved"),(status=400,description="Invalid settings",body=ApiError),(status=403,description="Administration required",body=ApiError)),extensions(("x-access"=json!("admin_session"))))]
pub(crate) async fn configure(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<NotificationPolicy>, JsonRejection>,
) -> Response {
    // Saved and opened together even if the browser leaves.
    match tokio::spawn(crate::auth::still_as_asked(apply(state, headers, body))).await {
        Ok(response) => response,
        Err(err) => *failed(err),
    }
}

async fn apply(state: AppState, headers: HeaderMap, body: Result<Json<NotificationPolicy>, JsonRejection>) -> Response {
    let _guard = state.notifier_changes.lock().await;
    take!(crate::libraries::admin(&state, &headers).await);
    let Ok(Json(p)) = body else { return invalid() };
    if !matches!(p.audience.as_str(), "everyone" | "admins" | "off") || (p.service != "ntfy" && p.origin.is_some()) {
        return invalid();
    }
    let integration = match p.service.as_str() {
        "email" => {
            take!(routes::audience(&state.db, &p.audience).await.map_err(failed));
            return StatusCode::NO_CONTENT.into_response();
        }
        id => {
            let Some(service) = notifier::Service::from_id(id) else { return invalid() };
            service
        }
    };
    let store = state.connections.store();
    let mut settings = json!({"audience":p.audience,"revision":state.context.new_id()});
    if p.service == "ntfy" {
        let Some(origin) = p.origin.as_deref().and_then(notifier::origin) else { return invalid() };
        settings["origin"] = json!(origin.as_str());
    }
    let saved = take!(store.first_id(&p.service).await.map_err(failed));
    let result = if let Some(id) = saved {
        let Some(info) = take!(store.get(id).await.map_err(failed)) else { return invalid() };
        if info.config.get("revision").and_then(|v| v.as_str()) != p.revision.as_deref()
            || (info.config.get("origin") != settings.get("origin") && !p.confirm)
        {
            return invalid();
        }
        store.update(id, &integration, &p.service, integration.roles(), settings).await
    } else {
        if p.revision.is_some() {
            return invalid();
        }
        store.create(&integration, &p.service, integration.roles(), settings).await
    };
    let info = take!(result.map_err(failed));
    // DNS may be temporarily unavailable. Keep the connection for health checks.
    let _ = state.connections.open(info.id).await;
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DestinationChange {
    service: String,
    action: String,
    revision: Option<String>,
    target: Option<Target>,
}
#[utoipa::path(post,path="/notifications/destinations",operation_id="change_destination",tag="notifications",request_body=DestinationChange,
 responses((status=204,description="Done"),(status=400,description="Invalid destination",body=ApiError),(status=401,description="Session required",body=ApiError),(status=422,description="The test didn't reach its destination",body=ApiError),(status=429,description="Too many tests",body=ApiError)),extensions(("x-access"=json!("session"))))]
pub(crate) async fn destination(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<DestinationChange>, JsonRejection>,
) -> Response {
    let viewer = with_session!(state, headers);
    change(&state, viewer.profile, false, &headers, body).await
}
#[utoipa::path(post,path="/server/notifications",operation_id="change_shared_destination",tag="notifications",request_body=DestinationChange,
 responses((status=204,description="Done"),(status=400,description="Invalid destination",body=ApiError),(status=403,description="Administration required",body=ApiError),(status=422,description="The test didn't reach its destination",body=ApiError),(status=429,description="Too many tests",body=ApiError)),extensions(("x-access"=json!("admin_session"))))]
pub(crate) async fn shared(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<DestinationChange>, JsonRejection>,
) -> Response {
    let viewer = take!(crate::libraries::admin(&state, &headers).await);
    change(&state, viewer.profile, true, &headers, body).await
}

async fn change(
    state: &AppState,
    profile: Uuid,
    shared: bool,
    headers: &HeaderMap,
    body: Result<Json<DestinationChange>, JsonRejection>,
) -> Response {
    let Ok(Json(p)) = body else { return invalid() };
    let owner = (!shared).then_some(profile);
    let service = p.service.as_str();
    if notifier::Service::from_id(service).is_none()
        && !(service == "email" && !shared && p.action == "test" && p.target.is_none())
    {
        return invalid();
    }
    let views = take!(routes::services(&state.db, profile, shared).await.map_err(failed));
    let Some(view) = views.iter().find(|v| v.service == service) else { return invalid() };
    if p.revision != view.revision {
        return invalid();
    }
    if p.action == "remove" && p.target.is_none() {
        if !take!(
            routes::save(&state.db, &state.connections, profile, shared, service, p.revision.as_deref(), None)
                .await
                .map_err(failed)
        ) {
            return invalid();
        }
        return StatusCode::NO_CONTENT.into_response();
    }
    if view.paused
        || p.target.as_ref().is_some_and(|t| !t.valid(service))
        || !(p.action == "test" || p.action == "save" && p.target.is_some())
    {
        return invalid();
    }
    let source = Source::Test { profile, headers, revision: p.revision.as_deref() };
    if p.action == "test" || shared {
        take!(reserve_test(state, profile).await);
        let language = crate::language::server_language(state).await;
        let title = i18n::t(language, "notifications.story.test");
        let outcome = if let Some(target) = &p.target {
            let Some(id) = take!(state.connections.store().first_id(service).await.map_err(failed)) else {
                return invalid();
            };
            target
                .send(
                    &state.connections,
                    id,
                    service,
                    view.origin.as_deref(),
                    &title,
                    source.allowed(state, owner, service),
                )
                .await
        } else {
            take!(deliver(state, owner, service, source, language, title, String::new()).await.map_err(failed))
        };
        match outcome {
            Outcome::Delivered => {}
            Outcome::Later(wait) => return too_many(wait),
            _ => return ApiError::new(ErrorCode::Invalid, "notifications.deliveryFailed").into_response(),
        }
        if p.target.is_none() && service != "email" {
            take!(routes::works(&state.db, service, owner).await.map_err(failed));
        }
    }
    if p.action == "save" && !source.allowed(state, owner, service).await {
        return invalid();
    }
    if p.action == "save"
        && !take!(
            routes::save(
                &state.db,
                &state.connections,
                profile,
                shared,
                service,
                p.revision.as_deref(),
                p.target.as_ref()
            )
            .await
            .map_err(failed)
        )
    {
        return invalid();
    }
    StatusCode::NO_CONTENT.into_response()
}

/// How long an email waits once its address has had a day's worth.
const EMAILS_FULL: Duration = Duration::from_secs(20 * 60);

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Queued(&'a Story),
    Test { profile: Uuid, headers: &'a HeaderMap, revision: Option<&'a str> },
}

impl Source<'_> {
    async fn allowed(self, state: &AppState, owner: Option<Uuid>, service: &str) -> bool {
        match self {
            Self::Queued(story) => match owner {
                Some(id) => {
                    inbox::recipient(&state.db, id).await.ok().flatten().is_some_and(|who| who.may_send(story, service))
                }
                None => true,
            },
            Self::Test { profile, headers, revision } => {
                let shared = owner.is_none();
                let actor = if shared {
                    crate::libraries::admin(state, headers).await.map(|v| v.profile)
                } else {
                    crate::auth::session(state, headers).await.map(|v| v.profile)
                };
                actor.is_ok_and(|id| id == profile)
                    && routes::services(&state.db, profile, shared).await.is_ok_and(|views| {
                        views.iter().any(|v| v.service == service && !v.paused && v.revision.as_deref() == revision)
                    })
            }
        }
    }
}

pub(super) async fn deliver(
    state: &AppState,
    owner: Option<Uuid>,
    service: &str,
    source: Source<'_>,
    language: &str,
    title: String,
    body: String,
) -> Result<Outcome, db::DbError> {
    let test = !matches!(source, Source::Queued(story) if story.kind != "test");
    let story = match source {
        Source::Queued(story) => Some(story.id),
        Source::Test { .. } => None,
    };
    let Some(route) = routes::resolve(&state.db, &state.connections, owner, service, story).await? else {
        return Ok(Outcome::Dropped);
    };
    let allowed = async {
        source.allowed(state, owner, service).await
            && routes::resolve(&state.db, &state.connections, owner, service, story).await.ok().flatten().as_ref()
                == Some(&route)
    };
    if let (Some(profile), Some(address)) = (owner, route.address.as_deref()) {
        // Counted only once the mail server's own limits have let it through.
        let counted = Mutex::new(Ok(true));
        let allowed = async {
            if !allowed.await {
                return false;
            }
            let room = routes::reserve_email(&state.db, address, state.context.now_ms(), test).await;
            let sends = matches!(room, Ok(true));
            *counted.lock().unwrap_or_else(PoisonError::into_inner) = room;
            sends
        };
        let notice = smtp::Template::Notice { title, body };
        let sent = state.mail.send_if(profile, address, language, notice, allowed).await;
        if !counted.into_inner().unwrap_or_else(PoisonError::into_inner)? {
            return Ok(Outcome::Later(EMAILS_FULL));
        }
        return Ok(match sent {
            Ok(()) => Outcome::Delivered,
            Err(smtp::Failure::Limited) => Outcome::Later(smtp::LIMITED_FOR),
            Err(smtp::Failure::Unconfirmed) => Outcome::GivenUp,
            Err(_) => Outcome::Failed,
        });
    }
    let Some(target) = &route.target else { return Ok(Outcome::Failed) };
    let text = format!("{title}\n{body}");
    let outcome = target.send(&state.connections, route.id, service, route.origin.as_deref(), &text, allowed).await;
    // Replaced while it was sent: the old one's failure isn't the new one's.
    if story.is_some()
        && outcome == Outcome::Failed
        && routes::resolve(&state.db, &state.connections, owner, service, story).await?.is_some_and(|now| now != route)
    {
        return Ok(Outcome::Later(Duration::ZERO));
    }
    Ok(outcome)
}
