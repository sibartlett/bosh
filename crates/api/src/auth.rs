//! Signing in ([api.md](../../../specs/api.md#signing-in)): the first
//! account, with the setup code; the web client's sign-in with a name and
//! password, its session cookie and signing out; and who is signed in.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use accounts::{Accounts, AccountsError, Device, HashError, Me, Refused, Role, SignedIn, WeakPassword, passwords};
use axum::Json;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use i18n::Text;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::{AppState, Auth, Viewer};

/// The web client's session cookie.
pub const SESSION_COOKIE: &str = "bosh_session";
/// The cookie lasts as long as a session can; the server ends it sooner
/// when it's idle.
const COOKIE_MAX_AGE: Duration = accounts::SESSION_AT_MOST;

/// Finds who a request is from by its session cookie.
pub struct SessionAuth(Accounts);

impl SessionAuth {
    pub fn new(accounts: Accounts) -> Self {
        Self(accounts)
    }
}

/// Whether the request carries `Authorization: Bearer`, an app's or tool's
/// token.
pub(crate) fn has_bearer(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer ")))
}

/// The session token in the request's cookie, if it has one. A request
/// with any `Authorization` header is never taken by its cookie: the
/// header is what it's signed with (a browser adds Basic credentials for a
/// proxy by itself, which says nothing of the page).
pub(crate) fn session_token(headers: &HeaderMap) -> Option<&str> {
    if headers.contains_key(header::AUTHORIZATION) {
        return None;
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, value)| (name == SESSION_COOKIE).then_some(value))
}

impl Auth for SessionAuth {
    fn viewer<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(async move {
            let token = session_token(headers)?;
            match self.0.session(token).await {
                Ok(Some(s)) => Some(Viewer { account: s.account, profile: s.profile, admin: s.role.is_admin() }),
                Ok(None) => None,
                Err(err) => {
                    tracing::error!("can't read a session: {err}");
                    None
                }
            }
        })
    }

    fn check<'a>(
        &'a self,
        headers: &'a HeaderMap,
        used: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Viewer>, ()>> + Send + 'a>> {
        Box::pin(async move {
            let Some(token) = session_token(headers) else { return Ok(None) };
            let found = if used { self.0.session(token).await } else { self.0.session_untouched(token).await };
            match found {
                Ok(s) => Ok(s.map(|s| Viewer { account: s.account, profile: s.profile, admin: s.role.is_admin() })),
                Err(err) => {
                    tracing::warn!("can't check a session: {err}");
                    Err(())
                }
            }
        })
    }
}

/// The address a request came from, when it's known: the peer's. Proxies
/// named by the administrator come with remote access
/// ([remote.md](../../../specs/remote.md)).
pub(crate) struct PeerAddress(pub(crate) Option<IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for PeerAddress {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())))
    }
}

pub(crate) fn device(headers: &HeaderMap, address: PeerAddress) -> Device {
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    Device { user_agent, address: address.0 }
}

/// The cookie that holds `token`. `Secure` when the page is on HTTPS: a
/// browser drops a `Secure` cookie sent over plain HTTP, which a server on
/// the local network often is.
fn session_cookie(headers: &HeaderMap, token: &str, max_age: u64) -> HeaderValue {
    let https = headers
        .get(header::ORIGIN)
        .or_else(|| headers.get(header::REFERER))
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("https://"));
    let secure = if https { "; Secure" } else { "" };
    let cookie = format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}");
    // Hex and fixed words only: always a valid header value.
    HeaderValue::from_str(&cookie).unwrap_or(HeaderValue::from_static(""))
}

/// A profile's role.
#[derive(Serialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RoleName {
    Owner,
    Administrator,
    Member,
}

