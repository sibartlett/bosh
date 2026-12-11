//! Days since 1970 and calendar dates, and times written as text, in UTC,
//! on `jiff`'s calendar (the years -9999 to 9999). A date that isn't one
//! (the 31st of February, the 25th hour) is refused, never rolled over.

use std::time::SystemTime;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

const EPOCH: Date = jiff::civil::date(1970, 1, 1);
const DAY_SECS: i64 = 86_400;

/// The date `days` after 1970-01-01; past the years `jiff` takes, its
/// first or last day.
pub fn date_of(days: i64) -> Date {
    EPOCH.checked_add(SignedDuration::from_secs(days.saturating_mul(DAY_SECS))).unwrap_or(if days < 0 {
        Date::MIN
    } else {
        Date::MAX
    })
}

/// The days from 1970-01-01 to `date`.
pub fn days_of(date: Date) -> i64 {
    date.duration_since(EPOCH).as_secs().div_euclid(DAY_SECS)
}

/// The days from 1970-01-01 to a date, `None` when there's no such date
/// (a `month` past 12, the 31st of February).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    Some(days_of(civil_date(year, month, day)?))
}

/// The days from 1970-01-01 to a `YYYY-MM-DD` date, `None` when it isn't
/// one (written otherwise, or the 31st of February).
pub fn day_number(date: &str) -> Option<i64> {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let number =
        |range: std::ops::Range<usize>| date.get(range).filter(|p| p.bytes().all(|b| b.is_ascii_digit()))?.parse().ok();
    days_from_civil(number(0..4)?, number(5..7)?, number(8..10)?)
}

