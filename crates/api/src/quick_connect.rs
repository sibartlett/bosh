//! Quick Connect approval ([accounts.md](../../../specs/accounts.md#quick-connect-approval)):
//! the web client's side of Jellyfin's Quick Connect. A person signed in
//! looks up the code a Jellyfin app shows, sees which app and device asked
//! and from where, and approves it as one of the account's profiles. Only a
//! web client session approves: no token, of any scope. And Settings →
//! Other apps, where administrators turn Quick Connect, and answering apps
//! looking for servers, on or off.

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{error, session};
use crate::error::{ApiError, ErrorCode};
use crate::household::on_home_network;
use crate::libraries::admin;
use crate::places::{PlaceView, place_of};

/// The code a Jellyfin app shows.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuickConnectLookup {
    /// 6 digits; spaces and dashes are left out.
    code: String,
}

/// The app waiting with a code, for the person to check before approving.
#[derive(Serialize, ToSchema)]
pub(crate) struct QuickConnectRequestView {
    /// The request: approving names it with the code, so a code that ends
    /// and is given to another app meanwhile isn't approved by mistake.
    id: Uuid,
    /// As the app names itself ("Swiftfin").
    app: String,
    /// The app's version, as it says.
    version: String,
    /// As the app names its device ("Living room Apple TV").
    device: String,
    /// The address it asked from; empty when unknown.
    address: String,
    /// It asked from a local network's address. Until proxies can be named
    /// (phase 1d), a request through a proxy looks local too.
    home_network: bool,
    /// Where its address is (ops.md#places-for-addresses); none when the
    /// address is unknown.
    place: Option<PlaceView>,
    /// When it asked.
    created: String,
    /// When the code ends, unless approved first.
    expires: String,
    /// Seconds until it ends, as the server counts: what the page counts
    /// down from, whatever the browser's clock says.
    ends_in: u64,
}

/// Looks up the Jellyfin app waiting with a code, before approving it. A
/// code that isn't waiting (never given, expired, approved already) counts
/// toward the limit: 10 in a minute lock approving for 10 minutes.
#[utoipa::path(
    post,
    path = "/quick-connect/lookup",
    operation_id = "look_up_quick_connect",
    tag = "account",
    request_body = QuickConnectLookup,
    responses(
        (status = 200, description = "The app waiting", body = QuickConnectRequestView),
        (status = 400, description = "The body isn't a code", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`quick_connect_off`: an administrator turned Quick Connect off", body = ApiError),
        (status = 404, description = "`code_not_waiting`: no app waits with that code", body = ApiError),
        (status = 429, description = "`quick_connect_locked`: too many wrong codes; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn look_up(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<QuickConnectLookup>, JsonRejection>,
) -> Response {
    let viewer = match session(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "quickConnect.notACode").into_response();
    };
    match state.accounts.look_up_quick_connect(&viewer, &request.code).await {
        Ok(waiting) => Json(QuickConnectRequestView {
            id: waiting.id,
            home_network: on_home_network(&waiting.address),
            place: place_of(&state, &waiting.address),
            app: waiting.app,
            version: waiting.version,
            device: waiting.device,
            address: waiting.address,
            created: rfc3339(waiting.created),
            expires: rfc3339(waiting.expires),
            ends_in: u64::try_from((waiting.expires - waiting.now) / 1000).unwrap_or(0),
        })
        .into_response(),
        Err(err) => error(err),
    }
}

/// Approving a code as a profile.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuickConnectApproval {
    /// The request looked up (its `id`).
    request: Uuid,
    /// The code the app shows.
    code: String,
    /// The profile the app signs in as: one of the account's.
    profile: Uuid,
    /// That profile's PIN, where switching to it from this session's
    /// profile would ask for it (`pin_needed`).
    pin: Option<String>,
}

