//! Settings → Network's reverse proxies ([remote.md](../../../specs/remote.md#named-proxies)):
//! the proxies whose forwarded headers are believed, each with its last
//! request; a nearby proxy not on the list, to suggest; and how this
//! request was seen, through which. Administrators read it; the owner
//! alone changes it, unless the server's configuration sets it. Each
//! change is a line in the log's Settings area.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::net::IpAddr;

use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use i18n::Text;
use proxies::{Client, Network, Proxies, ProxiesError, Refusal, Refused};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching, invalid};
use crate::set_by::SetBy;
use crate::{AppState, Viewer};

/// Where an address or network is.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProxyPlace {
    /// This computer: a loopback address.
    ThisComputer,
    /// The server's own network, or a link-local address.
    Home,
    /// A private network that isn't the home's.
    Private,
    /// Tailscale's range.
    Tailscale,
    /// On the internet, in part or whole.
    Internet,
    /// An address a proxy didn't give (remote.md#named-proxies).
    Unknown,
}

/// An address, and where it is.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub(crate) struct ProxyAddress {
    address: String,
    place: ProxyPlace,
}

/// A proxy to trust, once the owner knows it's theirs.
#[derive(Serialize, ToSchema, Debug, PartialEq, Eq)]
pub(crate) struct SuggestedProxy {
    #[serde(flatten)]
    at: ProxyAddress,
    /// Bosh runs in a container and this is its own default gateway, or
    /// Docker Desktop's (or Podman's) address, which other connections come from too:
    /// not to be trusted with one press.
    gateway: bool,
}

/// Who confirmed trusting one on the internet.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProxyConfirmed {
    /// The profile's name; none once it's gone.
    by: Option<String>,
    /// Milliseconds since 1970.
    at: i64,
}

/// One on the list.
#[derive(Serialize, ToSchema)]
pub(crate) struct TrustedProxy {
    /// An address (`127.0.0.1`) or a network (`172.18.0.0/16`), as the
    /// list keeps it; what removes it.
    network: String,
    place: ProxyPlace,
    /// For a network, its prefix's length; none for one address.
    prefix: Option<u8>,
    ipv6: bool,
    /// When a request last came through it since the server started,
    /// milliseconds since 1970.
    last_request: Option<i64>,
    /// Off the list, everyone who comes through it would count as at home:
    /// it sends no forwarded header, and its own address counts as home.
    home_if_removed: bool,
    /// For one on the internet: who confirmed it, and when.
    confirmed: Option<ProxyConfirmed>,
}

/// How this request reached the server.
#[derive(Serialize, ToSchema)]
pub(crate) struct ProxiedRequest {
    /// The client, as the server believes it.
    client: ProxyAddress,
    /// The trusted proxy it came through, if it did.
    through: Option<ProxyAddress>,
    /// Forwarded by a peer the owner has not named. Its clients count as away.
    untrusted: bool,
}

/// The reverse proxies.
#[derive(Serialize, ToSchema)]
pub(crate) struct TrustedProxies {
    /// What sets the list when the server's configuration does: then no
    /// one changes it here.
    set_by: Option<SetBy>,
    /// Whether the one asking may change the list: the owner, when the
    /// configuration doesn't set it.
    changes: bool,
    /// The owner's name, who changes the list.
    owner: Option<String>,
    proxies: Vec<TrustedProxy>,
    /// An address that sent forwarded headers in the last day while not on
    /// the list: a proxy, most likely, to trust. The one a phone checking
    /// from away came through first, else a nearby one.
    suggested: Option<SuggestedProxy>,
    /// How this request reached the server.
    you: Option<ProxiedRequest>,
}

/// Addresses or networks to trust.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxiesAdd {
    /// Addresses and networks, separated by commas or spaces
    /// (`192.168.1.2, 172.18.0.0/16`).
    add: String,
    /// The owner confirmed trusting those on the internet: without it, one
    /// on the internet is refused with `on_the_internet`.
    #[serde(default)]
    internet: bool,
}

/// What to stop trusting.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct ProxiesRemove {
    /// An address or network on the list, written as it lists it or
    /// otherwise.
    network: String,
}

