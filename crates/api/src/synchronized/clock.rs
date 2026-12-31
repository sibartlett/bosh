//! The group anchor is a position at an instant on the server clock.
//! Readings are compared at the instant they were sampled. A member's
//! correction never moves the anchor seen by its peers.

mod joining;
mod sparse;

use playback::{PlayState, Playback, Who};
use targets::{SyncLink, SyncMode, SyncPlan, SyncReading, SyncState, SyncStatus};
use uuid::Uuid;

use super::{MemberInfo, SavedGroupSnapshot, SessionInfo, Viewer};

const WAIT: i64 = 10_000;
pub(super) const FRESH: i64 = 2_000;
const QUIET: i64 = 90_000;
const PAUSED: i64 = 15 * 60_000;
const NORMAL: i32 = 1000;

fn sustained(since: &mut Option<i64>, aligned: bool, now: i64) -> bool {
    if !aligned {
        *since = None;
        return false;
    }
    now - *since.get_or_insert(now) >= 3000
}

#[derive(PartialEq)]
enum Confirmation {
    Pending,
    PausedJoin,
    Played,
}

pub(super) enum Reading {
    Refused,
    Taken,
    Ended,
}

pub(super) struct Player {
    pub target: Uuid,
    pub(super) channel: Option<super::live::Stream>,
    guest: Option<joining::Guest>,
    pub(super) original: bool,
    browser: Option<super::browser::Attachment>,
    away: Option<i64>,
    pub who: Who,
    pub link: SyncLink,
    tv: Option<cast::synchronized::Correction>,
    ticket: Uuid,
    plan: SyncPlan,
    ready: bool,
    /// Confirmation belongs to the shared start, even if the same
    /// media stream survives a pause or a second preparation.
    confirmed_start: bool,
    media: Option<Uuid>,
    /// An old TV can keep following its plan only after a committed start.
    confirmed: bool,
    /// A paused idle join also counts for a swap, but never for TV
    /// handoff or a remote's required shared start.
    membership: Confirmation,
    /// This player's old stream stays available while another group
    /// prepares its replacement. Only the incoming group sends plans
    /// on a shared link. Each TV connection has its own link.
    pub replacing: Option<Uuid>,
    another_tab: bool,
    fallback_on_other_tab: Option<SyncLink>,
    recovering: bool,
    delay: i64,
    /// Earliest acceptable reading for this revision.
    since: i64,
    last: Option<i64>,
    heard: i64,
    /// Within 10 ms of the clock, at normal speed.
    aligned: bool,
    aligned_since: Option<i64>,
    direction: i64,
    browser_attempts: u8,
    interrupted: bool,
    adjusted_at: i64,
    /// At normal speed, the measured offset from the group clock also
    /// gives the position difference projected to any common instant.
    offset: Option<i64>,
    aim: i64,
    switch_cost: i64,
    playing: bool,
    last_progress: Option<(i64, PlayState)>,
}

impl Player {
    fn new(
        target: Uuid,
        who: Who,
        choice: super::receivers::Choice,
        group: Uuid,
        work: Uuid,
        now: i64,
        ticket: Uuid,
    ) -> Self {
        let plan = SyncPlan {
            live: None,
            attached: None,
            release: false,
            session: group,
            revision: 0,
            work: Some(work),
            ticket: Some(ticket),
            mode: SyncMode::Prepare,
            position_ms: 0,
            at_ms: now,
            rate_per_mille: NORMAL,
            status: SyncStatus::Waiting,
        };
        Self {
            target,
            channel: None,
            guest: None,
            original: false,
            browser: None,
            away: None,
            who,
            link: choice.link,
            tv: choice.tv,
            ticket,
            plan,
            ready: false,
            confirmed_start: false,
            media: None,
            confirmed: false,
            membership: Confirmation::Pending,
            replacing: None,
            another_tab: false,
            fallback_on_other_tab: None,
            recovering: false,
            delay: 500,
            since: now,
            last: None,
            heard: now,
            aligned: false,
            aligned_since: None,
            direction: 0,
            browser_attempts: 0,
            interrupted: false,
            adjusted_at: 0,
            offset: None,
            aim: 0,
            switch_cost: 0,
            playing: false,
            last_progress: None,
        }
    }

    // A paused join is ready for one plan. Only actual playback
    // confirms the stream across revisions or a stall.
    fn clear_paused_join(&mut self) {
        if self.membership == Confirmation::PausedJoin {
            self.membership = Confirmation::Pending;
        }
    }

