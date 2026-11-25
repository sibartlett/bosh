//! The server's name ([web.md](../../../specs/web.md#signing-in)): what the
//! sign-in page and invitations call the server. Named in setup or Settings
//! → Server; none until then.

use crate::{Accounts, AccountsError, check_name};

impl Accounts {
    /// The server's name, once it has one.
    pub async fn server_name(&self) -> Result<Option<String>, AccountsError> {
        Ok(sqlx::query_scalar!("SELECT name FROM server_name WHERE id = 1").fetch_one(self.inner.db.read()).await?)
    }

    /// A name the server can take, trimmed; or why not.
    pub fn check_server_name(name: &str) -> Result<String, AccountsError> {
        check_name("name", name)
    }

    /// Names the server: 1 to 64 printable characters, trimmed.
    pub async fn set_server_name(&self, name: &str) -> Result<String, AccountsError> {
        let name = check_name("name", name)?;
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE server_name SET name = ?1 WHERE id = 1", name).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(name)
    }
}
