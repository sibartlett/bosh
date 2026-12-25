//! Which queue is meant.

use uuid::Uuid;

use super::{Entry, Queue, Queues};

/// Where an entry is in its queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    ToCome,
    /// Playing, or the last played.
    Played,
}

impl Queues {
    /// Where the queue `session` holds, or held until another took it over
    /// (another quality, a move, the next title), is.
    pub(super) fn held_at(&self, session: Uuid) -> Option<usize> {
        let held = |q: &Queue| q.session.is_some() && q.before.contains(&session);
        self.all.iter().position(|q| q.session == Some(session)).or_else(|| self.all.iter().position(held))
    }

    pub(super) fn held(&self, session: Uuid) -> Option<&Queue> {
        self.held_at(session).map(|at| &self.all[at])
    }

    pub(super) fn held_mut(&mut self, session: Uuid) -> Option<&mut Queue> {
        self.held_at(session).map(|at| &mut self.all[at])
    }

    /// Where `entry`, of `work`, is in a queue of `profile`'s: still to come,
    /// or what it plays, or last played (a reload names it again). By the
    /// work where the entry's id is no longer known, in the queue `replaces`
    /// holds or held. With the last session that held the queue.
    pub(crate) fn turn_of(
        &self,
        profile: Uuid,
        entry: Uuid,
        work: Uuid,
        replaces: Option<Uuid>,
    ) -> Option<(Turn, Uuid)> {
        fn shown(q: &Queue) -> impl Iterator<Item = &Entry> {
            q.source.iter().flat_map(|s| &s.shown)
        }
        let mine = || self.all.iter().filter(|q| q.profile == profile);
        let (turn, queue) = mine()
            .find(|q| q.next.iter().chain(shown(q)).any(|e| e.id == entry))
            .map(|q| (Turn::ToCome, q))
            .or_else(|| {
                let named = |q: &&Queue| replaces.is_some_and(|s| q.session == Some(s) || q.before.contains(&s));
                let queue = mine().find(named)?;
                if queue.now.as_ref().is_some_and(|now| now.work == work) {
                    return Some((Turn::Played, queue));
                }
                shown(queue).any(|e| e.work == work).then_some((Turn::ToCome, queue))
            })?;
        Some((turn, queue.session.or_else(|| queue.before.last().copied())?))
    }
}
