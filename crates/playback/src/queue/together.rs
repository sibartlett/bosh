//! A shared queue stays with the group id through a skip, a track
//! change, and the departure of its first device.

use super::{Access, EntryKind, Playback, QueueError, QueueKind, SourceRef, Takeover};
use crate::Who;
use uuid::Uuid;

pub struct GroupPlay {
    takeover: Takeover,
    pub position: i64,
    pub duration: Option<i64>,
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
    ) -> Result<GroupPlay, QueueError> {
        let work = self.inner_catalog().work_to_play(&access, work).await?.ok_or(QueueError::NotFound)?;
        let copy = work.copies.iter().find(|c| c.reachable()).ok_or(QueueError::NotFound)?;
        if !matches!(work.kind.as_str(), "movie" | "episode" | "extra" | "video") {
            return Err(QueueError::NotQueueable);
        }
        let duration = copy.duration.filter(|d| *d > 0);
        let position = self.start_at(who, &work, copy, duration, start).await.map_err(|_| QueueError::NotFound)?;
        let from = match source {
            Some(source) => Some(self.source_title(who.profile, &access, source).await.ok_or(QueueError::NotFound)?),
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
            anew: position == 0,
            from_sessions: vec![],
            waited_for: None,
        };
        Ok(GroupPlay { takeover, position, duration })
    }

    /// Take the first player's queue, or consume exactly the entry that
    /// was checked. Concurrent skips and edits cannot consume another.
    pub fn start_group_queue(&self, play: GroupPlay, next: Option<(Uuid, u64, bool)>) -> bool {
        let mut take = play.takeover;
        let group = take.session;
        if next.is_none() {
            take.from_sessions.extend(self.live_session(take.profile, take.device));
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
        state.queues.take_over(take, self.now_elapsed(), || self.new_id());
        if let Some(queue) = state.queues.of_mut(group) {
            queue.shared = true;
            queue.before.clear();
        }
        true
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
        state.queues.left(group, self.now_elapsed());
    }
}
