//! Jellyfin tokens ([accounts.md](../../../specs/accounts.md#apps-and-tools)):
//! what an app signed in through the Jellyfin-compatible API holds. Each is
//! for one profile, named after the app and device that signed in, and
//! works on that API only: it opens nothing of the server's own, whose
//! sessions are another table.
//!
//! They're made by signing in with a name and password (the account's
//! password, or an app password: `app_passwords.rs`), or by Quick Connect
//! (`quick_connect.rs`); the web client lists and ends them in Apps and
//! devices. Scopes come with tool tokens.

use std::net::IpAddr;
use std::time::Duration;

use context::ms;
use uuid::Uuid;

use crate::{Accounts, AccountsError, Device, Forbid, Me, Role, TOKEN_LEN, TOUCH_EVERY, UsesPending, hash_token};

/// A Jellyfin token ends this long after it was last used.
pub const JELLYFIN_IDLE: Duration = Duration::from_secs(180 * 24 * 60 * 60);
/// A profile holds at most this many; past that, the least recently used
/// ends.
pub const JELLYFIN_TOKENS_AT_MOST: i64 = 100;
/// The longest app or device name kept, in characters.
const NAME_AT_MOST: usize = 128;
/// The longest device id kept, in characters: whole, as the Jellyfin API's
/// headers bound it, so two devices whose ids begin alike stay apart.
const DEVICE_ID_AT_MOST: usize = 256;

/// The app and device signing in, as the app's `Authorization` header
/// names them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppDevice {
    pub app: String,
    pub device: String,
    /// The app's own id for the device.
    pub device_id: String,
    pub version: String,
}

/// How a Jellyfin token was made, for Apps and devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MadeBy {
    /// A name and password.
    Password,
    /// Quick Connect, approved in the web client by `approved_by`'s
    /// session ("Quick Connect, as Alex").
    QuickConnect { approved_by: Uuid },
    /// The app password `id`, typed as the password.
    AppPassword { id: Uuid },
}

/// A Jellyfin token: 256 random bits, as hex. Given to the app once, never
/// stored, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct JellyfinToken(String);

impl JellyfinToken {
    /// The token, for the one place it goes: the sign-in's answer.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for JellyfinToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JellyfinToken(…)")
    }
}

/// A sign-in through the Jellyfin-compatible API that worked.
#[derive(Debug)]
pub struct JellyfinSignedIn {
    pub token: JellyfinToken,
    /// The token's id, which is no secret.
    pub id: Uuid,
    pub me: Me,
}

/// Who a Jellyfin token is for, as each request finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenViewer {
    /// The token's id.
    pub id: Uuid,
    pub account: Uuid,
    pub profile: Uuid,
    pub role: Role,
    /// The device it signed in on, as the app named it.
    pub device_id: String,
    /// The app, its version and the device, as the app named them
    /// ("Swiftfin", "1.3", "Living room").
    pub app: String,
    pub version: String,
    pub device: String,
    /// What the app last said it can do, as [`Accounts::keep_jellyfin_capabilities`]
    /// kept it; none before it said.
    pub capabilities: Option<String>,
}

/// The longest capabilities kept, in bytes.
pub const CAPABILITIES_AT_MOST: usize = 32 * 1024;

/// A name from an app: unprintable characters out, cut to
/// [`NAME_AT_MOST`].
pub(crate) fn clean(text: &str) -> String {
    clean_to(text, NAME_AT_MOST)
}

/// A device id from an app, as a token keeps it: unprintable characters
/// out, cut only past [`DEVICE_ID_AT_MOST`].
pub(crate) fn clean_device_id(text: &str) -> String {
    clean_to(text, DEVICE_ID_AT_MOST)
}

fn clean_to(text: &str, at_most: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(at_most).collect::<String>().trim().to_owned()
}

/// The hash a Jellyfin token is kept by, when `token` is one in form: hex
/// of its length, in any case.
fn jellyfin_token_hash(token: &str) -> Option<Vec<u8>> {
    (token.len() == TOKEN_LEN * 2 && token.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash_token(&token.to_ascii_lowercase()))
}

