//! Two-step sign-in ([accounts.md](../../../specs/accounts.md#two-step-sign-in)),
//! requiring it of everyone, and password sign-in turned off while single
//! sign-on is on ([Password sign-in](../../../specs/accounts.md#password-sign-in)).
//!
//! - **Second steps**: a code from an authenticator app (TOTP, RFC 6238:
//!   HMAC-SHA1, 6 digits, 30-second steps, which every app reads), or one
//!   of ten recovery codes, each used once, or one of the account's
//!   passkeys ([`crate::passkeys`]).
//! - **Kept**: the app's secret sealed with a key from `secret.key`
//!   (ops.md#keys), bound to its account; recovery codes as SHA-256 hashes
//!   (80 random bits each), so they still sign in when that key is lost. A
//!   code works once: the step of the last one taken is kept.
//! - **Limits**: 5 wrong codes in 15 minutes per account; after 100 in a
//!   row the app's codes stop until an app is set up again, and only a
//!   recovery code follows the password.
//! - **Signing in in two steps**: the right password (or a provider's
//!   sign-in without its own second factor, or Tailscale's) gives a ticket
//!   rather than a session, kept in memory for 10 minutes; the second step
//!   turns it into one. A restart means signing in again.
//! - **Setting an app up**: a secret shown waits in memory, for the
//!   session that asked, until a code from it turns two-step on or moves
//!   it to that app.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use context::ms;
use ring::hmac;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::household::end_everything;
use crate::passkeys::{Given, Key, Used};
use crate::sso::SessionStart;
use crate::{
    Accounts, AccountsError, Clash, Counted, Device, Forbid, Refused, Role, SessionToken, SessionViewer, SignedIn,
    TOKEN_LEN, hash_token,
};

/// Seconds a code lasts.
const STEP_SECS: i64 = 30;
/// Steps before and after the current one whose codes still work: clocks
/// drift, and typing a code takes a few seconds.
const DRIFT_STEPS: i64 = 1;
const DIGITS: usize = 6;
/// 160 bits, as RFC 4226 recommends.
const SECRET_BYTES: usize = 20;
/// Wrong codes in a row after which the app's codes stop.
const WRONG_IN_A_ROW: i64 = crate::pins::WRONG_IN_A_ROW;
/// Wrong codes for an account allowed in 15 minutes.
pub(crate) const WRONG_CODES: usize = 5;
/// Recovery codes made at a time.
const RECOVERY_CODES: usize = 10;
/// Characters of a recovery code, 5 bits each.
const RECOVERY_CHARS: usize = 16;
/// Crockford's base32: no I, L, O or U, which pass for other characters.
const RECOVERY_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
/// How long a sign-in waits for its second step after the password.
pub const SECOND_STEP_LASTS: Duration = Duration::from_secs(10 * 60);
/// How long a secret shown to set an app up waits for its first code.
const SETUP_LASTS: Duration = Duration::from_secs(15 * 60);
/// Wrong first codes before the secret shown is dropped: guessing it would
/// hand out recovery codes.
const SETUP_TRIES: u32 = 5;
/// Sign-ins waiting for their second step, at most: a bound on memory.
const TICKETS_AT_MOST: usize = 1000;
/// Of those, an account's at most.
const TICKETS_AN_ACCOUNT: usize = 5;
/// A session this new was signed in just now, with the password (or a
/// provider): setting an app up in it asks for no password again.
const FRESH_SESSION: Duration = Duration::from_secs(10 * 60);
/// The key authenticator apps' secrets are sealed with, from `secret.key`
/// for this purpose alone.
const APP_PURPOSE: &[u8] = b"bosh accounts: authenticator apps' secrets, XChaCha20-Poly1305, v1";

/// A second step that follows the password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// A code from the authenticator app.
    App,
    /// One of the account's passkeys.
    Passkey,
    /// One of its recovery codes.
    Recovery,
}

impl Way {
    pub fn name(self) -> &'static str {
        match self {
            Self::App => "totp",
            Self::Passkey => "passkey",
            Self::Recovery => "recovery",
        }
    }
}

/// What a second step can be, for an account whose two-step is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The ways that work now.
    pub ways: Vec<Way>,
    /// The app's codes stopped after 100 wrong in a row.
    pub stopped: bool,
}

/// A sign-in that waits for its second step: its ticket, for the client to
/// hold, and what can follow.
#[derive(Debug)]
pub struct SecondStepDue {
    pub ticket: Ticket,
    pub asked: Asked,
}

/// A ticket for a sign-in waiting for its second step: 256 random bits, as
/// hex. Given to the client once, kept in memory only by its hash.
#[derive(Clone, PartialEq, Eq)]
pub struct Ticket(String);

impl Ticket {
    /// The ticket, for the one place it goes: its cookie.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ticket(…)")
    }
}

/// A second step taken: the session, and how many recovery codes are left
/// after one was used.
#[derive(Debug)]
pub struct SecondStepTaken {
    pub signed_in: SignedIn,
    pub taken: CodeTaken,
    /// Where a provider's sign-in was going, kept with its ticket: the
    /// page goes on there.
    pub return_to: Option<String>,
}

/// Why a code isn't taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeRefused {
    /// None was given where two-step is on: what can be.
    Needed(Asked),
    /// It isn't the app's code now, nor a recovery code left.
    Wrong,
    /// The app's code was used already: the next one works.
    Used,
    /// The app's codes stopped after 100 wrong in a row: a recovery code.
    Stopped,
    /// The app's secret doesn't open with this server's `secret.key`: a
    /// recovery code, then set the app up again.
    Unreadable,
}

/// A code taken as a second step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodeTaken {
    /// Recovery codes left, when one was used.
    pub recovery_codes_left: Option<i64>,
    /// The app's codes stopped after 100 wrong in a row: someone may know
    /// the password.
    pub stopped: bool,
}

/// An account's two-step sign-in, as Account → Sign-in shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoStepView {
    pub on: bool,
    /// The server requires it: it can't be turned off, only moved.
    pub required: bool,
    /// When the authenticator app was set up; none without one.
    pub app_added: Option<i64>,
    /// The app's codes stopped after 100 wrong in a row.
    pub stopped: bool,
    pub recovery_codes_left: i64,
    /// Two-step was turned on by Require, with the account's passkeys: its
    /// recovery codes are made once it asks for them.
    pub recovery_codes_due: bool,
}

/// A secret for an authenticator app, waiting for its first code.
#[derive(Clone, PartialEq, Eq)]
pub struct NewApp {
    /// Base32, to type in.
    pub secret: String,
    /// `otpauth://totp/…`: what a QR code says, and a link that opens an
    /// authenticator app on the same device.
    pub uri: String,
    /// The first code must come before then.
    pub expires: i64,
    /// The first code needs the password with it.
    pub password_needed: bool,
}

impl std::fmt::Debug for NewApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewApp").field("expires", &self.expires).finish_non_exhaustive()
    }
}

/// An account named, for lists of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: Uuid,
    /// Its main profile's name, as the household knows it; not the
    /// sign-in name.
    pub name: String,
}

/// How people sign in, server-wide, as Settings → Users → Sign-in shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInSettings {
    pub two_step_required: bool,
    /// Passwords sign in to the web client.
    pub password_sign_in: bool,
    /// The single sign-on provider is set up and on: password sign-in can
    /// be turned off only then.
    pub provider_on: bool,
    /// Accounts with a password.
    pub with_password: i64,
    /// Of those, with a second step.
    pub with_second_step: i64,
    /// Accounts with a password and no second step: those Require signs
    /// out.
    pub without_second_step: Vec<Named>,
    /// Accounts, other than the owner's, that sign in only with a password:
    /// password sign-in stays on while there are any.
    pub password_only: Vec<Named>,
    /// Where passkeys belong; none until one is chosen.
    pub passkeys: Option<crate::passkeys::Place>,
    /// How many passkeys were made at each name, most first.
    pub passkeys_made_at: Vec<(String, i64)>,
    /// Requiring two-step just now turned the administrator's own on, with
    /// their passkeys: their recovery codes, shown once.
    pub recovery_codes: Option<Vec<String>>,
}

