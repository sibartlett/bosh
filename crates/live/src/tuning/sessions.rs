//! A viewer's session: started, kept while its player reports, counted
//! against its profile's streams, shown in Activity, and ended.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use context::Context;
use playback::{LiveChange, PlayState, StopNote};
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

use super::hls::{HlsError, rung};
use super::starting::Joining;
use super::tuner::Tuner;
use super::{
    ChannelRow, Delivery, EndReason, Ending, Gone, Inner, LiveSession, Now, Played, Report, Session, SessionState,
    State, TuneError, Tuning, Unplayed, Watch, Watching, gone_by_id, gone_by_key, same_key,
};

/// Ended sessions remembered, so their player learns why.
const ENDED_KEPT: usize = 512;
const ENDED_FOR: Duration = Duration::from_secs(600);
/// Sessions ended uncounted kept for [`Tuning::count_plays`] at most.
const TO_COUNT_AT_MOST: usize = 4096;

impl State {
    /// Whether a change of channel asked after `zap` played on `profile`'s
    /// `device`: it stays, whichever played first, even once it ended.
    fn later_zap(&self, profile: Uuid, device: Uuid, zap: u64) -> bool {
        self.sessions.values().any(|s| s.viewer.profile == profile && s.device == device && s.zap > zap)
            || self.played_zaps.get(&(profile, device)).is_some_and(|(played, _)| *played > zap)
    }

    /// Whether a change of channel asked after `zap` on `profile`'s `device`
    /// played, or is starting.
    pub(super) fn overtaken(&self, profile: Uuid, device: Uuid, zap: u64) -> bool {
        self.later_zap(profile, device, zap)
            || self
                .joining
                .values()
                .filter_map(|j| j.viewer.as_ref())
                .any(|j| j.viewer.profile == profile && j.device == device && j.zap > zap)
    }
}

impl Tuning {
    /// The next place among changes of channel, for [`Watch::asked`]: of two
    /// on a device, the later one asked for stays.
    pub fn asks(&self) -> u64 {
        self.0.zaps.fetch_add(1, Ordering::SeqCst)
    }

    /// Watches a channel: joins its tuner, or starts one.
    pub async fn watch(&self, watch: Watch) -> Result<Watching, TuneError> {
        self.open(watch, false).await
    }

    /// Check every receiver and its actual rendition before replacing
    /// ordinary playback. The coordinator owns cancellation of this viewer.
    pub async fn prepare_group(&self, watch: Watch) -> Result<Watching, TuneError> {
        self.open(watch, true).await
    }

    async fn open(&self, watch: Watch, group: bool) -> Result<Watching, TuneError> {
        let inner = &self.0;
        let channel = inner.live.channel_row(watch.channel).await?.ok_or(TuneError::NotFound)?;
        // Within the profile's streams, before anything ends for it.
        if let Some(most) = watch.streams {
            inner.check_streams(&inner.state(), &watch, most, group)?;
        }
        // One thing at a time on a device: the channel it watched ends,
        // once this one plays, so a zap that fails leaves it playing.
        // Meanwhile it gives way as a session this replaces does: its
        // connection counts as free when only it holds it. So does a
        // channel still starting there. Zaps are numbered as they're asked,
        // so of two at once on a device the later one asked stays,
        // whichever plays first.
        let zap = watch.asked.unwrap_or_else(|| self.asks());
        let (tuner, joining) = inner.tuner_for(&watch, zap, &channel, group).await?;
        // Where its connection went to another channel meanwhile, that's why,
        // whatever it stopped at.
        self.start_session(watch, channel, zap, tuner, &joining, group)
            .await
            .map_err(|err| joining.taken_in(&inner.state()).map_or(err, TuneError::Ended))
    }

