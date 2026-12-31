//! Manual admission. Adapters hold a connection and a membership, never
//! another player's ticket. Only the first join has to sample the source.

use super::*;
use playback::PlayingSource;
use std::sync::Weak;
use targets::joining::{Answer, Connection, Current, Error, Joining, Membership, Offer};

struct Coordinator(Weak<crate::Inner>);

impl crate::Api {
    pub fn joining(&self) -> Arc<dyn Joining> {
        Arc::new(Coordinator(Arc::downgrade(&self.state.0)))
    }
}

fn error(e: ApiError) -> Error {
    match e.code {
        ErrorCode::NotFound | ErrorCode::Forbidden => Error::NotFound,
        ErrorCode::Conflict => Error::Changed,
        _ => Error::Unavailable,
    }
}

fn viewer_of(c: &Connection) -> Viewer {
    Viewer { account: c.who.account, profile: c.who.profile, admin: false }
}

fn player(c: &Connection) -> Who {
    Who { profile: c.who.profile, device: c.device }
}

// Leave the original one-second target in place when the extra preparation
// would put the first frame at the end of the title.
fn join_position(position: i64, duration: Option<i64>, extra_ms: u8) -> i64 {
    let start = position.saturating_add(1000);
    let extended = start.saturating_add(i64::from(extra_ms));
    match duration {
        Some(end) if extended >= end => start.min(end),
        _ => extended,
    }
}

struct Access {
    rights: catalog::Access,
    streams: usize,
    tvs: HashMap<Uuid, bool>,
}

impl Access {
    async fn read(state: &AppState, c: &Connection) -> Result<Self, Error> {
        let targets::Who { account, profile } = c.who;
        if c.changed.is_closed()
            || !state.accounts.player_signed_in(c.sign_in, account, profile).await.map_err(|_| Error::Unavailable)?
        {
            return Err(Error::NotFound);
        }
        let limits = state.seer.effective(profile, false).await.map_err(|_| Error::Unavailable)?;
        let tvs = crate::groups::household_tvs(state, account).await.map_err(error)?.unwrap_or_default();
        Ok(Self { rights: limits.access, streams: limits.playing.streams_at_once(), tvs })
    }

    fn group(&self, c: &Connection, g: &Group) -> bool {
        g.live.is_none()
            && g.account == c.who.account
            && g.owner.profile == c.who.profile
            && g.players.iter().all(|p| g.browser(p.target) || self.tvs.get(&p.target) == Some(&true))
    }

    async fn title(&self, state: &AppState, work: Uuid, copy: Option<Uuid>) -> Result<(), Error> {
        let title = state
            .catalog
            .work_to_play(&self.rights, work)
            .await
            .map_err(|_| Error::Unavailable)?
            .ok_or(Error::NotFound)?;
        if !title.copies.iter().any(|item| item.reachable() && copy.is_none_or(|id| item.id == id)) {
            return Err(Error::NotFound);
        }
        Ok(())
    }
}

enum SourceLink {
    Browser(browser::Socket),
    Tv(cast::synchronized::Adoption),
}

struct Candidate {
    offer: Offer,
    entry: Uuid,
    source: Option<(PlayingSource, Uuid)>,
}

fn browser(state: &AppState, c: &Connection, source: PlayingSource, target: Uuid) -> Option<browser::Socket> {
    let socket = state.synchronized.browsers.find(c.who, source)?;
    socket.without_start(|| Some(()))?;
    let link = state.targets.synchronization(&c.who, target)?;
    let t = state.targets.find(&c.who, target)?;
    (link.plans.same_channel(&socket.link.plans)
        && !link.plans.is_closed()
        && t.state.playing == targets::Playing::Playing
        && t.state.work == Some(source.work)
        && t.state.channel.is_none())
    .then_some(socket)
}

fn caster(c: &Connection) -> cast::Caster {
    cast::Caster { account: c.who.account, profile: c.who.profile }
}

