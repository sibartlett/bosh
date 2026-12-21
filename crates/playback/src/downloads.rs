//! Converted downloads and the download queue
//! (playback.md#converted-downloads): a download is a profile's request
//! for a copy converted to an MP4 of H.264 and stereo AAC at a size from
//! the ladder, for one of the account's devices, which collects it when it
//! next checks in.
//!
//! - **The queue**: each download is a row, its state one of [`State`]'s.
//!   A device that says it keeps downloads ([`Downloads::set_device`]) is
//!   a target; each download is for one of them.
//! - **Sharing**: downloads of the same copy at the same size with the
//!   same audio track and picture subtitle burned in share one file
//!   (`download_files`), converted once. Once no download needs it (each
//!   on its device or ended) it's kept, within the budget, for another
//!   download of the same to take without a second conversion. Text
//!   subtitles are WebVTT files beside it, so they make no second
//!   conversion.
//! - **Converting** ([`convert`]): a [`DOWNLOADS`] job per file, holding the
//!   one slot for download conversions. The first of what a person asks at
//!   once is Waiting; the rest are Upkeep, queued one per person at a time
//!   so people take turns, oldest asked first. Playback comes first: a
//!   conversion gives way when streams need the transcoder.
//! - **Collecting**: a device's check-in ([`Downloads::check_in`]) says
//!   what to collect, keep or remove, each file with its size and a hash of
//!   each 8 MiB chunk, at a keyed address that lasts 24 hours and is
//!   renewed by the next check-in. Access is checked at each check-in and
//!   each fetch: a profile that may no longer see the work, or download,
//!   is refused, and its device told to remove the copy. A download stays
//!   on its device until it's removed: by the person, with its device
//!   ([`Downloads::remove_device`]), by a change in access, or once
//!   watched where the device says so ([`Downloads::change_device`]).
//!   A profile's offline limit says how long they play without a check-in.
//! - **Progress made offline** comes back with when it was watched, and is
//!   kept only where it's newer than what the profile has
//!   ([`Downloads::played_offline`]).
//! - **Clearing up** ([`clear`]): a file nobody collected, or whose
//!   collection stalled, goes after a grace period, one kept after 30
//!   days, `conversions/` keeps to a budget (kept files first), kept files
//!   go and then conversions wait while the disk is low, failed downloads
//!   are removed after 30 days, and devices unseen for a year forgotten.
//! - **Activity** lists the queue for administrators ([`Downloads::queue`]).

mod clear;
mod convert;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use catalog::{Access, CatalogError, CopyToPlay, PlayedTo, WorkToPlay};
use db::DbError;
use jobs::{Class, Jobs};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;
use transcoder_api::{MediaInfo, StreamKind};
use uuid::Uuid;

use crate::history::PlayRow;
use crate::language;
use crate::profile::{DeviceProfile, VideoDecoder};
use crate::sessions::Playback;
use crate::subtitles::Wanted;

pub use clear::Cleared;

/// The job that converts a file; its subject is the file's id.
pub const DOWNLOADS: &str = "playback.downloads";
/// The resource download conversions hold: the transcoder makes one file
/// at a time.
pub const TRANSCODER_SLOT: &str = "transcoder.downloads";
/// Download conversions at once.
pub const AT_ONCE: u32 = 1;
/// Downloads a profile may have waiting or kept on the server at once:
/// those on a device hold nothing there, and don't count.
pub const PER_PROFILE: usize = 20;
/// Works in one request: a season, or a playlist's first hundred.
pub const ASK_AT_MOST: usize = 100;
/// The chunks a file is fetched and checked in.
pub const CHUNK_BYTES: u64 = 8 * 1024 * 1024;
/// How long a file's keyed address lasts, renewed by each check-in.
pub const KEY_LASTS_MS: i64 = 24 * 60 * 60 * 1000;
/// A day, in milliseconds.
pub(crate) const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a device unseen, with nothing waiting for it on the server, is
/// kept: then it's forgotten, with what it held.
pub const FORGET_DEVICE_MS: i64 = 365 * DAY_MS;
/// How long a device unseen with no download at all is kept: browsers come
/// and go (site data cleared, a private window), each a new device, and
/// these mustn't fill the account's [`DEVICES_AT_MOST`]. One the person
/// named, or set to remove downloads once watched, is kept the full year.
pub const FORGET_EMPTY_DEVICE_MS: i64 = 30 * DAY_MS;
/// Browsers an account keeps at most, and Jellyfin apps' devices as many
/// again: past it, the browsers longest unseen only connected (never
/// keeping downloads) that hold none, weren't named and don't remove
/// downloads once watched make way, and with too few, a new one isn't
/// recorded.
pub const DEVICES_AT_MOST: i64 = 64;
/// A device's name, as it says it, in characters, at most.
pub const NAME_AT_MOST: usize = 80;
/// A name the person gives a device, in characters, at most.
pub const CHOSEN_NAME_AT_MOST: usize = 40;
/// Text subtitle tracks made beside a file, at most.
pub const SUBTITLES_AT_MOST: usize = 32;
/// Reports of what was watched offline in one request, at most.
pub const PLAYED_AT_MOST: usize = 500;
/// A profile's downloads listed, at most: the newest.
const LISTED_AT_MOST: i64 = 1000;
/// Downloads in Activity's queue, at most: the oldest asked.
const ACTIVITY_AT_MOST: i64 = 2000;
/// Keys a download's file stays open at, given at its last check-ins,
/// besides the newest: more than a device checks in while it fetches.
const KEYS_KEPT: i64 = 31;
/// A key's length: 32 random bytes in hex, as [`Playback`]'s keys.
const KEY_LENGTH: usize = 64;
/// Changes told before a slow listener misses some.
const CHANGES_KEPT: usize = 256;

/// A size from the ladder (playback.md#several-sizes), or the copy's own
/// video as it is ([`Size::Original`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// The copy's video copied as it is, only its audio converted: where
    /// it can be ([`original_kbps`]).
    Original,
    P1080,
    P720,
    P540,
    P360,
}

impl Size {
    /// Largest first.
    pub const LADDER: [Size; 4] = [Size::P1080, Size::P720, Size::P540, Size::P360];
    /// Every size: the original, then the ladder.
    pub const ALL: [Size; 5] = [Size::Original, Size::P1080, Size::P720, Size::P540, Size::P360];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P540 => "540p",
            Self::P360 => "360p",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == name)
    }

    /// Its lines, as a 16:9 picture's; `None` for the copy's own.
    pub fn lines(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::P1080 => Some(1080),
            Self::P720 => Some(720),
            Self::P540 => Some(540),
            Self::P360 => Some(360),
        }
    }

    pub fn width(self) -> Option<u32> {
        self.lines().map(|lines| u32::try_from(crate::quality::box_width(i64::from(lines))).unwrap_or(u32::MAX))
    }

    /// The video's bitrate, in kbit/s: the ladder's for its size; `None`
    /// for the copy's own.
    pub fn kbps(self) -> Option<u32> {
        Some(transcoder_api::default_video_kbps(i64::from(self.width()?), i64::from(self.lines()?)))
    }

    /// This size, or the largest smaller one that isn't bigger than a
    /// video `width`×`height` (its lines counted as a 16:9 picture's): a
    /// download is never bigger than its copy. The smallest when none
    /// fits. The copy's own stays.
    pub fn within(self, width: Option<i64>, height: Option<i64>) -> Self {
        let Some(most) = self.lines() else { return self };
        let (Some(width), Some(height)) = (width, height) else { return self };
        let lines = height.max(width * 9 / 16);
        Self::LADDER
            .into_iter()
            .filter(|s| s.lines().is_some_and(|l| l <= most))
            .find(|s| s.lines().is_some_and(|l| i64::from(l) <= lines))
            .unwrap_or(Self::P360)
    }
}

/// What a download's Original copies as it is: video every browser plays,
/// H.264 in 8 bits, in SDR, as playback asks of a device
/// ([`crate::decide::video_copies`]).
fn original_plays() -> &'static DeviceProfile {
    static PLAYS: OnceLock<DeviceProfile> = OnceLock::new();
    PLAYS.get_or_init(|| DeviceProfile {
        video: vec![VideoDecoder { codec: "h264".into(), max_bit_depth: Some(8), ..VideoDecoder::default() }],
        ..DeviceProfile::default()
    })
}

/// The video's bitrate, in kbit/s, of a copy whose video a download can
/// copy as it is (playback.md#converted-downloads): one file of `bytes`
/// (0 where unknown), its video H.264 in 8 bits, SDR, with no picture
/// subtitle to burn in (the caller's to check). `None` where it can't.
pub fn original_kbps(media: &MediaInfo, bytes: u64) -> Option<u32> {
    let video = media.video()?;
    // 4:2:0, as browsers decode it: the bit depth may be unsaid.
    let chroma = video.pix_fmt.as_deref().is_none_or(|f| matches!(f, "yuv420p" | "yuvj420p"));
    // A woven or turned picture is made anew (deinterlaced, turned), never
    // copied.
    let as_it_is = video.interlaced != Some(true) && video.rotation_degrees() == 0;
    // SDR only: a Dolby Vision picture on an SDR base layer would keep its
    // signalling, which playback may follow.
    let sdr = !video.dynamic_range().is_hdr();
    if !crate::decide::video_copies(video, media, original_plays()) || !chroma || !as_it_is || !sdr {
        return None;
    }
    let bps = video.bitrate.filter(|b| *b > 0).or_else(|| {
        // Matroska seldom says a stream's bitrate: the file's, less the
        // other streams' that are said.
        let whole = media.bitrate.filter(|b| *b > 0).or_else(|| {
            let ms = media.duration_ms.filter(|d| *d > 0)?;
            i64::try_from(bytes).ok().filter(|b| *b > 0).map(|b| b.saturating_mul(8_000) / ms)
        })?;
        let others: i64 = media.streams.iter().filter(|s| s.index != video.index).filter_map(|s| s.bitrate).sum();
        Some(whole.saturating_sub(others).max(whole / 2))
    })?;
    // At least 1: a copy offered is never one of no size.
    u32::try_from(bps / 1000).ok().map(|kbps| kbps.max(1))
}

/// [`original_kbps`] for a copy of one file, its probe read as `media`.
pub fn copy_original_kbps(copy: &CopyToPlay, media: &MediaInfo) -> Option<u32> {
    let [part] = copy.parts.as_slice() else { return None };
    original_kbps(media, u64::try_from(part.size).unwrap_or(0))
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// Its conversion hasn't started.
    Queued,
    Converting,
    /// The file is in `conversions/`, for its device to collect.
    Ready,
    /// A device is fetching it: from its first chunk until it reports the
    /// file whole.
    Collecting,
    /// Its device has the whole file, checked.
    OnDevice,
    /// Its file went before its device collected it: made again when the
    /// device next checks in.
    Waiting,
    /// See [`Download::error`].
    Failed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Converting => "converting",
            Self::Ready => "ready",
            Self::Collecting => "collecting",
            Self::OnDevice => "on_device",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        [Self::Queued, Self::Converting, Self::Ready, Self::Collecting, Self::OnDevice, Self::Waiting, Self::Failed]
            .into_iter()
            .find(|s| s.as_str() == name)
    }

    /// Whether it holds something on the server: counted against
    /// [`PER_PROFILE`], and keeping its file. The `downloads.holds` column
    /// says the same, for queries.
    pub fn holds(self) -> bool {
        matches!(self, Self::Queued | Self::Converting | Self::Ready | Self::Collecting | Self::Waiting)
    }
}

/// Why a download failed.
pub mod why {
    /// The conversion failed.
    pub const CONVERSION: &str = "conversion";
    /// The copy went.
    pub const COPY_GONE: &str = "copy_gone";
    /// The profile may no longer see the work, or download.
    pub const NOT_ALLOWED: &str = "not_allowed";
    /// Its device couldn't collect it, or lost it.
    pub const DEVICE: &str = "device";
    /// Its conversion was tried again for about 3 days (the transcoder
    /// away, say), then given up.
    pub const GAVE_UP: &str = "gave_up";
    /// The data folder's disk can't hold its file, even with every other
    /// converted file gone: so for a day.
    pub const NO_ROOM: &str = "no_room";
}

/// A request for downloads.
#[derive(Debug, Clone)]
pub struct Ask {
    /// A work, or a season's or a playlist's, one download each.
    pub works: Vec<Uuid>,
    /// The copy, for one work; left out, the newest the server offers.
    pub copy: Option<Uuid>,
    pub size: Size,
    /// The audio track's language; left out or not in the copy, the
    /// profile's (playback.md#audio), else the copy's default track.
    pub audio: Option<String>,
    /// Subtitles' languages: a text track beside the file as WebVTT, a
    /// picture one burned in (the first asked for). `None`: for each work,
    /// the track of the file's that shows as it plays, as the profile's
    /// choice, its setting or the file's flags find it
    /// (playback.md#subtitles), so a season's or a send's several follow
    /// the profile, work by work.
    pub subtitles: Option<Vec<String>>,
    /// The device it's for.
    pub device: Uuid,
    /// The device asking, as it says: asking for itself takes only the
    /// profile's leave to download there; for another, its leave to send
    /// too. `None`: another device's.
    pub from: Option<Uuid>,
}

/// Who asks, and what they may reach.
#[derive(Debug, Clone)]
pub struct Asker {
    pub account: Uuid,
    pub profile: Uuid,
    pub access: Access,
    /// The profile's limits allow downloads and conversion.
    pub allowed: bool,
    /// The devices its limits let it download to; `None` for any of the
    /// account's.
    pub devices: Option<Vec<Uuid>>,
    /// It sends downloads to devices other than the one asking.
    pub send: bool,
}

