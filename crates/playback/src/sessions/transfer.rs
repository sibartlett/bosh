//! A queue can outlive both the source's last stream and an unsuccessful
//! destination. Track its route separately from media ids and plan tickets.

use std::collections::HashMap;
use std::time::Duration;

use uuid::Uuid;

use super::{PlayState, Playback, Record, Session, State, Who, is_replaced};

/// A device can have a confirmed play and one attempt. On failure it
/// returns to that play, unless the old stream has already gone.
struct Move {
    who: Who,
    current: Option<Uuid>,
    pending: Option<Uuid>,
}

pub(crate) struct Transfer {
    pub source: Uuid,
    profile: Uuid,
    members: Vec<Move>,
    /// Selection order breaks ties when a later attempt only partly succeeds.
    destinations: Vec<Uuid>,
    writers: HashMap<Uuid, Writer>,
}

/// Keep the play even if the stream limit ends its last writer before
/// the first new stream registers, or upkeep forgets that session.
struct Writer {
    owner: Uuid,
    work: Uuid,
    position: i64,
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
        Self {
            owner: session.queue_id(),
            work: session.work,
            position: session.position,
            record: session.carried_record(now),
            viewing: session.viewing.clone(),
        }
    }
}

impl Transfer {
    fn redirect(&mut self, group: Uuid, selected: &[Who]) {
        self.destinations.push(group);
        for &who in selected {
            self.reserve(group, who);
        }
    }