fn candidates(state: &AppState, c: &Connection, access: &Access) -> Result<Vec<Candidate>, Error> {
    let playback = playback(state).map_err(error)?;
    let mut out = vec![];
    let groups = state.synchronized.lock();
    let at = now(state);
    let name = |target| {
        state.targets.find(&c.who, target).filter(|t| t.reachable).map(|t| t.description.worded(i18n::ENGLISH))
    };
    for g in groups.values() {
        if !access.group(c, g)
            || !g.advancing(playback, at)
            || g.players.iter().any(|p| p.who.device == c.device)
            || !playback.can_join(player(c), g.id, access.streams)
        {
            continue;
        }
        let Some(entry) = playback.group_entry(g.id, g.work) else { continue };
        let label = g
            .saved
            .as_ref()
            .map(|s| s.name.clone())
            .or_else(|| g.players.iter().find(|p| p.original).and_then(|p| name(p.target)))
            .or_else(|| {
                let first = g
                    .players
                    .iter()
                    .filter(|p| !p.guest() && p.who.profile == c.who.profile)
                    .find_map(|p| name(p.target))
                    .or_else(|| {
                        g.players
                            .iter()
                            .any(|p| p.guest())
                            .then(|| i18n::Text::new("remote.player").render(i18n::ENGLISH))
                    })?;
                let others = g.players.len() - 1;
                Some(if others == 0 { first } else { format!("{first} +{others}") })
            });
        let Some(name) = label else { continue };
        out.push(Candidate {
            offer: Offer { id: g.offer, name, work: g.work, position_ms: g.position(at) },
            entry,
            source: None,
        });
    }
    for s in playback.sources(c.who.profile) {
        if s.who.device == c.device || !playback.can_join(player(c), s.media, access.streams) {
            continue;
        }
        let target = if s.browser.is_some() {
            let target = crate::remote::browser_id(c.who.account, s.who.device);
            if browser(state, c, s, target).is_none() {
                continue;
            }
            target
        } else {
            let Some(tv) = state.casting.get().and_then(|cast| cast.playing_tv(caster(c), s)) else { continue };
            if access.tvs.get(&tv) != Some(&true) {
                continue;
            }
            tv
        };
        if groups.values().any(|g| g.players.iter().any(|p| p.target == target)) {
            continue;
        }
        let Some(name) = name(target) else { continue };
        out.push(Candidate {
            offer: Offer { id: s.offer, work: s.work, name, position_ms: s.position },
            entry: s.entry,
            source: Some((s, target)),
        });
    }
    Ok(out)
}

impl Coordinator {
    fn state(&self) -> Result<AppState, Error> {
        self.0.upgrade().map(AppState).ok_or(Error::Unavailable)
    }

    async fn member(&self, c: &Connection, m: Membership) -> Result<(AppState, Current, u64, SyncLink), Error> {
        let state = self.state()?;
        let rights = Access::read(&state, c).await?;
        let playback = playback(&state).map_err(error)?;
        let (work, id) = {
            let groups = state.synchronized.lock();
            let g =
                groups.values().find(|g| g.players.iter().any(|p| p.member(c) == Some(m))).ok_or(Error::NotFound)?;
            (g.work, g.id)
        };
        rights.title(&state, work, None).await?;
        if !playback.can_join(player(c), id, rights.streams) {
            return Err(Error::NotFound);
        }
        let (current, epoch, link) = {
            let mut groups = state.synchronized.lock();
            tick(&mut groups, playback, id, now(&state));
            let g = groups.get(&id).filter(|g| rights.group(c, g)).ok_or(Error::NotFound)?;
            if g.work != work {
                return Err(Error::Changed);
            }
            let p =
                g.players.iter().find(|p| p.member(c) == Some(m) && p.replacing.is_none()).ok_or(Error::NotFound)?;
            let entry = playback.group_entry(id, g.work).ok_or(Error::Changed)?;
            (p.instruction(entry, g.mode()), g.epoch, p.link.clone())
        };
        Ok((state, current, epoch, link))
    }
}

impl Joining for Coordinator {
    fn list<'a>(&'a self, c: &'a Connection) -> Answer<'a, Vec<Offer>> {
        Box::pin(async move {
            let state = self.state()?;
            let rights = Access::read(&state, c).await?;
            let mut offers = vec![];
            for item in candidates(&state, c, &rights)? {
                if rights.title(&state, item.offer.work, item.source.map(|(s, _)| s.copy)).await.is_ok() {
                    offers.push(item.offer);
                }
            }
            offers.sort_by_key(|o| o.id);
            let mut names = HashSet::new();
            for offer in &mut offers {
                let base = offer.name.clone();
                let mut n = 1;
                while !names.insert(offer.name.clone()) {
                    n += 1;
                    offer.name = format!("{base} ({n})");
                }
            }
            Ok(offers)
        })
    }

