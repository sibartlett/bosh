//! Two-step sign-in and how people sign in
//! ([api.md](../../../specs/api.md#signing-in),
//! [accounts.md](../../../specs/accounts.md#two-step-sign-in)): the second
//! step of a sign-in, the sign-in page's options, the account's own
//! two-step, and the server's sign-in settings.

use accounts::AccountsError;
use accounts::passkeys::Given;
use accounts::two_step::{
    Asked, CodeRefused, SecondStepDue, SignInSettings, SignInSettingsChange, Ticket, TwoStepView,
};
use std::net::IpAddr;

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{CookieName, MeInfo, PeerAddress, device, error, page_is_https, session, with_cookies};
use crate::error::{ApiError, ErrorCode};

/// The cookie that holds a sign-in waiting for its second step: as the
/// session's, no script reads it.
pub(crate) const TICKET_COOKIE: CookieName = CookieName { plain: "bosh_two_step", secure: "__Host-bosh_two_step" };

/// Whether a request is from the home network, for password sign-in's
/// exception for the owner: stricter than playing's home, as a proxy or
/// tunnel that brings everyone from one address must not make them home.
/// Not home: an address that isn't known, or isn't on the home network
/// ([`on_home_network`]); a request through a proxy nobody named, seen by
/// its forwarded headers, or by the pages on HTTPS that come from its
/// address ([`note_https`]); and one through a named proxy that says
/// nothing of its client, or names another too.
pub(crate) fn at_home(state: &AppState, client: &proxies::Client) -> bool {
    !client.forwarded_unnamed()
        && !client.passed_on
        && !state.proxies.get().is_some_and(|proxies| proxies.hides_client(client))
        && client.address.is_some_and(|ip| on_home_network(state, ip))
}

/// Notes a page on HTTPS that came through a named proxy that sends no header
/// with its client's address, or with no forwarded header from an address on
/// the home network. No others: a proxy that counts here is one or the other,
/// and only so many are kept.
pub(crate) async fn note_https(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if crate::auth::asked_over_https(headers)
        && let Some(proxies) = state.proxies.get()
        && let client = proxies::Client::of_request(request.extensions())
        && let Some(peer) = client.peer()
        && if client.via.is_some() {
            !proxies::has_chain(headers)
        } else {
            !proxies::forwards(headers) && on_home_network(&state, peer)
        }
    {
        proxies.note_https(peer);
    }
    next.run(request).await
}

/// Whether `ip` is a device's on the home network: on the server's own
/// networks, a link-local address, or in a container's bridge, which can't
/// see the home's networks, any other private address. Not this computer's
/// own (loopback among them), nor one on its bridges for containers and
/// virtual machines, or in its container's own bridge (the gateway and
/// other containers).
fn on_home_network(state: &AppState, ip: IpAddr) -> bool {
    let home = crate::places::home(state);
    let ip = ip.to_canonical();
    let on_subnet = home.subnets.iter().any(|s| s.contains(ip));
    if ip.is_loopback() || home.is_own(ip) || home.bridges.iter().any(|b| b.contains(ip)) {
        return false;
    }
    if addresses::link_local(ip) {
        return true;
    }
    if home.bridged { !on_subnet && places::network::network(ip, &home) == places::Network::Home } else { on_subnet }
}

/// The second step given: a passkey (answering the challenge given to
/// `session`) where there's one, or else a code.
pub(crate) fn given<'a>(
    code: Option<&'a str>,
    passkey: Option<&'a serde_json::Value>,
    session: Uuid,
) -> Option<Given<'a>> {
    match (passkey, code) {
        (Some(credential), _) => Some(Given::Passkey { session, credential }),
        (None, Some(code)) => Some(Given::Code(code)),
        (None, None) => None,
    }
}

/// Whether Bosh's address puts the sign-in on the internet (Funnel or a
/// reverse proxy, remote.md#being-on-the-internet), which asks
/// administrators without two-step sign-in to turn it on.
pub(crate) fn away_address_set(state: &AppState) -> bool {
    state.away.get().is_some_and(|away| away.address().way.on_internet())
}

