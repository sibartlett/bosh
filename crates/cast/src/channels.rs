//! Casting a Live TV channel (casting.md#live-tv). The device's viewer is
//! the caster's, by Live TV's rules (live.md#tuning): it joins the
//! channel's tuner or takes a free connection, and never takes one over
//! unless asked to with the connection named. The device plays the
//! transcoder's HLS of the tuner's buffer from its live edge, as H.264 and
//! AAC (copied where the feed is, converted where it isn't), so it never
//! sees a provider's address or credentials.
//!
//! Channel up and down are the server's: the channel after or before in
//! the caster's channel order, round at the ends, the old viewer ending as
//! the new one starts. A cast that stops other than by its caster (its
//! connection taken over, its channel off air, the device lost, an
//! administrator's Stop) tells its caster why ([`ChannelStopped`]).

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use live::Seeing;
use live::tuning::{Busy, ChannelRow, EndReason, Ending, Gone, Plays, TuneError, Tuning, Viewer, Watch};
use playback::{Client, ClientKind, PlayState, StopNote};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::casts::{Control, Live, Starting};
use crate::devices::{Found, Protocol};
use crate::player::{Event, Failure, Media, Player, State as Playing};
use crate::{CastError, Caster, Casting, menu};

/// How often the device is asked where it is, and its viewer kept.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// A device that fetches nothing of its channel for this long is lost
/// (casting.md#the-cast-session).
pub const FETCHES_WITHIN: Duration = Duration::from_secs(45);
/// Commands waiting for a cast's follower at most.
const COMMANDS_AT_MOST: usize = 16;
/// How often a cast whose media ended looks whether a newer one starting
/// on its device has played or failed.
const SETTLE_EVERY: Duration = Duration::from_millis(250);

/// The channel a cast plays, as the device menu and the API name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnChannel {
    pub id: Uuid,
    pub name: String,
    pub number: Option<String>,
}

impl OnChannel {
    pub fn of(row: &ChannelRow) -> Self {
        Self { id: row.id, name: row.name.clone(), number: row.number.clone() }
    }

    /// "7.1 Seven", or its name alone.
    pub fn label(&self) -> String {
        match &self.number {
            Some(number) => format!("{number} {}", self.name),
            None => self.name.clone(),
        }
    }
}

/// What a profile's limits allow of Live TV, as a cast of a channel
/// applies them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLimit {
    pub watch: bool,
    /// The groups it sees; `None` for every group.
    pub groups: Option<Vec<Uuid>>,
    /// Streams at once, its live sessions and play sessions together.
    pub streams: usize,
    /// Whether a channel may be converted.
    pub conversion: bool,
}

impl LiveLimit {
    /// No limits: an administrator's, or a server without any.
    pub fn none() -> Self {
        Self { watch: true, groups: None, streams: usize::MAX, conversion: true }
    }
}

impl From<limits::Effective> for LiveLimit {
    fn from(effective: limits::Effective) -> Self {
        Self {
            watch: effective.live.watch,
            groups: effective.live.groups,
            streams: effective.playing.streams_at_once(),
            conversion: effective.playing.conversion,
        }
    }
}

/// A profile's Live TV limits: the profiles' limits, but in tests.
pub trait LiveRules: Send + Sync + 'static {
    fn live_limit<'a>(&'a self, profile: Uuid, admin: bool) -> Pin<Box<dyn Future<Output = LiveLimit> + Send + 'a>>;
}

/// Who casts a channel: a profile of an account the caller let cast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelCaster {
    pub caster: Caster,
    pub admin: bool,
    /// The profile's name, for whoever its cast takes a connection from.
    pub name: String,
}

/// Casting a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelCast {
    /// The device's key ([`Found::key`]).
    pub device: String,
    pub channel: Uuid,
    /// A connection to take over, from [`ChannelError::NoConnectionFree`]:
    /// taking over and casting again in one step.
    pub take_over: Option<Uuid>,
    /// The caster's own live session this one takes the place of: the
    /// channel moving from a browser to the device, joining its tuner.
    pub replaces: Option<Uuid>,
}

/// A channel cast that plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelStarted {
    /// Its live session.
    pub session: Uuid,
    pub device: Found,
    pub channel: OnChannel,
}

/// Why a channel cast didn't start.
#[derive(Debug, thiserror::Error)]
pub enum ChannelError {
    #[error(transparent)]
    Cast(#[from] CastError),
    /// The profile doesn't watch Live TV.
    #[error("the profile doesn't watch Live TV")]
    NotAllowed,
    /// None of the channel's connections is free: what holds each, for
    /// the device's "No connection free".
    #[error("no connection is free for {}", .channel.name)]
    NoConnectionFree { channel: OnChannel, busy: Vec<Busy> },
    #[error(transparent)]
    Tune(TuneError),
}

/// Why a channel cast stopped, for its caster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// Someone took its connection over: their name, whether it was the
    /// caster themselves elsewhere, and what they watch.
    /// `on`, the device it was taken on, said only to whoever took it.
    /// `limited`, the provider whose connections were all in use and its
    /// limit; none for a channel moved at the profile's streams limit.
    TakenOver { by: String, you: bool, channel: String, on: Option<String>, limited: Option<(String, u32)> },
    /// The provider took its connection back (live.md#taken-back).
    TakenBack,
    /// Every feed of its channel failed.
    OffAir,
    /// The device stopped playing: turned off, another app took its screen,
    /// or nothing fetched for [`FETCHES_WITHIN`].
    Lost,
    /// An administrator stopped it in Activity.
    Stopped(StopNote),
    /// A recording took its connection.
    Recording { channel: String },
    /// The profile may no longer watch the channel.
    NotAllowed,
    /// It changed channel on the device, and the channel it changed to
    /// didn't start: the device is stopped rather than left on a stream
    /// that no longer plays.
    ChangeFailed { to: String },
}

