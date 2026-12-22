//! Places for addresses ([ops.md](../../../specs/ops.md#places-for-addresses)):
//! the place answers carry beside an address, and Settings → Network's
//! switch and state, for administrators. A place is looked up when an
//! answer is made, never stored, and only where the answer already
//! carries the address.

use std::net::IpAddr;
use std::sync::{Arc, LazyLock};

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use places::{Place, Places, PlacesError, Source};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, admin_watching};

/// What a place is.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlaceKind {
    /// The server's own network, this computer, or a link-local address.
    Home,
    /// A private network that isn't the home's (`network` names Tailscale's).
    Private,
    /// A country, from the list.
    Country,
    /// No list, or an address the list hasn't: "Away from home".
    None,
}

/// The credit a list's maker asks for on each page that shows its places.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlacesByView {
    /// Its words: "IP Geolocation by DB-IP".
    text: String,
    /// Its link, where it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
}

/// Where an address is.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlaceView {
    kind: PlaceKind,
    /// `tailscale`, for a private address in Tailscale's range.
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<&'static str>,
    /// The country, as an ISO 3166 code; the client names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    country: Option<String>,
    /// With a country: the list's credit, for the foot of the page.
    #[serde(skip_serializing_if = "Option::is_none")]
    places_by: Option<PlacesByView>,
}

impl From<Place> for PlaceView {
    fn from(place: Place) -> Self {
        let (kind, network, country, places_by) = match place {
            Place::Home => (PlaceKind::Home, None, None, None),
            Place::Private => (PlaceKind::Private, None, None, None),
            Place::Tailscale => (PlaceKind::Private, Some("tailscale"), None, None),
            Place::Country { code, by } => (
                PlaceKind::Country,
                None,
                Some(code),
                Some(PlacesByView { text: by.text.clone(), link: by.link.clone() }),
            ),
            Place::None => (PlaceKind::None, None, None, None),
        };
        Self { kind, network, country, places_by }
    }
}

/// The networks this computer is on, for a server made without places
/// (tests): read once.
static HOME: LazyLock<places::Home> = LazyLock::new(places::Home::of_this_computer);

/// The server's networks, as places reads them.
pub(crate) fn home(state: &AppState) -> Arc<places::Home> {
    match state.places.get() {
        Some(places) => places.home(),
        None => Arc::new(HOME.clone()),
    }
}

/// The place of `ip`, for a request that reached the server by
/// `path_home`: a proxy nobody named has its clients' places under its
/// own address, so it's none, and a tailnet device straight from the home
/// network is at home.
pub(crate) fn place_of_ip(state: &AppState, path_home: Option<bool>, ip: IpAddr) -> PlaceView {
    match (path_home, state.places.get()) {
        (Some(true), _) => Place::Home.into(),
        (Some(false), _) => Place::None.into(),
        (None, Some(places)) => places.place(ip).into(),
        (None, None) => places::place_in(ip, &HOME, None).into(),
    }
}

/// The place of an address as answers keep it, with how it reached the
/// server; none for an empty or unreadable one.
pub(crate) fn place_of(state: &AppState, path_home: Option<bool>, address: &str) -> Option<PlaceView> {
    places::parse_address(address).map(|ip| place_of_ip(state, path_home, ip))
}

/// Who made the list.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ListMaker {
    Dbip,
    Geolite2,
    Other,
}

/// The list in use.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlacesListView {
    maker: ListMaker,
    /// Another maker's list, by its own description.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Its month, `2026-12`: the downloaded one's, or a file's by when it
    /// was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    month: Option<String>,
    places_by: PlacesByView,
}

/// What the list is doing.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlacesStateKind {
    Off,
    /// On its way: no list yet.
    Downloading,
    Ready,
    /// Downloads failed, and there's no list.
    Failed,
    /// More than two months old, as updates failed; places still come from it.
    Stale,
    /// A file is chosen, with no path yet.
    Waiting,
    /// The file can't be used (`file_problem` says why).
    Unreadable,
}

/// A download under way.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlacesDownloadView {
    /// The month's list it fetches.
    month: String,
    /// Bytes so far.
    got: u64,
    /// Bytes in all, when the answer said.
    #[serde(skip_serializing_if = "Option::is_none")]
    of: Option<u64>,
}

/// Places for addresses: on or off, where the list comes from, and its state.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlacesView {
    on: bool,
    /// `dbip`, DB-IP's list downloaded each month, or `file`, one on the server.
    source: &'static str,
    /// The file's path, with `file`.
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    /// The config file sets the file (`places_file`): it's changed there.
    file_from_config: bool,
    state: PlacesStateKind,
    /// While downloading.
    #[serde(skip_serializing_if = "Option::is_none")]
    download: Option<PlacesDownloadView>,
    /// Why the file can't be used: `notAllowed` (an absolute path to a
    /// `.mmdb` file), `missing`, `notAList` or `tooLarge`.
    #[serde(skip_serializing_if = "Option::is_none")]
    file_problem: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    list: Option<PlacesListView>,
    /// When the list was downloaded, or the file read.
    #[serde(skip_serializing_if = "Option::is_none")]
    updated: Option<String>,
    /// Since when downloads have failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    failing_since: Option<String>,
    /// Why the last download failed: `unreachable`, `answer`, `notAList`,
    /// `tooLarge` or `notSaved`.
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<String>,
    /// When the download is tried next, while one waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_try: Option<String>,
}

