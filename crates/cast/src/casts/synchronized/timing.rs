//! Only elapsed times survive a session. A receiver borrows one profile's
//! estimates, never a media id, a position or another profile's readings.

use super::*;

const MAX_AGE: i64 = 6 * 60 * 60_000;

#[derive(Default)]
pub(crate) struct Timings(std::collections::VecDeque<(Caster, Uuid, Timing)>);

impl Timings {
    pub(super) fn for_player(&mut self, caster: Caster, target: Uuid) -> Timing {
        let previous = self.0.iter().position(|(c, t, _)| (*c, *t) == (caster, target));
        let timing = previous.and_then(|i| self.0.remove(i)).map(|(_, _, timing)| timing).unwrap_or_default();
        if self.0.len() >= 64
            && let Some((_, _, oldest)) = self.0.pop_front()
        {
            oldest.retire();
        }
        self.0.push_back((caster, target, timing.clone()));
        timing
    }

    pub(crate) fn forget(&mut self, key: &str) {
        let target = menu::target_id(key);
        self.0.retain(|(_, id, timing)| {
            if *id != target {
                return true;
            }
            timing.retire();
            false
        });
    }
}

impl Drop for Timings {
    fn drop(&mut self) {
        for (_, _, timing) in &self.0 {
            timing.retire();
        }
    }
}

#[derive(Clone)]
pub(crate) struct Timing(Arc<Mutex<Option<History>>>);

impl Default for Timing {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Some(History::default()))))
    }
}

#[derive(Default)]
pub(crate) struct History {
    pub startup: Estimate,
    pub resume: Estimate,
    pub seek: Estimate,
    pub network: Estimate,
    pub enter: Estimate,
    pub exit: Estimate,
}

impl Timing {
    // A receiver may still hold this handle across queue entries.
    // Once retired, even its in-flight samples must stay forgotten.
    fn retire(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut History) -> R) -> R {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_mut() {
            Some(h) => f(h),
            None => f(&mut History::default()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Estimate {
    recent: std::collections::VecDeque<(i64, i64)>,
}

impl Estimate {
    pub fn record(&mut self, at: i64, value: i64) {
        if self.recent.len() == 5 {
            self.recent.pop_front();
        }
        self.recent.push_back((at, value));
    }

    /// A delay represents three agreeing positions. Don't keep trusting
    /// an old median when the device's behavior has changed.
    pub fn delay(&self, now: i64) -> Option<i64> {
        let mut values = [0; 5];
        let mut n = 0;
        for &(at, value) in &self.recent {
            if (0..MAX_AGE).contains(&(now - at)) {
                values[n] = value;
                n += 1;
            }
        }
        let values = &mut values[..n];
        values.sort_unstable();
        (values.last()? - values.first()? < 40).then(|| values[n / 2])
    }

    pub fn slowest(&self, now: i64) -> i64 {
        self.recent.iter().filter(|(at, _)| (0..MAX_AGE).contains(&(now - at))).map(|(_, rtt)| *rtt).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recent_consistent_delays_survive_and_only_for_the_same_profile_and_target() {
        let mut cache = Timings::default();
        let a = Caster { account: Uuid::nil(), profile: Uuid::from_u128(1) };
        let b = Caster { profile: Uuid::from_u128(2), ..a };
        let key = "airplay:test";
        let id = menu::target_id(key);
        let first = cache.for_player(a, id);
        first.with(|h| h.startup.record(0, 255));
        assert_eq!(cache.for_player(a, id).with(|h| h.startup.delay(1)), Some(255));
        assert_eq!(cache.for_player(b, id).with(|h| h.startup.delay(1)), None);
        assert_eq!(cache.for_player(a, Uuid::nil()).with(|h| h.startup.delay(1)), None);
        assert_eq!(first.with(|h| h.startup.delay(MAX_AGE)), None);
        first.with(|h| h.startup.record(1, 125));
        assert_eq!(first.with(|h| h.startup.delay(2)), None);
        for at in 2..=5 {
            first.with(|h| h.startup.record(at, 125));
        }
        assert_eq!(first.with(|h| h.startup.delay(6)), Some(125));
        cache.forget(key);
        assert_eq!(first.with(|h| h.startup.delay(7)), None);
        first.with(|h| h.startup.record(7, 130));
        assert_eq!(first.with(|h| h.startup.delay(8)), None);
        assert_eq!(cache.for_player(a, id).with(|h| h.startup.delay(8)), None);
    }
}