impl StopReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TakenOver { .. } => "taken_over",
            Self::TakenBack => "taken_back",
            Self::OffAir => "off_air",
            Self::Lost => "lost",
            Self::Stopped(_) => "stopped",
            Self::Recording { .. } => "recording",
            Self::NotAllowed => "not_allowed",
            Self::ChangeFailed { .. } => "change_failed",
        }
    }

    /// Why its viewer ended, as the caster is told; `None` where the
    /// caster's own doing ended it, or another cast took the device.
    fn of(reason: &EndReason, caster: Uuid) -> Option<Self> {
        Some(match reason {
            EndReason::Left | EndReason::Replaced => return None,
            EndReason::Gone => Self::Lost,
            EndReason::TakenOver { by, by_profile, channel, device, provider, limit } => {
                let you = *by_profile == caster;
                let on = (you && !device.is_empty()).then(|| device.clone());
                let limited = Some((provider.clone(), *limit));
                Self::TakenOver { by: by.clone(), you, channel: channel.clone(), on, limited }
            }
            EndReason::Stopped(note) => Self::Stopped(note.clone()),
            EndReason::Offline => Self::OffAir,
            EndReason::Recording { channel } => Self::Recording { channel: channel.clone() },
            EndReason::NotAllowed => Self::NotAllowed,
        })
    }
}

/// A channel cast that stopped, for its caster's events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelStopped {
    pub profile: Uuid,
    /// Its live session.
    pub session: Uuid,
    /// The device's id ([`Found::key`]) and name.
    pub device: String,
    pub device_name: String,
    pub channel: OnChannel,
    pub reason: StopReason,
}

/// The limits applied when there are no profiles' limits to read.
pub(crate) struct NoLiveRules;

impl LiveRules for NoLiveRules {
    fn live_limit<'a>(&'a self, _: Uuid, _: bool) -> Pin<Box<dyn Future<Output = LiveLimit> + Send + 'a>> {
        Box::pin(std::future::ready(LiveLimit::none()))
    }
}

/// The profiles' limits, as a cast of a channel applies them; unreadable,
/// none of Live TV.
pub(crate) struct SeerRules(pub limits::Seer);

impl LiveRules for SeerRules {
    fn live_limit<'a>(&'a self, profile: Uuid, admin: bool) -> Pin<Box<dyn Future<Output = LiveLimit> + Send + 'a>> {
        Box::pin(async move {
            let effective = self.0.effective(profile, admin).await.unwrap_or_else(|err| {
                tracing::warn!("casting can't read a profile's limits: {err}");
                limits::Effective::closed()
            });
            LiveLimit::from(effective)
        })
    }
}

impl Casting {
    /// Lets channels be cast, through `tuning`: once the server has Live TV.
    pub fn serve_live(&self, tuning: Tuning) {
        let _ = self.inner.tuning.set(tuning);
    }

    /// Channel casts that stop, for their casters' events.
    pub fn channels_stopped(&self) -> broadcast::Receiver<ChannelStopped> {
        self.inner.stopped.subscribe()
    }

    fn tuning(&self) -> Result<Tuning, ChannelError> {
        self.inner.tuning.get().cloned().ok_or(ChannelError::Cast(CastError::NotFound))
    }

    /// Casts a channel as `who` (casting.md#live-tv): a viewer of theirs,
    /// by Live TV's rules and their limits, whose stream the device plays
    /// from its live edge. Returns once it plays; the server then follows
    /// it until it ends. Should it not start, what played on the device
    /// goes on.
    pub async fn cast_channel(&self, who: ChannelCaster, cast: ChannelCast) -> Result<ChannelStarted, ChannelError> {
        let asked = Asked::note(self, &cast.device, who.caster.profile);
        self.cast_asked(who, cast, asked).await
    }

    async fn cast_asked(
        &self,
        who: ChannelCaster,
        cast: ChannelCast,
        asked: Asked,
    ) -> Result<ChannelStarted, ChannelError> {
        let casting = self.clone();
        let given_up = asked.given_up.clone();
        tokio::spawn(async move { casting.cast_channel_here(who, cast, &asked).await })
            .await
            .unwrap_or(Err(CastError::Failed("casting.failed.stopped").into()))
            // Whatever else kept it from playing, its caster stopped it.
            .map_err(|err| if given_up.is_cancelled() { CastError::Stopped.into() } else { err })
    }

