//! Signing in with Tailscale ([accounts.md](../../../specs/accounts.md#tailscale),
//! [api.md](../../../specs/api.md#tailscale)): what the local `tailscaled`
//! says of the browser's device, signing in as its user, linking it from
//! Account → Sign-in, and the owner's switch. The identity layer behind
//! them is the accounts' ([`accounts::sso`]); this module decides whether
//! a request may be asked about at all.
//!
//! Only a browser's request straight over the tailnet: from a Tailscale
//! address, at this server's own tailnet address and name, with nothing
//! in front of it. A request through Funnel or Serve comes from this
//! computer; one through a reverse proxy carries its headers or comes from
//! a named proxy; one through a proxy on an untagged tailnet device
//! carries another site's `Origin`. Each is refused before `tailscaled`
//! is asked for a sign-in identity. Only `POST`s, which browsers send
//! their `Origin` with, and the web client's header
//! ([`crate::layers::from_this_site`]).
//!
//! Apart from that, whether a tailnet device is at home
//! ([`recognize_home`]), which signs nobody in.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use accounts::sso::{DirectProvider, Refusal, VerifiedIdentity, another_tailnet};
use axum::Json;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use i18n::Text;
use serde::{Deserialize, Serialize};
use tailscale::{Status, Who};
use tokio::sync::OnceCell;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{PeerAddress, device, error, session_token};
use crate::error::{ApiError, ErrorCode};
use crate::serving::LocalAddress;

/// How each tailnet device reaches the server, as `tailscaled` said
/// lately: one answer for every request of a few seconds, a page's and a
/// stream's segments. A failure is kept too, so a missing socket doesn't
/// stall each of them.
#[derive(Default)]
pub(crate) struct PeerPaths {
    latest: Mutex<Option<Arc<Snapshot>>>,
    /// Whether the log told of an answer that can't be read, this run.
    told: AtomicBool,
}

struct Snapshot {
    /// When it was asked for, on the server's clock.
    asked: Duration,
    /// None when they couldn't be read.
    paths: OnceCell<Option<Arc<Paths>>>,
    /// The answer before it: what's said if this one can't be read, for
    /// [`PeerPaths::KEPT_FOR`], so a slow moment doesn't take everyone away.
    before: Option<Arc<Paths>>,
}

struct Paths {
    /// When they were asked for: `before`'s are older than its snapshot.
    asked: Duration,
    by_address: HashMap<IpAddr, Path>,
}

struct Path {
    path: tailscale::PeerPath,
    /// Whether the address is that node's, once `whois` was asked.
    its_own: OnceCell<bool>,
}

impl PeerPaths {
    /// How long an answer is used.
    const FRESH_FOR: Duration = Duration::from_secs(5);
    /// How long, for a device with no direct path in it: one often starts
    /// through a relay, and moves to its direct path within a second or two.
    const RELAYED_FOR: Duration = Duration::from_secs(1);
    /// How old an answer may get while the questions after it fail.
    const KEPT_FOR: Duration = Duration::from_secs(10);
    /// How long a request waits for each question.
    const WITHIN: Duration = Duration::from_millis(300);

    /// Whether the tailnet device at `ip` reaches the server directly from
    /// an endpoint `at_home` holds for. Only then is `tailscaled` asked
    /// whose address it is.
    async fn direct_from(
        &self,
        context: &context::Context,
        local: &tailscale::LocalApi,
        ip: IpAddr,
        at_home: impl Fn(IpAddr) -> bool,
    ) -> bool {
        let now = context.clock().elapsed();
        let snapshot = self.snapshot(now, Self::FRESH_FOR);
        let Some(mut paths) = self.read(&snapshot, now, local).await else { return false };
        let relayed = paths.by_address.get(&ip).is_none_or(|p| p.path.endpoint.is_none());
        if relayed && now.saturating_sub(snapshot.asked) >= Self::RELAYED_FOR {
            let sooner = self.snapshot(now, Self::RELAYED_FOR);
            let Some(read) = self.read(&sooner, now, local).await else { return false };
            paths = read;
        }
        let Some(found) = paths.by_address.get(&ip) else { return false };
        if !found.path.endpoint.is_some_and(at_home) {
            return false;
        }
        *found
            .its_own
            .get_or_init(|| async {
                let who = tokio::time::timeout(Self::WITHIN, local.whois(SocketAddr::new(ip, 0))).await;
                matches!(who, Ok(Ok(Some(who))) if who.node == found.path.node)
            })
            .await
    }

