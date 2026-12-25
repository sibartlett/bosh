//! Single sign-on's routes ([accounts.md](../../../specs/accounts.md#single-sign-on),
//! [api.md](../../../specs/api.md#single-sign-on)): the sign-in page's ways
//! in; starting a sign-in through a provider and its callback; an
//! invitation accepted through one; Account → Sign-in's links; an
//! account's links for administrators; and the owner's provider settings.
//! The identity layer behind them is the accounts' ([`accounts::sso`]).

use accounts::Clash;
use accounts::sso::{
    Binding, Finished, KindError, LinkView, NewAccounts, NewAccountsChange, OnlyWayInFor, ProviderChange, ProviderForm,
    ProviderView, Refusal, Start, StartingLimits, Tried,
};
use axum::Json;
use axum::extract::{Path, Query, RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use i18n::Text;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::AppState;
use crate::auth::{
    CookieName, MeInfo, PeerAddress, device, error, session_token, set_cookie, sign_browser_in, with_cookies,
};
use crate::error::{ApiError, ErrorCode};
use crate::invitations::AgeLimitView;
use crate::set_by::SetBy;

/// The cookie that binds a flow to the browser that started it, over
/// plain HTTP; over HTTPS it's the `__Host-` one, which no other site on
/// the same domain can set. Each is read on its own: a flow takes the one
/// its saved address calls for.
const FLOW_COOKIE: CookieName = CookieName { plain: "bosh_sso", secure: "__Host-bosh_sso" };
/// The one kind of provider the settings show now.
const OIDC: &str = "oidc";
/// The most parameters, and bytes, a callback's query is read for.
const CALLBACK_PARAMS_AT_MOST: usize = 16;
const CALLBACK_AT_MOST: usize = 16 * 1024;

/// The browser's flow bindings, from its cookies: each flow takes the one
/// its saved address calls for.
fn flow_binding(headers: &HeaderMap) -> Binding<'_> {
    let read = |name| {
        crate::auth::cookie(headers, &[name]).filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    Binding { secure: read(FLOW_COOKIE.secure), plain: read(FLOW_COOKIE.plain) }
}

/// The flow cookies the browser sent, set again for another 10 minutes
/// (a join still waiting), or cleared.
fn flow_cookies_again(headers: &HeaderMap, renew: bool, cookies: &mut HeaderMap) {
    let binding = flow_binding(headers);
    for (value, https) in [(binding.secure, true), (binding.plain, false)] {
        if let Some(value) = value {
            cookies.append(header::SET_COOKIE, flow_cookie(if renew { value } else { "" }, https));
        }
    }
}

/// The flow's cookie holding `binding` (empty and expired to clear it),
/// for a saved address on HTTPS when `https`. `SameSite=Lax`: the
/// provider sends the browser back by a top-level navigation, which Lax
/// cookies go with.
fn flow_cookie(binding: &str, https: bool) -> HeaderValue {
    let max_age = if binding.is_empty() { 0 } else { accounts::sso::FLOW_LASTS.as_secs() };
    set_cookie(if https { FLOW_COOKIE.secure } else { FLOW_COOKIE.plain }, binding, max_age, https)
}

fn is_https(address: &str) -> bool {
    address.starts_with("https://")
}

/// Whether the request asked for the saved address's host: a browser at
/// another address (a LAN one, the tailnet's) can't finish where the
/// provider sends it back. Behind a named proxy that rewrites `Host`, the
/// host it forwards counts too ([`proxies::Client`]).
pub(crate) fn at_saved_address(headers: &HeaderMap, asked: &proxies::Client, address: &str) -> bool {
    let Ok(saved) = url::Url::parse(address) else { return false };
    let hosts = [headers.get(header::HOST).and_then(|v| v.to_str().ok()), asked.host.as_deref()];
    hosts.into_iter().flatten().any(|host| {
        url::Url::parse(&format!("{}://{host}", saved.scheme())).is_ok_and(|asked| {
            asked.host_str().map(str::to_ascii_lowercase) == saved.host_str().map(str::to_ascii_lowercase)
                && asked.port_or_known_default() == saved.port_or_known_default()
        })
    })
}

/// Whether a request that starts a flow came from a page at the saved
/// address, by its `Origin`, which a browser sends with every `POST`.
pub(crate) fn from_saved_address(headers: &HeaderMap, address: &str) -> bool {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    origin.is_some_and(|o| Some(o.to_ascii_lowercase()) == accounts::sso::address_origin(address))
}

/// The answer for a page at another address than the saved one.
fn wrong_address(address: &str) -> Response {
    ApiError::new(ErrorCode::Conflict, Text::new("signIn.wrongAddress").with("address", address))
        .with_details(serde_json::json!({ "reason": "sso_wrong_address", "address": address }))
        .into_response()
}

/// A provider's refusal of its settings, or of a use, as the API says it:
/// at the issuer's field when it's its address.
pub(crate) fn provider_error(err: &KindError) -> Response {
    tracing::info!("a sign-in provider: {err}");
    let reason = |error: ApiError, reason: &str| error.with_details(serde_json::json!({ "reason": reason }));
    match err {
        KindError::Unreachable(_) => {
            reason(ApiError::invalid("issuer", Text::new("signIn.unreachable")), "unreachable").into_response()
        }
        KindError::WrongIssuer => {
            reason(ApiError::invalid("issuer", Text::new("signIn.wrongIssuer")), "wrong_issuer").into_response()
        }
        KindError::NotSecure => {
            reason(ApiError::invalid("issuer", Text::new("signIn.notSecure")), "not_secure").into_response()
        }
        KindError::Setting(field) => {
            ApiError::invalid(field, Text::new("signIn.setting").with("field", field.replace('_', " "))).into_response()
        }
        KindError::TurnedDown(_) => {
            reason(ApiError::new(ErrorCode::Conflict, "signIn.turnedDown"), "turned_down").into_response()
        }
        KindError::Denied | KindError::Refused(_) => {
            reason(ApiError::new(ErrorCode::Conflict, "signIn.refused"), "refused").into_response()
        }
    }
}

/// The provider of `kind`'s id, or the answer that none is set up: of
/// another kind than these routes', whoever may change it.
async fn provider_id(state: &AppState, viewer: &accounts::SessionViewer, kind: &str) -> Result<Uuid, Box<Response>> {
    match state.accounts.sign_in_provider_id(viewer, kind).await {
        Ok(Some(id)) => only_oidc(kind).map(|()| id),
        Ok(None) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(error(err))),
    }
}

