//! A newcomer follows the clock without participating in waits until it
//! confirms its own stream. Membership outlives a plan or title change.

use super::super::browser::Attachment;
use super::*;
use targets::joining::{Connection, Current, Membership};
use tokio::sync::watch;

pub(in crate::synchronized) struct Guest {
    caller: Connection,
    member: Membership,
    _plans: watch::Receiver<Option<SyncPlan>>,
    accepted: i64,
    pub(super) prepare_by: i64,
    pub(super) started: bool,
}

impl Guest {
    fn matches(&self, caller: &Connection) -> bool {
        caller.who == self.caller.who
            && caller.device == self.caller.device
            && caller.sign_in == self.caller.sign_in
            && caller.changed.same_channel(&self.caller.changed)
            && !caller.changed.is_closed()
    }
}

impl Player {
    pub(in crate::synchronized) fn guest(&self) -> bool {
        self.guest.is_some()
    }

    pub(in crate::synchronized) fn member(&self, caller: &Connection) -> Option<Membership> {
        Some(self.guest.as_ref().filter(|g| g.matches(caller))?.member)
    }

    pub(in crate::synchronized) fn instruction(&self, entry: Uuid) -> Current {
        Current { entry, plan: self.plan.clone(), confirmed: self.membership != Confirmation::Pending }
    }

    pub(in crate::synchronized) fn pending(&self) -> bool {
        self.guest.is_some() && self.membership == Confirmation::Pending
    }

    pub(super) fn preparing(&mut self, now: i64) {
        if let Some(g) = &mut self.guest
            && !g.started
        {
            if self.membership == Confirmation::PausedJoin {
                g.accepted = now;
            }
            g.prepare_by = now + WAIT;
        }
    }

    pub(in crate::synchronized) fn connection(&self) -> Option<&Connection> {
        self.guest.as_ref().map(|g| &g.caller)
    }

    pub(super) fn expires(&self, now: i64) -> bool {
        if self.away.is_some_and(|at| now - at >= WAIT) {
            return true;
        }
        let Some(g) = &self.guest else { return false };
        if g.caller.changed.is_closed() {
            return true;
        }
        if g.started || !self.pending() {
            return false;
        }
        let elapsed = now - g.accepted;
        elapsed >= 30_000
            || if self.plan.mode == SyncMode::Play {
                self.plan.at_ms > g.prepare_by || now - self.plan.at_ms >= 12_000
            } else {
                now >= g.prepare_by
            }
    }

    pub(super) fn notify(&self) {
        if let Some(g) = &self.guest {
            g.caller.changed.send_replace(());
        }
    }

    pub(super) fn eligible(&self, playback: &Playback, now: i64) -> bool {
        self.membership == Confirmation::Played
            && self.playing
            && self.fresh(now)
            && self.plan.mode == SyncMode::Play
            && self.plan.at_ms <= now
            && self.media.is_some()
            && playback.reserved_session(self.ticket) == Some(self.media)
            && !self.link.plans.is_closed()
            && !self.expires(now)
    }

    pub(in crate::synchronized) fn matches_plan(
        &self,
        playback: &Playback,
        r: &SyncReading,
        at: i64,
        expected: i64,
    ) -> bool {
        r.session == self.plan.session
            && r.revision == self.plan.revision
            && r.ticket == self.ticket
            && r.playback == playback.reserved_session(self.ticket).flatten()
            && (r.playback.is_some() || r.state == SyncState::Failed)
            && r.at_ms >= self.since
            && r.at_ms >= at - FRESH
            && r.at_ms <= at + 100
            && r.position_ms >= 0
            && self.last.is_none_or(|last| last < r.at_ms.min(at))
            && !self.expires(at)
            && match r.state {
                SyncState::Ended => self.confirmed_start && self.plan.mode == SyncMode::Play,
                SyncState::Playing => {
                    self.plan.mode == SyncMode::Play
                        && r.at_ms.min(at) >= self.plan.at_ms
                        && (!self.pending()
                            || (r.position_ms.abs_diff(expected) <= 100 && r.rate_per_mille == Some(NORMAL)))
                }
                SyncState::Ready if self.plan.mode != SyncMode::Play => {
                    r.position_ms.abs_diff(self.plan.position_ms) <= 100
                }
                _ => true,
            }
    }
}

impl Group {
    pub(in crate::synchronized) fn advancing(&self, playback: &Playback, now: i64) -> bool {
        self.mode == SyncMode::Play
            && now >= self.at
            && self.required.is_empty()
            && self.reference.is_none()
            && self.players.len() < 10
            && self.duration.is_none_or(|d| self.position(now) < d)
            && self.players.iter().all(|p| {
                p.replacing.is_none()
                    && p.away.is_none()
                    && !p.link.plans.is_closed()
                    && (p.guest() || p.membership == Confirmation::Played)
            })
            && self.players.iter().any(|p| p.eligible(playback, now))
    }

