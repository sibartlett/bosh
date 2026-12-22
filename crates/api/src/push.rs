//! Web push subscriptions and device-specific download reminders:
//! a browser's subscription for one of the account's devices
//! (`/notifications/push`), and the nudges sent to it when its downloads
//! are ready, failed or stalled. The rules are `notifications::nudges`';
//! what each device has waiting is `playback`'s.

use std::collections::HashMap;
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
/// Where a notification opens the web client.
const LINK: &str = "/downloads";

/// A browser's push subscription, as `PushSubscription.toJSON()` gives it.
#[derive(Deserialize, ToSchema)]
pub(crate) struct PushSubscriptionBody {
    /// The push service's address: kept sealed, never shown again.
    endpoint: String,
    keys: PushKeysBody,
    // `expirationTime`, which toJSON() adds, is taken and not used.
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
    /// False for a browser subscribing without download reminders.
    /// Omitted by the Downloads page, which always requests them.
    downloads: Option<bool>,
    /// This browser's device id on the account.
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

/// Download reminders additionally require a browser that keeps
/// downloads and a profile that may request them.
async fn may_push_to(
    state: &AppState,
    viewer: &Viewer,
    device: Uuid,
    downloads: bool,
) -> Result<Vec<Uuid>, Box<Response>> {
    let push = push_of(state)?;
    let browsers = push.browsers(viewer.account).await.map_err(|e| Box::new(failed(&e)))?;
    if !browsers.contains(&device) {
        return Err(Box::new(ApiError::not_found().into_response()));
    }
    if downloads {
        let effective = crate::profile_limits::effective(state, viewer).await?;
        let Some(store) = state.downloads.get() else {
            return Err(Box::new(ApiError::new(ErrorCode::Unavailable, "notifications.notYet").into_response()));
        };
        if !crate::downloads::makes(state, viewer.account, &effective).await?
            || !store
                .device(viewer.account, device)
                .await
                .map_err(|e| Box::new(internal_error!("notifications.unreadable", "device cannot be read: {e}")))?
                .is_some_and(|d| d.keeps)
        {
            return Err(Box::new(ApiError::not_found().into_response()));
        }
    }
    Ok(browsers)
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
        return ApiError::bad_field("device", "notifications.noDevice").into_response();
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
/// of the account's browsers, replacing the previous subscription there.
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
    let downloads = body.downloads.unwrap_or(true);
    let devices = take!(may_push_to(&state, &viewer, body.device, downloads).await);
    let subscription = Subscription {
        endpoint: body.subscription.endpoint,
        p256dh: body.subscription.keys.p256dh,
        auth: body.subscription.keys.auth,
    };
    // It ends with this sign-in (notifications.md#downloads-by-web-push).
    let session = state.auth.session(&headers).await;
    if session.is_none() && crate::auth::session_token(&headers).is_some() {
        return ApiError::unauthorized().into_response();
    }
    match push.subscribe_browser(viewer.profile, body.device, session, &devices, &subscription, downloads).await {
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
        return ApiError::bad_field("device", "notifications.noDevice").into_response();
    };
    let push = take!(push_of(&state));
    match push.unsubscribe(viewer.profile, query.device).await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// The message pushed: what the web client's service worker shows and
/// opens at a tap. Never a title, a key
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
    /// The same for each device and profile, so a newer one replaces the
    /// one before, never another profile's.
    tag: String,
    /// The device it's for, and the profile to check in as.
    device: Uuid,
    profile: Uuid,
    /// Ready downloads, and their files' sizes together (not used by the
    /// web client yet: its check-in starts any Background Fetch).
    count: usize,
    bytes: u64,
    /// For `failed`, when they all failed for one reason: `conversion`
    /// or `copy_gone`.
    why: Option<String>,
}

fn message(due: &Due, waiting: &playback::downloads::Waiting, language: &str) -> Message {
    let device = waiting.name.as_str();
    let (reason, body, why) = match &due.say {
        Say::Ready => (
            "ready",
            i18n::Text::new("notifications.pushReady").count(waiting.ready.len() as u64).with("device", device),
            None,
        ),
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
        tag: format!("downloads-{}-{}", waiting.device.simple(), waiting.profile.simple()),
        device: waiting.device,
        profile: waiting.profile,
        count: waiting.ready.len(),
        bytes: waiting.ready_bytes,
        why,
    }
}

impl crate::Api {
    /// Web push for the profile and its download reminders:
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
        let mut watch = crate::notices::Watch::default();
        let mut reconciled = None;
        let mut home = crate::places::home(&self.state);
        let mut every = tokio::time::interval(NUDGES_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                _ = stopping.wait_for(|stopping| *stopping) => return,
            }
            let current = crate::places::home(&self.state);
            if let Err(err) = crate::address::daily(&self.state, current != home, &mut reconciled).await {
                tracing::warn!("Address notifications could not be checked: {err}");
            }
            home = current;
            if let Err(err) = self.check_alerts(&mut watch).await {
                tracing::warn!("server alerts could not be checked: {err}");
            }
            if let Err(err) = self.notify().await {
                tracing::warn!("notifications could not be processed: {err}");
            }
            self.nudge().await;
            if let Err(err) = notifications::updates::check(&self.state.db, &self.state.context).await {
                tracing::warn!("release check failed: {err}");
            }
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
        let now = state.context.now_ms();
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
            let Some(w) = by_pair.get(&(sub.profile, sub.device)) else {
                push.settled(sub.profile, sub.device);
                continue;
            };
            let facts = Facts {
                seen: sub.seen,
                ready: w.ready.clone(),
                converting: w.converting,
                collecting: w.collecting.clone(),
                failed: w.failed.clone(),
            };
            let Some(due) = notifications::nudges::due(&facts, sub.told, now) else {
                push.settled(sub.profile, sub.device);
                continue;
            };
            let Ok(Some(who)) = notifications::inbox::recipient(&state.db, sub.profile).await else { continue };
            if who.disabled
                || push.waiting_to_retry(sub.profile, sub.device)
                || !who.preferences.channels("download_ready").push
                || who.preferences.quiet(now, state.context.zone())
                || !matches!(notifications::inbox::reserve(&state.db, sub.profile, now, false).await, Ok(true))
            {
                continue;
            }
            // Whoever is subscribed on the device is told, whether or not
            // it downloads itself: opening Bosh there collects the
            // device's downloads for every profile.
            let language = self.language_of(sub.profile).await;
            let message = serde_json::to_value(message(&due, w, language)).unwrap_or_default();
            let keep = match push.send(sub.profile, sub.device, &message).await {
                Ok(Sent::Delivered) => {
                    sent += 1;
                    true
                }
                Ok(Sent::Gone | Sent::NotYet) => false,
                Ok(Sent::Failed { why, gave_up }) => {
                    tracing::info!("a push to a device didn't go: {why}");
                    // Given up after its tries: told, so it isn't sent again.
                    gave_up
                }
                Err(err) => {
                    tracing::warn!("a push to a device can't be sent: {err}");
                    false
                }
            };
            if keep && let Err(err) = push.told(sub.profile, sub.device, due.told).await {
                tracing::warn!("what a device was told can't be kept: {err}");
            }
        }
        sent
    }

    /// The language words for `profile` are written in, as a request of
    /// its would be without a device's languages.
    pub(crate) async fn language_of(&self, profile: Uuid) -> &'static str {
        let languages = self.state.accounts.languages(profile).await.unwrap_or_else(|err| {
            tracing::warn!("a profile's languages can't be read, so the server's is used: {err}");
            None
        });
        crate::language::for_profile(&self.state, languages.as_ref(), None).await
    }
}
