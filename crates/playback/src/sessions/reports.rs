//! A player's reports (playback.md#sessions): where it is, whether it
//! plays, and the steps of Automatic its measurements make.

use std::net::IpAddr;

use uuid::Uuid;

use super::ending::{Ended, end, lender};
use super::{Change, PlayError, PlayState, Playback, REPORT_EVERY, Report, Reported, Stream, hold_background, is_live};
use crate::automatic::Observed;
use crate::live::LiveChange;
use crate::parts;

/// A position this far from where the last report and the time since put
/// it is a seek, written at once.
const SEEK_AT_LEAST_MS: i64 = 30_000;

impl Playback {
    /// Where `profile`'s session `id` is played from now, as its player's
    /// report arrived: Activity shows it there, home or away, when a phone
    /// leaves home while it plays.
    pub fn seen_from(&self, profile: Uuid, id: Uuid, address: IpAddr, path_home: Option<bool>) {
        let mut state = self.state();
        if let Some(session) = state.sessions.get_mut(&id).filter(|s| s.profile == profile && s.ended.is_none()) {
            session.shown.address = Some(address);
            session.shown.client.path_home = path_home;
        }
    }

    /// A player's report (playback.md#sessions): where it is and whether
    /// it plays. The position is written at once on a change of state or a
    /// seek, if the last report was a second or more before, else with the
    /// next tick; a stop ends the session, and is always written.
    ///
    /// In Automatic, its measurements may step it: the answer names the
    /// quality to play, until the player replaces the session.
    pub async fn report(&self, profile: Uuid, id: Uuid, report: Report) -> Result<Reported, PlayError> {
        self.report_at_clock(profile, id, report, false).await
    }