impl Accounts {
    /// Signs in to the Jellyfin-compatible API with a name and password,
    /// by the same checks as the web client's sign-in (attempt limits,
    /// disabled accounts), as the account's main profile: a Jellyfin token
    /// named after `app`. One of the account's app passwords is taken in
    /// place of its password, by the same limits, and signs in as the
    /// profile it was made for, two-step sign-in or not
    /// (accounts.md#apps-and-tools). An account whose password an
    /// administrator set is refused until it's changed in the web client,
    /// as its sessions are (accounts.md#passwords). The account's own
    /// password isn't checked while password sign-in is off (refused, right
    /// or wrong, so the answer tells nobody which), and is refused, once
    /// it's found right, where the account has (or must set up) two-step
    /// sign-in, which an app can't ask for: Quick Connect or an app
    /// password signs the app in instead (jellyfin.md#signing-in).
    pub async fn jellyfin_sign_in(
        &self,
        name: &str,
        password: &str,
        app: &AppDevice,
        device: &Device,
    ) -> Result<JellyfinSignedIn, AccountsError> {
        let takes = if self.password_sign_in().await? {
            crate::Takes::PasswordOrAppPassword
        } else {
            crate::Takes::AppPassword
        };
        let (account, profile) = self.right_sign_in(name, password, device, takes).await?;
        if account.password_change_needed {
            return Err(AccountsError::Forbidden(Forbid::PasswordChangeNeeded));
        }
        let second_step = self.two_step_on(account.id).await?;
        if profile.app_password.is_none() {
            // Only an app password signs in while password sign-in is off.
            if second_step {
                return Err(AccountsError::Forbidden(Forbid::UseQuickConnect));
            }
            if self.sign_in_setting_required().await? {
                return Err(AccountsError::Forbidden(Forbid::TwoStepRequiredUseQuickConnect));
            }
        }
        let mut tx = self.inner.db.write().await?;
        // Again in the write, so a password an administrator set since
        // (which ended the account's tokens) leaves this one unmade.
        let needed = sqlx::query_scalar!(
            r#"SELECT password_change_needed AS "needed: bool" FROM accounts WHERE id = ?1"#,
            account.id
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::WrongNameOrPassword)?;
        if needed {
            return Err(AccountsError::Forbidden(Forbid::PasswordChangeNeeded));
        }
        let (made, replaced) = match profile.app_password {
            // Ended since it was checked: as if it were wrong.
            Some(app_password) => self
                .app_password_signs_in(&mut tx, app_password, profile.id, app, device.address)
                .await?
                .ok_or(AccountsError::WrongNameOrPassword)?,
            None => (MadeBy::Password, Vec::new()),
        };
        // The device's sign-in goes on, by a new token, so what it plays does.
        let id = replaced.first().copied().unwrap_or_else(|| self.inner.context.new_id());
        let (token, ended) = self
            .insert_jellyfin_token(&mut tx, id, account.id, profile.id, app, device.address, device.path_home, made)
            .await?;
        tx.commit().await?;
        // The device's earlier token from an app password ended, or the
        // profile's least recently used past the most it holds.
        if !replaced.is_empty() || ended > 0 {
            self.sign_ins_may_have_ended();
        }
        tracing::info!(account = %account.id, token = %id, app_password = ?profile.app_password,
            "an app signed in through the Jellyfin-compatible API");
        let me = Me {
            account: account.id,
            account_name: account.name,
            profile: profile.id,
            profile_name: profile.name,
            role: profile.role,
            main: profile.main,
            // Refused above while it's needed.
            password_change_needed: false,
            picture: profile.picture,
            appearance: profile.appearance,
            // Refused above for the account's password; an app password
            // signs in whatever the account's two-step.
            two_step_setup_needed: false,
            second_step: second_step || self.has_second_step(account.id).await?,
            two_step: second_step,
            passkeys: false,
            password: account.password_hash.is_some(),
            recovery_codes_due: false,
        };
        Ok(JellyfinSignedIn { token, id, me })
    }

