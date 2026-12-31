//! A TV takes the same private ticket as a socket player. The coordinator
//! owns progress and the queue. Casting owns pairing, the keyed media URL,
//! the remote target and the lifetime of the receiver connection.

mod correction;
mod timing;
pub use correction::Correction;
pub(crate) use timing::{Timing, Timings};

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

impl State {
    fn available_for_live(&self, key: &str, caster: Caster) -> bool {
        !self.sessions.values().any(|s| s.device.key() == key && s.caster != caster)
            && !self.asked_for.values().any(|a| a.key == key && a.profile != caster.profile && !a.ours.is_cancelled())
    }

    /// A Stop for a pending cast leaves another profile's play alone.
    /// Return true when canceling that request completes the Stop.
    pub(crate) fn stop_replacement(&self, key: &str, profile: Uuid) -> bool {
        let Some(live) = self.sessions.values().find(|s| s.device.key() == key) else { return false };
        let mut canceled = false;
        for (id, pending) in &self.asked_for {
            if pending.key == key && pending.profile == profile {
                pending.given_up.cancel();
                moved_away(self, &pending.moves_from, profile, *id);
                canceled = true;
            }
        }
        canceled && live.caster.profile != profile
    }

    pub(crate) fn route(&self, key: &str) -> Option<&Route> {
        // Match target_state. The old cast owns controls until handoff.
        let id = self.playing.get(key).map(|p| p.0).or_else(|| self.starting.get(key).map(|s| s.0))?;
        self.synchronized.get(&id)
    }
}

impl Casting {
    pub(crate) fn route(&self, key: &str) -> Option<Route> {
        self.state().route(key).cloned()
    }

    fn receiver(&self, caster: Caster, target: Uuid) -> Option<Found> {
        let state = self.state();
        if state.casting != Some(true) || !state.home.contains(&caster.account) {
            return None;
        }
        state.registered.iter().find_map(|(key, (device, _))| {
            (device.group_tv() && menu::target_id(key) == target).then(|| device.clone())
        })
    }

    /// A group choice does not authorize taking a busy TV from another
    /// profile. Registration checks again under the cast lock.
    pub fn available_for_live(&self, caster: Caster, target: Uuid) -> bool {
        let Some(device) = self.receiver(caster, target) else { return false };
        self.state().available_for_live(&device.key(), caster)
    }

    /// Call only after checking group_tvs and the account. No connection
    /// is opened until the whole selection is committed and has a plan.
    pub fn synchronized_player(
        &self,
        caster: Caster,
        target: Uuid,
    ) -> Option<(SyncLink, mpsc::Receiver<Event>, Correction)> {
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
        let timing = self.state().timings.for_player(caster, target);
        let player = Receiver { timing: timing.clone(), casting: self.clone(), target, device, caster, who, events };
        // A slow tune must not displace a newer cast on the same TV.
        let order = self.state().next_cast;
        tokio::spawn(player.run(receive, None, order));
        Some((SyncLink { live: None, device: who.device, plans }, read, Correction::new(timing)))
    }
}

type Plans = watch::Receiver<Option<SyncPlan>>;

struct Receiver {
    timing: Timing,
    casting: Casting,
    target: Uuid,
    device: Found,
    caster: Caster,
    who: Who,
    events: mpsc::Sender<Event>,
}

impl Live {
    fn measured(&mut self, sample: Sample) -> bool {
        let previous = self.state;
        self.state = match sample.state {
            SyncState::Playing => Playing::Playing,
            SyncState::Ready => Playing::Paused,
            _ => Playing::Buffering,
        };
        if previous == self.state && self.position_ms.abs_diff(sample.position) < 1000 {
            return false;
        }
        self.position_ms = sample.position;
        true
    }
}

impl Sample {
    pub(crate) fn reading(self, plan: &SyncPlan, ticket: Uuid, media: Uuid) -> SyncReading {
        SyncReading {
            session: plan.session,
            revision: plan.revision,
            ticket,
            playback: Some(media),
            state: self.state,
            at_ms: self.at,
            position_ms: self.position,
            delay_ms: Some(self.delay),
            rate_per_mille: Some(self.rate),
        }
    }
}

