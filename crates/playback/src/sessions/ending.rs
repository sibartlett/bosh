//! Ending a session: its play kept, given back or handed on, and its
//! transcoder jobs ended; for its device, for an administrator, or for the
//! server's stop.

use std::time::Duration;

use uuid::Uuid;

use super::{Playback, Session, State, Stream};
use crate::live::{LiveChange, StopNote};
use crate::transcoder::Transcoder;

/// Cleanup outlives its caller, but still belongs to the same request.
pub(super) fn spawn_cleanup(work: impl Future<Output = ()> + Send + 'static) -> tokio::task::JoinHandle<()> {
    match context::RequestId::current() {
        Some(id) => tokio::spawn(id.scope(work)),
        None => tokio::spawn(work),
    }
}

/// What ending a session leaves to do once the lock is let go.
pub(super) struct Ended {
    pub(super) id: Uuid,
    pub(super) profile: Uuid,
    /// Its jobs, to end.
    jobs: Option<(Transcoder, Vec<String>)>,
    parking: Option<tokio::task::JoinHandle<()>>,
}

impl Ended {
    pub(super) async fn cleanup(self) {
        if let Some((transcoder, jobs)) = self.jobs {
            end_jobs(&transcoder, &jobs).await;
        }
        if let Some(park) = self.parking {
            let _ = park.await;
        }
    }
}

impl Playback {
    /// Ends a session without saving a position, for a rejected stream
    /// or a canceled encoding. A stop that won the race owns its write.
    pub async fn discard(&self, profile: Uuid, id: Uuid) {
        self.discard_stream(profile, id, false).await;
    }

    /// Cancel just this conversion. A joined app can request its next
    /// stream on the same reservation, for example to change tracks.
    pub async fn cancel_encoding(&self, profile: Uuid, id: Uuid) {
        self.discard_stream(profile, id, true).await;
    }

