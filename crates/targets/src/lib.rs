//! Playback targets ([api.md](../../../specs/api.md#remote-control),
//! [casting.md](../../../specs/casting.md#targets)): everything a remote can
//! play on and control, as one model with one interface.
//!
//! A **target** has an id, a name, a [kind](TargetKind), what it
//! [can](Capability) be told to do, and its [state](TargetState): what plays,
//! where, paused or not, its tracks and volume. Every target takes the same
//! [commands](Command) through [`Target::send`].
//!
//! The targets are the server's own players: the web client, open
//! somewhere, announcing itself on the remote socket (`api`'s `remote`
//! module implements [`Target`] for it); and the network's cast devices
//! (the `cast` crate's): each device listed registers itself with
//! [`Targets::add`], calls [`Targets::changed`] when its state moves, and
//! drops its [`Registration`] when it's no longer listed; and Jellyfin apps
//! (the `jellyfin` crate's): an app that said it takes media control, while
//! its `/socket` is open, as a player of its sign-in's account and profile
//! (jellyfin.md#sessions-and-remote-control).
//!
//! **A browser's tabs** ([`Target::browser`]) are one target, listed under
//! the browser's id: what it plays is its tab's that plays, else the one
//! focused last's, and commands go to that tab.
//!
//! **Who reaches what** is each target's own rule ([`Target::reach`]), and
//! [`Targets`] enforces it for every listing and every command:
//!
//! - a player is listed to its own account only, never another's;
//! - a command reaches a player on the sender's own profile; another
//!   profile's player is listed but refused ([`TargetError::OtherProfile`])
//!   until switching profile lands with phase 1b
//!   (accounts.md#switching-profile);
//! - a cast device is the household's (casting.md#who-may-cast): the casting
//!   crate decides who sees it.
//!
//! **Progress** isn't this crate's: a target plays through playback's
//! sessions (the server's own player asks to play with its own session, a
//! cast is a playback session of the caster's profile), so the place and
//! watched state are kept by the session's reports, as for anything else.

pub mod joining;
mod synchronized;
pub use synchronized::{LiveBrowser, LivePlan, SyncLink, SyncMode, SyncPlan, SyncReading, SyncState, SyncStatus};

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use utoipa::ToSchema;
use uuid::Uuid;

/// The longest name, title or track label kept, in characters: longer
/// ones are cut.
pub const TEXT_AT_MOST: usize = 200;
/// The most tracks of a kind a state lists: more are left out.
pub const TRACKS_AT_MOST: usize = 64;
/// The most titles a Play carries to follow the one it plays: more are left
/// out. As many as one change adds to a queue.
pub const THEN_AT_MOST: usize = 100;
/// How many changes a listener may fall behind before it's told it lagged
/// (and lists again).
const CHANGES_KEPT: usize = 256;

/// Who is asking: a profile of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Who {
    pub account: Uuid,
    pub profile: Uuid,
}

/// What a target is. More kinds may come: a client ignores a kind it
/// doesn't know.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// One of the server's own players: the web client open in a browser,
    /// and the native apps later.
    Player,
    /// A Google Cast device the server casts to.
    GoogleCast,
    /// An AirPlay device the server casts to.
    Airplay,
    /// An app built for Jellyfin (Swiftfin, Moonfin), signed in to the
    /// Jellyfin-compatible API: a player of its sign-in's profile.
    JellyfinApp,
}

/// What a target can be told to do.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Play a work ([`Command::Play`]).
    Play,
    /// Pause and resume what plays.
    Pause,
    /// Move within what plays.
    Seek,
    /// Move to what comes next.
    Next,
    /// Move back to what came before.
    Previous,
    /// Change the audio or subtitles.
    Tracks,
    /// Stop what plays.
    Stop,
    /// Change the volume, or mute.
    Volume,
}

/// Where a target's playing is.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Playing {
    /// Nothing plays.
    #[default]
    Idle,
    /// Asked to play, not playing yet.
    Starting,
    Playing,
    Paused,
    /// Playing, waiting for the stream.
    Buffering,
}

/// A target's volume.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    /// 0 to 100.
    pub level: u8,
    pub muted: bool,
}

/// An audio or subtitle track a target can be told to play.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// Its stream index, as playing names it.
    pub id: i64,
    /// As the target shows it: "English · 5.1".
    pub label: String,
}

/// A Live TV channel a target plays, in place of a work: a cast device's.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct TargetChannel {
    pub id: Uuid,
    pub name: String,
    pub number: Option<String>,
    /// The live session it plays as, once it plays, so its caster's remote
    /// can still ask for it and end it without the remote socket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Uuid>,
}

/// What a target plays now, as it last said.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
pub struct TargetState {
    #[serde(default)]
    pub playing: Playing,
    /// The work playing; left out when nothing does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<Uuid>,
    /// Its title, as the target shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The Live TV channel playing, in place of a work: a cast device's,
    /// which plays from live, with no place, pause or seek.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<TargetChannel>,
    /// Where it is, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<i64>,
    /// How long it is, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    /// Left out where the target keeps its volume to itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<Volume>,
    /// The audio track playing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<i64>,
    /// The subtitles showing; left out for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<i64>,
    /// The audio tracks it can be told to play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_tracks: Vec<Track>,
    /// The subtitle tracks it can be told to show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitle_tracks: Vec<Track>,
    /// Why the last thing it was asked to play didn't play, in the
    /// server's words: a cast device that failed after it took the command.
    /// Only the server sets it, and the API writes it, in its reader's
    /// language, beside the state.
    #[serde(skip)]
    pub problem: Option<i18n::Text>,
}

impl TargetState {
    /// The state within the crate's limits: text cut to [`TEXT_AT_MOST`],
    /// lists to [`TRACKS_AT_MOST`], times not below zero, the volume to
    /// 100; a state that names no work has nothing of one.
    pub fn bounded(mut self) -> Self {
        let problem = self.problem.take();
        if (self.work.is_none() && self.channel.is_none()) || self.playing == Playing::Idle {
            return Self {
                playing: Playing::Idle,
                volume: self.volume.map(Volume::bounded),
                problem,
                ..Self::default()
            };
        }
        self.problem = problem;
        self.title = self.title.map(cut);
        if let Some(channel) = &mut self.channel {
            channel.name = cut(std::mem::take(&mut channel.name));
            channel.number = channel.number.take().map(cut);
        }
        self.position_ms = self.position_ms.map(|ms| ms.max(0));
        self.duration_ms = self.duration_ms.map(|ms| ms.max(0));
        self.volume = self.volume.map(Volume::bounded);
        for tracks in [&mut self.audio_tracks, &mut self.subtitle_tracks] {
            tracks.truncate(TRACKS_AT_MOST);
            for track in tracks.iter_mut() {
                track.label = cut(std::mem::take(&mut track.label));
            }
        }
        self
    }
}

impl Volume {
    fn bounded(self) -> Self {
        Self { level: self.level.min(100), muted: self.muted }
    }
}

/// `text` cut to [`TEXT_AT_MOST`] characters, with no control characters.
pub fn cut(text: String) -> String {
    if text.chars().count() <= TEXT_AT_MOST && !text.chars().any(char::is_control) {
        return text;
    }
    text.chars().filter(|c| !c.is_control()).take(TEXT_AT_MOST).collect()
}