/// A change to how people sign in.
#[derive(Debug, Clone, Default)]
pub struct SignInSettingsChange {
    pub two_step_required: Option<bool>,
    pub password_sign_in: Option<bool>,
    /// Where passkeys belong: an origin, HTTPS at a domain name (or
    /// localhost). The owner's to choose.
    pub passkeys_address: Option<String>,
}

/// A sign-in waiting for its second step.
struct Waiting {
    account: Uuid,
    profile: Uuid,
    device: Device,
    start: SessionStart,
    since: i64,
    /// The account's [`Waits::ended`] when it began.
    ended: u64,
    then: Then,
}

/// What a sign-in waiting for its second step keeps for when it's taken.
pub(crate) struct Then {
    /// Where a provider's sign-in was going.
    pub return_to: Option<String>,
    /// The password's hash that began it: it signs in only while that's
    /// still the account's password.
    pub password_hash: Option<String>,
}

/// Sign-ins waiting for their second step.
#[derive(Default)]
struct Waits {
    /// By their tickets' hashes.
    tickets: HashMap<Vec<u8>, Waiting>,
    /// How many times each account's waiting sign-ins were ended: one
    /// claimed while they were doesn't come back, nor sign in.
    ended: HashMap<Uuid, u64>,
}

impl Waits {
    fn ended(&self, account: Uuid) -> u64 {
        self.ended.get(&account).copied().unwrap_or_default()
    }
}

/// A secret shown to set an authenticator app up.
struct Setup {
    secret: Zeroizing<[u8; SECRET_BYTES]>,
    /// The session it was shown to: only it finishes it.
    session: Uuid,
    since: i64,
    wrong: u32,
    /// The password (and the second step, while two-step was on) was
    /// given, or the session was signed in just now.
    proven: bool,
    /// Two-step was on: the code moves it to this app rather than turning
    /// it on.
    was_on: bool,
}

/// Two-step sign-in's keys and what waits in memory.
#[derive(Default)]
pub(crate) struct TwoStep {
    sealer: OnceLock<seal::Sealer>,
    /// Sign-ins waiting for their second step.
    waiting: Mutex<Waits>,
    /// Secrets shown to set an app up, by account.
    setups: Mutex<HashMap<Uuid, Setup>>,
}