/// Only the OpenID Connect kind is set up through these routes, for now.
fn only_oidc(kind: &str) -> Result<(), Box<Response>> {
    if kind == OIDC { Ok(()) } else { Err(Box::new(ApiError::not_found().into_response())) }
}

// The sign-in page ---------------------------------------------------------

/// A way in the sign-in page offers.
#[derive(Serialize, ToSchema)]
pub(crate) struct SignInWayView {
    provider: Uuid,
    /// `oidc`; more kinds may come.
    kind: String,
    /// The provider's name, for its button ("Sign in with Authentik").
    name: String,
    /// This server's saved address, where signing in through it starts
    /// and ends.
    address: String,
    /// This page is at that address: linking and confirming work only
    /// there; elsewhere the page says to open Bosh there instead.
    here: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SignInWaysView {
    ways: Vec<SignInWayView>,
}

/// The single sign-on providers that are on, for the sign-in page's
/// buttons, and Account → Sign-in's.
#[utoipa::path(
    get,
    path = "/auth/sso",
    operation_id = "sso_ways",
    tag = "auth",
    responses((status = 200, description = "The ways in besides a password", body = SignInWaysView)),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn ways(State(state): State<AppState>, asked: proxies::Client, headers: HeaderMap) -> Response {
    match state.accounts.sign_in_ways().await {
        Ok(ways) => Json(SignInWaysView {
            ways: ways
                .into_iter()
                .map(|w| SignInWayView {
                    here: at_saved_address(&headers, &asked, &w.address),
                    provider: w.provider,
                    kind: w.kind,
                    name: w.name,
                    address: w.address,
                })
                .collect(),
        })
        .into_response(),
        Err(err) => error(err),
    }
}

// Starting -----------------------------------------------------------------

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct StartQuery {
    /// The provider, from `GET /auth/sso`.
    provider: Uuid,
    /// Where to land once signed in: a path here. `/` if left out.
    return_to: Option<String>,
    /// Ask the provider to show its sign-in, to choose another account.
    #[serde(default)]
    again: bool,
    /// Sent to the saved address from another: go on whatever the `Host`
    /// says (a proxy that rewrites it), rather than send it again.
    #[serde(default)]
    moved: bool,
}

/// The browser goes to `location`.
fn see_other(location: &str) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
}

/// `path` with `sso=<code>` added to its query.
fn with_outcome(path: &str, code: &str) -> String {
    let joiner = if path.contains('?') { '&' } else { '?' };
    format!("{path}{joiner}sso={code}")
}

/// Signs in through a provider, as a link the sign-in page's button
/// follows: the browser goes on to the provider, and comes back to the
/// callback. Started at another address than the saved one, it goes to the
/// saved one first, so the cookies land where the provider sends it back.
/// What can't start goes back to the sign-in page, with `sso` saying why.
#[utoipa::path(
    get,
    path = "/auth/sso/start",
    operation_id = "sso_start_sign_in",
    tag = "auth",
    params(StartQuery),
    responses((status = 303, description = "To the provider's sign-in, the saved address, or back to the sign-in page")),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn start_sign_in(
    State(state): State<AppState>,
    address: PeerAddress,
    asked: proxies::Client,
    headers: HeaderMap,
    Query(query): Query<StartQuery>,
) -> Response {
    // Only the browser going there itself starts one: not a picture, frame
    // or script another site's page loads, which would use up the limit
    // on starts for everyone at the visitor's address.
    if !followed_as_a_page(&headers) {
        return see_other(&with_outcome("/sign-in", "refused"));
    }
    let provider = match state.accounts.sign_in_ways().await {
        Ok(ways) => ways.into_iter().find(|w| w.provider == query.provider),
        Err(err) => return error(err),
    };
    let Some(provider) = provider else { return see_other(&with_outcome("/sign-in", "off")) };
    if !query.moved && !at_saved_address(&headers, &asked, &provider.address) {
        let mut to = url::Url::parse(&format!("{}/api/v1/auth/sso/start", provider.address)).ok();
        if let Some(to) = to.as_mut() {
            let mut pairs = to.query_pairs_mut();
            pairs.append_pair("provider", &provider.provider.to_string()).append_pair("moved", "true");
            if let Some(return_to) = &query.return_to {
                pairs.append_pair("return_to", return_to);
            }
            if query.again {
                pairs.append_pair("again", "true");
            }
        }
        return match to {
            Some(to) => see_other(to.as_str()),
            None => see_other(&with_outcome("/sign-in", "off")),
        };
    }
    let device = device(&headers, address);
    let started = state
        .accounts
        .sso_start(provider.provider, Start::SignIn { device: &device }, query.return_to.as_deref(), query.again)
        .await;
    match started {
        Ok(started) => {
            let mut response = see_other(&started.address);
            response
                .headers_mut()
                .insert(header::SET_COOKIE, flow_cookie(&started.binding, is_https(&provider.address)));
            response
        }
        Err(accounts::AccountsError::Provider(err)) => {
            tracing::info!("a sign-in through a provider couldn't start: {err}");
            see_other(&with_outcome("/sign-in", Refusal::of(&err).code()))
        }
        Err(accounts::AccountsError::Conflict(Clash::ProviderOff)) => see_other(&with_outcome("/sign-in", "off")),
        // A link the page followed: back to it, not an error page.
        Err(accounts::AccountsError::TooManyAttempts { .. }) => see_other(&with_outcome("/sign-in", "too_many")),
        Err(err) => error(err),
    }
}