    /// The latest answer, or a new one to be asked for once it's `for_` old.
    fn snapshot(&self, now: Duration, for_: Duration) -> Arc<Snapshot> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        // The request asking may have gone before it was answered: then the
        // answer before is still the last there is.
        let last = latest.as_ref().and_then(|s| s.paths.get().map_or_else(|| s.before.clone(), Clone::clone));
        let kept = last.filter(|paths| Self::is_kept(paths, now));
        match &*latest {
            Some(snapshot)
                if now.saturating_sub(snapshot.asked) < for_
                    && (kept.is_some() || !matches!(snapshot.paths.get(), Some(Some(_)))) =>
            {
                snapshot.clone()
            }
            _ => latest.insert(Arc::new(Snapshot { asked: now, paths: OnceCell::new(), before: kept })).clone(),
        }
    }

    fn is_kept(paths: &Paths, now: Duration) -> bool {
        now.saturating_sub(paths.asked) < Self::KEPT_FOR
    }

    /// The paths of `snapshot`, asked for by the first request that needs
    /// them; none when they can't be read.
    async fn read(&self, snapshot: &Snapshot, now: Duration, local: &tailscale::LocalApi) -> Option<Arc<Paths>> {
        let ask = || async {
            let why = match tokio::time::timeout(Self::WITHIN, local.paths()).await {
                Ok(Ok(paths)) => {
                    let path = |(ip, path)| (ip, Path { path, its_own: OnceCell::new() });
                    let by_address = paths.into_iter().map(path).collect();
                    return Some(Arc::new(Paths { asked: snapshot.asked, by_address }));
                }
                Ok(Err(err)) => err.to_string(),
                Err(_) => format!("Tailscale's LocalAPI at {} didn't answer in time", local.describe()),
            };
            if let Some(before) = snapshot.before.clone().filter(|paths| Self::is_kept(paths, now)) {
                return Some(before);
            }
            // Once a run: it's asked again every few seconds.
            if !self.told.swap(true, Ordering::Relaxed) {
                tracing::warn!("tailnet devices count as away, at home too: {why}");
            }
            None
        };
        snapshot.paths.get_or_init(ask).await.clone()
    }
}

/// Whether `ip` is a tailnet device's whose connection comes straight from
/// the home network.
pub(crate) async fn direct_from_home(state: &AppState, ip: IpAddr) -> bool {
    match state.tailscale.get() {
        Some(local) if addresses::tailscale(ip) => {
            state.peer_paths.direct_from(&state.context, local, ip, |at| crate::address::on_lan(state, at)).await
        }
        _ => false,
    }
}

/// Counts a tailnet device at home, for every route, while its connection
/// comes straight from the home network
/// ([remote.md](../../../specs/remote.md#from-home)). It never signs in.
pub(crate) async fn recognize_home(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let client = proxies::Client::of_request(request.extensions());
    if client.path_home.is_none()
        && let Some(ip) = client.address
        && direct_from_home(&state, ip).await
    {
        request.extensions_mut().insert(proxies::Client { path_home: Some(true), ..client });
    }
    next.run(request).await
}

/// The connection a request came on: its peer, the address it arrived at,
/// and the named proxy it came through, if any.
pub(crate) struct Connection {
    peer: Option<SocketAddr>,
    local: Option<SocketAddr>,
    via: Option<IpAddr>,
}

impl<S: Send + Sync> FromRequestParts<S> for Connection {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self {
            peer: parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0),
            local: parts.extensions.get::<LocalAddress>().map(|l| l.0),
            via: proxies::Client::of_request(&parts.extensions).via,
        })
    }
}

/// Why a request isn't one straight over the tailnet, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Indirect {
    /// Its peer isn't a Tailscale address (Funnel and Serve come from this
    /// computer).
    NotFromTheTailnet,
    /// It didn't arrive at this server's own tailnet address.
    NotAtTheTailnetAddress,
    /// It came through a proxy the owner named.
    NamedProxy,
    /// It carries a proxy's headers.
    ProxyHeaders,
    /// Its `Host` isn't this server's tailnet name or address.
    Host,
    /// Its `Origin` isn't this server's tailnet origin.
    Origin,
    /// The browser says it came from another site.
    CrossSite,
}

