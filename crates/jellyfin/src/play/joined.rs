//! Keep a SyncPlay stream out of the app's ordinary play, retry and
//! sessionless History paths, including after the socket has disappeared.

use super::*;
use crate::syncplay::Player;
use targets::joining::{Current, Feedback, Membership};

pub(super) struct Load {
    player: Arc<Player>,
    pub(super) member: Membership,
    plan: Current,
}

impl Load {
    pub(super) async fn get(
        j: &Jellyfin,
        token: &accounts::TokenViewer,
        work: Uuid,
        device: Option<&str>,
        entry: Option<&str>,
    ) -> JfResult<Option<Self>> {
        let Some(player) = j.inner.syncplay.bound(token.id) else { return Ok(None) };
        let (member, plan) = player.current(j).await?;
        if plan.suspended
            || plan.plan.work != Some(work)
            || device.is_some_and(|id| id != token.device_id)
            || entry.is_some_and(|id| parse(id) != Some(plan.entry))
            || !player.published(member, plan.entry)
        {
            return Err(JfError::Conflict);
        }
        Ok(Some(Self { player, member, plan }))
    }

    pub(super) async fn play(&self, j: &Jellyfin, who: Who, mut request: PlayRequest) -> Result<Played, PlayError> {
        let ticket = self.plan.plan.ticket.ok_or(PlayError::NotFound)?;
        request.replaces = self.plan.media;
        match j.inner.playback.play_synchronized(who, request, ticket).await {
            Ok(played) => {
                self.player.wake();
                Ok(played)
            }
            Err(e) => {
                if self.plan.media.is_none() && j.inner.playback.reserved_session(ticket) == Some(None) {
                    self.player.release(j, self.member);
                }
                Err(e)
            }
        }
    }

    pub(super) async fn refresh(&mut self, j: &Jellyfin) -> JfResult<()> {
        let (member, current) = self.player.current(j).await?;
        if member != self.member || self.plan.plan.ticket != current.plan.ticket || current.suspended {
            return Err(JfError::Conflict);
        }
        self.plan = current;
        Ok(())
    }

    pub(super) fn source(&self, j: &Jellyfin, played: &Played) -> Result<String, PlayError> {
        self.player.loaded_source(j, self.member, &self.plan, played).ok_or(PlayError::NotFound)
    }

    // Canceling a conversion vacates the slot. Only its last source
    // can select a copy for a replacement, never for a range or report.
    pub(super) fn retry(&self, j: &Jellyfin, play: &Play) -> bool {
        self.plan.media.is_none()
            && play.joined == Some(self.member)
            && !play.direct
            && self
                .plan
                .plan
                .ticket
                .is_some_and(|ticket| j.inner.playback.player_duration(ticket, play.session).is_some())
    }

    pub(super) fn matches(&self, play: &Play) -> bool {
        play.joined == Some(self.member) && self.plan.media == Some(play.session)
    }
}

// A late report or range request can outlive the bounded Plays cache.
// Reserve a prefix so even an evicted id never falls back to another play.
const PREFIX: [u8; 2] = [0xb0, 0x57];
pub(super) fn id(j: &Jellyfin, joined: bool) -> String {
    let mut bytes = [0u8; 16];
    j.inner.context.random().fill(&mut bytes);
    if joined {
        bytes[..PREFIX.len()].copy_from_slice(&PREFIX);
    } else if bytes.starts_with(&PREFIX) {
        bytes[0] &= 0x0f;
    }
    hex(Uuid::from_bytes(bytes))
}
pub(super) fn special(id: &str) -> bool {
    parse(id).is_some_and(|id| id.as_bytes().starts_with(&PREFIX))
}

// Web builds the direct URL itself and takes PlaySessionId from its
// query. With no such parameter it reports only the returned source.
// Joined PlaybackInfo names the stream in both fields. A catalog source
// can share the prefix and still identifies only a copy.
pub(super) async fn play_id<'a>(
    j: &Jellyfin,
    token: &accounts::TokenViewer,
    work: Option<Uuid>,
    play: Option<&'a str>,
    source: Option<&'a str>,
) -> JfResult<Option<&'a str>> {
    let Some(source) = source.filter(|id| special(id)) else { return Ok(play) };
    let (known, work) = {
        let plays = j.plays();
        if plays.source(source).is_some() {
            return Ok(play);
        }
        let work = work.or_else(|| plays.named(play?, token.id, None).map(|p| p.work));
        (plays.named(source, token.id, work).is_some(), work)
    };
    // Channel ids aren't cached. A catalog id may also have fallen out
    // of the cache since the app fetched the item. Check it as usual.
    if !known && let Some(work) = work {
        let id = parse(source).ok_or(JfError::NotFound)?;
        if id == work
            || same(&j.inner.keys.live_source(token.id, work), &hex(id))
            || catalog_copy(j, token, work, source).await?.is_some()
        {
            return Ok(play);
        }
    }
    if play.is_some_and(|id| !id.is_empty() && parse(id) != parse(source)) {
        return Err(JfError::NotFound);
    }
    Ok(Some(source))
}

pub(super) async fn check(j: &Jellyfin, token: Uuid, joined: Option<Membership>, session: Uuid) -> JfResult<()> {
    if let Some(m) = joined {
        let p = j.inner.syncplay.bound(token).ok_or(JfError::NotFound)?;
        let (member, plan) = p.current(j).await?;
        if m != member || plan.media != Some(session) || plan.suspended {
            return Err(JfError::NotFound);
        }
    }
    Ok(())
}

pub(super) async fn report(
    j: &Jellyfin,
    caller: &Caller,
    body: &Body,
    kind: Reported,
    work: Option<Uuid>,
    play: Option<&Play>,
    id: Option<&str>,
) -> bool {
    let Some(p) = j.inner.syncplay.bound(caller.token.id) else {
        return id.is_some_and(special);
    };
    let Some(play) = play.filter(|play| play.joined.is_some() && caller.same_device) else { return true };
    let Ok((member, current)) = p.current(j).await else { return true };
    if play.joined != Some(member)
        || (current.media != Some(play.session) && !(kind == Reported::Stopped && current.media.is_none()))
        || current.plan.work != Some(play.work)
        || (body.str("ItemId").is_some() && work != Some(play.work))
        || body.str("PlaylistItemId").is_some_and(|id| parse(id) != Some(current.entry))
    {
        return true;
    }
    let at = crate::syncplay::position(body).ok();
    let report = match kind {
        Reported::Started => Feedback::Loaded,
        Reported::Stopped => Feedback::Stopped { media: play.session, position: at },
        Reported::Progress if p.sent(member, &current) => {
            let Some(position) = at else { return true };
            let paused = body.get("IsPaused").and_then(serde_json::Value::as_bool) != Some(false);
            Feedback::Progress { position, paused }
        }
        _ => return true,
    };
    let _ = p.feedback(member, &current, report).await;
    true
}
