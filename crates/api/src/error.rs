//! The one shape of every answer that isn't a success
//! ([api.md](../../../specs/api.md#errors)).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use i18n::Text;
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
    /// The password was right, and the sign-in waits for its second step
    /// (`POST /auth/two-step`); `details.ways` says what can follow.
    TwoStep,
    /// A two-step code isn't taken; `details.reason` says why (`needed`,
    /// with `ways`; `wrong`, `used`, `stopped`, `unreadable`).
    WrongCode,
    /// A passkey isn't taken; `details.reason` says why (`gone`: ask for
    /// another challenge; `unknown`: no passkey here; `failed`: it didn't
    /// check).
    PasskeyRefused,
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
    /// The request names a profile the session isn't on: it switched
    /// since, perhaps in another tab, so nothing was done. The client asks
    /// who is signed in (api.md#the-profile-a-request-is-for).
    ProfileSwitched,
    /// The player can't be told that (api.md#remote-control).
    NotSupported,
    /// The cast's device doesn't play the work (casting.md#casting-a-title).
    NotCastable,
    /// An AirPlay device wants a PIN: pair with it, then cast again;
    /// `details.device` names it.
    PairingNeeded,
    /// The server listens on no address the device can reach.
    CastUnreachable,
    /// The device didn't play the cast, or not in time.
    CastFailed,
    /// The PIN is wrong: a profile's (accounts.md#pins), or not the one a
    /// casting device shows.
    WrongPin,
    /// The account's own password, asked again, is wrong.
    WrongPassword,
    /// Switching to the profile needs its PIN (accounts.md#switching-profile).
    PinNeeded,
    /// The PIN stopped working after 100 wrong in a row, until it's set
    /// again (accounts.md#pins).
    PinLocked,
    /// Music into a queue of films and episodes, or the other way round
    /// (playback.md#the-queue).
    QueueKind,
    /// The queue is at its limit; `details.most` says what it is.
    QueueFull,
    /// Every connection a channel could use is held (live.md#connections);
    /// `details.connections` says what holds each, and whether the caller
    /// may take one over.
    NoConnectionFree,
    /// Not signed in with Plex, or the sign-in was forgotten
    /// (moving-in.md#errors).
    PlexSignedOut,
    /// Plex refused the token.
    PlexRefused,
    /// The Plex server chosen isn't the account's own.
    PlexNotOwned,
    /// Plex can't be reached at any address.
    PlexUnreachable,
    /// A move from Plex is already running.
    MoveRunning,
    /// Trusting a proxy on the internet needs confirming
    /// (remote.md#named-proxies); `details.networks` says which.
    OnTheInternet,
    /// A request with no library to go to: none of its kind, with an
    /// import target, that the profile sees (automation.md#errors).
    NoLibrary,
    /// A request for what's here already, or that the profile already
    /// asked for (automation.md#errors).
    AlreadyHere,
    /// A smart collection or playlist can't be made a list: this version
    /// of the server can't read its rule, which stays as it is
    /// (catalog.md#smart-rules).
    RuleUnreadable,
    /// Radarr or Sonarr can't be reached, so nothing was done;
    /// `details.connection` names it (automation.md#errors).
    ConnectionDown,
}

