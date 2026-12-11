//! Which waiting jobs start now: in the queue's order, each when what it
//! holds is free, with the best job waiting for a resource getting it first
//! ([overview.md](../../../specs/overview.md#work-and-the-scheduler)).

use std::collections::{HashMap, HashSet};

use crate::{Claim, Class};

/// A waiting job, as far as picking needs.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub class: Class,
    pub soon: bool,
    /// It waits to give up, not to run: it waits for nothing.
    pub giving_up: bool,
    /// Held in its class, waiting for something other than what it
    /// claims: it takes a free resource in its turn, but no running job is
    /// asked to stop for it.
    pub held: bool,
    /// What it holds while it runs; None when no handler knows its kind.
    pub claims: Option<Vec<Claim>>,
}

/// What lets the Idle class run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Gates {
    /// Something plays, or stopped less than a minute ago.
    pub playing: bool,
    /// Within quiet hours.
    pub quiet: bool,
}

impl Gates {
    /// Idle work waits while anything plays and for a minute after; what
    /// isn't likely to be watched soon waits for quiet hours too. The other
    /// classes never wait for either.
    pub fn allow(self, class: Class, soon: bool) -> bool {
        class != Class::Idle || (!self.playing && (soon || self.quiet))
    }
}

/// What picking decided.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Picked {
    /// Indexes into the candidates, to start.
    pub start: Vec<usize>,
    /// Resources a waiting job is blocked on, in the best blocked job's
    /// class: running jobs of a worse class holding them are asked to stop
    /// at their next checkpoint.
    pub wanted: HashMap<String, Class>,
}

/// Picks from `candidates`, already in the queue's order (class, what's
/// watched soon, oldest), given what running jobs hold (`used`), each
/// resource's capacity, and room for `room` more jobs.
pub(crate) fn pick(
    candidates: &[Candidate],
    used: &HashMap<String, u32>,
    capacity: &dyn Fn(&str) -> u32,
    gates: Gates,
    room: usize,
) -> Picked {
    let mut used = used.clone();
    let mut picked = Picked::default();
    // Resources a better job is waiting for: no worse job may take them.
    let mut blocked: HashSet<String> = HashSet::new();
    for (i, candidate) in candidates.iter().enumerate() {
        if picked.start.len() >= room {
            break;
        }
        let Some(claims) = &candidate.claims else { continue };
        if !candidate.giving_up && !gates.allow(candidate.class, candidate.soon) {
            continue;
        }
        // A claim bigger than its resource takes the whole of it, rather
        // than never fitting and blocking it for good.
        let units = |c: &Claim| c.units.min(capacity(&c.resource));
        let fits = claims.iter().all(|c| {
            !blocked.contains(&c.resource)
                && used.get(&c.resource).copied().unwrap_or(0).saturating_add(units(c)) <= capacity(&c.resource)
        });
        if fits {
            for c in claims {
                let held = used.entry(c.resource.clone()).or_default();
                *held = held.saturating_add(units(c));
            }
            picked.start.push(i);
        } else {
            for c in claims {
                blocked.insert(c.resource.clone());
                if !candidate.held {
                    picked.wanted.entry(c.resource.clone()).or_insert(candidate.class);
                }
            }
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(class: Class, claims: &[(&str, u32)]) -> Candidate {
        Candidate {
            class,
            soon: false,
            giving_up: false,
            held: false,
            claims: Some(claims.iter().map(|&(r, u)| Claim::new(r, u)).collect()),
        }
    }

    fn capacity(resource: &str) -> u32 {
        if resource == "disk:ssd" { 4 } else { 1 }
    }

    const OPEN: Gates = Gates { playing: false, quiet: true };

    #[test]
    fn jobs_start_in_order_while_their_resources_are_free() {
        let candidates = [
            job(Class::New, &[("disk:a", 1)]),
            job(Class::New, &[("disk:a", 1)]),
            job(Class::Upkeep, &[("disk:b", 1)]),
            job(Class::Idle, &[("disk:ssd", 1)]),
            job(Class::Idle, &[("disk:ssd", 1)]),
        ];
        let picked = pick(&candidates, &HashMap::new(), &capacity, OPEN, 10);
        assert_eq!(picked.start, [0, 2, 3, 4], "one at a time from a hard disk, several from a solid-state one");
        assert_eq!(picked.wanted.get("disk:a"), Some(&Class::New));
    }

    #[test]
    fn a_better_job_waiting_for_a_resource_keeps_worse_ones_off_it() {
        // The New job needs the disk and the transcoder; the transcoder is
        // busy. The Idle job wanting only the disk mustn't take it.
        let used = HashMap::from([("transcoder".to_owned(), 1)]);
        let candidates = [job(Class::New, &[("disk:a", 1), ("transcoder", 1)]), job(Class::Idle, &[("disk:a", 1)])];
        let picked = pick(&candidates, &used, &capacity, OPEN, 10);
        assert!(picked.start.is_empty());
        assert_eq!(picked.wanted.get("transcoder"), Some(&Class::New));
    }

    #[test]
    fn a_held_job_keeps_its_turn_but_stops_no_one() {
        // A download waiting for room: the transcoder is busy with an
        // Upkeep one, which it doesn't ask to stop; nor may an Idle job
        // take the transcoder before it.
        let used = HashMap::from([("transcoder".to_owned(), 1)]);
        let held = Candidate { held: true, ..job(Class::Waiting, &[("transcoder", 1)]) };
        let candidates = [held, job(Class::Idle, &[("transcoder", 1)])];
        let picked = pick(&candidates, &used, &capacity, OPEN, 10);
        assert!(picked.start.is_empty());
        assert_eq!(
            picked.wanted.get("transcoder"),
            Some(&Class::Idle),
            "not wanted in its class: the Upkeep one goes on"
        );
        assert_eq!(pick(&candidates, &HashMap::new(), &capacity, OPEN, 10).start, [0], "it goes first once free");
    }

    #[test]
    fn idle_work_waits_for_playback_and_quiet_hours() {
        let soon = Candidate { soon: true, ..job(Class::Idle, &[]) };
        let later = job(Class::Idle, &[]);
        let upkeep = job(Class::Upkeep, &[]);
        let candidates = [soon, later, upkeep];
        let playing = Gates { playing: true, quiet: true };
        assert_eq!(pick(&candidates, &HashMap::new(), &capacity, playing, 10).start, [2]);
        let busy_hours = Gates { playing: false, quiet: false };
        assert_eq!(pick(&candidates, &HashMap::new(), &capacity, busy_hours, 10).start, [0, 2]);
        assert_eq!(pick(&candidates, &HashMap::new(), &capacity, OPEN, 10).start, [0, 1, 2]);
    }

    #[test]
    fn a_claim_bigger_than_its_resource_takes_all_of_it() {
        let candidates = [job(Class::New, &[("transcoder", 2)]), job(Class::Idle, &[("transcoder", u32::MAX)])];
        let picked = pick(&candidates, &HashMap::new(), &capacity, OPEN, 10);
        assert_eq!(picked.start, [0], "the first fits by taking the one slot; the second waits for it");
    }

    #[test]
    fn room_and_unknown_kinds() {
        let unknown = Candidate { class: Class::Waiting, soon: false, giving_up: false, held: false, claims: None };
        let candidates = [unknown, job(Class::New, &[]), job(Class::New, &[])];
        assert_eq!(pick(&candidates, &HashMap::new(), &capacity, OPEN, 1).start, [1]);
    }
}
