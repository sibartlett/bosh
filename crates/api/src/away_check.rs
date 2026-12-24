//! The check from away's public side ([remote.md](../../../specs/remote.md#from-away)):
//! the signed answer at `/.well-known/away-check`, which the phone's page
//! and the check from home fetch, and the routes the phone's page (the web
//! client's `/away-check`, outside sign-in) opens a check with, downloads
//! its 10 MB from and reports through. None takes a sign-in; each is
//! limited per address, and only the check's id (or, for opening, its
//! short code) opens anything.

use std::net::IpAddr;

use away::{Limited, PhoneAt, PhoneRefused, PhoneReport, PhoneStarted};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use proxies::Client;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::AppState;
use crate::address::{arrival, away_of, host_asked, on_lan};
use crate::error::{ApiError, ErrorCode};

/// What the phone downloads to measure the speed: 10 MB.
const DOWNLOAD_BYTES: usize = 10_000_000;
/// Sent in pieces of this size.
const PIECE: usize = 64 * 1024;

/// What the signed answer is asked with.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct SignedAsk {
    /// 1 to 32 characters of base64url's letters.
    nonce: String,
}

/// The signed answer.
#[derive(Serialize, ToSchema)]
pub(crate) struct Signed {
    /// The address signed: the host the request asked for.
    address: String,
    /// Ed25519's signature of `bosh away-check v1`, the address and the
    /// nonce, each on a line, by the server's key; base64url.
    signature: String,
}

fn too_many() -> Response {
    ApiError::new(ErrorCode::TooManyRequests, "awayCheck.tooMany").into_response()
}

/// Whether `client` may ask for `what` again this minute.
fn allowed(state: &AppState, client: &Client, what: Limited) -> bool {
    match (state.away.get(), client.address) {
        (Some(away), Some(ip)) => away.allow(ip, what),
        _ => true,
    }
}

/// The nonce signed by the server's key, with the address the request
/// asked for, so a phone can tell this server answered at that name. Any
/// page may ask for it.
#[utoipa::path(
    get,
    path = "/.well-known/away-check",
    operation_id = "away_check_answer",
    tag = "server",
    params(SignedAsk),
    responses(
        (status = 200, description = "Signed", body = Signed),
        (status = 400, description = "No nonce, or not one taken", body = ApiError),
        (status = 429, description = "Asked too often from this address", body = ApiError),
        (status = 503, description = "Bosh's address isn't available", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn signed(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    ask: Result<Query<SignedAsk>, QueryRejection>,
) -> Response {
    let away = take!(away_of(&state));
    let mut response = match ask {
        Ok(Query(ask)) if away::sign::nonce_ok(&ask.nonce) => {
            if allowed(&state, &client, Limited::Answer) {
                // A check from home names its request by its nonce.
                away.arrived(&ask.nonce, arrival(&state, &client));
                let asked = host_asked(&client, &headers).unwrap_or_default().to_ascii_lowercase();
                // Bosh's address as it's kept, when that's what was asked, so a
                // proxy that drops the port still answers for the name with one.
                let kept = away.address();
                let address = kept.name.clone().filter(|_| kept.is(&asked)).unwrap_or(asked);
                let signature = away.signer().sign(&address, &ask.nonce);
                Json(Signed { address, signature }).into_response()
            } else {
                too_many()
            }
        }
        _ => ApiError::new(ErrorCode::BadRequest, "awayCheck.nonce").into_response(),
    };
    // The check from home fetches it from the page at the address on this network.
    response.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    response
}

/// A check opened by the phone's page.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhoneStart {
    /// The check's id, from the QR code's link, or its short code, typed.
    check: String,
}

/// How a phone's check starts.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PhoneStartResult {
    /// It's to check, with `id`.
    Check,
    /// It's at home: Wi-Fi off, and again.
    AtHome,
    /// It was taken for a device at home, at `seen`: the check is done.
    TakenForHome,
    /// It came through a proxy Bosh doesn't trust, so where it is can't be
    /// told: back to Settings, and again with the same check.
    ThroughProxy,
    /// It came through a proxy that didn't say where it is: the same.
    ProxySilent,
}