    async fn discard_stream(&self, profile: Uuid, id: Uuid, encoding: bool) {
        let ended = {
            let now = self.now();
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.profile == profile && s.ended.is_none())
            else {
                return;
            };
            if encoding && !matches!(session.stream, Stream::Hls { .. }) {
                return;
            }
            session.dirty = false;
            if encoding && let Some(binding) = session.synchronized {
                binding.cancel_encoding(&mut state, id, context::ms(now));
            }
            end(&mut state, id, now)
        };
        let Some(ended) = ended else { return };
        let _ = self.inner.changes.send(LiveChange::Ended { session: id, profile });
        // In a task of its own, as `finish`: a caller gone meanwhile
        // doesn't leave the jobs running.
        if let Err(err) = spawn_cleanup(ended.cleanup()).await {
            tracing::warn!("discarding a session failed: {err}");
        }
    }

    /// After a session ends: its position written, its job ended. In a
    /// task of its own, so a request given up on doesn't leave it undone.
    pub(super) async fn finish(&self, ended: Ended) {
        let _ = self.inner.changes.send(LiveChange::Ended { session: ended.id, profile: ended.profile });
        let this = self.clone();
        let done = spawn_cleanup(async move {
            // A stop can win the race with cancellation. Release its
            // workers even while the position waits for a database write.
            tokio::join!(this.write_now(ended.id), ended.cleanup());
        });
        if let Err(err) = done.await {
            tracing::warn!("ending a session failed: {err}");
        }
    }

    /// The titles a group would replace on these browsers. A newer play
    /// while a channel was tuning must win, including a still unseen one.
    pub fn device_titles(&self, profile: Uuid, devices: &[Uuid]) -> Vec<Uuid> {
        let mut titles: Vec<_> = self
            .state()
            .sessions
            .values()
            .filter(|s| s.ended.is_none() && s.profile == profile && devices.contains(&s.device))
            .map(|s| s.id)
            .collect();
        titles.sort_unstable();
        titles
    }

    /// Commit all replacements before publishing a live group. Only the
    /// captured sessions end. Progress and job cleanup outlive the request.
    pub fn replace_titles(&self, profile: Uuid, devices: &[Uuid], titles: &[Uuid]) -> bool {
        let now = self.now();
        let mut state = self.state();
        if state.sessions.values().any(|s| {
            s.ended.is_none() && s.profile == profile && devices.contains(&s.device) && !titles.contains(&s.id)
        }) {
            return false;
        }
        for &device in devices {
            state.cancel_unloaded(super::Who { profile, device });
        }
        for &id in titles {
            if state.sessions.get(&id).is_some_and(|s| s.profile == profile && devices.contains(&s.device))
                && let Some(ended) = end(&mut state, id, now)
            {
                let this = self.clone();
                spawn_cleanup(async move {
                    this.finish(ended).await;
                });
            }
        }
        true
    }

    /// Ends what `profile` plays on `device`, writing its progress: one
    /// thing plays at a time on a device, so a channel starting there ends
    /// its film (web.md#live-tv). Whether anything was playing.
    pub async fn end_device(&self, profile: Uuid, device: Uuid) -> bool {
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            // A channel taking the device also supersedes a group play
            // that has yet to acquire its media session.
            state.cancel_unloaded(super::Who { profile, device });
            let playing: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| s.ended.is_none() && s.profile == profile && s.device == device)
                .map(|s| s.id)
                .collect();
            playing.into_iter().filter_map(|id| end(&mut state, id, now)).collect()
        };
        let any = !ended.is_empty();
        for ended in ended {
            self.finish(ended).await;
        }
        any
    }

    /// Ends every session, writing their progress: at the server's stop.
    pub async fn end_all(&self) {
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            let live: Vec<Uuid> = state.sessions.values().filter(|s| s.ended.is_none()).map(|s| s.id).collect();
            let ended = live.into_iter().filter_map(|id| end(&mut state, id, now)).collect();
            // A player still preparing has no session to end. Its ticket
            // must not start media after the server has drained playback.
            state.slots.clear();
            state.transfers.clear();
            state.transfer_writers.clear();
            state.queues.end_groups(now);
            ended
        };
        // Every position first, then the jobs, together: a slow transcoder
        // doesn't keep a later session's position from being written.
        let mut jobs = Vec::new();
        for ended in ended {
            self.write_now(ended.id).await;
            jobs.push(ended.cleanup());
        }
        futures_util::future::join_all(jobs).await;
    }

    /// Marks `profile`'s live session `id` as ending to make room for the
    /// next of its device's, as a cast ends for the try sent to its device
    /// when the server has no room for both: once ended, a session naming
    /// it in [`super::PlayRequest::carries`] still carries its play on.
    pub fn gives_way(&self, profile: Uuid, id: Uuid) {
        let mut state = self.state();
        if let Some(session) = state.sessions.get_mut(&id).filter(|s| s.profile == profile && s.ended.is_none()) {
            session.gave_way = true;
        }
    }

    /// Stops a live session for an administrator (web.md#activity): it
    /// ends as if its player had stopped, and its player or app is told,
    /// with `note`'s message, through [`Playback::changes`]; its player's
    /// next report learns it by [`Playback::stopped_note`]. Whether there
    /// was such a session.
    pub async fn stop(&self, id: Uuid, note: StopNote) -> bool {
        let (ended, profile) = {
            let now = self.now();
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.ended.is_none()) else { return false };
            session.stopped = Some(note.clone());
            // A file being sent stops too: a player playing it as it is
            // otherwise plays on from what it has asked for.
            session.cut.send_replace(true);
            let profile = session.profile;
            (end(&mut state, id, now), profile)
        };
        let _ = self.inner.changes.send(LiveChange::Stopped { session: id, profile, note });
        if let Some(ended) = ended {
            self.finish(ended).await;
        }
        true
    }

    /// Who stopped `profile`'s session `id`, and their message, when an
    /// administrator did, for its player's report to say.
    pub fn stopped_note(&self, profile: Uuid, id: Uuid) -> Option<StopNote> {
        self.state().sessions.get(&id).filter(|s| s.profile == profile).and_then(|s| s.stopped.clone())
    }
}

/// The live session `session`'s play came from, which still plays it,
/// `session` never having played it.
pub(super) fn lender(state: &State, session: &Session) -> Option<Uuid> {
    session.record.from.filter(|_| !session.record.played_here).filter(|from| {
        state
            .sessions
            .get(from)
            .is_some_and(|old| old.ended.is_none() && old.record.handed && old.record.id == session.record.id)
    })
}