/// What can follow the password.
#[derive(Serialize, ToSchema)]
pub(crate) struct AskedView {
    /// `totp` (a code from the authenticator app), `passkey` (one of the
    /// account's passkeys, `POST /auth/two-step/passkey` for its
    /// challenge), `recovery` (one of the recovery codes). More may come.
    ways: Vec<String>,
    /// The app's codes stopped after 100 wrong in a row: someone may know
    /// the password. A recovery code signs in.
    stopped: bool,
}

impl From<&Asked> for AskedView {
    fn from(asked: &Asked) -> Self {
        Self { ways: asked.ways.iter().map(|w| w.name().to_owned()).collect(), stopped: asked.stopped }
    }
}

/// `two_step`: the password was right, and the sign-in waits for its
/// second step.
pub(crate) fn due_error(asked: &Asked) -> ApiError {
    asked_error(ErrorCode::TwoStep, "twoStep.due", "two_step", asked)
}

/// An error that says what can follow the password.
fn asked_error(code: ErrorCode, words: &'static str, reason: &str, asked: &Asked) -> ApiError {
    let asked = AskedView::from(asked);
    ApiError::new(code, words).with_details(serde_json::json!({
        "reason": reason,
        "ways": asked.ways,
        "stopped": asked.stopped,
    }))
}

/// The cookies that hold `ticket`, for as long as its sign-in waits:
/// `__Host-` and `Secure` for a page on HTTPS when `https`.
pub(crate) fn ticket_cookie(ticket: &Ticket, https: bool) -> Vec<HeaderValue> {
    TICKET_COOKIE.set(ticket.expose(), accounts::two_step::SECOND_STEP_LASTS.as_secs(), https)
}

/// The answer for a sign-in waiting for its second step: `two_step`, with
/// the ticket's cookie.
pub(crate) fn second_step_due(headers: &HeaderMap, due: &SecondStepDue) -> Response {
    with_cookies(due_error(&due.asked).into_response(), ticket_cookie(&due.ticket, page_is_https(headers)))
}

/// `wrong_code`, saying why.
pub(crate) fn refused(refused: &CodeRefused) -> ApiError {
    let (reason, words) = match refused {
        CodeRefused::Needed(asked) => return asked_error(ErrorCode::WrongCode, "twoStep.needed", "needed", asked),
        CodeRefused::Wrong => ("wrong", "twoStep.wrong"),
        CodeRefused::Used => ("used", "twoStep.used"),
        CodeRefused::Stopped => ("stopped", "twoStep.stopped"),
        CodeRefused::Unreadable => ("unreadable", "twoStep.unreadable"),
    };
    ApiError::new(ErrorCode::WrongCode, words).with_details(serde_json::json!({ "reason": reason }))
}

/// The ticket the request's cookie holds.
fn ticket(headers: &HeaderMap) -> Option<&str> {
    TICKET_COOKIE.read(headers)
}

/// Clears the ticket's cookie on `response`.
fn clear_ticket(headers: &HeaderMap, response: Response) -> Response {
    with_cookies(response, TICKET_COOKIE.set("", 0, page_is_https(headers)))
}

// The sign-in page -------------------------------------------------------------

/// How this server signs people in, for the sign-in page. The provider's
/// buttons are `GET /auth/sso`'s.
#[derive(Serialize, ToSchema)]
pub(crate) struct SignInOptionsView {
    /// Passwords sign in.
    password: bool,
    /// Password sign-in is off, but this request is from the home network,
    /// where the owner's password still signs in: the page offers it.
    owner_password: bool,
    /// This request is from the home network.
    home: bool,
    /// Where passkeys work; left out until the owner chooses
    /// (`PATCH /sign-in/settings`).
    #[serde(skip_serializing_if = "Option::is_none")]
    passkeys: Option<PasskeysHere>,
}