/// What the phone's page is told.
#[derive(Serialize, ToSchema)]
pub(crate) struct PhoneStartedView {
    result: PhoneStartResult,
    /// The address checked.
    name: String,
    /// The check's id, to download and report with.
    id: Option<String>,
    /// Where the phone was seen, when it was taken for home.
    seen: Option<String>,
}

fn refused(refused: PhoneRefused) -> Response {
    match refused {
        PhoneRefused::Unknown => ApiError::new(ErrorCode::NotFound, "awayCheck.unknown").into_response(),
        PhoneRefused::Expired => ApiError::new(ErrorCode::Gone, "awayCheck.expired").into_response(),
    }
}

/// Opens a check from the phone's page, by its id or short code: the phone
/// is placed, and told whether to check, to turn Wi-Fi off first, that it
/// was taken for a device at home, or that a proxy hides where it is.
#[utoipa::path(
    post,
    path = "/away-check/start",
    operation_id = "start_phone_check",
    tag = "server",
    request_body = PhoneStart,
    responses(
        (status = 200, description = "Placed", body = PhoneStartedView),
        (status = 400, description = "No check named", body = ApiError),
        (status = 404, description = "No check open has that id or code", body = ApiError),
        (status = 409, description = "The check, opened at a name that isn't Bosh's address: that is `details.name`", body = ApiError),
        (status = 410, description = "That check was used, or ran out", body = ApiError),
        (status = 429, description = "Tried too often from this address", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    client: Client,
    body: Result<Json<PhoneStart>, JsonRejection>,
) -> Response {
    let away = take!(away_of(&state));
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "awayCheck.nonce").into_response();
    };
    if !allowed(&state, &client, Limited::Phone) {
        return too_many();
    }
    // The check is of Bosh's address: a phone at another name for this
    // server, or at its IP address from outside, would pass it untested, so
    // it's sent there. An IP address from nearby is a phone at home (told
    // so below) or a proxy that rewrites the host, which the check finds.
    let host = host_asked(&client, &headers).unwrap_or_default();
    let nearby_ip = ip_host(&host) && client.peer().is_some_and(proxies::nearby);
    if !away.address().is(&host) && !nearby_ip {
        return match away.phone_elsewhere(body.check.trim()) {
            Ok(name) => ApiError::new(ErrorCode::Conflict, "awayCheck.elsewhere")
                .with_details(serde_json::json!({ "name": name }))
                .into_response(),
            Err(err) => refused(err),
        };
    }
    let Some(ip) = client.address else { return refused(PhoneRefused::Unknown) };
    // Through a proxy that hides the phone, one at home looks the same as
    // one away, so neither is said, whatever address the proxy has.
    let at = if client.forwarded_unnamed() {
        PhoneAt::Untrusted(ip)
    } else if let Some(via) = client.gave_none() {
        PhoneAt::Silent(via)
    } else if on_lan(&state, ip) {
        PhoneAt::Lan
    } else if places::network::counts_home(client.path_home, Some(ip), &crate::places::home(&state)) == Some(true) {
        PhoneAt::CountsHome
    } else {
        PhoneAt::Away
    };
    let started = match away.phone_start(body.check.trim(), ip, at).await {
        Ok(started) => started,
        Err(err) => return refused(err),
    };
    // Nobody has signed in here, so the proxy's address is never given.
    let (result, name, id, seen) = match started {
        PhoneStarted::Check { id, name } => (PhoneStartResult::Check, name, Some(id), None),
        PhoneStarted::AtHome { name } => (PhoneStartResult::AtHome, name, None, None),
        PhoneStarted::TakenForHome { name, seen } => (PhoneStartResult::TakenForHome, name, None, Some(seen)),
        PhoneStarted::ThroughProxy { name } => (PhoneStartResult::ThroughProxy, name, None, None),
        PhoneStarted::ProxySilent { name } => (PhoneStartResult::ProxySilent, name, None, None),
    };
    Json(PhoneStartedView { result, name, id, seen: seen.map(|ip| ip.to_string()) }).into_response()
}

