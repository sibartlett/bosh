//! A saved selection has a permanent Jellyfin address, never a socket,
//! playback ticket or volume of its own. Resolve it afresh on each call.

use playback::groups::{Current, Player, Players, Refusal, Transport};

use super::*;

fn refused(reason: Refusal) -> JfError {
    match reason {
        Refusal::NotFound => JfError::NotFound,
        Refusal::Forbidden => JfError::Forbidden,
        Refusal::Unavailable => JfError::Unavailable("remote.refused".into()),
        Refusal::Internal => JfError::Internal,
    }
}

fn state(current: &Current) -> TargetState {
    TargetState {
        playing: if current.paused { Playing::Paused } else { Playing::Playing },
        work: Some(current.work),
        title: Some(current.title.clone()),
        position_ms: Some(current.position_ms),
        duration_ms: current.duration_ms,
        ..Default::default()
    }
}

pub(super) async fn append(
    jellyfin: &Jellyfin,
    who: Who,
    listing: Listing<'_>,
    language: &'static str,
    now: &str,
    names: &mut HashMap<Uuid, Option<String>>,
    sessions: &mut Vec<SessionInfo>,
) -> JfResult<()> {
    let Some(players) = jellyfin.inner.groups.get() else { return Ok(()) };
    for player in players.list(who.account, who.profile).await.map_err(refused)? {
        let id = jellyfin.inner.keys.group_player(who.account, player.group.id);
        let device_id = hex(id);
        let reachable = player.can_play || player.current.is_some();
        if (listing.controllable && !reachable)
            || listing.device_id.is_some_and(|d| !d.eq_ignore_ascii_case(&device_id))
        {
            continue;
        }
        let mut can = vec![];
        if player.can_play {
            can.push(Capability::Play);
        }
        if player.current.is_some() {
            can.extend([Capability::Pause, Capability::Seek, Capability::Next, Capability::Previous, Capability::Stop]);
        }
        let listed = targets::Listed {
            id,
            description: Description {
                name: player.group.name,
                kind: TargetKind::Player,
                can,
                profile: Some(who.profile),
                device: None,
                browser: None,
                system: None,
                app: None,
                on_tv: false,
            },
            named: true,
            state: player.current.as_ref().map(state).unwrap_or_default(),
            reachable,
            used: None,
        };
        let user_name = user_name_of(jellyfin, names, who.account, who.profile).await?;
        let playback = &jellyfin.inner.playback;
        let queue = player
            .current
            .filter(|c| playback.queue_owner(c.session) == Some(who.profile))
            .map(|c| playback.queue_items(c.session))
            .unwrap_or_default();
        let seen = Seen { device_id, user: Some(who.profile), user_name, language, now, queue };
        let mut session = session_info(jellyfin, listed, None, seen);
        session.play_state.subtitle_stream_index = None;
        sessions.push(session);
    }
    Ok(())
}

pub(super) async fn resolve<'a>(
    jellyfin: &'a Jellyfin,
    caller: &Caller,
    id: Uuid,
) -> JfResult<(&'a dyn Players, Player)> {
    let players = jellyfin.inner.groups.get().ok_or(JfError::NotFound)?;
    let token = &caller.token;
    let player = players
        .list(token.account, token.profile)
        .await
        .map_err(refused)?
        .into_iter()
        .find(|p| jellyfin.inner.keys.group_player(token.account, p.group.id) == id)
        .ok_or(JfError::NotFound)?;
    Ok((players.as_ref(), player))
}

pub(super) async fn play(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: Uuid,
    command: PlayCommand,
    works: &[Uuid],
    q: &Q,
) -> JfResult<StatusCode> {
    let (players, player) = resolve(jellyfin, caller, id).await?;
    let token = &caller.token;
    match command {
        PlayCommand::Now => {
            if !player.can_play {
                return Err(refused(Refusal::Unavailable));
            }
            // Copies and tracks are selected by each player. Lists go
            // through the live shared queue after the first Play.
            if works.len() != 1
                || ["MediaSourceId", "AudioStreamIndex", "SubtitleStreamIndex"].iter().any(|k| q.get(k).is_some())
            {
                return Err(JfError::BadRequest("jellyfin.notSupported"));
            }
            let work = works.first().copied().ok_or(JfError::BadRequest("jellyfin.noItem"))?;
            let start = q.number("StartPositionTicks").map(|t| (t / TICKS_PER_MS).max(0));
            players.play(token.account, token.profile, player.group, work, start).await.map_err(refused)?;
        }
        PlayCommand::Next | PlayCommand::Last => {
            let current = player.current.ok_or(JfError::NotFound)?;
            let playback = &jellyfin.inner.playback;
            if playback.queue_owner(current.session) != Some(token.profile) {
                return Err(JfError::Forbidden);
            }
            let changer = playback::Changer::Own { device: device_name(token) };
            let at = if command == PlayCommand::Next { playback::At::Next } else { playback::At::Last };
            playback.queue_add(current.session, &changer, works, at).await.map_err(queue_refused)?;
        }
        PlayCommand::Shuffle => return Err(JfError::BadRequest("jellyfin.notSupported")),
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn control(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: Uuid,
    command: &str,
    seek: Option<i64>,
) -> JfResult<StatusCode> {
    let (players, player) = resolve(jellyfin, caller, id).await?;
    let current = player.current.ok_or(JfError::NotFound)?;
    let command = match transport::playstate_command(&state(&current), command, seek)? {
        Command::Pause => Transport::Pause,
        Command::Resume => Transport::Resume,
        Command::Seek { position_ms } => Transport::Seek(position_ms),
        Command::Next => Transport::Next,
        Command::Previous => Transport::Seek(0),
        Command::Stop => Transport::Stop,
        _ => return Err(JfError::BadRequest("jellyfin.notSupported")),
    };
    players.control(caller.token.account, caller.token.profile, current, command).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}