/// A download, as the profile's list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub id: Uuid,
    pub work: Uuid,
    pub title: String,
    pub copy: Uuid,
    /// The device it's for.
    pub device: Uuid,
    pub size: Size,
    pub state: State,
    /// Of its conversion, 0 to 1, while converting.
    pub progress: Option<f64>,
    /// About how long its conversion has left, in milliseconds, at the
    /// rate it has gone since it first reported progress ([`left_ms`]).
    pub left_ms: Option<i64>,
    /// The file's size, once ready.
    pub bytes: Option<u64>,
    /// Why it failed ([`why`]).
    pub error: Option<String>,
    /// Its device is to remove it at its next check-in.
    pub removing: bool,
    /// How far its device has fetched, while collecting.
    pub fetched: Option<u64>,
    pub asked: i64,
    pub ready: Option<i64>,
    pub collected: Option<i64>,
}

/// A download in the queue, as Activity lists it for administrators.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    pub id: Uuid,
    pub profile: Uuid,
    pub work: Uuid,
    pub title: String,
    /// For an episode, its show's title.
    pub show: Option<String>,
    /// The device it's for, with its name (the one chosen for it, or its
    /// own) and when it was last seen; `None` for one forgotten.
    pub device: Option<(Uuid, String, i64)>,
    pub size: Size,
    pub state: State,
    /// Of its conversion, 0 to 1, while converting.
    pub progress: Option<f64>,
    /// About how long its conversion has left, in milliseconds ([`left_ms`]).
    pub left_ms: Option<i64>,
    /// The file's size, once ready.
    pub bytes: Option<u64>,
    /// How far its device has fetched, while collecting.
    pub fetched: Option<u64>,
    pub asked: i64,
    pub ready: Option<i64>,
}

/// A device of the account's (playback.md#an-accounts-devices): a
/// browser, which may keep downloads, or a Jellyfin app's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: Uuid,
    /// The app, as it names itself, for a Jellyfin app's device: one a
    /// profile's downloads may be limited to, which never collects
    /// converted downloads. `None` for a browser.
    pub app: Option<String>,
    /// As the person sees it: the name chosen for it, else its own.
    pub name: String,
    /// As it says it: "iPhone, Safari"; empty for a browser named before
    /// it was recorded, until it next connects.
    pub own_name: String,
    /// When it was last used: a tab of it in use, its last check-in, or
    /// when it last said what it is.
    pub seen: i64,
    /// It says it keeps downloads: a target for them.
    pub keeps: bool,
    /// It removes a download once it's watched there.
    pub remove_watched: bool,
}

/// A browser of the account's as it connects: the name the person gave
/// it, and when it was last used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connected {
    pub chosen: Option<String>,
    pub seen: i64,
}

/// How many of one profile's downloads are on a device or coming to it:
/// those that end when it's removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDevice {
    pub device: Uuid,
    pub profile: Uuid,
    /// The profile's name, as the household knows it.
    pub name: String,
    pub count: u32,
    pub bytes: u64,
}

/// A change to a device, as the person makes it: each field left out
/// stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceChange {
    /// A name of its own; `Some(None)` (or an empty name, or the device's
    /// own) goes back to the device's own.
    pub name: Option<Option<String>>,
    pub remove_watched: Option<bool>,
}

/// What a device does with a download, as its check-in says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Fetch the file ([`Collect`]).
    Collect,
    /// Not ready yet.
    Wait,
    /// Keep it: it plays until [`CheckIn::play_until`], where that's set.
    Keep,
    /// Remove it from the device, and report it removed.
    Remove,
    /// Nothing: it failed or ended, and is listed only.
    None,
}

/// A file to collect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collect {
    /// The keyed address's key: give it to [`Downloads::by_key`].
    pub key: String,
    pub key_expires: i64,
    pub bytes: u64,
    pub chunk_bytes: u64,
    /// Each chunk's SHA-256, in hex.
    pub chunks: Vec<String>,
    /// The text subtitles beside it asked for, by track, with their
    /// languages.
    pub subtitles: Vec<(i64, Option<String>)>,
}

/// One download at a check-in.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedIn {
    pub download: Download,
    pub action: Action,
    pub collect: Option<Collect>,
    /// Where it counts as watched, in milliseconds, for a device that
    /// removes downloads once watched: past it, the device removes it.
    pub watched_from: Option<i64>,
}

/// What applies to a profile whose downloads a check-in covers: its own
/// limits, whoever checks in.
#[derive(Debug, Clone)]
pub struct Holder {
    pub access: Access,
    /// It may download at all.
    pub allowed: bool,
    /// Its offline limit, in days.
    pub offline_days: Option<u32>,
}

/// Another profile's download for the device that checks in: what the
/// device needs to keep it for that profile, and no more (no title).
#[derive(Debug, Clone, PartialEq)]
pub struct ForAnother {
    pub id: Uuid,
    /// Whose it is: the device keeps it for that profile alone.
    pub profile: Uuid,
    pub work: Uuid,
    pub size: Size,
    pub action: Action,
    pub collect: Option<Collect>,
    pub watched_from: Option<i64>,
    /// Its profile's offline limit, as [`CheckIn::play_until`] is the
    /// asker's.
    pub play_until: Option<i64>,
}

/// A device's check-in.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckIn {
    pub downloads: Vec<CheckedIn>,
    /// The account's other profiles' downloads for this device: a device
    /// collects for every profile of its account.
    pub others: Vec<ForAnother>,
    /// The bytes the account's other profiles' downloads take here, or
    /// will once collected, those waiting to be removed included (those
    /// not yet converted count as nothing).
    pub others_bytes: u64,
    /// For a profile with an offline limit: what's on the device plays
    /// until this, unless a later check-in renews it. `None`: as long as
    /// it's kept.
    pub play_until: Option<i64>,
    /// The device removes a download once it's watched there.
    pub remove_watched: bool,
}

/// What a device says of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reported {
    /// It has the whole file, checked.
    OnDevice,
    /// It removed it, as asked or as the person did.
    Removed,
    /// It couldn't collect it, or lost it (the browser cleared it).
    Failed,
}

/// A device removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRemoved {
    /// A Jellyfin app's own `DeviceId`, for an app's device: to be signed
    /// out there (jellyfin.md#downloads).
    pub app_device_id: Option<String>,
}

/// A download reached by its key, for its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    pub id: Uuid,
    pub account: Uuid,
    pub profile: Uuid,
    pub work: Uuid,
    pub copy: Uuid,
    pub title: String,
    pub size: Size,
    /// The MP4.
    pub path: PathBuf,
    pub bytes: u64,
    /// The text subtitles beside it asked for, by track.
    pub subtitles: Vec<i64>,
    file: Uuid,
    /// Its device has fetched from it before.
    collecting: bool,
}

impl Keyed {
    /// A text subtitle track's WebVTT, when it's one the download asked for.
    pub fn subtitle_path(&self, downloads: &Downloads, track: i64) -> Option<PathBuf> {
        self.subtitles.contains(&track).then(|| downloads.subtitle_path(self.file, track))
    }
}

/// What a device played offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayedOffline {
    pub work: Uuid,
    pub copy: Uuid,
    /// Where it got to, in milliseconds.
    pub position: i64,
    /// How long it played, in milliseconds.
    pub played: i64,
    /// When, in milliseconds since 1970.
    pub at: i64,
}

/// What one device has waiting for it of every profile's downloads, as
/// one of its account's profiles is told of it
/// ([`Downloads::waiting_on_devices`]). Times are milliseconds since 1970.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// The profile told: any of the account's, as any collects them.
    pub profile: Uuid,
    pub device: Uuid,
    /// As the person sees it: "iPhone, Safari".
    pub name: String,
    /// When each ready download became ready.
    pub ready: Vec<i64>,
    /// Their files' sizes together.
    pub ready_bytes: u64,
    /// How many are queued or converting.
    pub converting: usize,
    /// When each download being collected last had a chunk fetched.
    pub collecting: Vec<i64>,
    /// When each failed on the server, and why (`conversion`, `copy_gone`,
    /// `gave_up`, `no_room`).
    pub failed: Vec<(i64, String)>,
}

/// A change to a profile's downloads, for the event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub profile: Uuid,
    pub downloads: Vec<Uuid>,
    /// Only how far they've come changed (converting, or collecting):
    /// nothing for a device to do.
    pub progress: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// No such download, work or device, or not the profile's to reach.
    #[error("not found")]
    NotFound,
    /// No works, or more than [`ASK_AT_MOST`].
    #[error("between one and {ASK_AT_MOST} works")]
    Works,
    /// A copy was named for several works.
    #[error("a copy is of one work")]
    CopyOfOne,
    /// A device's name is empty or too long.
    #[error("a device's name is 1 to {NAME_AT_MOST} characters")]
    DeviceName,
    /// A name chosen for a device is too long.
    #[error("a device's name is at most {CHOSEN_NAME_AT_MOST} characters")]
    ChosenName,
    /// The work has no copy that's converted for download: why.
    #[error("no copy is offered for download: {0}")]
    NotOffered(&'static str),
    /// The profile has [`PER_PROFILE`] waiting or kept on the server.
    #[error("the profile has as many downloads as it may")]
    LimitReached,
    /// The account has [`DEVICES_AT_MOST`] devices.
    #[error("the account has as many devices as it may")]
    TooManyDevices,
    /// A report out of turn: the download isn't where it would be.
    #[error("not now")]
    NotNow,
    /// The profile's limits don't let it download to the device.
    #[error("the profile doesn't download to this device")]
    NotThere,
    /// The device is another than the one asking, and the profile doesn't
    /// send downloads.
    #[error("the profile doesn't send downloads to other devices")]
    NotSent,
    /// Another profile's download, which only its own profile or a
    /// manager may do this to.
    #[error("another profile's download")]
    NotYours,
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Catalog(#[from] CatalogError),
}

impl From<sqlx::Error> for DownloadError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

/// Converted downloads and their queue. Cheap to clone.
#[derive(Clone)]
pub struct Downloads {
    inner: Arc<Inner>,
}

struct Inner {
    playback: Playback,
    /// `conversions/` in the data folder.
    folder: PathBuf,
    jobs: OnceLock<Jobs>,
    /// How the disk `folder` is on is measured: by looking at it, unless
    /// replaced.
    disk: RwLock<DiskSpace>,
    changes: Changes,
}

/// A lagged receiver knows how many changes it missed but not whose.
/// Keep the profiles in the burst until every receiver catches up.
struct Changes {
    sender: broadcast::Sender<Changed>,
    profiles: Mutex<HashSet<Uuid>>,
}

impl Changes {
    fn new() -> Self {
        Self { sender: broadcast::channel(CHANGES_KEPT).0, profiles: Mutex::default() }
    }

    fn send(&self, changed: Changed) {
        if changed.downloads.is_empty() {
            return;
        }
        let mut profiles = self.profiles.lock().unwrap_or_else(PoisonError::into_inner);
        if self.sender.is_empty() {
            profiles.clear();
        }
        profiles.insert(changed.profile);
        let _ = self.sender.send(changed);
    }

    fn refresh(&self) -> Vec<Changed> {
        self.profiles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|&profile| Changed { profile, downloads: Vec::new(), progress: false })
            .collect()
    }
}

/// A disk's free space and size, in bytes, for a path on it; `None` where
/// it can't be read. It may block.
pub type DiskSpace = Arc<dyn Fn(&std::path::Path) -> Option<(u64, u64)> + Send + Sync>;

/// A file's row, as finding one for a download needs it.
struct FilePlan {
    copy: Uuid,
    size: Size,
    audio: i64,
    burned: i64,
    subtitles: Vec<i64>,
}

