//! A queue moving to an app that keeps its own (playback.md#the-queue):
//! what it's sent of it, and the queue here gone once it has been.

use std::time::Duration;

use uuid::Uuid;

use super::{ADD_AT_MOST, HeldBy, KEPT_FOR, Queue, QueueError, Queues};
use crate::sessions::Playback;

/// What a queue has after the title playing, for the app that title moves
/// to; [`Playback::queue_moved`] once the app was sent it.
#[derive(Debug)]
pub struct Moving {
    /// Up next, then what follows in the list it's played from, in order.
    pub works: Vec<Uuid>,
    /// The queue's key, and its version as this was read.
    key: u64,
    version: u64,
}

impl Queue {
    /// Whether `session` holds it, or held it last and left it within
    /// [`KEPT_FOR`].
    pub(super) fn is_of(&self, session: Uuid, now: Duration) -> bool {
        let kept = self.left.is_some_and(|left| now.saturating_sub(left) < KEPT_FOR);
        self.session == Some(session) || (self.session.is_none() && self.before.last() == Some(&session) && kept)
    }
}

impl Queues {
    /// Where the queue its device left last is, of those `takes`.
    pub(super) fn left_last(&self, takes: impl Fn(&Queue) -> bool) -> Option<usize> {
        let left = self.all.iter().enumerate().filter(|(_, q)| q.session.is_none() && takes(q));
        left.max_by_key(|(_, q)| q.left).map(|(at, _)| at)
    }
}

impl Playback {
    /// What goes with `work`, which `session` plays or played last, to an
    /// app of `profile`'s that keeps its own queue: as `profile` sees it
    /// now, [`ADD_AT_MOST`] at most. A show's next episodes are left for the
    /// app to find. `None` where that queue isn't the profile's to take, or
    /// waits behind an extra.
    pub async fn queue_moving(&self, session: Uuid, profile: Uuid, work: Uuid) -> Result<Option<Moving>, QueueError> {
        let (access, source, mut works, mut skipped, moving) = {
            let state = self.queues();
            let now = self.now_elapsed();
            let Some(queue) = state.queues.all.iter().find(|q| {
                q.is_of(session, now)
                    && q.profile == profile
                    && q.held_by == HeldBy::Server
                    && !q.after_extra
                    && q.now.as_ref().is_some_and(|now| now.work == work)
            }) else {
                return Ok(None);
            };
            let works: Vec<Uuid> = queue.visible(&queue.next).map(|e| e.work).collect();
            let skipped: Vec<Uuid> = queue.next.iter().filter(|e| !e.passed).map(|e| e.work).collect();
            let moving = Moving { works: Vec::new(), key: queue.key, version: queue.version };
            let source = queue.source.clone().filter(|source| source.kind.is_list());
            (queue.access.clone(), source, works, skipped, moving)
        };
        let room = ADD_AT_MOST.saturating_sub(works.len());
        if let Some(source) = source.filter(|_| room > 0) {
            let access = self.queue_access(profile, access).await?;
            if !matches!(source.last, Some((last, Some(_))) if last == work) {
                skipped.push(work);
            }
            let rest = self.source_next(profile, &access, &source, &skipped, room).await?;
            works.extend(rest.into_iter().map(|(_, title)| title.id));
        }
        works.truncate(ADD_AT_MOST);
        Ok(Some(Moving { works, ..moving }))
    }

    /// The app took `moving` with the title: the device it came from doesn't
    /// carry it on, unless its queue changed or something took it meanwhile.
    pub fn queue_moved(&self, moving: &Moving) {
        let mut state = self.queues();
        state.queues.all.retain(|q| q.key != moving.key || q.version != moving.version || q.session.is_some());
    }
}
