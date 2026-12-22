//! Invitations' routes ([accounts.md](../../../specs/accounts.md#invitations)):
//! administrators make, list and withdraw them; the person invited opens
//! the link (`/invite/{code}`, the web client's page) and accepts it,
//! signed out.

use accounts::invitations::{Invitation, InvitationState, NewInvitation};
use accounts::{AgeLimit, InvitationLimits, Role, ShowMode};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{MeInfo, PeerAddress, RoleName, device, error, session, signed_in};
use crate::error::ApiError;

/// An age limit: a rating in a country's system, a plain age, or a
/// birthday the limit grows with.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum AgeLimitView {
    /// A rating as its system writes it ("12A"), and the system's country
    /// (ISO 3166-1 alpha-2, "GB").
    Rating { country: String, rating: String },
    /// 0 to 21.
    Age { age: u8 },
    /// The month (1 to 12) and year of birth, not in the future: the limit
    /// is their age, going up on the first of that month, until 21.
    Birthday { month: u8, year: u16 },
}

impl From<AgeLimitView> for AgeLimit {
    fn from(a: AgeLimitView) -> Self {
        match a {
            AgeLimitView::Rating { country, rating } => Self::Rating { country, rating },
            AgeLimitView::Age { age } => Self::Age { age },
            AgeLimitView::Birthday { month, year } => Self::Birthday { month, year },
        }
    }
}

impl From<AgeLimit> for AgeLimitView {
    fn from(a: AgeLimit) -> Self {
        match a {
            AgeLimit::Rating { country, rating } => Self::Rating { country, rating },
            AgeLimit::Age { age } => Self::Age { age },
            AgeLimit::Birthday { month, year } => Self::Birthday { month, year },
        }
    }
}

/// What shown labels do.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShowModeView {
    /// As well as the rest: past the age limit.
    #[default]
    AsWell,
    /// Only works with these labels.
    Instead,
}

/// A member's limits, as an invitation carries them: they become the new
/// account's main profile's.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct InvitationLimitsView {
    /// The libraries it sees; null for every library, and new ones.
    #[serde(default)]
    libraries: Option<Vec<Uuid>>,
    /// Null for no age limit.
    #[serde(default)]
    age_limit: Option<AgeLimitView>,
    /// Works with these labels are hidden.
    #[serde(default)]
    labels_hidden: Vec<String>,
    /// Works with these labels are shown.
    #[serde(default)]
    labels_shown: Vec<String>,
    #[serde(default)]
    show_mode: ShowModeView,
}

impl From<InvitationLimitsView> for InvitationLimits {
    fn from(v: InvitationLimitsView) -> Self {
        Self {
            libraries: v.libraries,
            age_limit: v.age_limit.map(Into::into),
            labels_hidden: v.labels_hidden,
            labels_shown: v.labels_shown,
            show_mode: match v.show_mode {
                ShowModeView::AsWell => ShowMode::AsWell,
                ShowModeView::Instead => ShowMode::Instead,
            },
        }
    }
}

impl From<InvitationLimits> for InvitationLimitsView {
    fn from(l: InvitationLimits) -> Self {
        Self {
            libraries: l.libraries,
            age_limit: l.age_limit.map(Into::into),
            labels_hidden: l.labels_hidden,
            labels_shown: l.labels_shown,
            show_mode: match l.show_mode {
                ShowMode::AsWell => ShowModeView::AsWell,
                ShowMode::Instead => ShowModeView::Instead,
            },
        }
    }
}

/// Where an invitation is.
#[derive(Serialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InvitationStateView {
    Waiting,
    Used,
    Expired,
    Withdrawn,
}

/// An invitation, for administrators.
#[derive(Serialize, ToSchema)]
pub(crate) struct InvitationView {
    number: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    recipient: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery: Option<String>,
    id: Uuid,
    /// Who it's for, for administrators.
    note: String,
    role: RoleName,
    /// The new account lives here.
    home: bool,
    /// Its limits; empty, and to be ignored, while `limits_unreadable`.
    limits: InvitationLimitsView,
    /// Its limits can't be read (kept by another version): it's shown so it
    /// can be withdrawn, and accepting it is refused.
    limits_unreadable: bool,
    /// The profile that made it, while it's here.
    #[serde(skip_serializing_if = "Option::is_none")]
    made_by: Option<String>,
    created: String,
    expires: String,
    state: InvitationStateView,
    #[serde(skip_serializing_if = "Option::is_none")]
    used: Option<String>,
    /// The sign-in name of the account it made.
    #[serde(skip_serializing_if = "Option::is_none")]
    used_by: Option<String>,
    /// The account it made, while it's here.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    withdrawn: Option<String>,
}