    /// `watch`'s session on `tuner`, once that plays.
    async fn start_session(
        &self,
        watch: Watch,
        channel: ChannelRow,
        zap: u64,
        tuner: Arc<Tuner>,
        joining: &Joining,
        group: bool,
    ) -> Result<Watching, TuneError> {
        let inner = &self.0;
        // A tuner just started: its first bytes, to know what it sends.
        if !tuner.buffer.has_data() {
            let mut stop = tuner.stop.subscribe();
            tokio::select! {
                _ = tuner.buffer.wait_for_codecs() => {}
                _ = stop.wait_for(|stopped| *stopped) => {}
                () = tokio::time::sleep(inner.timings.first_bytes) => {}
            }
        }
        // Not there as far as its provider said by now: that's why nothing
        // came, though it may still be asked.
        let not_there = {
            let mut state = tuner.state();
            // The buffer wakes us just before the pull adds this write to bytes_in.
            let not_there = state.not_there && !tuner.buffer.has_data();
            state.waited_out |= not_there;
            state.offline || not_there
        };
        if not_there || !tuner.is_live() {
            return Err(TuneError::Offline);
        }
        let transcoder = inner.transcoder();
        // What the channel carries is known from its PMT; not known yet,
        // HLS where there's a transcoder, which plays anything.
        let codecs = tuner.buffer.codecs();
        let unplayed = Unplayed::of(&watch.plays, codecs.clone());
        let plays_raw = watch.plays.ts
            && match codecs {
                Some(_) => unplayed == Unplayed::default(),
                None => transcoder.is_none(),
            };
        let delivery = if plays_raw {
            Delivery::Ts
        } else if transcoder.is_some() {
            Delivery::Hls
        } else {
            inner.linger_if_unwatched(&tuner);
            return Err(TuneError::NoTranscoder(unplayed));
        };
        // The channel plays: a film on the device ends now, before the
        // channel's HLS needs the transcoder its conversion holds (a box
        // with one hardware session). Not where it would be refused anyway
        // (its connection taken, a later zap on the device, the streams
        // limit), which leaves the film playing; a channel whose HLS can't be made then has ended it.
        if !group
            && delivery == Delivery::Hls
            && let Some(plays) = inner.plays.get()
        {
            let refused = {
                let state = inner.state();
                if let Some(reason) = joining.taken_in(&state) {
                    Some(TuneError::Ended(reason))
                } else if state.later_zap(watch.viewer.profile, watch.device, zap) {
                    Some(TuneError::Ended(EndReason::Replaced))
                } else {
                    watch.streams.and_then(|most| inner.check_streams(&state, &watch, most, group).err())
                }
            };
            if let Some(err) = refused {
                inner.linger_if_unwatched(&tuner);
                return Err(err);
            }
            plays.end_device(watch.viewer.profile, watch.device).await;
        }
        // The live channel its HLS reads: the channel's own, or a smaller
        // one where its screen or network fits less than the picture.
        // Sizes are taken a rung down the ladder, so screens of nearly the
        // same size share one.
        let fits = watch.plays.fits_lines().map(rung);
        let mut hls = None;
        if delivery == Delivery::Hls
            && let Some(transcoder) = &transcoder
        {
            // Given back however this ends before the session holds it, a
            // dropped request among them.
            let reading = inner.choose_hls(&tuner, fits).await;
            let (reading, read) = inner.read_chosen(&tuner, transcoder, reading).await;
            match read {
                Ok(made) => {
                    let since = made.map_or_else(
                        || inner.now(),
                        |(made, fresh)| {
                            if fresh {
                                inner.made_again(&tuner, reading.hls, made.since);
                            }
                            made.since
                        },
                    );
                    hls = Some((reading, since));
                }
                Err(err) => {
                    tracing::warn!(channel = %channel.id, "the transcoder can't make the channel's HLS: {err}");
                    drop(reading);
                    inner.linger_if_unwatched(&tuner);
                    return Err(match err {
                        HlsError::Stopped => TuneError::Offline,
                        HlsError::Transcoder(why) => TuneError::NotConverted(why),
                    });
                }
            }
        }
        let id = inner.context.new_id();
        let key = stream_key(&inner.context);
        let now = inner.now();
        let session = Session {
            bound: None,
            id,
            key: key.clone(),
            viewer: watch.viewer.clone(),
            device: watch.device,
            client: watch.client.clone().bounded(),
            address: watch.address,
            small: watch.small,
            tuner: tuner.clone(),
            delivery,
            started_ms: inner.context.now_ms(),
            since: now,
            counted: false,
            last_played: now,
            last_seen: now,
            last_read: now,
            readers: 0,
            ends: watch::channel(()).0,
            position: Arc::new(AtomicU64::new(0)),
            state: PlayState::Buffering,
            reported_behind: 0,
            fits,
            hls: hls.as_ref().map(|(reading, _)| reading.hls),
            asked_smaller: false,
            replaces: watch.replaces,
            zap,
            // Its live channel holds what came since it was made.
            held_from: hls.as_ref().map(|(_, since)| *since),
            own_smaller: false,
        };
        let (profile, device) = (watch.viewer.profile, watch.device);
        let on_it = |s: &Session| s.viewer.profile == profile && s.device == device && s.id != id;
        {
            // Checked again in one look with holding it: two starting at
            // once may both have passed. A film starting meanwhile is
            // counted in the same hold of the count playback shares.
            let count = inner.plays.get().and_then(|plays| plays.counting());
            let _counting = count.as_ref().map(playback::StreamsCount::hold);
            let mut state = inner.state();
            let refused = if let Some(reason) = joining.taken_in(&state) {
                Some(TuneError::Ended(reason))
            } else if state.later_zap(profile, device, zap) {
                // A later zap on the device played first: it stays.
                Some(TuneError::Ended(EndReason::Replaced))
            } else {
                watch.streams.and_then(|most| inner.check_streams(&state, &watch, most, group).err())
            };
            if let Some(err) = refused {
                drop(state);
                drop(hls);
                inner.linger_if_unwatched(&tuner);
                return Err(err);
            }
            state.sessions.insert(id, session);
            if let Some((reading, _)) = hls {
                reading.keep();
            }
            state.played_zaps.insert((profile, device), (zap, now));
        }
        // But what the caller ends itself, once this has played there.
        let kept = |s: &Session| watch.uncounted.contains(&s.id);
        if !group {
            inner.end_where(|s| on_it(s) && s.zap < zap && !kept(s), &EndReason::Replaced);
            // Group viewers have no cancellation point after allocation.
            if let Err(err) = inner.live.watched(watch.viewer.profile, channel.id).await {
                tracing::warn!("what was watched can't be kept: {err}");
            }
        }
        let _ = inner.changes.send(LiveChange::Started { session: id, profile: watch.viewer.profile });
        let h264_aac = tuner.buffer.codecs().is_some_and(|c| {
            c.video.is_none_or(|v| v == "h264")
                && c.audio.is_none_or(|a| a == "aac")
                && (c.video, c.audio) != (None, None)
        });
        Ok(Watching { session: id, key, delivery, hls: transcoder.is_some(), channel, h264_aac })
    }

