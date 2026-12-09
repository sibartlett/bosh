//! When a device is told about its downloads by web push
//! (notifications.md#downloads-by-web-push): the rules alone, from what
//! the queue says of one profile's downloads for one device and what that
//! device was last told. Times are milliseconds since 1970.
//!
//! - **Ready** (`download_ready`): downloads became ready since the
//!   device's last check-in and it wasn't told yet. Told once its queue
//!   settles (nothing more for it queued or converting), or once the
//!   oldest has waited [`GROUP_FOR`], so a season is one notification;
//!   never in the [`SETTLE`] after the newest, which an open app collects
//!   by itself.
//! - **Failed** (`download_ready` too): downloads that failed on the
//!   server (`conversion`, `copy_gone`) since the last check-in, grouped
//!   the same way; folded into a ready notification due at the same time.
//! - **Nudges**: a ready download still not collected [`NUDGE_AFTER`]
//!   after the device was told, or a collection with no chunk fetched for
//!   [`NUDGE_AFTER`] (stalled). At most one every [`NUDGE_EVERY`], and
//!   only about something newer than the last one, so a device left alone
//!   isn't told again and again.
//! - **A check-in stops them**: everything is counted from the device's
//!   last check-in, so once it checks in nothing before is told.

/// A ready notification waits at most this long for more of the same
/// device's downloads to be made: 15 minutes.
pub const GROUP_FOR: i64 = 15 * 60 * 1000;
/// And at least this long after the newest became ready, for an open app
/// to collect it first: 1 minute.
pub const SETTLE: i64 = 60 * 1000;
/// A ready download still waiting, or a collection with no chunk fetched,
/// this long is nudged: 15 minutes.
pub const NUDGE_AFTER: i64 = 15 * 60 * 1000;
/// At most one nudge a device in this long: 3 hours.
pub const NUDGE_EVERY: i64 = 3 * 60 * 60 * 1000;

/// What the queue says of one profile's downloads for one device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The device's last check-in.
    pub seen: i64,
    /// When each ready download, not yet collected, became ready.
    pub ready: Vec<i64>,
    /// How many are still to be made: queued or converting.
    pub converting: usize,
    /// When each download being collected last had a chunk fetched.
    pub collecting: Vec<i64>,
    /// When each download that failed on the server failed, and why
    /// (`conversion`, `copy_gone`).
    pub failed: Vec<(i64, String)>,
}

/// What a device was last told: the ledger kept with its subscription.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Told {
    /// Ready downloads up to this time were told.
    pub ready: i64,
    /// Failed downloads up to this time were told.
    pub failed: i64,
    /// When anything was last sent.
    pub sent: i64,
    /// When the last nudge was sent.
    pub nudged: i64,
}

/// What to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Say {
    /// `count` downloads are ready to collect.
    Ready { count: usize },
    /// `count` downloads failed; `why` when they all failed for one reason.
    Failed { count: usize, why: Option<String> },
    /// A collection stopped part-way.
    Stalled,
}

/// A notification due, and the ledger once it's sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub say: Say,
    /// A nudge (rate-limited), rather than the first word of something.
    pub nudge: bool,
    pub told: Told,
}

