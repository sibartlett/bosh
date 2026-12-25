//! Profile history, choices and fixed test messages (notifications.md).
//! The stream carries only an invalidation: a replay after losing access
//! must not reveal an old story.

use axum::{
    Json,
    extract::{
        Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use notifications::inbox::{self, Channels, Incoming, Preferences, Recipient, Story};
use notifications::updates::{self, Updates};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    AppState, Audience, Event, EventType,
    error::{ApiError, ErrorCode},
    paging,
};

pub(crate) mod episodes;
pub(crate) mod services;
pub(crate) mod worker;
pub(crate) use worker::Watch;

fn failed(err: impl std::fmt::Display) -> Box<Response> {
    Box::new(internal_error!("notifications.unreadable", "notifications can't be read or written: {err}"))
}

fn invalid() -> Response {
    ApiError::new(ErrorCode::BadRequest, "notifications.invalid").into_response()
}

fn changed(state: &AppState, profile: Uuid) {
    state.hub.publish(Event::new(EventType::Notification, Audience::Profile(profile), Default::default()));
}

async fn recipient(state: &AppState, profile: Uuid) -> Result<Recipient, Box<Response>> {
    inbox::recipient(&state.db, profile)
        .await
        .map_err(failed)?
        .filter(|r| !r.disabled)
        .ok_or_else(|| Box::new(ApiError::unauthorized().into_response()))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in=Query)]
pub(crate) struct HistoryQuery {
    limit: Option<i64>,
    after: Option<String>,
    unread: Option<bool>,
}

#[derive(Serialize, ToSchema)]
struct Subject {
    #[serde(rename = "type")]
    category: &'static str,
    id: Uuid,
}

#[derive(Serialize, ToSchema)]
struct Notice {
    id: i64,
    kind: String,
    created_at: String,
    title: String,
    body: String,
    subject: Option<Subject>,
    link: String,
    read: bool,
    count: i64,
    push_failed: bool,
    delivery_failures: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Page {
    items: Vec<Notice>,
    next: Option<String>,
    unread: usize,
    /// Pass to /read as through, even when more pages follow.
    cutoff: i64,
}

fn story_key(event: &str) -> &'static str {
    match event {
        "test" => "notifications.story.test",
        "new_sign_in" => "notifications.story.new_sign_in",
        "password_changed" => "notifications.story.password_changed",
        "signed_out" => "notifications.story.signed_out",
        "disabled" => "notifications.story.disabled",
        "passkey_added" => "notifications.story.passkey_added",
        "passkey_removed" => "notifications.story.passkey_removed",
        "two_step_on" => "notifications.story.two_step_on",
        "two_step_off" => "notifications.story.two_step_off",
        "recovery_codes" => "notifications.story.recovery_codes",
        "app_password" => "notifications.story.app_password",
        "requests" => "notifications.story.requests",
        "download_ready" => "notifications.story.download_ready",
        "copy_gone" => "notifications.story.copy_gone",
        "conversion" => "notifications.story.conversion",
        "list_available" => "notifications.story.list_available",
        "move_finished" => "notifications.story.move_finished",
        "move_stopped" => "notifications.story.move_stopped",
        "new_administrator" => "notifications.story.new_administrator",
        "invitation_used" => "notifications.story.invitation_used",
        "scan_problems" => "notifications.story.scan_problems",
        "both" => "notifications.story.both",
        "away_unreachable" => "notifications.story.away_unreachable",
        "backup_failed" => "notifications.story.backup_failed",
        "disk_low" => "notifications.story.disk_low",
        "connection_unhealthy" => "notifications.story.connection_unhealthy",
        "location_offline" => "notifications.story.location_offline",
        "transcoder_down" => "notifications.story.transcoder_down",
        "account_attacked" => "notifications.story.account_attacked",
        "update_available" => "notifications.story.update_available",
        "recovered" => "notifications.story.recovered",
        _ => "notifications.pushTitle",
    }
}

fn sign_in_body(
    state: &AppState,
    sign_in: &accounts::NewSignIn,
    language: &'static str,
    zone: &context::Zone,
) -> String {
    let device = match &sign_in.device {
        accounts::SignInDevice::Browser(agent) => {
            let (browser, system) = crate::history::browser_and_system(agent);
            crate::history::browser_words(browser, system, language)
        }
        accounts::SignInDevice::App(app) if app.is_empty() => i18n::t(language, "notifications.unknownApp"),
        accounts::SignInDevice::App(app) => app.clone(),
    };
    // As a named proxy that gave no client address leaves it.
    let unknown = sign_in.address.parse::<std::net::IpAddr>().map_or(true, |ip| ip == proxies::UNKNOWN_CLIENT);
    let place = if sign_in.path_home.is_none() && unknown {
        "notifications.unknownPlace"
    } else if crate::household::on_home_network(&crate::places::home(state), &sign_in.address, sign_in.path_home) {
        "notifications.home"
    } else {
        "notifications.away"
    };
    i18n::t_with(
        language,
        "notifications.signIn",
        &[("device", &device), ("place", &i18n::t(language, place)), ("time", &zone.written(sign_in.at))],
    )
}

