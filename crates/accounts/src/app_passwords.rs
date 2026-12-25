//! App passwords, and the list of what's signed in to an account that
//! isn't a browser ([accounts.md](../../../specs/accounts.md#apps-and-tools),
//! [Apps and devices](../../../specs/accounts.md#apps-and-devices)).
//!
//! An app password is for an app that asks only for a name and password
//! and can't do Quick Connect (Home Assistant). A profile makes one for
//! itself in the web client, named for the app; it's shown once and kept
//! only as a hash. Typed as the password in the Jellyfin-compatible API's
//! name-and-password sign-in, with the account's sign-in name, it signs in
//! to a Jellyfin token for the profile it was made for, standing in for
//! the password and two-step sign-in together. It works nowhere else: not
//! in the web client's sign-in, nor where the password is asked again.
//! Ending it ends the tokens it signed in to; so does signing out
//! everywhere, which ends every app password of the account.
//!
//! Who sees what: the account's main profile sees and ends everything of
//! the account; another profile, its own alone.

use std::net::IpAddr;

use context::ms;
use uuid::Uuid;

use crate::jellyfin::{AppDevice, JELLYFIN_IDLE, MadeBy};
use crate::{
    Accounts, AccountsError, CODE_ALPHABET, CheckedProfile, Clash, Forbid, Role, SessionViewer, check_name, hash_token,
    household,
};

/// A profile holds at most this many app passwords.
pub const APP_PASSWORDS_AT_MOST: i64 = 25;
/// An app password's characters, without the dashes between its groups:
/// 24 of 32, so 120 random bits.
const LEN: usize = 24;
/// It's written in groups of this many, with dashes between.
const GROUP: usize = 4;

/// An app password: given to its profile once, never stored, never
/// printed.
#[derive(Clone, PartialEq, Eq)]
pub struct AppPasswordSecret(String);

impl AppPasswordSecret {
    /// The password, for the one place it goes: the answer that made it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for AppPasswordSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AppPasswordSecret(…)")
    }
}

/// An app password, as Apps and devices lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPassword {
    pub id: Uuid,
    /// What it's for ("Home Assistant").
    pub name: String,
    /// The profile it signs in as.
    pub profile: Uuid,
    pub profile_name: String,
    pub created: i64,
    /// Its last sign-in, or its apps' last use, whichever is later; none
    /// before it's used.
    pub last_used: Option<i64>,
    /// How many Jellyfin apps it has signed in now.
    pub apps: i64,
}

/// An app password just made: the only time its password is seen.
#[derive(Debug)]
pub struct MadeAppPassword {
    pub app_password: AppPassword,
    pub password: AppPasswordSecret,
}

/// How a Jellyfin app signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedInBy {
    /// The account's name and password.
    Password,
    /// Quick Connect, approved by a profile's session: which, unless it's
    /// been deleted since.
    QuickConnect { approved_by: Option<(Uuid, String)> },
    /// An app password: which.
    AppPassword { id: Uuid, name: String },
}

/// A Jellyfin app signed in to the account, as Apps and devices lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JellyfinApp {
    /// Its token's id, which is no secret.
    pub id: Uuid,
    /// As the app named itself ("Infuse") and its device ("Living room").
    pub app: String,
    pub device: String,
    pub version: String,
    /// The profile it's signed in as.
    pub profile: Uuid,
    pub profile_name: String,
    pub signed_in_by: SignedInBy,
    /// Where it signed in from.
    pub address: String,
    pub path_home: Option<bool>,
    pub created: i64,
    pub last_used: i64,
}

/// What's signed in to an account that isn't a browser, as who asks sees
/// it. App grants and tool tokens join it as they come.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Apps {
    /// Most recently used first.
    pub jellyfin: Vec<JellyfinApp>,
    /// Most recently made first.
    pub app_passwords: Vec<AppPassword>,
}

/// An app password as typed, if it could be one: any case, with or
/// without the dashes or spaces between its groups. Anything else isn't
/// looked up. It's written in lower case, where `l` reads like `1` or
/// `I`: those, never in one, are read as `l`.
fn typed(text: &str) -> Option<String> {
    let alphabet = CODE_ALPHABET.to_ascii_lowercase();
    let plain: String = text
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| match c.to_ascii_lowercase() {
            '1' | 'i' => 'l',
            c => c,
        })
        .take(LEN + 1)
        .collect();
    (plain.len() == LEN && plain.bytes().all(|b| alphabet.contains(&b))).then_some(plain)
}

