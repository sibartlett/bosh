//! Cast devices as playback targets (casting.md#targets): each device the
//! cast menu lists is a [`targets::Target`] of the shared device menu,
//! beside the account's own players, and takes its commands.
//!
//! - **Who reaches it**: the profiles of the household's accounts (the
//!   owner's and those marked home); anyone else never sees it.
//! - **What it shows**: what plays on it, to a profile that may see the
//!   work itself; to any other, only that something plays, without the
//!   work, its title or its place (casting.md#who-may-cast).
//! - **Play** casts as the sender's profile. It answers once the cast
//!   plays or fails, or after [`TAKEN_WITHIN`] with the cast starting: a
//!   failure after that shows as the device's `problem`.

use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

use playback::SubtitlesAsked;
use sha2::{Digest, Sha256};
use targets::{
    Capability, Command, Description, Playing, Reach, Refusal, Sent, Target, TargetError, TargetKind, TargetState,
    Volume, Who,
};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::casts::{Cast, Control, Noted};
use crate::devices::{Found, Protocol};
use crate::player::State as PlayerState;
use crate::{CastError, Caster, Casting, Inner, KNOWN_AT_MOST, State};
use i18n::Text;

/// How long Play waits for a cast before it answers that the device took
/// it: under the web client's 10 seconds for an answer.
pub const TAKEN_WITHIN: Duration = Duration::from_secs(8);