impl Downloads {
    /// Downloads made with `playback`'s database, catalog and transcoder,
    /// their files kept in `folder` (`conversions/`).
    pub fn new(playback: Playback, folder: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                playback,
                folder,
                jobs: OnceLock::new(),
                disk: RwLock::new(Arc::new(crate::machine::free_and_total)),
                changes: Changes::new(),
            }),
        }
    }

    /// The queue conversions run in. Until it's set, downloads are kept
    /// but none is converted.
    pub fn set_jobs(&self, jobs: Jobs) {
        let _ = self.inner.jobs.set(jobs);
    }

    /// Measures the data folder's disk with `measure` from now on, rather
    /// than by looking at it: for tests, which can't fill a real disk, nor
    /// count on one having room.
    pub fn set_disk_space(&self, measure: DiskSpace) {
        *self.inner.disk.write().unwrap_or_else(PoisonError::into_inner) = measure;
    }

    /// How the data folder's disk is measured now.
    fn disk_space(&self) -> DiskSpace {
        self.inner.disk.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The handler of [`DOWNLOADS`] jobs.
    pub fn handler(&self) -> Arc<dyn jobs::Handler> {
        Arc::new(convert::Converter(self.clone()))
    }

    /// Each change to a profile's downloads, from now on.
    pub fn changes(&self) -> broadcast::Receiver<Changed> {
        self.inner.changes.sender.subscribe()
    }

    /// After a lag, ask each affected profile and its managers to list
    /// downloads again. An empty list of ids means any download.
    pub fn refresh_downloads(&self) -> Vec<Changed> {
        self.inner.changes.refresh()
    }

    fn changed(&self, profile: Uuid, downloads: Vec<Uuid>) {
        self.inner.changes.send(Changed { profile, downloads, progress: false });
    }

    fn db(&self) -> &db::Db {
        self.inner.playback.db()
    }

    fn now(&self) -> i64 {
        self.inner.playback.wall_ms()
    }

    fn file_path(&self, file: Uuid) -> PathBuf {
        self.inner.folder.join(format!("{}.mp4", file.simple()))
    }

    fn subtitle_path(&self, file: Uuid, track: i64) -> PathBuf {
        self.inner.folder.join(format!("{}.{track}.vtt", file.simple()))
    }

    /// Queues what a stop left: each profile's next turn, and the files
    /// converting when it stopped (their jobs are kept, and this only
    /// makes sure).
    pub async fn resume(&self) -> Result<(), DbError> {
        // A file being taken when the server stopped is taken again.
        if let Ok(mut entries) = tokio::fs::read_dir(&self.inner.folder).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry.file_name().to_string_lossy().ends_with(".part")
                    && let Err(err) = tokio::fs::remove_file(entry.path()).await
                {
                    tracing::warn!("a converted download cut short can't be removed: {err}");
                }
            }
        }
        let profiles: Vec<Uuid> =
            sqlx::query_scalar!(r#"SELECT DISTINCT profile_id AS "id!: Uuid" FROM downloads WHERE state = 'queued'"#)
                .fetch_all(self.db().read())
                .await?;
        for profile in profiles {
            self.queue_next(profile).await?;
        }
        if let Some(jobs) = self.inner.jobs.get() {
            // Those under way, and those holding a person's turn: their jobs
            // may have ended without them.
            let converting: Vec<Uuid> = sqlx::query_scalar!(
                r#"SELECT id AS "id!: Uuid" FROM download_files
                   WHERE state = 'converting' OR (state = 'queued' AND turn_of IS NOT NULL)"#
            )
            .fetch_all(self.db().read())
            .await?;
            for file in converting {
                jobs.queue(DOWNLOADS, &file.to_string(), Class::Upkeep, false).await?;
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Devices
    // ---------------------------------------------------------------------

    /// Says what a device of `account` is called, and whether it keeps
    /// downloads (playback.md#converted-downloads): a target only while it
    /// does.
    pub async fn set_device(&self, account: Uuid, device: Uuid, name: &str, keeps: bool) -> Result<(), DownloadError> {
        let name = own_name(name);
        if name.is_empty() {
            return Err(DownloadError::DeviceName);
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        // Browsers come and go (site data cleared, a private window), and
        // each is a new device: those long unseen make room.
        let (_, forgotten) = forget_devices(&mut tx, Some(account), Some(device), now).await?;
        if !room_for_browser(&mut tx, account, device).await? {
            return Err(DownloadError::TooManyDevices);
        }
        // An app's device is the app's to say: a browser never takes it.
        let set = sqlx::query!(
            "INSERT INTO account_devices (account_id, id, name, keeps, seen) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, keeps = excluded.keeps,
                 seen = excluded.seen
             WHERE account_devices.app IS NULL",
            account,
            device,
            name,
            keeps,
            now
        )
        .execute(&mut *tx)
        .await?;
        if set.rows_affected() == 0 {
            return Err(DownloadError::NotFound);
        }
        tx.commit().await?;
        self.tell(forgotten);
        Ok(())
    }

    /// Says a Jellyfin app on a device of `account` was heard from
    /// (jellyfin.md#downloads): `device` is the app's device's id, `app`
    /// and `name` as it names itself and the device ("Swiftfin", "iPad"),
    /// `device_id` its own `DeviceId`, by which removing it signs it out.
    /// Up to [`DEVICES_AT_MOST`] an account, apart from browsers'; past
    /// it, the longest unseen not renamed makes way (an app reinstalled,
    /// or jellyfin-web in a cleared browser, is a new device each time),
    /// and with every one renamed a new one isn't kept.
    pub async fn app_device(
        &self,
        account: Uuid,
        device: Uuid,
        app: &str,
        name: &str,
        device_id: &str,
    ) -> Result<(), DownloadError> {
        let (app, name) = (own_name(app), own_name(name));
        let app = if app.is_empty() { "App".to_owned() } else { app };
        let shown: String = if name.is_empty() { app.clone() } else { format!("{app} · {name}") };
        let shown: String = shown.chars().take(NAME_AT_MOST).collect();
        let now = self.now();
        let mut tx = self.db().write().await?;
        let known = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "n!: i64" FROM account_devices
               WHERE account_id = ?1 AND id <> ?2 AND app IS NOT NULL"#,
            account,
            device
        )
        .fetch_one(&mut *tx)
        .await?;
        if known >= DEVICES_AT_MOST {
            let made_way = sqlx::query!(
                "DELETE FROM account_devices WHERE account_id = ?1 AND id = (
                     SELECT id FROM account_devices
                     WHERE account_id = ?1 AND id <> ?2 AND app IS NOT NULL AND chosen IS NULL
                     ORDER BY seen, id LIMIT 1)",
                account,
                device
            )
            .execute(&mut *tx)
            .await?;
            if made_way.rows_affected() == 0 {
                return Err(DownloadError::TooManyDevices);
            }
        }
        sqlx::query!(
            "INSERT INTO account_devices (account_id, id, name, keeps, seen, app, app_device_id)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6)
             ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, seen = excluded.seen,
                 app = excluded.app, app_device_id = excluded.app_device_id
             WHERE account_devices.app IS NOT NULL",
            account,
            device,
            shown,
            now,
            app,
            device_id
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The account's Jellyfin apps' devices' ids: a profile whose chosen
    /// devices are only these makes no converted downloads
    /// (accounts.md#downloads).
    pub async fn app_ids(&self, account: Uuid) -> Result<HashSet<Uuid>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM account_devices WHERE account_id = ?1 AND app IS NOT NULL"#,
            account
        )
        .fetch_all(self.db().read())
        .await?
        .into_iter()
        .collect())
    }

    /// The account's devices that keep downloads, and its Jellyfin apps'
    /// devices, the last seen first.
    pub async fn devices(&self, account: Uuid) -> Result<Vec<Device>, DbError> {
        Ok(sqlx::query_as!(
            Device,
            r#"SELECT id AS "id!: Uuid", app, IFNULL(chosen, name) AS "name!: String", name AS own_name, seen,
                      keeps AS "keeps!: bool", remove_watched AS "remove_watched!: bool"
               FROM account_devices
               WHERE account_id = ?1 AND (keeps = 1 OR app IS NOT NULL) ORDER BY seen DESC, id"#,
            account
        )
        .fetch_all(self.db().read())
        .await?)
    }

    /// One of `account`'s devices, whether or not it keeps downloads.
    pub async fn device(&self, account: Uuid, device: Uuid) -> Result<Option<Device>, DbError> {
        Ok(sqlx::query_as!(
            Device,
            r#"SELECT id AS "id!: Uuid", app, IFNULL(chosen, name) AS "name!: String", name AS own_name, seen,
                      keeps AS "keeps!: bool", remove_watched AS "remove_watched!: bool"
               FROM account_devices WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?)
    }

    /// The name the person gave `account`'s device `device`, if they gave
    /// one: what Activity, History and the queue call it.
    pub async fn chosen_name(&self, account: Uuid, device: Uuid) -> Result<Option<String>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT chosen AS "chosen!: String" FROM account_devices
               WHERE account_id = ?1 AND id = ?2 AND chosen IS NOT NULL"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?)
    }

    /// A browser of `account` connected (its remote socket's `hello`):
    /// recorded, as `said` names it ("Chrome on Mac"), if it isn't
    /// yet, but neither its own name nor when it was last used changes for
    /// one that is. Its record, or `None` where it isn't recorded: the
    /// account has no room for it ([`DEVICES_AT_MOST`]), or the id is an app's.
    pub async fn browser_connected(
        &self,
        account: Uuid,
        device: Uuid,
        said: &str,
    ) -> Result<Option<Connected>, DbError> {
        let own = own_name(said);
        let found = sqlx::query!(
            r#"SELECT chosen, seen, name, app IS NOT NULL AS "app!: bool" FROM account_devices
               WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?;
        match found {
            Some(row) if row.app => return Ok(None),
            // One named before it was recorded takes its own name now.
            Some(row) if !row.name.is_empty() || own.is_empty() => {
                return Ok(Some(Connected { chosen: row.chosen, seen: row.seen }));
            }
            _ => {}
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        let (_, forgotten) = forget_devices(&mut tx, Some(account), Some(device), now).await?;
        let room = room_for_browser(&mut tx, account, device).await?;
        let row = sqlx::query!(
            r#"INSERT INTO account_devices (account_id, id, name, keeps, seen)
               SELECT ?1, ?2, ?3, 0, ?4
               WHERE ?5 OR EXISTS (SELECT 1 FROM account_devices WHERE account_id = ?1 AND id = ?2)
               ON CONFLICT (account_id, id) DO UPDATE SET name = IIF(name = '', excluded.name, name)
               WHERE account_devices.app IS NULL
               RETURNING chosen, seen"#,
            account,
            device,
            own,
            now,
            room
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        self.tell(forgotten);
        Ok(row.map(|r| Connected { chosen: r.chosen, seen: r.seen }))
    }

    /// A browser of `account` was used at `at` (a tab of it focused, shown
    /// or playing): when it was last seen moves on.
    pub async fn browser_used(&self, account: Uuid, device: Uuid, at: i64) -> Result<(), DbError> {
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE account_devices SET seen = ?3 WHERE account_id = ?1 AND id = ?2 AND app IS NULL AND seen < ?3",
            account,
            device,
            at
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// How many downloads each of `account`'s profiles (only `profile`'s,
    /// given one) has on each device or coming to it, and their bytes,
    /// `first`'s first, then by name: what ends with a device removed, and
    /// the space each takes there. Those still to be removed are there
    /// until they are.
    pub async fn on_devices(
        &self,
        account: Uuid,
        profile: Option<Uuid>,
        first: Uuid,
    ) -> Result<Vec<OnDevice>, DbError> {
        Ok(sqlx::query!(
            r#"SELECT d.device_id AS "device!: Uuid", d.profile_id AS "profile!: Uuid", p.name AS "name!: String",
                      COUNT(*) AS "count!: i64", IFNULL(SUM(IFNULL(d.bytes, f.bytes)), 0) AS "bytes!: i64"
               FROM downloads d JOIN profiles p ON p.id = d.profile_id
               LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.account_id = ?1 AND (?2 IS NULL OR d.profile_id = ?2) AND d.device_id IS NOT NULL
                 AND (d.holds OR d.state = 'on_device'
                      OR (d.state = 'failed' AND d.remove = 1))
               GROUP BY d.device_id, d.profile_id
               ORDER BY 1, d.profile_id = ?3 DESC, p.name, d.profile_id"#,
            account,
            profile,
            first
        )
        .fetch_all(self.db().read())
        .await?
        .into_iter()
        .map(|r| OnDevice {
            device: r.device,
            profile: r.profile,
            name: r.name,
            count: u32::try_from(r.count).unwrap_or(u32::MAX),
            bytes: u64::try_from(r.bytes).unwrap_or(0),
        })
        .collect())
    }

    /// Renames one of `account`'s devices, or says whether it removes
    /// downloads once watched: the person's choices, which the device's own
    /// word ([`Downloads::set_device`]) never replaces. The device as it
    /// is then.
    pub async fn change_device(
        &self,
        account: Uuid,
        device: Uuid,
        change: DeviceChange,
    ) -> Result<Device, DownloadError> {
        let chosen = match change.name {
            Some(Some(name)) => {
                // Spaces run together, as the person sees them.
                let name: String = name
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if name.chars().count() > CHOSEN_NAME_AT_MOST {
                    return Err(DownloadError::ChosenName);
                }
                Some((!name.is_empty()).then_some(name))
            }
            Some(None) => Some(None),
            None => None,
        };
        let mut tx = self.db().write().await?;
        let device = sqlx::query_as!(
            Device,
            r#"UPDATE account_devices SET
                   -- The device's own name, chosen, is no name of its own.
                   chosen = CASE WHEN ?3 THEN NULLIF(?4, name) ELSE chosen END,
                   remove_watched = IFNULL(?5, remove_watched)
               WHERE account_id = ?1 AND id = ?2
               RETURNING id AS "id!: Uuid", app, IFNULL(chosen, name) AS "name!: String", name AS "own_name!: String",
                         seen AS "seen!: i64", keeps AS "keeps!: bool", remove_watched AS "remove_watched!: bool""#,
            account,
            device,
            chosen.is_some(),
            chosen.flatten(),
            change.remove_watched
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        tx.commit().await?;
        Ok(device)
    }

    /// Forgets one of `account`'s devices, as the person asks: its
    /// downloads end, those under way canceled and those on it to go at
    /// its next check-in, when it's added again as a new device (with its
    /// own name, removing nothing once watched).
    pub async fn remove_device(&self, account: Uuid, device: Uuid) -> Result<DeviceRemoved, DownloadError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let gone = sqlx::query!(
            "DELETE FROM account_devices WHERE account_id = ?1 AND id = ?2 RETURNING app_device_id",
            account,
            device
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        // What's on it is told to go when it checks in again; the rest ends
        // now. Kept for a device that may never come back as long as an
        // unseen device is (clear.rs).
        let told = sqlx::query!(
            r#"UPDATE downloads SET remove = 1, ended = ?3
               WHERE account_id = ?1 AND device_id = ?2 AND state = 'on_device'
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid""#,
            account,
            device,
            now
        )
        .fetch_all(&mut *tx)
        .await?;
        for download in &told {
            forget_keys(&mut tx, download.id).await?;
        }
        let ended = sqlx::query!(
            r#"DELETE FROM downloads
               WHERE account_id = ?1 AND device_id = ?2 AND state <> 'on_device'
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid", file_id AS "file?: Uuid""#,
            account,
            device
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let files: HashSet<Uuid> = ended.iter().filter_map(|d| d.file).collect();
        for file in files {
            self.release(file).await?;
        }
        let profiles: HashSet<Uuid> = ended.iter().map(|d| d.profile).chain(told.iter().map(|d| d.profile)).collect();
        for profile in profiles {
            self.queue_next(profile).await?;
        }
        self.tell(ended.into_iter().map(|d| (d.profile, d.id)).chain(told.into_iter().map(|d| (d.profile, d.id))));
        Ok(DeviceRemoved { app_device_id: gone.app_device_id })
    }

    async fn device_keeps(&self, account: Uuid, device: Uuid) -> Result<Option<bool>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT keeps AS "keeps!: bool" FROM account_devices WHERE account_id = ?1 AND id = ?2"#,
            account,
            device
        )
        .fetch_optional(self.db().read())
        .await?)
    }

    // ---------------------------------------------------------------------
    // Asking, listing, cancelling
    // ---------------------------------------------------------------------

    /// Asks for downloads, one per work, all or none: the profile's
    /// limits, its access to each work, and [`PER_PROFILE`] are checked
    /// first. Each takes the file made for the same already, or waits on
    /// its conversion; the first's conversion is Waiting.
    pub async fn ask(&self, asker: &Asker, ask: Ask) -> Result<Vec<Download>, DownloadError> {
        if !asker.allowed {
            return Err(DownloadError::NotFound);
        }
        let mut seen = HashSet::new();
        let works: Vec<Uuid> = ask.works.iter().copied().filter(|w| seen.insert(*w)).collect();
        if works.is_empty() || works.len() > ASK_AT_MOST {
            return Err(DownloadError::Works);
        }
        if ask.copy.is_some() && works.len() != 1 {
            return Err(DownloadError::CopyOfOne);
        }
        let device = ask.device;
        if self.device_keeps(asker.account, device).await? != Some(true) {
            return Err(DownloadError::NotFound);
        }
        // To a device its limits let it download to; another than the one
        // asking, only with leave to send.
        if asker.devices.as_ref().is_some_and(|devices| !devices.contains(&device)) {
            return Err(DownloadError::NotThere);
        }
        if ask.from != Some(device) && !asker.send {
            return Err(DownloadError::NotSent);
        }
        // Checked again below, where it counts: here, before the work.
        if self.held(asker.profile).await?.saturating_add(works.len()) > PER_PROFILE {
            return Err(DownloadError::LimitReached);
        }
        let catalog = self.inner.playback.catalog();
        // Read once for every work.
        let wanted = catalog.tracks_wanted(asker.profile).await;
        // The subtitles chosen for each, where none are asked for.
        let chosen = match ask.subtitles {
            Some(_) => HashMap::new(),
            None => crate::subtitles::chosen_of(catalog, asker.profile, &works).await,
        };
        let mut plans = Vec::with_capacity(works.len());
        for work in &works {
            let found = catalog.work_to_play(&asker.access, *work).await?.ok_or(DownloadError::NotFound)?;
            let addressed = self.at_an_address(&found).await?;
            let audio = wanted.audio.languages(found.original_language.as_deref());
            let subtitles = Wanted::kept(chosen.get(work).cloned(), wanted.subtitles.clone());
            plans.push((found.id, plan(&found, ask.copy, &ask, &audio, &subtitles, &addressed)?));
        }
        let now = self.now();
        let mut made = Vec::with_capacity(plans.len());
        let mut first_file = None;
        let mut stale = Vec::new();
        let mut tx = self.db().write().await?;
        // Two asks at once each counted before the other's were made.
        if held_in(&mut tx, asker.profile).await?.saturating_add(works.len()) > PER_PROFILE {
            return Err(DownloadError::LimitReached);
        }
        for (n, (work, plan)) in plans.iter().enumerate() {
            let (file, state) =
                find_or_make_file(&mut tx, self.inner.playback.context(), plan, now, &mut stale).await?;
            let id = self.inner.playback.context().new_id();
            let (size, state_name, subtitles) = (plan.size.as_str(), state.as_str(), json(&plan.subtitles));
            let ready = (state == State::Ready).then_some(now);
            sqlx::query!(
                "INSERT INTO downloads (id, account_id, profile_id, device_id, work_id, copy_id, size, audio, burned,
                     subtitles, file_id, state, asked, ready)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                id,
                asker.account,
                asker.profile,
                device,
                work,
                plan.copy,
                size,
                plan.audio,
                plan.burned,
                subtitles,
                file,
                state_name,
                now,
                ready
            )
            .execute(&mut *tx)
            .await?;
            if n == 0 && state != State::Ready {
                first_file = Some(file);
            }
            made.push(id);
        }
        tx.commit().await?;
        self.remove_stale(stale).await;
        if let (Some(file), Some(jobs)) = (first_file, self.inner.jobs.get()) {
            jobs.queue(DOWNLOADS, &file.to_string(), Class::Waiting, true).await?;
        }
        self.queue_next(asker.profile).await?;
        self.changed(asker.profile, made.clone());
        let listed = self.list(asker.profile).await?;
        Ok(listed.into_iter().filter(|d| made.contains(&d.id)).collect())
    }

    /// A work's copies at an address (a `.strm` file's): not offered.
    async fn at_an_address(&self, work: &WorkToPlay) -> Result<HashSet<Uuid>, DbError> {
        let mut addressed = HashSet::new();
        for copy in &work.copies {
            let at = sqlx::query_scalar!(
                r#"SELECT 1 AS "x!: i64" FROM copy_parts p JOIN files f ON f.id = p.file_id
                   WHERE p.copy_id = ?1 AND f.strm_address IS NOT NULL LIMIT 1"#,
                copy.id
            )
            .fetch_optional(self.db().read())
            .await?;
            if at.is_some() {
                addressed.insert(copy.id);
            }
        }
        Ok(addressed)
    }

    /// How many of `profile`'s downloads hold something on the server.
    async fn held(&self, profile: Uuid) -> Result<usize, DbError> {
        let mut read = self.db().read().acquire().await?;
        held_in(&mut read, profile).await
    }

    /// `profile`'s downloads, the latest asked first.
    pub async fn list(&self, profile: Uuid) -> Result<Vec<Download>, DbError> {
        self.listed(profile, LISTED_AT_MOST).await
    }

    /// The latest downloads of `account`'s profiles but `profile`, with
    /// each profile's id and name: what a manager sees past its own.
    pub async fn list_others(&self, account: Uuid, profile: Uuid) -> Result<Vec<(Uuid, String, Download)>, DbError> {
        let others = sqlx::query!(
            r#"SELECT DISTINCT p.id AS "id!: Uuid", p.name AS "name!: String"
               FROM downloads d JOIN profiles p ON p.id = d.profile_id
               WHERE d.account_id = ?1 AND d.profile_id != ?2
               ORDER BY p.name, p.id"#,
            account,
            profile
        )
        .fetch_all(self.db().read())
        .await?;
        let mut listed = Vec::new();
        for other in others {
            for download in self.listed(other.id, LISTED_AT_MOST).await? {
                listed.push((other.id, other.name.clone(), download));
            }
        }
        Ok(listed)
    }

    /// `profile`'s latest `most` downloads, the latest asked first.
    async fn listed(&self, profile: Uuid, most: i64) -> Result<Vec<Download>, DbError> {
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.work_id AS "work!: Uuid", IFNULL(w.title, '') AS "title!: String",
                      d.copy_id AS "copy!: Uuid", d.device_id AS "device!: Uuid",
                      d.size, d.state, d.error, d.remove AS "remove!: bool", d.asked, d.ready, d.collected,
                      d.fetched_to, f.progress AS "progress?: f64", f.started AS "started?: i64", f.started_progress AS "from?: f64",
                      IFNULL(f.bytes, d.bytes) AS "bytes?: i64"
               FROM downloads d
               LEFT JOIN works w ON w.id = d.work_id
               LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.profile_id = ?1
               ORDER BY d.asked DESC, d.id DESC
               LIMIT ?2"#,
            profile,
            most
        )
        .fetch_all(self.db().read())
        .await?;
        let now = self.now();
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let state = State::of(&r.state)?;
                let progress = (state == State::Converting).then_some(r.progress).flatten();
                Some(Download {
                    id: r.id,
                    work: r.work,
                    title: r.title,
                    copy: r.copy,
                    device: r.device,
                    size: Size::of(&r.size)?,
                    state,
                    progress,
                    left_ms: left_ms(progress, r.started.zip(r.from), now),
                    bytes: r.bytes.and_then(|b| u64::try_from(b).ok()).filter(|_| state != State::Waiting),
                    error: r.error,
                    removing: r.remove,
                    fetched: (state == State::Collecting).then(|| u64::try_from(r.fetched_to).unwrap_or(0)),
                    asked: r.asked,
                    ready: r.ready,
                    collected: r.collected,
                })
            })
            .collect())
    }

    /// The queue, for Activity: every download that holds something on
    /// the server (queued, converting, ready, collecting or waiting), of
    /// `profiles`, the oldest asked first, 2,000 at most.
    pub async fn queue(&self, profiles: &[Uuid]) -> Result<Vec<Queued>, DbError> {
        let profiles = catalog::ids_json(profiles);
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.profile_id AS "profile!: Uuid", d.work_id AS "work!: Uuid",
                      IFNULL(w.title, '') AS "title!: String", r.title AS "show?: String",
                      d.size, d.state, d.asked, d.ready, d.fetched_to, v.id AS "device?: Uuid",
                      IFNULL(v.chosen, v.name) AS "device_name?: String", v.seen AS "device_seen?: i64",
                      f.progress AS "progress?: f64", f.started AS "started?: i64", f.started_progress AS "from?: f64", f.bytes AS "bytes?: i64"
               FROM downloads d
               LEFT JOIN works w ON w.id = d.work_id
               LEFT JOIN works r ON r.id = w.root_id AND w.kind = 'episode'
               LEFT JOIN download_files f ON f.id = d.file_id
               LEFT JOIN account_devices v ON v.account_id = d.account_id AND v.id = d.device_id
               WHERE d.holds
                 AND d.profile_id IN (SELECT unhex(value) FROM json_each(?1))
               ORDER BY d.asked, d.id
               LIMIT ?2"#,
            profiles,
            ACTIVITY_AT_MOST
        )
        .fetch_all(self.db().read())
        .await?;
        let now = self.now();
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let state = State::of(&r.state)?;
                let progress = (state == State::Converting).then_some(r.progress).flatten();
                Some(Queued {
                    id: r.id,
                    profile: r.profile,
                    work: r.work,
                    title: r.title,
                    show: r.show,
                    device: r.device.zip(r.device_name).zip(r.device_seen).map(|((id, name), seen)| (id, name, seen)),
                    size: Size::of(&r.size)?,
                    state,
                    progress,
                    left_ms: left_ms(progress, r.started.zip(r.from), now),
                    // A waiting download has no file.
                    bytes: r.bytes.and_then(|b| u64::try_from(b).ok()),
                    fetched: (state == State::Collecting).then(|| u64::try_from(r.fetched_to).unwrap_or(0)),
                    asked: r.asked,
                    ready: r.ready,
                })
            })
            .collect())
    }

    /// How many downloads of `profiles` [`Downloads::queue`] lists, read
    /// alone.
    pub async fn queue_count(&self, profiles: &[Uuid]) -> Result<u64, DbError> {
        let profiles = catalog::ids_json(profiles);
        let count = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM downloads
               WHERE holds
                 AND profile_id IN (SELECT unhex(value) FROM json_each(?1))"#,
            profiles
        )
        .fetch_one(self.db().read())
        .await?;
        Ok(u64::try_from(count.min(ACTIVITY_AT_MOST)).unwrap_or(0))
    }

    /// Cancels one of `profile`'s downloads, or with `manage` any of
    /// `account`'s; one on a device is removed from it at its next check-in.
    pub async fn cancel(
        &self,
        account: Uuid,
        profile: Uuid,
        manage: bool,
        download: Uuid,
    ) -> Result<(), DownloadError> {
        let mut tx = self.db().write().await?;
        let row = sqlx::query!(
            r#"SELECT d.profile_id AS "profile!: Uuid", d.state, d.file_id AS "file?: Uuid", d.remove AS "remove!: bool",
                      -- Its device may yet check in, and be told to remove it.
                      EXISTS (SELECT 1 FROM account_devices v
                          WHERE v.account_id = d.account_id AND v.id = d.device_id)
                          AS "live!: bool"
               FROM downloads d WHERE d.id = ?1 AND d.account_id = ?2 AND (d.profile_id = ?3 OR ?4)"#,
            download,
            account,
            profile,
            manage
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        match State::of(&row.state) {
            // One being collected simply goes: its device drops what it
            // fetched of one its check-in no longer names.
            Some(State::OnDevice) if row.live => {
                sqlx::query!("UPDATE downloads SET remove = 1 WHERE id = ?1", download).execute(&mut *tx).await?;
                forget_keys(&mut tx, download).await?;
            }
            // Its device is still to be told to remove it: a device
            // removed, too, until it checks in again or is forgotten.
            _ if row.remove => {}
            _ => {
                sqlx::query!("DELETE FROM downloads WHERE id = ?1", download).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        if let Some(file) = row.file {
            self.release(file).await?;
        }
        self.changed(row.profile, vec![download]);
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Turns and files
    // ---------------------------------------------------------------------

    /// Queues `profile`'s next conversion as Upkeep, unless one holds its
    /// turn already: each person has one in line at a time, queued as the
    /// last ended, so people take turns, oldest asked first.
    async fn queue_next(&self, profile: Uuid) -> Result<(), DbError> {
        let Some(jobs) = self.inner.jobs.get() else { return Ok(()) };
        let mut tx = self.db().write().await?;
        let holding = sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM download_files WHERE turn_of = ?1 AND state IN ('queued', 'converting')
               LIMIT 1"#,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?;
        if holding.is_some() {
            return Ok(());
        }
        let next = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM downloads d JOIN download_files f ON f.id = d.file_id
               WHERE d.profile_id = ?1 AND d.state = 'queued' AND f.state = 'queued' AND f.turn_of IS NULL
               ORDER BY d.asked, d.id LIMIT 1"#,
            profile
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(file) = next else { return Ok(()) };
        sqlx::query!("UPDATE download_files SET turn_of = ?1 WHERE id = ?2", profile, file).execute(&mut *tx).await?;
        tx.commit().await?;
        jobs.queue(DOWNLOADS, &file.to_string(), Class::Upkeep, false).await
    }

    /// Whether a download still needs `file`: one that isn't yet on its
    /// device or ended.
    async fn needed(&self, file: Uuid) -> Result<bool, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM downloads
               WHERE file_id = ?1 AND holds LIMIT 1"#,
            file
        )
        .fetch_optional(self.db().read())
        .await?
        .is_some())
    }

    /// Lets `file` go once no download needs it. A ready one is kept, for
    /// another download of the same to take, until the clear-up lets it go
    /// (clear.rs); one not yet made goes, as [`Downloads::discard`] has it.
    async fn release(&self, file: Uuid) -> Result<(), DbError> {
        self.let_go(file, true).await.map(drop)
    }

    /// Removes `file` unless a download needs it, kept or not: its row,
    /// and what's in `conversions/`, and a conversion under way sees it
    /// gone, and stops. The bytes it freed, if it went.
    async fn discard(&self, file: Uuid) -> Result<Option<u64>, DbError> {
        self.let_go(file, false).await
    }

    /// [`Downloads::release`] where `keep`, else [`Downloads::discard`]:
    /// the bytes freed, if it went.
    async fn let_go(&self, file: Uuid, keep: bool) -> Result<Option<u64>, DbError> {
        let mut tx = self.db().write().await?;
        let kept = keep
            && sqlx::query!(
                "UPDATE download_files SET kept = IFNULL(kept, ?2) WHERE id = ?1 AND state = 'ready' AND NOT EXISTS (
                     SELECT 1 FROM downloads WHERE file_id = ?1
                         AND holds)",
                file,
                self.now()
            )
            .execute(&mut *tx)
            .await?
            .rows_affected()
                > 0;
        let gone = if kept {
            None
        } else {
            sqlx::query!(
                r#"DELETE FROM download_files WHERE id = ?1 AND NOT EXISTS (
                       SELECT 1 FROM downloads WHERE file_id = ?1
                           AND holds)
                   RETURNING subtitles, turn_of AS "turn_of?: Uuid", IFNULL(bytes, 0) AS "bytes!: i64""#,
                file
            )
            .fetch_optional(&mut *tx)
            .await?
        };
        tx.commit().await?;
        let Some(gone) = gone else { return Ok(None) };
        self.remove_files(file, &parse_tracks(&gone.subtitles)).await;
        // It held its person's turn: their next is queued.
        if let Some(profile) = gone.turn_of {
            self.queue_next(profile).await?;
        }
        Ok(Some(u64::try_from(gone.bytes).unwrap_or(0)))
    }

    /// What was made of kept files [`find_or_make_file`] let go.
    async fn remove_stale(&self, stale: Vec<(Uuid, String)>) {
        for (file, subtitles) in stale {
            self.remove_files(file, &parse_tracks(&subtitles)).await;
        }
    }

    async fn remove_files(&self, file: Uuid, subtitles: &[i64]) {
        let mut paths = vec![self.file_path(file)];
        paths.extend(subtitles.iter().map(|t| self.subtitle_path(file, *t)));
        for path in paths {
            match tokio::fs::remove_file(&path).await {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => tracing::warn!(%file, "a converted download's file can't be removed: {err}"),
            }
        }
    }

    // ---------------------------------------------------------------------
    // Collecting
    // ---------------------------------------------------------------------

    /// The account's other profiles with downloads meant for `device`:
    /// whose limits a check-in there by `profile` needs.
    pub async fn others_here(&self, account: Uuid, profile: Uuid, device: Uuid) -> Result<Vec<Uuid>, DbError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT DISTINCT profile_id AS "profile!: Uuid" FROM downloads
               WHERE account_id = ?1 AND profile_id != ?2 AND device_id = ?3"#,
            account,
            profile,
            device
        )
        .fetch_all(self.db().read())
        .await?)
    }

    /// A device's check-in by `profile`: what to collect, wait for, keep or
    /// remove of every download the account's profiles have for it, as a
    /// device collects for each of them. Each is judged by its own
    /// profile's limits (`holders`, which hold `profile`'s and those of
    /// [`Downloads::others_here`]): those its profile may no longer reach
    /// (its limits allow no downloads, or a work it doesn't see) fail, and
    /// any on the device are to be removed. With a profile's offline
    /// limit, what's on the device plays that long from now.
    pub async fn check_in(
        &self,
        account: Uuid,
        profile: Uuid,
        device: Uuid,
        holders: &HashMap<Uuid, Holder>,
    ) -> Result<CheckIn, DownloadError> {
        let Some(own) = holders.get(&profile) else { return Err(DownloadError::NotFound) };
        let now = self.now();
        let mut tx = self.db().write().await?;
        let found = sqlx::query!(
            // One only connected (it was removed, and connected again
            // before checking in) says again that it keeps downloads.
            r#"UPDATE account_devices SET seen = ?3 WHERE account_id = ?1 AND id = ?2 AND app IS NULL AND keeps = 1
               RETURNING remove_watched AS "remove_watched!: bool""#,
            account,
            device,
            now
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        tx.commit().await?;
        let remove_watched = found.remove_watched;
        let rows = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.profile_id AS "profile!: Uuid", d.size, d.work_id AS "work!: Uuid", d.state,
                      d.remove AS "remove!: bool", d.file_id AS "file?: Uuid",
                      d.subtitles AS "asked_subtitles!: String", d.collected, d.copy_id AS "copy!: Uuid",
                      f.state AS "file_state?: String", f.bytes AS "bytes?: i64", f.chunks AS "chunks?: String",
                      f.subtitles AS "file_subtitles?: String", f.copy_id AS "file_copy?: Uuid"
               FROM downloads d LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.account_id = ?1 AND d.device_id = ?2
               ORDER BY d.asked, d.id"#,
            account,
            device
        )
        .fetch_all(self.db().read())
        .await?;
        // Each download is judged by its own profile's limits.
        let catalog = self.inner.playback.catalog();
        let mut reach: HashMap<Uuid, (HashSet<Uuid>, HashSet<Uuid>)> = HashMap::new();
        for (whose, holder) in holders {
            let works: Vec<Uuid> = rows.iter().filter(|r| r.profile == *whose).map(|r| r.work).collect();
            let copies: Vec<Uuid> = rows.iter().filter(|r| r.profile == *whose).map(|r| r.copy).collect();
            let sees = catalog.keeps_all(&holder.access, &works).await?;
            let out_of_reach = catalog.copies_out_of_reach(&holder.access, &copies, false).await?;
            reach.insert(*whose, (sees, out_of_reach));
        }
        let mut order: Vec<Uuid> = Vec::new();
        let mut theirs: Vec<(Uuid, Uuid, Uuid, Uuid, Size)> = Vec::new();
        let mut actions: HashMap<Uuid, (Action, Option<Collect>)> = HashMap::new();
        let mut released = Vec::new();
        let mut changed: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        let mut requeue: HashSet<Uuid> = HashSet::new();
        let mut kept = Vec::new();
        let mut languages: HashMap<Uuid, HashMap<i64, Option<String>>> = HashMap::new();
        for row in rows {
            let Some(state) = State::of(&row.state) else { continue };
            let (Some(holder), Some((sees, out_of_reach))) = (holders.get(&row.profile), reach.get(&row.profile))
            else {
                continue;
            };
            if row.profile == profile {
                order.push(row.id);
            } else {
                let Some(size) = Size::of(&row.size) else { continue };
                theirs.push((row.id, row.profile, row.work, row.copy, size));
            }
            let lost = !holder.allowed || !sees.contains(&row.work) || out_of_reach.contains(&row.copy);
            let action = if lost && state != State::Failed {
                // On the device, or on its way there: it's to go.
                let remove = matches!(state, State::OnDevice | State::Collecting);
                self.fail(row.id, why::NOT_ALLOWED, remove).await?;
                released.extend(row.file);
                changed.entry(row.profile).or_default().push(row.id);
                if remove { Action::Remove } else { Action::None }
            } else if row.remove {
                Action::Remove
            } else {
                match state {
                    State::Queued | State::Converting => Action::Wait,
                    State::Waiting => {
                        // Its device is back: made again.
                        self.make_again(row.id).await?;
                        requeue.insert(row.profile);
                        changed.entry(row.profile).or_default().push(row.id);
                        Action::Wait
                    }
                    State::Ready | State::Collecting => {
                        let file = row.file.filter(|_| row.file_state.as_deref() == Some("ready"));
                        match (file, row.bytes.and_then(|b| u64::try_from(b).ok())) {
                            (Some(_), Some(bytes)) => {
                                let key = self.new_key(row.id, now).await?;
                                let asked = parse_tracks(&row.asked_subtitles);
                                let made = parse_tracks(row.file_subtitles.as_deref().unwrap_or("[]"));
                                let languages = match row.file_copy {
                                    Some(copy) if !asked.is_empty() => match languages.entry(copy) {
                                        Entry::Occupied(known) => known.into_mut(),
                                        Entry::Vacant(new) => new.insert(self.subtitle_languages(copy).await),
                                    },
                                    _ => &HashMap::new(),
                                };
                                let collect = Collect {
                                    key,
                                    key_expires: now.saturating_add(KEY_LASTS_MS),
                                    bytes,
                                    chunk_bytes: CHUNK_BYTES,
                                    chunks: row.chunks.as_deref().map(parse_hashes).unwrap_or_default(),
                                    subtitles: asked
                                        .into_iter()
                                        .filter(|t| made.contains(t))
                                        .map(|t| (t, languages.get(&t).cloned().flatten()))
                                        .collect(),
                                };
                                actions.insert(row.id, (Action::Collect, Some(collect)));
                                continue;
                            }
                            _ => Action::Wait,
                        }
                    }
                    State::OnDevice => {
                        kept.push(row.id);
                        Action::Keep
                    }
                    State::Failed => Action::None,
                }
            };
            actions.insert(row.id, (action, None));
        }
        if !kept.is_empty() {
            let mut tx = self.db().write().await?;
            for id in kept {
                sqlx::query!("UPDATE downloads SET seen = ?2 WHERE id = ?1", id, now).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        for file in released {
            self.release(file).await?;
        }
        for whose in requeue {
            self.queue_next(whose).await?;
        }
        for (whose, ids) in changed {
            self.changed(whose, ids);
        }
        // Every one, the oldest asked first, as they're to be collected.
        let mut listed: HashMap<Uuid, Download> =
            self.listed(profile, i64::MAX).await?.into_iter().map(|d| (d.id, d)).collect();
        let mut watched: HashMap<Uuid, Option<i64>> = HashMap::new();
        let mut downloads = Vec::with_capacity(order.len());
        for id in order {
            let Some(download) = listed.remove(&id) else { continue };
            let Some((action, collect)) = actions.remove(&id) else { continue };
            // Where it counts as watched, for a device that removes it then.
            let watched_from = match (remove_watched, action) {
                (true, Action::Collect | Action::Keep) => match watched.entry(download.copy) {
                    Entry::Occupied(known) => *known.get(),
                    Entry::Vacant(new) => *new.insert(self.watched_from(download.copy).await?),
                },
                _ => None,
            };
            downloads.push(CheckedIn { download, action, collect, watched_from });
        }
        let until = |days: Option<u32>| days.map(|days| now.saturating_add(i64::from(days).saturating_mul(DAY_MS)));
        let mut others = Vec::with_capacity(theirs.len());
        for (id, whose, work, copy, size) in theirs {
            let Some((action, collect)) = actions.remove(&id) else { continue };
            let watched_from = match (remove_watched, action) {
                (true, Action::Collect | Action::Keep) => match watched.entry(copy) {
                    Entry::Occupied(known) => *known.get(),
                    Entry::Vacant(new) => *new.insert(self.watched_from(copy).await?),
                },
                _ => None,
            };
            let play_until = until(holders.get(&whose).and_then(|h| h.offline_days));
            others.push(ForAnother { id, profile: whose, work, size, action, collect, watched_from, play_until });
        }
        // What the account's other profiles keep here, or have coming, as
        // the check-in leaves them: one total, for the device's count of its
        // space. Those still to be removed are here until they are.
        let others_bytes = sqlx::query_scalar!(
            r#"SELECT IFNULL(SUM(IFNULL(d.bytes, f.bytes)), 0) AS "bytes!: i64"
               FROM downloads d LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.account_id = ?1 AND d.profile_id != ?2 AND d.device_id = ?3
                 AND (d.holds OR d.state = 'on_device'
                      OR (d.state = 'failed' AND d.remove = 1))"#,
            account,
            profile,
            device
        )
        .fetch_one(self.db().read())
        .await?;
        let others_bytes = u64::try_from(others_bytes).unwrap_or(0);
        Ok(CheckIn { downloads, others, others_bytes, play_until: until(own.offline_days), remove_watched })
    }

    /// Where a copy counts as watched, in milliseconds: its credits, or
    /// most of its length (catalog.md#peoples-data).
    async fn watched_from(&self, copy: Uuid) -> Result<Option<i64>, DownloadError> {
        // The copy's whole length, as what was played is judged by.
        let duration = sqlx::query_scalar!(r#"SELECT duration AS "duration?: i64" FROM copies WHERE id = ?1"#, copy)
            .fetch_optional(self.db().read())
            .await?
            .flatten();
        let timeline = self.inner.playback.catalog().timeline_of(copy, None).await?;
        Ok(catalog::watched_from(duration, timeline.credits_from(duration)))
    }

    /// The languages of a copy's subtitle tracks, by index, from its probe.
    async fn subtitle_languages(&self, copy: Uuid) -> HashMap<i64, Option<String>> {
        let probe = sqlx::query_scalar!(
            r#"SELECT f.probe AS "probe!: String" FROM copy_parts p JOIN files f ON f.id = p.file_id
               WHERE p.copy_id = ?1 AND f.probe IS NOT NULL ORDER BY p.position LIMIT 1"#,
            copy
        )
        .fetch_optional(self.db().read())
        .await;
        let Ok(Some(probe)) = probe else { return HashMap::new() };
        let Ok(media) = serde_json::from_str::<MediaInfo>(&probe) else { return HashMap::new() };
        crate::subtitles::tracks(&media).map(|s| (s.index, crate::subtitles::language(s))).collect()
    }

    /// A new key for a download's file, lasting [`KEY_LASTS_MS`]; the
    /// newest [`KEYS_KEPT`] given before stay good as they were, so a fetch
    /// under way goes on, and the rest go.
    async fn new_key(&self, download: Uuid, now: i64) -> Result<String, DbError> {
        let key = self.inner.playback.new_key();
        let hash = key_hash(&key);
        let expires = now.saturating_add(KEY_LASTS_MS);
        let mut tx = self.db().write().await?;
        // The last few given stay good, so a fetch under way goes on; the
        // rest go.
        sqlx::query!(
            "DELETE FROM download_keys WHERE download_id = ?1 AND (expires <= ?2 OR hash NOT IN (
                 SELECT hash FROM download_keys WHERE download_id = ?1 ORDER BY expires DESC LIMIT ?3))",
            download,
            now,
            KEYS_KEPT
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO download_keys (hash, download_id, expires) VALUES (?1, ?2, ?3)",
            hash,
            download,
            expires
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(key)
    }

    /// The download a key opens, while it lasts, with its file ready and
    /// its account enabled. Access isn't checked here: the caller checks
    /// the profile's, and [`Downloads::refuse`]s it.
    pub async fn by_key(&self, key: &str) -> Result<Option<Keyed>, DbError> {
        if key.len() != KEY_LENGTH || !key.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            return Ok(None);
        }
        let hash = key_hash(key);
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.account_id AS "account!: Uuid", d.profile_id AS "profile!: Uuid",
                      d.work_id AS "work!: Uuid",
                      IFNULL(w.title, '') AS "title!: String", d.size, d.subtitles, d.state,
                      d.copy_id AS "copy!: Uuid",
                      f.id AS "file!: Uuid", f.bytes AS "bytes!: i64", f.subtitles AS "made!: String"
               FROM download_keys k
               JOIN downloads d ON d.id = k.download_id
               JOIN download_files f ON f.id = d.file_id
               JOIN accounts a ON a.id = d.account_id
               LEFT JOIN works w ON w.id = d.work_id
               WHERE k.hash = ?1 AND k.expires > ?2 AND a.disabled = 0 AND f.state = 'ready' AND f.bytes IS NOT NULL
                 AND d.state IN ('ready', 'collecting') AND d.remove = 0"#,
            hash,
            now
        )
        .fetch_optional(self.db().read())
        .await?;
        Ok(row.and_then(|r| {
            let made = parse_tracks(&r.made);
            Some(Keyed {
                account: r.account,
                id: r.id,
                profile: r.profile,
                work: r.work,
                copy: r.copy,
                title: r.title,
                size: Size::of(&r.size)?,
                path: self.file_path(r.file),
                bytes: u64::try_from(r.bytes).ok()?,
                subtitles: parse_tracks(&r.subtitles).into_iter().filter(|t| made.contains(t)).collect(),
                file: r.file,
                collecting: r.state == "collecting",
            })
        }))
    }

    /// A device asked for a download's file up to byte `to`: it's
    /// `collecting`, with when it last asked and how far it has got, which
    /// tell a collection that stalled.
    ///
    /// A chunk from `from` that passes a whole percent is told, so whoever
    /// follows it sees it move without asking.
    pub async fn fetching(&self, keyed: &Keyed, from: u64, to: u64) -> Result<(), DbError> {
        let now = self.now();
        let passes = percent(to, keyed.bytes) > percent(from, keyed.bytes);
        let to = i64::try_from(to).unwrap_or(i64::MAX);
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE downloads SET state = 'collecting', fetched = ?2, fetched_to = MAX(fetched_to, ?3)
             WHERE id = ?1 AND state IN ('ready', 'collecting')",
            keyed.id,
            now,
            to
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if !keyed.collecting {
            self.changed(keyed.profile, vec![keyed.id]);
        } else if passes {
            self.inner.changes.send(Changed { profile: keyed.profile, downloads: vec![keyed.id], progress: true });
        }
        Ok(())
    }

    /// The profile may no longer reach a download it's fetching: it fails,
    /// and its device removes what it has at its next check-in.
    pub async fn refuse(&self, keyed: &Keyed) -> Result<(), DbError> {
        self.fail(keyed.id, why::NOT_ALLOWED, true).await?;
        self.release(keyed.file).await?;
        self.changed(keyed.profile, vec![keyed.id]);
        Ok(())
    }

    /// Fails a download, its keys gone; `remove` asks its device to remove
    /// what it has.
    async fn fail(&self, download: Uuid, why: &str, remove: bool) -> Result<(), DbError> {
        let mut tx = self.db().write().await?;
        failed(&mut tx, download, why, remove, self.now()).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A `waiting` download whose device is back: its file is found or
    /// made again, and it's `queued` (or `ready`, when another download
    /// made the same meanwhile).
    async fn make_again(&self, download: Uuid) -> Result<(), DbError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let Some(row) = sqlx::query!(
            r#"SELECT copy_id AS "copy!: Uuid", size, audio, burned, subtitles FROM downloads
               WHERE id = ?1 AND state = 'waiting'"#,
            download
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(());
        };
        let Some(size) = Size::of(&row.size) else { return Ok(()) };
        let plan = FilePlan {
            copy: row.copy,
            size,
            audio: row.audio,
            burned: row.burned,
            subtitles: parse_tracks(&row.subtitles),
        };
        let mut stale = Vec::new();
        let (file, state) = find_or_make_file(&mut tx, self.inner.playback.context(), &plan, now, &mut stale).await?;
        let ready = (state == State::Ready).then_some(now);
        let state = state.as_str();
        sqlx::query!(
            "UPDATE downloads SET file_id = ?2, state = ?3, ready = ?4 WHERE id = ?1",
            download,
            file,
            state,
            ready
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.remove_stale(stale).await;
        Ok(())
    }

    /// What a device says of a download of `profile`'s it has or had.
    pub async fn report(
        &self,
        account: Uuid,
        profile: Uuid,
        manage: bool,
        device: Uuid,
        download: Uuid,
        reported: Reported,
    ) -> Result<(), DownloadError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        // Any of the account's profiles' for this device, as its check-in
        // covers them.
        let row = sqlx::query!(
            r#"SELECT profile_id AS "profile!: Uuid", state, remove AS "remove!: bool", file_id AS "file?: Uuid"
               FROM downloads WHERE id = ?1 AND account_id = ?2 AND device_id = ?3"#,
            download,
            account,
            device
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DownloadError::NotFound)?;
        // Another profile's is only reported collected: removed or failed,
        // by its own profile or a manager.
        if row.profile != profile && !manage && reported != Reported::OnDevice {
            return Err(DownloadError::NotYours);
        }
        let state = State::of(&row.state).ok_or(DownloadError::NotFound)?;
        match reported {
            Reported::OnDevice => match state {
                State::OnDevice => {}
                State::Ready | State::Collecting if !row.remove => {
                    sqlx::query!(
                        "UPDATE downloads SET state = 'on_device', collected = ?2, seen = ?2,
                             bytes = (SELECT bytes FROM download_files WHERE id = file_id)
                         WHERE id = ?1",
                        download,
                        now
                    )
                    .execute(&mut *tx)
                    .await?;
                    forget_keys(&mut tx, download).await?;
                }
                _ => return Err(DownloadError::NotNow),
            },
            // A failure stays listed, for the person to see why; it's off
            // the device now.
            Reported::Removed if state == State::Failed => {
                sqlx::query!("UPDATE downloads SET remove = 0 WHERE id = ?1", download).execute(&mut *tx).await?;
            }
            // Removed, as asked or by the person there: it goes.
            Reported::Removed => {
                sqlx::query!("DELETE FROM downloads WHERE id = ?1", download).execute(&mut *tx).await?;
            }
            // Couldn't be collected, or the browser lost it on its own: a
            // failure the person sees, and can ask for again. One being
            // removed simply goes.
            Reported::Failed if row.remove && state != State::Failed => {
                sqlx::query!("DELETE FROM downloads WHERE id = ?1", download).execute(&mut *tx).await?;
            }
            Reported::Failed => {
                if state.holds() || state == State::OnDevice {
                    failed(&mut tx, download, why::DEVICE, false, now).await?;
                }
            }
        }
        // One its device couldn't collect may be what's wrong (a chunk that
        // never matched its hash): never kept, so asking again makes it
        // afresh. Marked in this transaction, before anything can keep it.
        let suspect = reported == Reported::Failed && matches!(state, State::Ready | State::Collecting);
        if let (true, Some(file)) = (suspect, row.file) {
            sqlx::query!("UPDATE download_files SET source = NULL WHERE id = ?1", file).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        if let Some(file) = row.file {
            if suspect {
                self.discard(file).await?;
            } else {
                self.release(file).await?;
            }
        }
        self.changed(row.profile, vec![download]);
        Ok(())
    }

    // ---------------------------------------------------------------------
    // What devices haven't collected, for nudges
    // ---------------------------------------------------------------------

    /// What each device has waiting for it of every profile's downloads:
    /// ready and not collected, still to be made, being collected, and
    /// failed on the server since `failed_since`
    /// (notifications.md#downloads-by-web-push). Given once for each of
    /// its account's profiles, as whichever is subscribed there is told:
    /// a device collects for every profile of its account. None of a
    /// disabled account's.
    pub async fn waiting_on_devices(&self, failed_since: i64) -> Result<Vec<Waiting>, DbError> {
        let rows = sqlx::query!(
            r#"SELECT p.id AS "profile!: Uuid", v.id AS "device!: Uuid",
                      IFNULL(v.chosen, v.name) AS "name!: String", d.state, d.ready, d.fetched, d.ended, d.error, f.bytes AS "bytes?: i64"
               FROM downloads d
               JOIN account_devices v ON v.account_id = d.account_id AND v.id = d.device_id
               JOIN profiles p ON p.account_id = d.account_id
               -- A disabled account's devices are told nothing.
               JOIN accounts a ON a.id = d.account_id AND a.disabled = 0
               LEFT JOIN download_files f ON f.id = d.file_id
               WHERE d.remove = 0
                 AND (d.state IN ('queued', 'converting', 'ready', 'collecting')
                      OR (d.state = 'failed' AND d.ended > ?1
                          AND d.error IN ('conversion', 'copy_gone', 'gave_up', 'no_room')))
               ORDER BY p.id, v.id"#,
            failed_since
        )
        .fetch_all(self.db().read())
        .await?;
        let mut waiting: Vec<Waiting> = Vec::new();
        for row in rows {
            let same = waiting.last().is_some_and(|w| w.profile == row.profile && w.device == row.device);
            if !same {
                waiting.push(Waiting {
                    profile: row.profile,
                    device: row.device,
                    name: row.name,
                    ready: Vec::new(),
                    ready_bytes: 0,
                    converting: 0,
                    collecting: Vec::new(),
                    failed: Vec::new(),
                });
            }
            let Some(w) = waiting.last_mut() else { continue };
            match State::of(&row.state) {
                Some(State::Queued | State::Converting) => w.converting += 1,
                Some(State::Ready) => {
                    w.ready.push(row.ready.unwrap_or(0));
                    w.ready_bytes =
                        w.ready_bytes.saturating_add(row.bytes.and_then(|b| u64::try_from(b).ok()).unwrap_or(0));
                }
                Some(State::Collecting) => w.collecting.push(row.fetched.or(row.ready).unwrap_or(0)),
                Some(State::Failed) => w.failed.push((row.ended.unwrap_or(0), row.error.unwrap_or_default())),
                _ => {}
            }
        }
        Ok(waiting)
    }

    // ---------------------------------------------------------------------
    // Progress made offline
    // ---------------------------------------------------------------------

    /// What `device` played offline for `profile`: each kept as a progress
    /// report at its time, where it's newer than what the profile has
    /// (catalog.md#peoples-data), and each that passed watched as a play
    /// in History, on that device. A work the profile no longer sees, or a
    /// copy gone, is dropped. A device that removes downloads once watched
    /// is told to remove one that passed it, at its next check-in. How
    /// many were kept.
    pub async fn played_offline(
        &self,
        profile: Uuid,
        device: Uuid,
        access: &Access,
        plays: &[PlayedOffline],
    ) -> Result<usize, DownloadError> {
        let playback = &self.inner.playback;
        let catalog = playback.catalog();
        let now = self.now();
        let mut kept = 0;
        let mut watched = Vec::new();
        for played in plays {
            let Some(work) = catalog.work_to_play_kept(access, played.work).await? else { continue };
            let Some(copy) = work.copies.iter().find(|c| c.id == played.copy) else { continue };
            let position = played.position.max(0);
            let at = played.at.min(now);
            let timeline = catalog.timeline_of(copy.id, None).await?;
            let credits = timeline.credits_from(copy.duration);
            if catalog::past_watched(position, copy.duration, credits) {
                watched.push(copy.id);
            }
            let to = PlayedTo {
                profile,
                work: work.id,
                copy: copy.id,
                edition_key: copy.edition_key.clone(),
                position,
                duration: copy.duration,
                credits,
            };
            // An older report, or one sent again, is the server's already.
            if catalog.played_offline(&to, at).await?.is_none() {
                continue;
            }
            kept += 1;
            if catalog::past_watched(position, copy.duration, credits) {
                let played_ms = played.played.max(0);
                let row = PlayRow {
                    id: playback.context().new_id(),
                    profile,
                    work: work.id,
                    copy: copy.id,
                    device,
                    method: "direct",
                    started: at.saturating_sub(played_ms),
                    played: played_ms,
                    position,
                    duration: copy.duration,
                    finished: true,
                    ended: Some(at),
                    updated: now,
                };
                playback.write_play(&row).await?;
            }
        }
        self.remove_watched(profile, device, &watched).await?;
        Ok(kept)
    }

    /// Asks `device`, where it removes downloads once watched, to remove
    /// `profile`'s downloads of `copies` it has: played past watched there.
    async fn remove_watched(&self, profile: Uuid, device: Uuid, copies: &[Uuid]) -> Result<(), DbError> {
        if copies.is_empty() {
            return Ok(());
        }
        let copies = catalog::ids_json(copies);
        let mut tx = self.db().write().await?;
        let told = sqlx::query_scalar!(
            r#"UPDATE downloads SET remove = 1
               WHERE profile_id = ?1 AND device_id = ?2 AND state = 'on_device' AND remove = 0
                 AND copy_id IN (SELECT unhex(value) FROM json_each(?3))
                 AND EXISTS (SELECT 1 FROM account_devices v WHERE v.account_id = downloads.account_id
                     AND v.id = ?2 AND v.remove_watched = 1)
               RETURNING id AS "id!: Uuid""#,
            profile,
            device,
            copies
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        self.changed(profile, told);
        Ok(())
    }
}

/// What a download of `work` would be made of, as `ask` asks: the copy,
/// its size within the copy's, the audio track (of the language asked
/// for, else of the profile's `audio_languages` as playback chooses, else
/// the default), the subtitles beside it and one burned in.
fn plan(
    work: &WorkToPlay,
    copy: Option<Uuid>,
    ask: &Ask,
    audio_languages: &[String],
    subtitles_wanted: &Wanted,
    addressed: &HashSet<Uuid>,
) -> Result<FilePlan, DownloadError> {
    let copy: &CopyToPlay = match copy {
        Some(id) => work.copies.iter().find(|c| c.id == id).ok_or(DownloadError::NotFound)?,
        None => {
            chosen(work, ask.size, addressed).or(work.copies.first()).ok_or(DownloadError::NotOffered("no_copy"))?
        }
    };
    if addressed.contains(&copy.id) {
        return Err(DownloadError::NotOffered("at_an_address"));
    }
    let mut media = offered(copy).map_err(DownloadError::NotOffered)?;
    crate::original::mark(&mut media, work.original_language.as_deref());
    let video = media.video();
    let (width, height) = (video.and_then(|v| v.width), video.and_then(|v| v.height));
    let audio = ask
        .audio
        .as_deref()
        .and_then(|asked| crate::decide::audio_of_language(&media, asked))
        .or_else(|| crate::decide::audio_plays(&media, audio_languages));
    let mut subtitles = Vec::new();
    let mut burned = -1;
    match &ask.subtitles {
        // None named: the very track that shows as it plays, over its audio
        // (playback.md#subtitles), files beside it too; if it's in the
        // file, which is all a download carries: text beside it, pictures
        // burned in.
        None => {
            let heard = audio.and_then(crate::subtitles::language);
            let mut beside = media.clone();
            if let Some(part) = copy.parts.first() {
                crate::sidecars::join(&mut beside, &part.subtitles);
            }
            let shown = crate::subtitles::choose(&beside, subtitles_wanted, heard.as_deref()).filter(|t| !t.external);
            if let Some(track) = shown {
                if crate::subtitles::is_text(track) {
                    subtitles.push(track.index);
                } else {
                    burned = track.index;
                }
            }
        }
        Some(asked) => {
            for wanted in asked.iter().filter_map(|l| language::normalized(l)) {
                let tracks = media.streams.iter().filter(|s| {
                    s.kind == StreamKind::Subtitle
                        && s.language.as_deref().and_then(language::normalized).as_deref() == Some(&*wanted)
                });
                // The full track before a forced one, in each kind.
                let mut tracks: Vec<_> = tracks.collect();
                tracks.sort_by_key(|s| s.forced);
                if let Some(text) = tracks.iter().find(|s| crate::subtitles::is_text(s)) {
                    if !subtitles.contains(&text.index) && subtitles.len() < SUBTITLES_AT_MOST {
                        subtitles.push(text.index);
                    }
                } else if let Some(picture) = tracks.first()
                    && burned < 0
                {
                    burned = picture.index;
                }
            }
        }
    }
    let audio = audio.map_or(-1, |s| s.index);
    // The copy's own video only where it can be copied: else (a season's
    // HEVC or HDR episode, say) the ladder's largest within it.
    let size = match ask.size {
        Size::Original if burned < 0 && copy_original_kbps(copy, &media).is_some() => Size::Original,
        Size::Original => Size::P1080.within(width, height),
        size => size.within(width, height),
    };
    Ok(FilePlan { copy: copy.id, size, audio, burned, subtitles })
}

/// The copy a download of `work` at `size` takes, where none is named,
/// among those offered for download (playback.md#converted-downloads):
/// one that can be read now, else one to wait for. For a size of the
/// ladder, the smallest that makes it (a download is never made larger
/// than its copy), else the largest; for the original, the largest up to
/// the ladder's top (what it's made at where it can't be copied), of those
/// one whose video is copied as it is, then the smallest. Then the newest.
fn chosen<'a>(work: &'a WorkToPlay, size: Size, addressed: &HashSet<Uuid>) -> Option<&'a CopyToPlay> {
    let top = i64::from(Size::P1080.lines().unwrap_or(1080));
    work.copies
        .iter()
        .filter(|c| !addressed.contains(&c.id))
        .filter_map(|copy| {
            let media = offered(copy).ok()?;
            // As `Size::within` sizes it: the probe's, else the scan's.
            let (video, part) = (media.video(), copy.parts.first());
            let width = video.and_then(|v| v.width).or(part.and_then(|p| p.width));
            let height = video.and_then(|v| v.height).or(part.and_then(|p| p.height));
            let lines = match (width, height) {
                (Some(width), Some(height)) => height.max(width * 9 / 16),
                _ => 0,
            };
            let rank = match size.lines() {
                None => (false, -lines.min(top), copy_original_kbps(copy, &media).is_none(), lines),
                Some(asked) if lines >= i64::from(asked) => (false, lines, false, 0),
                Some(_) => (true, -lines, false, 0),
            };
            Some((copy, (!copy.reachable(), rank)))
        })
        // The first of the best: copies come newest first.
        .min_by_key(|(_, rank)| *rank)
        .map(|(copy, _)| copy)
}

