//! Changes to what profiles may play, as a play starting meets them
//! (accounts.md#limits): a profile's limits saved, a work's rating or labels
//! written, the server's country changed. A play reads its profile's limits,
//! then holds its session, replacing the device's; a change that may touch
//! it, made or still being made in between, has it read them again first,
//! so a play the change refuses ends nothing.
//!
//! Each change is told twice: as it starts, before anything is written
//! ([`crate::Playback::limits_changing`]), and as it ends, when the
//! [`LimitsChanging`] it gave is dropped. One still being made counts as
//! made, so there's no moment between the write and the telling when a
//! play holds on limits read before it.

use std::collections::VecDeque;

use uuid::Uuid;

/// The changes kept to compare plays starting against. A play that read
/// its limits before the oldest kept reads them again, whatever changed.
const KEPT: usize = 256;

/// What a change to limits or ratings may touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitsChange {
    /// Every profile's plays: a match fixed (which may write works alike
    /// and merge into another), the server's country or time zone.
    Everything,
    /// These profiles' plays: their own limits, or their account's main
    /// profile's.
    Profiles(Vec<Uuid>),
    /// Plays of works in these libraries: ratings or labels written there
    /// (a match, a refresh, a scan, an edit).
    Libraries(Vec<Uuid>),
}

impl LimitsChange {
    /// Whether it may change what `profile` may play of a work in
    /// `libraries` (`None`: not known, so any).
    pub(crate) fn touches(&self, profile: Uuid, libraries: Option<&[Uuid]>) -> bool {
        match self {
            Self::Everything => true,
            Self::Profiles(profiles) => profiles.contains(&profile),
            Self::Libraries(changed) => libraries.is_none_or(|l| l.iter().any(|l| changed.contains(l))),
        }
    }

    /// Whether it may change what `profile` plays, in any library.
    pub fn touches_profile(&self, profile: Uuid) -> bool {
        self.touches(profile, None)
    }
}

/// The changes being made, and those made lately, in the order they were
/// told.
#[derive(Default)]
pub(crate) struct LimitsChanges {
    /// The next change's number: a play's mark of when it read its limits.
    next: u64,
    /// Those started and not yet ended, by number.
    changing: Vec<(u64, LimitsChange)>,
    /// Those ended, numbered as they ended, oldest first.
    done: VecDeque<(u64, LimitsChange)>,
    /// Changes numbered below this were let go.
    kept_from: u64,
}

impl LimitsChanges {
    /// Now, as a play reading its limits marks it.
    pub(crate) fn mark(&self) -> u64 {
        self.next
    }

    pub(crate) fn start(&mut self, change: LimitsChange) -> u64 {
        let id = self.next;
        self.next += 1;
        self.changing.push((id, change));
        id
    }

    pub(crate) fn end(&mut self, id: u64) {
        let Some(at) = self.changing.iter().position(|(c, _)| *c == id) else { return };
        let (_, change) = self.changing.swap_remove(at);
        let at = self.next;
        self.next += 1;
        self.done.push_back((at, change));
        while self.done.len() > KEPT {
            if let Some((gone, _)) = self.done.pop_front() {
                self.kept_from = gone + 1;
            }
        }
    }

    /// Whether a change that may touch `profile`'s play of a work in
    /// `libraries` was made since `mark`, or is being made.
    pub(crate) fn since(&self, mark: u64, profile: Uuid, libraries: Option<&[Uuid]>) -> bool {
        mark < self.kept_from
            || self.changing(profile, libraries)
            || self.done.iter().rev().take_while(|(at, _)| *at >= mark).any(|(_, c)| c.touches(profile, libraries))
    }

    /// Whether a change that may touch `profile`'s play of a work in
    /// `libraries` is being made now.
    pub(crate) fn changing(&self, profile: Uuid, libraries: Option<&[Uuid]>) -> bool {
        self.changing.iter().any(|(_, c)| c.touches(profile, libraries))
    }
}

/// A change to limits or ratings being made: ended, and told as made,
/// once it's dropped ([`crate::Playback::limits_changing`]).
#[must_use = "the change ends as this is dropped"]
pub struct LimitsChanging {
    pub(crate) playback: crate::Playback,
    pub(crate) id: u64,
    pub(crate) change: LimitsChange,
}

impl LimitsChanging {
    /// What it may touch.
    pub fn change(&self) -> &LimitsChange {
        &self.change
    }
}

impl Drop for LimitsChanging {
    fn drop(&mut self) {
        self.playback.limits_changed_now(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAM: Uuid = Uuid::from_u128(1);
    const PRIYA: Uuid = Uuid::from_u128(2);
    const FILMS: Uuid = Uuid::from_u128(10);
    const SHOWS: Uuid = Uuid::from_u128(11);

    #[test]
    fn a_change_touches_only_the_plays_it_may_change() {
        let mut changes = LimitsChanges::default();
        let mark = changes.mark();
        assert!(!changes.since(mark, SAM, Some(&[FILMS])));
        let id = changes.start(LimitsChange::Profiles(vec![PRIYA]));
        assert!(changes.since(mark, PRIYA, Some(&[FILMS])), "one being made counts");
        assert!(!changes.since(mark, SAM, Some(&[FILMS])), "another profile's limits");
        changes.end(id);
        assert!(changes.since(mark, PRIYA, None));
        assert!(!changes.since(changes.mark(), PRIYA, None), "read again since");

        let mark = changes.mark();
        let id = changes.start(LimitsChange::Libraries(vec![SHOWS]));
        changes.end(id);
        assert!(!changes.since(mark, SAM, Some(&[FILMS])), "another library's ratings");
        assert!(changes.since(mark, SAM, Some(&[FILMS, SHOWS])));
        assert!(changes.since(mark, SAM, None), "a work whose libraries aren't known");
        let id = changes.start(LimitsChange::Everything);
        changes.end(id);
        assert!(changes.since(mark, SAM, Some(&[FILMS])));
    }

    #[test]
    fn a_play_that_read_before_the_oldest_kept_reads_again() {
        let mut changes = LimitsChanges::default();
        let mark = changes.mark();
        for _ in 0..=KEPT {
            let id = changes.start(LimitsChange::Profiles(vec![PRIYA]));
            changes.end(id);
        }
        assert!(changes.since(mark, SAM, None), "what it read may have changed with those let go");
        assert!(!changes.since(changes.mark(), SAM, None));
    }

    #[test]
    fn a_change_started_before_the_read_and_ended_after_counts() {
        let mut changes = LimitsChanges::default();
        let id = changes.start(LimitsChange::Everything);
        let mark = changes.mark();
        assert!(changes.since(mark, SAM, None), "still being made");
        changes.end(id);
        assert!(changes.since(mark, SAM, None), "ended after the read");
    }
}