/// Where passkeys work, for the sign-in page.
#[derive(Serialize, ToSchema)]
pub(crate) struct PasskeysHere {
    /// The address they're made and used at: `https://bosh.example.com`.
    address: String,
    /// Its name, which they belong to: `bosh.example.com`.
    name: String,
    /// This page is open at that address, so passkeys can work here (the
    /// page checks its own origin too: this goes by the request's
    /// `Origin`, or its `Host`).
    here: bool,
}

/// Whether the page that sent `headers` is at `address`: by its `Origin`
/// where it says, or else by the host (and a named proxy's) it asked for.
fn at_address(headers: &HeaderMap, client: &proxies::Client, address: &str) -> bool {
    if headers.contains_key(header::ORIGIN) {
        return crate::sso::from_saved_address(headers, address);
    }
    crate::sso::at_saved_address(headers, client, address)
}

/// How this server signs people in: whether passwords do, and whether this
/// request is from the home network.
#[utoipa::path(
    get,
    path = "/auth/sign-in-options",
    operation_id = "sign_in_options",
    tag = "auth",
    responses((status = 200, description = "How this server signs people in", body = SignInOptionsView)),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in_options(
    State(state): State<AppState>,
    client: proxies::Client,
    headers: HeaderMap,
) -> Response {
    let home = at_home(&state, &client);
    let read = async {
        Ok::<_, AccountsError>((state.accounts.password_sign_in().await?, state.accounts.passkeys_place().await?))
    };
    match read.await {
        Ok((password, place)) => {
            let passkeys = place.map(|p| PasskeysHere {
                here: at_address(&headers, &client, &p.address),
                address: p.address,
                name: p.name,
            });
            Json(SignInOptionsView { password, owner_password: !password && home, home, passkeys }).into_response()
        }
        Err(err) => error(err),
    }
}

// The second step --------------------------------------------------------------

