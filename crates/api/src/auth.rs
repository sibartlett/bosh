//! Signing in ([api.md](../../../specs/api.md#signing-in)): the first
//! account, with the setup code; the web client's sign-in with a name and
//! password, its session cookie and signing out; and who is signed in.

use std::cell::Cell;
use std::net::IpAddr;
use std::time::Duration;

use accounts::{
    Accounts, AccountsError, Clash, Device, Forbid, Gone, HashError, Me, Refused, Role, SessionViewer, SignedIn,
    WeakPassword, passkeys::PasskeyRefused, passwords,
};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use i18n::Text;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::play::LastPosition;
use crate::{AppState, Auth, Viewer};

/// The web client's session cookie, over plain HTTP; over HTTPS it's
/// [`SESSION`]'s `__Host-` one.
pub const SESSION_COOKIE: &str = "bosh_session";
/// The web client's session cookie by either name.
pub(crate) const SESSION: CookieName = CookieName { plain: SESSION_COOKIE, secure: "__Host-bosh_session" };
// Kept on sign-out. Only used to recognize a returning browser.
const BROWSER: CookieName = CookieName { plain: "bosh_browser", secure: "__Host-bosh_browser" };
/// The cookie lasts as long as a session can; the server ends it sooner
/// when it's idle.
pub(crate) const COOKIE_MAX_AGE: Duration = accounts::SESSION_AT_MOST;
/// The browser's marker outlasts the session, or the first sign-in after
/// a year-long one would look new. Browsers keep no cookie past 400 days.
const BROWSER_MAX_AGE: Duration = Duration::from_secs(400 * 24 * 60 * 60);

tokio::task_local! {
    /// The session a request's cookie opened, found once as the request
    /// came in ([`crate::layers`]'s password check) and taken from here by
    /// the rest of the request, so it's read once.
    static FOUND: Found;

    /// The profile a request names as the one it's for, if it names one.
    static ASKED_AS: AskedAs;
}

/// The profile a request says it's for, and whether its session was found
/// on another.
struct AskedAs {
    profile: Uuid,
    switched: Cell<bool>,
}

/// Runs `request`, which says it's for `profile`
/// (api.md#the-profile-a-request-is-for): each time its session is read,
/// it opens nothing unless it's on that profile ([`find`]). Found on
/// another, a refusal is `profile_switched`, whatever the handler made of
/// having no session. What was done as that profile, the session switched
/// just after, is answered as it is.
pub(crate) async fn asked_as<F: Future<Output = Response>>(profile: Uuid, request: F) -> Response {
    let asked = AskedAs { profile, switched: Cell::new(false) };
    ASKED_AS
        .scope(asked, async {
            let response = request.await;
            if switched_since() && !response.status().is_success() {
                ApiError::profile_switched().into_response()
            } else {
                response
            }
        })
        .await
}

/// `request`, still for the profile the request it's of names, for a task
/// of its own, which starts without it.
pub(crate) fn still_as_asked<F: Future<Output = Response>>(request: F) -> impl Future<Output = Response> {
    let profile = ASKED_AS.try_with(|asked| asked.profile).ok();
    async move {
        match profile {
            Some(profile) => asked_as(profile, request).await,
            None => request.await,
        }
    }
}

/// Whether the request names a profile it's for.
pub(crate) fn names_a_profile() -> bool {
    ASKED_AS.try_with(|_| ()).is_ok()
}

/// Whether the request's session was found on another profile than the one
/// it names.
pub(crate) fn switched_since() -> bool {
    ASKED_AS.try_with(|asked| asked.switched.get()).unwrap_or(false)
}

/// Whether `profile`, its session's, is the one the request names, or it names none.
fn as_asked(profile: Uuid) -> bool {
    ASKED_AS
        .try_with(|asked| {
            let same = asked.profile == profile;
            if !same {
                asked.switched.set(true);
            }
            same
        })
        .unwrap_or(true)
}

/// A session found for a request: the token, and what it opened.
struct Found {
    token: String,
    viewer: Option<SessionViewer>,
}

/// Runs `request` with `viewer` taken as the session `token` opens, for
/// its handler not to read it again. Long-lived connections' checks never
/// take it: they read it afresh.
pub(crate) async fn with_found<F: std::future::Future>(
    token: &str,
    viewer: Option<SessionViewer>,
    request: F,
) -> F::Output {
    FOUND.scope(Found { token: token.to_owned(), viewer }, request).await
}

/// The session `token` opens, as [`Accounts::session`], from what the
/// request found as it came in when it can; none when it's on another
/// profile than the one the request names. Compared here, on the very
/// session the handler goes by, so a switch can't come between the two.
pub(crate) async fn find(accounts: &Accounts, token: &str) -> Result<Option<SessionViewer>, AccountsError> {
    let found = match FOUND.try_with(|found| (found.token == token).then_some(found.viewer)) {
        Ok(Some(found)) => found,
        _ => accounts.session(token).await?,
    };
    Ok(found.filter(|viewer| as_asked(viewer.profile)))
}

/// Counts what the request is sent for the profile its session opened, in
/// the browser its user agent names (Activity's network).
fn count_for(viewer: &SessionViewer, headers: &HeaderMap) {
    playback::traffic::name(viewer.profile, || {
        let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
        Some(playback::traffic::Device::browser(agent))
    });
}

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
    SESSION.read(headers)
}

/// The value of the request's cookie named the first of `names` it
/// carries, in one pass over its cookies.
pub(crate) fn cookie<'h>(headers: &'h HeaderMap, names: &[&str]) -> Option<&'h str> {
    let mut best: Option<(usize, &str)> = None;
    let pairs = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='));
    for (name, value) in pairs {
        if let Some(rank) = names.iter().position(|wanted| *wanted == name)
            && best.is_none_or(|(had, _)| rank < had)
        {
            best = Some((rank, value));
            if rank == 0 {
                break;
            }
        }
    }
    best.map(|(_, value)| value)
}

/// A cookie's two names. Over HTTPS it's the `__Host-` one, which a
/// browser takes only from a secure page, for the whole site and no
/// other name under its domain: nothing else there can set or shadow it.
/// Over plain HTTP, which a server on the local network often is, it's
/// the plain one, as a browser refuses a `__Host-` cookie that isn't
/// `Secure`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CookieName {
    pub(crate) plain: &'static str,
    pub(crate) secure: &'static str,
}