impl Receiver {
    async fn run(self, mut plans: Plans, mut joined: Option<u64>, selected: u64) {
        if plans.changed().await.is_err() {
            return;
        }
        loop {
            let Some(plan) = plans.borrow_and_update().clone() else { break };
            if plan.release {
                break;
            }
            let (Some(ticket), Some(work)) = (plan.ticket, plan.work.or_else(|| plan.live.as_ref().map(|l| l.channel)))
            else {
                break;
            };
            let asked = Noted::title(&self.casting, &self.device.key(), self.caster.profile, None);
            // Live tuning may take several seconds before the first plan.
            // A newer cast made in the meantime keeps the screen.
            let order = *joined.get_or_insert(if plan.live.is_some() { selected } else { asked.id });
            let mut registration = Registration {
                receiver: &self,
                asked,
                order,
                stream: None,
                live: None,
                handed_back: false,
                remember_basic: false,
            };
            let mut current = plans.clone();
            let replaced = async {
                let changed = plans.wait_for(|p| p.as_ref().and_then(|p| p.ticket) != Some(ticket)).await.is_ok();
                // The last sender retires on release. Let the player
                // finish settling that ticket on the same connection.
                if !changed && plans.borrow().as_ref().is_some_and(|p| p.release) {
                    std::future::pending::<()>().await;
                }
                changed
            };
            let outcome = tokio::select! {
                biased;
                changed = replaced => {
                    if !changed { break; }
                    continue;
                }
                _ = registration.asked.ours.clone().cancelled_owned() => Err(CastError::Superseded),
                result = registration.play(&mut current, ticket, work, plan.session) => result,
            };
            if let Err(error) = outcome {
                // A failure ends just this reservation, even if a seek or
                // pause meanwhile invalidated the last plan revision.
                self.casting.inner.playback.release_player(ticket);
                if !registration.asked.ours.is_cancelled() {
                    tracing::warn!("an AirPlay player left the group: {error}");
                    self.casting.problem(&self.device.key(), &error);
                }
                break;
            }
        }
    }

    async fn allowed(&self) -> bool {
        let casting = &self.casting;
        if !casting.inner.listening.reachable()
            || !store::home_accounts(&casting.inner.db).await.is_ok_and(|h| h.contains(&self.caster.account))
        {
            return false;
        }
        let Ok(pairing) = store::pairing(&casting.inner.db, &casting.inner.sealer, &self.device.id).await else {
            return false;
        };
        casting.receiver(self.caster, self.target).as_ref() == Some(&self.device)
            && (pairing.is_some() || casting.state().open.contains(&self.device.key()))
    }
}

struct Item {
    session: Uuid,
    start_ms: i64,
    duration_ms: Option<i64>,
}