fn proxies_of(state: &AppState) -> Result<Proxies, Box<Response>> {
    state
        .proxies
        .get()
        .cloned()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "proxies.unavailable").into_response()))
}

/// Whether `viewer` is the owner: the profile, not just the account
/// (accounts.md#roles).
pub(crate) async fn owners(state: &AppState, viewer: &Viewer) -> Result<bool, Box<Response>> {
    match state.accounts.me(viewer.account, viewer.profile).await {
        Ok(me) => Ok(me.is_some_and(|me| me.role == accounts::Role::Owner)),
        Err(err) => {
            tracing::error!("an account couldn't be read: {err}");
            Err(Box::new(ApiError::new(ErrorCode::Internal, "proxies.unreadable").into_response()))
        }
    }
}

/// The home's networks, which no entry may hold: the server's own private
/// networks, but its containers' and virtual machines' bridges. None when
/// it runs in a container's bridge network, where the home can't be seen
/// (and the proxy's address on a Docker network is what's trusted).
fn home_networks(home: &places::Home) -> Vec<Network> {
    if home.bridged {
        return Vec::new();
    }
    home.subnets
        .iter()
        .filter(|subnet| !home.bridges.contains(subnet))
        .filter_map(|subnet| Network::new(subnet.address, subnet.prefix))
        .filter(|network| !network.is_one())
        .collect()
}

/// Where `network` is, by the rule `add` checks with: the home is the
/// server's own networks but its containers' bridges, so what's trusted
/// as Home is never asked about as the internet, nor the other way round.
fn place_of_network(network: &Network, home: &[Network]) -> ProxyPlace {
    if network.is_one() && network.address() == proxies::UNKNOWN_CLIENT {
        ProxyPlace::Unknown
    } else if network.is_loopback() {
        ProxyPlace::ThisComputer
    } else if network.is_tailscale() {
        ProxyPlace::Tailscale
    } else if network.is_link_local() || home.iter().any(|h| h.holds(network)) {
        ProxyPlace::Home
    } else if network.is_public() {
        ProxyPlace::Internet
    } else {
        ProxyPlace::Private
    }
}

/// Where `ip` is, by the same rule.
fn place_of(ip: IpAddr, home: &[Network]) -> ProxyPlace {
    place_of_network(&Network::one(ip), home)
}

fn address(ip: IpAddr, home: &[Network]) -> ProxyAddress {
    ProxyAddress { address: ip.to_string(), place: place_of(ip, home) }
}

/// The proxy to ask about, here and beside the checks of Bosh's address, so
/// that no two places name different ones. The one the last phone checking
/// from away came through is first, wherever it is: that phone had the
/// check's code. Next is the one this request came through, when it's
/// nearby (or, for the `owner`, on the `home` networks, which may be
/// public, as its global IPv6 prefix is) and not named but sent forwarded
/// headers (the owner's own proxy, surely); else the one noticed lately,
/// which only a nearby one may be: a stranger sharing a hosting provider's
/// /64 mustn't take it.
fn suggested(state: &AppState, proxies: &Proxies, client: &Client, home: &[Network], owner: bool) -> Option<IpAddr> {
    let trusted = proxies.trusted();
    let phones = state.away.get().and_then(away::Away::untrusted);
    let own = client.address.filter(|ip| {
        client.forwarded_unnamed()
            && (proxies::nearby(*ip) || (owner && home.iter().any(|network| network.contains(*ip))))
    });
    phones.filter(|ip| !trusted.contains(*ip)).or(own.filter(|ip| !trusted.contains(*ip))).or_else(|| proxies.noticed())
}

/// The proxy to ask about, as [`suggested`] finds it, once the results of
/// the checks of Bosh's address that what's trusted now ends are dropped.
pub(crate) async fn to_trust(state: &AppState, client: &Client, owner: bool) -> Option<SuggestedProxy> {
    let proxies = state.proxies.get()?;
    let home = home_networks(&crate::places::home(state));
    let ip = suggested(state, proxies, client, &home, owner);
    settle(state, proxies, ip).await;
    ip.map(|ip| to_ask(state, ip))
}