/// Whether `host` (with a port or not) is an IP address, not a name.
fn ip_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || host.parse::<std::net::SocketAddr>().is_ok()
        || host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok()
}

/// 10 MB to measure the phone's speed by, only while its check runs.
#[utoipa::path(
    get,
    path = "/away-check/{id}/download",
    operation_id = "away_check_download",
    tag = "server",
    params(("id" = String, Path, description = "The check's id")),
    responses(
        (status = 200, description = "10 MB", content_type = "application/octet-stream"),
        (status = 404, description = "No check runs with that id", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn download(State(state): State<AppState>, id: Result<Path<String>, PathRejection>) -> Response {
    let away = take!(away_of(&state));
    let Ok(Path(id)) = id else { return refused(PhoneRefused::Unknown) };
    if !away.may_download(&id) {
        return refused(PhoneRefused::Unknown);
    }
    // Bytes that don't compress, so a proxy that compresses doesn't make it quick.
    let mut seed = state.context.random().u64() | 1;
    let pieces = (0..DOWNLOAD_BYTES.div_ceil(PIECE)).map(move |n| {
        let size = PIECE.min(DOWNLOAD_BYTES - n * PIECE);
        let mut piece = Vec::with_capacity(size);
        while piece.len() < size {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            piece.extend_from_slice(&seed.to_le_bytes());
        }
        piece.truncate(size);
        Ok::<_, std::convert::Infallible>(Bytes::from(piece))
    });
    let body = Body::from_stream(futures_util::stream::iter(pieces));
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream")),
            (header::CONTENT_LENGTH, HeaderValue::from(DOWNLOAD_BYTES)),
            (header::CONTENT_ENCODING, HeaderValue::from_static("identity")),
        ],
        body,
    )
        .into_response()
}

/// What the phone found.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhoneReportBody {
    /// The signed answer's round trip, in milliseconds.
    round_trip_ms: u32,
    /// The download's speed, in megabits a second.
    mbps: f64,
    /// Whether the signature was this server's; none when the page had no
    /// key to check it with (a typed code).
    #[serde(default)]
    signed: Option<bool>,
    /// Profiles `/Users/Public` listed.
    listed: u32,
}

/// The check's result, as the phone shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct PhoneResult {
    outcome: away::AwayOutcome,
    mbps: Option<f64>,
    enough_for: Option<away::EnoughFor>,
}

/// The phone's report: the check ends, and Settings shows it.
#[utoipa::path(
    post,
    path = "/away-check/{id}/report",
    operation_id = "away_check_report",
    tag = "server",
    params(("id" = String, Path, description = "The check's id")),
    request_body = PhoneReportBody,
    responses(
        (status = 200, description = "Kept", body = PhoneResult),
        (status = 400, description = "Not a report", body = ApiError),
        (status = 404, description = "No check runs with that id", body = ApiError),
        (status = 410, description = "That check was used, or ran out", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn report(
    State(state): State<AppState>,
    id: Result<Path<String>, PathRejection>,
    body: Result<Json<PhoneReportBody>, JsonRejection>,
) -> Response {
    let away = take!(away_of(&state));
    let (Ok(Path(id)), Ok(Json(body))) = (id, body) else {
        return ApiError::new(ErrorCode::BadRequest, "awayCheck.notSent").into_response();
    };
    let found =
        PhoneReport { round_trip_ms: body.round_trip_ms, mbps: body.mbps, signed: body.signed, listed: body.listed };
    match away.phone_report(&id, found).await {
        Ok(report) => Json(PhoneResult {
            outcome: report.outcome,
            enough_for: report.mbps.map(away::enough_for),
            mbps: report.mbps,
        })
        .into_response(),
        Err(err) => refused(err),
    }
}
