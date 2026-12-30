use super::*;

/// `POST /Sessions/{id}/Playing/{command}`, a `PlaystateCommand`:
/// `Pause`, `Unpause`, `PlayPause`, `Stop`, `Seek` (with
/// `SeekPositionTicks`), `NextTrack`, `PreviousTrack`, `Rewind` and
/// `FastForward`.
pub(super) async fn playstate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, command)): Path<(String, String)>,
    q: Q,
) -> JfResult<StatusCode> {
    let id = session_id(&id)?;
    let who = Who { account: caller.token.account, profile: caller.token.profile };
    let seek = q.number("SeekPositionTicks");
    let Some(listed) = jellyfin.targets().find(&who, id) else {
        return groups::control(&jellyfin, &caller, id, &command, seek).await;
    };
    let command = playstate_command(&listed.state, &command, seek)?;
    send(&jellyfin, &caller, id, command).await
}

/// How far `Rewind` and `FastForward` move.
const SKIP_MS: i64 = 10_000;

/// A `PlaystateCommand` as a target's command; those that move from where
/// it is now (`PlayPause`, `Rewind`, `FastForward`) as it says it is.
pub(super) fn playstate_command(state: &TargetState, command: &str, seek_ticks: Option<i64>) -> JfResult<Command> {
    Ok(match command {
        "pause" => Command::Pause,
        "unpause" => Command::Resume,
        "playpause" => {
            if state.playing == Playing::Paused {
                Command::Resume
            } else {
                Command::Pause
            }
        }
        "stop" => Command::Stop,
        "seek" => {
            Command::Seek { position_ms: seek_ticks.ok_or(JfError::BadRequest("jellyfin.noPosition"))? / TICKS_PER_MS }
        }
        "nexttrack" => Command::Next,
        "previoustrack" => Command::Previous,
        "rewind" | "fastforward" => {
            let at = state.position_ms.ok_or(JfError::BadRequest("jellyfin.noPosition"))?;
            let by = if command == "rewind" { -SKIP_MS } else { SKIP_MS };
            Command::Seek { position_ms: at.saturating_add(by).max(0) }
        }
        _ => return Err(JfError::BadRequest("jellyfin.notSupported")),
    })
}