/// What a title is played from, whose next titles follow it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlayedFrom {
    pub kind: FromKind,
    pub id: Uuid,
    /// The title's place in a playlist, a collection or a box set, from 0:
    /// a title can be in one twice, and the queue carries on after this
    /// one. Left out, after its first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 0)]
    pub at: Option<u32>,
}

/// What kind of thing a title is played from.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FromKind {
    Show,
    Playlist,
    Collection,
    BoxSet,
}

/// A command a target is sent. Each needs its [`Capability`]
/// ([`Command::needs`]).
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Play a work, as the target's own Play would: from `start_ms`, else
    /// the resume point.
    Play {
        work: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_ms: Option<i64>,
        /// The work's title, for the target to show while it starts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The copy chosen on the work's page; left out, the server
        /// chooses.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copy: Option<Uuid>,
        /// The audio track chosen, by its stream index.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<i64>,
        /// The subtitles chosen, by stream index, or null for none; left
        /// out, the profile's choice.
        #[serde(default, skip_serializing_if = "Option::is_none", with = "present")]
        #[schema(value_type = Option<i64>)]
        subtitles: Option<Option<i64>>,
        /// The playback session whose queue goes with it: what plays on the
        /// sender moving here (playback.md#the-queue). The sender's own
        /// profile's only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_from: Option<Uuid>,
        /// What it's played from: a show, a playlist, a collection or a box
        /// set, whose next titles follow Up next, as playing it here would
        /// (playback.md#the-queue).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<PlayedFrom>,
        /// The titles that follow it, in order, put in Up next once it
        /// plays: a list shuffled, or in another order than its own, in
        /// place of what the list before put there; empty, nothing follows.
        /// Left out, it isn't played from such a list. 100 at most; more are
        /// left out. A player that doesn't know this plays the work alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(max_items = 100)]
        then: Option<Vec<Uuid>>,
    },
    Pause,
    Resume,
    /// Move to `position_ms`.
    Seek {
        position_ms: i64,
    },
    /// Move to what comes next.
    Next,
    /// Move back to what came before, or the start of what plays.
    Previous,
    /// Change the audio, the subtitles, or both: a field left out stays as
    /// it is; `subtitles` null turns them off.
    Tracks {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "present")]
        #[schema(value_type = Option<i64>)]
        subtitles: Option<Option<i64>>,
    },
    Stop,
    /// Change the level (0 to 100), mute or unmute: a field left out stays.
    Volume {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },
}

/// A field that may be null, told apart from one left out: `Some(None)` for
/// null.
mod present {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Option<i64>>, serializer: S) -> Result<S::Ok, S::Error> {
        value.flatten().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<i64>>, D::Error> {
        Option::<i64>::deserialize(deserializer).map(Some)
    }
}

impl Command {
    /// The capability a target needs to take this command.
    pub fn needs(&self) -> Capability {
        match self {
            Self::Play { .. } => Capability::Play,
            Self::Pause | Self::Resume => Capability::Pause,
            Self::Seek { .. } => Capability::Seek,
            Self::Next => Capability::Next,
            Self::Previous => Capability::Previous,
            Self::Tracks { .. } => Capability::Tracks,
            Self::Stop => Capability::Stop,
            Self::Volume { .. } => Capability::Volume,
        }
    }

    /// The command within the crate's limits: a place not below zero, a
    /// level not above 100, a title cut, [`THEN_AT_MOST`] titles to follow.
    pub fn bounded(self) -> Self {
        match self {
            Self::Play { work, start_ms, title, copy, audio, subtitles, queue_from, from, mut then } => Self::Play {
                work,
                start_ms: start_ms.map(|ms| ms.max(0)),
                title: title.map(cut),
                copy,
                audio,
                subtitles,
                queue_from,
                from,
                then: {
                    if let Some(then) = &mut then {
                        then.truncate(THEN_AT_MOST);
                    }
                    then
                },
            },
            Self::Seek { position_ms } => Self::Seek { position_ms: position_ms.max(0) },
            Self::Volume { level, muted } => Self::Volume { level: level.map(|l| l.min(100)), muted },
            other => other,
        }
    }
}

/// A player's browser, as a code its readers word: the name is the
/// browser's own, the same in every language.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Browser {
    Chrome,
    Edge,
    Firefox,
    Opera,
    Safari,
}

impl Browser {
    /// The browser of `code`, as a player says it; `None` for one this
    /// server doesn't know.
    pub fn of(code: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(code.to_owned())).ok()
    }
}

/// The system a player's browser runs on, as a code its readers word.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum System {
    Iphone,
    Ipad,
    Android,
    Chromeos,
    Mac,
    Windows,
    Linux,
}

impl System {
    /// The system of `code`, as a player says it; `None` for one this
    /// server doesn't know.
    pub fn of(code: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(code.to_owned())).ok()
    }
}

/// A target as described: everything but its id, state and (for a player
/// that switched profile) its profile is fixed while it's registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    /// The name it was given; empty for none, when whoever reads it words
    /// one, in their own language, from `browser` and `system`.
    pub name: String,
    pub kind: TargetKind,
    /// What it can be told to do.
    pub can: Vec<Capability>,
    /// The profile it plays as, where it has one (a player's session's);
    /// a cast device has none until it's cast to.
    pub profile: Option<Uuid>,
    /// A player's own id for its device, as it plays with: its other tabs
    /// know it by this.
    pub device: Option<Uuid>,
    /// A player's browser, where it said one this server knows.
    pub browser: Option<Browser>,
    /// The system its browser runs on, where it said one this server knows.
    pub system: Option<System>,
    /// A Jellyfin app's name and version, as it says them ("Swiftfin
    /// 1.3"): its name is its device's.
    pub app: Option<String>,
    /// Whether it's a Jellyfin app on a TV, by what the app says of itself:
    /// the name a person gives its device changes nothing.
    pub on_tv: bool,
}

impl Description {
    /// Its name: the one it was given, or else its browser and system
    /// worded in `language`.
    pub fn worded(&self, language: &'static str) -> String {
        if !self.name.is_empty() || self.kind != TargetKind::Player {
            return self.name.clone();
        }
        let browser = i18n::Text::new(match self.browser {
            Some(Browser::Chrome) => "remote.browser.chrome",
            Some(Browser::Edge) => "remote.browser.edge",
            Some(Browser::Firefox) => "remote.browser.firefox",
            Some(Browser::Opera) => "remote.browser.opera",
            Some(Browser::Safari) => "remote.browser.safari",
            None => "remote.aBrowser",
        });
        let Some(system) = self.system else { return browser.render(language) };
        let system = i18n::Text::new(match system {
            System::Iphone => "remote.system.iphone",
            System::Ipad => "remote.system.ipad",
            System::Android => "remote.system.android",
            System::Chromeos => "remote.system.chromeos",
            System::Mac => "remote.system.mac",
            System::Windows => "remote.system.windows",
            System::Linux => "remote.system.linux",
        });
        i18n::Text::new("remote.browserOn").with_words("browser", browser).with_words("system", system).render(language)
    }
}