/// The live session `old` handed its play to that hasn't played it yet,
/// and may still give it back.
pub(super) fn holder(state: &State, old: &Session) -> Option<Uuid> {
    state
        .sessions
        .values()
        .find(|s| {
            s.ended.is_none()
                && s.record.from == Some(old.id)
                && s.record.id == old.record.id
                && !s.record.played_here
                && !s.record.handed
                && !s.record.waits
        })
        .map(|s| s.id)
}

/// The device has started its replacement. End what it kept until now.
pub(super) fn end_previous(state: &mut State, id: Uuid, now: Duration) -> Vec<Ended> {
    let kept: Vec<_> = state
        .sessions
        .values()
        .filter(|s| s.ended.is_none() && s.kept.is_some_and(|(by, _)| by == id))
        .map(|s| s.id)
        .collect();
    kept.into_iter().filter_map(|old| end(state, old, now)).collect()
}

/// Ends a live session: its addresses answer `gone` from now on.
pub(super) fn end(state: &mut State, id: Uuid, now: Duration) -> Option<Ended> {
    let session = state.sessions.get_mut(&id).filter(|s| s.ended.is_none())?;
    session.ended = Some(now);
    if let Some(binding) = session.synchronized {
        // A failed try gives back any predecessor it hasn't ended or
        // transferred. Shared progress says nothing about this device.
        for previous in state.sessions.values_mut().filter(|s| s.kept.is_some_and(|(by, _)| by == id)) {
            previous.kept = None;
        }
        binding.ended(state, id);
    }
    state.writer_ended(id, now);
    let session = state.sessions.get_mut(&id)?;
    session.record.dirty = true;
    let session = &state.sessions[&id];
    let lender = lender(state, session);
    // The try this one handed its play to, which hasn't played it yet.
    let holder = session.record.handed.then(|| holder(state, session)).flatten();
    let handed = session.record.handed;
    match (lender, holder) {
        // A try ended by the one after it: that one carries the play on
        // from where this one had it, and this one writes nothing of it.
        (Some(lender), Some(holder)) => {
            if let Some(holder) = state.sessions.get_mut(&holder) {
                holder.record.from = Some(lender);
            }
        }
        // A try that failed while the one before played on: the play goes
        // back to that one, and this one writes nothing of it.
        (Some(lender), None) if !handed => {
            if let Some(old) = state.sessions.get_mut(&lender) {
                old.record.handed = false;
                old.record.dirty = true;
            }
            if let Some(session) = state.sessions.get_mut(&id) {
                session.record.handed = true;
            }
        }
        // Ending while the play it handed on waits on a try that hasn't
        // played (a cast sent again, still loading): it writes its own end,
        // as far as it played, and the try carries the play on only if it
        // plays.
        (None, Some(holder)) => {
            let played = session.record.played_at(session.state, now.saturating_sub(session.last_report));
            if let Some(holder) = state.sessions.get_mut(&holder) {
                holder.record.waits = true;
                holder.record.dirty = false;
                holder.record.played_ms = played;
            }
            if let Some(session) = state.sessions.get_mut(&id) {
                session.record.handed = false;
            }
        }
        _ => {}
    }
    let session = state.sessions.get_mut(&id)?;
    state.queues.left(id, now);
    let mut parking = None;
    let jobs = session.conversion.take().and_then(|c| {
        if std::sync::Arc::strong_count(&c) > 1 {
            parking = c.leave_size(id);
        }
        c.release()
    });
    Some(Ended { id, profile: session.profile, jobs, parking })
}

pub(super) async fn end_job(transcoder: &Transcoder, job: &str) {
    if let Err(err) = transcoder.delete_job(job).await {
        tracing::warn!("a stream's job can't be ended: {err}");
    }
}

/// Ends a session's jobs, together.
pub(super) async fn end_jobs(transcoder: &Transcoder, jobs: &[String]) {
    futures_util::future::join_all(jobs.iter().map(|job| end_job(transcoder, job))).await;
}