impl Indirect {
    fn why(self) -> &'static str {
        match self {
            Self::NotFromTheTailnet => "the request didn't come from a tailnet address",
            Self::NotAtTheTailnetAddress => "the request didn't arrive at the server's tailnet address",
            Self::NamedProxy => "the request came through a named proxy",
            Self::ProxyHeaders => "the request carries a proxy's headers",
            Self::Host => "the request asked for another host",
            Self::Origin => "the request's page isn't at the server's tailnet address",
            Self::CrossSite => "the request came from another site",
        }
    }
}

/// The request's `Host`, without its port, lowercased.
fn host_of(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?.trim().to_ascii_lowercase();
    let bare = match host.strip_prefix('[') {
        Some(v6) => format!("[{}]", v6.split(']').next()?),
        None => host.rsplit_once(':').map_or(host.clone(), |(h, port)| {
            if port.bytes().all(|b| b.is_ascii_digit()) { h.to_owned() } else { host.clone() }
        }),
    };
    Some(bare)
}

/// What can be told of a request before `tailscaled` is asked anything:
/// from a Tailscale address, through no proxy, its `Origin` its own scheme
/// and `Host` exactly (Bosh serves plain HTTP), from the same site. The
/// peer to ask about, and the host it asked for.
fn before_asking(connection: &Connection, headers: &HeaderMap) -> Result<(SocketAddr, String), Indirect> {
    let peer = connection.peer.ok_or(Indirect::NotFromTheTailnet)?;
    if !addresses::tailscale(peer.ip()) {
        return Err(Indirect::NotFromTheTailnet);
    }
    if connection.via.is_some() {
        return Err(Indirect::NamedProxy);
    }
    if proxies::forwards(headers) {
        return Err(Indirect::ProxyHeaders);
    }
    let asked = headers.get(header::HOST).and_then(|v| v.to_str().ok()).ok_or(Indirect::Host)?;
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !origin.strip_prefix("http://").is_some_and(|rest| rest.eq_ignore_ascii_case(asked.trim())) {
        return Err(Indirect::Origin);
    }
    let site = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok());
    if site.is_some_and(|site| site != "same-origin") {
        return Err(Indirect::CrossSite);
    }
    Ok((peer, host_of(headers).ok_or(Indirect::Host)?))
}

/// Whether the request arrived at this server (`status`): at its own
/// tailnet address (not one spoofed on the LAN), naming it.
fn at_this_server(connection: &Connection, host: &str, status: &Status) -> Result<(), Indirect> {
    if !connection.local.is_some_and(|local| status.is_own(local.ip())) {
        return Err(Indirect::NotAtTheTailnetAddress);
    }
    if !status.names(host) {
        return Err(Indirect::Host);
    }
    Ok(())
}

/// Whether the request is a browser's straight over the tailnet to this
/// server, with nothing in front of it: the peer to ask `tailscaled`
/// about, or why not.
#[cfg(test)]
fn straight_over_the_tailnet(
    connection: &Connection,
    headers: &HeaderMap,
    status: &Status,
) -> Result<SocketAddr, Indirect> {
    let (peer, host) = before_asking(connection, headers)?;
    at_this_server(connection, &host, status)?;
    Ok(peer)
}

/// What `tailscaled` says of the browser's device.
enum Reading {
    /// Signing in with Tailscale is off, or `tailscaled` can't be asked.
    Off,
    /// Not a request straight over the tailnet, or from a device
    /// `tailscaled` doesn't know.
    Away(DirectProvider),
    /// Who the device is.
    Device { provider: DirectProvider, status: Status, who: Who },
}

/// `tailscaled`'s status, when it's there and signed in to its tailnet.
async fn running_status(state: &AppState) -> Option<Status> {
    match state.tailscale.get()?.status().await {
        Ok(status) if status.running => Some(status),
        Ok(_) => {
            tracing::info!("Tailscale isn't signed in to its tailnet, so nobody signs in with it");
            None
        }
        Err(err) => {
            tracing::warn!("signing in with Tailscale: {err}");
            None
        }
    }
}

/// Whether Tailscale signs people in now: it's on, and `tailscaled` is
/// signed in to the tailnet it was turned on for. Not asked while it's off
/// or nobody is linked.
pub(crate) async fn signs_people_in(state: &AppState) -> Result<bool, accounts::AccountsError> {
    let provider = state.accounts.tailscale_provider().await?;
    let Some(provider) = provider.filter(|p| p.enabled && p.linked > 0) else { return Ok(false) };
    let status = running_status(state).await;
    Ok(status.is_some_and(|status| !another_tailnet(provider.tailnet.as_deref(), status.tailnet.as_deref())))
}