/// Whether a target is listed to someone, and whether their commands reach
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Listed, and commands reach it.
    Yes,
    /// Listed, but its commands are refused: a player on another profile of
    /// the same account.
    OtherProfile,
    /// Never listed, and never reached: as if it weren't there.
    Never,
}

/// What kind of refusal a target's own words ([`TargetError::Said`]) are,
/// so a remote is given the code it would be given over HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// What it was asked for isn't there, or isn't the sender's to see: a
    /// title the profile may not see, a device that went.
    NotFound,
    /// It can't do that, however it's asked.
    NotSupported,
    /// It can't do that now: nothing plays there, say.
    NotNow,
    /// The sender may not: what plays isn't theirs to see.
    NotAllowed,
    /// It took the command and failed: the device didn't play it.
    Failed,
    /// It took the command, and the sender's profile stopped it before it
    /// was carried out: nothing went wrong.
    Stopped,
    /// Too many tries: the next may come after this long.
    TooMany(std::time::Duration),
    /// Something failed in the server: what it keeps couldn't be read.
    Broken,
}

/// Why a command didn't reach its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetError {
    /// No such target, or not the sender's to see.
    NotFound,
    /// A player on another profile of the sender's account.
    OtherProfile,
    /// The target can't do that.
    NotSupported(Capability),
    /// The target went meanwhile, before the command reached it: it wasn't
    /// carried out.
    Gone,
    /// The target went after the command was passed on to it, before it
    /// answered: it may have carried it out.
    Lost,
    /// The player switched to another profile after the command was passed
    /// on to it, before it answered: it may have carried it out.
    Switched,
    /// The player is busy with the commands it has.
    Busy,
    /// The player didn't answer in time.
    NoAnswer,
    /// The player refused, without saying why.
    Refused,
    /// A device that wants pairing first: an AirPlay PIN.
    PairingNeeded,
    /// A device that can't reach the server for what it plays.
    Unreachable,
    /// The target doesn't play that work.
    NotPlayable,
    /// The target refused or failed: what kind of refusal, and why, in the
    /// server's words, written in the language of whoever reads them.
    Said(Refusal, i18n::Text),
    /// The player refused or failed: why, in its own words (a client that
    /// gives no [`Reason`]).
    Failed(String),
    /// The player refused, for a reason the server words for whoever reads
    /// it.
    Because(Reason),
}

impl TargetError {
    /// Whether the command may have been carried out all the same: it was
    /// passed on, and no answer came.
    pub fn maybe_done(&self) -> bool {
        matches!(self, Self::NoAnswer | Self::Lost | Self::Switched)
    }
}

impl std::fmt::Display for TargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("no such player"),
            Self::OtherProfile => f.write_str("the player is on another profile"),
            Self::NotSupported(c) => write!(f, "the player can't {c:?}"),
            Self::Gone => f.write_str("the player went"),
            Self::Lost => f.write_str("the player went without answering"),
            Self::Switched => f.write_str("the player switched profile without answering"),
            Self::Busy => f.write_str("the player is busy"),
            Self::NoAnswer => f.write_str("the player didn't answer"),
            Self::Refused => f.write_str("the player refused"),
            Self::PairingNeeded => f.write_str("the device wants pairing first"),
            Self::Unreachable => f.write_str("the device can't reach the server"),
            Self::NotPlayable => f.write_str("the target doesn't play that"),
            Self::Said(_, why) => write!(f, "{why}"),
            Self::Failed(why) => f.write_str(why),
            Self::Because(reason) => write!(f, "the player refused: {reason:?}"),
        }
    }
}

impl std::error::Error for TargetError {}

/// Why a player refused a command, as a code: the server words it in the
/// language of the remote that sent the command.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Nothing plays on it now.
    NothingPlays,
    /// It can't do that now.
    CantNow,
    /// The command came after its sender stopped waiting (`within_ms`), so
    /// it wasn't carried out.
    TooLate,
}

impl Reason {
    /// The reason of `code`, as a player says it; `None` for one this
    /// server doesn't know.
    pub fn of(code: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(code.to_owned())).ok()
    }
}

/// What [`Target::send`] gives back.
pub type Sent<'a> = Pin<Box<dyn Future<Output = Result<(), TargetError>> + Send + 'a>>;

/// A playback target: one of the server's own players, or (later) a cast
/// session. Registered with [`Targets::add`].
///
/// An implementation keeps its own state and calls [`Targets::changed`]
/// whenever it moves, so remotes are told; [`Targets`] checks [`reach`]
/// and [`Description::can`] before [`send`] is called, so `send` only
/// carries the command out.
///
/// [`reach`]: Target::reach
/// [`send`]: Target::send
pub trait Target: Send + Sync + 'static {
    /// What it is: fixed while it's registered.
    fn describe(&self) -> Description;

    /// What it plays now.
    fn state(&self) -> TargetState;

    /// What it plays now, as `who` (whom it reaches) may see it: a cast
    /// device shows a work only to a profile that may see the work itself.
    /// Everything, by default.
    fn state_for(&self, who: &Who) -> TargetState {
        let _ = who;
        self.state()
    }

    /// What `who` (whom it reaches) may tell it: a cast device doesn't
    /// offer moving what plays, or its volume, to a profile that may not
    /// see what plays. What it can do, by default.
    fn can_for(&self, who: &Who) -> Vec<Capability> {
        let _ = who;
        self.describe().can
    }

    /// Whether `who` sees it, and whether their commands reach it. A player
    /// is its account's ([`player_reach`]); a cast device the household's.
    fn reach(&self, who: &Who) -> Reach;

    /// Another target was registered under its id in its place
    /// ([`Targets::add`]): it's no longer listed or sent commands. Nothing,
    /// by default.
    fn replaced(&self) {}

    /// Only a player that can follow a scheduled start and correct drift.
    fn synchronization(&self, _who: &Who) -> Option<SyncLink> {
        None
    }

    /// The playback session the server holds for what it plays now, whose
    /// queue it shows (playback.md#the-queue): a player's or a cast's.
    /// None, by default: a Jellyfin app keeps its own.
    fn session(&self) -> Option<Uuid> {
        None
    }

    /// Shared devices can expose a different queue to each account.
    fn session_for(&self, _who: &Who) -> Option<Uuid> {
        self.session()
    }

    /// The browser it's a tab of, where it's one of a browser's tabs: it's
    /// listed and reached as that browser, with its other tabs, never on
    /// its own ([`Targets`]). None, by default.
    fn browser(&self) -> Option<Uuid> {
        None
    }

    /// The account's device it's on, where it's on one: called by the name
    /// the person gave that ([`Targets::name_device`]), in place of its
    /// own. None, by default.
    fn on(&self) -> Option<AccountDevice> {
        None
    }

    /// When it was last focused or shown, on the server's clock in
    /// milliseconds since it started: of a browser's tabs that don't play,
    /// the one focused last is sent the browser's commands. 0, by default.
    fn focused(&self) -> u64 {
        0
    }

    /// When it was last used (focused, shown or playing), in milliseconds
    /// since 1970, where it says. None, by default.
    fn used(&self) -> Option<i64> {
        None
    }

    /// Whether it shows it's still there within `within`: a player whose
    /// socket answers. Yes, by default.
    fn answers(&self, within: std::time::Duration) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        let _ = within;
        Box::pin(std::future::ready(true))
    }

    /// Carries out `command`, sent by `from` (whose profile a cast plays
    /// as). Answers once the command is passed on (a player) or taken (a
    /// device); a target that went answers [`TargetError::Gone`], or
    /// [`TargetError::Lost`] once the command may have reached it.
    fn send(&self, command: Command, from: Who) -> Sent<'_>;
}

