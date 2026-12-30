//! A queue can outlive both the source's last stream and an unsuccessful
//! destination. Track its route separately from media ids and plan tickets.

use std::collections::HashMap;
use std::time::Duration;

use uuid::Uuid;

use super::{Playback, Record, Session, State, Who, is_replaced};

/// A device can have a confirmed play and one attempt. On failure it
/// returns to that play, unless the old stream has already gone.
struct Move {
    who: Who,
    current: Option<Uuid>,
    pending: Option<Uuid>,
}

pub(crate) struct Transfer {
    pub source: Uuid,
    members: Vec<Move>,
    /// Selection order breaks ties when a later attempt only partly succeeds.
    destinations: Vec<Uuid>,
    writers: HashMap<Uuid, Writer>,
}

/// Keep the play even if the stream limit ends its last writer before
/// the first new stream registers, or upkeep forgets that session.
struct Writer {
    at: Duration,
    work: Uuid,
    record: Record,
    viewing: catalog::Viewing,
}

impl Session {
    pub(super) fn queue_id(&self) -> Uuid {
        self.together.map_or(self.id, |b| b.group)
    }

    pub(super) fn carried_record(&self, now: Duration) -> Record {
        let elapsed = self.ended.unwrap_or(now).saturating_sub(self.last_report);
        let mut record = self.record.carried(self.id, self.state, elapsed);
        record.finished |= catalog::past_watched(self.position, self.duration, self.credits);
        record
    }
}

impl Writer {
    fn of(session: &Session, now: Duration) -> Self {
        Self { at: now, work: session.work, record: session.carried_record(now), viewing: session.viewing.clone() }
    }
}

impl Transfer {
    fn includes(&self, who: Who) -> bool {
        self.members.iter().any(|m| m.who == who && (m.current.is_some() || m.pending.is_some()))
    }

    fn left(&mut self, group: Uuid, who: Who) {
        for member in self.members.iter_mut().filter(|m| m.who == who) {
            if member.current == Some(group) {
                member.current = None;
            }
            if member.pending == Some(group) {
                member.pending = None;
            }
        }
    }

    fn involves(&self, group: Uuid) -> bool {
        self.destinations.contains(&group)
    }

    fn owns_history(&self, s: &Session) -> bool {
        s.together.is_some_and(|b| self.involves(b.group))
            && self.writers.get(&s.profile).is_some_and(|w| w.work == s.work)
    }

    fn ready(&self) -> bool {
        self.members.iter().all(|m| m.pending.is_none())
    }

    pub fn winner(&self, state: &State) -> Option<Uuid> {
        if state.group_active(self.source) || self.members.iter().any(|m| m.current == Some(self.source)) {
            return None;
        }
        self.destinations.iter().rev().copied().find(|&g| self.members.iter().any(|m| m.current == Some(g)))
    }

    pub fn destinations(&self) -> &[Uuid] {
        &self.destinations
    }

    pub fn continue_history(&self, state: &mut State, destination: Uuid, now: Duration) {
        for (&profile, writer) in &self.writers {
            let same = |s: &Session| s.profile == profile && s.work == writer.work && !s.follower;
            let Some(id) = state.group_writer(destination, profile).filter(|s| s.work == writer.work).map(|s| s.id)
            else {
                continue;
            };
            let mut record = writer.record.clone();
            // A temporary writer may have played while another device
            // was still on the source. Its pending end belongs to this
            // play too. Count overlapping time only once.
            let mut played = 0_i64;
            for interim in state.sessions.values_mut().filter(|s| {
                same(s) && s.ended.is_some() && !s.record.handed && s.together.is_some_and(|b| self.involves(b.group))
            }) {
                let elapsed = interim.ended.unwrap_or(now).saturating_sub(interim.last_report);
                played = played.saturating_add(interim.record.played_at(interim.state, elapsed));
                record.finished |= interim.record.finished;
                interim.record.handed = true;
                interim.dirty = false;
            }
            let Some(next) = state.sessions.get_mut(&id) else { continue };
            played = played.saturating_add(next.record.played_at(next.state, now.saturating_sub(next.last_report)));
            let after = context::ms(now.saturating_sub(writer.at));
            record.played_ms = record.played_ms.saturating_add(played.min(after));
            record.played_here = true;
            record.shown = true;
            record.finished |= next.record.finished;
            next.last_report = now;
            next.record = record;
            next.viewing = writer.viewing.clone();
            // A queued final write from the released stream must not
            // overwrite the position once the destination owns the row.
            if let Some(old) = writer.record.from.and_then(|id| state.sessions.get_mut(&id)) {
                old.record.handed = true;
                old.dirty = false;
            }
        }
    }
}

impl State {
    pub(super) fn group_writer(&self, group: Uuid, profile: Uuid) -> Option<&Session> {
        self.sessions.values().find(|s| {
            s.profile == profile && !s.follower && s.ended.is_none() && s.together.is_some_and(|b| b.group == group)
        })
    }

    pub(crate) fn group_active(&self, group: Uuid) -> bool {
        self.members(group).next().is_some()
    }

    fn members(&self, group: Uuid) -> impl Iterator<Item = Who> {
        self.slots.values().filter(move |s| s.group == group).map(|s| s.who)
    }

    pub(crate) fn profiles(&self, group: Uuid) -> Vec<Uuid> {
        self.members(group).map(|who| who.profile).collect()
    }

