//! Settings → Network → Address ([remote.md](../../../specs/remote.md#one-address)):
//! Bosh's address, how it's reached, and its two checks, for
//! administrators; the owner alone sets it. And the address on this
//! network, which every signed-in page may show beside it.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use accounts::passkeys::Follow;
use away::{Address, Arrival, ArrivalNetwork, Away, AwayError, Lookup, Told, Way};
use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use proxies::Client;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching, invalid};
use crate::places::PlaceView;
use crate::set_by::SetBy;
use crate::trusted_proxies::SuggestedProxy;
use crate::{AppState, Viewer};

/// How long looking a name up may take.
const LOOKUP_WAIT: Duration = Duration::from_secs(5);

pub(crate) fn away_of(state: &AppState) -> Result<Away, Box<Response>> {
    state
        .away
        .get()
        .cloned()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "address.unavailable").into_response()))
}

/// The address on this network: the server's own on the home network, at
/// the port it listens on (`http://192.168.1.10:2674`). None when it can't
/// be told (in a container's bridge network, which hides the home's).
pub(crate) fn local_address(state: &AppState) -> Option<String> {
    let listening = state.listening.get()?;
    let ip = match listening.ip() {
        ip if !ip.is_unspecified() && !ip.is_loopback() => ip,
        ip if ip.is_loopback() => return None,
        _ => own_address(&crate::places::home(state))?,
    };
    Some(format!("http://{}", SocketAddr::new(ip, listening.port())))
}

/// The server's own IPv4 address on the home network.
fn own_address(home: &places::Home) -> Option<IpAddr> {
    home.own.iter().copied().find(|ip| {
        ip.is_ipv4()
            && home.reached_at(*ip)
            && home.subnets.iter().any(|s| s.contains(*ip))
            && !home.bridges.iter().any(|b| b.contains(*ip))
    })
}

/// Bosh's address, with its scheme, once it's set.
pub(crate) fn address_url(state: &AppState) -> Option<String> {
    state.away.get().and_then(|away| away.address().url())
}

/// Where this browser is, as the server sees it.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BrowserAt {
    /// At home: the check from home runs from here.
    Home,
    /// Over Tailscale: it runs, and says it came that way.
    Tailscale,
    /// Away: the check from home can't run from here.
    Away,
    /// Behind a trusted proxy that gave no address for it, at home or away:
    /// the check runs, and says so.
    Hidden,
}

/// This browser, as the server sees the request.
#[derive(Serialize, ToSchema)]
pub(crate) struct BrowserView {
    at: BrowserAt,
    /// Its address.
    address: Option<String>,
    /// Where that is.
    place: Option<PlaceView>,
}

/// The last check from away, as shown.
#[derive(Serialize, ToSchema)]
pub(crate) struct AwayCheckView {
    #[serde(flatten)]
    report: away::AwayReport,
    /// What its speed is enough for.
    enough_for: Option<away::EnoughFor>,
    /// A pass from before Bosh asked where a phone is, while there's a
    /// proxy it may have come through (`untrusted`), or once a trusted one
    /// gave no address (`doubted`): it proves nothing.
    in_doubt: bool,
}

/// The check from away open now.
#[derive(Serialize, ToSchema)]
pub(crate) struct OpenCheckView {
    #[serde(flatten)]
    check: away::OpenCheck,
    /// The check page's address, with the check's id and the server's key
    /// in its fragment: what the QR code holds.
    link: String,
    /// The check page's address without them, for typing the code at.
    page: String,
}

/// Bosh's address and its checks.
#[derive(Serialize, ToSchema)]
pub(crate) struct AddressView {
    daily: Option<away::Daily>,
    way: Way,
    /// The name: `bosh.example.com`. None at Home only.
    name: Option<String>,
    /// With its scheme: `https://bosh.example.com`.
    url: Option<String>,
    /// The address on this network, when it can be told.
    local: Option<String>,
    /// What sets it outside Settings; none when Settings does.
    set_by: Option<SetBy>,
    /// Whether the one asking may change it: the owner, when Settings sets it.
    changes: bool,
    /// The owner's name, who changes it.
    owner: Option<String>,
    /// Tailscale's name for this computer, when Bosh finds it.
    tailscale_name: Option<String>,
    /// The last check from away.
    away: Option<AwayCheckView>,
    /// The last check from home.
    home: Option<away::HomeReport>,
    /// The check from away open now.
    open: Option<OpenCheckView>,
    /// The home's public address, as the check from home found it.
    home_address: Option<String>,
    /// A proxy Bosh doesn't trust that phones or browsers seem to come
    /// through, the one Reverse proxies suggests: the checks can't tell
    /// where they are until it's trusted.
    untrusted: Option<SuggestedProxy>,
    /// The proxy the last check from away names: one Bosh doesn't trust, or
    /// for `proxy_silent` a trusted one that gave no address.
    away_proxy: Option<SuggestedProxy>,
    /// The proxy that hid the browser from the last check from home, when
    /// that's what it found: one Bosh doesn't trust, or for `proxy_silent`
    /// a trusted one that gave no address.
    home_proxy: Option<SuggestedProxy>,
    /// This browser, as the server sees it.
    browser: BrowserView,
}

