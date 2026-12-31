//! A channel's tuner: the one running joined, or one started on the best
//! feed with a connection free, let go or taken over; moved to another of
//! the channel's feeds as one fails; what its pull tells; and stopped.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use live_api::Quality;
use playback::LiveChange;
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use super::buffer::Buffer;
use super::connections::{Decision, Holder, Watcher, decide, may_take_over};
use super::feeds::FeedRow;
use super::hls::end_hls;
use super::limits::{Holding, holding, uses};
use super::tuner::{self, Tuner, TunerState};
use super::{Busy, BusyViewer, ChannelRow, EndReason, Inner, Session, State, TuneError, Tuning, Viewer, Watch};

/// Someone joining a tuner, whose session or claim doesn't hold it yet.
pub(super) struct Joiner {
    pub(super) tuner: Uuid,
    /// Who, and on what; none for a recording.
    pub(super) viewer: Option<Starting>,
    /// Why their connection went to another channel meanwhile: they get no
    /// session.
    pub(super) taken: Option<EndReason>,
}

/// A viewer whose channel is still starting.
pub(super) struct Starting {
    pub(super) viewer: Viewer,
    pub(super) device: Uuid,
    client: playback::Client,
    small: bool,
    /// When its watch was asked, in order ([`super::Session::zap`]).
    pub(super) zap: u64,
}

/// What gives way by itself to a channel asked for, as one thing plays on a
/// device at a time: what its device watches, or the session it replaces,
/// and what the device had asked for before and hasn't started yet.
pub(super) struct Own {
    /// The session, of the same profile's.
    session: Option<Uuid>,
    profile: Uuid,
    device: Uuid,
    zap: u64,
}

impl Own {
    fn of(watch: &Watch, zap: u64) -> Self {
        Self { session: watch.replaces, profile: watch.viewer.profile, device: watch.device, zap }
    }

    pub(super) fn watches(&self, session: &Session) -> bool {
        let started = session.device == self.device && session.zap < self.zap;
        session.viewer.profile == self.profile && (started || Some(session.id) == self.session)
    }

    pub(super) fn starts(&self, start: &Starting) -> bool {
        start.viewer.profile == self.profile && start.device == self.device && start.zap < self.zap
    }
}

impl State {
    /// Who's joining `tuner`.
    pub(super) fn joiners(&self, tuner: Uuid) -> impl Iterator<Item = &Joiner> {
        self.joining.values().filter(move |j| j.tuner == tuner)
    }

    /// The viewers whose channel is still starting on `tuner`.
    pub(super) fn starting(&self, tuner: Uuid) -> impl Iterator<Item = &Starting> {
        self.joiners(tuner).filter_map(|j| j.viewer.as_ref())
    }

    /// Who watches `tuner`, or has a channel still starting on it.
    pub(super) fn viewers_on(&self, tuner: Uuid) -> impl Iterator<Item = &Viewer> {
        let sessions = self.sessions.values().filter(move |s| s.tuner.id == tuner).map(|s| &s.viewer);
        sessions.chain(self.starting(tuner).map(|j| &j.viewer))
    }

    /// Whether a recording holds `tuner`, or is joining it.
    pub(super) fn records(&self, tuner: Uuid) -> bool {
        self.recordings.contains_key(&tuner) || self.joiners(tuner).any(|j| j.viewer.is_none())
    }

    /// Whether anyone watches or records `tuner`, or waits for it to start.
    pub(super) fn is_wanted(&self, tuner: Uuid) -> bool {
        self.records(tuner) || self.viewers_on(tuner).next().is_some()
    }
}

/// A viewer or recording joining a tuner: until dropped, the tuner isn't
/// idle.
pub(super) struct Joining {
    inner: Arc<Inner>,
    id: Uuid,
}