/// Leaves room in a push message, an email's subject and a Discord message.
pub const NAME_AT_MOST: usize = 100;

/// A title as one short line, or none if it has no words yet.
pub fn short_name(title: &str) -> Option<String> {
    let words: Vec<_> = title.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    let name = words.join(" ");
    match name.char_indices().nth(NAME_AT_MOST) {
        Some((end, _)) => Some(format!("{}…", name[..end].trim_end())),
        None => (!name.is_empty()).then_some(name),
    }
}

/// Whether a story is of a connection looked after in Automation, as Radarr
/// and Sonarr are. One since removed isn't known.
async fn automated(state: &AppState, story: &Story) -> bool {
    let Some(id) = story.subject.filter(|_| story.kind == "connection_unhealthy") else { return false };
    let found = state.connections.store().get(id).await;
    found.ok().flatten().is_some_and(|connection| connection.roles.contains(&integrations::Role::Fulfiller))
}

/// `automated` says where a connection's opens, `work` is its title and `run`
/// its episodes in words, both only as the profile told may see them.
fn render(
    state: &AppState,
    story: &Story,
    language: &'static str,
    zone: &context::Zone,
    automated: bool,
    work: Option<&str>,
    run: Option<String>,
) -> Notice {
    let kind = story.kind.as_str();
    let sign_in =
        (kind == "security").then(|| serde_json::from_str::<accounts::NewSignIn>(&story.detail).ok()).flatten();
    let app = story.detail == "app_password"
        || sign_in.as_ref().is_some_and(|s| matches!(s.device, accounts::SignInDevice::App(_)));
    let (category, path) = match kind {
        "security" if app => ("account", "/account/apps"),
        "security" => ("account", "/account/sessions"),
        "download_ready" => ("device", "/downloads"),
        "move_finished" if story.detail == "finished" => ("move", "/settings/moving-in/report"),
        "move_finished" => ("move", "/settings/moving-in"),
        "connection_unhealthy" if automated => ("connection", "/settings/automation"),
        "connection_unhealthy" => ("connection", "/settings/connections"),
        "away_unreachable" => ("server", "/settings/network/address"),
        "backup_failed" => ("backup", "/settings/backups"),
        "location_offline" | "scan_problems" => ("location", "/settings/libraries"),
        "account_attacked" => ("profile", "/settings/users"),
        "new_administrator" | "invitation_used" => ("profile", "/settings/users"),
        "transcoder_down" => ("playback", "/settings/playback"),
        "summary" | "test" => ("notifications", "/notifications"),
        _ if story.work().is_some() => ("work", "/works"),
        _ => ("server", "/settings/server"),
    };
    let key = match (kind, story.detail.as_str()) {
        ("security", _) if sign_in.is_some() => "new_sign_in",
        ("security" | "summary", detail) => detail,
        ("move_finished", "stopped") => "move_stopped",
        ("download_ready", "copy_gone" | "conversion") => &story.detail,
        (_, "recovered") => "recovered",
        _ => kind,
    };
    let title = if kind == "new_episodes" {
        let count = story.amount.unsigned_abs();
        match work.and_then(short_name) {
            Some(show) => i18n::t_count(language, "notifications.episodesOf", count, &[("show", &show)]),
            None => i18n::t_count(language, "notifications.episodes", count, &[]),
        }
    } else {
        i18n::t(language, story_key(key))
    };
    let body = if let Some(sign_in) = sign_in {
        sign_in_body(state, &sign_in, language, zone)
    } else if kind == "new_episodes" {
        run.unwrap_or_else(|| i18n::t(language, "notifications.ready"))
    } else if let Some(name) = work {
        name.to_owned()
    } else if kind == "update_available" {
        story.detail.clone()
    } else if story.amount > 1 {
        i18n::t_count(language, "notifications.group", story.amount.unsigned_abs(), &[])
    } else if key == "recovered" {
        i18n::t(language, story_key(kind))
    } else {
        i18n::t(language, "notifications.details")
    };
    let link = match (story.work(), story.subject) {
        (Some(id), _) => format!("{path}/{id}"),
        (_, Some(run)) if kind == "move_finished" && story.detail == "finished" => format!("{path}?run={run}"),
        _ => path.to_owned(),
    };
    Notice {
        id: story.id,
        kind: story.kind.clone(),
        created_at: context::time::rfc3339(story.created),
        title,
        body,
        subject: story
            .subject
            .filter(|id| !id.is_nil() && kind != "transcoder_down")
            .map(|id| Subject { category, id }),
        link,
        read: story.seen,
        count: story.amount,
        push_failed: story.failed & 1 != 0,
        delivery_failures: notifications::delivery::EXTERNAL_FAILURES
            .into_iter()
            .filter(|(bit, _)| story.failed & bit != 0)
            .map(|(_, name)| name.to_owned())
            .collect(),
    }
}

