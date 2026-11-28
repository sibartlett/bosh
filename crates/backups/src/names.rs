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
    let (year, month, day) = civil_from_days(days);
    let minutes = secs % 86_400 / 60;
    let suffix = match kind {
        Kind::Daily | Kind::Manual => "",
        Kind::BeforeUpgrade => "-before-upgrade",
        Kind::BeforeRestore => "-before-restore",
        Kind::BeforeMovingIn => "-before-moving-in",
        Kind::BeforeCatchingUp => "-before-catching-up",
    };
    format!("bosh-{year:04}-{month:02}-{day:02}-{:02}{:02}{suffix}{EXTENSION}", minutes / 60, minutes % 60)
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
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3_600 + minute * 60) * 1_000)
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

/// The days from 1970-01-01 to a date, the inverse of [`civil_from_days`].
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
