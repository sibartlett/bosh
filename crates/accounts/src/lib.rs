//! Accounts and profiles, and signing in
//! ([accounts.md](../../../specs/accounts.md)).
//!
//! So far: the first account, made with the setup code printed in the log
//! (its main profile is the owner); signing in with a name and password;
//! the web client's sessions, their list, and confirming for
//! administration; the household (accounts, profiles, roles, home,
//! disabling and deleting, [`household`]); invitations
//! ([`invitations`]); PINs and switching profile ([`pins`]). Profiles'
//! limits are the catalog's, reached through [`ProfileLimitsSink`].
//! Jellyfin tokens and app passwords ([`app_passwords`]), and their list
//! in Apps and devices. Single sign-on ([`sso`]); two-step sign-in, and
//! password sign-in turned off ([`two_step`]); passkeys ([`passkeys`]).

mod alerts;
pub mod app_passwords;
pub use alerts::{NewSignIn, SignInDevice, UserAgent};
mod discovery;
pub mod email;
pub mod household;
pub mod invitations;
mod jellyfin;
mod limits;
pub mod moonbase;
mod moving_in;
pub use moving_in::MovedPin;
pub mod passkeys;
pub mod passwords;
pub mod pins;
mod profile_limits;
pub mod quick_connect;
pub mod reset;
mod server_name;
mod server_zone;
mod setup_progress;
mod sign_ins;
pub mod sso;
pub mod two_step;

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use context::{Context, ms};
use db::{Db, DbError};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub use jellyfin::{AppDevice, JELLYFIN_IDLE, JELLYFIN_TOKENS_AT_MOST, JellyfinSignedIn, JellyfinToken, TokenViewer};
use limits::{AddressWindow, Lockout, Window};
pub use passwords::{HashError, PASSWORD_AT_LEAST, PASSWORD_AT_MOST, Passwords, WeakPassword, check_password};
pub use profile_limits::{
    AGE_AT_MOST, AgeLimit, InvitationLimits, LABEL_AT_MOST, LABELS_AT_MOST, LimitsFuture, NoLimits, ProfileLimitsSink,
    ShowMode,
};
pub use server_zone::SavedZone;
pub use setup_progress::{SetupProgress, SetupStep};

/// A session ends this long after it was last used...
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// ...and this long after it began, however it's used.
pub const SESSION_AT_MOST: Duration = Duration::from_secs(365 * 24 * 60 * 60);
/// How long confirming for administration lasts from administration's
/// last use in the session (accounts.md#confirming-for-administration).
/// Signing in with the password counts as confirming.
pub const CONFIRMED_FOR: Duration = Duration::from_secs(4 * 60 * 60);
/// A session's last use is written no more often than this.
const TOUCH_EVERY: Duration = Duration::from_secs(60);
/// Sign-in failures counted for each name, from each address and from all.
const ATTEMPTS_WINDOW: Duration = Duration::from_secs(15 * 60);
const FAILURES_FROM_AN_ADDRESS: usize = 5;
const FAILURES_FROM_ALL: usize = 50;
/// Sign-in failures counted from each address whatever the name, so one
/// address can't try a password on every name (or keep the hashing busy):
/// for a client on the internet ([`Device::address_outside`]).
const FAILURES_ACROSS_NAMES: usize = 20;
/// Wrong setup codes allowed from each address in the window, and in all
/// until a restart.
const SETUP_FROM_AN_ADDRESS: usize = 5;
const SETUP_IN_ALL: usize = 1000;
/// The longest sign-in or profile name, in characters.
pub const NAME_AT_MOST: usize = 64;
/// The most profiles an account has, a bound only so input stays bounded.
pub const PROFILES_AT_MOST: i64 = 50;
/// What setup codes are written with: no 0, O, 1 or I to misread.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 12;
pub(crate) const TOKEN_LEN: usize = 32;

/// A profile's role ([accounts.md](../../../specs/accounts.md#roles)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner = 1,
    Administrator = 2,
    Member = 3,
}

impl Role {
    pub(crate) fn number(self) -> i64 {
        self as i64
    }

    pub(crate) fn from_number(n: i64) -> Self {
        match n {
            1 => Self::Owner,
            2 => Self::Administrator,
            _ => Self::Member,
        }
    }

    pub fn is_admin(self) -> bool {
        matches!(self, Self::Owner | Self::Administrator)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Administrator => "administrator",
            Self::Member => "member",
        }
    }
}

/// The device a sign-in is from.
#[derive(Debug, Clone, Default)]
pub struct Device {
    pub user_agent: UserAgent,
    /// Its address, for the attempt limits; none when it isn't known.
    pub address: Option<IpAddr>,
    /// Whether `address` is a client's own on the internet
    /// (`proxies::Client::address_outside`): only then are its sign-in
    /// failures across every name limited, which at an address many share
    /// (a proxy the owner hasn't named, a container's bridge, a router's
    /// hairpin, a subnet router) would hold everyone there.
    pub address_outside: bool,
    /// Whether the connection path decides home or away at sign-in.
    /// Otherwise the address decides. Never used for authentication.
    pub path_home: Option<bool>,
}

/// A session's token: 256 random bits, as hex. Given to the client once,
/// never stored, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken {
    token: String,
    browser_marker: String,
}

impl SessionToken {
    /// The browser marker survives signing out. It grants no access.
    pub fn browser_marker(&self) -> &str {
        &self.browser_marker
    }

    /// The token, for the one place it goes: the cookie.
    pub fn expose(&self) -> &str {
        &self.token
    }
}

impl std::fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionToken(…)")
    }
}

/// Who is signed in, as they see themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub account: Uuid,
    pub account_name: String,
    pub profile: Uuid,
    pub profile_name: String,
    pub role: Role,
    /// The profile is the account's main profile.
    pub main: bool,
    /// An administrator set the account's password: the person chooses
    /// their own before anything else.
    pub password_change_needed: bool,
    /// When the profile's picture was set; none without one.
    pub picture: Option<i64>,
    /// The profile's theme, font set and text size, for the client to draw
    /// before anything else.
    pub appearance: household::Appearance,
    /// Two-step sign-in is required and the account has no second step: it
    /// sets one up before anything else (accounts.md#two-step-sign-in).
    pub two_step_setup_needed: bool,
    /// The account has a second step: its two-step sign-in is on, or it
    /// has a passkey that works.
    pub second_step: bool,
    /// Its two-step sign-in is on: changes ask for the second step.
    pub two_step: bool,
    /// It has a passkey that works, to confirm with.
    pub passkeys: bool,
    /// It has a password: without one it can't set up two-step sign-in
    /// (accounts.md#two-step-sign-in).
    pub password: bool,
    /// Requiring two-step turned the account's on with its passkeys: its
    /// recovery codes wait to be shown.
    pub recovery_codes_due: bool,
}

/// A sign-in that worked: the session's token, and who it's for.
#[derive(Debug)]
pub struct SignedIn {
    pub token: SessionToken,
    pub me: Me,
}

/// Why a session ended without its person signing out, for their sign-in
/// page to say (accounts.md#sessions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The server was restored from a backup, which signs everyone out.
    ServerRestored,
    /// Two-step sign-in became required, and the account had no second
    /// step: it sets one up at its next sign-in.
    TwoStepRequired,
}

