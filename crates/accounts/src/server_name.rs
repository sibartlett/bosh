//! The server's name ([web.md](../../../specs/web.md#signing-in)): what the
//! sign-in page and invitations call the server. Named in setup or Settings
//! → Server; none until then.

use crate::{Accounts, AccountsError, check_name};

impl Accounts {
    /// Whether a backdrop may be shown before sign-in.
    pub async fn sign_in_art(&self) -> Result<bool, AccountsError> {
        Ok(sqlx::query_scalar!(r#"SELECT sign_in_art AS "art!: bool" FROM server_name WHERE id = 1"#)
            .fetch_one(self.inner.db.read())
            .await?)
    }

    /// Saves the choice alongside the rest of the server's settings.
    pub async fn set_sign_in_art_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        enabled: bool,
    ) -> Result<(), AccountsError> {
        sqlx::query!("UPDATE server_name SET sign_in_art = ?1 WHERE id = 1", enabled).execute(&mut **tx).await?;
        Ok(())
    }

    /// The server's name, once it has one.
    pub async fn server_name(&self) -> Result<Option<String>, AccountsError> {
        Ok(sqlx::query_scalar!("SELECT name FROM server_name WHERE id = 1").fetch_one(self.inner.db.read()).await?)
    }

    /// The server's name as apps and devices show it: "Bosh" until one is
    /// given.
    pub(crate) async fn shown_server_name(&self) -> Result<String, AccountsError> {
        Ok(match self.server_name().await? {
            Some(name) if !name.trim().is_empty() => name,
            _ => "Bosh".to_owned(),
        })
    }

    /// A name the server can take, trimmed; or why not.
    pub fn check_server_name(name: &str) -> Result<String, AccountsError> {
        check_name("name", name)
    }

    /// Names the server: 1 to 64 printable characters, trimmed.
    pub async fn set_server_name(&self, name: &str) -> Result<String, AccountsError> {
        let mut tx = self.inner.db.write().await?;
        let name = Self::set_server_name_in(&mut tx, name).await?;
        tx.commit().await?;
        Ok(name)
    }

    /// [`Accounts::set_server_name`] within a transaction another part's
    /// change is in, so both are saved or neither; the caller commits it.
    pub async fn set_server_name_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        name: &str,
    ) -> Result<String, AccountsError> {
        let name = check_name("name", name)?;
        sqlx::query!("UPDATE server_name SET name = ?1 WHERE id = 1", name).execute(&mut **tx).await?;
        Ok(name)
    }
}
