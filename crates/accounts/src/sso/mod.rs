//! Single sign-on's identity layer
//! ([accounts.md](../../../../specs/accounts.md#the-identity-layer)).
//!
//! Every way in besides a password feeds this one layer. A provider is a
//! row with its kind and settings; a kind ([`Kind`]) does two things only:
//! it starts a sign-in, and it returns a verified identity. Everything else
//! is written here once, for every kind: linking (by an invitation, from
//! Account → Sign-in, or automatically), groups to roles, sessions that
//! remember the link that signed them in, confirming for administration,
//! unlinking, and the audit trail (each link, unlink, sign-in and refusal,
//! logged with the provider and the account, never the subject's secrets).
//!
//! The settings show one provider of each kind; the schema and this layer
//! allow several. There are no plugins: a kind is code in Bosh, given to
//! the accounts as the server starts ([`Accounts::with_sign_in_kind`]).

mod configured;
mod direct;
mod finish;
pub(crate) mod flows;
mod providers;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{Accounts, AgeLimit};

pub use configured::{ConfiguredProvider, provider_name};
pub(crate) use direct::joined;
pub use direct::{DirectProvider, LinkedTo, TAILSCALE, another_tailnet};
pub use finish::{Answered, Finished, Refusal};
pub(crate) use finish::{SessionStart, effective_role, session_start_through};
pub use flows::{Binding, Joining, Start, Started, Tried};
pub use providers::{
    GROUP_AT_MOST, LinkView, NewAccountsChange, OnlyWayInFor, OwnSignIn, ProviderChange, ProviderForm, ProviderView,
    Way,
};

/// A flow lasts this long from its start, and is used once
/// (accounts.md#openid-connect).
pub const FLOW_LASTS: Duration = Duration::from_secs(10 * 60);
/// Administration by a provider's group lasts this long from the
/// provider's last answer, and confirming through it this long from when
/// it was given.
pub const GRANT_LASTS: Duration = Duration::from_secs(4 * 60 * 60);
/// Confirming through a provider counts only when it signed the person in
/// this recently; a sign-in through it counts as confirming only then too.
pub const FRESH_WITHIN: Duration = Duration::from_secs(5 * 60);
/// The callback's address, under the server's saved address.
pub const CALLBACK_PATH: &str = "/api/v1/auth/sso/callback";

/// A future a kind answers with.
pub type KindFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A kind of provider: code in Bosh that starts a sign-in and returns a
/// verified identity, and nothing else (accounts.md#the-identity-layer).
/// Anything it can't verify it doesn't return.
pub trait Kind: Send + Sync + 'static {
    /// Its name, as providers' rows keep it: `oidc`.
    fn name(&self) -> &'static str;

    /// Checks `settings` as an administrator saves them, reaching the
    /// provider: they're saved only when it answers as itself. Gives them
    /// back as they're kept (trimmed, say).
    fn check<'a>(&'a self, settings: &'a serde_json::Value) -> KindFuture<'a, Result<serde_json::Value, KindError>>;

    /// Whether `a` and `b` are settings for the same provider: links made
    /// through one hold for the other (a new client secret keeps them; a
    /// new issuer is another provider). Either may not have been checked.
    fn same_provider(&self, a: &serde_json::Value, b: &serde_json::Value) -> bool;

    /// The address to send the browser to, to start `flow`'s sign-in.
    fn start<'a>(
        &'a self,
        provider: KindProvider<'a>,
        flow: &'a FlowSecrets,
        ask: Ask,
    ) -> KindFuture<'a, Result<String, KindError>>;

    /// The identity the provider's answer at the callback names, once
    /// every check has passed.
    fn finish<'a>(
        &'a self,
        provider: KindProvider<'a>,
        flow: &'a FlowSecrets,
        callback: &'a Callback,
    ) -> KindFuture<'a, Result<VerifiedIdentity, KindError>>;

    /// Where to send a browser that signed out of Bosh, to sign out at the
    /// provider too, if it can: with `hint`, what the sign-in kept for it.
    fn sign_out_address<'a>(
        &'a self,
        provider: KindProvider<'a>,
        hint: Option<&'a str>,
        back_to: &'a str,
    ) -> KindFuture<'a, Option<String>>;
}

/// A provider, as its kind is given it.
#[derive(Clone, Copy)]
pub struct KindProvider<'a> {
    pub id: Uuid,
    pub settings: &'a serde_json::Value,
    /// Its client secret, opened for this use only.
    pub secret: Option<&'a str>,
    /// Where the provider sends the browser back to: the server's saved
    /// address and [`CALLBACK_PATH`].
    pub redirect: &'a str,
}