/// The rule for the server's own players: listed to their own account only,
/// and reached from its profile only, until switching profile comes
/// (phase 1b).
pub fn player_reach(owner: Who, who: &Who) -> Reach {
    if owner.account != who.account {
        Reach::Never
    } else if owner.profile != who.profile {
        Reach::OtherProfile
    } else {
        Reach::Yes
    }
}

/// A target as listed to someone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: Uuid,
    pub description: Description,
    /// Whether the name it's described by is the person's, not its own.
    pub named: bool,
    pub state: TargetState,
    /// Whether their commands reach it ([`Reach::Yes`]).
    pub reachable: bool,
    /// When it was last used, in milliseconds since 1970: a browser's,
    /// the latest of its tabs'.
    pub used: Option<i64>,
}

impl Listed {
    /// It, called `name`, the person's, where they gave its device one.
    #[must_use]
    pub fn called(mut self, name: Option<String>) -> Self {
        if let Some(name) = name {
            self.description.name = name;
            self.named = true;
        }
        self
    }
}

/// A device of an account's (playback.md#an-accounts-devices). A browser
/// says its own id, which may be an app's: they're never the same device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccountDevice {
    pub account: Uuid,
    pub id: Uuid,
    /// A Jellyfin app's, not a browser.
    pub app: bool,
}

/// A change to the targets: listeners ask again for the one named (it may
/// be gone, or not theirs to see).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    /// It was added, or its state changed.
    Changed(Uuid),
    /// It's gone.
    Gone(Uuid),
}

/// Every target, by its id: where they register, and where remotes list
/// them and send commands. Cheap to clone.
///
/// A browser's tabs ([`Target::browser`]) are listed as one target, under
/// the browser's id: its state is its tab's that plays, else the one
/// focused last's, and commands for it go to that tab. A tab's own id is
/// never listed or reached; a change to a tab is told as a change to its
/// browser.
#[derive(Clone)]
pub struct Targets {
    registered: Arc<Mutex<Registered>>,
    changes: broadcast::Sender<Change>,
}

/// The targets registered, by their own ids, and browsers' tabs by the
/// browser's id.
#[derive(Default)]
struct Registered {
    all: HashMap<Uuid, Arc<dyn Target>>,
    tabs: HashMap<Uuid, Vec<Uuid>>,
    /// Devices' names, given by the person, while a target on them is
    /// registered.
    names: HashMap<AccountDevice, Named>,
}

/// What a device was last named ([`Targets::name_device`]).
struct Named {
    /// None: its own.
    name: Option<String>,
    version: i64,
}

impl Registered {
    /// Puts `target` under `id`, giving back the one it replaced.
    fn insert(&mut self, id: Uuid, target: Arc<dyn Target>) -> Option<Arc<dyn Target>> {
        let browser = target.browser();
        let earlier = self.all.insert(id, target);
        if let Some(earlier) = &earlier {
            self.untab(id, earlier.as_ref());
        }
        if let Some(browser) = browser {
            self.tabs.entry(browser).or_default().push(id);
        }
        earlier
    }

    /// Takes `id` away; whether its browser, if it's a tab, has others.
    fn remove(&mut self, id: Uuid) -> Option<bool> {
        let target = self.all.remove(&id)?;
        self.untab(id, target.as_ref());
        Some(target.browser().is_some_and(|b| self.tabs.contains_key(&b)))
    }

    fn untab(&mut self, id: Uuid, target: &dyn Target) {
        let Some(browser) = target.browser() else { return };
        if let Some(tabs) = self.tabs.get_mut(&browser) {
            tabs.retain(|t| *t != id);
            if tabs.is_empty() {
                self.tabs.remove(&browser);
            }
        }
    }

    /// The ids the targets on `device` are listed by: a browser's tabs by
    /// one.
    fn on_device(&self, device: AccountDevice) -> HashSet<Uuid> {
        let on_it = self.all.iter().filter(|(_, t)| t.on() == Some(device));
        on_it.map(|(id, t)| t.browser().unwrap_or(*id)).collect()
    }

    /// The tabs registered for `id`, where it's a browser's id; else the
    /// target registered under it, unless it's a tab (listed as its
    /// browser).
    fn resolve(&self, id: Uuid) -> Option<Resolved> {
        if let Some(tabs) = self.tabs.get(&id) {
            return Some(Resolved::Browser(tabs.iter().filter_map(|t| self.all.get(t).cloned()).collect()));
        }
        let target = self.all.get(&id)?;
        target.browser().is_none().then(|| Resolved::One(target.clone()))
    }
}

impl Default for Targets {
    fn default() -> Self {
        Self::new()
    }
}

impl Targets {
    pub fn new() -> Self {
        Self { registered: Arc::new(Mutex::new(Registered::default())), changes: broadcast::Sender::new(CHANGES_KEPT) }
    }

    fn registered(&self) -> std::sync::MutexGuard<'_, Registered> {
        // The maps stay whole whatever panicked while holding them.
        self.registered.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells listeners the target `target` (registered under `id`)
    /// changed: its browser, for a tab.
    fn announce(&self, id: Uuid, target: &dyn Target) {
        let _ = self.changes.send(Change::Changed(target.browser().unwrap_or(id)));
    }

    /// Calls `device` `name`, the person's, or gives it back its own with
    /// `None`, while a target on it is registered: listeners are told. Of
    /// two namings the one with the higher `version` stands, whichever comes
    /// first, so a name read before the person gave another never undoes it.
    /// Read it (again) once the target is registered: a naming while it
    /// wasn't is let go.
    pub fn name_device(&self, device: AccountDevice, name: Option<String>, version: i64) {
        let mut registered = self.registered();
        let listed = registered.on_device(device);
        if listed.is_empty() || registered.names.get(&device).is_some_and(|held| held.version > version) {
            return;
        }
        let before = registered.names.insert(device, Named { name: name.clone(), version });
        if before.and_then(|held| held.name) == name {
            return;
        }
        for id in listed {
            let _ = self.changes.send(Change::Changed(id));
        }
    }

    /// Registers `target` under `id`, until the registration is dropped. A
    /// target registered under `id` already is replaced, and told
    /// ([`Target::replaced`]); its registration no longer takes anything
    /// away.
    pub fn add(&self, id: Uuid, target: Arc<dyn Target>) -> Registration {
        let earlier = self.registered().insert(id, target.clone());
        self.announce(id, target.as_ref());
        if let Some(earlier) = earlier {
            earlier.replaced();
        }
        Registration { targets: self.clone(), id, target }
    }

    /// Whether a target is registered under `id`.
    pub fn taken(&self, id: Uuid) -> bool {
        self.registered().all.contains_key(&id)
    }