    /// Stop, from `profile`, where channels it cast to the device of `key`
    /// haven't started: they're given up, however far they got, and what
    /// the profile plays there meanwhile stops, as the channel one of them
    /// was changing from. Whether there were any, given up before even: Stop
    /// pressed again is no Stop of what another profile plays there. Another
    /// profile's casts, starting or playing, are left alone.
    pub(crate) fn stop_channels_asked(&self, key: &str, profile: Uuid) -> bool {
        // In one look: none of them starts to play meanwhile.
        let state = self.state();
        let theirs = || state.asked_for.values().filter(|a| a.key == key && a.profile == profile);
        if theirs().next().is_none() {
            return false;
        }
        // What plays first, so it's stopped before its change is over, not
        // told that its change failed.
        for live in state.sessions.values() {
            if live.device.key() == key && live.caster.profile == profile {
                live.stop.cancel();
            }
        }
        for asked in theirs() {
            asked.given_up.cancel();
        }
        true
    }

    /// Whether a newer cast than `cast_id` is starting on the device, but
    /// one stopped already.
    fn newer_starting(&self, key: &str, cast_id: u64) -> bool {
        self.state().pending.get(key).is_some_and(|(id, starting)| *id != cast_id && !starting.is_cancelled())
    }

    /// How a cast of `caster`'s that was stopped ends: the device is
    /// stopped, unless a newer cast is starting there, as that may share
    /// its app. That a film of the caster's own is loading there closes it
    /// all the same, and ends the film: nothing else gives that up.
    fn over_stopped(&self, key: &str, cast_id: u64, caster: Uuid) -> Over {
        let own_film = self.state().starting.get(key).is_some_and(|(_, s)| s.channel.is_none() && s.caster == caster);
        Over::Stopped(own_film || !self.newer_starting(key, cast_id))
    }

    /// The channel the cast of `session` is changing to on its device, and
    /// once it's over, whether it plays.
    fn changing_to(&self, session: Uuid) -> Option<(String, Option<bool>)> {
        self.state().changing.get(&session).map(|c| (c.to.clone(), c.played))
    }

    /// Whether a newer cast than `cast_id` plays on the device.
    fn newer_playing(&self, key: &str, cast_id: u64) -> bool {
        self.state().playing.get(key).is_some_and(|(id, _)| *id != cast_id)
    }

    /// The channel cast playing on the device of `key` for `profile`: its
    /// session and channel.
    pub(crate) fn channel_on(&self, key: &str, profile: Uuid) -> Option<(Uuid, OnChannel)> {
        let state = self.state();
        state.sessions.iter().find_map(|(session, live)| {
            let channel = live.channel.as_ref()?;
            (live.device.key() == key && live.caster.profile == profile).then(|| (*session, channel.clone()))
        })
    }

    /// Channel up (`forward`) or down on the device of `key`, as `who`:
    /// the next channel in their order, round at the ends, cast in place of
    /// the one playing. With no connection free for it, the device stays
    /// on what it plays. Only the caster's profile changes its channel.
    pub async fn step_channel(
        &self,
        who: ChannelCaster,
        key: &str,
        forward: bool,
        take_over: Option<Uuid>,
    ) -> Result<ChannelStarted, ChannelError> {
        let tuning = self.tuning()?;
        let (_, on) = self.channel_on(key, who.caster.profile).ok_or(CastError::NotFound)?;
        let asked = Asked::note(self, key, who.caster.profile);
        let limit = self.inner.live_rules.live_limit(who.caster.profile, who.admin).await;
        if !limit.watch {
            return Err(ChannelError::NotAllowed);
        }
        let seeing = Seeing { profile: who.caster.profile, groups: limit.groups };
        let next = tuning
            .live()
            .step_from(&seeing, on.id, forward)
            .await
            .map_err(|err| ChannelError::Tune(TuneError::Live(err)))?
            .ok_or(CastError::NotFound)?;
        let cast = ChannelCast { device: key.to_owned(), channel: next, take_over, replaces: None };
        self.cast_asked(who, cast, asked).await
    }

