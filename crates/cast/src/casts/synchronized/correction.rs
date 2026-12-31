//! A speed change can temporarily stop an AirPlay playhead. Compare
//! correcting it with leaving the measured error on screen.

use super::Timing;

const NORMAL: i32 = 1000;

#[derive(Default)]
pub struct Correction {
    timing: Timing,
    recent: Vec<i64>,
    started: Option<i64>,
    previous: Option<i64>,
}

impl Correction {
    pub(super) fn new(timing: Timing) -> Self {
        Self { timing, ..Self::default() }
    }

    pub fn reset(&mut self) {
        self.recent.clear();
        self.started = None;
        self.previous = None;
    }

    pub fn cost(&self, at: i64) -> i64 {
        let h = self.timing.history();
        let enter = h.enter.delay(at);
        let exit = h.exit.delay(at);
        enter.or(exit).unwrap_or(0) + exit.or(enter).unwrap_or(0)
    }

    pub fn rate(&mut self, at: i64, gap: i64, current: i32, aim: i64) -> i32 {
        if self.previous.replace(at).is_some_and(|t| at - t > 650) {
            self.recent.clear();
        }
        if current != NORMAL {
            let h = self.timing.history();
            let target = aim + h.exit.delay(at).or_else(|| h.enter.delay(at)).unwrap_or(0);
            // At 5% a full 180 ms polling interval can move 9 ms.
            // Return on the nearer side of the predicted crossing.
            let done = if current > NORMAL { gap >= target - 4 } else { gap <= target + 4 };
            if done || self.started.is_some_and(|start| at - start >= 45_000) {
                self.recent.clear();
                return NORMAL;
            }
            return current;
        }
        if self.recent.len() == 5 {
            self.recent.remove(0);
        }
        self.recent.push(gap);
        if gap.abs() <= 100
            && (self.recent.len() < 5 || self.recent.iter().any(|g| g.abs() <= 10 || g.signum() != gap.signum()))
        {
            return NORMAL;
        }
        let gap = if gap.abs() > 100 {
            gap
        } else {
            let mut gaps = self.recent.clone();
            gaps.sort_unstable();
            gaps[2]
        };
        let cost = self.cost(at);
        // Even a leading TV may have to speed up if the switches lose
        // more time than its lead. Give a previous change time to settle.
        if gap.abs() <= 100 && self.started.is_some_and(|t| at - t < 3000) {
            return NORMAL;
        }
        let distance = gap - aim - cost;
        let step = match distance.abs() {
            0..=10 => 5,
            11..=30 => 20,
            _ => 50,
        };
        self.recent.clear();
        self.started = Some(at);
        if distance < 0 { NORMAL + step } else { NORMAL - step }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_is_measured_at_normal_speed_in_both_directions() {
        for initial in [-115, 115, -25, 25] {
            let mut c = Correction::default();
            let mut rate = NORMAL;
            let mut gap = initial;
            let mut settled = 0;
            let mut within = 0;
            for tick in 1..=100 {
                let now = tick * 200;
                gap += i64::from(rate - NORMAL) / 5;
                let next = c.rate(now, gap, rate, 0);
                if next == NORMAL && rate != NORMAL {
                    gap -= 4;
                }
                rate = next;
                if gap.abs() <= 10 && rate == NORMAL {
                    if settled == 0 {
                        settled = now;
                    }
                    within += 1;
                } else {
                    settled = 0;
                }
            }
            assert!((1..=7000).contains(&settled), "{initial}: {settled} ms");
            assert!(within >= 65, "{initial}: {within}% at normal speed");
        }
    }

    #[test]
    fn a_costly_round_trip_can_reverse_the_correction() {
        let mut c = Correction::default();
        c.timing.history().enter.record(0, 80);
        c.timing.history().exit.record(0, 65);
        assert_eq!(c.rate(2200, 110, NORMAL, 0), 1050);
        assert_eq!(c.rate(2800, 45, 1050, 0), 1050);
        assert_eq!(c.rate(3200, 62, 1050, 0), NORMAL);
        c.reset();
        assert_eq!(c.rate(3400, 220, NORMAL, 0), 950);
        assert_eq!(c.rate(4000, 95, 950, 0), 950);
        assert_eq!(c.rate(4600, 68, 950, 0), NORMAL);
    }

    #[test]
    fn a_peer_changes_the_goal_but_not_the_required_evidence() {
        for (gap, aim, rate) in [(100, -5, 950), (14, 5, 995)] {
            let mut c = Correction::default();
            for at in [200, 400, 600, 800] {
                assert_eq!(c.rate(at, gap, NORMAL, aim), NORMAL);
            }
            assert_eq!(c.rate(1000, gap, NORMAL, aim), rate);
        }
    }

    #[test]
    fn gaps_in_the_readings_and_noise_do_not_trigger_a_switch() {
        let mut c = Correction::default();
        for (n, gap) in [15, 15, 15, 15, -14, 15, 15, 15, 15].into_iter().enumerate() {
            assert_eq!(c.rate(n as i64 * 200, gap, NORMAL, 0), NORMAL);
        }
        assert_eq!(c.rate(4000, 15, NORMAL, 0), NORMAL);
        assert_eq!(c.rate(4200, -130, NORMAL, 0), 1050);
        assert_eq!(c.rate(4400, 0, 1050, 0), NORMAL);
        // Transport measures the switch at the command, even when a
        // later plan replaces a report in flight.
        c.timing.history().exit.record(5400, 18);
        assert_eq!(c.rate(5600, 3, 1020, 0), 1020);
        assert_eq!(c.rate(5800, 16, 1020, 0), NORMAL);
    }
}