    /// Registers `target` under `id` if no target is registered there.
    pub fn add_if_free(&self, id: Uuid, target: Arc<dyn Target>) -> Option<Registration> {
        {
            let mut registered = self.registered();
            if registered.all.contains_key(&id) {
                return None;
            }
            registered.insert(id, target.clone());
        }
        self.announce(id, target.as_ref());
        Some(Registration { targets: self.clone(), id, target })
    }

    /// Whether a target is registered under `id` and shows it's still there
    /// within `within` ([`Target::answers`]).
    pub async fn answers(&self, id: Uuid, within: std::time::Duration) -> bool {
        let Some(target) = self.registered().all.get(&id).cloned() else { return false };
        target.answers(within).await
    }

    /// Tells listeners `id`'s state changed: its browser's, for a tab.
    pub fn changed(&self, id: Uuid) {
        let target = self.registered().all.get(&id).cloned();
        match target {
            Some(target) => self.announce(id, target.as_ref()),
            None => {
                let _ = self.changes.send(Change::Changed(id));
            }
        }
    }

    /// How many players `who`'s account has registered, each tab of a
    /// browser counted.
    pub fn players(&self, who: &Who) -> usize {
        let all: Vec<_> = self.registered().all.values().cloned().collect();
        all.iter().filter(|t| t.describe().kind == TargetKind::Player && t.reach(who) != Reach::Never).count()
    }

    /// Whether `who` is using `browser` now: a tab of it is registered as
    /// one of `who`'s own players.
    pub fn uses_browser(&self, who: &Who, browser: Uuid) -> bool {
        let resolved = self.registered().resolve(browser);
        matches!(resolved, Some(Resolved::Browser(tabs)) if tabs.iter().any(|t| t.reach(who) == Reach::Yes))
    }

    /// Changes from now on.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.changes.subscribe()
    }

    fn listed(id: Uuid, target: &dyn Target, who: &Who) -> Option<Listed> {
        let reach = target.reach(who);
        if reach == Reach::Never {
            return None;
        }
        // What another profile plays is that profile's to see: its limits
        // may hide the work from this one (accounts.md#limits).
        let state = if reach == Reach::Yes { target.state_for(who) } else { TargetState::default() };
        let mut description = target.describe();
        if reach == Reach::Yes {
            description.can = target.can_for(who);
        }
        Some(Listed { id, description, named: false, state, reachable: reach == Reach::Yes, used: target.used() })
    }

    /// Of a browser's tabs, the one `who` is shown and whose commands it
    /// takes: one `who` reaches first, then one that plays (playing before
    /// paused), then the one focused last.
    fn chosen_tab<'a>(tabs: &'a [Arc<dyn Target>], who: &Who) -> Option<&'a Arc<dyn Target>> {
        tabs.iter()
            .filter_map(|t| match t.reach(who) {
                Reach::Never => None,
                reach => Some((reach == Reach::Yes, plays_rank(t.state().playing), t.focused(), t)),
            })
            .max_by_key(|(reaches, plays, focused, _)| (*reaches, *plays, *focused))
            .map(|(.., t)| t)
    }

    /// `id` as `who` sees it, from what it resolved to: a browser's, from
    /// its tab chosen, with its tabs' latest use. Apply the person's
    /// name for the device unless the caller needs the device's own.
    fn listed_of(&self, id: Uuid, resolved: &Resolved, who: &Who, own_names: bool) -> Option<Listed> {
        let (target, used) = match resolved {
            Resolved::One(target) => (target, target.used()),
            Resolved::Browser(tabs) => (Self::chosen_tab(tabs, who)?, tabs.iter().filter_map(|t| t.used()).max()),
        };
        let listed = Listed { used, ..Self::listed(id, target.as_ref(), who)? };
        if own_names {
            return Some(listed);
        }
        let name = target.on().and_then(|device| self.registered().names.get(&device)?.name.clone());
        Some(listed.called(name))
    }

    /// The target `who`'s commands for `id` go to: a browser's chosen tab.
    fn to(&self, id: Uuid, who: &Who) -> Option<Arc<dyn Target>> {
        let resolved = self.registered().resolve(id)?;
        match resolved {
            Resolved::One(target) => Some(target),
            Resolved::Browser(tabs) => Self::chosen_tab(&tabs, who).cloned(),
        }
    }

    /// Use exactly the tab that would take Play. A listed player on
    /// another profile can join only from that profile.
    pub fn synchronization(&self, who: &Who, id: Uuid) -> Option<SyncLink> {
        let target = self.to(id, who)?;
        if target.reach(who) != Reach::Yes || !target.can_for(who).contains(&Capability::Play) {
            return None;
        }
        target.synchronization(who)
    }

    /// The targets `who` sees, by name.
    pub fn list(&self, who: &Who) -> Vec<Listed> {
        self.list_for(who, false)
    }

    /// The same targets, with their own names. A saved group keeps these
    /// as fallbacks and applies the account's current names even offline.
    pub fn list_with_own_names(&self, who: &Who) -> Vec<Listed> {
        self.list_for(who, true)
    }

    fn list_for(&self, who: &Who, own_names: bool) -> Vec<Listed> {
        let resolved: Vec<_> = {
            let registered = self.registered();
            let ones = registered.all.iter().filter(|(_, t)| t.browser().is_none()).map(|(id, _)| *id);
            let ids: Vec<_> = ones.chain(registered.tabs.keys().copied()).collect();
            ids.into_iter().filter_map(|id| Some((id, registered.resolve(id)?))).collect()
        };
        let mut listed: Vec<_> =
            resolved.iter().filter_map(|(id, resolved)| self.listed_of(*id, resolved, who, own_names)).collect();
        listed.sort_by(|a, b| a.description.name.cmp(&b.description.name).then(a.id.cmp(&b.id)));
        listed
    }

    /// `id` as `who` sees it; `None` when it's gone or isn't theirs to see.
    pub fn find(&self, who: &Who, id: Uuid) -> Option<Listed> {
        let resolved = self.registered().resolve(id)?;
        self.listed_of(id, &resolved, who, false)
    }

    /// The playback session `id` plays now ([`Target::session`]), if it's
    /// `who`'s to reach.
    pub fn session_of(&self, who: &Who, id: Uuid) -> Option<Uuid> {
        let target = self.to(id, who)?;
        if target.reach(who) != Reach::Yes {
            return None;
        }
        target.session_for(who)
    }

    /// Tells listeners the state of the targets playing `session` changed:
    /// its queue did. A browser is told once.
    pub fn session_changed(&self, session: Uuid) {
        let all: Vec<(Uuid, Arc<dyn Target>)> = self.registered().all.iter().map(|(id, t)| (*id, t.clone())).collect();
        let told: HashSet<Uuid> = all
            .iter()
            .filter(|(_, t)| t.session() == Some(session))
            .map(|(id, t)| t.browser().unwrap_or(*id))
            .collect();
        for id in told {
            let _ = self.changes.send(Change::Changed(id));
        }
    }

    /// Sends `command` from `who` to `id`, if it's theirs to reach and it
    /// can do it.
    pub async fn send(&self, who: &Who, id: Uuid, command: Command) -> Result<(), TargetError> {
        let target = self.to(id, who).ok_or(TargetError::NotFound)?;
        match target.reach(who) {
            Reach::Never => return Err(TargetError::NotFound),
            Reach::OtherProfile => return Err(TargetError::OtherProfile),
            Reach::Yes => {}
        }
        let needs = command.needs();
        if !target.describe().can.contains(&needs) {
            return Err(TargetError::NotSupported(needs));
        }
        target.send(command.bounded(), *who).await
    }
}

