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
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotFound,
    Changed,
    Unavailable,
}

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

pub trait Joining: Send + Sync {
    fn list<'a>(&'a self, caller: &'a Connection) -> Answer<'a, Vec<Offer>>;
    fn join<'a>(&'a self, caller: &'a Connection, offer: Uuid) -> Answer<'a, Membership>;
    fn current<'a>(&'a self, caller: &'a Connection, member: Membership) -> Answer<'a, Current>;
    fn report<'a>(&'a self, caller: &'a Connection, member: Membership, reading: SyncReading) -> Answer<'a, ()>;
    fn control<'a>(
        &'a self,
        caller: &'a Connection,
        member: Membership,
        entry: Uuid,
        command: Command,
    ) -> Answer<'a, ()>;
    fn leave(&self, caller: &Connection, member: Membership);
}
