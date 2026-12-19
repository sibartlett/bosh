//! What moving in from Plex asks of the accounts
//! ([accounts.md](../../../specs/accounts.md#moving-in)): profiles and
//! accounts made by the move, for Plex's Home users, and the PINs typed for
//! them. The move runs as a job, with no session: the administrator who
//! started it was checked then, so these take no viewer.

use uuid::Uuid;

use crate::household::{Account, PICTURE_AT_MOST, Profile, picture_type};
use crate::pins::check_pin;
use crate::{Accounts, AccountsError, Clash, PROFILES_AT_MOST, Refused, Role, check_name};

/// Tries at a free sign-in name for an account the move makes ("Sam",
/// "Sam 2", …), before it gives up.
const NAME_TRIES: u32 = 20;

impl Accounts {
    /// Copies a Plex picture into a profile that has no picture of its own.
    pub async fn keep_moved_picture(&self, profile: Uuid, bytes: &[u8]) -> Result<(), AccountsError> {
        let content_type = picture_type(bytes)
            .filter(|_| bytes.len() <= PICTURE_AT_MOST)
            .ok_or(AccountsError::Invalid { field: "picture", why: Refused::Picture })?;
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT INTO profile_pictures (profile_id, bytes, content_type, updated) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (profile_id) DO NOTHING",
            profile,
            bytes,
            content_type,
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// `account`'s profiles, the main profile first.
    pub async fn account_profiles(&self, account: Uuid) -> Result<Vec<Profile>, AccountsError> {
        self.profiles_where(Some(account)).await
    }

    /// A profile, wherever it is.
    pub async fn profile_by_id(&self, id: Uuid) -> Result<Option<Profile>, AccountsError> {
        self.profile_row(id).await
    }

    /// Adds profile `id`, named `name`, to `account` for a Plex Home user,
    /// as [`Accounts::add_profile`] does: a member, starting at the main
    /// profile's limits, which the move then sets. The move chooses the id
    /// first and keeps it, so a retry finds the profile made: one already
    /// there is given back as it is.
    pub async fn add_moved_profile(&self, id: Uuid, account: Uuid, name: &str) -> Result<Profile, AccountsError> {
        if let Some(made) = self.profile_row(id).await? {
            return Ok(made);
        }
        let name = check_name("name", name)?;
        let (now, member) = (self.now(), Role::Member.number());
        let mut tx = self.inner.db.write().await?;
        let main =
            sqlx::query_scalar!(r#"SELECT id AS "id: Uuid" FROM profiles WHERE account_id = ?1 AND main = 1"#, account)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AccountsError::NotFound)?;
        let count = sqlx::query_scalar!("SELECT COUNT(*) FROM profiles WHERE account_id = ?1", account)
            .fetch_one(&mut *tx)
            .await?;
        if count >= PROFILES_AT_MOST {
            return Err(AccountsError::Conflict(Clash::TooManyProfiles));
        }
        sqlx::query!(
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            id,
            account,
            name,
            member,
            now
        )
        .execute(&mut *tx)
        .await?;
        self.limits().copy(&mut tx, main, id).await?;
        tx.commit().await?;
        tracing::info!(profile = %id, "moving in made a profile");
        self.profile_row(id).await?.ok_or(AccountsError::NotFound)
    }

    /// Makes account `id`, with main profile `profile` named
    /// `profile_name`, for a Plex Home member, as an administrator makes
    /// one: a member with every library, its sign-in name `name` (or
    /// `name 2`, … where it's taken). Its password is random and never
    /// shown: an administrator sets one for them (Users → Set password),
    /// which they change when they first sign in. As with
    /// [`Accounts::add_moved_profile`], one already there is given back.
    pub async fn make_moved_account(
        &self,
        id: Uuid,
        profile: Uuid,
        name: &str,
        profile_name: &str,
    ) -> Result<Account, AccountsError> {
        match self.account_row(id).await {
            Ok(made) => return Ok(made),
            Err(AccountsError::NotFound) => {}
            Err(err) => return Err(err),
        }
        let name = check_name("name", name)?;
        let profile_name = check_name("profile_name", profile_name).unwrap_or_else(|_| name.clone());
        let password: [u8; 24] = self.random();
        let password: String = password.iter().map(|b| format!("{b:02x}")).collect();
        let hash = self.inner.passwords.hash(&password, self.random()).await?;
        let (now, member) = (self.now(), Role::Member.number());
        for n in 1..=NAME_TRIES {
            let tried = if n == 1 { name.clone() } else { format!("{name} {n}") };
            let Ok(tried) = check_name("name", &tried) else { break };
            let mut tx = self.inner.db.write().await?;
            let taken = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM accounts WHERE name = ?1) AS "taken: bool""#,
                tried
            )
            .fetch_one(&mut *tx)
            .await?;
            if taken {
                continue;
            }
            sqlx::query!(
                "INSERT INTO accounts (id, name, password_hash, created, home, password_change_needed)
                 VALUES (?1, ?2, ?3, ?4, 0, 1)",
                id,
                tried,
                hash,
                now
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                profile,
                id,
                profile_name,
                member,
                now
            )
            .execute(&mut *tx)
            .await?;
            // An account with only a password: password sign-in comes back
            // on, if it was off.
            crate::two_step::password_sign_in_holds(&mut tx).await?;
            tx.commit().await?;
            tracing::info!(account = %id, "moving in made an account");
            return self.account_row(id).await;
        }
        Err(AccountsError::Invalid { field: "name", why: Refused::Taken })
    }

