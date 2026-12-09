//! Web push, for the download kinds alone (notifications.md#downloads-by-web-push):
//! a browser's subscription for one of the account's devices
//! (`/notifications/push`), and the nudges sent to it when its downloads
//! are ready, failed or stalled. The rules are `notifications::nudges`';
//! what each device has waiting is `playback`'s.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use notifications::{Due, Facts, Push, PushError, Say, Sent, Subscription};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::{AppState, Viewer};

/// How often the nudger looks: what's due is told within about this.
pub const NUDGES_EVERY: Duration = Duration::from_secs(30);
/// Failures older than this aren't told: a day.
const FAILED_WITHIN: i64 = 24 * 60 * 60 * 1000;
/// A push that didn't go is tried again after this, three times in all
/// (notifications.md#errors), then given up.
const RETRY_AFTER: i64 = 20 * 60 * 1000;
const TRIES: u32 = 3;
/// Where a notification opens the web client.
const LINK: &str = "/downloads";

/// A browser's push subscription, as `PushSubscription.toJSON()` gives it.
#[derive(Deserialize, ToSchema)]
pub(crate) struct PushSubscriptionBody {
    /// The push service's address: kept sealed, never shown again.
    endpoint: String,
    keys: PushKeysBody,
    /// What the browser says of when it ends: not used.
    #[serde(default, rename = "expirationTime")]
    #[allow(dead_code, reason = "taken so toJSON()'s output is taken as it is")]
    expiration_time: Option<serde_json::Value>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PushKeysBody {
    /// The browser's P-256 public key, base64url.
    p256dh: String,
    /// Its 16-byte authentication secret, base64url.
    auth: String,
}

/// This browser's push subscription, for one of the account's devices.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PushBody {
    /// The device it's for: this browser's own id, one of the account's
    /// that keep downloads (`PUT /devices/{id}` first).
    device: Uuid,
    subscription: PushSubscriptionBody,
}

/// Which device.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct PushQuery {
    /// The device: this browser's own id.
    device: Uuid,
}

/// Web push for this device.
#[derive(Serialize, ToSchema)]
pub(crate) struct PushView {
    /// The server's VAPID public key, base64url: `applicationServerKey`
    /// to subscribe with.
    public_key: String,
    /// Whether the signed-in profile has a subscription on this device.
    subscribed: bool,
}

fn push_of(state: &AppState) -> Result<&Push, Box<Response>> {
    state
        .push
        .get()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "notifications.notYet").into_response()))
}

async fn viewer(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    state.auth.viewer(headers).await.ok_or_else(|| Box::new(ApiError::unauthorized().into_response()))
}

fn failed(err: &PushError) -> Response {
    match err {
        PushError::NotFound => ApiError::not_found().into_response(),
        PushError::Endpoint => ApiError::invalid("subscription.endpoint", "notifications.endpoint").into_response(),
        PushError::Keys => ApiError::invalid("subscription.keys", "notifications.keys").into_response(),
        PushError::LimitReached => ApiError::new(ErrorCode::LimitReached, "notifications.limit")
            .with_details(serde_json::json!({ "limit": "push_subscriptions" }))
            .into_response(),
        PushError::TooLong | PushError::Unreadable | PushError::Db(_) => {
            internal_error!("notifications.unreadable", "web push can't be read or written: {err}")
        }
    }
}

/// Whether `device` is one of the account's that keep downloads, for a
/// profile whose limits allow converted downloads: the only devices
/// pushed to, for now.
async fn may_push_to(state: &AppState, viewer: &Viewer, device: Uuid) -> Result<(), Box<Response>> {
    let effective = crate::profile_limits::effective(state, viewer).await?;
    if !(effective.playing.downloads && effective.playing.conversion) {
        return Err(Box::new(ApiError::not_found().into_response()));
    }
    let Some(downloads) = state.downloads.get() else {
        return Err(Box::new(ApiError::new(ErrorCode::Unavailable, "notifications.notYet").into_response()));
    };
    match downloads.devices(viewer.account).await {
        Ok(devices) if devices.iter().any(|d| d.id == device) => Ok(()),
        Ok(_) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(internal_error!("notifications.unreadable", "devices can't be read: {err}"))),
    }
}

