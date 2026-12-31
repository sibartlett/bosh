//! Live groups use the same clock, correction and private plan channels as
//! titles. Each room owns one tuner viewer. No queue, play ticket discount,
//! resume point or catalog authority is involved.
use super::*;
use ::live::tuning::{Plays, Report, Timeline, TuneError, Tuning, Watch, Watching};
use playback::{Client, ClientKind, PlayState};
use targets::LivePlan;

type Selection = Vec<(Uuid, receivers::Choice)>;

#[derive(Serialize, ToSchema)]
pub(crate) struct LiveInfo {
    name: String,
    number: Option<String>,
    start_ms: i64,
    edge_ms: i64,
}

pub(super) struct Broadcast {
    pub timeline: Timeline,
    name: String,
    number: Option<String>,
    /// Only explicit withdrawals can advance this while a channel is tuning.
    pub tuning_epoch: Option<u64>,
    generation: Uuid,
}

impl Broadcast {
    pub fn info(&self) -> LiveInfo {
        let range = self.timeline.range();
        LiveInfo {
            name: self.name.clone(),
            number: self.number.clone(),
            start_ms: range.earliest(),
            edge_ms: range.live(),
        }
    }
}

pub(super) struct Stream {
    tuning: Tuning,
    profile: Uuid,
    pub watching: Watching,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.tuning.leave(self.profile, self.watching.session, true);
    }
}

impl Stream {
    pub fn current(&self) -> bool {
        self.tuning.read_ago(self.profile, self.watching.session).is_ok()
    }

    pub fn report(&self, state: PlayState, behind: i64) {
        let report = Report { state, behind_ms: Some(behind.max(0) as u64), small: None };
        let _ = self.tuning.report(self.profile, self.watching.session, report);
    }

    pub fn plan(&self) -> LivePlan {
        let w = &self.watching;
        LivePlan {
            channel: w.channel.id,
            name: w.channel.name.clone(),
            number: w.channel.number.clone(),
            playback: w.session,
            stream: format!("/api/v1/live/streams/{}/", w.key),
            first: 0,
            origin_ms: 0,
            start_ms: 0,
            edge_ms: 0,
        }
    }
}

fn unavailable() -> ApiError {
    ApiError::new(ErrorCode::Unavailable, "play.streamNotMade")
}

pub(crate) async fn allowed(state: &AppState, viewer: Viewer, channel: Uuid) -> Result<limits::Effective, ApiError> {
    let effective = state.seer.effective(viewer.profile, false).await.map_err(failed)?;
    let seeing = ::live::Seeing { profile: viewer.profile, groups: effective.live.groups.clone() };
    if !effective.live.watch
        || !state.live.get().ok_or_else(unavailable)?.sees_channel(&seeing, channel).await.map_err(failed)?
    {
        return Err(ApiError::not_found());
    }
    Ok(effective)
}

fn tuner_device(target: Uuid, choice: &receivers::Choice) -> (Uuid, ClientKind) {
    if choice.tv.is_some() { (target, ClientKind::AirPlay) } else { (choice.link.device, ClientKind::Browser) }
}

fn check(state: &AppState, viewer: Viewer, selection: &Selection) -> Result<(), ApiError> {
    let mut tuners = HashSet::new();
    for (target, choice) in selection {
        choice.check(state, viewer, *target)?;
        if !tuners.insert(tuner_device(*target, choice).0) {
            return Err(conflict());
        }
        let caster = cast::Caster { account: viewer.account, profile: viewer.profile };
        if choice.tv.is_some() && !state.casting.get().is_some_and(|c| c.available_for_live(caster, *target)) {
            return Err(conflict());
        }
        if choice.tv.is_none() && choice.link.live.is_none() {
            return Err(receivers::unsupported(*target));
        }
    }
    let groups = state.synchronized.lock();
    if groups.values().any(|g| {
        g.account == viewer.account
            && g.owner.profile != viewer.profile
            && g.players.iter().any(|p| selection.iter().any(|(target, _)| *target == p.target))
    }) {
        return Err(conflict());
    }
    Ok(())
}