impl Joining {
    /// Why the connection went to another channel, where it did.
    pub(super) fn taken_in(&self, state: &State) -> Option<EndReason> {
        state.joining.get(&self.id).and_then(|j| j.taken.clone())
    }
}

impl Drop for Joining {
    fn drop(&mut self) {
        let now = self.inner.now();
        let mut state = self.inner.state();
        let joined = state.joining.remove(&self.id).map(|j| j.tuner);
        if let Some(tuner) = joined.and_then(|tuner| state.tuners.get(&tuner)) {
            tuner.state().last_activity = now;
        }
    }
}

/// The most a tuner's pause buffer holds, in bytes: `megabytes` (the
/// setting), held to a quarter of the space `free` where the cache is
/// (less what the buffers running may still take), so that a small disk
/// isn't filled, though never below the setting's least. A quarter leaves
/// the rest to recordings and the cache's other files.
fn buffer_bytes(megabytes: u32, free: Option<u64>) -> u64 {
    let set = u64::from(megabytes.max(1)) << 20;
    let least = u64::from(crate::BUFFER_MEGABYTES_AT_LEAST) << 20;
    free.map_or(set, |free| set.min((free / 4).max(least)))
}

/// Where a feed's quality sits for a screen: the closest at or under what
/// it shows first, then larger ones, then those that don't say.
fn quality_fit(quality: Option<Quality>, max_height: Option<u32>) -> u32 {
    let rank = |q: Quality| match q {
        Quality::Sd => 0u32,
        Quality::Hd => 1,
        Quality::Fhd => 2,
        Quality::Uhd => 3,
    };
    let wanted = match max_height {
        Some(h) if h <= 576 => 0,
        Some(h) if h <= 720 => 1,
        Some(h) if h <= 1080 => 2,
        _ => 3,
    };
    match quality.map(rank) {
        Some(q) if q <= wanted => wanted - q,
        Some(q) => 4 + (q - wanted),
        None => 3,
    }
}

impl Tuning {
    /// What `profile` asked for on `device` before `asked` ([`Tuning::asks`]),
    /// and hasn't started yet, gives way to it, as to a later channel that
    /// plays: something else is to play there, a film even. So do its sessions
    /// there, at once, but `plays`, which the device still plays. Ready once
    /// their connections are let go.
    pub fn give_way(
        &self,
        profile: Uuid,
        device: Uuid,
        asked: u64,
        plays: Option<Uuid>,
    ) -> impl Future<Output = ()> + Send + use<> {
        let inner = self.0.clone();
        let own = Own { session: None, profile, device, zap: asked };
        let ends = |s: &Session| own.watches(s) && Some(s.id) != plays;
        let mut tuners: Vec<Arc<Tuner>> = {
            let mut state = inner.state();
            let now = inner.now();
            let last = state.played_zaps.entry((profile, device)).or_insert((asked, now));
            if last.0 < asked {
                *last = (asked, now);
            }
            state.sessions.values().filter(|s| ends(s)).map(|s| s.tuner.clone()).collect()
        };
        inner.end_where(ends, &EndReason::Replaced);
        async move {
            // One choosing its tuner now is among those starting once it has.
            let _starting = inner.starting.lock().await;
            {
                let mut state = inner.state();
                let State { joining, tuners: running, .. } = &mut *state;
                let starts = |j: &Joiner| j.taken.is_none() && j.viewer.as_ref().is_some_and(|v| own.starts(v));
                for joiner in joining.values_mut().filter(|j| starts(j)) {
                    joiner.taken = Some(EndReason::Replaced);
                    tuners.extend(running.get(&joiner.tuner).cloned());
                }
                tuners.retain(|t| {
                    let watched = state.sessions.values().any(|s| s.tuner.id == t.id);
                    !watched && !state.records(t.id) && state.joiners(t.id).all(|j| j.taken.is_some())
                });
            }
            futures_util::future::join_all(tuners.iter().map(|t| inner.halt(t))).await;
        }
    }
}