impl CookieName {
    /// Its value: the `__Host-` one first, else the plain one (as a page on
    /// HTTPS was given before the prefix, so its sessions stay).
    pub(crate) fn read<'h>(&self, headers: &'h HeaderMap) -> Option<&'h str> {
        cookie(headers, &[self.secure, self.plain])
    }

    /// The cookies that set it to `value` for `max_age` (empty and 0 to
    /// clear it), for a page on HTTPS when `https`: then the `__Host-` one,
    /// with the plain one cleared, so an old one doesn't linger beside it.
    pub(crate) fn set(&self, value: &str, max_age: u64, https: bool) -> Vec<HeaderValue> {
        if https {
            vec![set_cookie(self.secure, value, max_age, true), set_cookie(self.plain, "", 0, true)]
        } else {
            vec![set_cookie(self.plain, value, max_age, false)]
        }
    }

    /// The request's own values that [`Self::set`] writes over or clears,
    /// for a page on HTTPS when `https`.
    fn written_over<'h>(&self, headers: &'h HeaderMap, https: bool) -> impl Iterator<Item = &'h str> {
        let secure = if https { cookie(headers, &[self.secure]) } else { None };
        secure.into_iter().chain(cookie(headers, &[self.plain]))
    }
}

impl Auth for SessionAuth {
    fn viewer<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(async move { Some(self.signed_in(headers).await?.0) })
    }

    fn signed_in<'a>(&'a self, headers: &'a HeaderMap) -> crate::SignedInAs<'a> {
        Box::pin(async move {
            let token = session_token(headers)?;
            match find(&self.0, token).await {
                Ok(Some(s)) => {
                    count_for(&s, headers);
                    let viewer = Viewer { account: s.account, profile: s.profile, admin: s.role.is_admin() };
                    Some((viewer, Some(s.session)))
                }
                Ok(None) => None,
                Err(err) => {
                    tracing::error!("can't read a session: {err}");
                    None
                }
            }
        })
    }

    fn confirmed<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            let Some(token) = session_token(headers) else { return false };
            let confirmed = match find(&self.0, token).await {
                Ok(Some(viewer)) => self.0.administration(&viewer).await,
                Ok(None) => return false,
                Err(err) => Err(err),
            };
            match confirmed {
                Ok(()) => true,
                Err(AccountsError::Forbidden(_) | AccountsError::ConfirmationRequired) => false,
                Err(err) => {
                    tracing::error!("can't read a session's confirmation: {err}");
                    false
                }
            }
        })
    }

    fn confirmation_held<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, ()>> + Send + 'a>> {
        Box::pin(async move {
            let Some(token) = session_token(headers) else { return Ok(false) };
            match find(&self.0, token).await {
                Ok(Some(viewer)) => Ok(self.0.administration_held(&viewer).is_ok()),
                Ok(None) => Ok(false),
                Err(err) => {
                    tracing::error!("can't read a session's confirmation: {err}");
                    Err(())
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

/// How long a long-lived connection (the events stream, the remote
/// socket) goes on while its sign-in can't be checked (the database not
/// answering) before it ends as signed out: a short hitch keeps it open,
/// but a sign-in ended meanwhile isn't honoured forever
/// (accounts.md#sessions).
pub const UNCHECKED_AT_MOST: Duration = Duration::from_secs(5 * 60);

/// Since when a long-lived connection's sign-in couldn't be checked.
#[derive(Debug, Default)]
pub(crate) struct Unchecked(Option<Duration>);

impl Unchecked {
    /// The sign-in was checked: whatever it said, it was told.
    pub(crate) fn checked(&mut self) {
        self.0 = None;
    }

    /// The sign-in couldn't be checked at `now` (the clock's elapsed
    /// time): whether it's gone unchecked [`UNCHECKED_AT_MOST`] or more,
    /// so the connection ends.
    pub(crate) fn failed(&mut self, now: Duration) -> bool {
        let since = *self.0.get_or_insert(now);
        now.saturating_sub(since) >= UNCHECKED_AT_MOST
    }
}

/// The address a request came from, when it's known: the peer's, or
/// behind a proxy the owner named, the client's own it forwarded
/// ([`proxies::Client`], [remote.md](../../../specs/remote.md#setting-it-up)).
/// Beside it, whether it's a client's own on the internet
/// ([`proxies::Client::address_outside`]).
#[derive(Clone, Copy)]
pub(crate) struct PeerAddress {
    pub(crate) ip: Option<IpAddr>,
    outside: bool,
    pub(crate) path_home: Option<bool>,
}

impl<S: Send + Sync> FromRequestParts<S> for PeerAddress {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let client = proxies::Client::of_request(&parts.extensions);
        Ok(Self { ip: client.address, outside: client.address_outside, path_home: client.path_home })
    }
}

pub(crate) fn device(headers: &HeaderMap, address: PeerAddress) -> Device {
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let user_agent = accounts::UserAgent::new(agent, BROWSER.read(headers));
    Device { user_agent, address: address.ip, address_outside: address.outside, path_home: address.path_home }
}

/// The cookies that hold `token`: `__Host-` and `Secure` when the page is
/// on HTTPS ([`CookieName`]).
pub(crate) fn session_cookie(headers: &HeaderMap, token: &str, max_age: u64) -> Vec<HeaderValue> {
    SESSION.set(token, max_age, page_is_https(headers))
}

/// Whether the page that sent the request is on HTTPS, by its `Origin` or
/// `Referer`.
pub(crate) fn page_is_https(headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .or_else(|| headers.get(header::REFERER))
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("https://"))
}

/// Whether the request itself was asked for on HTTPS: by a page on HTTPS that
/// the browser says is at the same address. Browsers say so only over HTTPS,
/// and no page can. A page on HTTPS elsewhere may send a device here over
/// HTTP, at a name of its own too, so the names alone don't tell.
pub(crate) fn asked_over_https(headers: &HeaderMap) -> bool {
    page_is_https(headers) && headers.get("sec-fetch-site").is_some_and(|site| site == "same-origin")
}

/// How long the answer to a browser signed in anew, or signed out, waits for
/// the sessions it held to end. They end all the same, a little after, when
/// the database is busy.
const ENDED_WAIT: Duration = Duration::from_secs(2);

/// How long after a new sign-in ended the session before what that one keeps
/// open is told: the answer has brought the browser its new cookie by then, so
/// its other tabs, their connections closed, ask who's signed in with that.
const REPLACED_TOLD_AFTER: Duration = Duration::from_secs(1);

/// `response`, a finished sign-in's answer, with the cookies that sign the
/// browser `headers` came from in with `token`, for a page on HTTPS when
/// `https`: every way of signing a browser in ends here. The session those
/// cookies take the place of ends first ([`end_replaced`]).
pub(crate) async fn sign_browser_in(
    state: &AppState,
    headers: &HeaderMap,
    token: &accounts::SessionToken,
    https: bool,
    response: Response,
) -> Response {
    end_replaced(state, headers, token, https).await;
    let mut cookies = SESSION.set(token.expose(), COOKIE_MAX_AGE.as_secs(), https);
    cookies.extend(BROWSER.set(token.browser_marker(), BROWSER_MAX_AGE.as_secs(), https));
    with_cookies(response, cookies)
}

/// Ends the session `token`'s replaces in this browser, as signing out does
/// (accounts.md#sessions). The sign-in stands whatever happens here.
async fn end_replaced(state: &AppState, headers: &HeaderMap, token: &accounts::SessionToken, https: bool) {
    if session_token(headers).is_none() {
        return;
    }
    let replaced = SESSION.written_over(headers, https).map(str::to_owned).collect();
    end_held(state, replaced, Some(token.expose().to_owned()), REPLACED_TOLD_AFTER).await;
}

/// Ends the sessions the tokens in `held` open, which a browser held in its
/// cookies: signed in anew with `now`, or signed out. What they keep open is
/// told `told_after` later. Done within [`ENDED_WAIT`], whatever comes of it.
async fn end_held(state: &AppState, held: Vec<String>, now: Option<String>, told_after: Duration) {
    let accounts = state.accounts.clone();
    let ending = tokio::spawn(async move {
        if !accounts.end_sessions(&held, now.as_deref()).await {
            return;
        }
        if told_after.is_zero() {
            return accounts.sign_ins_may_have_ended();
        }
        tokio::spawn(async move {
            tokio::time::sleep(told_after).await;
            accounts.sign_ins_may_have_ended();
        });
    });
    if tokio::time::timeout(ENDED_WAIT, ending).await.is_err() {
        tracing::info!("the sessions a browser held are still to end: the database is busy");
    }
}

/// Appends each of `cookies` to `response`.
pub(crate) fn with_cookies(mut response: Response, cookies: Vec<HeaderValue>) -> Response {
    for cookie in cookies {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

/// A cookie the page's scripts can't read, for the whole site, that goes
/// with top-level navigations from elsewhere (`SameSite=Lax`), `Secure`
/// when `https`.
pub(crate) fn set_cookie(name: &str, value: &str, max_age: u64, https: bool) -> HeaderValue {
    let secure = if https { "; Secure" } else { "" };
    let cookie = format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}");
    // Hex and fixed words only: always a valid header value.
    HeaderValue::from_str(&cookie).unwrap_or(HeaderValue::from_static(""))
}

/// A profile's role.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RoleName {
    Owner,
    Administrator,
    Member,
}

impl From<RoleName> for Role {
    fn from(role: RoleName) -> Self {
        match role {
            RoleName::Owner => Self::Owner,
            RoleName::Administrator => Self::Administrator,
            RoleName::Member => Self::Member,
        }
    }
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
    /// An administrator set the password: the person chooses their own
    /// (`POST /account/password`) before anything else.
    password_change_needed: bool,
    /// Two-step sign-in is required and the account has no second step:
    /// it sets one up (`/account/two-step/app`) before anything else, once
    /// any password change is done.
    two_step_setup_needed: bool,
    /// The account has a second step: its two-step sign-in is on, or it
    /// has a passkey that works.
    second_step: bool,
    /// Its two-step sign-in is on: the account's changes ask for the
    /// second step with the password.
    two_step: bool,
    /// It has a passkey that works here, to sign in and confirm with.
    passkeys: bool,
    /// Requiring two-step turned this account's on with its passkeys: its
    /// recovery codes wait to be made and shown once
    /// (`POST /account/two-step/recovery-codes/due`).
    recovery_codes_due: bool,
    /// Ask this administrator, who has no second step, to turn two-step
    /// sign-in on, with Not now: while the server's address puts the
    /// sign-in on the internet (remote.md#being-on-the-internet). Never an
    /// account without a password, which can't set it up.
    two_step_offer: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ProfileInfo {
    id: Uuid,
    name: String,
    role: RoleName,
    /// The account's main profile: it looks after the account and its
    /// other profiles.
    main: bool,
    /// Its picture's address; none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
    /// Its theme, font set and text size, for the client to draw in before
    /// anything else (accounts.md#appearance).
    appearance: crate::household::AppearanceView,
    /// How it plays: its autoplay (playback.md#the-queue).
    playing: crate::household::PlayingView,
    /// Its own language, a BCP 47 tag; null for the server's
    /// (`server.language`). With `interface_language`, it chooses the
    /// language the client is shown in (web.md#languages). Both are left
    /// out while they can't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    language: Option<Option<String>>,
    /// The language for Bosh's own words when Bosh has no translation for
    /// its own; null for the browser's.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    interface_language: Option<Option<String>>,
    /// A fingerprint of what its limits let it see (its libraries, ages
    /// and labels, within its main profile's): it changes whenever they
    /// do, so a client keeps what it showed only for the limits it showed
    /// it under (web.md#kept-screens). Left out while the limits can't be
    /// read.
    #[serde(skip_serializing_if = "Option::is_none")]
    limits: Option<String>,
    /// Whether it may keep converted downloads: its limits allow downloads
    /// and conversion both, and the server makes them
    /// (playback.md#converted-downloads). The web client shows Download
    /// and the Downloads page only then; false while the limits can't be
    /// read.
    downloads: bool,
}

/// The server, as someone signed in to it sees it.
#[derive(Serialize, ToSchema)]
pub(crate) struct MeServer {
    /// The owner's name (their main profile's), for the words that name
    /// who runs the server ("Ask Sam to add one"). Left out while it can't
    /// be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    /// The server's ISO 3166 country (Settings → Server's), where age
    /// ratings' countries start. Left out while it can't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    country: Option<String>,
    /// Whether this request came from the home network, as playing tells
    /// home from away (playback.md#automatic): away from home, the web
    /// client plays a download kept on the device (web.md#offline-downloads).
    home: bool,
    /// The server's BCP 47 language (Settings → Server's): a profile's own
    /// where it chose none. Left out while it can't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    /// Bosh's address, once it's set: `https://bosh.example.com`
    /// (remote.md#one-address).
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    /// The address on this network, when it can be told:
    /// `http://192.168.1.10:2674`.
    #[serde(skip_serializing_if = "Option::is_none")]
    local: Option<String>,
}

/// Who is signed in: the account, and the profile watching.
#[derive(Serialize, ToSchema)]
pub(crate) struct MeInfo {
    account: AccountInfo,
    profile: ProfileInfo,
    server: MeServer,
}

/// How long who is signed in waits for the server's facts it carries
/// (the owner's name, the country): a sign-in that's done answers as done,
/// without them if need be.
const SERVER_FACTS_WAIT: Duration = Duration::from_secs(2);

/// Who is signed in, as an answer says it, with the server as they see
/// it from `address`, the request's.
pub(crate) async fn me_info(state: &AppState, me: Me, address: PeerAddress) -> MeInfo {
    // Left out when they can't be read in time: who is signed in still
    // answers, and a sign-in, switch or invitation already done says so.
    let owner = async {
        match tokio::time::timeout(SERVER_FACTS_WAIT, state.accounts.owner_name()).await {
            Ok(Ok(owner)) => owner,
            Ok(Err(err)) => {
                tracing::error!("the owner's name can't be read: {err}");
                None
            }
            Err(_) => {
                tracing::warn!("the owner's name took too long to read");
                None
            }
        }
    };
    // The server's country and language.
    let place = async {
        match tokio::time::timeout(SERVER_FACTS_WAIT, state.catalog.defaults()).await {
            Ok(Ok(defaults)) => Some(defaults),
            Ok(Err(err)) => {
                tracing::error!("the server's country and language can't be read: {err}");
                None
            }
            Err(_) => {
                tracing::warn!("the server's country and language took too long to read");
                None
            }
        }
    };
    // Its own settings for playing: the defaults while they can't be read.
    let playing = async {
        state.accounts.playing(me.profile).await.unwrap_or_else(|err| {
            tracing::error!("a profile's settings for playing can't be read: {err}");
            accounts::household::Playing::default()
        })
    };
    // What its limits let it see, fingerprinted: left out if they can't be read.
    // Waited on no longer than the server's facts, like them.
    // And whether they allow converted downloads, which the server makes.
    let made = state.downloads.get().is_some();
    let limits = async {
        match tokio::time::timeout(SERVER_FACTS_WAIT, state.seer.effective(me.profile, me.role.is_admin())).await {
            Ok(Ok(effective)) => (
                Some(crate::profile_limits::fingerprint(&effective.access)),
                made && crate::downloads::makes(state, me.account, &effective).await.unwrap_or(false),
            ),
            Ok(Err(err)) => {
                tracing::error!("a profile's limits can't be read: {err}");
                (None, false)
            }
            Err(_) => {
                tracing::warn!("a profile's limits took too long to read");
                (None, false)
            }
        }
    };
    // Its languages: left out while they can't be read.
    let languages = async {
        state.accounts.languages(me.profile).await.unwrap_or_else(|err| {
            tracing::error!("a profile's languages can't be read: {err}");
            None
        })
    };
    let (owner, place, playing, (limits, downloads), languages) =
        tokio::join!(owner, place, playing, limits, languages);
    let (country, language) = place.map_or((None, None), |p| (Some(p.country), Some(p.language)));
    MeInfo {
        account: AccountInfo {
            id: me.account,
            name: me.account_name,
            password_change_needed: me.password_change_needed,
            two_step_setup_needed: me.two_step_setup_needed,
            second_step: me.second_step,
            two_step: me.two_step,
            passkeys: me.passkeys,
            recovery_codes_due: me.recovery_codes_due,
            two_step_offer: crate::two_step::away_address_set(state)
                && me.role.is_admin()
                && me.password
                && !me.second_step,
        },
        profile: ProfileInfo {
            id: me.profile,
            name: me.profile_name,
            role: me.role.into(),
            main: me.main,
            picture: crate::household::picture_address(me.profile, me.picture),
            appearance: me.appearance.into(),
            playing: playing.into(),
            language: languages.as_ref().map(|l| l.own.clone()),
            interface_language: languages.map(|l| l.interface),
            limits,
            downloads,
        },
        server: MeServer {
            owner,
            country,
            // No address known (no connection's peer): at home, as traffic counts it.
            home: places::network::counts_home(address.path_home, address.ip, &crate::places::home(state))
                .unwrap_or(true),
            language,
            address: crate::address::address_url(state),
            local: crate::address::local_address(state),
        },
    }
}

/// The answer for an accounts error.
pub(crate) fn error(err: AccountsError) -> Response {
    let retry = |error: ApiError, after: Duration| {
        let mut response = error.into_response();
        let secs = accounts::whole_seconds(after).to_string();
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
        AccountsError::CodeNotWaiting => ApiError::new(ErrorCode::NotFound, "quickConnect.notWaiting")
            .with_details(serde_json::json!({ "reason": "code_not_waiting" }))
            .into_response(),
        AccountsError::QuickConnectLocked { retry_after } => retry(
            ApiError::new(ErrorCode::TooManyRequests, "quickConnect.locked")
                .with_details(serde_json::json!({ "reason": "quick_connect_locked" })),
            retry_after,
        ),
        AccountsError::Hash(HashError::Busy) => {
            retry(ApiError::new(ErrorCode::Unavailable, "auth.busy"), Duration::from_secs(5))
        }
        AccountsError::NotFound => ApiError::new(ErrorCode::NotFound, "household.notFound").into_response(),
        AccountsError::Forbidden(why) => ApiError::new(ErrorCode::Forbidden, forbidden(why))
            .with_details(serde_json::json!({ "reason": forbid_reason(why) }))
            .into_response(),
        AccountsError::ConfirmationRequired => {
            ApiError::new(ErrorCode::ConfirmationRequired, "auth.confirmationRequired").into_response()
        }
        AccountsError::WrongPassword => ApiError::new(ErrorCode::WrongPassword, "auth.wrongPassword").into_response(),
        AccountsError::PinNeeded => ApiError::new(ErrorCode::PinNeeded, "auth.pinNeeded").into_response(),
        AccountsError::WrongPin => ApiError::new(ErrorCode::WrongPin, "auth.wrongPin").into_response(),
        AccountsError::PinLocked => ApiError::new(ErrorCode::PinLocked, "auth.pinLocked").into_response(),
        AccountsError::Conflict(clash) => {
            let (reason, words) = match clash {
                Clash::TooManyProfiles => (
                    "too_many_profiles",
                    Text::new("household.tooManyProfiles").with("most", accounts::PROFILES_AT_MOST),
                ),
                Clash::InvitationGone(gone) => {
                    let (how, words) = match gone {
                        Gone::Used => ("used", "invitations.used"),
                        Gone::Expired => ("expired", "invitations.expired"),
                        Gone::Withdrawn => ("withdrawn", "invitations.withdrawn"),
                    };
                    return ApiError::new(ErrorCode::Conflict, words)
                        .with_details(serde_json::json!({ "reason": "invitation_gone", "gone": how }))
                        .into_response();
                }
                Clash::InvitationUnreadable => ("invitation_unreadable", Text::new("invitations.unreadable")),
                Clash::NotAnAdministrator => ("not_an_administrator", Text::new("household.notAnAdministrator")),
                Clash::Disabled => ("disabled", Text::new("household.disabled")),
                Clash::TooManyAppPasswords => (
                    "too_many_app_passwords",
                    Text::new("apps.tooManyAppPasswords").with("most", accounts::app_passwords::APP_PASSWORDS_AT_MOST),
                ),
                Clash::AlreadyLinked => ("already_linked", Text::new("signIn.alreadyLinked")),
                Clash::NotLinked => ("not_linked", Text::new("signIn.notLinked")),
                Clash::LinkedElsewhere => ("linked_elsewhere", Text::new("signIn.linkedElsewhere")),
                Clash::ProviderOff => ("sso_off", Text::new("signIn.off")),
                // Said with the counts by the route that saves a provider.
                Clash::IssuerChange => ("issuer_change", Text::new("signIn.issuerChange").with("linked", "")),
                Clash::SetByEnvironment => ("set_by_environment", Text::new("signIn.setByEnvironment")),
                Clash::AnyoneUnconfirmed => ("anyone_unconfirmed", Text::new("signIn.anyoneUnconfirmed")),
                Clash::OnlyWayIn => ("only_way_in", Text::new("signIn.onlyWayIn")),
                Clash::OnlyWayInWhileOff => ("only_way_in", Text::new("signIn.onlyWayInWhileOff")),
                Clash::NoPassword => ("no_password", Text::new("signIn.noPassword")),
                Clash::SetupGone => ("setup_gone", Text::new("twoStep.setupGone")),
                Clash::TwoStepOn => ("two_step_on", Text::new("twoStep.alreadyOn")),
                Clash::TwoStepOff => ("two_step_off", Text::new("twoStep.off")),
                Clash::TwoStepRequired => ("two_step_required", Text::new("twoStep.required")),
                Clash::NoPasskeysPlace => ("passkeys_not_set_up", Text::new("passkeys.notSetUp")),
                Clash::NoPasskeys => ("no_passkeys", Text::new("passkeys.none")),
                Clash::TooManyPasskeys => (
                    "too_many_passkeys",
                    Text::new("passkeys.tooMany").with("most", accounts::passkeys::PASSKEYS_AT_MOST),
                ),
                Clash::PasskeyAdded => ("passkey_added", Text::new("passkeys.added")),
                Clash::LastSecondStep => ("last_second_step", Text::new("passkeys.lastSecondStep")),
                Clash::RecoveryCodesNotDue => ("recovery_codes_not_due", Text::new("twoStep.codesNotDue")),
            };
            ApiError::new(ErrorCode::Conflict, words)
                .with_details(serde_json::json!({ "reason": reason }))
                .into_response()
        }
        AccountsError::TwoStepDue(due) => crate::two_step::due_error(&due.asked).into_response(),
        AccountsError::CodeRefused(refused) => crate::two_step::refused(&refused).into_response(),
        AccountsError::CodesLocked { retry_after } => retry(
            ApiError::new(ErrorCode::TooManyRequests, "twoStep.locked").with_details(serde_json::json!({
                "reason": "two_step_locked",
                "retry_after": accounts::whole_seconds(retry_after),
            })),
            retry_after,
        ),
        AccountsError::PasskeyRefused(refused) => {
            let (reason, words) = match refused {
                PasskeyRefused::Gone => ("gone", "passkeys.gone"),
                PasskeyRefused::Unknown => ("unknown", "passkeys.unknown"),
                PasskeyRefused::Failed => ("failed", "passkeys.failed"),
            };
            ApiError::new(ErrorCode::PasskeyRefused, words)
                .with_details(serde_json::json!({ "reason": reason }))
                .into_response()
        }
        AccountsError::SecondStepGone => ApiError::new(ErrorCode::Unauthorized, "twoStep.expired")
            .with_details(serde_json::json!({ "reason": "two_step_expired" }))
            .into_response(),
        AccountsError::NoSecretKey => ApiError::new(ErrorCode::Unavailable, "twoStep.noSecretKey")
            .with_details(serde_json::json!({ "reason": "no_secret_key" }))
            .into_response(),
        AccountsError::PasswordOnly(accounts) => {
            let names: Vec<&str> = accounts.iter().map(|a| a.name.as_str()).collect();
            ApiError::new(ErrorCode::Conflict, Text::new("twoStep.passwordOnly").with("names", names.join(", ")))
                .with_details(serde_json::json!({
                    "reason": "password_only",
                    "accounts": accounts.iter().map(|a| serde_json::json!({ "id": a.id, "name": a.name })).collect::<Vec<_>>(),
                }))
                .into_response()
        }
        AccountsError::Provider(err) => crate::sso::provider_error(&err),
        err @ (AccountsError::Hash(HashError::Failed) | AccountsError::Db(_)) => {
            tracing::error!("the accounts failed: {err}");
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
        Refused::Taken => Text::new("auth.nameTaken"),
        Refused::Pin => Text::new("auth.pinDigits"),
        Refused::Language => Text::new("household.language"),
        Refused::Subtitles => Text::new("household.subtitles"),
        Refused::Appearance => Text::new("household.appearance"),
        Refused::Picture => Text::new("household.picture"),
        Refused::Role => Text::new("household.role"),
        Refused::Expiry => Text::new("invitations.days").with("most", accounts::invitations::DAYS_AT_MOST),
        Refused::Note => Text::new("invitations.note").with("most", accounts::NAME_AT_MOST),
        Refused::Limits => Text::new("invitations.limits"),
        Refused::Age => Text::new("invitations.age").with("most", accounts::AGE_AT_MOST),
        Refused::Rating => Text::new("invitations.rating"),
        // As a profile's limits say these: an invitation's become those.
        Refused::Birthday => Text::new("limits.invalid.birthday"),
        Refused::Label => Text::new("limits.invalid.labels"),
        Refused::TooManyLabels => Text::new("limits.invalid.tooManyLabels"),
        Refused::Group => Text::new("signIn.group").with("most", accounts::sso::GROUP_AT_MOST),
        Refused::Kind => Text::new("signIn.kind"),
        Refused::Address => Text::new("signIn.address"),
        Refused::NewIssuerSecret => Text::new("signIn.newIssuerSecret"),
        Refused::PasswordNeeded => Text::new("twoStep.passwordNeeded"),
        Refused::PasskeysAddress => Text::new("passkeys.address"),
    }
}

/// Why something isn't allowed, for people.
fn forbidden(why: Forbid) -> Text {
    Text::new(match why {
        Forbid::AdminsOnly => "household.adminsOnly",
        Forbid::OwnerOnly => "household.ownerOnly",
        Forbid::MainProfileOnly => "household.mainProfileOnly",
        Forbid::NotYours => "household.notYours",
        Forbid::TheOwner => "household.theOwner",
        Forbid::OwnersRole => "household.ownersRole",
        Forbid::Yourself => "household.yourself",
        Forbid::MainProfile => "household.mainProfile",
        Forbid::AdminUnderMember => "household.adminUnderMember",
        Forbid::PinNotYours => "household.pinNotYours",
        Forbid::PasswordChangeNeeded => "auth.passwordChangeNeeded",
        Forbid::QuickConnectOff => "quickConnect.off",
        Forbid::AppearanceNotYours => "household.appearanceNotYours",
        Forbid::PlayingNotYours => "household.playingNotYours",
        Forbid::ConfirmThroughProvider => "signIn.confirmThroughProvider",
        Forbid::NoSecondStep => "twoStep.yoursFirst",
        Forbid::PasswordSignInOff => "twoStep.passwordSignInOff",
        Forbid::TwoStepSetupNeeded => "twoStep.setupNeeded",
        Forbid::UseQuickConnect => "jellyfin.twoStepUseQuickConnect",
        Forbid::TwoStepRequiredUseQuickConnect => "jellyfin.twoStepRequiredUseQuickConnect",
        Forbid::SecondStepInWebClient => "jellyfin.secondStepInWebClient",
    })
}

/// Why something isn't allowed, for clients to decide by
/// (`details.reason`).
fn forbid_reason(why: Forbid) -> &'static str {
    match why {
        Forbid::AdminsOnly => "admins_only",
        Forbid::OwnerOnly => "owner_only",
        Forbid::MainProfileOnly => "main_profile_only",
        Forbid::NotYours => "not_yours",
        Forbid::TheOwner => "the_owner",
        Forbid::OwnersRole => "owners_role",
        Forbid::Yourself => "yourself",
        Forbid::MainProfile => "main_profile",
        Forbid::AdminUnderMember => "admin_under_member",
        Forbid::PinNotYours => "pin_not_yours",
        Forbid::PasswordChangeNeeded => "password_change_needed",
        Forbid::QuickConnectOff => "quick_connect_off",
        Forbid::AppearanceNotYours => "appearance_not_yours",
        Forbid::PlayingNotYours => "playing_not_yours",
        Forbid::ConfirmThroughProvider => "confirm_through_provider",
        Forbid::NoSecondStep => "no_second_step",
        Forbid::PasswordSignInOff => "password_sign_in_off",
        Forbid::TwoStepSetupNeeded => "two_step_setup_needed",
        Forbid::UseQuickConnect => "use_quick_connect",
        Forbid::TwoStepRequiredUseQuickConnect => "use_quick_connect",
        Forbid::SecondStepInWebClient => "second_step_in_web_client",
    }
}

/// The session the request carries, as the household's rules take who
/// asks: the household's routes are the web client's session's only,
/// never a token's (accounts.md#scopes).
pub(crate) async fn session(state: &AppState, headers: &HeaderMap) -> Result<SessionViewer, Box<Response>> {
    let Some(token) = session_token(headers) else {
        return Err(Box::new(ApiError::unauthorized().into_response()));
    };
    match find(&state.accounts, token).await {
        Ok(Some(viewer)) => {
            count_for(&viewer, headers);
            Ok(viewer)
        }
        Ok(None) => Err(Box::new(ApiError::unauthorized().into_response())),
        Err(err) => Err(Box::new(error(err))),
    }
}

/// A sign-in's answer: who, with the session's cookie.
pub(crate) async fn signed_in(
    state: &AppState,
    headers: &HeaderMap,
    address: PeerAddress,
    signed_in: SignedIn,
) -> Response {
    let answer = Json(me_info(state, signed_in.me, address).await).into_response();
    sign_browser_in(state, headers, &signed_in.token, page_is_https(headers), answer).await
}

/// Whether the server still needs its first account.
#[derive(Serialize, ToSchema)]
pub(crate) struct SetupState {
    pub(crate) needed: bool,
    /// The server started from a backup copied into place, and waits for
    /// its keys' passphrase before anything else (`/auth/setup/keys`).
    pub(crate) keys_needed: bool,
    /// While setup is needed, whether the server runs in a container
    /// (Docker), where its log and so the setup code are found.
    pub(crate) docker: bool,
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
        Ok(needed) => Json(SetupState { needed, keys_needed: false, docker: needed && crate::setup::in_container() })
            .into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct SetupRequest {
    email: Option<String>,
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
    let email = take!(crate::email::optional(request.email.as_deref()));
    let device = device(&headers, address);
    let result = state
        .accounts
        .setup_with_email(
            &request.code,
            &request.name,
            &request.password,
            request.profile_name.as_deref(),
            &device,
            email,
        )
        .await;
    match result {
        Ok(done) => {
            crate::email::start_sending(&state, done.me.account, done.me.account, email);
            signed_in(&state, &headers, address, done).await
        }
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct SignInRequest {
    name: String,
    password: String,
}

/// Signs in with a name and password, as the account's main profile.
/// Where the account's two-step sign-in is on, the sign-in waits for its
/// second step. While password sign-in is off, only the owner's password
/// signs in, from the home network.
#[utoipa::path(
    post,
    path = "/auth/sign-in",
    operation_id = "sign_in",
    tag = "auth",
    request_body = SignInRequest,
    responses(
        (status = 200, description = "Signed in; the session cookie is set", body = MeInfo),
        (status = 401, description = "The name or password is wrong; or `two_step`: it was right, and the sign-in waits for its second step (`POST /auth/two-step`), its cookie set", body = ApiError),
        (status = 403, description = "`password_sign_in_off`: the provider signs in (the owner's password still does from the home network)", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
        (status = 503, description = "Too many sign-ins at once; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in(
    State(state): State<AppState>,
    address: PeerAddress,
    client: proxies::Client,
    headers: HeaderMap,
    Json(request): Json<SignInRequest>,
) -> Response {
    let device = device(&headers, address);
    let home = crate::two_step::at_home(&state, &client);
    match state.accounts.sign_in_from(&request.name, &request.password, &device, home).await {
        Ok(done) => signed_in(&state, &headers, address, done).await,
        Err(AccountsError::TwoStepDue(due)) => crate::two_step::second_step_due(&headers, &due),
        Err(err) => error(err),
    }
}

/// What a sign-out may carry.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignOutRequest {
    /// What the player was playing, and where it stopped: its stop report,
    /// which after signing out would be refused.
    #[serde(default)]
    playback: Option<LastPosition>,
}

/// How long signing out waits to learn where to sign out at the provider.
const SIGN_OUT_THERE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Ends the session in each of the browser's cookies, and clears them.
#[utoipa::path(
    post,
    path = "/auth/sign-out",
    operation_id = "sign_out",
    tag = "auth",
    request_body(content = Option<SignOutRequest>, description = "Optional: what was playing, and where it stopped"),
    responses(
        (status = 200, description = "Signed out; the browser goes on to sign out at the provider that signed it in", body = SignedOut),
        (status = 204, description = "Signed out"),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn sign_out(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    // A body that isn't one never keeps the session from ending.
    let request: SignOutRequest = serde_json::from_slice(&body).unwrap_or_default();
    if let Some(viewer) = state.auth.viewer(&headers).await {
        crate::play::stop_at(&state, viewer.profile, request.playback).await;
    }
    // In each of its cookies, the one the page is taken by first.
    let held: Vec<String> = match session_token(&headers) {
        Some(_) => SESSION.written_over(&headers, true).map(str::to_owned).collect(),
        None => Vec::new(),
    };
    let at_provider = sign_out_there(&state, &held).await;
    end_held(&state, held, None, Duration::ZERO).await;
    let response = match at_provider {
        Some(address) => Json(SignedOut { sign_out_at: address }).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    };
    with_cookies(response, session_cookie(&headers, "", 0))
}

/// Where to sign out at the provider that signed in the first of the sessions
/// `held` opens that has one to go to: asked before they end. Reading the
/// provider's address for it may call the provider: signing out here waits on
/// that a few seconds at most.
async fn sign_out_there(state: &AppState, held: &[String]) -> Option<String> {
    let first = async {
        for token in held {
            match state.accounts.sso_sign_out_address(token).await {
                Ok(None) => {}
                Ok(address) => return address,
                Err(err) => tracing::warn!("can't read where to sign out at the provider: {err}"),
            }
        }
        None
    };
    let asked = tokio::time::timeout(SIGN_OUT_THERE_WAIT, first).await;
    asked.unwrap_or_else(|_| {
        tracing::info!("the provider took too long to say where to sign out there");
        None
    })
}

/// Signed out here, and where to go to sign out at the single sign-on
/// provider that signed this session in, where the owner turned that on.
#[derive(Serialize, ToSchema)]
pub(crate) struct SignedOut {
    /// The provider's end-session address: the web client goes there next.
    sign_out_at: String,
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
pub(crate) async fn me(State(state): State<AppState>, address: PeerAddress, headers: HeaderMap) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    match state.accounts.me(viewer.account, viewer.profile).await {
        Ok(Some(me)) => Json(me_info(&state, me, address).await).into_response(),
        Ok(None) => ApiError::unauthorized().into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmRequest {
    /// The account's password; none with a passkey alone.
    #[serde(default)]
    password: Option<String>,
    /// Its second step, where its two-step sign-in is on: a code from the
    /// authenticator app, or a recovery code.
    #[serde(default)]
    code: Option<String>,
    /// One of the account's passkeys, answering the challenge of
    /// `POST /account/passkeys/challenge`: by itself it confirms, and
    /// after the password it's the second step.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
}

/// Confirms administration in this session with the account's password
/// (and its second step, where its two-step is on), or one of its passkeys
/// by itself, for 4 hours from administration's last use
/// (accounts.md#confirming-for-administration). Wrong passwords count
/// toward the account's sign-in limits.
#[utoipa::path(
    post,
    path = "/auth/confirm",
    operation_id = "confirm",
    tag = "auth",
    request_body = ConfirmRequest,
    responses(
        (status = 204, description = "Confirmed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`password_sign_in_off`: confirm through the provider", body = ApiError),
        (status = 422, description = "`wrong_password`, `wrong_code` (`details.reason` `needed` where the account's two-step is on), or `passkey_refused`", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn confirm(
    State(state): State<AppState>,
    address: PeerAddress,
    client: proxies::Client,
    headers: HeaderMap,
    Json(request): Json<ConfirmRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    let home = crate::two_step::at_home(&state, &client);
    let password = request.password.as_deref().filter(|p| !p.is_empty());
    let confirmed = match (password, &request.passkey) {
        (None, Some(passkey)) => state.accounts.confirm_with_passkey(&viewer, passkey).await,
        (password, _) => {
            let given = crate::two_step::given(request.code.as_deref(), request.passkey.as_ref(), viewer.session);
            state.accounts.confirm(&viewer, password.unwrap_or_default(), given, &device, home).await
        }
    };
    match confirmed {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SwitchRequest {
    /// The profile to switch to: one of the account's.
    profile: Uuid,
    /// Its PIN, where the switch asks for it (`pin_needed`).
    pin: Option<String>,
    /// What the player was playing, and where it stopped: its stop report,
    /// which after switching would be refused. Taken once switched.
    #[serde(default)]
    playback: Option<LastPosition>,
    /// The player's own id for this device: the profile before's channel
    /// on it stops, once switched. A switch refused (a wrong PIN) leaves it
    /// playing.
    #[serde(default)]
    device: Option<Uuid>,
    /// Converted downloads the profile before removed, their Undo still
    /// offered: canceled as `DELETE /conversions/{id}` would for it, once
    /// switched. A switch refused cancels none. At most 500.
    #[serde(default)]
    removed: Vec<Uuid>,
}

/// Switches this session to another profile of the account
/// (accounts.md#switching-profile): with its PIN when it sees or does more
/// than this one, never from the main profile. Administration confirmed in
/// the session ends.
#[utoipa::path(
    post,
    path = "/auth/switch",
    operation_id = "switch_profile",
    tag = "auth",
    request_body = SwitchRequest,
    responses(
        (status = 200, description = "Switched: who is watching now", body = MeInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`pin_needed`, or `pin_locked`", body = ApiError),
        (status = 404, description = "Not a profile of the account", body = ApiError),
        (status = 422, description = "`wrong_pin`", body = ApiError),
        (status = 429, description = "Too many wrong PINs; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn switch(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<SwitchRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.switch_profile(&viewer, request.profile, request.pin.as_deref()).await {
        Ok(me) => {
            let before = Viewer { account: viewer.account, profile: viewer.profile, admin: viewer.role.is_admin() };
            // All of them, even if the browser leaves: it can't ask again as the profile before.
            // Those waiting for a new password or two-step can't cancel any themselves.
            let waits = viewer.password_change_needed || viewer.two_step_setup_needed;
            let removed = if waits { Vec::new() } else { request.removed };
            let canceling = tokio::spawn(crate::downloads::cancel_all(state.clone(), before, removed));
            crate::play::stop_at(&state, viewer.profile, request.playback).await;
            if let (Some(device), Some(tuning)) = (request.device, state.tuning.get()) {
                tuning.leave_device(viewer.profile, device);
            }
            if let Err(err) = canceling.await {
                tracing::warn!("canceling the downloads removed before a switch of profile failed: {err}");
            }
            Json(me_info(&state, me, address).await).into_response()
        }
        Err(err) => error(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_request_is_refused_once_its_session_is_on_another_profile_but_not_what_it_did() {
        let (sam, kid) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let found = |profile, status: StatusCode| async move {
            as_asked(profile);
            status.into_response()
        };
        assert_eq!(asked_as(sam, found(sam, StatusCode::UNAUTHORIZED)).await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(asked_as(sam, found(kid, StatusCode::UNAUTHORIZED)).await.status(), StatusCode::CONFLICT);
        // Done as Sam, and the session read again after, for its use of
        // administration (queue.rs): the change stands, and says so.
        assert_eq!(asked_as(sam, found(kid, StatusCode::OK)).await.status(), StatusCode::OK);
        // In a task of its own too.
        let apart =
            asked_as(
                sam,
                async move { tokio::spawn(still_as_asked(found(kid, StatusCode::FORBIDDEN))).await.unwrap() },
            );
        assert_eq!(apart.await.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn a_request_was_asked_over_https_when_the_browser_says_its_page_is_there() {
        let says = |pairs: &[(&'static str, &'static str)]| {
            let mut headers = HeaderMap::new();
            for (name, value) in pairs {
                headers.insert(*name, HeaderValue::from_static(value));
            }
            asked_over_https(&headers)
        };
        let same = ("sec-fetch-site", "same-origin");
        assert!(says(&[("origin", "https://bosh.example"), same]));
        assert!(says(&[("host", "192.168.1.10"), ("referer", "https://bosh.example/"), same]), "whatever the host");
        assert!(!says(&[("origin", "http://localhost:2674"), same]), "this computer's needs no HTTPS");
        assert!(!says(&[same]), "no page to go by");
        assert!(!says(&[("origin", "https://auth.example"), ("sec-fetch-site", "cross-site")]));
        // A page on HTTPS that gave its own name Bosh's address.
        assert!(!says(&[("host", "other.example:2674"), ("referer", "https://other.example:2674/")]));
    }

    #[test]
    fn the_session_token_is_found_among_cookies() {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static("theme=dark; bosh_session=abc; other=1"));
        assert_eq!(session_token(&headers), Some("abc"));
        headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session_old=abc"));
        assert_eq!(session_token(&headers), None);
        // The `__Host-` one wins, wherever it is: another name under the
        // domain can set the plain one, never it.
        headers.insert(header::COOKIE, HeaderValue::from_static("bosh_session=planted; __Host-bosh_session=abc"));
        assert_eq!(session_token(&headers), Some("abc"));
        headers.insert(header::COOKIE, HeaderValue::from_static("__Host-bosh_session=abc"));
        assert_eq!(session_token(&headers), Some("abc"));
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

    #[tokio::test]
    async fn a_requests_session_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let clock = std::sync::Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        let context = context::Context::new(clock, std::sync::Arc::new(context::SeededRandom::new(1)));
        let accounts = Accounts::new(context, db);
        let token = "ab".repeat(32);
        let viewer = SessionViewer {
            session: Uuid::from_u128(1),
            account: Uuid::from_u128(2),
            profile: Uuid::from_u128(3),
            role: Role::Member,
            main: true,
            confirmed: false,
            confirmed_until: 0,
            password_change_needed: false,
            granted: false,
            two_step_setup_needed: false,
        };
        assert_eq!(find(&accounts, &token).await.unwrap(), None, "the database has no such session");
        // Found as the request came in: the database isn't asked again.
        let found = with_found(&token, Some(viewer), find(&accounts, &token)).await.unwrap();
        assert_eq!(found, Some(viewer));
        let other = with_found(&token, Some(viewer), find(&accounts, &"cd".repeat(32))).await.unwrap();
        assert_eq!(other, None, "another token is read for itself");
    }

    #[test]
    fn a_sign_in_unchecked_too_long_ends() {
        let mut unchecked = Unchecked::default();
        let t = Duration::from_secs(1000);
        assert!(!unchecked.failed(t), "a hitch keeps it open");
        assert!(!unchecked.failed(t + UNCHECKED_AT_MOST - Duration::from_secs(1)));
        unchecked.checked();
        assert!(!unchecked.failed(t + UNCHECKED_AT_MOST), "counted again from a check that worked");
        assert!(unchecked.failed(t + UNCHECKED_AT_MOST * 2), "then it ends");
    }

    #[test]
    fn the_cookie_is_secure_and_prefixed_only_from_https() {
        let mut headers = HeaderMap::new();
        let plain = session_cookie(&headers, "abc", 60);
        assert_eq!(plain, ["bosh_session=abc; Path=/; HttpOnly; SameSite=Lax; Max-Age=60"]);
        headers.insert(header::ORIGIN, HeaderValue::from_static("https://bosh.example"));
        let secure = session_cookie(&headers, "abc", 60);
        assert_eq!(
            secure,
            [
                "__Host-bosh_session=abc; Path=/; HttpOnly; SameSite=Lax; Max-Age=60; Secure",
                // The one a page on HTTPS was given before is cleared.
                "bosh_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Secure",
            ]
        );
    }
}
