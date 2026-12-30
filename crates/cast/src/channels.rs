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

use std::collections::{HashMap, HashSet};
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

use crate::casts::{Control, Live, Noted, SETTLE_EVERY, Starting, Stepped, moved_away, overtake};
use crate::devices::{Found, Protocol};
use crate::player::{Ended, Event, Failure, Launched, Media, Player, State as Playing};
use crate::{CastError, Caster, Casting, State, menu};

/// How often the device is asked where it is, and its viewer kept.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// A device that fetches nothing of its channel for this long is lost
/// (casting.md#the-cast-session).
pub const FETCHES_WITHIN: Duration = Duration::from_secs(45);
/// Commands waiting for a cast's follower at most.
const COMMANDS_AT_MOST: usize = 16;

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
    /// What its caster calls it, to give it up by ([`Casting::give_up_cast`]).
    pub id: Option<Uuid>,
    /// The device's key ([`Found::key`]).
    pub device: String,
    pub channel: Uuid,
    /// A connection to take over, from [`ChannelError::NoConnectionFree`]:
    /// taking over and casting again in one step.
    pub take_over: Option<Uuid>,
    /// The caster's own live session this one takes the place of: the
    /// channel moving from a browser to the device, joining its tuner.
    pub replaces: Option<Uuid>,
    /// The keys of the devices the channel moves from: once this plays, the
    /// channel the profile had cast there stops.
    pub moves_from: Vec<String>,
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
    /// None of the channel's feeds plays. `stopped`: what the device played
    /// had to let its connection go for it, and has ended.
    #[error("{} is off air", .channel.name)]
    OffAir { channel: OnChannel, stopped: bool },
    /// The device didn't play the channel, or may not be sent it: why, for
    /// the server's log.
    #[error("{} didn't play on the device", .channel.name)]
    DidntPlay { channel: OnChannel, why: &'static str },
    /// The transcoder can't make the channel's HLS.
    #[error("{}'s stream can't be made", .channel.name)]
    NotMade { channel: OnChannel },
    #[error(transparent)]
    Tune(TuneError),
}

/// Why a channel cast stopped, for its caster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// Someone took its connection over: their name, whether it was the
    /// caster themselves elsewhere, and what they watch, where the caster
    /// sees it.
    /// `on`, the device it was taken on, said only to whoever took it.
    /// `limited`, the provider whose connections were all in use and its
    /// limit; none for a channel moved at the profile's streams limit.
    TakenOver { by: String, you: bool, channel: Option<String>, on: Option<String>, limited: Option<(String, u32)> },
    /// The provider took its connection back (live.md#taken-back).
    TakenBack,
    /// Every feed of its channel failed.
    OffAir,
    /// The device stopped playing: turned off, another app took its screen,
    /// or nothing fetched for [`FETCHES_WITHIN`].
    Lost,
    /// An administrator stopped it in Activity.
    Stopped(StopNote),
    /// A recording took its connection, of `channel`, where the caster sees
    /// it.
    Recording { channel: Option<String> },
    /// The profile may no longer watch the channel.
    NotAllowed,
    /// What was to play in its place, a channel or a title, didn't start: the
    /// device had dropped it for that, or its connection had gone to that and
    /// the device is stopped rather than left on a stream that no longer
    /// plays. `to`, what it was, where the caster may know.
    ChangeFailed { to: Option<String> },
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

/// The channel cast playing on the device of `key` for `profile`.
pub(crate) fn on_device<'a>(state: &'a State, key: &str, profile: Uuid) -> Option<(Uuid, &'a Live)> {
    let on_it = |live: &Live| live.channel.is_some() && live.device.key() == key && live.caster.profile == profile;
    state.sessions.iter().find(|(_, live)| on_it(live)).map(|(session, live)| (*session, live))
}

