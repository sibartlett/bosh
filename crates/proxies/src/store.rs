//! What the `proxies` part keeps: the list the owner made in Settings →
//! Network, when the server's configuration doesn't set it.

use db::{Db, DbError};
use uuid::Uuid;

use crate::{Confirmed, Network};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sql(#[from] sqlx::Error),
}

/// One on the list, and who confirmed it if it's on the internet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    pub network: Network,
    pub confirmed: Option<Confirmed>,
}

/// The list, in the order it was made. A row that isn't a network (written
/// by hand) is left out.
pub(crate) async fn list(db: &Db) -> Result<Vec<Kept>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT network, confirmed_by AS "confirmed_by: Uuid", confirmed_at
           FROM proxies_trusted ORDER BY added, network"#
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let network = row.network.parse().ok()?;
            let confirmed = row.confirmed_by.zip(row.confirmed_at).map(|(by, at)| Confirmed { by, at });
            Some(Kept { network, confirmed })
        })
        .collect())
}

pub(crate) async fn add(db: &Db, added: &[Kept], now: i64) -> Result<(), StoreError> {
    let mut tx = db.write().await?;
    for kept in added {
        let network = kept.network.to_string();
        let (by, at) = (kept.confirmed.map(|c| c.by), kept.confirmed.map(|c| c.at));
        sqlx::query!(
            "INSERT INTO proxies_trusted (network, added, confirmed_by, confirmed_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (network) DO NOTHING",
            network,
            now,
            by,
            at
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Takes `network` off, in every row naming it however it's written (a row
/// written by hand may say `127.0.0.1/32`).
pub(crate) async fn remove(db: &Db, network: &Network) -> Result<(), StoreError> {
    let mut tx = db.write().await?;
    let rows = sqlx::query!("SELECT network FROM proxies_trusted").fetch_all(&mut *tx).await?;
    for row in rows.into_iter().filter(|row| row.network.parse::<Network>().is_ok_and(|n| n == *network)) {
        sqlx::query!("DELETE FROM proxies_trusted WHERE network = ?1", row.network).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