struct Prepared {
    streams: Vec<Stream>,
    timeline: Timeline,
    devices: Vec<Uuid>,
    replaced: Vec<Uuid>,
    most: usize,
}

async fn prepare(
    state: &AppState,
    viewer: Viewer,
    channel: Uuid,
    selection: &Selection,
    existing: Option<Timeline>,
    zap: u64,
) -> Result<Prepared, ApiError> {
    let tuning = state.tuning.get().ok_or_else(unavailable)?;
    let effective = allowed(state, viewer, channel).await?;
    let profile = viewer.profile;
    let name = state.accounts.household_profile(profile).await.map_err(failed)?.ok_or_else(ApiError::not_found)?.name;
    let streams = effective.playing.streams_at_once();
    if selection.len() > streams {
        return Err(ApiError::new(ErrorCode::LimitReached, "play.limit.streams"));
    }
    check(state, viewer, selection)?;
    // Negotiate once for the group, including each browser's own network.
    // A late join can use the current output or decline it, never move it.
    let playback = playback(state)?;
    // A TV uses the target id for a channel and a playback device id
    // for a title. Each replacement is scoped to this profile.
    let devices: Vec<_> = selection.iter().map(|(_, choice)| choice.link.device).collect();
    let watching: Vec<_> = selection.iter().map(|(target, c)| tuner_device(*target, c)).collect();
    let mut replaced = playback.device_titles(profile, &devices);
    replaced.extend(tuning.group_replacements(profile, &watching, zap).ok_or_else(conflict)?);
    if existing.is_some() && !replaced.is_empty() {
        return Err(conflict());
    }
    let mut plays = Plays {
        max_height: selection.iter().filter_map(|(_, c)| c.link.live.as_ref()?.height).min(),
        max_kbps: selection
            .iter()
            .filter_map(|(_, c)| {
                let browser = c.link.live.as_ref()?;
                playback.network_carries(profile, c.link.device, browser.address?, browser.path_home)
            })
            .min(),
        ..Default::default()
    };
    if let Some(clock) = &existing {
        plays.max_height = plays.max_height.into_iter().chain(clock.height).min();
        plays.max_kbps = plays.max_kbps.into_iter().chain(clock.kbps).min();
    }
    let mut viewers = Vec::new();
    for (target, choice) in selection {
        let tv = choice.tv.is_some();
        let (device, _) = tuner_device(*target, choice);
        let browser = choice.link.live.as_ref();
        let client = if tv {
            Client { kind: ClientKind::AirPlay, cast_by: Some(profile), ..Default::default() }
        } else {
            let browser = browser.ok_or_else(invalid)?;
            Client {
                path_home: browser.path_home,
                account_device: Some(device),
                sign_in: browser.sign_in,
                ..Default::default()
            }
        };
        let watch = Watch {
            viewer: ::live::tuning::Viewer {
                account: viewer.account,
                profile,
                admin: viewer.admin,
                name: name.clone(),
            },
            channel,
            device,
            client,
            address: browser.and_then(|b| b.address),
            small: false,
            plays: plays.clone(),
            take_over: None,
            replaces: None,
            streams: Some(streams),
            uncounted: replaced.clone(),
            asked: Some(zap),
        };
        let watching = tuning.prepare_group(watch).await.map_err(|e| match e {
            TuneError::StreamsLimit(_) => ApiError::new(ErrorCode::LimitReached, "play.limit.streams"),
            TuneError::NoConnectionFree(_) => ApiError::new(ErrorCode::NoConnectionFree, "liveTv.noConnectionFree"),
            TuneError::NotFound => ApiError::not_found(),
            _ => unavailable(),
        })?;
        viewers.push(Stream { tuning: tuning.clone(), profile, watching });
    }
    let mut timeline = existing;
    for stream in &viewers {
        let clock = tuning
            .bind_timeline(&stream.watching, timeline.as_ref(), effective.playing.conversion, &plays)
            .await
            .ok_or_else(unavailable)?;
        timeline = Some(clock);
    }
    let timeline = timeline.ok_or_else(invalid)?;
    if selection.iter().any(|(_, choice)| choice.tv.is_some()) {
        let tvs = crate::groups::household_tvs(state, viewer.account).await?.ok_or_else(unavailable)?;
        for (target, choice) in selection {
            if choice.tv.is_some() && tvs.get(target) != Some(&true) {
                return Err(receivers::unsupported(*target));
            }
        }
    }
    let fresh = allowed(state, viewer, channel).await?;
    if fresh.playing.streams_at_once() < streams || (!fresh.playing.conversion && effective.playing.conversion) {
        return Err(conflict());
    }
    check(state, viewer, selection)?;
    if viewers.iter().any(|v| !v.current()) {
        return Err(conflict());
    }
    Ok(Prepared { streams: viewers, timeline, devices, replaced, most: streams })
}

