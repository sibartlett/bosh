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
//! is asked who it is. Only `POST`s, which browsers send their `Origin`
//! with, and the web client's header ([`crate::layers::from_this_site`]).

use std::net::{IpAddr, SocketAddr};

use accounts::sso::{DirectProvider, Refusal, VerifiedIdentity};
use axum::Json;
use axum::extract::{ConnectInfo, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use i18n::Text;
use serde::{Deserialize, Serialize};
use tailscale::{Status, Who};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{PeerAddress, device, error, session_token};
use crate::error::{ApiError, ErrorCode};
use crate::serving::LocalAddress;

/// Headers a proxy adds, any of which means a request came through one.
const PROXY_HEADERS: [&str; 3] = ["forwarded", "x-real-ip", "via"];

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

/// Whether the request is a browser's straight over the tailnet to this
/// server (`status`), with nothing in front of it: the peer to ask
/// `tailscaled` about, or why not.
fn straight_over_the_tailnet(
    connection: &Connection,
    headers: &HeaderMap,
    status: &Status,
) -> Result<SocketAddr, Indirect> {
    let peer = connection.peer.ok_or(Indirect::NotFromTheTailnet)?;
    if !tailscale::is_tailnet_address(peer.ip()) {
        return Err(Indirect::NotFromTheTailnet);
    }
    if !connection.local.is_some_and(|local| status.is_own(local.ip())) {
        return Err(Indirect::NotAtTheTailnetAddress);
    }
    if connection.via.is_some() {
        return Err(Indirect::NamedProxy);
    }
    let proxied = headers.keys().any(|name| {
        let name = name.as_str();
        name.starts_with("x-forwarded-") || PROXY_HEADERS.contains(&name)
    });
    if proxied {
        return Err(Indirect::ProxyHeaders);
    }
    let host = host_of(headers).filter(|h| status.names(h)).ok_or(Indirect::Host)?;
    // The page is at this server's tailnet address: its origin is the
    // request's own scheme and `Host`, exactly (Bosh serves plain HTTP).
    let asked = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default().to_ascii_lowercase();
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_ascii_lowercase);
    if host != host_of(headers).unwrap_or_default() || origin.as_deref() != Some(format!("http://{asked}").as_str()) {
        return Err(Indirect::Origin);
    }
    let site = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok());
    if site.is_some_and(|site| site != "same-origin") {
        return Err(Indirect::CrossSite);
    }
    Ok(peer)
}

/// What `tailscaled` says of the browser's device.
enum Reading {
    /// Signing in with Tailscale is off, or `tailscaled` can't be asked.
    Off,
    /// Not a request straight over the tailnet, or from a device
    /// `tailscaled` doesn't know.
    Away { provider: DirectProvider, status: Status },
    /// Who the device is.
    Device { provider: DirectProvider, status: Status, who: Who },
}