/// What can follow the password for the sign-in waiting in this browser:
/// for a page opened again mid-sign-in, or one a provider sent back with
/// `sso=two_step`.
#[utoipa::path(
    get,
    path = "/auth/two-step",
    operation_id = "get_second_step",
    tag = "auth",
    responses(
        (status = 200, description = "What can follow the password", body = AskedView),
        (status = 401, description = "No sign-in waits here (`two_step_expired`): sign in again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn asked(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(ticket) = ticket(&headers) else { return error(AccountsError::SecondStepGone) };
    match state.accounts.second_step_asked(ticket).await {
        Ok(asked) => Json(AskedView::from(&asked)).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SecondStepRequest {
    /// A code from the authenticator app, or a recovery code.
    #[serde(default)]
    code: Option<String>,
    /// Or one of the account's passkeys, answering the challenge of
    /// `POST /auth/two-step/passkey`.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
}

/// Signed in with the second step.
#[derive(Serialize, ToSchema)]
pub(crate) struct SecondStepView {
    #[serde(flatten)]
    me: MeInfo,
    /// Recovery codes left, when one was used: the web client warns at two
    /// or fewer.
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_codes_left: Option<i64>,
    /// The app's codes stopped after 100 wrong in a row: someone may know
    /// the password, so the web client offers changing it, then setting
    /// the app up again.
    stopped: bool,
    /// Where a single sign-on provider's sign-in was going, which waited
    /// for this step: the page goes on there.
    #[serde(skip_serializing_if = "Option::is_none")]
    return_to: Option<String>,
}

/// Takes the second step of the sign-in waiting in this browser: a code
/// from the authenticator app or a recovery code, or one of the account's
/// passkeys. 5 wrong codes in 15 minutes lock the account's codes for a
/// while.
#[utoipa::path(
    post,
    path = "/auth/two-step",
    operation_id = "second_step",
    tag = "auth",
    request_body = SecondStepRequest,
    responses(
        (status = 200, description = "Signed in; the session cookie is set", body = SecondStepView),
        (status = 401, description = "No sign-in waits here (`two_step_expired`): sign in again", body = ApiError),
        (status = 422, description = "`wrong_code`: `wrong`, `used`, `stopped` or `unreadable`; or `passkey_refused`", body = ApiError),
        (status = 429, description = "`two_step_locked`: too many wrong codes; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn take(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<SecondStepRequest>,
) -> Response {
    let Some(ticket) = ticket(&headers) else { return error(AccountsError::SecondStepGone) };
    let taken = match (&request.passkey, &request.code) {
        (Some(credential), _) => state.accounts.second_step_passkey(ticket, credential).await,
        (None, code) => state.accounts.second_step(ticket, code.as_deref().unwrap_or_default()).await,
    };
    match taken {
        Ok(taken) => {
            let token = taken.signed_in.token;
            let me = crate::auth::me_info(&state, taken.signed_in.me, address).await;
            let view = SecondStepView {
                me,
                recovery_codes_left: taken.taken.recovery_codes_left,
                stopped: taken.taken.stopped,
                return_to: taken.return_to,
            };
            let answer = Json(view).into_response();
            let https = page_is_https(&headers);
            clear_ticket(&headers, crate::auth::sign_browser_in(&state, &headers, &token, https, answer).await)
        }
        Err(err @ AccountsError::SecondStepGone) => clear_ticket(&headers, error(err)),
        Err(err) => error(err),
    }
}

/// A challenge for the sign-in waiting in this browser, for its second
/// step with one of its account's passkeys: the options for
/// `navigator.credentials.get`, its answer sent to `POST /auth/two-step`.
#[utoipa::path(
    post,
    path = "/auth/two-step/passkey",
    operation_id = "second_step_passkey",
    tag = "auth",
    responses(
        (status = 200, description = "The options for the browser", body = Object),
        (status = 401, description = "No sign-in waits here (`two_step_expired`): sign in again", body = ApiError),
        (status = 409, description = "`no_passkeys`, or `passkeys_not_set_up`", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn passkey_challenge(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(ticket) = ticket(&headers) else { return error(AccountsError::SecondStepGone) };
    match state.accounts.begin_second_step_passkey(ticket).await {
        Ok(options) => Json(options).into_response(),
        Err(err) => error(err),
    }
}

// The account's own --------------------------------------------------------------

/// The account's two-step sign-in, as Account → Sign-in shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct TwoStepInfo {
    on: bool,
    /// The server requires it: it can't be turned off, only moved to
    /// another app.
    required: bool,
    /// When the authenticator app was set up; none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    app_added: Option<String>,
    /// The app's codes stopped after 100 wrong in a row: set it up again.
    stopped: bool,
    recovery_codes_left: i64,
    /// Requiring two-step turned it on with the account's passkeys: its
    /// recovery codes wait to be made
    /// (`POST /account/two-step/recovery-codes/due`).
    recovery_codes_due: bool,
}

impl From<TwoStepView> for TwoStepInfo {
    fn from(view: TwoStepView) -> Self {
        Self {
            on: view.on,
            required: view.required,
            app_added: view.app_added.map(context::time::rfc3339),
            stopped: view.stopped,
            recovery_codes_left: view.recovery_codes_left,
            recovery_codes_due: view.recovery_codes_due,
        }
    }
}

/// The account's two-step sign-in: the main profile's.
#[utoipa::path(
    get,
    path = "/account/two-step",
    operation_id = "get_own_two_step",
    tag = "household",
    responses(
        (status = 200, description = "The account's two-step sign-in", body = TwoStepInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.own_two_step(&viewer).await {
        Ok(view) => Json(TwoStepInfo::from(view)).into_response(),
        Err(err) => error(err),
    }
}

/// The password, and the second step where two-step is on.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProveRequest {
    /// The account's password.
    #[serde(default)]
    password: Option<String>,
    /// A code from the authenticator app, or a recovery code.
    #[serde(default)]
    code: Option<String>,
    /// Or one of the account's passkeys, answering the challenge of
    /// `POST /account/passkeys/challenge`.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
}

/// A secret for an authenticator app, waiting for its first code.
#[derive(Serialize, ToSchema)]
pub(crate) struct NewAppView {
    /// Base32, to type into the app.
    secret: String,
    /// `otpauth://totp/…`: what the QR code says, and a link that opens an
    /// authenticator app on this device.
    uri: String,
    /// The first code must come before then.
    expires: String,
    /// The first code (`PUT`) needs the password with it.
    password_needed: bool,
}

/// Starts setting an authenticator app up: a new secret, for the app.
/// While two-step is off, it turns it on once the app's first code comes
/// (`PUT`); the password is asked now or then, unless this session signed
/// in just now. While it's on, it moves it to another app (or sets the
/// app up again after it stopped), and takes the password and the current
/// second step now. The secret waits 15 minutes, for this session alone.
#[utoipa::path(
    post,
    path = "/account/two-step/app",
    operation_id = "begin_two_step_app",
    tag = "household",
    request_body = ProveRequest,
    responses(
        (status = 200, description = "The secret, for the app", body = NewAppView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`no_password`: the account signs in through its provider, whose own second step applies", body = ApiError),
        (status = 422, description = "`wrong_password`, or `wrong_code`", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
        (status = 503, description = "`no_secret_key`: the server has no `secret.key`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn begin_app(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<ProveRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    let given = given(request.code.as_deref(), request.passkey.as_ref(), viewer.session);
    let begun = state.accounts.begin_app(&viewer, request.password.as_deref(), given, &device).await;
    match begun {
        Ok(app) => Json(NewAppView {
            secret: app.secret,
            uri: app.uri,
            expires: context::time::rfc3339(app.expires),
            password_needed: app.password_needed,
        })
        .into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FinishAppRequest {
    /// The app's first code.
    code: String,
    /// The account's password, where it wasn't given when the secret was
    /// asked for (and the session didn't sign in just now).
    #[serde(default)]
    password: Option<String>,
}

/// Recovery codes, shown once.
#[derive(Serialize, ToSchema)]
pub(crate) struct RecoveryCodesView {
    /// Ten codes, each signing in once in place of the second step.
    pub(crate) recovery_codes: Vec<String>,
}

/// Two-step set up, or moved.
#[derive(Serialize, ToSchema)]
pub(crate) struct AppSetView {
    /// Two-step turned on: its ten recovery codes, shown once. Left out
    /// when it moved to another app, whose codes alone work from now.
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_codes: Option<Vec<String>>,
}

/// Finishes setting the authenticator app up with its first code: two-step
/// turns on with ten recovery codes, or moves to that app.
#[utoipa::path(
    put,
    path = "/account/two-step/app",
    operation_id = "finish_two_step_app",
    tag = "household",
    request_body = FinishAppRequest,
    responses(
        (status = 200, description = "On, or moved", body = AppSetView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`setup_gone`: start again; `two_step_on`, `two_step_off`: it changed meanwhile", body = ApiError),
        (status = 422, description = "`wrong_password`, or `wrong_code` (`wrong`)", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn finish_app(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<FinishAppRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    match state.accounts.finish_app(&viewer, &request.code, request.password.as_deref(), &device).await {
        Ok(recovery_codes) => Json(AppSetView { recovery_codes }).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProveAllRequest {
    /// The account's password.
    password: String,
    /// A code from the authenticator app, or a recovery code.
    #[serde(default)]
    code: Option<String>,
    /// Or one of the account's passkeys, answering the challenge of
    /// `POST /account/passkeys/challenge`.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
}

impl ProveAllRequest {
    fn given(&self, session: Uuid) -> Option<Given<'_>> {
        given(self.code.as_deref(), self.passkey.as_ref(), session)
    }
}

/// New recovery codes, with the password and a second step: the old ones
/// stop working.
#[utoipa::path(
    post,
    path = "/account/two-step/recovery-codes",
    operation_id = "new_recovery_codes",
    tag = "household",
    request_body = ProveAllRequest,
    responses(
        (status = 200, description = "Ten new codes, shown once", body = RecoveryCodesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`two_step_off`", body = ApiError),
        (status = 422, description = "`wrong_password`, or `wrong_code`", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn new_recovery_codes(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<ProveAllRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    match state.accounts.new_recovery_codes(&viewer, &request.password, request.given(viewer.session), &device).await {
        Ok(recovery_codes) => Json(RecoveryCodesView { recovery_codes }).into_response(),
        Err(err) => error(err),
    }
}

/// The recovery codes due to an account whose two-step Require turned on
/// with its passkeys: made now and shown once. Asked by the web client as
/// `recovery_codes_due` says, once.
#[utoipa::path(
    post,
    path = "/account/two-step/recovery-codes/due",
    operation_id = "due_recovery_codes",
    tag = "household",
    responses(
        (status = 200, description = "Ten codes, shown once", body = RecoveryCodesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`recovery_codes_not_due`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn due_recovery_codes(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.due_recovery_codes(&viewer).await {
        Ok(recovery_codes) => Json(RecoveryCodesView { recovery_codes }).into_response(),
        Err(err) => error(err),
    }
}

/// Turns the account's two-step sign-in off, with the password and a
/// second step. Not while the server requires it.
#[utoipa::path(
    post,
    path = "/account/two-step/off",
    operation_id = "turn_off_own_two_step",
    tag = "household",
    request_body = ProveAllRequest,
    responses(
        (status = 204, description = "Off"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`two_step_off`, or `two_step_required`", body = ApiError),
        (status = 422, description = "`wrong_password`, or `wrong_code`", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn turn_off_own(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<ProveAllRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    match state.accounts.turn_off_two_step(&viewer, &request.password, request.given(viewer.session), &device).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

/// What turning someone's two-step off does besides.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct TurnOffRequest {
    /// Remove their passkeys too.
    #[serde(default)]
    remove_passkeys: bool,
}

/// Turns another account's two-step sign-in off, for someone who lost both
/// their app and their recovery codes: whoever can set its password can.
/// It signs the account out everywhere, and removes its passkeys where
/// asked.
#[utoipa::path(
    post,
    path = "/accounts/{id}/two-step/off",
    operation_id = "turn_off_two_step",
    tag = "household",
    params(("id" = Uuid, Path, description = "The account")),
    request_body(content = Option<TurnOffRequest>, description = "Optional: remove their passkeys too"),
    responses(
        (status = 204, description = "Off; the account is signed out everywhere"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, `owner_only` for an account with an administrator, or `yourself`", body = ApiError),
        (status = 404, description = "No such account", body = ApiError),
        (status = 409, description = "`two_step_off`", body = ApiError),
        (status = 415, description = "A body that isn't JSON", body = ApiError),
        (status = 422, description = "A body that isn't one", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn turn_off(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: axum::body::Bytes,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    // No body removes nothing more; one that isn't JSON (which a page
    // elsewhere could send without asking) or isn't a request is refused.
    let request = if body.is_empty() {
        TurnOffRequest::default()
    } else if !headers.get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json")) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    } else {
        match serde_json::from_slice::<TurnOffRequest>(&body) {
            Ok(request) => request,
            Err(_) => return StatusCode::UNPROCESSABLE_ENTITY.into_response(),
        }
    };
    match state.accounts.turn_off_two_step_for(&viewer, id, request.remove_passkeys).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

// The server's settings --------------------------------------------------------

/// An account named.
#[derive(Serialize, ToSchema)]
pub(crate) struct NamedAccount {
    id: Uuid,
    /// Its main profile's name, as the household knows it; not the
    /// sign-in name.
    name: String,
}

/// How people sign in, as Settings → Users → Sign-in shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct SignInSettingsView {
    /// Two-step sign-in is required of everyone with a password.
    two_step_required: bool,
    /// Passwords sign in (the owner's always does from the home network).
    password_sign_in: bool,
    /// The single sign-on provider is set up and on: password sign-in can
    /// be turned off only then.
    provider_on: bool,
    /// Accounts with a password.
    with_password: i64,
    /// Of those, with a second step.
    with_second_step: i64,
    /// Accounts with a password and no second step: those requiring it
    /// signs out.
    without_second_step: Vec<NamedAccount>,
    /// Accounts, other than the owner's, that sign in only with a
    /// password: password sign-in can't be turned off while there are any.
    password_only: Vec<NamedAccount>,
    /// Where passkeys belong; left out until the owner chooses. The away
    /// address becomes the default once there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    passkeys: Option<PasskeysPlaceView>,
    /// How many passkeys were made at each name, most first: those at
    /// another name than where they belong work nowhere.
    passkeys_made_at: Vec<PasskeysMadeAt>,
    /// Requiring two-step just now turned this administrator's on with
    /// their passkeys: their ten recovery codes, shown once.
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_codes: Option<Vec<String>>,
}

/// Where passkeys belong.
#[derive(Serialize, ToSchema)]
pub(crate) struct PasskeysPlaceView {
    /// `https://bosh.example.com`.
    address: String,
    /// `bosh.example.com`.
    name: String,
}

/// Passkeys made at a name.
#[derive(Serialize, ToSchema)]
pub(crate) struct PasskeysMadeAt {
    name: String,
    count: i64,
}

fn named(accounts: Vec<accounts::two_step::Named>) -> Vec<NamedAccount> {
    accounts.into_iter().map(|a| NamedAccount { id: a.id, name: a.name }).collect()
}

impl From<SignInSettings> for SignInSettingsView {
    fn from(settings: SignInSettings) -> Self {
        Self {
            two_step_required: settings.two_step_required,
            password_sign_in: settings.password_sign_in,
            provider_on: settings.provider_on,
            with_password: settings.with_password,
            with_second_step: settings.with_second_step,
            without_second_step: named(settings.without_second_step),
            password_only: named(settings.password_only),
            passkeys: settings.passkeys.map(|p| PasskeysPlaceView { address: p.address, name: p.name }),
            passkeys_made_at: settings
                .passkeys_made_at
                .into_iter()
                .map(|(name, count)| PasskeysMadeAt { name, count })
                .collect(),
            recovery_codes: settings.recovery_codes,
        }
    }
}

/// How people sign in.
#[utoipa::path(
    get,
    path = "/sign-in/settings",
    operation_id = "get_sign_in_settings",
    tag = "household",
    responses(
        (status = 200, description = "How people sign in", body = SignInSettingsView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.sign_in_settings(&viewer).await {
        Ok(settings) => Json(SignInSettingsView::from(settings)).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignInSettingsPatch {
    /// Require two-step sign-in of everyone with a password: for an
    /// administrator who has a second step. Accounts without one are
    /// signed out everywhere, and set it up at their next sign-in.
    #[serde(default)]
    two_step_required: Option<bool>,
    /// Passwords sign in: the owner's to turn off, while the provider is
    /// on and every other account has another way in.
    #[serde(default)]
    password_sign_in: Option<bool>,
    /// Where passkeys belong: the owner's to choose. An HTTPS address at a
    /// domain name (or `http://localhost`), with no path; passkeys made at
    /// another name stop working.
    #[serde(default)]
    passkeys_address: Option<String>,
}

/// Changes how people sign in.
#[utoipa::path(
    patch,
    path = "/sign-in/settings",
    operation_id = "change_sign_in_settings",
    tag = "household",
    request_body = SignInSettingsPatch,
    responses(
        (status = 200, description = "Changed", body = SignInSettingsView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, administration isn't confirmed, `owner_only` for password sign-in or passkeys' address, or `no_second_step`", body = ApiError),
        (status = 409, description = "`sso_off`: password sign-in goes off only while the provider is on; `password_only` (with `accounts`): these sign in only with a password", body = ApiError),
        (status = 422, description = "`passkeys_address` isn't one passkeys can work at", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(patch): Json<SignInSettingsPatch>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let change = SignInSettingsChange {
        two_step_required: patch.two_step_required,
        password_sign_in: patch.password_sign_in,
        passkeys_address: patch.passkeys_address,
        boshs_address: state.away.get().and_then(|away| away.address().url()),
    };
    match state.accounts.change_sign_in_settings(&viewer, change).await {
        Ok(settings) => Json(SignInSettingsView::from(settings)).into_response(),
        Err(err) => error(err),
    }
}