fn install(
    state: &AppState,
    group: &mut Group,
    selection: Selection,
    prepared: Prepared,
    at: i64,
) -> Result<(), ApiError> {
    let playback = playback(state)?;
    let Prepared { streams, timeline, devices, replaced, most } = prepared;
    let row = &streams.first().ok_or_else(invalid)?.watching.channel;
    let id = group.id;
    let generation = state.context.new_id();
    let position = timeline.range().live();
    let broadcast = Broadcast {
        timeline: timeline.clone(),
        name: row.name.clone(),
        number: row.number.clone(),
        tuning_epoch: None,
        generation,
    };
    let ids: Vec<_> = streams.iter().map(|s| s.watching.session).collect();
    if !state.tuning.get().ok_or_else(unavailable)?.commit_group(group.owner.profile, &ids, most, &replaced, || {
        playback.replace_titles(group.owner.profile, &devices, &replaced)
    }) {
        return Err(conflict());
    }
    group.abort(playback, at);
    group.work = row.id;
    group.live = Some(broadcast);
    group.required = selection.iter().map(|(target, _)| *target).collect();
    for ((target, choice), stream) in selection.into_iter().zip(streams) {
        group.add_live(playback, target, choice, stream, at);
    }
    group.hold(position, false, at);
    let weak = Arc::downgrade(&state.0);
    let profile = group.owner.profile;
    let channel = group.work;
    tokio::spawn(async move {
        if let Some(inner) = weak.upgrade()
            && let Some(live) = inner.live.get()
        {
            let _ = live.watched(profile, channel).await;
        }
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Some(inner) = weak.upgrade() else { break };
            let state = AppState(inner);
            let current =
                |g: &Group| g.live.as_ref().is_some_and(|b| b.generation == generation && b.tuning_epoch.is_none());
            if !state.synchronized.lock().get(&id).is_some_and(current) {
                break;
            }
            if timeline.refresh().await.is_none() {
                let mut groups = state.synchronized.lock();
                if let Some(g) = groups.get_mut(&id).filter(|g| current(g))
                    && let Some(playback) = state.playback.get()
                {
                    g.finish_players(playback, now(&state), true);
                    groups.remove(&id);
                }
                break;
            }
        }
    });
    Ok(())
}

pub(super) async fn begin(
    state: &AppState,
    viewer: Viewer,
    id: Uuid,
    channel: Uuid,
    selection: Selection,
    saved: Option<SavedGroupSnapshot>,
    owner: Who,
) -> Result<SessionInfo, ApiError> {
    let playback = playback(state)?;
    let zap = state.tuning.get().ok_or_else(unavailable)?.asks();
    let prepared = prepare(state, viewer, channel, &selection, None, zap).await?;
    let mut groups = state.synchronized.lock();
    let at = now(state);
    let mut group = Group::new(id, viewer.account, owner, channel, None, 0, at);
    group.saved = saved;
    install(state, &mut group, selection, prepared, at)?;
    groups.retain(|_, g| g.account != viewer.account || g.tick(playback, at));
    // An old stop can share the same socket. Leave its newest plan set.
    group.tick(playback, at);
    let info = group.info(playback, &state.targets, viewer, at, true);
    groups.insert(id, group);
    run(state, id);
    Ok(info)
}

