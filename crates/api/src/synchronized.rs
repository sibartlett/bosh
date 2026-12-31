//! Synchronized playback. Authorize before preparing a title, then check
//! the group revision again when committing it. No coordinator lock is held
//! over catalog reads, media startup, socket writes or converter shutdown.

pub(crate) mod browser;
mod clock;
mod joining;
pub(crate) mod live;
mod players;
mod receivers;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use playback::{Playback, Who};
use serde::{Deserialize, Serialize};
use targets::{Command, SyncLink, SyncMode, SyncReading, SyncStatus};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::groups::{failed, viewer};
use crate::{AppState, Viewer};
use clock::Group;

#[derive(Default)]
pub(crate) struct Sessions {
    groups: Mutex<HashMap<Uuid, Group>>,
    pub(crate) browsers: browser::Browsers,
    gates: Mutex<HashMap<Uuid, std::sync::Weak<tokio::sync::Mutex<()>>>>,
}

const MAX_PLAYERS: usize = 10;

impl Sessions {
    fn gate(&self, id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
        gates.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = gates.get(&id).and_then(std::sync::Weak::upgrade) {
            return gate;
        }
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        gates.insert(id, Arc::downgrade(&gate));
        gate
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Group>> {
        self.groups.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ServerTime {
    /// Monotonic milliseconds, shared by all plans and readings.
    at_ms: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartSynchronizedSession {
    work: Option<Uuid>,
    channel: Option<Uuid>,
    start_ms: Option<i64>,
    from: Option<crate::play::FromBody>,
    /// Exact confirmed selection, first player's queue first.
    members: Vec<Uuid>,
    /// For a saved selection send both group and version. A confirmed
    /// subset may include just one reachable player.
    group: Option<Uuid>,
    version: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct MemberInfo {
    target: Uuid,
    status: SyncStatus,
    /// The current stream has played or an idle join is ready for this paused
    /// plan. Buffering or a new revision clears paused readiness. A TV must
    /// also be showing this session.
    confirmed: bool,
}

#[derive(Clone, Serialize, ToSchema)]
pub(crate) struct SavedGroupSnapshot {
    id: Uuid,
    name: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SessionInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    live: Option<live::LiveInfo>,
    id: Uuid,
    work: Uuid,
    position_ms: i64,
    /// When the current plan starts. Position is sampled at response time.
    at_ms: i64,
    mode: SyncMode,
    members: Vec<MemberInfo>,
    /// The saved selection at start, even after a rename or deletion.
    saved_group: Option<SavedGroupSnapshot>,
    /// Only the first player's profile can read or edit the queue.
    queue_version: Option<u64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Control {
    Pause,
    Resume,
    Seek {
        position_ms: i64,
    },
    Join {
        target: Uuid,
    },
    Leave {
        target: Uuid,
        /// Refuse with 409 unless this other member is still visible and confirmed.
        if_confirmed: Option<Uuid>,
    },
    Next,
    Previous,
    Channel {
        channel: Uuid,
    },
    Live,
    Stop,
}

fn now(state: &AppState) -> i64 {
    context::ms(state.context.clock().elapsed())
}

fn conflict() -> ApiError {
    ApiError::new(ErrorCode::Conflict, "groups.sessionChanged")
}
fn play_error(error: playback::PlayError) -> ApiError {
    match error {
        playback::PlayError::NotFound => ApiError::not_found(),
        playback::PlayError::Unavailable(reason) => {
            ApiError::new(ErrorCode::Unavailable, crate::play::can_t_play_now(reason))
        }
        other => failed(other),
    }
}

fn invalid() -> ApiError {
    ApiError::invalid("members", "groups.invalidMembers")
}
fn malformed(_: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::BadRequest, "play.notARequest")
}

fn playback(state: &AppState) -> Result<&Playback, ApiError> {
    state.playback.get().ok_or_else(|| ApiError::new(ErrorCode::Unavailable, "play.notYet"))
}

async fn access(state: &AppState, profile: Uuid) -> Result<catalog::Access, ApiError> {
    Ok(state.seer.effective(profile, false).await.map_err(failed)?.access)
}

async fn selected(
    state: &AppState,
    viewer: Viewer,
    selection: &StartSynchronizedSession,
) -> Result<Vec<(Uuid, receivers::Choice)>, ApiError> {
    let min = if selection.group.is_some() { 1 } else { 2 };
    if !(min..=MAX_PLAYERS).contains(&selection.members.len())
        || selection.members.iter().collect::<HashSet<_>>().len() != selection.members.len()
    {
        return Err(invalid());
    }
    receivers::choices(state, viewer, &selection.members).await
}

fn tick(groups: &mut HashMap<Uuid, Group>, playback: &Playback, id: Uuid, at: i64) -> bool {
    if groups.get_mut(&id).is_some_and(|g| g.tick(playback, at)) {
        return true;
    }
    groups.remove(&id);
    false
}

/// Wake only while this session exists. Elapsed time, including deadlines,
/// comes from the injected clock. The timer owns neither the API nor a player.
fn run(state: &AppState, id: Uuid) {
    let weak = Arc::downgrade(&state.0);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let Some(inner) = weak.upgrade() else { break };
            let state = AppState(inner);
            let Some(playback) = state.playback.get() else { break };
            let finish = {
                let mut groups = state.synchronized.lock();
                let at = now(&state);
                if !tick(&mut groups, playback, id, at) {
                    break;
                }
                groups
                    .get(&id)
                    .filter(|g| g.finished(at))
                    .map(|g| (Viewer { account: g.account, profile: g.owner.profile, admin: false }, g.epoch))
            };
            if let Some((viewer, epoch)) = finish {
                ended(&state, playback, viewer, id, epoch).await;
            }
        }
    });
}

#[utoipa::path(get, path = "/time", operation_id = "server_time", tag = "remote",
    responses((status = 200, body = ServerTime), (status = 401, body = ApiError)),
    extensions(("x-access" = json!("session"))))]
