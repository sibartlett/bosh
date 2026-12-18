//! Browsers' names ([web.md](../../../specs/web.md#casting-and-remote-control)):
//! what the person calls a browser of the account, set under Account, so
//! the account's other devices list it by that name rather than its
//! browser and system.

use uuid::Uuid;

use crate::{Accounts, AccountsError, check_name};

/// The most browsers an account keeps names for: naming another gives the
/// one named longest ago back its own.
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
    /// name. Gives the name it has now. Past [`BROWSER_NAMES_AT_MOST`],
    /// the browser named longest ago has its own name again.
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
                let now = self.inner.context.now_ms();
                sqlx::query!(
                    "INSERT INTO browser_names (account_id, id, name, named) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, named = excluded.named",
                    account,
                    id,
                    name,
                    now
                )
                .execute(&mut *tx)
                .await?;
                // Past the most, the one named longest ago has its own name again.
                sqlx::query!(
                    "DELETE FROM browser_names WHERE account_id = ?1 AND id IN (
                         SELECT id FROM browser_names WHERE account_id = ?1
                         ORDER BY named DESC, id LIMIT -1 OFFSET ?2)",
                    account,
                    BROWSER_NAMES_AT_MOST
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
