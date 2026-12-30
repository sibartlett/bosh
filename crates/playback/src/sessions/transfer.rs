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

struct Selected {
    ticket: Uuid,
    who: Who,
    order: u64,
    source: Option<Uuid>,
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
    /// Losing a fallback to a limit or its deadline permits a retry.
    /// Leaving or starting another play gives up that claim.
    retry: Option<Who>,
    /// Profile to History row. State keeps one writer per row.
    rows: HashMap<Uuid, Uuid>,
}

/// Keep the play even if the stream limit ends its last writer before
/// the first new stream registers, or upkeep forgets that session.
pub(super) struct Writer {
    owner: Uuid,
    work: Uuid,
    position: i64,
    record: Record,
    viewing: catalog::Viewing,
}

impl Session {
    pub(super) fn queue_id(&self) -> Uuid {
        self.synchronized.map_or(self.id, |b| b.group)
    }

    pub(super) fn carried_record(&self, now: Duration) -> Record {
        let elapsed = self.ended.unwrap_or(now).saturating_sub(self.last_report);
        let mut record = self.record.carried(self.id, self.state, elapsed);
        record.finished |= catalog::past_watched(self.position, self.duration, self.credits);
        record
    }
}

impl Writer {
    fn stays(
        &self,
        profile: Uuid,
        slots: &HashMap<Uuid, super::synchronized::Slot>,
        sessions: &HashMap<Uuid, Session>,
        moving: &[Uuid],
    ) -> bool {
        if moving.contains(&self.owner) {
            return false;
        }
        slots.values().any(|s| s.group == self.owner && s.who.profile == profile && s.work == self.work && !s.attempt)
            || sessions
                .get(&self.owner)
                .is_some_and(|s| s.ended.is_none() && !s.follower && !s.record.handed && s.record.id == self.record.id)
    }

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
    fn participant(&self, who: Who) -> bool {
        self.originals.iter().any(|m| m.who == who)
    }

    fn redirect(&mut self, group: Uuid, selected: &[Selected]) -> Vec<Uuid> {
        for m in &mut self.originals {
            if selected.iter().any(|n| n.who == m.who) {
                m.pending = Some(group);
            }
        }
        let detached: Vec<_> = self
            .destinations
            .extract_if(.., |&mut g| !self.originals.iter().any(|m| m.current == Some(g) || m.pending == Some(g)))
            .collect();
        self.destinations.push(group);
        detached
    }

    fn left(&mut self, group: Uuid, who: Who) {
        self.originals.retain_mut(|member| {
            if member.who != who {
                return true;
            }
            if member.current == Some(group) {
                member.current = None;
            }
            if member.pending == Some(group) {
                member.pending = None;
            }
            member.current.is_some() || member.pending.is_some()
        });
    }

    pub(super) fn involves(&self, group: Uuid) -> bool {
        self.destinations.contains(&group)
    }

    fn owns_history(&self, state: &State, s: &Session) -> bool {
        s.synchronized.is_some_and(|b| self.involves(b.group))
            && self.rows.get(&s.profile).and_then(|id| state.transfer_writers.get(id)).is_some_and(|w| w.work == s.work)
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
        if state.slots.values().any(|s| s.group == self.source && s.participates()) {
            return Outcome::Stay;
        }

        // A selection led by another device may be continuing History
        // while it uses its own list. Only compare actual queue claims.
        let claims = self.destinations.iter().copied().filter(|&g| state.queues.waiting_for(g, self.source));
        for group in claims.clone() {
            if self.originals.iter().any(|m| m.current == Some(group)) {
                return Outcome::Continue(group);
            }
            if self.originals.iter().any(|m| m.pending == Some(group)) {
                // Once the fallback is gone a peer can take delivery, but
                // cannot settle a contest between two original players.
                if !state.group_started(group)
                    || self.originals.iter().any(|m| {
                        m.current.or(m.pending).is_some_and(|g| g != group && state.queues.waiting_for(g, self.source))
                    })
                {
                    return Outcome::Pending;
                }
                return Outcome::Continue(group);
            }
        }
        // Nobody can return. Even a player added last can continue the
        // play, but it must actually start before it can take the queue.
        if let Some(group) = claims.clone().find(|&g| state.group_started(g)) {
            Outcome::Continue(group)
        } else if claims.clone().any(|g| state.group_active(g)) || self.originals.iter().any(|m| m.pending.is_some()) {
            Outcome::Pending
        } else {
            Outcome::Stay
        }
    }