async fn read(state: &AppState, connection: &Connection, headers: &HeaderMap) -> Result<Reading, Box<Response>> {
    let provider = match state.accounts.tailscale_provider().await {
        Ok(Some(p)) if p.enabled => p,
        Ok(_) => return Ok(Reading::Off),
        Err(err) => return Err(Box::new(error(err))),
    };
    let Some(local_api) = state.tailscale.get() else { return Ok(Reading::Off) };
    // What the request alone tells, before `tailscaled` is asked anything.
    let (peer, host) = match before_asking(connection, headers) {
        Ok(found) => found,
        Err(why) => {
            tracing::debug!("not asking Tailscale about a request: {}", why.why());
            return Ok(Reading::Away(provider));
        }
    };
    let Some(status) = running_status(state).await else { return Ok(Reading::Off) };
    // On another tailnet than it was turned on for, its users' ids are
    // others': nobody signs in until the owner turns it on again there.
    if another_tailnet(provider.tailnet.as_deref(), status.tailnet.as_deref()) {
        tracing::warn!("Tailscale is on another tailnet than sign-in was turned on for, so nobody signs in with it");
        return Ok(Reading::Off);
    }
    if let Err(why) = at_this_server(connection, &host, &status) {
        tracing::debug!("not asking Tailscale about a request: {}", why.why());
        return Ok(Reading::Away(provider));
    }
    match local_api.whois(peer).await {
        Ok(Some(found)) => Ok(Reading::Device { who: Who::of(&found, &status), provider, status }),
        Ok(None) => Ok(Reading::Away(provider)),
        Err(err) => {
            tracing::warn!("signing in with Tailscale: {err}");
            Ok(Reading::Off)
        }
    }
}

/// This server's tailnet address, as a browser opens it: its MagicDNS
/// name (else its first address) and the port the request arrived at.
fn tailnet_address(status: &Status, connection: &Connection) -> Option<String> {
    let port = connection.local.map_or(2674, |l| l.port());
    let host = match &status.dns_name {
        Some(name) => name.clone(),
        None => match status.addresses.iter().find(|a| a.is_ipv4()).or(status.addresses.first())? {
            IpAddr::V6(v6) => format!("[{v6}]"),
            v4 => v4.to_string(),
        },
    };
    Some(format!("http://{host}:{port}"))
}

/// The identity a person's device names, as the layer takes it.
fn identity(user: &tailscale::User) -> VerifiedIdentity {
    VerifiedIdentity {
        subject: user.id.clone(),
        name: Some(user.login.clone()).filter(|l| !l.is_empty()),
        groups: Vec::new(),
        second_factor: false,
        auth_time: None,
        sign_out_hint: None,
    }
}

/// A device that isn't a person's own: its state for the API, why it's
/// refused for the audit log, and the refusal's text and reason.
struct NotAPerson {
    state: &'static str,
    why: &'static str,
    key: &'static str,
    reason: &'static str,
}

fn not_a_person(who: &Who) -> Option<NotAPerson> {
    let (state, why, key, reason) = match who {
        Who::Person(_) => return None,
        Who::Tagged => ("tagged", "a tagged device", "signIn.tailscale.tagged", "tailscale_tagged"),
        Who::SharedIn => {
            ("shared_in", "a device shared in from another tailnet", "signIn.tailscale.sharedIn", "tailscale_shared_in")
        }
        Who::Routes => {
            ("routes", "a device that routes others' traffic", "signIn.tailscale.routes", "tailscale_routes")
        }
        // The server's own browser is no device on the tailnet to sign in as.
        Who::Server => ("away", "the server's own node", "signIn.tailscale.notDirect", "tailscale_not_direct"),
    };
    Some(NotAPerson { state, why, key, reason })
}

/// A refusal of Tailscale's, with its reason (`details.reason`).
fn refused(code: ErrorCode, key: impl Into<Text>, details: serde_json::Value) -> Response {
    ApiError::new(code, key).with_details(details).into_response()
}

fn off() -> Response {
    refused(ErrorCode::Conflict, "signIn.tailscale.off", serde_json::json!({ "reason": "tailscale_off" }))
}

fn not_direct() -> Response {
    refused(ErrorCode::Conflict, "signIn.tailscale.notDirect", serde_json::json!({ "reason": "tailscale_not_direct" }))
}

