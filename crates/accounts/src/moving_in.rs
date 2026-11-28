//! What moving in from Plex asks of the accounts
//! ([accounts.md](../../../specs/accounts.md#moving-in)): profiles and
//! accounts made by the move, for Plex's Home users, and the PINs typed for
//! them. The move runs as a job, with no session: the administrator who
//! started it was checked then, so these take no viewer.

use uuid::Uuid;

use crate::household::{Account, Profile};
use crate::pins::check_pin;
use crate::{Accounts, AccountsError, Clash, PROFILES_AT_MOST, Refused, Role, check_name};

/// Tries at a free sign-in name for an account the move makes ("Sam",
/// "Sam 2", …), before it gives up.
const NAME_TRIES: u32 = 20;

impl Accounts {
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

    /// Sets `profile`'s PIN from its hash ([`Accounts::hash_pin`]).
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
}
