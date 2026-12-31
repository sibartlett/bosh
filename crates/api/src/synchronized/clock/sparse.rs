//! Timing for players that can seek and schedule a start, but don't
//! continuously measure their position against the server clock.

use super::*;
use targets::joining::{Connection, Current, Error, Feedback, Membership};

#[derive(Default)]
pub(super) struct Timing {
    pub(super) suspended: bool,
    pub(super) loaded: bool,
    retried_clock: bool,
    pub(super) recover_by: Option<i64>,
    pub(super) canceled: Option<(Uuid, i64)>,
    ended: bool,
    ping: Option<(i64, i64)>,
    pub(super) progress: Option<i64>,
    direction: i64,
    attempts: u8,
    compensation: i64,
}

impl Timing {
    pub(super) fn replacement_expired(&self, now: i64) -> bool {
        !self.ended && self.canceled.is_some_and(|(_, at)| now - at >= WAIT)
    }

    pub(super) fn revised(&mut self) {
        self.ended = false;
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
        self.recover_by = None;
        self.canceled = None;
        self.loaded = false;
        self.retried_clock = false;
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
    fn sample_time(&self, at: Option<i64>, now: i64) -> Option<i64> {
        at.filter(|at| {
            *at >= self.since && *at >= now - FRESH && *at <= now + 100 && self.last.is_none_or(|last| *at > last)
        })
        .map(|at| at.min(now))
    }

    pub(super) fn project(&mut self, projection: i64, now: i64) {
        if let Some(g) = &mut self.guest
            && g.admitted
        {
            g.sparse.recover_by.get_or_insert(now + WAIT);
        }
        self.confirmed_start = false;
        self.instruct(SyncMode::Prepare, projection, now, now);
    }

    fn recover(&mut self, measured_gap: Option<i64>, projection: i64, now: i64) {
        let Some(g) = &mut self.guest else { return };
        if g.sparse.attempts >= 2 {
            tracing::debug!(gap_ms = ?measured_gap, "player still off the group clock after two seeks");
            return;
        }
        g.sparse.attempts += 1;
        // Progress has no timestamp. Its apparent lag includes transit.
        if let Some(gap) = measured_gap {
            g.sparse.compensation = (g.sparse.compensation - gap).clamp(0, 1500);
        }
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
            g.sparse.ended = false;
        }
        Ok(())
    }
}

impl Group {
    // An app reports the end of a shorter copy only once. A seek,
    // replacement or new title clears that evidence with the plan.
    pub(in crate::synchronized) fn finished(&self, now: i64) -> bool {
        self.mode == SyncMode::Play
            && self.duration.is_some_and(|d| self.position(now) >= d)
            && self.players.iter().any(|p| p.guest.as_ref().is_some_and(|g| g.sparse.ended))
    }

    pub(super) fn projection(&self, now: i64) -> i64 {
        // Leave at least 500 ms to start even after 1500 ms of compensation.
        const SEEK_LEAD: i64 = 2200;
        self.position(now + SEEK_LEAD)
    }