impl From<Role> for RoleName {
    fn from(role: Role) -> Self {
        match role {
            Role::Owner => Self::Owner,
            Role::Administrator => Self::Administrator,
            Role::Member => Self::Member,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct AccountInfo {
    id: Uuid,
    /// The sign-in name.
    name: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ProfileInfo {
    id: Uuid,
    name: String,
    role: RoleName,
}

/// Who is signed in: the account, and the profile watching.
#[derive(Serialize, ToSchema)]
pub(crate) struct MeInfo {
    account: AccountInfo,
    profile: ProfileInfo,
}

impl From<Me> for MeInfo {
    fn from(me: Me) -> Self {
        Self {
            account: AccountInfo { id: me.account, name: me.account_name },
            profile: ProfileInfo { id: me.profile, name: me.profile_name, role: me.role.into() },
        }
    }
}

pub(crate) fn error(err: AccountsError) -> Response {
    let retry = |error: ApiError, after: Duration| {
        let mut response = error.into_response();
        let secs = after.as_secs().max(1).to_string();
        if let Ok(value) = HeaderValue::from_str(&secs) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    };
    match err {
        AccountsError::Invalid { field, why } => ApiError::invalid(field, refused(why)).into_response(),
        AccountsError::WrongNameOrPassword => {
            ApiError::new(ErrorCode::Unauthorized, "auth.wrongNameOrPassword").into_response()
        }
        AccountsError::WrongCode => ApiError::new(ErrorCode::Forbidden, "auth.wrongSetupCode").into_response(),
        AccountsError::SetupDone => ApiError::new(ErrorCode::Conflict, "auth.alreadySetUp").into_response(),
        AccountsError::SetupLocked => ApiError::new(ErrorCode::TooManyRequests, "auth.setupLocked").into_response(),
        AccountsError::TooManyAttempts { retry_after } => {
            retry(ApiError::new(ErrorCode::TooManyRequests, "auth.tooManyAttempts"), retry_after)
        }
        AccountsError::Hash(HashError::Busy) => {
            retry(ApiError::new(ErrorCode::Unavailable, "auth.busy"), Duration::from_secs(5))
        }
        err @ (AccountsError::Hash(HashError::Failed) | AccountsError::Db(_)) => {
            tracing::error!("signing in failed: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}

/// Why a name or password is refused, for people.
fn refused(why: Refused) -> Text {
    match why {
        Refused::Name => Text::new("auth.nameLength").with("most", accounts::NAME_AT_MOST),
        Refused::Password(WeakPassword::TooShort) => {
            Text::new("auth.passwordTooShort").with("least", passwords::PASSWORD_AT_LEAST)
        }
        Refused::Password(WeakPassword::TooLong) => {
            Text::new("auth.passwordTooLong").with("most", passwords::PASSWORD_AT_MOST)
        }
        Refused::Password(WeakPassword::IsTheName) => Text::new("auth.passwordIsTheName"),
        Refused::Password(WeakPassword::Common) => Text::new("auth.passwordCommon"),
    }
}

/// A sign-in's answer: who, with the session's cookie.
fn signed_in(headers: &HeaderMap, signed_in: SignedIn) -> Response {
    let cookie = session_cookie(headers, signed_in.token.expose(), COOKIE_MAX_AGE.as_secs());
    let mut response = Json(MeInfo::from(signed_in.me)).into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    response
}

/// Whether the server still needs its first account.
#[derive(Serialize, ToSchema)]
pub(crate) struct SetupState {
    pub(crate) needed: bool,
    /// The server started from a backup copied into place, and waits for
    /// its keys' passphrase before anything else (`/auth/setup/keys`).
    pub(crate) keys_needed: bool,
}

/// Whether the server still needs its first account, made with the setup
/// code printed in its log.
#[utoipa::path(
    get,
    path = "/auth/setup",
    operation_id = "get_setup",
    tag = "auth",
    responses((status = 200, description = "Whether setup is needed", body = SetupState)),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn setup_state(State(state): State<AppState>) -> Response {
    match state.accounts.setup_needed().await {
        Ok(needed) => Json(SetupState { needed, keys_needed: false }).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct SetupRequest {
    /// The code printed in the server's log.
    code: String,
    /// The sign-in name.
    name: String,
    password: String,
    /// The main profile's name; the sign-in name if left out.
    profile_name: Option<String>,
}

/// Makes the first account, with the setup code; its main profile is the
/// owner. Signs in.
#[utoipa::path(
    post,
    path = "/auth/setup",
    operation_id = "setup",
    tag = "auth",
    request_body = SetupRequest,
    responses(
        (status = 200, description = "Set up and signed in; the session cookie is set", body = MeInfo),
        (status = 403, description = "The code is wrong", body = ApiError),
        (status = 409, description = "Already set up", body = ApiError),
        (status = 422, description = "A name or the password can't be used", body = ApiError),
        (status = 429, description = "Too many wrong codes", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn setup(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<SetupRequest>,
) -> Response {
    let device = device(&headers, address);
    let result = state
        .accounts
        .setup(&request.code, &request.name, &request.password, request.profile_name.as_deref(), &device)
        .await;
    match result {
        Ok(done) => signed_in(&headers, done),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct SignInRequest {
    name: String,
    password: String,
}

/// Signs in with a name and password, as the account's main profile.
#[utoipa::path(
    post,
    path = "/auth/sign-in",
    operation_id = "sign_in",
    tag = "auth",
    request_body = SignInRequest,
    responses(
        (status = 200, description = "Signed in; the session cookie is set", body = MeInfo),
        (status = 401, description = "The name or password is wrong", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
        (status = 503, description = "Too many sign-ins at once; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<SignInRequest>,
) -> Response {
    let device = device(&headers, address);
    match state.accounts.sign_in(&request.name, &request.password, &device).await {
        Ok(done) => signed_in(&headers, done),
        Err(err) => error(err),
    }
}

/// Ends this session, and clears its cookie.
#[utoipa::path(
    post,
    path = "/auth/sign-out",
    operation_id = "sign_out",
    tag = "auth",
    responses((status = 204, description = "Signed out")),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn sign_out(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers)
        && let Err(err) = state.accounts.sign_out(token).await
    {
        return error(err);
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(header::SET_COOKIE, session_cookie(&headers, "", 0));
    response
}

/// Who is signed in.
#[utoipa::path(
    get,
    path = "/me",
    operation_id = "get_me",
    tag = "auth",
    responses(
        (status = 200, description = "Who is signed in", body = MeInfo),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    match state.accounts.me(viewer.account, viewer.profile).await {
        Ok(Some(me)) => Json(MeInfo::from(me)).into_response(),
        Ok(None) => ApiError::unauthorized().into_response(),
        Err(err) => error(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_token_is_found_among_cookies() {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static("theme=dark; bosh_session=abc; other=1"));
        assert_eq!(session_token(&headers), Some("abc"));
        headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session_old=abc"));
        assert_eq!(session_token(&headers), None);
    }

    #[test]
    fn a_request_with_an_authorization_header_isnt_taken_by_its_cookie() {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session=abc"));
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("Basic dTpw"));
        assert_eq!(session_token(&headers), None);
        assert!(!has_bearer(&headers), "Basic isn't a bearer token");
        headers.insert(header::AUTHORIZATION, HeaderValue::from_static("bearer xyz"));
        assert!(has_bearer(&headers));
    }

    #[test]
    fn the_cookie_is_secure_only_from_https() {
        let mut headers = HeaderMap::new();
        let plain = session_cookie(&headers, "abc", 60);
        assert_eq!(plain, "bosh_session=abc; Path=/; HttpOnly; SameSite=Lax; Max-Age=60");
        headers.insert(header::ORIGIN, HeaderValue::from_static("https://bosh.example"));
        assert!(session_cookie(&headers, "abc", 60).to_str().unwrap().ends_with("; Secure"));
    }
}
