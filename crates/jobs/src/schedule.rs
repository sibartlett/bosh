//! The scheduler's runs: jobs queued at their times
//! ([overview.md](../../../specs/overview.md#work-and-the-scheduler)). A run
//! missed while the server was off, or never made, runs once, a minute after
//! start, so start stays quick.

use std::collections::HashMap;
use std::time::Duration;

use crate::Class;

/// After start, when a missed run goes.
pub const MISSED_RUN_DELAY: Duration = Duration::from_secs(60);

/// A job queued at an interval: the daily backup, a guide's refresh.
#[derive(Debug, Clone)]
pub struct Schedule {
    /// Its name, unique among schedules, kept with its last run.
    pub name: String,
    pub every: Duration,
    pub kind: &'static str,
    pub subject: String,
    pub class: Class,
    /// A frequent check for work (every few minutes, every hour), rather
    /// than something worth saying when it next runs (the daily backup):
    /// Activity → Tasks' Coming up leaves it out, and a run of it that
    /// finds nothing to do isn't kept as a run ([`crate::runs`]).
    pub check: bool,
}

/// When each schedule next runs, in milliseconds since 1970.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    next: HashMap<String, i64>,
}

pub(crate) fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

impl Plan {
    /// The plan at start, from each schedule's last run.
    pub fn at_start(schedules: &[Schedule], last_runs: &HashMap<String, i64>, start: i64) -> Self {
        let missed = start.saturating_add(ms(MISSED_RUN_DELAY));
        let next = schedules
            .iter()
            .map(|s| {
                let due = last_runs.get(&s.name).map(|last| last.saturating_add(ms(s.every)));
                // A run due before now (or never made) goes a minute after
                // start; a clock put back doesn't push one further than that.
                let at = match due {
                    Some(due) if due > start => due.min(start.saturating_add(ms(s.every))),
                    _ => missed,
                };
                (s.name.clone(), at)
            })
            .collect();
        Self { next }
    }

    /// The schedules due at `now`.
    pub fn due<'a>(&self, schedules: &'a [Schedule], now: i64) -> Vec<&'a Schedule> {
        schedules.iter().filter(|s| self.next.get(&s.name).is_some_and(|&at| at <= now)).collect()
    }

    /// A schedule ran at `now`.
    pub fn ran(&mut self, schedule: &Schedule, now: i64) {
        self.next.insert(schedule.name.clone(), now.saturating_add(ms(schedule.every)));
    }

    /// When the next run is due.
    pub fn next(&self) -> Option<i64> {
        self.next.values().copied().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;
    const DAY: Duration = Duration::from_secs(86_400);

    fn backup() -> Schedule {
        Schedule {
            name: "backup".into(),
            every: DAY,
            kind: "backup",
            subject: String::new(),
            class: Class::Upkeep,
            check: false,
        }
    }

    #[test]
    fn a_missed_or_first_run_goes_a_minute_after_start() {
        let schedules = [backup()];
        let start = 1_000 * HOUR;
        let never = Plan::at_start(&schedules, &HashMap::new(), start);
        assert_eq!(never.next(), Some(start + 60_000));

        let missed = Plan::at_start(&schedules, &HashMap::from([("backup".into(), start - 30 * HOUR)]), start);
        assert_eq!(missed.next(), Some(start + 60_000), "missed once or many times, it runs once");
        assert!(missed.due(&schedules, start).is_empty());
        assert_eq!(missed.due(&schedules, start + 60_000).len(), 1);

        let recent = Plan::at_start(&schedules, &HashMap::from([("backup".into(), start - 2 * HOUR)]), start);
        assert_eq!(recent.next(), Some(start + 22 * HOUR), "not due yet: it keeps its time");
    }

    #[test]
    fn a_run_from_the_future_waits_no_longer_than_its_interval() {
        let schedules = [backup()];
        let start = 1_000 * HOUR;
        let plan = Plan::at_start(&schedules, &HashMap::from([("backup".into(), start + 500 * HOUR)]), start);
        assert_eq!(plan.next(), Some(start + 24 * HOUR));
    }

    #[test]
    fn after_a_run_the_next_is_an_interval_on() {
        let schedules = [backup()];
        let mut plan = Plan::at_start(&schedules, &HashMap::new(), 0);
        plan.ran(&schedules[0], 60_000);
        assert_eq!(plan.next(), Some(60_000 + 24 * HOUR));
    }
}