/// How much a tab plays, for which of a browser's tabs is chosen: playing
/// before paused or starting, before idle.
fn plays_rank(playing: Playing) -> u8 {
    match playing {
        Playing::Playing | Playing::Buffering => 2,
        Playing::Paused | Playing::Starting => 1,
        Playing::Idle => 0,
    }
}

/// What an id names: a target, or a browser's tabs.
enum Resolved {
    One(Arc<dyn Target>),
    Browser(Vec<Arc<dyn Target>>),
}

/// A target's place among [`Targets`]: dropping it takes the target away,
/// and listeners are told.
pub struct Registration {
    targets: Targets,
    id: Uuid,
    /// What it registered: a target that replaced it isn't taken away.
    target: Arc<dyn Target>,
}

impl Registration {
    pub fn id(&self) -> Uuid {
        self.id
    }

    /// Tells listeners the target's state changed.
    pub fn changed(&self) {
        self.targets.announce(self.id, self.target.as_ref());
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // Told while it's held, so a tab of the same browser that comes
        // meanwhile is told after.
        let mut registered = self.targets.registered();
        if !registered.all.get(&self.id).is_some_and(|t| Arc::ptr_eq(t, &self.target)) {
            return;
        }
        let left = registered.remove(self.id).unwrap_or(false);
        // Its device's name goes with the last target on it.
        if let Some(device) = self.target.on()
            && registered.on_device(device).is_empty()
        {
            registered.names.remove(&device);
        }
        // A tab that goes changes its browser, until its last goes.
        let change = match self.target.browser() {
            Some(browser) if left => Change::Changed(browser),
            Some(browser) => Change::Gone(browser),
            None => Change::Gone(self.id),
        };
        let _ = self.targets.changes.send(change);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Mutex;

    use super::*;

    const SAM: Who = Who { account: Uuid::from_u128(1), profile: Uuid::from_u128(2) };
    const SAMS_CHILD: Who = Who { account: Uuid::from_u128(1), profile: Uuid::from_u128(3) };
    const ALEX: Who = Who { account: Uuid::from_u128(4), profile: Uuid::from_u128(5) };

    struct Fake {
        owner: Who,
        name: &'static str,
        can: Vec<Capability>,
        got: Mutex<Vec<Command>>,
    }

    impl Target for Fake {
        fn describe(&self) -> Description {
            Description {
                name: self.name.into(),
                kind: TargetKind::Player,
                can: self.can.clone(),
                profile: Some(self.owner.profile),
                device: None,
                browser: None,
                system: None,
                app: None,
                on_tv: false,
            }
        }
        fn state(&self) -> TargetState {
            TargetState { playing: Playing::Playing, work: Some(Uuid::from_u128(7)), ..TargetState::default() }
        }
        fn reach(&self, who: &Who) -> Reach {
            player_reach(self.owner, who)
        }
        fn send(&self, command: Command, _: Who) -> Sent<'_> {
            self.got.lock().unwrap().push(command);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    fn fake(owner: Who, name: &'static str) -> Arc<Fake> {
        Arc::new(Fake {
            owner,
            name,
            can: vec![Capability::Play, Capability::Pause, Capability::Seek],
            got: Mutex::default(),
        })
    }

    #[tokio::test]
    async fn a_player_is_its_accounts_and_reached_from_its_profile() {
        let targets = Targets::new();
        let laptop = fake(SAM, "Firefox on Linux");
        let tv = fake(SAMS_CHILD, "Chrome on Android");
        let _a = targets.add(Uuid::from_u128(10), laptop.clone());
        let _b = targets.add(Uuid::from_u128(11), tv.clone());

        let sams: Vec<_> = targets.list(&SAM).into_iter().map(|l| (l.description.name, l.reachable)).collect();
        assert_eq!(sams, vec![("Chrome on Android".to_owned(), false), ("Firefox on Linux".to_owned(), true)]);
        assert!(targets.list(&ALEX).is_empty(), "another account's players are never listed");
        let states: Vec<_> = targets.list(&SAM).into_iter().map(|l| l.state.playing).collect();
        assert_eq!(states, vec![Playing::Idle, Playing::Playing], "what another profile plays isn't shown");
        assert!(targets.find(&ALEX, Uuid::from_u128(10)).is_none());

        assert_eq!(targets.send(&SAM, Uuid::from_u128(10), Command::Pause).await, Ok(()));
        assert_eq!(targets.send(&SAM, Uuid::from_u128(11), Command::Pause).await, Err(TargetError::OtherProfile));
        assert_eq!(targets.send(&ALEX, Uuid::from_u128(10), Command::Pause).await, Err(TargetError::NotFound));
        assert_eq!(targets.send(&SAM, Uuid::from_u128(12), Command::Pause).await, Err(TargetError::NotFound));
        assert_eq!(
            targets.send(&SAM, Uuid::from_u128(10), Command::Stop).await,
            Err(TargetError::NotSupported(Capability::Stop)),
            "what it can't do isn't sent"
        );
        assert_eq!(*laptop.got.lock().unwrap(), vec![Command::Pause]);
        assert!(tv.got.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn commands_go_bounded() {
        let targets = Targets::new();
        let laptop = fake(SAM, "Safari on Mac");
        let _a = targets.add(Uuid::from_u128(10), laptop.clone());
        targets.send(&SAM, Uuid::from_u128(10), Command::Seek { position_ms: -5 }).await.unwrap();
        assert_eq!(*laptop.got.lock().unwrap(), vec![Command::Seek { position_ms: 0 }]);
    }

    #[test]
    fn dropping_the_registration_takes_it_away_and_says_so() {
        let targets = Targets::new();
        let mut changes = targets.changes();
        let registration = targets.add(Uuid::from_u128(10), fake(SAM, "Edge on Windows"));
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(Uuid::from_u128(10)));
        registration.changed();
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(Uuid::from_u128(10)));
        drop(registration);
        assert_eq!(changes.try_recv().unwrap(), Change::Gone(Uuid::from_u128(10)));
        assert!(targets.list(&SAM).is_empty());
    }

    #[test]
    fn a_target_registered_in_anothers_place_isnt_taken_away_with_it() {
        struct Told(Arc<Fake>, Arc<std::sync::atomic::AtomicBool>);
        impl Target for Told {
            fn describe(&self) -> Description {
                self.0.describe()
            }
            fn state(&self) -> TargetState {
                self.0.state()
            }
            fn reach(&self, who: &Who) -> Reach {
                self.0.reach(who)
            }
            fn send(&self, command: Command, from: Who) -> Sent<'_> {
                self.0.send(command, from)
            }
            fn replaced(&self) {
                self.1.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let targets = Targets::new();
        let id = Uuid::from_u128(10);
        let told = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = targets.add(id, Arc::new(Told(fake(SAM, "Old tab"), told.clone())));
        assert!(targets.add_if_free(id, fake(SAM, "Another")).is_none(), "taken");
        let mut changes = targets.changes();
        let second = targets.add(id, fake(SAM, "New tab"));
        assert!(told.load(std::sync::atomic::Ordering::SeqCst), "the one replaced is told");
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(id));
        drop(first);
        assert!(changes.try_recv().is_err(), "nothing went");
        assert_eq!(targets.list(&SAM)[0].description.name, "New tab");
        drop(second);
        assert_eq!(changes.try_recv().unwrap(), Change::Gone(id));
        assert!(targets.add_if_free(id, fake(SAM, "Another")).is_some(), "free again");
    }

    #[test]
    fn what_a_target_offers_is_its_reachers_own() {
        struct Narrow(Arc<Fake>);
        impl Target for Narrow {
            fn describe(&self) -> Description {
                self.0.describe()
            }
            fn can_for(&self, who: &Who) -> Vec<Capability> {
                if *who == SAM { self.0.can.clone() } else { vec![Capability::Pause] }
            }
            fn state(&self) -> TargetState {
                self.0.state()
            }
            fn reach(&self, _: &Who) -> Reach {
                Reach::Yes
            }
            fn send(&self, command: Command, from: Who) -> Sent<'_> {
                self.0.send(command, from)
            }
        }
        let targets = Targets::new();
        let _a = targets.add(Uuid::from_u128(10), Arc::new(Narrow(fake(SAM, "Living room TV"))));
        assert_eq!(targets.list(&SAM)[0].description.can.len(), 3);
        assert_eq!(targets.list(&SAMS_CHILD)[0].description.can, vec![Capability::Pause]);
    }

    /// A tab of `browser`, playing or not, focused at `focused`.
    struct Tab {
        fake: Arc<Fake>,
        browser: Uuid,
        playing: Playing,
        focused: u64,
        used: Option<i64>,
    }

    impl Target for Tab {
        fn describe(&self) -> Description {
            self.fake.describe()
        }
        fn state(&self) -> TargetState {
            match self.playing {
                Playing::Idle => TargetState::default(),
                playing => TargetState { playing, ..self.fake.state() },
            }
        }
        fn reach(&self, who: &Who) -> Reach {
            self.fake.reach(who)
        }
        fn send(&self, command: Command, from: Who) -> Sent<'_> {
            self.fake.send(command, from)
        }
        fn browser(&self) -> Option<Uuid> {
            Some(self.browser)
        }
        fn on(&self) -> Option<AccountDevice> {
            Some(AccountDevice { account: SAM.account, id: self.browser, app: false })
        }
        fn focused(&self) -> u64 {
            self.focused
        }
        fn used(&self) -> Option<i64> {
            self.used
        }
    }