/// Who a session is for, as each request finds it: read afresh each
/// time, so a change of role applies at once. The household's rules take
/// it as who asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionViewer {
    pub session: Uuid,
    pub account: Uuid,
    pub profile: Uuid,
    pub role: Role,
    /// The profile is the account's main profile.
    pub main: bool,
    /// Administration was confirmed recently.
    pub confirmed: bool,
    /// When that ends, unless it's used before.
    pub confirmed_until: i64,
    /// An administrator set the account's password: the person changes it
    /// before anything else (accounts.md#passwords).
    pub password_change_needed: bool,
    /// An administrator by a single sign-on provider's group, not by a
    /// stored role (accounts.md#openid-connect): administration is
    /// confirmed only through the provider, and its use never extends it.
    pub granted: bool,
    /// Two-step sign-in is required and the account has none: it sets one
    /// up before anything else.
    pub two_step_setup_needed: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AccountsError {
    #[error("the {field} is refused: {why}")]
    Invalid { field: &'static str, why: Refused },
    /// Said the same whether the name or the password was wrong.
    #[error("the sign-in name or password is wrong")]
    WrongNameOrPassword,
    #[error("the setup code is wrong")]
    WrongCode,
    #[error("the server is already set up: sign in")]
    SetupDone,
    #[error("too many wrong setup codes: restart the server for a new one")]
    SetupLocked,
    #[error("too many attempts: try again in {} s", .retry_after.as_secs())]
    TooManyAttempts { retry_after: Duration },
    /// No Quick Connect request waits with that code: never given, expired,
    /// or approved already.
    #[error("no Quick Connect code like that is waiting")]
    CodeNotWaiting,
    /// Too many wrong Quick Connect codes: approving is locked for a while.
    #[error("Quick Connect is locked for {} s after too many wrong codes", .retry_after.as_secs())]
    QuickConnectLocked { retry_after: Duration },
    /// Not there, or not the asker's to see.
    #[error("not found")]
    NotFound,
    #[error("not allowed: {0:?}")]
    Forbidden(Forbid),
    /// Administration needs the account's password again.
    #[error("administration needs the password again")]
    ConfirmationRequired,
    /// The account's own password, asked again, is wrong.
    #[error("the password is wrong")]
    WrongPassword,
    /// Switching to the profile needs its PIN.
    #[error("the profile's PIN is needed")]
    PinNeeded,
    #[error("the PIN is wrong")]
    WrongPin,
    /// 100 wrong PINs in a row: it works again once it's set again.
    #[error("the PIN stopped working after too many wrong tries")]
    PinLocked,
    /// The action can't happen as things are.
    #[error("can't now: {0:?}")]
    Conflict(Clash),
    /// The right password, and the account's two-step is on: the sign-in
    /// waits for its second step.
    #[error("the sign-in waits for its second step")]
    TwoStepDue(Box<two_step::SecondStepDue>),
    /// A two-step code isn't taken: needed, wrong, used, or the app's codes
    /// stopped.
    #[error("the code isn't taken: {0:?}")]
    CodeRefused(two_step::CodeRefused),
    /// Too many wrong two-step codes for the account: wait.
    #[error("too many wrong codes: try again in {} s", .retry_after.as_secs())]
    CodesLocked { retry_after: Duration },
    /// A passkey isn't taken.
    #[error("the passkey isn't taken: {0:?}")]
    PasskeyRefused(passkeys::PasskeyRefused),
    /// No sign-in waits for its second step with that ticket: never given,
    /// expired, taken, or the server restarted.
    #[error("no sign-in waits for its second step: sign in again")]
    SecondStepGone,
    /// The server lacks the key needed to seal or open this secret.
    #[error("the server has no secret.key")]
    NoSecretKey,
    /// Password sign-in can't go off: these accounts sign in only with a
    /// password.
    #[error("{} accounts sign in only with a password", .0.len())]
    PasswordOnly(Vec<two_step::Named>),
    /// A single sign-on provider couldn't be checked or used.
    #[error(transparent)]
    Provider(sso::KindError),
    #[error(transparent)]
    Hash(#[from] HashError),
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for AccountsError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

/// Why a field is refused, for the API to say in the request's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("a name needs 1 to {NAME_AT_MOST} characters, none of them unprintable")]
    Name,
    #[error(transparent)]
    Password(#[from] WeakPassword),
    #[error("that sign-in name is taken")]
    Taken,
    #[error("a PIN is 4 to 6 digits")]
    Pin,
    #[error("not a language tag")]
    Language,
    #[error("subtitles are off, foreign or always")]
    Subtitles,
    #[error("not one of the names the server knows")]
    Appearance,
    #[error("a picture is a PNG, JPEG or WebP of at most 1 MiB")]
    Picture,
    #[error("a role is administrator or member")]
    Role,
    #[error("an invitation lasts 1 to 30 days")]
    Expiry,
    #[error("a note has at most {NAME_AT_MOST} characters")]
    Note,
    #[error("the limits can't be read")]
    Limits,
    #[error("an age limit is 0 to 21")]
    Age,
    #[error("a rating needs its country and its name")]
    Rating,
    #[error("a birthday needs a month and a year, not in the future")]
    Birthday,
    #[error("a label needs 1 to {} characters, none of them unprintable", ::limits::LABEL_AT_MOST)]
    Label,
    #[error("a list of labels has at most {}", ::limits::LABELS_AT_MOST)]
    TooManyLabels,
    #[error("a group's name needs 1 to {} characters, none of them unprintable", sso::GROUP_AT_MOST)]
    Group,
    #[error("not a kind of provider this server has")]
    Kind,
    #[error("an address is http:// or https:// and a host, with no query")]
    Address,
    #[error("another issuer needs its own client secret")]
    NewIssuerSecret,
    #[error("the password is needed")]
    PasswordNeeded,
    #[error("passkeys work at an HTTPS address with a domain name, or localhost, and no path")]
    PasskeysAddress,
}

/// Why something isn't allowed, for the API to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forbid {
    /// Administrators only.
    AdminsOnly,
    /// Only the owner makes administrators, hands ownership over, and
    /// manages accounts with an administrator.
    OwnerOnly,
    /// The account's own pages are its main profile's.
    MainProfileOnly,
    /// Another profile of the account: its main profile looks after it.
    NotYours,
    /// The owner's account can't be disabled or deleted.
    TheOwner,
    /// The owner's role changes only by handing over.
    OwnersRole,
    /// Not done to one's own account from Settings (disabling, deleting,
    /// setting its password): its password is changed in Account.
    Yourself,
    /// The main profile goes only with its account.
    MainProfile,
    /// A profile can't be an administrator while its account's main
    /// profile is a member.
    AdminUnderMember,
    /// Only the profile itself or its account's main profile sets its PIN.
    PinNotYours,
    /// An administrator set the account's password: it's changed before
    /// anything else (accounts.md#passwords).
    PasswordChangeNeeded,
    /// Quick Connect is turned off (Settings → Other apps).
    QuickConnectOff,
    /// Only the profile itself sets its theme, font set and text size.
    AppearanceNotYours,
    /// Only the profile itself turns its autoplay on or off.
    PlayingNotYours,
    /// An administrator by a provider's group confirms through the
    /// provider, never with a password.
    ConfirmThroughProvider,
    /// Only an administrator who has a second step requires one of
    /// everyone.
    NoSecondStep,
    /// Password sign-in is off: the provider signs in (the owner's password
    /// still does from the home network).
    PasswordSignInOff,
    /// Two-step sign-in is required: the account sets it up before
    /// anything else.
    TwoStepSetupNeeded,
    /// The account's password signs in to the Jellyfin-compatible API no
    /// more, as its two-step sign-in is on: apps use Quick Connect or an
    /// app password.
    UseQuickConnect,
    /// Likewise, as the server requires two-step sign-in.
    TwoStepRequiredUseQuickConnect,
    /// The account's two-step sign-in is on: what takes its second step
    /// (changing its password) is done in the web client, not an app.
    SecondStepInWebClient,
}

/// Why an action can't happen now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clash {
    /// An account has at most [`PROFILES_AT_MOST`] profiles.
    TooManyProfiles,
    /// The invitation was used, withdrawn, or it expired: which.
    InvitationGone(Gone),
    /// The invitation's limits can't be read (kept by another version):
    /// it makes no account without them.
    InvitationUnreadable,
    /// Ownership goes to another account's main profile that's an
    /// administrator.
    NotAnAdministrator,
    /// The account is disabled.
    Disabled,
    /// A profile has at most [`app_passwords::APP_PASSWORDS_AT_MOST`] app
    /// passwords.
    TooManyAppPasswords,
    /// The account has a link through this provider already.
    AlreadyLinked,
    /// The account has no link through this provider.
    NotLinked,
    /// The identity, or the account, is linked through this provider
    /// already (meanwhile).
    LinkedElsewhere,
    /// The provider is off, or this server doesn't have its kind.
    ProviderOff,
    /// A new issuer is another provider: it unlinks the accounts linked to
    /// the old one, which the owner agrees to first.
    IssuerChange,
    /// The server's environment sets the provider: it's changed there.
    SetByEnvironment,
    /// Accounts for anyone the provider signs in need the owner's word that
    /// the provider limits who reaches Bosh.
    AnyoneUnconfirmed,
    /// The link is the account's only way in: it gets a password first.
    OnlyWayIn,
    /// The link is the account's only way in while password sign-in is
    /// off, though it has a password.
    OnlyWayInWhileOff,
    /// The account has no password: it can't be given ownership, or set
    /// two-step sign-in up (its provider's own second step applies).
    NoPassword,
    /// No app is being set up for this session (it expired, or was
    /// finished or replaced): start again.
    SetupGone,
    /// The account's two-step sign-in is on (meanwhile).
    TwoStepOn,
    /// The account's two-step sign-in is off.
    TwoStepOff,
    /// Two-step sign-in is required of everyone: it can't be turned off,
    /// only moved to another app.
    TwoStepRequired,
    /// Where passkeys belong isn't chosen yet.
    NoPasskeysPlace,
    /// The account has no passkey that works here.
    NoPasskeys,
    /// An account has at most [`passkeys::PASSKEYS_AT_MOST`] passkeys.
    TooManyPasskeys,
    /// That passkey was added already.
    PasskeyAdded,
    /// The account's last second step: it can't go while two-step sign-in
    /// is required, until another is added.
    LastSecondStep,
    /// The account's recovery codes aren't waiting to be made.
    RecoveryCodesNotDue,
}

/// How an invitation went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    Used,
    Expired,
    Withdrawn,
}

