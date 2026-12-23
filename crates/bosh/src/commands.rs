//! `bosh backup` and `bosh restore` ([ops.md](../../../specs/ops.md#the-command-line)).
//!
//! - `bosh backup [--to <folder>]` makes a backup whether the server runs or
//!   not: SQLite lets it read one snapshot of the database beside the
//!   server, and the uploads it adds are never changed in place.
//! - `bosh restore <file>` needs the server stopped (it takes the data
//!   folder's lock): it checks the backup, asks for its passphrase when it
//!   holds keys, backs up the present database, and puts the backup in
//!   place for the next start.
//! - `bosh reset-password <name>` and `bosh reset-two-step <name>` need the
//!   server stopped too: they're the way back in when the web client has
//!   none (accounts.md#getting-back-in), and a running server keeps its
//!   sign-ins in memory as well as in the database.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use backups::restore::{self, KeysChoice};
use backups::{Backups, Kind, Opens, Passphrase};
use context::Context;
use db::Db;

use crate::config::{Config, Flags};
use crate::data::{DataError, DataFolder};
use crate::{RunError, database, environment};

fn runtime() -> Result<tokio::runtime::Runtime, RunError> {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(RunError::Runtime)
}

/// `bosh backup`.
pub fn backup(flags: &Flags, to: Option<&Path>) -> Result<(), RunError> {
    let config = Config::resolve(flags)?;
    let folder = if to.is_none() { environment::backup_folder(&|name| std::env::var_os(name))? } else { None };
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
            eprintln!("bosh: {why}, and backups rotate by its days");
        }
        let catalog = catalog::Catalog::new(context.clone(), db.clone());
        let backups = Backups::new(context.clone(), db.clone(), &data, folder, keys, database::uploads(catalog));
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
    let backup_folder = if back_up_first { environment::backup_folder(&|name| std::env::var_os(name))? } else { None };
    let folder = lock_stopped(&config, "or restore from Settings → Backups")?;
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
                eprintln!("bosh: {why}, and backups rotate by its days");
            }
            let catalog = catalog::Catalog::new(context.clone(), db.clone());
            let backups =
                Backups::new(context.clone(), db.clone(), &data, backup_folder, existing, database::uploads(catalog));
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

/// `bosh reset-password`.
pub fn reset_password(flags: &Flags, name: &str, password_file: Option<&Path>) -> Result<(), RunError> {
    with_accounts(flags, "reset a password", |accounts| async move {
        let password = new_password(password_file)?;
        let reset = accounts.reset_password(name, &password).await.map_err(|err| refused(name, err))?;
        println!("Set a new password for {}, and signed it out everywhere.", reset.name);
        if reset.two_step_on {
            println!(
                "Its two-step sign-in is still on: if its app and recovery codes are lost too, run `bosh \
                 reset-two-step {}`.",
                reset.name
            );
        }
        say_password_sign_in(&reset, "this password");
        Ok(())
    })
}

/// `bosh reset-two-step`.
pub fn reset_two_step(flags: &Flags, name: &str) -> Result<(), RunError> {
    with_accounts(flags, "reset two-step sign-in", |accounts| async move {
        let reset = accounts.reset_two_step(name).await.map_err(|err| refused(name, err))?;
        let passkeys = match reset.passkeys_removed {
            0 => String::new(),
            1 => ", removed its passkey".to_owned(),
            n => format!(", removed its {n} passkeys"),
        };
        println!("Turned off two-step sign-in for {}{passkeys}, and signed it out everywhere.", reset.name);
        if reset.owner {
            say_password_sign_in(&reset, "its password");
        } else if !reset.password_sign_in {
            println!("Password sign-in is off, so its password doesn't sign in.");
        }
        Ok(())
    })
}

/// Says what `the_password` does while password sign-in is off.
fn say_password_sign_in(reset: &accounts::reset::Reset, the_password: &str) {
    if reset.password_sign_in {
        return;
    }
    if reset.owner {
        println!("Password sign-in is off, so {the_password} signs in only at home.");
    } else {
        println!("Password sign-in is off, so {the_password} doesn't sign in until it's on again.");
    }
}