/// A device's name as it says it: trimmed, without control characters,
/// at most [`NAME_AT_MOST`] characters.
fn own_name(said: &str) -> String {
    said.trim().chars().filter(|c| !c.is_control()).take(NAME_AT_MOST).collect()
}

/// Whether `account` has room for browser `device`: up to
/// [`DEVICES_AT_MOST`] are recorded, and one recorded already has its
/// place. Past it, those longest unseen only connected (never saying they
/// keep downloads, so in no profile's chosen devices) that hold no
/// downloads, weren't named and don't remove downloads once watched make
/// way: a private window, a browser on an address that can't keep
/// downloads. As many as it takes, or none.
async fn room_for_browser(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Uuid,
    device: Uuid,
) -> Result<bool, DbError> {
    let counted = sqlx::query!(
        r#"SELECT COUNT(*) AS "known!: i64", IFNULL(SUM(id = ?2), 0) AS "recorded!: i64",
                  IFNULL(SUM(id <> ?2 AND keeps = 0 AND chosen IS NULL AND remove_watched = 0 AND NOT EXISTS (
                      SELECT 1 FROM downloads d WHERE d.account_id = ?1 AND d.device_id = a.id)), 0)
                      AS "spare!: i64"
           FROM account_devices a WHERE account_id = ?1 AND app IS NULL"#,
        account,
        device
    )
    .fetch_one(&mut **tx)
    .await?;
    let over = counted.known - counted.recorded - DEVICES_AT_MOST + 1;
    if counted.recorded > 0 || over <= 0 {
        return Ok(true);
    }
    if counted.spare < over {
        return Ok(false);
    }
    sqlx::query!(
        "DELETE FROM account_devices WHERE account_id = ?1 AND id IN (
             SELECT a.id FROM account_devices a
             WHERE a.account_id = ?1 AND a.id <> ?2 AND a.app IS NULL AND a.keeps = 0 AND a.chosen IS NULL
               AND a.remove_watched = 0
               AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = ?1 AND d.device_id = a.id)
             ORDER BY a.seen, a.id LIMIT ?3)",
        account,
        device,
        over
    )
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

