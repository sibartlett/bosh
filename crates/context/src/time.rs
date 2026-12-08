//! Days since 1970 and calendar dates, and times written as text, in UTC.
//!
//! By Howard Hinnant's algorithms (proleptic Gregorian calendar), for any
//! day an `i64` holds: unlike `jiff`'s dates, which end at the year 9999,
//! and which refuse a day past its month's end where these roll it over.
//! Callers that care check the day themselves.

use std::time::{SystemTime, UNIX_EPOCH};

/// The year, month (1 to 12) and day (1 to 31) `days` after 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The days from 1970-01-01 to a date, the inverse of [`civil_from_days`]
/// for a `month` of 1 to 12. A day past the month's end runs on into the
/// next (the 31st of February is the 3rd of March, or the 2nd in a leap
/// year).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date `days` after 1970-01-01, as `YYYY-MM-DD`.
pub fn date(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// `ms` milliseconds since 1970 as RFC 3339 in UTC, to the second:
/// `2026-11-22T19:04:11Z`.
pub fn rfc3339(ms: i64) -> String {
    let (date, of_day) = date_and_seconds(ms);
    format!("{date}T{:02}:{:02}:{:02}Z", of_day / 3600, of_day % 3600 / 60, of_day % 60)
}

/// `ms` milliseconds since 1970 as RFC 3339 in UTC with seven digits of
/// fractions, as .NET writes times: `2026-11-22T19:04:11.1230000Z`.
pub fn rfc3339_ticks(ms: i64) -> String {
    let (date, of_day) = date_and_seconds(ms);
    let fraction = ms.rem_euclid(1000) * 10_000;
    format!("{date}T{:02}:{:02}:{:02}.{fraction:07}Z", of_day / 3600, of_day % 3600 / 60, of_day % 60)
}

/// The date of `ms` and the seconds into its day.
fn date_and_seconds(ms: i64) -> (String, i64) {
    let secs = ms.div_euclid(1000);
    (date(secs.div_euclid(86_400)), secs.rem_euclid(86_400))
}

/// The latest year a name's year may be at `now`: next year, as films are
/// named a year ahead. A year here is the average Gregorian year's
/// seconds, which can be a day or so off at the turn of a year.
pub fn max_year(now: SystemTime) -> i32 {
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let years = i32::try_from(secs / 31_556_952).unwrap_or(0);
    1970_i32.saturating_add(years).saturating_add(1)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn days_and_dates_go_both_ways() {
        for days in [-719_468, -1, 0, 1, 11_016, 20_513, 2_932_896] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{days}");
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(date(11_016), "2000-02-29");
        assert_eq!(days_from_civil(2026, 2, 31), days_from_civil(2026, 3, 3));
    }

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_795_000_000_999), "2026-11-18T11:06:40Z");
        assert_eq!(rfc3339(951_782_400_000), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(-1000), "1969-12-31T23:59:59Z");
        assert_eq!(rfc3339_ticks(1_795_000_000_123), "2026-11-18T11:06:40.1230000Z");
        assert_eq!(rfc3339_ticks(-1), "1969-12-31T23:59:59.9990000Z");
    }

    #[test]
    fn names_may_run_a_year_ahead() {
        assert_eq!(max_year(UNIX_EPOCH), 1971);
        assert_eq!(max_year(UNIX_EPOCH + Duration::from_secs(1_795_000_000)), 2027);
    }
}