    fn instruct(&mut self, mode: SyncMode, position: i64, at: i64, now: i64) {
        self.clear_paused_join();
        if let Some(g) = &mut self.guest {
            g.sparse.revised();
            if mode == SyncMode::Play {
                if !g.admitted {
                    g.confirm_by.get_or_insert(at + 12_000);
                }
                g.sparse.recover_by = None;
            }
        }
        self.plan.revision += 1;
        self.plan.mode = mode;
        self.plan.position_ms = position;
        self.plan.at_ms = at;
        self.plan.rate_per_mille = NORMAL;
        self.since = now;
        self.aligned_since = None;
        self.last = None;
        self.aligned = false;
        self.reset_correction();
        self.browser_attempts = 0;
        self.interrupted = false;
        self.playing = false;
        self.last_progress = None;
        self.ready = mode == SyncMode::Play;
    }

    /// Readiness and timing samples belong to a particular media stream,
    /// even when a quality change retains the plan ticket.
    fn current(&mut self, playback: &Playback, projection: i64, now: i64) -> bool {
        if let Some(s) = &self.channel {
            return s.current();
        }
        let Some((media, canceled)) = playback.player_stream(self.ticket) else { return false };
        if let Some(g) = &mut self.guest {
            // A replacement can open and be canceled between two ticks.
            // Only the same stream keeps its confirmation and end report.
            let previous = self.media.or(g.sparse.canceled.map(|(id, _)| id));
            g.sparse.canceled = canceled.map(|stream| (stream.media, stream.at_ms));
            if previous != media.or(canceled.map(|stream| stream.media)) {
                self.confirmed_start = false;
                g.sparse.revised();
                if media.is_some() && g.admitted && g.sparse.recover_by.is_some() {
                    g.sparse.recover_by = Some(now + WAIT);
                }
            }
        } else if media != self.media {
            self.confirmed_start = false;
        }
        if media != self.media {
            if self.original {
                self.plan.attached = media;
            }
            self.media = media;
            self.confirmed = false;
            self.membership = Confirmation::Pending;
            self.ready = false;
            self.playing = false;
            self.last = None;
            self.last_progress = None;
            self.aligned = false;
            self.reset_correction();
            self.browser_attempts = 0;
            self.interrupted = false;
            self.plan.rate_per_mille = NORMAL;
            self.recovering = self.plan.mode == SyncMode::Play;
            if media.is_some() && self.recovering && self.guest.as_ref().is_some_and(|g| g.sparse.loaded) {
                self.project(projection, now);
            }
        }
        true
    }

    // A TV keeps following the play on screen until its replacement
    // starts. A browser may be using the same link for both plans.
    pub(super) fn follows_plan(&self) -> bool {
        self.replacing.is_none() || (self.tv.is_some() && self.another_tab)
    }

    fn visible(&self, home: bool) -> bool {
        self.replacing.is_none() && (home || self.tv.is_none())
    }

    // A shared TV can report ready behind another account's cast.
    // Check the route before taking the playback lock.
    fn owns_screen(&self, targets: &targets::Targets, viewer: Viewer) -> bool {
        let who = targets::Who { account: viewer.account, profile: viewer.profile };
        self.tv.is_none() || targets.session_of(&who, self.target) == Some(self.plan.session)
    }

    fn confirmed_media(&self, targets: &targets::Targets, viewer: Viewer) -> Option<Uuid> {
        if self.membership == Confirmation::Pending || self.link.plans.is_closed() || !self.owns_screen(targets, viewer)
        {
            return None;
        }
        self.media
    }

    fn publish(&self) {
        if !self.follows_plan() {
            return;
        }
        if self.link.plans.send_if_modified(|last| {
            if last.as_ref() == Some(&self.plan) {
                return false;
            }
            *last = Some(self.plan.clone());
            true
        }) {
            self.notify();
        }
    }

    /// An explicit Leave or Stop also withdraws the device from any
    /// earlier plan it could return to. A load failure only cancels this try.
    pub fn leave(&self, playback: &Playback) {
        playback.disconnect_player(self.ticket);
    }

    fn disconnected(&self) -> bool {
        self.link.plans.is_closed() && self.fallback_on_other_tab.as_ref().is_none_or(|link| link.plans.is_closed())
    }

    pub fn stop(mut self, playback: &Playback, now: i64, unavailable: bool) {
        if self.disconnected() {
            playback.disconnect_player(self.ticket);
        } else {
            playback.release_player(self.ticket);
        }
        self.instruct(if unavailable { SyncMode::Unavailable } else { SyncMode::Stop }, 0, now, now);
        self.plan.live = None;
        self.plan.attached = None;
        self.plan.ticket = None;
        self.plan.work = None;
        self.plan.status = SyncStatus::Waiting;
        if self.another_tab {
            self.replacing = None;
        }
        self.publish();
    }

    fn fresh(&self, now: i64) -> bool {
        self.last.is_some_and(|at| now - at <= FRESH)
    }

    // Only measured motion at normal speed can be projected to another
    // player's sample time. Discard it as soon as a rate change is sent.
    fn comparable_offset(&self, now: i64) -> Option<i64> {
        if !self.playing || !self.fresh(now) || self.replacing.is_some() || self.plan.rate_per_mille != NORMAL {
            return None;
        }
        self.offset.filter(|offset| offset.abs() <= 100)
    }

