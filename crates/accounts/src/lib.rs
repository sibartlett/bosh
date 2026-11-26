//! Accounts and profiles, and signing in
//! ([accounts.md](../../../specs/accounts.md)).
//!
//! So far: the first account, made with the setup code printed in the log
//! (its main profile is the owner); signing in with a name and password;
//! and the web client's sessions. Invitations, more profiles, roles and
//! limits, PINs, two-step sign-in, single sign-on and apps' tokens come in
//! phases 1b and 1d.

mod jellyfin;
mod limits;
pub mod passwords;
mod server_name;

use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use context::Context;
use db::{Db, DbError};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub use jellyfin::{AppDevice, JELLYFIN_IDLE, JELLYFIN_TOKENS_AT_MOST, JellyfinSignedIn, JellyfinToken, TokenViewer};
use limits::Window;
pub use passwords::{HashError, Passwords, WeakPassword, check_password};

/// A session ends this long after it was last used...
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// ...and this long after it began, however it's used.
pub const SESSION_AT_MOST: Duration = Duration::from_secs(365 * 24 * 60 * 60);
/// How long signing in counts as confirming for administration.
pub const CONFIRMED_FOR: Duration = Duration::from_secs(30 * 60);
/// A session's last use is written no more often than this.
const TOUCH_EVERY: Duration = Duration::from_secs(60);
/// Sign-in failures counted for each name, from each address and from all.
const ATTEMPTS_WINDOW: Duration = Duration::from_secs(15 * 60);
const FAILURES_FROM_AN_ADDRESS: usize = 5;
const FAILURES_FROM_ALL: usize = 50;
/// Wrong setup codes allowed from each address in the window, and in all
/// until a restart.
const SETUP_FROM_AN_ADDRESS: usize = 5;
const SETUP_IN_ALL: usize = 1000;
/// The longest sign-in or profile name, in characters.
pub const NAME_AT_MOST: usize = 64;
/// What setup codes are written with: no 0, O, 1 or I to misread.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 12;
const TOKEN_LEN: usize = 32;

/// A profile's role ([accounts.md](../../../specs/accounts.md#roles)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner = 1,
    Administrator = 2,
    Member = 3,
}

impl Role {
    fn from_number(n: i64) -> Self {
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
    pub user_agent: String,
    /// Its address, for the attempt limits; none when it isn't known.
    pub address: Option<IpAddr>,
}

/// A session's token: 256 random bits, as hex. Given to the client once,
/// never stored, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    /// The token, for the one place it goes: the cookie.
    pub fn expose(&self) -> &str {
        &self.0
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
}

/// A sign-in that worked: the session's token, and who it's for.
#[derive(Debug)]
pub struct SignedIn {
    pub token: SessionToken,
    pub me: Me,
}

/// Who a session is for, as each request finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionViewer {
    pub session: Uuid,
    pub account: Uuid,
    pub profile: Uuid,
    pub role: Role,
    /// Administration was confirmed recently.
    pub confirmed: bool,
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
}

/// The main profile of a [`Checked`] account.
struct CheckedProfile {
    id: Uuid,
    name: String,
    role: Role,
}

struct Setup {
    code: Option<String>,
    from_an_address: Window<Option<IpAddr>>,
    wrong_in_all: usize,
}

struct Attempts {
    from_an_address: Window<(String, Option<IpAddr>)>,
    from_all: Window<String>,
}

