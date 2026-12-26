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
            let hashes = catalog.uploaded_pictures().await?;
            Ok(hashes.iter().filter_map(|hash| Upload::blob(hash)).collect())
        })
    })
}

/// Why the server's time zone isn't the one used: the host's is, in its
/// place.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ZoneNotUsed {
    #[error("the server's time zone can't be read ({0}), so it's the host's")]
    Unreadable(String),
    #[error("the server's time zone, {0}, isn't one this version knows, so it's the host's")]
    Unknown(String),
}

impl ZoneNotUsed {
    /// Says it in the log: an unknown name as a warning, one that can't be
    /// read as an error.
    pub fn log(&self) {
        match self {
            Self::Unknown(_) => tracing::warn!("{self}"),
            Self::Unreadable(_) => tracing::error!("{self}"),
        }
    }
}

/// Gives `context` the server's time zone as saved (the one set, else the
/// host's): at start, and for a backup made before the server has (or
/// without it: `bosh backup`, `bosh restore`), whose rotation keeps the
/// server's days and weeks. A database whose schema has no zone yet is the
/// host's. Answers why the zone set isn't used, when it isn't (the host's
/// is given then), for the caller to say.
pub async fn use_server_zone(context: &Context, db: &Db) -> Result<(), ZoneNotUsed> {
    let has_zone: Result<bool, sqlx::Error> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'server_time_zone')",
    )
    .fetch_one(db.read())
    .await;
    let saved = match has_zone {
        Ok(false) => Ok(accounts::SavedZone::Host),
        Ok(true) => accounts::Accounts::new(context.clone(), db.clone())
            .saved_time_zone()
            .await
            .map_err(|err| ZoneNotUsed::Unreadable(err.to_string())),
        Err(err) => Err(ZoneNotUsed::Unreadable(err.to_string())),
    };
    context.set_zone(saved.as_ref().map_or_else(|_| context::Zone::host(), accounts::SavedZone::zone));
    match saved? {
        accounts::SavedZone::Unknown(name) => Err(ZoneNotUsed::Unknown(name)),
        accounts::SavedZone::Host | accounts::SavedZone::Set(_) => Ok(()),
    }
}

/// Open the data folder's database and bring its schema up to date, backing
/// it up first when that changes it. `keys` are the server's, for the
/// backup to hold when the passphrase sealed them, and `backup_folder` where
/// the environment says it goes.
pub async fn open(
    data: &Path,
    context: &Context,
    keys: KeyPair,
    backup_folder: Option<PathBuf>,
) -> Result<Db, OpenError> {
    let db = Db::open(&data.join(FILE_NAME)).await?;
    // Why the server's zone isn't used: said at start once the database
    // opens, or here when it doesn't (a stop meanwhile says neither).
    let mut unsaid = None;
    if let Err(err) = upgrade(data, context, keys, backup_folder, &db, &mut unsaid).await {
        if let Some(why) = unsaid {
            why.log();
        }
        db.close().await;
        return Err(err);
    }
    Ok(db)
}

/// Backs up the database before migrating it, when that changes it, then
/// migrates it.
async fn upgrade(
    data: &Path,
    context: &Context,
    keys: KeyPair,
    backup_folder: Option<PathBuf>,
    db: &Db,
    unsaid: &mut Option<ZoneNotUsed>,
) -> Result<(), OpenError> {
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
        *unsaid = use_server_zone(context, db).await.err();
        let backups = Backups::new(context.clone(), db.clone(), data, backup_folder, Some(keys), lenient);
        let to: PathBuf = backups.back_up(Kind::BeforeUpgrade).await.map_err(OpenError::Backup)?;
        tracing::info!(backup = %to.display(), "Backed up the database before upgrading it");
    }
    db.migrate().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use context::{ManualClock, SeededRandom};

    use super::*;

    #[tokio::test]
    async fn a_new_database_is_made_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let context = Context::new(Arc::new(ManualClock::at_unix_secs(0)), Arc::new(SeededRandom::new(1)));
        let db = open(dir.path(), &context, KeyPair::new([1; 32], [2; 32]), None).await.unwrap();
        db.close().await;
        assert!(dir.path().join(FILE_NAME).exists());
        assert!(!dir.path().join("backups").exists());
    }

    #[tokio::test]
    async fn a_backup_made_without_the_server_rotates_by_its_time_zone() {
        let dir = tempfile::tempdir().unwrap();
        let context = Context::new(Arc::new(ManualClock::at_unix_secs(0)), Arc::new(SeededRandom::new(1)));
        let db = Db::open(&dir.path().join(FILE_NAME)).await.unwrap();
        // A first start stopped before its schema, then none set: the
        // host's, and nothing to say.
        assert_eq!(use_server_zone(&context, &db).await, Ok(()));
        db.migrate().await.unwrap();
        assert_eq!(use_server_zone(&context, &db).await, Ok(()));
        assert_eq!(context.zone().name(), context::Zone::host().name());
        // One that isn't the host's, whatever the host's is.
        let set = if context::Zone::host().name() == "Pacific/Chatham" { "Asia/Tokyo" } else { "Pacific/Chatham" };
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE server_time_zone SET name = ?1 WHERE id = 1").bind(set).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(use_server_zone(&context, &db).await, Ok(()));
        assert_eq!(context.zone().name(), set);
        // A name the time zone database doesn't know: the host's, and why.
        let mut tx = db.write().await.unwrap();
        sqlx::query("UPDATE server_time_zone SET name = 'Mars/Olympus_Mons' WHERE id = 1")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(use_server_zone(&context, &db).await, Err(ZoneNotUsed::Unknown("Mars/Olympus_Mons".to_owned())));
        assert_eq!(context.zone().name(), context::Zone::host().name());
        db.close().await;
    }
}
