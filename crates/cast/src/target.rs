//! Cast devices as targets of the shared device menu (casting.md#targets).
//! The menu, its targets layer and remote control are being built apart
//! (api.md#remote-control); until they join, a cast device is a [`Target`]
//! of this small interface, which maps onto theirs: what it is, what it
//! plays, and the commands it takes.

use std::future::Future;
use std::pin::Pin;

use crate::devices::Protocol;
use crate::player::State;
use crate::{CastError, Casting, Device};

/// A command to what a device plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Play,
    Pause,
    /// To this place, in milliseconds.
    Seek(i64),
    Stop,
    /// The device's own volume, 0 to 100: Google Cast devices only.
    Volume(u8),
}

/// What a target plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetState {
    Idle,
    Casting { session: uuid::Uuid, state: State, position_ms: i64 },
}

/// A device the menu offers.
pub trait Target: Send + Sync {
    /// Its id among the menu's targets: its protocol's prefix, then its own.
    fn id(&self) -> String;
    fn name(&self) -> &str;
    /// `cast` or `airplay`.
    fn kind(&self) -> &'static str;
    /// The commands it takes.
    fn controls(&self) -> &'static [&'static str];
    fn state(&self) -> TargetState;
    fn send(&self, command: Command) -> Pin<Box<dyn Future<Output = Result<(), CastError>> + Send + '_>>;
}

/// A cast device as a target.
pub struct CastTarget {
    casting: Casting,
    pub device: Device,
}

impl CastTarget {
    pub(crate) fn new(casting: Casting, device: Device) -> Self {
        Self { casting, device }
    }

    /// The cast playing on it: its session and caster's account.
    fn playing(&self) -> Option<(uuid::Uuid, uuid::Uuid, State, i64)> {
        let key = self.device.found.key();
        let state = self.casting.state();
        state
            .sessions
            .iter()
            .find(|(_, live)| live.device.key() == key)
            .map(|(id, live)| (*id, live.caster.account, live.state, live.position_ms))
    }
}

impl Target for CastTarget {
    fn id(&self) -> String {
        self.device.found.key()
    }

    fn name(&self) -> &str {
        &self.device.found.name
    }

    fn kind(&self) -> &'static str {
        self.device.found.protocol.word()
    }

    fn controls(&self) -> &'static [&'static str] {
        match self.device.found.protocol {
            Protocol::Cast => &["play", "pause", "seek", "stop", "volume"],
            // An AirPlay device keeps its volume to itself.
            Protocol::AirPlay => &["play", "pause", "seek", "stop"],
        }
    }

    fn state(&self) -> TargetState {
        match self.playing() {
            Some((session, _, state, position_ms)) => TargetState::Casting { session, state, position_ms },
            None => TargetState::Idle,
        }
    }

    fn send(&self, command: Command) -> Pin<Box<dyn Future<Output = Result<(), CastError>> + Send + '_>> {
        Box::pin(async move {
            let (session, account, _, _) = self.playing().ok_or(CastError::NotFound)?;
            self.casting.command(account, session, command).await
        })
    }
}