/// `ip` as a proxy to ask about: where it is, and whether it's Docker's gateway.
pub(crate) fn to_ask(state: &AppState, ip: IpAddr) -> SuggestedProxy {
    let home = crate::places::home(state);
    SuggestedProxy { at: address(ip, &home_networks(&home)), gateway: home.gateways.contains(&ip) }
}

/// Drops the checks' results that the proxies trusted now end; `noticed`
/// puts an old pass in doubt.
async fn settle(state: &AppState, proxies: &Proxies, noticed: Option<IpAddr>) {
    let trusted = proxies.trusted();
    if let Some(away) = state.away.get()
        && let Err(err) = away.settle(|ip| trusted.contains(ip), noticed).await
    {
        tracing::warn!("the checks of Bosh's address couldn't be brought up to date: {err}");
    }
}

/// Whether a request straight from `ip`, with no forwarded header, counts as
/// at home: as [`crate::tailscale::recognize_home`] and playback tell it.
async fn home_when_direct(state: &AppState, ip: IpAddr, home: &places::Home) -> bool {
    let path_home = crate::tailscale::direct_from_home(state, ip).await.then_some(true);
    places::network::counts_home(path_home, Some(ip), home) == Some(true)
}

/// The list as `owner` (whether the one asking is the owner) sees it, for
/// a request from `client`.
async fn view(state: &AppState, proxies: &Proxies, owner: bool, client: &Client) -> Response {
    let at = crate::places::home(state);
    let home = home_networks(&at);
    let owner_name = state.accounts.owner_name().await.unwrap_or_else(|err| {
        tracing::warn!("the owner's name couldn't be read: {err}");
        None
    });
    let mut listed = Vec::new();
    // Each confirmer's name, read once: usually the owner confirmed them all.
    let mut names: HashMap<Uuid, Option<String>> = HashMap::new();
    for entry in proxies.entries() {
        let confirmed = match entry.confirmed {
            Some(confirmed) => {
                let by = match names.entry(confirmed.by) {
                    Entry::Occupied(known) => known.get().clone(),
                    Entry::Vacant(new) => {
                        new.insert(state.accounts.profile_name(confirmed.by).await.ok().flatten()).clone()
                    }
                };
                Some(ProxyConfirmed { by, at: confirmed.at })
            }
            None => None,
        };
        let mut home_if_removed = false;
        for peer in entry.sends_none {
            home_if_removed = home_if_removed || home_when_direct(state, peer, &at).await;
        }
        listed.push(TrustedProxy {
            network: entry.network.to_string(),
            place: place_of_network(&entry.network, &home),
            prefix: (!entry.network.is_one()).then_some(entry.network.prefix()),
            ipv6: entry.network.address().is_ipv6(),
            last_request: entry.last_request,
            home_if_removed,
            confirmed,
        });
    }
    let set_by = proxies.set_by().map(SetBy::from);
    let you = client.address.map(|ip| ProxiedRequest {
        untrusted: client.forwarded_unnamed(),
        client: address(ip, &home),
        through: client.via.map(|via| address(via, &home)),
    });
    Json(TrustedProxies {
        set_by,
        changes: owner && set_by.is_none(),
        owner: owner_name,
        proxies: listed,
        suggested: to_trust(state, client, owner).await,
        you,
    })
    .into_response()
}

