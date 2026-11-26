//! The one shape of every answer that isn't a success
//! ([api.md](../../../specs/api.md#errors)).

use std::borrow::Cow;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

/// What went wrong, for clients to decide by. More codes may come: a client
/// treats one it doesn't know by the answer's status.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request is malformed.
    BadRequest,
    /// Fields failed their checks; `details.fields` says which.
    Invalid,
    /// No token, or it ended.
    Unauthorized,
    /// Two-step sign-in needs a code.
    TwoStep,
    /// Signed in, but not allowed.
    Forbidden,
    /// The token's scopes don't open the route.
    InsufficientScope,
    /// Administration needs the account's sign-in again.
    ConfirmationRequired,
    /// Not there, or not the profile's to see.
    NotFound,
    /// The route doesn't take that method.
    MethodNotAllowed,
    /// The thing changed meanwhile, or the action can't happen now.
    Conflict,
    /// A session or stream that was ended.
    Gone,
    /// `If-Match` didn't match.
    PreconditionFailed,
    /// The request's body is over the route's limit.
    TooLarge,
    /// Attempt limits or rate limits; `Retry-After` says when.
    TooManyRequests,
    /// Something failed in the server.
    Internal,
    /// No copy of the work plays on the device; `details.reasons` says why
    /// (playback.md#errors).
    NotPlayable,
    /// A stream or conversion limit; `details.limit` names it
    /// (playback.md#sessions).
    LimitReached,
    /// The file isn't a Bosh backup, or it's damaged; `details.problem`
    /// says what was found (ops.md#restoring).
    BackupDamaged,
    /// The backup is from a newer version; `details.version` says which.
    BackupNewer,
    /// The backup holds the server's keys: its passphrase, or restoring
    /// without them, is needed.
    PassphraseNeeded,
    /// The passphrase doesn't open the backup's keys.
    WrongPassphrase,
    /// Starting, stopping, or a part it needs is down.
    Unavailable,
    /// A player on another profile of the account: commands to it wait for
    /// switching profile (api.md#remote-control).
    OtherProfile,
    /// The player can't be told that (api.md#remote-control).
    NotSupported,
}

impl ErrorCode {
    pub fn status(self) -> StatusCode {
        match self {
            Self::BadRequest => StatusCode::BAD_REQUEST,
            Self::Invalid
            | Self::NotPlayable
            | Self::NotSupported
            | Self::BackupDamaged
            | Self::BackupNewer
            | Self::PassphraseNeeded
            | Self::WrongPassphrase => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Unauthorized | Self::TwoStep => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::InsufficientScope | Self::ConfirmationRequired | Self::OtherProfile => {
                StatusCode::FORBIDDEN
            }
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            Self::Conflict => StatusCode::CONFLICT,
            Self::Gone => StatusCode::GONE,
            Self::PreconditionFailed => StatusCode::PRECONDITION_FAILED,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::TooManyRequests | Self::LimitReached => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// An answer that isn't a success: its code, a message for people, and
/// what the code says `details` holds.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = Error)]
pub struct ApiError {
    pub code: ErrorCode,
    /// In the request's language, for showing to people; never parsed.
    #[schema(value_type = String)]
    pub message: Cow<'static, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub details: Option<serde_json::Value>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<Cow<'static, str>>) -> Self {
        Self { code, message: message.into(), details: None }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, "There's nothing here.")
    }

    pub fn unauthorized() -> Self {
        Self::new(ErrorCode::Unauthorized, "Sign in first.")
    }

    pub fn unavailable_stopping() -> Self {
        Self::new(ErrorCode::Unavailable, "The server is stopping. Try again once it's back.")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.code.status(), Json(self)).into_response()
    }
}
