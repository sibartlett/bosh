//! Settings → Network, for administrators (casting.md): the casting
//! switch, devices added by address, and AirPlay pairings. A pairing's keys
//! are never in an answer: its device, name and when.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use cast::Casting;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::casting::{NetworkStatus, cast_error, unavailable};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::admin;

/// What changes; a field not sent stays.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NetworkChange {
    /// Casting to the network's devices: off, the server neither looks for
    /// them nor lists, casts to or pairs with one.
    casting: Option<bool>,
}

/// A device added by address.
#[derive(Serialize, ToSchema)]
pub(crate) struct AddedDevice {
    /// The row's id, to forget it by.
    id: Uuid,
    /// Its id among the devices to cast to.
    device: String,
    name: String,
    /// `cast` or `airplay`.
    protocol: &'static str,
    model: Option<String>,
    /// The address and port it answers on.
    address: String,
}

impl AddedDevice {
    fn new(id: Uuid, found: cast::Found) -> Self {
        Self {
            id,
            device: found.key(),
            protocol: found.protocol.word(),
            address: found.address.to_string(),
            name: found.name,
            model: found.model,
        }
    }
}

/// A device to add.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddDevice {
    /// Its IP address on the local network, with a port or not (Google
    /// Cast's 8009, then AirPlay's 7000, are tried).
    address: String,
}

/// An AirPlay pairing.
#[derive(Serialize, ToSchema)]
pub(crate) struct AirPlayPairing {
    /// The id the device announces.
    device_id: String,
    /// Its name when it was paired.
    name: String,
    /// Milliseconds since 1970.
    paired: i64,
}

async fn casting(state: &AppState, headers: &HeaderMap) -> Result<Casting, Box<Response>> {
    admin(state, headers).await?;
    state.casting.get().cloned().ok_or_else(|| Box::new(unavailable()))
}

/// Whether casting is on, and whether devices can reach the server.
#[utoipa::path(
    get,
    path = "/network/settings",
    operation_id = "get_network_settings",
    tag = "cast",
    responses(
        (status = 200, description = "The settings", body = NetworkStatus),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    match casting.status().await {
        Ok(status) => Json(NetworkStatus::from(status)).into_response(),
        Err(err) => cast_error(err),
    }
}

/// Turns casting on or off. Off, the devices found are forgotten and casts
/// playing stop; devices added by address and pairings stay.
#[utoipa::path(
    patch,
    path = "/network/settings",
    operation_id = "change_network_settings",
    tag = "cast",
    request_body = NetworkChange,
    responses(
        (status = 200, description = "Saved", body = NetworkStatus),
        (status = 400, description = "The body isn't settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    change: Result<Json<NetworkChange>, JsonRejection>,
) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    let Ok(Json(change)) = change else {
        return ApiError::new(ErrorCode::BadRequest, "casting.network.notSettings").into_response();
    };
    if let Some(on) = change.casting
        && let Err(err) = casting.set_casting(on).await
    {
        return cast_error(err);
    }
    match casting.status().await {
        Ok(status) => Json(NetworkStatus::from(status)).into_response(),
        Err(err) => cast_error(err),
    }
}

/// The devices added by address.
#[utoipa::path(
    get,
    path = "/network/devices",
    operation_id = "list_added_devices",
    tag = "cast",
    responses(
        (status = 200, description = "The devices", body = Vec<AddedDevice>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list_devices(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    match casting.added().await {
        Ok(added) => {
            Json(added.into_iter().map(|(id, found)| AddedDevice::new(id, found)).collect::<Vec<_>>()).into_response()
        }
        Err(err) => cast_error(err),
    }
}

/// Adds a device by address, for networks mDNS doesn't cross (VLANs, a
/// Docker bridge network): it's kept once it answers as a Google Cast or
/// AirPlay device that shows video.
#[utoipa::path(
    post,
    path = "/network/devices",
    operation_id = "add_device",
    tag = "cast",
    request_body = AddDevice,
    responses(
        (status = 200, description = "Added", body = AddedDevice),
        (status = 400, description = "The body isn't a device", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "Not an address of the local network, or no device answers there", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<AddDevice>, JsonRejection>,
) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "casting.network.notADevice").into_response();
    };
    if body.address.len() > 64 {
        return crate::libraries::invalid("address", "casting.network.tooLong");
    }
    match casting.add(&body.address).await {
        Ok((id, found)) => Json(AddedDevice::new(id, found)).into_response(),
        Err(err) => cast_error(err),
    }
}

/// Forgets a device added by address.
#[utoipa::path(
    delete,
    path = "/network/devices/{id}",
    operation_id = "forget_added_device",
    tag = "cast",
    params(("id" = Uuid, Path, description = "The added device's id")),
    responses(
        (status = 204, description = "Forgotten"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "No such device", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn forget_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = path else { return ApiError::not_found().into_response() };
    match casting.forget_added(id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => cast_error(err),
    }
}

/// The server's AirPlay pairings.
#[utoipa::path(
    get,
    path = "/network/airplay-pairings",
    operation_id = "list_airplay_pairings",
    tag = "cast",
    responses(
        (status = 200, description = "The pairings", body = Vec<AirPlayPairing>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list_pairings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    match casting.pairings().await {
        Ok(pairings) => Json(
            pairings
                .into_iter()
                .map(|p| AirPlayPairing { device_id: p.device_id, name: p.name, paired: p.paired })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(err) => cast_error(err),
    }
}

/// Forgets an AirPlay pairing: the device wants a PIN again, unless it's
/// open to everyone on its network.
#[utoipa::path(
    delete,
    path = "/network/airplay-pairings/{device_id}",
    operation_id = "forget_airplay_pairing",
    tag = "cast",
    params(("device_id" = String, Path, description = "The id the device announces")),
    responses(
        (status = 204, description = "Forgotten"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "No such pairing", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn forget_pairing(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    let casting = match casting(&state, &headers).await {
        Ok(casting) => casting,
        Err(response) => return *response,
    };
    let Ok(Path(device_id)) = path else { return ApiError::not_found().into_response() };
    match casting.forget_pairing(&device_id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => cast_error(err),
    }
}