    fn join<'a>(&'a self, c: &'a Connection, offer: Uuid) -> Answer<'a, Membership> {
        Box::pin(async move {
            let state = self.state()?;
            let gate = state.synchronized.gate(offer);
            let _guard = gate.lock().await;
            let existing = state.synchronized.lock().values().flat_map(|g| &g.players).find_map(|p| p.member(c));
            if let Some(m) = existing {
                let (_, current, _, _) = self.member(c, m).await?;
                let groups = state.synchronized.lock();
                return groups
                    .get(&current.plan.session)
                    .filter(|g| {
                        g.offer == offer && m.offer == offer && g.players.iter().any(|p| p.member(c) == Some(m))
                    })
                    .map(|_| m)
                    .ok_or(Error::Changed);
            }
            let mut rights = Access::read(&state, c).await?;
            let Some(choice) = candidates(&state, c, &rights)?.into_iter().find(|item| item.offer.id == offer) else {
                // Only an accessible, still-current offer may reveal
                // that a session filled or paused since the last list.
                let work = state
                    .synchronized
                    .lock()
                    .values()
                    .find(|g| g.offer == offer && rights.group(c, g))
                    .map(|g| g.work)
                    .ok_or(Error::NotFound)?;
                rights.title(&state, work, None).await?;
                return Err(Error::Changed);
            };
            let work = choice.offer.work;
            rights.title(&state, work, choice.source.map(|(s, _)| s.copy)).await?;
            let sampled = if let Some((source, target)) = choice.source {
                let (link, (time, position)) = if source.browser.is_some() {
                    let tab = browser(&state, c, source, target).ok_or(Error::Changed)?;
                    let point = tab.sample(&state, source).await.ok_or(Error::Changed)?;
                    (SourceLink::Browser(tab), point)
                } else {
                    let cast = state
                        .casting
                        .get()
                        .ok_or(Error::Changed)?
                        .sample_tv(caster(c), source)
                        .await
                        .ok_or(Error::Changed)?;
                    let point = (cast.at, cast.position);
                    (SourceLink::Tv(cast), point)
                };
                rights = Access::read(&state, c).await?;
                rights.title(&state, work, Some(source.copy)).await?;
                Some((source, target, link, time, position))
            } else {
                None
            };
            let playback = playback(&state).map_err(error)?;
            let mut groups = state.synchronized.lock();
            let at = now(&state);
            groups.retain(|_, g| g.account != c.who.account || g.tick(playback, at));
            if c.changed.is_closed()
                || groups.values().any(|g| {
                    g.players.iter().any(|p| {
                        (g.account == c.who.account && p.who.device == c.device)
                            || p.connection().is_some_and(|existing| existing.changed.same_channel(&c.changed))
                    })
                })
            {
                return Err(Error::Changed);
            }
            let m = Membership { id: playback.player_id(), offer };
            let reserve = |id, position, source| {
                playback.join_player(
                    id,
                    player(c),
                    c.sign_in,
                    c.changed.clone(),
                    work,
                    choice.entry,
                    rights.streams,
                    position,
                    source,
                )
            };
            if let Some((source, target, source_link, time, position)) = sampled {
                let age = at - time;
                let position = position.saturating_add(age);
                if !(0..=clock::FRESH).contains(&age)
                    || groups.values().any(|g| g.players.iter().any(|p| p.target == target))
                {
                    return Err(Error::Changed);
                }
                let id = state.context.new_id();
                let start = join_position(position, Some(source.duration), c.extra_prepare_ms);
                let adopt = || {
                    let (ticket, original) = reserve(id, start, Some((source, position)))?;
                    Some((ticket, original?))
                };
                let (receiver, ticket, original, attachment) = match source_link {
                    SourceLink::Browser(tab) => {
                        let current = browser(&state, c, source, target).ok_or(Error::Changed)?;
                        if !current.link.plans.same_channel(&tab.link.plans) {
                            return Err(Error::Changed);
                        }
                        let (ticket, original) = tab.without_start(adopt).ok_or(Error::Changed)?;
                        (receivers::Choice { link: tab.link, tv: None }, ticket, original, Some(tab.attachment))
                    }
                    SourceLink::Tv(tv) => {
                        if rights.tvs.get(&target) != Some(&true) {
                            return Err(Error::NotFound);
                        }
                        let correction = tv.correction();
                        let (link, events, ticket, original) = tv.commit(id, adopt).ok_or(Error::Changed)?;
                        receivers::receive(&state, viewer_of(c), target, events);
                        (receivers::Choice { link, tv: Some(correction) }, ticket, original, None)
                    }
                };
                let mut g = Group::new(id, c.who.account, source.who, work, Some(source.duration), position, at);
                g.offer = offer;
                g.adopt(source, target, receiver, original, attachment);
                g.catch_up(c, m, ticket, at, start);
                groups.insert(id, g);
                run(&state, id);
                tick(&mut groups, playback, id, at);
            } else {
                let g = groups
                    .values_mut()
                    .find(|g| g.offer == offer && rights.group(c, g) && g.advancing(playback, at))
                    .ok_or(Error::Changed)?;
                let start = join_position(g.position(at), g.duration, c.extra_prepare_ms);
                let (ticket, _) = reserve(g.id, start, None).ok_or(Error::Changed)?;
                g.catch_up(c, m, ticket, at, start);
                g.membership(playback);
                g.tick(playback, at);
            }
            Ok(m)
        })
    }