    fn tab(owner: Who, browser: u128, playing: bool, focused: u64) -> (Arc<Tab>, Arc<Fake>) {
        tab_in(owner, browser, if playing { Playing::Playing } else { Playing::Idle }, focused)
    }

    fn tab_in(owner: Who, browser: u128, playing: Playing, focused: u64) -> (Arc<Tab>, Arc<Fake>) {
        let fake = fake(owner, "Safari on Mac");
        let tab = Arc::new(Tab {
            fake: fake.clone(),
            browser: Uuid::from_u128(browser),
            playing,
            focused,
            used: Some(i64::try_from(focused).unwrap()),
        });
        (tab, fake)
    }

    #[tokio::test]
    async fn a_browsers_tabs_are_one_target_that_sends_to_the_one_playing_else_the_one_focused_last() {
        let targets = Targets::new();
        let browser = Uuid::from_u128(50);
        let (old, old_got) = tab(SAM, 50, false, 1);
        let (front, front_got) = tab(SAM, 50, false, 9);
        let (playing, playing_got) = tab(SAM, 50, true, 5);
        let _a = targets.add(Uuid::from_u128(10), old);
        let _b = targets.add(Uuid::from_u128(11), front);

        let listed = targets.list(&SAM);
        assert_eq!(listed.len(), 1, "one row for the browser");
        assert_eq!((listed[0].id, listed[0].used), (browser, Some(9)));
        assert!(targets.find(&SAM, Uuid::from_u128(10)).is_none(), "a tab isn't listed on its own");
        assert_eq!(targets.send(&SAM, Uuid::from_u128(10), Command::Pause).await, Err(TargetError::NotFound));
        assert_eq!(targets.players(&SAM), 2, "each tab counts");

        // Nothing plays: the one focused last.
        targets.send(&SAM, browser, Command::Pause).await.unwrap();
        assert_eq!(front_got.got.lock().unwrap().len(), 1);
        // One plays: it, whatever was focused.
        let mut changes = targets.changes();
        let c = targets.add(Uuid::from_u128(12), playing);
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(browser), "told as the browser");
        assert_eq!(targets.find(&SAM, browser).unwrap().state.playing, Playing::Playing);
        targets.send(&SAM, browser, Command::Pause).await.unwrap();
        assert_eq!(playing_got.got.lock().unwrap().len(), 1);
        assert!(old_got.got.lock().unwrap().is_empty());