pub(crate) async fn time(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<ServerTime>, ApiError> {
    viewer(&state, &headers).await?;
    Ok(Json(ServerTime { at_ms: now(&state) }))
}

/// Running sessions the caller can join.
#[utoipa::path(get, path = "/playback/synchronized-sessions",
    operation_id = "list_synchronized_sessions", tag = "remote",
    responses((status = 200, body = [SessionInfo]), (status = 401, body = ApiError), (status = 503, body = ApiError)),
    extensions(("x-access" = json!("session"))))]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<SessionInfo>>, ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let playback = playback(&state)?;
    let access = access(&state, viewer.profile).await?;
    let home = state.casting.get().is_some() && state.accounts.is_home(viewer.account).await.map_err(failed)?;
    let mut visible: Vec<_> = {
        let mut groups = state.synchronized.lock();
        let at = now(&state);
        groups.retain(|_, g| g.account != viewer.account || g.tick(playback, at));
        groups
            .values()
            .filter(|g| g.account == viewer.account && (g.live.is_none() || g.owner.profile == viewer.profile))
            .map(|g| g.info(playback, &state.targets, viewer, at, home))
            .collect()
    };
    let works: Vec<_> = visible.iter().filter(|s| s.live.is_none()).map(|s| s.work).collect();
    let seen = state.catalog.sees_all(&access, &works).await.map_err(failed)?;
    let watching: HashSet<_> =
        visible.iter().filter(|s| s.live.is_some() && !s.members.is_empty()).map(|s| s.work).collect();
    let mut channels = HashSet::new();
    if !watching.is_empty()
        && let Some(live) = state.live.get()
        && let Ok(effective) = state.seer.effective(viewer.profile, false).await
        && effective.live.watch
    {
        let seeing = ::live::Seeing { profile: viewer.profile, groups: effective.live.groups };
        for channel in watching {
            if live.sees_channel(&seeing, channel).await.unwrap_or(false) {
                channels.insert(channel);
            }
        }
    }
    visible.retain(|s| {
        !s.members.is_empty() && if s.live.is_some() { channels.contains(&s.work) } else { seen.contains(&s.work) }
    });
    visible.sort_by_key(|g| g.id);
    Ok(Json(visible))
}

/// Confirm the exact selection before contacting any player.
#[utoipa::path(post, path = "/playback/synchronized-sessions",
    operation_id = "start_synchronized_session", tag = "remote",
    request_body = StartSynchronizedSession,
    responses((status = 201, body = SessionInfo), (status = 400, body = ApiError), (status = 401, body = ApiError),
        (status = 404, body = ApiError), (status = 409, body = ApiError), (status = 422, body = ApiError), (status = 429, body = ApiError), (status = 503, body = ApiError)),
    extensions(("x-access" = json!("session"))))]
pub(crate) async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<StartSynchronizedSession>, JsonRejection>,
) -> Result<(StatusCode, Json<SessionInfo>), ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let Json(body) = body.map_err(malformed)?;
    Ok((StatusCode::CREATED, Json(begin(state, viewer, body, false).await?)))
}