    /// Whether the session with `key` is live, without seeing it.
    pub fn check(&self, key: &str) -> Result<(), Gone> {
        self.tuner_of(key).map(drop)
    }

    fn tuner_of(&self, key: &str) -> Result<Arc<Tuner>, Gone> {
        let state = self.0.state();
        match state.sessions.values().find(|s| same_key(&s.key, key)) {
            Some(session) => Ok(session.tuner.clone()),
            None => Err(gone_by_key(&state, key)),
        }
    }

    /// The session with `key` was read from: it's seen.
    pub fn seen(&self, key: &str) {
        let now = self.0.now();
        if let Some(session) = self.0.state().sessions.values_mut().find(|s| same_key(&s.key, key)) {
            session.last_seen = now;
            session.last_read = now;
        }
    }

    /// Keeps `profile`'s session `id` as a report would: a cast's follower,
    /// while its device plays, with the device's state when it says one.
    /// Whether it's there.
    pub fn keep(&self, profile: Uuid, id: Uuid, playing: Option<PlayState>) -> Result<(), Gone> {
        let now = self.0.now();
        let mut state = self.0.state();
        match state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
            Some(session) => {
                session.last_seen = now;
                if playing == Some(PlayState::Playing) {
                    session.last_played = now;
                }
                if let Some(playing) = playing
                    && session.state != playing
                {
                    session.state = playing;
                    let _ = self.0.changes.send(LiveChange::Changed { session: id, profile });
                }
                Ok(())
            }
            None => Err(gone_by_id(&state, profile, id)),
        }
    }

    /// `profile`'s session `old` gives way to one that plays in its place
    /// ([`Watch::replaces`]).
    pub fn replaced(&self, profile: Uuid, old: Uuid) {
        let theirs = self.0.state().sessions.get(&old).is_some_and(|s| s.viewer.profile == profile);
        if theirs {
            self.0.end(old, EndReason::Replaced);
        }
    }

    /// How long since `profile`'s session `id`'s stream was read: a raw
    /// stream being read is read now.
    pub fn read_ago(&self, profile: Uuid, id: Uuid) -> Result<Duration, Gone> {
        let now = self.0.now();
        let state = self.0.state();
        match state.sessions.get(&id).filter(|s| s.viewer.profile == profile) {
            Some(session) if session.readers > 0 => Ok(Duration::ZERO),
            Some(session) => Ok(now.saturating_sub(session.last_read)),
            None => Err(gone_by_id(&state, profile, id)),
        }
    }

    /// `profile`'s sessions now.
    pub fn sessions_of(&self, profile: Uuid) -> Vec<Uuid> {
        self.0.state().sessions.values().filter(|s| s.viewer.profile == profile).map(|s| s.id).collect()
    }

    /// `profile`'s sessions as its streams count them, but the one on
    /// `device`, which a film starting there ends, and one another of its
    /// sessions takes the place of while that starts: what playback counts
    /// with its plays, and a cast with its own.
    pub fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        self.0.streams_of(&self.0.state(), profile, device, None)
    }

    /// Whether one more session of `profile`'s on `device` fits its `most`
    /// streams, its plays counted: for a caller that ends what plays on
    /// the device before watching, so it ends nothing over the limit.
    /// Watching checks again.
    pub fn fits(&self, profile: Uuid, device: Uuid, most: usize) -> Result<(), TuneError> {
        self.0.fits(&self.0.state(), (profile, device), None, &[], most)
    }

    /// Where `profile`'s session `id` is watched from now, as its player's
    /// report arrived, for Activity.
    pub fn seen_from(&self, profile: Uuid, id: Uuid, address: IpAddr, path_home: Option<bool>) {
        if let Some(session) = self.0.state().sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
            session.address = Some(address);
            session.client.path_home = path_home;
        }
    }

    /// A player's report: the session is seen.
    pub fn report(&self, profile: Uuid, id: Uuid, report: Report) -> Result<SessionState, Gone> {
        {
            let mut state = self.0.state();
            let now = self.0.now();
            let Some(session) = state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) else {
                return Err(gone_by_id(&state, profile, id));
            };
            session.last_seen = now;
            let changed = session.state != report.state || report.small.is_some_and(|small| small != session.small);
            if report.state == PlayState::Playing {
                session.last_played = now;
            }
            session.state = report.state;
            if let Some(small) = report.small {
                session.small = small;
            }
            if let Some(behind) = report.behind_ms {
                session.reported_behind = behind;
            }
            if changed {
                let _ = self.0.changes.send(LiveChange::Changed { session: id, profile });
            }
        }
        self.state_of(profile, id)
    }

    /// A session's state, without seeing it.
    pub fn state_of(&self, profile: Uuid, id: Uuid) -> Result<SessionState, Gone> {
        let state = self.0.state();
        let Some(session) = state.sessions.get(&id).filter(|s| s.viewer.profile == profile) else {
            return Err(gone_by_id(&state, profile, id));
        };
        Ok(self.0.session_state(session))
    }

    /// The program now on a session's channel.
    pub async fn now_on(&self, channel: Uuid) -> Option<Now> {
        self.0.live.now_on(channel, self.0.context.now_ms()).await.ok().flatten()
    }

    /// Stops a session; `on_purpose`, its tuner stops at once when no one
    /// else watches, freeing its connection.
    pub fn leave(&self, profile: Uuid, id: Uuid, on_purpose: bool) -> Result<(), Gone> {
        let inner = &self.0;
        let tuner = {
            let state = inner.state();
            let Some(session) = state.sessions.get(&id).filter(|s| s.viewer.profile == profile) else {
                return Err(gone_by_id(&state, profile, id));
            };
            session.tuner.clone()
        };
        inner.end(id, EndReason::Left);
        if on_purpose && inner.unwatched(&tuner) {
            tuner.halt();
        }
        Ok(())
    }

    /// Stops `profile`'s sessions on `device` on purpose, as its player
    /// would: a switch of profile on the device, once it's made. How many.
    pub fn leave_device(&self, profile: Uuid, device: Uuid) -> usize {
        self.leave_where(|s| s.viewer.profile == profile && s.device == device)
    }

    /// Ends what `profile` watches on `device`: a film started there.
    pub fn end_device(&self, profile: Uuid, device: Uuid) -> bool {
        self.0.end_where(|s| s.viewer.profile == profile && s.device == device, &EndReason::Replaced) > 0
    }

    /// Ends `profile`'s sessions of channels it may no longer watch.
    pub fn end_not_allowed(&self, profile: Uuid, allowed: impl Fn(&ChannelRow) -> bool) -> usize {
        self.0.end_where(|s| s.viewer.profile == profile && !allowed(&s.tuner.channel), &EndReason::NotAllowed)
    }

    /// Stops a session for an administrator, with a message.
    pub fn stop(&self, id: Uuid, note: StopNote) -> bool {
        let profile = {
            let state = self.0.state();
            match state.sessions.get(&id) {
                Some(session) => session.viewer.profile,
                None => return false,
            }
        };
        let _ = self.0.changes.send(LiveChange::Stopped { session: id, profile, note: note.clone() });
        self.0.end(id, EndReason::Stopped(note))
    }

    /// The live sessions now, newest first, for Activity.
    pub async fn activity(&self) -> Vec<LiveSession> {
        let now = self.0.now();
        let now_ms = self.0.context.now_ms();
        let mut sessions: Vec<LiveSession> = {
            let state = self.0.state();
            state
                .sessions
                .values()
                .map(|s| LiveSession {
                    id: s.id,
                    profile: s.viewer.profile,
                    channel: s.tuner.channel.clone(),
                    now: None,
                    client: s.client.clone(),
                    state: s.state,
                    started_ms: s.started_ms,
                    address: s.address,
                    delivery: s.delivery,
                    small: s.small,
                    behind_ms: self.0.behind(s),
                    at_ms: now_ms.saturating_sub(i64::try_from(self.0.behind(s)).unwrap_or(0)),
                    kbps: u32::try_from(s.tuner.kbps(now)).ok().filter(|k| *k > 0),
                })
                .collect()
        };
        // The program where each plays, which a session far behind live
        // may still be in.
        for session in &mut sessions {
            session.now = self.0.live.now_on(session.channel.id, session.at_ms).await.ok().flatten();
        }
        sessions.sort_by(|a, b| b.started_ms.cmp(&a.started_ms).then_with(|| b.id.cmp(&a.id)));
        sessions
    }

    /// The profile of each session [`Tuning::activity`] lists, for counting
    /// them without reading what's on.
    pub fn activity_profiles(&self) -> Vec<Uuid> {
        self.0.state().sessions.values().map(|s| s.viewer.profile).collect()
    }

    /// Sessions starting, changing, ending and stopped, for Activity.
    pub fn changes(&self) -> broadcast::Receiver<LiveChange> {
        self.0.changes.subscribe()
    }

    /// Sessions ended, for their viewers' events.
    pub fn endings(&self) -> broadcast::Receiver<Ending> {
        self.0.endings.subscribe()
    }

    /// The sessions now.
    pub fn sessions(&self) -> usize {
        self.0.state().sessions.len()
    }

    /// Why session `id` ended, while that's remembered (ten minutes, the
    /// last 512): for a listener that missed its [`Ending`].
    pub fn ended_why(&self, id: Uuid) -> Option<EndReason> {
        self.0.state().ended.iter().rev().find(|e| e.0 == id).map(|e| e.3.clone())
    }

    /// The ids of the sessions now.
    pub fn session_ids(&self) -> std::collections::HashSet<Uuid> {
        self.0.state().sessions.keys().copied().collect()
    }
}