    /// Only release a stream if every source member is still moving to
    /// this destination. A join after the selection also prevents release.
    pub(super) fn transfer(&self, group: Uuid) -> Option<Uuid> {
        let t = self.transfers.iter().find(|t| t.involves(group))?;
        self.slots
            .values()
            .filter(|s| s.group == t.source)
            .all(|s| {
                self.slots.values().any(|n| n.group == group && n.who == s.who && n.order > s.order)
                    && t.members.iter().any(|m| m.who == s.who && m.pending == Some(group))
            })
            .then_some(t.source)
    }

    /// Registration normally lends History to a same-title replacement.
    /// A move already has a writer, so it waits for the device outcomes.
    pub(super) fn transfers_history(&self, previous: &Session, next: &Session) -> bool {
        let Some(binding) = next.together else { return false };
        let from = previous.queue_id();
        from != binding.group
            && self.transfers.iter().any(|t| t.owns_history(next) && (from == t.source || t.involves(from)))
    }

    pub(super) fn cancel_unloaded(&mut self, who: Who) {
        for (_, slot) in self.slots.extract_if(|_, s| s.who == who && s.session.is_none()) {
            for t in &mut self.transfers {
                t.left(slot.group, who);
            }
        }
    }

    pub(super) fn remove_player(&mut self, ticket: Uuid) -> Option<super::together::Slot> {
        let slot = self.slots.remove(&ticket)?;
        for t in &mut self.transfers {
            t.left(slot.group, slot.who);
        }
        Some(slot)
    }

    pub(super) fn moved(&mut self, group: Uuid, who: Who) {
        for t in &mut self.transfers {
            if let Some(member) = t.members.iter_mut().find(|m| m.who == who && m.pending == Some(group)) {
                member.pending = None;
                member.current = Some(group);
            }
        }
    }

    pub(super) fn writer_ended(&mut self, id: Uuid, now: Duration) {
        let Some(s) = self.sessions.get(&id).filter(|s| !s.follower) else { return };
        let source = s.queue_id();
        if let Some(t) = self.transfers.iter_mut().find(|t| t.source == source) {
            t.writers.insert(s.profile, Writer::of(s, now));
            if s.together.is_none() {
                t.left(id, Who { profile: s.profile, device: s.device });
            }
        }
    }

    /// Until a same-title move resolves, only the source writes. A split
    /// leaves the new group with its own play, a move continues the old row.
    pub(super) fn waits_for_writer(&self, id: Uuid) -> bool {
        let Some(s) = self.sessions.get(&id) else { return false };
        self.transfers.iter().any(|t| t.owns_history(s))
    }

    pub(crate) fn resolved(&mut self) -> Option<Transfer> {
        let index = self.transfers.iter().position(Transfer::ready)?;
        Some(self.transfers.swap_remove(index))
    }

    fn begin_move(&mut self, group: Uuid, owner: Who, selected: &[Who], now: Duration) -> Option<Uuid> {
        // Follow an unfinished selection before looking at media. Its
        // devices can already be playing in different groups.
        let existing = self.transfers.iter().position(|t| t.includes(owner));
        let transfer = if let Some(index) = existing {
            &mut self.transfers[index]
        } else {
            let previous = self
                .slots
                .values()
                .filter(|s| s.group != group && s.who == owner && !s.attempt)
                .max_by_key(|s| s.order);
            let (source, participants) = if let Some(previous) = previous {
                let source = previous.group;
                let participants: Vec<_> = self.members(source).collect();
                if !participants.iter().all(|who| selected.contains(who))
                    || !self.queues.shared_by(source, owner.profile)
                {
                    return None;
                }
                (source, participants)
            } else {
                let old = self
                    .sessions
                    .values()
                    .filter(|s| s.ended.is_none() && s.together.is_none() && is_replaced(s, owner, None))
                    .max_by_key(|s| (s.kept.is_none(), s.id))?;
                (old.id, vec![owner])
            };
            let writers = self
                .sessions
                .values()
                .filter(|s| s.ended.is_none() && !s.follower && s.queue_id() == source)
                .map(|s| (s.profile, Writer::of(s, now)))
                .collect();
            let members =
                participants.into_iter().map(|who| Move { who, current: Some(source), pending: None }).collect();
            self.transfers.push(Transfer { source, members, writers, destinations: vec![] });
            self.transfers.last_mut()?
        };
        transfer.destinations.push(group);
        for m in &mut transfer.members {
            if selected.contains(&m.who) {
                m.pending = Some(group);
            }
        }
        Some(transfer.source)
    }
}

impl Playback {
    /// Retire an earlier, unconfirmed replacement, never its fallback.
    /// Redirect the queue first so disposal can't cancel the new claim.
    pub(crate) fn stage_move(&self, state: &mut State, group: Uuid, owner: Who, now: Duration) -> Option<Uuid> {
        let selected: Vec<_> = state.members(group).collect();
        let source = state.begin_move(group, owner, &selected, now);
        let obsolete: Vec<_> = state
            .slots
            .iter()
            .filter_map(|(&id, s)| {
                (s.group != group && selected.contains(&s.who) && (s.attempt || s.session.is_none())).then_some(id)
            })
            .collect();
        for id in obsolete {
            self.release_slot(state, id);
        }
        source
    }
}
