//! The server's time zone ([ops.md](../../../specs/ops.md#the-servers-time-zone)):
//! an IANA name, set in setup or Settings → Server. None set follows the
//! host's.

use context::Zone;

use crate::{Accounts, AccountsError};

/// The time zone as it's saved.
#[derive(Debug, Clone)]
pub enum SavedZone {
    /// None set: the host's.
    Host,
    Set(Zone),
    /// A name Bosh's time zone database doesn't know (one a later release
    /// of it dropped, say): the host's is used, and whoever reads it says so.
    Unknown(String),
}

impl SavedZone {
    /// The zone the server runs in: the one set, else the host's.
    pub fn zone(self) -> Zone {
        match self {
            Self::Set(zone) => zone,
            Self::Host | Self::Unknown(_) => Zone::host(),
        }
    }
}

impl Accounts {
    /// The time zone as it's saved, known or not.
    pub async fn saved_time_zone(&self) -> Result<SavedZone, AccountsError> {
        let name = sqlx::query_scalar!("SELECT name FROM server_time_zone WHERE id = 1")
            .fetch_optional(self.inner.db.read())
            .await?
            .flatten();
        Ok(match name {
            None => SavedZone::Host,
            Some(name) => Zone::named(&name).map_or(SavedZone::Unknown(name), SavedZone::Set),
        })
    }

    /// The time zone set, if one was; a name the time zone database no
    /// longer knows counts as none ([`Accounts::saved_time_zone`] tells it).
    pub async fn time_zone_set(&self) -> Result<Option<Zone>, AccountsError> {
        Ok(match self.saved_time_zone().await? {
            SavedZone::Set(zone) => Some(zone),
            SavedZone::Host | SavedZone::Unknown(_) => None,
        })
    }

    /// The zone the server runs in: the one set, else the host's.
    pub async fn time_zone(&self) -> Result<Zone, AccountsError> {
        Ok(self.saved_time_zone().await?.zone())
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