    /// Reevaluate on confirmation. The first destination might have
    /// disappeared, or its player may have returned after a redirect.
    fn continues(&self, state: &State, group: Uuid, profile: Uuid, work: Uuid) -> bool {
        let route = self.destinations.iter().find(|&&g| {
            self.originals.iter().any(|m| m.who.profile == profile && m.pending.or(m.current) == Some(g))
                && state.slots.values().any(|s| s.group == g && s.who.profile == profile && s.work == work)
        });
        route.is_none_or(|&g| g == group)
    }

    pub(crate) fn mark_inherited(&self, state: &mut State, group: Uuid) {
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
            s.profile == profile && !s.follower && s.ended.is_none() && s.synchronized.is_some_and(|b| b.group == group)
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
    pub(super) fn selection_source(&self, who: Who) -> Option<Uuid> {
        self.slots
            .values()
            .filter(|s| s.who == who && s.participates())
            .max_by_key(|s| s.order)
            .map(|s| s.group)
            .or_else(|| {
                self.sessions
                    .values()
                    .filter(|s| s.ended.is_none() && s.synchronized.is_none() && is_replaced(s, who, None))
                    .max_by_key(|s| (s.kept.is_none(), s.id))
                    .map(|s| s.id)
            })
    }

    fn selection(&self, group: Uuid) -> Vec<Selected> {
        let mut selected: Vec<_> = self
            .slots
            .iter()
            .filter(|(_, s)| s.group == group)
            .map(|(&ticket, s)| Selected { ticket, who: s.who, order: s.order, source: s.source })
            .collect();
        selected.sort_unstable_by_key(|n| n.order);
        selected
    }

    /// A group can release only the plays its devices are replacing,
    /// in selection order. Recheck after media startup in case a player
    /// stayed, returned or joined meanwhile.
    fn moving(&self, selected: &[Selected]) -> Vec<Uuid> {
        let mut moving = Vec::new();
        for source in selected.iter().filter_map(|n| n.source) {
            if !moving.contains(&source)
                && self
                    .slots
                    .values()
                    .filter(|s| s.group == source && s.participates())
                    .all(|s| selected.iter().any(|n| n.who == s.who && n.order > s.order && n.source == Some(source)))
            {
                moving.push(source);
            }
        }
        moving
    }

    pub(super) fn transfer(&self, group: Uuid, counted: &[Uuid]) -> Option<Uuid> {
        self.moving(&self.selection(group)).into_iter().find(|&source| {
            counted.iter().filter_map(|id| self.sessions.get(id)).any(|session| {
                session.queue_id() == source
                    && !self.slots.values().any(|s| {
                        s.group == source && s.who.profile == session.profile && s.attempt && s.session.is_some()
                    })
            })
        })
    }

    pub(super) fn releasing_at_limit(&mut self, source: Uuid, profile: Uuid) {
        if let Some(t) = self.transfers.iter_mut().find(|t| t.source == source && t.profile == profile) {
            t.retry = t.originals.iter().find(|m| self.queues.owned_by(source, m.who)).map(|m| m.who);
        }
    }

    pub(super) fn displacing_fallback(&mut self, id: Uuid) {
        if let Some(s) = self.sessions.get(&id)
            && self.queues.owned_by(s.queue_id(), Who { profile: s.profile, device: s.device })
        {
            self.releasing_at_limit(s.queue_id(), s.profile);
        }
    }

    pub(super) fn cancel_retry(&mut self, who: Who) {
        for t in &mut self.transfers {
            if t.retry == Some(who) {
                t.retry = None;
            }
        }
    }

    /// A move carries History on confirmation, not when media loads.
    pub(super) fn transfers_history(&self, previous: &Session, next: &Session) -> bool {
        let Some(binding) = next.synchronized else { return false };
        // Don't borrow an unrelated play on another selected device.
        // It must still close its own row when the device switches.
        previous.queue_id() != binding.group && self.transfers.iter().any(|t| t.owns_history(self, next))
    }

    pub(super) fn cancel_unloaded(&mut self, who: Who) {
        self.cancel_retry(who);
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

    pub(super) fn remove_player(&mut self, ticket: Uuid) -> Option<super::synchronized::Slot> {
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
        if let Some(binding) = s.synchronized {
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
        if let Some(row) = self.returning_row(s) {
            self.restore_writer(row, id, playback.now());
        } else if let Some(s) = self.sessions.get_mut(&id) {
            s.record = Record::new(playback.new_id(), playback.wall_ms());
            s.follower = false;
            s.state = PlayState::Buffering;
            s.last_report = playback.now();
            s.dirty = true;
        }
    }

    pub(super) fn moved(&mut self, group: Uuid, who: Who, now: Duration) {
        self.cancel_retry(who);
        for t in self.transfers.iter_mut().filter(|t| t.involves(group)) {
            if let Some(member) = t.originals.iter_mut().find(|m| m.who == who && m.pending == Some(group)) {
                member.pending = None;
                member.current = Some(group);
            }
        }
        if !self.awaiting_transfer(group) {
            return;
        }
        let Some(next) = self.group_writer(group, who.profile) else { return };
        if next.record.shown {
            return;
        }
        let id = next.id;
        let selected = self.selection(group);
        let moving = self.moving(&selected);
        // Only one row per profile can continue. Prefer the first
        // selected matching play. A split cannot move a live row twice.
        let candidate = self
            .transfers
            .iter()
            .filter(|t| t.involves(group) && t.continues(self, group, who.profile, next.work))
            .filter_map(|t| {
                let row = *t.rows.get(&who.profile)?;
                let w = self.transfer_writers.get(&row)?;
                if w.work != next.work
                    || (w.owner != group
                        && w.owner != t.source
                        && w.stays(who.profile, &self.slots, &self.sessions, &moving))
                {
                    return None;
                }
                let rank = selected.iter().position(|n| t.participant(n.who)).unwrap_or(selected.len());
                Some((rank, t.source, row))
            })
            .min();
        if let Some((_, _, row)) = candidate
            && row != next.record.id
        {
            self.move_writer(row, id, now);
        }
    }

    fn move_writer(&mut self, row: Uuid, id: Uuid, now: Duration) {
        let Some(writer) = self.transfer_writers.get_mut(&row) else { return };
        if let Some(previous) = self.sessions.values().find(|s| {
            s.ended.is_none() && !s.follower && s.queue_id() == writer.owner && s.record.id == writer.record.id
        }) {
            *writer = Writer::of(previous, now);
        }
        if let Some(old) = writer.record.from.and_then(|id| self.sessions.get_mut(&id))
            && old.record.id == row
        {
            old.follower = true;
        }
        let Some(next) = self.sessions.get_mut(&id) else { return };
        next.follower = false;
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
        writer.owner = next.queue_id();
    }

    /// A quality change can replace the independent session while
    /// its peers are still loading the group.
    pub(super) fn independent_writer(&mut self, session: &Session, now: Duration) {
        if let Some(writer) = self.transfer_writers.get_mut(&session.record.id) {
            *writer = Writer::of(session, now);
        }
    }

    pub(super) fn writer_ended(&mut self, id: Uuid, now: Duration) {
        let Some(s) = self.sessions.get(&id) else { return };
        for t in &mut self.transfers {
            if t.source == id {
                t.left(id, Who { profile: s.profile, device: s.device });
            }
        }
        let row = s.record.id;
        let Some(writer) = self.transfer_writers.get_mut(&row) else { return };
        if s.follower || writer.owner != s.queue_id() {
            return;
        }
        *writer = Writer::of(s, now);
    }

    /// The last writer can leave before any original loads. Restore its
    /// row on a return, never merely because a session ended (shutdown
    /// also ends the active play and its fallbacks, in either order).
    fn returning_row(&self, s: &Session) -> Option<Uuid> {
        let source = s.queue_id();
        let who = Who { profile: s.profile, device: s.device };
        // The fallback may itself still be waiting for the queue. Only
        // a confirmed player returning to that play can resume its row.
        self.transfers
            .iter()
            .filter(|t| t.originals.iter().any(|m| m.who == who && m.current == Some(source) && m.pending.is_none()))
            .filter_map(|t| {
                let row = *t.rows.get(&s.profile)?;
                let writer = self.transfer_writers.get(&row)?;
                (s.work == writer.work
                    && writer.owner != source
                    && !writer.stays(s.profile, &self.slots, &self.sessions, &[]))
                .then_some((t.source != source, t.source, row))
            })
            .min()
            .map(|(_, _, row)| row)
    }

    fn restore_writer(&mut self, row: Uuid, id: Uuid, now: Duration) {
        self.move_writer(row, id, now);
        // Take the first sample on return even if the old play was
        // already playing when the other device took over.
        if let Some(s) = self.sessions.get_mut(&id) {
            s.state = PlayState::Buffering;
        }
    }

    fn restore_returned(&mut self, source: Uuid, now: Duration) {
        let mut returned: Vec<_> = self
            .sessions
            .values()
            .filter(|s| s.ended.is_none() && s.follower && s.queue_id() == source)
            .filter_map(|s| Some((s.profile, self.returning_row(s)?, s.id)))
            .collect();
        returned.sort_unstable();
        for (profile, row, id) in returned {
            if self.group_writer(source, profile).is_none() {
                self.restore_writer(row, id, now);
            }
        }
    }

    fn forget_unused_writers(&mut self) {
        self.transfer_writers.retain(|row, _| self.transfers.iter().any(|t| t.rows.values().any(|id| id == row)));
    }

    pub(crate) fn awaiting_transfer(&self, group: Uuid) -> bool {
        self.transfers.iter().any(|t| t.involves(group))
    }

    pub(crate) fn resolved(&mut self, now: Duration) -> Option<(Transfer, Option<Uuid>)> {
        let (index, winner) = self.transfers.iter().enumerate().find_map(|(index, t)| {
            let winner = match t.outcome(self) {
                Outcome::Pending => return None,
                Outcome::Stay => None,
                Outcome::Continue(g) => Some(g),
            };
            Some((index, winner))
        })?;
        self.restore_returned(winner.unwrap_or(self.transfers[index].source), now);
        let resolved = self.transfers.swap_remove(index);
        self.forget_unused_writers();
        Some((resolved, winner))
    }

    fn source_transfer(&mut self, source: Uuid, selected: &[Selected], now: Duration) -> Option<Transfer> {
        let profile = self.sessions.get(&source).map(|s| s.profile).or_else(|| self.queues.group_owner(source))?;
        let originals = if let Some(s) = self.sessions.get(&source) {
            vec![Move { who: Who { profile: s.profile, device: s.device }, current: Some(source), pending: None }]
        } else {
            self.slots
                .values()
                .filter(|s| {
                    s.group == source
                        && (s.participates()
                            || self.queues.owned_by(source, s.who) && selected.iter().any(|n| n.who == s.who))
                })
                .map(|s| Move { who: s.who, current: (!s.attempt).then_some(source), pending: None })
                .collect()
        };
        let rows = self
            .sessions
            .values()
            .filter(|s| s.ended.is_none() && !s.follower && s.queue_id() == source)
            .map(|s| {
                self.transfer_writers.entry(s.record.id).or_insert_with(|| Writer::of(s, now));
                (s.profile, s.record.id)
            })
            .collect();
        Some(Transfer { source, profile, originals, rows, retry: None, destinations: Vec::new() })
    }

    fn begin_move(
        &mut self,
        group: Uuid,
        owner: Who,
        selected: &[Selected],
        now: Duration,
        playback: &Playback,
    ) -> Option<Uuid> {
        let moving = self.moving(selected);
        // Register each whole source before redirecting any of them.
        // Different plays can merge, but only the first device can name
        // a queue. Other sources must still learn where their players go.
        for &source in &moving {
            if self.transfers.iter().any(|t| t.source == source) || self.queues.claims_queue(source) {
                continue;
            }
            if let Some(transfer) = self.source_transfer(source, selected, now) {
                self.transfers.push(transfer);
            }
        }
        let mut claim = None;
        let mut detached = Vec::new();
        for t in &mut self.transfers {
            if moving.contains(&t.source) {
                for slot in self.slots.values().filter(|s| s.group == t.source && !s.attempt) {
                    if !t.participant(slot.who) {
                        t.originals.push(Move { who: slot.who, current: Some(t.source), pending: None });
                    }
                }
            }
            if !selected.iter().any(|n| t.participant(n.who)) {
                continue;
            }
            // A limit or deadline may have ended the source before the
            // first device's load failed. Its own list is still pinned
            // for a retry with every remaining original player.
            let retry = selected.first().is_some_and(|n| n.source.is_none())
                && t.retry == Some(owner)
                && t.originals.iter().all(|m| selected.iter().any(|n| n.who == m.who));
            if retry && !t.participant(owner) {
                t.originals.push(Move { who: owner, current: None, pending: None });
            }
            let leads = t.participant(owner)
                || self.slots.values().any(|s| {
                    s.who == owner
                        && !s.attempt
                        && moving.contains(&s.group)
                        && self.queues.waiting_for(s.group, t.source)
                });
            if t.profile == owner.profile && leads {
                let direct = selected.first().is_some_and(|n| n.source == Some(t.source));
                claim =
                    Some(claim.map_or((!direct, t.source), |previous| std::cmp::min(previous, (!direct, t.source))));
            }
            let source = t.source;
            let prior = t.redirect(group, selected);
            // A live play left behind keeps its writer. Empty reservations
            // cannot strand the last saved copy of a departed player's row.
            t.rows.retain(|profile, row| {
                let Some(w) = self.transfer_writers.get(row) else { return false };
                !prior.contains(&w.owner) || !w.stays(*profile, &self.slots, &self.sessions, &moving)
            });
            detached.extend(prior.into_iter().map(|g| (source, g)));
        }
        self.forget_unused_writers();
        for (source, prior) in detached {
            if self.queues.waiting_for(prior, source) || !self.awaiting_transfer(prior) {
                self.separate_queue(prior, || playback.new_id());
            }
        }
        claim.map(|(_, source)| source)
    }
}

impl Playback {
    /// Retire an earlier, unconfirmed replacement, never its fallback.
    /// Redirect the queue first so disposal can't cancel the new claim.
    pub(crate) fn stage_move(&self, state: &mut State, group: Uuid, owner: Who, now: Duration) -> Option<Uuid> {
        let selected = state.selection(group);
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
            .filter(|(_, s)| s.group != group && (s.attempt || s.session.is_none()))
            .filter_map(|(&id, s)| {
                let next = selected.iter().find(|n| n.who == s.who)?;
                Some((id, s.session.unwrap_or(id), next.ticket))
            })
            .collect();
        for (id, previous, next) in obsolete {
            state.redirect_kept(previous, Some(next));
            self.release_slot(state, id);
        }
        source
    }
}
