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

impl super::Queues {
    pub(super) fn prepare_group(&mut self, mut take: Takeover, source: Uuid, now: std::time::Duration) {
        // Moving the same title near its start still continues that play.
        take.anew &= self.of(source).and_then(|q| q.now.as_ref()).is_none_or(|entry| entry.work != take.work);
        take.from_sessions.push(source);
        self.take_over_once_it_plays(take, now);
    }
}

impl Playback {
    /// Makes `session`'s queue a synchronized session's: the
    /// group's queue is the one its first player had, and a title is added
    /// only if every one of `others`, the group's other profiles, sees it.
    pub fn set_queue_group(&self, session: Uuid, others: Vec<Uuid>) {
        if let Some(queue) = self.queues().queues.of_mut(session) {
            let profile = queue.profile;
            queue.group = others.into_iter().filter(|p| *p != profile).collect();
            queue.group.sort_unstable();
            queue.group.dedup();
        }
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
        };
        Ok(GroupPlay { takeover, position, duration, resume: start.is_none(), copy: copy.id })
    }

    pub fn prepare_group_queue(&self, play: GroupPlay, source: Option<Uuid>) {
        if let Some(source) = source {
            let mut state = self.queues();
            state.transfers.insert(play.takeover.session, source);
            state.queues.prepare_group(play.takeover, source, self.now_elapsed());
        } else {
            self.start_group_queue(play, None);
        }
    }

    /// Take the first player's queue, or consume exactly the entry that
    /// was checked. Concurrent skips and edits cannot consume another.
    pub fn start_group_queue(&self, play: GroupPlay, next: Option<(Uuid, u64, bool)>) -> bool {
        let mut take = play.takeover;
        let group = take.session;
        if next.is_none()
            && let Some(previous) = self.live_session(take.profile, take.device)
        {
            take.anew &= !self.carries_work(previous, take.work);
            take.from_sessions.push(previous);
        }
        let mut state = self.queues();
        if let Some((entry, version, automatic)) = next {
            let Some(queue) = state.queues.of(group) else { return false };
            let first = queue.visible(&queue.next).next().or_else(|| queue.source.as_ref()?.shown.first());
            if queue.version != version || first.is_none_or(|e| e.id != entry || e.work != take.work) {
                return false;
            }
            take.from_sessions.push(group);
            take.entry = Some(entry);
            take.autoplayed = automatic;
        }
        if next.is_none() && !take.from_sessions.is_empty() {
            // Keep the live queue intact until a replacement actually plays.
            state.queues.take_over_once_it_plays(take, self.now_elapsed());
            return true;
        }
        state.queues.take_over(take, self.now_elapsed(), || self.new_id());
        if let Some(queue) = state.queues.of_mut(group) {
            queue.shared = true;
            queue.before.clear();
        }
        true
    }

    pub fn group_started(&self, group: Uuid, profiles: Vec<Uuid>, take_previous: bool) {
        let mut state = self.queues();
        if take_previous && let Some(source) = state.transfer(group) {
            if state.group_active(source) {
                return;
            }
            // The last departing player has committed its handoff. The
            // old coordinator may not have observed that departure yet.
            if let Some(queue) = state.queues.of_mut(source) {
                queue.shared = false;
            }
        }
        state.transfers.remove(&group);
        if !take_previous && let Some((take, _)) = state.queues.waiting.iter_mut().find(|(t, _)| t.session == group) {
            // The owner failed to join. Other devices can continue with
            // a queue of their own, leaving the live one untouched.
            take.from_sessions.clear();
            take.waited_for = None;
        }
        if state.queues.plays(group, || self.new_id())
            && let Some(queue) = state.queues.of_mut(group)
        {
            queue.shared = true;
            queue.before.clear();
            queue.group = profiles.into_iter().filter(|p| *p != queue.profile).collect();
            queue.group.sort_unstable();
            queue.group.dedup();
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
        if let Some(queue) = state.queues.of_mut(group) {
            queue.shared = false;
            queue.group.clear();
        }
        state.transfers.remove(&group);
        state.queues.left(group, self.now_elapsed());
    }
}
