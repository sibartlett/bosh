//! The server's time zone ([ops.md](../../../specs/ops.md#the-servers-time-zone)):
//! an IANA name, set in setup or Settings → Server. None set follows the
//! host's.

use context::Zone;

use crate::{Accounts, AccountsError};

impl Accounts {
    /// The time zone set, if one was; a name the time zone database no
    /// longer knows counts as none.
    pub async fn time_zone_set(&self) -> Result<Option<Zone>, AccountsError> {
        let name = sqlx::query_scalar!("SELECT name FROM server_time_zone WHERE id = 1")
            .fetch_optional(self.inner.db.read())
            .await?
            .flatten();
        Ok(name.as_deref().and_then(Zone::named))
    }

    /// The zone the server runs in: the one set, else the host's.
    pub async fn time_zone(&self) -> Result<Zone, AccountsError> {
        Ok(self.time_zone_set().await?.unwrap_or_else(Zone::host))
    }

    /// Sets the time zone, or `None` to follow the host's, within a
    /// transaction another part's change is in; the caller commits it, then
    /// gives the context the zone.
    pub async fn set_time_zone_in(
        tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
        zone: Option<&Zone>,
    ) -> Result<(), AccountsError> {
        let name = zone.map(Zone::name);
        sqlx::query!("UPDATE server_time_zone SET name = ?1 WHERE id = 1", name).execute(&mut **tx).await?;
        Ok(())
    }
}