/// Live sessions count with plays against a profile's streams.
impl playback::OtherStreams for Tuning {
    fn streams_of(&self, profile: Uuid, device: Uuid) -> Vec<Uuid> {
        Tuning::streams_of(self, profile, device)
    }

    fn counting(&self) -> Option<playback::StreamsCount> {
        self.0.plays.get().and_then(|plays| plays.counting())
    }
}

/// 256 random bits, as hex.
fn stream_key(context: &Context) -> String {
    let mut bytes = [0u8; 32];
    context.random().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Inner {
    fn behind(&self, session: &Session) -> u64 {
        if session.readers > 0 {
            session.tuner.buffer.behind_ms(session.position.load(Ordering::Relaxed))
        } else {
            session.reported_behind
        }
    }

    fn session_state(&self, session: &Session) -> SessionState {
        let tuner = session.tuner.state();
        let mut bounds = session.tuner.buffer.bounds();
        if let Some(from) = session.held_from {
            let since = u64::try_from(self.now().saturating_sub(from).as_millis()).unwrap_or(u64::MAX);
            bounds.held_ms = bounds.held_ms.min(since);
        }
        SessionState {
            session: session.id,
            channel: session.tuner.channel.clone(),
            delivery: session.delivery,
            state: session.state,
            behind_ms: self.behind(session),
            bounds,
            now: None,
            failing_over: tuner.failing_over,
            connected: tuner.connected,
        }
    }

    fn linger_if_unwatched(&self, tuner: &Tuner) {
        if self.unwatched(tuner) {
            tuner.state().last_activity = self.now();
        }
    }

    /// Ends a session, remembering why. Whether there was one.
    pub(super) fn end(&self, id: Uuid, reason: EndReason) -> bool {
        let now = self.now();
        let session = {
            let mut state = self.state();
            let Some(session) = state.sessions.remove(&id) else { return false };
            // The last of the sessions reading a smaller picture: its
            // channel goes, while the channel's own stays for the others.
            if let Some(hls) = session.hls {
                self.let_go(&session.tuner, hls);
            }
            if session.due(now) && state.to_count.len() < TO_COUNT_AT_MOST {
                state.to_count.push(Played::of(&session.tuner));
            }
            state.ended.push_back((id, session.key.clone(), session.viewer.profile, reason.clone(), now));
            while state.ended.len() > ENDED_KEPT
                || state.ended.front().is_some_and(|e| now.saturating_sub(e.4) > ENDED_FOR)
            {
                state.ended.pop_front();
            }
            session
        };
        session.tuner.state().last_activity = now;
        let profile = session.viewer.profile;
        let _ = self.changes.send(LiveChange::Ended { session: id, profile });
        let _ = self.endings.send(Ending { session: id, profile, reason });
        true
    }

    pub(super) fn end_where(&self, matches: impl Fn(&Session) -> bool, reason: &EndReason) -> usize {
        let ids: Vec<Uuid> = self.state().sessions.values().filter(|s| matches(s)).map(|s| s.id).collect();
        ids.into_iter().filter(|id| self.end(*id, reason.clone())).count()
    }

    /// `profile`'s live sessions as its streams count them: but the one on
    /// `device`, which what starts there ends, the one `replaces`, and one
    /// another session of the profile's takes the place of, while that
    /// starts (a cast changing channel: one stream).
    fn streams_of(&self, state: &State, profile: Uuid, device: Uuid, replaces: Option<Uuid>) -> Vec<Uuid> {
        let mine = || state.sessions.values().filter(|s| s.viewer.profile == profile);
        let giving_way: Vec<Uuid> = mine().filter_map(|s| s.replaces).collect();
        mine()
            .filter(|s| s.device != device && Some(s.id) != replaces && !giving_way.contains(&s.id))
            .map(|s| s.id)
            .collect()
    }

    /// A group replaces only captured plays. Count every other viewer,
    /// including reservations and plays on a matching device id.
    pub(super) fn group_streams(&self, state: &State, profile: Uuid, replaced: &[Uuid]) -> Vec<Uuid> {
        let mut holding: Vec<_> = state
            .sessions
            .values()
            .filter(|s| s.viewer.profile == profile && !replaced.contains(&s.id))
            .map(|s| s.id)
            .collect();
        if let Some(plays) = self.plays.get() {
            holding.extend(plays.streams_except(profile, None, replaced));
        }
        holding
    }

    /// Whether one more session of `watch`'s fits its profile's `most`
    /// streams, its plays read now.
    fn check_streams(&self, state: &State, watch: &Watch, most: usize, group: bool) -> Result<(), TuneError> {
        if group {
            let holding = self.group_streams(state, watch.viewer.profile, &watch.uncounted);
            return if holding.len() < most { Ok(()) } else { Err(TuneError::StreamsLimit(holding)) };
        }
        self.fits(state, (watch.viewer.profile, watch.device), watch.replaces, &watch.uncounted, most)
    }

    /// Whether one more session of `profile`'s on `device`, taking the
    /// place of `replaces`, fits its `most` streams, its plays read now,
    /// but those `uncounted`.
    fn fits(
        &self,
        state: &State,
        (profile, device): (Uuid, Uuid),
        replaces: Option<Uuid>,
        uncounted: &[Uuid],
        most: usize,
    ) -> Result<(), TuneError> {
        let mut holding = self.streams_of(state, profile, device, replaces);
        holding.retain(|id| !uncounted.contains(id));
        if let Some(plays) = self.plays.get() {
            holding.extend(plays.streams_except(profile, Some(device), uncounted));
        }
        if holding.len() >= most {
            return Err(TuneError::StreamsLimit(holding));
        }
        Ok(())
    }
}