    pub(super) async fn report_at_clock(
        &self,
        profile: Uuid,
        id: Uuid,
        mut report: Report,
        clock: bool,
    ) -> Result<Reported, PlayError> {
        let now = self.now();
        let (write, mut ended, hold, touch, mut answer, near_end) = 'report: {
            let mut state = self.state();
            // A queued clock write cannot overwrite a local seek after release.
            if clock && state.sessions.get(&id).is_none_or(|s| s.synchronized.is_none()) {
                return Err(PlayError::Gone);
            }
            // Kept while another, still live, gets ready.
            let handing_over = state.sessions.get(&id).and_then(|s| s.kept).is_some_and(|(by, _)| is_live(&state, by));
            // A device may still send measurements for Automatic, but it
            // never decides the shared position, even on its last report.
            if let Some(binding) = state.sessions.get(&id).filter(|s| s.profile == profile).and_then(|s| s.synchronized)
            {
                let slot = state.slots.get(&binding.ticket).ok_or(PlayError::Gone)?;
                report.position_ms = slot.position;
                if report.state != PlayState::Stopped || clock {
                    report.state = slot.state;
                }
            }
            if report.state == PlayState::Playing
                && state
                    .sessions
                    .get(&id)
                    .is_some_and(|s| s.profile == profile && s.synchronized.is_none() && s.follower)
            {
                state.resume_writer(id, self);
            }
            let session = state.sessions.get_mut(&id).filter(|s| s.profile == profile).ok_or(PlayError::NotFound)?;
            if session.ended.is_some() {
                return Err(PlayError::Gone);
            }
            let queue = session.queue_id();
            let since = now.saturating_sub(session.last_report);
            let position = match session.duration {
                Some(duration) => report.position_ms.clamp(0, duration),
                None => report.position_ms.max(0),
            };
            let expected = match session.state {
                PlayState::Playing => session.position.saturating_add(context::ms(since)),
                _ => session.position,
            };
            let seek = (position - expected).abs() >= SEEK_AT_LEAST_MS;
            if session.synchronized.is_none() && (report.state != session.state || seek) {
                session.motion += 1;
            }
            // What it measured counts, even in a report too soon after the
            // last for its position.
            let observed = match report.state {
                PlayState::Playing | PlayState::Buffering if !seek => Observed::Playing,
                _ => Observed::Interrupted,
            };
            let mut remember = None;
            // A session kept while another gets ready measures for none:
            // its Automatic went to that one.
            if let Some(auto) = session.auto.as_mut().filter(|_| !handing_over && !clock) {
                if let Some(step) = auto.observe(now, observed, &report.measures) {
                    session.change = Some(Change { quality: step.to, reason: step.why });
                }
                remember = auto.take_remembered();
            }
            let answer = Reported { change: session.change, next: None };
            let network = session.network;
            if let (Some(kbps), Some(network), Some(networks)) = (remember, network, state.networks.as_mut()) {
                networks.set(now, network, kbps);
            }
            // A try that plays at last takes the play on as far as the
            // session it came from has played it meanwhile.
            let caught_up = (report.state == PlayState::Playing)
                .then(|| state.sessions.get(&id).and_then(|s| lender(&state, s)))
                .flatten()
                .and_then(|lender| state.sessions.get(&lender))
                .map(|old| old.record.played_at(old.state, now.saturating_sub(old.last_report)));
            let Some(session) = state.sessions.get_mut(&id) else { return Err(PlayError::Gone) };
            if since < REPORT_EVERY && report.state == session.state && !clock {
                // Too soon to keep, but a key pressed is someone there.
                // What's next is named on reports kept, at most one a
                // second, as working it out reads the catalog.
                if report.touched {
                    state.queues.touched(queue);
                }
                break 'report (false, Vec::new(), None, None, answer, false);
            }
            let changed = report.state != session.state;
            // A pause, or a key or a tap, is someone there: autoplay's run
            // starts again.
            let touched = report.touched || (changed && report.state == PlayState::Paused);
            let near_end = session.synchronized.is_none()
                && report.state != PlayState::Stopped
                && next_from(session.duration, session.credits).is_some_and(|from| position >= from);
            session.record.note(session.state, since);
            session.record.dirty |= changed || report.state == PlayState::Playing;
            session.record.shown |= report.state == PlayState::Playing;
            if report.state == PlayState::Playing {
                // A play whose session before ended while this one got
                // ready: carried on from here now it plays.
                session.record.played_here = true;
                session.record.waits = false;
            }
            if let Some(played) = caught_up {
                session.record.played_ms = session.record.played_ms.max(played);
            }
            // Activity hears of a seek too: its card moves from there.
            if (changed || seek) && report.state != PlayState::Stopped {
                let _ = self.inner.changes.send(LiveChange::Changed { session: id, profile });
            }
            session.dirty |= (position != session.position || changed)
                && (session.synchronized.is_none() || session.played || report.state == PlayState::Playing);
            session.position = position;
            session.state = report.state;
            session.last_report = now;
            let hold = match (&session.stream, report.state) {
                (Stream::Files(_), PlayState::Playing) => self.inner.transcoders.current(),
                _ => None,
            };
            // A paused player asks the transcoder for nothing: the job it's
            // in is kept from expiring; and the jobs of the parts after it,
            // likewise, whether it has asked them for anything yet or not
            // (a player reads ahead, and seeks back). A part's before isn't:
            // its process stops when idle, and its job expires.
            let touch = match &session.stream {
                Stream::Hls { transcoder, remake, .. } => {
                    let jobs = remake.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    let paused = matches!(report.state, PlayState::Paused | PlayState::Buffering);
                    let starts: Vec<i64> = session.parts.iter().map(|p| p.start).collect();
                    let (playing, _) = parts::at(&starts, position);
                    let kept: Vec<String> = jobs
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i > playing || (paused && *i == playing))
                        .map(|(_, job)| job.clone())
                        .collect();
                    (!kept.is_empty()).then(|| (transcoder.clone(), kept))
                }
                Stream::Files(_) => None,
            };
            // At once at most once a second: more often waits for the tick.
            let write = !session.follower && (changed || seek) && since >= REPORT_EVERY;
            let first_play = report.state == PlayState::Playing && !std::mem::replace(&mut session.played, true);
            let independent = session.synchronized.is_none();
            let mut ended: Vec<Ended> = Vec::new();
            if touched {
                state.queues.touched(queue);
            }
            if report.state == PlayState::Stopped {
                ended.extend(end(&mut state, id, now));
            }
            // It plays: the session it replaced, kept till now, ends.
            if first_play && independent {
                ended.extend(super::ending::end_previous(&mut state, id, now));
            }
            (write, ended, hold, touch, answer, near_end)
        };
        if let Some(transcoder) = hold {
            hold_background(transcoder);
        }
        if let Some((transcoder, jobs)) = touch {
            tokio::spawn(async move {
                for job in jobs {
                    if let Err(err) = transcoder.touch_job(&job).await {
                        tracing::debug!("a stream's job waiting for its player can't be kept: {err}");
                    }
                }
            });
        }
        let this_ended = ended.iter().any(|e| e.id == id);
        if write && !this_ended {
            self.write(id).await;
        }
        for ended in ended.drain(..) {
            self.finish(ended).await;
        }
        if near_end && !this_ended {
            answer.next = self.whats_next(id).await;
        }
        Ok(answer)
    }
}

/// Where what plays next is named from (playback.md#the-queue): the
/// credits, else [`crate::queue::NEXT_BEFORE_END_MS`] before the end;
/// never later than that, so its count has time to run.
fn next_from(duration: Option<i64>, credits: Option<i64>) -> Option<i64> {
    let before_end = duration.filter(|d| *d > 0)?.saturating_sub(crate::queue::NEXT_BEFORE_END_MS);
    Some(credits.map_or(before_end, |c| c.min(before_end)))
}