async fn read(state: &AppState, connection: &Connection, headers: &HeaderMap) -> Result<Reading, Box<Response>> {
    let provider = match state.accounts.tailscale_provider().await {
        Ok(Some(p)) if p.enabled => p,
        Ok(_) => return Ok(Reading::Off),
        Err(err) => return Err(Box::new(error(err))),
    };
    let Some(local_api) = state.tailscale.get() else { return Ok(Reading::Off) };
    let status = match local_api.status().await {
        Ok(status) if status.running => status,
        Ok(_) => {
            tracing::info!("Tailscale isn't signed in to its tailnet, so nobody signs in with it");
            return Ok(Reading::Off);
        }
        Err(err) => {
            tracing::warn!("signing in with Tailscale: {err}");
            return Ok(Reading::Off);
        }
    };
    let peer = match straight_over_the_tailnet(connection, headers, &status) {
        Ok(peer) => peer,
        Err(why) => {
            tracing::debug!("not asking Tailscale about a request: {}", why.why());
            return Ok(Reading::Away { provider, status });
        }
    };
    match local_api.whois(peer).await {
        Ok(Some(found)) => Ok(Reading::Device { who: Who::of(&found, &status), provider, status }),
        Ok(None) => Ok(Reading::Away { provider, status }),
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

/// What a device that isn't a person's own is, as the API says it.
fn not_a_person(who: &Who) -> Option<&'static str> {
    match who {
        Who::Person(_) => None,
        Who::Tagged => Some("tagged"),
        Who::SharedIn => Some("shared_in"),
        Who::Routes => Some("routes"),
        Who::Server => Some("server"),
    }
}

/// A refusal of Tailscale's, with its reason (`details.reason`).
fn refused(key: &'static str, reason: &str) -> Response {
    ApiError::new(ErrorCode::Conflict, key).with_details(serde_json::json!({ "reason": reason })).into_response()
}

fn off() -> Response {
    refused("signIn.tailscale.off", "tailscale_off")
}

fn not_direct() -> Response {
    refused("signIn.tailscale.notDirect", "tailscale_not_direct")
}

/// A device that isn't a person's own, refused.
fn device_refused(state: &AppState, provider: Uuid, what: &'static str) -> Response {
    let why = match what {
        "tagged" => "a tagged device",
        "shared_in" => "a device shared in from another tailnet",
        "routes" => "a device that routes others' traffic",
        _ => "the server's own node",
    };
    state.accounts.direct_refused(provider, why);
    match what {
        "tagged" => refused("signIn.tailscale.tagged", "tailscale_tagged"),
        "shared_in" => refused("signIn.tailscale.sharedIn", "tailscale_shared_in"),
        "routes" => refused("signIn.tailscale.routes", "tailscale_routes"),
        _ => not_direct(),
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
    let reading = take!(read(&state, &connection, &headers).await);
    let view = |state: &str, login: Option<String>, account: Option<LinkedAccountView>| TailscaleDeviceView {
        state: state.to_owned(),
        login,
        account,
        address: None,
    };
    let (mut view, status) = match reading {
        Reading::Off => {
            return ApiError::new(ErrorCode::NotFound, "signIn.tailscale.off")
                .with_details(serde_json::json!({ "reason": "tailscale_off" }))
                .into_response();
        }
        Reading::Away { status, .. } => (view("away", None, None), status),
        Reading::Device { provider, status, who } => match &who {
            Who::Person(user) => match state.accounts.direct_linked_to(provider.id, &user.id).await {
                Ok(Some(linked)) => (
                    view(
                        "linked",
                        Some(user.login.clone()),
                        Some(LinkedAccountView { profile: linked.profile, name: linked.name }),
                    ),
                    status,
                ),
                Ok(None) => (view("unlinked", Some(user.login.clone()), None), status),
                Err(err) => return error(err),
            },
            Who::Server => (view("away", None, None), status),
            other => (view(not_a_person(other).unwrap_or("tagged"), None, None), status),
        },
    };
    // Where to open Bosh on the tailnet: for someone signed in here.
    let signed_in = match session_token(&headers) {
        Some(token) => state.accounts.session_untouched(token).await.ok().flatten().is_some(),
        None => false,
    };
    if signed_in {
        view.address = tailnet_address(&status, &connection);
    }
    Json(view).into_response()
}

// Signing in -------------------------------------------------------------------

/// Signs in as this device's Tailscale user, when it's linked to an
/// account here: one click, never by itself. The session isn't confirmed
/// for administration and isn't two-step; it records the link.
#[utoipa::path(
    post,
    path = "/auth/tailscale/sign-in",
    operation_id = "tailscale_sign_in",
    tag = "auth",
    responses(
        (status = 200, description = "Signed in; the session cookie is set", body = crate::auth::MeInfo),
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
    let (provider, who) = match take!(read(&state, &connection, &headers).await) {
        Reading::Off => return off(),
        Reading::Away { provider, .. } => {
            state.accounts.direct_refused(provider.id, "the request isn't straight over the tailnet");
            return not_direct();
        }
        Reading::Device { provider, who, .. } => (provider, who),
    };
    let user = match &who {
        Who::Person(user) => user,
        other => return device_refused(&state, provider.id, not_a_person(other).unwrap_or("server")),
    };
    let device = device(&headers, address);
    match state.accounts.direct_sign_in(provider.id, identity(user), &device).await {
        Ok(Ok(done)) => crate::auth::signed_in(&state, &headers, device.address, done).await,
        Ok(Err(Refusal::NotLinked | Refusal::NotInGroup)) => {
            ApiError::new(ErrorCode::Conflict, Text::new("signIn.tailscale.notLinked").with("login", &user.login))
                .with_details(serde_json::json!({ "reason": "tailscale_not_linked", "login": user.login }))
                .into_response()
        }
        Ok(Err(Refusal::Disabled)) => error(accounts::AccountsError::Conflict(accounts::Clash::Disabled)),
        Ok(Err(_)) => off(),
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
    let (provider, who) = match take!(read(&state, &connection, &headers).await) {
        Reading::Off => return off(),
        Reading::Away { .. } => return not_direct(),
        Reading::Device { provider, who, .. } => (provider, who),
    };
    let user = match &who {
        Who::Person(user) => user,
        other => return device_refused(&state, provider.id, not_a_person(other).unwrap_or("server")),
    };
    match state.accounts.direct_link(&viewer, provider.id, identity(user)).await {
        Ok(Ok(())) => Json(TailscaleLinkedView { login: user.login.clone() }).into_response(),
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
    match read(state, connection, headers).await? {
        Reading::Off => Err(Box::new(off())),
        Reading::Away { .. } => Err(Box::new(not_direct())),
        Reading::Device { provider, who: Who::Person(user), .. } => Ok((provider.id, identity(&user))),
        Reading::Device { provider, who, .. } => {
            Err(Box::new(device_refused(state, provider.id, not_a_person(&who).unwrap_or("server"))))
        }
    }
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
    let local_api = state.tailscale.get();
    let status = match local_api {
        Some(api) => api.status().await.inspect_err(|err| tracing::info!("Tailscale: {err}")).ok(),
        None => None,
    };
    let reachable = status.as_ref().is_some_and(|s| s.running);
    TailscaleSettingsView {
        reachable,
        socket: local_api.map(tailscale::LocalApi::describe).unwrap_or_default(),
        tailnet: status.as_ref().filter(|_| reachable).and_then(|s| s.tailnet.clone()),
        address: status.as_ref().filter(|_| reachable).and_then(|s| tailnet_address(s, connection)),
        enabled: provider.as_ref().is_some_and(|p| p.enabled),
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
        if let Err(err) = state.accounts.administration(&viewer).await {
            return error(err);
        }
        let status = match state.tailscale.get() {
            Some(api) => api.status().await.ok().filter(|s| s.running),
            None => None,
        };
        let Some(status) = status else { return refused("signIn.tailscale.unreachable", "tailscale_unreachable") };
        tailnet = status.tailnet;
    }
    match state.accounts.set_tailscale(&viewer, request.enabled, tailnet.as_deref()).await {
        Ok(provider) => Json(settings_view(&state, &connection, Some(provider)).await).into_response(),
        // Off, and never turned on: there's nothing to change.
        Err(accounts::AccountsError::NotFound) => match state.accounts.tailscale_provider().await {
            Ok(provider) => Json(settings_view(&state, &connection, provider).await).into_response(),
            Err(err) => error(err),
        },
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
        let short = headers(&[("host", "bosh:2674"), ("origin", "http://bosh:2674")]);
        assert!(straight_over_the_tailnet(&direct(), &short, &s).is_ok(), "MagicDNS's short name");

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
