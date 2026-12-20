//! Who gets a connection when recordings need more than there are
//! (live.md#recordings, Conflicts), as rules alone, tested on their own.
//!
//! Each recording wanted has one or more airings, in the order they're
//! tried. Recordings already under way keep theirs. The rest go by
//! priority, highest first, those only on channels whose feeds didn't
//! play after all the others; on a tie, the one that starts first. Each takes
//! the first airing whose connections can be had at every moment of it,
//! alongside those placed before it; one that can have none is in
//! conflict with those that took them. Recordings of one channel at once
//! share its tuner, so they cost one connection; a work another recording
//! already records isn't recorded twice.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

/// One airing of a program: its channel and the times it's recorded,
/// padding included (ms since 1970).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Airing {
    pub channel: Uuid,
    pub start: i64,
    pub stop: i64,
}

/// A recording wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Its rule's priority: higher first.
    pub priority: i32,
    /// Its rule's making, for a tie that starts at once.
    pub made: i64,
    /// Its airings, in the order they're tried.
    pub airings: Vec<Airing>,
    /// The airing it records now, if it's under way: it keeps it.
    pub under_way: Option<usize>,
    /// Its work, where it's known.
    pub work: Option<Uuid>,
    /// The library it goes into: a work is shared only into the same one.
    pub library: Uuid,
}

/// The connections each channel can be recorded through: its providers,
/// and how many connections each has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capacity {
    pub providers: HashMap<Uuid, Vec<Uuid>>,
    pub limits: HashMap<Uuid, u32>,
    /// Channels whose every feed didn't play when last tuned: their
    /// recordings are tried at their airings, but placed after the rest.
    pub doubtful: HashSet<Uuid>,
}

/// What became of each recording wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// It records this airing.
    Records(usize),
    /// Another recording, this one, records its work.
    Shares(usize),
    /// The first eligible airing's first shortage. Multiple recordings
    /// can share a connection, so the number of blockers can exceed slots.
    Conflict { airing: usize, at: i64, slots: usize, blockers: Vec<usize> },
    /// No airing's channel has a feed to record from.
    NoFeed,
}

/// Places every recording of `wanted`, in its order.
pub fn place(wanted: &[Wanted], capacity: &Capacity) -> Vec<Placed> {
    let mut order: Vec<usize> = (0..wanted.len()).collect();
    order.sort_by_key(|&i| {
        let w = &wanted[i];
        let first = w.under_way.and_then(|a| w.airings.get(a)).or(w.airings.first()).map_or(i64::MAX, |a| a.start);
        let doubtful = w.airings.iter().all(|a| capacity.doubtful.contains(&a.channel));
        (w.under_way.is_none(), doubtful, std::cmp::Reverse(w.priority), first, w.made, i)
    });
    let mut placed: Vec<Option<Placed>> = vec![None; wanted.len()];
    // What's placed: the recording and its airing.
    let mut taken: Vec<(usize, Airing)> = Vec::new();
    for i in order {
        let w = &wanted[i];
        if w.under_way.is_none()
            && let Some(work) = w.work
            && let Some(&(other, _)) =
                taken.iter().find(|(o, _)| wanted[*o].work == Some(work) && wanted[*o].library == w.library)
        {
            placed[i] = Some(Placed::Shares(other));
            continue;
        }
        let tried: Vec<usize> = match w.under_way {
            Some(a) if a < w.airings.len() => vec![a],
            _ => (0..w.airings.len()).collect(),
        };
        let mut decision = Placed::NoFeed;
        for a in tried {
            let airing = w.airings[a];
            if w.under_way.is_none() {
                if capacity.providers.get(&airing.channel).is_none_or(Vec::is_empty) {
                    continue;
                }
                if let Some((at, slots, blockers)) = shortage(airing, &taken, capacity) {
                    if decision == Placed::NoFeed {
                        decision = Placed::Conflict { airing: a, at, slots, blockers };
                    }
                    continue;
                }
            }
            taken.push((i, airing));
            decision = Placed::Records(a);
            break;
        }
        placed[i] = Some(decision);
    }
    placed.into_iter().map(|p| p.unwrap_or(Placed::NoFeed)).collect()
}