    pub(in crate::synchronized) fn adopt(
        &mut self,
        source: playback::PlayingSource,
        target: Uuid,
        choice: super::super::receivers::Choice,
        ticket: Uuid,
        browser: Option<Attachment>,
    ) {
        let mut p = Player::new(target, source.who, choice, self.id, self.work, self.at, ticket);
        self.mode = SyncMode::Play;
        p.instruct(self.mode, self.position, self.at, self.at);
        p.original = true;
        p.browser = browser;
        p.plan.attached = Some(source.media);
        p.media = Some(source.media);
        p.confirmed = true;
        p.confirmed_start = true;
        p.membership = Confirmation::Played;
        p.playing = true;
        p.last = Some(self.at);
        self.players.push(p);
    }

    pub(in crate::synchronized) fn catch_up(
        &mut self,
        caller: &Connection,
        member: Membership,
        ticket: Uuid,
        now: i64,
    ) {
        let (plans, receive) = watch::channel(None);
        let who = Who { profile: caller.who.profile, device: caller.device };
        let choice = super::super::receivers::Choice { link: SyncLink { device: who.device, plans }, tv: false };
        let mut p = Player::new(member.id, who, choice, self.id, self.work, now, ticket);
        p.guest = Some(Guest {
            caller: caller.clone(),
            member,
            _plans: receive,
            accepted: now,
            prepare_by: now + WAIT,
            started: false,
        });
        p.instruct(SyncMode::Prepare, self.position(now + 1000), now, now);
        self.players.push(p);
        self.epoch += 1;
        self.aligned = None;
    }

    /// A solo original has no remaining wait. A newer seek or explicit
    /// pause is already reflected in the group anchor, even mid-prepare.
    pub(super) fn restore(&mut self, playback: &Playback, now: i64) -> bool {
        let position = self.position(now);
        let paused = self.paused();
        let [p] = self.players.as_mut_slice() else { return false };
        if !p.original || p.replacing.is_some() || (!p.confirmed && !p.ready) {
            return false;
        }
        let Some(media) = p.media else { return false };
        if !playback.restore_player(p.ticket, media, position, paused, self.offer) {
            return false;
        }
        p.instruct(if paused { SyncMode::Pause } else { SyncMode::Play }, position, now, now);
        p.plan.release = true;
        p.plan.attached = Some(media);
        if let Some(browser) = &p.browser {
            browser.remember(&p.plan, now);
        }
        p.publish();
        true
    }

    pub(in crate::synchronized) fn decline(
        &mut self,
        link: &SyncLink,
        ticket: Uuid,
        media: Uuid,
        playback: &Playback,
        now: i64,
    ) {
        let Some(source) = self.players.iter().find(|p| {
            p.browser.is_some()
                && p.link.plans.same_channel(&link.plans)
                && p.ticket == ticket
                && p.media == Some(media)
                && p.away.is_none()
        }) else {
            return;
        };
        if self.players.iter().any(|p| !p.original && !p.pending()) {
            self.remove(playback, source.target, now, false);
        } else {
            let pending: Vec<_> = self.players.iter().filter(|p| p.pending()).map(|p| p.target).collect();
            for target in pending {
                self.remove(playback, target, now, false);
            }
        }
    }

    pub(in crate::synchronized) fn lost(&mut self, link: &SyncLink, now: i64, revoked: bool, playback: &Playback) {
        let Some(p) = self.players.iter_mut().find(|p| p.browser.is_some() && p.link.plans.same_channel(&link.plans))
        else {
            return;
        };
        if revoked {
            let target = p.target;
            self.remove(playback, target, now, false);
        } else {
            p.away = Some(now);
            p.playing = false;
            p.aligned = false;
            p.plan.rate_per_mille = NORMAL;
        }
    }

    pub(in crate::synchronized) fn reconnect(
        &mut self,
        browser: &Attachment,
        link: SyncLink,
        ticket: Uuid,
        media: Uuid,
        now: i64,
    ) -> bool {
        let position = self.position(now);
        let Some(p) = self.players.iter_mut().find(|p| {
            p.browser.as_ref().is_some_and(|b| b.same(browser))
                && p.away.is_some_and(|t| now - t < WAIT)
                && p.ticket == ticket
                && p.media == Some(media)
        }) else {
            return false;
        };
        p.away = None;
        p.link = link;
        p.heard = now;
        p.instruct(self.mode, position, self.at.max(now), now);
        p.plan.attached = Some(media);
        p.publish();
        true
    }
}
