//! What sessions need while the server runs: quiet ones ended, progress
//! held written, and those long ended forgotten.

use tokio::sync::watch;
use uuid::Uuid;

use super::ending::{Ended, end};
use super::{FORGOTTEN_AFTER, PlayState, Playback, QUIET_FOR, REPORT_EVERY, Sending, WRITE_EVERY, is_live};

impl Playback {
    /// Ends sessions with no report for [`QUIET_FOR`], writes the progress
    /// held, and forgets sessions ended [`FORGOTTEN_AFTER`] ago. Run every
    /// [`WRITE_EVERY`].
    pub async fn tick(&self) {
        let now = self.now();
        let (ended, dirty) = {
            let mut state = self.state();
            let quiet: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| {
                    s.ended.is_none()
                        && (now.saturating_sub(s.last_report) >= QUIET_FOR
                            || s.kept.is_some_and(|(by, until)| {
                                now >= until || (!is_live(&state, by) && !state.slots.contains_key(&by))
                            }))
                })
                .map(|s| s.id)
                .collect();
            let ended: Vec<Ended> = quiet
                .into_iter()
                .filter_map(|id| {
                    if state.sessions.get(&id).is_some_and(|s| s.kept.is_some_and(|(_, until)| now >= until)) {
                        state.displacing_fallback(id);
                    }
                    end(&mut state, id, now)
                })
                .collect();
            let forgotten: Vec<(Uuid, String)> = state
                .sessions
                .values()
                .filter(|s| s.ended.is_some_and(|at| now.saturating_sub(at) >= FORGOTTEN_AFTER))
                .map(|s| (s.id, s.key.clone()))
                .collect();
            for (id, key) in forgotten {
                // A file of its still being sent can still be cut off.
                if let Some(session) = state.sessions.remove(&id) {
                    let sending = Sending {
                        id: session.id,
                        profile: session.profile,
                        work: session.work,
                        copy: session.copy,
                        sign_in: session.shown.client.sign_in,
                        cut: session.cut,
                    };
                    if sending.running() {
                        state.sending.push(sending);
                    }
                }
                state.keys.remove(&key);
            }
            state.sending.retain(Sending::running);
            state.plays.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < REPORT_EVERY));
            state.queues.forget(now);
            // Ended ones too: a write that failed as one ended is tried
            // again. And those playing, whose play's length History shows.
            let dirty: Vec<Uuid> = state
                .sessions
                .values()
                .filter(|s| {
                    !s.follower && (s.dirty || s.record.dirty || (s.ended.is_none() && s.state == PlayState::Playing))
                })
                .map(|s| s.id)
                .collect();
            for id in &dirty {
                if let Some(session) = state.sessions.get_mut(id)
                    && session.ended.is_none()
                    && session.state == PlayState::Playing
                {
                    session.record.dirty = true;
                }
            }
            (ended, dirty)
        };
        for ended in ended {
            self.finish(ended).await;
        }
        for id in dirty {
            self.write(id).await;
        }
    }

    /// Ticks every [`WRITE_EVERY`] until `stopping`, then ends every
    /// session.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let mut every = tokio::time::interval(WRITE_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => self.tick().await,
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
        }
        self.end_all().await;
    }
}