/// A device's id among the targets: the same for the same device, so a
/// menu's choice stays across looks and restarts.
pub fn target_id(key: &str) -> Uuid {
    let digest = Sha256::new().chain_update(b"bosh cast target\0").chain_update(key.as_bytes()).finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// A device the cast menu lists, as a target.
pub(crate) struct CastTarget {
    pub casting: Weak<Inner>,
    pub key: String,
    pub found: Found,
}

impl CastTarget {
    fn casting(&self) -> Option<Casting> {
        self.casting.upgrade().map(|inner| Casting { inner })
    }
}

impl Target for CastTarget {
    fn describe(&self) -> Description {
        let (kind, mut can) = match self.found.protocol {
            Protocol::Cast => (TargetKind::GoogleCast, vec![Capability::Volume]),
            // AirPlay devices keep their volume to themselves.
            Protocol::AirPlay => (TargetKind::Airplay, Vec::new()),
        };
        can.splice(0..0, [Capability::Play, Capability::Pause, Capability::Seek, Capability::Stop]);
        if self.casting().is_some_and(|c| c.route(&self.key).is_some()) {
            can.extend([Capability::Next, Capability::Previous]);
        }
        Description {
            name: targets::cut(self.found.name.clone()),
            kind,
            can,
            profile: None,
            device: None,
            browser: None,
            system: None,
            app: None,
            on_tv: false,
        }
    }

    fn can_for(&self, who: &Who) -> Vec<Capability> {
        let mut can = self.describe().can;
        if self.casting().and_then(|c| c.route(&self.key)).is_some_and(|r| r.account != who.account) {
            can.retain(|c| matches!(c, Capability::Play | Capability::Stop));
            return can;
        }
        // A channel plays from live: no pause or seek, and channel up and
        // down for whoever cast it.
        if let Some(caster) = self.casting().and_then(|c| c.channel_caster(&self.key)) {
            can.retain(|c| !matches!(c, Capability::Pause | Capability::Seek));
            if caster == who.profile {
                can.extend([Capability::Next, Capability::Previous]);
            } else {
                // Only its caster controls it (control_device).
                can.retain(|c| !matches!(c, Capability::Volume));
            }
            return can;
        }
        // Who may not see what plays may not move it or change its volume
        // (control_device), so isn't offered either.
        if self.casting().is_some_and(|c| c.hidden_from(&self.key, who.profile)) {
            can.retain(|c| {
                !matches!(c, Capability::Seek | Capability::Volume | Capability::Next | Capability::Previous)
            });
        }
        can
    }

    fn state(&self) -> TargetState {
        self.casting().map(|c| c.target_state(&self.key, None)).unwrap_or_default()
    }

    fn session(&self) -> Option<Uuid> {
        let casting = self.casting()?;
        let state = casting.state();
        if let Some(route) = state.route(&self.key) {
            return Some(route.session);
        }
        state.sessions.iter().find(|(_, live)| live.device.key() == self.key).map(|(session, _)| *session)
    }

    fn session_for(&self, who: &Who) -> Option<Uuid> {
        let casting = self.casting()?;
        let state = casting.state();
        if let Some(route) = state.route(&self.key) {
            // Commands touch the autoplay counter before dispatch, even
            // when the receiver will refuse them.
            return (route.account == who.account).then_some(route.session);
        }
        state.sessions.iter().find(|(_, live)| live.device.key() == self.key).map(|(id, _)| *id)
    }

    fn state_for(&self, who: &Who) -> TargetState {
        self.casting().map(|c| c.target_state(&self.key, Some(who.profile))).unwrap_or_default()
    }

    fn reach(&self, who: &Who) -> Reach {
        match self.casting() {
            Some(casting) if casting.state().home.contains(&who.account) => Reach::Yes,
            _ => Reach::Never,
        }
    }

    fn send(&self, command: Command, from: Who) -> Sent<'_> {
        Box::pin(async move {
            let casting = self.casting().ok_or(TargetError::Gone)?;
            let caster = Caster { account: from.account, profile: from.profile };
            if matches!(
                command,
                Command::Stop
                    | Command::Pause
                    | Command::Resume
                    | Command::Seek { .. }
                    | Command::Next
                    | Command::Previous
            ) {
                let route = {
                    let state = casting.state();
                    let route = state.route(&self.key);
                    if route.is_some()
                        && matches!(command, Command::Stop)
                        && state.stop_replacement(&self.key, from.profile)
                    {
                        return Ok(());
                    }
                    route.cloned()
                };
                if let Some(route) = route {
                    return route.send(from, command).await;
                }
            }
            match command {
                Command::Play { work, start_ms, copy, audio, subtitles, queue_from, from, then, .. } => {
                    let subtitles = match subtitles {
                        None => SubtitlesAsked::Unasked,
                        Some(None) => SubtitlesAsked::Off,
                        Some(Some(track)) => SubtitlesAsked::Track(track),
                    };
                    let from = from.map(|f| playback::SourceRef {
                        kind: match f.kind {
                            targets::FromKind::Show => playback::SourceKind::Show,
                            targets::FromKind::Playlist => playback::SourceKind::Playlist,
                            targets::FromKind::Collection => playback::SourceKind::Collection,
                            targets::FromKind::BoxSet => playback::SourceKind::BoxSet,
                        },
                        id: f.id,
                        at: f.at.and_then(|at| usize::try_from(at).ok()),
                    });
                    let cast = Cast {
                        id: None,
                        device: self.key.clone(),
                        work,
                        start_ms,
                        copy,
                        audio,
                        subtitles,
                        queue_from,
                        from,
                        then,
                    };
                    casting.play_on(caster, cast).await
                }
                Command::Pause => casting.control_device(&self.key, Control::Pause, from).await,
                Command::Resume => casting.control_device(&self.key, Control::Play, from).await,
                Command::Seek { position_ms } => {
                    casting.control_device(&self.key, Control::Seek(position_ms), from).await
                }
                // A cast of theirs still starting there is given up.
                Command::Stop if casting.stop_asked(&self.key, from.profile) => Ok(()),
                Command::Stop => casting.control_device(&self.key, Control::Stop, from).await,
                // On a channel, channel up and down.
                Command::Next | Command::Previous if casting.channel_caster(&self.key).is_some() => {
                    casting.step_from_remote(&self.key, matches!(command, Command::Next), from).await
                }
                // Setting a level unmutes it.
                Command::Volume { level: Some(level), muted: None | Some(false) } => {
                    casting.control_device(&self.key, Control::Volume(level), from).await
                }
                Command::Volume { .. } => Err(TargetError::Said(Refusal::NotSupported, Text::new("casting.cantMute"))),
                other => Err(TargetError::NotSupported(other.needs())),
            }
        })
    }
}

/// What a cast's failure is, for a remote.
pub(crate) fn target_error(err: CastError) -> TargetError {
    match err {
        CastError::NotCastable => TargetError::NotPlayable,
        CastError::PairingNeeded { .. } => TargetError::PairingNeeded,
        CastError::Unreachable => TargetError::Unreachable,
        CastError::KeepsVolume => TargetError::NotSupported(Capability::Volume),
        CastError::NotFound => TargetError::Said(Refusal::NotFound, said(&err)),
        CastError::TooMany(wait) => TargetError::Said(Refusal::TooMany(wait), said(&err)),
        CastError::Store(_) => TargetError::Said(Refusal::Broken, said(&err)),
        CastError::Stopped => TargetError::Said(Refusal::Stopped, said(&err)),
        CastError::Failed(_) | CastError::Superseded | CastError::WrongPin | CastError::Invalid(_) => {
            TargetError::Said(Refusal::Failed, said(&err))
        }
    }
}