impl From<WeakPassword> for AccountsError {
    fn from(err: WeakPassword) -> Self {
        Self::Invalid { field: "password", why: Refused::Password(err) }
    }
}

/// An account whose password was right.
struct Checked {
    id: Uuid,
    name: String,
    password_change_needed: bool,
    /// The password's hash that was checked: a session it starts is
    /// written only while it's still the account's, so a password an
    /// administrator set meanwhile isn't beaten by the old one.
    password_hash: Option<String>,
}

/// The profile a [`Checked`] sign-in is for: the account's main profile,
/// or an app password's.
struct CheckedProfile {
    id: Uuid,
    name: String,
    role: Role,
    main: bool,
    picture: Option<i64>,
    appearance: household::Appearance,
    /// The app password it signed in with, if it did.
    app_password: Option<Uuid>,
}

/// What a sign-in takes as its password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    /// The account's password: the web client, and asking for it again.
    Password,
    /// The account's password, or one of its app passwords: the
    /// Jellyfin-compatible API's name-and-password sign-in alone.
    PasswordOrAppPassword,
    /// One of the account's app passwords alone: the Jellyfin-compatible
    /// API's sign-in while password sign-in is off. The account's own
    /// password isn't checked, so the answer says nothing of whether it
    /// was right.
    AppPassword,
}

struct Setup {
    code: Option<String>,
    from_an_address: Window<Option<IpAddr>>,
    wrong_in_all: usize,
}

pub(crate) struct Attempts {
    failures: alerts::Failures,
    from_an_address: Window<(String, Option<IpAddr>)>,
    from_all: Window<String>,
    /// Sign-in failures from each address, by [`limits::address_key`],
    /// across every name.
    across_names: Window<IpAddr>,
    /// Wrong PINs for each profile (accounts.md#pins).
    pins: Window<Uuid>,
    /// Wrong invitation codes from each address, by
    /// [`limits::address_key`].
    invitations: Window<Option<IpAddr>>,
    /// Wrong Quick Connect codes typed by each account
    /// (jellyfin.md#quick-connect).
    quick_connect_codes: Lockout<Uuid>,
    /// Quick Connect codes started from each address.
    quick_connect_starts: Window<Option<IpAddr>>,
    /// Sign-ins through a provider started, by address; and by everyone
    /// the server can't tell apart.
    sso_starts: AddressWindow,
    /// Wrong two-step codes for each account (accounts.md#two-step-sign-in).
    pub(crate) two_step_codes: Window<Uuid>,
}

/// An attempt counted before it's checked, taken back when it's dropped
/// unless it's [kept](Counted::keep): one that was right, couldn't be
/// checked, or whose request was dropped mid-check (the client gone, the
/// time limit) uses up no attempt.
#[must_use]
pub(crate) struct Counted<'a> {
    accounts: &'a Accounts,
    take_back: Option<TakeBack<'a>>,
}

/// What takes a [`Counted`] attempt back.
type TakeBack<'a> = Box<dyn FnOnce(&mut Attempts) + Send + 'a>;

impl Counted<'_> {
    /// It was wrong: it stays counted.
    pub(crate) fn keep(mut self) {
        self.take_back = None;
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        if let Some(take_back) = self.take_back.take() {
            take_back(&mut self.accounts.attempts());
        }
    }
}

struct Inner {
    context: Context,
    db: Db,
    passwords: Passwords,
    setup: Mutex<Setup>,
    attempts: Mutex<Attempts>,
    /// The limits' part, once it's given ([`Accounts::with_limits`]).
    limits: OnceLock<Arc<dyn ProfileLimitsSink>>,
    /// Single sign-on's kinds, secrets and flows ([`sso`]).
    sso: sso::flows::Sso,
    /// Told when answering apps looking for servers is turned on or off.
    discovery_changed: tokio::sync::watch::Sender<()>,
    /// Told when the accounts that live here may have changed
    /// ([`Accounts::home_changes`]).
    home_changed: tokio::sync::watch::Sender<()>,
    /// Told when sign-ins may have ended: whenever a session or a Jellyfin
    /// token is deleted (signed out, ended in Sessions or Apps and devices,
    /// signed out everywhere, an account disabled or deleted, a profile
    /// deleted, a provider unlinked, a Quick Connect approval undone, a
    /// device's sign-in replaced, a profile's least recently used past the
    /// most it holds). Not for those swept away long unused.
    sign_ins_ended: tokio::sync::watch::Sender<()>,
    /// Uses of sessions and Jellyfin tokens not written yet, by their ids:
    /// recording a use waits for the database's writer, which a request
    /// mustn't (a scan can hold it for seconds), so it's written beside the
    /// request, and a use counts from here meanwhile.
    touched: Mutex<Arc<UsesPending>>,
    /// Ended sessions and Jellyfin tokens being removed beside requests,
    /// each once.
    removing: Mutex<HashSet<Uuid>>,
    /// Two-step sign-in's key, and sign-ins waiting for their second step.
    two_step: two_step::TwoStep,
    moonbase_sealer: OnceLock<seal::Sealer>,
    /// Passkeys' challenges waiting for their answers.
    passkeys: passkeys::Ceremonies,
}

/// A use of a session or Jellyfin token of `account`, not written yet.
#[derive(Clone, Copy)]
struct Use {
    account: Uuid,
    at: i64,
}

/// The uses not written yet, by their session's or Jellyfin token's id.
#[derive(Clone, Default)]
struct UsesPending(HashMap<Uuid, Use>);

impl UsesPending {
    /// When the session or token `id` was last used, `written` being what
    /// the database had.
    fn last_used(&self, id: Uuid, written: i64) -> i64 {
        self.0.get(&id).map_or(written, |used| written.max(used.at))
    }

    /// When any of `account`'s was last used, `written` being what the
    /// database had.
    fn last_used_by(&self, account: Uuid, written: i64) -> i64 {
        self.0.values().filter(|used| used.account == account).map(|used| used.at).fold(written, i64::max)
    }
}

/// The accounts. Cheap to clone.
#[derive(Clone)]
pub struct Accounts {
    inner: Arc<Inner>,
}

/// A name for a person or a profile: trimmed, 1 to 64 characters, nothing
/// unprintable.
fn check_name(field: &'static str, value: &str) -> Result<String, AccountsError> {
    let value = value.trim();
    let chars = value.chars().count();
    if chars == 0 || chars > NAME_AT_MOST || value.chars().any(char::is_control) {
        return Err(AccountsError::Invalid { field, why: Refused::Name });
    }
    Ok(value.to_owned())
}

/// A setup code as people may type it: any case, with or without dashes
/// and spaces.
fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| !matches!(c, '-' | ' ')).flat_map(char::to_uppercase).collect()
}

/// Compares in the same time whatever matches, so a code can't be found
/// a character at a time.
fn same(a: &[u8], b: &[u8]) -> bool {
    subtle::ConstantTimeEq::ct_eq(a, b).into()
}

/// The hash a session's `token` is kept by; none for what can't be one.
pub(crate) fn session_hash(token: &str) -> Option<Vec<u8>> {
    (token.len() == TOKEN_LEN * 2 && token.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash_token(token))
}

fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