impl Inner {
    /// The connection taking it over would free, and who watches it: those
    /// whose channel is still starting on it too, as they hold it as well.
    fn busy(&self, tuner: &Tuner, asking: &Viewer) -> Busy {
        let state = self.state();
        let recording = state.records(tuner.id);
        let viewer = |viewer: &Viewer, client: &playback::Client, small, starting| BusyViewer {
            account: viewer.account,
            profile: viewer.profile,
            name: viewer.name.clone(),
            admin: viewer.admin,
            client: client.clone(),
            small,
            starting,
        };
        let sessions = || state.sessions.values().filter(|s| s.tuner.id == tuner.id);
        // A device asking again for what it watches, or starts, is there once.
        let mut said: Vec<(Uuid, Uuid)> = sessions().map(|s| (s.viewer.profile, s.device)).collect();
        let mut again = |j: &Starting| {
            let who = (j.viewer.profile, j.device);
            let known = said.contains(&who);
            said.push(who);
            known
        };
        let viewers: Vec<BusyViewer> = sessions()
            .map(|s| viewer(&s.viewer, &s.client, s.small, false))
            .chain(state.starting(tuner.id).filter(|j| !again(j)).map(|j| viewer(&j.viewer, &j.client, j.small, true)))
            .collect();
        let watchers: Vec<Watcher> = viewers.iter().map(|v| Watcher { account: v.account, admin: v.admin }).collect();
        let can_take_over = !viewers.is_empty() && may_take_over(asking.account, asking.admin, recording, &watchers);
        Busy {
            connection: tuner.id,
            provider: tuner.state().provider_name.clone(),
            channel: tuner.channel.clone(),
            recording,
            viewers,
            can_take_over,
        }
    }

    /// The running tuner of a viewer's channel, or a new one. `zap` numbers
    /// the `watch`: a later one on its device goes before it.
    pub(super) async fn tuner_for(
        self: &Arc<Self>,
        watch: &Watch,
        zap: u64,
        channel: &ChannelRow,
        group: bool,
    ) -> Result<(Arc<Tuner>, Joining), TuneError> {
        self.tuner_with(channel, Some((watch, zap)), group).await
    }

    /// The channel's running tuner, or a new one, held by the one asking
    /// until its session or claim does.
    pub(super) async fn tuner_with(
        self: &Arc<Self>,
        channel: &ChannelRow,
        watch: Option<(&Watch, u64)>,
        group: bool,
    ) -> Result<(Arc<Tuner>, Joining), TuneError> {
        let _starting = self.starting.lock().await;
        // Overtaken as it waited its turn: it takes no connection.
        if let Some((w, zap)) = watch
            && self.state().overtaken(w.viewer.profile, w.device, zap)
        {
            return Err(TuneError::Ended(EndReason::Replaced));
        }
        let tuner = self.choose_tuner(channel, watch, group).await?;
        let now = self.now();
        tuner.state().last_activity = now;
        let starting = watch.map(|(w, zap)| Starting {
            viewer: w.viewer.clone(),
            device: w.device,
            client: w.client.clone().bounded(),
            small: w.small,
            zap,
        });
        let id = self.context.new_id();
        self.state().joining.insert(id, Joiner { tuner: tuner.id, viewer: starting, taken: None });
        let joining = Joining { inner: self.clone(), id };
        Ok((tuner, joining))
    }

