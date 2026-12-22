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
    /// The one in use.
    pub address: Address,
    /// Whether the server's environment sets it, over the one saved.
    pub configured: bool,
    pub set_by: Option<Uuid>,
    pub set_at: Option<i64>,
    pub away: Option<AwayReport>,
    pub home: Option<HomeReport>,
    pub daily: Option<crate::Daily>,
    pub home_public: Vec<IpAddr>,
}

/// JSON kept, read back; what doesn't read (written by an older version, or
/// by hand) is none.
fn json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    text.and_then(|text| serde_json::from_str(&text).ok())
}

fn text<T: serde::Serialize>(value: Option<&T>) -> Option<String> {
    value.and_then(|value| serde_json::to_string(value).ok())
}

/// What's kept, for a start with the address the environment sets, if it
/// does, and the address in use before when this start changes it, which
/// clears the checks.
pub(crate) async fn start(db: &Db, configured: Option<Address>) -> Result<(Kept, Option<Address>), StoreError> {
    let mut tx = db.write().await?;
    let row = sqlx::query!(
        r#"SELECT way, name, set_by AS "set_by: Uuid", set_at, away_check, home_check, home_public, daily, configured
           FROM away_address WHERE id = 1"#
    )
    .fetch_one(&mut *tx)
    .await?;
    // A way or name that doesn't read is Home only: nothing is offered at an address that may be wrong.
    let saved = match (Way::parse(&row.way), row.name.as_deref().and_then(crate::name::parse)) {
        (Some(Way::Home), _) | (None, _) | (_, None) => Address::default(),
        (Some(way), Some(name)) => Address { way, name: Some(name) },
    };
    let note = text(configured.as_ref());
    let noted = note != row.configured;
    let before = json(row.configured).unwrap_or_else(|| saved.clone());
    let from_environment = configured.is_some();
    let address = configured.unwrap_or(saved);
    let changed = before != address;
    if noted {
        sqlx::query!("UPDATE away_address SET configured = ?1 WHERE id = 1", note).execute(&mut *tx).await?;
    }
    if changed {
        sqlx::query!("UPDATE away_address SET away_check = NULL, home_check = NULL, daily = NULL WHERE id = 1")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let of_this = |check: Option<String>| check.filter(|_| !changed);
    let kept = Kept {
        // One kept for a name that's no longer looked up says nothing.
        daily: json(of_this(row.daily)).filter(|_| address.looked_up()),
        address,
        configured: from_environment,
        set_by: row.set_by.filter(|_| !from_environment),
        set_at: row.set_at.filter(|_| !from_environment),
        away: json(of_this(row.away_check)),
        home: json(of_this(row.home_check)),
        home_public: json(Some(row.home_public)).unwrap_or_default(),
    };
    Ok((kept, changed.then_some(before)))
}

/// Writes what's kept: the checks alone while the environment sets the
/// address, so the one saved stays.
pub(crate) async fn write(db: &Db, kept: &Kept) -> Result<(), StoreError> {
    let mut tx = db.write().await?;
    if !kept.configured {
        let way = kept.address.way.as_str();
        sqlx::query!(
            "UPDATE away_address SET way = ?1, name = ?2, set_by = ?3, set_at = ?4 WHERE id = 1",
            way,
            kept.address.name,
            kept.set_by,
            kept.set_at,
        )
        .execute(&mut *tx)
        .await?;
    }
    let (away, home) = (text(kept.away.as_ref()), text(kept.home.as_ref()));
    let daily = text(kept.daily.as_ref());
    let home_public = serde_json::to_string(&kept.home_public).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query!(
        "UPDATE away_address SET away_check = ?1, home_check = ?2, home_public = ?3, daily = ?4 WHERE id = 1",
        away,
        home,
        home_public,
        daily,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
