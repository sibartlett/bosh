//! Opening the database at start ([ops.md](../../../specs/ops.md#starting-and-stopping)):
//! the before-upgrade backup first when migrations would change it
//! ([ops.md](../../../specs/ops.md#backups)), then the migrations.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use backups::{BackupError, Backups, KeyPair, Kind, Upload, UploadsFn};
use catalog::Catalog;
use context::Context;
use db::{Db, DbError, Schema};

/// The database's file in the data folder.
pub const FILE_NAME: &str = backups::restore::DATABASE;

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("the backup before upgrading couldn't be made, so the database wasn't changed: {0}")]
    Backup(#[source] BackupError),
}

/// The uploads backups hold: the pictures people uploaded, as the catalog
/// lists them.
pub fn uploads(catalog: Catalog) -> UploadsFn {
    Arc::new(move || {
        let catalog = catalog.clone();
        Box::pin(async move {
            let hashes = catalog.uploaded_pictures().await.map_err(|err| err.to_string())?;
            Ok(hashes.iter().filter_map(|hash| Upload::blob(hash)).collect())
        })
    })
}

/// Open the data folder's database and bring its schema up to date, backing
/// it up first when that changes it. `keys` are the server's, for the
/// backup to hold when the passphrase sealed them.
pub async fn open(data: &Path, context: &Context, keys: KeyPair) -> Result<Db, OpenError> {
    let db = Db::open(&data.join(FILE_NAME)).await?;
    if db.schema().await? == Schema::Older {
        let catalog = Catalog::new(context.clone(), db.clone());
        // An older schema's uploads may not list: the backup goes on
        // without them rather than hold up the upgrade.
        let listed = uploads(catalog);
        let lenient: UploadsFn = Arc::new(move || {
            let listed = listed.clone();
            Box::pin(async move {
                Ok(listed().await.unwrap_or_else(|err| {
                    tracing::warn!("the uploads can't be listed, so the before-upgrade backup leaves them out: {err}");
                    Vec::new()
                }))
            })
        });
        let backups = Backups::new(context.clone(), db.clone(), data, Some(keys), lenient);
        let to: PathBuf = backups.back_up(Kind::BeforeUpgrade).await.map_err(OpenError::Backup)?;
        tracing::info!(backup = %to.display(), "Backed up the database before upgrading it");
    }
    db.migrate().await?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use context::{ManualClock, SeededRandom};

    use super::*;

    #[tokio::test]
    async fn a_new_database_is_made_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let context = Context::new(Arc::new(ManualClock::at_unix_secs(0)), Arc::new(SeededRandom::new(1)));
        let db = open(dir.path(), &context, KeyPair::new([1; 32], [2; 32])).await.unwrap();
        db.close().await;
        assert!(dir.path().join(FILE_NAME).exists());
        assert!(!dir.path().join("backups").exists());
    }
}
