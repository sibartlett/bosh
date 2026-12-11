//! `bosh backup` and `bosh restore` ([ops.md](../../../specs/ops.md#the-command-line)).
//!
//! - `bosh backup [--to <folder>]` makes a backup whether the server runs or
//!   not: SQLite lets it read one snapshot of the database beside the
//!   server, and the uploads it adds are never changed in place.
//! - `bosh restore <file>` needs the server stopped (it takes the data
//!   folder's lock): it checks the backup, asks for its passphrase when it
//!   holds keys, backs up the present database, and puts the backup in
//!   place for the next start.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use backups::restore::{self, KeysChoice};
use backups::{Backups, Kind, Opens, Passphrase};
use context::Context;
use db::Db;

use crate::config::{Config, Flags};
use crate::data::{DataError, DataFolder};
use crate::{RunError, database};

fn runtime() -> Result<tokio::runtime::Runtime, RunError> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(RunError::Runtime)
}

/// `bosh backup`.
pub fn backup(flags: &Flags, to: Option<&Path>) -> Result<(), RunError> {
    let config = Config::resolve(flags)?;
    let data = config.data_dir.clone();
    if !data.join(database::FILE_NAME).exists() {
        return Err(RunError::Command(format!("there's no database in {} to back up", data.display())));
    }
    // Held when the server isn't running, so it can't start meanwhile; when
    // it is, the backup reads beside it.
    let _folder = match DataFolder::lock(&data) {
        Ok(folder) => Some(folder),
        Err(DataError::Locked { .. }) => None,
        Err(err) => return Err(err.into()),
    };
    let to = match to {
        Some(to) => Some(
            std::fs::canonicalize(to)
                .map_err(|err| RunError::Command(format!("the folder {} isn't there: {err}", to.display())))?,
        ),
        None => None,
    };
    let keys = DataFolder::existing_keys(&data)?.map(|keys| keys.pair());
    let context = Context::system();
    runtime()?.block_on(async {
        let db = Db::open(&data.join(database::FILE_NAME)).await.map_err(database::OpenError::Db)?;
        // A database from a newer version isn't this one's to copy.
        if let Err(err) = db.schema().await {
            db.close().await;
            return Err(database::OpenError::Db(err).into());
        }
        if let Err(why) = database::use_server_zone(&context, &db).await {
            eprintln!("bosh: backups rotate by the host's days, as {why}");
        }
        let catalog = catalog::Catalog::new(context.clone(), db.clone());
        let backups = Backups::new(context.clone(), db.clone(), &data, keys, database::uploads(catalog));
        let made = match &to {
            Some(to) => backups.back_up_to(Kind::Manual, to).await,
            None => backups.back_up(Kind::Manual).await,
        };
        db.close().await;
        let made = made?;
        let holds = if backups::file::check(&made, false).await.is_ok_and(|c| c.bundle.is_some()) {
            "with the server's keys"
        } else {
            "without the server's keys (set a backup passphrase in Settings → Backups for them)"
        };
        println!("Backed up and checked: {} ({holds})", made.display());
        Ok(())
    })
}

/// `bosh restore`.
pub fn restore(
    flags: &Flags,
    file: &Path,
    without_keys: bool,
    passphrase_file: Option<&Path>,
    back_up_first: bool,
) -> Result<(), RunError> {
    let config = Config::resolve(flags)?;
    let folder = match DataFolder::lock(&config.data_dir) {
        Ok(folder) => folder,
        Err(DataError::Locked { pid, .. }) => {
            return Err(RunError::Command(format!(
                "Bosh is running{} on this data folder: stop it first, or restore from Settings → Backups",
                pid.map(|pid| format!(" (process {pid})")).unwrap_or_default()
            )));
        }
        Err(err) => return Err(err.into()),
    };
    let data = folder.path().to_owned();
    let file: PathBuf = file.to_owned();
    let context = Context::system();
    runtime()?.block_on(async {
        let checked = backups::file::check(&file, true).await.map_err(restore::RestoreError::from)?;
        let made = checked.info.made;
        let passphrase =
            if checked.bundle.is_some() && !without_keys { Some(passphrase(passphrase_file)?) } else { None };
        let keys = restore::check_passphrase(&checked, passphrase, without_keys).await?;
        let unlocked = matches!(keys, KeysChoice::Unlock(_));
        let current = data.join(database::FILE_NAME);
        if back_up_first && current.exists() {
            let db = Db::open(&current).await.map_err(database::OpenError::Db)?;
            let existing = DataFolder::existing_keys(&data)?.map(|keys| keys.pair());
            if let Err(why) = database::use_server_zone(&context, &db).await {
                eprintln!("bosh: backups rotate by the host's days, as {why}");
            }
            let catalog = catalog::Catalog::new(context.clone(), db.clone());
            let backups = Backups::new(context.clone(), db.clone(), &data, existing, database::uploads(catalog));
            let prepared = backups.prepare_restore(&file, &checked, keys, true).await;
            db.close().await;
            if let Some(before) = prepared? {
                println!("Backed up the present state first: {}", before.display());
            }
        } else {
            restore::stage(&data, &file, keys).await?;
        }
        restore::finish_pending(&data).map_err(RunError::Restore)?;
        let keys_said = match (unlocked, checked.bundle.is_some()) {
            (true, _) => "with its keys",
            (false, true) => "without its keys: this server keeps its own, or makes new ones at start",
            (false, false) => "it held no keys: this server keeps its own, or makes new ones at start",
        };
        let migrated = if checked.opens == Opens::Older { "; it's migrated at the next start" } else { "" };
        println!(
            "Restored the backup made at {} ({keys_said}){migrated}. Start Bosh; everyone signs in again.",
            when(made)
        );
        Ok(())
    })
}

/// The passphrase, from the file given or asked for at the terminal.
fn passphrase(from: Option<&Path>) -> Result<Passphrase, RunError> {
    if let Some(path) = from {
        let text = std::fs::read_to_string(path)
            .map_err(|err| RunError::Command(format!("can't read the passphrase from {}: {err}", path.display())))?;
        return Ok(Passphrase::new(text.trim_end_matches(['\r', '\n']).to_owned()));
    }
    if !std::io::stdin().is_terminal() {
        return Err(RunError::Command(
            "this backup holds the server's keys: give its passphrase with --passphrase-file, or restore with \
             --without-keys"
                .into(),
        ));
    }
    rpassword::prompt_password("This backup holds the server's keys. Its passphrase: ")
        .map(Passphrase::new)
        .map_err(|err| RunError::Command(format!("can't read the passphrase: {err}")))
}

/// `ms` since 1970 as `2026-11-23 03:00 UTC`.
fn when(ms: i64) -> String {
    let name = backups::names::name(
        std::time::UNIX_EPOCH + std::time::Duration::from_millis(u64::try_from(ms).unwrap_or(0)),
        Kind::Daily,
    );
    // bosh-YYYY-MM-DD-HHMM.backup
    let stamp = name.trim_start_matches("bosh-").trim_end_matches(backups::names::EXTENSION);
    match (stamp.get(..10), stamp.get(11..13), stamp.get(13..15)) {
        (Some(date), Some(h), Some(m)) => format!("{date} {h}:{m} UTC"),
        _ => stamp.to_owned(),
    }
}
