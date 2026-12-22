//! The server's time zone ([ops.md](../../../specs/ops.md#the-servers-time-zone)):
//! an IANA name, which the daily backup's time and birthdays' months are
//! read in. Set in setup or Settings → Server; until then, the host's.
//!
//! The time zone database is bundled, so a name is known whatever the host
//! has: Docker's image carries none, and Windows names its zones its own
//! way.

use std::sync::{Arc, PoisonError, RwLock};

pub use jiff::tz::TimeZone;

/// A time zone and the IANA name it was found by.
#[derive(Clone, Debug)]
pub struct Zone {
    name: String,
    tz: TimeZone,
}

impl Zone {
    /// UTC: the zone of a server that knows no other.
    pub fn utc() -> Self {
        Self { name: "UTC".to_owned(), tz: TimeZone::UTC }
    }

    /// The zone named `name`, an IANA name in any case (`Europe/London`),
    /// as its database spells it; none when it isn't one.
    pub fn named(name: &str) -> Option<Self> {
        // An IANA name: never a POSIX TZ string, a path or an empty name.
        if name.is_empty() || name.len() > 64 || name.contains(['.', ',', ':']) || name.starts_with('/') {
            return None;
        }
        let tz = TimeZone::get(name).ok()?;
        let name = tz.iana_name().unwrap_or(name).to_owned();
        Some(Self { name, tz })
    }

    /// The host's zone: `TZ` (as Docker is given it), else the system's,
    /// else UTC. A zone with no IANA name (a POSIX `TZ` string) is UTC.
    pub fn host() -> Self {
        let from_tz = std::env::var("TZ").ok().map(|tz| tz.trim_start_matches(':').to_owned());
        if let Some(zone) = from_tz.as_deref().filter(|tz| !tz.is_empty()).and_then(Self::named) {
            return zone;
        }
        TimeZone::try_system().ok().and_then(|tz| tz.iana_name().and_then(Self::named)).unwrap_or_else(Self::utc)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    /// The date, in this zone, `ms` milliseconds after 1970.
    pub fn date_at(&self, ms: i64) -> jiff::civil::Date {
        jiff::Timestamp::from_millisecond(ms).unwrap_or(jiff::Timestamp::MAX).to_zoned_datetime(self.tz.clone()).date()
    }

    /// The date and time, in this zone, `ms` milliseconds after 1970, as
    /// people of any language read it (`2026-12-22 14:05 GMT`).
    pub fn written(&self, ms: i64) -> String {
        jiff::Timestamp::from_millisecond(ms)
            .unwrap_or(jiff::Timestamp::MAX)
            .to_zoned_datetime(self.tz.clone())
            .strftime("%Y-%m-%d %H:%M %Z")
            .to_string()
    }

    /// The day, in this zone, `ms` milliseconds after 1970: days since
    /// 1970-01-01 here (a Thursday).
    pub fn day_at(&self, ms: i64) -> i64 {
        crate::time::days_of(self.date_at(ms))
    }

    /// When `date` reaches `minutes` after midnight here, as milliseconds
    /// after 1970. A time a clock change skips is taken as the clocks go
    /// forward (02:30 is 03:30); one it repeats, the first time.
    pub fn at(&self, date: jiff::civil::Date, minutes: u32) -> i64 {
        let (h, m) = (minutes / 60 % 24, minutes % 60);
        let time = jiff::civil::Time::new(i8::try_from(h).unwrap_or(0), i8::try_from(m).unwrap_or(0), 0, 0)
            .unwrap_or(jiff::civil::Time::midnight());
        match self.tz.to_ambiguous_timestamp(date.to_datetime(time)).compatible() {
            Ok(at) => at.as_millisecond(),
            // Past the years jiff takes: the last time it knows.
            Err(_) => jiff::Timestamp::MAX.as_millisecond(),
        }
    }
}

/// The zone the server runs in, shared by every part given the same
/// context: setting it applies at once.
#[derive(Clone, Debug)]
pub(crate) struct Shared(Arc<RwLock<Zone>>);

impl Default for Shared {
    fn default() -> Self {
        Self(Arc::new(RwLock::new(Zone::utc())))
    }
}

impl Shared {
    pub(crate) fn get(&self) -> Zone {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn set(&self, zone: Zone) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = zone;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_iana_names_spelled_as_the_database_does() {
        assert_eq!(Zone::named("Europe/London").unwrap().name(), "Europe/London");
        assert_eq!(Zone::named("UTC").unwrap().name(), "UTC");
        assert!(Zone::named("Europe/Nowhere").is_none());
        assert!(Zone::named("").is_none());
        assert!(Zone::named("EST5EDT,M3.2.0,M11.1.0").is_none(), "a POSIX TZ string isn't a name");
        assert!(Zone::named("/etc/localtime").is_none());
        assert!(Zone::named("../../etc/passwd").is_none());
    }

    #[test]
    fn dates_and_times_are_read_in_the_zone() {
        let london = Zone::named("Europe/London").unwrap();
        let tokyo = Zone::named("Asia/Tokyo").unwrap();
        // 2026-11-30T20:00:00Z: still November in London, December in Tokyo.
        let ms = 1_796_068_800_000;
        assert_eq!(london.date_at(ms), jiff::civil::date(2026, 11, 30));
        assert_eq!(tokyo.date_at(ms), jiff::civil::date(2026, 12, 1));
        assert_eq!(tokyo.day_at(ms), london.day_at(ms) + 1);
        assert_eq!(london.written(ms), "2026-11-30 20:00 GMT");
        assert_eq!(tokyo.written(ms), "2026-12-01 05:00 JST");
        assert_eq!(Zone::utc().day_at(0), 0);
        assert_eq!(Zone::utc().day_at(-1), -1, "the day before 1970");
        // 03:00 in London in summer is 02:00 UTC.
        let summer = jiff::civil::date(2026, 7, 1);
        assert_eq!(london.at(summer, 180), Zone::utc().at(summer, 120));
    }

    #[test]
    fn a_skipped_time_is_taken_as_the_clocks_go_forward() {
        let london = Zone::named("Europe/London").unwrap();
        // The clocks went forward at 01:00 on 2026-03-29: 01:30 is 02:30 BST,
        // 01:30 UTC.
        let day = jiff::civil::date(2026, 3, 29);
        assert_eq!(london.at(day, 90), Zone::utc().at(day, 90));
    }
}