impl TwoStep {
    fn waiting(&self) -> MutexGuard<'_, Waits> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn setups(&self) -> MutexGuard<'_, HashMap<Uuid, Setup>> {
        self.setups.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// An account's two-step row, as checking a code reads it.
struct Row {
    app: Option<seal::Sealed>,
    last_step: i64,
    wrong_in_a_row: i64,
    /// The account has passkeys that work.
    passkeys: bool,
}

impl Row {
    fn stopped(&self) -> bool {
        self.wrong_in_a_row >= WRONG_IN_A_ROW
    }
}

pub(crate) type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// A code as it reads, before anything is written.
enum Entered {
    /// The app's code for this step, newer than the last one used.
    App(i64),
    /// A recovery code's hash, if it's one left.
    Recovery(Vec<u8>),
    /// One of the account's passkeys, checked.
    Passkey(Used),
    Wrong,
}

/// Commits `tx` where `result` wrote what lasts: a code taken (and what
/// came with it), or a wrong one counted; anything else is rolled back.
async fn settle<T>(tx: Tx, result: Result<T, AccountsError>) -> Result<T, AccountsError> {
    if matches!(result, Ok(_) | Err(AccountsError::CodeRefused(_))) {
        tx.commit().await?;
    }
    result
}

impl Accounts {
    /// Seals authenticator apps' secrets with a key from the server's
    /// `secret.key`. Without it, apps can't be set up or their codes
    /// checked; recovery codes still work.
    pub(crate) fn two_step_key(&self, secret_key: &[u8; 32]) {
        let _ = self.inner.two_step.sealer.set(seal::Sealer::derive(secret_key, APP_PURPOSE));
    }

    fn two_step(&self) -> &TwoStep {
        &self.inner.two_step
    }

    async fn two_step_row(&self, account: Uuid) -> Result<Option<Row>, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT app_nonce, app_sealed, app_last_step, wrong_in_a_row,
                      EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = t.account_id) AS "passkeys!: bool"
               FROM two_step t WHERE account_id = ?1"#,
            account
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|r| Row {
            app: r.app_nonce.zip(r.app_sealed).map(|(nonce, sealed)| seal::Sealed { nonce, sealed }),
            last_step: r.app_last_step,
            wrong_in_a_row: r.wrong_in_a_row,
            passkeys: r.passkeys,
        }))
    }

    /// The app's secret, opened: none when it doesn't open (another
    /// `secret.key`, or none).
    fn open_app(&self, account: Uuid, sealed: &seal::Sealed) -> Option<Zeroizing<Vec<u8>>> {
        self.two_step().sealer.get()?.open(account.as_bytes(), sealed)
    }

    /// What can follow the password for an account whose two-step is
    /// `row`.
    fn asked(&self, account: Uuid, row: &Row) -> Asked {
        let mut ways = Vec::new();
        if !row.stopped() && row.app.as_ref().is_some_and(|app| self.open_app(account, app).is_some()) {
            ways.push(Way::App);
        }
        if row.passkeys {
            ways.push(Way::Passkey);
        }
        ways.push(Way::Recovery);
        Asked { ways, stopped: row.stopped() }
    }

    /// Whether `account` has a second step: its two-step is on, or it has
    /// a passkey that works.
    pub async fn has_second_step(&self, account: Uuid) -> Result<bool, AccountsError> {
        has_second_step(self.inner.db.read(), account).await
    }

    /// Whether `account`'s two-step sign-in is on.
    pub async fn two_step_on(&self, account: Uuid) -> Result<bool, AccountsError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM two_step WHERE account_id = ?1) AS "on!: bool""#,
            account
        )
        .fetch_one(self.inner.db.read())
        .await?)
    }

    // Signing in in two steps -----------------------------------------------

    /// The ticket for a sign-in of `profile` of `account` that waits for
    /// its second step, when the account's two-step is on; none when it's
    /// off and the sign-in goes straight on. `start` is how the session
    /// starts once the second step is taken, and `then` what's kept for
    /// then.
    pub(crate) async fn second_step_due(
        &self,
        account: Uuid,
        profile: Uuid,
        device: &Device,
        start: SessionStart,
        then: Then,
    ) -> Result<Option<SecondStepDue>, AccountsError> {
        let Some(row) = self.two_step_row(account).await? else { return Ok(None) };
        let asked = self.asked(account, &row);
        let ticket = self.hex::<TOKEN_LEN>();
        let now = self.now();
        let mut waits = self.two_step().waiting();
        let ended = waits.ended(account);
        let waiting = &mut waits.tickets;
        waiting.retain(|_, w| now - w.since < ms(SECOND_STEP_LASTS));
        // The oldest goes past the most: the account's own first, so one
        // account's sign-ins can't push out everyone else's.
        let account_has = waiting.values().filter(|w| w.account == account).count();
        if account_has >= TICKETS_AN_ACCOUNT || waiting.len() >= TICKETS_AT_MOST {
            let oldest = waiting
                .iter()
                .filter(|(_, w)| account_has < TICKETS_AN_ACCOUNT || w.account == account)
                .min_by_key(|(_, w)| w.since)
                .map(|(hash, _)| hash.clone());
            if let Some(oldest) = oldest {
                waiting.remove(&oldest);
            }
        }
        waiting.insert(
            hash_token(&ticket),
            Waiting { account, profile, device: device.clone(), start, since: now, ended, then },
        );
        tracing::info!(account = %account, "a sign-in waits for its second step");
        Ok(Some(SecondStepDue { ticket: Ticket(ticket), asked }))
    }

    /// The account a sign-in waiting with `ticket` is for, if it still
    /// waits.
    pub(crate) fn waiting_account(&self, ticket: &str) -> Option<Uuid> {
        let hash = crate::session_hash(ticket)?;
        let now = self.now();
        let waiting = &mut self.two_step().waiting().tickets;
        match waiting.get(&hash) {
            Some(w) if now - w.since < ms(SECOND_STEP_LASTS) => Some(w.account),
            Some(_) => {
                waiting.remove(&hash);
                None
            }
            None => None,
        }
    }

    /// What can follow the password for the sign-in waiting with `ticket`:
    /// for a page opened again mid-sign-in, or sent back by a provider.
    pub async fn second_step_asked(&self, ticket: &str) -> Result<Asked, AccountsError> {
        let account = self.waiting_account(ticket).ok_or(AccountsError::SecondStepGone)?;
        // Turned off meanwhile: the sign-in starts again.
        let row = self.two_step_row(account).await?.ok_or(AccountsError::SecondStepGone)?;
        Ok(self.asked(account, &row))
    }

    /// Takes the second step of the sign-in waiting with `ticket`: a code
    /// from the app or a recovery code, by the code limits. Right, it
    /// starts the session the password (or the provider) began.
    pub async fn second_step(&self, ticket: &str, code: &str) -> Result<SecondStepTaken, AccountsError> {
        self.second_step_given(ticket, Given::Code(code)).await
    }

    /// Takes the second step of the sign-in waiting with `ticket` with one
    /// of the account's passkeys, answering the challenge asked for it
    /// ([`Accounts::begin_second_step_passkey`]).
    pub async fn second_step_passkey(
        &self,
        ticket: &str,
        credential: &serde_json::Value,
    ) -> Result<SecondStepTaken, AccountsError> {
        self.second_step_given(ticket, Given::Passkey { session: Uuid::nil(), credential }).await
    }

    async fn second_step_given(&self, ticket: &str, given: Given<'_>) -> Result<SecondStepTaken, AccountsError> {
        let hash = crate::session_hash(ticket).ok_or(AccountsError::SecondStepGone)?;
        // Claimed before the code is checked, so two requests with it don't
        // both use a code up; back while the code is refused.
        let waiting = self.claim_waiting(&hash).ok_or(AccountsError::SecondStepGone)?;
        let account = waiting.account;
        // Turned off meanwhile (by an administrator, for someone who lost
        // their app): the sign-in starts again, with the password.
        let row = match self.two_step_row(account).await {
            Ok(Some(row)) => row,
            Ok(None) => return Err(AccountsError::SecondStepGone),
            Err(err) => return Err(self.wait_on(hash, waiting, err)),
        };
        // Ended, its password changed, or the rest, before the code is
        // looked at: the sign-in starts again. Asked again in the write.
        match self.waits_still(account, &waiting, self.inner.db.read()).await {
            Ok(true) => {}
            Ok(false) => return Err(AccountsError::SecondStepGone),
            Err(err) => return Err(self.wait_on(hash, waiting, err)),
        }
        // Read before the write, which holds only what's written: a code
        // the limits or the row refuse never waits for it. A passkey can't
        // be guessed, so it isn't counted.
        let read = match given {
            Given::Code(code) => {
                self.code_given(account, &row, Some(code)).and_then(|code| self.read_code(account, &row, code))
            }
            Given::Passkey { credential, .. } => self
                .passkey_answer(&Key::Ticket(hash.clone()), Some(account), credential)
                .await
                .map(|used| (Entered::Passkey(used), self.uncounted())),
        };
        let (entered, counted) = match read {
            Ok(read) => read,
            Err(err) => return Err(self.wait_on(hash, waiting, err)),
        };
        let written = async {
            let mut tx = self.inner.db.write().await?;
            let taken = self.take_second_step(&mut tx, &row, entered, counted, &waiting).await;
            settle(tx, taken).await
        }
        .await;
        match written {
            Ok((taken, token)) => {
                self.code_used(account, taken);
                tracing::info!(account = %account, recovery = taken.recovery_codes_left.is_some(), "a second step signed in");
                let me = self.me(account, waiting.profile).await?.ok_or(AccountsError::NotFound)?;
                let return_to = waiting.then.return_to;
                Ok(SecondStepTaken { signed_in: SignedIn { token, me }, taken, return_to })
            }
            Err(AccountsError::SecondStepGone) => Err(AccountsError::SecondStepGone),
            Err(err) => Err(self.wait_on(hash, waiting, err)),
        }
    }

    /// Uses `entered` up for the sign-in `waiting`, and writes its session,
    /// in `tx`: the code is used up only with the session, in one write, so
    /// nothing that stops the sign-in (its sessions ended, its two-step
    /// turned off, its password changed) commits between.
    async fn take_second_step(
        &self,
        tx: &mut Tx,
        row: &Row,
        entered: Entered,
        counted: Counted<'_>,
        waiting: &Waiting,
    ) -> Result<(CodeTaken, SessionToken), AccountsError> {
        let account = waiting.account;
        // Ended (its sessions ended, or its two-step: those end it in their
        // write, which this one follows), disabled or gone, its password
        // changed since it was checked, or the provider's link (for a
        // sign-in through one) removed: before a code is used, so a
        // recovery code isn't used up by a sign-in that can't start.
        if !self.waits_still(account, waiting, &mut **tx).await? {
            return Err(AccountsError::SecondStepGone);
        }
        if let Entered::Passkey(used) = &entered {
            let token =
                self.insert_session_as(tx, account, waiting.profile, &waiting.device, waiting.start.clone()).await?;
            // Removed, or stopped working, meanwhile: rolled back.
            crate::passkeys::write_use(tx, used, Some(&token), self.now()).await?;
            // As a recovery code does: the wrong codes before it start
            // over, and stopped app codes stay stopped.
            sqlx::query!(
                "UPDATE two_step SET wrong_in_a_row = 0 WHERE account_id = ?1 AND wrong_in_a_row < ?2",
                account,
                WRONG_IN_A_ROW
            )
            .execute(&mut **tx)
            .await?;
            return Ok((CodeTaken::default(), token));
        }
        let taken = self.spend_code(tx, account, row, entered, counted).await?;
        let token =
            self.insert_session_as(tx, account, waiting.profile, &waiting.device, waiting.start.clone()).await?;
        Ok((taken, token))
    }

    /// Whether the sign-in `waiting` can still start: not ended (its
    /// sessions or two-step, which end it in their write), and as
    /// [`still_waits`] reads it in `db`.
    async fn waits_still<'e, E>(&self, account: Uuid, waiting: &Waiting, db: E) -> Result<bool, AccountsError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
    {
        Ok(self.two_step().waiting().ended(account) == waiting.ended && still_waits(db, account, waiting).await?)
    }

    /// Puts a claimed sign-in back to wait on, after `err` (a code refused,
    /// or a read that failed), unless its account's sign-ins were ended
    /// meanwhile; gives back `err`.
    fn wait_on(&self, hash: Vec<u8>, waiting: Waiting, err: AccountsError) -> AccountsError {
        let mut waits = self.two_step().waiting();
        if waits.ended(waiting.account) == waiting.ended {
            waits.tickets.insert(hash, waiting);
        }
        err
    }

    /// Takes the sign-in waiting by the ticket's `hash` out, if it still
    /// waits.
    fn claim_waiting(&self, hash: &[u8]) -> Option<Waiting> {
        let now = self.now();
        self.two_step().waiting().tickets.remove(hash).filter(|w| now - w.since < ms(SECOND_STEP_LASTS))
    }

    /// Forgets the authenticator app `account` was setting up, if any.
    pub(crate) fn forget_app_setup(&self, account: Uuid) {
        self.two_step().setups().remove(&account);
    }

    /// Forgets `account`'s sign-ins waiting for their second step: its
    /// sessions ended (a password set, signing out everywhere, disabling),
    /// and so do they.
    /// Called within the write that ends them, so a sign-in finishing
    /// meanwhile, whose write follows, finds them ended.
    pub(crate) fn forget_waiting(&self, account: Uuid) {
        let mut waits = self.two_step().waiting();
        *waits.ended.entry(account).or_default() += 1;
        let gone: Vec<Vec<u8>> =
            waits.tickets.iter().filter(|(_, w)| w.account == account).map(|(hash, _)| hash.clone()).collect();
        waits.tickets.retain(|_, w| w.account != account);
        drop(waits);
        for hash in gone {
            self.forget_ticket_ceremony(&hash);
        }
    }

    /// Checks `given` as `account`'s second step: a code by the limits (5
    /// wrong in 15 minutes, and the app's codes stopping after 100 wrong in
    /// a row), or one of its passkeys. Nothing is asked of an account whose
    /// two-step is off.
    pub(crate) async fn take_code(&self, account: Uuid, given: Option<Given<'_>>) -> Result<CodeTaken, AccountsError> {
        let Some(row) = self.two_step_row(account).await? else { return Ok(CodeTaken::default()) };
        let code = match given {
            Some(passkey @ Given::Passkey { .. }) => {
                self.take_own_passkey(account, passkey).await?;
                return Ok(CodeTaken::default());
            }
            Some(Given::Code(code)) => Some(code),
            None => None,
        };
        let code = self.code_given(account, &row, code)?;
        let (entered, counted) = self.read_code(account, &row, code)?;
        let mut tx = self.inner.db.write().await?;
        let spent = self.spend_code(&mut tx, account, &row, entered, counted).await;
        let taken = settle(tx, spent).await?;
        self.code_used(account, taken);
        Ok(taken)
    }

    fn forget_wrong_codes(&self, account: Uuid) {
        let mut attempts = self.attempts();
        attempts.two_step_codes.forget(&account);
        attempts.failures.codes.forget(&account);
    }

    /// A code was used, and its write committed: the wrong ones before it
    /// are forgotten.
    fn code_used(&self, account: Uuid, taken: CodeTaken) {
        self.forget_wrong_codes(account);
        if let Some(left) = taken.recovery_codes_left {
            tracing::info!(account = %account, left, "a recovery code was used");
        }
    }

    /// The code given, trimmed; refused as needed when there's none.
    fn code_given<'c>(&self, account: Uuid, row: &Row, code: Option<&'c str>) -> Result<&'c str, AccountsError> {
        code.map(str::trim)
            .filter(|c| !c.is_empty())
            .ok_or_else(|| AccountsError::CodeRefused(CodeRefused::Needed(self.asked(account, row))))
    }

    /// Reads `code` against `account`'s two-step `row`, counted against the
    /// limits (taken back if it's right, can't be checked, or the request
    /// is dropped meanwhile), with nothing written: the limits, an app
    /// that stopped or won't open, and a code used already refuse it here.
    fn read_code<'a>(&'a self, account: Uuid, row: &Row, code: &str) -> Result<(Entered, Counted<'a>), AccountsError> {
        let at = self.elapsed();
        let counted = self
            .count_attempt(
                |attempts| attempts.two_step_codes.wait(&account, at),
                |attempts| attempts.two_step_codes.count(account, at),
                move |attempts| attempts.two_step_codes.uncount(&account, at),
            )
            .map_err(|err| match err {
                AccountsError::TooManyAttempts { retry_after } => AccountsError::CodesLocked { retry_after },
                err => err,
            })?;
        let entered = if let Some(entered) = digits(code) {
            if row.stopped() {
                return Err(AccountsError::CodeRefused(CodeRefused::Stopped));
            }
            let secret = row.app.as_ref().and_then(|app| self.open_app(account, app));
            let Some(secret) = secret else { return Err(AccountsError::CodeRefused(CodeRefused::Unreadable)) };
            match matching_step(&secret, entered, self.now().div_euclid(1000)) {
                Some(step) if step > row.last_step => Entered::App(step),
                Some(_) => return Err(AccountsError::CodeRefused(CodeRefused::Used)),
                None => Entered::Wrong,
            }
        } else if let Some(normalized) = recovery_code(code) {
            Entered::Recovery(recovery_hash(account, &normalized))
        } else {
            Entered::Wrong
        };
        Ok((entered, counted))
    }

    /// Writes what `entered` uses up in `tx`, or a wrong code's count, as
    /// [`Self::take_code`] does; [`settle`] commits it, and
    /// [`Self::code_used`] follows a code used.
    async fn spend_code(
        &self,
        tx: &mut Tx,
        account: Uuid,
        row: &Row,
        entered: Entered,
        counted: Counted<'_>,
    ) -> Result<CodeTaken, AccountsError> {
        match entered {
            Entered::App(step) => {
                // Once only, also against another sign-in with it now.
                let used = sqlx::query!(
                    "UPDATE two_step SET app_last_step = ?2, wrong_in_a_row = 0
                     WHERE account_id = ?1 AND app_last_step < ?2",
                    account,
                    step
                )
                .execute(&mut **tx)
                .await?;
                if used.rows_affected() == 1 {
                    drop(counted);
                    return Ok(CodeTaken { recovery_codes_left: None, stopped: false });
                }
                // The app's own code, used already: no guess, so it isn't
                // counted (the next one works).
                return Err(AccountsError::CodeRefused(CodeRefused::Used));
            }
            // Written with its session, in [`Self::take_second_step`].
            Entered::Passkey(_) => return Err(AccountsError::PasskeyRefused(crate::passkeys::PasskeyRefused::Failed)),
            Entered::Recovery(hash) => {
                let used =
                    sqlx::query!("DELETE FROM recovery_codes WHERE account_id = ?1 AND code_hash = ?2", account, hash)
                        .execute(&mut **tx)
                        .await?;
                if used.rows_affected() == 1 {
                    // The app's codes stay stopped until it's set up again.
                    sqlx::query!(
                        "UPDATE two_step SET wrong_in_a_row = 0 WHERE account_id = ?1 AND wrong_in_a_row < ?2",
                        account,
                        WRONG_IN_A_ROW
                    )
                    .execute(&mut **tx)
                    .await?;
                    let left =
                        sqlx::query_scalar!("SELECT COUNT(*) FROM recovery_codes WHERE account_id = ?1", account)
                            .fetch_one(&mut **tx)
                            .await?;
                    drop(counted);
                    return Ok(CodeTaken { recovery_codes_left: Some(left), stopped: row.stopped() });
                }
            }
            Entered::Wrong => {}
        }
        counted.keep();
        let wrong = sqlx::query_scalar!(
            "UPDATE two_step SET wrong_in_a_row = wrong_in_a_row + 1 WHERE account_id = ?1 RETURNING wrong_in_a_row",
            account
        )
        .fetch_optional(&mut **tx)
        .await?;
        self.wrong_second_step(tx, account).await?;
        if wrong == Some(WRONG_IN_A_ROW) {
            tracing::warn!(account = %account, "{WRONG_IN_A_ROW} wrong two-step codes in a row: the app's codes stopped");
        }
        Err(AccountsError::CodeRefused(CodeRefused::Wrong))
    }

    /// Checks it's the person: the account's password, by the sign-in
    /// limits, and its second step where two-step is on.
    pub(crate) async fn prove(
        &self,
        account: Uuid,
        password: &str,
        given: Option<Given<'_>>,
        device: &Device,
    ) -> Result<CodeTaken, AccountsError> {
        self.own_password(account, password, device).await?;
        self.take_code(account, given).await
    }

    // The account's own -----------------------------------------------------

    /// Account → Sign-in's two-step: the account's main profile's.
    pub async fn own_two_step(&self, viewer: &SessionViewer) -> Result<TwoStepView, AccountsError> {
        main_profile(viewer)?;
        let row = sqlx::query!(
            r#"SELECT t.app_added, t.wrong_in_a_row AS "wrong!: i64", t.recovery_codes_due AS "due!: bool",
                      (SELECT COUNT(*) FROM recovery_codes r WHERE r.account_id = t.account_id) AS "left!: i64"
               FROM two_step t WHERE t.account_id = ?1"#,
            viewer.account
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let required = self.sign_in_setting_required().await?;
        Ok(match row {
            Some(row) => TwoStepView {
                on: true,
                required,
                app_added: row.app_added,
                stopped: row.wrong >= WRONG_IN_A_ROW,
                recovery_codes_left: row.left,
                recovery_codes_due: row.due,
            },
            None => TwoStepView {
                on: false,
                required,
                app_added: None,
                stopped: false,
                recovery_codes_left: 0,
                recovery_codes_due: false,
            },
        })
    }

    /// A new secret for the account's authenticator app: to turn two-step
    /// on, or, while it's on, to move it to another app (or set the app up
    /// again once it stopped), which takes the password and the current
    /// second step first. Turning it on asks for the password with the
    /// first code instead, unless it's given now or the session was signed
    /// in just now (or must set it up before anything else).
    pub async fn begin_app(
        &self,
        viewer: &SessionViewer,
        password: Option<&str>,
        given: Option<Given<'_>>,
        device: &Device,
    ) -> Result<NewApp, AccountsError> {
        main_profile(viewer)?;
        let row = sqlx::query!(
            r#"SELECT a.name, a.password_hash IS NOT NULL AS "password!: bool",
                      EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id) AS "on!: bool",
                      (SELECT s.created FROM sessions s WHERE s.id = ?2 AND s.link_id IS NULL)
                          AS "password_session_began?: i64"
               FROM accounts a WHERE a.id = ?1"#,
            viewer.account,
            viewer.session
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        // Accounts without a password follow the provider's own second step.
        if !row.password {
            return Err(AccountsError::Conflict(Clash::NoPassword));
        }
        // Said now, before the app has a secret that can't be used.
        if self.two_step().sealer.get().is_none() {
            return Err(AccountsError::NoSecretKey);
        }
        let password = password.filter(|p| !p.is_empty());
        let proven = if row.on {
            self.prove(viewer.account, needed(password)?, given, device).await?;
            true
        } else if let Some(password) = password {
            self.own_password(viewer.account, password, device).await?;
            true
        } else {
            // Only a session the password began (not a provider's, nor
            // Tailscale's): it was typed just now, or must be set up first.
            row.password_session_began
                .is_some_and(|began| self.now() - began <= ms(FRESH_SESSION) || viewer.two_step_setup_needed)
        };
        let secret: Zeroizing<[u8; SECRET_BYTES]> = Zeroizing::new(self.random());
        let issuer = self.shown_server_name().await?;
        let encoded = base32(secret.as_ref());
        let uri = otpauth_uri(&issuer, &row.name, &encoded);
        let now = self.now();
        self.two_step().setups().insert(
            viewer.account,
            Setup { secret, session: viewer.session, since: now, wrong: 0, proven, was_on: row.on },
        );
        Ok(NewApp { secret: encoded, uri, expires: now + ms(SETUP_LASTS), password_needed: !proven })
    }

    /// Checks the first code from the app [`Accounts::begin_app`] showed:
    /// right, two-step turns on with ten new recovery codes (returned, to
    /// show once), or moves to that app, whose codes alone work from then.
    /// Turning it on takes the password too, unless it was given already.
    pub async fn finish_app(
        &self,
        viewer: &SessionViewer,
        code: &str,
        password: Option<&str>,
        device: &Device,
    ) -> Result<Option<Vec<String>>, AccountsError> {
        main_profile(viewer)?;
        let now = self.now();
        let (secret, proven, was_on) = {
            let setups = self.two_step().setups();
            let setup = setups
                .get(&viewer.account)
                .filter(|s| s.session == viewer.session && now - s.since < ms(SETUP_LASTS))
                .ok_or(AccountsError::Conflict(Clash::SetupGone))?;
            (setup.secret.clone(), setup.proven, setup.was_on)
        };
        if !proven {
            self.own_password(viewer.account, needed(password)?, device).await?;
        }
        let step = digits(code).and_then(|entered| matching_step(secret.as_ref(), entered, now.div_euclid(1000)));
        let Some(step) = step else {
            let mut setups = self.two_step().setups();
            if let Some(setup) = setups.get_mut(&viewer.account).filter(|s| s.secret == secret) {
                setup.wrong += 1;
                if setup.wrong >= SETUP_TRIES {
                    setups.remove(&viewer.account);
                }
            }
            return Err(AccountsError::CodeRefused(CodeRefused::Wrong));
        };
        // Taken once: another request with the same code finds it gone.
        {
            let mut setups = self.two_step().setups();
            if !setups.get(&viewer.account).is_some_and(|s| s.secret == secret) {
                return Err(AccountsError::Conflict(Clash::SetupGone));
            }
            setups.remove(&viewer.account);
        }
        let sealer = self.two_step().sealer.get().ok_or(AccountsError::NoSecretKey)?;
        let sealed = sealer.seal(self.inner.context.random(), viewer.account.as_bytes(), secret.as_ref());
        let mut tx = self.inner.db.write().await?;
        let on = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM two_step WHERE account_id = ?1) AS "on!: bool""#,
            viewer.account
        )
        .fetch_one(&mut *tx)
        .await?;
        // Changed meanwhile, from another browser: start again.
        if on != was_on {
            return Err(AccountsError::Conflict(if on { Clash::TwoStepOn } else { Clash::TwoStepOff }));
        }
        let codes = if on {
            sqlx::query!(
                "UPDATE two_step SET app_nonce = ?2, app_sealed = ?3, app_added = ?4, app_last_step = ?5,
                                     wrong_in_a_row = 0
                 WHERE account_id = ?1",
                viewer.account,
                sealed.nonce,
                sealed.sealed,
                now,
                step
            )
            .execute(&mut *tx)
            .await?;
            None
        } else {
            sqlx::query!(
                "INSERT INTO two_step (account_id, created, app_nonce, app_sealed, app_added, app_last_step)
                 VALUES (?1, ?2, ?3, ?4, ?2, ?5)",
                viewer.account,
                now,
                sealed.nonce,
                sealed.sealed,
                step
            )
            .execute(&mut *tx)
            .await?;
            Some(self.store_recovery_codes(&mut tx, viewer.account).await?)
        };
        tx.commit().await?;
        self.forget_wrong_codes(viewer.account);
        if on {
            tracing::info!(account = %viewer.account, "two-step sign-in moved to another app");
        } else {
            tracing::info!(account = %viewer.account, "two-step sign-in was turned on");
        }
        Ok(codes)
    }

    /// New recovery codes, with the password and a second step: the old
    /// ones stop working.
    pub async fn new_recovery_codes(
        &self,
        viewer: &SessionViewer,
        password: &str,
        given: Option<Given<'_>>,
        device: &Device,
    ) -> Result<Vec<String>, AccountsError> {
        main_profile(viewer)?;
        if !self.two_step_on(viewer.account).await? {
            return Err(AccountsError::Conflict(Clash::TwoStepOff));
        }
        self.prove(viewer.account, password, given, device).await?;
        let mut tx = self.inner.db.write().await?;
        let codes = self.store_recovery_codes(&mut tx, viewer.account).await?;
        sqlx::query!(
            "INSERT INTO notification_events(profile, kind, detail) VALUES (?1, 'security', 'recovery_codes')",
            viewer.profile
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!(account = %viewer.account, "new recovery codes were made");
        Ok(codes)
    }

    /// The recovery codes due to an account whose two-step Require turned
    /// on with its passkeys: made now, once, and shown once.
    pub async fn due_recovery_codes(&self, viewer: &SessionViewer) -> Result<Vec<String>, AccountsError> {
        main_profile(viewer)?;
        let mut tx = self.inner.db.write().await?;
        let due = sqlx::query!(
            "UPDATE two_step SET recovery_codes_due = 0 WHERE account_id = ?1 AND recovery_codes_due = 1",
            viewer.account
        )
        .execute(&mut *tx)
        .await?;
        if due.rows_affected() == 0 {
            return Err(AccountsError::Conflict(Clash::RecoveryCodesNotDue));
        }
        let codes = self.store_recovery_codes(&mut tx, viewer.account).await?;
        tx.commit().await?;
        tracing::info!(account = %viewer.account, "recovery codes due were made");
        Ok(codes)
    }

    /// Turns the account's own two-step off, with the password and a
    /// second step: its recovery codes stop. Not while it's required.
    pub async fn turn_off_two_step(
        &self,
        viewer: &SessionViewer,
        password: &str,
        given: Option<Given<'_>>,
        device: &Device,
    ) -> Result<(), AccountsError> {
        main_profile(viewer)?;
        if !self.two_step_on(viewer.account).await? {
            return Err(AccountsError::Conflict(Clash::TwoStepOff));
        }
        if self.sign_in_setting_required().await? {
            return Err(AccountsError::Conflict(Clash::TwoStepRequired));
        }
        self.prove(viewer.account, password, given, device).await?;
        let mut tx = self.inner.db.write().await?;
        turn_off(&mut tx, viewer.account).await?;
        self.forget_waiting(viewer.account);
        tx.commit().await?;
        self.forget_app_setup(viewer.account);
        tracing::info!(account = %viewer.account, "two-step sign-in was turned off");
        Ok(())
    }

    /// Turns another account's two-step off, for someone who has lost both
    /// their app and their recovery codes: by whoever can set its
    /// password. It signs the account out everywhere, and removes its
    /// passkeys too where `remove_passkeys` says so, or two-step is
    /// required (kept, they'd meet it again, and nothing would change).
    pub async fn turn_off_two_step_for(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
        remove_passkeys: bool,
    ) -> Result<(), AccountsError> {
        let account = self.account_row(id).await?;
        self.manage(viewer, &account).await?;
        if id == viewer.account {
            return Err(AccountsError::Forbidden(Forbid::Yourself));
        }
        let mut tx = self.inner.db.write().await?;
        if !turn_off(&mut tx, id).await? {
            return Err(AccountsError::Conflict(Clash::TwoStepOff));
        }
        let remove_passkeys = remove_passkeys || two_step_required(&mut *tx).await?;
        if remove_passkeys {
            sqlx::query!("DELETE FROM passkeys WHERE account_id = ?1", id).execute(&mut *tx).await?;
            only_way_in_stays(&mut tx, id).await?;
        }
        end_everything(&mut tx, id, None, None).await?;
        self.forget_waiting(id);
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        self.forget_app_setup(id);
        tracing::info!(account = %id, by = %viewer.account, remove_passkeys, "an administrator turned an account's two-step sign-in off");
        Ok(())
    }

    /// Replaces `account`'s recovery codes with ten new ones, returned to
    /// show once.
    pub(crate) async fn store_recovery_codes(&self, tx: &mut Tx, account: Uuid) -> Result<Vec<String>, AccountsError> {
        let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| new_recovery_code(self.random())).collect();
        sqlx::query!("DELETE FROM recovery_codes WHERE account_id = ?1", account).execute(&mut **tx).await?;
        // Codes made, none wait to be made any more.
        sqlx::query!(
            "UPDATE two_step SET recovery_codes_due = 0 WHERE account_id = ?1 AND recovery_codes_due = 1",
            account
        )
        .execute(&mut **tx)
        .await?;
        for code in &codes {
            let hash = recovery_hash(account, &recovery_code(code).unwrap_or_default());
            sqlx::query!("INSERT OR IGNORE INTO recovery_codes (account_id, code_hash) VALUES (?1, ?2)", account, hash)
                .execute(&mut **tx)
                .await?;
        }
        Ok(codes)
    }

    // The server's settings -------------------------------------------------

    /// Whether two-step sign-in is required of everyone.
    pub(crate) async fn sign_in_setting_required(&self) -> Result<bool, AccountsError> {
        two_step_required(self.inner.db.read()).await
    }

    /// Whether passwords sign in: off only while single sign-on is on, by
    /// the owner's choice. Read as on whenever it couldn't be turned off
    /// now, whatever is stored ([`password_sign_in_holds`] stores it).
    pub async fn password_sign_in(&self) -> Result<bool, AccountsError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT password_sign_in = 1 OR EXISTS (SELECT 1 FROM password_sign_in_stays_on) AS "on!: bool"
               FROM sign_in_settings WHERE id = 1"#
        )
        .fetch_one(self.inner.db.read())
        .await?)
    }

    /// How people sign in, for administrators.
    pub async fn sign_in_settings(&self, viewer: &SessionViewer) -> Result<SignInSettings, AccountsError> {
        self.administration(viewer).await?;
        self.read_sign_in_settings().await
    }

    async fn read_sign_in_settings(&self) -> Result<SignInSettings, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT s.two_step_required AS "required!: bool", s.password_sign_in AS "password!: bool",
                      EXISTS (SELECT 1 FROM sign_in_providers p WHERE p.kind = 'oidc' AND p.enabled = 1)
                          AS "provider_on!: bool",
                      (SELECT COUNT(*) FROM accounts a WHERE a.password_hash IS NOT NULL) AS "with_password!: i64"
               FROM sign_in_settings s WHERE s.id = 1"#
        )
        .fetch_one(self.inner.db.read())
        .await?;
        let without = sqlx::query!(
            r#"SELECT a.id AS "id!: Uuid", p.name FROM accounts a
               JOIN profiles p ON p.account_id = a.id AND p.main = 1
               WHERE a.password_hash IS NOT NULL
                 AND NOT EXISTS (SELECT 1 FROM accounts_with_second_step s WHERE s.account_id = a.id)
               ORDER BY p.name COLLATE NOCASE, a.id"#
        )
        .fetch_all(self.inner.db.read())
        .await?;
        Ok(SignInSettings {
            two_step_required: row.required,
            password_sign_in: row.password,
            provider_on: row.provider_on,
            with_password: row.with_password,
            with_second_step: row.with_password - i64::try_from(without.len()).unwrap_or(i64::MAX),
            without_second_step: without.into_iter().map(|r| Named { id: r.id, name: r.name }).collect(),
            password_only: self.password_only().await?,
            passkeys: self.passkeys_place().await?,
            passkeys_made_at: self.passkeys_made_at().await?,
            recovery_codes: None,
        })
    }

    /// The accounts, other than the owner's, that sign in only with a
    /// password: no link through a provider that's on.
    async fn password_only(&self) -> Result<Vec<Named>, AccountsError> {
        password_only(self.inner.db.read()).await
    }

    /// Changes how people sign in. Requiring two-step is for an
    /// administrator who has a second step: every account with a password
    /// and none is signed out everywhere, and sets it up at its next
    /// sign-in; one with passkeys that work has its two-step turned on with
    /// them, and its recovery codes are made at its next sign-in (at once,
    /// for the administrator). Password sign-in is the owner's, and goes
    /// off only while the provider is on and no account but the owner's
    /// signs in only with a password. Where passkeys belong is the
    /// owner's too.
    pub async fn change_sign_in_settings(
        &self,
        viewer: &SessionViewer,
        change: SignInSettingsChange,
    ) -> Result<SignInSettings, AccountsError> {
        self.administration(viewer).await?;
        if change.password_sign_in.is_some() || change.passkeys_address.is_some() {
            self.owner_only(viewer).await?;
        }
        if change.two_step_required == Some(true) && !self.has_second_step(viewer.account).await? {
            return Err(AccountsError::Forbidden(Forbid::NoSecondStep));
        }
        if change.password_sign_in == Some(false) {
            let settings = self.read_sign_in_settings().await?;
            if !settings.provider_on {
                return Err(AccountsError::Conflict(Clash::ProviderOff));
            }
            if !settings.password_only.is_empty() {
                return Err(AccountsError::PasswordOnly(settings.password_only));
            }
        }
        let mut tx = self.inner.db.write().await?;
        let mut signed_out = 0;
        let mut own_codes = None;
        let moved = change.passkeys_address.is_some();
        if let Some(address) = &change.passkeys_address {
            let stranded = self.move_passkeys(&mut tx, address).await?;
            // Passkeys made elsewhere stop working: still one to require
            // it with, and nobody left with only a password to turn it off?
            if change.two_step_required == Some(true) && !has_second_step(&mut *tx, viewer.account).await? {
                return Err(AccountsError::Forbidden(Forbid::NoSecondStep));
            }
            if change.password_sign_in == Some(false) {
                let password_only = password_only(&mut *tx).await?;
                if !password_only.is_empty() {
                    return Err(AccountsError::PasswordOnly(password_only));
                }
            }
            // Within the write, so a sign-in finishing meanwhile finds
            // them ended.
            for account in stranded {
                self.forget_waiting(account);
                tracing::info!(%account, "two-step went off: its passkeys moved away, and it had no recovery codes");
            }
        }
        if let Some(required) = change.two_step_required {
            let was = two_step_required(&mut *tx).await?;
            sqlx::query!("UPDATE sign_in_settings SET two_step_required = ?1 WHERE id = 1", required)
                .execute(&mut *tx)
                .await?;
            if required && !was {
                // Passkeys meet it: two-step turns on with them.
                let now = self.now();
                sqlx::query!(
                    "INSERT INTO two_step (account_id, created, recovery_codes_due)
                     SELECT a.id, ?1, 1 FROM accounts a
                     WHERE a.password_hash IS NOT NULL
                       AND NOT EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id)
                       AND EXISTS (SELECT 1 FROM working_passkeys k WHERE k.account_id = a.id)",
                    now
                )
                .execute(&mut *tx)
                .await?;
                let due = sqlx::query!(
                    "UPDATE two_step SET recovery_codes_due = 0 WHERE account_id = ?1 AND recovery_codes_due = 1",
                    viewer.account
                )
                .execute(&mut *tx)
                .await?;
                if due.rows_affected() > 0 {
                    own_codes = Some(self.store_recovery_codes(&mut tx, viewer.account).await?);
                }
                let accounts = sqlx::query_scalar!(r#"SELECT account_id AS "id!: Uuid" FROM two_step_setup_needed"#)
                    .fetch_all(&mut *tx)
                    .await?;
                for account in &accounts {
                    // Their sign-in page says why they were signed out.
                    sqlx::query!(
                        "INSERT OR REPLACE INTO ended_sessions (token_hash, reason, created, last_used)
                         SELECT token_hash, 'two_step_required', created, last_used FROM sessions WHERE account_id = ?1",
                        account
                    )
                    .execute(&mut *tx)
                    .await?;
                    end_everything(&mut tx, *account, None, None).await?;
                }
                signed_out = accounts.len();
            }
        }
        if let Some(on) = change.password_sign_in {
            // Checked again in the write: a provider turned off meanwhile
            // turns it back on below.
            sqlx::query!("UPDATE sign_in_settings SET password_sign_in = ?1 WHERE id = 1", on)
                .execute(&mut *tx)
                .await?;
            password_sign_in_holds(&mut tx).await?;
        }
        tx.commit().await?;
        if moved {
            self.passkeys_moved();
        }
        if signed_out > 0 {
            self.sign_ins_may_have_ended();
        }
        if let Some(required) = change.two_step_required {
            tracing::info!(by = %viewer.account, required, signed_out, "two-step sign-in's requirement was changed");
        }
        if let Some(on) = change.password_sign_in {
            tracing::info!(by = %viewer.account, on, "password sign-in was turned {}", if on { "on" } else { "off" });
        }
        if change.passkeys_address.is_some() {
            tracing::info!(by = %viewer.account, "where passkeys belong was changed");
        }
        let mut settings = self.read_sign_in_settings().await?;
        settings.recovery_codes = own_codes;
        Ok(settings)
    }
}