impl Accounts {
    pub fn new(context: Context, db: Db) -> Self {
        let setup =
            Setup { code: None, from_an_address: Window::new(ATTEMPTS_WINDOW, SETUP_FROM_AN_ADDRESS), wrong_in_all: 0 };
        let attempts = Attempts {
            failures: alerts::Failures::default(),
            from_an_address: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_AN_ADDRESS),
            from_all: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_ALL),
            across_names: Window::new(ATTEMPTS_WINDOW, FAILURES_ACROSS_NAMES),
            pins: Window::new(ATTEMPTS_WINDOW, pins::WRONG_PINS),
            invitations: Window::new(ATTEMPTS_WINDOW, invitations::WRONG_CODES),
            quick_connect_codes: Lockout::new(
                quick_connect::WRONG_CODES_WINDOW,
                quick_connect::WRONG_CODES,
                quick_connect::LOCKED_FOR,
            ),
            quick_connect_starts: Window::new(quick_connect::STARTS_WINDOW, quick_connect::STARTS_FROM_AN_ADDRESS),
            sso_starts: AddressWindow::new(
                sso::flows::STARTS_WINDOW,
                sso::flows::STARTS_FROM_AN_ADDRESS,
                sso::flows::STARTS_SHARED,
            ),
            two_step_codes: Window::new(ATTEMPTS_WINDOW, two_step::WRONG_CODES),
        };
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                passwords: Passwords::new(),
                setup: Mutex::new(setup),
                attempts: Mutex::new(attempts),
                limits: OnceLock::new(),
                sso: sso::flows::Sso::default(),
                discovery_changed: tokio::sync::watch::Sender::new(()),
                home_changed: tokio::sync::watch::Sender::new(()),
                sign_ins_ended: tokio::sync::watch::Sender::new(()),
                touched: Mutex::default(),
                removing: Mutex::new(HashSet::new()),
                two_step: two_step::TwoStep::default(),
                moonbase_sealer: OnceLock::new(),
                passkeys: passkeys::Ceremonies::default(),
            }),
        }
    }

    /// Gives new profiles their limits through `sink`, the limits' part;
    /// without it, a new profile has none ([`NoLimits`]). Set once, as the
    /// server starts.
    pub fn with_limits(self, sink: Arc<dyn ProfileLimitsSink>) -> Self {
        if self.inner.limits.set(sink).is_err() {
            tracing::error!("the limits' part was given twice: the first stays");
        }
        self
    }

    /// Each time the household's accounts may have changed from now on
    /// (one marked home or no longer, made home, disabled or deleted, a new
    /// owner) or one of their profiles was deleted, once it's saved: what keeps
    /// them reads them again (casting's devices, casting.md#who-may-cast).
    pub fn home_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.inner.home_changed.subscribe()
    }

    fn home_changed(&self) {
        self.inner.home_changed.send_replace(());
    }

    /// Each time sign-ins may have ended from now on, browsers' and apps',
    /// once it's saved: what one holds open (a socket, what it plays)
    /// checks it again at once, rather than at its next timed check. It
    /// doesn't say whose, so every one checks; sign-ins end seldom.
    pub fn sign_ins_ended(&self) -> tokio::sync::watch::Receiver<()> {
        self.inner.sign_ins_ended.subscribe()
    }

    /// Tells [`Accounts::sign_ins_ended`]'s listeners: called after the
    /// write commits, so a check made then sees it.
    pub fn sign_ins_may_have_ended(&self) {
        self.inner.sign_ins_ended.send_replace(());
    }

    fn limits(&self) -> &dyn ProfileLimitsSink {
        match self.inner.limits.get() {
            Some(sink) => sink.as_ref(),
            None => &NoLimits,
        }
    }

    fn now(&self) -> i64 {
        self.inner.context.now_ms()
    }

    fn elapsed(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    fn setup_state(&self) -> MutexGuard<'_, Setup> {
        self.inner.setup.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn touched(&self) -> MutexGuard<'_, Arc<UsesPending>> {
        self.inner.touched.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The uses not written yet. Taken before a sign-in's row is read: a
    /// use written meanwhile is then in one or the other.
    fn uses_pending(&self) -> Arc<UsesPending> {
        self.touched().clone()
    }

    /// Records with `write`, beside the request, that the session or
    /// Jellyfin token `id` of `account` was used at `now`: the writer may be
    /// busy for seconds, and a sign-in whose use can't be written now still
    /// works. Requests sent together record one.
    fn record_use<W>(&self, id: Uuid, account: Uuid, now: i64, write: W)
    where
        W: Future<Output = Result<(), AccountsError>> + Send + 'static,
    {
        {
            let mut touched = self.touched();
            if touched.0.get(&id).is_some_and(|used| now - used.at <= ms(TOUCH_EVERY)) {
                return;
            }
            Arc::make_mut(&mut touched).0.insert(id, Use { account, at: now });
        }
        let accounts = self.clone();
        tokio::spawn(async move {
            // A use that can't be written is let go: the database stays
            // what every other reader goes by.
            if let Err(err) = write.await {
                tracing::warn!("can't record a sign-in's use: {err}");
            }
            // Read from the database again, unless it was used since.
            let mut touched = accounts.touched();
            if touched.0.get(&id).is_some_and(|used| used.at == now) {
                Arc::make_mut(&mut touched).0.remove(&id);
            }
        });
    }

    /// Removes the ended session or Jellyfin token `id` with `remove`,
    /// beside the request as uses are written, once however many ask.
    /// `remove` checks it's still ended.
    fn remove_beside<R>(&self, id: Uuid, remove: R)
    where
        R: Future<Output = Result<(), AccountsError>> + Send + 'static,
    {
        if !self.removing().insert(id) {
            return;
        }
        let accounts = self.clone();
        tokio::spawn(async move {
            if let Err(err) = remove.await {
                tracing::warn!("can't remove an ended sign-in: {err}");
            }
            accounts.removing().remove(&id);
        });
    }

    fn removing(&self) -> MutexGuard<'_, HashSet<Uuid>> {
        self.inner.removing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn attempts(&self) -> MutexGuard<'_, Attempts> {
        self.inner.attempts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts an attempt with `count` before it's checked, so many at once
    /// can't all pass before the first is found wrong; or how long to wait,
    /// when `wait` says it can't be tried now. The answer takes it back
    /// with `take_back` when it's dropped, unless it's kept.
    pub(crate) fn count_attempt<'a>(
        &'a self,
        wait: impl FnOnce(&mut Attempts) -> Option<Duration>,
        count: impl FnOnce(&mut Attempts),
        take_back: impl FnOnce(&mut Attempts) + Send + 'a,
    ) -> Result<Counted<'a>, AccountsError> {
        let mut attempts = self.attempts();
        if let Some(retry_after) = wait(&mut attempts) {
            return Err(AccountsError::TooManyAttempts { retry_after });
        }
        count(&mut attempts);
        Ok(Counted { accounts: self, take_back: Some(Box::new(take_back)) })
    }

    /// An attempt that counts against no limit: a passkey, which can't be
    /// guessed.
    pub(crate) fn uncounted(&self) -> Counted<'_> {
        Counted { accounts: self, take_back: None }
    }

    fn random<const N: usize>(&self) -> [u8; N] {
        let mut bytes = [0; N];
        self.inner.context.random().fill(&mut bytes);
        bytes
    }

    /// Whether the server still needs its first account.
    pub async fn setup_needed(&self) -> Result<bool, AccountsError> {
        let any = sqlx::query_scalar!("SELECT EXISTS (SELECT 1 FROM accounts) AS \"any: bool\"")
            .fetch_one(self.inner.db.read())
            .await?;
        Ok(!any)
    }

    /// The setup code to print in the log, while the server has no account:
    /// made now, kept until the first account is made or the server
    /// restarts.
    pub async fn setup_code(&self) -> Result<Option<String>, AccountsError> {
        if !self.setup_needed().await? {
            return Ok(None);
        }
        let mut setup = self.setup_state();
        if setup.code.is_none() {
            let bytes: [u8; CODE_LEN] = self.random();
            let code = bytes.iter().map(|b| char::from(CODE_ALPHABET[usize::from(b % 32)])).collect();
            setup.code = Some(code);
        }
        Ok(setup.code.as_deref().map(|c| format!("{}-{}-{}", &c[..4], &c[4..8], &c[8..])))
    }

    /// Checks the setup code, while the server still has no account, with
    /// the same limits as setting up: for what a new server does with it
    /// other than make the first account (restoring a backup,
    /// ops.md#restoring).
    pub async fn check_setup_code(&self, code: &str, device: &Device) -> Result<(), AccountsError> {
        // Asked of the database, not only of the code's being there: a
        // server with an account restores only from Settings.
        if !self.setup_needed().await? {
            return Err(AccountsError::SetupDone);
        }
        // The code is made when first asked for; with no account yet, a
        // guess before then is wrong like any other.
        if self.setup_state().code.is_none() {
            self.setup_code().await?;
        }
        let now = self.elapsed();
        let mut setup = self.setup_state();
        let Some(expected) = setup.code.clone() else {
            return Err(AccountsError::SetupDone);
        };
        if setup.wrong_in_all >= SETUP_IN_ALL {
            return Err(AccountsError::SetupLocked);
        }
        if let Some(retry_after) = setup.from_an_address.wait(&device.address, now) {
            return Err(AccountsError::TooManyAttempts { retry_after });
        }
        if !same(normalize_code(code).as_bytes(), expected.as_bytes()) {
            setup.from_an_address.count(device.address, now);
            setup.wrong_in_all += 1;
            return Err(AccountsError::WrongCode);
        }
        Ok(())
    }

    /// Makes the first account with the setup code; its main profile is
    /// the owner. Signs in on `device`.
    pub async fn setup(
        &self,
        code: &str,
        name: &str,
        password: &str,
        profile_name: Option<&str>,
        device: &Device,
    ) -> Result<SignedIn, AccountsError> {
        self.setup_with_email(code, name, password, profile_name, device, None).await
    }

    pub async fn setup_with_email(
        &self,
        code: &str,
        name: &str,
        password: &str,
        profile_name: Option<&str>,
        device: &Device,
        email: Option<&str>,
    ) -> Result<SignedIn, AccountsError> {
        self.check_setup_code(code, device).await?;
        let name = check_name("name", name)?;
        let profile_name = check_name("profile_name", profile_name.unwrap_or(&name))?;
        check_password(password, &name)?;
        let hash = self.inner.passwords.hash(password, self.random()).await?;

        let (account, profile, now) = (self.inner.context.new_id(), self.inner.context.new_id(), self.now());
        let owner = Role::Owner as i64;
        let mut tx = self.inner.db.write().await?;
        let any =
            sqlx::query_scalar!("SELECT EXISTS (SELECT 1 FROM accounts) AS \"any: bool\"").fetch_one(&mut *tx).await?;
        if any {
            return Err(AccountsError::SetupDone);
        }
        // The owner's account is always home.
        sqlx::query!(
            "INSERT INTO accounts (id, name, password_hash, created, home) VALUES (?1, ?2, ?3, ?4, 1)",
            account,
            name,
            hash,
            now
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            profile,
            account,
            profile_name,
            owner,
            now
        )
        .execute(&mut *tx)
        .await?;
        email::initial(&mut tx, account, email).await?;
        // Setup's later steps begin.
        Self::write_setup_progress(&mut tx, &SetupProgress::fresh()).await?;
        let start = sso::SessionStart::password(now).of_a_new_account();
        let token = self.insert_session_as(&mut tx, account, profile, device, start).await?;
        tx.commit().await?;
        self.home_changed();
        self.setup_state().code = None;
        tracing::info!(account = %account, "the first account was made; its main profile is the owner");
        let me = Me {
            account,
            account_name: name,
            profile,
            profile_name,
            role: Role::Owner,
            main: true,
            password_change_needed: false,
            picture: None,
            appearance: household::Appearance::default(),
            two_step_setup_needed: false,
            second_step: false,
            two_step: false,
            passkeys: false,
            password: true,
            recovery_codes_due: false,
        };
        Ok(SignedIn { token, me })
    }

    /// Signs in with a name and password, on `device`, as the account's
    /// main profile, from away from home: [`Accounts::sign_in_from`].
    pub async fn sign_in(&self, name: &str, password: &str, device: &Device) -> Result<SignedIn, AccountsError> {
        self.sign_in_from(name, password, device, false).await
    }

    /// Signs in with a name and password, on `device`, as the account's
    /// main profile. While password sign-in is off, only the owner's
    /// password does, and only from the home network (`at_home`). Where the
    /// account's two-step is on, the sign-in waits for its second step:
    /// [`AccountsError::TwoStepDue`].
    pub async fn sign_in_from(
        &self,
        name: &str,
        password: &str,
        device: &Device,
        at_home: bool,
    ) -> Result<SignedIn, AccountsError> {
        // Away from home with password sign-in off, no password is checked:
        // none signs in, and none is worth guessing.
        let on = self.password_sign_in().await?;
        if !two_step::password_signs_in(on, None, at_home) {
            return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
        }
        let (account, profile) = self.right_password(name, password, device).await?;
        if !two_step::password_signs_in(on, Some(profile.role), at_home) {
            return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
        }
        let start = sso::SessionStart::password(self.now());
        let then = two_step::Then { return_to: None, password_hash: account.password_hash.clone() };
        if let Some(due) = self.second_step_due(account.id, profile.id, device, start, then).await? {
            return Err(AccountsError::TwoStepDue(Box::new(due)));
        }
        let mut tx = self.inner.db.write().await?;
        // A password set meanwhile (an administrator's) ends what the old
        // one began: checked in this write, which follows that one's.
        if !Self::password_still(&mut tx, account.id, account.password_hash.as_deref()).await? {
            return Err(AccountsError::WrongNameOrPassword);
        }
        let token = self.insert_session(&mut tx, account.id, profile.id, device).await?;
        tx.commit().await?;
        let me = self.me(account.id, profile.id).await?.ok_or(AccountsError::NotFound)?;
        Ok(SignedIn { token, me })
    }

    /// Checks a name and password from `device`, by the attempt limits
    /// (accounts.md#passwords): the account, and its main profile, if they
    /// are right and the account isn't disabled.
    async fn right_password(
        &self,
        name: &str,
        password: &str,
        device: &Device,
    ) -> Result<(Checked, CheckedProfile), AccountsError> {
        self.right_sign_in(name, password, device, Takes::Password).await
    }

    /// Checks a name and password from `device` as [`Self::right_password`]
    /// does, taking an app password of the account in place of its password
    /// where `takes` says so (accounts.md#apps-and-tools): then the profile
    /// is the app password's. Either counts against the same limits.
    async fn right_sign_in(
        &self,
        name: &str,
        password: &str,
        device: &Device,
        takes: Takes,
    ) -> Result<(Checked, CheckedProfile), AccountsError> {
        // No account has a longer name, and no password is longer: refused
        // before anything is kept, so a name of a megabyte isn't held in
        // the limits for their window, nor a password of one hashed.
        if name.trim().chars().count() > NAME_AT_MOST || password.chars().count() > PASSWORD_AT_MOST {
            // While password sign-in is off, refused as every other is.
            return Err(match takes {
                Takes::AppPassword => AccountsError::Forbidden(Forbid::PasswordSignInOff),
                _ => AccountsError::WrongNameOrPassword,
            });
        }
        let key = name.trim().to_lowercase();
        let by_address = (key.clone(), device.address);
        // Whatever the name: only for a client on the internet at its own
        // address.
        let across = limits::address_key(device.address).filter(|_| device.address_outside);
        // Counted before the password is checked; taken back if it was
        // right, couldn't be checked, or the request was dropped meanwhile.
        let at = self.elapsed();
        let counted = self.count_attempt(
            // The longest wait of those that hold it, so a retry then isn't
            // refused again.
            |attempts| {
                let across = across.and_then(|address| attempts.across_names.wait(&address, at));
                [attempts.from_an_address.wait(&by_address, at), attempts.from_all.wait(&key, at), across]
                    .into_iter()
                    .flatten()
                    .max()
            },
            |attempts| {
                attempts.from_an_address.count(by_address.clone(), at);
                attempts.from_all.count(key.clone(), at);
                if let Some(address) = across {
                    attempts.across_names.count(address, at);
                }
            },
            {
                let (by_address, key) = (by_address.clone(), key.clone());
                move |attempts| {
                    attempts.from_an_address.uncount(&by_address, at);
                    attempts.from_all.uncount(&key, at);
                    if let Some(address) = across {
                        attempts.across_names.uncount(&address, at);
                    }
                }
            },
        )?;
        let trimmed = name.trim();
        let row = sqlx::query!(
            r#"SELECT id AS "id: Uuid", name, password_hash, disabled AS "disabled: bool",
                      password_change_needed AS "password_change_needed: bool"
               FROM accounts WHERE name = ?1"#,
            trimmed
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        // An app password is checked first, by its hash: it's 120 random
        // bits, so it needs no slow hash, and one that isn't the account's
        // goes on to be checked as its password, as long as any other.
        let app_password = match takes {
            // Looked up whether or not the name is an account's, so it takes
            // as long either way.
            Takes::PasswordOrAppPassword | Takes::AppPassword => self.app_password_of(password).await?,
            Takes::Password => None,
        };
        if let Some(row) = row.as_ref().filter(|r| !r.disabled)
            && let Some((account, profile)) = app_password
            && account == row.id
        {
            // This attempt is taken back, but the name's failures from this
            // address stay: an app password, which any of the account's
            // profiles can make, mustn't clear the limit on guessing the
            // account's password.
            drop(counted);
            let checked = Checked {
                id: row.id,
                name: row.name.clone(),
                password_change_needed: row.password_change_needed,
                password_hash: row.password_hash.clone(),
            };
            return Ok((checked, profile));
        }
        if takes == Takes::AppPassword {
            // No password was checked: nothing guessed, nothing counted.
            drop(counted);
            return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
        }
        let hash = row.as_ref().and_then(|r| r.password_hash.as_deref());
        // A check that can't run now (busy) counts against no limit.
        let matches = self.inner.passwords.verify(password, hash).await?;
        let account = match row {
            Some(row) if matches && !row.disabled => row,
            wrong => {
                counted.keep();
                let account = wrong.filter(|r| !r.disabled).map(|r| r.id);
                self.wrong_password(account, device.address, across);
                return Err(AccountsError::WrongNameOrPassword);
            }
        };
        // Right: this address's failures for the name start again.
        drop(counted);
        {
            let mut attempts = self.attempts();
            attempts.from_an_address.forget(&by_address);
            attempts.failures.local.forget(&(account.id, device.address));
        }

        let profile = sqlx::query!(
            r#"SELECT p.id AS "id: Uuid", p.name, p.role, pp.updated AS "picture?: i64", p.theme, p.fonts, p.text_size
               FROM profiles p LEFT JOIN profile_pictures pp ON pp.profile_id = p.id
               WHERE p.account_id = ?1 AND p.main = 1"#,
            account.id
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::WrongNameOrPassword)?;
        Ok((
            Checked {
                id: account.id,
                name: account.name,
                password_change_needed: account.password_change_needed,
                password_hash: account.password_hash,
            },
            CheckedProfile {
                id: profile.id,
                name: profile.name,
                role: Role::from_number(profile.role),
                main: true,
                picture: profile.picture,
                appearance: household::Appearance::kept(&profile.theme, &profile.fonts, &profile.text_size),
                app_password: None,
            },
        ))
    }

    /// Whether `account` still has the password whose hash was checked,
    /// and isn't disabled: in the write that starts a session with it.
    async fn password_still(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        hash: Option<&str>,
    ) -> Result<bool, AccountsError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM accounts WHERE id = ?1 AND disabled = 0 AND password_hash IS ?2)
               AS "still!: bool""#,
            account,
            hash
        )
        .fetch_one(&mut **tx)
        .await?)
    }

    async fn insert_session(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        profile: Uuid,
        device: &Device,
    ) -> Result<SessionToken, AccountsError> {
        self.insert_session_as(tx, account, profile, device, sso::SessionStart::password(self.now())).await
    }

    /// Starts a session as `start` says: signed in through a provider's
    /// link, or with the password.
    pub(crate) async fn insert_session_as(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        profile: Uuid,
        device: &Device,
        start: sso::SessionStart,
    ) -> Result<SessionToken, AccountsError> {
        let token = self.hex::<TOKEN_LEN>();
        let (id, hash, now) = (self.inner.context.new_id(), hash_token(&token), self.now());
        // At any sign-in, every account's sessions that ended go, and why
        // sessions ended is forgotten once they'd have ended anyway.
        self.write_uses_pending(tx).await?;
        let (idle_since, began_after) = (now - ms(SESSION_IDLE), now - ms(SESSION_AT_MOST));
        sqlx::query!("DELETE FROM sessions WHERE last_used < ?1 OR created < ?2", idle_since, began_after)
            .execute(&mut **tx)
            .await?;
        sqlx::query!("DELETE FROM ended_sessions WHERE last_used < ?1 OR created < ?2", idle_since, began_after)
            .execute(&mut **tx)
            .await?;
        let user_agent = &device.user_agent.text;
        let address = device.address.map(|a| a.to_string()).unwrap_or_default();
        let marker = device.user_agent.marker(self);
        let sign_in_device = NewSignIn {
            device: SignInDevice::Browser(user_agent.clone()),
            address: address.clone(),
            path_home: device.path_home,
            at: now,
        }
        .remember(tx, account, &marker, start.new_account)
        .await?;
        let hint = match (start.link, start.sign_out_hint.as_deref()) {
            (Some(link), Some(hint)) => self.seal_sign_out_hint(tx, link, id, hint).await?,
            _ => None,
        };
        let (hint_nonce, hint_sealed) = hint.map(|h| (h.nonce, h.sealed)).unzip();
        sqlx::query!(
            "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used, confirmed_until, user_agent,
                                   address, link_id, confirmed_by_link, sign_out_hint_nonce, sign_out_hint_sealed, path_home, sign_in_device)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            id,
            hash,
            account,
            profile,
            now,
            start.confirmed_until,
            user_agent,
            address,
            start.link,
            start.confirmed_by_link,
            hint_nonce,
            hint_sealed, device.path_home, sign_in_device
        )
        .execute(&mut **tx)
        .await?;
        Ok(SessionToken { token, browser_marker: marker })
    }

    /// Who the session with `token` is for, if it's still good: not ended,
    /// not idle 30 days, not a year old, its account not disabled.
    pub async fn session(&self, token: &str) -> Result<Option<SessionViewer>, AccountsError> {
        self.find_session(token, true).await
    }

    /// The session `token` opens, as [`Accounts::session`], without counting
    /// as its use: for a connection that checks its sign-in still holds
    /// (the remote socket), which mustn't keep an idle session alive.
    pub async fn session_untouched(&self, token: &str) -> Result<Option<SessionViewer>, AccountsError> {
        self.find_session(token, false).await
    }

    async fn find_session(&self, token: &str, touch: bool) -> Result<Option<SessionViewer>, AccountsError> {
        let Some(hash) = session_hash(token) else { return Ok(None) };
        let pending = self.uses_pending();
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT s.id AS "id: Uuid", s.account_id AS "account: Uuid", s.profile_id AS "profile: Uuid",
                      s.created, s.last_used, s.confirmed_until, s.confirmed_by_link AS "confirmed_by_link: bool",
                      p.role, p.main AS "main: bool",
                      a.disabled AS "disabled: bool", a.password_change_needed AS "password_change_needed: bool",
                      (SELECT MAX(g.admin_until) FROM admin_grants g
                       WHERE g.account_id = s.account_id AND g.admin_until > ?2) AS "admin_until?: i64",
                      EXISTS (SELECT 1 FROM two_step_setup_needed n WHERE n.account_id = s.account_id)
                          AS "two_step_setup_needed!: bool"
               FROM sessions s JOIN accounts a ON a.id = s.account_id JOIN profiles p ON p.id = s.profile_id
               WHERE s.token_hash = ?1"#,
            hash,
            now
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let Some(row) = row else { return Ok(None) };
        let last_used = pending.last_used(row.id, row.last_used);
        let ended = now - last_used > ms(SESSION_IDLE) || now - row.created > ms(SESSION_AT_MOST);
        if ended || row.disabled {
            if ended {
                let accounts = self.clone();
                self.remove_beside(row.id, async move { accounts.remove_ended_session(row.id, now).await });
            }
            return Ok(None);
        }
        if touch && now - last_used > ms(TOUCH_EVERY) {
            let accounts = self.clone();
            self.record_use(row.id, row.account, now, async move { accounts.touch_session(row.id, now).await });
        }
        let stored = Role::from_number(row.role);
        let role = sso::effective_role(stored, row.main, row.admin_until);
        let granted = role != stored;
        Ok(Some(SessionViewer {
            session: row.id,
            account: row.account,
            profile: row.profile,
            role,
            main: row.main,
            // An administrator by a provider's group confirms only through
            // the provider: a password sign-in doesn't count.
            confirmed: row.confirmed_until > now && (!granted || row.confirmed_by_link),
            confirmed_until: row.confirmed_until,
            password_change_needed: row.password_change_needed,
            granted,
            two_step_setup_needed: row.two_step_setup_needed,
        }))
    }

    /// Checks administration is confirmed without extending it, for what's
    /// asked again on its own (Activity's lists), which isn't use.
    pub fn administration_held(&self, viewer: &SessionViewer) -> Result<(), AccountsError> {
        if !viewer.role.is_admin() {
            return Err(AccountsError::Forbidden(Forbid::AdminsOnly));
        }
        if !viewer.confirmed {
            return Err(AccountsError::ConfirmationRequired);
        }
        Ok(())
    }

    /// Checks `viewer` may use administration now: an administrator's
    /// profile, with administration confirmed in the last
    /// [`CONFIRMED_FOR`]. Using it keeps it confirmed that long again.
    pub async fn administration(&self, viewer: &SessionViewer) -> Result<(), AccountsError> {
        if !viewer.role.is_admin() {
            return Err(AccountsError::Forbidden(Forbid::AdminsOnly));
        }
        if !viewer.confirmed {
            return Err(AccountsError::ConfirmationRequired);
        }
        // Confirmed through a provider for an administrator by its group:
        // 4 hours from when it was given, not from its last use.
        if viewer.granted {
            return Ok(());
        }
        let now = self.now();
        let until = now + ms(CONFIRMED_FOR);
        // Written at most once a minute, and only ever later. Not due, the
        // writer isn't waited for: it may be busy for seconds.
        if viewer.confirmed_until >= until - ms(TOUCH_EVERY) {
            return Ok(());
        }
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE sessions SET confirmed_until = ?2 WHERE id = ?1 AND confirmed_until > ?3 AND confirmed_until < ?4",
            viewer.session,
            until,
            now,
            until - ms(TOUCH_EVERY)
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Confirms administration in `viewer`'s session with the account's
    /// password, and its second step where two-step is on
    /// (accounts.md#confirming-for-administration). Wrong ones count toward
    /// the account's sign-in and code limits. While password sign-in is
    /// off, only the owner's password confirms, from the home network.
    pub async fn confirm(
        &self,
        viewer: &SessionViewer,
        password: &str,
        given: Option<passkeys::Given<'_>>,
        device: &Device,
        at_home: bool,
    ) -> Result<(), AccountsError> {
        if viewer.granted {
            return Err(AccountsError::Forbidden(Forbid::ConfirmThroughProvider));
        }
        let role = if viewer.main { viewer.role } else { main_role(self.inner.db.read(), viewer.account).await? };
        if !two_step::password_signs_in(self.password_sign_in().await?, Some(role), at_home) {
            return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
        }
        // None given: asked for, not checked as a wrong one.
        let password = two_step::needed(Some(password))?;
        self.prove(viewer.account, password, given, device).await?;
        self.confirmed_now(viewer.session).await
    }

    /// Administration is confirmed in `session` from now.
    pub(crate) async fn confirmed_now(&self, session: Uuid) -> Result<(), AccountsError> {
        let until = self.now() + ms(CONFIRMED_FOR);
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE sessions SET confirmed_until = ?2, confirmed_by_link = 0 WHERE id = ?1", session, until)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Checks the password of `account`, asked again of someone signed in
    /// to it, by the sign-in limits.
    pub(crate) async fn own_password(
        &self,
        account: Uuid,
        password: &str,
        device: &Device,
    ) -> Result<(), AccountsError> {
        let name = sqlx::query_scalar!("SELECT name FROM accounts WHERE id = ?1", account)
            .fetch_optional(self.inner.db.read())
            .await?
            .ok_or(AccountsError::NotFound)?;
        match self.right_password(&name, password, device).await {
            Ok(_) => Ok(()),
            Err(AccountsError::WrongNameOrPassword) => Err(AccountsError::WrongPassword),
            Err(err) => Err(err),
        }
    }

    /// Removes session `id` if it has ended by `now`: idle too long or too
    /// old, as the database has it.
    async fn remove_ended_session(&self, id: Uuid, now: i64) -> Result<(), AccountsError> {
        let (idle_since, began_after) = (now - ms(SESSION_IDLE), now - ms(SESSION_AT_MOST));
        let mut tx = self.inner.db.write().await?;
        let ended = sqlx::query!(
            "DELETE FROM sessions WHERE id = ?1 AND (last_used < ?2 OR created < ?3)",
            id,
            idle_since,
            began_after
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if ended.rows_affected() > 0 {
            self.sign_ins_may_have_ended();
        }
        Ok(())
    }

    /// Writes the uses not written yet in `tx`, before it ends what's long
    /// unused: a sign-in just used isn't. Only ever later, as each is
    /// written on its own.
    pub(crate) async fn write_uses_pending(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    ) -> Result<(), AccountsError> {
        for (id, used) in &self.uses_pending().0 {
            for table in [
                sqlx::query!("UPDATE sessions SET last_used = ?2 WHERE id = ?1 AND last_used < ?2", id, used.at),
                sqlx::query!("UPDATE jellyfin_tokens SET last_used = ?2 WHERE id = ?1 AND last_used < ?2", id, used.at),
            ] {
                table.execute(&mut **tx).await?;
            }
        }
        Ok(())
    }

    async fn touch_session(&self, id: Uuid, now: i64) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE sessions SET last_used = MAX(last_used, ?2) WHERE id = ?1", id, now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Ends the sessions the tokens in `tokens` open, if any: a browser's,
    /// as it's signed out, or signed in anew with the token `now`
    /// (accounts.md#sessions). One that can't be ended is logged, and the
    /// others end. Whether any ended: the caller then tells
    /// ([`Accounts::sign_ins_may_have_ended`]).
    pub async fn end_sessions(&self, tokens: &[String], now: Option<&str>) -> bool {
        let now = now.map(hash_token);
        let mut any = false;
        for hash in tokens.iter().filter_map(|token| session_hash(token)) {
            match self.end_session_kept_by(&hash, now.as_deref()).await {
                Ok(ended) => any |= ended,
                Err(err) => tracing::warn!("a session a browser held can't be ended: {err}"),
            }
        }
        any
    }

    /// Ends the session whose token's hash is `hash`, if it's there still.
    /// Its push subscriptions go on with the one `now` is the hash of, when
    /// that's of the same account: the client sends the signed-in profile's
    /// again as it opens, but not those of the account's other profiles there.
    /// Both at once, so a subscription is never left with a session on its way
    /// out.
    async fn end_session_kept_by(&self, hash: &[u8], now: Option<&[u8]>) -> Result<bool, AccountsError> {
        let found = sqlx::query_scalar!(r#"SELECT id AS "id: Uuid" FROM sessions WHERE token_hash = ?1"#, hash)
            .fetch_optional(self.inner.db.read())
            .await?;
        // A cookie left from a session gone already takes no write.
        let Some(id) = found else { return Ok(false) };
        let mut tx = self.inner.db.write().await?;
        if let Some(now) = now {
            sqlx::query!(
                "UPDATE push_subscriptions SET session_id = n.id FROM sessions n, sessions b
                 WHERE push_subscriptions.session_id = b.id AND b.id = ?1 AND n.token_hash = ?2
                     AND n.account_id = b.account_id",
                id,
                now
            )
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query!("DELETE FROM sessions WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Why the session `token` opened ended, when it ended without its
    /// person signing out and would still be good otherwise: for a request
    /// whose session opens nothing.
    pub async fn ended_why(&self, token: &str) -> Result<Option<Ended>, AccountsError> {
        let Some(hash) = session_hash(token) else { return Ok(None) };
        let row = sqlx::query!("SELECT reason, created, last_used FROM ended_sessions WHERE token_hash = ?1", hash)
            .fetch_optional(self.inner.db.read())
            .await?;
        let now = self.now();
        let row = row.filter(|row| now - row.last_used <= ms(SESSION_IDLE) && now - row.created <= ms(SESSION_AT_MOST));
        Ok(row.and_then(|row| match row.reason.as_str() {
            "server_restored" => Some(Ended::ServerRestored),
            "two_step_required" => Some(Ended::TwoStepRequired),
            _ => None,
        }))
    }

    /// Whether `account` is of the household: marked home, or the owner's,
    /// which always is, and not disabled. Its profiles may cast to the
    /// network's devices (casting.md#who-may-cast).
    pub async fn is_home(&self, account: Uuid) -> Result<bool, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT EXISTS (
                   SELECT 1 FROM accounts a WHERE a.id = ?1 AND a.disabled = 0
                     AND (a.home = 1 OR EXISTS (SELECT 1 FROM profiles p WHERE p.account_id = a.id AND p.role = 1))
               ) AS "home!: bool""#,
            account
        )
        .fetch_one(self.inner.db.read())
        .await?;
        Ok(row.home)
    }

    /// Whether `account` is the owner's.
    pub(crate) async fn is_owners(&self, account: Uuid) -> Result<bool, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT EXISTS (SELECT 1 FROM profiles WHERE account_id = ?1 AND role = 1) AS "owners!: bool""#,
            account
        )
        .fetch_one(self.inner.db.read())
        .await?;
        Ok(row.owners)
    }

    /// Who `profile` of `account` is.
    pub async fn me(&self, account: Uuid, profile: Uuid) -> Result<Option<Me>, AccountsError> {
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT a.name AS account_name, p.name AS profile_name, p.role, p.main AS "main: bool",
                      a.password_change_needed AS "password_change_needed: bool", pp.updated AS "picture?: i64",
                      p.theme, p.fonts, p.text_size,
                      (SELECT MAX(g.admin_until) FROM admin_grants g
                       WHERE g.account_id = a.id AND g.admin_until > ?3) AS "admin_until?: i64",
                      EXISTS (SELECT 1 FROM two_step_setup_needed n WHERE n.account_id = a.id)
                          AS "two_step_setup_needed!: bool",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id) AS "two_step!: bool",
                      EXISTS (SELECT 1 FROM working_passkeys w WHERE w.account_id = a.id) AS "passkeys!: bool",
                      a.password_hash IS NOT NULL AS "password!: bool",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id AND t.recovery_codes_due = 1)
                          AS "recovery_codes_due!: bool"
               FROM profiles p JOIN accounts a ON a.id = p.account_id
                    LEFT JOIN profile_pictures pp ON pp.profile_id = p.id
               WHERE p.id = ?1 AND a.id = ?2"#,
            profile,
            account,
            now
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|row| Me {
            account,
            account_name: row.account_name,
            profile,
            profile_name: row.profile_name,
            role: sso::effective_role(Role::from_number(row.role), row.main, row.admin_until),
            main: row.main,
            password_change_needed: row.password_change_needed,
            picture: row.picture,
            appearance: household::Appearance::kept(&row.theme, &row.fonts, &row.text_size),
            two_step_setup_needed: row.two_step_setup_needed,
            second_step: row.two_step || row.passkeys,
            two_step: row.two_step,
            passkeys: row.passkeys,
            password: row.password,
            recovery_codes_due: row.recovery_codes_due,
        }))
    }

    /// A profile's name; none once it's gone.
    pub async fn profile_name(&self, profile: Uuid) -> Result<Option<String>, AccountsError> {
        Ok(sqlx::query_scalar!("SELECT name FROM profiles WHERE id = ?1", profile)
            .fetch_optional(self.inner.db.read())
            .await?)
    }

    /// The owner's name, as their main profile has it: for the words that
    /// name who runs the server to someone signed in. None before setup.
    pub async fn owner_name(&self) -> Result<Option<String>, AccountsError> {
        Ok(sqlx::query_scalar!("SELECT name FROM profiles WHERE role = 1 ORDER BY main DESC LIMIT 1")
            .fetch_optional(self.inner.db.read())
            .await?)
    }
}