async fn begin(
    state: AppState,
    viewer: Viewer,
    body: StartSynchronizedSession,
    require_all: bool,
) -> Result<SessionInfo, ApiError> {
    let playback = playback(&state)?;
    let selection = selected(&state, viewer, &body).await?;
    if selection.iter().map(|(_, player)| player.link.device).collect::<HashSet<_>>().len() != selection.len() {
        return Err(invalid());
    }
    let first = selection.first().ok_or_else(invalid)?;
    let owner = Who { profile: viewer.profile, device: first.1.link.device };
    let id = state.context.new_id();
    let saved = match (body.group, body.version) {
        (None, None) => None,
        (Some(group), Some(version)) => {
            let mut conn = state.db.read().acquire().await.map_err(failed)?;
            let saved = playback::groups::existing(&mut conn, viewer.account, group, version)
                .await
                .map_err(crate::groups::group_error)?;
            if require_all && body.members.len() != saved.members.len() {
                return Err(invalid());
            }
            if !selection
                .iter()
                .all(|(id, p)| saved.members.iter().any(|m| m.apple_tv == p.tv.is_some() && m.id == *id))
            {
                return Err(invalid());
            }
            Some(SavedGroupSnapshot { id: saved.id, name: saved.name })
        }
        _ => return Err(invalid()),
    };
    if let Some(channel) = body.channel {
        if require_all || body.work.is_some() || body.from.is_some() || body.start_ms.is_some() {
            return Err(invalid());
        }
        return live::begin(&state, viewer, id, channel, selection, saved, owner).await;
    }
    let work = body.work.ok_or_else(invalid)?;
    let play = playback
        .group_play(id, owner, work, access(&state, viewer.profile).await?, body.start_ms, body.from.map(Into::into))
        .await
        .map_err(play_error)?;
    let mut groups = state.synchronized.lock();
    let at = now(&state);
    for (target, player) in &selection {
        player.check(&state, viewer, *target)?;
    }
    // Discard already committed handoffs before looking for pending
    // attempts. A new choice must keep the latest successful play.
    groups.retain(|_, g| g.account != viewer.account || g.tick(playback, at));
    // A handoff affects only the selected devices, never the other
    // players in a previous session. A different profile must leave first.
    if groups.values().any(|g| {
        g.account == viewer.account
            && g.players
                .iter()
                .any(|p| selection.iter().any(|(target, _)| *target == p.target && p.who.profile != viewer.profile))
    }) {
        return Err(conflict());
    }
    let mut group = Group::new(id, viewer.account, owner, work, play.duration, play.position, at);
    group.offer = playback.player_id();
    group.saved = saved;
    if require_all {
        group.required = body.members;
    }
    let position = play.position;
    group.reference = Some((play.copy, play.resume));
    for (target, link) in selection {
        group.add(playback, viewer.profile, target, link, at);
    }
    playback.prepare_group_queue(play);
    groups.retain(|_, g| {
        if g.account != viewer.account {
            return true;
        }
        g.stage(playback, &mut group, at);
        g.tick(playback, at)
    });
    group.hold(position, false, at);
    group.tick(playback, at);
    let info = group.info(playback, &state.targets, viewer, at, true);
    groups.insert(id, group);
    run(&state, id);
    Ok(info)
}

/// Control a session or change its membership. This never edits a saved group.
#[utoipa::path(post, path = "/playback/synchronized-sessions/{id}",
    operation_id = "control_synchronized_session", tag = "remote",
    params(("id" = Uuid, Path, description = "Running session")), request_body = Control,
    responses((status = 204), (status = 400, body = ApiError), (status = 401, body = ApiError),
        (status = 404, body = ApiError), (status = 409, body = ApiError), (status = 422, body = ApiError), (status = 429, body = ApiError), (status = 503, body = ApiError)),
    extensions(("x-access" = json!("session"))))]
pub(crate) async fn control(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<Control>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let viewer = viewer(&state, &headers).await?;
    let Path(id) = path.map_err(|_| ApiError::not_found())?;
    act(&state, viewer, id, body.map_err(malformed)?.0, Origin::Control).await?;
    Ok(StatusCode::NO_CONTENT)
}

enum Origin {
    Control,
    Remote(u64),
    Ended(u64),
    Member(u64, targets::joining::Connection, targets::joining::Membership),
}