    async fn cast_channel_here(
        &self,
        who: ChannelCaster,
        cast: ChannelCast,
        asked: &Asked,
    ) -> Result<ChannelStarted, ChannelError> {
        let turned_off = self.state().turned_off;
        let tuning = self.tuning()?;
        if !self.inner.listening.reachable() {
            return Err(CastError::Unreachable.into());
        }
        let device = self.device(&cast.device).await?;
        self.count_cast(&cast.device)?;
        let caster = who.caster;
        // The profile's Live TV access and groups: a channel it doesn't see
        // is one that isn't there.
        let limit = self.inner.live_rules.live_limit(caster.profile, who.admin).await;
        if !limit.watch {
            return Err(ChannelError::NotAllowed);
        }
        let seeing = Seeing { profile: caster.profile, groups: limit.groups.clone() };
        let row = tuning.channel(cast.channel).await.map_err(ChannelError::Tune)?.ok_or(CastError::NotFound)?;
        let sees = tuning.live().sees_channel(&seeing, row.id).await.map_err(|e| ChannelError::Tune(e.into()))?;
        if !row.shown || !sees {
            return Err(CastError::NotFound.into());
        }
        let channel = OnChannel::of(&row);
        let base = self.inner.listening.base_url(device.address).ok_or(CastError::Unreachable)?;
        let key = device.key();
        // What the profile casts on the device now gives way to this: its
        // viewer, unless the caller's own moves here.
        let replaces = cast.replaces.or_else(|| self.channel_on(&key, caster.profile).map(|(session, _)| session));
        // The profile's streams: its live sessions and its plays, but the
        // ones this one takes the place of: the session it replaces and a
        // film cast to this device. Over the limit, the same channel cast
        // to another device counts as moving here: it stops once this plays.
        let (same_channel, on_device): (HashSet<Uuid>, HashSet<Uuid>) = {
            let state = self.state();
            let mine = state.sessions.iter().filter(|(_, live)| live.caster.profile == caster.profile);
            (
                mine.clone()
                    .filter(|(_, live)| {
                        live.device.key() != key && live.channel.as_ref().is_some_and(|c| c.id == row.id)
                    })
                    .map(|(s, _)| *s)
                    .collect(),
                mine.filter(|(_, live)| live.device.key() == key).map(|(s, _)| *s).collect(),
            )
        };
        let counted = |s: &Uuid| Some(*s) != replaces && !on_device.contains(s);
        // A session giving way to another of the profile's is one stream.
        let live = tuning.streams_of(caster.profile, Uuid::nil());
        let streams = live.iter().filter(|s| counted(s)).count()
            + self
                .inner
                .playback
                .live()
                .iter()
                .filter(|p| p.profile == caster.profile && !on_device.contains(&p.id))
                .count();
        let moving = live.iter().filter(|s| counted(s) && same_channel.contains(s)).count();
        let moved_from = if streams < limit.streams {
            HashSet::new()
        } else if streams - moving < limit.streams {
            // As many as it takes to be within the limit, no more.
            same_channel
                .into_iter()
                .filter(|s| counted(s) && live.contains(s))
                .take(streams + 1 - limit.streams)
                .collect()
        } else {
            return Err(CastError::Failed("casting.failed.streamsInUse").into());
        };
        let client = Client {
            kind: match device.protocol {
                Protocol::Cast => ClientKind::Cast,
                Protocol::AirPlay => ClientKind::AirPlay,
            },
            device: device.name.clone(),
            account_device: None,
            app: None,
            user_agent: None,
            path_home: None,
            cast_by: Some(caster.profile),
        };
        let watch = Watch {
            viewer: Viewer {
                account: caster.account,
                profile: caster.profile,
                admin: who.admin,
                name: who.name.clone(),
            },
            channel: row.id,
            // A device of its own for each cast: what plays on the device
            // ends only once this plays.
            device: self.inner.context.new_id(),
            client,
            address: Some(device.address.ip()),
            small: false,
            // Every device plays H.264 and AAC, as HLS.
            plays: Plays {
                ts: false,
                video: vec!["h264".into()],
                audio: vec!["aac".into()],
                max_height: None,
                max_kbps: None,
            },
            take_over: cast.take_over,
            replaces,
            // Counted again as it starts, in one look with films starting
            // (which counted above couldn't be), but what this ends.
            streams: Some(limit.streams),
            uncounted: on_device.iter().chain(&moved_from).copied().collect(),
        };
        // The device's own channel cast changing channel waits, should its
        // media or viewer end meanwhile, to see whether this one plays.
        let mut changing = Changing::mark(self, replaces, &key, caster.profile, &channel.name);
        // Stopped already: nothing is tuned, or taken over, for it.
        if asked.given_up.is_cancelled() {
            return Err(CastError::Stopped.into());
        }
        let watching = match tuning.watch(watch).await {
            Ok(watching) => watching,
            Err(TuneError::NoConnectionFree(busy)) => return Err(ChannelError::NoConnectionFree { channel, busy }),
            // Something else started since the count above.
            Err(TuneError::StreamsLimit(_)) => return Err(CastError::Failed("casting.failed.streamsInUse").into()),
            Err(err) => return Err(ChannelError::Tune(err)),
        };
        let session = watching.session;
        // Converting a channel is converting.
        if !limit.conversion && !watching.h264_aac {
            let _ = tuning.leave(caster.profile, session, true);
            return Err(CastError::Failed("casting.failed.noConversion").into());
        }
        let shown_to = Arc::new(HashSet::from([caster.profile]));
        // Cancelled by a newer cast there, or as it's given up.
        let ours = asked.given_up.child_token();
        let cast_id = {
            let mut state = self.state();
            let off = state.casting != Some(true) || state.turned_off != turned_off;
            // Stopped while it was tuned: its connection goes at once.
            if off || ours.is_cancelled() {
                drop(state);
                let _ = tuning.leave(caster.profile, session, true);
                let why = if off { CastError::Failed("casting.failed.turnedOff") } else { CastError::Stopped };
                return Err(why.into());
            }
            state.next_cast += 1;
            let id = state.next_cast;
            if let Some((_, before)) = state.pending.insert(key.clone(), (id, ours.clone())) {
                before.cancel();
            }
            let starting = Starting {
                caster: caster.profile,
                work: Uuid::nil(),
                title: channel.label(),
                shown_to: shown_to.clone(),
                device: device.clone(),
                channel: Some(channel.clone()),
            };
            state.starting.insert(key.clone(), (id, starting));
            menu::changed(&state, &key);
            id
        };
        let media = Media {
            url: format!("{base}/api/v1/live/streams/{}/index.m3u8", watching.key),
            content_type: "application/x-mpegurl".into(),
            start_ms: 0,
            title: channel.label(),
            subtitle: None,
            fmp4: false,
            live: true,
        };
        let launched: Mutex<Option<String>> = Mutex::default();
        let loaded = {
            let load = self.load_channel(&device, &media, &launched);
            let mut load = std::pin::pin!(load);
            let mut keep = tokio::time::interval(ASK_EVERY);
            keep.reset();
            tokio::time::timeout(self.inner.cast_within, async {
                loop {
                    tokio::select! {
                        biased;
                        () = ours.cancelled() => break Err(None),
                        loaded = &mut load => break loaded.map_err(Some),
                        // Kept while the device starts, however long it takes.
                        _ = keep.tick() => { let _ = tuning.keep(caster.profile, session, None); }
                    }
                }
            })
            .await
            .unwrap_or(Err(Some(CastError::Failed("casting.failed.didntPlay"))))
        };
        let (commands, receiver) = mpsc::channel(COMMANDS_AT_MOST);
        let stop = CancellationToken::new();
        let mut stopping = None;
        let loaded = {
            let mut state = self.state();
            if state.pending.get(&key).is_some_and(|(id, _)| *id == cast_id) {
                state.pending.remove(&key);
            }
            if state.starting.get(&key).is_some_and(|(id, _)| *id == cast_id) {
                state.starting.remove(&key);
            }
            let off = state.casting != Some(true) || state.turned_off != turned_off;
            // Stopped, or casting turned off, before it played: as the
            // device answered, even.
            let ended = if off {
                Some(CastError::Failed("casting.failed.turnedOff"))
            } else {
                asked.given_up.is_cancelled().then_some(CastError::Stopped)
            };
            let loaded = match (loaded, ended) {
                (Ok((player, _)), Some(why)) => {
                    // A newer cast loading there may share its app: left to it.
                    if off || !state.pending.contains_key(&key) {
                        stopping = Some(player);
                    } else {
                        player.leave();
                    }
                    Err(Some(why))
                }
                (Err(_), Some(why)) => Err(Some(why)),
                (Err(err), None) => Err(err),
                (Ok(loaded), None) => {
                    // It plays: Stop is its follower's from here.
                    state.asked_for.remove(&asked.id);
                    if let Some((_, before)) = state.playing.insert(key.clone(), (cast_id, ours.clone())) {
                        before.cancel();
                    }
                    state.sessions.retain(|_, live| live.device.key() != key);
                    state.problems.remove(&key);
                    state.sessions.insert(
                        session,
                        Live {
                            caster,
                            device: device.clone(),
                            work: Uuid::nil(),
                            title: channel.label(),
                            duration_ms: None,
                            state: Playing::Buffering,
                            position_ms: 0,
                            volume: None,
                            subtitles_left_out: false,
                            commands,
                            stop: stop.clone(),
                            shown_to,
                            channel: Some(channel.clone()),
                        },
                    );
                    Ok(loaded)
                }
            };
            menu::changed(&state, &key);
            loaded
        };
        if let Some(player) = stopping {
            player.stop().await;
        }
        let (player, events) = match loaded {
            Ok(loaded) => loaded,
            Err(err) => {
                let _ = tuning.leave(caster.profile, session, true);
                // Google's player left open by a try that didn't play is
                // closed, unless a cast plays there or a newer one comes. One
                // that was stopped may play yet, in place of what played
                // there before: only a newer one keeps it open.
                let given_up = asked.given_up.is_cancelled();
                let app = launched.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if let Some(app) = app {
                    let free = || {
                        let state = self.state();
                        let plays = state.playing.get(&key).is_some_and(|(id, _)| !given_up || *id > cast_id);
                        !plays && !state.pending.contains_key(&key)
                    };
                    if free() {
                        crate::googlecast::player::close(device.address, &app, free).await;
                    }
                }
                return Err(match err {
                    Some(err) => err.into(),
                    None => CastError::Superseded.into(),
                });
            }
        };
        // What this takes the place of goes, now that it plays.
        if let Some(old) = replaces {
            tuning.replaced(caster.profile, old);
        }
        if !moved_from.is_empty() {
            // Its caster is told it moved, as a connection taken over by
            // them on this device is told.
            let moved = StopReason::TakenOver {
                by: who.name.clone(),
                you: true,
                channel: channel.name.clone(),
                on: Some(device.name.clone()),
                limited: None,
            };
            let mut state = self.state();
            for session in &moved_from {
                if let Some(live) = state.sessions.get(session) {
                    live.stop.cancel();
                    state.moved.insert(*session, moved.clone());
                }
            }
        }
        tracing::info!("a channel is cast to a device ({:?})", device.protocol);
        let following = ChannelFollowing {
            casting: self.clone(),
            tuning,
            caster,
            session,
            device: device.clone(),
            channel: channel.clone(),
            cast_id,
        };
        tokio::spawn(following.follow(player, events, receiver, ours, stop));
        changing.played();
        Ok(ChannelStarted { session, device, channel })
    }

