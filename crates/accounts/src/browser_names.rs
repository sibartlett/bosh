//! Browsers' names ([web.md](../../../specs/web.md#casting-and-remote-control)):
//! what the person calls a browser of the account, set under Account, so
//! the account's other devices list it by that name rather than its
//! browser and system.

use uuid::Uuid;

use crate::{Accounts, AccountsError, Clash, check_name};

/// The most browsers an account may name.
pub const BROWSER_NAMES_AT_MOST: i64 = 64;

impl Accounts {
    /// The name `account` gave its browser `id`, if it gave one.
    pub async fn browser_name(&self, account: Uuid, id: Uuid) -> Result<Option<String>, AccountsError> {
        Ok(sqlx::query_scalar!("SELECT name FROM browser_names WHERE account_id = ?1 AND id = ?2", account, id)
            .fetch_optional(self.inner.db.read())
            .await?)
    }

    /// Names `account`'s browser `id` (1 to 64 printable characters,
    /// trimmed), or gives it back its own name with `None` or an empty
    /// name. Gives the name it has now.
    pub async fn name_browser(
        &self,
        account: Uuid,
        id: Uuid,
        name: Option<&str>,
    ) -> Result<Option<String>, AccountsError> {
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => Some(check_name("name", name)?),
            None => None,
        };
        let mut tx = self.inner.db.write().await?;
        match &name {
            Some(name) => {
                let named = sqlx::query_scalar!(
                    "SELECT COUNT(*) FROM browser_names WHERE account_id = ?1 AND id != ?2",
                    account,
                    id
                )
                .fetch_one(&mut *tx)
                .await?;
                if named >= BROWSER_NAMES_AT_MOST {
                    return Err(AccountsError::Conflict(Clash::TooManyBrowserNames));
                }
                sqlx::query!(
                    "INSERT INTO browser_names (account_id, id, name) VALUES (?1, ?2, ?3)
                     ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name",
                    account,
                    id,
                    name
                )
                .execute(&mut *tx)
                .await?;
            }
            None => {
                sqlx::query!("DELETE FROM browser_names WHERE account_id = ?1 AND id = ?2", account, id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(name)
    }
}