/// Who the app signs in as.
#[derive(Serialize, ToSchema)]
pub(crate) struct QuickConnectApproved {
    profile: QuickConnectProfile,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct QuickConnectProfile {
    id: Uuid,
    name: String,
}

/// Approves the code as one of the account's profiles, with its PIN where
/// switching to it would ask (accounts.md#switching-profile). The app then
/// signs in with a Jellyfin token for that profile. Confirming for
/// administration doesn't apply: a Jellyfin token administers nothing.
#[utoipa::path(
    post,
    path = "/quick-connect/approve",
    operation_id = "approve_quick_connect",
    tag = "account",
    request_body = QuickConnectApproval,
    responses(
        (status = 200, description = "Approved: the app signs in as the profile", body = QuickConnectApproved),
        (status = 400, description = "The body isn't an approval", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`pin_needed`, `pin_locked`, or `quick_connect_off`", body = ApiError),
        (status = 404, description = "`code_not_waiting`, or not a profile of the account", body = ApiError),
        (status = 422, description = "`wrong_pin`", body = ApiError),
        (status = 429, description = "`quick_connect_locked`, or too many wrong PINs; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<QuickConnectApproval>, JsonRejection>,
) -> Response {
    let viewer = match session(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "quickConnect.notAnApproval").into_response();
    };
    match state
        .accounts
        .approve_quick_connect(&viewer, request.request, &request.code, request.profile, request.pin.as_deref())
        .await
    {
        Ok(me) => Json(QuickConnectApproved { profile: QuickConnectProfile { id: me.profile, name: me.profile_name } })
            .into_response(),
        Err(err) => error(err),
    }
}

/// The approval to undo.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuickConnectUndo {
    /// The request approved (its `id`).
    request: Uuid,
}

/// Undoes an approval made from this account: before the app signs in, it
/// never does; after, the app it signed in is ended. Only the profile that
/// approved it, or the account's main profile, undoes it.
#[utoipa::path(
    post,
    path = "/quick-connect/undo",
    operation_id = "undo_quick_connect",
    tag = "account",
    request_body = QuickConnectUndo,
    responses(
        (status = 204, description = "Undone"),
        (status = 400, description = "The body isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "Nothing of this profile's to undo: never approved, ended before the app signed in, undone already, the app ended, or signed in more than 10 minutes ago", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn undo(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<QuickConnectUndo>, JsonRejection>,
) -> Response {
    let viewer = match session(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "quickConnect.notARequest").into_response();
    };
    match state.accounts.undo_quick_connect(&viewer, request.request).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(accounts::AccountsError::NotFound) => {
            ApiError::new(ErrorCode::NotFound, "quickConnect.nothingToUndo").into_response()
        }
        Err(err) => error(err),
    }
}

/// Settings → Other apps: the Jellyfin-compatible API's settings.
#[derive(Serialize, ToSchema)]
pub(crate) struct OtherAppsSettings {
    /// Jellyfin apps may sign in with Quick Connect. On by default.
    quick_connect: bool,
    /// The server answers Jellyfin apps looking for servers on the local
    /// network (UDP 7359). On by default.
    discovery: bool,
    /// Whether it's answering now: null where the server doesn't listen
    /// at all (tests).
    discovery_state: Option<DiscoveryState>,
}

/// Whether the server answers Jellyfin apps looking for servers, now.
#[derive(Serialize, ToSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryState {
    /// Not started yet, or catching up with a change.
    Starting,
    /// Turned off.
    Off,
    /// Answering.
    Listening,
    /// Another program (a Jellyfin, perhaps) has UDP 7359: tried again
    /// every minute.
    PortTaken,
    /// The port can't be listened on for another reason (the log says
    /// which): tried again every minute.
    Failed,
    /// The server listens on an IPv6 address alone, and apps look over
    /// IPv4.
    NotOnIpv4,
}

/// What tells the API whether discovery is answering: see
/// [`crate::Api::with_discovery`].
pub type DiscoveryStateOf = std::sync::Arc<dyn Fn() -> DiscoveryState + Send + Sync>;

/// What changes; a field not sent stays. Each is saved in turn, Quick
/// Connect first: an error saving the second leaves the first saved.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct OtherAppsSettingsChange {
    /// Turned off, codes waiting end, and apps hide their Quick Connect
    /// button.
    quick_connect: Option<bool>,
    /// Turned off, the server stops answering apps looking for servers,
    /// and lets UDP 7359 go.
    discovery: Option<bool>,
}

async fn settings(state: &AppState) -> Result<OtherAppsSettings, accounts::AccountsError> {
    Ok(OtherAppsSettings {
        quick_connect: state.accounts.quick_connect_on().await?,
        discovery: state.accounts.discovery_on().await?,
        discovery_state: state.discovery.get().map(|of| of()),
    })
}

/// Settings → Other apps.
#[utoipa::path(
    get,
    path = "/other-apps/settings",
    operation_id = "get_other_apps_settings",
    tag = "server",
    responses(
        (status = 200, description = "The settings", body = OtherAppsSettings),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    match settings(&state).await {
        Ok(settings) => Json(settings).into_response(),
        Err(err) => error(err),
    }
}

/// Changes Settings → Other apps.
#[utoipa::path(
    patch,
    path = "/other-apps/settings",
    operation_id = "change_other_apps_settings",
    tag = "server",
    request_body = OtherAppsSettingsChange,
    responses(
        (status = 200, description = "Saved", body = OtherAppsSettings),
        (status = 400, description = "The body isn't settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    change: Result<Json<OtherAppsSettingsChange>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(change)) = change else {
        return ApiError::new(ErrorCode::BadRequest, "settings.notSettings").into_response();
    };
    if let Some(on) = change.quick_connect
        && let Err(err) = state.accounts.set_quick_connect(on).await
    {
        return error(err);
    }
    if let Some(on) = change.discovery
        && let Err(err) = state.accounts.set_discovery(on).await
    {
        return error(err);
    }
    match settings(&state).await {
        Ok(settings) => (StatusCode::OK, Json(settings)).into_response(),
        Err(err) => error(err),
    }
}