/// Runs `work` on the data folder's accounts, with the server stopped (the
/// data folder's lock held) and the database up to date.
fn with_accounts<F, Fut>(flags: &Flags, doing: &str, work: F) -> Result<(), RunError>
where
    F: FnOnce(accounts::Accounts) -> Fut,
    Fut: std::future::Future<Output = Result<(), RunError>>,
{
    let config = Config::resolve(flags)?;
    let folder = lock_stopped(&config, &format!("then {doing}"))?;
    // A restore waiting for the next start would put its database over
    // this change: it's put in place first, as a start would.
    restore::finish_pending(folder.path()).map_err(RunError::Restore)?;
    let path = folder.path().join(database::FILE_NAME);
    if !path.exists() {
        return Err(RunError::Command(format!("there's no database in {}", folder.path().display())));
    }
    runtime()?.block_on(async {
        let db = Db::open(&path).await.map_err(database::OpenError::Db)?;
        let schema = db.schema().await;
        let done = match schema {
            Ok(db::Schema::Current) => work(accounts::Accounts::new(Context::system(), db.clone())).await,
            Ok(db::Schema::New) => Err(RunError::Command("the server isn't set up yet: there's no account".into())),
            Ok(db::Schema::Older) => Err(RunError::Command(
                "the database is from an older version: start Bosh once to bring it up to date, stop it, and run \
                 this again"
                    .into(),
            )),
            Err(err) => Err(database::OpenError::Db(err).into()),
        };
        db.close().await;
        done
    })
}

/// The data folder's lock, for a command that needs the server stopped;
/// while it runs, the refusal says to stop it first, and `then`.
fn lock_stopped(config: &Config, then: &str) -> Result<DataFolder, RunError> {
    match DataFolder::lock(&config.data_dir) {
        Ok(folder) => Ok(folder),
        Err(DataError::Locked { pid, .. }) => Err(RunError::Command(format!(
            "Bosh is running{} on this data folder: stop it first, {then}",
            pid.map(|pid| format!(" (process {pid})")).unwrap_or_default()
        ))),
        Err(err) => Err(err.into()),
    }
}

/// A secret read from the file given, its line end left off.
fn secret_from(path: &Path, what: &str) -> Result<String, RunError> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| RunError::Command(format!("can't read the {what} from {}: {err}", path.display())))?;
    Ok(text.trim_end_matches(['\r', '\n']).to_owned())
}

/// What an account change refused says at the terminal.
fn refused(name: &str, err: accounts::AccountsError) -> RunError {
    use accounts::AccountsError;
    RunError::Command(match err {
        AccountsError::NotFound => format!("no account signs in as {:?}", name.trim()),
        AccountsError::Invalid { why, .. } => why.to_string(),
        AccountsError::Conflict(accounts::Clash::TwoStepOff) => {
            format!("{} has no two-step sign-in or passkeys to turn off", name.trim())
        }
        AccountsError::Conflict(accounts::Clash::OnlyWayInWhileOff) => format!(
            "removing its passkeys would leave {} signing in only with a password while password sign-in is off: \
             link it to the provider, or turn password sign-in on, first",
            name.trim()
        ),
        err => err.to_string(),
    })
}

/// The new password, from the file given or asked for twice at the
/// terminal.
fn new_password(from: Option<&Path>) -> Result<String, RunError> {
    if let Some(path) = from {
        return secret_from(path, "password");
    }
    if !std::io::stdin().is_terminal() {
        return Err(RunError::Command("give the new password with --password-file, or run this at a terminal".into()));
    }
    let ask = |prompt: &str| {
        rpassword::prompt_password(prompt).map_err(|err| RunError::Command(format!("can't read the password: {err}")))
    };
    let password = ask("New password: ")?;
    if ask("The same again: ")? != password {
        return Err(RunError::Command("the two passwords differ: nothing was changed".into()));
    }
    Ok(password)
}

/// The passphrase, from the file given or asked for at the terminal.
fn passphrase(from: Option<&Path>) -> Result<Passphrase, RunError> {
    if let Some(path) = from {
        return secret_from(path, "passphrase").map(Passphrase::new);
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
