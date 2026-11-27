//! Whether the server answers Jellyfin apps looking for servers on the
//! local network ([jellyfin.md](../../../specs/jellyfin.md#discovery)):
//! on by default, turned off in Settings → Other apps. The `jellyfin`
//! crate listens; this keeps the setting, and says when it changes.

use crate::{Accounts, AccountsError};

impl Accounts {
    /// Whether the server answers apps looking for servers. On by default.
    pub async fn discovery_on(&self) -> Result<bool, AccountsError> {
        Ok(sqlx::query_scalar!(r#"SELECT discovery AS "on: bool" FROM jellyfin_settings WHERE id = 1"#)
            .fetch_optional(self.inner.db.read())
            .await?
            .unwrap_or(true))
    }

    /// Turns answering apps looking for servers on or off, and tells
    /// [`Accounts::discovery_changes`]' receivers.
    pub async fn set_discovery(&self, on: bool) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT INTO jellyfin_settings (id, discovery) VALUES (1, ?1)
                      ON CONFLICT (id) DO UPDATE SET discovery = ?1",
            on
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.inner.discovery_changed.send_replace(());
        Ok(())
    }

    /// Changes as [`Accounts::set_discovery`] saves them: read
    /// [`Accounts::discovery_on`] again on each.
    pub fn discovery_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.inner.discovery_changed.subscribe()
    }
}