/// Waits until the live session `session` gave way to a later one on its
/// device.
async fn overtaken(tuning: &Tuning, session: Uuid) {
    let mut endings = tuning.endings();
    while tuning.ended_why(session) != Some(EndReason::Replaced) {
        if matches!(endings.recv().await, Err(broadcast::error::RecvError::Closed)) {
            return std::future::pending().await;
        }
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
        let moves_from = cast.moves_from.iter().filter(|from| **from != cast.device).cloned().collect();
        let asked = Noted::channel(self, &cast.device, who.caster.profile, cast.id, moves_from);
        asked.comes_to(cast.channel);
        self.cast_asked(who, cast, Arc::new(asked)).await
    }

    async fn cast_asked(
        &self,
        who: ChannelCaster,
        cast: ChannelCast,
        asked: Arc<Noted>,
    ) -> Result<ChannelStarted, ChannelError> {
        let casting = self.clone();
        let given_up = asked.given_up.clone();
        tokio::spawn(async move { casting.cast_channel_here(who, cast, &asked).await })
            .await
            .unwrap_or(Err(CastError::Failed("casting.failed.stopped").into()))
            // Whatever else kept it from playing, its caster stopped it.
            .map_err(|err| if given_up.is_cancelled() { CastError::Stopped.into() } else { err })
    }

    /// The channel the cast of `session` is changing to on its device, and
    /// once it's over, whether it plays.
    fn changing_to(&self, session: Uuid) -> Option<(String, Option<bool>)> {
        self.state().changing.get(&session).map(|c| (c.to.clone(), c.played))
    }

    /// The channel cast playing on the device of `key` for `profile`: its
    /// session and channel.
    pub(crate) fn channel_on(&self, key: &str, profile: Uuid) -> Option<(Uuid, OnChannel)> {
        on_device(&self.state(), key, profile).and_then(|(session, live)| Some((session, live.channel.clone()?)))
    }

    /// Channel up (`forward`) or down on the device of `key`, as `who`:
    /// the next channel in their order, round at the ends, cast in place of
    /// the one playing. With no connection free for it, the device stays
    /// on what it plays. Only the caster's profile changes its channel.
    /// `from` counts from that channel instead, whatever plays there: one that
    /// was off air is stepped past, never onto again. Where the profile sees
    /// that one no longer, it's from the one playing. What the device refuses
    /// is kept with what it plays, for [`Self::counts_from`]. `id` is what its
    /// caster calls the change ([`ChannelCast::id`]).
    pub async fn step_channel(
        &self,
        who: ChannelCaster,
        key: &str,
        forward: bool,
        from: Option<Uuid>,
        take_over: Option<Uuid>,
        id: Option<Uuid>,
    ) -> Result<ChannelStarted, ChannelError> {
        let asked = Noted::channel(self, key, who.caster.profile, id, Vec::new());
        self.step(who, key, forward, from, take_over, asked).await
    }

    /// [`Self::step_channel`], noted as `asked`.
    pub(crate) async fn step(
        &self,
        who: ChannelCaster,
        key: &str,
        forward: bool,
        from: Option<Uuid>,
        take_over: Option<Uuid>,
        asked: Noted,
    ) -> Result<ChannelStarted, ChannelError> {
        let tuning = self.tuning()?;
        let profile = who.caster.profile;
        // Kept until how it went is, which a press meanwhile would miss.
        let asked = Arc::new(asked);
        let playing = self.channel_on(key, profile);
        let on = playing.as_ref().map(|(_, on)| on.id);
        let Some(mut counts_from) = from.or(on) else {
            // It may be Stop that ended it, and this with it.
            return Err(if asked.given_up.is_cancelled() { CastError::Stopped } else { CastError::NotFound }.into());
        };
        let mut tried = None;
        let stepped: Result<ChannelStarted, ChannelError> = async {
            let limit = self.inner.live_rules.live_limit(who.caster.profile, who.admin).await;
            if !limit.watch {
                return Err(ChannelError::NotAllowed);
            }
            let seeing = Seeing { profile: who.caster.profile, groups: limit.groups };
            let live = tuning.live();
            let unread = |err| ChannelError::Tune(TuneError::Live(err));
            // One it no longer sees has no next: what plays there has.
            if let Some(on) = on
                && !live.sees_channel(&seeing, counts_from).await.map_err(unread)?
            {
                counts_from = on;
            }
            let next =
                live.step_from(&seeing, counts_from, forward).await.map_err(unread)?.ok_or(CastError::NotFound)?;
            tried = Some(next);
            asked.comes_to(next);
            // Past those it couldn't play, round to the one it plays: that plays on.
            if from.is_some()
                && let Some((session, channel)) = self.stays_on(key, profile, next, &asked)
            {
                // To the end, should whoever pressed go away.
                let _ = tokio::spawn(self.take_connections(key, profile, &asked)).await;
                // Unless its connection went to the one before this.
                if !self.viewer_ended(session) {
                    return Ok(ChannelStarted { session, device: self.device(key).await?, channel });
                }
            }
            let cast = ChannelCast {
                id: asked.named,
                device: key.to_owned(),
                channel: next,
                take_over,
                replaces: None,
                moves_from: Vec::new(),
            };
            self.cast_asked(who, cast, asked.clone()).await
        }
        .await;
        // It says where the next step that way goes on from. The other way, or
        // round to the one playing, forgets it, as does the next that plays.
        let couldnt_play = matches!(
            stepped,
            Err(ChannelError::NoConnectionFree { .. }
                | ChannelError::OffAir { .. }
                | ChannelError::DidntPlay { .. }
                | ChannelError::NotMade { .. })
        );
        let refused = tried.filter(|_| couldnt_play).map(|channel| (forward, channel));
        let mut state = self.state();
        // Kept with what played as it was pressed, or the one it counted from,
        // which played since: any other that has goes on from itself.
        let was = playing.map(|(session, _)| session);
        let now = on_device(&state, key, profile)
            .filter(|(session, live)| {
                was == Some(*session) || live.channel.as_ref().is_some_and(|on| on.id == counts_from)
            })
            .map(|(session, _)| session);
        if let Some(live) = now.and_then(|session| state.sessions.get_mut(&session))
            // One asked for before the last that's over, or before the one that
            // plays, says nothing now.
            && live.stepped.asked < asked.id
        {
            if refused.is_some() {
                live.stepped = Stepped { asked: asked.id, refused };
            } else if stepped.is_ok() {
                live.stepped = Stepped { asked: asked.id, refused: None };
            } else if live.stepped.refused.is_some_and(|(way, _)| way != forward) {
                live.stepped.refused = None;
            }
        }
        drop(state);
        stepped
    }

    async fn cast_channel_here(
        &self,
        who: ChannelCaster,
        cast: ChannelCast,
        asked: &Noted,
    ) -> Result<ChannelStarted, ChannelError> {
        let turned_off = self.state().turned_off;
        // Given up before it was heard of.
        if asked.given_up.is_cancelled() {
            return Err(CastError::Stopped.into());
        }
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
        if cast.replaces.is_none()
            && let Some(session) = self.moved_back(&key, row.id, caster.profile, asked)
        {
            tokio::spawn(self.take_connections(&key, caster.profile, asked));
            return Ok(ChannelStarted { session, device, channel });
        }
        // What the profile casts on the device now gives way to this: its
        // viewer, unless the caller's own moves here.
        let replaces = cast.replaces.or_else(|| self.channel_on(&key, caster.profile).map(|(session, _)| session));
        // The profile's streams: its live sessions and its plays, but the
        // ones this one takes the place of: the session it replaces, a film
        // cast to this device and a channel starting on it. Over the limit, the same channel cast
        // to another device counts as moving here: it stops once this plays.
        // So does what's on the devices it moves from, starting there even.
        // A film of theirs still starting on it is one of those too.
        let (same_channel, on_device): (HashMap<Uuid, String>, HashSet<Uuid>) = {
            let state = self.state();
            let mine = state.sessions.iter().filter(|(_, live)| live.caster.profile == caster.profile);
            let moves = |live: &Live| {
                let on = live.device.key();
                on != key && live.channel.as_ref().is_some_and(|c| c.id == row.id || cast.moves_from.contains(&on))
            };
            let starting_there =
                Self::starting_on(&state, &cast.moves_from, caster.profile, asked.id).filter(|(.., channel)| *channel);
            (
                mine.filter(|(_, live)| moves(live))
                    .map(|(s, live)| (*s, live.device.key()))
                    .chain(starting_there.map(|(s, on, _)| (s, on.to_owned())))
                    .collect(),
                Self::own_on(&state, &key, caster.profile, asked.id).collect(),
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
        let moving = live.iter().filter(|s| counted(s) && same_channel.contains_key(s)).count();
        let moved_from = if streams < limit.streams {
            HashSet::new()
        } else if streams - moving < limit.streams {
            // As many as it takes to be within the limit, no more; first
            // those on the devices it moves from, which stop all the same.
            let mut same_channel: Vec<_> =
                same_channel.into_iter().filter(|(s, _)| counted(s) && live.contains(s)).collect();
            same_channel.sort_by_key(|(_, device)| !cast.moves_from.contains(device));
            same_channel.into_iter().map(|(s, _)| s).take(streams + 1 - limit.streams).collect()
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
            sign_in: None,
        };
        let mut watch = Watch {
            viewer: Viewer {
                account: caster.account,
                profile: caster.profile,
                admin: who.admin,
                name: who.name.clone(),
            },
            channel: row.id,
            // The device's own, whatever is cast there: of two changes one
            // soon after the other, the earlier gives way to the later. What
            // plays there is `uncounted`, and ends only once this plays.
            device: menu::target_id(&key),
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
            asked: asked.zap,
        };
        // The device's own channel cast changing channel waits, should its
        // media or viewer end meanwhile, to see whether this one plays.
        let mut changing = Changing::mark(self, &key, caster.profile, &channel.name, asked.id);
        // The one it goes on from doesn't stay to be tuned beside it, nor does
        // each of a run of them.
        if asked.goes_on {
            self.take_connections(&key, caster.profile, asked).await;
        }
        // Stopped already, or a title asked for later is there: nothing is
        // tuned, or taken over, for it.
        if asked.ours.is_cancelled() {
            return Err(CastError::Superseded.into());
        }
        let watched = loop {
            match tuning.watch(watch.clone()).await {
                // Unless a film it takes the place of started its session since.
                Err(TuneError::StreamsLimit(holding)) => {
                    let own = Self::own_on(&self.state(), &key, caster.profile, asked.id)
                        .filter(|s| holding.contains(s))
                        .collect::<Vec<_>>();
                    if own.is_empty() {
                        break Err(TuneError::StreamsLimit(holding));
                    }
                    watch.uncounted.extend(own);
                }
                watched => break watched,
            }
        };
        let watching = match watched {
            Ok(watching) => watching,
            Err(TuneError::NoConnectionFree(busy)) => return Err(ChannelError::NoConnectionFree { channel, busy }),
            Err(TuneError::Offline) => {
                let stopped =
                    changing.marked.is_some_and(|(old, _)| tuning.ended_why(old) == Some(EndReason::Replaced));
                return Err(ChannelError::OffAir { channel, stopped });
            }
            Err(TuneError::NotConverted(_)) => return Err(ChannelError::NotMade { channel }),
            // A later change on the device goes before it.
            Err(TuneError::Ended(EndReason::Replaced)) => return Err(CastError::Superseded.into()),
            // Something else started since the count above.
            Err(TuneError::StreamsLimit(_)) => return Err(CastError::Failed("casting.failed.streamsInUse").into()),
            Err(err) => return Err(ChannelError::Tune(err)),
        };
        let session = watching.session;
        asked.started(session);
        // Converting a channel is converting.
        if !limit.conversion && !watching.h264_aac {
            let _ = tuning.leave(caster.profile, session, true);
            return Err(ChannelError::DidntPlay { channel, why: "casting.failed.noConversion" });
        }
        let shown_to = Arc::new(HashSet::from([caster.profile]));
        let ours = asked.ours.clone();
        // A later change on the device plays there, or is about to.
        let gave_way = tuning.ended_why(session) == Some(EndReason::Replaced);
        let cast_id = {
            let mut state = self.state();
            let off = state.casting != Some(true) || state.turned_off != turned_off;
            // Stopped while it was tuned: its connection goes at once.
            if off || gave_way || ours.is_cancelled() {
                drop(state);
                let _ = tuning.leave(caster.profile, session, true);
                return Err(
                    if off { CastError::Failed("casting.failed.turnedOff") } else { CastError::Superseded }.into()
                );
            }
            overtake(&state, &key, caster.profile, asked.id);
            state.next_cast += 1;
            let id = state.next_cast;
            if let Some((_, before)) = state.pending.insert(key.clone(), (id, ours.clone())) {
                before.cancel();
            }
            let starting = Starting {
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
        tokio::spawn(self.take_connections(&key, caster.profile, asked));
        let media = Media {
            url: format!("{base}/api/v1/live/streams/{}/index.m3u8", watching.key),
            content_type: "application/x-mpegurl".into(),
            start_ms: 0,
            title: channel.label(),
            subtitle: None,
            fmp4: false,
            live: true,
        };
        let launched: Mutex<Launched> = Mutex::default();
        let loaded = {
            let load = self.load_channel(&device, &media, &launched);
            let mut load = std::pin::pin!(load);
            let mut overtaken = std::pin::pin!(overtaken(&tuning, session));
            let mut keep = tokio::time::interval(ASK_EVERY);
            keep.reset();
            tokio::time::timeout(self.inner.cast_within, async {
                loop {
                    tokio::select! {
                        biased;
                        () = ours.cancelled() => break Err(None),
                        () = &mut overtaken => break Err(None),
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
        let given_up;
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
            } else if asked.given_up.is_cancelled() {
                Some(CastError::Stopped)
            } else {
                // It gave way as the device answered.
                (loaded.is_ok() && ours.is_cancelled()).then_some(CastError::Superseded)
            };
            given_up = ended.is_some();
            if loaded.is_err() && !given_up && launched.lock().unwrap_or_else(PoisonError::into_inner).sent() {
                self.note_undone(&mut state, &key, cast_id, channel.name.clone(), shown_to.clone());
            }
            let loaded = match (loaded, ended) {
                (Ok((player, _)), Some(why)) => {
                    stopping = Some(player);
                    Err(Some(why))
                }
                (Err(_), Some(why)) => Err(Some(why)),
                (Err(err), None) => Err(err),
                (Ok(loaded), None) => {
                    // It plays: Stop is its follower's from here.
                    let moves_from = state.asked_for.remove(&asked.id).map(|a| a.moves_from).unwrap_or_default();
                    // Its caster is told the channel moved, as a connection
                    // taken over by them on this device is told.
                    let moved = StopReason::TakenOver {
                        by: who.name.clone(),
                        you: true,
                        channel: Some(channel.name.clone()),
                        on: Some(device.name.clone()),
                        limited: None,
                    };
                    let State { sessions, moved: told, .. } = &mut *state;
                    for from in &moved_from {
                        if let Some(live) = sessions.get(from) {
                            live.stop.cancel();
                            told.insert(*from, moved.clone());
                        }
                    }
                    // Where it moved from it plays no more, or is given up.
                    moved_away(&state, &moves_from, caster.profile, asked.id);
                    if let Some((_, before)) = state.playing.insert(key.clone(), (cast_id, ours.clone())) {
                        before.cancel();
                    }
                    state.sessions.retain(|_, live| live.device.key() != key);
                    state.problems.remove(&key);
                    state.undone.remove(&key);
                    state.sessions.insert(
                        session,
                        Live {
                            playback_device: None,
                            caster,
                            asked: asked.id,
                            named: cast.id,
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
                            stepped: Stepped { asked: asked.id, refused: None },
                        },
                    );
                    Ok(loaded)
                }
            };
            menu::changed(&state, &key);
            loaded
        };
        if let Some(player) = stopping {
            self.stop_loaded(player, &device, cast_id, asked).await;
        }
        let (player, events) = match loaded {
            Ok(loaded) => loaded,
            Err(err) => {
                let _ = tuning.leave(caster.profile, session, true);
                let launched = launched.lock().unwrap_or_else(PoisonError::into_inner).clone();
                self.close_left_open(&device, launched, cast_id, given_up);
                return Err(match err {
                    Some(CastError::Failed(why @ ("casting.failed.didntPlay" | "casting.failed.noAnswer"))) => {
                        ChannelError::DidntPlay { channel, why }
                    }
                    Some(err) => err.into(),
                    None => CastError::Superseded.into(),
                });
            }
        };
        // What this takes the place of goes, now that it plays.
        if let Some(old) = replaces {
            tuning.replaced(caster.profile, old);
        }
        tracing::info!("a channel is cast to a device ({:?})", device.protocol);
        let following = ChannelFollowing {
            casting: self.clone(),
            tuning,
            caster,
            session,
            device: device.clone(),
            channel: channel.clone(),
            asked: asked.id,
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
        launched: &Mutex<Launched>,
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

/// A channel cast changing channel on its device, marked until the change
/// plays or fails: its follower waits on it should the old one end
/// meanwhile.
pub(crate) struct Changing {
    casting: Casting,
    /// The session changing, and this change's number as it was asked for.
    marked: Option<(Uuid, u64)>,
    played: bool,
}

/// A channel cast's change of channel on its device.
pub(crate) struct Change {
    asked: u64,
    to: String,
    /// Once the change is over, whether it plays.
    played: Option<bool>,
}

impl Changing {
    /// Marks `profile`'s channel cast on the device of `key`, if there's one,
    /// changing to `to` by the cast `asked`, but where a later one is.
    pub(crate) fn mark(casting: &Casting, key: &str, profile: Uuid, to: &str, asked: u64) -> Self {
        let mut state = casting.state();
        let playing = on_device(&state, key, profile).map(|(old, _)| old);
        let marked = playing
            .filter(|old| state.changing.get(old).is_none_or(|c| c.asked < asked || c.played.is_some()))
            .map(|old| {
                state.changing.insert(old, Change { asked, to: to.to_owned(), played: None });
                (old, asked)
            });
        drop(state);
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
        if let Some((old, asked)) = self.marked {
            let mut state = self.casting.state();
            let following = state.sessions.contains_key(&old);
            match state.changing.get_mut(&old) {
                Some(change) if change.asked == asked && following => change.played = Some(self.played),
                Some(change) if change.asked == asked => drop(state.changing.remove(&old)),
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
    /// Its number as it was asked for.
    asked: u64,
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
    asked: u64,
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
    // One tuned still has taken its place only where its viewer has ended.
    let newer_starting = |ended| {
        casting.newer_starting(&f.key, f.cast_id) || ended && casting.asked_after(&f.key, f.caster.profile, f.asked)
    };
    loop {
        // Stopped with its change, which is over as it's given up: it didn't
        // fail.
        if stop.is_cancelled() {
            return Settled::Over(Over::Stopped(true));
        }
        match casting.changing_to(f.session) {
            // Its change is over: read once.
            Some((changing, Some(played))) => {
                casting.state().changing.remove(&f.session);
                to = Some(changing);
                if played {
                    return Settled::Newer;
                }
                if !newer_starting(ended) {
                    return Settled::Failed { to, ended };
                }
            }
            Some((changing, None)) => to = Some(changing),
            None if !newer_starting(ended) => {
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
                // Its change took its place, or one asked for before it
                // played: it waits on, ended.
                Ok(ending) if ending.session == f.session && ending.reason == EndReason::Replaced => ended = true,
                Ok(ending) if ending.session == f.session => return Settled::Ended(Gone::Ended(ending.reason)),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return Settled::Over(Over::Why(StopReason::Lost, ended)),
            },
            command = waiting.commands.recv(), if *waiting.commanded => match command {
                Some(Control::Stop) => return Settled::Over(Over::Stopped(true)),
                Some(_) => {}
                None => *waiting.commanded = false,
            },
            _ = settle.tick() => {
                if !ended {
                    match tuning.keep(f.caster.profile, f.session, None) {
                        Ok(()) => {}
                        Err(Gone::Ended(EndReason::Replaced)) => ended = true,
                        Err(gone) => return Settled::Ended(gone),
                    }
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
        let ChannelFollowing { casting, tuning, caster, session, device, channel, asked, cast_id } = self;
        let following = Followed { caster, session, key: device.key(), asked, cast_id };
        let mut endings = tuning.endings();
        let mut ask = tokio::time::interval(ASK_EVERY);
        player.ask_volume().await;
        let mut commanded = true;
        // Why the viewer ended, once it's known: `true`, it's ended.
        let ended_why = |gone: Gone| match gone {
            // Its caster ended the session itself: its remote's Stop,
            // without the device menu, which gives up a title they start
            // there too. A channel there isn't: it may be one they chose
            // after stopping this one.
            Gone::Ended(EndReason::Left) => {
                casting.give_up_titles(&following.key, caster.profile);
                Over::Stopped(true)
            }
            Gone::Ended(reason) => match StopReason::of(&reason, caster.profile) {
                Some(why) => Over::Why(why, true),
                // Ended by another viewer of the caster's on the device:
                // its cast takes the device.
                None => Over::Superseded,
            },
            Gone::NotFound => Over::Why(StopReason::Lost, true),
        };
        // How it's over, or why its viewer ended.
        let heard = loop {
            tokio::select! {
                biased;
                () = superseded.cancelled() => break Ok(Over::Superseded),
                () = stop.cancelled() => break Ok(Over::Stopped(true)),
                ending = endings.recv() => match ending {
                    Ok(ending) if ending.session == session => {
                        break Err(Gone::Ended(ending.reason));
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if let Err(gone) = tuning.keep(caster.profile, session, None) {
                            break Err(gone);
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break Ok(Over::Why(StopReason::Lost, false)),
                },
                event = events.recv() => match event {
                    Some(Event::Status { state: playing, .. }) => {
                        {
                            let mut state = casting.state();
                            if let Some(live) = state.sessions.get_mut(&session) {
                                live.state = playing;
                            }
                            if playing == Playing::Playing {
                                casting.outlived(&mut state, &following.key, cast_id);
                            }
                            menu::changed(&state, &device.key());
                        }
                        let as_played = match playing {
                            Playing::Playing => PlayState::Playing,
                            Playing::Paused => PlayState::Paused,
                            Playing::Buffering => PlayState::Buffering,
                        };
                        if let Err(gone) = tuning.keep(caster.profile, session, Some(as_played)) {
                            break Err(gone);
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
                    event @ (Some(Event::Ended(_)) | None) => {
                        let ended_at = casting.now();
                        #[cfg(test)]
                        casting.inner.channel_media_ended.notify_one();
                        let mut waiting = Waiting { endings: &mut endings, commands: &mut commands, commanded: &mut commanded };
                        break Ok(match settle(&casting, &tuning, &following, &superseded, &stop, &mut waiting, false).await {
                            Settled::Over(over) => over.media_ended(),
                            Settled::Ended(gone) => ended_why(gone).media_ended(),
                            Settled::Newer => Over::Superseded,
                            // Its connection went to a change that didn't start.
                            Settled::Failed { to, ended: true } => Over::Left(StopReason::ChangeFailed { to }, true),
                            // It kept its connection: the device dropped it,
                            // for the cast that failed if one just did, unless
                            // the device itself went away.
                            Settled::Failed { ended: false, .. } => {
                                let dropped = !matches!(event, None | Some(Event::Ended(Ended::Lost)));
                                let undone = casting.undone_since(&following.key, cast_id, caster.profile, ended_at);
                                let why = match undone.filter(|_| dropped) {
                                    Some(to) => StopReason::ChangeFailed { to },
                                    None => StopReason::Lost,
                                };
                                Over::Left(why, false)
                            }
                        });
                    }
                },
                command = commands.recv(), if commanded => match command {
                    Some(Control::Volume(percent)) => { player.set_volume(percent.min(100)).await; }
                    Some(Control::Stop) => break Ok(Over::Stopped(true)),
                    // A channel plays from live: no pause or seek.
                    Some(Control::Play | Control::Pause | Control::Seek(_)) => {}
                    None => commanded = false,
                },
                _ = ask.tick() => {
                    player.status().await;
                    match tuning.read_ago(caster.profile, session) {
                        Ok(ago) if ago >= FETCHES_WITHIN => break Ok(Over::Why(StopReason::Lost, false)),
                        Ok(_) => {}
                        Err(gone) => break Err(gone),
                    }
                }
            }
        };
        let over = match heard {
            Ok(over) => over,
            // By its own change of channel, or one asked for before it played,
            // which may not have played yet: whether it does says what this
            // one was.
            Err(Gone::Ended(EndReason::Replaced)) => {
                let mut waiting = Waiting { endings: &mut endings, commands: &mut commands, commanded: &mut commanded };
                match settle(&casting, &tuning, &following, &superseded, &stop, &mut waiting, true).await {
                    Settled::Over(over) => over,
                    Settled::Ended(gone) => ended_why(gone),
                    Settled::Newer => Over::Superseded,
                    Settled::Failed { to, .. } => Over::Why(StopReason::ChangeFailed { to }, true),
                }
            }
            Err(gone) => ended_why(gone),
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
                    casting.stop_player(player, &device, cast_id).await;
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
                casting.stop_player(player, &device, cast_id).await;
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