/// Whether a request is the browser's own navigation to a page, as the
/// `Sec-Fetch-` headers say where it sends them (every browser now), or
/// comes from this server's own pages (its service worker fetches a
/// navigation again as `same-origin`). Another site may still send the
/// browser here by a link (the sign-in page at another address), so only
/// what another site loads by itself is refused.
fn followed_as_a_page(headers: &HeaderMap) -> bool {
    let header = |name: &str| headers.get(name).map(HeaderValue::as_bytes);
    let is = |name: &str, value: &str| header(name).is_none_or(|v| v == value.as_bytes());
    header("sec-fetch-site") == Some(b"same-origin".as_slice())
        || (is("sec-fetch-dest", "document") && is("sec-fetch-mode", "navigate"))
}

/// What a flow is for.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SsoPurpose {
    /// Signing in.
    SignIn,
    /// Accepting an invitation in place of choosing a password.
    Invitation,
    /// Linking the signed-in account (Account → Sign-in), its identity
    /// confirmed recently.
    Link,
    /// Confirming for administration, or that it's them, by signing in
    /// again there.
    Confirm,
    /// Confirming one email change on the main profile.
    Email,
    /// The owner trying a sign-in: it links, makes and signs in nothing.
    Try,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SsoStartRequest {
    provider: Uuid,
    purpose: SsoPurpose,
    /// The invitation's code, accepting one.
    invitation: Option<String>,
    /// Where the browser lands after, a path here; `sso` is added to its
    /// query to say how it went.
    return_to: Option<String>,
    /// Ask the provider to show its sign-in, to choose another account
    /// after one was refused.
    #[serde(default)]
    again: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SsoStartedView {
    /// The provider's sign-in: the browser goes there.
    address: String,
}

/// Starts a sign-in through a provider for any purpose: the browser goes
/// to the address answered (the flow's cookie is set), and comes back to
/// the callback. Only from a page at the saved address
/// (`sso_wrong_address`, with `details.address`). Linking needs the
/// account's identity confirmed recently (`confirmation_required`); a try
/// is the owner's.
#[utoipa::path(
    post,
    path = "/auth/sso/start",
    operation_id = "sso_start",
    tag = "auth",
    request_body = SsoStartRequest,
    responses(
        (status = 200, description = "Go on to the provider; the flow's cookie is set", body = SsoStartedView),
        (status = 401, description = "Not signed in, for linking, confirming or a try", body = ApiError),
        (status = 403, description = "`confirmation_required`, or not the owner's (a try)", body = ApiError),
        (status = 404, description = "No such provider, or invitation", body = ApiError),
        (status = 409, description = "`sso_wrong_address`, `sso_off`, `already_linked`, `not_linked`, `invitation_gone`", body = ApiError),
        (status = 422, description = "The provider can't be reached, or its settings can't be used", body = ApiError),
        (status = 429, description = "Too many wrong invitation codes, or starts from this address", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn start(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<SsoStartRequest>,
) -> Response {
    let provider = match state.accounts.sign_in_ways().await {
        Ok(ways) => ways.into_iter().find(|w| w.provider == request.provider).map(|w| w.address),
        Err(err) => return error(err),
    };
    // A try works while the provider is off: it's read from the settings.
    let saved = match provider {
        Some(saved) => saved,
        None if request.purpose == SsoPurpose::Try => {
            let viewer = with_session!(state, headers);
            match state.accounts.sign_in_provider(&viewer, OIDC).await {
                Ok(Some(p)) if p.id == request.provider && !p.address.is_empty() => p.address,
                Ok(_) => return ApiError::not_found().into_response(),
                Err(err) => return error(err),
            }
        }
        None => return error(accounts::AccountsError::Conflict(Clash::ProviderOff)),
    };
    if !from_saved_address(&headers, &saved) {
        return wrong_address(&saved);
    }
    let device = device(&headers, address);
    let needs_session =
        matches!(request.purpose, SsoPurpose::Link | SsoPurpose::Confirm | SsoPurpose::Email | SsoPurpose::Try);
    let viewer = if needs_session { Some(with_session!(state, headers)) } else { None };
    let code = request.invitation.unwrap_or_default();
    let start = match (request.purpose, viewer.as_ref()) {
        (SsoPurpose::SignIn, _) => Start::SignIn { device: &device },
        (SsoPurpose::Invitation, _) => Start::Invitation { code: &code, device: &device },
        (SsoPurpose::Link, Some(viewer)) => Start::Link { viewer },
        (SsoPurpose::Email, Some(viewer)) => Start::Email { viewer },
        (SsoPurpose::Confirm, Some(viewer)) => Start::Confirm { viewer },
        (SsoPurpose::Try, Some(viewer)) => Start::Try { viewer },
        (_, None) => return ApiError::unauthorized().into_response(),
    };
    match state.accounts.sso_start(request.provider, start, request.return_to.as_deref(), request.again).await {
        Ok(started) => {
            let mut response = Json(SsoStartedView { address: started.address }).into_response();
            response.headers_mut().insert(header::SET_COOKIE, flow_cookie(&started.binding, is_https(&saved)));
            response
        }
        Err(err) => error(err),
    }
}

/// Where a provider sends the browser back: the flow is finished, and the
/// browser goes on to the page it's for, `sso` in its query saying how it
/// went (`linked`, `confirmed`, `tried`, `join`, `two_step` (on the
/// sign-in page, which asks for the second step), or why it was refused:
/// `expired`, `refused`, `denied`, `unreachable`, `off`, `not_linked`,
/// `not_in_group`, `taken`, `already_linked`, `disabled`,
/// `not_this_account`, `not_fresh`, `invitation_gone`). Signed in, the
/// session's cookie is set and it lands where the sign-in asked.
#[utoipa::path(
    get,
    path = "/auth/sso/callback",
    operation_id = "sso_callback",
    tag = "auth",
    responses((status = 303, description = "On to the page the flow is for")),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn callback(
    State(state): State<AppState>,
    asked: proxies::Client,
    address: PeerAddress,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let query = query.unwrap_or_default();
    let params: Vec<(String, String)> = if query.len() > CALLBACK_AT_MOST {
        Vec::new()
    } else {
        url::form_urlencoded::parse(query.as_bytes())
            .take(CALLBACK_PARAMS_AT_MOST)
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect()
    };
    let callback = accounts::sso::Callback { params };
    let binding = flow_binding(&headers);
    let device = device(&headers, address);
    let answered = state.accounts.sso_finish(&callback, binding, session_token(&headers), &device).await;
    let answered = match answered {
        Ok(answered) => answered,
        Err(err) => return error(err),
    };
    // The callback is at the flow's saved address: its cookies are as
    // secure as that is. With no flow to say, by the providers' addresses.
    let https = match answered.https {
        Some(https) => https,
        None => match state.accounts.sign_in_ways().await {
            Ok(ways) => ways.iter().any(|w| is_https(&w.address) && at_saved_address(&headers, &asked, &w.address)),
            Err(_) => false,
        },
    };
    let mut keep_flow_cookie = None;
    let mut ticket = None;
    let (location, session) = match answered.finished {
        Finished::SignedIn { signed_in, return_to } => (return_to, Some(signed_in.token)),
        // The sign-in page asks for the second step.
        Finished::SecondStep { due, .. } => {
            ticket = Some(due.ticket);
            (with_outcome("/sign-in", "two_step"), None)
        }
        Finished::Joining { return_to } => {
            // The join waits 10 minutes from now: so does its cookie.
            keep_flow_cookie = binding.for_https(https);
            (with_outcome(&return_to, "join"), None)
        }
        Finished::Linked { return_to } => (with_outcome(&return_to, "linked"), None),
        Finished::Confirmed { return_to } => (with_outcome(&return_to, "confirmed"), None),
        Finished::Tried { return_to } => (with_outcome(&return_to, "tried"), None),
        Finished::Refused { why, return_to } => (with_outcome(&return_to, why.code()), None),
    };
    let mut cookies = Vec::new();
    if let Some(ticket) = ticket {
        cookies.extend(crate::two_step::ticket_cookie(&ticket, https));
    }
    cookies.push(flow_cookie(keep_flow_cookie.unwrap_or_default(), https));
    let answer = with_cookies(see_other(&location), cookies);
    match session {
        Some(token) => sign_browser_in(&state, &headers, &token, https, answer).await,
        None => answer,
    }
}

// Invitations through a provider -------------------------------------------

#[derive(Serialize, ToSchema)]
pub(crate) struct JoiningView {
    provider: Uuid,
    /// The provider's name ("Authentik").
    provider_name: String,
    /// The provider's name for the person, to suggest as the sign-in name.
    #[serde(skip_serializing_if = "Option::is_none")]
    suggested_name: Option<String>,
}

/// The invitation this browser accepted through a provider, waiting for
/// a sign-in name (`sso=join`).
#[utoipa::path(
    get,
    path = "/auth/sso/join",
    operation_id = "sso_joining",
    tag = "auth",
    responses(
        (status = 200, description = "Waiting for a sign-in name", body = JoiningView),
        (status = 404, description = "Nothing waits: start again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn joining(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match state.accounts.sso_joining(flow_binding(&headers)).await {
        Ok(Some(j)) => {
            Json(JoiningView { provider: j.provider, provider_name: j.provider_name, suggested_name: j.suggested_name })
                .into_response()
        }
        Ok(None) => start_again(),
        Err(err) => error(err),
    }
}

/// Nothing waits for this browser: its sign-in took too long, or was
/// used.
fn start_again() -> Response {
    ApiError::new(ErrorCode::NotFound, "signIn.startAgain").into_response()
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SsoJoinRequest {
    email: Option<String>,
    /// The sign-in name they choose.
    name: String,
    /// The main profile's name; the sign-in name if left out.
    profile_name: Option<String>,
}

/// Makes the account the invitation accepted through a provider waits
/// for: no password, linked to the provider's identity, with the role,
/// home and limits the invitation carries. Signs in. A name that can't be
/// used leaves it waiting for another.
#[utoipa::path(
    post,
    path = "/auth/sso/join",
    operation_id = "sso_join",
    tag = "auth",
    request_body = SsoJoinRequest,
    responses(
        (status = 200, description = "The account is made, and signed in; the session cookie is set", body = MeInfo),
        (status = 404, description = "Nothing waits: start again", body = ApiError),
        (status = 409, description = "`invitation_gone`, `linked_elsewhere`, `sso_off`", body = ApiError),
        (status = 422, description = "The name can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn join(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<SsoJoinRequest>,
) -> Response {
    let device = device(&headers, address);
    let binding = flow_binding(&headers);
    let email = take!(crate::email::optional(request.email.as_deref()));
    let profile = accounts::invitations::JoinProfile { name: request.profile_name.as_deref(), email };
    match state.accounts.sso_join(binding, &request.name, profile, &device).await {
        Ok(done) => {
            crate::email::start_sending(&state, done.me.account, done.me.account, email);
            let mut response = crate::auth::signed_in(&state, &headers, address, done).await;
            flow_cookies_again(&headers, false, response.headers_mut());
            response
        }
        // The join waits for another name, 10 minutes from now.
        Err(err @ accounts::AccountsError::Invalid { .. }) => {
            let mut response = error(err);
            flow_cookies_again(&headers, true, response.headers_mut());
            response
        }
        Err(accounts::AccountsError::NotFound) => start_again(),
        Err(err) => error(err),
    }
}

// A try ---------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub(crate) struct TriedView {
    provider: Uuid,
    /// The provider's id for the person: what a link is made by.
    subject: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    groups: Vec<String>,
    second_factor: bool,
    /// The account here it's linked to, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_to: Option<String>,
    /// It's in the administrators' group.
    administrator: bool,
    /// Its first sign-in would make it an account.
    would_make_account: bool,
}

impl From<Tried> for TriedView {
    fn from(t: Tried) -> Self {
        Self {
            provider: t.provider,
            subject: t.subject,
            name: t.name,
            groups: t.groups,
            second_factor: t.second_factor,
            linked_to: t.linked_to,
            administrator: t.administrator,
            would_make_account: t.would_make_account,
        }
    }
}

/// What the owner's last try in this session read (`sso=tried`), once.
#[utoipa::path(
    get,
    path = "/auth/sso/tried",
    operation_id = "sso_tried",
    tag = "auth",
    responses(
        (status = 200, description = "What the try read, and what it would mean here", body = TriedView),
        (status = 404, description = "No try waits", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn tried(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.sso_tried(&viewer) {
        Some(tried) => Json(TriedView::from(tried)).into_response(),
        None => ApiError::not_found().into_response(),
    }
}

// Links ---------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub(crate) struct LinkInfo {
    provider: Uuid,
    kind: String,
    /// The provider's name ("Authentik").
    provider_name: String,
    /// The provider's name for the person ("Linked as priya").
    name: String,
    created: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used: Option<String>,
    /// The browsers it signed in that are still signed in (but this one):
    /// unlinking can sign them out too.
    sessions: i64,
    /// It can be unlinked: the account keeps another way in.
    can_unlink: bool,
}

impl From<LinkView> for LinkInfo {
    fn from(l: LinkView) -> Self {
        Self {
            provider: l.provider,
            kind: l.kind,
            provider_name: l.provider_name,
            name: l.name,
            created: rfc3339(l.created),
            last_used: l.last_used.map(rfc3339),
            sessions: l.sessions,
            can_unlink: l.can_unlink,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct OwnSignInView {
    /// The account has a password.
    password: bool,
    links: Vec<LinkInfo>,
}

/// Account → Sign-in: whether the account has a password, and its links.
#[utoipa::path(
    get,
    path = "/account/sign-in",
    operation_id = "get_own_sign_in",
    tag = "account",
    responses(
        (status = 200, description = "The account's ways in", body = OwnSignInView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the account's main profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own_sign_in(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.own_sign_in(&viewer).await {
        Ok(own) => {
            Json(OwnSignInView { password: own.password, links: own.links.into_iter().map(Into::into).collect() })
                .into_response()
        }
        Err(err) => error(err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct UnlinkQuery {
    /// Also sign out the browsers the link signed in (this one stays).
    #[serde(default)]
    sign_out: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct UnlinkedView {
    /// How many browsers were signed out with it.
    signed_out: u64,
}

/// Unlinks the account's link through `provider`, its identity confirmed
/// recently (`confirmation_required`). The provider's link of an account
/// with no password stays until it has one (`only_way_in`).
#[utoipa::path(
    delete,
    path = "/account/sign-in/links/{provider}",
    operation_id = "unlink_own",
    tag = "account",
    params(("provider" = Uuid, Path), UnlinkQuery),
    responses(
        (status = 200, description = "Unlinked", body = UnlinkedView),
        (status = 403, description = "`confirmation_required`, or not the account's main profile", body = ApiError),
        (status = 404, description = "No such link", body = ApiError),
        (status = 409, description = "`only_way_in`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn unlink_own(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider): Path<Uuid>,
    Query(query): Query<UnlinkQuery>,
) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.unlink(&viewer, viewer.account, provider, query.sign_out).await {
        Ok(signed_out) => Json(UnlinkedView { signed_out }).into_response(),
        Err(err) => error(err),
    }
}

/// An account's links, for an administrator who manages it.
#[utoipa::path(
    get,
    path = "/accounts/{id}/links",
    operation_id = "get_account_links",
    tag = "users",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, description = "Its links", body = [LinkInfo]),
        (status = 403, description = "An administrator who may not manage it, or hasn't confirmed administration", body = ApiError),
        (status = 404, description = "No such account, or not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn account_links(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.account_links(&viewer, id).await {
        Ok(links) => Json(links.into_iter().map(LinkInfo::from).collect::<Vec<_>>()).into_response(),
        Err(err) => error(err),
    }
}

/// Unlinks an account's link, for an administrator who manages it (a
/// provider account that's gone).
#[utoipa::path(
    delete,
    path = "/accounts/{id}/links/{provider}",
    operation_id = "unlink_account",
    tag = "users",
    params(("id" = Uuid, Path), ("provider" = Uuid, Path), UnlinkQuery),
    responses(
        (status = 200, description = "Unlinked", body = UnlinkedView),
        (status = 403, description = "An administrator who may not manage it, or hasn't confirmed administration", body = ApiError),
        (status = 404, description = "No such account or link, or not an administrator", body = ApiError),
        (status = 409, description = "`only_way_in`", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn unlink_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, provider)): Path<(Uuid, Uuid)>,
    Query(query): Query<UnlinkQuery>,
) -> Response {
    let viewer = with_session!(state, headers);
    // A member's own are unlinked from Account → Sign-in.
    if !viewer.role.is_admin() {
        return error(accounts::AccountsError::NotFound);
    }
    match state.accounts.unlink(&viewer, id, provider, query.sign_out).await {
        Ok(signed_out) => Json(UnlinkedView { signed_out }).into_response(),
        Err(err) => error(err),
    }
}

// The provider's settings ----------------------------------------------------

/// Who gets an account at a first sign-in.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NewAccountsName {
    Nobody,
    Anyone,
    Group,
}

impl From<NewAccounts> for NewAccountsName {
    fn from(n: NewAccounts) -> Self {
        match n {
            NewAccounts::Nobody => Self::Nobody,
            NewAccounts::Anyone => Self::Anyone,
            NewAccounts::Group => Self::Group,
        }
    }
}

impl From<NewAccountsName> for NewAccounts {
    fn from(n: NewAccountsName) -> Self {
        match n {
            NewAccountsName::Nobody => Self::Nobody,
            NewAccountsName::Anyone => Self::Anyone,
            NewAccountsName::Group => Self::Group,
        }
    }
}

/// What an account made at a first sign-in starts with: always a member.
#[derive(Serialize, Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartingView {
    /// Its libraries; null for every library, and new ones.
    #[serde(default)]
    libraries: Option<Vec<Uuid>>,
    /// Null for no age limit.
    #[serde(default)]
    age_limit: Option<AgeLimitView>,
    /// It lives here.
    #[serde(default)]
    home: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct NewAccountsView {
    who: NewAccountsName,
    /// The group accounts are made for, kept while another choice is made.
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    starting: StartingView,
}

/// How the provider last answered.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProviderStateView {
    /// `working`, `unreachable`, `turned_down`, or `unsuitable`: it doesn't
    /// offer what a sign-in here needs.
    state: String,
    at: String,
}

/// The single sign-on provider, as Settings → Users → Sign-in shows it:
/// never its client secret.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProviderSettingsView {
    id: Uuid,
    kind: String,
    /// Its name, for its button.
    name: String,
    /// Off keeps the settings and the links, and signs nobody in.
    enabled: bool,
    issuer: String,
    client_id: String,
    /// A client secret is saved: "Kept with the server's keys".
    has_secret: bool,
    /// What sets it outside Settings; none when Settings does. The sign-in
    /// choices, and whether it's on, stay Settings' to change.
    set_by: Option<SetBy>,
    /// This server's saved address: Bosh's own, when the environment sets
    /// the provider, and empty while Bosh has none.
    address: String,
    /// The redirect address, to copy to the provider; empty as `address`.
    redirect: String,
    new_accounts: NewAccountsView,
    /// People in this group are administrators while it says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    admin_group: Option<String>,
    /// Signing out of Bosh signs out at the provider too.
    sign_out_there: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<ProviderStateView>,
    /// How many accounts are linked through it.
    linked: i64,
    /// The accounts linked through it with no password, by name.
    without_password: Vec<String>,
    /// Those of them it's the only way in for, by name: without it, they
    /// can't sign in. One with a passkey that works, or a Tailscale link
    /// while Tailscale signs people in, isn't among them.
    only_way_in_for: Vec<String>,
}

impl ProviderSettingsView {
    fn new(p: ProviderView, only_way_in_for: Vec<String>) -> Self {
        let setting = |name: &str| p.settings.get(name).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
        Self {
            issuer: setting("issuer"),
            client_id: setting("client_id"),
            id: p.id,
            kind: p.kind,
            name: p.name,
            enabled: p.enabled,
            has_secret: p.has_secret,
            set_by: p.configured.then_some(SetBy::Environment),
            address: p.address,
            redirect: p.redirect,
            new_accounts: NewAccountsView {
                who: p.new_accounts.into(),
                group: p.new_accounts_group,
                starting: StartingView {
                    libraries: p.starting.libraries,
                    age_limit: p.starting.age_limit.map(Into::into),
                    home: p.starting.home,
                },
            },
            admin_group: p.admin_group,
            sign_out_there: p.sign_out_there,
            state: p.state.map(|(state, at)| ProviderStateView { state: state.name().to_owned(), at: rfc3339(at) }),
            linked: p.linked,
            without_password: p.without_password,
            only_way_in_for,
        }
    }
}

/// Who the provider of `kind` is the only way in for, now. Tailscale is
/// asked whether it signs people in only when that makes a difference.
async fn only_way_in_for(state: &AppState, kind: &str) -> Result<OnlyWayInFor, accounts::AccountsError> {
    let with = state.accounts.only_way_in_for(kind, true).await?;
    let without = state.accounts.only_way_in_for(kind, false).await?;
    Ok(if with == without || crate::tailscale::signs_people_in(state).await? { with } else { without })
}

/// The provider as a change or a check left it.
async fn shown(state: &AppState, provider: Result<ProviderView, accounts::AccountsError>) -> Response {
    let shown = async {
        let provider = provider?;
        let only = only_way_in_for(state, &provider.kind).await?;
        Ok(ProviderSettingsView::new(provider, only.used))
    };
    match shown.await {
        Ok(shown) => Json(shown).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct MaybeProvider {
    /// None until the owner sets one up.
    provider: Option<ProviderSettingsView>,
    /// The accounts that can't sign in, as the provider they're linked
    /// through isn't used now (the environment set, or sets, another), by
    /// name: they have no other way in, as in `only_way_in_for`. Their
    /// links are kept.
    stranded: Vec<String>,
}

/// The provider of `kind` (`oidc`), for administrators; only the owner
/// changes it.
#[utoipa::path(
    get,
    path = "/sign-in/providers/{kind}",
    operation_id = "get_sign_in_provider",
    tag = "users",
    params(("kind" = String, Path, description = "`oidc`")),
    responses(
        (status = 200, description = "The provider, if one is set up", body = MaybeProvider),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "Not a kind set up here", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(kind): Path<String>,
) -> Response {
    let viewer = with_session!(state, headers);
    let provider = match state.accounts.sign_in_provider(&viewer, &kind).await {
        Ok(provider) => provider,
        Err(err) => return error(err),
    };
    take!(only_oidc(&kind));
    match only_way_in_for(&state, &kind).await {
        Ok(only) => {
            let provider = provider.map(|p| ProviderSettingsView::new(p, only.used));
            Json(MaybeProvider { provider, stranded: only.unused }).into_response()
        }
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderSave {
    /// The provider's name, for its button.
    name: String,
    /// This server's address, which the redirect address is made from.
    address: String,
    issuer: String,
    client_id: String,
    /// A new client secret; left out (or empty) keeps the saved one.
    client_secret: Option<String>,
    /// Agree that a new issuer unlinks every account linked to the old one
    /// (`issuer_change` until it's sent).
    #[serde(default)]
    unlink: bool,
}

/// Check and save: sets the provider up, or changes its settings, saving
/// only when its issuer answers as itself; then it's on. A new issuer
/// unlinks every account linked to the old one: refused with
/// `issuer_change` (`details.linked`, and `details.only_way_in_for`, by name
/// who can't sign in without the old one) until `unlink` agrees. The owner's alone.
#[utoipa::path(
    put,
    path = "/sign-in/providers/{kind}",
    operation_id = "save_sign_in_provider",
    tag = "users",
    params(("kind" = String, Path, description = "`oidc`")),
    request_body = ProviderSave,
    responses(
        (status = 200, description = "Saved, and on", body = ProviderSettingsView),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "Not a kind set up here", body = ApiError),
        (status = 409, description = "`issuer_change`, or the server's environment sets it (`set_by_environment`)", body = ApiError),
        (status = 422, description = "A field can't be used, or the issuer doesn't answer as itself (`details.reason`: `unreachable`, `wrong_issuer`, `not_secure`)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn save_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    Json(request): Json<ProviderSave>,
) -> Response {
    let viewer = with_session!(state, headers);
    if let Err(err) = state.accounts.owner_held(&viewer) {
        return error(err);
    }
    take!(only_oidc(&kind));
    let form = ProviderForm {
        kind,
        name: request.name,
        address: request.address,
        settings: serde_json::json!({ "issuer": request.issuer, "client_id": request.client_id }),
        secret: request.client_secret.map(Zeroizing::new),
        unlink: request.unlink,
    };
    match state.accounts.save_sign_in_provider(&viewer, form).await {
        Err(accounts::AccountsError::Conflict(Clash::IssuerChange)) => {
            let linked = match state.accounts.sign_in_provider(&viewer, OIDC).await {
                Ok(now) => now.map(|p| p.linked).unwrap_or_default(),
                Err(err) => return error(err),
            };
            // As turning it off and removing it name them.
            let only = match only_way_in_for(&state, OIDC).await {
                Ok(only) => only.used,
                Err(err) => return error(err),
            };
            ApiError::new(ErrorCode::Conflict, Text::new("signIn.issuerChange").with("linked", linked))
                .with_details(serde_json::json!({
                    "reason": "issuer_change", "linked": linked, "only_way_in_for": only
                }))
                .into_response()
        }
        saved => shown(&state, saved).await,
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewAccountsRequest {
    who: NewAccountsName,
    /// The group, for `group`; kept when another choice is made.
    group: Option<String>,
    #[serde(default)]
    starting: StartingView,
    /// The owner confirms the provider's own rules limit who reaches Bosh:
    /// needed to turn on accounts for anyone (`anyone_unconfirmed`).
    #[serde(default)]
    confirm_anyone: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProviderPatch {
    /// On or off. Off keeps the settings and the links.
    enabled: Option<bool>,
    new_accounts: Option<NewAccountsRequest>,
    /// The administrators' group; empty for none.
    admin_group: Option<String>,
    /// Signing out of Bosh signs out at the provider too.
    sign_out_there: Option<bool>,
}

/// Changes the provider's sign-in choices, each on its own: on or off,
/// automatic accounts, the administrators' group, signing out there too.
/// The owner's alone.
#[utoipa::path(
    patch,
    path = "/sign-in/providers/{kind}",
    operation_id = "change_sign_in_provider",
    tag = "users",
    params(("kind" = String, Path, description = "`oidc`")),
    request_body = ProviderPatch,
    responses(
        (status = 200, description = "Changed", body = ProviderSettingsView),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "None is set up, or not a kind set up here", body = ApiError),
        (status = 409, description = "`anyone_unconfirmed`", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    Json(request): Json<ProviderPatch>,
) -> Response {
    let viewer = with_session!(state, headers);
    let id = take!(provider_id(&state, &viewer, &kind).await);
    let change = ProviderChange {
        enabled: request.enabled,
        new_accounts: request.new_accounts.map(|n| NewAccountsChange {
            who: n.who.into(),
            group: n.group,
            starting: StartingLimits {
                libraries: n.starting.libraries,
                age_limit: n.starting.age_limit.map(Into::into),
                home: n.starting.home,
            },
            anyone_confirmed: n.confirm_anyone,
        }),
        admin_group: request.admin_group.map(|g| Some(g).filter(|g| !g.trim().is_empty())),
        sign_out_there: request.sign_out_there,
    };
    shown(&state, state.accounts.change_sign_in_provider(&viewer, id, change).await).await
}

/// Checks the provider again as it's set, whatever sets it: its issuer
/// answers as itself. The owner's alone.
#[utoipa::path(
    post,
    path = "/sign-in/providers/{kind}/check",
    operation_id = "check_sign_in_provider",
    tag = "users",
    params(("kind" = String, Path, description = "`oidc`")),
    responses(
        (status = 200, description = "It answers", body = ProviderSettingsView),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "None is set up, or not a kind set up here", body = ApiError),
        (status = 422, description = "The issuer doesn't answer as itself (`details.reason`: `unreachable`, `wrong_issuer`, `not_secure`)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn check_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(kind): Path<String>,
) -> Response {
    let viewer = with_session!(state, headers);
    let id = take!(provider_id(&state, &viewer, &kind).await);
    shown(&state, state.accounts.check_sign_in_provider(&viewer, id).await).await
}

/// Removes the provider: it unlinks everyone linked through it. The
/// owner's alone.
#[utoipa::path(
    delete,
    path = "/sign-in/providers/{kind}",
    operation_id = "remove_sign_in_provider",
    tag = "users",
    params(("kind" = String, Path, description = "`oidc`")),
    responses(
        (status = 204, description = "Removed"),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "None is set up, or not a kind set up here", body = ApiError),
        (status = 409, description = "The server's environment sets it (`set_by_environment`)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(kind): Path<String>,
) -> Response {
    let viewer = with_session!(state, headers);
    let id = take!(provider_id(&state, &viewer, &kind).await);
    match state.accounts.remove_sign_in_provider(&viewer, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_compared_with_the_saved_address() {
        let direct = proxies::Client::default();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("bosh.example"));
        assert!(at_saved_address(&headers, &direct, "https://bosh.example"));
        headers.insert(header::HOST, HeaderValue::from_static("BOSH.example:443"));
        assert!(at_saved_address(&headers, &direct, "https://bosh.example"));
        headers.insert(header::HOST, HeaderValue::from_static("192.168.1.5:2674"));
        assert!(!at_saved_address(&headers, &direct, "https://bosh.example"));
        assert!(at_saved_address(&headers, &direct, "http://192.168.1.5:2674"));
        // Behind a named proxy that rewrites `Host`: the host it forwards.
        let proxied = proxies::Client { host: Some("bosh.example".to_owned()), ..proxies::Client::default() };
        assert!(at_saved_address(&headers, &proxied, "https://bosh.example"));
    }

    #[test]
    fn a_start_comes_from_a_page_at_the_saved_address() {
        let mut headers = HeaderMap::new();
        assert!(!from_saved_address(&headers, "https://bosh.example"), "no Origin");
        headers.insert(header::ORIGIN, HeaderValue::from_static("https://bosh.example"));
        assert!(from_saved_address(&headers, "https://bosh.example/bosh"));
        headers.insert(header::ORIGIN, HeaderValue::from_static("http://bosh.example"));
        assert!(!from_saved_address(&headers, "https://bosh.example"));
    }

    #[test]
    fn only_a_page_followed_starts_a_sign_in() {
        let with = |pairs: &[(&'static str, &'static str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, HeaderValue::from_static(value));
            }
            followed_as_a_page(&headers)
        };
        assert!(with(&[]), "a browser that sends none");
        assert!(with(&[
            ("sec-fetch-dest", "document"),
            ("sec-fetch-mode", "navigate"),
            ("sec-fetch-site", "cross-site")
        ]));
        assert!(!with(&[("sec-fetch-dest", "image"), ("sec-fetch-mode", "no-cors")]));
        assert!(!with(&[("sec-fetch-dest", "iframe"), ("sec-fetch-mode", "navigate")]));
        assert!(!with(&[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "cors"), ("sec-fetch-site", "cross-site")]));
        // The service worker's fetch again of a navigation.
        assert!(with(&[
            ("sec-fetch-dest", "empty"),
            ("sec-fetch-mode", "same-origin"),
            ("sec-fetch-site", "same-origin")
        ]));
    }

    #[test]
    fn the_flow_cookie_is_host_only_and_secure_on_https() {
        let cookie = flow_cookie(&"a".repeat(64), true);
        let cookie = cookie.to_str().unwrap();
        assert!(cookie.starts_with("__Host-bosh_sso=") && cookie.contains("; Path=/;") && cookie.ends_with("; Secure"));
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_str(&format!("bosh_sso={}", "b".repeat(64))).unwrap());
        let binding = flow_binding(&headers);
        assert_eq!((binding.secure, binding.plain), (None, Some("b".repeat(64).as_str())));
        headers.insert(header::COOKIE, HeaderValue::from_static("bosh_sso=short"));
        assert_eq!(flow_binding(&headers).plain, None);
    }

    #[test]
    fn an_outcome_joins_the_return_addresss_query() {
        assert_eq!(with_outcome("/account/sign-in", "linked"), "/account/sign-in?sso=linked");
        assert_eq!(with_outcome("/invite/X?a=1", "join"), "/invite/X?a=1&sso=join");
    }
}