    fn reset_correction(&mut self) {
        self.direction = 0;
        self.offset = None;
        self.aim = 0;
        if let Some(tv) = &mut self.tv {
            tv.reset();
        }
    }

    fn stale(&mut self) {
        if self.plan.rate_per_mille != NORMAL && self.tv.is_none() {
            self.interrupted = true;
        }
        self.reset_correction();
        self.plan.rate_per_mille = NORMAL;
        self.aligned_since = None;
    }

    // A browser may ignore fractional speeds or lose the entire gain
    // when returning to normal. Wait for a new plan or sustained recovery.
    fn can_adjust(&self) -> bool {
        self.browser_attempts < 2
    }

    fn cost(&self, at: i64) -> i64 {
        self.tv.as_ref().map_or(self.switch_cost, |tv| tv.cost(at))
    }

    // Millisecond rounding of the clock and player sample can hide a
    // single AAC frame between two live browsers right at the boundary.
    fn tolerance(&self) -> i64 {
        if self.channel.is_some() && self.tv.is_none() { 9 } else { 10 }
    }

    fn correct(&mut self, reading: &SyncReading, expected: i64, projected: i64, now: i64, aim: Option<i64>) {
        let gap = reading.position_ms - expected;
        let current = self.plan.rate_per_mille;
        let normal = reading.rate_per_mille == Some(NORMAL) && current == NORMAL;
        let magnitude = gap.abs();
        self.aligned = normal && magnitude <= 10;
        self.recovering = magnitude >= 2000;
        if self.recovering {
            self.instruct(SyncMode::Play, projected, now + self.delay, now);
            return;
        }
        let goal =
            if current == NORMAL { aim.filter(|_| normal && magnitude > self.tolerance()) } else { Some(self.aim) };
        if goal.is_none() {
            self.reset_correction();
        }
        self.offset = normal.then_some(gap);
        let Some(goal) = goal else { return };
        self.aim = goal;
        let error = gap - self.aim;
        if let Some(tv) = &mut self.tv {
            self.plan.rate_per_mille = tv.rate(reading.at_ms, gap, current, self.aim);
        } else if current != NORMAL {
            // Keep one speed until the estimated crossing. A new speed
            // can itself interrupt playback for an audio buffer.
            let elapsed = now - self.adjusted_at;
            if error.abs() <= 5
                || error.signum() != self.direction
                || elapsed >= 45_000
                || (reading.at_ms - self.adjusted_at >= 1000 && reading.rate_per_mille != Some(current))
            {
                self.plan.rate_per_mille = NORMAL;
                self.direction = 0;
            }
        } else if !self.can_adjust() || (magnitude <= 100 && reading.at_ms - self.plan.at_ms < 250) {
            self.direction = 0;
        } else {
            if magnitude > 20 || self.direction == error.signum() {
                // A live viewer has only the rolling window in which to
                // catch up. Aim for half a second, still at most 5%.
                let step = if self.channel.is_some() { error.saturating_mul(2) } else { error };
                let change = i32::try_from(step.clamp(-50, 50)).unwrap_or_default();
                self.plan.rate_per_mille = NORMAL - change;
                self.browser_attempts += 1;
                self.adjusted_at = now;
            }
            self.direction = error.signum();
        }
    }
}

pub(super) struct Group {
    pub id: Uuid,
    pub(super) live: Option<super::live::Broadcast>,
    pub offer: Uuid,
    pub account: Uuid,
    pub owner: Who,
    pub saved: Option<SavedGroupSnapshot>,
    /// Remotes without a confirmation step need the whole selection
    /// until each selected device confirms it started playing.
    pub required: Vec<Uuid>,
    pub work: Uuid,
    pub players: Vec<Player>,
    // A pair can stay together without either TV tracking the server
    // closely. Never use this time as evidence for an individual player.
    pair_aligned_since: Option<i64>,
    pub duration: Option<i64>,
    pub reference: Option<(Uuid, bool)>,
    pub epoch: u64,
    mode: SyncMode,
    position: i64,
    at: i64,
}

impl Group {
    pub fn new(
        id: Uuid,
        account: Uuid,
        owner: Who,
        work: Uuid,
        duration: Option<i64>,
        position: i64,
        now: i64,
    ) -> Self {
        Self {
            id,
            live: None,
            offer: id,
            account,
            owner,
            saved: None,
            required: vec![],
            work,
            players: vec![],
            pair_aligned_since: None,
            duration,
            reference: None,
            epoch: 0,
            mode: SyncMode::Prepare,
            position,
            at: now,
        }
    }

    pub fn position(&self, now: i64) -> i64 {
        let elapsed = if self.mode == SyncMode::Play { (now - self.at).max(0) } else { 0 };
        self.position.saturating_add(elapsed).min(self.duration.unwrap_or(i64::MAX))
    }

