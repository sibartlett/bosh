//! The sign-ins channels are watched with: what one watches ends with it
//! (live.md#sessions).

use std::collections::HashSet;

use uuid::Uuid;

use super::{Session, Tuning};

impl Tuning {
    /// The sign-ins a channel is watched with now; a cast has none.
    pub fn sign_ins(&self) -> HashSet<Uuid> {
        self.0.state().sessions.values().filter_map(|s| s.client.sign_in).collect()
    }

    /// Stops what's watched with `over`, sign-ins that ended, as its
    /// player would on purpose: a tuner no one else watches, nor records,
    /// lets its connection go at once. How many sessions.
    pub fn end_signed_out(&self, over: &HashSet<Uuid>) -> usize {
        self.leave_where(|s| s.client.sign_in.is_some_and(|id| over.contains(&id)))
    }

    /// Stops the sessions `theirs` picks on purpose. How many.
    pub(super) fn leave_where(&self, theirs: impl Fn(&Session) -> bool) -> usize {
        let picked: Vec<(Uuid, Uuid)> = {
            let state = self.0.state();
            state.sessions.values().filter(|s| theirs(s)).map(|s| (s.viewer.profile, s.id)).collect()
        };
        picked.into_iter().filter(|(profile, id)| self.leave(*profile, *id, true).is_ok()).count()
    }
}
