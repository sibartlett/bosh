//! A TV takes the same private ticket as a socket player. The coordinator
//! owns progress and the queue. Casting owns pairing, the keyed media URL,
//! the remote target and the lifetime of the receiver connection.

mod correction;
pub use correction::Correction;

use super::*;
use crate::airplay::player::synchronized::{Sample, Transport};
use targets::{Command, SyncLink, SyncPlan, SyncReading, SyncState, TargetError};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::oneshot;

pub enum Event {
    Reading(SyncReading),
    Remote {
        session: Uuid,
        ticket: Uuid,
        from: targets::Who,
        command: Command,
        reply: oneshot::Sender<Result<(), TargetError>>,
    },
}

#[derive(Clone)]
pub(crate) struct Route {
    pub session: Uuid,
    pub account: Uuid,
    ticket: Uuid,
    events: mpsc::Sender<Event>,
}

impl Route {
    pub async fn send(self, from: targets::Who, command: Command) -> Result<(), TargetError> {
        let (reply, answer) = oneshot::channel();
        self.events
            .try_send(Event::Remote { session: self.session, ticket: self.ticket, from, command, reply })
            .map_err(|_| TargetError::Busy)?;
        answer.await.map_err(|_| TargetError::Gone)?
    }
}

impl Casting {
    pub(crate) fn route(&self, key: &str) -> Option<Route> {
        let state = self.state();
        let id = state
            .starting
            .get(key)
            .map(|s| s.0)
            .or_else(|| state.sessions.values().find(|s| s.device.key() == key).map(|s| s.asked))?;
        state.synchronized.get(&id).cloned()
    }

    fn receiver(&self, caster: Caster, target: Uuid) -> Option<Found> {
        let state = self.state();
        if state.casting != Some(true) || !state.home.contains(&caster.account) {
            return None;
        }
        state.registered.iter().find_map(|(key, (device, _))| {
            (menu::target_id(key) == target
                && device.protocol == Protocol::AirPlay
                && device.video
                && profiles::apple_tv(device.model.as_deref()))
            .then(|| device.clone())
        })
    }

    /// Call only after checking group_tvs and the account. No connection
    /// is opened until the whole selection is committed and has a plan.
    pub fn synchronized_player(&self, caster: Caster, target: Uuid) -> Option<(SyncLink, mpsc::Receiver<Event>)> {
        let device = self.receiver(caster, target)?;
        let key = device.key();
        let previous = self
            .state()
            .sessions
            .values()
            .find(|s| s.caster == caster && s.device.key() == key)
            .and_then(|s| s.playback_device);
        let who = Who { profile: caster.profile, device: previous.unwrap_or_else(|| self.inner.context.new_id()) };
        let (plans, receive) = watch::channel(None);
        let (events, read) = mpsc::channel(16);
        let player = Receiver { casting: self.clone(), target, device, caster, who, events };
        tokio::spawn(player.run(receive));
        Some((SyncLink { device: who.device, plans }, read))
    }
}

type Plans = watch::Receiver<Option<SyncPlan>>;

struct Receiver {
    casting: Casting,
    target: Uuid,
    device: Found,
    caster: Caster,
    who: Who,
    events: mpsc::Sender<Event>,
}

impl Receiver {
    async fn run(self, mut plans: Plans) {
        if plans.changed().await.is_err() {
            return;
        }
        loop {
            let Some(plan) = plans.borrow_and_update().clone() else { break };
            let (Some(ticket), Some(work)) = (plan.ticket, plan.work) else { break };
            let asked = Noted::title(&self.casting, &self.device.key(), self.caster.profile, None);
            let mut registration = Registration { receiver: &self, asked, stream: None, live: None };
            let mut current = plans.clone();
            let outcome = tokio::select! {
                biased;
                change = plans.wait_for(|p| p.as_ref().and_then(|p| p.ticket) != Some(ticket)) => {
                    if change.is_err() { break; }
                    continue;
                }
                _ = registration.asked.ours.clone().cancelled_owned() => Err(()),
                result = registration.play(&mut current, ticket, work, plan.session) => result,
            };
            if outcome.is_err() {
                // A failure ends just this reservation, even if a seek or
                // pause meanwhile invalidated the last plan revision.
                self.casting.inner.playback.release_player(ticket);
                if !registration.asked.ours.is_cancelled() {
                    self.casting.problem(&self.device.key(), &CastError::Failed("groups.cannotJoin"));
                }
                break;
            }
        }
    }

    async fn allowed(&self) -> bool {
        let casting = &self.casting;
        casting.receiver(self.caster, self.target).as_ref() == Some(&self.device)
            && store::home_accounts(&casting.inner.db).await.is_ok_and(|h| h.contains(&self.caster.account))
            && casting.group_tvs().await.is_ok_and(|list| list.is_some_and(|t| t.get(&self.target) == Some(&true)))
    }
}