/// Why a cast failed, for people. Whoever sent it is told that it can't play
/// there, and then this.
pub fn said(err: &CastError) -> Text {
    match err {
        CastError::NotFound => Text::new("casting.said.notFound"),
        CastError::NotCastable => Text::new("casting.notCastable"),
        CastError::PairingNeeded { .. } => Text::new("casting.said.pairingNeeded"),
        CastError::Unreachable => Text::new("casting.said.unreachable"),
        CastError::Failed(why) => Text::new(why),
        CastError::Superseded => Text::new("casting.failed.replaced"),
        CastError::Stopped => Text::new("casting.failed.stopped"),
        CastError::TooMany(_) => Text::new("casting.tooManyTries"),
        CastError::KeepsVolume => Text::new("casting.keepsVolume"),
        CastError::WrongPin | CastError::Invalid(_) => Text::new("casting.said.tryAgain"),
        CastError::Store(_) => Text::new("casting.unreadable"),
    }
}

/// [`said`], where nothing before it says that it didn't play.
fn said_alone(err: &CastError) -> Text {
    match err {
        CastError::Failed(_) => Text::new("casting.said.didntPlay").with_words("why", said(err)),
        err => said(err),
    }
}

impl Casting {
    /// What the device of `key` plays, as `profile` may see it: the work
    /// only where the profile may see it (`None`: no one's view).
    pub(crate) fn target_state(&self, key: &str, profile: Option<Uuid>) -> TargetState {
        let state = self.state();
        let problem = state.problems.get(key).cloned();
        let sees = |shown_to: &HashSet<Uuid>| profile.is_some_and(|p| shown_to.contains(&p));
        let channel_of = |channel: &Option<crate::channels::OnChannel>, session: Option<Uuid>| {
            channel.as_ref().map(|c| targets::TargetChannel {
                id: c.id,
                name: c.name.clone(),
                number: c.number.clone(),
                session,
            })
        };
        if let Some((session, live)) = state.sessions.iter().find(|(_, live)| live.device.key() == key) {
            let playing = match live.state {
                PlayerState::Playing => Playing::Playing,
                PlayerState::Paused => Playing::Paused,
                PlayerState::Buffering => Playing::Buffering,
            };
            let volume = live.volume.map(|level| Volume { level, muted: false });
            // Who may not see what plays may not move it or change its
            // volume either, so sees neither.
            if !sees(&live.shown_to) {
                return TargetState { playing, problem, ..TargetState::default() };
            }
            if live.channel.is_some() {
                return TargetState {
                    playing,
                    title: Some(live.title.clone()),
                    // A group has its own remote. Never advertise its viewer
                    // as a solo channel that another browser can resume.
                    channel: if state.synchronized.contains_key(&live.asked) {
                        None
                    } else {
                        channel_of(&live.channel, Some(*session))
                    },
                    volume,
                    problem,
                    ..TargetState::default()
                };
            }
            return TargetState {
                playing,
                work: Some(live.work),
                title: Some(live.title.clone()),
                position_ms: Some(live.position_ms),
                duration_ms: live.duration_ms,
                volume,
                problem,
                ..TargetState::default()
            };
        }
        if let Some((id, starting)) = state.starting.get(key) {
            if !sees(&starting.shown_to) {
                return TargetState { playing: Playing::Starting, problem, ..TargetState::default() };
            }
            return TargetState {
                playing: Playing::Starting,
                work: starting.channel.is_none().then_some(starting.work),
                title: Some(starting.title.clone()),
                channel: if state.synchronized.contains_key(id) { None } else { channel_of(&starting.channel, None) },
                problem,
                ..TargetState::default()
            };
        }
        TargetState { problem, ..TargetState::default() }
    }

    /// The profile whose channel the device of `key` plays, if a channel
    /// plays there.
    pub(crate) fn channel_caster(&self, key: &str) -> Option<Uuid> {
        let state = self.state();
        state
            .sessions
            .values()
            .find(|live| live.device.key() == key && live.channel.is_some())
            .map(|l| l.caster.profile)
    }