    /// Connects to the device and loads the channel's stream.
    async fn load_channel(
        &self,
        device: &Found,
        media: &Media,
        launched: &Mutex<Option<String>>,
    ) -> Result<(Player, mpsc::Receiver<Event>), CastError> {
        if device.protocol == Protocol::AirPlay {
            self.airplay_may_play(device).await?;
        }
        let started = match self.connect(device).await {
            Ok(connected) => connected.start(media, launched).await,
            Err(failure) => Err(failure),
        };
        started.map_err(|failure| {
            tracing::warn!("a channel cast didn't start: {failure:?}");
            match failure {
                Failure::NeedsPairing => CastError::pairing_needed(device),
                Failure::Refused(_) | Failure::NotStarted(_) | Failure::Lost => {
                    CastError::Failed("casting.failed.didntPlay")
                }
            }
        })
    }
}

/// A channel cast asked for, until it plays.
pub(crate) struct AskedFor {
    key: String,
    profile: Uuid,
    given_up: CancellationToken,
}

/// Notes a channel cast from the moment it's asked for until it plays or
/// fails, so a Stop meanwhile finds it.
struct Asked {
    casting: Casting,
    id: u64,
    /// Cancelled by its caster's Stop.
    given_up: CancellationToken,
}

impl Asked {
    fn note(casting: &Casting, key: &str, profile: Uuid) -> Self {
        let given_up = CancellationToken::new();
        let mut state = casting.state();
        state.next_cast += 1;
        let id = state.next_cast;
        state.asked_for.insert(id, AskedFor { key: key.to_owned(), profile, given_up: given_up.clone() });
        Self { casting: casting.clone(), id, given_up }
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.casting.state().asked_for.remove(&self.id);
    }
}

