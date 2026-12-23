//! What the `away` part keeps: one row, Bosh's address and each check's
//! last result.

use std::net::IpAddr;

use db::{Db, DbError};
use uuid::Uuid;

use crate::report::{AwayReport, HomeReport};
use crate::{Address, Way};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sql(#[from] sqlx::Error),
}

/// The row, as read.
#[derive(Debug, Clone, Default)]
pub(crate) struct Kept {
    /// The address saved in Settings, whether or not it's the one in use.
    pub address: Address,
    pub set_by: Option<Uuid>,
    pub set_at: Option<i64>,
    pub away: Option<AwayReport>,
    pub home: Option<HomeReport>,
    pub daily: Option<crate::Daily>,
    pub home_public: Vec<IpAddr>,
}

impl Kept {
    /// Forgets the checks' results: they were of another address.
    pub(crate) fn clear_checks(&mut self) {
        (self.away, self.home, self.daily) = (None, None, None);
    }
}

/// JSON kept, read back; what doesn't read (written by an older version, or
/// by hand) is none.
fn json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    text.and_then(|text| serde_json::from_str(&text).ok())
}

fn text<T: serde::Serialize>(value: Option<&T>) -> Option<String> {
    value.and_then(|value| serde_json::to_string(value).ok())
}

/// What's kept, as the server starts with the address its environment sets,
/// if it does. Also the address in use at the last start, when it was
/// another: the checks were of that one, so they're cleared.
pub(crate) async fn start(db: &Db, configured: Option<&Address>) -> Result<(Kept, Option<Address>), StoreError> {
    let row = sqlx::query!(
        r#"SELECT way, name, set_by AS "set_by: Uuid", set_at, away_check, home_check, home_public, daily, configured
           FROM away_address WHERE id = 1"#
    )
    .fetch_optional(db.read())
    .await?;
    let Some(row) = row else { return Ok((Kept::default(), None)) };
    // A way or name that doesn't read is Home only: nothing is offered at an address that may be wrong.
    let address = match (Way::parse(&row.way), row.name.as_deref().and_then(crate::name::parse)) {
        (Some(Way::Home), _) | (None, _) | (_, None) => Address::default(),
        (Some(way), Some(name)) => Address { way, name: Some(name) },
    };
    let now = configured.unwrap_or(&address);
    let before = json(row.configured.clone()).unwrap_or_else(|| address.clone());
    let changed = (before != *now).then_some(before);
    // One kept for a name that's no longer looked up says nothing.
    let daily = json(row.daily).filter(|_| now.looked_up());
    let mut kept = Kept {
        address,
        set_by: row.set_by,
        set_at: row.set_at,
        away: json(row.away_check),
        home: json(row.home_check),
        daily,
        home_public: json(Some(row.home_public)).unwrap_or_default(),
    };
    if changed.is_some() {
        kept.clear_checks();
    }
    // Not written, it's found again at the next start: Bosh has its address
    // all the same.
    let configured = text(configured);
    if configured != row.configured
        && let Err(err) = note(db, configured, &kept).await
    {
        tracing::warn!("the address the environment sets couldn't be noted: {err}");
    }
    Ok((kept, changed))
}

/// Notes the address the environment sets, and the checks as a start with it
/// keeps them. The one saved isn't touched, even when it doesn't read.
async fn note(db: &Db, configured: Option<String>, kept: &Kept) -> Result<(), StoreError> {
    let (away, home, daily) = (text(kept.away.as_ref()), text(kept.home.as_ref()), text(kept.daily.as_ref()));
    let mut tx = db.write().await?;
    sqlx::query!(
        "UPDATE away_address SET configured = ?1, away_check = ?2, home_check = ?3, daily = ?4 WHERE id = 1",
        configured,
        away,
        home,
        daily
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Writes what's kept, and the address the environment sets, which the
/// checks are then of, for the next [`start`] to compare with.
pub(crate) async fn write(db: &Db, kept: &Kept, configured: Option<&Address>) -> Result<(), StoreError> {
    let mut tx = db.write().await?;
    let way = kept.address.way.as_str();
    let (away, home) = (text(kept.away.as_ref()), text(kept.home.as_ref()));
    let (daily, configured) = (text(kept.daily.as_ref()), text(configured));
    let home_public = serde_json::to_string(&kept.home_public).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query!(
        "INSERT INTO away_address (id, way, name, set_by, set_at, away_check, home_check, home_public, daily,
             configured)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (id) DO UPDATE SET way = ?1, name = ?2, set_by = ?3, set_at = ?4,
             away_check = ?5, home_check = ?6, home_public = ?7, daily = ?8, configured = ?9",
        way,
        kept.address.name,
        kept.set_by,
        kept.set_at,
        away,
        home,
        home_public,
        daily,
        configured,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