/// Whether a password signs `role`'s account in, password sign-in being
/// `on` or not: always while it's on; while it's off, only the owner's,
/// from the home network. No role yet: whether any might.
pub(crate) fn password_signs_in(on: bool, role: Option<Role>, at_home: bool) -> bool {
    on || (at_home && role.is_none_or(|r| r == Role::Owner))
}

/// Turns password sign-in back on when it's off and can't be: the
/// provider is off or gone, or some account but the owner's would sign in
/// only with a password. Called in every write that can make it so.
pub(crate) async fn password_sign_in_holds(tx: &mut Tx) -> Result<(), AccountsError> {
    let back = sqlx::query!(
        "UPDATE sign_in_settings SET password_sign_in = 1
         WHERE id = 1 AND password_sign_in = 0
           AND EXISTS (SELECT 1 FROM password_sign_in_stays_on)"
    )
    .execute(&mut **tx)
    .await?;
    if back.rows_affected() > 0 {
        tracing::info!("password sign-in was turned back on: the provider is off, or an account has only a password");
    }
    Ok(())
}

/// Whether two-step sign-in is required of everyone.
pub(crate) async fn two_step_required<'e>(db: impl sqlx::SqliteExecutor<'e>) -> Result<bool, AccountsError> {
    Ok(sqlx::query_scalar!(r#"SELECT two_step_required AS "required!: bool" FROM sign_in_settings WHERE id = 1"#)
        .fetch_one(db)
        .await?)
}

/// Turns `account`'s two-step off in `tx`: whether it was on.
pub(crate) async fn turn_off(tx: &mut Tx, account: Uuid) -> Result<bool, AccountsError> {
    let removed = sqlx::query!("DELETE FROM two_step WHERE account_id = ?1", account).execute(&mut **tx).await?;
    sqlx::query!("DELETE FROM recovery_codes WHERE account_id = ?1", account).execute(&mut **tx).await?;
    Ok(removed.rows_affected() > 0)
}

/// Refuses, within `tx`, a change that leaves `account` signing in only
/// with its password while password sign-in is off: that's the owner's to
/// turn on, never a side effect.
pub(crate) async fn only_way_in_stays(tx: &mut Tx, account: Uuid) -> Result<(), AccountsError> {
    let password_only = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM password_only_accounts WHERE account_id = ?1)
                  AND EXISTS (SELECT 1 FROM sign_in_settings WHERE id = 1 AND password_sign_in = 0)
                  AS "refused!: bool""#,
        account
    )
    .fetch_one(&mut **tx)
    .await?;
    if password_only { Err(AccountsError::Conflict(Clash::OnlyWayInWhileOff)) } else { Ok(()) }
}

