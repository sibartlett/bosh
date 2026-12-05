//! A Schedules Direct connection's own screens
//! ([live.md](../../../specs/live.md#schedules-direct)), for
//! administrators: the account and its lineups, finding lineups by country
//! and postal code, adding and removing them on the account, and the
//! stations they have, for matching to the tuners' channels.
//!
//! What the service refuses (a postal code, a lineup the account is full
//! for, the day's changes used, a lapsed account) answers 422 with
//! `details.reason`, a key the client words; the service busy or out of
//! reach answers 503 with it too.

use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use schedulesdirect::{Lineups, LineupsError, lineups_of};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};

/// The connection's lineups, after checking the viewer is an administrator
/// and the connection is Schedules Direct's, and open.
async fn lineups(
    state: &AppState,
    headers: &HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Arc<Lineups>, Box<Response>> {
    crate::libraries::admin(state, headers).await?;
    let Ok(Path(id)) = id else {
        return Err(Box::new(ApiError::not_found().into_response()));
    };
    match state.connections.store().get(id).await {
        Ok(Some(info)) if info.integration == "schedulesdirect" => {}
        Ok(_) => return Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => {
            tracing::error!("the connections can't be read: {err}");
            return Err(Box::new(ApiError::new(ErrorCode::Internal, "connections.unreadable").into_response()));
        }
    }
    match state.connections.get(id).as_deref().and_then(lineups_of) {
        Some(lineups) => Ok(lineups),
        // Saved, but not open: its health says why.
        None => {
            Err(Box::new(ApiError::new(ErrorCode::Unavailable, "connections.schedulesDirect.notOpen").into_response()))
        }
    }
}

fn failed(err: &LineupsError) -> Response {
    let mut details = serde_json::json!({ "reason": err.reason().key });
    if !err.reason().values.is_empty() {
        details["reason_values"] = serde_json::json!(err.reason().values);
    }
    let (code, message) = match err {
        LineupsError::Refused(_) => (ErrorCode::Invalid, "connections.schedulesDirect.refused"),
        LineupsError::Unavailable(_) => (ErrorCode::Unavailable, "connections.schedulesDirect.unavailable"),
    };
    ApiError::new(code, message).with_details(details).into_response()
}

/// A lineup on the account.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdLineup {
    /// "USA-IL57303-X".
    id: String,
    name: Option<String>,
    /// "Antenna", "Cable", "Satellite"…
    transport: Option<String>,
    location: Option<String>,
}

/// The Schedules Direct account.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdAccount {
    /// When the account ends, in UTC: "2027-03-01".
    expires: Option<String>,
    /// It has ended: the guide runs out after the days it has.
    lapsed: bool,
    /// The lineups the account may have (4, unless its support raised it).
    max_lineups: Option<u32>,
    lineups: Vec<SdLineup>,
}

/// The account, and the lineups on it.
#[utoipa::path(
    get,
    path = "/connections/{id}/schedules-direct",
    operation_id = "get_schedules_direct_account",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Schedules Direct connection's id")),
    responses(
        (status = 200, description = "The account", body = SdAccount),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Schedules Direct connection", body = ApiError),
        (status = 422, description = "The service refused the account; `details.reason` says why, as a key the client words", body = ApiError),
        (status = 503, description = "The connection isn't open, or the service can't be reached; `details.reason` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn account(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let lineups = match self::lineups(&state, &headers, id).await {
        Ok(lineups) => lineups,
        Err(response) => return *response,
    };
    let status = match lineups.account().await {
        Ok(status) => status,
        Err(err) => return failed(&err),
    };
    let chosen = match lineups.chosen().await {
        Ok(chosen) => chosen,
        Err(err) => return failed(&err),
    };
    let now = state.context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    let lapsed = status.lapsed(i64::try_from(now).unwrap_or(i64::MAX));
    Json(SdAccount {
        expires: status.expires.map(|e| e.date),
        lapsed,
        max_lineups: status.max_lineups,
        lineups: chosen
            .into_iter()
            .map(|l| SdLineup { id: l.id, name: l.name, transport: l.transport, location: l.location })
            .collect(),
    })
    .into_response()
}

