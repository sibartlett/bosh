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

enum Outcome {
    Pending,
    Stay,
    Continue(Uuid),
}

pub(crate) struct Transfer {
    pub source: Uuid,
    profile: Uuid,
    /// Only the players from the source. Additions are slots on a
    /// destination and can never keep a returned player's claim alive.
    originals: Vec<Move>,
    /// The first continuing selection takes precedence on a split.
    destinations: Vec<Uuid>,
    writers: HashMap<Uuid, Writer>,
}

/// Keep the play even if the stream limit ends its last writer before
/// the first new stream registers, or upkeep forgets that session.
struct Writer {
    owner: Uuid,
    destination: Uuid,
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
    fn of(session: &Session, destination: Uuid, now: Duration) -> Self {
        Self {
            owner: session.queue_id(),
            destination,
            work: session.work,
            position: session.position,
            record: session.carried_record(now),
            viewing: session.viewing.clone(),
        }
    }
}

impl Transfer {
    fn participant(&self, who: Who) -> bool {
        self.originals.iter().any(|m| m.who == who && (m.current.is_some() || m.pending.is_some()))
    }

    fn redirect(&mut self, group: Uuid, selected: &[Who], moving: &[Uuid]) -> Vec<Uuid> {
        for m in &mut self.originals {
            if (m.current.is_some() || m.pending.is_some()) && selected.contains(&m.who) {
                m.pending = Some(group);
            }
        }
        // Only a whole move of the current writer can carry its row.
        // A player who keeps playing in a detached group keeps writing it.
        for (&profile, writer) in &mut self.writers {
            let still_pending =
                self.originals.iter().any(|m| m.who.profile == profile && m.pending == Some(writer.destination));
            if moving.contains(&writer.owner) || (writer.owner == self.source && !still_pending) {
                writer.destination = group;
            }
        }
        let mut detached = Vec::new();
        self.destinations.retain(|&g| {
            let stays = self.originals.iter().any(|m| m.current == Some(g) || m.pending == Some(g));
            if !stays {
                detached.push(g);
            }
            stays
        });
        self.writers.retain(|_, w| !detached.contains(&w.owner) || w.destination == group);
        self.destinations.push(group);
        detached
    }

