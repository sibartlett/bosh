//! Account email is private to the main profile. A link proves mailbox
//! access only, never the identity of the person making a change.
use crate::{Accounts, AccountsError, Device, Forbid, SessionViewer, hash_token, passkeys::Given, two_step};
use uuid::Uuid;

#[derive(Default)]
pub struct Email {
    pub verified: Option<String>,
    pub pending: Option<String>,
    pub sent: bool,
    pub expired: bool,
    pub failed: bool,
}

pub enum Change<'a> {
    Set(&'a str),
    Discard,
    Remove,
}

pub enum Proof<'a> {
    Password { password: &'a str, device: &'a Device, at_home: bool },
    Provider,
    Passkey,
}

/// A verification link about to be sent.
pub struct Verification {
    pub token: String,
    /// The link it replaced: its digest and when it expires.
    before: Option<(Vec<u8>, i64)>,
}

pub(crate) async fn initial(
    tx: &mut sqlx::SqliteConnection,
    account: Uuid,
    email: Option<&str>,
) -> Result<(), AccountsError> {
    if let Some(address) = email {
        sqlx::query!("INSERT INTO account_email(account_id,pending) VALUES(?1,?2)", account, address)
            .execute(tx)
            .await?;
    }
    Ok(())
}

impl Accounts {
    pub async fn email(&self, viewer: &SessionViewer) -> Result<Email, AccountsError> {
        two_step::main_profile(viewer)?;
        let row = sqlx::query!(
            "SELECT verified,pending,expires,failed FROM account_email WHERE account_id=?1",
            viewer.account
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map_or_else(Email::default, |r| Email {
            verified: r.verified,
            pending: r.pending,
            sent: r.expires.is_some(),
            expired: r.expires.is_some_and(|until| until <= self.now()),
            failed: r.failed != 0,
        }))
    }

    pub async fn change_email(
        &self,
        viewer: &SessionViewer,
        change: Change<'_>,
        proof: Proof<'_>,
        given: Option<Given<'_>>,
    ) -> Result<(), AccountsError> {
        two_step::main_profile(viewer)?;
        let id = viewer.session;
        let account = viewer.account;
        let mut provider = None;
        match proof {
            Proof::Password { password, device, at_home } => {
                if !two_step::password_signs_in(self.password_sign_in().await?, Some(viewer.role), at_home) {
                    return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
                }
                self.prove(account, two_step::needed(Some(password))?, given, device).await?;
            }
            Proof::Passkey => self.take_own_passkey(account, given.ok_or(AccountsError::WrongPassword)?).await?,
            Proof::Provider => {
                let now = self.now();
                let row = sqlx::query!(
                    "SELECT email_until,email_second FROM sessions WHERE id=?1 AND account_id=?2 AND email_until>?3",
                    id,
                    account,
                    now
                )
                .fetch_optional(self.inner.db.read())
                .await?
                .ok_or(AccountsError::Forbidden(Forbid::ConfirmThroughProvider))?;
                if row.email_second == 0 {
                    self.take_code(account, given).await?;
                }
                provider = Some(row.email_until);
            }
        }
        let mut tx = self.inner.db.write().await?;
        let now = self.now();
        let valid = sqlx::query!(
            "UPDATE sessions SET email_until = 0, email_second = 0
             WHERE id = ?1 AND account_id = ?2 AND profile_id = ?3
               AND (?4 IS NULL OR (email_until = ?4 AND email_until > ?5))",
            id,
            account,
            viewer.profile,
            provider,
            now
        )
        .execute(&mut *tx)
        .await?;
        if valid.rows_affected() == 0 {
            return Err(AccountsError::NotFound);
        }
        match change {
            Change::Set(address) => {
                sqlx::query!(
                    "INSERT INTO account_email(account_id,pending) VALUES(?1,?2)
                    ON CONFLICT(account_id) DO UPDATE SET pending=?2,digest=NULL,expires=NULL,failed=0",
                    account,
                    address
                )
                .execute(&mut *tx)
                .await?;
            }
            Change::Discard => {
                sqlx::query!(
                    "UPDATE account_email SET pending=NULL,digest=NULL,expires=NULL,failed=0 WHERE account_id=?1",
                    account
                )
                .execute(&mut *tx)
                .await?;
            }
            Change::Remove => {
                sqlx::query!("DELETE FROM account_email WHERE account_id=?1", account).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Rotate before sending. Concurrent changes invalidate the previous
    /// link even when delivery is still in progress.
    pub async fn verification(&self, account: Uuid, address: &str) -> Result<Option<Verification>, AccountsError> {
        let token = self.hex::<{ crate::TOKEN_LEN }>();
        let digest = hash_token(&token);
        let now = self.now();
        let expires = now + 86_400_000;
        let mut tx = self.inner.db.write().await?;
        let Some(before) = sqlx::query!(
            "SELECT digest,expires FROM account_email WHERE account_id=?1 AND pending=?2",
            account,
            address
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        sqlx::query!(
            "UPDATE account_email SET digest=?2,expires=?3,failed=0 WHERE account_id=?1",
            account,
            digest,
            expires
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let before = before.digest.zip(before.expires).filter(|&(_, until)| until > now);
        Ok(Some(Verification { token, before }))
    }

    /// Records that `sent`'s message failed. The link it replaced, if it
    /// still worked, works again, as its own message may be in the inbox
    /// already, unless this one `may_arrive` all the same.
    pub async fn delivery_failed(
        &self,
        account: Uuid,
        sent: Verification,
        may_arrive: bool,
    ) -> Result<(), AccountsError> {
        let digest = hash_token(&sent.token);
        let restore = !may_arrive && sent.before.is_some();
        let (before, expires) = sent.before.unzip();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE account_email SET failed=1,digest=IIF(?3,?4,digest),expires=IIF(?3,?5,expires)
             WHERE account_id=?1 AND digest=?2",
            account,
            digest,
            restore,
            before,
            expires
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn verify_email(
        &self,
        viewer: &SessionViewer,
        token: &str,
        confirm: bool,
    ) -> Result<Option<String>, AccountsError> {
        two_step::main_profile(viewer)?;
        let digest = hash_token(token);
        let account = viewer.account;
        if !confirm {
            let now = self.now();
            return Ok(sqlx::query_scalar!(
                "SELECT pending FROM account_email WHERE account_id=?1 AND digest=?2 AND expires>?3",
                account,
                digest,
                now
            )
            .fetch_optional(self.inner.db.read())
            .await?
            .flatten());
        }
        let mut tx = self.inner.db.write().await?;
        let now = self.now();
        let verified = sqlx::query_scalar!(
            "UPDATE account_email SET verified=pending,pending=NULL,digest=NULL,expires=NULL,failed=0
            WHERE account_id=?1 AND digest=?2 AND expires>?3 RETURNING verified",
            account,
            digest,
            now
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        tx.commit().await?;
        Ok(verified)
    }
}
