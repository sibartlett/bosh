//! Saved groups as persistent players. Only the selection that started
//! a session can address it. Never infer a group from overlapping devices.

use std::sync::Weak;

use futures_util::future::BoxFuture;
use playback::groups::{self, Current, Player, Players, Refusal};

use super::*;
use crate::groups::Devices;

struct Coordinator {
    api: Weak<crate::Inner>,
    warn_after: Mutex<i64>,
}

impl crate::Api {
    pub fn group_players(&self) -> Arc<dyn Players<Command>> {
        // The API also holds the compatibility router.
        Arc::new(Coordinator { api: Arc::downgrade(&self.state.0), warn_after: Mutex::new(0) })
    }
}

impl Coordinator {
    fn state(&self) -> Result<AppState, Refusal> {
        self.api.upgrade().map(AppState).ok_or(Refusal::Unavailable)
    }
}

fn refused(error: ApiError) -> Refusal {
    match error.code {
        ErrorCode::NotFound => Refusal::NotFound,
        ErrorCode::Forbidden | ErrorCode::OtherProfile => Refusal::Forbidden,
        ErrorCode::Internal => Refusal::Internal,
        _ => Refusal::Unavailable,
    }
}

impl Players<Command> for Coordinator {
    fn list(&self, account: Uuid, profile: Uuid) -> BoxFuture<'_, Result<Vec<Player>, Refusal>> {
        Box::pin(async move {
            let state = self.state()?;
            let saved = groups::list(&state.db, account).await.map_err(|err| {
                // Every open sessions feed can retry once a second. Bound
                // warnings across all of them, without caching any access.
                let at = now(&state);
                let mut after = self.warn_after.lock().unwrap_or_else(PoisonError::into_inner);
                if at >= *after {
                    let cause = match err {
                        groups::Error::Members(_) => "invalid members",
                        groups::Error::Database(_) => "database error",
                        _ => "group error",
                    };
                    tracing::warn!(cause, "saved groups couldn't be read for remote players");
                    *after = at.saturating_add(60_000);
                }
                Refusal::Internal
            })?;
            players(&state, Viewer { account, profile, admin: false }, saved).await.map_err(refused)
        })
    }

    fn play(
        &self,
        account: Uuid,
        profile: Uuid,
        group: groups::Group,
        work: Uuid,
        start_ms: Option<i64>,
    ) -> BoxFuture<'_, Result<(), Refusal>> {
        Box::pin(async move {
            let viewer = Viewer { account, profile, admin: false };
            let body = StartSynchronizedSession {
                work: Some(work),
                channel: None,
                start_ms,
                from: None,
                members: group.members.iter().map(|member| member.id).collect(),
                group: Some(group.id),
                version: Some(group.version),
            };
            begin(self.state()?, viewer, body, true).await.map(|_| ()).map_err(refused)
        })
    }

    fn control(
        &self,
        account: Uuid,
        profile: Uuid,
        current: Current,
        command: Command,
    ) -> BoxFuture<'_, Result<(), Refusal>> {
        Box::pin(async move {
            let viewer = Viewer { account, profile, admin: false };
            let action = transport(&command).ok_or(Refusal::Unavailable)?;
            act(&self.state()?, viewer, current.session, action, Origin::Remote(current.epoch)).await.map_err(refused)
        })
    }
}

async fn players(state: &AppState, viewer: Viewer, saved: Vec<groups::Group>) -> Result<Vec<Player>, ApiError> {
    if saved.is_empty() {
        return Ok(vec![]);
    }
    let devices = Devices::read(state, viewer, None).await?;
    let playback = playback(state)?;
    let mut running: HashMap<Uuid, (bool, Current)> = HashMap::new();
    {
        let mut groups = state.synchronized.lock();
        let at = now(state);
        groups.retain(|_, g| g.account != viewer.account || g.tick(playback, at));
        for g in groups.values().filter(|g| g.account == viewer.account) {
            let Some(id) = g.saved.as_ref().map(|saved| saved.id) else { continue };
            if g.players.iter().all(|p| p.replacing.is_some()) {
                continue;
            }
            // During a handoff the latest selection takes precedence.
            // Session ids increase in creation order.
            if running.get(&id).is_some_and(|(_, current)| current.session > g.id) {
                continue;
            }
            let current = Current {
                session: g.id,
                epoch: g.epoch,
                work: g.work,
                title: String::new(),
                position_ms: g.position(at),
                duration_ms: g.duration,
                paused: g.paused(),
            };
            // A TV still following this plan during a handoff needs
            // the same household access as before the replacement.
            let allowed = g.live.is_none()
                && g.owner.profile == viewer.profile
                && g.players.iter().filter(|p| p.follows_plan()).all(|p| p.guest() || devices.allows(p.target));
            running.insert(id, (allowed, current));
        }
    }
    let works: Vec<_> =
        saved.iter().filter_map(|g| running.get(&g.id)).filter(|(allowed, _)| *allowed).map(|(_, c)| c.work).collect();
    let titles = if works.is_empty() {
        vec![]
    } else {
        state.catalog.queue_titles(&access(state, viewer.profile).await?, &works).await.map_err(failed)?
    };
    Ok(saved
        .into_iter()
        .map(|group| {
            let mut can_play = devices.ready(&group);
            let current = running.remove(&group.id).and_then(|(allowed, mut current)| {
                // As for individual players, another profile can't use the
                // session. Don't return its title, place or queue.
                if allowed && let Some(title) = titles.iter().find(|t| t.id == current.work) {
                    current.title.clone_from(&title.title);
                    Some(current)
                } else {
                    can_play = false;
                    None
                }
            });
            Player { group, can_play, current }
        })
        .collect())
}