/// What, if anything, is due for a device at `now`.
pub fn due(facts: &Facts, told: Told, now: i64) -> Option<Due> {
    let unseen: Vec<i64> = facts.ready.iter().copied().filter(|&r| r > facts.seen).collect();
    let fresh: Vec<i64> = unseen.iter().copied().filter(|&r| r > told.ready).collect();
    let failed: Vec<&(i64, String)> =
        facts.failed.iter().filter(|(at, _)| *at > facts.seen && *at > told.failed).collect();
    let settled = |oldest: i64, newest: i64| {
        newest <= now.saturating_sub(SETTLE) && (facts.converting == 0 || oldest <= now.saturating_sub(GROUP_FOR))
    };
    let failed_through = failed.iter().map(|(at, _)| *at).max();
    if let (Some(&oldest), Some(&newest)) = (fresh.iter().min(), fresh.iter().max())
        && settled(oldest, newest)
    {
        // Failures due now go with it: the Downloads page says which.
        let failed = failed_through.filter(|&at| at <= now.saturating_sub(SETTLE)).unwrap_or(told.failed);
        return Some(Due {
            say: Say::Ready { count: facts.ready.len() },
            nudge: false,
            told: Told { ready: newest, failed: failed.max(told.failed), sent: now, ..told },
        });
    }
    if let (Some(oldest), Some(newest)) = (failed.iter().map(|(at, _)| *at).min(), failed_through)
        && settled(oldest, newest)
    {
        let first = &failed[0].1;
        let why = failed.iter().all(|(_, why)| why == first).then(|| first.clone());
        return Some(Due {
            say: Say::Failed { count: failed.len(), why },
            nudge: false,
            told: Told { failed: newest, sent: now, ..told },
        });
    }
    // Nudges: a few hours apart, each about something newer than the last.
    if told.nudged > 0 && now.saturating_sub(told.nudged) < NUDGE_EVERY {
        return None;
    }
    let long_ago = now.saturating_sub(NUDGE_AFTER);
    let stalled = facts.collecting.iter().any(|&f| f > facts.seen && f > told.nudged && f <= long_ago);
    if stalled {
        return Some(Due { say: Say::Stalled, nudge: true, told: Told { sent: now, nudged: now, ..told } });
    }
    let waiting = told.sent <= long_ago && unseen.iter().any(|&r| r <= told.ready && r > told.nudged);
    if waiting {
        return Some(Due {
            say: Say::Ready { count: facts.ready.len() },
            nudge: true,
            told: Told { sent: now, nudged: now, ..told },
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1000;
    const T: i64 = 1_800_000_000_000;

    fn facts(seen: i64) -> Facts {
        Facts { seen, ..Facts::default() }
    }

    #[test]
    fn a_season_is_told_once_it_is_all_made() {
        let mut f = facts(T);
        f.ready = vec![T + MIN];
        f.converting = 2;
        assert_eq!(due(&f, Told::default(), T + 5 * MIN), None, "more of the season is still converting");
        f.ready = vec![T + MIN, T + 4 * MIN, T + 6 * MIN];
        f.converting = 0;
        assert_eq!(due(&f, Told::default(), T + 6 * MIN + 30_000), None, "the newest is a moment old");
        let told = due(&f, Told::default(), T + 8 * MIN).unwrap();
        assert_eq!(told.say, Say::Ready { count: 3 });
        assert!(!told.nudge);
        assert_eq!(due(&f, told.told, T + 9 * MIN), None, "told once");
    }

    #[test]
    fn a_long_queue_is_told_what_is_ready_after_a_quarter_of_an_hour() {
        let mut f = facts(T);
        f.ready = vec![T + MIN];
        f.converting = 5;
        assert_eq!(due(&f, Told::default(), T + 10 * MIN), None);
        assert_eq!(due(&f, Told::default(), T + 16 * MIN).unwrap().say, Say::Ready { count: 1 });
    }

    #[test]
    fn a_check_in_stops_everything_before_it() {
        let mut f = facts(T + 10 * MIN);
        f.ready = vec![T + MIN];
        f.collecting = vec![T + 2 * MIN];
        f.failed = vec![(T + 3 * MIN, "conversion".into())];
        for at in [T + 20 * MIN, T + 5 * 60 * MIN] {
            assert_eq!(due(&f, Told::default(), at), None);
        }
    }

    #[test]
    fn ready_and_not_collected_is_nudged_once_a_few_hours_apart() {
        let mut f = facts(T);
        f.ready = vec![T + MIN];
        let told = due(&f, Told::default(), T + 2 * MIN).unwrap().told;
        assert_eq!(due(&f, told, T + 10 * MIN), None, "too soon");
        let nudged = due(&f, told, T + 17 * MIN).unwrap();
        assert_eq!((nudged.say.clone(), nudged.nudge), (Say::Ready { count: 1 }, true));
        assert_eq!(due(&f, nudged.told, T + 10 * 60 * MIN), None, "nothing newer: not told again");
        // Another made later is told, and nudged only once the hours pass.
        f.ready.push(T + 30 * MIN);
        let told = due(&f, nudged.told, T + 32 * MIN).unwrap();
        assert_eq!((told.say.clone(), told.nudge), (Say::Ready { count: 2 }, false));
        assert_eq!(due(&f, told.told, T + 60 * MIN), None, "within the hours of the last nudge");
        let again = due(&f, told.told, T + 17 * MIN + NUDGE_EVERY).unwrap();
        assert!(again.nudge);
    }

    #[test]
    fn a_stalled_collection_is_nudged() {
        let mut f = facts(T);
        f.collecting = vec![T + MIN];
        assert_eq!(due(&f, Told::default(), T + 10 * MIN), None, "fetched a moment ago");
        let nudged = due(&f, Told::default(), T + 16 * MIN).unwrap();
        assert_eq!((nudged.say.clone(), nudged.nudge), (Say::Stalled, true));
        assert_eq!(due(&f, nudged.told, T + 10 * 60 * MIN), None, "the same stall isn't told again");
        // It went on later, and stalled again: after the hours.
        f.collecting = vec![T + 40 * MIN];
        assert_eq!(due(&f, nudged.told, T + 60 * MIN), None);
        assert_eq!(due(&f, nudged.told, T + 16 * MIN + NUDGE_EVERY).unwrap().say, Say::Stalled);
    }

    #[test]
    fn failures_are_told_with_why_when_there_is_one() {
        let mut f = facts(T);
        f.failed = vec![(T + MIN, "copy_gone".into()), (T + 2 * MIN, "copy_gone".into())];
        let told = due(&f, Told::default(), T + 5 * MIN).unwrap();
        assert_eq!(told.say, Say::Failed { count: 2, why: Some("copy_gone".into()) });
        assert_eq!(due(&f, told.told, T + 6 * MIN), None);
        f.failed.push((T + 7 * MIN, "conversion".into()));
        assert_eq!(
            due(&f, told.told, T + 9 * MIN).unwrap().say,
            Say::Failed { count: 1, why: Some("conversion".into()) }
        );
        f.failed = vec![(T + MIN, "copy_gone".into()), (T + 2 * MIN, "conversion".into())];
        assert_eq!(due(&f, Told::default(), T + 5 * MIN).unwrap().say, Say::Failed { count: 2, why: None });
    }

    #[test]
    fn failures_due_with_ready_ones_go_with_them() {
        let mut f = facts(T);
        f.ready = vec![T + MIN];
        f.failed = vec![(T + 2 * MIN, "conversion".into())];
        let told = due(&f, Told::default(), T + 5 * MIN).unwrap();
        assert_eq!(told.say, Say::Ready { count: 1 });
        assert_eq!(due(&f, told.told, T + 6 * MIN), None, "the failure was told with it");
    }
}
