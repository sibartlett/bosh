//! Where a session starts (playback.md#asking-to-play): where it was asked
//! to, else where the title was left.

use catalog::{CopyToPlay, WorkToPlay};

use super::{PlayError, PlayRequest, Playback, Who};
use crate::queue::Turn;

impl Playback {
    /// Where the session starts: where asked, else the resume point in
    /// this copy's edition; never past the end.
    pub(super) async fn start_at(
        &self,
        who: Who,
        work: &WorkToPlay,
        copy: &CopyToPlay,
        duration: Option<i64>,
        asked: Option<i64>,
    ) -> Result<i64, PlayError> {
        let start = match asked {
            Some(start) => start,
            None => self
                .inner
                .catalog
                .progress(who.profile, work.id, &copy.edition_key)
                .await?
                .map_or(0, |p| p.position_in(copy.id, duration)),
        };
        let start = start.max(0);
        Ok(match duration {
            Some(duration) if start >= duration => 0,
            _ => start,
        })
    }

    /// Whether `request`, for a queue's entry and naming no start, begins
    /// `work` from its start though it has a place, as its show's Play does
    /// ([`catalog::Catalog::begins_in_turn`]). One the queue played already
    /// and is asked for again (a reload) goes on, unless it was in its first
    /// minute, with no place of its own yet.
    pub(super) async fn begins_in_turn(
        &self,
        who: Who,
        work: &WorkToPlay,
        request: &PlayRequest,
    ) -> Result<bool, PlayError> {
        let Some(entry) = request.queued.entry else { return Ok(false) };
        if request.start_ms.is_some() || work.kind != "episode" {
            return Ok(false);
        }
        let turn = self.state().queues.turn_of(who.profile, entry, work.id, request.replaces);
        let Some((turn, last)) = turn else { return Ok(false) };
        // What the queue played last is written first, or waited for as it
        // ends: finished only now, it's what makes the place an old one.
        self.write(last).await;
        match turn {
            Turn::ToCome => Ok(self.inner.catalog.begins_in_turn(&request.limits.access, who.profile, work.id).await?),
            Turn::Played => Ok(self
                .state()
                .sessions
                .get(&last)
                .is_some_and(|s| s.work == work.id && s.position < catalog::RESUME_AFTER_MS)),
        }
    }
}
