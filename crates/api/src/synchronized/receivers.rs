//! Match the confirmed selection without contacting a receiver. Each TV
//! has a private plan channel. Only the coordinator can publish a plan.

use super::*;
use cast::synchronized::Event;
use targets::TargetError;

pub(super) struct Choice {
    pub link: SyncLink,
    pub tv: Option<cast::synchronized::Correction>,
}

pub(super) fn unsupported(target: Uuid) -> ApiError {
    ApiError::new(ErrorCode::NotSupported, "groups.cannotJoin").with_details(serde_json::json!({"target":target}))
}

pub(super) async fn choices(state: &AppState, viewer: Viewer, ids: &[Uuid]) -> Result<Vec<(Uuid, Choice)>, ApiError> {
    let who = targets::Who { account: viewer.account, profile: viewer.profile };
    let mut tvs = None;
    let mut selected = Vec::new();
    for &target in ids {
        if let Some(link) = state.targets.synchronization(&who, target) {
            selected.push((target, Choice { link, tv: None }));
            continue;
        }
        let casting = state.casting.get().ok_or_else(|| unsupported(target))?;
        if tvs.is_none() {
            tvs = crate::groups::household_tvs(state, viewer.account).await?;
        }
        if tvs.as_ref().and_then(|t| t.get(&target)) != Some(&true) {
            return Err(unsupported(target));
        }
        let caster = cast::Caster { account: viewer.account, profile: viewer.profile };
        let (link, events, correction) =
            casting.synchronized_player(caster, target).ok_or_else(|| unsupported(target))?;
        receive(state, viewer, target, events);
        selected.push((target, Choice { link, tv: Some(correction) }));
    }
    Ok(selected)
}

impl Choice {
    pub fn check(&self, state: &AppState, viewer: Viewer, target: Uuid) -> Result<(), ApiError> {
        let who = targets::Who { account: viewer.account, profile: viewer.profile };
        let current = if self.tv.is_some() {
            state
                .targets
                .find(&who, target)
                .is_some_and(|t| t.reachable && t.description.kind == targets::TargetKind::Airplay)
        } else {
            let link = state.targets.synchronization(&who, target).ok_or_else(|| unsupported(target))?;
            if !link.plans.same_channel(&self.link.plans) {
                return Err(conflict());
            }
            true
        };
        if current { Ok(()) } else { Err(unsupported(target)) }
    }
}

async fn control_tv(
    state: &AppState,
    id: Uuid,
    target: Uuid,
    ticket: Uuid,
    from: targets::Who,
    command: Command,
) -> Result<(), TargetError> {
    if !state.accounts.is_home(from.account).await.unwrap_or(false) {
        return Err(TargetError::NotFound);
    }
    let epoch = {
        let mut groups = state.synchronized.lock();
        let g = groups.get_mut(&id).filter(|g| g.receiver(target, ticket).is_some()).ok_or(TargetError::Gone)?;
        if from.account != g.account
            || (g.live.is_some() && (from.profile != g.owner.profile || matches!(command, Command::Stop)))
        {
            // Sharing the TV never grants a remote control of the other rooms.
            if !matches!(command, Command::Stop) {
                return Err(TargetError::Refused);
            }
            let playback = state.playback.get().ok_or(TargetError::Gone)?;
            let at = now(state);
            let player = g.players.iter().find(|p| p.target == target).ok_or(TargetError::Gone)?;
            let replacing = player.replacing;
            player.leave(playback);
            g.remove(playback, target, at, false);
            if let Some(destination) = replacing
                && let Some(next) = groups.get_mut(&destination)
            {
                next.remove(playback, target, at, false);
                tick(&mut groups, playback, destination, at);
            }
            tick(&mut groups, playback, id, at);
            return Ok(());
        }
        g.epoch
    };
    let action = transport(&command).ok_or(TargetError::Refused)?;
    let viewer = Viewer { account: from.account, profile: from.profile, admin: false };
    act(state, viewer, id, action, Origin::Remote(epoch)).await.map_err(|_| TargetError::Refused)
}

pub(super) fn receive(state: &AppState, viewer: Viewer, target: Uuid, mut events: tokio::sync::mpsc::Receiver<Event>) {
    let weak = Arc::downgrade(&state.0);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            let Some(inner) = weak.upgrade() else { break };
            let state = AppState(inner);
            match event {
                Event::Reading(r) => {
                    let link =
                        state.synchronized.lock().get(&r.session).and_then(|g| g.receiver(target, r.ticket)).cloned();
                    if let Some(link) = link {
                        reading(&state, viewer, &link, r).await;
                    }
                }
                Event::Remote { session, ticket, from, command, reply } => {
                    let _ = reply.send(control_tv(&state, session, target, ticket, from, command).await);
                }
            }
        }
    });
}