    /// A PIN's hash, once it's checked as a PIN: kept by the move until
    /// it sets it ([`Accounts::set_moved_pin`]).
    pub async fn hash_pin(&self, pin: &str) -> Result<String, AccountsError> {
        check_pin(pin)?;
        Ok(self.inner.passwords.hash(pin, self.random()).await?)
    }

    /// Sets the administrator's own `profile`'s PIN, chosen while moving
    /// in, from its hash ([`Accounts::hash_pin`]).
    pub async fn set_moved_pin(&self, profile: Uuid, hash: &str) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let set = sqlx::query!("UPDATE profiles SET pin_hash = ?2, pin_wrong = 0 WHERE id = ?1", profile, hash)
            .execute(&mut *tx)
            .await?;
        if set.rows_affected() == 0 {
            return Err(AccountsError::NotFound);
        }
        tx.commit().await?;
        self.attempts().pins.forget(&profile);
        Ok(())
    }

    /// Gives a Plex Home user's `profile` the Plex PIN typed for them
    /// (its hash, [`Accounts::hash_pin`]), as Pley's import does: only
    /// where it has no PIN of its own yet (one set here, or while the move
    /// ran, stays), and only on a member's profile that isn't an account's
    /// own sign-in, so a 4-digit PIN never stands in for a password or an
    /// administrator's protection. With no hash, says how the profile is.
    pub async fn give_moved_pin(&self, profile: Uuid, hash: Option<&str>) -> Result<MovedPin, AccountsError> {
        let member = Role::Member.number();
        if let Some(hash) = hash {
            let mut tx = self.inner.db.write().await?;
            let set = sqlx::query!(
                "UPDATE profiles SET pin_hash = ?2, pin_wrong = 0
                 WHERE id = ?1 AND pin_hash IS NULL AND main = 0 AND role = ?3",
                profile,
                hash,
                member
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            if set.rows_affected() > 0 {
                self.attempts().pins.forget(&profile);
                return Ok(MovedPin::Kept);
            }
        }
        let row = sqlx::query!(
            r#"SELECT pin_hash IS NOT NULL AS "has!: bool", main AS "main!: bool", role FROM profiles WHERE id = ?1"#,
            profile
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        Ok(if row.has {
            MovedPin::HadOne
        } else if row.main || row.role != member {
            MovedPin::NotThisProfile
        } else {
            MovedPin::NotTyped
        })
    }
}

/// What [`Accounts::give_moved_pin`] did with a Plex PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovedPin {
    /// The profile took it.
    Kept,
    /// The profile had a PIN of its own already, which stays.
    HadOne,
    /// None was typed, and the profile has none.
    NotTyped,
    /// An account's own sign-in, or an administrator's profile: it's
    /// protected by a password, and takes no Plex PIN.
    NotThisProfile,
}