/// The accounts, other than the owner's, that sign in only with a
/// password, as `db` reads them.
async fn password_only<'e>(db: impl sqlx::SqliteExecutor<'e>) -> Result<Vec<Named>, AccountsError> {
    let rows = sqlx::query!(
        r#"SELECT o.account_id AS "id!: Uuid", p.name FROM password_only_accounts o
           JOIN profiles p ON p.account_id = o.account_id AND p.main = 1
           ORDER BY p.name COLLATE NOCASE, o.account_id"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| Named { id: r.id, name: r.name }).collect())
}

/// Whether `account` has a second step, as `db` reads it.
async fn has_second_step<'e>(db: impl sqlx::SqliteExecutor<'e>, account: Uuid) -> Result<bool, AccountsError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM accounts_with_second_step WHERE account_id = ?1) AS "has!: bool""#,
        account
    )
    .fetch_one(db)
    .await?)
}

/// The password given, or why it's needed: one left out (or empty) isn't
/// checked, so it counts as no wrong one.
pub(crate) fn needed(password: Option<&str>) -> Result<&str, AccountsError> {
    password.filter(|p| !p.is_empty()).ok_or(AccountsError::Invalid { field: "password", why: Refused::PasswordNeeded })
}

/// The account's own sign-in pages are its main profile's.
pub(crate) fn main_profile(viewer: &SessionViewer) -> Result<(), AccountsError> {
    if viewer.main { Ok(()) } else { Err(AccountsError::Forbidden(Forbid::MainProfileOnly)) }
}