/// A country Schedules Direct has lineups for.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdCountry {
    /// ISO 3166-1 alpha-3, as the service takes it: "USA".
    code: String,
    name: String,
    /// The service's region: "North America".
    region: String,
    /// A postal code as the country writes them, to show.
    postal_code_example: Option<String>,
    /// The whole country has one lineup list: no postal code is asked for.
    one_postal_code: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SdCountryList {
    items: Vec<SdCountry>,
}

/// The countries Schedules Direct has lineups for, by name.
#[utoipa::path(
    get,
    path = "/connections/{id}/schedules-direct/countries",
    operation_id = "list_schedules_direct_countries",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Schedules Direct connection's id")),
    responses(
        (status = 200, description = "The countries", body = SdCountryList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Schedules Direct connection", body = ApiError),
        (status = 422, description = "The service refused the account; `details.reason` says why", body = ApiError),
        (status = 503, description = "The connection isn't open, or the service can't be reached; `details.reason` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn countries(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let lineups = match self::lineups(&state, &headers, id).await {
        Ok(lineups) => lineups,
        Err(response) => return *response,
    };
    match lineups.countries().await {
        Ok(countries) => Json(SdCountryList {
            items: countries
                .into_iter()
                .map(|c| SdCountry {
                    code: c.code,
                    name: c.name,
                    region: c.region,
                    postal_code_example: c.postal_code_example,
                    one_postal_code: c.one_postal_code,
                })
                .collect(),
        })
        .into_response(),
        Err(err) => failed(&err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct HeadendsQuery {
    /// The country, as `countries` gives it: "USA".
    country: String,
    /// The postal code; for a country with one, the one it gives as its
    /// example.
    postal_code: String,
}

/// A lineup a headend has.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdHeadendLineup {
    /// "USA-OTA-60030".
    id: String,
    name: String,
}

/// An antenna area, a cable system or a satellite service, with its
/// lineups.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdHeadend {
    id: String,
    /// "Antenna", "Cable", "Satellite"…
    transport: Option<String>,
    location: Option<String>,
    lineups: Vec<SdHeadendLineup>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SdHeadendList {
    items: Vec<SdHeadend>,
}

/// The headends for a country's postal code, with their lineups.
#[utoipa::path(
    get,
    path = "/connections/{id}/schedules-direct/headends",
    operation_id = "list_schedules_direct_headends",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Schedules Direct connection's id"), HeadendsQuery),
    responses(
        (status = 200, description = "The headends; none for a postal code the service has nothing for", body = SdHeadendList),
        (status = 400, description = "No country or postal code", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Schedules Direct connection", body = ApiError),
        (status = 422, description = "The country or postal code was refused, or the account; `details.reason` says why", body = ApiError),
        (status = 503, description = "The connection isn't open, or the service can't be reached; `details.reason` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn headends(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<HeadendsQuery>, QueryRejection>,
) -> Response {
    let lineups = match self::lineups(&state, &headers, id).await {
        Ok(lineups) => lineups,
        Err(response) => return *response,
    };
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "connections.schedulesDirect.whereMissing").into_response();
    };
    match lineups.headends(&query.country, &query.postal_code).await {
        Ok(headends) => Json(SdHeadendList {
            items: headends
                .into_iter()
                .map(|h| SdHeadend {
                    id: h.id,
                    transport: h.transport,
                    location: h.location,
                    lineups: h.lineups.into_iter().map(|l| SdHeadendLineup { id: l.id, name: l.name }).collect(),
                })
                .collect(),
        })
        .into_response(),
        Err(err) => failed(&err),
    }
}

/// A lineup added to or taken off the account.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdLineupChange {
    /// The changes the account has left today, where the service says.
    changes_remaining: Option<i64>,
}

/// Adds a lineup to the account. Schedules Direct allows a few changes a
/// day, and so many lineups an account; the guide's stations change with
/// it.
#[utoipa::path(
    put,
    path = "/connections/{id}/schedules-direct/lineups/{lineup}",
    operation_id = "add_schedules_direct_lineup",
    tag = "connections",
    params(
        ("id" = Uuid, Path, description = "The Schedules Direct connection's id"),
        ("lineup" = String, Path, description = "The lineup: \"USA-OTA-60030\""),
    ),
    responses(
        (status = 200, description = "Added", body = SdLineupChange),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Schedules Direct connection", body = ApiError),
        (status = 422, description = "The service refused it: `details.reason` says why (`schedulesdirect.lineups_full`, `.lineup_changes_used`, `.lineup_already_added`, `.no_such_lineup`…)", body = ApiError),
        (status = 503, description = "The connection isn't open, or the service can't be reached; `details.reason` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add_lineup(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
) -> Response {
    change(state, headers, path, true).await
}

/// Takes a lineup off the account.
#[utoipa::path(
    delete,
    path = "/connections/{id}/schedules-direct/lineups/{lineup}",
    operation_id = "remove_schedules_direct_lineup",
    tag = "connections",
    params(
        ("id" = Uuid, Path, description = "The Schedules Direct connection's id"),
        ("lineup" = String, Path, description = "The lineup: \"USA-OTA-60030\""),
    ),
    responses(
        (status = 200, description = "Taken off", body = SdLineupChange),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Schedules Direct connection", body = ApiError),
        (status = 422, description = "The service refused it: `details.reason` says why (`schedulesdirect.lineup_changes_used`, `.no_such_lineup`…)", body = ApiError),
        (status = 503, description = "The connection isn't open, or the service can't be reached; `details.reason` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove_lineup(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
) -> Response {
    change(state, headers, path, false).await
}

async fn change(
    state: AppState,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    add: bool,
) -> Response {
    let Ok(Path((id, lineup))) = path else {
        return ApiError::not_found().into_response();
    };
    let lineups = match self::lineups(&state, &headers, Ok(Path(id))).await {
        Ok(lineups) => lineups,
        Err(response) => return *response,
    };
    // In a task of its own: a change the service makes is counted against
    // the account's day whether or not the client waits.
    let changing =
        tokio::spawn(async move { if add { lineups.add(&lineup).await } else { lineups.remove(&lineup).await } });
    match changing.await {
        Ok(Ok(change)) => {
            // The guide's stations changed with it: read them now, not at the
            // next due read, hours away. Only where Live TV runs guide reads.
            if state.live.get().is_some()
                && let Err(err) = state.jobs.queue(live::GUIDE, &id.to_string(), jobs::Class::Waiting, true).await
            {
                tracing::warn!("a guide's read after a lineup change can't be queued: {err}");
            }
            Json(SdLineupChange { changes_remaining: change.changes_remaining }).into_response()
        }
        Ok(Err(err)) => failed(&err),
        Err(err) => {
            tracing::error!("a lineup change failed: {err}");
            ApiError::new(ErrorCode::Internal, "connections.schedulesDirect.unavailable").into_response()
        }
    }
}

/// A station of the account's lineups: a channel of the guide.
#[derive(Serialize, ToSchema)]
pub(crate) struct SdStation {
    /// The service's station id: the guide channel's.
    id: String,
    name: String,
    /// "WLSDT".
    call_sign: Option<String>,
    /// Its numbers in the lineups: "7.1", "507".
    numbers: Vec<String>,
    /// The network it carries: "ABC".
    affiliate: Option<String>,
    logo: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SdStationList {
    items: Vec<SdStation>,
}

/// The stations of the account's lineups, for matching to the tuners'
/// channels.
#[utoipa::path(
    get,
    path = "/connections/{id}/schedules-direct/stations",
    operation_id = "list_schedules_direct_stations",
    tag = "connections",
    params(("id" = Uuid, Path, description = "The Schedules Direct connection's id")),
    responses(
        (status = 200, description = "The stations", body = SdStationList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such Schedules Direct connection", body = ApiError),
        (status = 422, description = "The service refused the account; `details.reason` says why", body = ApiError),
        (status = 503, description = "The connection isn't open, or the service can't be reached; `details.reason` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn stations(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let lineups = match self::lineups(&state, &headers, id).await {
        Ok(lineups) => lineups,
        Err(response) => return *response,
    };
    match lineups.stations().await {
        Ok(stations) => Json(SdStationList {
            items: stations
                .into_iter()
                .map(|s| SdStation {
                    id: s.id.0,
                    name: s.name,
                    call_sign: s.call_sign,
                    numbers: s.numbers,
                    affiliate: s.affiliate,
                    logo: s.logo.map(String::from),
                })
                .collect(),
        })
        .into_response(),
        Err(err) => failed(&err),
    }
}
