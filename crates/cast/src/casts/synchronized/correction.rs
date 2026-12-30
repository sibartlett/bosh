//! AirPlay rate switches can briefly stall the playhead. Keep the speed
//! constant through a correction and measure the cost of returning to 1x.
//! All gaps are against the group anchor at the sample midpoint, in ms.

const NORMAL: i32 = 1000;

#[derive(Default)]
pub struct Correction {
    recent: Vec<(i64, i64)>,
    returning: Option<(i64, i64)>,
    loss: Option<i64>,
}

impl Correction {
    pub fn reset(&mut self) {
        self.recent.clear();
        self.returning = None;
    }

    pub fn rate(&mut self, at: i64, gap: i64, current: i32) -> i32 {
        if self.recent.last().is_some_and(|(t, _)| at - *t > 650) {
            self.reset();
        }
        if current != NORMAL {
            // Returning to normal can only lose time. If slowing a TV
            // would overshoot, normalize now and reassess at normal speed.
            let target = self.loss.unwrap_or(0);
            let done = if current > NORMAL { gap >= target - 4 } else { gap <= target + 4 };
            if done {
                self.returning = Some((at, gap));
                self.recent.clear();
                return NORMAL;
            }
            return current;
        }
        if self.recent.len() == 5 {
            self.recent.remove(0);
        }
        self.recent.push((at, gap));
        if let Some((sent, before)) = self.returning
            && self.recent.len() >= 3
        {
            self.returning = None;
            let mut samples = [self.recent[0].1, self.recent[1].1, self.recent[2].1];
            samples.sort_unstable();
            let measured = before - samples[1];
            if at - sent <= 2500 && samples[2] - samples[0] <= 12 && (0..=250).contains(&measured) {
                self.loss = Some(self.loss.map_or(measured, |old| old + (measured - old).clamp(-30, 30) / 2));
            }
        }
        // Five readings on one side before a fine adjustment. Don't
        // keep switching rates on intermittent crossings of the limit.
        if gap.abs() <= 100
            && (self.recent.len() < 5 || self.recent.iter().any(|(_, g)| g.abs() <= 10 || g.signum() != gap.signum()))
        {
            return NORMAL;
        }
        self.recent.clear();
        let step = match gap.abs() {
            0..=30 => 5,
            31..=100 => 20,
            _ => 50,
        };
        if gap < 0 { NORMAL + step } else { NORMAL - step }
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
                let next = c.rate(now, gap, rate);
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
    fn gaps_in_the_readings_and_noise_do_not_trigger_a_switch() {
        let mut c = Correction::default();
        for (n, gap) in [15, 15, 15, 15, -14, 15, 15, 15, 15].into_iter().enumerate() {
            assert_eq!(c.rate(n as i64 * 200, gap, NORMAL), NORMAL);
        }
        assert_eq!(c.rate(4000, 15, NORMAL), NORMAL);
        assert_eq!(c.rate(4200, -130, NORMAL), 1050);
        assert_eq!(c.rate(4400, 0, 1050), NORMAL);
        for at in [5000, 5200, 5400] {
            c.rate(at, -18, NORMAL);
        }
        assert_eq!(c.loss, Some(18));
        assert_eq!(c.rate(5600, 3, 1020), 1020);
        assert_eq!(c.rate(5800, 16, 1020), NORMAL);
    }
}