    pub fn has(&self, profile: Uuid, target: Uuid) -> bool {
        self.players.iter().any(|p| p.target == target && p.who.profile == profile && p.replacing.is_none())
    }

    pub fn paused(&self) -> bool {
        self.mode == SyncMode::Pause
    }

    pub fn seek(&mut self, playback: &Playback, position: i64, now: i64) {
        if let Some((_, resume)) = &mut self.reference {
            *resume = false;
        }
        for p in &mut self.players {
            if let Some(g) = &mut p.guest {
                g.sparse.reset();
            }
        }
        self.hold(position, self.paused(), now);
        let state = if self.paused() { PlayState::Paused } else { PlayState::Buffering };
        for p in &self.players {
            playback.player_position(p.ticket, Some(self.position), state);
        }
    }

    pub fn hold(&mut self, position: i64, paused: bool, now: i64) {
        self.epoch += 1;
        self.position = position.min(self.duration.unwrap_or(i64::MAX));
        // A join or seek while paused doesn't restart the idle deadline.
        if !paused || !self.paused() {
            self.at = now;
        }
        let resuming = self.paused() && !paused;
        self.mode = if paused { SyncMode::Pause } else { SyncMode::Prepare };
        for p in &mut self.players {
            // Reuse a paused reading only on the same stream at the same place.
            let ready = resuming
                && p.ready
                && p.plan.position_ms == self.position
                && p.guest.as_ref().is_some_and(|g| g.sparse.loaded);
            if let Some(g) = &mut p.guest {
                g.sparse.recover_by = None;
            }
            p.preparing(now);
            p.confirmed_start = false;
            p.instruct(self.mode, self.position, now, now);
            p.ready = ready;
        }
    }

    pub fn change_title(&mut self, playback: &Playback, work: Uuid, duration: Option<i64>, start: i64, now: i64) {
        self.offer = playback.player_id();
        self.work = work;
        self.duration = duration;
        // Don't start a new title on a player handed to another group.
        let leaving: Vec<_> = self.players.iter().filter(|p| p.replacing.is_some()).map(|p| p.target).collect();
        for target in leaving {
            self.remove(playback, target, now, false);
        }
        for p in &mut self.players {
            if let Some(g) = &mut p.guest {
                g.sparse.new_title();
            }
            let Some(ticket) = playback.renew_player(p.ticket, work, start) else { continue };
            p.ticket = ticket;
            p.plan.attached = None;
            if let Some((copy, resume)) = self.reference {
                playback.prepare_copy(p.ticket, copy, resume && p.who.profile == self.owner.profile);
            }
            p.plan.ticket = Some(p.ticket);
            p.plan.work = Some(work);
            p.heard = now;
        }
        self.hold(start, false, now);
    }

    pub fn add(
        &mut self,
        playback: &Playback,
        profile: Uuid,
        target: Uuid,
        choice: super::receivers::Choice,
        now: i64,
    ) {
        let who = Who { profile, device: choice.link.device };
        let ticket = playback.reserve_player(self.id, who, self.work, self.position(now));
        if let Some((copy, resume)) = self.reference {
            playback.prepare_copy(ticket, copy, resume && profile == self.owner.profile);
        }
        self.players.push(Player::new(target, who, choice, self.id, self.work, now, ticket));
    }

    pub(super) fn add_live(
        &mut self,
        playback: &Playback,
        target: Uuid,
        choice: super::receivers::Choice,
        stream: super::live::Stream,
        now: i64,
    ) {
        let who = Who { profile: self.owner.profile, device: choice.link.device };
        let ticket = playback.player_id();
        let mut p = Player::new(target, who, choice, self.id, self.work, now, ticket);
        p.plan.work = None;
        p.plan.live = Some(stream.plan());
        p.media = Some(stream.watching.session);
        p.channel = Some(stream);
        self.players.push(p);
    }

    pub fn leave_if_confirmed(
        &self,
        playback: &Playback,
        targets: &targets::Targets,
        viewer: Viewer,
        home: bool,
        target: Uuid,
        retained: Uuid,
    ) -> bool {
        // Removing a required player would abort the whole remote start.
        if target == retained || self.required.contains(&target) {
            return false;
        }
        let visible = |id| self.players.iter().find(|p| p.target == id && p.visible(home));
        let (Some(departing), Some(staying)) = (visible(target), visible(retained)) else { return false };
        if self.live.is_some() {
            return staying.confirmed_media(targets, viewer).is_some()
                && staying.channel.as_ref().is_some_and(|s| s.current());
        }
        staying
            .confirmed_media(targets, viewer)
            .is_some_and(|media| playback.disconnect_if_current(departing.ticket, staying.ticket, media))
    }

    pub fn browser(&self, target: Uuid) -> bool {
        self.players.iter().any(|p| p.target == target && p.tv.is_none())
    }

    pub fn has_tv(&self) -> bool {
        self.players.iter().any(|p| p.tv.is_some())
    }