async fn view(state: &AppState, away: &Away, owner: bool, client: &Client) -> Response {
    // First, as it drops the results that what's trusted now ends.
    let untrusted = crate::trusted_proxies::to_trust(state, client, owner).await;
    let found = away.view();
    let tailscale_name = async {
        let local = state.tailscale.get()?;
        match tokio::time::timeout(Duration::from_secs(2), local.status()).await {
            Ok(Ok(status)) if status.running => status.dns_name,
            _ => None,
        }
    };
    let (owner_name, tailscale_name) = tokio::join!(state.accounts.owner_name(), tailscale_name);
    let owner_name = owner_name.unwrap_or_else(|err| {
        tracing::warn!("the owner's name couldn't be read: {err}");
        None
    });
    let open = match (&found.open, &found.address.name) {
        (Some(check), Some(name)) => Some(OpenCheckView {
            link: format!("https://{name}/away-check#{}.{}", check.id, away.signer().public_key()),
            page: format!("https://{name}/away-check"),
            check: check.clone(),
        }),
        _ => None,
    };
    let browser = browser(state, client);
    let set_by = away.configured().then_some(SetBy::Environment);
    let named = |ip: Option<IpAddr>| ip.map(|ip| crate::trusted_proxies::to_ask(state, ip));
    let away_proxy = named(found.away.as_ref().and_then(away::AwayReport::through));
    let home_proxy = named(found.home.as_ref().and_then(away::HomeReport::through));
    Json(AddressView {
        daily: found.daily,
        way: found.address.way,
        url: found.address.url(),
        name: found.address.name,
        local: local_address(state),
        set_by,
        changes: owner && set_by.is_none(),
        owner: owner_name,
        tailscale_name,
        away: found.away.map(|report| AwayCheckView {
            enough_for: report.mbps.map(away::enough_for),
            in_doubt: report.unplaced_pass() && (report.doubted || untrusted.is_some()),
            report,
        }),
        // The devices that came the long way since, too, not only those at the check.
        home: found.home.map(|home| away::HomeReport { long_way: away.long_way_with(&home.long_way), ..home }),
        open,
        home_address: found.home_public.last().map(ToString::to_string),
        untrusted,
        away_proxy,
        home_proxy,
        browser,
    })
    .into_response()
}

fn browser(state: &AppState, client: &Client) -> BrowserView {
    let Some(ip) = client.address else { return BrowserView { at: BrowserAt::Home, address: None, place: None } };
    let home = crate::places::home(state);
    // A nearby proxy must still be able to run the diagnostic that offers to trust it.
    let at = if client.path_home == Some(true) {
        BrowserAt::Home
    } else if client.gave_none().is_some() {
        return BrowserView { at: BrowserAt::Hidden, address: None, place: None };
    } else if addresses::tailscale(ip) {
        BrowserAt::Tailscale
    } else if places::network::at_home(ip, &home) {
        BrowserAt::Home
    } else {
        BrowserAt::Away
    };
    let place = (at == BrowserAt::Away).then(|| crate::places::place_of_ip(state, None, ip));
    BrowserView { at, address: Some(ip.to_string()), place }
}

