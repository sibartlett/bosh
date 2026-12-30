//! A shared queue stays with the group id through a skip, a track
//! change, and the departure of its first device.

use super::{Access, EntryKind, Playback, QueueKind, SourceRef, Takeover};
use crate::{PlayError, Unplayable, Who};
use uuid::Uuid;

pub struct GroupPlay {
    takeover: Takeover,
    pub position: i64,
    pub resume: bool,
    pub copy: Uuid,
    pub duration: Option<i64>,
}

impl super::Queue {
    /// Leave the waiting players the current title without copying the
    /// departing players' list, which can contain hundreds of entries.
    fn without_up_next(&mut self) -> Self {
        let next = std::mem::take(&mut self.next);
        let source = self.source.take();
        let mut separate = self.clone();
        self.next = next;
        self.source = source;
        separate.after = None;
        separate.run = 0;
        separate.changed();
        separate
    }
}

impl super::Queues {
    pub(crate) fn occurrence(&self, id: Uuid, work: Uuid) -> Option<Uuid> {
        let queue = self.of(id)?;
        let entry = queue.now.as_ref()?;
        (queue.held_by == super::HeldBy::Server
            && queue.kind == QueueKind::Video
            && !queue.staged
            && entry.work == work
            && !self.waiting.iter().any(|(t, _)| t.from_sessions.contains(&id)))
        .then_some(entry.id)
    }

    pub(crate) fn move_play(&mut self, from: Uuid, to: Uuid, who: Who, shared: bool) -> bool {
        let Some(queue) = self.of_mut(from) else { return false };
        if queue.profile != who.profile || queue.device != who.device || queue.shared == shared {
            return false;
        }
        queue.session = Some(to);
        queue.shared = shared;
        queue.before.clear();
        queue.group.clear();
        true
    }

    pub(super) fn prepare_group(&mut self, mut take: Takeover, source: Uuid, now: std::time::Duration) {
        take.anew &= self.of(source).and_then(|q| q.now.as_ref()).is_none_or(|entry| entry.work != take.work);
        take.from_sessions.push(source);
        self.take_over_once_it_plays(take, now);
    }

    pub(crate) fn claims_queue(&self, group: Uuid) -> bool {
        self.waiting.iter().any(|(take, _)| take.session == group && !take.from_sessions.is_empty())
    }

    pub(crate) fn waiting_for(&self, group: Uuid, source: Uuid) -> bool {
        self.waiting.iter().any(|(take, _)| take.session == group && take.from_sessions.contains(&source))
    }

    pub(crate) fn owned_by(&self, group: Uuid, who: Who) -> bool {
        self.of(group).is_some_and(|q| q.profile == who.profile && q.device == who.device)
    }

    pub(crate) fn group_owner(&self, group: Uuid) -> Option<Uuid> {
        self.of(group)
            .filter(|q| q.shared)
            .map(|q| q.profile)
            .or_else(|| self.waiting.iter().find(|(t, _)| t.session == group).map(|(t, _)| t.profile))
    }

    pub(crate) fn confirmed_device(&mut self, group: Uuid, who: Who) {
        if let Some((take, _)) = self
            .waiting
            .iter_mut()
            .find(|(t, _)| t.session == group && t.profile == who.profile && t.device == who.device)
        {
            take.pick_up_device = true;
        }
    }

    fn share(&mut self, group: Uuid, profiles: Vec<Uuid>) {
        if let Some(queue) = self.of_mut(group) {
            queue.shared = true;
            queue.before.clear();
            queue.group = profiles.into_iter().filter(|p| *p != queue.profile).collect();
            queue.group.sort_unstable();
            queue.group.dedup();
        }
    }

    pub(crate) fn end_groups(&mut self, now: std::time::Duration) {
        for queue in self.all.iter_mut().filter(|q| q.shared) {
            queue.shared = false;
            queue.group.clear();
            queue.let_go();
            queue.left = Some(now);
            queue.stamp = 0;
        }
        self.waiting.clear();
    }

    fn release_group(&mut self, group: Uuid, now: std::time::Duration, pinned: bool) {
        // Only a live queue needs pinning. An unplayed takeover
        // otherwise remains in the waiting list after its group ends.
        if pinned && self.of(group).is_some() {
            return;
        }
        if let Some(queue) = self.of_mut(group) {
            queue.shared = false;
            queue.group.clear();
        }
        self.left(group, now);
    }
}