/// What a flow keeps for its kind: 256 random bits each, as hex.
#[derive(Clone, PartialEq, Eq)]
pub struct FlowSecrets {
    pub state: String,
    pub nonce: String,
    /// PKCE's code verifier.
    pub verifier: String,
}

impl std::fmt::Debug for FlowSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FlowSecrets(…)")
    }
}

/// How a sign-in asks the provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ask {
    /// Sign the person in again, now (`prompt=login`, `max_age=0`): for
    /// confirming.
    pub fresh: bool,
    /// Show its sign-in, rather than reuse its session (`prompt=login`):
    /// to choose another account after one was refused.
    pub show_sign_in: bool,
}

/// What came back to the callback: its query's parameters.
#[derive(Debug, Clone, Default)]
pub struct Callback {
    pub params: Vec<(String, String)>,
}

impl Callback {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// An identity a provider vouched for, every check passed.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedIdentity {
    /// The provider's stable id for the person: OpenID Connect's `sub`.
    pub subject: String,
    /// A name it suggests (`preferred_username`): a suggestion, never a
    /// way to find an account.
    pub name: Option<String>,
    pub groups: Vec<String>,
    /// Whether a second factor was used (its `amr`).
    pub second_factor: bool,
    /// When it signed the person in, in milliseconds; none when it
    /// doesn't say.
    pub auth_time: Option<i64>,
    /// What signing out there later takes as its hint: the ID token.
    pub sign_out_hint: Option<String>,
}

impl std::fmt::Debug for VerifiedIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerifiedIdentity")
            .field("name", &self.name)
            .field("groups", &self.groups)
            .field("second_factor", &self.second_factor)
            .field("auth_time", &self.auth_time)
            .finish_non_exhaustive()
    }
}

/// Why a kind couldn't start, check or finish.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KindError {
    /// The provider can't be reached, or answered nothing it should.
    #[error("the provider can't be reached: {0}")]
    Unreachable(String),
    /// It answers as another issuer than the one saved.
    #[error("the provider answers as another issuer")]
    WrongIssuer,
    /// Its address, or one it gave, is plain HTTP on a public address.
    #[error("the provider must be reached over HTTPS, or HTTP on a private address")]
    NotSecure,
    /// A setting is missing or can't be used: which.
    #[error("the {0} can't be used")]
    Setting(&'static str),
    /// It turned the client down (a wrong client id or secret, a redirect
    /// address it doesn't know).
    #[error("the provider turned the client down: {0}")]
    TurnedDown(String),
    /// Its own rules said no, or the person canceled there
    /// (`access_denied`).
    #[error("the provider didn't let the person in")]
    Denied,
    /// Its answer failed a check: why, for the log.
    #[error("the provider's answer was refused: {0}")]
    Refused(String),
}

/// Who gets an account at an identity's first sign-in
/// (accounts.md#openid-connect).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NewAccounts {
    /// Only invitations and linking from Account → Sign-in.
    #[default]
    Nobody,
    /// Anyone the provider signs in: its own access rules decide.
    Anyone,
    /// People in the group the owner names.
    Group,
}

impl NewAccounts {
    pub fn name(self) -> &'static str {
        match self {
            Self::Nobody => "nobody",
            Self::Anyone => "anyone",
            Self::Group => "group",
        }
    }

    fn from_name(name: &str) -> Self {
        match name {
            "anyone" => Self::Anyone,
            "group" => Self::Group,
            _ => Self::Nobody,
        }
    }
}

/// What an account made at a first sign-in starts with: always a member,
/// with these libraries, age limit and whether it lives here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartingLimits {
    /// None for every library, and new ones as they're added.
    #[serde(default)]
    pub libraries: Option<Vec<Uuid>>,
    #[serde(default)]
    pub age_limit: Option<AgeLimit>,
    #[serde(default)]
    pub home: bool,
}

/// How a provider last answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderState {
    Working,
    Unreachable,
    /// It turned the client down.
    TurnedDown,
    /// It answers, but doesn't offer what a sign-in here needs: a check
    /// found so.
    Unsuitable,
}