/// The person at this device, or the answer that there's none to sign in,
/// link or join as; a refused device is written to the audit log.
async fn person(
    state: &AppState,
    connection: &Connection,
    headers: &HeaderMap,
) -> Result<(Uuid, tailscale::User), Box<Response>> {
    match read(state, connection, headers).await? {
        Reading::Off => Err(Box::new(off())),
        Reading::Away(provider) => {
            state.accounts.direct_refused(provider.id, "the request isn't straight over the tailnet");
            Err(Box::new(not_direct()))
        }
        Reading::Device { provider, who: Who::Person(user), .. } => Ok((provider.id, user)),
        Reading::Device { provider, who, .. } => {
            let Some(refusal) = not_a_person(&who) else { return Err(Box::new(not_direct())) };
            state.accounts.direct_refused(provider.id, refusal.why);
            let details = serde_json::json!({ "reason": refusal.reason });
            Err(Box::new(refused(ErrorCode::Conflict, refusal.key, details)))
        }
    }
}

// What Tailscale says of this device ------------------------------------------

/// The account a device's user is linked to.
#[derive(Serialize, ToSchema)]
pub(crate) struct LinkedAccountView {
    /// Its main profile, whose face the button shows.
    profile: Uuid,
    /// Its main profile's name: "Continue as Simon".
    name: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct TailscaleDeviceView {
    /// `linked` (its user is linked to an account here), `unlinked`,
    /// `tagged`, `shared_in`, `routes` (it routes others' traffic), or
    /// `away`: not straight over the tailnet, or not a device Tailscale
    /// knows (the server's own node among them).
    state: String,
    /// The device's Tailscale login (`sam@example.com`), for a person's.
    #[serde(skip_serializing_if = "Option::is_none")]
    login: Option<String>,
    /// The account it's linked to.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<LinkedAccountView>,
    /// This server's tailnet address, where to open Bosh to use Tailscale:
    /// for a signed-in browser only.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
}

/// What Tailscale says of this browser's device, for the sign-in page's
/// "Continue as", an invitation's "Join with Tailscale" and Account →
/// Sign-in. A `POST`, so the browser sends its `Origin`: the same rules
/// as signing in guard it, and nothing is said of a request through a
/// proxy. `404` when signing in with Tailscale is off, or `tailscaled`
/// can't be asked.
#[utoipa::path(
    post,
    path = "/auth/tailscale/device",
    operation_id = "tailscale_device",
    tag = "auth",
    responses(
        (status = 200, description = "What Tailscale says of this device", body = TailscaleDeviceView),
        (status = 404, description = "`tailscale_off`: off, or Tailscale can't be asked", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn device_view(State(state): State<AppState>, connection: Connection, headers: HeaderMap) -> Response {
    let (state_name, login, account, status) = match take!(read(&state, &connection, &headers).await) {
        Reading::Off => {
            let details = serde_json::json!({ "reason": "tailscale_off" });
            return refused(ErrorCode::NotFound, "signIn.tailscale.off", details);
        }
        Reading::Away(_) => ("away", None, None, None),
        Reading::Device { provider, status, who: Who::Person(user) } => {
            match state.accounts.direct_linked_to(provider.id, &user.id).await {
                Ok(Some(linked)) => (
                    "linked",
                    Some(user.login),
                    Some(LinkedAccountView { profile: linked.profile, name: linked.name }),
                    Some(status),
                ),
                Ok(None) => ("unlinked", Some(user.login), None, Some(status)),
                Err(err) => return error(err),
            }
        }
        Reading::Device { status, who, .. } => {
            (not_a_person(&who).map_or("away", |n| n.state), None, None, Some(status))
        }
    };
    // Where to open Bosh on the tailnet: for someone signed in here.
    let signed_in = match session_token(&headers) {
        Some(token) => state.accounts.session_untouched(token).await.ok().flatten().is_some(),
        None => false,
    };
    let address = if signed_in {
        let status = match status {
            Some(status) => Some(status),
            None => running_status(&state).await,
        };
        status.and_then(|s| tailnet_address(&s, &connection))
    } else {
        None
    };
    Json(TailscaleDeviceView { state: state_name.to_owned(), login, account, address }).into_response()
}

// Signing in -------------------------------------------------------------------

/// Signs in as this device's Tailscale user, when it's linked to an
/// account here: one click, never by itself. The session isn't confirmed
/// for administration and isn't two-step: where the account's two-step is
/// on, the sign-in waits for its second step. It records the link.
#[utoipa::path(
    post,
    path = "/auth/tailscale/sign-in",
    operation_id = "tailscale_sign_in",
    tag = "auth",
    responses(
        (status = 200, description = "Signed in; the session cookie is set", body = crate::auth::MeInfo),
        (status = 401, description = "`two_step`: the sign-in waits for its second step (`POST /auth/two-step`), its cookie set", body = ApiError),
        (status = 409, description = "`tailscale_off`, `tailscale_not_direct`, `tailscale_not_linked` (with `details.login`), `tailscale_tagged`, `tailscale_shared_in`, `tailscale_routes`, `disabled`", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in(
    State(state): State<AppState>,
    connection: Connection,
    address: PeerAddress,
    headers: HeaderMap,
) -> Response {
    let (provider, user) = take!(person(&state, &connection, &headers).await);
    let device = device(&headers, address);
    match state.accounts.direct_sign_in(provider, identity(&user), &device).await {
        Ok(Ok(done)) => crate::auth::signed_in(&state, &headers, address, done).await,
        Err(accounts::AccountsError::TwoStepDue(due)) => crate::two_step::second_step_due(&headers, &due),
        Ok(Err(Refusal::Disabled)) => error(accounts::AccountsError::Conflict(accounts::Clash::Disabled)),
        // Turned off since it was read.
        Ok(Err(Refusal::Off)) => off(),
        // Not linked: the layer makes no accounts for a direct kind.
        Ok(Err(_)) => refused(
            ErrorCode::Conflict,
            Text::new("signIn.tailscale.notLinked").with("login", &user.login),
            serde_json::json!({ "reason": "tailscale_not_linked", "login": user.login }),
        ),
        Err(err) => error(err),
    }
}

// Linking ----------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub(crate) struct TailscaleLinkedView {
    /// The Tailscale login linked (`simon@example.com`).
    login: String,
}

/// Links this device's Tailscale user to the signed-in account, from
/// Account → Sign-in: its main profile's, its identity confirmed recently
/// (`confirmation_required`). Then any browser on a device signed in to
/// Tailscale as that user can sign in as the account.
#[utoipa::path(
    post,
    path = "/account/sign-in/tailscale",
    operation_id = "link_tailscale",
    tag = "account",
    responses(
        (status = 200, description = "Linked", body = TailscaleLinkedView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`confirmation_required`, or not the account's main profile", body = ApiError),
        (status = 409, description = "`linked_elsewhere`, `already_linked`, or the device can't be linked: `tailscale_off`, `tailscale_not_direct`, `tailscale_tagged`, `tailscale_shared_in`, `tailscale_routes`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn link(State(state): State<AppState>, connection: Connection, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    let (provider, user) = take!(person(&state, &connection, &headers).await);
    match state.accounts.direct_link(&viewer, provider, identity(&user)).await {
        Ok(Ok(())) => Json(TailscaleLinkedView { login: user.login }).into_response(),
        Ok(Err(Refusal::Taken)) => error(accounts::AccountsError::Conflict(accounts::Clash::LinkedElsewhere)),
        Ok(Err(Refusal::AlreadyLinked)) => error(accounts::AccountsError::Conflict(accounts::Clash::AlreadyLinked)),
        Ok(Err(_)) => off(),
        Err(err) => error(err),
    }
}

/// An invitation accepted on a tailnet device: the identity its user is,
/// to link the new account to, or the answer that it can't be.
pub(crate) async fn invitation_identity(
    state: &AppState,
    connection: &Connection,
    headers: &HeaderMap,
) -> Result<(Uuid, VerifiedIdentity), Box<Response>> {
    person(state, connection, headers).await.map(|(provider, user)| (provider, identity(&user)))
}

// The owner's switch ---------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub(crate) struct TailscaleSettingsView {
    /// Bosh reaches `tailscaled`, and it's signed in to its tailnet.
    reachable: bool,
    /// Where Bosh looks for its LocalAPI, for setting it up.
    socket: String,
    /// Its tailnet's name, as Tailscale says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    tailnet: Option<String>,
    /// This server's tailnet address, as a browser opens it.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    /// Signing in with Tailscale is on.
    enabled: bool,
    /// On, but Tailscale is on another tailnet than it was turned on for,
    /// so nobody signs in until the owner turns it off and on again there
    /// (which removes every link).
    moved: bool,
    /// Its provider, once it's been turned on.
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<Uuid>,
    /// How many accounts are linked to a Tailscale user.
    linked: i64,
}

async fn settings_view(
    state: &AppState,
    connection: &Connection,
    provider: Option<DirectProvider>,
) -> TailscaleSettingsView {
    let status = running_status(state).await;
    // Moved to another tailnet, it signs nobody in until it's turned on there.
    let moved = provider.as_ref().zip(status.as_ref()).is_some_and(|(provider, status)| {
        provider.enabled && another_tailnet(provider.tailnet.as_deref(), status.tailnet.as_deref())
    });
    TailscaleSettingsView {
        reachable: status.is_some(),
        socket: state.tailscale.get().map(tailscale::LocalApi::describe).unwrap_or_default(),
        tailnet: status.as_ref().and_then(|s| s.tailnet.clone()),
        address: status.as_ref().and_then(|s| tailnet_address(s, connection)),
        enabled: provider.as_ref().is_some_and(|p| p.enabled),
        moved,
        linked: provider.as_ref().map_or(0, |p| p.linked),
        provider: provider.map(|p| p.id),
    }
}

/// Signing in with Tailscale, as Settings → Users → Sign-in shows it to
/// administrators: whether Bosh reaches `tailscaled`, its tailnet and this
/// server's address on it, and the switch. Only the owner changes it.
#[utoipa::path(
    get,
    path = "/sign-in/providers/tailscale",
    operation_id = "get_tailscale_sign_in",
    tag = "users",
    responses(
        (status = 200, description = "Tailscale, as Bosh reaches it", body = TailscaleSettingsView),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn settings(State(state): State<AppState>, connection: Connection, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    if let Err(err) = state.accounts.administration(&viewer).await {
        return error(err);
    }
    match state.accounts.tailscale_provider().await {
        Ok(provider) => Json(settings_view(&state, &connection, provider).await).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TailscaleChange {
    /// Signing in with Tailscale on or off. Off keeps the links.
    enabled: bool,
}

/// Turns signing in with Tailscale on or off (off by default). On needs
/// Bosh to reach `tailscaled`, signed in to its tailnet
/// (`tailscale_unreachable`). The owner's alone.
#[utoipa::path(
    patch,
    path = "/sign-in/providers/tailscale",
    operation_id = "change_tailscale_sign_in",
    tag = "users",
    request_body = TailscaleChange,
    responses(
        (status = 200, description = "Changed", body = TailscaleSettingsView),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 409, description = "`tailscale_unreachable`", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    connection: Connection,
    headers: HeaderMap,
    Json(request): Json<TailscaleChange>,
) -> Response {
    let viewer = with_session!(state, headers);
    let mut tailnet = None;
    if request.enabled {
        // The owner's alone, before Tailscale is asked anything.
        if let Err(err) = state.accounts.owner_only(&viewer).await {
            return error(err);
        }
        let Some(status) = running_status(&state).await else {
            let details = serde_json::json!({ "reason": "tailscale_unreachable" });
            return refused(ErrorCode::Conflict, "signIn.tailscale.unreachable", details);
        };
        tailnet = status.tailnet;
    }
    match state.accounts.set_tailscale(&viewer, request.enabled, tailnet.as_deref()).await {
        Ok(provider) => Json(settings_view(&state, &connection, Some(provider)).await).into_response(),
        // Off, and never turned on: there's nothing to change.
        Err(accounts::AccountsError::NotFound) => Json(settings_view(&state, &connection, None).await).into_response(),
        Err(err) => error(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn status() -> Status {
        Status {
            running: true,
            tailnet: Some("example.com".into()),
            dns_name: Some("bosh.example.ts.net".into()),
            addresses: vec!["100.100.1.1".parse().unwrap(), "fd7a:115c:a1e0::1".parse().unwrap()],
            node: "nServer".into(),
        }
    }

    fn direct() -> Connection {
        Connection {
            peer: Some("100.100.1.2:51000".parse().unwrap()),
            local: Some("100.100.1.1:2674".parse().unwrap()),
            via: None,
        }
    }

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(*name, HeaderValue::from_static(value));
        }
        headers
    }

    const BROWSER: [(&str, &str); 3] = [
        ("host", "bosh.example.ts.net:2674"),
        ("origin", "http://bosh.example.ts.net:2674"),
        ("sec-fetch-site", "same-origin"),
    ];

    #[test]
    fn only_a_browser_straight_over_the_tailnet_is_asked_about() {
        let s = status();
        assert_eq!(straight_over_the_tailnet(&direct(), &headers(&BROWSER), &s), Ok(direct().peer.unwrap()));
        let by_ip = headers(&[("host", "100.100.1.1:2674"), ("origin", "http://100.100.1.1:2674")]);
        assert!(straight_over_the_tailnet(&direct(), &by_ip, &s).is_ok(), "by its address, no Sec-Fetch-Site");

        let from = |peer: &str| Connection { peer: Some(peer.parse().unwrap()), ..direct() };
        let check = |c: &Connection, h: &HeaderMap| straight_over_the_tailnet(c, h, &s).unwrap_err();
        assert_eq!(check(&from("127.0.0.1:5000"), &headers(&BROWSER)), Indirect::NotFromTheTailnet, "Funnel, Serve");
        assert_eq!(check(&from("192.168.1.20:5000"), &headers(&BROWSER)), Indirect::NotFromTheTailnet);
        let lan = Connection { local: Some("192.168.1.5:2674".parse().unwrap()), ..direct() };
        assert_eq!(check(&lan, &headers(&BROWSER)), Indirect::NotAtTheTailnetAddress, "a tailnet address on the LAN");
        let unknown = Connection { local: None, ..direct() };
        assert_eq!(check(&unknown, &headers(&BROWSER)), Indirect::NotAtTheTailnetAddress);
        let named = Connection { via: Some("100.100.1.2".parse().unwrap()), ..direct() };
        assert_eq!(check(&named, &headers(&BROWSER)), Indirect::NamedProxy);
        for proxy in ["x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "forwarded", "x-real-ip", "via"] {
            let mut h = headers(&BROWSER);
            h.insert(proxy, HeaderValue::from_static("1.2.3.4"));
            assert_eq!(check(&direct(), &h), Indirect::ProxyHeaders, "{proxy}");
        }
        // MagicDNS's short name: a single label any resolver the device uses could rebind.
        let short = headers(&[("host", "bosh:2674"), ("origin", "http://bosh:2674")]);
        assert_eq!(check(&direct(), &short), Indirect::Host);
        let rebound = headers(&[("host", "evil.example:2674"), ("origin", "http://evil.example:2674")]);
        assert_eq!(check(&direct(), &rebound), Indirect::Host, "a page that rebinds its name");
        // A proxy on an untagged tailnet device that sets a tailnet `Host`:
        // the browser's `Origin` is the proxy's site.
        let proxied = headers(&[("host", "bosh.example.ts.net:2674"), ("origin", "https://bosh.example.com")]);
        assert_eq!(check(&direct(), &proxied), Indirect::Origin);
        let no_origin = headers(&[("host", "bosh.example.ts.net:2674")]);
        assert_eq!(check(&direct(), &no_origin), Indirect::Origin);
        let other_port = headers(&[("host", "bosh.example.ts.net:2674"), ("origin", "http://bosh.example.ts.net")]);
        assert_eq!(check(&direct(), &other_port), Indirect::Origin);
        let https = headers(&[("host", "bosh.example.ts.net:2674"), ("origin", "https://bosh.example.ts.net:2674")]);
        assert_eq!(check(&direct(), &https), Indirect::Origin);
        let mut cross = headers(&BROWSER);
        cross.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert_eq!(check(&direct(), &cross), Indirect::CrossSite);
    }

    #[test]
    fn the_host_is_read_without_its_port() {
        assert_eq!(host_of(&headers(&[("host", "Bosh.example.ts.net:2674")])).as_deref(), Some("bosh.example.ts.net"));
        assert_eq!(host_of(&headers(&[("host", "[fd7a:115c:a1e0::1]:2674")])).as_deref(), Some("[fd7a:115c:a1e0::1]"));
        assert_eq!(host_of(&headers(&[("host", "100.100.1.1")])).as_deref(), Some("100.100.1.1"));
        assert_eq!(host_of(&HeaderMap::new()), None);
    }

    #[test]
    fn the_tailnet_address_is_its_name_and_port() {
        assert_eq!(tailnet_address(&status(), &direct()).as_deref(), Some("http://bosh.example.ts.net:2674"));
        let nameless = Status { dns_name: None, ..status() };
        assert_eq!(tailnet_address(&nameless, &direct()).as_deref(), Some("http://100.100.1.1:2674"));
    }
}