pub(super) async fn act(
    state: &AppState,
    viewer: Viewer,
    id: Uuid,
    epoch: u64,
    action: Control,
) -> Result<(), ApiError> {
    let playback = playback(state)?;
    // A Stop applies to this session even across a hold or disconnect.
    // Keep the household check below when the group has a TV.
    let stopping = matches!(action, Control::Stop);
    let (channel, targets, timeline, tv) = {
        let groups = state.synchronized.lock();
        let g = groups.get(&id).filter(|g| stopping || g.epoch == epoch).ok_or_else(conflict)?;
        let b = g.live.as_ref().ok_or_else(conflict)?;
        if b.tuning_epoch.is_some()
            && !matches!(action, Control::Stop | Control::Channel { .. } | Control::Next | Control::Previous)
        {
            return Err(conflict());
        }
        (g.work, g.players.iter().map(|p| p.target).collect::<Vec<_>>(), b.timeline.clone(), g.has_tv())
    };
    if tv && !state.accounts.is_home(viewer.account).await.map_err(failed)? {
        return Err(ApiError::not_found());
    }
    if !matches!(action, Control::Stop | Control::Leave { .. }) {
        allowed(state, viewer, channel).await?;
    }
    if matches!(action, Control::Next | Control::Previous | Control::Channel { .. }) {
        return change(state, viewer, id, targets, action).await;
    }
    let joining = if let Control::Join { target } = action {
        if targets.len() >= MAX_PLAYERS || targets.contains(&target) {
            return Err(invalid());
        }
        let mut selection = receivers::choices(state, viewer, &[target]).await?;
        if state.synchronized.lock().values().any(|g| {
            g.players.iter().any(|p| {
                p.target == target || (g.account == viewer.account && p.who.device == selection[0].1.link.device)
            })
        }) {
            return Err(conflict());
        }
        let zap = state.tuning.get().ok_or_else(unavailable)?.asks();
        let mut prepared = prepare(state, viewer, channel, &selection, Some(timeline.clone()), zap).await?;
        Some((selection.pop().ok_or_else(invalid)?.1, prepared.streams.pop().ok_or_else(invalid)?, prepared.most))
    } else {
        None
    };
    let mut groups = state.synchronized.lock();
    let at = now(state);
    if let Some((choice, _, _)) = &joining
        && groups
            .values()
            .any(|g| g.account == viewer.account && g.players.iter().any(|p| p.who.device == choice.link.device))
    {
        return Err(conflict());
    }
    let g =
        groups.get_mut(&id).filter(|g| g.epoch == epoch || (stopping && (tv || !g.has_tv()))).ok_or_else(conflict)?;
    let range = timeline.range();
    let position = g.position(at).clamp(range.earliest(), range.end_ms);
    match action {
        Control::Pause | Control::Resume => {
            let pause = matches!(action, Control::Pause);
            if g.paused() != pause {
                g.hold(position, pause, at);
            }
        }
        Control::Seek { position_ms } => g.hold(position_ms.clamp(range.earliest(), range.live()), g.paused(), at),
        Control::Live => g.hold(range.live(), false, at),
        Control::Join { target } => {
            let (choice, stream, most) = joining.ok_or_else(conflict)?;
            choice.check(state, viewer, target)?;
            if !stream.tuning.commit_group(viewer.profile, &[stream.watching.session], most, &[], || {
                playback.device_titles(viewer.profile, &[choice.link.device]).is_empty()
            }) {
                return Err(conflict());
            }
            g.add_live(playback, target, choice, stream, at);
            g.hold(position, g.paused(), at);
        }
        Control::Leave { target, if_confirmed } => {
            if let Some(staying) = if_confirmed
                && !g.leave_if_confirmed(playback, &state.targets, viewer, true, target, staying)
            {
                return Err(conflict());
            }
            if !g.withdraw(playback, target, at) {
                return Err(ApiError::not_found());
            }
        }
        Control::Stop => g.abort(playback, at),
        _ => return Err(invalid()),
    }
    tick(&mut groups, playback, id, at);
    Ok(())
}

