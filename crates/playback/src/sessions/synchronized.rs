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
    implicit_retry: bool,
}

#[derive(Clone, Copy)]
pub struct CanceledEncoding {
    pub media: Uuid,
    pub at_ms: i64,
}

pub(super) struct Slot {
    pub order: u64,
    pub occurrence: u64,
    pub(super) sign_in: Option<Uuid>,
    connection: Option<tokio::sync::watch::Sender<()>>,
    pub group: Uuid,
    pub attempt: bool,
    /// Only the initial selection can authorize replacing another play.
    pub source: Option<Uuid>,
    /// A late join from an idle device has no play to protect.
    idle_join: bool,
    /// An original player whose fallback ended at capacity can still
    /// lead a complete redirect of the queue its peers picked up.
    pub inherited: bool,
    pub who: Who,
    pub(super) work: Uuid,
    pub session: Option<Uuid>,
    // A later Stopped can name this stream until a replacement takes over.
    canceled: Option<CanceledEncoding>,
    /// A peer on the same profile can advance progress but can never
    /// confirm that this device has switched to the new stream.
    started: bool,
    resume: bool,
    provisional: Option<Uuid>,
    loaded: Option<(i64, Option<i64>, Option<Vec<Uuid>>)>,
    pub position: i64,
    pub state: PlayState,
}

impl Slot {
    /// An inherited player may have lost its fallback at capacity.
    /// Its place on the source list still counts until it leaves.
    pub(super) fn participates(&self) -> bool {
        !self.attempt || self.inherited
    }
}

impl State {
    pub(crate) fn group_started(&self, group: Uuid) -> bool {
        self.slots.values().any(|s| s.group == group && s.started)
    }

    pub(super) fn newer_reservation(&self, who: Who, order: u64) -> bool {
        self.slots.values().any(|s| s.who == who && s.order > order)
    }
}

impl Slot {
    fn matches(&self, who: Who, work: Uuid, replaces: Option<Uuid>) -> bool {
        self.who == who
            && self.work == work
            && self.session == replaces
            && self.connection.as_ref().is_none_or(|sender| !sender.is_closed())
    }
}

impl Binding {
    pub fn hold(self, state: &mut State, who: Who, work: Uuid, replaces: Option<Uuid>, id: Uuid) -> bool {
        let Some(order) = state.slots.get(&self.ticket).map(|slot| slot.order) else { return false };
        if state.newer_reservation(who, order) {
            return false;
        }
        let Some(slot) = state.slots.get_mut(&self.ticket) else { return false };
        if !slot.matches(who, work, replaces) || slot.group != self.group || (self.implicit_retry && slot.started) {
            return false;
        }
        slot.session = Some(id);
        slot.canceled = None;
        slot.started = false;
        slot.loaded = None;
        true
    }

    pub fn peer(self, state: &State, profile: Uuid, except: Uuid) -> Option<Uuid> {
        state
            .sessions
            .values()
            .find(|s| {
                s.id != except
                    && s.profile == profile
                    && s.ended.is_none()
                    && s.synchronized.is_some_and(|b| b.group == self.group)
            })
            .map(|s| s.id)
    }

    pub fn cancel_encoding(self, state: &mut State, id: Uuid, at_ms: i64) {
        if let Some(slot) = state.slots.get_mut(&self.ticket)
            && slot.connection.is_some()
            && slot.session == Some(id)
        {
            slot.session = None;
            slot.canceled = Some(CanceledEncoding { media: id, at_ms });
            slot.started = false;
            slot.loaded = None;
        }
    }