impl Accounts {
    /// Makes an app password for `viewer`'s own profile, named `name` for
    /// the app it's for. Only a web client's session makes one, so only
    /// someone fully signed in (two-step included, once it comes).
    pub async fn make_app_password(
        &self,
        viewer: &SessionViewer,
        name: &str,
    ) -> Result<MadeAppPassword, AccountsError> {
        let name = check_name("name", name)?;
        let bytes: [u8; LEN] = self.random();
        let plain: String =
            bytes.iter().map(|b| char::from(CODE_ALPHABET[usize::from(b % 32)].to_ascii_lowercase())).collect();
        let written =
            plain.as_bytes().chunks(GROUP).map(|g| String::from_utf8_lossy(g).into_owned()).collect::<Vec<_>>();
        let password = AppPasswordSecret(written.join("-"));
        let (id, hash, now) = (self.inner.context.new_id(), hash_token(&plain), self.now());
        let mut tx = self.inner.db.write().await?;
        // The session making it still signed in, checked in the write:
        // signing out everywhere meanwhile leaves no app password made.
        let signed_in = sqlx::query_scalar!("SELECT COUNT(*) FROM sessions WHERE id = ?1", viewer.session)
            .fetch_one(&mut *tx)
            .await?;
        if signed_in == 0 {
            return Err(AccountsError::NotFound);
        }
        let profile_name = sqlx::query_scalar!(
            "SELECT name FROM profiles WHERE id = ?1 AND account_id = ?2",
            viewer.profile,
            viewer.account
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        let held = sqlx::query_scalar!("SELECT COUNT(*) FROM app_passwords WHERE profile_id = ?1", viewer.profile)
            .fetch_one(&mut *tx)
            .await?;
        if held >= APP_PASSWORDS_AT_MOST {
            return Err(AccountsError::Conflict(Clash::TooManyAppPasswords));
        }
        sqlx::query!(
            "INSERT INTO app_passwords (id, password_hash, account_id, profile_id, name, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            id,
            hash,
            viewer.account,
            viewer.profile,
            name,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!(account = %viewer.account, app_password = %id, "an app password was made");
        let app_password =
            AppPassword { id, name, profile: viewer.profile, profile_name, created: now, last_used: None, apps: 0 };
        Ok(MadeAppPassword { app_password, password })
    }

    /// What's signed in to `viewer`'s account that isn't a browser: all of
    /// it to the account's main profile, the profile's own to another.
    pub async fn apps(&self, viewer: &SessionViewer) -> Result<Apps, AccountsError> {
        // A profile's own alone, unless it's the main one.
        let only = (!viewer.main).then_some(viewer.profile);
        let pending = self.uses_pending();
        let idle_since = self.now() - ms(JELLYFIN_IDLE);
        let tokens = sqlx::query!(
            r#"SELECT t.id AS "id: Uuid", t.app, t.device, t.version, t.profile_id AS "profile: Uuid",
                      p.name AS profile_name, t.made_by, t.approved_by AS "approved_by?: Uuid",
                      ap.name AS "approver_name?: String", t.app_password_id AS "app_password?: Uuid",
                      w.name AS "app_password_name?: String", t.path_home AS "path_home: bool", t.address, t.created, t.last_used
               FROM jellyfin_tokens t JOIN profiles p ON p.id = t.profile_id
                    LEFT JOIN profiles ap ON ap.id = t.approved_by
                    LEFT JOIN app_passwords w ON w.id = t.app_password_id
               WHERE t.account_id = ?1 AND (?2 IS NULL OR t.profile_id = ?2)"#,
            viewer.account,
            only
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let mut jellyfin: Vec<_> = tokens
            .into_iter()
            .map(|row| {
                let signed_in_by = match (row.made_by.as_str(), row.app_password, row.app_password_name) {
                    ("app_password", Some(id), Some(name)) => SignedInBy::AppPassword { id, name },
                    ("quick_connect", ..) => {
                        SignedInBy::QuickConnect { approved_by: row.approved_by.zip(row.approver_name) }
                    }
                    _ => SignedInBy::Password,
                };
                JellyfinApp {
                    id: row.id,
                    app: row.app,
                    device: row.device,
                    version: row.version,
                    profile: row.profile,
                    profile_name: row.profile_name,
                    signed_in_by,
                    address: row.address,
                    path_home: row.path_home,
                    created: row.created,
                    last_used: pending.last_used(row.id, row.last_used),
                }
            })
            .filter(|app| app.last_used >= idle_since)
            .collect();
        jellyfin.sort_by(|a, b| b.last_used.cmp(&a.last_used).then(b.id.cmp(&a.id)));
        let passwords = sqlx::query!(
            r#"SELECT w.id AS "id: Uuid", w.name, w.profile_id AS "profile: Uuid", p.name AS profile_name,
                      w.created, w.last_used AS "last_used?: i64"
               FROM app_passwords w JOIN profiles p ON p.id = w.profile_id
               WHERE w.account_id = ?1 AND (?2 IS NULL OR w.profile_id = ?2)
               ORDER BY w.created DESC, w.id DESC"#,
            viewer.account,
            only
        )
        .fetch_all(self.inner.db.read())
        .await?;
        let app_passwords = passwords
            .into_iter()
            .map(|row| {
                // Its apps are its profile's own, so they're all listed.
                let signed_in = || {
                    jellyfin
                        .iter()
                        .filter(|app| matches!(app.signed_in_by, SignedInBy::AppPassword { id, .. } if id == row.id))
                };
                AppPassword {
                    id: row.id,
                    name: row.name,
                    profile: row.profile,
                    profile_name: row.profile_name,
                    created: row.created,
                    last_used: row.last_used.max(signed_in().map(|app| app.last_used).max()),
                    apps: i64::try_from(signed_in().count()).unwrap_or(i64::MAX),
                }
            })
            .collect();
        Ok(Apps { jellyfin, app_passwords })
    }

    /// Ends a Jellyfin app signed in to `viewer`'s account: any of the
    /// account's for its main profile, a profile's own for another.
    pub async fn end_jellyfin_app(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let profile = sqlx::query_scalar!(
            r#"SELECT profile_id AS "profile: Uuid" FROM jellyfin_tokens WHERE id = ?1 AND account_id = ?2"#,
            id,
            viewer.account
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        mine_to_end(viewer, profile)?;
        let device = sqlx::query_scalar!("DELETE FROM jellyfin_tokens WHERE id = ?1 RETURNING sign_in_device", id)
            .fetch_all(&mut *tx)
            .await?;
        crate::alerts::forget_devices(&mut tx, viewer.account, device).await?;
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        Ok(())
    }

    /// Ends an app password of `viewer`'s account, and the Jellyfin apps it
    /// signed in: any of the account's for its main profile, a profile's
    /// own for another.
    pub async fn end_app_password(&self, viewer: &SessionViewer, id: Uuid) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let profile = sqlx::query_scalar!(
            r#"SELECT profile_id AS "profile: Uuid" FROM app_passwords WHERE id = ?1 AND account_id = ?2"#,
            id,
            viewer.account
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        mine_to_end(viewer, profile)?;
        // Its tokens would go with it by the reference too; said here.
        let devices =
            sqlx::query_scalar!("DELETE FROM jellyfin_tokens WHERE app_password_id = ?1 RETURNING sign_in_device", id)
                .fetch_all(&mut *tx)
                .await?;
        crate::alerts::forget_devices(&mut tx, viewer.account, devices).await?;
        sqlx::query!("DELETE FROM app_passwords WHERE id = ?1", id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        tracing::info!(account = %viewer.account, app_password = %id, "an app password was ended");
        Ok(())
    }

    /// The account and profile of the app password `typed_password`, if
    /// it is one: for the Jellyfin-compatible API's sign-in, which counts
    /// the attempt. Its account's being disabled is the caller's to check.
    pub(crate) async fn app_password_of(
        &self,
        typed_password: &str,
    ) -> Result<Option<(Uuid, CheckedProfile)>, AccountsError> {
        let Some(plain) = typed(typed_password) else { return Ok(None) };
        let hash = hash_token(&plain);
        let row = sqlx::query!(
            r#"SELECT w.id AS "id: Uuid", w.account_id AS "account: Uuid", p.id AS "profile: Uuid", p.name,
                      p.role, p.main AS "main: bool", pp.updated AS "picture?: i64", p.theme, p.fonts, p.text_size
               FROM app_passwords w JOIN profiles p ON p.id = w.profile_id
                    LEFT JOIN profile_pictures pp ON pp.profile_id = p.id
               WHERE w.password_hash = ?1"#,
            hash
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|row| {
            let profile = CheckedProfile {
                id: row.profile,
                name: row.name,
                role: Role::from_number(row.role),
                main: row.main,
                picture: row.picture,
                appearance: household::Appearance::kept(&row.theme, &row.fonts, &row.text_size),
                app_password: Some(row.id),
            };
            (row.account, profile)
        }))
    }

    /// Notes the app password `id`, of `profile`, signing in `app` from
    /// `address` now, within `tx`: what that device signed in to with it
    /// before ends, as Jellyfin keeps one sign-in for each device, so an
    /// app that signs in at each start (Home Assistant) doesn't fill the
    /// list. The device is the one its `DeviceId` names; an app that sends
    /// none is the same device when it gives the same app and device names
    /// from the same address, unless no address is known (a named proxy
    /// that gave none, [`unknown_address`]): installs behind it would
    /// replace each other's. With the sign-ins whose tokens it ended, for the
    /// one it makes to go on with; none when it was ended meanwhile.
    pub(crate) async fn app_password_signs_in(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        id: Uuid,
        profile: Uuid,
        app: &AppDevice,
        address: Option<IpAddr>,
    ) -> Result<Option<(MadeBy, Vec<Uuid>)>, AccountsError> {
        let now = self.now();
        let still =
            sqlx::query!("UPDATE app_passwords SET last_used = ?3 WHERE id = ?1 AND profile_id = ?2", id, profile, now)
                .execute(&mut **tx)
                .await?;
        if still.rows_affected() == 0 {
            return Ok(None);
        }
        // As the token keeps them, so they match.
        let device_id = crate::jellyfin::clean_device_id(&app.device_id);
        let replaced = if device_id.is_empty() && address.is_some_and(unknown_address) {
            Vec::new()
        } else if device_id.is_empty() {
            let (app_name, device) = (crate::jellyfin::clean(&app.app), crate::jellyfin::clean(&app.device));
            let address = address.map(|a| a.to_string()).unwrap_or_default();
            sqlx::query_scalar!(
                r#"DELETE FROM jellyfin_tokens
                   WHERE app_password_id = ?1 AND device_id = '' AND app = ?2 AND device = ?3 AND address = ?4
                   RETURNING id AS "id!: Uuid""#,
                id,
                app_name,
                device,
                address
            )
            .fetch_all(&mut **tx)
            .await?
        } else {
            sqlx::query_scalar!(
                r#"DELETE FROM jellyfin_tokens WHERE app_password_id = ?1 AND device_id = ?2 RETURNING id AS "id!: Uuid""#,
                id,
                device_id
            )
            .fetch_all(&mut **tx)
            .await?
        };
        Ok(Some((MadeBy::AppPassword { id }, replaced)))
    }
}

/// Whether `address` is the one a client is given when a named proxy
/// gave none: RFC 6666's discard-only prefix, `100::/64`
/// (`proxies::UNKNOWN_CLIENT`), which no device is at. As
/// `playback::network::shared` tells it; neither crate is this one's to
/// depend on.
fn unknown_address(address: IpAddr) -> bool {
    matches!(address, IpAddr::V6(v6) if v6.segments()[..4] == [0x100, 0, 0, 0])
}

/// Checks `viewer` may end what `profile` holds: its own, or anything of
/// the account from its main profile.
fn mine_to_end(viewer: &SessionViewer, profile: Uuid) -> Result<(), AccountsError> {
    if viewer.main || viewer.profile == profile { Ok(()) } else { Err(AccountsError::Forbidden(Forbid::NotYours)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_passwords_are_read_however_theyre_typed() {
        let written = "h7qk-m2xp-9wtd-r4nb-c8fz-j3vs";
        assert_eq!(typed(written).as_deref(), Some("h7qkm2xp9wtdr4nbc8fzj3vs"));
        assert_eq!(typed("H7QK M2XP 9WTD R4NB C8FZ J3VS").as_deref(), Some("h7qkm2xp9wtdr4nbc8fzj3vs"));
        assert_eq!(typed("h7qkm2xp9wtdr4nbc8fzj3v"), None, "too short");
        assert_eq!(typed("h7qkm2xp9wtdr4nbc8fzj3vsx"), None, "too long");
        assert_eq!(typed("h7qkm2xp9wtdr4nbc8fzj3v0"), None, "no 0 or O");
        assert_eq!(
            typed("h7q1-m2xp-9wtd-r4nb-c8fz-j3vI").as_deref(),
            Some("h7qlm2xp9wtdr4nbc8fzj3vl"),
            "1 and I read as l"
        );
        assert_eq!(typed("correct horse battery"), None);
        assert_eq!(typed(&"a".repeat(10_000)), None, "read no further than it needs");
    }
}