    async fn choose_tuner(
        self: &Arc<Self>,
        channel: &ChannelRow,
        watch: Option<(&Watch, u64)>,
        group: bool,
    ) -> Result<Arc<Tuner>, TuneError> {
        let asking = watch.map(|(watch, zap)| (watch, Own::of(watch, zap)));
        // A group must qualify every viewer before ending even the first
        // viewer's previous play. A full provider can refuse the group.
        let own = asking.as_ref().filter(|_| !group).map(|(_, own)| own);
        let claimant = if asking.is_some() { Holder::LocalViewers } else { Holder::LocalRecording };
        let running = self.state().tuners.values().find(|t| t.channel.id == channel.id && t.is_live()).cloned();
        if let Some(tuner) = running {
            return Ok(tuner);
        }
        let feeds = self.live.feeds_of(channel.id).await?;
        if feeds.is_empty() {
            return Err(TuneError::Offline);
        }
        let max_height = watch.and_then(|(w, _)| w.plays.fits_lines());
        // Each provider's decision, once.
        let mut decisions: HashMap<Uuid, (Decision, Holding)> = HashMap::new();
        let mut limits: HashMap<Uuid, u32> = HashMap::new();
        for feed in &feeds {
            if decisions.contains_key(&feed.provider) || self.provider(feed.provider).is_none() {
                continue;
            }
            let limit = self.limit_of(feed).await;
            limits.insert(feed.provider, limit);
            let in_use = self.in_use_but(feed.provider, own);
            let uses = self.uses(&in_use, feed.provider);
            let reserve = u32::try_from(feed.reserve.max(0)).unwrap_or(0);
            decisions.insert(feed.provider, (decide(claimant, limit, reserve, &uses), in_use));
        }
        let free = |feed: &FeedRow| {
            decisions.get(&feed.provider).is_some_and(|(d, _)| matches!(d, Decision::Free | Decision::LetGo(_)))
        };
        let mut order: Vec<usize> = (0..feeds.len()).filter(|i| decisions.contains_key(&feeds[*i].provider)).collect();
        order.sort_by_key(|i| {
            let f = &feeds[*i];
            (f.offline(), !free(f), quality_fit(f.quality, max_height), f.position, *i)
        });
        if order.is_empty() {
            return Err(TuneError::Offline);
        }
        // A feed with a connection free, or one let go, or taken back.
        let chosen = order.iter().copied().find(|i| free(&feeds[*i]));
        if let Some(index) = chosen {
            if let Some((Decision::LetGo(at), in_use)) = decisions.get(&feeds[index].provider) {
                let halted = &in_use[*at].0;
                // What this takes the place of can't go on without its
                // connection: it ends now, whether or not this one starts.
                if let Some(own) = own {
                    self.give_way(halted, own);
                }
                self.halt(halted).await;
            }
            return self.start(channel, feeds, index).await;
        }
        let Some((watch, own)) = asking else {
            for index in order.iter().copied() {
                if let Some((Decision::Record(at), in_use)) = decisions.get(&feeds[index].provider) {
                    let taken = in_use[*at].0.clone();
                    let sees = self.who_sees(&taken, channel).await;
                    self.end_taken(&taken, channel, &sees, |channel| EndReason::Recording { channel });
                    self.halt(&taken).await;
                    return self.start(channel, feeds, index).await;
                }
            }
            return Err(TuneError::NoConnectionFree(Vec::new()));
        };
        let viewer = &watch.viewer;
        // Taking one over, where they may.
        if let Some(connection) = watch.take_over.filter(|_| !group) {
            let target = order.iter().copied().find_map(|i| {
                let (_, in_use) = decisions.get(&feeds[i].provider)?;
                in_use.iter().find(|(t, _)| t.id == connection).map(|(t, _)| (i, t.clone()))
            });
            let Some((index, taken)) = target else { return Err(TuneError::NotYours) };
            let sees = self.who_sees(&taken, channel).await;
            // One let go meanwhile is nobody's to refuse.
            if !self.busy(&taken, viewer).can_take_over && !self.unwatched(&taken) {
                return Err(TuneError::NotYours);
            }
            // The viewer's own on it, given up for this one, ends as
            // replaced, not taken over by themselves.
            self.give_way(&taken, &own);
            let limit = limits.get(&feeds[index].provider).copied().unwrap_or(1);
            self.end_taken_over(&taken, channel, &sees, (viewer, &watch.client.device), limit);
            self.halt(&taken).await;
            return self.start(channel, feeds, index).await;
        }
        // What holds each connection the channel could use.
        let mut busy = Vec::new();
        let mut seen = Vec::new();
        for index in order {
            let provider = feeds[index].provider;
            if seen.contains(&provider) {
                continue;
            }
            seen.push(provider);
            if let Some((_, in_use)) = decisions.get(&provider) {
                busy.extend(in_use.iter().map(|(t, _)| self.busy(t, viewer)));
            }
        }
        Err(TuneError::NoConnectionFree(busy))
    }