/// The cast id guards every removal. Even cancellation in the middle of a
/// converter start must leave the next attempt's menu entry intact.
struct Registration<'a> {
    receiver: &'a Receiver,
    asked: Noted,
    order: u64,
    handed_back: bool,
    remember_basic: bool,
    stream: Option<String>,
    live: Option<Uuid>,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        if self.handed_back {
            return;
        }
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
    fn register(&self, start: Starting, route: Route) -> Result<(), CastError> {
        let mut state = self.receiver.casting.state();
        let key = self.receiver.device.key();
        let id = self.asked.id;
        if state.casting != Some(true)
            || (start.channel.is_some() && !state.available_for_live(&key, self.receiver.caster))
            || self.asked.ours.is_cancelled()
            || state.pending.get(&key).is_some_and(|p| p.0 > self.order)
            || state.playing.get(&key).is_some_and(|p| p.0 > self.order)
        {
            return Err(CastError::Superseded);
        }
        // A queued title has no claim over a newer choice of cast.
        if state
            .asked_for
            .iter()
            .any(|(&other, a)| other != id && other > self.order && a.key == key && !a.ours.is_cancelled())
        {
            return Err(CastError::Superseded);
        }
        overtake(&state, &key, self.receiver.caster.profile, self.order);
        if let Some((_, before)) = state.pending.insert(key.clone(), (id, self.asked.ours.clone())) {
            before.cancel();
        }
        state.starting.insert(key.clone(), (id, start));
        state.synchronized.insert(id, route);
        menu::changed(&state, &key);
        Ok(())
    }

    fn report(&mut self, played: &Item, left_out: bool, sample: Sample) -> Result<(), CastError> {
        let mut state = self.receiver.casting.state();
        let key = self.receiver.device.key();
        let id = self.asked.id;
        if self.asked.ours.is_cancelled() {
            return Err(CastError::Superseded);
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
                return Err(CastError::Superseded);
            }
            let (_, start) = state.starting.remove(&key).ok_or(CastError::Superseded)?;
            state.pending.remove(&key);
            state.asked_for.remove(&id);
            state.take_device(&key, id, self.asked.ours.clone());
            state.sessions.insert(
                played.session,
                Live {
                    airplay: None,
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
                    commands: None,
                    stop: self.asked.given_up.clone(),
                    shown_to: start.shown_to,
                    channel: start.channel,
                    stepped: Stepped::default(),
                },
            );
            self.live = Some(played.session);
        }
        if self.remember_basic && sample.state == SyncState::Playing {
            self.remember_basic = false;
            if let Some(model) = &self.receiver.device.model
                && state.refused.len() < KNOWN_AT_MOST
            {
                state.refused.insert(model.clone());
            }
        }
        let live = state.sessions.get_mut(&played.session).ok_or(CastError::Superseded)?;
        if live.measured(sample) {
            menu::changed(&state, &key);
        }
        Ok(())
    }

    async fn prepare(
        &mut self,
        ticket: Uuid,
        work: Uuid,
        session: Uuid,
        model: Model,
    ) -> Result<(Item, Media, bool), CastError> {
        let r = self.receiver;
        let c = &r.casting;
        let key = r.device.key();
        if !r.allowed().await {
            return Err(CastError::Failed("groups.cannotJoin"));
        }
        let base = c.inner.listening.base_url(r.device.address).ok_or(CastError::Unreachable)?;
        let title = c.castable_work(r.caster.profile, work).await?;
        let shown_to = Arc::new(c.shown_to(r.caster, work).await);
        let start = Starting { work, title: title.title.clone(), shown_to, device: r.device.clone(), channel: None };
        if !c.state().synchronized.contains_key(&self.asked.id) {
            self.register(start, Route { session, account: r.caster.account, ticket, events: r.events.clone() })?;
        }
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
        attempt.describe(r.who).await;
        let request = attempt.request(model, None, cast.subtitles, None).await;
        let playback = &c.inner.playback;
        let first = playback.play_synchronized(r.who, request.clone(), ticket).await;
        let mut played = match first {
            Err(PlayError::LimitReached { limit, sessions })
                if !self.asked.ours.is_cancelled() && c.make_room(&cast.device, limit, &sessions).await =>
            {
                playback.play_synchronized(r.who, request.clone(), ticket).await
            }
            result => result,
        }
        .map_err(play_error)?;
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
        self.stream = Some(played.key);
        Ok((
            Item { session: played.session, start_ms: played.start_ms, duration_ms: played.duration_ms },
            media,
            left_out,
        ))
    }

    async fn play(&mut self, plans: &mut Plans, ticket: Uuid, work: Uuid, session: Uuid) -> Result<(), CastError> {
        let r = self.receiver;
        r.casting.count_cast(&r.device.key())?;
        if plans.borrow().as_ref().is_some_and(|plan| plan.live.is_some()) {
            return self.try_model(plans, ticket, work, session, Model::basic(Protocol::AirPlay)).await;
        }
        let identity = r.device.model.as_deref();
        let basic = Model::basic(Protocol::AirPlay);
        let model = if identity.is_some_and(|m| r.casting.state().refused.contains(m)) {
            basic
        } else {
            profiles::airplay_model(identity)
        };
        let result = self.try_model(plans, ticket, work, session, model).await;
        if !matches!(result, Err(CastError::NotCastable)) || model == basic || self.live.is_some() {
            return result;
        }
        // Keep the same reservation. Only the media profile changes.
        // Only the receiver's refusal of an actual stream counts.
        // Playback may instead have had no matching copy for this model.
        if let Some(stream) = self.stream.take() {
            self.remember_basic = true;
            r.casting.state().subtitled.remove(&stream);
        }
        self.try_model(plans, ticket, work, session, basic).await
    }

    async fn try_model(
        &mut self,
        plans: &mut Plans,
        ticket: Uuid,
        work: Uuid,
        session: Uuid,
        model: Model,
    ) -> Result<(), CastError> {
        let plan = plans.borrow().clone().ok_or(CastError::Superseded)?;
        let (played, media, left_out) = if let Some(live) = plan.live {
            let r = self.receiver;
            let base = r.casting.inner.listening.base_url(r.device.address).ok_or(CastError::Unreachable)?;
            let channel = channels::OnChannel { id: live.channel, name: live.name, number: live.number };
            let start = Starting {
                work: Uuid::nil(),
                title: channel.label(),
                shown_to: Arc::new(HashSet::from([r.caster.profile])),
                device: r.device.clone(),
                channel: Some(channel.clone()),
            };
            self.register(start, Route { session, account: r.caster.account, ticket, events: r.events.clone() })?;
            let media = Media {
                url: format!("{base}{}", live.stream),
                content_type: "application/x-mpegurl".into(),
                start_ms: plan.position_ms,
                title: channel.label(),
                subtitle: None,
                fmp4: false,
                live: true,
            };
            (Item { session: live.playback, start_ms: plan.position_ms, duration_ms: None }, media, false)
        } else {
            self.prepare(ticket, work, session, model).await?
        };
        let r = self.receiver;
        let c = &r.casting;
        if !r.allowed().await {
            return Err(CastError::Failed("groups.cannotJoin"));
        }
        #[cfg(feature = "test-util")]
        if let Some(fake) = c.inner.fake_receiver.get() {
            let session = fake.open(c.inner.context.clone(), &r.device, model == Model::basic(Protocol::AirPlay));
            return self.follow(session, plans, ticket, played, media, left_out).await;
        }
        // A sleeping receiver may miss the first connection. Only retry
        // before sending any media, never on a pairing refusal.
        let mut tries = 0;
        let session = loop {
            match c.connect_airplay(&r.device, true).await {
                Ok(session) => break session,
                Err(Failure::Lost) if tries < 2 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if !r.allowed().await {
                        return Err(CastError::Failed("groups.cannotJoin"));
                    }
                }
                Err(Failure::NeedsPairing) => return Err(CastError::pairing_needed(&r.device)),
                Err(_) => return Err(CastError::Failed("casting.failed.noAnswer")),
            }
        };
        self.follow(session, plans, ticket, played, media, left_out).await
    }

    async fn follow<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        &mut self,
        session: Session<S>,
        plans: &mut Plans,
        ticket: Uuid,
        played: Item,
        media: Media,
        left_out: bool,
    ) -> Result<(), CastError> {
        let mut closing = Closing(Some(Transport::new(session, media)));
        let tv = closing.0.as_mut().ok_or(CastError::Superseded)?;
        tv.use_timing(self.receiver.timing.clone(), self.remember_basic);
        if let Some(live) = plans.borrow().as_ref().and_then(|p| p.live.as_ref()) {
            tv.window(live);
        }
        let timeout = |_| CastError::Failed("groups.cannotJoin");
        tokio::time::timeout(Duration::from_secs(10), tv.load()).await.map_err(timeout)?.map_err(timing_error)?;
        loop {
            let plan = plans.borrow_and_update().clone().ok_or(CastError::Superseded)?;
            if plan.ticket != Some(ticket) {
                return Ok(());
            }
            if plan.release {
                tv.settle(&plan).await.map_err(timing_error)?;
                let (player, events) = closing.0.take().ok_or(CastError::Stopped)?.ordinary();
                let (commands, rx) = mpsc::channel(COMMANDS_AT_MOST);
                let r = self.receiver;
                let mut state = r.casting.state();
                let live = state.sessions.get_mut(&played.session).ok_or(CastError::Stopped)?;
                let key = self.stream.take().ok_or(CastError::Superseded)?;
                live.position_ms = plan.position_ms;
                live.commands = Some(commands);
                state.synchronized.remove(&self.asked.id);
                let following = Following {
                    casting: r.casting.clone(),
                    caster: r.caster,
                    session: played.session,
                    key,
                    device: r.device.clone(),
                    duration_ms: played.duration_ms,
                    start_ms: plan.position_ms,
                    cast_id: self.asked.id,
                };
                self.handed_back = true;
                tokio::spawn(following.follow(
                    Player::AirPlay(player),
                    events,
                    rx,
                    self.asked.ours.clone(),
                    self.asked.given_up.clone(),
                ));
                return Ok(());
            }
            tv.apply(&plan).await.map_err(timing_error)?;
            tokio::select! {
                biased;
                changed = plans.changed() => { changed.map_err(|_| CastError::Stopped)?; continue; }
                _ = tokio::time::sleep(tv.wait(&plan)) => {}
            }
            let sample = tokio::time::timeout(Duration::from_secs(2), tv.poll(&plan))
                .await
                .map_err(timeout)?
                .map_err(timing_error)?;
            let Some(sample) = sample else { continue };
            if plans.has_changed().unwrap_or(true) {
                continue;
            }
            self.report(&played, left_out, sample)?;
            self.receiver
                .events
                .send(Event::Reading(sample.reading(&plan, ticket, played.session)))
                .await
                .map_err(|_| CastError::Stopped)?;
        }
    }
}

fn timing_error(error: std::io::Error) -> CastError {
    tracing::debug!("AirPlay timing failed: {error}");
    if error.kind() == std::io::ErrorKind::Unsupported {
        CastError::NotCastable
    } else {
        CastError::Failed("groups.cannotJoin")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_transient_setup_failures_retry_after_pairing() {
        use std::io::ErrorKind;
        for kind in [ErrorKind::ConnectionRefused, ErrorKind::TimedOut, ErrorKind::UnexpectedEof] {
            assert_eq!(setup_failure(kind.into(), true), Failure::Lost);
            assert!(matches!(setup_failure(kind.into(), false), Failure::NotStarted(_)));
        }
        assert!(matches!(setup_failure(ErrorKind::InvalidData.into(), true), Failure::NotStarted(_)));
        for err in [Failed::Wait(Duration::from_secs(30)), Failed::Refused("refused")] {
            assert!(matches!(failure(err, true), Failure::NotStarted(_)));
        }
    }
}

mod attachment;
pub use attachment::Adoption;
pub(crate) use attachment::Probe;