    pub fn receiver(&self, target: Uuid, ticket: Uuid) -> Option<&SyncLink> {
        self.players.iter().find(|p| p.tv.is_some() && p.target == target && p.ticket == ticket).map(|p| &p.link)
    }

    pub fn stage(&mut self, playback: &Playback, incoming: &mut Group, now: i64) {
        for next in &mut incoming.players {
            let Some(old) = self.players.iter_mut().find(|p| p.who == next.who) else { continue };
            let target = old.target;
            old.another_tab = !old.link.plans.same_channel(&next.link.plans);
            if playback.reserved_session(old.ticket).flatten().is_some() {
                // Closing one tab cannot withdraw another tab's play.
                if old.another_tab {
                    next.fallback_on_other_tab = Some(old.link.clone());
                }
                old.replacing = Some(incoming.id);
                self.epoch += 1;
            } else {
                self.remove(playback, target, now, false);
            }
        }
    }

    // An explicit departure releases a live player from the startup
    // barrier too. A failure or disconnect still fails a required start.
    pub fn withdraw(&mut self, playback: &Playback, target: Uuid, now: i64) -> bool {
        let previous = self.epoch;
        if !self.remove(playback, target, now, false) {
            return false;
        }
        if let Some(live) = &mut self.live {
            self.required.retain(|id| *id != target);
            if live.tuning_epoch == Some(previous) {
                live.tuning_epoch = Some(self.epoch);
            }
        }
        true
    }

    pub fn remove(&mut self, playback: &Playback, target: Uuid, now: i64, unavailable: bool) -> bool {
        let Some(index) = self.players.iter().position(|p| p.target == target) else { return false };
        self.players.remove(index).stop(playback, now, unavailable);
        self.epoch += 1;
        self.membership(playback);
        true
    }

    pub fn membership(&self, playback: &Playback) {
        playback.set_queue_group(self.id, self.players.iter().map(|p| p.who.profile).collect());
    }

    fn remove_pending(&mut self, playback: &Playback, now: i64) {
        let pending: Vec<_> =
            self.players.iter().filter(|p| p.unstarted() || p.suspended()).map(|p| p.target).collect();
        for target in pending {
            self.remove(playback, target, now, false);
        }
    }

    fn live_tv_pair(&self) -> Option<[&Player; 2]> {
        let [a, b] = self.players.as_slice() else { return None };
        (self.live.is_some() && a.tv.is_some() && b.tv.is_some()).then_some([a, b])
    }

    fn pair_in_sync(&mut self, now: i64) -> bool {
        let close = self.live_tv_pair().is_some_and(|[a, b]| {
            a.comparable_offset(now).zip(b.comparable_offset(now)).is_some_and(|(x, y)| x.abs_diff(y) <= 20)
        });
        sustained(&mut self.pair_aligned_since, close, now)
    }

    /// Compare the extremes, excluding stale positions, players still
    /// loading and apps whose progress isn't timed. A nearby group can
    /// meet the spread goal by moving just its cheaper outlier. Always
    /// bring large errors back to the anchor, including a common offset.
    fn aim(&self, index: usize, gap: i64, now: i64) -> Option<i64> {
        let tolerance = self.players[index].tolerance();
        if gap.abs() <= tolerance || gap.abs() > 100 {
            return Some(0);
        }
        let mut low = i64::MAX;
        let mut high = i64::MIN;
        let cost = self.players[index].cost(now);
        let mut cheaper = false;
        for (i, p) in self.players.iter().enumerate() {
            if i == index {
                continue;
            }
            let Some(offset) = p.comparable_offset(now) else { continue };
            low = low.min(offset);
            high = high.max(offset);
            if gap.abs() <= 20
                && !cheaper
                && p.can_adjust()
                && offset.abs() > p.tolerance()
                && offset.signum() != gap.signum()
            {
                cheaper = (p.cost(now), i) < (cost, index);
            }
        }
        let spread = high.max(gap) - low.min(gap);
        // If one switch would lose more than the error and the room
        // already meets its target, leave this player alone. Otherwise
        // prefer the cheaper of two opposing corrections. Break ties
        // consistently so two costly players never wait for each other.
        if spread <= tolerance * 2 {
            // Two live TVs can drift together past 20 ms from the clock.
            // After startup, keep comparing the switch cost while both
            // have fresh, normal-speed offsets within 100 ms of the clock.
            let live_pair =
                low <= high && self.live_tv_pair().is_some_and(|pair| pair.iter().all(|p| now - p.plan.at_ms >= 3000));
            if (gap.abs() <= 20 || live_pair) && cost > gap.abs() {
                return None;
            }
        } else if cheaper {
            return None;
        }
        // Aim between the remaining extremes, keeping half the 10 ms
        // clock tolerance for sampling and scheduling uncertainty.
        Some(if spread <= 10 { 0 } else { ((low + high) / 2).clamp(-5, 5) })
    }