/// The code of `secret` for counter `step` (HOTP, RFC 4226).
fn hotp(secret: &[u8], step: u64) -> u32 {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret), &step.to_be_bytes());
    let digest = tag.as_ref();
    let offset = digest.last().map_or(0, |b| usize::from(b & 0x0f));
    let byte = |i: usize| digest.get(offset + i).copied().unwrap_or(0);
    let value = u32::from_be_bytes([byte(0) & 0x7f, byte(1), byte(2), byte(3)]);
    value % 1_000_000
}

/// The time step around `at` (unix seconds) whose code is `code`.
fn matching_step(secret: &[u8], code: u32, at: i64) -> Option<i64> {
    let current = at.div_euclid(STEP_SECS);
    (current - DRIFT_STEPS..=current + DRIFT_STEPS)
        .filter(|step| *step >= 0)
        .find(|step| u64::try_from(*step).is_ok_and(|s| hotp(secret, s) == code))
}

/// The code an authenticator app shows for `secret` at `at` (unix
/// seconds), as a test's app makes it.
pub fn code_at(secret: &[u8], at: i64) -> String {
    let step = u64::try_from(at.div_euclid(STEP_SECS)).unwrap_or(0);
    format!("{:0width$}", hotp(secret, step), width = DIGITS)
}

