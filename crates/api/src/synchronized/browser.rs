//! A source answers only on the socket that advertised attachment. A tab
//! id identifies a possible reconnect, never a right to a ticket.

use super::*;
use crate::remote::player::SocketPlayer;
use targets::SyncPlan;
use tokio::sync::{mpsc, oneshot};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Tab {
    who: targets::Who,
    device: Uuid,
    tab: Uuid,
    sign_in: Uuid,
}

type Releases = Arc<Mutex<HashMap<Tab, (SyncPlan, i64)>>>;

#[derive(Default)]
pub(crate) struct Browsers {
    online: Mutex<HashMap<Tab, Socket>>,
    releases: Releases,
}

#[derive(Clone)]
pub(super) struct Socket {
    pub link: SyncLink,
    pub attachment: Attachment,
    player: std::sync::Weak<SocketPlayer>,
    requests: mpsc::Sender<Query>,
}

#[derive(Clone)]
pub(super) struct Attachment {
    tab: Tab,
    releases: Releases,
}

impl Attachment {
    pub(super) fn same(&self, other: &Self) -> bool {
        self.tab == other.tab
    }
    pub(super) fn remember(&self, plan: &SyncPlan, now: i64) {
        if plan.ticket.is_some() {
            let mut map = self.releases.lock().unwrap_or_else(PoisonError::into_inner);
            map.retain(|_, (_, until)| *until > now);
            map.insert(self.tab, (plan.clone(), now + 15 * 60_000));
        }
    }
}

pub(crate) struct Query {
    pub request: Uuid,
    pub source: playback::PlayingSource,
    pub answer: oneshot::Sender<(i64, i64)>,
}

impl Socket {
    // An unanswered Play can replace this item even before its first
    // state report. Serialize the reservation with queuing the command.
    pub(super) fn without_start<T>(&self, f: impl FnOnce() -> Option<T>) -> Option<T> {
        let player = self.player.upgrade()?;
        let waiting = player.waiting();
        if waiting.values().any(|w| w.starts) {
            return None;
        }
        f()
    }

    pub(super) async fn sample(&self, state: &AppState, source: playback::PlayingSource) -> Option<(i64, i64)> {
        let (answer, read) = oneshot::channel();
        let start = now(state);
        self.requests.try_send(Query { request: playback(state).ok()?.player_id(), source, answer }).ok()?;
        let (at, position) = tokio::time::timeout(Duration::from_secs(5), read).await.ok()?.ok()?;
        let end = now(state);
        (at >= start && at <= end + 100 && end - at <= clock::FRESH && (0..source.duration).contains(&position))
            .then_some((at.min(end), position))
    }
}

impl Browsers {
    pub(crate) fn register(
        &self,
        who: targets::Who,
        sign_in: Uuid,
        tab: Uuid,
        player: &Arc<SocketPlayer>,
    ) -> Option<mpsc::Receiver<Query>> {
        let link = player.link()?;
        let (requests, rx) = mpsc::channel(1);
        let tab = Tab { who, device: link.device, tab, sign_in };
        let attachment = Attachment { tab, releases: self.releases.clone() };
        self.online
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(tab, Socket { link, attachment, requests, player: Arc::downgrade(player) });
        Some(rx)
    }

    pub(super) fn find(&self, who: targets::Who, source: playback::PlayingSource) -> Option<Socket> {
        let (sign_in, tab) = source.browser?;
        let id = Tab { who, sign_in, tab, device: source.who.device };
        self.online.lock().unwrap_or_else(PoisonError::into_inner).get(&id).filter(|s| !s.requests.is_closed()).cloned()
    }
}

pub(crate) fn decline(state: &AppState, link: &SyncLink, session: Uuid, ticket: Uuid, media: Uuid) {
    let Some(playback) = state.playback.get() else { return };
    let mut groups = state.synchronized.lock();
    let at = now(state);
    if let Some(g) = groups.get_mut(&session) {
        g.decline(link, ticket, media, playback, at);
        tick(&mut groups, playback, session, at);
    }
}

pub(crate) fn lost(state: &AppState, link: &SyncLink, revoked: bool) {
    let Some(playback) = state.playback.get() else { return };
    let mut groups = state.synchronized.lock();
    state
        .synchronized
        .browsers
        .online
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|_, s| !s.link.plans.same_channel(&link.plans));
    let at = now(state);
    groups.retain(|_, g| !g.lost(link, at, revoked, playback) || g.tick(playback, at));
}

pub(crate) fn reconnect(
    state: &AppState,
    viewer: Viewer,
    link: &SyncLink,
    ticket: Uuid,
    media: Uuid,
    work: Uuid,
) -> bool {
    let Some(playback) = state.playback.get() else { return false };
    let mut groups = state.synchronized.lock();
    let browsers = &state.synchronized.browsers;
    let Some(socket) = browsers
        .online
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .find(|s| s.link.plans.same_channel(&link.plans))
        .cloned()
    else {
        return false;
    };
    let at = now(state);
    groups.retain(|_, g| g.account != viewer.account || g.tick(playback, at));
    if groups.values_mut().any(|g| {
        g.account == viewer.account
            && g.work == work
            && g.reconnect(&socket.attachment, link.clone(), ticket, media, at)
    }) {
        return true;
    }
    let releases = browsers.releases.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((plan, until)) = releases.get(&socket.attachment.tab)
        && plan.ticket == Some(ticket)
        && at < *until
        && plan.attached == Some(media)
        && plan.work == Some(work)
        && playback.remote_queue(viewer.profile, link.device) == Some(media)
    {
        link.plans.send_replace(Some(plan.clone()));
        return true;
    }
    false
}