    pub fn read(
        &mut self,
        playback: &Playback,
        targets: &targets::Targets,
        viewer: Viewer,
        link: &SyncLink,
        r: &SyncReading,
        now: i64,
    ) -> Reading {
        if r.at_ms < 0 || now - r.at_ms > FRESH {
            return Reading::Refused;
        }
        let expected = self.position(r.at_ms);
        let position = self.position(now);
        let Some(index) = self.players.iter().position(|p| p.link.plans.same_channel(&link.plans)) else {
            return Reading::Refused;
        };
        let projected = self.position(now + self.players[index].delay);
        let projection = self.projection(now);
        // A corrective seek clears the latest sample. Give the peer a
        // chance to report its scheduled restart before holding everyone.
        let peers_playing = self.players.iter().enumerate().any(|(i, p)| {
            i != index
                && p.follows_plan()
                && p.plan.mode == SyncMode::Play
                && (now - p.plan.at_ms <= FRESH || (p.playing && now - p.heard <= 2 * FRESH))
        });
        let p = &mut self.players[index];
        if p.away.is_some()
            || p.expires(now)
            || !p.follows_plan()
            || !p.current(playback, projection, now)
            || r.revision != p.plan.revision
            || now - p.heard >= QUIET
            || p.ticket != r.ticket
            || r.at_ms < p.since
            || r.position_ms < 0
            || p.last.is_some_and(|last| last >= r.at_ms)
            || p.media != r.playback
            || (r.playback.is_none() && r.state != SyncState::Failed)
        {
            return Reading::Refused;
        }
        if matches!(r.state, SyncState::Playing | SyncState::Ended)
            && (p.plan.mode != SyncMode::Play || r.at_ms < p.plan.at_ms)
        {
            return Reading::Refused;
        }
        if p.guest()
            && ((r.state == SyncState::Ended && !p.confirmed_start)
                || (r.state == SyncState::Ready
                    && p.plan.mode != SyncMode::Play
                    && r.position_ms.abs_diff(p.plan.position_ms) > 100)
                || (r.state == SyncState::Playing
                    && p.unstarted()
                    && (r.position_ms.abs_diff(expected) > 100 || r.rate_per_mille != Some(NORMAL))))
        {
            return Reading::Refused;
        }
        if p.channel.is_some() && r.state == SyncState::Ready && r.position_ms.abs_diff(p.plan.position_ms) > 250 {
            return Reading::Refused;
        }
        if !p.fresh(now) {
            p.stale();
            self.pair_aligned_since = None;
        }
        // An old sample can expire even during a steady flow of delayed
        // reports. Only give the attempt back after a gap in arrivals.
        if std::mem::take(&mut p.interrupted) && now - p.heard > FRESH {
            p.browser_attempts = p.browser_attempts.saturating_sub(1);
        }
        let aim = if r.state == SyncState::Playing && p.plan.rate_per_mille == NORMAL {
            p.switch_cost = i64::from(r.delay_ms.filter(|ms| *ms <= 100).unwrap_or(0));
            self.aim(index, r.position_ms - expected, now)
        } else {
            Some(0)
        };
        let p = &mut self.players[index];
        p.offset = None;
        p.last = Some(r.at_ms);
        p.heard = now;
        p.aligned = false;
        // A shorter copy can finish first. Its player is still here,
        // waiting for the shared clock to reach the next title.
        if r.state == SyncState::Ended && self.duration.is_some_and(|end| expected < end.saturating_sub(1000)) {
            p.playing = false;
            return Reading::Taken;
        }
        p.playing = matches!(r.state, SyncState::Playing | SyncState::Ended);
        if p.playing {
            if p.replacing.is_some() {
                // Keep correcting the TV on screen, but never reclaim
                // the reservation or advance the queue on an old ticket.
                if !p.confirmed || r.state == SyncState::Ended {
                    p.playing = false;
                    return Reading::Refused;
                }
            } else if p.channel.is_some() || playback.started_player(p.ticket, r.playback) {
                p.confirmed = true;
                if r.state == SyncState::Playing && p.membership != Confirmation::Played {
                    p.membership = Confirmation::Played;
                    if let Some(g) = &mut p.guest {
                        g.admitted = true;
                        p.notify();
                    }
                }
                p.confirmed_start = true;
            } else {
                return Reading::Refused;
            }
        }
        match r.state {
            SyncState::Ready => {
                if self.mode == SyncMode::Pause
                    && p.membership == Confirmation::Pending
                    && p.owns_screen(targets, viewer)
                    && (p.channel.is_some() || playback.ready_paused_player(p.ticket, r.playback))
                {
                    p.membership = Confirmation::PausedJoin;
                    if let Some(g) = &mut p.guest {
                        // Admission lasts across revisions. Ready only
                        // confirms this particular paused stream.
                        g.admitted = true;
                    }
                    p.notify();
                }
                p.delay = i64::from(r.delay_ms.unwrap_or(0)).saturating_add(100).clamp(500, 5000);
                if p.plan.mode == SyncMode::Prepare && self.mode == SyncMode::Play {
                    let at = (now + p.delay).max(self.at);
                    let place = self.position(at);
                    self.players[index].instruct(SyncMode::Play, place, at, now);
                    self.players[index].recovering = true;
                } else {
                    p.ready = true;
                }
            }
            SyncState::Playing => p.correct(r, expected, projected, now, aim),
            SyncState::Buffering => {
                p.clear_paused_join();
                p.ready = false;
                if p.unstarted() {
                    if p.plan.mode == SyncMode::Play {
                        p.instruct(SyncMode::Prepare, projected, now, now);
                    }
                } else if p.plan.mode == SyncMode::Play
                    && p.recovering
                    && peers_playing
                    && !self.required.contains(&p.target)
                {
                    // Only a required room still starting holds its
                    // peers during a local correction.
                    p.instruct(SyncMode::Prepare, position, now, now);
                } else if p.plan.mode == SyncMode::Play {
                    self.hold(position, false, now);
                }
            }
            SyncState::Failed | SyncState::Ended if self.live.is_some() => {
                let target = p.target;
                self.remove(playback, target, now, true);
            }
            SyncState::Failed => {
                let target = p.target;
                self.remove(playback, target, now, false);
            }
            SyncState::Ended => return Reading::Ended,
        }
        Reading::Taken
    }

