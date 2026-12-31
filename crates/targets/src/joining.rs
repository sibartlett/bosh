//! Internal player API. The protocol adapter authenticates each request,
//! keeps the socket's channel private and drops its receiver on disconnect.
//! A notification carries no title or ticket. Read the plan again with the
//! current credentials before sending anything to the player.

use super::{Command, SyncPlan, SyncReading, Who};
use std::pin::Pin;
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Clone)]
pub struct Connection {
    pub who: Who,
    pub sign_in: Uuid,
    pub device: Uuid,
    /// Extra time to load the first frame before a running play reaches it.
    pub extra_prepare_ms: u8,
    /// Measured decoder delay for a known application resuming a held frame.
    pub resume_ms: u8,
    pub changed: watch::Sender<()>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: Uuid,
    pub name: String,
    pub work: Uuid,
    pub position_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    pub id: Uuid,
    pub offer: Uuid,
}

pub struct Current {
    /// Unique even if the same title plays twice.
    pub entry: Uuid,
    /// Private to the adapter. Open with Playback::play_synchronized.
    pub plan: SyncPlan,
    pub confirmed: bool,
    pub suspended: bool,
    pub group_mode: super::SyncMode,
    pub ready: bool,
    pub media: Option<Uuid>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotFound,
    Changed,
    Unavailable,
}

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

/// Players with sparse progress and no rate control. Only a measurement
/// carries a sample time. A progress report can confirm movement, never sync.
pub enum Feedback {
    Ping(i64),
    Suspend(bool),
    Loaded,
    Ready { at: Option<i64>, position: i64, playing: bool },
    Buffering { at: i64 },
    Progress { position: i64, paused: bool },
    Stopped { media: Uuid, position: Option<i64> },
}

pub trait Joining: Send + Sync {
    fn list<'a>(&'a self, caller: &'a Connection) -> Answer<'a, Vec<Offer>>;
    fn join<'a>(&'a self, caller: &'a Connection, offer: Uuid) -> Answer<'a, Membership>;
    fn current<'a>(&'a self, caller: &'a Connection, member: Membership) -> Answer<'a, Current>;
    fn report<'a>(&'a self, caller: &'a Connection, member: Membership, reading: SyncReading) -> Answer<'a, ()>;
    fn feedback<'a>(
        &'a self,
        caller: &'a Connection,
        member: Membership,
        plan: &'a Current,
        report: Feedback,
    ) -> Answer<'a, ()>;
    fn control<'a>(
        &'a self,
        caller: &'a Connection,
        member: Membership,
        entry: Uuid,
        command: Command,
    ) -> Answer<'a, ()>;
    fn leave(&self, caller: &Connection, member: Membership);
}