/// A channel cast changing channel on its device, marked until the change
/// plays or fails: its follower waits on it should the old one end
/// meanwhile.
struct Changing {
    casting: Casting,
    /// The session changing, and this change's id.
    marked: Option<(Uuid, u64)>,
    played: bool,
}

/// A channel cast's change of channel on its device.
pub(crate) struct Change {
    id: u64,
    to: String,
    /// Once the change is over, whether it plays.
    played: Option<bool>,
}

impl Changing {
    /// Marks `replaces` changing to `to`, when it's `profile`'s channel cast
    /// on the device of `key`.
    fn mark(casting: &Casting, replaces: Option<Uuid>, key: &str, profile: Uuid, to: &str) -> Self {
        let marked = replaces.and_then(|old| {
            let mut state = casting.state();
            let on_device = state.sessions.get(&old).is_some_and(|live| {
                live.channel.is_some() && live.device.key() == key && live.caster.profile == profile
            });
            if !on_device {
                return None;
            }
            state.next_cast += 1;
            let id = state.next_cast;
            state.changing.insert(old, Change { id, to: to.to_owned(), played: None });
            Some((old, id))
        });
        Changing { casting: casting.clone(), marked, played: false }
    }

    /// The change plays.
    fn played(&mut self) {
        self.played = true;
    }
}

impl Drop for Changing {
    /// Says how the change came out, unless a later one marked the cast
    /// meanwhile: kept until the cast's follower reads it.
    fn drop(&mut self) {
        if let Some((old, id)) = self.marked {
            let mut state = self.casting.state();
            let following = state.sessions.contains_key(&old);
            match state.changing.get_mut(&old) {
                Some(change) if change.id == id && following => change.played = Some(self.played),
                Some(change) if change.id == id => drop(state.changing.remove(&old)),
                _ => {}
            }
        }
    }
}

/// Follows a channel cast until it ends: its viewer kept while the device
/// plays, commands passed on, and the device stopped when its viewer ends
/// in Bosh, its caster told why.
struct ChannelFollowing {
    casting: Casting,
    tuning: Tuning,
    caster: Caster,
    session: Uuid,
    device: Found,
    channel: OnChannel,
    cast_id: u64,
}

/// How a channel cast's following ended.
enum Over {
    /// Another cast took the device: it plays on.
    Superseded,
    /// Its caster stopped it, or casting was turned off: whether its media
    /// is on the device still, to be stopped there.
    Stopped(bool),
    /// It stopped by itself, its caster told why; its viewer had ended, or
    /// is ended.
    Why(StopReason, bool),
    /// The device ended its media: it's left as it is, as what ended it
    /// may share its app, and its caster told why; its viewer had ended,
    /// or is ended.
    Left(StopReason, bool),
}

impl Over {
    /// The same, its media having ended already: the device is left, not
    /// stopped, as a newer cast may be loading in the same app.
    fn media_ended(self) -> Self {
        match self {
            Self::Stopped(_) => Self::Stopped(false),
            Self::Why(reason, ended) => Self::Left(reason, ended),
            over => over,
        }
    }
}

