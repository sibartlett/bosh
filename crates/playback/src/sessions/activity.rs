//! What Activity (web.md#activity) and the numbers show of the live
//! sessions, and who hears of their changes.

use uuid::Uuid;

use super::{PlayRequest, PlayState, Playback, Played, Session, SessionPart, Shown, State, Who};
use crate::live::{Live, LiveChange};
use crate::parts;
use crate::quality::QualityId;

impl State {
    /// The sessions Activity shows: not one kept playing while the one
    /// replacing it gets ready, nor one being registered, not yet shown.
    fn live(&self) -> impl Iterator<Item = &Session> {
        self.sessions
            .values()
            .filter(|s| s.ended.is_none() && s.kept.is_none_or(|(by, _)| self.slots.contains_key(&by)) && s.shown.ready)
    }
}

impl Session {
    /// The part at `position` in the copy. Where one after a part of
    /// unknown length starts isn't known, so none of those is taken to be
    /// there.
    fn part_at(&self, position: i64) -> Option<&SessionPart> {
        let known = parts::known(self.parts.iter().map(|p| p.length));
        let starts: Vec<i64> = self.parts.iter().take(known).map(|p| p.start).collect();
        self.parts.get(parts::at(&starts, position).0)
    }
}

impl Playback {
    /// The profiles with a session playing now (not ended): who's
    /// watching, as the account list counts it.
    pub fn playing_profiles(&self) -> Vec<Uuid> {
        let state = self.state();
        let mut profiles: Vec<Uuid> =
            state.sessions.values().filter(|s| s.ended.is_none()).map(|s| s.profile).collect();
        profiles.sort_unstable();
        profiles.dedup();
        profiles
    }

    /// The live sessions now, as Activity shows them, the newest first. One
    /// kept playing while the session replacing it gets ready isn't among
    /// them: that one is.
    pub fn live(&self) -> Vec<Live> {
        let now = self.now();
        let state = self.state();
        let mut live: Vec<Live> = state
            .live()
            .map(|s| {
                let since = context::ms(now.saturating_sub(s.last_report));
                let moved = if s.state == PlayState::Playing { s.position.saturating_add(since) } else { s.position };
                let position_ms = match s.duration {
                    Some(duration) => moved.clamp(0, duration),
                    None => moved.max(0),
                };
                let sending = matches!(s.state, PlayState::Playing | PlayState::Buffering);
                let part = s.part_at(position_ms);
                let output = part.and_then(|p| p.output.as_ref()).or(s.shown.output.as_ref());
                let source = part.and_then(|p| p.source.as_ref());
                let converted = output.and_then(|o| o.video.as_ref()).filter(|v| !v.copied).and_then(|v| v.kbps);
                let original = source.filter(|_| s.parts.len() > 1).and_then(|s| s.kbps).or(s.shown.original_kbps);
                let kbps = s.shown.playing.map(QualityId::kbps).or(converted).or(original);
                Live {
                    id: s.id,
                    profile: s.profile,
                    work: s.work,
                    copy: s.copy,
                    client: s.shown.client.clone(),
                    position_ms,
                    duration_ms: s.duration,
                    state: s.state,
                    started_ms: s.shown.started_ms,
                    address: s.shown.address,
                    method: s.method,
                    reasons: s.shown.reasons.clone(),
                    output: output.cloned(),
                    chosen: s.chosen,
                    playing: s.shown.playing,
                    kbps: if sending { kbps } else { kbps.map(|_| 0) },
                    source: source.cloned(),
                }
            })
            .collect();
        live.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then_with(|| b.id.cmp(&a.id)));
        live
    }

    /// The profile of each session [`Playback::live`] lists, for counting
    /// them without reading what each plays.
    pub fn live_profiles(&self) -> Vec<Uuid> {
        self.state().live().map(|s| s.profile).collect()
    }

    /// Sessions starting, changing, ending and stopped, from now on.
    pub fn changes(&self) -> tokio::sync::broadcast::Receiver<LiveChange> {
        self.inner.changes.subscribe()
    }

    /// Notes what Activity shows of a session just started, and says it
    /// started.
    pub(super) fn shown(&self, who: Who, request: &PlayRequest, played: &Played, original_kbps: Option<u32>) {
        let started_ms = self.inner.context.now_ms();
        let shown = Shown {
            ready: true,
            client: request.client.clone().bounded(),
            started_ms,
            address: request.address,
            reasons: played.reasons.clone(),
            output: played.output.clone(),
            playing: played.quality.playing,
            original_kbps,
        };
        if let Some(session) = self.state().sessions.get_mut(&played.session) {
            session.shown = shown;
        }
        let _ = self.inner.changes.send(LiveChange::Started { session: played.session, profile: who.profile });
    }

    /// The live sessions now, for the profile's limits and administrators.
    pub fn sessions(&self) -> usize {
        self.state().sessions.values().filter(|s| s.ended.is_none()).count()
    }

    /// How many people are watching now: the profiles with a live session,
    /// each once, for a restore's warning. A count, never who.
    pub fn watching(&self) -> usize {
        let state = self.state();
        let live = state.sessions.values().filter(|s| s.ended.is_none());
        live.map(|s| s.profile).collect::<std::collections::HashSet<_>>().len()
    }
}