    /// Ends what is `own` on `tuner`, whose connection goes to the channel
    /// asked for.
    fn give_way(&self, tuner: &Tuner, own: &Own) {
        // Its starts first: one that has its session meanwhile is among the
        // sessions.
        self.take_from_starting(tuner, |j| own.starts(j), &EndReason::Replaced);
        self.end_where(|s| s.tuner.id == tuner.id && own.watches(s), &EndReason::Replaced);
    }

    /// Starts a tuner of `channel` on `feeds[index]`.
    async fn start(
        self: &Arc<Self>,
        channel: &ChannelRow,
        feeds: Vec<FeedRow>,
        index: usize,
    ) -> Result<Arc<Tuner>, TuneError> {
        let feed = &feeds[index];
        let provider = self.provider(feed.provider).ok_or(TuneError::Offline)?;
        let name = self.live.provider_name(feed.provider).await;
        let settings = self.live.settings().await?;
        let id = self.context.new_id();
        let minutes = u64::from(settings.buffer_minutes.max(1));
        let cache = self.cache.clone();
        let free = tokio::task::spawn_blocking(move || {
            // Made first: a folder not there yet has no space to read.
            let _ = std::fs::create_dir_all(&cache);
            playback::machine::free_space(&cache)
        })
        .await
        .ok()
        .flatten();
        // What the buffers running may still take isn't free for this one.
        // Tuners start one at a time (`starting`), each among the running
        // before the next starts, so two asked at once count each other's.
        let running: Vec<Arc<Tuner>> = self.state().tuners.values().filter(|t| t.is_live()).cloned().collect();
        let promised: u64 = running.iter().map(|t| t.buffer.room()).sum();
        let (buffer, writer) = Buffer::new(
            self.cache.join(id.simple().to_string()),
            self.context.clone(),
            Duration::from_secs(minutes * 60),
            buffer_bytes(settings.buffer_megabytes, free.map(|free| free.saturating_sub(promised))),
        )
        .await?;
        let now = self.now();
        let tuner = Arc::new(Tuner {
            id,
            channel: channel.clone(),
            feeds,
            buffer,
            state: Mutex::new(TunerState {
                feed: index,
                provider,
                provider_name: name,
                left: BTreeMap::new(),
                connected: false,
                failing_over: false,
                offline: false,
                ended: false,
                error: None,
                bytes_in: 0,
                last_byte: now,
                last_played: now,
                last_activity: now,
                rate: (now, 0, 0),
                switch_to: None,
                leaving: None,
                picture: None,
                moves: 0,
                not_there: false,
                waited_out: false,
            }),
            stop: watch::channel(false).0,
            kick: Notify::new(),
            switch: Notify::new(),
            done: watch::channel(false).0,
            hls: tokio::sync::Mutex::default(),
            making: Mutex::default(),
            asked: Mutex::default(),
            no_slot: Mutex::default(),
        });
        self.state().tuners.insert(id, tuner.clone());
        tokio::spawn(tuner::pull(self.clone(), tuner.clone(), writer));
        Ok(tuner)
    }

