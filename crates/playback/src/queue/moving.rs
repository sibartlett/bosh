//! A queue moving to an app that keeps its own (playback.md#the-queue):
//! what it's sent of it, and the queue here gone once it has been.

use std::time::Duration;

use uuid::Uuid;

use super::{ADD_AT_MOST, HeldBy, KEPT_FOR, Queue, QueueError, Queues, Takeover};
use crate::sessions::Playback;

/// What a queue has after the title playing, for the app that title moves
/// to; [`Playback::queue_moved`] once the app plays it.
#[derive(Debug)]
pub struct Moving {
    /// Up next, then what follows in the list it's played from, in order.
    pub works: Vec<Uuid>,
    /// The title playing.
    pub with: Uuid,
    /// Up next has more than the app is sent.
    more: bool,
    /// The queue's key, and its version as this was read.
    key: u64,
    version: u64,
}

impl Queue {
    /// Whether it was left within [`KEPT_FOR`].
    pub(super) fn kept(&self, now: Duration) -> bool {
        self.left.is_some_and(|left| now.saturating_sub(left) < KEPT_FOR)
    }

    /// Whether anything is to follow what plays.
    pub(super) fn holds_any(&self) -> bool {
        !self.next.is_empty() || self.source.is_some()
    }

    /// What's left out of what follows in its source: Up next's titles, and
    /// what the file playing holds unless it's of the source's own at a
    /// known place (a title in a playlist twice).
    pub(super) fn passed_over(&self) -> Vec<Uuid> {
        let next = self.next.iter().filter(|e| !e.passed).map(|e| e.work);
        let playing = self.now.as_ref().map(|now| now.work);
        let last = self.source.as_ref().and_then(|source| source.last);
        let placed = matches!(last, Some((work, Some(_))) if playing == Some(work));
        let playing = playing.into_iter().chain(self.with.iter().copied()).filter(|_| !placed);
        next.chain(playing).collect()
    }

    /// Whether `session` holds it, or held it last and left it within
    /// [`KEPT_FOR`].
    pub(super) fn is_of(&self, session: Uuid, now: Duration) -> bool {
        self.session == Some(session)
            || (self.session.is_none() && self.before.last() == Some(&session) && self.kept(now))
    }
}

impl Queues {
    /// Where the queue `takeover` names is: the first of its
    /// `from_sessions` with one it may take.
    pub(super) fn named(&self, takeover: &Takeover, now: Duration) -> Option<usize> {
        takeover
            .from_sessions
            .iter()
            .find_map(|s| self.all.iter().position(|q| q.is_of(*s, now) && takeover.may_take(q)))
    }

    pub(super) fn device_queue(&self, take: &Takeover, now: Duration) -> Option<usize> {
        self.left_last(|q| q.device == take.device && q.kept(now) && take.may_take(q))
    }

    /// Where the queue its device left last is, of those `takes` that hold
    /// something.
    pub(super) fn left_last(&self, takes: impl Fn(&Queue) -> bool) -> Option<usize> {
        let left = self.all.iter().enumerate().filter(|(_, q)| q.session.is_none() && q.holds_any() && takes(q));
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
        let (access, source, mut works, skipped, moving) = {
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
            let moving = Moving {
                works: Vec::new(),
                with: work,
                more: works.len() > ADD_AT_MOST,
                key: queue.key,
                version: queue.version,
            };
            let source = queue.source.clone().filter(|source| source.kind.is_list());
            (queue.access.clone(), source, works, queue.passed_over(), moving)
        };
        let room = ADD_AT_MOST.saturating_sub(works.len());
        if let Some(source) = source.filter(|_| room > 0) {
            let access = self.queue_access(profile, access).await?;
            let rest = self.source_next(profile, &access, &source, &skipped, room).await?;
            works.extend(rest.into_iter().map(|(_, title)| title.id));
        }
        works.truncate(ADD_AT_MOST);
        Ok(Some(Moving { works, ..moving }))
    }

    /// The app plays the title `moving` went with: the device it came from
    /// doesn't carry on what the app has, unless its queue changed or
    /// something took it meanwhile.
    pub fn queue_moved(&self, moving: &Moving) {
        self.queues().queues.all.retain_mut(|q| {
            let moved = q.key == moving.key && q.version == moving.version && q.session.is_none();
            if moved && moving.more {
                q.next.retain(|e| !moving.works.contains(&e.work));
            }
            !moved || moving.more
        });
    }
}