/// A profile in its household, for its limits (accounts.md#limits).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HouseholdProfile {
    pub id: Uuid,
    pub account: Uuid,
    pub name: String,
    pub role: Role,
    /// It's its account's main profile.
    pub main: bool,
    /// It has a PIN.
    pub has_pin: bool,
    /// Its account's main profile: id, role and name.
    pub main_profile: Option<(Uuid, Role, String)>,
}

impl Accounts {
    /// `profile` in its household: its account, role and name, and its
    /// account's main profile.
    pub async fn household_profile(&self, profile: Uuid) -> Result<Option<HouseholdProfile>, AccountsError> {
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT p.id AS "id!: Uuid", p.account_id AS "account!: Uuid", p.name, p.role, p.main AS "main!: bool",
                      p.pin_hash IS NOT NULL AS "has_pin!: bool",
                      m.id AS "main_id?: Uuid", m.role AS "main_role?: i64", m.name AS "main_name?: String",
                      (SELECT MAX(g.admin_until) FROM admin_grants g
                       WHERE g.account_id = p.account_id AND g.admin_until > ?2) AS "admin_until?: i64"
               FROM profiles p LEFT JOIN profiles m ON m.account_id = p.account_id AND m.main = 1
               WHERE p.id = ?1"#,
            profile,
            now
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        // An administrator by a provider's group is one for its limits too.
        Ok(row.map(|r| HouseholdProfile {
            id: r.id,
            account: r.account,
            name: r.name,
            role: sso::effective_role(Role::from_number(r.role), r.main, r.admin_until),
            main: r.main,
            has_pin: r.has_pin,
            main_profile: match (r.main_id, r.main_role, r.main_name) {
                (Some(id), Some(role), Some(name)) => {
                    Some((id, sso::effective_role(Role::from_number(role), true, r.admin_until), name))
                }
                _ => None,
            },
        }))
    }