    /// Channel up or down on the device of `key`, from a remote: its
    /// caster's only. With no connection free, the device stays.
    async fn step_from_remote(&self, key: &str, forward: bool, from: Who) -> Result<(), TargetError> {
        if self.channel_caster(key) != Some(from.profile) {
            return Err(TargetError::Said(Refusal::NotAllowed, Text::new("casting.onlyWhoCast")));
        }
        // In the order they were pressed, however long its name takes to read.
        let mut asked = Noted::channel(self, key, from.profile, None, Vec::new());
        let (name, admin) = crate::store::profile_name(&self.inner.db, from.profile)
            .await
            .map_err(|_| TargetError::Said(Refusal::Broken, Text::new("casting.unreadable")))?;
        let who = crate::ChannelCaster { caster: Caster { account: from.account, profile: from.profile }, admin, name };
        let didnt_play = |why| TargetError::Said(Refusal::Failed, said_alone(&CastError::Failed(why)));
        // It can't say where it counts from, as Bosh's own remote does.
        asked.goes_on = true;
        let past = self.counts_from(key, from.profile, forward, asked.id).await;
        match self.step(who, key, forward, past, None, asked).await {
            Ok(_) => Ok(()),
            Err(crate::ChannelError::Cast(CastError::Failed(why))) => Err(didnt_play(why)),
            Err(crate::ChannelError::Cast(err)) => Err(target_error(err)),
            Err(crate::ChannelError::DidntPlay { why, .. }) => Err(didnt_play(why)),
            Err(crate::ChannelError::NoConnectionFree { channel, .. }) => Err(TargetError::Said(
                Refusal::NotNow,
                Text::new("casting.said.noConnectionFor").with("channel", channel.name),
            )),
            Err(crate::ChannelError::NotAllowed) => {
                Err(TargetError::Said(Refusal::NotAllowed, Text::new("casting.said.noLiveTv")))
            }
            Err(crate::ChannelError::Tune(err)) => {
                // Its connection went to another channel as it started: why.
                let why = if let live::tuning::TuneError::Ended(reason) = &err { reason.words() } else { None };
                Err(why.map_or_else(
                    || didnt_play("casting.failed.didntPlay"),
                    |why| TargetError::Said(Refusal::Failed, why),
                ))
            }
            Err(crate::ChannelError::OffAir { .. } | crate::ChannelError::NotMade { .. }) => {
                Err(didnt_play("casting.failed.didntPlay"))
            }
        }
    }

    /// Whether a cast plays or starts on the device of `key` that `profile`
    /// may not see.
    pub(crate) fn hidden_from(&self, key: &str, profile: Uuid) -> bool {
        let state = self.state();
        let playing = state.sessions.values().find(|live| live.device.key() == key).map(|live| &live.shown_to);
        let starting = state.starting.get(key).map(|(_, starting)| &starting.shown_to);
        playing.or(starting).is_some_and(|shown_to| !shown_to.contains(&profile))
    }

    /// Casts `cast` from a remote, or has the title playing there play on
    /// ([`Casting::plays_on`]): answers once it plays or fails, or once
    /// [`TAKEN_WITHIN`] has passed with it starting. A failure no one was
    /// told of (taken, or the remote gone) shows on the device.
    async fn play_on(&self, caster: Caster, cast: Cast) -> Result<(), TargetError> {
        let key = cast.device.clone();
        {
            let mut state = self.state();
            if state.problems.remove(&key).is_some() {
                changed(&state, &key);
            }
        }
        let (tell, mut told) = oneshot::channel();
        // Whoever takes the sender first: the cast, to answer, or Play,
        // giving up on the answer.
        let teller = Arc::new(std::sync::Mutex::new(Some(tell)));
        let (casting, slot, at) = (self.clone(), teller.clone(), key.clone());
        let asked = Noted::title(self, &key, caster.profile, None);
        tokio::spawn(async move {
            let cast = match casting.plays_on(caster, &cast, &asked).await {
                Ok(true) => Ok(()),
                Ok(false) => casting.cast_noted(caster, cast, asked).await.map(|_| ()),
                Err(err) => Err(err),
            };
            let tell = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            let unheard = match tell {
                Some(tell) => tell.send(cast).err(),
                None => Some(cast),
            };
            if let Some(Err(err)) = unheard {
                casting.problem(&at, &err);
            }
        });
        let answer = match tokio::time::timeout(TAKEN_WITHIN, &mut told).await {
            Ok(answer) => answer,
            Err(_) => {
                let taken = teller.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                if taken.is_some() {
                    // Taken: what becomes of it shows on the device.
                    return Ok(());
                }
                // It answered meanwhile.
                told.await
            }
        };
        match answer {
            Ok(played) => played.map_err(target_error),
            Err(_) => Err(TargetError::Said(Refusal::Failed, said(&CastError::Failed("casting.failed.stopped")))),
        }
    }

    /// Shows why a cast to the device of `key`, already answered for,
    /// didn't play. A cast that gave way to a newer one, or that its caster
    /// stopped, isn't a problem.
    pub(crate) fn problem(&self, key: &str, err: &CastError) {
        if matches!(err, CastError::Superseded | CastError::Stopped) {
            return;
        }
        let mut state = self.state();
        if state.problems.len() < KNOWN_AT_MOST || state.problems.contains_key(key) {
            state.problems.insert(key.to_owned(), said_alone(err));
            changed(&state, key);
        }
    }

