//! The way back in from the server's command line, when nothing in the web
//! client can help: `bosh reset-password` and `bosh reset-two-step`
//! ([ops.md](../../../specs/ops.md#the-command-line),
//! [accounts.md](../../../specs/accounts.md#getting-back-in)). Whoever runs
//! them can read the data folder, which already means control of the
//! server, so they ask for nothing more.

use uuid::Uuid;

use crate::household::end_everything;
use crate::{Accounts, AccountsError, check_password, two_step};

/// What a reset found, for the command to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reset {
    /// The account's sign-in name, as stored.
    pub name: String,
    /// Whether it's the owner's.
    pub owner: bool,
    /// Whether its two-step sign-in is on (after the reset).
    pub two_step_on: bool,
    /// Whether password sign-in is on for everyone; while it's off, only
    /// the owner's password signs in, and only at home.
    pub password_sign_in: bool,
    /// Passkeys removed (`reset-two-step`).
    pub passkeys_removed: u64,
}

impl Accounts {
    /// Sets the password of the account signing in as `name`, as the
    /// person running the command chose it: no change is asked for at the
    /// next sign-in. It ends the account's sessions, app grants, Jellyfin
    /// tokens and app passwords, as a password an administrator sets does,
    /// and it leaves two-step sign-in as it is.
    pub async fn reset_password(&self, name: &str, password: &str) -> Result<Reset, AccountsError> {
        let (id, stored) = self.account_named(name).await?;
        check_password(password, &stored)?;
        let hash = self.inner.passwords.hash(password, self.random()).await?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE accounts SET password_hash = ?2, password_change_needed = 0 WHERE id = ?1", id, hash)
            .execute(&mut *tx)
            .await?;
        end_everything(&mut tx, id, None, None).await?;
        self.forget_waiting(id);
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        tracing::info!(account = %id, "the account's password was reset from the command line");
        self.reset_said(id, stored, 0).await
    }

    /// Turns off the two-step sign-in of the account signing in as `name`,
    /// for someone locked out with no app, passkey or recovery code left:
    /// its app, recovery codes and passkeys all go (passkeys go with Turn
    /// off two-step, as an administrator's does while it's required), and
    /// its sessions, app grants, Jellyfin tokens and app passwords end, as
    /// a lost device may still be signed in. While two-step is required,
    /// the account sets it up again at its next sign-in.
    pub async fn reset_two_step(&self, name: &str) -> Result<Reset, AccountsError> {
        let (id, stored) = self.account_named(name).await?;
        let mut tx = self.inner.db.write().await?;
        let had_app = two_step::turn_off(&mut tx, id).await?;
        let passkeys = sqlx::query!("DELETE FROM passkeys WHERE account_id = ?1", id).execute(&mut *tx).await?;
        if !had_app && passkeys.rows_affected() == 0 {
            return Err(AccountsError::Conflict(crate::Clash::TwoStepOff));
        }
        end_everything(&mut tx, id, None, None).await?;
        self.forget_waiting(id);
        tx.commit().await?;
        self.sign_ins_may_have_ended();
        self.forget_app_setup(id);
        tracing::info!(account = %id, "the account's two-step sign-in was reset from the command line");
        self.reset_said(id, stored, passkeys.rows_affected()).await
    }

    /// The account signing in as `name` (as sign-in matches it) and its
    /// name as stored.
    async fn account_named(&self, name: &str) -> Result<(Uuid, String), AccountsError> {
        let trimmed = name.trim();
        let row = sqlx::query!(r#"SELECT id AS "id: Uuid", name FROM accounts WHERE name = ?1"#, trimmed)
            .fetch_optional(self.inner.db.read())
            .await?
            .ok_or(AccountsError::NotFound)?;
        Ok((row.id, row.name))
    }

    async fn reset_said(&self, id: Uuid, name: String, passkeys_removed: u64) -> Result<Reset, AccountsError> {
        Ok(Reset {
            name,
            owner: self.is_owners(id).await?,
            two_step_on: self.two_step_on(id).await?,
            password_sign_in: self.password_sign_in().await?,
            passkeys_removed,
        })
    }
}