/// What a cast waiting on a newer one or its own change of channel is.
struct Followed {
    caster: Caster,
    session: Uuid,
    key: String,
    cast_id: u64,
}

/// What a cast hears while it waits.
struct Waiting<'a> {
    endings: &'a mut broadcast::Receiver<Ending>,
    commands: &'a mut mpsc::Receiver<Control>,
    commanded: &'a mut bool,
}

/// How waiting on a newer cast, or on the cast's own change of channel,
/// came out.
enum Settled {
    /// Stopped or superseded meanwhile.
    Over(Over),
    /// Its viewer ended meanwhile, by other than its change.
    Ended(Gone),
    /// The newer cast plays.
    Newer,
    /// Nothing newer plays: the channel it was changing to, if it was, and
    /// whether its viewer has ended.
    Failed { to: Option<String>, ended: bool },
}

/// Waits until no newer cast is starting on the device and the cast's own
/// change of channel, if any, has played or failed: its viewer kept, and a
/// stop or its ending heard, meanwhile.
async fn settle(
    casting: &Casting,
    tuning: &Tuning,
    f: &Followed,
    superseded: &CancellationToken,
    stop: &CancellationToken,
    waiting: &mut Waiting<'_>,
    mut ended: bool,
) -> Settled {
    let mut to = None;
    let mut settle = tokio::time::interval(SETTLE_EVERY);
    loop {
        // Stopped with its change, which is over as it's given up: it didn't
        // fail.
        if stop.is_cancelled() {
            return Settled::Over(casting.over_stopped(&f.key, f.cast_id, f.caster.profile));
        }
        match casting.changing_to(f.session) {
            // Its change is over: read once.
            Some((changing, Some(played))) => {
                casting.state().changing.remove(&f.session);
                to = Some(changing);
                if played {
                    return Settled::Newer;
                }
                if !casting.newer_starting(&f.key, f.cast_id) {
                    return Settled::Failed { to, ended };
                }
            }
            Some((changing, None)) => to = Some(changing),
            None if !casting.newer_starting(&f.key, f.cast_id) => {
                return if casting.newer_playing(&f.key, f.cast_id) {
                    Settled::Newer
                } else {
                    Settled::Failed { to, ended }
                };
            }
            None => {}
        }
        tokio::select! {
            biased;
            () = superseded.cancelled() => return Settled::Over(Over::Superseded),
            () = stop.cancelled() => {}
            ending = waiting.endings.recv() => match ending {
                // Its change took its place: it waits on, ended.
                Ok(ending) if ending.session == f.session && ending.reason == EndReason::Replaced && to.is_some() => ended = true,
                Ok(ending) if ending.session == f.session => return Settled::Ended(Gone::Ended(ending.reason)),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return Settled::Over(Over::Why(StopReason::Lost, ended)),
            },
            command = waiting.commands.recv(), if *waiting.commanded => match command {
                Some(Control::Stop) => return Settled::Over(casting.over_stopped(&f.key, f.cast_id, f.caster.profile)),
                Some(_) => {}
                None => *waiting.commanded = false,
            },
            _ = settle.tick() => {
                if !ended && let Err(gone) = tuning.keep(f.caster.profile, f.session, None) {
                    return Settled::Ended(gone);
                }
            }
        }
    }
}