    /// The device key of `id`: a device's id as a target of the device
    /// menu, or its key itself.
    pub fn device_key(&self, id: &str) -> String {
        let Ok(target) = id.parse::<Uuid>() else { return id.to_owned() };
        let state = self.state();
        state.registered.keys().find(|key| target_id(key) == target).cloned().unwrap_or_else(|| id.to_owned())
    }

    /// Sends `control` from `from` to the cast playing on the device of
    /// `key`. A profile that may not see what plays may pause, resume or
    /// stop it, but not move it or change its volume.
    async fn control_device(&self, key: &str, control: Control, from: Who) -> Result<(), TargetError> {
        let session = {
            let state = self.state();
            state
                .sessions
                .iter()
                .find(|(_, live)| live.device.key() == key)
                .map(|(id, live)| (*id, live.shown_to.contains(&from.profile)))
        };
        let (session, sees) =
            session.ok_or_else(|| TargetError::Said(Refusal::NotNow, Text::new("casting.nothingPlays")))?;
        if !sees && matches!(control, Control::Seek(_) | Control::Volume(_)) {
            return Err(TargetError::Said(Refusal::NotAllowed, Text::new("casting.onlyWhoSees")));
        }
        self.control(session, control).await.map_err(target_error)
    }

    /// Lists the devices the cast menu lists as targets, and only those:
    /// none while casting is off or no device can reach the server.
    pub(crate) async fn sync_targets(&self) {
        let Some(targets) = self.inner.targets.get() else { return };
        let read_at = self.state().home_read;
        let home = crate::store::home_accounts(&self.inner.db).await;
        let on = self.state().casting == Some(true) && self.inner.listening.reachable();
        let now = self.now();
        let mut state = self.state();
        if let Ok(home) = home {
            set_home(&mut state, read_at, home);
        }
        let mut listed: Vec<Found> = if on { state.kept.listed(now) } else { Vec::new() };
        // A device a cast plays or starts on stays, however long since a
        // look: as it was listed, if it is, so it isn't listed again.
        let busy: Vec<Found> = if on {
            let playing = state.sessions.values().map(|live| live.device.clone());
            playing.chain(state.starting.values().map(|(_, starting)| starting.device.clone())).collect()
        } else {
            Vec::new()
        };
        let mut kept_busy = HashSet::new();
        for device in busy {
            let key = device.key();
            // The busy device stands for the one TV however else it's found.
            listed.retain(|d| d.key() == key || !same_device(d, &device));
            if state.registered.contains_key(&key) {
                kept_busy.insert(key);
            } else if !listed.iter().any(|d| d.key() == key) {
                listed.push(device);
            }
        }
        // A device that changed is listed again, under the same id.
        state
            .registered
            .retain(|key, (found, _)| kept_busy.contains(key) || listed.iter().any(|d| d.key() == *key && d == found));
        for found in listed {
            let key = found.key();
            if state.registered.contains_key(&key) {
                continue;
            }
            let target = CastTarget { casting: Arc::downgrade(&self.inner), key: key.clone(), found: found.clone() };
            let registration = targets.add(target_id(&key), Arc::new(target));
            state.registered.insert(key, (found, registration));
        }
    }
}

/// Whether `a` and `b` are one device found two ways (by a look and by
/// its address, say).
fn same_device(a: &Found, b: &Found) -> bool {
    a.protocol == b.protocol && a.address.ip() == b.address.ip()
}

/// Keeps the household's accounts as read when `home_read` was
/// `read_at`, unless a change of them was noted since (a read that began
/// before it may be from before it): then the read that change began
/// stands. Tells remotes of every device listed when they changed, as who
/// reaches each did.
pub(crate) fn set_home(state: &mut State, read_at: u64, home: Vec<Uuid>) {
    if state.home_read != read_at {
        return;
    }
    let home: HashSet<Uuid> = home.into_iter().collect();
    if home == state.home {
        return;
    }
    state.home = home;
    for (_, registration) in state.registered.values() {
        registration.changed();
    }
}

/// Tells remotes the device of `key` changed, if it's listed.
pub(crate) fn changed(state: &State, key: &str) {
    if let Some((_, registration)) = state.registered.get(key) {
        registration.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devices_id_is_its_own_and_stays() {
        assert_eq!(target_id("cast:9f8e"), target_id("cast:9f8e"));
        assert_ne!(target_id("cast:9f8e"), target_id("airplay:9f8e"));
    }
}