    /// Stops a tuner, and waits for its connection to close.
    pub(super) async fn halt(&self, tuner: &Tuner) {
        tuner.halt();
        let mut done = tuner.done.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(5), done.wait_for(|done| *done)).await;
        self.take_away(tuner).await;
    }

    /// Takes a stopped tuner away: its buffer's files, its HLS.
    pub(crate) async fn take_away(&self, tuner: &Tuner) {
        self.state().tuners.remove(&tuner.id);
        tuner.buffer.remove().await;
        end_hls(tuner).await;
    }

    // What the tuner's pull tells.

    pub(crate) async fn unplayable(&self, feed: &FeedRow) {
        if let Err(err) = self.live.mark_unplayable(feed.provider, &feed.feed).await {
            tracing::warn!("a feed can't be marked offline: {err}");
        }
    }

    pub(crate) async fn played(&self, feed: &FeedRow) {
        if feed.unplayable
            && let Err(err) = self.live.mark_played(feed.provider, &feed.feed).await
        {
            tracing::warn!("a feed can't be marked online: {err}");
        }
    }

    /// Its sessions' players learn of a failover through their state.
    pub(crate) fn tuner_changed(&self, tuner: &Tuner) {
        let state = self.state();
        for session in state.sessions.values().filter(|s| s.tuner.id == tuner.id) {
            let _ = self.changes.send(LiveChange::Changed { session: session.id, profile: session.viewer.profile });
        }
    }

    /// The pull ended: offline, its sessions end.
    pub(crate) fn tuner_ended(&self, tuner: &Tuner) {
        if tuner.state().offline {
            self.end_where(|s| s.tuner.id == tuner.id, &EndReason::Offline);
        }
        self.woken.notify_one();
    }

    /// Moves `tuner`, which only the session `id` watches, to the
    /// channel's own 1080p feed (as its feed's name says) where that feed's
    /// provider has a connection free, and waits for it to play. Decided and
    /// moved in one look, as [`Inner::next_feed`] does, so the connection is
    /// counted taken at once. Its HLS is then made again from it, if still
    /// no one else watches. Whether it plays from that feed now.
    pub(super) async fn to_own_smaller(self: &Arc<Self>, tuner: &Arc<Tuner>, id: Uuid) -> bool {
        let current = tuner.state().feed;
        if tuner.feeds.get(current).is_some_and(|f| f.quality == Some(Quality::Fhd)) {
            return false;
        }
        let mut order: Vec<usize> = (0..tuner.feeds.len())
            .filter(|i| *i != current && tuner.feeds[*i].quality == Some(Quality::Fhd) && !tuner.feeds[*i].offline())
            .collect();
        order.sort_by_key(|i| (tuner.feeds[*i].position, *i));
        let mut chosen = None;
        for index in order {
            let feed = &tuner.feeds[index];
            let Some(provider) = self.provider(feed.provider) else { continue };
            let limit = self.limit_of(feed).await;
            let name = self.live.provider_name(feed.provider).await;
            let reserve = u32::try_from(feed.reserve.max(0)).unwrap_or(0);
            let mut held = self.state();
            if !self.alone(&held, tuner, id) {
                return false;
            }
            // The tuner's own connection counts as free: it lets it go.
            let in_use = uses(&held, &holding(&held, feed.provider, Some(tuner.id), None), feed.provider);
            if decide(Holder::LocalViewers, limit, reserve, &in_use) == Decision::Free {
                let mut state = tuner.state();
                let left = tuner.feeds[state.feed].provider;
                state.leaving = (left != feed.provider).then_some(left);
                state.moved_to(index);
                state.provider = provider;
                state.provider_name = name;
                state.left.clear();
                state.connected = false;
                state.switch_to = Some(index);
                drop(state);
                if let Some(session) = held.sessions.get_mut(&id) {
                    session.own_smaller = true;
                }
                chosen = Some(index);
                break;
            }
        }
        let Some(index) = chosen else { return false };
        // A permit, kept if the pull isn't reading just now.
        tuner.switch.notify_one();
        let mut stop = tuner.stop.subscribe();
        let wait = async {
            loop {
                {
                    let state = tuner.state();
                    if state.ended || state.feed != index || (state.switch_to.is_none() && state.connected) {
                        break;
                    }
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(50)) => {}
                    _ = stop.changed() => break,
                }
            }
        };
        let _ = tokio::time::timeout(self.timings.first_bytes, wait).await;
        let moved = {
            let state = tuner.state();
            !state.ended && state.feed == index && state.switch_to.is_none() && state.connected
        };
        if !moved {
            // Not playing it in time: the pull goes on with it, and the picture is made smaller too.
            return false;
        }
        tracing::info!(channel = %tuner.channel.id, session = %id, "a player that can't decode the picture moved to the channel's 1080p feed");
        // The tuner's HLS was made from the bigger picture: made again from
        // this one at the next read, unless someone joined meanwhile and
        // reads it. Alone, every live channel it has is the session's.
        if !self.alone(&self.state(), tuner, id) {
            return true;
        }
        end_hls(tuner).await;
        true
    }

    /// Whether only the session `id` uses `tuner`: no other session, no
    /// recording, no one joining.
    fn alone(&self, state: &State, tuner: &Tuner, id: Uuid) -> bool {
        state.sessions.values().all(|s| s.tuner.id != tuner.id || s.id == id)
            && !state.recordings.contains_key(&tuner.id)
            && state.joiners(tuner.id).next().is_none()
    }

    /// The next feed a failing tuner moves to: one not left yet, or left a
    /// while before another last played ([`TunerState::left`]), whose
    /// provider has a connection free, the tuner's own counted free.
    /// The tuner is moved to it at once, nothing awaited between deciding
    /// and moving, so a background retry sees its provider taken.
    pub(crate) async fn next_feed(self: &Arc<Self>, tuner: &Tuner) -> Option<()> {
        let (left, played) = {
            let state = tuner.state();
            (state.left.clone(), state.last_played)
        };
        let again = |at: &Duration| played.saturating_sub(*at) >= self.timings.retry_every;
        let mut order: Vec<usize> = (0..tuner.feeds.len()).filter(|i| left.get(i).is_none_or(again)).collect();
        order.sort_by_key(|i| (left.contains_key(i), tuner.feeds[*i].offline(), tuner.feeds[*i].position, *i));
        for index in order {
            let feed = &tuner.feeds[index];
            let Some(provider) = self.provider(feed.provider) else { continue };
            let limit = self.limit_of(feed).await;
            let name = self.live.provider_name(feed.provider).await;
            let reserve = u32::try_from(feed.reserve.max(0)).unwrap_or(0);
            // Decided and moved in one look, so a background retry's claim
            // is seen, or sees the tuner on it.
            let held = self.state();
            let in_use = uses(&held, &holding(&held, feed.provider, Some(tuner.id), None), feed.provider);
            if decide(Holder::LocalViewers, limit, reserve, &in_use) == Decision::Free {
                let mut state = tuner.state();
                state.moved_to(index);
                state.provider = provider;
                state.provider_name = name;
                // Failed over: a move asked for meanwhile is over, and the
                // connection it left closed.
                state.switch_to = None;
                state.leaving = None;
                return Some(());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_buffer_is_held_to_a_quarter_of_the_space_free() {
        const MB: u64 = 1 << 20;
        assert_eq!(buffer_bytes(4096, None), 4096 * MB, "the setting, where free space can't be read");
        assert_eq!(buffer_bytes(4096, Some(1 << 40)), 4096 * MB, "a large disk: the setting");
        assert_eq!(buffer_bytes(4096, Some(2000 * MB)), 500 * MB, "a small one: a quarter of what's free");
        assert_eq!(buffer_bytes(4096, Some(100 * MB)), 64 * MB, "never below the setting's least");
        assert_eq!(buffer_bytes(64, Some(0)), 64 * MB);
    }
}