impl crate::sessions::State {
    fn share_queue(&mut self, group: Uuid) {
        let profiles = self.profiles(group);
        self.queues.share(group, profiles);
    }

    pub(crate) fn separate_queue(&mut self, group: Uuid, new_id: impl Fn() -> Uuid) {
        if let Some((take, _)) = self.queues.waiting.iter_mut().find(|(t, _)| t.session == group) {
            take.from_sessions.clear();
            take.waited_for = None;
        }
        self.activate_queue(group, new_id);
    }

    pub(crate) fn activate_queue(&mut self, group: Uuid, new_id: impl Fn() -> Uuid) {
        // A peer can start before the first device. Leave that
        // device's idle list pending until it starts or withdraws.
        if self.queues.waiting.iter().any(|(t, at)| {
            t.session == group
                && !t.pick_up_device
                && self.members(group).any(|who| who.device == t.device && who.profile == t.profile)
                && self.queues.named(t, *at).is_none()
                && self.queues.device_queue(t, *at).is_some()
        }) {
            return;
        }
        if self.group_active(group) && self.queues.plays(group, new_id) {
            self.share_queue(group);
        }
    }
}

impl Playback {
    /// Makes `session`'s queue a synchronized session's: the
    /// group's queue is the one its first player had, and a title is added
    /// only if every one of `others`, the group's other profiles, sees it.
    pub fn set_queue_group(&self, session: Uuid, others: Vec<Uuid>) {
        self.queues().queues.share(session, others);
    }

    /// Read the first player's title and source before committing a
    /// selection. No queue changes until the devices have been checked.
    pub async fn group_play(
        &self,
        group: Uuid,
        who: Who,
        work: Uuid,
        access: Access,
        start: Option<i64>,
        source: Option<SourceRef>,
    ) -> Result<GroupPlay, PlayError> {
        let work = self.inner_catalog().work_to_play(&access, work).await?.ok_or(PlayError::NotFound)?;
        let copy = work.copies.iter().find(|c| c.reachable()).ok_or(PlayError::Unavailable(Unplayable::Offline))?;
        if !matches!(work.kind.as_str(), "movie" | "episode" | "extra" | "video") {
            return Err(PlayError::NotFound);
        }
        let duration = copy.duration.filter(|d| *d > 0);
        let start = if start.is_none() && work.kind == "episode" && self.group_queue_version(group).is_some() {
            self.flush_group(group, who.profile).await;
            self.inner_catalog().begins_in_turn(&access, who.profile, work.id).await?.then_some(0)
        } else {
            start
        };
        let position = self.start_at(who, &work, copy, duration, start).await?;
        let from = match source {
            Some(source) => Some(self.source_title(who.profile, &access, source).await.ok_or(PlayError::NotFound)?),
            None if work.kind == "episode" => self.own_show(who.profile, &access, work.id).await,
            None => None,
        };
        let takeover = Takeover {
            session: group,
            profile: who.profile,
            device: who.device,
            kind: QueueKind::Video,
            work: work.id,
            with: self.in_file_of(copy.id).await,
            entry_kind: if work.kind == "episode" { EntryKind::Episode } else { EntryKind::Film },
            title: work.title,
            duration_ms: duration,
            access,
            entry: None,
            from,
            autoplayed: false,
            app: false,
            extra: work.kind == "extra",
            at_ms: self.wall_ms(),
            anew: position < catalog::RESUME_AFTER_MS,
            from_sessions: vec![],
            waited_for: None,
            pick_up_device: false,
        };
        Ok(GroupPlay { takeover, position, duration, resume: start.is_none(), copy: copy.id })
    }

    pub fn prepare_group_queue(&self, play: GroupPlay) {
        let take = play.takeover;
        let group = take.session;
        let owner = Who { profile: take.profile, device: take.device };
        let now = self.now_elapsed();
        let mut state = self.queues();
        if let Some(source) = self.stage_move(&mut state, group, owner, now) {
            state.queues.prepare_group(take, source, now);
        } else if state.awaiting_transfer(group) || state.queues.device_queue(&take, now).is_some() {
            // A failed selection must leave the device's own list intact.
            state.queues.take_over_once_it_plays(take, now);
        } else {
            state.queues.take_over(take, now, || self.new_id());
            state.share_queue(group);
        }
    }