// Requests belong to the library they were made into, even when a
// different copy of the same work remains visible elsewhere.
fn library_visible(access: &catalog::Access, kind: &str, detail: &str) -> bool {
    kind != "requests" || Uuid::parse_str(detail).is_ok_and(|library| access.sees_library(library))
}

struct Visible {
    items: Vec<(Story, Vec<Uuid>)>,
    works: HashMap<Uuid, catalog::WorkSummary>,
    places: HashMap<Uuid, catalog::EpisodePlace>,
    zone: context::Zone,
}

async fn visible(state: &AppState, profile: Uuid) -> Result<Visible, Box<Response>> {
    let who = recipient(state, profile).await?;
    let stories = inbox::history(&state.db, profile, state.context.now_ms()).await.map_err(failed)?;
    let episode_ids: Vec<_> = stories.iter().map(|s| episodes::ids(&s.kind, &s.detail)).collect();
    let mut ids: Vec<_> = stories.iter().filter_map(Story::work).collect();
    ids.extend(episode_ids.iter().flatten().copied());
    let (access, works, places) = if ids.is_empty() {
        (catalog::Access::nothing(), Default::default(), Default::default())
    } else {
        let access = state.seer.effective(profile, who.admin).await.map_err(failed)?.access;
        let episodes = episode_ids.concat();
        let (works, places) =
            tokio::try_join!(state.catalog.work_summaries(&access, &ids), episodes::places(state, &access, &episodes),)
                .map_err(failed)?;
        (access, works, places)
    };
    let items = stories
        .into_iter()
        .zip(episode_ids)
        .filter_map(|(mut story, mut episodes)| {
            (who.allows(&story.kind)
                && library_visible(&access, &story.kind, &story.detail)
                && story.work().is_none_or(|id| episodes::playable(&works, &id))
                && episodes::recount(&mut story, &mut episodes, &works, &places))
            .then_some((story, episodes))
        })
        .collect();
    Ok(Visible { items, works, places, zone: who.preferences.zone(state.context.zone()) })
}

