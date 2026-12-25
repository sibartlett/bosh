//! A session's viewing (catalog.md#peoples-data), and writing where it is:
//! its place, and its play for History.

use uuid::Uuid;

use catalog::{Kept, PlayedTo, Viewing, past_watched};

use super::ending::{Ended, end_jobs};
use super::{Playback, Session, State, Who, is_replaced};
use crate::history::PlayRow;
use crate::live::LiveChange;

/// The viewing `session` goes on with, rather than one of its own: that of
/// the first of those it's `named` to take over from, else of the device's
/// latest, that's of the same work. Not one played from the start again, nor
/// from part way through once the one before had stopped at its end.
pub(super) fn gone_on_with(state: &State, who: Who, session: &Session, named: [Option<Uuid>; 3]) -> Option<Viewing> {
    let same = |s: &&Session| s.profile == who.profile && s.work == session.work;
    let taken_over = named.into_iter().flatten().filter_map(|id| state.sessions.get(&id)).find(same);
    let before = taken_over.or_else(|| {
        let here = state.sessions.values().filter(same).filter(|s| is_replaced(s, who, None));
        here.max_by_key(|s| (s.ended.is_none(), s.last_report))
    })?;
    let past = |s: &Session| past_watched(s.position, s.duration, s.credits);
    let going_on = taken_over.is_some() || before.ended.is_none();
    let part_way = session.position >= catalog::RESUME_AFTER_MS;
    let same_viewing = match going_on {
        // Another track in the first minute, from where the one before was:
        // from earlier, it's played from the start again.
        true => part_way || session.position >= before.position,
        // Its end may have been reached with no session alive.
        false => part_way && !past(before) && !before.viewing.at_end(),
    };
    (past(session) || same_viewing).then(|| before.viewing.clone())
}

impl Playback {
    /// The viewing session `id` is part of; one of its own if it's forgotten.
    pub fn viewing_of(&self, id: Uuid) -> Viewing {
        self.state().sessions.get(&id).map(|s| s.viewing.clone()).unwrap_or_default()
    }

    /// Has session `id`, just started, go on with `viewing`: that of a play
    /// it's known to go on with, whose session may be forgotten.
    pub fn goes_on_with(&self, id: Uuid, viewing: &Viewing) {
        if let Some(session) = self.state().sessions.get_mut(&id) {
            session.viewing = viewing.clone();
        }
    }

    /// After a session ends: its position written, its job ended. In a
    /// task of its own, so a request given up on doesn't leave it undone.
    pub(super) async fn finish(&self, ended: Ended) {
        let _ = self.inner.changes.send(LiveChange::Ended { session: ended.id, profile: ended.profile });
        let this = self.clone();
        let done = tokio::spawn(async move {
            this.write_now(ended.id).await;
            if let Some((transcoder, jobs)) = ended.jobs {
                end_jobs(&transcoder, &jobs).await;
            }
        });
        if let Err(err) = done.await {
            tracing::warn!("ending a session failed: {err}");
        }
    }

    /// Writes a session's position, in a task of its own as
    /// [`Self::finish`] does.
    pub(super) async fn write(&self, id: Uuid) {
        let this = self.clone();
        if let Err(err) = tokio::spawn(async move { this.write_now(id).await }).await {
            tracing::warn!("writing a position failed: {err}");
        }
    }

    /// Writes a session's position, if it changed since the last write.
    pub(super) async fn write_now(&self, id: Uuid) {
        let _one_at_a_time = self.inner.writing.lock().await;
        self.write_play_of(id).await;
        let (viewing, played) = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.dirty) else { return };
            session.dirty = false;
            let played = PlayedTo {
                profile: session.profile,
                work: session.work,
                copy: session.copy,
                edition_key: session.edition_key.clone(),
                position: session.position,
                duration: session.duration,
                credits: session.credits,
            };
            (session.viewing.clone(), played)
        };
        let kept = self.inner.catalog.played_in(&viewing, &played).await;
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(&id) else { return };
        match kept {
            Ok(kept) => session.record.finished |= kept == Kept::Watched,
            Err(err) => {
                tracing::warn!(session = %id, "a position can't be written: {err}");
                // Tried again with the next write.
                session.dirty = true;
            }
        }
    }

    /// Writes a session's play to History if it changed since it was last
    /// written: once it has played, and not after a session replacing it
    /// carried it on.
    async fn write_play_of(&self, id: Uuid) {
        let (now, wall) = (self.now(), self.wall_ms());
        let row = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&id) else { return };
            let record = &mut session.record;
            if !record.dirty || !record.shown || record.handed || record.waits {
                // Nothing to write, now or later, until it plays.
                record.dirty = false;
                return;
            }
            let record = &session.record;
            let since = session.ended.unwrap_or(now).saturating_sub(session.last_report);
            let ended = session.ended.map(|at| wall - i64::try_from(now.saturating_sub(at).as_millis()).unwrap_or(0));
            let row = PlayRow {
                id: record.id,
                profile: session.profile,
                work: session.work,
                copy: session.copy,
                device: session.device,
                method: session.method.as_str(),
                started: record.started,
                played: record.played_at(session.state, since),
                position: session.position,
                duration: session.duration,
                finished: record.finished || past_watched(session.position, session.duration, session.credits),
                ended,
                updated: wall,
            };
            session.record.dirty = false;
            row
        };
        if let Err(err) = self.write_play(&row).await {
            tracing::warn!(session = %id, "a play can't be written to History: {err}");
            if let Some(session) = self.state().sessions.get_mut(&id) {
                session.record.dirty = true;
            }
        }
    }
}