impl From<Invitation> for InvitationView {
    fn from(i: Invitation) -> Self {
        Self {
            id: i.id,
            number: i.number,
            recipient: i.recipient,
            delivery: i.delivery,
            note: i.note,
            role: i.role.into(),
            home: i.home,
            limits: i.limits.into(),
            limits_unreadable: i.limits_unreadable,
            made_by: i.made_by,
            created: rfc3339(i.created),
            expires: rfc3339(i.expires),
            state: match i.state {
                InvitationState::Waiting => InvitationStateView::Waiting,
                InvitationState::Used => InvitationStateView::Used,
                InvitationState::Expired => InvitationStateView::Expired,
                InvitationState::Withdrawn => InvitationStateView::Withdrawn,
            },
            used: i.used.map(rfc3339),
            used_by: i.used_by,
            account: i.account,
            withdrawn: i.withdrawn.map(rfc3339),
        }
    }
}

/// An invitation just made, with its code: shown this once.
#[derive(Serialize, ToSchema)]
pub(crate) struct MadeInvitation {
    invitation: InvitationView,
    /// The code, `XXXX-XXXX-XXXX-XXXX`: never shown again.
    code: String,
    /// The web client's page that accepts it, on this server: put the
    /// server's address in front for the link.
    path: String,
}

