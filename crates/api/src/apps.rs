//! Apps and devices ([accounts.md](../../../specs/accounts.md#apps-and-devices)):
//! what's signed in to the account that isn't a browser, and app passwords
//! ([Apps and tools](../../../specs/accounts.md#apps-and-tools)). The
//! account's main profile sees and ends all of the account's; another
//! profile, its own. Only the web client's session reaches these, never a
//! token (accounts.md#scopes): a token can't list or make tokens.

use accounts::app_passwords::{AppPassword, JellyfinApp, SignedInBy};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::error;
use crate::error::ApiError;
use crate::household::on_home_network;
use crate::places::{PlaceView, place_of};

/// A profile something is signed in as.
#[derive(Serialize, ToSchema)]
pub(crate) struct AppProfile {
    id: Uuid,
    name: String,
}

/// How a Jellyfin app signed in.
#[derive(Serialize, ToSchema)]
#[serde(tag = "by", rename_all = "snake_case")]
pub(crate) enum SignedInByView {
    /// The account's name and password.
    Password,
    /// Quick Connect, approved in the web client as a profile ("Quick
    /// Connect, as Alex"); none when that profile was deleted since.
    QuickConnect { approved_by: Option<AppProfile> },
    /// An app password, typed as the password.
    AppPassword { app_password: AppPasswordName },
}

/// Which app password.
#[derive(Serialize, ToSchema)]
pub(crate) struct AppPasswordName {
    id: Uuid,
    name: String,
}

/// A Jellyfin app signed in to the account.
#[derive(Serialize, ToSchema)]
pub(crate) struct JellyfinAppView {
    /// Its sign-in, which ending it names.
    id: Uuid,
    /// As the app names itself ("Infuse"); empty when it didn't say.
    app: String,
    /// As the app names its device ("Living room Apple TV").
    device: String,
    /// The app's version, as it says.
    version: String,
    /// The profile it's signed in as: its Jellyfin user.
    profile: AppProfile,
    signed_in_by: SignedInByView,
    /// Where it signed in from; empty when unknown.
    address: String,
    /// Whether the device counted as home when it signed in.
    home_network: bool,
    /// Where its address is (ops.md#places-for-addresses); none when the
    /// address is unknown.
    place: Option<PlaceView>,
    /// When it signed in.
    created: String,
    last_used: String,
}

/// An app password: never the password, which is shown once as it's made.
#[derive(Serialize, ToSchema)]
pub(crate) struct AppPasswordView {
    id: Uuid,
    /// What it's for ("Home Assistant").
    name: String,
    /// The profile it signs in as.
    profile: AppProfile,
    created: String,
    /// Its last sign-in or its apps' last use; none before it's used.
    last_used: Option<String>,
    /// How many Jellyfin apps it has signed in now.
    apps: i64,
}

/// What's signed in to the account that isn't a browser, as the profile
/// asking sees it. App grants and tool tokens join as they come.
#[derive(Serialize, ToSchema)]
pub(crate) struct AppsView {
    /// Jellyfin apps, most recently used first.
    jellyfin: Vec<JellyfinAppView>,
    /// App passwords, most recently made first.
    app_passwords: Vec<AppPasswordView>,
}

fn jellyfin_view(state: &AppState, home: &places::Home, app: JellyfinApp) -> JellyfinAppView {
    let signed_in_by = match app.signed_in_by {
        SignedInBy::Password => SignedInByView::Password,
        SignedInBy::QuickConnect { approved_by } => {
            SignedInByView::QuickConnect { approved_by: approved_by.map(|(id, name)| AppProfile { id, name }) }
        }
        SignedInBy::AppPassword { id, name } => {
            SignedInByView::AppPassword { app_password: AppPasswordName { id, name } }
        }
    };
    JellyfinAppView {
        id: app.id,
        home_network: on_home_network(home, &app.address, app.path_home),
        place: crate::places::path_place(app.path_home).or_else(|| place_of(state, &app.address)),
        app: app.app,
        device: app.device,
        version: app.version,
        profile: AppProfile { id: app.profile, name: app.profile_name },
        signed_in_by,
        address: app.address,
        created: rfc3339(app.created),
        last_used: rfc3339(app.last_used),
    }
}