    /// Every profile on the server: what's shown without knowing whose
    /// request it is must be what every one of them sees
    /// (jellyfin.md#collections-playlists-and-editing).
    pub async fn every_profile(&self) -> Result<Vec<Uuid>, AccountsError> {
        Ok(sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM profiles ORDER BY id"#)
            .fetch_all(self.inner.db.read())
            .await?)
    }
}

/// Limits read the household from here (`::limits::Household`).
impl ::limits::Household for Accounts {
    fn who<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<::limits::Who>, String>> + Send + 'a>> {
        Box::pin(async move {
            let found = self.household_profile(profile).await.map_err(|err| err.to_string())?;
            Ok(found.map(|p| ::limits::Who {
                profile: p.id,
                admin: p.role.is_admin(),
                main: p.main_profile.map(|(id, role, _)| ::limits::MainProfile { id, admin: role.is_admin() }),
            }))
        })
    }
}

/// The stored role of `account`'s main profile.
pub(crate) async fn main_role<'e>(db: impl sqlx::SqliteExecutor<'e>, account: Uuid) -> Result<Role, AccountsError> {
    let role = sqlx::query_scalar!("SELECT role FROM profiles WHERE account_id = ?1 AND main = 1", account)
        .fetch_optional(db)
        .await?
        .ok_or(AccountsError::NotFound)?;
    Ok(Role::from_number(role))
}