/// Forgets the devices unseen for [`FORGET_DEVICE_MS`] with nothing
/// waiting for them on the server, and those unseen for
/// [`FORGET_EMPTY_DEVICE_MS`] with no download at all, of `account` or of
/// every account, `keep` aside, with what they held: their downloads on
/// them, failed, or to be removed. How many devices went, and the
/// downloads that went with them (profile, download).
async fn forget_devices(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    account: Option<Uuid>,
    keep: Option<Uuid>,
    now: i64,
) -> Result<(usize, Vec<(Uuid, Uuid)>), DbError> {
    let unseen = now.saturating_sub(FORGET_DEVICE_MS);
    let empty = now.saturating_sub(FORGET_EMPTY_DEVICE_MS);
    // What they held first, while they're there to say whose it was. A
    // device with downloads goes only after the longer wait.
    let held = sqlx::query!(
        r#"DELETE FROM downloads WHERE EXISTS (SELECT 1 FROM account_devices v
               WHERE v.account_id = downloads.account_id AND v.id = downloads.device_id
                 AND (?1 IS NULL OR v.account_id = ?1) AND v.id IS NOT ?2 AND v.seen < ?3
                 AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.account_id = v.account_id
                     AND d.device_id = v.id
                     AND d.holds))
           RETURNING profile_id AS "profile!: Uuid", id AS "id!: Uuid""#,
        account,
        keep,
        unseen
    )
    .fetch_all(&mut **tx)
    .await?;
    let gone = sqlx::query!(
        "DELETE FROM account_devices WHERE (?1 IS NULL OR account_id = ?1) AND id IS NOT ?2
             AND seen < ?4 AND (seen < ?3 OR (chosen IS NULL AND remove_watched = 0 AND app IS NULL))
             AND NOT EXISTS (SELECT 1 FROM downloads d
                 WHERE d.account_id = account_devices.account_id AND d.device_id = account_devices.id
                   AND (d.holds OR account_devices.seen >= ?3))",
        account,
        keep,
        unseen,
        empty
    )
    .execute(&mut **tx)
    .await?;
    let devices = usize::try_from(gone.rows_affected()).unwrap_or(usize::MAX);
    Ok((devices, held.into_iter().map(|r| (r.profile, r.id)).collect()))
}

