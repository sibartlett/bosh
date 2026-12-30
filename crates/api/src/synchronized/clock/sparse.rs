//! Timing for players that can seek and schedule a start, but don't
//! continuously measure their position against the server clock.

use super::*;
use targets::joining::{Connection, Current, Error, Feedback, Membership};

#[derive(Default)]
pub(super) struct Timing {
    pub(super) suspended: bool,
    pub(super) loaded: bool,
    retried_clock: bool,
    ping: Option<(i64, i64)>,
    progress: Option<i64>,
    direction: i64,
    attempts: u8,
    compensation: i64,
}

impl Timing {
    pub(super) fn revised(&mut self) {
        self.progress = None;
        self.direction = 0;
    }

    pub(super) fn reset(&mut self) {
        self.attempts = 0;
        self.compensation = 0;
        self.revised();
    }

    pub(super) fn new_title(&mut self) {
        self.reset();
        self.loaded = false;
        self.retried_clock = false;
    }

    pub(super) fn progress(&self) -> Option<i64> {
        self.progress
    }

    fn estimate(&mut self, now: i64, position: i64, expected: i64) -> bool {
        let advanced = self.progress.replace(position).is_none_or(|last| position > last);
        let Some((_, ping)) = self.ping.filter(|(t, _)| now - t < QUIET && advanced) else {
            self.direction = 0;
            return false;
        };
        let gap = position - expected;
        let direction = if gap > 100 {
            1
        } else if gap < -500 - 2 * ping {
            -1
        } else {
            0
        };
        if direction == 0 {
            self.attempts = 0;
        }
        let correct = direction != 0 && self.direction == direction;
        self.direction = direction;
        correct
    }
}

impl Player {
    pub(super) fn project(&mut self, projection: i64, now: i64) {
        self.confirmed_start = false;
        self.instruct(SyncMode::Prepare, projection, now, now);
    }

    fn recover(&mut self, gap: i64, projection: i64, now: i64) {
        let Some(g) = &mut self.guest else { return };
        if g.sparse.attempts >= 2 {
            tracing::debug!(gap_ms = gap, "player still off the group clock after two seeks");
            return;
        }
        g.sparse.attempts += 1;
        g.sparse.compensation = (g.sparse.compensation - gap).clamp(0, 1500);
        self.project(projection, now);
    }

    fn moving(&mut self, playback: &Playback) -> Result<(), Error> {
        if !self.confirmed && !playback.started_player(self.ticket, self.media) {
            return Err(Error::Changed);
        }
        self.playing = true;
        self.confirmed = true;
        self.confirmed_start = true;
        self.membership = Confirmation::Played;
        if let Some(g) = &mut self.guest {
            g.admitted = true;
        }
        Ok(())
    }
}

impl Group {
    pub(in crate::synchronized) fn resume(&mut self, position: i64, now: i64) {
        // A paused player that hasn't changed its stream or buffered
        // since Ready needn't reload or send a duplicate measurement.
        let ready: Vec<_> = self
            .players
            .iter()
            .filter(|p| p.guest.as_ref().is_some_and(|g| g.sparse.loaded) && p.ready && p.plan.position_ms == position)
            .map(|p| p.target)
            .collect();
        self.hold(position, false, now);
        for p in &mut self.players {
            if ready.contains(&p.target) {
                p.ready = true;
            }
        }
    }

