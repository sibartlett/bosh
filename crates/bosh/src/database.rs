//! Opening the database at start ([ops.md](../../../specs/ops.md#starting-and-stopping)):
//! a copy first when migrations would change it, the before-upgrade backup
//! ([ops.md](../../../specs/ops.md#backups)), then the migrations.
//!
//! The backup is the database alone for now: the pictures and subtitles
//! people upload, and the keys' bundle, join it with backups in phase 1b.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use context::Clock;
use db::{Db, DbError, Schema};

/// The database's file in the data folder.
pub const FILE_NAME: &str = "bosh.db";

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("can't make the backups folder {0}: {1}")]
    Backups(PathBuf, #[source] std::io::Error),
    #[error("the backup before upgrading couldn't be made, so the database wasn't changed: {0}")]
    Backup(#[source] DbError),
    #[error("the backup before upgrading couldn't be kept at {0}, so the database wasn't changed: {1}")]
    Keep(PathBuf, #[source] std::io::Error),
}

/// Open the data folder's database and bring its schema up to date.
pub async fn open(data: &Path, clock: &dyn Clock) -> Result<Db, OpenError> {
    let db = Db::open(&data.join(FILE_NAME)).await?;
    if db.schema().await? == Schema::Older {
        let backups = data.join("backups");
        crate::data::create_private_dir(&backups).map_err(|err| OpenError::Backups(backups.clone(), err))?;
        let to = back_up(&db, &backups, &backup_name(clock.now())).await?;
        tracing::info!(backup = %to.display(), "Backed up the database before upgrading it");
        // Kept until the next upgrade's.
        for earlier in earlier_before_upgrade(&backups, &to) {
            if let Err(err) = std::fs::remove_file(&earlier) {
                tracing::warn!("can't remove the earlier before-upgrade backup {}: {err}", earlier.display());
            }
        }
    }
    db.migrate().await?;
    Ok(db)
}

/// Copy the database into `dir` as `name`, or `name` with `-2`, `-3`… before
/// its extension when that's taken (a restart within the minute, after a
/// migration failed). Copied to a `.partial` file first and renamed once
/// checked, so a backup under its name is always whole.
async fn back_up(db: &Db, dir: &Path, name: &str) -> Result<PathBuf, OpenError> {
    let partial = dir.join(format!("{name}.partial"));
    // Left by a server stopped while it copied.
    let _ = std::fs::remove_file(&partial);
    db.copy_to(&partial).await.map_err(OpenError::Backup)?;
    let keep = |err| OpenError::Keep(partial.clone(), err);
    crate::data::make_private(&partial).map_err(keep)?;
    let stem = name.strip_suffix(".backup").unwrap_or(name);
    let to = (1..)
        .map(|n| if n == 1 { dir.join(name) } else { dir.join(format!("{stem}-{n}.backup")) })
        .find(|path| !path.exists())
        .unwrap_or_else(|| dir.join(name));
    std::fs::rename(&partial, &to).map_err(keep)?;
    Ok(to)
}

/// `bosh-YYYY-MM-DD-HHMM-before-upgrade.backup`, in UTC.
fn backup_name(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (year, month, day) = civil_from_days(days);
    let minutes = secs % 86_400 / 60;
    format!("bosh-{year:04}-{month:02}-{day:02}-{:02}{:02}-before-upgrade.backup", minutes / 60, minutes % 60)
}

/// The date `days` after 1970-01-01, by Howard Hinnant's algorithm
/// (proleptic Gregorian calendar).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, u32::try_from(month).unwrap_or(1), u32::try_from(day).unwrap_or(1))
}

/// The before-upgrade backups in `dir` other than `latest`.
fn earlier_before_upgrade(dir: &Path, latest: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path != latest)
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            name.starts_with("bosh-") && name.contains("-before-upgrade") && name.ends_with(".backup")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use context::ManualClock;

    use super::*;

    #[test]
    fn backup_names() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(backup_name(at(0)), "bosh-1970-01-01-0000-before-upgrade.backup");
        // 2026-11-23 22:19:21 UTC.
        assert_eq!(backup_name(at(1_795_472_361)), "bosh-2026-11-23-2219-before-upgrade.backup");
        // A leap day, and the last minute of a century's leap year.
        assert_eq!(backup_name(at(951_782_400)), "bosh-2000-02-29-0000-before-upgrade.backup");
        assert_eq!(backup_name(at(978_307_199)), "bosh-2000-12-31-2359-before-upgrade.backup");
    }

    #[test]
    fn only_earlier_before_upgrade_backups_are_found() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "bosh-2026-01-01-0000-before-upgrade.backup",
            "bosh-2026-02-01-0000-before-upgrade.backup",
            "bosh-2026-02-01-0000-before-upgrade-2.backup",
            "bosh-2026-02-01-0000-before-upgrade.backup.partial",
            "bosh-2026-02-01-0300.backup",
            "notes.txt",
        ] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let latest = dir.path().join("bosh-2026-02-01-0000-before-upgrade-2.backup");
        let mut found = earlier_before_upgrade(dir.path(), &latest);
        found.sort();
        let names = ["bosh-2026-01-01-0000-before-upgrade.backup", "bosh-2026-02-01-0000-before-upgrade.backup"];
        assert_eq!(found, names.map(|n| dir.path().join(n)));
    }

    #[tokio::test]
    async fn a_backup_never_replaces_one_made_the_same_minute() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join(FILE_NAME)).await.unwrap();
        let backups = dir.path().join("backups");
        crate::data::create_private_dir(&backups).unwrap();
        let name = "bosh-2026-02-01-0000-before-upgrade.backup";
        std::fs::write(backups.join(format!("{name}.partial")), "cut short").unwrap();
        let first = back_up(&db, &backups, name).await.unwrap();
        let second = back_up(&db, &backups, name).await.unwrap();
        db.close().await;
        assert_eq!(first, backups.join(name));
        assert_eq!(second, backups.join("bosh-2026-02-01-0000-before-upgrade-2.backup"));
        assert!(!backups.join(format!("{name}.partial")).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&backups), 0o700);
            assert_eq!(mode(&first), 0o600);
        }
    }

    #[tokio::test]
    async fn a_new_database_is_made_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(dir.path(), &ManualClock::at_unix_secs(0)).await.unwrap();
        db.close().await;
        assert!(dir.path().join(FILE_NAME).exists());
        assert!(!dir.path().join("backups").exists());
    }
}