/// A download whose file went before its device collected it: `waiting`,
/// made again when its device next checks in, its keys gone.
async fn waiting_again(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, download: Uuid) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE downloads SET state = 'waiting', file_id = NULL, ready = NULL, fetched = NULL, fetched_to = 0
         WHERE id = ?1",
        download
    )
    .execute(&mut **tx)
    .await?;
    forget_keys(tx, download).await
}

/// How many of `profile`'s downloads hold something on the server.
async fn held_in(db: &mut sqlx::SqliteConnection, profile: Uuid) -> Result<usize, DbError> {
    let n = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM downloads
       WHERE profile_id = ?1 AND holds"#,
        profile
    )
    .fetch_one(&mut *db)
    .await?;
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// Fails a download, its keys gone; `remove` asks its device to remove
/// what it has.
async fn failed(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    download: Uuid,
    why: &str,
    remove: bool,
    now: i64,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE downloads SET state = 'failed', error = ?2, ended = ?3, remove = MAX(remove, ?4) WHERE id = ?1",
        download,
        why,
        now,
        remove
    )
    .execute(&mut **tx)
    .await?;
    forget_keys(tx, download).await
}

/// A download's keys go: its file is no longer to be fetched.
async fn forget_keys(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, download: Uuid) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM download_keys WHERE download_id = ?1", download).execute(&mut **tx).await?;
    Ok(())
}