async fn act(state: &AppState, viewer: Viewer, id: Uuid, action: Control, origin: Origin) -> Result<(), ApiError> {
    let playback = playback(state)?;
    let (epoch, work, owner, profiles, has_tv, guests, channel) = {
        let mut groups = state.synchronized.lock();
        if !tick(&mut groups, playback, id, now(state)) {
            return Err(ApiError::not_found());
        }
        let g = groups.get(&id).filter(|g| g.account == viewer.account).ok_or_else(ApiError::not_found)?;
        (
            g.epoch,
            g.work,
            g.owner,
            g.players.iter().map(|p| p.who.profile).collect::<HashSet<_>>(),
            g.has_tv(),
            g.players.iter().filter_map(|p| Some((p.target, p.connection()?.clone()))).collect::<Vec<_>>(),
            g.live.is_some(),
        )
    };
    let automatic = matches!(origin, Origin::Ended(_));
    if matches!(origin, Origin::Remote(e) | Origin::Ended(e) | Origin::Member(e, ..) if e != epoch) {
        return Err(conflict());
    }
    if channel {
        if owner.profile != viewer.profile || matches!(origin, Origin::Member(..) | Origin::Ended(_)) {
            return Err(ApiError::not_found());
        }
        return live::act(state, viewer, id, epoch, action).await;
    }
    if !matches!(action, Control::Stop | Control::Pause | Control::Resume)
        && !state.catalog.sees(&access(state, viewer.profile).await?, work).await.map_err(failed)?
    {
        return Err(ApiError::not_found());
    }
    let mut unavailable = HashSet::new();
    let mut next = None;
    if matches!(action, Control::Next) {
        let version = playback.group_queue_version(id).ok_or_else(conflict)?;
        let following = playback.whats_next(id).await;
        if let Some(n) = following.filter(|n| !automatic || n.autoplay) {
            let owner_access = access(state, owner.profile).await?;
            for profile in profiles {
                let rights =
                    if profile == owner.profile { owner_access.clone() } else { access(state, profile).await? };
                if !state.catalog.sees(&rights, n.entry.work).await.map_err(failed)? {
                    unavailable.insert(profile);
                }
            }
            let play =
                playback.group_play(id, owner, n.entry.work, owner_access, None, None).await.map_err(play_error)?;
            next = Some((play, n.entry.work, n.entry.id, version));
        } else if !automatic {
            return Err(conflict());
        }
    }
    let joining = if let Control::Join { target } = action {
        receivers::choices(state, viewer, &[target]).await?.pop()
    } else {
        None
    };
    // Losing household access leaves the existing cast alone. A
    // browser may still leave, but cannot control a hidden receiver.
    let lost_home = has_tv && !automatic && !state.accounts.is_home(viewer.account).await.map_err(failed)?;
    let mut refused = HashSet::new();
    if let Some((_, work, _, _)) = &next {
        for (target, c) in &guests {
            match joining::check_next(state, c, id, *work).await {
                Ok(()) => {}
                Err(targets::joining::Error::NotFound) => {
                    refused.insert(*target);
                }
                Err(_) => return Err(conflict()),
            }
        }
    }
    let mut groups = state.synchronized.lock();
    let at = now(state);
    if !tick(&mut groups, playback, id, at) {
        return Err(ApiError::not_found());
    }
    if let Some((target, player)) = &joining {
        player.check(state, viewer, *target)?;
        if groups.values().any(|g| {
            g.account == viewer.account
                && g.players.iter().any(|p| {
                    p.target == *target || (p.who.profile == viewer.profile && p.who.device == player.link.device)
                })
        }) {
            return Err(conflict());
        }
    }
    let g = groups.get_mut(&id).filter(|g| g.epoch == epoch).ok_or_else(conflict)?;
    if let Origin::Member(_, caller, member) = &origin
        && !g.players.iter().any(|p| {
            p.member(caller) == Some(*member) && !refused.contains(&p.target) && !p.pending() && p.replacing.is_none()
        })
    {
        return Err(conflict());
    }
    if lost_home && !matches!(action, Control::Leave { .. }) {
        return Err(ApiError::not_found());
    }
    let position = g.position(at);
    match action {
        Control::Pause if !g.paused() => g.hold(position, true, at),
        Control::Resume if g.paused() => g.hold(position, false, at),
        Control::Pause | Control::Resume => {}
        Control::Live | Control::Channel { .. } => return Err(invalid()),
        Control::Previous => g.seek(playback, 0, at),
        Control::Seek { position_ms } => g.seek(playback, position_ms.max(0), at),
        Control::Join { target } => {
            if g.players.len() >= MAX_PLAYERS {
                return Err(invalid());
            }
            g.add(playback, viewer.profile, target, joining.ok_or_else(conflict)?.1, at);
            g.membership(playback);
            g.hold(position, g.paused(), at);
        }
        Control::Leave { target, if_confirmed } => {
            if let Some(retained) = if_confirmed {
                if !g.leave_if_confirmed(playback, &state.targets, viewer, !lost_home, target, retained) {
                    return Err(conflict());
                }
            } else {
                if lost_home && !g.browser(target) {
                    return Err(ApiError::not_found());
                }
                if let Some(p) = g.players.iter().find(|p| p.target == target) {
                    p.leave(playback);
                }
            }
            if !g.remove(playback, target, at, false) {
                return Err(ApiError::not_found());
            }
        }
        Control::Stop | Control::Next => {
            if let Some((play, work, entry, version)) = next {
                let (duration, start, reference) = (play.duration, play.position, (play.copy, play.resume));
                if !playback.advance_group_queue(play, entry, version, automatic) {
                    return Err(conflict());
                }
                let out: Vec<_> = g
                    .players
                    .iter()
                    .filter(|p| unavailable.contains(&p.who.profile) || refused.contains(&p.target))
                    .map(|p| p.target)
                    .collect();
                for target in out {
                    g.remove(playback, target, at, true);
                }
                g.reference = Some(reference);
                g.change_title(playback, work, duration, start, at);
            } else {
                for p in g.players.drain(..) {
                    p.leave(playback);
                    p.stop(playback, at, false);
                }
            }
        }
    }
    if !automatic {
        playback.queue_touched_session(id);
    }
    tick(&mut groups, playback, id, at);
    Ok(())
}

