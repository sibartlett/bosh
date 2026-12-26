//! What tuning is asked with and answers: who watches what on which
//! device, a session as its player and Activity see it, why one ended, and
//! why a channel can't be watched.

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use i18n::Text;
use playback::quality::QualityId;
use playback::{Client, PlayState, StopNote};
use uuid::Uuid;

use super::{Bounds, ChannelRow, Now};
use crate::Seeing;

/// Who watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub account: Uuid,
    pub profile: Uuid,
    pub admin: bool,
    /// The profile's name, for whoever it takes a connection from.
    pub name: String,
}

/// What a device plays, for choosing how a channel is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plays {
    /// It plays MPEG-TS as it comes.
    pub ts: bool,
    /// The codecs it plays, by FFmpeg's names (`h264`, `aac`).
    pub video: Vec<String>,
    pub audio: Vec<String>,
    /// The most lines its screen shows.
    pub max_height: Option<u32>,
    /// What its network carries, kbit/s, where that's known: the network's
    /// memory away from home, or what a Jellyfin app says it streams at
    /// most.
    pub max_kbps: Option<u32>,
}

impl Plays {
    /// The most lines a feed chosen for it should have: no more than its
    /// screen shows, nor than its network carries at the fixed qualities'
    /// bitrates (playback.md#quality), 480 where it carries less than
    /// all of them.
    pub(super) fn fits_lines(&self) -> Option<u32> {
        let carried = self
            .max_kbps
            .map(|kbps| QualityId::ALL.iter().filter(|q| q.kbps() <= kbps).map(|q| q.lines()).max().unwrap_or(480));
        [self.max_height, carried].into_iter().flatten().min()
    }
}

/// What of a channel the device doesn't play as it comes, by FFmpeg's
/// names (`eac3`): nothing known where the device takes no raw stream or
/// the channel's codecs haven't come yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unplayed {
    pub video: Option<&'static str>,
    pub audio: Option<&'static str>,
}

impl Unplayed {
    pub(super) fn of(plays: &Plays, codecs: Option<live_api::ts::Codecs>) -> Self {
        let Some(codecs) = codecs.filter(|_| plays.ts) else {
            return Self::default();
        };
        let unplayed = |codec: Option<&'static str>, plays: &[String]| codec.filter(|c| !plays.iter().any(|p| p == c));
        Self { video: unplayed(codecs.video, &plays.video), audio: unplayed(codecs.audio, &plays.audio) }
    }
}

/// Asking to watch a channel.
#[derive(Debug, Clone)]
pub struct Watch {
    pub viewer: Viewer,
    pub channel: Uuid,
    /// The device: one thing plays on it at a time.
    pub device: Uuid,
    pub client: Client,
    pub address: Option<IpAddr>,
    /// The small player (live.md#the-small-player).
    pub small: bool,
    pub plays: Plays,
    /// A connection to take over, from [`TuneError::NoConnectionFree`].
    pub take_over: Option<Uuid>,
    /// A session of the same profile's this one takes the place of: a cast
    /// changing channel, or a channel moving to a device. Its connection
    /// counts as free when only it holds it, and it goes on until the
    /// caller ends it with [`super::Tuning::replaced`], once this one plays. Where
    /// its connection had to be let go for this one, it ends as this one
    /// starts: it can't go on.
    pub replaces: Option<Uuid>,
    /// The profile's streams at once (accounts.md#limits), which this
    /// session counts against with its other live sessions and its plays
    /// ([`super::Tuning::set_plays`]); `None` where the caller counted them
    /// itself.
    pub streams: Option<usize>,
    /// The profile's sessions and plays not counted against its streams:
    /// those the caller ends as this one plays (a cast's moving to its
    /// device), which don't end before, though on the same device.
    pub uncounted: Vec<Uuid>,
    /// Its place among the changes of channel on the device, from
    /// [`super::Tuning::asks`], where it was asked for before now; `None`
    /// takes the next.
    pub asked: Option<u64>,
}

/// What a profile sees of Live TV now, for ending sessions it may no
/// longer watch: the profiles' limits, but in tests.
pub trait Allowed: Send + Sync + 'static {
    /// `profile`'s groups now, as the household has its role now;
    /// `Ok(None)` when it may no longer watch Live TV. An error leaves its
    /// sessions playing: a limit that can't be read isn't one revoked.
    fn seeing<'a>(&'a self, profile: Uuid)
    -> Pin<Box<dyn Future<Output = Result<Option<Seeing>, String>> + Send + 'a>>;
}

/// How a session's channel is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The raw MPEG-TS, from the buffer.
    Ts,
    /// HLS, the transcoder's, made from the buffer.
    Hls,
}

/// A session started.
#[derive(Debug, Clone)]
pub struct Watching {
    pub session: Uuid,
    /// The stream's key: whoever holds it reads the stream.
    pub key: String,
    pub delivery: Delivery,
    /// Whether HLS can be had, as the fallback of a raw stream.
    pub hls: bool,
    pub channel: ChannelRow,
    /// The feed is H.264 and AAC, as its PMT says: HLS made of it copies
    /// them rather than converting. False while that isn't known.
    pub h264_aac: bool,
}

/// A session as its player sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub session: Uuid,
    pub channel: ChannelRow,
    pub delivery: Delivery,
    pub state: PlayState,
    /// How far behind live it plays, in milliseconds.
    pub behind_ms: u64,
    /// What the buffer holds.
    pub bounds: Bounds,
    pub now: Option<Now>,
    /// Its feed failed and the next is being tried.
    pub failing_over: bool,
    /// The provider sends now.
    pub connected: bool,
}

