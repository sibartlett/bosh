//! Borrow the active AirPlay player for a timing check. Dropping the
//! result without committing it lets the ordinary player carry on.
use super::*;

pub(crate) struct Probe {
    pub timing: Timing,
    pub answer: Option<oneshot::Sender<Sample>>,
    pub plans: Plans,
    pub events: mpsc::Sender<Event>,
    pub media: Uuid,
    pub casting: Casting,
    pub id: u64,
}

pub struct Adoption {
    timing: Timing,
    source: playback::PlayingSource,
    generation: u64,
    caster: Caster,
    casting: Casting,
    id: u64,
    events: mpsc::Sender<Event>,
    read: mpsc::Receiver<Event>,
    link: SyncLink,
    pub at: i64,
    pub position: i64,
}

impl State {
    fn source(&self, caster: Caster, source: playback::PlayingSource) -> Option<(&Found, u64)> {
        let live = self.sessions.get(&source.media)?;
        let key = live.device.key();
        let (id, token) = self.playing.get(&key)?;
        (self.casting == Some(true)
            && self.home.contains(&caster.account)
            && live.caster == caster
            && live.work == source.work
            && live.playback_device == Some(source.who.device)
            && live.channel.is_none()
            && live.state == Playing::Playing
            && live.device.group_tv()
            && !live.stop.is_cancelled()
            && !token.is_cancelled()
            && !self.pending.contains_key(&key)
            && !self.synchronized.contains_key(id)
            && !self.asked_for.values().any(|a| a.key == key)
            && live.commands.as_ref().is_some_and(|tx| tx.capacity() == tx.max_capacity())
            && live.airplay.is_some())
        .then_some((&live.device, *id))
    }
}

impl Casting {
    pub fn playing_tv(&self, caster: Caster, source: playback::PlayingSource) -> Option<Uuid> {
        let state = self.state();
        let (device, _) = state.source(caster, source)?;
        Some(menu::target_id(&device.key()))
    }

    pub async fn sample_tv(&self, caster: Caster, source: playback::PlayingSource) -> Option<Adoption> {
        let (plans, rx) = watch::channel(None);
        let (events, read) = mpsc::channel(16);
        let (answer, result) = oneshot::channel();
        let (id, generation, timing) = {
            let mut state = self.state();
            let (device, id) = state.source(caster, source)?;
            let target = menu::target_id(&device.key());
            let timing = state.timings.for_player(caster, target);
            let (player, generation) = state.sessions.get(&source.media)?.airplay.as_ref()?;
            player.probe(Probe {
                timing: timing.clone(),
                answer: Some(answer),
                plans: rx,
                events: events.clone(),
                media: source.media,
                casting: self.clone(),
                id,
            })?;
            (id, *generation, timing)
        };
        let sample = tokio::time::timeout(Duration::from_secs(3), result).await.ok()?.ok()?;
        Some(Adoption {
            timing,
            source,
            generation,
            caster,
            casting: self.clone(),
            id,
            events,
            read,
            link: SyncLink {
                live: false,
                height: None,
                address: None,
                path_home: None,
                sign_in: None,
                device: source.who.device,
                plans,
            },
            at: sample.at,
            position: sample.position,
        })
    }
}

impl Adoption {
    pub fn correction(&self) -> Correction {
        Correction::new(self.timing.clone())
    }

    /// Keep the route and playback reservations in step. The same lock
    /// order is used when an ordinary cast first takes its queue.
    pub fn commit(
        self,
        session: Uuid,
        reserve: impl FnOnce() -> Option<(Uuid, Uuid)>,
    ) -> Option<(SyncLink, mpsc::Receiver<Event>, Uuid, Uuid)> {
        let mut state = self.casting.state();
        let (device, id) = state.source(self.caster, self.source)?;
        if id != self.id
            || self.link.plans.is_closed()
            || state.sessions.get(&self.source.media)?.airplay.as_ref()?.1 != self.generation
        {
            return None;
        }
        let receiver = Receiver {
            timing: self.timing,
            casting: self.casting.clone(),
            target: menu::target_id(&device.key()),
            device: device.clone(),
            caster: self.caster,
            who: self.source.who,
            events: self.events.clone(),
        };
        let (newcomer, ticket) = reserve()?;
        state.synchronized.insert(id, Route { session, account: self.caster.account, ticket, events: self.events });
        // A queue advance gets a new stream on the same reserved device.
        let mut next = self.link.plans.subscribe();
        tokio::spawn(async move {
            let changed = next
                .wait_for(|p| p.as_ref().is_some_and(|p| p.ticket != Some(ticket) || p.release))
                .await
                .is_ok_and(|p| p.as_ref().is_some_and(|p| p.ticket.is_some() && !p.release));
            if changed {
                next.mark_changed();
                receiver.run(next, Some(id), id).await;
            }
        });
        Some((self.link, self.read, newcomer, ticket))
    }
}

impl Probe {
    pub fn status(&self, sample: Sample) {
        let mut state = self.casting.state();
        if let Some(live) = state.sessions.get_mut(&self.media)
            && live.measured(sample)
        {
            let key = live.device.key();
            menu::changed(&state, &key);
        }
    }
    pub fn settling(&self, position: i64) {
        if let Some(live) = self.casting.state().sessions.get_mut(&self.media) {
            live.position_ms = position;
        }
    }

    pub fn release(&self) {
        self.casting.state().synchronized.remove(&self.id);
    }
    pub fn rate_refused(&self) {
        let device = self.casting.state().sessions.get(&self.media).map(|s| s.device.key());
        if let Some(key) = device {
            self.casting.problem(&key, &CastError::Failed("groups.cannotJoin"));
        }
    }
}