    pub(super) fn reserve(&mut self, group: Uuid, who: Who) {
        if let Some(m) = self.members.iter_mut().find(|m| m.who == who) {
            m.pending = Some(group);
        } else {
            self.members.push(Move { who, current: None, pending: Some(group) });
        }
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

    pub(super) fn involves(&self, group: Uuid) -> bool {
        self.destinations.contains(&group)
    }

    fn owns_history(&self, s: &Session) -> bool {
        s.together.is_some_and(|b| self.involves(b.group))
            && self.writers.get(&s.profile).is_some_and(|w| w.work == s.work)
    }

    fn ready(&self) -> bool {
        // Once the fallback is gone, a waiting device cannot take a
        // queue back from a peer already playing at its destination.
        self.members.iter().all(|m| {
            m.pending.is_none() || (m.current.is_none() && self.members.iter().any(|other| other.current == m.pending))
        })
    }

    pub fn winner(&self, state: &State) -> Option<Uuid> {
        if state.group_active(self.source) || self.members.iter().any(|m| m.current == Some(self.source)) {
            return None;
        }
        self.destinations
            .iter()
            .rev()
            .copied()
            .find(|&g| self.members.iter().any(|m| m.current == Some(g)) && state.queues.waiting_for(g, self.source))
    }

    pub fn destinations(&self) -> &[Uuid] {
        &self.destinations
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

    pub(crate) fn members(&self, group: Uuid) -> impl Iterator<Item = Who> {
        self.slots.values().filter(move |s| s.group == group).map(|s| s.who)
    }

    pub(crate) fn profiles(&self, group: Uuid) -> Vec<Uuid> {
        self.members(group).map(|who| who.profile).collect()
    }

    /// A redirect can replace a live intermediate group long after
    /// the original queue's stream ended. Only release a counted stream
    /// whose devices are all still moving, including any late joiners.
    pub(super) fn transfer(&self, group: Uuid, counted: &[Uuid]) -> Option<Uuid> {
        let t = self.transfers.iter().find(|t| t.involves(group))?;
        let moving = |who| t.members.iter().any(|m| m.who == who && m.pending == Some(group));
        t.destinations.iter().rev().copied().chain([t.source]).find(|&source| {
            source != group
                && counted
                    .iter()
                    .filter_map(|id| self.sessions.get(id))
                    .any(|s| s.queue_id() == source && moving(Who { profile: s.profile, device: s.device }))
                && self.slots.values().filter(|s| s.group == source).all(|s| {
                    moving(s.who)
                        && self.slots.values().any(|n| n.group == group && n.who == s.who && n.order > s.order)
                })
        })
    }

    /// A move carries History on confirmation, not when media loads.
    pub(super) fn transfers_history(&self, previous: &Session, next: &Session) -> bool {
        let Some(binding) = next.together else { return false };
        // Don't borrow an unrelated play on another selected device.
        // It must still close its own row when the device switches.
        previous.queue_id() != binding.group && self.transfers.iter().any(|t| t.owns_history(next))
    }

    pub(super) fn cancel_unloaded(&mut self, who: Who) {
        let tickets: Vec<_> =
            self.slots.iter().filter(|(_, s)| s.who == who && s.session.is_none()).map(|(&id, _)| id).collect();
        for id in tickets {
            self.remove_player(id);
        }
    }

    /// Carry the first deadline across the gap before the next media
    /// request. Abandoning the reservation instead restores its fallback.
    pub(super) fn redirect_kept(&mut self, from: Uuid, to: Option<Uuid>) {
        for s in self.sessions.values_mut() {
            if let Some((by, until)) = s.kept
                && by == from
            {
                s.kept = to.map(|id| (id, until));
            }
        }
    }

    pub(super) fn remove_player(&mut self, ticket: Uuid) -> Option<super::together::Slot> {
        let slot = self.slots.remove(&ticket)?;
        if slot.session.is_none() {
            self.redirect_kept(ticket, None);
        }
        for t in &mut self.transfers {
            t.left(slot.group, slot.who);
        }
        Some(slot)
    }

    /// When a device actually resumes after a split, its previous
    /// writer can already be keeping History for the other play.
    pub(super) fn resume_writer(&mut self, id: Uuid, playback: &Playback) {
        let Some(s) = self.sessions.get(&id).filter(|s| s.follower && s.ended.is_none()) else { return };
        if let Some(binding) = s.together {
            if self.group_writer(binding.group, s.profile).is_some() {
                return;
            }
        } else if self
            .transfers
            .iter()
            .any(|t| t.source == id && t.members.iter().any(|m| m.current == Some(id) && m.pending.is_some()))
        {
            return;
        }
        if let Some(s) = self.sessions.get_mut(&id) {
            s.record = Record::new(playback.new_id(), playback.wall_ms());
            s.follower = false;
            // This is the first sample of the separate play. Neither
            // count the overlap nor throttle it as a repeated sample.
            s.state = PlayState::Buffering;
            s.last_report = playback.now();
            s.dirty = true;
        }
    }

    pub(super) fn moved(&mut self, group: Uuid, who: Who, now: Duration) {
        let Some(t) = self.transfers.iter_mut().find(|t| t.involves(group)) else { return };
        let Some(member) = t.members.iter_mut().find(|m| m.who == who) else { return };
        member.pending = None;
        member.current = Some(group);

        // Queue ownership waits for all the outcomes. History follows
        // the first confirmed play immediately, so a stalled peer cannot
        // postpone writes or cost the play its elapsed time at shutdown.
        let Some(writer) = t.writers.get_mut(&who.profile) else { return };
        if writer.owner == group || t.destinations.iter().rev().take_while(|&&g| g != group).any(|&g| g == writer.owner)
        {
            return;
        }
        let Some(id) = self
            .sessions
            .values()
            .find(|s| {
                s.queue_id() == group
                    && s.profile == who.profile
                    && s.work == writer.work
                    && s.ended.is_none()
                    && !s.follower
            })
            .map(|s| s.id)
        else {
            return;
        };
        if let Some(previous) = self.sessions.values().find(|s| {
            s.ended.is_none() && !s.follower && s.queue_id() == writer.owner && s.record.id == writer.record.id
        }) {
            *writer = Writer::of(previous, now);
        }
        if let Some(old) = writer.record.from.and_then(|id| self.sessions.get_mut(&id)) {
            old.follower = true;
        }
        let Some(next) = self.sessions.get_mut(&id) else { return };
        next.record = writer.record.clone();
        next.record.shown = true;
        next.record.played_here = true;
        next.record.waits = false;
        // Restarting in the first minute is a new viewing, just as
        // for a single player changing tracks or starting over.
        if next.position >= catalog::RESUME_AFTER_MS || next.position >= writer.position {
            next.viewing = writer.viewing.clone();
        }
        next.last_report = now;
        writer.owner = group;
    }

    pub(super) fn writer_ended(&mut self, id: Uuid, now: Duration) {
        let Some(s) = self.sessions.get(&id) else { return };
        for t in &mut self.transfers {
            if t.source == id {
                t.left(id, Who { profile: s.profile, device: s.device });
            }
            if !s.follower
                && let Some(writer) = t.writers.get_mut(&s.profile)
                && writer.owner == s.queue_id()
                && writer.record.id == s.record.id
            {
                *writer = Writer::of(s, now);
            }
        }
    }

    pub(crate) fn awaiting_transfer(&self, group: Uuid) -> bool {
        self.transfers.iter().any(|t| t.involves(group))
    }

    pub(crate) fn resolved(&mut self) -> Option<Transfer> {
        let index = self.transfers.iter().position(Transfer::ready)?;
        Some(self.transfers.swap_remove(index))
    }

    /// Don't let an unplayed attempt hide the viable play. An
    /// unfinished move already represents that play, and a whole
    /// group with a confirmed peer may have its own queue by now.
    fn previous_selection(&self, group: Uuid, who: Who, selected: &[Who]) -> Option<Uuid> {
        self.slots
            .values()
            .filter(|s| s.group != group && s.who == who)
            .filter(|s| {
                !s.attempt
                    || self.awaiting_transfer(s.group)
                    || (self.slots.values().any(|peer| peer.group == s.group && !peer.attempt)
                        && self.members(s.group).all(|m| selected.contains(&m)))
            })
            .max_by_key(|s| s.order)
            .map(|s| s.group)
    }

    fn begin_move(
        &mut self,
        group: Uuid,
        owner: Who,
        selected: &[Who],
        now: Duration,
        playback: &Playback,
    ) -> Option<Uuid> {
        // Look in selection order. A device with no previous play can
        // lead a whole group to another title without taking its queue.
        for &who in selected {
            let previous = self.previous_selection(group, who, selected);
            if let Some(source) = previous
                && let Some(index) = self
                    .transfers
                    .iter()
                    .position(|t| t.profile == owner.profile && (t.involves(source) || t.source == source))
            {
                let t = &self.transfers[index];
                let inherit = who == owner
                    && (source == t.source
                        || self.queues.waiting_for(source, t.source)
                        || t.members.iter().any(|m| m.who == owner && m.current == Some(t.source)));
                let partial = self
                    .slots
                    .values()
                    .any(|s| (t.involves(s.group) || s.group == t.source) && !selected.contains(&s.who));
                if partial {
                    // A device that stays behind keeps its shared queue.
                    // It never owned a live independent player's list.
                    if !self.sessions.get(&t.source).is_some_and(|s| s.ended.is_none() && is_replaced(s, owner, None)) {
                        continue;
                    }
                    let t = &mut self.transfers[index];
                    t.members.retain(|m| selected.contains(&m.who));
                    for prior in std::mem::take(&mut t.destinations) {
                        self.separate_queue(prior, || playback.new_id());
                    }
                }
                let t = &mut self.transfers[index];
                t.redirect(group, selected);
                return inherit.then_some(t.source);
            }
            let (source, participants) = if let Some(source) = previous {
                let participants: Vec<_> = self.members(source).collect();
                if !self.queues.shared_by(source, owner.profile) || !participants.iter().all(|p| selected.contains(p)) {
                    continue;
                }
                (source, participants)
            } else {
                let Some(old) = self
                    .sessions
                    .values()
                    .filter(|s| s.ended.is_none() && s.together.is_none() && is_replaced(s, who, None))
                    .max_by_key(|s| (s.kept.is_none(), s.id))
                else {
                    continue;
                };
                (old.id, vec![who])
            };
            let writers = self
                .sessions
                .values()
                .filter(|s| s.ended.is_none() && !s.follower && s.queue_id() == source)
                .map(|s| (s.profile, Writer::of(s, now)))
                .collect();
            let members =
                participants.into_iter().map(|who| Move { who, current: Some(source), pending: None }).collect();
            let mut transfer = Transfer { source, profile: owner.profile, members, writers, destinations: vec![] };
            transfer.redirect(group, selected);
            self.transfers.push(transfer);
            return (who == owner).then_some(source);
        }
        None
    }
}

impl Playback {
    /// Retire an earlier, unconfirmed replacement, never its fallback.
    /// Redirect the queue first so disposal can't cancel the new claim.
    pub(crate) fn stage_move(&self, state: &mut State, group: Uuid, owner: Who, now: Duration) -> Option<Uuid> {
        let mut ordered: Vec<_> = state.slots.values().filter(|s| s.group == group).map(|s| (s.order, s.who)).collect();
        ordered.sort_unstable_by_key(|&(order, _)| order);
        let selected: Vec<_> = ordered.into_iter().map(|(_, who)| who).collect();
        // A mixed selection is one attempt. A device with no previous
        // stream must not resurrect its part of a superseded attempt.
        if state.slots.values().any(|s| s.group == group && s.attempt) {
            for slot in state.slots.values_mut().filter(|s| s.group == group) {
                slot.attempt = true;
            }
        }
        let source = state.begin_move(group, owner, &selected, now, self);
        let obsolete: Vec<_> = state
            .slots
            .iter()
            .filter_map(|(&id, s)| {
                (s.group != group && selected.contains(&s.who) && (s.attempt || s.session.is_none())).then_some(id)
            })
            .collect();
        for id in obsolete {
            if let Some(slot) = state.slots.get(&id) {
                let next = state.slots.iter().find(|(_, n)| n.group == group && n.who == slot.who).map(|(&id, _)| id);
                state.redirect_kept(slot.session.unwrap_or(id), next);
            }
            self.release_slot(state, id);
        }
        source
    }
}