fn app_password_view(p: AppPassword) -> AppPasswordView {
    AppPasswordView {
        id: p.id,
        name: p.name,
        profile: AppProfile { id: p.profile, name: p.profile_name },
        created: rfc3339(p.created),
        last_used: p.last_used.map(rfc3339),
        apps: p.apps,
    }
}

/// What's signed in to the account that isn't a browser: all of the
/// account's for its main profile, a profile's own for another.
#[utoipa::path(
    get,
    path = "/account/apps",
    operation_id = "list_account_apps",
    tag = "account",
    responses(
        (status = 200, description = "What's signed in", body = AppsView),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.apps(&viewer).await {
        Ok(apps) => {
            let home = crate::places::home(&state);
            Json(AppsView {
                jellyfin: apps.jellyfin.into_iter().map(|app| jellyfin_view(&state, &home, app)).collect(),
                app_passwords: apps.app_passwords.into_iter().map(app_password_view).collect(),
            })
            .into_response()
        }
        Err(err) => error(err),
    }
}

/// Signs a Jellyfin app out: any of the account's from its main profile,
/// a profile's own from another.
#[utoipa::path(
    delete,
    path = "/account/jellyfin-apps/{id}",
    operation_id = "end_jellyfin_app",
    tag = "account",
    params(("id" = Uuid, Path, description = "The Jellyfin app's sign-in")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`not_yours`: another profile's, and this isn't the main profile", body = ApiError),
        (status = 404, description = "No such Jellyfin app of the account", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn end_jellyfin_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.end_jellyfin_app(&viewer, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

/// A new app password.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewAppPassword {
    /// What it's for ("Home Assistant"): 1 to 64 characters.
    name: String,
}

/// An app password just made, with the password: the only time it's
/// given.
#[derive(Serialize, ToSchema)]
pub(crate) struct MadeAppPasswordView {
    app_password: AppPasswordView,
    /// 24 characters in groups of 4 ("h7qk-m2xp-…"). Typed with the
    /// account's sign-in name in a Jellyfin app, dashes or not.
    password: String,
}

/// Makes an app password for this profile, for an app that asks only for
/// a name and password (accounts.md#apps-and-tools). The password is in
/// this answer alone. At most 25 for a profile.
#[utoipa::path(
    post,
    path = "/account/app-passwords",
    operation_id = "make_app_password",
    tag = "account",
    request_body = NewAppPassword,
    responses(
        (status = 201, description = "Made; the password is shown only now", body = MadeAppPasswordView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "This session was signed out while the request came", body = ApiError),
        (status = 409, description = "`too_many_app_passwords`: the profile has 25", body = ApiError),
        (status = 422, description = "The name can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn make(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<NewAppPassword>,
) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.make_app_password(&viewer, &request.name).await {
        Ok(made) => (
            StatusCode::CREATED,
            Json(MadeAppPasswordView {
                password: made.password.expose().to_owned(),
                app_password: app_password_view(made.app_password),
            }),
        )
            .into_response(),
        Err(err) => error(err),
    }
}

/// Ends an app password, and signs out the Jellyfin apps it signed in:
/// any of the account's from its main profile, a profile's own from
/// another.
#[utoipa::path(
    delete,
    path = "/account/app-passwords/{id}",
    operation_id = "end_app_password",
    tag = "account",
    params(("id" = Uuid, Path, description = "The app password")),
    responses(
        (status = 204, description = "Ended, with its apps"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "`not_yours`: another profile's, and this isn't the main profile", body = ApiError),
        (status = 404, description = "No such app password of the account", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn end(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.end_app_password(&viewer, id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}