    pub fn ended(self, state: &mut State, id: Uuid) {
        if state.slots.get(&self.ticket).is_some_and(|s| s.session == Some(id)) {
            state.remove_player(self.ticket);
        }
        let Some(old) = state.sessions.get(&id).filter(|s| !s.follower) else { return };
        let Some(peer) = self.peer(state, old.profile, id) else { return };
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
    pub(crate) async fn flush_group(&self, group: Uuid, profile: Uuid) {
        let writer = self.state().group_writer(group, profile).map(|s| s.id);
        if let Some(id) = writer {
            self.write(id).await;
        }
    }

    /// A device-specific list follows an independent play. Synchronized
    /// media ids never hold queues, so stage the list on the device.
    pub(crate) fn independent_session(&self, profile: Uuid, device: Uuid) -> Option<Uuid> {
        let id = self.live_session(profile, device)?;
        self.state().sessions.get(&id)?.synchronized.is_none().then_some(id)
    }

    /// Only the queue owner's remotes may receive the shared queue id.
    pub fn remote_queue(&self, profile: Uuid, device: Uuid) -> Option<Uuid> {
        let id = self.live_session(profile, device)?;
        let group = self.state().sessions.get(&id)?.synchronized.map(|b| b.group);
        match group {
            Some(group) => (self.queue_owner(group) == Some(profile)).then_some(group),
            None => Some(id),
        }
    }

    /// A private, random ticket for a single member. A new title needs a
    /// fresh ticket, including when the same work plays twice.
    pub fn reserve_player(&self, group: Uuid, who: Who, work: Uuid, position: i64) -> Uuid {
        self.reserve(&mut self.state(), group, who, work, position)
    }

    fn reserve(&self, state: &mut State, group: Uuid, who: Who, work: Uuid, position: i64) -> Uuid {
        let ticket = self.player_id();
        state.reservation += 1;
        let order = state.reservation;
        let source = state.selection_source(who);
        let joining = state.awaiting_transfer(group) || state.queues.group_owner(group).is_some();
        let replacing = source.is_some() || state.slots.values().any(|s| s.who == who);
        let occurrence = state.slots.values().filter(|s| s.group == group).map(|s| s.occurrence).max().unwrap_or(0);
        state.slots.insert(
            ticket,
            Slot {
                order,
                occurrence,
                sign_in: None,
                connection: None,
                attempt: replacing || joining,
                source: source.filter(|_| !joining),
                idle_join: joining && !replacing,
                inherited: false,
                group,
                who,
                work,
                session: None,
                canceled: None,
                started: false,
                position,
                resume: false,
                provisional: None,
                loaded: None,
                state: PlayState::Buffering,
            },
        );
        ticket
    }

    pub fn prepare_copy(&self, ticket: Uuid, copy: Uuid, resume: bool) {
        if let Some(slot) = self.state().slots.get_mut(&ticket) {
            slot.provisional = Some(copy);
            slot.resume = resume;
        }
    }

    /// Unlike the initial choice of timeline, checking an end report
    /// must not consume the loaded copy or rely on it still being pending.
    pub fn player_duration(&self, ticket: Uuid, media: Uuid) -> Option<Option<i64>> {
        let state = self.state();
        let slot = state.slots.get(&ticket)?;
        if slot.session.or(slot.canceled.map(|c| c.media)) != Some(media) {
            return None;
        }
        Some(state.sessions.get(&media)?.duration)
    }

    pub fn loaded_copy(&self, ticket: Uuid) -> Option<(i64, Option<i64>, Option<Vec<Uuid>>)> {
        self.state().slots.get_mut(&ticket)?.loaded.take()
    }

    /// A transfer is to a membership, which survives a change of title.
    pub fn has_player(&self, group: Uuid, who: Who) -> bool {
        self.state().slots.values().any(|s| s.group == group && s.who == who)
    }

    /// An idle player that joins a paused group can return to that
    /// group once ready. This neither starts History nor ends a fallback.
    pub fn ready_paused_player(&self, ticket: Uuid, media: Option<Uuid>) -> bool {
        let mut state = self.state();
        if let Some(slot) = state.slots.get_mut(&ticket)
            && slot.idle_join
            && media.is_some()
            && slot.session == media
        {
            slot.attempt = false;
            return true;
        }
        false
    }

    /// Only the device's own first playing sample commits its handoff.
    pub fn started_player(&self, ticket: Uuid, media: Option<Uuid>) -> bool {
        let mut state = self.state();
        let Some(slot) = state.slots.get(&ticket) else { return false };
        if state.newer_reservation(slot.who, slot.order) {
            return false;
        }
        let Some(slot) = state.slots.get_mut(&ticket) else { return false };
        let Some(id) = media.filter(|id| Some(*id) == slot.session) else { return false };
        let already_started = std::mem::replace(&mut slot.started, true);
        slot.attempt = false;
        let (group, who) = (slot.group, slot.who);
        state.resume_writer(id, self);
        if already_started {
            return true;
        }
        state.queues.confirmed_device(group, who);
        state.moved(group, who, self.now());
        if !state.queues.claims_queue(group) {
            state.activate_queue(group, || self.new_id());
        }
        let ended = super::ending::end_previous(&mut state, id, self.now());
        for previous in ended {
            let this = self.clone();
            tokio::spawn(async move { this.finish(previous).await });
        }
        true
    }

    /// None if revoked, Some(None) while loading.
    pub fn reserved_session(&self, ticket: Uuid) -> Option<Option<Uuid>> {
        self.player_stream(ticket).map(|(active, _)| active)
    }

    /// Only the active stream can play. The canceled one can report its stop.
    pub fn player_stream(&self, ticket: Uuid) -> Option<(Option<Uuid>, Option<CanceledEncoding>)> {
        self.state().slots.get(&ticket).map(|s| (s.session, s.canceled))
    }

    pub async fn play_synchronized(
        &self,
        who: Who,
        mut request: PlayRequest,
        ticket: Uuid,
    ) -> Result<Played, PlayError> {
        self.count_play(who.profile)?;
        let implicit = request.replaces.is_none();
        let (group, provisional) = {
            let state = self.state();
            // The first response may have been lost. A caller with the
            // same device and ticket can replace its own unplayed stream.
            if implicit {
                request.replaces = state.slots.get(&ticket).filter(|s| !s.started).and_then(|s| s.session);
            }
            let slot = state
                .slots
                .get(&ticket)
                .filter(|s| {
                    s.matches(who, request.work, request.replaces)
                        && s.sign_in.is_none_or(|id| request.client.sign_in == Some(id))
                })
                .ok_or(PlayError::NotFound)?;
            request.start_ms = (!slot.resume || request.replaces.is_some()).then_some(slot.position);
            (slot.group, slot.provisional)
        };
        request.keep_previous = true;
        request.queued = Default::default();
        let binding = Binding { ticket, group, implicit_retry: implicit && request.replaces.is_some() };
        let played = self.play_counted(who, request, false, &LimitsWait::default(), Some(binding), 0).await?;
        let with = if provisional.is_some_and(|copy| copy != played.copy) {
            Some(self.in_file_of(played.copy).await)
        } else {
            None
        };
        if let Some(slot) = self.state().slots.get_mut(&ticket).filter(|s| s.session == Some(played.session)) {
            slot.loaded = Some((played.start_ms, played.duration_ms, with));
        }
        Ok(played)
    }

    /// Publish the clock under the session lock. Reports queued behind
    /// another change read the newest value when they actually run.
    pub fn player_position(&self, ticket: Uuid, position: Option<i64>, playing: PlayState) {
        let mut state = self.state();
        let Some(slot) = state.slots.get_mut(&ticket) else { return };
        if position.is_some() {
            slot.resume = false;
        }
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

    /// Next changes the title, not when the person chose the device.
    /// Keep the membership order across the atomic change of ticket.
    pub fn renew_player(&self, ticket: Uuid, work: Uuid, position: i64) -> Option<Uuid> {
        self.renew_slot(ticket, work, position, None)
    }

    /// Late local stops must never close a replacement on the same ticket.
    pub fn renew_current_player(&self, ticket: Uuid, work: Uuid, position: i64, media: Option<Uuid>) -> Option<Uuid> {
        self.renew_slot(ticket, work, position, Some(media))
    }

    fn renew_slot(&self, ticket: Uuid, work: Uuid, position: i64, expected: Option<Option<Uuid>>) -> Option<Uuid> {
        let next = self.player_id();
        let mut state = self.state();
        if let Some(media) = expected {
            let slot = state.slots.get(&ticket)?;
            if slot.session != media && !slot.canceled.is_some_and(|c| Some(c.media) == media) {
                return None;
            }
        }
        let slot = state.slots.remove(&ticket)?;
        state.redirect_kept(slot.session.unwrap_or(ticket), Some(next));
        self.release_media(&mut state, &slot);
        state.slots.insert(
            next,
            Slot {
                work,
                position,
                session: None,
                canceled: None,
                started: false,
                loaded: None,
                resume: false,
                provisional: None,
                state: PlayState::Buffering,
                // Recovering a receiver keeps the current occurrence.
                occurrence: slot.occurrence + u64::from(expected.is_none()),
                ..slot
            },
        );
        Some(next)
    }

    /// A closed socket cannot resume the old plan. Remove both ends
    /// before deciding whether its queue has a player to return to.
    pub fn disconnect_player(&self, ticket: Uuid) {
        self.disconnect(&mut self.state(), ticket);
    }

    /// A stop report or a stream replacement can race the coordinator.
    /// Keep the retained stream check and the disconnect under one lock.
    pub fn disconnect_if_current(&self, ticket: Uuid, retained: Uuid, media: Uuid) -> bool {
        let mut state = self.state();
        let (Some(departing), Some(staying)) = (state.slots.get(&ticket), state.slots.get(&retained)) else {
            return false;
        };
        // A disconnect also withdraws earlier reservations on that device.
        if departing.group != staying.group || departing.who == staying.who || staying.session != Some(media) {
            return false;
        }
        self.disconnect(&mut state, ticket);
        true
    }

    fn disconnect(&self, state: &mut State, ticket: Uuid) {
        let Some(slot) = state.slots.get(&ticket) else { return };
        let tickets: Vec<_> = state
            .slots
            .iter()
            .filter(|(_, s)| s.who == slot.who && s.order <= slot.order)
            .map(|(&ticket, _)| ticket)
            .collect();
        let who = slot.who;
        state.cancel_retry(who);
        for ticket in tickets {
            self.release_slot(state, ticket);
        }
    }

    pub fn release_player(&self, ticket: Uuid) {
        self.release_slot(&mut self.state(), ticket);
    }

    pub(super) fn release_slot(&self, state: &mut State, ticket: Uuid) {
        if let Some(slot) = state.remove_player(ticket) {
            self.release_media(state, &slot);
        }
    }

    fn release_media(&self, state: &mut State, slot: &Slot) {
        let Some(id) = slot.session else { return };
        if let Some(s) = state.sessions.get_mut(&id).filter(|s| s.played || slot.state == PlayState::Playing) {
            s.position = slot.position.min(s.duration.unwrap_or(i64::MAX));
            s.dirty = true;
        }
        if let Some(ended) = end(state, id, self.now()) {
            let this = self.clone();
            tokio::spawn(async move { this.finish(ended).await });
        }
    }
}

/// Snapshot of one ordinary, server-owned video, without a key or a URL.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub who: Who,
    pub media: Uuid,
    pub work: Uuid,
    pub copy: Uuid,
    pub entry: Uuid,
    pub offer: Uuid,
    motion: u64,
    pub duration: i64,
    pub position: i64,
    /// Sign-in and tab for a browser. AirPlay has its own connection.
    pub browser: Option<(Uuid, Uuid)>,
}

impl State {
    fn source(&self, media: Uuid) -> Option<Source> {
        let s = self.sessions.get(&media)?;
        let who = Who { profile: s.profile, device: s.device };
        if s.ended.is_some()
            || s.synchronized.is_some()
            || s.kept.is_some()
            || s.follower
            || s.record.handed
            || !s.played
            || s.state != PlayState::Playing
            || s.position >= s.duration?
            || self.slots.values().any(|slot| slot.who == who)
            || self
                .sessions
                .values()
                .any(|other| other.id != media && other.ended.is_none() && super::is_replaced(other, who, None))
            || self.transfers.iter().any(|t| t.source == media)
        {
            return None;
        }
        let browser = match s.shown.client.kind {
            crate::ClientKind::Browser => Some((s.shown.client.sign_in?, s.tab?)),
            crate::ClientKind::AirPlay => None,
            _ => return None,
        };
        Some(Source {
            who,
            media,
            work: s.work,
            copy: s.copy,
            entry: self.queues.occurrence(media, s.work)?,
            duration: s.duration?,
            position: s.position,
            offer: s.offer,
            motion: s.motion,
            browser,
        })
    }