fn week() -> u32 {
    accounts::invitations::DAYS_BY_DEFAULT
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct InvitationRequest {
    email: Option<String>,
    /// Who it's for, for administrators; at most 64 characters.
    #[serde(default)]
    note: String,
    /// Member, or administrator when the owner makes it.
    role: RoleName,
    /// The new account lives here.
    #[serde(default)]
    home: bool,
    /// A member's limits; an administrator's are none.
    #[serde(default)]
    limits: InvitationLimitsView,
    /// How many days it lasts: 1 to 30, 7 if left out.
    #[serde(default = "week")]
    days: u32,
}

/// Makes an invitation, for administrators; only the owner invites an
/// administrator. Its code is in this answer only.
#[utoipa::path(
    post,
    path = "/invitations",
    operation_id = "make_invitation",
    tag = "users",
    request_body = InvitationRequest,
    responses(
        (status = 201, description = "Made: its code, shown once", body = MadeInvitation),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not allowed, or administration needs confirming", body = ApiError),
        (status = 422, description = "A field can't be used", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn make(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<InvitationRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let email = take!(crate::email::optional(request.email.as_deref()));
    let new = NewInvitation {
        note: request.note,
        role: Role::from(request.role),
        home: request.home,
        limits: request.limits.into(),
        days: request.days,
    };
    match state.accounts.make_invitation_to(&viewer, new, email).await {
        Ok((mut invitation, code)) => {
            if email.is_some() {
                // Refused before it's claimed: nothing was sent, and it can be retried.
                let status = deliver(&state, viewer, invitation.id, code.expose()).await.unwrap_or_else(|err| {
                    tracing::warn!(invitation = %invitation.id, "couldn't start sending an invitation: {err}");
                    "failed"
                });
                invitation.delivery = Some(status.to_owned());
            }
            let made = MadeInvitation {
                invitation: invitation.into(),
                path: format!("/invite/{}", code.expose()),
                code: code.expose().to_owned(),
            };
            (StatusCode::CREATED, Json(made)).into_response()
        }
        Err(err) => error(err),
    }
}

/// Every invitation, newest first: waiting, used, expired and withdrawn.
/// For administrators.
#[utoipa::path(
    get,
    path = "/invitations",
    operation_id = "list_invitations",
    tag = "users",
    responses(
        (status = 200, description = "The invitations", body = Vec<InvitationView>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.invitations(&viewer).await {
        Ok(list) => Json(list.into_iter().map(InvitationView::from).collect::<Vec<_>>()).into_response(),
        Err(err) => error(err),
    }
}

/// Withdraws a waiting invitation: its link stops working at once. It
/// stays listed, as withdrawn. For administrators; an administrator's
/// invitation, the owner's alone.
#[utoipa::path(
    delete,
    path = "/invitations/{id}",
    operation_id = "withdraw_invitation",
    tag = "users",
    params(("id" = Uuid, Path, description = "The invitation")),
    responses(
        (status = 200, description = "Withdrawn", body = InvitationView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, an administrator's invitation and not the owner (`owner_only`), or administration needs confirming", body = ApiError),
        (status = 404, description = "No such invitation", body = ApiError),
        (status = 409, description = "`invitation_gone` (`gone`: `used`): it was used, which the message says in words for the administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn withdraw(State(state): State<AppState>, headers: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match state.accounts.withdraw_invitation(&viewer, id).await {
        Ok(invitation) => Json(InvitationView::from(invitation)).into_response(),
        // The words sign-in gives ("Ask for another") are the invitee's:
        // the administrator withdrawing it is told what's left to do.
        Err(accounts::AccountsError::Conflict(accounts::Clash::InvitationGone(accounts::Gone::Used))) => {
            ApiError::new(crate::error::ErrorCode::Conflict, "invitations.usedBeforeWithdrawn")
                .with_details(serde_json::json!({ "reason": "invitation_gone", "gone": "used" }))
                .into_response()
        }
        Err(err) => error(err),
    }
}

/// An invitation as the person opening it sees it.
#[derive(Serialize, ToSchema)]
pub(crate) struct InvitationPreviewView {
    /// The server's name, once it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<String>,
    /// Who invited them.
    #[serde(skip_serializing_if = "Option::is_none")]
    made_by: Option<String>,
    expires: String,
}

fn invitation_error(err: accounts::AccountsError) -> Response {
    match err {
        accounts::AccountsError::NotFound => {
            ApiError::new(crate::error::ErrorCode::NotFound, "invitations.notFound").into_response()
        }
        err => error(err),
    }
}

/// What an invitation shows the person opening its link: the server, who
/// invited them, until when. Wrong codes count against the address's
/// attempts.
#[utoipa::path(
    get,
    path = "/auth/invitations/{code}",
    operation_id = "get_invitation",
    tag = "auth",
    params(("code" = String, Path, description = "The invitation's code")),
    responses(
        (status = 200, description = "It's waiting", body = InvitationPreviewView),
        (status = 404, description = "The code is wrong", body = ApiError),
        (status = 409, description = "`invitation_gone`: used, withdrawn or expired; `invitation_unreadable`: made by another version", body = ApiError),
        (status = 429, description = "Too many wrong codes; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn preview(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Response {
    match state.accounts.invitation_preview(&code, &device(&headers, address)).await {
        Ok(preview) => {
            let server = state.accounts.server_name().await.unwrap_or_default();
            Json(InvitationPreviewView { server, made_by: preview.made_by, expires: rfc3339(preview.expires) })
                .into_response()
        }
        Err(err) => invitation_error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AcceptRequest {
    email: Option<String>,
    /// The invitation's code.
    code: String,
    /// The sign-in name they choose.
    name: String,
    password: String,
    /// The main profile's name; the sign-in name if left out.
    profile_name: Option<String>,
    /// Link the new account to this device's Tailscale user too, as the
    /// invitation is accepted on a device on the tailnet
    /// (accounts.md#tailscale): a password is still chosen.
    #[serde(default)]
    tailscale: bool,
}

/// Accepts an invitation: makes its account, with the role, home and
/// limits it carries, and signs in to its main profile. With `tailscale`,
/// it's linked to this device's Tailscale user in the same step, under
/// the rules signing in with Tailscale has (`tailscale_off`,
/// `tailscale_not_direct`, `tailscale_tagged`, `tailscale_shared_in`,
/// `tailscale_routes`; `linked_elsewhere` when that user is linked to
/// another account). While password sign-in is off, invitations are
/// accepted through the provider alone.
#[utoipa::path(
    post,
    path = "/auth/invitations/accept",
    operation_id = "accept_invitation",
    tag = "auth",
    request_body = AcceptRequest,
    responses(
        (status = 200, description = "The account is made, and signed in; the session cookie is set", body = MeInfo),
        (status = 403, description = "`password_sign_in_off`: accept it through the provider (`POST /auth/sso/start`)", body = ApiError),
        (status = 404, description = "The code is wrong", body = ApiError),
        (status = 409, description = "`invitation_gone`: used, withdrawn or expired; `invitation_unreadable`: made by another version; with `tailscale`, the device can't be linked", body = ApiError),
        (status = 422, description = "A name or the password can't be used", body = ApiError),
        (status = 429, description = "Too many wrong codes; `Retry-After` says when to try again", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn accept(
    State(state): State<AppState>,
    address: PeerAddress,
    connection: crate::tailscale::Connection,
    headers: HeaderMap,
    Json(request): Json<AcceptRequest>,
) -> Response {
    let device = device(&headers, address);
    let email = take!(crate::email::optional(request.email.as_deref()));
    let profile = accounts::invitations::JoinProfile { name: request.profile_name.as_deref(), email };
    let linked = if request.tailscale {
        Some(take!(crate::tailscale::invitation_identity(&state, &connection, &headers).await))
    } else {
        None
    };
    let result = state
        .accounts
        .accept_invitation(&request.code, &request.name, &request.password, profile, &device, linked)
        .await;
    match result {
        Ok(done) => {
            crate::email::start_sending(&state, done.me.account, done.me.account, email);
            signed_in(&state, &headers, address, done).await
        }
        Err(err) => invitation_error(err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetryRequest {
    code: String,
}

/// Retry only a definite failure with the original invitation and destination.
#[utoipa::path(
    post,
    path = "/invitations/{id}/retry",
    operation_id = "retry_invitation",
    tag = "users",
    params(("id" = Uuid, Path, description = "The invitation")),
    request_body = RetryRequest,
    responses(
        (status = 200, description = "Delivery status", body = String, content_type = "application/json"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Administration required", body = ApiError),
        (status = 404, description = "No matching retryable invitation", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn retry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<RetryRequest>,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    match deliver(&state, viewer, id, &request.code).await {
        Ok(status) => Json(status).into_response(),
        Err(err) => invitation_error(err),
    }
}

async fn deliver(
    state: &AppState,
    viewer: accounts::SessionViewer,
    id: Uuid,
    code: &str,
) -> Result<&'static str, accounts::AccountsError> {
    if !accounts::invitations::InvitationCode::canonical(code) {
        return Err(accounts::AccountsError::NotFound);
    }
    let (invitation, token) = state.accounts.begin_delivery(&viewer, id, code).await?;
    let recipient = invitation.recipient.ok_or(accounts::AccountsError::NotFound)?;
    let address = state.away.get().map(|a| a.address()).unwrap_or_default();
    let base = address.url().or_else(|| crate::address::local_address(state));
    let access = match address.way {
        away::Way::Home | away::Way::HomeHttps => smtp::Access::Home,
        away::Way::Tailscale => smtp::Access::Tailscale,
        away::Way::Proxy | away::Way::Funnel => smtp::Access::Public,
    };
    let state = state.clone();
    let path = format!("/invite/{code}#email={token}");
    // Finish recording the outcome even when the browser leaves.
    Ok(tokio::spawn(async move {
        let status = if let Some(base) = base {
            let name = state.accounts.server_name().await.ok().flatten().unwrap_or_else(|| "Bosh".into());
            let language = crate::language::server_language(&state).await;
            let message = smtp::Template::Invitation {
                name,
                inviter: invitation.made_by.unwrap_or_else(|| "Bosh".into()),
                link: format!("{base}{path}"),
                expires: state.context.zone().date_at(invitation.expires).strftime("%B %-d, %Y").to_string(),
                access,
            };
            match state.mail.send(viewer.account, &recipient, language, message).await {
                Ok(()) => "sent",
                Err(smtp::Failure::Limited) => "limited",
                Err(smtp::Failure::Unconfirmed) => "unknown",
                Err(_) => "failed",
            }
        } else {
            tracing::warn!(invitation = %id, "an invitation wasn't sent: Bosh has no address to put in its link");
            "failed"
        };
        match state.accounts.finish_delivery(id, status).await {
            Ok(()) => status,
            // It stays uncertain, so can't be retried: say so.
            Err(err) => {
                tracing::warn!(invitation = %id, "couldn't record sending an invitation: {err}");
                "unknown"
            }
        }
    })
    .await
    .unwrap_or("unknown"))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrefillRequest {
    code: String,
    token: String,
}

/// The opaque fragment from the email is sent only in the body.
#[utoipa::path(
    post,
    path = "/auth/invitations/prefill",
    operation_id = "invitation_prefill",
    tag = "auth",
    request_body = PrefillRequest,
    responses(
        (status = 200, description = "Optional recipient", body = Option<String>),
        (status = 404, description = "No such invitation", body = ApiError),
        (status = 409, description = "No longer waiting", body = ApiError),
        (status = 429, description = "Too many attempts", body = ApiError),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn prefill(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    Json(request): Json<PrefillRequest>,
) -> Response {
    match state.accounts.invitation_recipient(&request.code, &request.token, &device(&headers, address)).await {
        Ok(recipient) => Json(recipient).into_response(),
        Err(err) => invitation_error(err),
    }
}