/// Check starts in time order, including padding. Stops only free slots.
fn shortage(airing: Airing, taken: &[(usize, Airing)], capacity: &Capacity) -> Option<(i64, usize, Vec<usize>)> {
    let mut moments = vec![airing.start];
    moments.extend(taken.iter().map(|(_, t)| t.start).filter(|&s| s > airing.start && s < airing.stop));
    moments.sort_unstable();
    moments.dedup();
    for at in moments {
        let active = || taken.iter().filter(|(_, t)| t.start <= at && at < t.stop);
        let mut channels: Vec<_> = active().map(|(_, t)| t.channel).collect();
        channels.sort_unstable();
        channels.dedup();
        // A channel recording already shares its tuner: nothing more.
        if channels.contains(&airing.channel) {
            continue;
        }
        // Match the new channel last, so a failed augment identifies
        // exactly the connections it could reach, including reassignments.
        channels.push(airing.channel);
        if let Some((slots, blocked)) = bottleneck(&channels, capacity) {
            let mut blockers: Vec<_> =
                active().filter(|(_, t)| blocked.contains(&t.channel)).map(|(i, _)| *i).collect();
            blockers.sort_unstable();
            return Some((at, slots, blockers));
        }
    }
    None
}

/// Whether the last of `channels` (the airing placed) can have a
/// connection alongside the rest. Every reachable slot in its failed
/// augment is occupied: the holders and it need one more slot than this
/// set provides. One of the rest that can't have one (recordings under way
/// keep theirs, whatever the connections are now) is passed over: it
/// holds none to take, so it never blocks another provider's airing.
fn bottleneck(channels: &[Uuid], capacity: &Capacity) -> Option<(usize, HashSet<Uuid>)> {
    // Each provider's connections, as slots.
    let mut slots: Vec<Uuid> = Vec::new();
    let mut providers: Vec<&Uuid> = capacity.limits.keys().collect();
    providers.sort_unstable();
    for provider in providers {
        let limit = capacity.limits.get(provider).copied().unwrap_or(0);
        slots.extend(std::iter::repeat_n(*provider, usize::try_from(limit).unwrap_or(0)));
    }
    let mut holder: Vec<Option<usize>> = vec![None; slots.len()];
    let last = channels.len().checked_sub(1)?;
    for c in 0..channels.len() {
        let mut seen = vec![false; slots.len()];
        if !augment(c, channels, capacity, &slots, &mut holder, &mut seen) && c == last {
            let mut blocked = HashSet::from([channels[c]]);
            for (slot, visited) in seen.iter().enumerate() {
                if *visited && let Some(other) = holder[slot] {
                    blocked.insert(channels[other]);
                }
            }
            return Some((seen.iter().filter(|s| **s).count(), blocked));
        }
    }
    None
}