    fn current<'a>(&'a self, c: &'a Connection, m: Membership) -> Answer<'a, Current> {
        Box::pin(async move { Ok(self.member(c, m).await?.1) })
    }

    fn report<'a>(&'a self, c: &'a Connection, m: Membership, r: SyncReading) -> Answer<'a, ()> {
        Box::pin(async move {
            let (state, _, _, link) = self.member(c, m).await?;
            reading(&state, viewer_of(c), &link, r).await.then_some(()).ok_or(Error::Changed)
        })
    }

    fn feedback<'a>(
        &'a self,
        c: &'a Connection,
        m: Membership,
        plan: &'a Current,
        report: targets::joining::Feedback,
    ) -> Answer<'a, ()> {
        Box::pin(async move {
            let (state, current, _, _) = self.member(c, m).await?;
            let playback = playback(&state).map_err(error)?;
            let id = current.plan.session;
            let epoch = {
                let mut groups = state.synchronized.lock();
                let at = now(&state);
                let g = groups.get_mut(&id).ok_or(Error::Changed)?;
                let outcome = g.feedback(playback, c, m, plan, report, at)?;
                let epoch = g.epoch;
                tick(&mut groups, playback, id, at);
                if !outcome {
                    return Ok(());
                }
                epoch
            };
            ended(&state, playback, viewer_of(c), id, epoch).await.then_some(()).ok_or(Error::Changed)
        })
    }

    fn control<'a>(&'a self, c: &'a Connection, m: Membership, entry: Uuid, command: Command) -> Answer<'a, ()> {
        Box::pin(async move {
            let (state, current, epoch, _) = self.member(c, m).await?;
            if !current.confirmed || entry != current.entry {
                return Err(Error::Changed);
            }
            act(
                &state,
                viewer_of(c),
                current.plan.session,
                transport(&command).ok_or(Error::Changed)?,
                Origin::Member(epoch, c.clone(), m),
            )
            .await
            .map_err(error)
        })
    }

    fn leave(&self, c: &Connection, m: Membership) {
        let Ok(state) = self.state() else { return };
        let Ok(playback) = playback(&state) else { return };
        let mut groups = state.synchronized.lock();
        let Some(g) = groups.values_mut().find(|g| g.players.iter().any(|p| p.member(c) == Some(m))) else { return };
        let id = g.id;
        let at = now(&state);
        g.remove(playback, m.id, at, false);
        tick(&mut groups, playback, id, at);
    }
}

pub(super) async fn check_next(state: &AppState, c: &Connection, id: Uuid, work: Uuid) -> Result<(), Error> {
    let rights = Access::read(state, c).await?;
    rights.title(state, work, None).await?;
    if !playback(state).map_err(error)?.can_join(player(c), id, rights.streams)
        || !state.synchronized.lock().get(&id).is_some_and(|g| rights.group(c, g))
    {
        return Err(Error::NotFound);
    }
    Ok(())
}