/// A wait ([`AccountsError`]'s `retry_after`) in whole seconds, rounded up:
/// asked again then, it's over.
pub fn whole_seconds(wait: Duration) -> u64 {
    (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_said_in_whole_seconds_never_too_short() {
        for (wait, seconds) in [(0, 1), (900, 1), (59_900, 60), (60_000, 60)] {
            assert_eq!(whole_seconds(Duration::from_millis(wait)), seconds, "{wait} ms");
        }
    }

    #[test]
    fn codes_are_read_however_theyre_typed() {
        assert_eq!(normalize_code("abcd-efgh jkmn"), "ABCDEFGHJKMN");
        assert!(same(b"ABC", b"ABC"));
        assert!(!same(b"ABC", b"ABD"));
        assert!(!same(b"ABC", b"ABCD"));
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(check_name("name", "  Sam ").unwrap(), "Sam");
        assert!(check_name("name", "   ").is_err());
        assert!(check_name("name", &"x".repeat(65)).is_err());
        assert!(check_name("name", "Sam\u{0}").is_err());
    }

    /// A sign-in used just before it would end, that use not written yet as
    /// the writer is busy, outlives the clean-up of another's sign-in.
    #[tokio::test]
    async fn a_use_not_written_yet_keeps_its_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        let context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(5)));
        let accounts = Accounts::new(context, db.clone());
        let device = Device {
            user_agent: "Firefox".into(),
            address: Some("192.168.1.2".parse().unwrap()),
            path_home: None,
            address_outside: true,
        };
        let code = accounts.setup_code().await.unwrap().unwrap();
        let web = accounts.setup(&code, "Sam", "correct horse battery", None, &device).await.unwrap();
        let sam = accounts.session(web.token.expose()).await.unwrap().unwrap();
        let app = |n: usize| AppDevice {
            app: "Swiftfin".into(),
            device: "iPad".into(),
            device_id: format!("ipad-{n}"),
            version: "1.3".into(),
        };
        let sign_in = async |tx: &mut _, n| {
            let id = accounts.inner.context.new_id();
            let made = jellyfin::MadeBy::Password;
            let token =
                accounts.insert_jellyfin_token(tx, id, sam.account, sam.profile, &app(n), None, None, made).await;
            token.unwrap().0
        };
        let mut tx = db.write().await.unwrap();
        let ipad = sign_in(&mut tx, 0).await;
        tx.commit().await.unwrap();

        // Used in the last second of each one's idle time, with the writer
        // held; then another signs in, first in line for it.
        let last_second = |idle: Duration| idle.checked_sub(Duration::from_secs(1)).unwrap();
        clock.advance(last_second(SESSION_IDLE));
        let mut tx = db.write().await.unwrap();
        assert!(accounts.session(web.token.expose()).await.unwrap().is_some());
        clock.advance(Duration::from_secs(2));
        accounts.insert_session(&mut tx, sam.account, sam.profile, &device).await.unwrap();
        tx.commit().await.unwrap();
        assert!(accounts.session(web.token.expose()).await.unwrap().is_some(), "used 2 seconds before");

        clock.advance(last_second(jellyfin::JELLYFIN_IDLE - SESSION_IDLE) - Duration::from_secs(1));
        let mut tx = db.write().await.unwrap();
        assert!(accounts.jellyfin_token(ipad.expose()).await.unwrap().is_some());
        clock.advance(Duration::from_secs(2));
        sign_in(&mut tx, 1).await;
        tx.commit().await.unwrap();
        assert!(accounts.jellyfin_token(ipad.expose()).await.unwrap().is_some(), "used 2 seconds before");

        // Nor is one just used the longest unused, past the most kept.
        let mut tx = db.write().await.unwrap();
        for n in 2..jellyfin::JELLYFIN_TOKENS_AT_MOST {
            clock.advance(Duration::from_secs(1));
            sign_in(&mut tx, usize::try_from(n).unwrap()).await;
        }
        tx.commit().await.unwrap();
        clock.advance(Duration::from_secs(120));
        let mut tx = db.write().await.unwrap();
        assert!(accounts.jellyfin_token(ipad.expose()).await.unwrap().is_some());
        sign_in(&mut tx, 1_000).await;
        tx.commit().await.unwrap();
        assert!(accounts.jellyfin_token(ipad.expose()).await.unwrap().is_some(), "another made way");
    }
}