/// Bosh's address, how it's reached, its checks, and this browser.
#[utoipa::path(
    get,
    path = "/network/address",
    operation_id = "get_address",
    tag = "cast",
    responses(
        (status = 200, description = "Bosh's address", body = AddressView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
        (status = 503, description = "It can't be read now", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_address(State(state): State<AppState>, headers: HeaderMap, client: Client) -> Response {
    let viewer = take!(admin_watching(&state, &headers).await);
    let away = take!(away_of(&state));
    let owner = take!(crate::trusted_proxies::owners(&state, &viewer).await);
    view(&state, &away, owner, &client).await
}

/// Bosh's address to set.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddressSet {
    way: Way,
    /// The name, for every way but Home only: `bosh.example.com`, with a
    /// port only where it needs one.
    #[serde(default)]
    name: Option<String>,
}

/// Sets Bosh's address, for the owner alone. The same address the same
/// way changes nothing and keeps the checks; another clears them. Passkeys
/// belong to it, unless the owner chose another address for them; those
/// that would stop working move only from the address before.
#[utoipa::path(
    put,
    path = "/network/address",
    operation_id = "set_address",
    tag = "cast",
    request_body = AddressSet,
    responses(
        (status = 200, description = "Set", body = AddressView),
        (status = 400, description = "The body isn't an address", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not the owner, or administration isn't confirmed", body = ApiError),
        (status = 409, description = "The server's environment sets it", body = ApiError),
        (status = 422, description = "`name` isn't a name", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_address(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    body: Result<Json<AddressSet>, JsonRejection>,
) -> Response {
    let (viewer, away) = take!(changer(&state, &headers).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "address.notSent").into_response();
    };
    let name = match body.way {
        Way::Home => None,
        _ => match body.name.as_deref().and_then(away::name::parse) {
            Some(name) => Some(name),
            None => return invalid("name", i18n::Text::new("address.name")),
        },
    };
    let before = away.address();
    let address = Address { way: body.way, name };
    match away.set(address.clone(), viewer.profile).await {
        Ok(true) => {
            let from = client.address.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
            tracing::info!(
                target: "settings",
                account = %viewer.account,
                from = %from,
                "Bosh's address changed: {address}",
            );
            // Passkeys belong to it by default (accounts.md#passkeys), and a
            // sign-in provider the environment sets comes back to it.
            let before = before.url();
            let why = Follow::Saved { by: viewer.account, before: before.as_deref() };
            state.accounts.boshs_address(address.url().as_deref(), why).await;
        }
        Ok(false) => {}
        Err(err) => return away_error(err),
    }
    view(&state, &away, true, &client).await
}

/// The owner, with administration confirmed, and the address.
async fn changer(state: &AppState, headers: &HeaderMap) -> Result<(Viewer, Away), Box<Response>> {
    let viewer = admin(state, headers).await?;
    if !crate::trusted_proxies::owners(state, &viewer).await? {
        return Err(Box::new(ApiError::new(ErrorCode::Forbidden, "address.ownerOnly").into_response()));
    }
    Ok((viewer, away_of(state)?))
}

fn away_error(err: AwayError) -> Response {
    match err {
        AwayError::NotSet => ApiError::new(ErrorCode::Conflict, "address.notSet").into_response(),
        AwayError::Configured => ApiError::new(ErrorCode::Conflict, "address.setByEnvironment").into_response(),
        AwayError::NotAway => ApiError::new(ErrorCode::Conflict, "address.notAway").into_response(),
        AwayError::Gone => ApiError::new(ErrorCode::Gone, "address.homeCheckGone").into_response(),
        AwayError::Store(err) => internal_error!("address.unreadable", "Bosh's address can't be written: {err}"),
    }
}

/// The owner's first invitation outside, app or phone. This claims a hint
/// only. Opening Settings still requires confirmation.
#[utoipa::path(post, path = "/network/address/offer", operation_id = "offer_address", tag = "cast",
    request_body = away::Occasion,
    responses((status = 200, description = "Show the suggestion", content_type = "application/json", body = bool),
    (status = 400, description = "Unknown occasion", body = ApiError),
    (status = 401, description = "Not signed in", body = ApiError),
    (status = 403, description = "Not the owner", body = ApiError),
    (status = 503, description = "Address unavailable", body = ApiError)),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn offer_address(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<away::Occasion>, JsonRejection>,
) -> Response {
    let viewer = take!(crate::libraries::manager(&state, &headers).await);
    if !take!(crate::trusted_proxies::owners(&state, &viewer).await) {
        return ApiError::new(ErrorCode::Forbidden, "address.ownerOnly").into_response();
    }
    let Ok(Json(occasion)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "address.notSent").into_response();
    };
    let away = take!(away_of(&state));
    match away.offer(occasion).await {
        Ok(show) => Json(show).into_response(),
        Err(err) => away_error(AwayError::Store(err)),
    }
}

pub(crate) async fn daily(
    state: &AppState,
    changed: bool,
    reconciled: &mut Option<Option<i64>>,
) -> Result<(), db::DbError> {
    let Some(away) = state.away.get() else { return Ok(()) };
    let due = away.due(changed);
    if let Some(view) = &due
        && let Some(name) = &view.address.name
    {
        let lookup = resolve(name).await;
        if let Err(err) = away.checked(view, lookup).await {
            tracing::warn!("The daily address check couldn't be saved: {err}");
            return Ok(());
        }
    }
    let Some(since) = away.incident() else { return Ok(()) };
    // Reconcile once at startup, on a new result (including daily repeats),
    // and when clearing the address closes an incident.
    if due.is_none() && *reconciled == Some(since) {
        return Ok(());
    }
    *reconciled = None;
    notifications::alerts::incident(&state.db, state.context.now_ms(), "away_unreachable", uuid::Uuid::nil(), since)
        .await?;
    *reconciled = Some(since);
    Ok(())
}

/// Starting a check from away.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct AwayCheckStart {
    /// Check from a phone even though the name wasn't found, or leads
    /// elsewhere.
    #[serde(default)]
    force: bool,
}

/// Looks `name` up.
async fn resolve(name: &str) -> Lookup {
    let look = |host: String, port| tokio::time::timeout(LOOKUP_WAIT, tokio::net::lookup_host((host, port)));
    match look(away::name::host(name).to_owned(), away::name::port(name)).await {
        Ok(Ok(found)) => Lookup::Found(found.map(|a| a.ip().to_canonical()).collect()),
        // The system says the same of a name that isn't there and of DNS that
        // can't answer, so a name that's always there tells them apart.
        Ok(Err(err)) => match look("example.com.".to_owned(), 0).await {
            Ok(Ok(_)) => Lookup::NotFound,
            _ => {
                tracing::debug!("Bosh's address couldn't be looked up: {err}");
                Lookup::Skipped
            }
        },
        Err(_) => Lookup::Skipped,
    }
}

/// Starts a check from away: the name is looked up, then a check opens for
/// a phone, with its code (in place of any open).
#[utoipa::path(
    post,
    path = "/network/address/away-check",
    operation_id = "start_away_check",
    tag = "cast",
    request_body = AwayCheckStart,
    responses(
        (status = 200, description = "Started, or ended by the lookup", body = AddressView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
        (status = 409, description = "No address is set, or it works at home only", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn start_away_check(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    body: Option<Json<AwayCheckStart>>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let away = take!(away_of(&state));
    let owner = take!(crate::trusted_proxies::owners(&state, &viewer).await);
    let force = body.is_some_and(|Json(body)| body.force);
    let address = away.address();
    let lookup = match (&address.name, force) {
        (Some(name), false) if address.looked_up() => resolve(name).await,
        _ => Lookup::Skipped,
    };
    if let Err(err) = away.start_away(lookup, force).await {
        return away_error(err);
    }
    view(&state, &away, owner, &client).await
}

/// Cancels the check from away open: the last result stands.
#[utoipa::path(
    delete,
    path = "/network/address/away-check",
    operation_id = "cancel_away_check",
    tag = "cast",
    responses(
        (status = 200, description = "Canceled", body = AddressView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn cancel_away_check(State(state): State<AppState>, headers: HeaderMap, client: Client) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let away = take!(away_of(&state));
    let owner = take!(crate::trusted_proxies::owners(&state, &viewer).await);
    away.cancel_away();
    view(&state, &away, owner, &client).await
}

/// Shows the code again, after a phone reached Bosh from home.
#[utoipa::path(
    post,
    path = "/network/address/away-check/again",
    operation_id = "show_away_check_again",
    tag = "cast",
    responses(
        (status = 200, description = "Waiting for a phone again", body = AddressView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn show_again(State(state): State<AppState>, headers: HeaderMap, client: Client) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let away = take!(away_of(&state));
    let owner = take!(crate::trusted_proxies::owners(&state, &viewer).await);
    away.show_again();
    view(&state, &away, owner, &client).await
}

/// What the phone showed.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AwayCheckTold {
    shown: Told,
}

/// Says what the phone showed, when no phone got through: the check ends
/// with that failure.
#[utoipa::path(
    post,
    path = "/network/address/away-check/told",
    operation_id = "tell_away_check",
    tag = "cast",
    request_body = AwayCheckTold,
    responses(
        (status = 200, description = "Ended with that failure", body = AddressView),
        (status = 400, description = "The body isn't what the phone showed", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
        (status = 409, description = "No address is set", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn tell_away_check(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    body: Result<Json<AwayCheckTold>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let away = take!(away_of(&state));
    let owner = take!(crate::trusted_proxies::owners(&state, &viewer).await);
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "address.notSent").into_response();
    };
    if let Err(err) = away.told(body.shown).await {
        return away_error(err);
    }
    view(&state, &away, owner, &client).await
}

/// A check from home, started.
#[derive(Serialize, ToSchema)]
pub(crate) struct HomeCheckStarted {
    /// Its nonce, which finishing it names.
    nonce: String,
    /// What the browser fetches: the signed answer at Bosh's address.
    url: String,
}

/// Starts a check from home: the browser then fetches `url` and says
/// whether it opened. Refused for a browser away from home.
#[utoipa::path(
    post,
    path = "/network/address/home-check",
    operation_id = "start_home_check",
    tag = "cast",
    responses(
        (status = 200, description = "Started", body = HomeCheckStarted),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
        (status = 409, description = "No address is set, or this browser is away from home", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn start_home_check(State(state): State<AppState>, headers: HeaderMap, client: Client) -> Response {
    take!(admin(&state, &headers).await);
    let away = take!(away_of(&state));
    if browser(&state, &client).at == BrowserAt::Away {
        return ApiError::new(ErrorCode::Conflict, "address.notAtHome").into_response();
    }
    let Some(name) = away.address().name else { return away_error(AwayError::NotSet) };
    match away.start_home(client.gave_none()) {
        Ok(nonce) => {
            let url = format!("https://{name}/.well-known/away-check?nonce={nonce}");
            Json(HomeCheckStarted { nonce, url }).into_response()
        }
        Err(err) => away_error(err),
    }
}

/// How the check from home's browser did.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeCheckDone {
    /// Whether it opened the signed answer at Bosh's address.
    reached: bool,
}

/// Finishes a check from home: how its request arrived, and the devices
/// that came the long way this week.
#[utoipa::path(
    post,
    path = "/network/address/home-check/{nonce}",
    operation_id = "finish_home_check",
    tag = "cast",
    params(("nonce" = String, Path, description = "The check's nonce")),
    request_body = HomeCheckDone,
    responses(
        (status = 200, description = "Done", body = AddressView),
        (status = 400, description = "The body isn't how the browser did", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration isn't confirmed", body = ApiError),
        (status = 410, description = "The check ran out, or the address changed", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn finish_home_check(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    nonce: Result<Path<String>, PathRejection>,
    body: Result<Json<HomeCheckDone>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let away = take!(away_of(&state));
    let owner = take!(crate::trusted_proxies::owners(&state, &viewer).await);
    let (Ok(Path(nonce)), Ok(Json(body))) = (nonce, body) else {
        return ApiError::new(ErrorCode::BadRequest, "address.notSent").into_response();
    };
    if let Err(err) = away.finish_home(&nonce, body.reached).await {
        return away_error(err);
    }
    view(&state, &away, owner, &client).await
}

/// How a request at Bosh's address arrived, for the check from home.
pub(crate) fn arrival(state: &AppState, client: &Client) -> Arrival {
    let peer = client.peer();
    let forwarded_unnamed = client.forwarded_unnamed();
    let untrusted = peer.filter(|ip| forwarded_unnamed && (proxies::nearby(*ip) || on_lan(state, *ip)));
    let home = crate::places::home(state);
    let network = match client.address {
        _ if client.path_home == Some(true) => ArrivalNetwork::Home,
        Some(ip) if addresses::tailscale(ip) => ArrivalNetwork::Tailscale,
        Some(ip) if places::network::at_home(ip, &home) => ArrivalNetwork::Home,
        Some(ip) if !proxies::nearby(ip) => ArrivalNetwork::Public,
        _ => ArrivalNetwork::Private,
    };
    let learnable = client.address.is_some_and(|ip| ip != proxies::UNKNOWN_CLIENT) && !forwarded_unnamed;
    Arrival { client: client.address, via: client.via, untrusted, silent: client.gave_none(), network, learnable }
}

/// The host a request asked for: a named proxy's word for it, else its own.
pub(crate) fn host_asked(client: &Client, headers: &HeaderMap) -> Option<String> {
    client.host.clone().or_else(|| headers.get(header::HOST).and_then(|h| h.to_str().ok()).map(str::to_owned))
}

/// Notes a device that reached Bosh's address from one of the home's
/// public addresses: it came the long way (remote.md#from-home). A
/// Jellyfin app by the device it names, a browser as History names it.
/// And sets an earlier pass from away aside once a trusted proxy there
/// gives no address (remote.md#through-a-trusted-proxy-that-sends-no-address).
pub(crate) async fn note_arrivals(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if let Some(away) = state.away.get()
        && let Some(client) = request.extensions().get::<Client>().filter(|client| client.gave_none().is_some())
        && away.old_pass_stands()
        && host_asked(client, request.headers()).is_some_and(|host| away.address().is(&host))
        && let Err(err) = away.doubt_old_pass().await
    {
        tracing::warn!("an earlier check from away can't be set aside: {err}");
    }
    if let Some(away) = state.away.get()
        // The check from home's own request is its report, not a device's.
        && request.uri().path() != "/.well-known/away-check"
        && let Some(ip) = request.extensions().get::<Client>().and_then(|c| c.address)
        && away.is_home_public(ip)
    {
        let client = Client::of_request(request.extensions());
        let headers = request.headers();
        if host_asked(&client, headers).is_some_and(|host| away.address().is(&host))
            && away.long_way_due(requester(ip, headers))
        {
            let device = match jellyfin_device(headers) {
                Some(device) => device,
                None => crate::history::browser_name(&state, headers).await,
            };
            away.note_long_way(device);
        }
    }
    next.run(request).await
}

/// A requester the long way, as a key: its address and how it names
/// itself (a Jellyfin app's header, else the browser's agent).
fn requester(ip: IpAddr, headers: &HeaderMap) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ip.hash(&mut hasher);
    for name in [header::AUTHORIZATION.as_str(), "x-emby-authorization", header::USER_AGENT.as_str()] {
        headers.get(name).map(HeaderValue::as_bytes).hash(&mut hasher);
    }
    hasher.finish()
}

/// The device a Jellyfin app names in its authorization header
/// (`MediaBrowser Client="…", Device="Living room TV", …`).
fn jellyfin_device(headers: &HeaderMap) -> Option<String> {
    [header::AUTHORIZATION.as_str(), "x-emby-authorization"].into_iter().find_map(|name| {
        let value = headers.get(name)?.to_str().ok()?;
        let (_, rest) = value.split_once("Device=\"")?;
        let (device, _) = rest.split_once('"')?;
        // Jellyfin uses form escaping, including + for a space. Keep
        // literal ampersands inside this single value.
        let field = format!("device={}", device.replace('&', "%26"));
        let (_, decoded) = url::form_urlencoded::parse(field.as_bytes()).next()?;
        let device = decoded.trim();
        (!device.is_empty()).then(|| device.chars().take(60).collect())
    })
}

/// Whether `ip` is on the server's own home network: one of its own
/// networks but its containers' bridges, or one of the home's public
/// addresses. Not every address counted as home: a container bridge's
/// gateway, which outside connections may come from, isn't.
pub(crate) fn on_lan(state: &AppState, ip: IpAddr) -> bool {
    let home = crate::places::home(state);
    !home.bridged
        && home.subnets.iter().any(|s| s.contains(ip))
        && !home.bridges.iter().any(|b| b.contains(ip))
        && !ip.is_loopback()
        && !home.is_own(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_on_this_network_is_told_where_the_server_is_on_it() {
        // A container's on a bridge and on macvlan: both read as a bridge's.
        let own: Vec<IpAddr> = vec!["172.18.0.2".parse().unwrap(), "192.168.0.2".parse().unwrap()];
        let subnets = own.iter().zip([16, 20]).map(|(ip, prefix)| places::Subnet { address: *ip, prefix }).collect();
        let behind = vec![own[0]];
        let home = places::Home { subnets, own, bridged: true, behind, ..places::Home::default() };
        assert_eq!(own_address(&home), Some(home.own[1]));
        let bridge = places::Home { behind: home.own.clone(), cut_off: true, ..home };
        assert_eq!(own_address(&bridge), None);
    }

    #[test]
    fn a_jellyfin_apps_device_is_read_from_its_header() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-emby-authorization",
            r#"MediaBrowser Client="Infuse", Device="Living%20room%20TV", DeviceId="x", Version="8""#.parse().unwrap(),
        );
        assert_eq!(jellyfin_device(&headers).as_deref(), Some("Living room TV"));
        assert_eq!(jellyfin_device(&HeaderMap::new()), None);
    }
}
