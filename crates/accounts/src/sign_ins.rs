//! Sign-ins, browsers' sessions and apps' Jellyfin tokens alike, by their
//! ids, for what plays with one: which are over, so it ends with them
//! (accounts.md#what-ends-with-a-sign-in).

use std::collections::HashSet;

use uuid::Uuid;

use crate::{Accounts, AccountsError};

impl Accounts {
    /// Verify the current profile of a previously authenticated player.
    pub async fn player_signed_in(&self, id: Uuid, account: Uuid, profile: Uuid) -> Result<bool, AccountsError> {
        let row=sqlx::query!(
            r#"SELECT EXISTS (SELECT 1 FROM sessions s JOIN accounts a ON a.id = s.account_id
                              WHERE s.id = ?1 AND a.disabled = 0 AND s.account_id = ?2 AND s.profile_id = ?3)
                   OR EXISTS (SELECT 1 FROM jellyfin_tokens t JOIN accounts a ON a.id = t.account_id
                              WHERE t.id = ?1 AND a.disabled = 0 AND t.account_id = ?2 AND t.profile_id = ?3) AS "holds!: bool""#,
            id, account, profile
        ).fetch_one(self.inner.db.read()).await?;
        Ok(row.holds)
    }

    /// Which of `playing` are over: signed out or ended any other way, or
    /// their account disabled.
    pub async fn sign_ins_over(&self, playing: &HashSet<Uuid>) -> Result<HashSet<Uuid>, AccountsError> {
        let mut over = HashSet::new();
        for sign_in in playing {
            if !self.sign_in_holds(*sign_in).await? {
                over.insert(*sign_in);
            }
        }
        Ok(over)
    }

    /// Whether the sign-in `id` still holds. Not whether it's been idle too
    /// long: its next use says so.
    pub async fn sign_in_holds(&self, id: Uuid) -> Result<bool, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT EXISTS (SELECT 1 FROM sessions s JOIN accounts a ON a.id = s.account_id
                              WHERE s.id = ?1 AND a.disabled = 0)
                   OR EXISTS (SELECT 1 FROM jellyfin_tokens t JOIN accounts a ON a.id = t.account_id
                              WHERE t.id = ?1 AND a.disabled = 0) AS "holds!: bool""#,
            id
        )
        .fetch_one(self.inner.db.read())
        .await?;
        Ok(row.holds)
    }
}
