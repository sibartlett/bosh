//! Titles added to a queue, and those taken out put back where they were
//! (Undo).

use std::collections::HashSet;

use uuid::Uuid;

use super::{At, Changer, Entry, QueueError, QueueView};
use crate::sessions::Playback;

/// Where an entry was in Up next, by those it was between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// The entry before it; `None`, it was first.
    pub after: Option<Uuid>,
    /// The entry after it; `None`, it was last.
    pub before: Option<Uuid>,
}

impl Place {
    /// Where that is among `next` now: after the one it followed, else, that
    /// one gone (played, say), before the one that followed it. With both
    /// gone, at the end.
    pub(super) fn among(self, next: &[Entry]) -> usize {
        let at = |id: Uuid| next.iter().position(|e| e.id == id);
        match self.after {
            None => 0,
            Some(after) => at(after).map(|a| a + 1).or_else(|| self.before.and_then(at)).unwrap_or(next.len()),
        }
    }
}

/// Titles taken out of a queue, for [`Playback::queue_put_back`].
#[derive(Debug, Clone, Default)]
pub struct TakenOut {
    /// The places, among those put back, of the ones that were a list's
    /// ([`Entry::from_list`]).
    pub from_list: HashSet<usize>,
    /// The queue's version they were taken out of; `None` where it isn't
    /// known, and a list's are put back whatever was played since.
    pub version: Option<u64>,
}

impl Playback {
    /// Adds `works` to `session`'s queue (Play next or Add to queue), by
    /// `changer`, the session's own profile: each checked against the
    /// session's profile, whoever adds it.
    pub async fn queue_add(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
        at: At,
    ) -> Result<QueueView, QueueError> {
        self.queue_put_back(session, changer, works, at, &TakenOut::default()).await
    }

    /// As [`Playback::queue_add`], of titles taken out before (Undo): a
    /// list's are the list's again, unless another list was played since,
    /// which would have taken their place too. With nothing else to put
    /// back, that answers [`QueueError::Conflict`] with the queue.
    pub async fn queue_put_back(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
        at: At,
        taken: &TakenOut,
    ) -> Result<QueueView, QueueError> {
        let (profile, access, group) = self.queue_change_start(session, changer, true)?;
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_to_add(profile, &access, &group, works).await?;
        let Changer::Own { device } = changer else { return Err(QueueError::NotAllowed) };
        let mut added = self.entries_of(&titles, profile, device);
        for (place, entry) in added.iter_mut().enumerate() {
            // A film or an episode, as an entry is, stands where it was named.
            entry.from_list = taken.from_list.contains(&place) && works.get(place) == Some(&entry.work);
            // Where a person had it, it stays, though a file the list plays holds it too.
            entry.unplaced = entry.from_list && !matches!(at, At::Back(_));
        }
        let changed = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, true)?;
            // Membership may have changed while the catalog was read.
            if queue.group != group {
                return Err(QueueError::NotFound);
            }
            let late = taken.version.is_some_and(|version| version < queue.listed);
            if late && !added.is_empty() && added.iter().all(|e| e.from_list) {
                None
            } else {
                added.retain(|e| !(late && e.from_list));
                Some(queue.put(added, Some(at))?.is_some())
            }
        };
        match changed {
            Some(true) => self.queue_changed(session),
            Some(false) => {}
            None => return Err(QueueError::Conflict(Box::new(self.queue_within(session, Some(access)).await?))),
        }
        self.queue_within(session, Some(access)).await
    }
}