/// The reverse proxies the server trusts, the one it suggests, and how
/// this request reached it.
#[utoipa::path(
    get,
    path = "/network/proxies",
    operation_id = "get_trusted_proxies",
    tag = "cast",
    responses(
        (status = 200, description = "The list", body = TrustedProxies),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_proxies(State(state): State<AppState>, headers: HeaderMap, client: Client) -> Response {
    let viewer = take!(admin_watching(&state, &headers).await);
    let proxies = take!(proxies_of(&state));
    let owner = take!(owners(&state, &viewer).await);
    view(&state, &proxies, owner, &client).await
}

/// Trusts more reverse proxies, for the owner alone. Refused, with the
/// reason on `add`: what isn't an address or network, every address, a
/// public network wider than /12 (IPv4) or /28 (IPv6), the home network or
/// one holding it, one already on the list, and more than 64 in all. One
/// on the internet is refused with `on_the_internet` (its networks in
/// `details.networks`) unless `internet` confirms it.
#[utoipa::path(
    post,
    path = "/network/proxies",
    operation_id = "add_trusted_proxies",
    tag = "cast",
    request_body = ProxiesAdd,
    responses(
        (status = 200, description = "Trusted", body = TrustedProxies),
        (status = 400, description = "The body isn't addresses to add", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the owner, or administration isn't confirmed", body = ApiError),
        (status = 409, description = "The configuration sets the list (`conflict`), or one is on the internet and `internet` wasn't sent (`on_the_internet`)", body = ApiError),
        (status = 422, description = "One was refused", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add_proxies(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    body: Result<Json<ProxiesAdd>, JsonRejection>,
) -> Response {
    let (viewer, proxies) = take!(changer(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "proxies.notSent").into_response();
    };
    let home = home_networks(&crate::places::home(&state));
    let internet = body.internet.then_some(viewer.profile);
    match proxies.add(&body.add, &home, internet, state.context.now_ms()).await {
        Ok(added) => {
            changed(&viewer, &client, "added", &added, &proxies);
            // Only here, where the owner trusted it: the phone that came
            // through it gets its check's time again.
            if let Some(away) = state.away.get() {
                away.proxy_trusted(|ip| added.iter().any(|network| network.contains(ip)));
                if let Err(err) = away.forget_old_pass().await {
                    tracing::warn!("an earlier check from away can't be forgotten: {err}");
                }
            }
            // Seen again as the list now names proxies.
            let client = proxies.client_again(client.peer(), &headers);
            view(&state, &proxies, true, &client).await
        }
        Err(err) => proxies_error(err),
    }
}

/// Stops trusting a reverse proxy, for the owner alone.
#[utoipa::path(
    delete,
    path = "/network/proxies",
    operation_id = "remove_trusted_proxy",
    tag = "cast",
    params(ProxiesRemove),
    responses(
        (status = 200, description = "Removed", body = TrustedProxies),
        (status = 400, description = "No network named", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the owner, or administration isn't confirmed", body = ApiError),
        (status = 404, description = "It isn't on the list", body = ApiError),
        (status = 409, description = "The configuration sets the list", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove_proxy(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    query: Result<Query<ProxiesRemove>, QueryRejection>,
) -> Response {
    let (viewer, proxies) = take!(changer(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "proxies.notSent").into_response();
    };
    match proxies.remove(&query.network).await {
        Ok(removed) => {
            changed(&viewer, &client, "removed", &[removed], &proxies);
            let client = proxies.client_again(client.peer(), &headers);
            view(&state, &proxies, true, &client).await
        }
        Err(err) => proxies_error(err),
    }
}

/// The owner, with administration confirmed, and the list to change.
async fn changer(state: &AppState, headers: &HeaderMap) -> Result<(Viewer, Proxies), Box<Response>> {
    let viewer = admin(state, headers).await?;
    if !owners(state, &viewer).await? {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "proxies.ownerOnly").into_response()));
    }
    Ok((viewer, proxies_of(state)?))
}

/// The line in the log's Settings area: who, from where, what changed, and
/// the list after (ops.md#logs). A change to who's believed is a security
/// event, so its address is said.
fn changed(viewer: &Viewer, client: &Client, how: &str, networks: &[Network], proxies: &Proxies) {
    let what = networks.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let from = client.address.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
    tracing::info!(
        target: "settings",
        account = %viewer.account,
        from = %from,
        "trusted proxies changed: {how} {what}; the list is now: {}",
        if proxies.trusted().is_empty() { "none".to_owned() } else { proxies.trusted().to_string() }
    );
}

fn proxies_error(err: ProxiesError) -> Response {
    match err {
        ProxiesError::SetBy(_) => ApiError::new(ErrorCode::Conflict, "proxies.setBy").into_response(),
        ProxiesError::NotKept => ApiError::new(ErrorCode::Unavailable, "proxies.unavailable").into_response(),
        ProxiesError::NotListed => ApiError::new(ErrorCode::NotFound, "proxies.notListed").into_response(),
        ProxiesError::OnTheInternet(networks) => ApiError::new(ErrorCode::OnTheInternet, "proxies.onTheInternet")
            .with_details(serde_json::json!({
                "networks": networks.iter().map(ToString::to_string).collect::<Vec<_>>(),
            }))
            .into_response(),
        ProxiesError::Refused(refused) => invalid("add", refusal_text(&refused)),
        ProxiesError::Store(err) => {
            tracing::error!("the trusted proxies can't be read or written: {err}");
            ApiError::new(ErrorCode::Internal, "proxies.unreadable").into_response()
        }
    }
}

/// Why `refused` can't be trusted, in the owner's terms.
fn refusal_text(refused: &Refused) -> Text {
    let entry = refused.entry.as_str();
    let why = match refused.why {
        Refusal::Nothing => return Text::new("proxies.refused.nothing"),
        Refusal::TooMany => {
            return Text::new("proxies.refused.tooMany").with("most", proxies::check::LISTED_AT_MOST);
        }
        Refusal::NotAnAddress => Text::new("proxies.refused.notAnAddress"),
        Refusal::Everyone => Text::new("proxies.refused.everyone"),
        Refusal::TooWide => match refused.network {
            Some(network) if network.address().is_ipv4() => {
                let millions = ((1u64 << (32 - u32::from(network.prefix()))) + 500_000) / 1_000_000;
                return Text::new("proxies.refused.tooWide").with("entry", entry).with("millions", millions);
            }
            _ => return Text::new("proxies.refused.tooWideV6").with("entry", entry),
        },
        Refusal::Home => return Text::new("proxies.refused.home").with("entry", entry),
        Refusal::HoldsHome => return Text::new("proxies.refused.holdsHome").with("entry", entry),
        Refusal::Listed => return Text::new("proxies.refused.listed").with("entry", entry),
        Refusal::Twice => return Text::new("proxies.refused.twice").with("entry", entry),
    };
    // Of several typed, the one refused is named.
    if refused.among_several {
        Text::new("proxies.refused.named").with("entry", entry).with_words("why", why)
    } else {
        why
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subnet(address: &str, prefix: u8) -> places::Subnet {
        places::Subnet { address: address.parse().unwrap(), prefix }
    }

    fn place(typed: &str, home: &places::Home) -> ProxyPlace {
        place_of_network(&typed.parse().unwrap(), &home_networks(home))
    }

    #[test]
    fn a_place_is_the_same_for_an_address_and_a_network_by_the_rule_add_checks_with() {
        let home = places::Home {
            subnets: vec![subnet("192.168.1.0", 24), subnet("172.17.0.0", 16), subnet("2001:db8:1::", 64)],
            bridges: vec![subnet("172.17.0.0", 16)],
            ..places::Home::default()
        };
        for (typed, want) in [
            ("127.0.0.1", ProxyPlace::ThisComputer),
            ("192.168.1.2", ProxyPlace::Home),
            ("192.168.1.0/28", ProxyPlace::Home),
            ("fe80::1", ProxyPlace::Home),
            // A container bridge holds no one's home.
            ("172.17.0.5", ProxyPlace::Private),
            ("172.17.0.0/16", ProxyPlace::Private),
            ("10.0.0.0/8", ProxyPlace::Private),
            ("100.101.102.103", ProxyPlace::Tailscale),
            // The home's global IPv6 prefix is home, not the internet.
            ("2001:db8:1::5", ProxyPlace::Home),
            ("2001:db8:1::/80", ProxyPlace::Home),
            ("2001:db8:2::5", ProxyPlace::Internet),
            ("203.0.113.0/24", ProxyPlace::Internet),
        ] {
            assert_eq!(place(typed, &home), want, "{typed}");
        }
        // Bridged in a container, the home can't be seen: private is private.
        let bridged = places::Home { bridged: true, ..home };
        assert_eq!(place("192.168.1.2", &bridged), ProxyPlace::Private);
        assert_eq!(place(&proxies::UNKNOWN_CLIENT.to_string(), &bridged), ProxyPlace::Unknown);
    }
}