        // Named while a tab is there; a tab going changes it, the last takes it away.
        targets.name_device(AccountDevice { account: SAM.account, id: browser, app: false }, Some("Studio".into()), 1);
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(browser));
        assert_eq!(targets.find(&SAM, browser).unwrap().description.name, "Studio");
        drop(c);
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(browser));
        drop((_a, _b));
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(browser));
        assert_eq!(changes.try_recv().unwrap(), Change::Gone(browser));
        assert!(targets.list(&SAM).is_empty());
        let (again, _) = tab(SAM, 50, false, 1);
        let _d = targets.add(Uuid::from_u128(13), again);
        assert_eq!(targets.find(&SAM, browser).unwrap().description.name, "Safari on Mac", "its name went with it");
    }

    #[tokio::test]
    async fn a_browsers_tab_on_the_senders_profile_is_the_one_it_reaches() {
        let targets = Targets::new();
        let browser = Uuid::from_u128(50);
        let (child, child_got) = tab(SAMS_CHILD, 50, true, 9);
        let (sams, sams_got) = tab(SAM, 50, false, 1);
        let _a = targets.add(Uuid::from_u128(10), child);
        let _b = targets.add(Uuid::from_u128(11), sams);
        assert!(targets.find(&SAM, browser).unwrap().reachable);
        targets.send(&SAM, browser, Command::Pause).await.unwrap();
        assert_eq!(sams_got.got.lock().unwrap().len(), 1);
        assert!(child_got.got.lock().unwrap().is_empty());
        assert!(targets.list(&ALEX).is_empty());
    }

    #[tokio::test]
    async fn a_browsers_tab_playing_comes_before_one_paused_focused_later() {
        let targets = Targets::new();
        let browser = Uuid::from_u128(50);
        let (paused, paused_got) = tab_in(SAM, 50, Playing::Paused, 9);
        let (playing, playing_got) = tab_in(SAM, 50, Playing::Playing, 1);
        let _a = targets.add(Uuid::from_u128(10), paused);
        let _b = targets.add(Uuid::from_u128(11), playing);
        assert_eq!(targets.find(&SAM, browser).unwrap().state.playing, Playing::Playing);
        targets.send(&SAM, browser, Command::Pause).await.unwrap();
        assert_eq!(playing_got.got.lock().unwrap().len(), 1);
        assert!(paused_got.got.lock().unwrap().is_empty());
    }

    #[test]
    fn the_latest_name_of_a_device_stands_in_whatever_order_they_come() {
        let targets = Targets::new();
        let browser = Uuid::from_u128(50);
        let device = AccountDevice { account: SAM.account, id: browser, app: false };
        let name = || targets.find(&SAM, browser).unwrap().description.name;
        let (one, _) = tab(SAM, 50, false, 1);
        let a = targets.add(Uuid::from_u128(10), one);
        let mut changes = targets.changes();

        targets.name_device(device, Some("Studio".into()), 7);
        assert!(targets.find(&SAM, browser).unwrap().named);
        // Read before the person named it so, and arriving after.
        targets.name_device(device, Some("Den".into()), 6);
        targets.name_device(device, None, 5);
        assert_eq!(name(), "Studio");
        assert_eq!(changes.try_recv().unwrap(), Change::Changed(browser));
        targets.name_device(device, Some("Studio".into()), 7);
        assert!(changes.try_recv().is_err(), "told only of a change");
        // Given back its own: an older name still doesn't come back.
        targets.name_device(device, None, 8);
        targets.name_device(device, Some("Studio".into()), 7);
        assert_eq!(name(), "Safari on Mac");
        assert!(!targets.find(&SAM, browser).unwrap().named);

        // Nothing is kept for a device with nothing on it.
        drop(a);
        targets.name_device(device, Some("Elsewhere".into()), 9);
        let (again, _) = tab(SAM, 50, false, 1);
        let _b = targets.add(Uuid::from_u128(10), again);
        assert_eq!(name(), "Safari on Mac");
        targets.name_device(device, Some("Studio".into()), 7);
        assert_eq!(name(), "Studio", "as it's read once it's there");
    }

    /// A Jellyfin app's sign-in, on a device of its account.
    struct App {
        fake: Arc<Fake>,
        device: AccountDevice,
    }

    impl Target for App {
        fn describe(&self) -> Description {
            self.fake.describe()
        }

        fn state(&self) -> TargetState {
            self.fake.state()
        }

        fn reach(&self, who: &Who) -> Reach {
            self.fake.reach(who)
        }

        fn on(&self) -> Option<AccountDevice> {
            Some(self.device)
        }

        fn send(&self, command: Command, from: Who) -> Sent<'_> {
            self.fake.send(command, from)
        }
    }

    #[test]
    fn every_target_on_a_device_goes_by_its_name_and_only_for_its_account() {
        let targets = Targets::new();
        let device = AccountDevice { account: SAM.account, id: Uuid::from_u128(60), app: true };
        let app = |owner| Arc::new(App { fake: fake(owner, "iPad"), device });
        let sams = targets.add(Uuid::from_u128(20), app(SAM));
        let _childs = targets.add(Uuid::from_u128(21), app(SAMS_CHILD));
        let mut changes = targets.changes();
        targets.name_device(device, Some("Kitchen".into()), 1);
        let told = HashSet::from([changes.try_recv().unwrap(), changes.try_recv().unwrap()]);
        assert_eq!(
            told,
            HashSet::from([Change::Changed(Uuid::from_u128(20)), Change::Changed(Uuid::from_u128(21))]),
            "each sign-in on it"
        );
        let names = |who| targets.list(&who).into_iter().map(|l| l.description.name).collect::<Vec<_>>();
        assert_eq!(names(SAM), ["Kitchen", "Kitchen"]);
        assert!(names(ALEX).is_empty(), "never another account's");

        // A browser saying its id is another device.
        let (saying, _) = tab(SAM, 60, false, 1);
        let _tab = targets.add(Uuid::from_u128(22), saying);
        let browser = AccountDevice { app: false, ..device };
        targets.name_device(browser, None, 9);
        assert_eq!(targets.find(&SAM, browser.id).unwrap().description.name, "Safari on Mac");
        assert_eq!(targets.find(&SAM, Uuid::from_u128(21)).unwrap().description.name, "Kitchen");
        drop(_tab);
        drop(sams);
        assert_eq!(names(SAM), ["Kitchen"], "kept while a sign-in on it is there");
    }

    #[test]
    fn codes_a_newer_client_sends_arent_known() {
        assert_eq!(Browser::of("firefox"), Some(Browser::Firefox));
        assert_eq!(System::of("chromeos"), Some(System::Chromeos));
        assert_eq!(Reason::of("too_late"), Some(Reason::TooLate));
        assert_eq!(Browser::of("netscape"), None);
        assert_eq!(Reason::of(""), None);
    }

    #[test]
    fn a_state_is_bounded() {
        let long = "x".repeat(TEXT_AT_MOST + 10);
        let state = TargetState {
            playing: Playing::Playing,
            work: Some(Uuid::from_u128(1)),
            title: Some(format!("A\u{7}{long}")),
            position_ms: Some(-1),
            volume: Some(Volume { level: 200, muted: false }),
            audio_tracks: (0..100).map(|id| Track { id, label: long.clone() }).collect(),
            ..TargetState::default()
        }
        .bounded();
        assert_eq!(state.title.as_ref().map(|t| t.chars().count()), Some(TEXT_AT_MOST));
        assert!(!state.title.unwrap_or_default().contains('\u{7}'));
        assert_eq!(state.position_ms, Some(0));
        assert_eq!(state.volume, Some(Volume { level: 100, muted: false }));
        assert_eq!(state.audio_tracks.len(), TRACKS_AT_MOST);

        let idle =
            TargetState { playing: Playing::Playing, title: Some("Heat".into()), ..TargetState::default() }.bounded();
        assert_eq!(idle, TargetState::default(), "no work, nothing playing");
    }

    #[test]
    fn commands_read_as_json() {
        let tracks: Command = serde_json::from_str(r#"{"type":"tracks","subtitles":null}"#).unwrap();
        assert_eq!(tracks, Command::Tracks { audio: None, subtitles: Some(None) });
        let left: Command = serde_json::from_str(r#"{"type":"tracks","audio":2}"#).unwrap();
        assert_eq!(left, Command::Tracks { audio: Some(2), subtitles: None });
        // A list with nothing after its first title isn't no list.
        for (said, then) in [("", None), (r#","then":[]"#, Some(Vec::new()))] {
            let play = format!(r#"{{"type":"play","work":"{}"{said}}}"#, Uuid::nil());
            let play: Command = serde_json::from_str(&play).unwrap();
            assert_eq!(serde_json::to_string(&play).unwrap().contains("then"), then.is_some());
            assert!(matches!(play.bounded(), Command::Play { then: got, .. } if got == then));
        }
        assert_eq!(serde_json::to_string(&Command::Pause).unwrap(), r#"{"type":"pause"}"#);
        assert!(serde_json::from_str::<Command>(r#"{"type":"self_destruct"}"#).is_err());
    }
}