    /// Returns true only for a verified end. The caller advances the
    /// queue outside the clock lock with the epoch checked again.
    pub(in crate::synchronized) fn feedback(
        &mut self,
        playback: &Playback,
        caller: &Connection,
        member: Membership,
        sent: &Current,
        mut report: Feedback,
        now: i64,
    ) -> Result<bool, Error> {
        let position = self.position(now);
        let projection = self.projection(now);
        let sample = match report {
            Feedback::Ready { at, .. } => at,
            Feedback::Buffering { at } => Some(at),
            _ => None,
        };
        let expected = self.position(sample.unwrap_or(now).clamp(0, now));
        let p = self.players.iter_mut().find(|p| p.member(caller) == Some(member)).ok_or(Error::Changed)?;
        if p.plan.ticket != sent.plan.ticket
            || !p.current(playback, projection, now)
            || (p.media != sent.media && !(matches!(report, Feedback::Stopped { .. }) && p.media.is_none()))
            || p.plan.revision != sent.plan.revision
            || p.expires(now)
        {
            return Err(Error::Changed);
        }
        let valid = p.sample_time(sample, now);
        let g = p.guest.as_mut().ok_or(Error::Changed)?;
        // The app can queue a final progress report before sending
        // Stopped. Its arrival must not undo a verified end.
        if g.sparse.ended && !matches!(report, Feedback::Ping(_) | Feedback::Suspend(_)) {
            return Err(Error::Changed);
        }
        let mut stopping = p.media;
        if let Feedback::Stopped { media, position: end } = report {
            let duration = playback.player_duration(p.ticket, media).ok_or(Error::Changed)?;
            if let (Some(end), Some(duration)) = (end, duration)
                && end >= duration.saturating_sub(100)
                && duration > 0
            {
                if !p.confirmed_start || p.plan.mode != SyncMode::Play || end > duration.saturating_add(100) {
                    return Ok(false);
                }
                p.playing = false;
                g.sparse.ended = true;
                return Ok(self.duration.is_some_and(|d| position >= d.saturating_sub(1000)));
            }
            if !g.admitted && !g.sparse.loaded {
                self.remove(playback, member.id, now, false);
                return Ok(false);
            }
            stopping = Some(media);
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
                p.ticket =
                    playback.renew_current_player(p.ticket, self.work, projection, stopping).ok_or(Error::Changed)?;
                p.plan.ticket = Some(p.ticket);
                g.sparse.new_title();
                g.sparse.suspended = suspend;
                g.accepted = now;
                g.prepare_by = now + WAIT;
                g.confirm_by = None;
                g.admitted = false;
                p.membership = Confirmation::Pending;
                p.confirmed = false;
                p.confirmed_start = false;
                p.media = None;
                let mode = if self.mode == SyncMode::Pause { SyncMode::Pause } else { SyncMode::Prepare };
                p.instruct(mode, projection, now, now);
                self.epoch += 1;
            }
            _ if g.sparse.suspended || p.media.is_none() => return Err(Error::Changed),
            Feedback::Loaded => g.sparse.loaded = true,
            Feedback::Ready { position: measured, .. } if measured < 0 => return Err(Error::Changed),
            Feedback::Ready { playing: false, .. }
                if valid.is_none() && p.plan.mode != SyncMode::Play && !g.admitted && !g.sparse.retried_clock =>
            {
                g.sparse.retried_clock = true;
                p.instruct(p.plan.mode, projection, now, now);
                return Ok(false);
            }
            Feedback::Ready { playing: true, position: measured, .. } => {
                let at = valid.ok_or(Error::Changed)?;
                let gap = measured - expected;
                if p.plan.mode != SyncMode::Play || at < p.plan.at_ms || (!g.admitted && gap.abs() > 100) {
                    return Err(Error::Changed);
                }
                g.sparse.progress = Some(measured);
                g.sparse.direction = 0;
                p.moving(playback)?;
                p.last = Some(at);
                p.aligned = gap.abs() <= 10;
                if gap.abs() > 100 {
                    p.recover(Some(gap), projection, now);
                }
            }
            Feedback::Ready { playing: false, position: measured, .. } => {
                let at = valid.ok_or(Error::Changed)?;
                if p.plan.mode == SyncMode::Play {
                    return Err(Error::Changed);
                }
                g.sparse.loaded = true;
                p.last = Some(at);
                let delta = measured - p.plan.position_ms;
                if self.mode == SyncMode::Play {
                    let lead = measured - position - g.sparse.compensation;
                    if delta >= -100 && delta <= at - p.since + 100 && lead >= 500 {
                        p.instruct(SyncMode::Play, measured, self.at.max(now) + lead, now);
                    } else if !g.admitted {
                        p.project(projection, now);
                    } else if g.sparse.attempts < 2 {
                        g.sparse.attempts += 1;
                        let extra = (now - p.since + g.sparse.compensation + 700).clamp(2200, WAIT);
                        let target = (position + extra).min(self.duration.unwrap_or(i64::MAX));
                        p.project(target, now);
                    } else {
                        tracing::debug!(gap_ms = measured - position, "releasing after two unsuccessful seeks");
                        // A failed seek can leave the app minutes ahead.
                        // Wait for a nearby keyframe only within this recovery.
                        let start = self.at.max(now);
                        let until = g.sparse.recover_by.unwrap_or(now + WAIT);
                        let release = if lead > 0 && lead <= until - start { start + lead } else { start };
                        p.instruct(SyncMode::Play, measured, release, now);
                    }
                } else if delta.abs() > 100 {
                    if !g.admitted || g.sparse.attempts < 2 {
                        if g.admitted {
                            g.sparse.attempts += 1;
                        }
                        p.instruct(self.mode, position, now, now);
                    } else {
                        tracing::debug!(gap_ms = delta, "player still off the held position after two seeks");
                    }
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
            Feedback::Buffering { .. } => {
                let at = valid.ok_or(Error::Changed)?;
                p.heard = now;
                if p.plan.mode == SyncMode::Play {
                    g.sparse.reset();
                }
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
                    p.recover(None, projection, now);
                }
            }
            _ => return Err(Error::Changed),
        }
        p.heard = now;
        Ok(false)
    }
}