pub(crate) async fn reading(state: &AppState, viewer: Viewer, link: &SyncLink, mut reading: SyncReading) -> bool {
    let Some(playback) = state.playback.get() else { return false };
    let id = reading.session;
    let epoch = {
        let mut groups = state.synchronized.lock();
        let at = now(state);
        let Some(g) = groups.get_mut(&id).filter(|g| g.account == viewer.account) else { return false };
        // Asymmetric round trips can put the estimated clock slightly
        // ahead. Never project a reading into the future.
        if reading.at_ms > at.saturating_add(100) {
            return false;
        }
        reading.at_ms = reading.at_ms.min(at);
        let outcome = g.read(playback, &state.targets, viewer, link, &reading, at);
        let epoch = g.epoch;
        tick(&mut groups, playback, id, at);
        match outcome {
            clock::Reading::Refused => return false,
            clock::Reading::Taken => return true,
            clock::Reading::Ended => epoch,
        }
    };
    ended(state, playback, viewer, id, epoch).await
}

async fn ended(state: &AppState, playback: &Playback, viewer: Viewer, id: Uuid, epoch: u64) -> bool {
    for attempt in 0..3 {
        match act(state, viewer, id, Control::Next, Origin::Ended(epoch)).await {
            Ok(()) => return true,
            Err(err) if attempt < 2 && matches!(err.code, ErrorCode::Conflict | ErrorCode::Internal) => {
                tokio::task::yield_now().await;
                continue;
            }
            Err(_) => {}
        }
        // A failed lookup, an unreachable next title or a concurrent
        // queue edit mustn't leave the clock playing past the end.
        let mut groups = state.synchronized.lock();
        let at = now(state);
        if let Some(g) = groups.get_mut(&id).filter(|g| g.epoch == epoch) {
            g.abort(playback, at);
            tick(&mut groups, playback, id, at);
        }
        break;
    }
    true
}

/// Transport commands from an existing remote operate on the whole group.
/// Volume and tracks remain local. An ordinary Play is a device handoff.
pub(crate) fn remote(
    state: AppState,
    from: targets::Who,
    target: Uuid,
    command: &Command,
) -> Option<impl Future<Output = Result<(), targets::TargetError>> + Send + 'static> {
    let viewer = Viewer { account: from.account, profile: from.profile, admin: false };
    let action = transport(command)?;
    let playback = state.playback.get()?;
    let (id, epoch) = {
        let mut groups = state.synchronized.lock();
        let at = now(&state);
        let id = groups.values().find(|g| g.account == from.account && g.has(from.profile, target))?.id;
        tick(&mut groups, playback, id, at);
        let g = groups.get(&id).filter(|g| g.has(from.profile, target))?;
        (id, g.epoch)
    };
    Some(async move {
        act(&state, viewer, id, action, Origin::Remote(epoch)).await.map_err(|e| match e.code {
            ErrorCode::NotFound => targets::TargetError::NotFound,
            ErrorCode::Conflict => targets::TargetError::Busy,
            _ => targets::TargetError::Refused,
        })
    })
}

fn transport(command: &Command) -> Option<Control> {
    Some(match command {
        Command::Pause => Control::Pause,
        Command::Resume => Control::Resume,
        Command::Seek { position_ms } => Control::Seek { position_ms: *position_ms },
        Command::Next => Control::Next,
        Command::Previous => Control::Previous,
        Command::Stop => Control::Stop,
        _ => return None,
    })
}
