//! A place in a synchronized session is reserved before its player asks
//! for media. The reservation and the session use the same lock, so a
//! late play can't acquire a stream discount or displace a newer play.

use uuid::Uuid;

use super::access::LimitsWait;
use super::ending::end;
use super::{PlayError, PlayRequest, PlayState, Playback, Played, Report, State, Who};

#[derive(Clone, Copy)]
pub(super) struct Binding {
    pub ticket: Uuid,
    pub group: Uuid,
}

pub(super) struct Slot {
    group: Uuid,
    pub who: Who,
    work: Uuid,
    pub session: Option<Uuid>,
    pub position: i64,
    pub state: PlayState,
}

impl Binding {
    pub fn hold(self, state: &mut State, who: Who, work: Uuid, replaces: Option<Uuid>, id: Uuid) -> bool {
        let Some(slot) = state.slots.get_mut(&self.ticket) else { return false };
        if slot.who != who || slot.work != work || slot.session != replaces || slot.group != self.group {
            return false;
        }
        slot.session = Some(id);
        true
    }

    fn peer(self, state: &State, profile: Uuid) -> Option<Uuid> {
        state
            .sessions
            .values()
            .find(|s| s.ended.is_none() && s.profile == profile && s.together.is_some_and(|b| b.group == self.group))
            .map(|s| s.id)
    }

    pub fn has_peer(self, state: &State, profile: Uuid, id: Uuid) -> bool {
        state.sessions.values().any(|s| {
            s.id != id && s.profile == profile && s.ended.is_none() && s.together.is_some_and(|b| b.group == self.group)
        })
    }

    pub fn has_writer(self, state: &State, profile: Uuid) -> bool {
        self.peer(state, profile).is_some()
    }

    pub fn ended(self, state: &mut State, id: Uuid) {
        if state.slots.get(&self.ticket).is_some_and(|s| s.session == Some(id)) {
            state.slots.remove(&self.ticket);
        }
        let Some(old) = state.sessions.get(&id).filter(|s| !s.follower) else { return };
        let Some(peer) = self.peer(state, old.profile) else { return };
        // Carry the same History row and watched marker through a writer
        // leaving. The old session's final write must not race the new one.
        let [Some(old), Some(new)] = state.sessions.get_disjoint_mut([&id, &peer]) else { return };
        new.record = old.record.clone();
        new.record.handed = false;
        new.viewing = old.viewing.clone();
        new.position = old.position;
        new.last_report = old.last_report;
        new.state = old.state;
        new.dirty = old.dirty;
        new.played |= old.played;
        new.follower = false;
        old.follower = true;
    }
}

impl Playback {
    /// A private, random ticket for a single member. A new title needs a
    /// fresh ticket, including when the same work plays twice.
    pub fn reserve_player(&self, group: Uuid, who: Who, work: Uuid, position: i64) -> Uuid {
        let mut bytes = [0; 16];
        self.context().random().fill(&mut bytes);
        let ticket = Uuid::from_bytes(bytes);
        self.state()
            .slots
            .insert(ticket, Slot { group, who, work, session: None, position, state: PlayState::Buffering });
        ticket
    }

    /// None if revoked, Some(None) while loading.
    pub fn reserved_session(&self, ticket: Uuid) -> Option<Option<Uuid>> {
        self.state().slots.get(&ticket).map(|s| s.session)
    }

    pub async fn play_together(&self, who: Who, mut request: PlayRequest, ticket: Uuid) -> Result<Played, PlayError> {
        self.count_play(who.profile)?;
        let group = {
            let state = self.state();
            let slot = state
                .slots
                .get(&ticket)
                .filter(|s| s.who == who && s.work == request.work && s.session == request.replaces)
                .ok_or(PlayError::NotFound)?;
            request.start_ms = Some(slot.position);
            slot.group
        };
        request.keep_previous = false;
        request.queued = Default::default();
        self.play_counted(who, request, false, &LimitsWait::default(), Some(Binding { ticket, group })).await
    }

    /// Publish the clock under the session lock. Reports queued behind
    /// another change read the newest value when they actually run.
    pub fn player_position(&self, ticket: Uuid, position: Option<i64>, playing: PlayState) {
        let mut state = self.state();
        let Some(slot) = state.slots.get_mut(&ticket) else { return };
        let position = position.unwrap_or(slot.position);
        slot.position = position;
        slot.state = playing;
        let Some(id) = slot.session else { return };
        let profile = slot.who.profile;
        let this = self.clone();
        tokio::spawn(async move {
            let report = Report { position_ms: position, state: playing, measures: Default::default(), touched: false };
            let _ = this.report_at_clock(profile, id, report, true).await;
        });
    }

    pub fn release_player(&self, ticket: Uuid) {
        let mut state = self.state();
        let Some(slot) = state.slots.remove(&ticket) else { return };
        let Some(id) = slot.session else { return };
        if let Some(s) = state.sessions.get_mut(&id).filter(|s| s.played || slot.state == PlayState::Playing) {
            s.position = slot.position.min(s.duration.unwrap_or(i64::MAX));
            s.dirty = true;
        }
        if let Some(ended) = end(&mut state, id, self.now()) {
            let this = self.clone();
            tokio::spawn(async move { this.finish(ended).await });
        }
    }
}