/// The server's public key to subscribe with, and whether the signed-in
/// profile has a subscription on this device.
#[utoipa::path(
    get,
    path = "/notifications/push",
    operation_id = "get_push",
    tag = "notifications",
    params(PushQuery),
    responses(
        (status = 200, description = "Web push for this device", body = PushView),
        (status = 400, description = "No device named", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 503, description = "Web push isn't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<PushQuery>, QueryRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::bad_field("device", "notifications.notASubscription").into_response();
    };
    let push = take!(push_of(&state));
    let public_key = match push.public_key().await {
        Ok(key) => key,
        Err(err) => return failed(&err),
    };
    match push.subscribed(viewer.profile, query.device).await {
        Ok(subscribed) => Json(PushView { public_key, subscribed }).into_response(),
        Err(err) => failed(&err),
    }
}

/// Keeps this browser's push subscription for the signed-in profile on one
/// of the account's devices that keep downloads, replacing the one before
/// it there. It's told when downloads for that device are ready, failed,
/// or stalled part-way; never anything about other devices.
#[utoipa::path(
    post,
    path = "/notifications/push",
    operation_id = "subscribe_push",
    tag = "notifications",
    request_body = PushBody,
    responses(
        (status = 204, description = "Kept"),
        (status = 400, description = "The body isn't a subscription", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "The device isn't one of the account's that keep downloads, or the profile may not download", body = ApiError),
        (status = 422, description = "The endpoint isn't an https address of a browser's push service, or the keys can't be read", body = ApiError),
        (status = 429, description = "`limit_reached`: the profile has 10 subscriptions on other devices", body = ApiError),
        (status = 503, description = "Web push isn't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<PushBody>, JsonRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "notifications.notASubscription").into_response();
    };
    let push = take!(push_of(&state));
    take!(may_push_to(&state, &viewer, body.device).await);
    let subscription = Subscription {
        endpoint: body.subscription.endpoint,
        p256dh: body.subscription.keys.p256dh,
        auth: body.subscription.keys.auth,
    };
    match push.subscribe(viewer.account, viewer.profile, body.device, &subscription).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// Drops the signed-in profile's push subscription on this device.
#[utoipa::path(
    delete,
    path = "/notifications/push",
    operation_id = "unsubscribe_push",
    tag = "notifications",
    params(PushQuery),
    responses(
        (status = 204, description = "Dropped, or there was none"),
        (status = 400, description = "No device named", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 503, description = "Web push isn't available yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn unsubscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<PushQuery>, QueryRejection>,
) -> Response {
    let viewer = take!(viewer(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::bad_field("device", "notifications.notASubscription").into_response();
    };
    let push = take!(push_of(&state));
    match push.unsubscribe(viewer.profile, query.device).await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// A push that didn't go: how many times, and when to try again.
#[derive(Default)]
pub(crate) struct Retries(Mutex<HashMap<(Uuid, Uuid), (u32, i64)>>);

impl Retries {
    fn waiting(&self, key: (Uuid, Uuid), now: i64) -> bool {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key).is_some_and(|(_, at)| *at > now)
    }

    /// One more failure: whether to give up on it.
    fn failed(&self, key: (Uuid, Uuid), now: i64) -> bool {
        let mut tries = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = tries.entry(key).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = now.saturating_add(RETRY_AFTER);
        if entry.0 >= TRIES {
            tries.remove(&key);
            return true;
        }
        false
    }

    fn went(&self, key: (Uuid, Uuid)) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&key);
    }
}

/// The message pushed: what the web client's service worker shows, opens
/// and, on Android, starts a Background Fetch from. Never a title, a key
/// or an address with a key in it (api.md#web-push-messages).
#[derive(Serialize)]
struct Message {
    /// `download_ready` for the first word of something ready or failed;
    /// `download_nudge` for a reminder.
    kind: &'static str,
    /// `ready`, `failed` or `stalled`.
    reason: &'static str,
    title: String,
    body: String,
    /// Where tapping it opens the web client.
    link: &'static str,
    /// The same for each device, so a newer one replaces the one before.
    tag: String,
    /// The device it's for, and the profile to check in as.
    device: Uuid,
    profile: Uuid,
    /// Ready downloads, and their files' sizes together, for a Background
    /// Fetch's progress.
    count: usize,
    bytes: u64,
    /// For `failed`, when they all failed for one reason: `conversion`
    /// or `copy_gone`.
    why: Option<String>,
}

fn message(due: &Due, waiting: &playback::downloads::Waiting, language: &str) -> Message {
    let device = waiting.name.as_str();
    let (reason, body, why) = match &due.say {
        Say::Ready { count } => {
            ("ready", i18n::Text::new("notifications.pushReady").count(*count as u64).with("device", device), None)
        }
        Say::Stalled => ("stalled", i18n::Text::new("notifications.pushStalled").with("device", device), None),
        Say::Failed { count, why } => {
            let count = *count as u64;
            let text = match why.as_deref() {
                Some(playback::downloads::why::CONVERSION) => {
                    i18n::Text::new("notifications.pushFailedConversion").count(count).with("device", device)
                }
                Some(playback::downloads::why::COPY_GONE) => {
                    i18n::Text::new("notifications.pushFailedGone").count(count).with("device", device)
                }
                _ => i18n::Text::new("notifications.pushFailed").count(count).with("device", device),
            };
            ("failed", text, why.clone())
        }
    };
    Message {
        kind: if due.nudge { "download_nudge" } else { "download_ready" },
        reason,
        title: i18n::Text::new("notifications.pushTitle").render(language),
        body: body.render(language),
        link: LINK,
        tag: format!("downloads-{}", waiting.device.simple()),
        device: waiting.device,
        profile: waiting.profile,
        count: waiting.ready.len(),
        bytes: waiting.ready_bytes,
        why,
    }
}

impl crate::Api {
    /// Web push for the download kinds (notifications.md#downloads-by-web-push):
    /// without it, `/notifications/push` answers `unavailable` and no
    /// device is nudged.
    pub fn with_push(self, push: Push) -> Self {
        // Set once, as the API is made.
        let _ = self.state.push.set(push);
        self
    }

    /// Nudges devices about their downloads every [`NUDGES_EVERY`], until
    /// the server stops.
    pub async fn send_nudges(self) {
        let mut stopping = self.state.stopping.subscribe();
        let mut every = tokio::time::interval(NUDGES_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                _ = stopping.wait_for(|stopping| *stopping) => return,
            }
            self.nudge().await;
        }
    }

    /// Sends what's due now to each subscribed device: how many went.
    pub async fn nudge(&self) -> usize {
        let state = &self.state;
        let (Some(push), Some(downloads)) = (state.push.get(), state.downloads.get()) else { return 0 };
        let subscribed = match push.all().await {
            Ok(all) => all,
            Err(err) => {
                tracing::warn!("web push's subscriptions can't be read: {err}");
                return 0;
            }
        };
        if subscribed.is_empty() {
            return 0;
        }
        let now = context::unix_ms(state.context.clock().now());
        let waiting = match downloads.waiting_on_devices(now.saturating_sub(FAILED_WITHIN)).await {
            Ok(waiting) => waiting,
            Err(err) => {
                tracing::warn!("what devices have waiting can't be read: {err}");
                return 0;
            }
        };
        let by_pair: HashMap<(Uuid, Uuid), &playback::downloads::Waiting> =
            waiting.iter().map(|w| ((w.profile, w.device), w)).collect();
        let mut sent = 0;
        for sub in subscribed {
            let key = (sub.profile, sub.device);
            // Only the device's own: a subscription of another account's
            // can't name it (its key is the account and the device).
            let Some(w) = by_pair.get(&key).filter(|w| w.account == sub.account) else { continue };
            if state.push_retries.waiting(key, now) {
                continue;
            }
            let facts = Facts {
                seen: w.seen,
                ready: w.ready.clone(),
                converting: w.converting,
                collecting: w.collecting.clone(),
                failed: w.failed.clone(),
            };
            let Some(due) = notifications::nudges::due(&facts, sub.told, now) else { continue };
            let language = self.language_of(sub.profile).await;
            let message = serde_json::to_value(message(&due, w, language)).unwrap_or_default();
            let keep = match push.send(sub.profile, sub.device, &message).await {
                Ok(Sent::Delivered) => {
                    state.push_retries.went(key);
                    sent += 1;
                    true
                }
                Ok(Sent::Gone) => false,
                Ok(Sent::Failed(why)) => {
                    tracing::info!("a push to a device didn't go: {why}");
                    // Given up after its tries: told, so it isn't sent again.
                    state.push_retries.failed(key, now)
                }
                Err(err) => {
                    tracing::warn!("a push to a device can't be sent: {err}");
                    state.push_retries.failed(key, now)
                }
            };
            if keep && let Err(err) = push.told(sub.profile, sub.device, due.told).await {
                tracing::warn!("what a device was told can't be kept: {err}");
            }
        }
        sent
    }

    /// The language words for `profile` are written in: its own, else the
    /// server's.
    async fn language_of(&self, profile: Uuid) -> &'static str {
        let own = self.state.accounts.language_of(profile).await.ok().flatten();
        match i18n::asked(own.as_deref(), None) {
            Some(language) => language,
            None => crate::language::server_language(&self.state).await,
        }
    }
}