impl ProviderState {
    pub fn name(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Unreachable => "unreachable",
            Self::TurnedDown => "turned_down",
            Self::Unsuitable => "unsuitable",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "working" => Some(Self::Working),
            "unreachable" => Some(Self::Unreachable),
            "turned_down" => Some(Self::TurnedDown),
            "unsuitable" => Some(Self::Unsuitable),
            _ => None,
        }
    }

    /// What a kind's error says of the provider, if anything.
    fn of(err: &KindError) -> Option<Self> {
        match err {
            KindError::Unreachable(_) | KindError::WrongIssuer | KindError::NotSecure => Some(Self::Unreachable),
            KindError::TurnedDown(_) => Some(Self::TurnedDown),
            KindError::Setting(_) | KindError::Denied | KindError::Refused(_) => None,
        }
    }
}

/// The key a provider's client secret is sealed with: from `secret.key`,
/// for this purpose alone (ops.md#keys).
const SECRET_PURPOSE: &[u8] = b"bosh accounts: sign-in providers' client secrets, XChaCha20-Poly1305, v1";

/// Opens what [`Accounts::seal_text`] sealed with `sealer` and `aad`:
/// none without `secret.key`, or when it was sealed with another one.
fn open_text(sealer: &OnceLock<seal::Sealer>, aad: &[u8], sealed: &seal::Sealed) -> Option<Zeroizing<String>> {
    let plain = sealer.get()?.open(aad, sealed)?;
    std::str::from_utf8(&plain).ok().map(|text| Zeroizing::new(text.to_owned()))
}

/// The key a session's sign-out hint is sealed with, bound to the session.
const HINT_PURPOSE: &[u8] = b"bosh accounts: sessions' sign-out hints, XChaCha20-Poly1305, v1";

/// The server's saved address as it's kept: an `http` or `https` origin,
/// with a path if Bosh is served under one, never a query, a fragment or
/// credentials; without its last slash.
pub fn saved_address(address: &str) -> Option<String> {
    let parsed = url::Url::parse(address.trim()).ok()?;
    let fine = matches!(parsed.scheme(), "http" | "https")
        && parsed.host().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none();
    fine.then(|| parsed.as_str().trim_end_matches('/').to_owned())
}

/// The origin of a saved address (`https://bosh.example:8443`), which a
/// browser's `Origin` is compared with.
pub fn address_origin(address: &str) -> Option<String> {
    let parsed = url::Url::parse(address).ok()?;
    Some(parsed.origin().ascii_serialization())
}

/// The redirect address made from a saved address.
pub fn redirect_address(address: &str) -> String {
    format!("{}{CALLBACK_PATH}", address.trim_end_matches('/'))
}

impl Accounts {
    /// Signs in through providers of `kind` from now on. Given once for
    /// each kind, as the server starts.
    pub fn with_sign_in_kind(self, kind: Arc<dyn Kind>) -> Self {
        self.sso().kinds.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(kind);
        self
    }

    /// Seals providers' client secrets, sessions' sign-out hints and
    /// authenticator apps' secrets, with keys from the server's
    /// `secret.key`. Without it, a provider with a secret can't be saved or
    /// used, no hint is kept, and no authenticator app can be set up.
    pub fn with_secret_key(self, secret_key: &[u8; 32]) -> Self {
        let _ = self.sso().sealer.set(seal::Sealer::derive(secret_key, SECRET_PURPOSE));
        let _ = self.sso().hint_sealer.set(seal::Sealer::derive(secret_key, HINT_PURPOSE));
        self.two_step_key(secret_key);
        self
    }

    pub(crate) fn sso(&self) -> &flows::Sso {
        &self.inner.sso
    }

    /// Seals `text` with `sealer`, bound to `aad` (the row it's kept in):
    /// none without `secret.key`.
    fn seal_text(&self, sealer: &OnceLock<seal::Sealer>, aad: &[u8], text: &str) -> Option<seal::Sealed> {
        sealer.get().map(|sealer| sealer.seal(self.inner.context.random(), aad, text.as_bytes()))
    }

    fn kind(&self, name: &str) -> Option<Arc<dyn Kind>> {
        self.sso()
            .kinds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|k| k.name() == name)
            .cloned()
    }
}

/// What an identity at a provider was refused or did, for the audit
/// trail: logged with the provider and the account, never the subject.
pub(crate) fn audit(provider: Uuid, account: Option<Uuid>, what: &str) {
    match account {
        Some(account) => {
            tracing::info!(target: "audit", provider = %provider, account = %account, "single sign-on: {what}")
        }
        None => tracing::info!(target: "audit", provider = %provider, "single sign-on: {what}"),
    }
}
