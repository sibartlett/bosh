//! Jellyfin's Quick Connect ([jellyfin.md](../../../specs/jellyfin.md#quick-connect)),
//! as apps use it: the app asks for a code (`POST /QuickConnect/Initiate`),
//! shows it, polls `GET /QuickConnect/Connect?Secret=…` until the person
//! approves it in the web client, then signs in with its secret
//! (`POST /Users/AuthenticateWithQuickConnect`) and gets its token.
//!
//! Answers are Jellyfin's `QuickConnectResult`, every field there, `Code`
//! and `Secret` as strings: Swiftfin's SDK takes the secret from each poll's
//! answer, and Moonfin reads `Code` and `Secret` as strings. Approving
//! through this API is refused: only the web client approves.

use accounts::{AccountsError, AppDevice, Clash, Forbid};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde::Serialize;

use crate::client::{Body, Q};
use crate::erased::{erased, get, post};
use crate::users::{iso, signed_in_answer};
use crate::{Client, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/quickconnect/enabled", get(enabled))
        .route("/quickconnect/initiate", post(initiate).get(erased(initiate)))
        .route("/quickconnect/connect", get(connect))
        .route("/quickconnect/authorize", post(authorize))
        .route("/users/authenticatewithquickconnect", post(authenticate))
}

/// A request as Jellyfin's apps read it.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct QuickConnectResult {
    authenticated: bool,
    /// The secret the app sent or was given, as Jellyfin writes them (in
    /// capitals).
    secret: String,
    code: String,
    device_id: String,
    device_name: String,
    app_name: String,
    app_version: String,
    date_added: String,
}

/// Quick Connect is off: Jellyfin answers `401`, which Moonfin reads as
/// "Quick Connect is disabled" and offers the password instead.
fn off() -> JfError {
    JfError::UnauthorizedWhy("jellyfin.quickConnectOff")
}

/// `GET /QuickConnect/Enabled`: a bare `true` or `false`, as Swiftfin
/// decodes it; it hides its Quick Connect button on `false`.
async fn enabled(State(jellyfin): State<Jellyfin>) -> JfResult<Json<bool>> {
    Ok(Json(jellyfin.inner.accounts.quick_connect_on().await?))
}

/// `POST /QuickConnect/Initiate`: a code for the app and device its
/// `Authorization` header names. Without a device id, refused (`400`, as
/// Jellyfin does): the secret is tied to the device.
async fn initiate(State(jellyfin): State<Jellyfin>, peer: proxies::Client, headers: HeaderMap) -> JfResult<Response> {
    let client = Client::of(&headers);
    let app = app_of(&client);
    if app.device_id.is_empty() {
        return Err(JfError::BadRequest("jellyfin.noDeviceId"));
    }
    let started = match jellyfin.inner.accounts.start_quick_connect(&app, peer.address, peer.path_home).await {
        Ok(started) => started,
        Err(AccountsError::Forbidden(Forbid::QuickConnectOff)) => return Err(off()),
        Err(AccountsError::Invalid { .. }) => return Err(JfError::BadRequest("jellyfin.noDeviceId")),
        Err(AccountsError::TooManyAttempts { retry_after }) => {
            return Err(JfError::TooMany(accounts::whole_seconds(retry_after)));
        }
        Err(err) => return Err(err.into()),
    };
    Ok(Json(QuickConnectResult {
        authenticated: false,
        secret: started.secret.expose().to_owned(),
        code: started.code,
        device_id: app.device_id,
        device_name: app.device,
        app_name: app.app,
        app_version: app.version,
        date_added: iso(started.created),
    })
    .into_response())
}

fn app_of(client: &Client) -> AppDevice {
    AppDevice {
        app: client.app.clone().unwrap_or_default(),
        device: client.device.clone().unwrap_or_default(),
        device_id: client.device_id.clone().unwrap_or_default(),
        version: client.version.clone().unwrap_or_default(),
    }
}

/// `GET /QuickConnect/Connect?Secret=…`: whether the request was approved
/// yet. One never asked, expired or used isn't found (`404`), as
/// Jellyfin's.
async fn connect(State(jellyfin): State<Jellyfin>, q: Q) -> JfResult<Json<QuickConnectResult>> {
    if !jellyfin.inner.accounts.quick_connect_on().await? {
        return Err(off());
    }
    let secret = q.get("secret").unwrap_or_default().trim().to_owned();
    let state = jellyfin.inner.accounts.quick_connect_state(&secret).await?.ok_or(JfError::NotFound)?;
    Ok(Json(QuickConnectResult {
        authenticated: state.approved,
        secret: secret.to_ascii_uppercase(),
        code: state.code,
        device_id: state.app.device_id,
        device_name: state.app.device,
        app_name: state.app.app,
        app_version: state.app.version,
        date_added: iso(state.created),
    }))
}

/// `POST /QuickConnect/Authorize`: refused, whatever the token. Only the
/// web client, where the person is fully signed in, approves a code.
async fn authorize() -> JfError {
    JfError::ForbiddenWhy("jellyfin.quickConnectWebOnly")
}

/// `POST /Users/AuthenticateWithQuickConnect {"Secret"}`: the approved
/// request's token, from the device that asked, answered as a sign-in with
/// a password is. Anything else isn't found (`404`), as Jellyfin's.
async fn authenticate(State(jellyfin): State<Jellyfin>, headers: HeaderMap, body: Body) -> JfResult<Response> {
    let client = Client::of(&headers);
    let secret = body.str("Secret").unwrap_or_default();
    let device_id = client.device_id.clone().unwrap_or_default();
    let signed_in = match jellyfin.inner.accounts.quick_connect_sign_in(secret, &device_id).await {
        Ok(signed_in) => signed_in,
        Err(AccountsError::Forbidden(Forbid::QuickConnectOff)) => return Err(off()),
        Err(AccountsError::NotFound) => return Err(JfError::NotFound),
        Err(AccountsError::Conflict(Clash::Disabled) | AccountsError::Forbidden(Forbid::PasswordChangeNeeded)) => {
            return Err(JfError::Unauthorized);
        }
        Err(err) => return Err(err.into()),
    };
    Ok(signed_in_answer(&jellyfin, client, &signed_in).await.into_response())
}