// A cancelled HTTP request must never strand a changing session with
// retired streams, or revive it after Stop.
struct Changing<'a> {
    state: &'a AppState,
    id: Uuid,
    generation: Uuid,
}
impl Drop for Changing<'_> {
    fn drop(&mut self) {
        let mut groups = self.state.synchronized.lock();
        if let Some(g) = groups.get_mut(&self.id)
            && g.live.as_ref().is_some_and(|b| b.generation == self.generation && b.tuning_epoch.is_some())
            && let Some(playback) = self.state.playback.get()
        {
            g.finish_players(playback, now(self.state), true);
            groups.remove(&self.id);
        }
    }
}

async fn change(
    state: &AppState,
    viewer: Viewer,
    id: Uuid,
    targets: Vec<Uuid>,
    action: Control,
) -> Result<(), ApiError> {
    let gate = state.synchronized.gate(id);
    let _turn = gate.lock().await;
    let (channel, epoch) = {
        let groups = state.synchronized.lock();
        let g = groups
            .get(&id)
            .filter(|g| g.players.iter().map(|p| p.target).eq(targets.iter().copied()))
            .ok_or_else(conflict)?;
        (g.work, g.epoch)
    };
    let rights = allowed(state, viewer, channel).await?;
    let next = if let Control::Channel { channel } = action {
        channel
    } else {
        let seeing = ::live::Seeing { profile: viewer.profile, groups: rights.live.groups };
        state
            .live
            .get()
            .ok_or_else(unavailable)?
            .step_from(&seeing, channel, matches!(action, Control::Next))
            .await
            .map_err(failed)?
            .ok_or_else(ApiError::not_found)?
    };
    if channel == next {
        return Ok(());
    }
    let mut selection = receivers::choices(state, viewer, &targets).await?;
    check(state, viewer, &selection)?;
    let effective = allowed(state, viewer, next).await?;
    if selection.len() > effective.playing.streams_at_once() {
        return Err(ApiError::new(ErrorCode::LimitReached, "play.limit.streams"));
    }
    let tuning = state.tuning.get().ok_or_else(unavailable)?;
    let zap = tuning.asks();
    let playback = playback(state)?;
    // Release only this group's viewers. A recording or another viewer
    // retains its connection, even on a one-connection provider.
    let (changing, mut held_epoch) = {
        let mut groups = state.synchronized.lock();
        let g = groups.get_mut(&id).filter(|g| g.epoch == epoch).ok_or_else(conflict)?;
        let at = now(state);
        g.hold(g.position(at), true, at);
        g.tick(playback, at);
        if !g.players.iter().map(|p| p.target).eq(targets.iter().copied()) {
            return Err(conflict());
        }
        let b = g.live.as_mut().ok_or_else(conflict)?;
        b.tuning_epoch = Some(g.epoch);
        let guard = Changing { state, id, generation: b.generation };
        for p in &g.players {
            if let Some(s) = &p.channel {
                let _ = tuning.leave(viewer.profile, s.watching.session, true);
            }
        }
        // The old window may have moved and held the clock again during tick.
        (guard, g.epoch)
    };
    loop {
        let prepared = prepare(state, viewer, next, &selection, None, zap).await;
        let mut groups = state.synchronized.lock();
        let g = groups
            .get_mut(&id)
            .filter(|g| {
                g.live.as_ref().is_some_and(|b| b.generation == changing.generation && b.tuning_epoch == Some(g.epoch))
            })
            .ok_or_else(conflict)?;
        if g.epoch != held_epoch {
            // A shared TV stopped during the tune. Release the prepared
            // viewers and check the smaller selection from scratch so no
            // replacement or stream allowance survives for that TV.
            selection.retain(|(target, _)| g.players.iter().any(|p| p.target == *target));
            held_epoch = g.epoch;
            continue;
        }
        // We already released the group's old viewers. A play found on
        // a retry belongs to a different request, even on the same device.
        let prepared = prepared?;
        if !prepared.replaced.is_empty() {
            return Err(conflict());
        }
        let at = now(state);
        install(state, g, selection, prepared, at)?;
        g.tick(playback, at);
        return Ok(());
    }
}