/// The number in a 6-digit code (`"123 456"` and `"123-456"` too).
fn digits(input: &str) -> Option<u32> {
    let code: String = input.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if code.len() == DIGITS && code.bytes().all(|b| b.is_ascii_digit()) { code.parse().ok() } else { None }
}

/// A recovery code as it's kept (`"7K2M-Q9XD 4HPT-3VWR"` → `"7k2mq9xd4hpt3vwr"`),
/// reading I and L as 1 and O as 0; none when it can't be one.
fn recovery_code(input: &str) -> Option<String> {
    let code: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_lowercase() {
            'i' | 'l' => '1',
            'o' => '0',
            c => c,
        })
        .collect();
    (code.len() == RECOVERY_CHARS && code.bytes().all(|b| RECOVERY_ALPHABET.contains(&b))).then_some(code)
}

/// A recovery code's hash, bound to its account.
fn recovery_hash(account: Uuid, code: &str) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(account.as_bytes());
    hasher.update(code.as_bytes());
    hasher.finalize().to_vec()
}

/// A code like `7k2m-q9xd-4hpt-3vwr` from 16 random bytes.
fn new_recovery_code(bytes: [u8; RECOVERY_CHARS]) -> String {
    let mut code = String::with_capacity(RECOVERY_CHARS + RECOVERY_CHARS / 4);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && i % 4 == 0 {
            code.push('-');
        }
        // 256 is a multiple of 32: every character as likely.
        code.push(char::from(RECOVERY_ALPHABET[usize::from(b & 31)]));
    }
    code
}

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// RFC 4648 base32 without padding, as authenticator apps take secrets.
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// The bytes of a base32 secret (either case, spaces and padding allowed):
/// for tests, which play the app.
pub fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let value = BASE32.iter().position(|&b| char::from(b) == c.to_ascii_uppercase())?;
        buffer = (buffer << 5) | u32::try_from(value).ok()?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).ok()?);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The `otpauth://` address authenticator apps read (Key Uri Format).