/// The cast id guards every removal. Even cancellation in the middle of a
/// converter start must leave the next attempt's menu entry intact.
struct Registration<'a> {
    receiver: &'a Receiver,
    asked: Noted,
    stream: Option<String>,
    live: Option<Uuid>,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let key = self.receiver.device.key();
        let mut state = self.receiver.casting.state();
        let id = self.asked.id;
        state.synchronized.remove(&id);
        if state.pending.get(&key).is_some_and(|p| p.0 == id) {
            state.pending.remove(&key);
        }
        if state.starting.get(&key).is_some_and(|p| p.0 == id) {
            state.starting.remove(&key);
        }
        if state.playing.get(&key).is_some_and(|p| p.0 == id) {
            state.playing.remove(&key);
        }
        if let Some(session) = self.live {
            state.sessions.remove(&session);
        }
        if let Some(stream) = &self.stream {
            state.subtitled.remove(stream);
        }
        menu::changed(&state, &key);
    }
}

impl Registration<'_> {
    fn register(&self, start: Starting, route: Route) -> Result<(), ()> {
        let mut state = self.receiver.casting.state();
        let key = self.receiver.device.key();
        let id = self.asked.id;
        if state.casting != Some(true)
            || self.asked.ours.is_cancelled()
            || state.pending.get(&key).is_some_and(|p| p.0 > id)
            || state.playing.get(&key).is_some_and(|p| p.0 > id)
        {
            return Err(());
        }
        overtake(&state, &key, self.receiver.caster.profile, id);
        if let Some((_, before)) = state.pending.insert(key.clone(), (id, self.asked.ours.clone())) {
            before.cancel();
        }
        state.starting.insert(key.clone(), (id, start));
        state.synchronized.insert(id, route);
        menu::changed(&state, &key);
        Ok(())
    }

    fn report(&mut self, played: &Played, left_out: bool, sample: Sample) -> Result<(), ()> {
        let mut state = self.receiver.casting.state();
        let key = self.receiver.device.key();
        let id = self.asked.id;
        if self.asked.ours.is_cancelled() {
            return Err(());
        }
        if self.live.is_none() {
            if !matches!(sample.state, SyncState::Playing | SyncState::Ready) {
                return Ok(());
            }
            // Keep a previous cast until the replacement actually moves.
            if sample.state == SyncState::Ready && state.playing.contains_key(&key) {
                return Ok(());
            }
            if state.pending.get(&key).is_none_or(|p| p.0 != id) {
                return Err(());
            }
            let (_, start) = state.starting.remove(&key).ok_or(())?;
            state.pending.remove(&key);
            state.asked_for.remove(&id);
            if let Some((_, before)) = state.playing.insert(key.clone(), (id, self.asked.ours.clone())) {
                before.cancel();
            }
            state.sessions.retain(|_, s| s.device.key() != key);
            state.problems.remove(&key);
            state.undone.remove(&key);
            state.sessions.insert(
                played.session,
                Live {
                    caster: self.receiver.caster,
                    playback_device: Some(self.receiver.who.device),
                    asked: id,
                    named: None,
                    device: start.device,
                    work: start.work,
                    title: start.title,
                    duration_ms: played.duration_ms,
                    state: Playing::Buffering,
                    position_ms: played.start_ms,
                    volume: None,
                    subtitles_left_out: left_out,
                    commands: mpsc::channel(1).0,
                    stop: self.asked.given_up.clone(),
                    shown_to: start.shown_to,
                    channel: None,
                    stepped: Stepped::default(),
                },
            );
            self.live = Some(played.session);
        }
        let live = state.sessions.get_mut(&played.session).ok_or(())?;
        let previous = live.state;
        live.state = match sample.state {
            SyncState::Playing => Playing::Playing,
            SyncState::Ready => Playing::Paused,
            _ => Playing::Buffering,
        };
        if previous != live.state || live.position_ms.abs_diff(sample.position) >= 1000 {
            live.position_ms = sample.position;
            menu::changed(&state, &key);
        }
        Ok(())
    }

    async fn play(&mut self, plans: &mut Plans, ticket: Uuid, work: Uuid, session: Uuid) -> Result<(), ()> {
        let r = self.receiver;
        let c = &r.casting;
        let key = r.device.key();
        if !r.allowed().await {
            return Err(());
        }
        c.count_cast(&key).map_err(|_| ())?;
        let base = c.inner.listening.base_url(r.device.address).ok_or(())?;
        let limits = c.inner.sees.play_limits(r.caster.profile).await;
        let title = c.inner.catalog.work_to_play(&limits.access, work).await.map_err(|_| ())?.ok_or(())?;
        if !CASTABLE.contains(&title.kind.as_str()) || !c.inner.sees.sees(r.caster.profile, work).await {
            return Err(());
        }
        let shown_to = Arc::new(c.shown_to(r.caster, work).await);
        let start = Starting { work, title: title.title.clone(), shown_to, device: r.device.clone(), channel: None };
        self.register(start, Route { session, account: r.caster.account, ticket, events: r.events.clone() })?;
        let cast = Cast {
            id: None,
            device: key,
            work,
            start_ms: None,
            copy: None,
            audio: None,
            subtitles: SubtitlesAsked::Unasked,
            queue_from: None,
            from: None,
            then: None,
        };
        let attempt = Attempt {
            casting: c,
            caster: r.caster,
            cast: &cast,
            device: &r.device,
            title: &title.title,
            base: &base,
            asked: &self.asked,
            started: &Arc::default(),
            launched: &Mutex::default(),
            carries: None,
        };
        let model = profiles::airplay_model(r.device.model.as_deref());
        attempt.describe(r.who).await;
        let request = attempt.request(model, None, cast.subtitles, None).await;
        let playback = &c.inner.playback;
        let mut played = playback.play_synchronized(r.who, request.clone(), ticket).await.map_err(|_| ())?;
        let mut left_out = false;
        if !played.method.is_stream() && played.subtitles.as_ref().is_some_and(|s| s.delivery == Delivery::Beside) {
            let mut stream = request;
            stream.asked = Some(Asked::Stream);
            stream.replaces = Some(played.session);
            match playback.play_synchronized(r.who, stream, ticket).await {
                Ok(replacement) => played = replacement,
                Err(_) => left_out = true,
            }
        }
        self.asked.started(played.session);
        let (media, left_out) = attempt.media(model, &played, left_out);
        self.stream = Some(played.key.clone());
        if !r.allowed().await {
            return Err(());
        }
        #[cfg(feature = "test-util")]
        if let Some(fake) = c.inner.fake_receiver.get() {
            let session = fake.open(c.inner.context.clone(), &r.device);
            return self.follow(session, plans, ticket, played, media, left_out).await;
        }
        // A sleeping receiver may miss the first connection. Only retry
        // before sending any media, never on a pairing refusal.
        let mut tries = 0;
        let session = loop {
            match c.connect_airplay(&r.device, true).await {
                Ok(Connected::AirPlay(session)) => break *session,
                Err(Failure::Lost | Failure::NotStarted(_)) if tries < 2 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if !r.allowed().await {
                        return Err(());
                    }
                }
                _ => return Err(()),
            }
        };
        self.follow(session, plans, ticket, played, media, left_out).await
    }

    async fn follow<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        &mut self,
        session: Session<S>,
        plans: &mut Plans,
        ticket: Uuid,
        played: Played,
        media: Media,
        left_out: bool,
    ) -> Result<(), ()> {
        let mut closing = Closing(Some(Transport::new(session, media)));
        let tv = closing.0.as_mut().ok_or(())?;
        tokio::time::timeout(Duration::from_secs(10), tv.load()).await.map_err(|_| ())?.map_err(|_| ())?;
        loop {
            let plan = plans.borrow_and_update().clone().ok_or(())?;
            if plan.ticket != Some(ticket) {
                return Ok(());
            }
            tv.apply(&plan).await.map_err(|_| ())?;
            tokio::select! {
                biased;
                changed = plans.changed() => { changed.map_err(|_| ())?; continue; }
                _ = tokio::time::sleep(tv.wait(&plan)) => {}
            }
            let sample =
                tokio::time::timeout(Duration::from_secs(2), tv.poll(&plan)).await.map_err(|_| ())?.map_err(|_| ())?;
            let Some(sample) = sample else { continue };
            if plans.has_changed().unwrap_or(true) {
                continue;
            }
            self.report(&played, left_out, sample)?;
            self.receiver
                .events
                .send(Event::Reading(SyncReading {
                    session: plan.session,
                    revision: plan.revision,
                    ticket,
                    playback: Some(played.session),
                    state: sample.state,
                    at_ms: sample.at,
                    position_ms: sample.position,
                    delay_ms: Some(sample.delay),
                    rate_per_mille: Some(sample.rate),
                }))
                .await
                .map_err(|_| ())?;
        }
    }
}

// A Stop or a new ticket can arrive during any request. The old AirPlay
// session has its own stream id, even when its successor uses the same TV.
struct Closing<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(Option<Transport<S>>);

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> Drop for Closing<S> {
    fn drop(&mut self) {
        if let Some(mut tv) = self.0.take() {
            tokio::spawn(async move {
                tv.close().await;
            });
        }
    }
}