/// A copy's probe, when it's one converted for download: one file, read
/// by the transcoder, with video. Why not otherwise.
fn offered(copy: &CopyToPlay) -> Result<MediaInfo, &'static str> {
    let [part] = copy.parts.as_slice() else { return Err("several_parts") };
    let media: MediaInfo = part.probe.as_deref().and_then(|p| serde_json::from_str(p).ok()).ok_or("not_probed")?;
    if media.video().is_none() {
        return Err("no_video");
    }
    Ok(media)
}

/// The file made for `plan`, or a new one queued: its id and state. One
/// kept since its downloads were collected is taken as it is, unless the
/// copy's file changed since; one that failed is tried again.
async fn find_or_make_file(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    context: &context::Context,
    plan: &FilePlan,
    now: i64,
    stale: &mut Vec<(Uuid, String)>,
) -> Result<(Uuid, State), DbError> {
    let size = plan.size.as_str();
    let found = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", state, kept IS NOT NULL AS "kept!: bool",
                  source IS NULL OR source IS NOT (SELECT hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, '')
                                 FROM copy_parts p JOIN files s ON s.id = p.file_id
                                     WHERE p.copy_id = f.copy_id ORDER BY p.position LIMIT 1) AS "changed!: bool"
           FROM download_files f
           WHERE copy_id = ?1 AND size = ?2 AND audio = ?3 AND burned = ?4"#,
        plan.copy,
        size,
        plan.audio,
        plan.burned
    )
    .fetch_optional(&mut **tx)
    .await?;
    // A kept file made from what the copy's file no longer is (replaced,
    // or written again), or never known, isn't taken: it goes (what was
    // made of it once the caller commits, into `stale`), and it's made
    // again.
    let found = match found {
        Some(row) if row.kept && row.changed => {
            let subtitles = sqlx::query_scalar!("DELETE FROM download_files WHERE id = ?1 RETURNING subtitles", row.id)
                .fetch_one(&mut **tx)
                .await?;
            stale.push((row.id, subtitles));
            None
        }
        found => found,
    };
    match found {
        Some(row) if row.state == "failed" => {
            sqlx::query!(
                "UPDATE download_files SET state = 'queued', error = NULL, progress = 0, turn_of = NULL,
                     no_room_since = NULL, started = NULL, started_progress = NULL
                 WHERE id = ?1",
                row.id
            )
            .execute(&mut **tx)
            .await?;
            Ok((row.id, State::Queued))
        }
        Some(row) => {
            // A kept file is needed again: no longer the first to go.
            if row.kept {
                sqlx::query!("UPDATE download_files SET kept = NULL WHERE id = ?1", row.id).execute(&mut **tx).await?;
            }
            Ok((row.id, State::of(&row.state).unwrap_or(State::Queued)))
        }
        None => {
            let id = context.new_id();
            sqlx::query!(
                "INSERT INTO download_files (id, copy_id, size, audio, burned, state, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6)",
                id,
                plan.copy,
                size,
                plan.audio,
                plan.burned,
                now
            )
            .execute(&mut **tx)
            .await?;
            Ok((id, State::Queued))
        }
    }
}