#[utoipa::path(
    get,
    path = "/notifications",
    operation_id = "notifications",
    tag = "notifications",
    params(HistoryQuery),
    responses(
        (status = 200, description = "Visible stories and total unread", body = Page),
        (status = 400, description = "Invalid page", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else { return ApiError::unauthorized().into_response() };
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = take!(paging::limit(query.limit)) as usize;
    let after = match query
        .after
        .as_deref()
        .map(|s| {
            let (created, id) = s.split_once('.').ok_or(())?;
            Ok::<_, ()>((created.parse::<i64>().map_err(|_| ())?, id.parse::<i64>().map_err(|_| ())?))
        })
        .transpose()
    {
        Ok(value) => value,
        Err(_) => return paging::bad_after(),
    };
    let Visible { mut items, works, places, zone } = take!(visible(&state, viewer.profile).await);
    let unread = items.iter().filter(|(s, _)| !s.seen).count();
    let cutoff = items.iter().map(|(s, _)| s.id).max().unwrap_or_default();
    items.retain(|(s, _)| {
        (!query.unread.unwrap_or(false) || !s.seen) && after.is_none_or(|key| (s.created, s.id) < key)
    });
    let more = items.len() > limit;
    items.truncate(limit);
    let next = items.last().filter(|_| more).map(|(s, _)| format!("{}.{}", s.created, s.id));
    let languages = take!(state.accounts.languages(viewer.profile).await.map_err(failed));
    let language = crate::language::for_profile(&state, languages.as_ref(), None).await;
    let mut page = Vec::with_capacity(items.len());
    for (story, ids) in &items {
        let name = story.work().and_then(|id| works.get(&id)).map(|work| work.title.as_str());
        let run = episodes::run(language, ids, &places);
        page.push(render(&state, story, language, &zone, automated(&state, story).await, name, run));
    }
    Json(Page { items: page, next, unread, cutoff }).into_response()
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadChange {
    ids: Option<Vec<i64>>,
    through: Option<i64>,
    read: bool,
}

#[utoipa::path(
    post,
    path = "/notifications/read",
    operation_id = "read_notifications",
    tag = "notifications",
    request_body = ReadChange,
    responses(
        (status = 204, description = "Read state set"),
        (status = 400, description = "Choose ids or a cutoff for marking all read", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn mark(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<ReadChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else { return ApiError::unauthorized().into_response() };
    let Ok(Json(change)) = body else { return invalid() };
    let items = take!(visible(&state, viewer.profile).await).items;
    let ids: Vec<_> = match (change.ids, change.through) {
        (Some(ids), None) if !ids.is_empty() && ids.len() <= 500 => {
            items.iter().filter(|(s, _)| ids.contains(&s.id)).map(|(s, _)| s.id).collect()
        }
        (None, Some(end)) if change.read => items.iter().filter(|(s, _)| s.id <= end).map(|(s, _)| s.id).collect(),
        _ => return invalid(),
    };
    take!(inbox::mark(&state.db, viewer.profile, &ids, change.read).await.map_err(failed));
    changed(&state, viewer.profile);
    StatusCode::NO_CONTENT.into_response()
}

#[utoipa::path(
    get,
    path = "/notifications/settings",
    operation_id = "notification_settings",
    tag = "notifications",
    responses(
        (status = 200, description = "The profile's kinds and timing", body = Preferences),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    Json(take!(recipient(&state, viewer.profile).await).preferences).into_response()
}

#[utoipa::path(
    put,
    path = "/notifications/settings",
    operation_id = "set_notification_settings",
    tag = "notifications",
    request_body = Preferences,
    responses(
        (status = 200, description = "Choices saved", body = Preferences),
        (status = 400, description = "Invalid settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn save(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<Preferences>, JsonRejection>,
) -> Response {
    let viewer = with_session!(state, headers);
    let Ok(Json(prefs)) = body else { return invalid() };
    if !prefs.valid(&take!(recipient(&state, viewer.profile).await).preferences) {
        return invalid();
    }
    take!(inbox::save(&state.db, viewer.profile, &prefs).await.map_err(failed));
    Json(prefs).into_response()
}

#[utoipa::path(
    post,
    path = "/notifications/test",
    operation_id = "test_notifications",
    tag = "notifications",
    responses(
        (status = 204, description = "Fixed test queued"),
        (status = 400, description = "Unexpected body", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 429, description = "Too many tests", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn test(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    let profile = with_session!(state, headers).profile;
    if !body.is_empty()
        && !matches!(serde_json::from_slice::<serde_json::Value>(&body),Ok(serde_json::Value::Object(map)) if map.is_empty())
    {
        return invalid();
    }
    let now = take!(reserve_test(&state, profile).await);
    let event = Incoming {
        profile,
        seq: 0,
        kind: "test".into(),
        detail: String::new(),
        subject: None,
        first: now,
        since: now,
        amount: 1,
        restored: false,
    };
    take!(event.record(&state.db, now, Channels::defaults("test")).await.map_err(failed));
    changed(&state, profile);
    StatusCode::NO_CONTENT.into_response()
}

#[utoipa::path(
    get,
    path = "/server/updates",
    operation_id = "update_check",
    tag = "notifications",
    responses(
        (status = 200, description = "Whether the daily check is on", body = Updates),
        (status = 403, description = "Administration required", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn updates(State(state): State<AppState>, headers: HeaderMap) -> Response {
    take!(crate::libraries::admin(&state, &headers).await);
    Json(take!(updates::settings(&state.db).await.map_err(failed))).into_response()
}

#[utoipa::path(
    put,
    path = "/server/updates",
    operation_id = "set_update_check",
    tag = "notifications",
    request_body = Updates,
    responses(
        (status = 204, description = "Daily check changed"),
        (status = 403, description = "Administration required", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_updates(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<Updates>, JsonRejection>,
) -> Response {
    take!(crate::libraries::admin(&state, &headers).await);
    let Ok(Json(settings)) = body else { return invalid() };
    take!(updates::save(&state.db, settings).await.map_err(failed));
    StatusCode::NO_CONTENT.into_response()
}

async fn reserve_test(state: &AppState, profile: Uuid) -> Result<i64, Box<Response>> {
    let now = state.context.now_ms();
    if !inbox::reserve(&state.db, profile, now, true).await.map_err(failed)? {
        return Err(Box::new(too_many(Duration::from_secs(600))));
    }
    Ok(now)
}

fn too_many(wait: Duration) -> Response {
    (
        [(axum::http::header::RETRY_AFTER, wait.as_secs().max(1).to_string())],
        ApiError::new(ErrorCode::TooManyRequests, "notifications.tooMany"),
    )
        .into_response()
}
