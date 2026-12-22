//! Private account email. Links travel in a URL fragment and a request
//! body, never in a request path, query string or redirect.
use crate::{
    ApiError, AppState,
    auth::{PeerAddress, device, error},
    libraries::invalid,
};
use accounts::email::{Change, Proof};
use axum::{
    Json,
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub(crate) fn optional(value: Option<&str>) -> Result<Option<&str>, Box<Response>> {
    let address = value.map(str::trim).filter(|s| !s.is_empty());
    if address.is_some_and(|s| !smtp::valid_address(s)) {
        return Err(Box::new(invalid("email", "mail.invalid")));
    }
    Ok(address)
}

/// Sends `account` a link to verify `address`, waiting for the outcome.
async fn send(state: &AppState, account: Uuid, address: Option<&str>) {
    if let Some(sending) = start_sending(state, account, account, address) {
        let _ = sending.await;
    }
}

/// Starts sending `account` a link to verify `address`, asked for by
/// `actor`. It finishes, and records the outcome, even if the browser
/// leaves. Making an account doesn't wait for it: a mail server can take
/// a while to answer, or not answer.
pub(crate) fn start_sending(
    state: &AppState,
    actor: Uuid,
    account: Uuid,
    address: Option<&str>,
) -> Option<tokio::task::JoinHandle<()>> {
    let address = address?.to_owned();
    let base = crate::address::address_url(state)?;
    let state = state.clone();
    Some(tokio::spawn(async move {
        if let Err(err) = verification(&state, actor, account, &address, &base).await {
            tracing::warn!(%account, "couldn't record sending a verification link: {err}");
        }
    }))
}

async fn verification(
    state: &AppState,
    actor: Uuid,
    account: Uuid,
    address: &str,
    base: &str,
) -> Result<(), accounts::AccountsError> {
    if !state.mail.configured().await.unwrap_or(false) {
        return Ok(());
    }
    let Some(sending) = state.accounts.verification(account, address).await? else { return Ok(()) };
    let link = format!("{base}/account/email/verify#{}", sending.token);
    let name = state.accounts.server_name().await.ok().flatten().unwrap_or_else(|| "Bosh".to_owned());
    let language = crate::language::server_language(state).await;
    let sent = state.mail.send(actor, address, language, smtp::Template::Verification { name, link }).await;
    let Err(failure) = sent else { return Ok(()) };
    // Out of time, the server may have it already. A lost connection was
    // most likely never made, so there the link before it is the better one.
    let may_arrive = matches!(failure, smtp::Failure::Timeout);
    state.accounts.delivery_failed(account, sending, may_arrive).await
}

#[derive(Serialize, ToSchema)]
pub(crate) struct EmailView {
    verified: Option<String>,
    pending: Option<String>,
    configured: bool,
    has_address: bool,
    sent: bool,
    expired: bool,
    failed: bool,
}

async fn view(state: &AppState, viewer: &accounts::SessionViewer) -> Response {
    match state.accounts.email(viewer).await {
        Ok(e) => Json(EmailView {
            verified: e.verified,
            pending: e.pending,
            configured: state.mail.configured().await.unwrap_or(false),
            has_address: crate::address::address_url(state).is_some(),
            sent: e.sent,
            expired: e.expired,
            failed: e.failed,
        })
        .into_response(),
        Err(err) => error(err),
    }
}

#[utoipa::path(
    get,
    path = "/account/email",
    operation_id = "account_email",
    tag = "account",
    responses(
        (status = 200, description = "The main profile’s addresses", body = EmailView),
        (status = 401, description = "Sign in first", body = ApiError),
        (status = 403, description = "Main profile only", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = with_session!(state, headers);
    view(&state, &viewer).await
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EmailAction {
    Set,
    Discard,
    Remove,
    Resend,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EmailRequest {
    action: EmailAction,
    email: Option<String>,
    password: Option<String>,
    code: Option<String>,
    passkey: Option<serde_json::Value>,
    #[serde(default)]
    provider: bool,
}

#[utoipa::path(
    post,
    path = "/account/email",
    operation_id = "change_email",
    tag = "account",
    request_body = EmailRequest,
    responses(
        (status = 200, description = "Saved, including delivery status", body = EmailView),
        (status = 401, description = "Sign in first", body = ApiError),
        (status = 403, description = "Main profile and fresh proof required for changes", body = ApiError),
        (status = 422, description = "Invalid address or proof", body = ApiError),
        (status = 429, description = "Too many attempts", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    address: PeerAddress,
    client: proxies::Client,
    headers: HeaderMap,
    Json(req): Json<EmailRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    let current = || async { state.accounts.email(&viewer).await.map_err(|err| Box::new(error(err))) };
    let change = match req.action {
        EmailAction::Set => {
            let current = take!(current().await);
            let Some(address) = take!(optional(req.email.as_deref())) else { return invalid("email", "mail.invalid") };
            if [current.pending.as_deref(), current.verified.as_deref()].contains(&Some(address)) {
                return invalid("email", "mail.different");
            }
            Change::Set(address)
        }
        EmailAction::Discard => Change::Discard,
        EmailAction::Remove => Change::Remove,
        EmailAction::Resend => {
            let current = take!(current().await);
            send(&state, viewer.account, current.pending.as_deref()).await;
            return view(&state, &viewer).await;
        }
    };
    let device = device(&headers, address);
    let proof = if req.provider {
        Proof::Provider
    } else if let Some(password) = req.password.as_deref() {
        Proof::Password { password, device: &device, at_home: crate::two_step::at_home(&state, &client) }
    } else {
        Proof::Passkey
    };
    let given = crate::two_step::given(req.code.as_deref(), req.passkey.as_ref(), viewer.session);
    let pending = if let Change::Set(value) = change { Some(value) } else { None };
    if let Err(err) = state.accounts.change_email(&viewer, change, proof, given).await {
        return error(err);
    }
    send(&state, viewer.account, pending).await;
    view(&state, &viewer).await
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct VerificationRequest {
    token: String,
    /// False to inspect the link. Only true spends it.
    confirm: bool,
}
#[derive(Serialize, ToSchema)]
pub(crate) struct VerificationView {
    address: Option<String>,
}

#[utoipa::path(
    post,
    path = "/account/email/verify",
    operation_id = "verify_email",
    tag = "account",
    request_body = VerificationRequest,
    responses(
        (status = 200, description = "No address for a stale or unrelated link", body = VerificationView),
        (status = 401, description = "Sign in first", body = ApiError),
        (status = 403, description = "Main profile only", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<VerificationRequest>,
) -> Response {
    let viewer = with_session!(state, headers);
    match state.accounts.verify_email(&viewer, &req.token, req.confirm).await {
        Ok(address) => Json(VerificationView { address }).into_response(),
        Err(err) => error(err),
    }
}