impl ChannelFollowing {
    async fn follow(
        self,
        player: Player,
        mut events: mpsc::Receiver<Event>,
        mut commands: mpsc::Receiver<Control>,
        superseded: CancellationToken,
        stop: CancellationToken,
    ) {
        let ChannelFollowing { casting, tuning, caster, session, device, channel, cast_id } = self;
        let following = Followed { caster, session, key: device.key(), cast_id };
        let mut endings = tuning.endings();
        let mut ask = tokio::time::interval(ASK_EVERY);
        player.ask_volume().await;
        let mut commanded = true;
        let stopped = || casting.over_stopped(&following.key, cast_id, caster.profile);
        // Why the viewer ended, once it's known: `true`, it's ended.
        let ended_why = |gone: Gone| match gone {
            // Its caster ended the session itself: its remote's Stop,
            // without the device menu.
            Gone::Ended(EndReason::Left) => stopped(),
            Gone::Ended(reason) => match StopReason::of(&reason, caster.profile) {
                Some(why) => Over::Why(why, true),
                // Ended by another viewer of the caster's on the device:
                // its cast takes the device.
                None => Over::Superseded,
            },
            Gone::NotFound => Over::Why(StopReason::Lost, true),
        };
        let over = loop {
            tokio::select! {
                biased;
                () = superseded.cancelled() => break Over::Superseded,
                () = stop.cancelled() => break stopped(),
                ending = endings.recv() => match ending {
                    // Replaced by its own change of channel, which hasn't
                    // played yet: whether it does says what this one was.
                    Ok(ending) if ending.session == session && ending.reason == EndReason::Replaced
                        && casting.changing_to(session).is_some() =>
                    {
                        let mut waiting = Waiting { endings: &mut endings, commands: &mut commands, commanded: &mut commanded };
                        break match settle(&casting, &tuning, &following, &superseded, &stop, &mut waiting, true).await {
                            Settled::Over(over) => over,
                            Settled::Ended(gone) => ended_why(gone),
                            Settled::Newer => Over::Superseded,
                            Settled::Failed { to: Some(to), .. } => Over::Why(StopReason::ChangeFailed { to }, true),
                            Settled::Failed { to: None, .. } => Over::Why(StopReason::Lost, true),
                        };
                    }
                    Ok(ending) if ending.session == session => {
                        break ended_why(Gone::Ended(ending.reason));
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if let Err(gone) = tuning.keep(caster.profile, session, None) {
                            break ended_why(gone);
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break Over::Why(StopReason::Lost, false),
                },
                event = events.recv() => match event {
                    Some(Event::Status { state: playing, .. }) => {
                        {
                            let mut state = casting.state();
                            if let Some(live) = state.sessions.get_mut(&session) {
                                live.state = playing;
                            }
                            menu::changed(&state, &device.key());
                        }
                        let as_played = match playing {
                            Playing::Playing => PlayState::Playing,
                            Playing::Paused => PlayState::Paused,
                            Playing::Buffering => PlayState::Buffering,
                        };
                        if let Err(gone) = tuning.keep(caster.profile, session, Some(as_played)) {
                            break ended_why(gone);
                        }
                    }
                    Some(Event::Volume(percent)) => {
                        let mut state = casting.state();
                        if let Some(live) = state.sessions.get_mut(&session) {
                            live.volume = Some(percent);
                        }
                        menu::changed(&state, &device.key());
                    }
                    // Turned off, another app took its screen, or it gave
                    // up: left, not stopped, as what took it may share its
                    // app. A newer cast starting there ends this one's media
                    // as it loads: once it plays, it takes the device; should
                    // it not, this one was lost.
                    Some(Event::Ended(_)) | None => {
                        let mut waiting = Waiting { endings: &mut endings, commands: &mut commands, commanded: &mut commanded };
                        break match settle(&casting, &tuning, &following, &superseded, &stop, &mut waiting, false).await {
                            Settled::Over(over) => over.media_ended(),
                            Settled::Ended(gone) => ended_why(gone).media_ended(),
                            Settled::Newer => Over::Superseded,
                            // Its connection went to a change that didn't start.
                            Settled::Failed { to: Some(to), ended: true } => Over::Left(StopReason::ChangeFailed { to }, true),
                            // It kept its connection: the device dropped it.
                            Settled::Failed { ended, .. } => Over::Left(StopReason::Lost, ended),
                        };
                    }
                },
                command = commands.recv(), if commanded => match command {
                    Some(Control::Volume(percent)) => { player.set_volume(percent.min(100)).await; }
                    Some(Control::Stop) => break stopped(),
                    // A channel plays from live: no pause or seek.
                    Some(Control::Play | Control::Pause | Control::Seek(_)) => {}
                    None => commanded = false,
                },
                _ = ask.tick() => {
                    player.status().await;
                    match tuning.read_ago(caster.profile, session) {
                        Ok(ago) if ago >= FETCHES_WITHIN => break Over::Why(StopReason::Lost, false),
                        Ok(_) => {}
                        Err(gone) => break ended_why(gone),
                    }
                }
            }
        };
        let stopped = match over {
            Over::Superseded => {
                player.leave();
                // Its viewer goes, unless it already went to the cast after.
                let _ = tuning.leave(caster.profile, session, true);
                None
            }
            // Stopped as its channel moved to another device, its caster
            // is told so; by its caster, or casting turned off, not.
            Over::Stopped(there) => {
                if there {
                    player.stop().await;
                } else {
                    player.leave();
                }
                let _ = tuning.leave(caster.profile, session, true);
                casting.state().moved.remove(&session)
            }
            Over::Left(reason, ended) => {
                player.leave();
                if !ended {
                    let _ = tuning.leave(caster.profile, session, true);
                }
                Some(reason)
            }
            Over::Why(reason, ended) => {
                player.stop().await;
                if !ended {
                    let _ = tuning.leave(caster.profile, session, true);
                }
                Some(reason)
            }
        };
        {
            let mut state = casting.state();
            state.sessions.remove(&session);
            state.changing.remove(&session);
            state.moved.remove(&session);
            let key = device.key();
            if state.playing.get(&key).is_some_and(|(id, _)| *id == cast_id) {
                state.playing.remove(&key);
            }
            menu::changed(&state, &key);
        }
        if let Some(reason) = stopped {
            tracing::info!("a channel cast stopped: {}", reason.as_str());
            let _ = casting.inner.stopped.send(ChannelStopped {
                profile: caster.profile,
                session,
                device: device.key(),
                device_name: device.name.clone(),
                channel,
                reason,
            });
        } else {
            tracing::info!("a channel cast ended");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_whose_media_ended_is_left_whatever_ended_the_cast() {
        assert!(matches!(Over::Stopped(true).media_ended(), Over::Stopped(false)));
        assert!(matches!(Over::Why(StopReason::Lost, true).media_ended(), Over::Left(StopReason::Lost, true)));
        assert!(matches!(Over::Superseded.media_ended(), Over::Superseded));
    }
}