    fn left(&mut self, group: Uuid, who: Who) {
        for member in self.originals.iter_mut().filter(|m| m.who == who) {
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

    fn outcome(&self, state: &State) -> Outcome {
        // A failed attempt returns to its fallback. A disconnect removes
        // both ends. A return settles the claim even if additions wait.
        if self.originals.iter().any(|m| m.current == Some(self.source) && m.pending.is_none()) {
            return Outcome::Stay;
        }
        if self.originals.iter().any(|m| m.pending.is_some() && m.current.is_some()) {
            return Outcome::Pending;
        }
        if state.slots.values().any(|s| s.group == self.source && !s.attempt) {
            return Outcome::Stay;
        }

        // Once the fallback is gone a peer can take delivery for a
        // waiting player. Resolve competing claims in selection order.
        for &group in &self.destinations {
            if self.originals.iter().any(|m| m.current == Some(group)) {
                return Outcome::Continue(group);
            }
            if self.originals.iter().any(|m| m.pending == Some(group)) && !state.group_started(group) {
                return Outcome::Pending;
            }
        }
        // Nobody can return. Even a player added last can continue the
        // play, but it must actually start before it can take the queue.
        if let Some(&group) = self.destinations.iter().find(|&&g| state.group_started(g)) {
            Outcome::Continue(group)
        } else if self.destinations.iter().any(|&g| state.group_active(g)) {
            Outcome::Pending
        } else {
            Outcome::Stay
        }
    }

    pub(crate) fn hand_over(&self, state: &mut State, group: Uuid) {
        for slot in state.slots.values_mut().filter(|s| s.group == group) {
            slot.inherited = self.participant(slot.who);
        }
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

    /// A confirmed group, an initial play with its own membership, or
    /// an independent play. Never follow the newest tentative request.
    pub(super) fn fallback(&self, who: Who) -> Option<Uuid> {
        self.slots.values().filter(|s| s.who == who && !s.attempt).max_by_key(|s| s.order).map(|s| s.group).or_else(
            || {
                self.sessions
                    .values()
                    .filter(|s| s.ended.is_none() && s.together.is_none() && is_replaced(s, who, None))
                    .max_by_key(|s| (s.kept.is_none(), s.id))
                    .map(|s| s.id)
            },
        )
    }

    /// A group can release only the plays its devices are replacing,
    /// in selection order. Recheck after media startup in case a player
    /// stayed, returned or joined meanwhile.
    fn moving(&self, group: Uuid) -> Vec<Uuid> {
        let mut sources: Vec<_> =
            self.slots.values().filter(|s| s.group == group).filter_map(|s| Some((s.order, s.fallback?))).collect();
        sources.sort_unstable();
        let mut moving = Vec::new();
        for (_, source) in sources {
            if !moving.contains(&source)
                && self.slots.values().filter(|s| s.group == source && !s.attempt).all(|s| {
                    self.slots
                        .values()
                        .any(|n| n.group == group && n.who == s.who && n.order > s.order && n.fallback == Some(source))
                })
            {
                moving.push(source);
            }
        }
        moving
    }

    pub(super) fn transfer(&self, group: Uuid, counted: &[Uuid]) -> Option<Uuid> {
        self.moving(group).into_iter().find(|&source| {
            counted.iter().filter_map(|id| self.sessions.get(id)).any(|s| s.queue_id() == source)
                && !self.slots.values().any(|s| s.group == source && s.attempt && s.session.is_some())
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
            .any(|t| t.source == id && t.originals.iter().any(|m| m.current == Some(id) && m.pending.is_some()))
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
        if let Some(member) = t.originals.iter_mut().find(|m| m.who == who && m.pending == Some(group)) {
            member.pending = None;
            member.current = Some(group);
        }

        // History follows the chosen destination as soon as a player of
        // this profile confirms. A stalled peer can delay the queue, but
        // cannot cost this play its elapsed time at shutdown.
        let Some(writer) = t.writers.get_mut(&who.profile) else { return };
        if writer.owner == group || writer.destination != group {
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
            *writer = Writer::of(previous, group, now);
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
                *writer = Writer::of(s, writer.destination, now);
            }
        }
    }

    pub(crate) fn awaiting_transfer(&self, group: Uuid) -> bool {
        self.transfers.iter().any(|t| t.involves(group))
    }

    pub(crate) fn resolved(&mut self) -> Option<(Transfer, Option<Uuid>)> {
        let (index, winner) = self.transfers.iter().enumerate().find_map(|(index, t)| {
            let winner = match t.outcome(self) {
                Outcome::Pending => return None,
                Outcome::Stay => None,
                Outcome::Continue(g) => self.queues.waiting_for(g, t.source).then_some(g),
            };
            Some((index, winner))
        })?;
        Some((self.transfers.swap_remove(index), winner))
    }

    fn begin_move(
        &mut self,
        group: Uuid,
        owner: Who,
        selected: &[Who],
        now: Duration,
        playback: &Playback,
    ) -> Option<Uuid> {
        let moving = self.moving(group);
        for &who in selected {
            let fallback = self.slots.values().find(|s| s.group == group && s.who == who)?.fallback;
            // A reservation can locate a move after the limit ended its
            // source. It never gives an added player the original's rights.
            if let Some(index) = self.transfers.iter().position(|t| {
                t.profile == owner.profile
                    && t.participant(who)
                    && fallback.is_none_or(|id| id == t.source || t.involves(id))
            }) {
                let t = &self.transfers[index];
                let source = t.source;
                let inherit = t.participant(owner)
                    || self.slots.values().any(|s| {
                        s.who == owner
                            && !s.attempt
                            && moving.contains(&s.group)
                            && self.queues.waiting_for(s.group, source)
                    });
                let detached = self.transfers[index].redirect(group, selected, &moving);
                for prior in detached {
                    self.separate_queue(prior, || playback.new_id());
                }
                return inherit.then_some(source);
            }
            let Some(source) = fallback.filter(|id| moving.contains(id)) else { continue };
            if self.transfers.iter().any(|t| t.source == source || t.involves(source)) {
                continue;
            }
            let independent = self.sessions.contains_key(&source);
            if !independent && self.queues.group_owner(source) != Some(owner.profile) {
                continue;
            }
            let originals: Vec<_> = if independent {
                vec![Move { who, current: Some(source), pending: Some(group) }]
            } else {
                self.slots
                    .values()
                    .filter(|s| s.group == source && (!s.attempt || s.inherited && selected.contains(&s.who)))
                    .map(|s| Move { who: s.who, current: (!s.attempt).then_some(source), pending: Some(group) })
                    .collect()
            };
            let inherit = originals.iter().any(|m| m.who == owner)
                || self.queues.owned_by(source, owner) && self.members(source).any(|m| m == owner);
            let writers = self
                .sessions
                .values()
                .filter(|s| s.ended.is_none() && !s.follower && s.queue_id() == source)
                .map(|s| (s.profile, Writer::of(s, group, now)))
                .collect();
            self.transfers.push(Transfer {
                source,
                profile: owner.profile,
                originals,
                writers,
                destinations: vec![group],
            });
            return inherit.then_some(source);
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
