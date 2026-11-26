//! Cast devices as playback targets (casting.md#targets): each device the
//! cast menu lists is a [`targets::Target`] of the shared device menu,
//! beside the account's own players, and takes its commands.
//!
//! - **Who reaches it**: the household's profiles (until accounts can be
//!   marked home, the owner's account's); anyone else never sees it.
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
    Capability, Command, Description, Playing, Reach, Sent, Target, TargetError, TargetKind, TargetState, Volume, Who,
};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::casts::{Cast, Control};
use crate::devices::{Found, Protocol};
use crate::player::State as PlayerState;
use crate::{CastError, Caster, Casting, Inner, KNOWN_AT_MOST, State};

/// How long Play waits for a cast before it answers that the device took
/// it: under the web client's 10 seconds for an answer.
pub const TAKEN_WITHIN: Duration = Duration::from_secs(8);

/// A device's id among the targets: the same for the same device, so a
/// menu's choice stays across looks and restarts.
pub(crate) fn target_id(key: &str) -> Uuid {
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
        Description { name: targets::cut(self.found.name.clone()), kind, can, profile: None, device: None }
    }

    fn state(&self) -> TargetState {
        self.casting().map(|c| c.target_state(&self.key, None)).unwrap_or_default()
    }

    fn state_for(&self, who: &Who) -> TargetState {
        self.casting().map(|c| c.target_state(&self.key, Some(who.profile))).unwrap_or_default()
    }

    fn reach(&self, who: &Who) -> Reach {
        match self.casting() {
            Some(casting) if casting.state().owners.contains(&who.account) => Reach::Yes,
            _ => Reach::Never,
        }
    }

    fn send(&self, command: Command, from: Who) -> Sent<'_> {
        Box::pin(async move {
            let casting = self.casting().ok_or(TargetError::Gone)?;
            let caster = Caster { account: from.account, profile: from.profile };
            match command {
                Command::Play { work, start_ms, copy, audio, subtitles, .. } => {
                    let subtitles = match subtitles {
                        None => SubtitlesAsked::Unasked,
                        Some(None) => SubtitlesAsked::Off,
                        Some(Some(track)) => SubtitlesAsked::Track(track),
                    };
                    let cast = Cast { device: self.key.clone(), work, start_ms, copy, audio, subtitles };
                    casting.play_on(caster, cast).await
                }
                Command::Pause => casting.control_device(&self.key, Control::Pause, from).await,
                Command::Resume => casting.control_device(&self.key, Control::Play, from).await,
                Command::Seek { position_ms } => {
                    casting.control_device(&self.key, Control::Seek(position_ms), from).await
                }
                Command::Stop => casting.control_device(&self.key, Control::Stop, from).await,
                // Setting a level unmutes it.
                Command::Volume { level: Some(level), muted: None | Some(false) } => {
                    casting.control_device(&self.key, Control::Volume(level), from).await
                }
                Command::Volume { .. } => {
                    Err(TargetError::Failed("That device can't be muted from here: set its volume instead.".into()))
                }
                other => Err(TargetError::NotSupported(other.needs())),
            }
        })
    }
}

/// What a cast's failure is, for a remote.
pub(crate) fn target_error(err: CastError) -> TargetError {
    match err {
        CastError::NotCastable => TargetError::NotPlayable,
        CastError::PairingNeeded => TargetError::PairingNeeded,
        CastError::Unreachable => TargetError::Unreachable,
        CastError::KeepsVolume => TargetError::NotSupported(Capability::Volume),
        other => TargetError::Failed(said(&other)),
    }
}

/// A cast's failure, for people.
pub(crate) fn said(err: &CastError) -> String {
    match err {
        CastError::NotFound => "Bosh can't find that device or title now.".into(),
        CastError::NotCastable => "That device doesn't play this.".into(),
        CastError::PairingNeeded => "That device wants a PIN first.".into(),
        CastError::Unreachable => "That device can't reach Bosh, which listens only on its own computer.".into(),
        CastError::Failed(why) => format!("It didn't play: {why}."),
        CastError::TooMany(_) => "Too many tries: wait a moment, then try again.".into(),
        CastError::KeepsVolume => "That device keeps its volume to itself.".into(),
        CastError::WrongPin | CastError::Invalid(_) => "That didn't work. Try again.".into(),
        CastError::Store(_) => "Bosh couldn't read what it keeps. Try again.".into(),
    }
}

impl Casting {
    /// What the device of `key` plays, as `profile` may see it: the work
    /// only where the profile may see it (`None`: no one's view).
    pub(crate) fn target_state(&self, key: &str, profile: Option<Uuid>) -> TargetState {
        let state = self.state();
        let problem = state.problems.get(key).cloned();
        let sees = |shown_to: &HashSet<Uuid>| profile.is_some_and(|p| shown_to.contains(&p));
        if let Some(live) = state.sessions.values().find(|live| live.device.key() == key) {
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
        if let Some((_, starting)) = state.starting.get(key) {
            if !sees(&starting.shown_to) {
                return TargetState { playing: Playing::Starting, problem, ..TargetState::default() };
            }
            return TargetState {
                playing: Playing::Starting,
                work: Some(starting.work),
                title: Some(starting.title.clone()),
                problem,
                ..TargetState::default()
            };
        }
        TargetState { problem, ..TargetState::default() }
    }

    /// Casts `cast` from a remote: answers once it plays or fails, or once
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
        tokio::spawn(async move {
            let cast = casting.cast(caster, cast).await;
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
            Ok(Ok(_)) => Ok(()),
            Ok(Err(err)) => Err(target_error(err)),
            Err(_) => Err(TargetError::Failed("It didn't play: it stopped.".into())),
        }
    }

    /// Shows why a cast to the device of `key`, already answered for,
    /// didn't play. A cast that gave way to a newer one isn't a problem.
    fn problem(&self, key: &str, err: &CastError) {
        if matches!(err, CastError::Failed("a newer cast to the device took its place")) {
            return;
        }
        let mut state = self.state();
        if state.problems.len() < KNOWN_AT_MOST || state.problems.contains_key(key) {
            state.problems.insert(key.to_owned(), said(err));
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
        let (session, sees) = session.ok_or_else(|| TargetError::Failed("Nothing plays there now.".into()))?;
        if !sees && matches!(control, Control::Seek(_) | Control::Volume(_)) {
            return Err(TargetError::Failed(
                "Only who may see what plays there can move it or change its volume.".into(),
            ));
        }
        self.control(session, control).await.map_err(target_error)
    }

    /// Lists the devices the cast menu lists as targets, and only those:
    /// none while casting is off or no device can reach the server.
    pub(crate) async fn sync_targets(&self) {
        let Some(targets) = self.inner.targets.get() else { return };
        let owners = crate::store::owners(&self.inner.db).await;
        let on = self.state().casting == Some(true) && self.inner.listening.reachable();
        let now = self.now();
        let mut state = self.state();
        if let Ok(owners) = owners {
            state.owners = owners.into_iter().collect();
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