    fn settled(&self, group: Uuid) -> bool {
        !self.awaiting_transfer(group) && !self.transfers.iter().any(|t| t.source == group)
    }
}

impl Playback {
    pub fn player_id(&self) -> Uuid {
        let mut bytes = [0; 16];
        self.context().random().fill(&mut bytes);
        Uuid::from_bytes(bytes)
    }

    pub fn playing_tab(&self, media: Uuid, sign_in: Uuid, tab: Uuid) {
        if let Some(s) = self.state().sessions.get_mut(&media)
            && s.shown.client.sign_in == Some(sign_in)
        {
            s.tab = Some(tab);
        }
    }

    /// A selection made on the old socket cannot transfer a play from its replacement.
    pub fn replace_socket(&self, who: Who, sign_in: Uuid, tab: Uuid) {
        for s in self.state().sessions.values_mut() {
            if s.profile == who.profile
                && s.device == who.device
                && s.tab == Some(tab)
                && s.shown.client.sign_in == Some(sign_in)
                && s.synchronized.is_none()
                && s.ended.is_none()
            {
                s.offer = self.player_id();
            }
        }
    }

    pub fn sources(&self, profile: Uuid) -> Vec<Source> {
        let state = self.state();
        state
            .sessions
            .values()
            .filter(|s| s.profile == profile && s.ended.is_none())
            .filter_map(|s| state.source(s.id))
            .collect()
    }