struct Inner {
    context: Context,
    db: Db,
    passwords: Passwords,
    setup: Mutex<Setup>,
    attempts: Mutex<Attempts>,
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
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

impl Accounts {
    pub fn new(context: Context, db: Db) -> Self {
        let setup =
            Setup { code: None, from_an_address: Window::new(ATTEMPTS_WINDOW, SETUP_FROM_AN_ADDRESS), wrong_in_all: 0 };
        let attempts = Attempts {
            from_an_address: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_AN_ADDRESS),
            from_all: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_ALL),
        };
        Self {
            inner: Arc::new(Inner {
                context,
                db,
                passwords: Passwords::new(),
                setup: Mutex::new(setup),
                attempts: Mutex::new(attempts),
            }),
        }
    }

    fn now(&self) -> i64 {
        ms(self.inner.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default())
    }

    fn elapsed(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    fn setup_state(&self) -> MutexGuard<'_, Setup> {
        self.inner.setup.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn attempts(&self) -> MutexGuard<'_, Attempts> {
        self.inner.attempts.lock().unwrap_or_else(PoisonError::into_inner)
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
        sqlx::query!(
            "INSERT INTO accounts (id, name, password_hash, created) VALUES (?1, ?2, ?3, ?4)",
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
        let token = self.insert_session(&mut tx, account, profile, device).await?;
        tx.commit().await?;
        self.setup_state().code = None;
        tracing::info!(account = %account, "the first account was made; its main profile is the owner");
        let me = Me { account, account_name: name, profile, profile_name, role: Role::Owner };
        Ok(SignedIn { token, me })
    }

    /// Signs in with a name and password, on `device`, as the account's
    /// main profile.
    pub async fn sign_in(&self, name: &str, password: &str, device: &Device) -> Result<SignedIn, AccountsError> {
        let (account, profile) = self.right_password(name, password, device).await?;
        let mut tx = self.inner.db.write().await?;
        let (idle_since, began_after) = (self.now() - ms(SESSION_IDLE), self.now() - ms(SESSION_AT_MOST));
        // Every account's ended sessions go, not only this one's.
        sqlx::query!("DELETE FROM sessions WHERE last_used < ?1 OR created < ?2", idle_since, began_after)
            .execute(&mut *tx)
            .await?;
        let token = self.insert_session(&mut tx, account.id, profile.id, device).await?;
        tx.commit().await?;
        let me = Me {
            account: account.id,
            account_name: account.name,
            profile: profile.id,
            profile_name: profile.name,
            role: profile.role,
        };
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
        let key = name.trim().to_lowercase();
        let by_address = (key.clone(), device.address);
        // The attempt is counted before the password is checked, so many
        // at once can't all pass before the first fails; it's taken back if
        // it was right, or couldn't be checked.
        let at = self.elapsed();
        {
            let mut attempts = self.attempts();
            let wait = attempts.from_an_address.wait(&by_address, at).or(attempts.from_all.wait(&key, at));
            if let Some(retry_after) = wait {
                return Err(AccountsError::TooManyAttempts { retry_after });
            }
            attempts.from_an_address.count(by_address.clone(), at);
            attempts.from_all.count(key.clone(), at);
        }
        let take_back = || {
            let mut attempts = self.attempts();
            attempts.from_an_address.uncount(&by_address, at);
            attempts.from_all.uncount(&key, at);
        };
        let trimmed = name.trim();
        let row = sqlx::query!(
            r#"SELECT id AS "id: Uuid", name, password_hash, disabled AS "disabled: bool" FROM accounts WHERE name = ?1"#,
            trimmed
        )
        .fetch_optional(self.inner.db.read())
        .await;
        let row = match row {
            Ok(row) => row,
            Err(err) => {
                take_back();
                return Err(err.into());
            }
        };
        let hash = row.as_ref().and_then(|r| r.password_hash.as_deref());
        // A check that can't run now (busy) counts against no limit.
        let matches = match self.inner.passwords.verify(password, hash).await {
            Ok(matches) => matches,
            Err(err) => {
                take_back();
                return Err(err.into());
            }
        };
        let account = match row {
            Some(row) if matches && !row.disabled => row,
            _ => return Err(AccountsError::WrongNameOrPassword),
        };
        // Right: this address's failures for the name start again.
        take_back();
        self.attempts().from_an_address.forget(&by_address);

        let profile = sqlx::query!(
            r#"SELECT id AS "id: Uuid", name, role FROM profiles WHERE account_id = ?1 AND main = 1"#,
            account.id
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::WrongNameOrPassword)?;
        Ok((
            Checked { id: account.id, name: account.name },
            CheckedProfile { id: profile.id, name: profile.name, role: Role::from_number(profile.role) },
        ))
    }

    async fn insert_session(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        profile: Uuid,
        device: &Device,
    ) -> Result<SessionToken, AccountsError> {
        let bytes: [u8; TOKEN_LEN] = self.random();
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let (id, hash, now) = (self.inner.context.new_id(), hash_token(&token), self.now());
        // Signing in with the password counts as confirming.
        let confirmed_until = now + ms(CONFIRMED_FOR);
        let user_agent: String = device.user_agent.chars().take(256).collect();
        let address = device.address.map(|a| a.to_string()).unwrap_or_default();
        sqlx::query!(
            "INSERT INTO sessions (id, token_hash, account_id, profile_id, created, last_used, confirmed_until, user_agent, address)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, ?8)",
            id,
            hash,
            account,
            profile,
            now,
            confirmed_until,
            user_agent,
            address
        )
        .execute(&mut **tx)
        .await?;
        Ok(SessionToken(token))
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
        if token.len() != TOKEN_LEN * 2 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let hash = hash_token(token);
        let row = sqlx::query!(
            r#"SELECT s.id AS "id: Uuid", s.account_id AS "account: Uuid", s.profile_id AS "profile: Uuid",
                      s.created, s.last_used, s.confirmed_until, p.role, a.disabled AS "disabled: bool"
               FROM sessions s JOIN accounts a ON a.id = s.account_id JOIN profiles p ON p.id = s.profile_id
               WHERE s.token_hash = ?1"#,
            hash
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let Some(row) = row else { return Ok(None) };
        let now = self.now();
        let ended = now - row.last_used > ms(SESSION_IDLE) || now - row.created > ms(SESSION_AT_MOST);
        if ended || row.disabled {
            if ended && let Err(err) = self.remove_session(row.id).await {
                tracing::warn!("can't remove an ended session: {err}");
            }
            return Ok(None);
        }
        // Writing when it was last used is for showing people; a session
        // that can't be touched now still works.
        if touch
            && now - row.last_used > ms(TOUCH_EVERY)
            && let Err(err) = self.touch_session(row.id, now).await
        {
            tracing::warn!("can't record a session's use: {err}");
        }
        Ok(Some(SessionViewer {
            session: row.id,
            account: row.account,
            profile: row.profile,
            role: Role::from_number(row.role),
            confirmed: row.confirmed_until > now,
        }))
    }

    async fn remove_session(&self, id: Uuid) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("DELETE FROM sessions WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn touch_session(&self, id: Uuid, now: i64) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE sessions SET last_used = ?2 WHERE id = ?1", id, now).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Ends the session with `token`, if there is one.
    pub async fn sign_out(&self, token: &str) -> Result<(), AccountsError> {
        let hash = hash_token(token);
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("DELETE FROM sessions WHERE token_hash = ?1", hash).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Whether `account` is the owner's: the one whose profiles may cast to
    /// the network's devices until accounts can be marked home
    /// (casting.md#who-may-cast).
    pub async fn is_owners(&self, account: Uuid) -> Result<bool, AccountsError> {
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
        let row = sqlx::query!(
            r#"SELECT a.name AS account_name, p.name AS profile_name, p.role
               FROM profiles p JOIN accounts a ON a.id = p.account_id WHERE p.id = ?1 AND a.id = ?2"#,
            profile,
            account
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|row| Me {
            account,
            account_name: row.account_name,
            profile,
            profile_name: row.profile_name,
            role: Role::from_number(row.role),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