impl ErrorCode {
    pub fn status(self) -> StatusCode {
        match self {
            Self::BadRequest => StatusCode::BAD_REQUEST,
            Self::Invalid
            | Self::NotPlayable
            | Self::NotSupported
            | Self::NotCastable
            | Self::WrongPin
            | Self::BackupDamaged
            | Self::BackupNewer
            | Self::PassphraseNeeded
            | Self::WrongPassphrase
            | Self::WrongPassword
            | Self::WrongCode
            | Self::PasskeyRefused
            | Self::PlexRefused
            | Self::PlexNotOwned
            | Self::RuleUnreadable
            | Self::NoLibrary => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Unauthorized | Self::TwoStep => StatusCode::UNAUTHORIZED,
            Self::Forbidden
            | Self::InsufficientScope
            | Self::ConfirmationRequired
            | Self::OtherProfile
            | Self::PinNeeded
            | Self::PinLocked => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            Self::Conflict
            | Self::ProfileSwitched
            | Self::PairingNeeded
            | Self::QueueKind
            | Self::QueueFull
            | Self::NoConnectionFree
            | Self::PlexSignedOut
            | Self::MoveRunning
            | Self::OnTheInternet
            | Self::AlreadyHere => StatusCode::CONFLICT,
            Self::Gone => StatusCode::GONE,
            Self::PreconditionFailed => StatusCode::PRECONDITION_FAILED,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::TooManyRequests | Self::LimitReached => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Unavailable
            | Self::CastUnreachable
            | Self::CastFailed
            | Self::PlexUnreachable
            | Self::ConnectionDown => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// An answer that isn't a success: its code, a message for people, and
/// what the code says `details` holds.
// Its words are written once the request's language is known
// (`crate::language`): until then they're `Text`s.
#[derive(ToSchema, Debug, Clone)]
#[schema(as = Error)]
pub struct ApiError {
    pub code: ErrorCode,
    /// In the request's language, for showing to people; never parsed.
    #[schema(value_type = String)]
    pub message: Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub details: Option<serde_json::Value>,
    /// The fields that failed their checks, and why, for people: written
    /// into `details.fields`.
    #[schema(ignore)]
    fields: Vec<(&'static str, Text)>,
    /// The request's id, written once the answer is ready: its lines in
    /// the log, for an administrator (Settings → Logs).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    #[allow(dead_code)]
    request_id: (),
}

impl ApiError {
    /// An error whose message is `message`, a key of the server's catalogs
    /// (`crates/i18n/locales`) or a [`Text`] made from one: never words.
    pub fn new(code: ErrorCode, message: impl Into<Text>) -> Self {
        Self { code, message: message.into(), details: None, fields: Vec::new(), request_id: () }
    }

    /// `invalid`, for `field` failing its check: `why` is the message, and
    /// `details.fields` says it for the field too.
    pub fn invalid(field: &'static str, why: impl Into<Text>) -> Self {
        let why = why.into();
        Self {
            code: ErrorCode::Invalid,
            message: why.clone(),
            details: None,
            fields: vec![(field, why)],
            request_id: (),
        }
    }

    /// `bad_request`, for a `field` that isn't taken: `why` is the
    /// message, and `details.fields` names the field.
    pub fn bad_field(field: &'static str, why: impl Into<Text>) -> Self {
        let why = why.into();
        Self {
            code: ErrorCode::BadRequest,
            message: why.clone(),
            details: None,
            fields: vec![(field, why)],
            request_id: (),
        }
    }

    /// A catalog's refusal as the API says it: a field or a smart rule
    /// that can't be used is `invalid` (422), said where it's wrong, and one
    /// this version can't read `rule_unreadable`; `None` for the server's own failure, which the caller logs and words.
    pub fn from_catalog(err: &catalog::CatalogError) -> Option<Self> {
        match err {
            catalog::CatalogError::Invalid { field, why } => Some(Self::invalid(field, *why)),
            catalog::CatalogError::Rule(problem) => Some(Self::rule(problem)),
            catalog::CatalogError::RuleUnreadable => {
                Some(Self::new(ErrorCode::RuleUnreadable, "catalog.rules.unreadable"))
            }
            _ => None,
        }
    }

    /// A catalog's refusal as its answer ([`Self::from_catalog`]), else
    /// `otherwise`'s: the server's own failure, logged and worded there.
    pub(crate) fn refused_or(err: &catalog::CatalogError, otherwise: impl FnOnce() -> Response) -> Response {
        Self::from_catalog(err).map_or_else(otherwise, IntoResponse::into_response)
    }

    /// A smart rule that can't be used, said where it's wrong.
    pub fn rule(problem: &catalog::RuleProblem) -> Self {
        Self::new(ErrorCode::Invalid, problem.why.clone()).with_details(serde_json::json!({
            "condition": problem.condition,
            "part": problem.part,
            "suggestion": problem.suggestion,
        }))
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, "errors.notFound")
    }

    pub fn unauthorized() -> Self {
        Self::new(ErrorCode::Unauthorized, "errors.signInFirst")
    }

    /// The session is on another profile than the one the request names.
    /// It says nothing of either.
    pub(crate) fn profile_switched() -> Self {
        Self::new(ErrorCode::ProfileSwitched, "errors.cantAnswerNow")
    }

    pub fn unavailable_stopping() -> Self {
        Self::new(ErrorCode::Unavailable, "errors.stopping")
    }

    /// The answer's body, in `language`.
    pub(crate) fn body(&self, language: &str) -> serde_json::Value {
        let mut details = self.details.clone();
        if !self.fields.is_empty() {
            let fields: serde_json::Map<String, serde_json::Value> = self
                .fields
                .iter()
                .map(|(field, why)| ((*field).to_owned(), serde_json::Value::String(why.render(language))))
                .collect();
            match &mut details {
                Some(serde_json::Value::Object(map)) => {
                    map.insert("fields".to_owned(), fields.into());
                }
                _ => details = Some(serde_json::json!({ "fields": fields })),
            }
        }
        let mut body = serde_json::json!({ "code": self.code, "message": self.message.render(language) });
        if let (Some(details), Some(map)) = (details, body.as_object_mut()) {
            map.insert("details".to_owned(), details);
        }
        body
    }
}

impl IntoResponse for ApiError {
    /// In English, with the error kept on the answer: the API's layer
    /// writes it again in the request's language ([`crate::language`]).
    fn into_response(self) -> Response {
        let mut response = (self.code.status(), Json(self.body(i18n::ENGLISH))).into_response();
        response.extensions_mut().insert(self);
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_that_failed_is_said_in_the_message_and_its_details() {
        let error = ApiError::invalid("name", "catalog.invalid.nameEmpty");
        let body = error.body("en");
        assert_eq!(body["code"], "invalid");
        assert_eq!(body["message"], "A name can't be empty.");
        assert_eq!(body["details"]["fields"]["name"], "A name can't be empty.");

        let with_more = ApiError::invalid("name", "catalog.invalid.nameEmpty")
            .with_details(serde_json::json!({ "reason": "tmdb.key_refused" }));
        let body = with_more.body("en");
        assert_eq!(body["details"]["reason"], "tmdb.key_refused", "machine fields stay as they are");
        assert_eq!(body["details"]["fields"]["name"], "A name can't be empty.");

        let plain = ApiError::not_found().body("en");
        assert!(plain.get("details").is_none());
        assert_eq!(plain["message"], "There's nothing here.");
    }

    #[test]
    fn words_go_in_where_their_names_are() {
        let error = ApiError::new(ErrorCode::Invalid, Text::new("connections.settings.missing").with("name", "key"));
        assert_eq!(error.body("en")["message"], "The setting “key” is needed.");
    }
}