/// What a player reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub state: PlayState,
    /// How far behind live it plays, in milliseconds: what it paused.
    pub behind_ms: Option<u64>,
    /// It plays in the small player (live.md#the-small-player), or no
    /// longer does; `None` leaves it as it was.
    pub small: Option<bool>,
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// Its viewer stopped it.
    Left,
    /// Its player went quiet.
    Gone,
    /// Someone took its connection over (live.md#taking-over-among-local-viewers):
    /// their profile's name, its id, and the device they took it on, with
    /// the provider whose connections were all in use and its limit. `channel`
    /// is what they watch, `None` where the profile told doesn't see it.
    TakenOver { by: String, by_profile: Uuid, channel: Option<String>, device: String, provider: String, limit: u32 },
    /// An administrator stopped it in Activity.
    Stopped(StopNote),
    /// Every feed of its channel failed.
    Offline,
    /// Something else started on its device.
    Replaced,
    /// A recording took its connection, of `channel`, as above.
    Recording { channel: Option<String> },
    /// Its viewer may no longer watch the channel.
    NotAllowed,
}

impl EndReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Gone => "gone",
            Self::TakenOver { .. } => "taken_over",
            Self::Stopped(_) => "stopped",
            Self::Offline => "offline",
            Self::Replaced => "replaced",
            Self::Recording { .. } => "recording",
            Self::NotAllowed => "not_allowed",
        }
    }

    /// Why, for the viewer it ended for; none where their own player knows,
    /// and for a stop in Activity, which has words of its own.
    pub fn words(&self) -> Option<Text> {
        Some(match self {
            Self::TakenOver { by, channel: Some(channel), .. } => {
                Text::new("liveTv.ended.takenOver").with("by", by).with("channel", channel)
            }
            Self::TakenOver { by, channel: None, .. } => Text::new("liveTv.ended.takenOverUnnamed").with("by", by),
            Self::Recording { channel: Some(channel) } => Text::new("liveTv.ended.recording").with("channel", channel),
            Self::Recording { channel: None } => Text::new("liveTv.ended.recordingUnnamed"),
            Self::Offline => Text::new("liveTv.ended.offline"),
            Self::NotAllowed => Text::new("liveTv.ended.notAllowed"),
            Self::Stopped(_) | Self::Left | Self::Gone | Self::Replaced => return None,
        })
    }
}

/// A session ended, for its viewer's events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    pub session: Uuid,
    pub profile: Uuid,
    pub reason: EndReason,
}

/// A connection in use, as "No connection free" says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Busy {
    /// The connection: what [`Watch::take_over`] names.
    pub connection: Uuid,
    pub provider: String,
    pub channel: ChannelRow,
    pub recording: bool,
    pub viewers: Vec<BusyViewer>,
    /// Whether the one asking may take it over.
    pub can_take_over: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyViewer {
    pub account: Uuid,
    pub profile: Uuid,
    pub name: String,
    pub admin: bool,
    /// What it's watched on, as it was named when it started: a device of
    /// the account's own has the name it has now in its record.
    pub client: playback::Client,
    pub small: bool,
    /// Their channel is still starting: nothing plays yet.
    pub starting: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TuneError {
    #[error("there's no such channel")]
    NotFound,
    /// No feed of the channel plays.
    #[error("the channel is offline")]
    Offline,
    #[error("no connection is free")]
    NoConnectionFree(Vec<Busy>),
    /// The profile plays as many streams as its limit lets it: these, its
    /// live sessions and plays.
    #[error("the profile's streams are in use")]
    StreamsLimit(Vec<Uuid>),
    /// The connection asked for can't be taken over by them.
    #[error("that connection can't be taken over")]
    NotYours,
    /// The device plays no raw stream, and there's no transcoder for HLS:
    /// the channel's codecs it doesn't play, where they're known.
    #[error("there's no transcoder to send the channel")]
    NoTranscoder(Unplayed),
    /// The device plays the channel as HLS, which the transcoder couldn't
    /// make: why.
    #[error("the transcoder can't make the channel's HLS: {0}")]
    NotConverted(String),
    /// It ended as it started, as its session would have: its connection
    /// went to another channel, or a later change of channel on the device
    /// played first.
    #[error("the channel ended as it started")]
    Ended(EndReason),
    #[error(transparent)]
    Live(#[from] crate::LiveError),
    #[error("the pause buffer: {0}")]
    Io(#[from] std::io::Error),
}

/// A session's end, as a request for it answers.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Gone {
    #[error("there's no such session")]
    NotFound,
    #[error("the session ended")]
    Ended(EndReason),
}

/// A live session, as Activity shows it.
#[derive(Debug, Clone)]
pub struct LiveSession {
    pub id: Uuid,
    pub profile: Uuid,
    pub channel: ChannelRow,
    pub now: Option<Now>,
    pub client: Client,
    pub state: PlayState,
    pub started_ms: i64,
    pub address: Option<IpAddr>,
    pub delivery: Delivery,
    pub small: bool,
    pub behind_ms: u64,
    /// The moment it plays, in ms since 1970: now, less how far behind.
    pub at_ms: i64,
    /// What the provider sends, kbit/s.
    pub kbps: Option<u32>,
}
