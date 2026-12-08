//! Backups' file names: `bosh-YYYY-MM-DD-HHMM.backup` in UTC, with what
//! made it before the extension when it wasn't the schedule or a person
//! (`-before-upgrade`, `-before-restore`), and `-2`, `-3`… when a name is
//! taken.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Kind;

pub const EXTENSION: &str = ".backup";
/// A backup being written: renamed to its name once checked.
pub const PARTIAL: &str = ".partial";

/// The name for a backup of `kind` made at `now`.
pub fn name(now: SystemTime, kind: Kind) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let date = context::time::date(days);
    let minutes = secs % 86_400 / 60;
    let suffix = match kind {
        Kind::Daily | Kind::Manual => "",
        Kind::BeforeUpgrade => "-before-upgrade",
        Kind::BeforeRestore => "-before-restore",
        Kind::BeforeMovingIn => "-before-moving-in",
        Kind::BeforeCatchingUp => "-before-catching-up",
    };
    format!("bosh-{date}-{:02}{:02}{suffix}{EXTENSION}", minutes / 60, minutes % 60)
}

/// `dir/name`, or `name` with `-2`, `-3`… before its extension when that's
/// taken.
pub fn unique(dir: &Path, name: &str) -> PathBuf {
    let stem = name.strip_suffix(EXTENSION).unwrap_or(name);
    (1..10_000)
        .map(|n| if n == 1 { dir.join(name) } else { dir.join(format!("{stem}-{n}{EXTENSION}")) })
        .find(|path| !path.exists())
        .unwrap_or_else(|| dir.join(name))
}

/// Whether `name` is a backup's name, and nothing that could be a path:
/// `bosh-`, then letters, digits and dashes, then `.backup`.
pub fn is_backup_name(name: &str) -> bool {
    let Some(middle) = name.strip_prefix("bosh-").and_then(|n| n.strip_suffix(EXTENSION)) else {
        return false;
    };
    name.len() <= 128 && !middle.is_empty() && middle.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Whether `name` is a before-upgrade backup's.
pub fn is_before_upgrade(name: &str) -> bool {
    is_backup_name(name) && name.contains("-before-upgrade")
}

/// When a backup named `bosh-YYYY-MM-DD-HHMM…` was made, in milliseconds
/// since 1970, for a copy that doesn't say.
pub fn made_from_name(name: &str) -> Option<i64> {
    let rest = name.strip_prefix("bosh-")?;
    let number = |range: std::ops::Range<usize>| rest.get(range)?.parse::<i64>().ok();
    let (year, month, day, hour, minute) =
        (number(0..4)?, number(5..7)?, number(8..10)?, number(11..13)?, number(13..15)?);
    let made = context::time::utc_ms(year, month, day, hour, minute, 0);
    if made.is_none() {
        tracing::warn!(name, "a backup's name has a date that isn't one; its time is left unknown");
    }
    made
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn names_are_utc_dates() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(name(at(0), Kind::Daily), "bosh-1970-01-01-0000.backup");
        // 2026-11-23 22:19:21 UTC.
        assert_eq!(name(at(1_795_472_361), Kind::Manual), "bosh-2026-11-23-2219.backup");
        assert_eq!(name(at(951_782_400), Kind::BeforeUpgrade), "bosh-2000-02-29-0000-before-upgrade.backup");
        assert_eq!(name(at(978_307_199), Kind::BeforeRestore), "bosh-2000-12-31-2359-before-restore.backup");
    }

    #[test]
    fn a_name_gives_back_its_time() {
        assert_eq!(made_from_name("bosh-2026-11-23-2219.backup"), Some(1_795_472_340_000));
        assert_eq!(made_from_name("bosh-2000-02-29-0000-before-upgrade-2.backup"), Some(951_782_400_000));
        assert_eq!(made_from_name("bosh-2000-13-29-0000.backup"), None);
        assert_eq!(made_from_name("bosh-2026-02-31-1200.backup"), None);
        assert_eq!(made_from_name("bosh-2026-11-23-2400.backup"), None);
        assert_eq!(made_from_name("bosh-2026-11-23-2360.backup"), None);
        assert_eq!(made_from_name("notes.backup"), None);
    }

    #[test]
    fn only_backups_names_are_names() {
        assert!(is_backup_name("bosh-2026-11-23-2219.backup"));
        assert!(is_backup_name("bosh-2026-11-23-2219-before-upgrade-2.backup"));
        for not in [
            "bosh-.backup",
            "bosh-../x.backup",
            "bosh-a/b.backup",
            "bosh-a\\b.backup",
            "bosh-2026.backup.partial",
            "other-2026.backup",
            "bosh-2026 1.backup",
        ] {
            assert!(!is_backup_name(not), "{not}");
        }
    }
}