    /// Consume exactly the entry that was checked. Concurrent skips and
    /// edits cannot consume another.
    pub fn advance_group_queue(&self, play: GroupPlay, entry: Uuid, version: u64, automatic: bool) -> bool {
        let mut take = play.takeover;
        let group = take.session;
        let mut state = self.queues();
        let Some(queue) = state.queues.of(group) else { return false };
        let first = queue.visible(&queue.next).next().or_else(|| queue.source.as_ref()?.shown.first());
        if queue.version != version || first.is_none_or(|e| e.id != entry || e.work != take.work) {
            return false;
        }
        take.from_sessions.push(group);
        take.entry = Some(entry);
        take.autoplayed = automatic;
        state.queues.take_over(take, self.now_elapsed(), || self.new_id());
        state.share_queue(group);
        true
    }

    pub fn settle_group_moves(&self) {
        let mut state = self.queues();
        // A withdrawal can leave a peer already playing, with no
        // further first sample to activate its separate queue.
        let started: Vec<_> = state
            .queues
            .waiting
            .iter()
            .map(|(t, _)| t.session)
            .filter(|&g| !state.awaiting_transfer(g) && state.group_started(g))
            .collect();
        for group in started {
            state.activate_queue(group, || self.new_id());
        }
        while let Some((transfer, winner)) = state.resolved(self.now_elapsed()) {
            // Activate the winner first, before any other destination
            // can pick up a queue the device left.
            if let Some(group) = winner {
                transfer.mark_inherited(&mut state, group);
                // A late joiner still preparing at the source can start
                // there, but has no claim on the departing players' list.
                let waiting = state.group_active(transfer.source);
                let separate = state.queues.of_mut(transfer.source).and_then(|queue| {
                    let separate = waiting.then(|| queue.without_up_next());
                    queue.shared = false;
                    separate
                });
                // Move the original before reusing its group id.
                state.activate_queue(group, || self.new_id());
                if let Some(mut queue) = separate {
                    queue.key = state.queues.new_key();
                    state.queues.all.push(queue);
                }
            }
            for &group in transfer.destinations() {
                if state.queues.waiting_for(group, transfer.source) || !state.awaiting_transfer(group) {
                    state.separate_queue(group, || self.new_id());
                }
            }
            if !state.group_active(transfer.source) && state.queues.of(transfer.source).is_some_and(|q| q.shared) {
                state.queues.release_group(transfer.source, self.now_elapsed(), false);
            }
        }
    }

    /// The first ready player's actual copy can differ from the provisional
    /// one. Update both the shared file and any pending handoff.
    pub fn group_copy(&self, group: Uuid, duration: Option<i64>, with: Option<Vec<Uuid>>) {
        let mut state = self.queues();
        if let Some(queue) = state.queues.of_mut(group) {
            if let Some(now) = queue.now.as_mut() {
                now.duration_ms = duration;
                if let Some(with) = &with
                    && let Some(source) = queue.source.as_mut().filter(|s| s.last.is_some_and(|(id, _)| id == now.work))
                {
                    source.last_with.clone_from(with);
                }
            }
            if let Some(with) = with {
                queue.passes_over(with);
            }
            queue.changed();
        } else if let Some((take, _)) = state.queues.waiting.iter_mut().find(|(t, _)| t.session == group) {
            take.duration_ms = duration;
            if let Some(with) = with {
                take.with = with;
            }
        }
    }

    pub fn group_queue_version(&self, group: Uuid) -> Option<u64> {
        self.queues().queues.of(group).filter(|q| q.shared).map(|q| q.version)
    }

    pub fn end_group_queue(&self, group: Uuid) {
        let mut state = self.queues();
        // Pin the queue during a release at capacity. It cannot be
        // picked up by another play on the device while the move waits.
        let pinned = state.transfers.iter().any(|t| t.source == group);
        state.queues.release_group(group, self.now_elapsed(), pinned);
        drop(state);
        self.settle_group_moves();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Queues, tests::takeover};
    use std::time::Duration;

    #[test]
    fn a_move_keeps_only_a_live_queue_pinned_after_the_group_ends() {
        let mut queues = Queues::default();
        let take = takeover(1, 2, 3);
        let group = take.session;
        queues.take_over_once_it_plays(take, Duration::ZERO);
        queues.release_group(group, Duration::ZERO, true);
        assert!(queues.waiting.is_empty());
    }
}