impl From<places::Status> for PlacesView {
    fn from(s: places::Status) -> Self {
        let (state, download, file_problem) = match s.state {
            places::State::Off => (PlacesStateKind::Off, None, None),
            places::State::Downloading(p) => (
                PlacesStateKind::Downloading,
                p.map(|p| PlacesDownloadView { month: p.month.to_string(), got: p.got, of: p.of }),
                None,
            ),
            places::State::Ready => (PlacesStateKind::Ready, None, None),
            places::State::Failed => (PlacesStateKind::Failed, None, None),
            places::State::Stale => (PlacesStateKind::Stale, None, None),
            places::State::Waiting => (PlacesStateKind::Waiting, None, None),
            places::State::Unreadable(problem) => (PlacesStateKind::Unreadable, None, Some(problem.word())),
        };
        let list = s.list.map(|l| PlacesListView {
            maker: match l.maker {
                places::Maker::DbIp => ListMaker::Dbip,
                places::Maker::GeoLite2 => ListMaker::Geolite2,
                places::Maker::Other(_) => ListMaker::Other,
            },
            name: match l.maker {
                places::Maker::Other(name) => Some(name),
                _ => None,
            },
            month: l.month.map(|m| m.to_string()),
            places_by: PlacesByView { text: l.credit.text.clone(), link: l.credit.link.clone() },
        });
        Self {
            on: s.on,
            source: s.source.word(),
            file: s.file,
            file_from_config: s.file_from_config,
            state,
            download,
            file_problem,
            list,
            updated: s.updated.map(rfc3339),
            failing_since: s.failing_since.map(rfc3339),
            failure: s.failure,
            next_try: s.next_try.map(rfc3339),
        }
    }
}

/// What changes; a field not sent stays.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlacesChange {
    /// Off deletes the downloaded list, and places go at once.
    on: Option<bool>,
    /// `dbip` or `file`.
    source: Option<String>,
    /// The file's path on the server: absolute, to a `.mmdb` file.
    file: Option<String>,
}

/// The longest path taken.
const PATH_AT_MOST: usize = 4096;

async fn places(state: &AppState, headers: &HeaderMap) -> Result<Places, Box<Response>> {
    admin(state, headers).await?;
    kept(state)
}

fn kept(state: &AppState) -> Result<Places, Box<Response>> {
    state
        .places
        .get()
        .cloned()
        .ok_or_else(|| Box::new(ApiError::new(ErrorCode::Unavailable, "addressPlaces.unavailable").into_response()))
}

fn places_error(err: PlacesError) -> Response {
    match err {
        PlacesError::SetInConfig => ApiError::new(ErrorCode::BadRequest, "addressPlaces.setInConfig").into_response(),
        PlacesError::Db(err) => {
            tracing::error!("places' settings can't be read or written: {err}");
            ApiError::new(ErrorCode::Internal, "addressPlaces.unreadable").into_response()
        }
    }
}

/// Places for addresses: whether they're on, the list, and its state.
#[utoipa::path(
    get,
    path = "/network/places",
    operation_id = "get_places",
    tag = "cast",
    responses(
        (status = 200, description = "The settings and state", body = PlacesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 503, description = "Places aren't ready yet, as the server starts (`addressPlaces.unavailable`)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_places(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Settings asks again by itself while a list downloads.
    take!(admin_watching(&state, &headers).await);
    Json(PlacesView::from(take!(kept(&state)).status())).into_response()
}

/// Turns places on or off, or chooses the list: DB-IP's, downloaded from
/// db-ip.com each month, or a file on the server, read before this
/// answers. Off deletes the downloaded list.
#[utoipa::path(
    patch,
    path = "/network/places",
    operation_id = "change_places",
    tag = "cast",
    request_body = PlacesChange,
    responses(
        (status = 200, description = "Saved", body = PlacesView),
        (status = 400, description = "The body isn't settings, or the config file sets the file (`addressPlaces.setInConfig`)", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 503, description = "Places aren't ready yet, as the server starts (`addressPlaces.unavailable`)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_places(
    State(state): State<AppState>,
    headers: HeaderMap,
    change: Result<Json<PlacesChange>, JsonRejection>,
) -> Response {
    let places = take!(places(&state, &headers).await);
    let Ok(Json(change)) = change else {
        return ApiError::new(ErrorCode::BadRequest, "addressPlaces.notSettings").into_response();
    };
    let source = match change.source.as_deref() {
        None => None,
        Some(word) => match Source::parse(word) {
            Some(source) => Some(source),
            None => return ApiError::new(ErrorCode::BadRequest, "addressPlaces.notSettings").into_response(),
        },
    };
    if change.file.as_ref().is_some_and(|f| f.len() > PATH_AT_MOST || f.contains('\0')) {
        return ApiError::new(ErrorCode::BadRequest, "addressPlaces.notSettings").into_response();
    }
    match places.change(places::Change { on: change.on, source, file: change.file }).await {
        Ok(status) => Json(PlacesView::from(status)).into_response(),
        Err(err) => places_error(err),
    }
}

/// Try now: downloads DB-IP's list at once, or reads the file again.
#[utoipa::path(
    post,
    path = "/network/places/update",
    operation_id = "update_places",
    tag = "cast",
    responses(
        (status = 200, description = "Asked: the state now", body = PlacesView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 503, description = "Places aren't ready yet, as the server starts (`addressPlaces.unavailable`)", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn update_places(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let places = take!(places(&state, &headers).await);
    match places.try_now().await {
        Ok(status) => Json(PlacesView::from(status)).into_response(),
        Err(err) => places_error(err),
    }
}