    pub fn abort(&mut self, playback: &Playback, now: i64) {
        self.finish_players(playback, now, false);
    }

    pub fn finish_players(&mut self, playback: &Playback, now: i64, unavailable: bool) {
        for p in self.players.drain(..) {
            p.stop(playback, now, unavailable);
        }
    }

    /// Called both on input and by the timer, so a slow member cannot
    /// prevent a scheduled start, expiry or the removal of an ended play.
    pub fn tick(&mut self, playback: &Playback, now: i64) -> bool {
        if let Some(live) = &self.live {
            if live.tuning_epoch.is_some() {
                return !self.players.is_empty();
            }
            let range = live.timeline.range();
            if self.position(now) < range.start_ms {
                self.hold(range.earliest(), self.paused(), now);
            } else if self.position(now) > range.end_ms {
                // Wait at the end for the next segment. Replaying the
                // last six seconds in a loop would mask a lost feed.
                self.hold(range.end_ms, self.paused(), now);
            }
            for p in &mut self.players {
                if let Some(plan) = &mut p.plan.live {
                    plan.first = range.first;
                    plan.origin_ms = range.start_ms;
                    plan.start_ms = range.earliest();
                    plan.edge_ms = range.live();
                }
            }
        }
        let projection = self.projection(now);
        let position = self.position(now);
        let expired = self.paused() && now - self.at >= PAUSED;
        let gone: Vec<_> = self
            .players
            .iter_mut()
            .filter_map(|p| {
                if let Some(destination) = p.replacing
                    && !playback.has_player(destination, p.who)
                {
                    p.replacing = None;
                }
                let current = p.current(playback, projection, now);
                if self.mode == SyncMode::Play
                    && p.media.is_some()
                    && p.plan.mode == SyncMode::Prepare
                    && p.guest.as_ref().is_some_and(|g| g.sparse.recover_by.is_some_and(|by| now >= by))
                {
                    tracing::debug!("releasing a player after waiting for a corrective seek");
                    p.instruct(SyncMode::Play, position, now, now);
                }
                (expired
                    || p.expires(now)
                    || (p.away.is_none() && p.link.plans.is_closed())
                    || now - p.heard >= QUIET
                    || !current)
                    .then_some((p.target, !current && p.channel.is_some()))
            })
            .collect();
        for (target, unavailable) in gone {
            self.remove(playback, target, now, unavailable);
        }
        if !self.players.iter().any(|p| !p.unstarted() && !p.suspended() && p.away.is_none()) {
            self.remove_pending(playback, now);
        }
        playback.settle_group_moves();
        if self.restore(playback, now) {
            return false;
        }
        let preparing = self.mode == SyncMode::Prepare;
        let waited = preparing && now - self.at >= WAIT;
        let all_ready = preparing
            && self.players.iter().any(|p| p.ready)
            && self.players.iter().all(|p| {
                p.ready
                    || p.unstarted()
                    || p.suspended()
                    || p.away.is_some()
                    || p.guest.as_ref().is_some_and(|g| g.sparse.canceled.is_some())
            });
        // A loss before the start can arrive after its scheduled time.
        // Wait for each original player's own confirmation, never a
        // timer tick or a peer's report. Later joins can catch up.
        let need_ready = waited || self.mode == SyncMode::Play;
        if self.required.iter().any(|id| {
            !self.players.iter().any(|p| p.target == *id && p.replacing.is_none() && (!need_ready || p.ready))
        }) {
            self.abort(playback, now);
        } else if !self.required.is_empty() && self.mode == SyncMode::Play {
            if self.players.iter().all(|p| p.confirmed_start || !self.required.contains(&p.target)) {
                self.required.clear();
            } else if now - self.at >= WAIT {
                self.abort(playback, now);
            }
        }
        if self.players.is_empty() {
            playback.end_group_queue(self.id);
            return false;
        }
        let available = self.live.as_ref().is_none_or(|b| self.position < b.timeline.range().end_ms);
        if available && (all_ready || (waited && self.players.iter().any(|p| p.ready))) {
            // The first ready player sets the timeline once. Its actual
            // selected edition wins over the catalog's provisional copy.
            if let Some((_, resume)) = self.reference.take()
                && let Some((start, duration, with)) =
                    self.players.iter().filter(|p| p.ready).find_map(|p| playback.loaded_copy(p.ticket))
            {
                if with.is_some() || duration != self.duration {
                    playback.group_copy(self.id, duration, with);
                }
                self.duration = duration;
                let position = if resume { start } else { self.position.min(duration.unwrap_or(i64::MAX)) };
                if position != self.position {
                    self.hold(position, false, now);
                    for p in &self.players {
                        playback.player_position(p.ticket, Some(position), PlayState::Buffering);
                        p.publish();
                    }
                    return true;
                }
            }
            self.mode = SyncMode::Play;
            self.at = now
                + self
                    .players
                    .iter()
                    .filter(|p| p.ready && !p.unstarted())
                    .map(|p| p.delay + p.resume_delay())
                    .max()
                    .unwrap_or(500);
            for p in &mut self.players {
                if !p.ready {
                    if let Some(g) = &mut p.guest
                        && g.admitted
                        && g.sparse.loaded
                    {
                        g.sparse.recover_by = Some(now + WAIT);
                    }
                    p.notify();
                    continue;
                }
                p.instruct(SyncMode::Play, self.position, self.at - p.resume_delay(), now);
                p.recovering = false;
            }
        }
        // Only advance a profile to a time one of its players confirmed.
        // The clock keeps running while a device is silent, but its
        // history must not include the wait for its connection to expire.
        let current = self.position(now);
        let active: Vec<_> = self
            .players
            .iter()
            .filter(|p| p.playing)
            .filter_map(|p| {
                let measured = p.last.filter(|at| now - at <= FRESH).map(|at| self.position(at));
                let reported = p.guest.as_ref().and_then(|g| g.sparse.progress);
                Some((p.who.profile, measured.or(reported)?.min(current)))
            })
            .collect();
        let pair_in_sync = self.pair_in_sync(now);
        for p in &mut self.players {
            let fresh = p.fresh(now);
            if !fresh {
                p.stale();
            }
            // A player still has its own clock evidence if its peer leaves.
            let clock_in_sync = sustained(&mut p.aligned_since, fresh && p.aligned, now);
            p.plan.status = if !fresh || p.plan.mode != SyncMode::Play {
                SyncStatus::Waiting
            } else if clock_in_sync || pair_in_sync {
                p.browser_attempts = 0;
                SyncStatus::InSync
            } else {
                SyncStatus::CatchingUp
            };
            p.publish();
            let confirmed = active.iter().filter(|(id, _)| *id == p.who.profile).map(|(_, pos)| *pos).max();
            let (position, state) = match self.mode {
                SyncMode::Play => {
                    (confirmed, if confirmed.is_some() { PlayState::Playing } else { PlayState::Buffering })
                }
                SyncMode::Pause => (None, PlayState::Paused),
                _ => (None, PlayState::Buffering),
            };
            if !p.unstarted() && p.last_progress.is_none_or(|(at, previous)| now - at >= 1000 || previous != state) {
                p.last_progress = Some((now, state));
                if let (Some(s), Some(plan)) = (&p.channel, &p.plan.live) {
                    s.report(state, plan.edge_ms.saturating_sub(current));
                } else {
                    playback.player_position(p.ticket, position, state);
                }
            }
        }
        true
    }

    pub fn info(
        &self,
        playback: &Playback,
        targets: &targets::Targets,
        viewer: Viewer,
        now: i64,
        home: bool,
    ) -> SessionInfo {
        SessionInfo {
            live: self.live.as_ref().map(|l| l.info()),
            id: self.id,
            saved_group: self.saved.clone(),
            work: self.work,
            position_ms: self.position(now),
            at_ms: self.at,
            mode: self.mode,
            members: self
                .players
                .iter()
                .filter(|p| p.visible(home))
                .map(|p| MemberInfo {
                    target: p.target,
                    status: p.plan.status,
                    confirmed: p.confirmed_media(targets, viewer).is_some_and(|media| {
                        p.channel.is_some() || playback.reserved_session(p.ticket) == Some(Some(media))
                    }),
                })
                .collect(),
            queue_version: (viewer.profile == self.owner.profile)
                .then(|| playback.group_queue_version(self.id))
                .flatten(),
        }
    }
}