    /// Makes a Jellyfin token with id `id` for `profile` of `account`,
    /// named after `app`, within `tx`: the caller has checked the account
    /// may have one, and commits. Ended tokens go, and the profile's least
    /// recently used past the most it may hold: how many of the profile's
    /// ended answers with the token (idle ones have no app to tell).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn insert_jellyfin_token(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        id: Uuid,
        account: Uuid,
        profile: Uuid,
        app: &AppDevice,
        address: Option<IpAddr>,
        path_home: Option<bool>,
        made: MadeBy,
    ) -> Result<(JellyfinToken, u64), AccountsError> {
        let bytes: [u8; TOKEN_LEN] = self.random();
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let (hash, now) = (hash_token(&token), self.now());
        let (app_name, device_name, device_id, version) =
            (clean(&app.app), clean(&app.device), clean_device_id(&app.device_id), clean(&app.version));
        let address = address.map(|a| a.to_string()).unwrap_or_default();
        let idle_since = now - ms(JELLYFIN_IDLE);
        let keep = JELLYFIN_TOKENS_AT_MOST - 1;
        let (made_by, approved_by, app_password) = match made {
            MadeBy::Password => ("password", None, None),
            MadeBy::QuickConnect { approved_by } => ("quick_connect", Some(approved_by), None),
            MadeBy::AppPassword { id } => ("app_password", None, Some(id)),
        };
        let sign_in_device = crate::NewSignIn {
            device: crate::SignInDevice::App(
                [app_name.as_str(), &device_name].into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" · "),
            ),
            address: address.clone(),
            path_home,
            at: now,
        }
        .remember(tx, account, &device_id, false)
        .await?;
        // Every account's ended tokens go, not only this one's.
        self.write_uses_pending(tx).await?;
        sqlx::query!("DELETE FROM jellyfin_tokens WHERE last_used < ?1", idle_since).execute(&mut **tx).await?;
        // The profile's least recently used, past the most it may hold.
        let past = sqlx::query!(
            "DELETE FROM jellyfin_tokens WHERE id IN (
                 SELECT id FROM jellyfin_tokens WHERE profile_id = ?1 ORDER BY last_used DESC, id DESC
                 LIMIT -1 OFFSET ?2)",
            profile,
            keep
        )
        .execute(&mut **tx)
        .await?
        .rows_affected();
        sqlx::query!(
            "INSERT INTO jellyfin_tokens (id, token_hash, account_id, profile_id, app, device, device_id, version,
                 created, last_used, address, made_by, approved_by, app_password_id, path_home, sign_in_device)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            id,
            hash,
            account,
            profile,
            app_name,
            device_name,
            device_id,
            version,
            now,
            address,
            made_by,
            approved_by,
            app_password,
            path_home,
            sign_in_device
        )
        .execute(&mut **tx)
        .await?;
        Ok((JellyfinToken(token), past))
    }

    /// Who the Jellyfin token `token` is for, if it's still good: not ended,
    /// not idle 180 days, its account not disabled nor holding for a
    /// password an administrator set (accounts.md#passwords: setting it
    /// ends the account's tokens, and this holds any made since).
    pub async fn jellyfin_token(&self, token: &str) -> Result<Option<TokenViewer>, AccountsError> {
        self.jellyfin_token_used(token, true).await
    }

    /// Who the Jellyfin token `token` is for, as [`Accounts::jellyfin_token`]
    /// says, without counting this as using it: for a check made on a
    /// timer (an open `/socket`), so an app left open doesn't keep its
    /// sign-in from ending when idle.
    pub async fn jellyfin_token_checked(&self, token: &str) -> Result<Option<TokenViewer>, AccountsError> {
        self.jellyfin_token_used(token, false).await
    }

    async fn jellyfin_token_used(&self, token: &str, used: bool) -> Result<Option<TokenViewer>, AccountsError> {
        let Some(hash) = jellyfin_token_hash(token) else { return Ok(None) };
        let pending = self.uses_pending();
        let row = sqlx::query!(
            r#"SELECT t.id AS "id: Uuid", t.account_id AS "account: Uuid", t.profile_id AS "profile: Uuid",
                      t.device_id, t.app, t.version, t.device, t.capabilities, t.last_used, p.role, a.disabled AS "disabled: bool",
                      a.password_change_needed AS "password_change_needed: bool"
               FROM jellyfin_tokens t JOIN accounts a ON a.id = t.account_id JOIN profiles p ON p.id = t.profile_id
               WHERE t.token_hash = ?1"#,
            hash
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let Some(row) = row else { return Ok(None) };
        let viewer = TokenViewer {
            id: row.id,
            account: row.account,
            profile: row.profile,
            role: Role::from_number(row.role),
            device_id: row.device_id,
            app: row.app,
            version: row.version,
            device: row.device,
            capabilities: row.capabilities,
        };
        let held = row.disabled || row.password_change_needed;
        Ok(self.still_good(viewer, row.last_used, held, used, &pending))
    }

    /// A write for what stands only while the Jellyfin token with id `id`
    /// does: none if it ended. Ending it waits until that's written, or came
    /// before.
    pub async fn write_for_jellyfin_token(
        &self,
        id: Uuid,
    ) -> Result<Option<sqlx::Transaction<'static, sqlx::Sqlite>>, db::DbError> {
        let mut tx = self.inner.db.write().await?;
        let there = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM jellyfin_tokens WHERE id = ?1"#, id)
            .fetch_optional(&mut *tx)
            .await?;
        Ok(there.map(|_| tx))
    }

    /// Who the Jellyfin token with id `id` is for, if it's still good: for
    /// what stands for a token without being it (a media source's id).
    pub async fn jellyfin_token_by_id(&self, id: Uuid) -> Result<Option<TokenViewer>, AccountsError> {
        let pending = self.uses_pending();
        let row = sqlx::query!(
            r#"SELECT t.id AS "id: Uuid", t.account_id AS "account: Uuid", t.profile_id AS "profile: Uuid",
                      t.device_id, t.app, t.version, t.device, t.capabilities, t.last_used, p.role, a.disabled AS "disabled: bool",
                      a.password_change_needed AS "password_change_needed: bool"
               FROM jellyfin_tokens t JOIN accounts a ON a.id = t.account_id JOIN profiles p ON p.id = t.profile_id
               WHERE t.id = ?1"#,
            id
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let Some(row) = row else { return Ok(None) };
        let viewer = TokenViewer {
            id: row.id,
            account: row.account,
            profile: row.profile,
            role: Role::from_number(row.role),
            device_id: row.device_id,
            app: row.app,
            version: row.version,
            device: row.device,
            capabilities: row.capabilities,
        };
        let held = row.disabled || row.password_change_needed;
        Ok(self.still_good(viewer, row.last_used, held, true, &pending))
    }

    /// `viewer`'s token, if it's still good: `held` when its account is
    /// disabled or holds for its password. `last_used` is the database's,
    /// `pending` the uses not written then. `used`: recorded as used now.
    fn still_good(
        &self,
        viewer: TokenViewer,
        last_used: i64,
        held: bool,
        used: bool,
        pending: &UsesPending,
    ) -> Option<TokenViewer> {
        let (id, now) = (viewer.id, self.now());
        let last_used = pending.last_used(id, last_used);
        let ended = now - last_used > ms(JELLYFIN_IDLE);
        if ended {
            let accounts = self.clone();
            self.remove_beside(id, async move { accounts.remove_ended_jellyfin_token(id, now).await });
        }
        if ended || held {
            return None;
        }
        // Writing when it was last used keeps it from ending, and shows
        // people.
        if used && now - last_used > ms(TOUCH_EVERY) {
            let accounts = self.clone();
            self.record_use(id, viewer.account, now, async move { accounts.touch_jellyfin_token(id, now).await });
        }
        Some(viewer)
    }

    async fn touch_jellyfin_token(&self, id: Uuid, now: i64) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE jellyfin_tokens SET last_used = MAX(last_used, ?2) WHERE id = ?1", id, now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Removes the Jellyfin token `id` if it was idle too long by `now`, as
    /// the database has it.
    async fn remove_ended_jellyfin_token(&self, id: Uuid, now: i64) -> Result<(), AccountsError> {
        let idle_since = now - ms(JELLYFIN_IDLE);
        let mut tx = self.inner.db.write().await?;
        let ended = sqlx::query!("DELETE FROM jellyfin_tokens WHERE id = ?1 AND last_used < ?2", id, idle_since)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if ended.rows_affected() > 0 {
            self.sign_ins_may_have_ended();
        }
        Ok(())
    }

    /// Ends the Jellyfin token `token`, as an app presents it, whatever its
    /// account's state: an app signs out of an account that's disabled or
    /// holds for its password too. Its id, if there was one.
    pub async fn sign_out_jellyfin_token(&self, token: &str) -> Result<Option<Uuid>, AccountsError> {
        let Some(hash) = jellyfin_token_hash(token) else { return Ok(None) };
        let mut tx = self.inner.db.write().await?;
        let ended = sqlx::query_scalar!(
            r#"DELETE FROM jellyfin_tokens WHERE token_hash = ?1 RETURNING id AS "id!: Uuid""#,
            hash
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        if ended.is_some() {
            self.sign_ins_may_have_ended();
        }
        Ok(ended)
    }

    /// Ends every Jellyfin token of `account` signed in from the app's
    /// device `device_id`, as the app names it, letter case and all: its
    /// device removed from the account's (jellyfin.md#downloads). The caller
    /// removes the device in the same transaction, then tells of it
    /// ([`Accounts::sign_ins_may_have_ended`]).
    pub async fn end_jellyfin_device(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        account: Uuid,
        device_id: &str,
    ) -> Result<(), AccountsError> {
        let devices = sqlx::query_scalar!(
            "DELETE FROM jellyfin_tokens WHERE account_id = ?1 AND device_id = ?2 RETURNING sign_in_device",
            account,
            device_id
        )
        .fetch_all(&mut **tx)
        .await?;
        crate::alerts::forget_devices(tx, account, devices).await?;
        Ok(())
    }

    /// Ends the Jellyfin token with id `id`, if there is one.
    pub async fn end_jellyfin_token(&self, id: Uuid) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let ended = sqlx::query!("DELETE FROM jellyfin_tokens WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        if ended.rows_affected() > 0 {
            self.sign_ins_may_have_ended();
        }
        Ok(())
    }

    /// Keeps what the app of the Jellyfin token `id` said it can do
    /// (`capabilities`, as the jellyfin part writes it), for its sign-in:
    /// a restart doesn't lose it. Longer than [`CAPABILITIES_AT_MOST`],
    /// it isn't kept.
    pub async fn keep_jellyfin_capabilities(&self, id: Uuid, capabilities: &str) -> Result<(), AccountsError> {
        if capabilities.len() > CAPABILITIES_AT_MOST {
            return Ok(());
        }
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE jellyfin_tokens SET capabilities = ?2 WHERE id = ?1 AND capabilities IS NOT ?2",
            id,
            capabilities
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The app's display settings, separate even for two profiles of one account.
    pub async fn jellyfin_preferences(
        &self,
        token: &TokenViewer,
        client: &str,
        id: &str,
    ) -> Result<Option<String>, AccountsError> {
        Ok(sqlx::query_scalar!(
            "SELECT settings FROM jellyfin_preferences WHERE profile_id = ?1 AND client = ?2 AND preference_id = ?3",
            token.profile,
            client,
            id
        )
        .fetch_optional(self.inner.db.read())
        .await?)
    }

    /// Replace one set as a whole. A reset frees its slot. At the profile's
    /// limit, return false for a new key and leave every existing set intact.
    pub async fn save_jellyfin_preferences(
        &self,
        token: &TokenViewer,
        client: &str,
        id: &str,
        settings: Option<&str>,
    ) -> Result<bool, AccountsError> {
        const SETS_PER_PROFILE: i64 = 256;
        let mut tx = self.write_for_jellyfin_token(token.id).await?.ok_or(AccountsError::NotFound)?;
        let saved = if let Some(settings) = settings {
            sqlx::query!(
                "INSERT INTO jellyfin_preferences (profile_id, client, preference_id, settings)
                 SELECT ?1, ?2, ?3, ?4
                 WHERE EXISTS (SELECT 1 FROM jellyfin_preferences
                               WHERE profile_id = ?1 AND client = ?2 AND preference_id = ?3)
                    OR (SELECT COUNT(*) FROM jellyfin_preferences WHERE profile_id = ?1) < ?5
                 ON CONFLICT (profile_id, client, preference_id) DO UPDATE SET settings = excluded.settings",
                token.profile,
                client,
                id,
                settings,
                SETS_PER_PROFILE
            )
            .execute(&mut *tx)
            .await?
            .rows_affected()
                > 0
        } else {
            sqlx::query!(
                "DELETE FROM jellyfin_preferences WHERE profile_id = ?1 AND client = ?2 AND preference_id = ?3",
                token.profile,
                client,
                id
            )
            .execute(&mut *tx)
            .await?;
            true
        };
        tx.commit().await?;
        Ok(saved)
    }

    /// The ids of `profile`'s Jellyfin tokens still good (not idle 180
    /// days, the account not disabled nor holding for a password an
    /// administrator set): what its picture's tags were given to.
    pub async fn jellyfin_tokens_of(&self, profile: Uuid) -> Result<Vec<Uuid>, AccountsError> {
        let idle_since = self.now() - ms(JELLYFIN_IDLE);
        Ok(sqlx::query_scalar!(
            r#"SELECT t.id AS "id: Uuid" FROM jellyfin_tokens t JOIN accounts a ON a.id = t.account_id
               WHERE t.profile_id = ?1 AND t.last_used >= ?2 AND a.disabled = 0 AND a.password_change_needed = 0"#,
            profile,
            idle_since
        )
        .fetch_all(self.inner.db.read())
        .await?)
    }

    /// A profile's picture for the Jellyfin-compatible API, by its id, as
    /// Jellyfin serves users' pictures to apps' image loaders, which send no
    /// token. With `account` (a token's), only that account's profiles; none
    /// for any other, as if it had none.
    pub async fn jellyfin_picture(
        &self,
        account: Option<Uuid>,
        profile: Uuid,
    ) -> Result<Option<crate::household::Picture>, AccountsError> {
        let row = sqlx::query!(
            "SELECT pp.bytes, pp.updated FROM profile_pictures pp JOIN profiles p ON p.id = pp.profile_id
             WHERE pp.profile_id = ?1 AND (?2 IS NULL OR p.account_id = ?2)",
            profile,
            account
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.and_then(|row| {
            let content_type = crate::household::picture_type(&row.bytes)?;
            Some(crate::household::Picture { bytes: row.bytes, content_type, updated: row.updated })
        }))
    }

    /// Changes the account's own password from a Jellyfin token, as
    /// [`Accounts::change_password`] does from the web client: from its main
    /// profile only (a profile is a Jellyfin user, and the password is the
    /// account's), with the current one, by the same rules and sign-in
    /// limits. Everything else signed in to the account ends: its sessions,
    /// its other Jellyfin tokens, its app passwords and its Quick Connect
    /// requests; `token` stays.
    pub async fn jellyfin_change_password(
        &self,
        token: &TokenViewer,
        current: &str,
        new: &str,
        device: &Device,
    ) -> Result<(), AccountsError> {
        let row = sqlx::query!(
            r#"SELECT a.name, p.main AS "main: bool"
               FROM profiles p JOIN accounts a ON a.id = p.account_id
               WHERE p.id = ?1 AND a.id = ?2"#,
            token.profile,
            token.account
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        if !row.main {
            return Err(AccountsError::Forbidden(Forbid::MainProfileOnly));
        }
        // An app can't ask for the second step it would take.
        if self.two_step_on(token.account).await? {
            return Err(AccountsError::Forbidden(Forbid::SecondStepInWebClient));
        }
        crate::check_password(new, &row.name)?;
        self.own_password(token.account, current, device).await?;
        let hash = self.inner.passwords.hash(new, self.random()).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE accounts SET password_hash = ?2, password_change_needed = 0 WHERE id = ?1",
            token.account,
            hash
        )
        .execute(&mut *tx)
        .await?;
        // A token made with an app password stays though the app password
        // ends, which would end it with it.
        sqlx::query!("UPDATE jellyfin_tokens SET app_password_id = NULL WHERE id = ?1", token.id)
            .execute(&mut *tx)
            .await?;
        crate::household::end_everything(&mut tx, token.account, None, Some(token.id)).await?;
        self.forget_waiting(token.account);
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_apps_are_cleaned_and_bounded() {
        assert_eq!(clean(" Swiftfin\u{0} "), "Swiftfin");
        assert_eq!(clean(&"x".repeat(500)).len(), NAME_AT_MOST);
        assert_eq!(clean_device_id(&"x".repeat(DEVICE_ID_AT_MOST)).len(), DEVICE_ID_AT_MOST, "kept whole");
        assert_eq!(clean_device_id(&"x".repeat(DEVICE_ID_AT_MOST + 1)).len(), DEVICE_ID_AT_MOST);
    }
}