    /// Returns true only for a verified end. The caller advances the
    /// queue outside the clock lock with the epoch checked again.
    pub(in crate::synchronized) fn feedback(
        &mut self,
        playback: &Playback,
        caller: &Connection,
        member: Membership,
        sent: &Current,
        report: Feedback,
        now: i64,
    ) -> Result<bool, Error> {
        let position = self.position(now);
        let projection = self.position(now + 2200);
        let sample = match report {
            Feedback::Ready { at, .. } => at,
            Feedback::Buffering { at } => Some(at),
            _ => None,
        };
        let expected = self.position(sample.unwrap_or(now).clamp(0, now));
        let p = self.players.iter_mut().find(|p| p.member(caller) == Some(member)).ok_or(Error::Changed)?;
        if p.plan.ticket != sent.plan.ticket
            || !p.current(playback)
            || p.media != sent.media
            || p.plan.revision != sent.plan.revision
            || p.expires(now)
        {
            return Err(Error::Changed);
        }
        let g = p.guest.as_mut().ok_or(Error::Changed)?;
        let mut report = report;
        if let Feedback::Stopped(end) = report {
            let duration = playback.player_duration(p.ticket);
            if let (Some(end), Some(duration)) = (end, duration)
                && end >= duration
                && duration > 0
            {
                if !p.confirmed_start || p.plan.mode != SyncMode::Play || end > duration.saturating_add(100) {
                    return Ok(false);
                }
                p.playing = false;
                return Ok(self.duration.is_some_and(|d| position >= d.saturating_sub(1000)));
            }
            if !g.admitted && !g.sparse.loaded {
                self.remove(playback, member.id, now, false);
                return Ok(false);
            }
            report = Feedback::Suspend(true);
        }
        match report {
            Feedback::Ping(ms) if (0..=QUIET).contains(&ms) => {
                g.sparse.ping = Some((now, ms));
            }
            Feedback::Suspend(suspend) => {
                if g.sparse.suspended == suspend {
                    return Ok(false);
                }
                // Rotate the ticket even on a repeat, so an in-flight
                // load or report cannot revive the stopped stream.
                let target = if self.mode == SyncMode::Play { projection } else { position };
                p.ticket = playback.renew_player(p.ticket, self.work, target).ok_or(Error::Changed)?;
                p.plan.ticket = Some(p.ticket);
                g.sparse.new_title();
                g.sparse.suspended = suspend;
                g.accepted = now;
                g.prepare_by = now + WAIT;
                g.admitted = false;
                p.membership = Confirmation::Pending;
                p.confirmed = false;
                p.confirmed_start = false;
                p.media = None;
                let mode = if self.mode == SyncMode::Pause { SyncMode::Pause } else { SyncMode::Prepare };
                p.instruct(mode, target, now, now);
                self.epoch += 1;
            }
            _ if g.sparse.suspended || p.media.is_none() => return Err(Error::Changed),
            Feedback::Loaded => g.sparse.loaded = true,
            Feedback::Buffering { .. } | Feedback::Ready { .. } => {
                let valid = sample.filter(|at| {
                    *at >= p.since && *at >= now - FRESH && *at <= now + 100 && p.last.is_none_or(|last| *at > last)
                });
                let Some(at) = valid.map(|at| at.min(now)) else {
                    if matches!(report, Feedback::Ready { playing: false, .. })
                        && p.plan.mode == SyncMode::Prepare
                        && !g.admitted
                        && !g.sparse.retried_clock
                    {
                        g.sparse.retried_clock = true;
                        p.project(projection, now);
                        return Ok(false);
                    }
                    return Err(Error::Changed);
                };
                if let Feedback::Ready { playing, position: measured, .. } = report {
                    if measured < 0 {
                        return Err(Error::Changed);
                    }
                    if playing {
                        let gap = measured - expected;
                        if p.plan.mode != SyncMode::Play || at < p.plan.at_ms || (!g.admitted && gap.abs() > 100) {
                            return Err(Error::Changed);
                        }
                        p.moving(playback)?;
                        p.last = Some(at);
                        p.aligned = gap.abs() <= 10;
                        if gap.abs() > 100 {
                            p.recover(gap, projection, now);
                        }
                    } else {
                        if p.plan.mode == SyncMode::Play {
                            return Err(Error::Changed);
                        }
                        g.sparse.loaded = true;
                        p.last = Some(at);
                        let delta = measured - p.plan.position_ms;
                        if self.mode == SyncMode::Play {
                            let lead = measured - position - g.sparse.compensation;
                            if delta < -100 || delta > at - p.since + 100 || lead < 500 {
                                p.project(projection, now);
                            } else {
                                p.instruct(SyncMode::Play, measured, self.at.max(now) + lead, now);
                            }
                        } else if delta.abs() > 100 {
                            p.instruct(self.mode, position, now, now);
                        } else {
                            if self.mode == SyncMode::Pause && p.membership == Confirmation::Pending {
                                if !playback.ready_paused_player(p.ticket, p.media) {
                                    return Err(Error::Changed);
                                }
                                p.membership = Confirmation::PausedJoin;
                                g.admitted = true;
                            }
                            p.ready = true;
                        }
                    }
                } else {
                    p.heard = now;
                    g.sparse.reset();
                    p.last = Some(at);
                    p.aligned = false;
                    p.ready = false;
                    p.playing = false;
                    p.clear_paused_join();
                    if p.plan.mode == SyncMode::Play {
                        if p.unstarted() {
                            p.project(projection, now);
                        } else {
                            self.hold(position, false, now);
                            return Ok(false);
                        }
                    }
                }
            }
            Feedback::Progress { position: reported, paused } => {
                if p.ready && p.plan.mode == SyncMode::Pause && (!paused || reported.abs_diff(position) > 100) {
                    p.ready = false;
                    p.clear_paused_join();
                    return Ok(false);
                }
                if paused || p.plan.mode != SyncMode::Play || now < p.plan.at_ms || reported < 0 {
                    g.sparse.revised();
                    return Ok(false);
                }
                if !p.confirmed_start && reported <= p.plan.position_ms {
                    return Ok(false);
                }
                let correct = g.sparse.estimate(now, reported, position);
                p.moving(playback)?;
                if correct {
                    p.recover(reported - position, projection, now);
                }
            }
            _ => return Err(Error::Changed),
        }
        p.heard = now;
        Ok(false)
    }
}
