//! The connection that agreed to follow the server clock. Unlike a
//! normal remote command, a plan stays with the chosen tab even if a
//! different tab gets focus. A slow reader needs only the latest plan.

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Clone)]
pub struct LiveBrowser {
    pub height: Option<u32>,
    pub address: Option<std::net::IpAddr>,
    pub path_home: Option<bool>,
    pub sign_in: Option<Uuid>,
}

#[derive(Clone)]
pub struct SyncLink {
    /// Only a browser able to translate a rolling window to media time.
    pub live: Option<LiveBrowser>,
    pub device: Uuid,
    pub plans: watch::Sender<Option<SyncPlan>>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    Prepare,
    Pause,
    Play,
    Stop,
    /// The next work isn't available. No work or ticket accompanies this.
    Unavailable,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    Waiting,
    CatchingUp,
    InSync,
}

/// Private media and the current playlist origin. Retain the origin
/// actually loaded until the item is replaced, even as the window moves.
#[derive(Debug, Clone, Serialize, ToSchema, PartialEq, Eq)]
pub struct LivePlan {
    pub channel: Uuid,
    pub name: String,
    pub number: Option<String>,
    pub playback: Uuid,
    pub stream: String,
    pub first: u64,
    pub origin_ms: i64,
    pub start_ms: i64,
    pub edge_ms: i64,
}

/// A complete instruction. Seek only on a new revision, not on a
/// status or speed change. All times use the server's monotonic clock.
#[derive(Debug, Clone, Serialize, ToSchema, PartialEq, Eq)]
pub struct SyncPlan {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<LivePlan>,
    /// Keep this existing stream when accepting the ticket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached: Option<Uuid>,
    /// Retire the matching ticket and keep its stream playing locally.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub release: bool,
    pub session: Uuid,
    pub revision: u64,
    pub mode: SyncMode,
    pub work: Option<Uuid>,
    /// Private to this player. Send it as `sync_ticket` on its play request.
    pub ticket: Option<Uuid>,
    pub position_ms: i64,
    pub at_ms: i64,
    /// 1000 is normal speed. Apply until the next plan.
    pub rate_per_mille: i32,
    pub status: SyncStatus,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    Ready,
    Playing,
    Buffering,
    Failed,
    Ended,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SyncReading {
    pub ticket: Uuid,
    pub session: Uuid,
    pub revision: u64,
    /// This player's media session. May be absent on failure to load.
    pub playback: Option<Uuid>,
    pub state: SyncState,
    pub at_ms: i64,
    pub position_ms: i64,
    pub delay_ms: Option<u32>,
    pub rate_per_mille: Option<i32>,
}
