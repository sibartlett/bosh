//! Passkeys ([api.md](../../../specs/api.md#signing-in),
//! [accounts.md](../../../specs/accounts.md#passkeys)): signing in with one
//! by itself, a challenge for confirming it's the person, and the account's
//! own list.
//!
//! Challenges and answers are WebAuthn's JSON as browsers take and give
//! them (`navigator.credentials.create` and `get`, with their binary fields
//! as base64url), passed through as objects.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use accounts::passkeys::{OwnPasskeys, PasskeyView};

use crate::AppState;
use crate::auth::{PeerAddress, device, error, session, signed_in};
use crate::error::ApiError;

/// A challenge for signing in with a passkey by itself.
#[derive(Serialize, ToSchema)]
pub(crate) struct SignInChallengeView {
    /// Given back with the answer.
    id: String,
    /// The options for `navigator.credentials.get`: with `mediation`
    /// `conditional`, for offering passkeys as the name field is focused;
    /// a button leaves `mediation` out.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    options: serde_json::Value,
}

/// A challenge for signing in with a passkey by itself, from the sign-in
/// page's button, or offered as its name field is focused. It waits 5
/// minutes, for one answer.
#[utoipa::path(
    post,
    path = "/auth/passkey/challenge",
    operation_id = "passkey_sign_in_challenge",
    tag = "auth",
    responses(
        (status = 200, description = "The challenge", body = SignInChallengeView),
        (status = 409, description = "`passkeys_not_set_up`: the owner hasn't chosen where passkeys belong", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in_challenge(State(state): State<AppState>) -> Response {
    match state.accounts.begin_passkey_sign_in().await {
        Ok(challenge) => Json(SignInChallengeView { id: challenge.id, options: challenge.options }).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PasskeySignInRequest {
    /// The challenge's id.
    id: String,
    /// The browser's answer (`PublicKeyCredential`, as JSON).
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    credential: serde_json::Value,
}

/// Signs in with a passkey by itself, as its account's main profile: both
/// steps at once, and administration confirmed. Passkeys sign in whether
/// or not password sign-in is on, and whether or not two-step is.
#[utoipa::path(
    post,
    path = "/auth/passkey",
    operation_id = "passkey_sign_in",
    tag = "auth",
    request_body = PasskeySignInRequest,
    responses(
        (status = 200, description = "Signed in; the session cookie is set", body = crate::auth::MeInfo),
        (status = 409, description = "`passkeys_not_set_up`", body = ApiError),
        (status = 422, description = "`passkey_refused`: `gone` (ask for another challenge), `unknown` (no passkey here), or `failed`", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<PasskeySignInRequest>,
) -> Response {
    let device = device(&headers, address);
    match state.accounts.passkey_sign_in(&request.id, &request.credential, &device).await {
        Ok(done) => signed_in(&state, &headers, device.address, done).await,
        Err(err) => error(err),
    }
}

/// A challenge for one of the account's passkeys, to confirm it's the
/// person in this session: confirming for administration
/// (`POST /auth/confirm`), the second step of the account's own changes,
/// and turning two-step on with passkeys. The options for
/// `navigator.credentials.get`; it waits 5 minutes, for one answer.
#[utoipa::path(
    post,
    path = "/account/passkeys/challenge",
    operation_id = "own_passkey_challenge",
    tag = "household",
    responses(
        (status = 200, description = "The options for the browser", body = Object),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 409, description = "`no_passkeys`, or `passkeys_not_set_up`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own_challenge(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.begin_own_passkey(&viewer).await {
        Ok(options) => Json(options).into_response(),
        Err(err) => error(err),
    }
}

/// One of the account's passkeys.
#[derive(Serialize, ToSchema)]
pub(crate) struct PasskeyInfo {
    id: Uuid,
    name: String,
    added: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used: Option<String>,
    /// The name it was made at.
    made_at: String,
    /// It's made at the name passkeys belong to now, so it signs in.
    /// Otherwise it works nowhere, and can only be removed.
    works: bool,
    /// It signed in this session.
    here: bool,
}

impl From<PasskeyView> for PasskeyInfo {
    fn from(p: PasskeyView) -> Self {
        Self {
            id: p.id,
            name: p.name,
            added: context::time::rfc3339(p.added),
            last_used: p.last_used.map(context::time::rfc3339),
            made_at: p.made_at,
            works: p.works,
            here: p.here,
        }
    }
}

/// The account's passkeys, and where they work.
#[derive(Serialize, ToSchema)]
pub(crate) struct OwnPasskeysView {
    passkeys: Vec<PasskeyInfo>,
    /// The most an account has.
    at_most: i64,
    /// Where passkeys belong: the address they're made and used at. Left
    /// out until the owner chooses.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    /// Its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

impl From<OwnPasskeys> for OwnPasskeysView {
    fn from(own: OwnPasskeys) -> Self {
        let (address, name) = own.place.map(|p| (p.address, p.name)).unzip();
        Self {
            passkeys: own.passkeys.into_iter().map(PasskeyInfo::from).collect(),
            at_most: accounts::passkeys::PASSKEYS_AT_MOST,
            address,
            name,
        }
    }
}

/// The account's passkeys: the main profile's.
#[utoipa::path(
    get,
    path = "/account/passkeys",
    operation_id = "get_own_passkeys",
    tag = "household",
    responses(
        (status = 200, description = "The account's passkeys", body = OwnPasskeysView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn own(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.own_passkeys(&viewer).await {
        Ok(own) => Json(OwnPasskeysView::from(own)).into_response(),
        Err(err) => error(err),
    }
}

/// The password, and the second step where two-step is on.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddingRequest {
    /// The account's password: not asked of a session that must set
    /// two-step up first, which gave it just now.
    #[serde(default)]
    password: Option<String>,
    /// The second step where two-step is on: a code from the app, or a
    /// recovery code.
    #[serde(default)]
    code: Option<String>,
    /// Or one of the account's passkeys, answering the challenge of
    /// `POST /account/passkeys/challenge`.
    #[serde(default)]
    #[schema(value_type = Option<std::collections::HashMap<String, serde_json::Value>>)]
    passkey: Option<serde_json::Value>,
}

/// Starts adding a passkey: the options for `navigator.credentials.create`.
/// It takes the password, and the second step where two-step is on. The
/// answer (`POST /account/passkeys`) comes within 5 minutes, from this
/// session.
#[utoipa::path(
    post,
    path = "/account/passkeys/options",
    operation_id = "begin_adding_passkey",
    tag = "household",
    request_body = AddingRequest,
    responses(
        (status = 200, description = "The options for the browser", body = Object),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`too_many_passkeys`, `no_password` (the account signs in through its provider), or `passkeys_not_set_up`", body = ApiError),
        (status = 422, description = "`wrong_password`, `wrong_code` or `passkey_refused`", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn begin_adding(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<AddingRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    let given = crate::two_step::given(request.code.as_deref(), request.passkey.as_ref(), viewer.session);
    match state.accounts.begin_adding_passkey(&viewer, request.password.as_deref(), given, &device).await {
        Ok(options) => Json(options).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddRequest {
    /// The browser's answer (`PublicKeyCredential` from
    /// `navigator.credentials.create`, as JSON).
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    credential: serde_json::Value,
    /// Its name: this browser and system ("Chrome on a Mac") until the
    /// person names it.
    name: String,
}

/// A passkey added.
#[derive(Serialize, ToSchema)]
pub(crate) struct PasskeyAddedView {
    passkey: PasskeyInfo,
    /// Adding it turned two-step sign-in on (the server requires it, and
    /// the account was setting it up): its ten recovery codes, shown once.
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_codes: Option<Vec<String>>,
}

/// Finishes adding a passkey with the browser's answer.
#[utoipa::path(
    post,
    path = "/account/passkeys",
    operation_id = "add_passkey",
    tag = "household",
    request_body = AddRequest,
    responses(
        (status = 200, description = "Added", body = PasskeyAddedView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`too_many_passkeys`, `passkey_added`, or `passkeys_not_set_up`", body = ApiError),
        (status = 422, description = "`passkey_refused` (`gone`: start again), or the name", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<AddRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.add_passkey(&viewer, &request.credential, &request.name).await {
        Ok(added) => Json(PasskeyAddedView { passkey: added.passkey.into(), recovery_codes: added.recovery_codes })
            .into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RenameRequest {
    name: String,
}

/// Renames one of the account's passkeys.
#[utoipa::path(
    patch,
    path = "/account/passkeys/{id}",
    operation_id = "rename_passkey",
    tag = "household",
    params(("id" = Uuid, Path, description = "The passkey")),
    request_body = RenameRequest,
    responses(
        (status = 204, description = "Renamed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 404, description = "No such passkey of the account's", body = ApiError),
        (status = 422, description = "The name", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn rename(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<RenameRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.rename_passkey(&viewer, id, &request.name).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => error(err),
    }
}

/// A passkey removed.
#[derive(Serialize, ToSchema)]
pub(crate) struct PasskeyRemovedView {
    /// It was the last second step of an account whose two-step had only
    /// passkeys, so two-step went off with it (its recovery codes too).
    two_step_off: bool,
}

/// Removes one of the account's passkeys. The last that works, where
/// passkeys are the account's only second step, turns two-step off too, or
/// is refused while two-step is required.
#[utoipa::path(
    delete,
    path = "/account/passkeys/{id}",
    operation_id = "remove_passkey",
    tag = "household",
    params(("id" = Uuid, Path, description = "The passkey")),
    responses(
        (status = 200, description = "Removed", body = PasskeyRemovedView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 404, description = "No such passkey of the account's", body = ApiError),
        (status = 409, description = "`last_second_step`: two-step is required, and it's the account's only second step", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.remove_passkey(&viewer, id).await {
        Ok(two_step_off) => Json(PasskeyRemovedView { two_step_off }).into_response(),
        Err(err) => error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TurnOnRequest {
    /// The account's password: not asked of a session that must set
    /// two-step up first.
    #[serde(default)]
    password: Option<String>,
    /// One of the account's passkeys, answering the challenge of
    /// `POST /account/passkeys/challenge`, to check it works.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    passkey: serde_json::Value,
}

/// Recovery codes, shown once.
#[derive(Serialize, ToSchema)]
pub(crate) struct TurnedOnView {
    /// Ten codes, each signing in once in place of a passkey.
    recovery_codes: Vec<String>,
}

/// Turns two-step sign-in on with the account's passkeys as its second
/// step, and no authenticator app: with the password, and one of them.
/// Ten recovery codes come with it.
#[utoipa::path(
    post,
    path = "/account/two-step/passkeys",
    operation_id = "turn_on_two_step_with_passkeys",
    tag = "household",
    request_body = TurnOnRequest,
    responses(
        (status = 200, description = "On", body = TurnedOnView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Another profile than the main one", body = ApiError),
        (status = 409, description = "`two_step_on`, or `passkeys_not_set_up`", body = ApiError),
        (status = 422, description = "`wrong_password`, or `passkey_refused`", body = ApiError),
        (status = 429, description = "Too many attempts; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn turn_on(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<TurnOnRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let device = device(&headers, address);
    match state.accounts.turn_on_with_passkeys(&viewer, request.password.as_deref(), &request.passkey, &device).await {
        Ok(recovery_codes) => Json(TurnedOnView { recovery_codes }).into_response(),
        Err(err) => error(err),
    }
}