    pub fn group_entry(&self, group: Uuid, work: Uuid) -> Option<Uuid> {
        let state = self.state();
        state.settled(group).then(|| state.queues.occurrence(group, work)).flatten()
    }

    pub fn can_join(&self, who: Who, queue: Uuid, streams: usize) -> bool {
        self.check_streams(who, None, streams, Some(queue)).is_ok()
    }

    /// Reserve only an idle device. Validate both ends and move the live
    /// queue, writer and stream count in the same critical section.
    #[allow(clippy::too_many_arguments)]
    pub fn join_player(
        &self,
        group: Uuid,
        who: Who,
        sign_in: Uuid,
        connection: tokio::sync::watch::Sender<()>,
        work: Uuid,
        entry: Uuid,
        streams: usize,
        position: i64,
        original: Option<(Source, i64)>,
    ) -> Option<(Uuid, Option<Uuid>)> {
        let _count = self.inner.counting.hold();
        let other = self.other_streams(who);
        let mut state = self.state();
        let queue = original.map_or(group, |(s, _)| s.media);
        if state.selection_source(who).is_some()
            || state.slots.values().any(|s| s.who == who)
            || !state.settled(queue)
            || state.queues.occurrence(queue, work) != Some(entry)
            || !matches!(super::counts::streams_limit(&state, who, None, streams, &other, Some(queue)), Ok(None))
        {
            return None;
        }
        let attached = if let Some((source, at)) = original {
            if (Source { position: source.position, ..state.source(source.media)? }) != source
                || source.who.profile != who.profile
                || source.work != work
                || !(0..source.duration).contains(&at)
                || !state.queues.move_play(source.media, group, source.who, true)
            {
                return None;
            }
            let ticket = self.reserve(&mut state, group, source.who, work, at);
            let slot = state.slots.get_mut(&ticket)?;
            slot.attempt = false;
            slot.started = true;
            slot.session = Some(source.media);
            slot.state = PlayState::Playing;
            slot.sign_in = source.browser.map(|(id, _)| id);
            let occurrence = slot.occurrence;
            state.sessions.get_mut(&source.media)?.synchronized =
                Some(Binding { ticket, group, implicit_retry: false });
            state.conversion_group(source.media, Some((group, occurrence)));
            Some(ticket)
        } else {
            if !state.group_started(group) {
                return None;
            }
            None
        };
        let ticket = self.reserve(&mut state, group, who, work, position);
        let slot = state.slots.get_mut(&ticket)?;
        slot.sign_in = Some(sign_in);
        slot.connection = Some(connection);
        Some((ticket, attached))
    }

    pub fn restore_player(&self, ticket: Uuid, media: Uuid, position: i64, paused: bool, offer: Uuid) -> bool {
        let mut state = self.state();
        let Some(slot) = state.slots.get(&ticket) else { return false };
        let (group, who) = (slot.group, slot.who);
        if slot.session != Some(media)
            || !state.settled(group)
            || state.slots.values().any(|s| s.group == group && s.who != who)
            || state.sessions.get(&media).is_none_or(|s| s.ended.is_some() || s.kept.is_some() || s.follower)
            || !state.queues.move_play(group, media, who, false)
        {
            return false;
        }
        state.remove_player(ticket);
        state.conversion_group(media, None);
        if let Some(s) = state.sessions.get_mut(&media) {
            s.synchronized = None;
            s.offer = offer;
            s.state = if paused { PlayState::Paused } else { PlayState::Playing };
            s.position = position;
            s.last_report = self.now();
            s.dirty = true;
        }
        true
    }
}
