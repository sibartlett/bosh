//! A file that holds several episodes plays them all at once, so a queue
//! that would come to another of them right after it passes over that one
//! (playback.md#the-queue).
//!
//! An episode can have a file of its own beside the one it shares, and which
//! of them plays is chosen as it's played. Before then a title is passed over
//! only where every file the profile sees of the one before it holds it too
//! ([`Together`]); once a title plays, by the file that does
//! ([`Queue::passes_over`], [`Source::last_with`](super::Source)).

use std::collections::{HashMap, HashSet};

use catalog::{Access, QueueTitle};
use uuid::Uuid;

use super::{HeldBy, Queue, QueueError};
use crate::sessions::Playback;

/// The works that play with each of some others, whichever of its files does
/// ([`catalog::Catalog::always_play_with`]).
type Together = HashMap<Uuid, Vec<Uuid>>;

/// Goes through titles in an order someone chose, or a show's.
pub(super) struct InTurn {
    /// The works in the file of the last title that plays.
    last: Vec<Uuid>,
}

impl InTurn {
    /// After a title whose file holds `last` too.
    pub(super) fn after(last: Vec<Uuid>) -> Self {
        Self { last }
    }

    /// Whether `work`, come to next, plays: not when it's in the file of the
    /// one before it.
    pub(super) fn plays(&mut self, together: &Together, work: Uuid) -> bool {
        if self.last.contains(&work) {
            return false;
        }
        self.last = together.get(&work).cloned().unwrap_or_default();
        true
    }
}

/// The titles of `works`, in an order nobody chose, that play with another of
/// them, wherever that is; of two that always play together, the first stays.
fn with_another(together: &Together, works: &[Uuid]) -> HashSet<Uuid> {
    let mut first: HashMap<Uuid, usize> = HashMap::new();
    for (at, work) in works.iter().enumerate() {
        first.entry(*work).or_insert(at);
    }
    let holds = |work: &Uuid, other: &Uuid| together.get(work).is_some_and(|with| with.contains(other));
    let mut gone = HashSet::new();
    for (work, at) in &first {
        for held in together.get(work).into_iter().flatten() {
            if first.get(held).is_some_and(|theirs| at < theirs || !holds(held, work)) {
                gone.insert(*held);
            }
        }
    }
    gone
}

impl Queue {
    /// What it plays now is in a file with `with`. The file's others are
    /// passed over where they come right after it, there or first of all,
    /// and wherever nobody chose to put them; one the profile no longer sees
    /// stands between nothing. An app's own list stays as the app has it.
    pub(super) fn passes_over(&mut self, with: Vec<Uuid>) {
        let server = self.held_by == HeldBy::Server;
        for entry in &mut self.next {
            entry.passed = server && entry.unplaced && with.contains(&entry.work);
        }
        let after = self.next.iter().position(|e| Some(e.id) == self.after);
        for from in [after, Some(0)].into_iter().flatten().filter(|_| server) {
            for entry in &mut self.next[from..] {
                if with.contains(&entry.work) {
                    entry.passed = true;
                } else if !self.hidden.contains(&entry.work) {
                    break;
                }
            }
        }
        self.with = with;
    }
}

impl Playback {
    /// The other works in the file `copy` is of. None where they can't be
    /// read: they're then played too.
    pub(crate) async fn in_file_of(&self, copy: Uuid) -> Vec<Uuid> {
        self.inner_catalog().in_file_of(copy).await.unwrap_or_else(|err| {
            tracing::warn!(%copy, "what else a copy's file holds can't be read: {err}");
            Vec::new()
        })
    }

    /// `titles` without those that play with another of them: `shuffled`,
    /// wherever they come; else right after it.
    pub(super) async fn each_file_once(
        &self,
        access: &Access,
        titles: Vec<QueueTitle>,
        shuffled: bool,
    ) -> Result<Vec<QueueTitle>, QueueError> {
        if titles.len() < 2 {
            return Ok(titles);
        }
        let works: Vec<Uuid> = titles.iter().map(|t| t.id).collect();
        let together = self.inner_catalog().always_play_with(access, &works).await?;
        if together.is_empty() {
            return Ok(titles);
        }
        if shuffled {
            let gone = with_another(&together, &works);
            return Ok(titles.into_iter().filter(|t| !gone.contains(&t.id)).collect());
        }
        let mut turn = InTurn::after(Vec::new());
        Ok(titles.into_iter().filter(|t| turn.plays(&together, t.id)).collect())
    }

    /// Takes out of `titles`, put right after what `session` plays now, those
    /// in the file it plays: `shuffled`, wherever they come; else the first.
    pub(super) fn without_playing(&self, session: Uuid, titles: &mut Vec<QueueTitle>, shuffled: bool) {
        if let Some(queue) = self.queues().queues.held(session) {
            let mut right_after = true;
            titles.retain(|t| {
                let held = queue.with.contains(&t.id);
                right_after &= held;
                !(held && (shuffled || right_after))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Uuid = Uuid::from_u128(1);
    const B: Uuid = Uuid::from_u128(2);
    const C: Uuid = Uuid::from_u128(3);
    const FILM: Uuid = Uuid::from_u128(4);

    /// `works` as they'd play in order, and shuffled into that order.
    fn once(together: &Together, works: &[Uuid]) -> (Vec<Uuid>, Vec<Uuid>) {
        let mut turn = InTurn::after(Vec::new());
        let in_turn = works.iter().copied().filter(|w| turn.plays(together, *w)).collect();
        let gone = with_another(together, works);
        (in_turn, works.iter().copied().filter(|w| !gone.contains(w)).collect())
    }

    #[test]
    fn a_file_of_three_plays_once() {
        let all = HashMap::from([(A, vec![B, C]), (B, vec![A, C]), (C, vec![A, B])]);
        assert_eq!(once(&all, &[A, B, C, FILM]), (vec![A, FILM], vec![A, FILM]));
        assert_eq!(once(&all, &[C, A, FILM, B]), (vec![C, FILM, B], vec![C, FILM]));
        // One put in twice plays twice.
        assert_eq!(once(&all, &[A, A, B]), (vec![A, A], vec![A, A]));
        assert_eq!(once(&all, &[B, FILM, A, B]), (vec![B, FILM, A], vec![B, FILM, B]));
    }

    #[test]
    fn one_with_a_file_of_its_own_goes_with_the_one_that_holds_it() {
        // B has its own file too, so whether A plays with it isn't known.
        let one_way = HashMap::from([(A, vec![B])]);
        assert_eq!(once(&one_way, &[A, B, FILM]), (vec![A, FILM], vec![A, FILM]));
        assert_eq!(once(&one_way, &[B, A, FILM]), (vec![B, A, FILM], vec![A, FILM]));
    }
}