fn otpauth_uri(issuer: &str, account: &str, secret: &str) -> String {
    let (issuer, account) = (percent(issuer), percent(account));
    format!(
        "otpauth://totp/{issuer}:{account}?secret={secret}&issuer={issuer}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECS}"
    )
}

/// Percent-encodes all but unreserved characters (RFC 3986).
fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Whether the sign-in `waiting` for `account` can still start: the
/// account enabled, with two-step sign-in on, the provider's link (for a
/// sign-in through one) still there, and its password (for one begun with
/// it) the one that began it.
async fn still_waits<'e, E>(db: E, account: Uuid, waiting: &Waiting) -> Result<bool, sqlx::Error>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM accounts a WHERE a.id = ?1 AND a.disabled = 0
               AND EXISTS (SELECT 1 FROM two_step t WHERE t.account_id = a.id)
               AND (?2 IS NULL OR EXISTS (SELECT 1 FROM sign_in_links l WHERE l.id = ?2 AND l.account_id = a.id))
               AND (?3 IS NULL OR a.password_hash IS ?3))
           AS "still!: bool""#,
        account,
        waiting.start.link,
        waiting.then.password_hash
    )
    .fetch_one(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn codes_are_the_rfcs() {
        // RFC 4226, appendix D.
        let hotp_codes = [755224, 287082, 359152, 969429, 338314, 254676, 287922, 162583, 399871, 520489];
        for (counter, expected) in (0u64..).zip(hotp_codes) {
            assert_eq!(hotp(RFC_SECRET, counter), expected);
        }
        // RFC 6238, appendix B (SHA-1), the last 6 of its 8 digits.
        for (at, expected) in [
            (59, "287082"),
            (1111111109, "081804"),
            (1111111111, "050471"),
            (1234567890, "005924"),
            (2000000000, "279037"),
            (20000000000, "353130"),
        ] {
            assert_eq!(code_at(RFC_SECRET, at), expected, "at {at}");
        }
    }

    #[test]
    fn codes_work_a_step_early_or_late() {
        let at = 1_700_000_000;
        let step = at / STEP_SECS;
        let code = |s: i64| hotp(RFC_SECRET, u64::try_from(s).unwrap());
        assert_eq!(matching_step(RFC_SECRET, code(step), at), Some(step));
        assert_eq!(matching_step(RFC_SECRET, code(step - 1), at), Some(step - 1), "typed as it changed");
        assert_eq!(matching_step(RFC_SECRET, code(step + 1), at), Some(step + 1), "a phone a little ahead");
        assert_eq!(matching_step(RFC_SECRET, code(step - 2), at), None);
        assert_eq!(matching_step(RFC_SECRET, code(step + 2), at), None);
    }

    #[test]
    fn codes_are_read_as_people_type_them() {
        assert_eq!(digits("123456"), Some(123456));
        assert_eq!(digits(" 012 345 "), Some(12345));
        assert_eq!(digits("012-345"), Some(12345));
        assert_eq!(digits("12345"), None);
        assert_eq!(digits("1234567"), None);
        assert_eq!(digits("12345a"), None);
        assert_eq!(digits("１２３４５６"), None, "digits of other scripts");
    }

    #[test]
    fn recovery_codes_are_random_and_forgiving() {
        let random = context::SeededRandom::new(5);
        let codes: Vec<String> = (0..RECOVERY_CODES)
            .map(|_| {
                let mut bytes = [0; RECOVERY_CHARS];
                context::Random::fill(&random, &mut bytes);
                new_recovery_code(bytes)
            })
            .collect();
        let unique: std::collections::HashSet<_> = codes.iter().collect();
        assert_eq!(unique.len(), RECOVERY_CODES);
        for code in &codes {
            assert_eq!(code.len(), 19, "{code}");
            assert_eq!(code.matches('-').count(), 3, "{code}");
            assert_eq!(recovery_code(code).map(|c| c.len()), Some(RECOVERY_CHARS));
            assert_eq!(recovery_code(&code.to_uppercase().replace('-', " ")), recovery_code(code));
            assert_eq!(digits(code), None, "never read as the app's code");
        }
        assert_eq!(recovery_code("ILO0-1111-2222-3333").as_deref(), Some("1100111122223333"), "Crockford's reading");
        assert_eq!(recovery_code("uuuu-1111-2222-3333"), None, "not in the alphabet");
        assert_eq!(recovery_code("1111-2222-3333"), None, "too short");
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_ne!(recovery_hash(a, "1111222233334444"), recovery_hash(b, "1111222233334444"), "per account");
    }

    #[test]
    fn base32_is_rfc_4648() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "MY"),
            (b"fo", "MZXQ"),
            (b"foo", "MZXW6"),
            (b"foob", "MZXW6YQ"),
            (b"fooba", "MZXW6YTB"),
            (b"foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(bytes), text);
            assert_eq!(base32_decode(text).as_deref(), Some(bytes));
        }
        assert_eq!(base32_decode("mzxw 6ytb oi======").as_deref(), Some(&b"foobar"[..]));
        assert_eq!(base32_decode("MZXW1"), None, "1 isn't base32");
        assert_eq!(base32(&[0xa5; SECRET_BYTES]).len(), 32, "160 bits, no padding");
    }

    #[test]
    fn addresses_follow_the_key_uri_format() {
        let uri = otpauth_uri("Bosh", "sam@Living room", "JBSWY3DPEHPK3PXP");
        assert_eq!(
            uri,
            "otpauth://totp/Bosh:sam%40Living%20room?secret=JBSWY3DPEHPK3PXP&issuer=Bosh&algorithm=SHA1&digits=6&period=30"
        );
        assert_eq!(percent("a:b/c?d&e=f é"), "a%3Ab%2Fc%3Fd%26e%3Df%20%C3%A9");
    }
}