/// The date `days` after 1970-01-01, as `YYYY-MM-DD`.
pub fn date(days: i64) -> String {
    let date = date_of(days);
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// A time of day on a date in UTC, as milliseconds since 1970; `None` when
/// the date isn't one or the time is past its day's (hour 24, minute 60;
/// `jiff` has no leap seconds).
///
/// Counted from the date's days, so every hour of `jiff`'s years is one
/// (its timestamps stop short of 9999-12-31's last hours).
pub fn utc_ms(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> Option<i64> {
    if !((0..24).contains(&hour) && (0..60).contains(&minute) && (0..60).contains(&second)) {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    Some((days * DAY_SECS + hour * 3600 + minute * 60 + second) * 1000)
}

fn civil_date(year: i64, month: i64, day: i64) -> Option<Date> {
    Date::new(i16::try_from(year).ok()?, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()
}

/// `ms` milliseconds since 1970 as RFC 3339 in UTC, to the second:
/// `2026-11-22T19:04:11Z`.
pub fn rfc3339(ms: i64) -> String {
    stamp(ms, false)
}

/// `ms` milliseconds since 1970 as RFC 3339 in UTC with seven digits of
/// fractions, as .NET writes times: `2026-11-22T19:04:11.1230000Z`.
pub fn rfc3339_ticks(ms: i64) -> String {
    stamp(ms, true)
}

/// `ms` as RFC 3339, with its `ticks` of fractions or none; past the
/// years `jiff` takes, its first or last millisecond.
fn stamp(ms: i64, ticks: bool) -> String {
    const DAY_MS: i64 = DAY_SECS * 1000;
    let ms = ms.clamp(days_of(Date::MIN) * DAY_MS, (days_of(Date::MAX) + 1) * DAY_MS - 1);
    let date = date_of(ms.div_euclid(DAY_MS));
    let secs = ms.rem_euclid(DAY_MS) / 1000;
    let fraction = if ticks { format!(".{:07}", ms.rem_euclid(1000) * 10_000) } else { String::new() };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}Z",
        date.year(),
        date.month(),
        date.day(),
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// The latest year a name's year may be at `now`: next year in UTC, as
/// films are named a year ahead.
pub fn max_year(now: SystemTime) -> i32 {
    let year = Timestamp::try_from(now).map_or(Date::MAX.year(), |at| TimeZone::UTC.to_datetime(at).year());
    i32::from(year) + 1
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    #[test]
    fn days_and_dates_go_both_ways() {
        for days in [-719_468, -1, 0, 1, 11_016, 20_513, 2_932_896] {
            let d = date_of(days);
            assert_eq!(days_from_civil(d.year().into(), d.month().into(), d.day().into()), Some(days), "{days}");
        }
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(-1), "1969-12-31");
        assert_eq!(date(11_016), "2000-02-29");
        assert_eq!(date(i64::MAX), "9999-12-31");
    }

    #[test]
    fn dates_that_arent_are_refused() {
        assert_eq!(days_from_civil(2026, 2, 31), None);
        assert_eq!(days_from_civil(2026, 2, 29), None);
        assert_eq!(days_from_civil(2028, 2, 29), Some(21_243));
        assert_eq!(days_from_civil(2026, 13, 1), None);
        assert_eq!(days_from_civil(2026, 0, 1), None);
        assert_eq!(days_from_civil(2026, 4, 31), None);
        assert_eq!(days_from_civil(40_000, 1, 1), None);
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2024-02-29"), Some(19_782));
        for bad in ["2023-02-29", "2024-13-01", "2024-1-01", "+024-01-01", "2024/01/01", ""] {
            assert_eq!(day_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn times_past_their_day_are_refused() {
        assert_eq!(utc_ms(1970, 1, 2, 0, 0, 0), Some(86_400_000));
        assert_eq!(utc_ms(2026, 11, 26, 12, 30, 0), Some(1_795_696_200_000));
        assert_eq!(utc_ms(2026, 11, 26, 24, 0, 0), None);
        assert_eq!(utc_ms(2026, 11, 26, 23, 60, 0), None);
        assert_eq!(utc_ms(2026, 11, 26, 23, 59, 60), None);
        assert_eq!(utc_ms(2026, 11, 26, -1, 0, 0), None);
        assert_eq!(utc_ms(2026, 2, 30, 0, 0, 0), None);
        // Every hour of the calendar's first and last days.
        assert_eq!(utc_ms(9999, 12, 31, 23, 59, 59).map(rfc3339).as_deref(), Some("9999-12-31T23:59:59Z"));
        assert_eq!(utc_ms(-9999, 1, 1, 0, 0, 0).map(rfc3339).as_deref(), Some("-9999-01-01T00:00:00Z"));
    }

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_795_000_000_999), "2026-11-18T11:06:40Z");
        assert_eq!(rfc3339(951_782_400_000), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(-1000), "1969-12-31T23:59:59Z");
        assert_eq!(rfc3339_ticks(1_795_000_000_123), "2026-11-18T11:06:40.1230000Z");
        assert_eq!(rfc3339_ticks(-1), "1969-12-31T23:59:59.9990000Z");
        assert_eq!(rfc3339(i64::MAX), "9999-12-31T23:59:59Z");
        assert_eq!(rfc3339(i64::MIN), "-9999-01-01T00:00:00Z");
        assert_eq!(rfc3339_ticks(i64::MAX), "9999-12-31T23:59:59.9990000Z");
        assert_eq!(rfc3339_ticks(i64::MIN), "-9999-01-01T00:00:00.0000000Z");
    }

    #[test]
    fn names_may_run_a_year_ahead() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(max_year(UNIX_EPOCH), 1971);
        assert_eq!(max_year(at(1_795_000_000)), 2027);
        // The first hours of 2028 (a year of average length ran on past
        // them): next year is 2029.
        assert_eq!(max_year(at(1_830_297_600 + 3_600)), 2029);
        assert_eq!(max_year(at(1_830_297_600 - 1)), 2028);
        // The first hours of 1971.
        assert_eq!(max_year(at(31_536_000 + 3_600)), 1972);
    }
}