/// A key's SHA-256: what's stored of it.
fn key_hash(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

/// About how long a conversion `progress` of the way through has left at
/// `now`, in milliseconds, at the rate it has gone since it was first seen
/// running (`started`, when it was that far): `None` until it has come 1%
/// more, as the first moments say little of its rate.
fn left_ms(progress: Option<f64>, started: Option<(i64, f64)>, now: i64) -> Option<i64> {
    let (progress, (started, from)) = (progress?, started?);
    let gone = now.checked_sub(started).filter(|gone| *gone > 0)?;
    let come = progress - from;
    if come < 0.01 || progress >= 1.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let left = (gone as f64 * (1.0 - progress) / come).round() as i64;
    Some(left)
}

/// The whole percent of `bytes` that `to` is, at most 100.
fn percent(to: u64, bytes: u64) -> u64 {
    to.min(bytes).saturating_mul(100).checked_div(bytes).unwrap_or(0)
}

fn json(tracks: &[i64]) -> String {
    serde_json::to_string(tracks).unwrap_or_else(|_| "[]".into())
}

fn parse_tracks(text: &str) -> Vec<i64> {
    serde_json::from_str(text).unwrap_or_default()
}

fn parse_hashes(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use transcoder_api::MediaStream;

    use super::*;

    #[tokio::test]
    async fn a_lagged_listener_refreshes_even_the_profile_whose_only_change_it_missed() {
        let changes = Changes::new();
        let mut listener = changes.sender.subscribe();
        let send =
            |n| changes.send(Changed { profile: Uuid::from_u128(n), downloads: vec![Uuid::nil()], progress: true });
        send(1);
        listener.recv().await.unwrap();
        send(2);
        for _ in 0..CHANGES_KEPT {
            send(3);
        }
        assert_eq!(listener.recv().await, Err(broadcast::error::RecvError::Lagged(1)));
        let refresh = changes.refresh();
        assert_eq!(refresh.len(), 2);
        for n in [2, 3] {
            assert!(refresh.contains(&Changed { profile: Uuid::from_u128(n), downloads: vec![], progress: false }));
        }
    }

    #[test]
    fn a_conversion_has_left_what_its_rate_says() {
        // From 1% to 26% in a minute: three more for the 74% left, near enough.
        assert_eq!(left_ms(Some(0.26), Some((1_000, 0.01)), 61_000), Some(177_600));
        assert_eq!(left_ms(Some(0.015), Some((1_000, 0.01)), 61_000), None, "too soon to say");
        assert_eq!(left_ms(Some(1.0), Some((1_000, 0.01)), 61_000), None, "done");
        assert_eq!(left_ms(None, Some((1_000, 0.01)), 61_000), None, "not converting");
        assert_eq!(left_ms(Some(0.5), None, 61_000), None, "not running yet");
        assert_eq!(left_ms(Some(0.5), Some((61_000, 0.01)), 61_000), None, "no time gone");
    }

    #[test]
    fn a_download_is_never_bigger_than_its_copy() {
        assert_eq!(Size::P1080.within(Some(1280), Some(720)), Size::P720);
        assert_eq!(Size::P720.within(Some(3840), Some(2160)), Size::P720, "a smaller size asked for stays");
        assert_eq!(Size::P1080.within(Some(1920), Some(800)), Size::P1080, "a wide film counts as its 16:9 lines");
        assert_eq!(Size::P540.within(Some(640), Some(480)), Size::P360);
        assert_eq!(Size::P720.within(Some(320), Some(240)), Size::P360, "the smallest when none fits");
        assert_eq!(Size::P1080.within(None, None), Size::P1080, "an unknown size is taken as asked");
    }

    #[test]
    fn only_an_sdr_h264_video_in_8_bits_is_copied_as_it_is() {
        let video = MediaStream {
            index: 0,
            kind: StreamKind::Video,
            codec: "h264".into(),
            width: Some(1920),
            height: Some(1080),
            bitrate: Some(9_500_000),
            pix_fmt: Some("yuv420p".into()),
            ..MediaStream::default()
        };
        let audio = MediaStream { index: 1, kind: StreamKind::Audio, codec: "truehd".into(), ..MediaStream::default() };
        let media = |video: MediaStream| MediaInfo {
            duration_ms: Some(5_340_000),
            streams: vec![video, audio.clone()],
            ..MediaInfo::default()
        };
        assert_eq!(original_kbps(&media(video.clone()), 0), Some(9_500), "the video's own bitrate");
        let hevc = MediaStream { codec: "hevc".into(), ..video.clone() };
        assert_eq!(original_kbps(&media(hevc), 0), None);
        let ten_bits = MediaStream { pix_fmt: Some("yuv420p10le".into()), bit_depth: Some(10), ..video.clone() };
        assert_eq!(original_kbps(&media(ten_bits), 0), None, "browsers don't play High 10");
        let hdr = MediaStream { dynamic_range: Some(transcoder_api::DynamicRange::Hdr10), ..video.clone() };
        assert_eq!(original_kbps(&media(hdr), 0), None);
        let woven = MediaStream { interlaced: Some(true), ..video.clone() };
        assert_eq!(original_kbps(&media(woven), 0), None, "deinterlaced, never copied");
        let turned = MediaStream { rotation: Some(90), ..video.clone() };
        assert_eq!(original_kbps(&media(turned), 0), None, "turned, never copied");
        // Matroska saying no stream's bitrate: the file's, less the others'.
        let unsaid = MediaStream { bitrate: None, ..video.clone() };
        let mut film = media(unsaid.clone());
        film.bitrate = Some(10_000_000);
        film.streams[1].bitrate = Some(640_000);
        assert_eq!(original_kbps(&film, 0), Some(9_360));
        // Nor the file's: its size over its length.
        let bytes = 6_675_000_000_u64;
        assert_eq!(original_kbps(&media(unsaid), bytes), Some(10_000));
    }

    /// A copy of one file, `id`, of video `codec` at `width`×`height`.
    fn copy(id: u128, codec: &str, width: i64, height: i64, reachable: bool) -> CopyToPlay {
        let media = MediaInfo {
            duration_ms: Some(60_000),
            streams: vec![MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: codec.into(),
                width: Some(width),
                height: Some(height),
                bitrate: Some(5_000_000),
                ..MediaStream::default()
            }],
            ..MediaInfo::default()
        };
        let part = catalog::PartToPlay {
            file: Uuid::from_u128(id),
            connection: Uuid::nil(),
            root: "/media".into(),
            path: format!("{id}.mkv"),
            size: 1,
            reachable,
            missing: false,
            container: Some("matroska".into()),
            width: Some(width),
            height: Some(height),
            probe: Some(serde_json::to_string(&media).unwrap()),
            start: None,
            end: None,
            subtitles: Vec::new(),
        };
        CopyToPlay {
            id: Uuid::from_u128(id),
            edition: None,
            edition_key: String::new(),
            duration: Some(60_000),
            added: 0,
            parts: vec![part],
        }
    }

    #[test]
    fn a_download_takes_playbacks_choice_of_the_copies_it_can_read() {
        // Newest first: a 4K HEVC, a 1080p H.264, a 720p H.264.
        let work = |copies| WorkToPlay {
            id: Uuid::nil(),
            kind: "movie".into(),
            title: "Heat".into(),
            year: None,
            original_language: None,
            copies,
        };
        let film = work(vec![
            copy(1, "hevc", 3840, 2160, true),
            copy(2, "h264", 1920, 1080, true),
            copy(3, "h264", 1280, 720, true),
        ]);
        let none = HashSet::new();
        let id = |work: &WorkToPlay, size| chosen(work, size, &none).map(|c| c.id.as_u128());
        assert_eq!(id(&film, Size::Original), Some(2), "of the largest the ladder makes, one copied as it is");
        assert_eq!(id(&film, Size::P1080), Some(2), "the smallest that makes the size");
        assert_eq!(id(&film, Size::P720), Some(3));
        assert_eq!(id(&film, Size::P360), Some(3));
        let large = work(vec![copy(1, "hevc", 3840, 2160, true), copy(2, "h264", 1280, 720, true)]);
        assert_eq!(id(&large, Size::P1080), Some(1), "never one smaller than the size, where one makes it");
        let small = work(vec![copy(1, "h264", 1280, 720, true), copy(2, "h264", 960, 540, true)]);
        assert_eq!(id(&small, Size::P1080), Some(1), "else the largest");
        let rip = work(vec![copy(1, "hevc", 3840, 2160, true), copy(2, "h264", 720, 480, true)]);
        assert_eq!(id(&rip, Size::Original), Some(1), "not a small copy only because it's copied as it is");
        let away = work(vec![copy(1, "h264", 1920, 1080, false), copy(2, "h264", 3840, 2160, true)]);
        assert_eq!(id(&away, Size::P1080), Some(2), "one that can be read now first");
        assert_eq!(id(&away, Size::Original), Some(2));
        let both = work(vec![copy(1, "h264", 3840, 2160, true), copy(2, "h264", 1920, 1080, true)]);
        assert_eq!(id(&both, Size::Original), Some(2), "of those copied as they are, the smallest that's as large");
        let asleep = work(vec![copy(1, "h264", 1920, 1080, false)]);
        assert_eq!(id(&asleep, Size::P720), Some(1), "else one that can't, to wait for");
        let addressed = HashSet::from([Uuid::from_u128(2)]);
        assert_eq!(chosen(&film, Size::P1080, &addressed).map(|c| c.id.as_u128()), Some(1), "none at an address");
        let hevc = work(vec![copy(1, "hevc", 1920, 1080, true)]);
        assert_eq!(id(&hevc, Size::Original), Some(1), "made at a size instead");
    }

    #[test]
    fn an_original_stays_as_it_is_whatever_the_copys_size() {
        assert_eq!(Size::Original.within(Some(1280), Some(720)), Size::Original);
        assert_eq!((Size::Original.lines(), Size::Original.kbps()), (None, None));
        assert_eq!(Size::P720.kbps(), Some(4_000));
    }

    #[test]
    fn sizes_and_states_read_back_as_they_are_written() {
        for size in Size::ALL {
            assert_eq!(Size::of(size.as_str()), Some(size));
        }
        for name in ["queued", "converting", "ready", "collecting", "on_device", "waiting", "failed"] {
            assert_eq!(State::of(name).map(State::as_str), Some(name));
        }
    }

    #[test]
    fn only_a_keys_hash_is_kept() {
        let key = "ab".repeat(KEY_LENGTH / 2);
        assert_eq!(key_hash(&key).len(), 32);
        assert_ne!(key_hash(&key), key.as_bytes()[..32].to_vec());
    }
}