fn augment(
    c: usize,
    channels: &[Uuid],
    capacity: &Capacity,
    slots: &[Uuid],
    holder: &mut [Option<usize>],
    seen: &mut [bool],
) -> bool {
    let Some(providers) = capacity.providers.get(&channels[c]) else { return false };
    for s in 0..slots.len() {
        if seen[s] || !providers.contains(&slots[s]) {
            continue;
        }
        seen[s] = true;
        let free = match holder[s] {
            None => true,
            Some(other) => augment(other, channels, capacity, slots, holder, seen),
        };
        if free {
            holder[s] = Some(c);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn at(channel: u128, start: i64, hours: i64) -> Airing {
        Airing { channel: id(channel), start: start * HOUR, stop: (start + hours) * HOUR }
    }

    fn wanted(priority: i32, airings: Vec<Airing>) -> Wanted {
        Wanted { priority, made: 0, airings, under_way: None, work: None, library: id(50) }
    }

    /// Channels 1 to `n` on one provider (100) with `limit` connections.
    fn one_provider(n: u128, limit: u32) -> Capacity {
        let mut capacity = Capacity::default();
        for c in 1..=n {
            capacity.providers.insert(id(c), vec![id(100)]);
        }
        capacity.limits.insert(id(100), limit);
        capacity
    }

    #[test]
    fn recordings_that_fit_all_record() {
        let capacity = one_provider(3, 2);
        let placed = place(&[wanted(0, vec![at(1, 0, 1)]), wanted(0, vec![at(2, 0, 1)])], &capacity);
        assert_eq!(placed, vec![Placed::Records(0), Placed::Records(0)]);
    }

    #[test]
    fn the_higher_priority_gets_the_connection() {
        let capacity = one_provider(2, 1);
        let placed = place(&[wanted(0, vec![at(1, 0, 1)]), wanted(1, vec![at(2, 0, 1)])], &capacity);
        assert_eq!(
            placed,
            vec![Placed::Conflict { airing: 0, at: 0, slots: 1, blockers: vec![1] }, Placed::Records(0)]
        );
    }

    #[test]
    fn on_a_tie_the_one_that_starts_first_keeps_it() {
        let capacity = one_provider(2, 1);
        // The second starts half an hour sooner and overlaps the first.
        let early = Airing { channel: id(2), start: -HOUR / 2, stop: HOUR / 2 };
        let placed = place(&[wanted(0, vec![at(1, 0, 1)]), wanted(0, vec![early])], &capacity);
        assert_eq!(
            placed,
            vec![Placed::Conflict { airing: 0, at: 0, slots: 1, blockers: vec![1] }, Placed::Records(0)]
        );
    }

    #[test]
    fn the_other_moves_to_another_airing() {
        let capacity = one_provider(2, 1);
        let placed = place(&[wanted(1, vec![at(1, 0, 1)]), wanted(0, vec![at(2, 0, 1), at(2, 5, 1)])], &capacity);
        assert_eq!(placed, vec![Placed::Records(0), Placed::Records(1)]);
    }

    #[test]
    fn one_channel_at_once_costs_one_connection() {
        let capacity = one_provider(2, 1);
        let placed = place(&[wanted(0, vec![at(1, 0, 2)]), wanted(0, vec![at(1, 1, 1)])], &capacity);
        assert_eq!(placed, vec![Placed::Records(0), Placed::Records(0)]);
    }

    #[test]
    fn a_recording_under_way_keeps_its_connection() {
        let capacity = one_provider(2, 1);
        let mut running = wanted(-2, vec![at(1, 0, 2)]);
        running.under_way = Some(0);
        let placed = place(&[wanted(2, vec![at(2, 1, 1)]), running], &capacity);
        assert_eq!(
            placed,
            vec![Placed::Conflict { airing: 0, at: HOUR, slots: 1, blockers: vec![1] }, Placed::Records(0)]
        );
    }

    #[test]
    fn a_work_recorded_already_is_shared() {
        let capacity = one_provider(2, 2);
        let work = Some(id(9));
        let a = Wanted { work, ..wanted(1, vec![at(1, 0, 1)]) };
        let b = Wanted { work, ..wanted(0, vec![at(2, 3, 1)]) };
        assert_eq!(place(&[a, b], &capacity), vec![Placed::Records(0), Placed::Shares(0)]);
        // Into another library, it's recorded again.
        let a = Wanted { work, ..wanted(1, vec![at(1, 0, 1)]) };
        let b = Wanted { work, library: id(51), ..wanted(0, vec![at(2, 3, 1)]) };
        assert_eq!(place(&[a, b], &capacity), vec![Placed::Records(0), Placed::Records(0)]);
    }

    #[test]
    fn a_channel_without_feeds_is_said() {
        let capacity = one_provider(1, 1);
        assert_eq!(place(&[wanted(0, vec![at(7, 0, 1)])], &capacity), vec![Placed::NoFeed]);
    }

    #[test]
    fn the_first_airing_with_a_feed_explains_the_shortage() {
        let capacity = one_provider(2, 1);
        let placed = place(&[wanted(1, vec![at(1, 1, 1)]), wanted(0, vec![at(7, 0, 1), at(2, 1, 1)])], &capacity);
        assert_eq!(placed[1], Placed::Conflict { airing: 1, at: HOUR, slots: 1, blockers: vec![0] });
    }

    #[test]
    fn a_later_start_inside_an_airing_counts() {
        // A runs 0–3; B starts at 1 on another channel, with one connection.
        let capacity = one_provider(2, 1);
        let placed = place(&[wanted(1, vec![at(1, 0, 3)]), wanted(0, vec![at(2, 1, 1)])], &capacity);
        assert_eq!(
            placed,
            vec![Placed::Records(0), Placed::Conflict { airing: 0, at: HOUR, slots: 1, blockers: vec![0] }]
        );
        // And the other way: a long one that a shorter one sits inside.
        let placed = place(&[wanted(1, vec![at(2, 1, 1)]), wanted(0, vec![at(1, 0, 3)])], &capacity);
        assert_eq!(
            placed,
            vec![Placed::Records(0), Placed::Conflict { airing: 0, at: HOUR, slots: 1, blockers: vec![0] }]
        );
    }

    #[test]
    fn only_the_saturated_connections_at_the_first_shortage_count() {
        let mut capacity = one_provider(3, 1);
        capacity.providers.insert(id(3), vec![id(200)]);
        capacity.limits.insert(id(200), 5);
        let placed = place(
            &[
                wanted(1, vec![at(3, 0, 4)]),
                wanted(1, vec![at(1, 2, 1)]),
                wanted(1, vec![at(1, 1, 1)]),
                wanted(1, vec![at(1, 1, 1)]),
                wanted(0, vec![at(2, 0, 4)]),
            ],
            &capacity,
        );
        assert_eq!(placed[4], Placed::Conflict { airing: 0, at: HOUR, slots: 1, blockers: vec![2, 3] });
    }

    #[test]
    fn a_shortage_includes_connections_reachable_through_another_channel() {
        let mut capacity = one_provider(3, 1);
        capacity.providers.insert(id(1), vec![id(100), id(200)]);
        capacity.providers.insert(id(2), vec![id(200)]);
        capacity.limits.insert(id(200), 1);
        let placed = place(
            &[wanted(1, vec![at(1, 0, 1)]), wanted(1, vec![at(2, 0, 1)]), wanted(0, vec![at(3, 0, 1)])],
            &capacity,
        );
        assert_eq!(placed[2], Placed::Conflict { airing: 0, at: 0, slots: 2, blockers: vec![0, 1] });
    }

    #[test]
    fn a_recording_under_way_with_no_connection_blocks_no_other_provider() {
        // Two under way on provider 100's one connection (its limit fell),
        // and one on a channel with no feed now: channel 3, on provider 200,
        // still records.
        let mut capacity = one_provider(2, 1);
        capacity.providers.insert(id(3), vec![id(200)]);
        capacity.limits.insert(id(200), 1);
        let under_way = |channel| Wanted { under_way: Some(0), ..wanted(0, vec![at(channel, 0, 2)]) };
        let placed = place(
            &[under_way(1), under_way(2), under_way(7), wanted(0, vec![at(3, 1, 1)]), wanted(0, vec![at(1, 1, 1)])],
            &capacity,
        );
        assert_eq!(placed[3], Placed::Records(0));
        // One more on provider 100 shares channel 1's tuner.
        assert_eq!(placed[4], Placed::Records(0));
        // Another channel of provider 100 has none.
        let placed = place(&[under_way(1), under_way(7), wanted(0, vec![at(2, 1, 1)])], &capacity);
        assert_eq!(placed[2], Placed::Conflict { airing: 0, at: HOUR, slots: 1, blockers: vec![0] });
    }

    #[test]
    fn a_channel_whose_feeds_didnt_play_comes_after_the_rest() {
        let mut capacity = one_provider(2, 1);
        capacity.doubtful.insert(id(1));
        let placed = place(&[wanted(2, vec![at(1, 0, 1)]), wanted(0, vec![at(2, 0, 1)])], &capacity);
        assert_eq!(
            placed,
            vec![Placed::Conflict { airing: 0, at: 0, slots: 1, blockers: vec![1] }, Placed::Records(0)]
        );
    }

    #[test]
    fn providers_are_matched_across_channels() {
        // Channel 1 on providers A and B, channel 2 only on A, one each.
        let mut capacity = Capacity::default();
        capacity.providers.insert(id(1), vec![id(100), id(101)]);
        capacity.providers.insert(id(2), vec![id(100)]);
        capacity.limits.insert(id(100), 1);
        capacity.limits.insert(id(101), 1);
        // Channel 1 placed first on A must move to B for channel 2.
        let placed = place(&[wanted(1, vec![at(1, 0, 1)]), wanted(0, vec![at(2, 0, 1)])], &capacity);
        assert_eq!(placed, vec![Placed::Records(0), Placed::Records(0)]);
    }
}
