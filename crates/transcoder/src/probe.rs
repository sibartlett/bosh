// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/probe.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce; Rockchip from commit f1abe05b7, #361; mirrored pictures from commit 20334b9a7, #498),
// Copyright (c) 2026 the Pley authors.
//! `ffprobe` wrapper producing a normalized [`MediaInfo`], including HDR10, HLG
//! and Dolby Vision detection. Results are cached in memory per file version.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail};
use futures::stream::{FuturesUnordered, StreamExt as _};
use parking_lot::Mutex;
use serde::Deserialize;
use tokio::sync::{AcquireError, OwnedSemaphorePermit, Semaphore, watch};
use transcoder_api::{
    Chapter, DRIVE_WAIT, DolbyVisionLayer, DynamicRange, MediaInfo, MediaStream, StreamKind, is_text_subtitle_codec,
};

use crate::error::{ApiError, ApiResult};
use crate::ffmpeg::Ffmpeg;
use crate::metrics::Metrics;
use crate::plan::MAX_DURATION_MS;
use crate::trickplay::{FILE_LOOK, bounded, read_anywhere, read_error, read_midway, read_throughout};
use crate::util::{file_key, file_key_of, input_arg, input_options, secs};

/// The version of what a probe reads ([`transcoder_api::Capabilities::probe_version`]):
/// raised whenever probes read more of a file than before, so the server
/// probes again what this one probed. Not for video's sample aspect ratio,
/// which only Rockchip's encoder needs said, nor whether a turned picture
/// is mirrored, which only RGA's turning needs: a job or conversion that
/// encodes on it reads them again where they're missing
/// ([`Prober::with_rockchip_details`]), and a job says what it read for
/// the server to keep, rather than every library re-read. Nor for HDR10's
/// static metadata and its peak, which few tone mappers are told: a job
/// one of them makes reads the first frames, once a file until a restart
/// ([`crate::plan::Plan::wants_hdr10_metadata`]).
/// 2: audio description, commentary, hearing impaired and original
/// language, from the streams' dispositions.
/// 3: where the picture and each sound end ([`MediaStream::ends_ms`]).
pub const VERSION: u32 = 3;

const CACHE_ENTRIES: usize = 4096;
/// Packets read from the start of an MP4 or MOV file with its streams, for
/// the times they carry (see [`MediaStream::decode_order_times`]).
const TIMED_PACKETS: &str = "%+#128";
/// Fewest packets of a stream that tell anything about its times.
const MIN_TIMED_PACKETS: usize = 8;
/// Packets of a suspect stream decoded to see the order its frames come out in.
const ORDERED_PACKETS: &str = "%+#48";
/// How far before a file's end its last packets are looked for (ms): a seek
/// lands on the keyframe before that.
const TAIL_MS: i64 = 1_000;
/// Longest wait for where a file's tracks end: one without an index is read
/// all through for it.
const TAIL_WAIT: Duration = Duration::from_secs(20);
/// The same while a playback waits for the probe.
const TAIL_WAIT_PLAYER: Duration = Duration::from_secs(5);
/// How much is read at each place the end of a track is looked for (ms).
const TRACK_LOOK_MS: i64 = 10_000;
/// At how many places after where a track seems to end it is looked for again.
const GAP_LOOKS: i64 = 6;
/// What ffprobe shows of the first frames' side data: each kind's type, the
/// brightness HDR10's static metadata gives ([`hdr10_peak_in_frames`]), and
/// of Dolby Vision's metadata what tells its profile
/// ([`dolby_vision_profile_in_frames`]) and what profile 7's enhancement
/// layer holds ([`dolby_vision_layer_in_frames`]), not its curves.
const FRAME_ENTRIES: &str = "frame=key_frame:frame_side_data=side_data_type,max_luminance,max_content,\
    vdr_rpu_profile,vdr_bit_depth,bl_video_full_range_flag,el_spatial_resampling_filter_flag,disable_residual_flag,\
    coef_data_type,coef_log2_denom:\
    frame_side_data_component=nlq_offset,vdr_in_max,linear_deadzone_slope,linear_deadzone_threshold";

pub struct Prober {
    ff: Arc<Ffmpeg>,
    metrics: Arc<Metrics>,
    limiter: Slots,
    /// Slots of their own for probes a player waits for, so that they
    /// don't wait behind a library scan's.
    urgent: Slots,
    /// The common slots, for a second probe a player waits for on one drive:
    /// it doesn't wait behind a scan of that drive, which has its share.
    beside: Slots,
    look_ups: Asks<Place>,
    /// Reads of files' first bytes ([`Prober::head`]).
    heads: Asks<Drive>,
    /// Reads of files FFprobe couldn't read or may have read in part
    /// ([`Prober::unread`]).
    looks: Asks<Drive>,
    system: System,
    cache: Mutex<ProbeCache>,
}

/// Probes a player waits for, read at the same time beside the others.
const URGENT_PROBES: usize = 2;
/// Files looked up at once at most in one place, and files whose first bytes
/// are read at once at most on one drive, for players and as many again for
/// work in the background. Both take a moment, unless the drive doesn't answer:
/// each then holds a blocking thread for as long as that lasts.
pub const ASKED_AT_ONCE: usize = 4;
/// How much of [`DRIVE_WAIT`] a drive has to answer one last look
/// ([`Prober::unless_silent`]): one that is only busy does.
const LAST_LOOK: Duration = Duration::from_secs(10);

/// Who waits for a probe or a look at a file: a player, or work in the
/// background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Waits {
    Player,
    #[default]
    Background,
}

impl Waits {
    /// Who waits for a request that says whether it is `urgent`.
    pub fn of(urgent: bool) -> Self {
        if urgent { Self::Player } else { Self::Background }
    }
}

/// Who waits for work that others may join, as how many of them are players:
/// a player from when one does.
#[derive(Clone, Default)]
pub struct Waiting(Arc<watch::Sender<usize>>);

impl Waiting {
    pub fn new(waits: Waits) -> Self {
        Self(Arc::new(watch::Sender::new(usize::from(waits == Waits::Player))))
    }

    pub fn now(&self) -> Waits {
        Waits::of(*self.0.borrow() > 0)
    }

    /// Another waits for the work too.
    pub fn join(&self, waits: Waits) {
        if waits == Waits::Player {
            self.0.send_modify(|players| *players += 1);
        }
    }

    /// A player waits for the work too, until what this gives is dropped.
    pub fn joined(&self) -> Joined {
        self.join(Waits::Player);
        Joined(self.clone())
    }

    /// `ask`, which waits in line, for who waits: in the players' line too
    /// once one joins.
    pub async fn first<T, F: Future<Output = T>>(&self, ask: impl Fn(Waits) -> F) -> T {
        if self.now() == Waits::Player {
            return ask(Waits::Player).await;
        }
        let joined = async {
            self.player().await;
            ask(Waits::Player).await
        };
        tokio::select! {
            biased;
            done = ask(Waits::Background) => done,
            done = joined => done,
        }
    }

    /// `work`, some of which `shared` waits for: who waits for this one joins
    /// that until it is done.
    pub async fn sharing<T>(&self, shared: &Self, work: impl Future<Output = T>) -> T {
        let joining = async {
            self.player().await;
            let _joined = shared.joined();
            std::future::pending::<std::convert::Infallible>().await
        };
        tokio::select! {
            biased;
            never = joining => match never {},
            done = work => done,
        }
    }

    /// Until a player waits.
    async fn player(&self) {
        let _ = self.0.subscribe().wait_for(|players| *players > 0).await;
    }

    /// Until no player waits.
    pub async fn no_player(&self) {
        let _ = self.0.subscribe().wait_for(|players| *players == 0).await;
    }

    /// Changes from now on of who waits.
    pub fn changes(&self) -> watch::Receiver<usize> {
        self.0.subscribe()
    }
}

/// A player's share in what others wait for too ([`Waiting::joined`]).
pub struct Joined(Waiting);

impl Drop for Joined {
    fn drop(&mut self) {
        self.0.0.send_modify(|players| *players -= 1);
    }
}

/// What tells drives apart: the device on Unix, and on Windows what the path
/// starts with, a drive's letter or a share.
#[cfg(unix)]
type DriveId = u64;
#[cfg(not(unix))]
type DriveId = OsString;

/// The drive or share a file is on, as the system told when it was looked up
/// ([`Prober::look_up`]). Files whose drive can't be told, and addresses, count
/// as on one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Drive(Option<DriveId>);

impl Drive {
    /// The drive of the file at `path`, from what the system said of it.
    #[cfg(unix)]
    fn told(_: &Path, meta: &Metadata) -> Self {
        Self(Some(std::os::unix::fs::MetadataExt::dev(meta)))
    }

    /// The drive of the file at `path`, from what the system said of it.
    #[cfg(not(unix))]
    fn told(path: &Path, _: &Metadata) -> Self {
        Self(prefix(path))
    }
}

/// The drive's letter or the share a Windows path starts with.
#[cfg(not(unix))]
fn prefix(path: &Path) -> Option<OsString> {
    path.components().next().and_then(|first| match first {
        std::path::Component::Prefix(prefix) => Some(prefix.as_os_str().to_ascii_lowercase()),
        _ => None,
    })
}

/// Where a file is as far as its path says: what tells drives apart before the
/// system is asked about the file, as a share that hangs never answers. A path
/// through a symbolic link counts where the link is. Those that can't be told
/// count as in one place.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Place(Option<OsString>);

impl Place {
    /// The device of the mount `path` is under. The kernel lists its mounts
    /// without asking any of them.
    #[cfg(target_os = "linux")]
    fn of(path: &Path) -> Self {
        let mounts = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
        Self(device_in(&mounts, path).map(OsString::from))
    }

    /// The disk or share under `/Volumes`, where macOS mounts them.
    #[cfg(target_os = "macos")]
    fn of(path: &Path) -> Self {
        let volume = path.strip_prefix("/Volumes").ok().and_then(|rest| rest.components().next());
        Self(volume.map(|name| name.as_os_str().to_owned()))
    }

    #[cfg(windows)]
    fn of(path: &Path) -> Self {
        Self(prefix(path))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    fn of(_: &Path) -> Self {
        Self(None)
    }
}

/// The device (`8:1`) of the mount `path` is under, in the lines of
/// `/proc/self/mountinfo` (proc(5)): the one with the longest mount point above
/// it, and the last of equal ones, as a mount over another hides it. As the
/// server's `disks` crate does, which this program doesn't take in.
#[cfg(any(target_os = "linux", all(unix, test)))]
fn device_in(mounts: &[u8], path: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStringExt as _;
    let mut found: (usize, Option<&[u8]>) = (0, None);
    for line in mounts.split(|&b| b == b'\n') {
        // `36 35 98:0 /root /mount\040point rw,noatime ...`
        let mut fields = line.split(|&b| b == b' ');
        let (Some(device), Some(point)) = (fields.nth(2), fields.nth(1)) else { continue };
        // Escaped, it is no shorter than it is.
        if point.len() < found.0 {
            continue;
        }
        let point = PathBuf::from(OsString::from_vec(unescaped(point)));
        let length = point.as_os_str().len();
        if length >= found.0 && path.starts_with(&point) {
            found = (length, Some(device));
        }
    }
    found.1.map(|device| String::from_utf8_lossy(device).into_owned())
}

/// `text` with the octal escapes of `/proc` undone (`\040`, a space).
#[cfg(any(target_os = "linux", all(unix, test)))]
fn unescaped(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&first, after)) = rest.split_first() {
        match after {
            [a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', left @ ..] if first == b'\\' => {
                out.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
                rest = left;
            }
            _ => {
                out.push(first);
                rest = after;
            }
        }
    }
    out
}

/// Whether a file that can't be told of for `err` isn't there, whatever it is
/// asked for: no such file, or a name none can have.
fn says_missing(err: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidFilename, InvalidInput, NotADirectory, NotFound};
    // Windows' server or share that isn't there, whose kind is `NotFound` too.
    // No Unix error of that kind has these numbers.
    let share_gone = matches!(err.raw_os_error(), Some(53 | 67));
    !share_gone && matches!(err.kind(), NotFound | NotADirectory | InvalidFilename | InvalidInput)
}

/// How the system is asked about files (tests stand in for a share that hangs,
/// [`HungShare`]).
struct System {
    place: fn(&Path) -> Place,
    metadata: Arc<Asked>,
}

type Asked = dyn Fn(&Path) -> std::io::Result<Metadata> + Send + Sync;

/// A file as the system told of it, or an address ([`Prober::look_up`]).
#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    /// Its [`file_key`].
    pub key: String,
    pub drive: Drive,
    pub is_file: bool,
    /// Its size, 0 for an address.
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl Found {
    fn told(path: &Path, meta: &Metadata) -> Self {
        let drive = Drive::told(path, meta);
        #[cfg(test)]
        let drive = if HungShare::has(path) { Drive(None) } else { drive };
        Self {
            path: path.to_owned(),
            key: file_key_of(path, meta),
            drive,
            is_file: meta.is_file(),
            len: meta.len(),
            modified: meta.modified().ok(),
        }
    }

    /// The file at `path`, asked for on this thread.
    #[cfg(test)]
    pub fn now(path: &Path) -> Self {
        Self::told(path, &std::fs::metadata(path).unwrap())
    }
}

/// Why looking a file up said nothing of it.
#[derive(Debug)]
pub enum LookUpError {
    /// There is none.
    Missing(std::io::Error),
    /// The system can't tell now (its share dropped, no permission), or its
    /// drive didn't answer within a minute: it may be there.
    Unread(Unread),
}

impl LookUpError {
    /// The error of reading `path`, which this kept from being read.
    pub fn of(self, path: &Path) -> anyhow::Error {
        match self {
            Self::Missing(err) => anyhow::Error::from(err).context(format!("cannot access {}", path.display())),
            Self::Unread(unread) => unread.into(),
        }
    }
}

/// Turns taken for each drive (or place) on its own, a few at once at most:
/// one that doesn't answer holds its own, not those of others.
pub struct Turns<K> {
    most: usize,
    each: Mutex<HashMap<K, Arc<Semaphore>>>,
}

impl<K: Clone + Eq + Hash> Turns<K> {
    fn new(most: usize) -> Self {
        Self { most, each: Mutex::default() }
    }

    pub fn of(&self, drive: &K) -> Arc<Semaphore> {
        let mut each = self.each.lock();
        // Those in use alone are kept: a share mounted again is another device.
        each.retain(|_, turns| Arc::strong_count(turns) > 1);
        each.entry(drive.clone()).or_insert_with(|| Arc::new(Semaphore::new(self.most))).clone()
    }
}

/// Slots for work that reads files: so many at once in all, and fewer for
/// files on one drive, so that one that hangs leaves the others some.
pub struct Slots {
    /// How many there are in all.
    most: usize,
    all: Arc<Semaphore>,
    each: Turns<Drive>,
}

/// A slot taken ([`Slots::take`]): free again once dropped.
pub type Slot = [OwnedSemaphorePermit; 2];

impl Slots {
    /// `each` at once at most for one drive, and as many again for the others:
    /// one drive alone has all it can use.
    pub fn for_each_drive(each: usize) -> Self {
        Self::new(2 * each, each)
    }

    /// `all` at once at most, and half of them for one drive, rounded up:
    /// one that hangs leaves the others the rest, where there is more than one.
    pub fn half_for_each_drive(all: usize) -> Self {
        Self::new(all, all.div_ceil(2))
    }

    /// `all` at once at most, and `each` for one drive.
    pub fn new(all: usize, each: usize) -> Self {
        Self { most: all, all: Arc::new(Semaphore::new(all)), each: Turns::new(each) }
    }

    /// How many are taken.
    pub fn taken(&self) -> usize {
        self.most.saturating_sub(self.all.available_permits())
    }

    /// The drive's turn comes first: one waiting for it holds no slot, and
    /// one that holds a slot waits for nothing more here.
    pub async fn take(&self, drive: &Drive) -> Result<Slot, AcquireError> {
        let turn = self.each.of(drive).acquire_owned().await?;
        Ok([turn, self.all.clone().acquire_owned().await?])
    }

    /// [`Slots::take`] where one is free now.
    pub fn try_take(&self, drive: &Drive) -> Option<Slot> {
        let turn = self.each.of(drive).try_acquire_owned().ok()?;
        Some([turn, self.all.clone().try_acquire_owned().ok()?])
    }
}

/// Turns to ask a drive (or place) something that holds a blocking thread
/// until it answers: a few at most for each. Those a player waits for are
/// apart, so that they don't wait behind a library scan's.
pub struct Asks<K> {
    player: Turns<K>,
    background: Turns<K>,
}

impl<K: Clone + Eq + Hash> Asks<K> {
    pub fn new(player: usize, background: usize) -> Self {
        Self { player: Turns::new(player), background: Turns::new(background) }
    }

    pub fn of(&self, drive: &K, waits: Waits) -> Arc<Semaphore> {
        match waits {
            Waits::Player => self.player.of(drive),
            Waits::Background => self.background.of(drive),
        }
    }
}

/// [`Slots`] for reads that go on from a look-up that was answered: those a
/// player waits for are apart, so that they never wait behind work in the
/// background.
pub struct Reads {
    player: Slots,
    background: Slots,
}

impl Reads {
    /// So many at once at most for one drive ([`Slots::for_each_drive`]).
    pub fn new(player: usize, background: usize) -> Self {
        Self { player: Slots::for_each_drive(player), background: Slots::for_each_drive(background) }
    }

    pub async fn take(&self, drive: &Drive, waits: Waits) -> Result<Slot, AcquireError> {
        match waits {
            Waits::Player => self.player.take(drive).await,
            Waits::Background => self.background.take(drive).await,
        }
    }
}

#[cfg(test)]
impl Reads {
    /// Every turn players have for the drive of the file at `path`, once free.
    pub async fn hold(&self, path: &Path) -> OwnedSemaphorePermit {
        let turns = self.player.each.of(&Found::now(path).drive);
        turns.acquire_many_owned(self.player.each.most as u32).await.unwrap()
    }

    /// How many of those are free.
    pub fn left(&self, path: &Path) -> usize {
        self.player.each.of(&Found::now(path).drive).available_permits()
    }
}

#[derive(Default)]
struct ProbeCache {
    map: HashMap<String, Arc<MediaInfo>>,
    order: VecDeque<String>,
}

impl Prober {
    pub fn new(ff: Arc<Ffmpeg>, metrics: Arc<Metrics>, concurrency: usize) -> Self {
        let concurrency = concurrency.max(1);
        let limiter = Slots::half_for_each_drive(concurrency);
        Self {
            ff,
            metrics,
            beside: Slots { most: limiter.most, all: limiter.all.clone(), each: Turns::new(1) },
            limiter,
            urgent: Slots::half_for_each_drive(URGENT_PROBES),
            look_ups: Asks::new(ASKED_AT_ONCE, ASKED_AT_ONCE),
            heads: Asks::new(ASKED_AT_ONCE, ASKED_AT_ONCE),
            looks: Asks::new(URGENT_PROBES, concurrency),
            system: System { place: Place::of, metadata: Arc::new(|path| std::fs::metadata(path)) },
            cache: Mutex::default(),
        }
    }

    /// What the system says of the file at `path`, asked off the async
    /// workers and waited for a minute at most ([`FILE_LOOK`]), its turn
    /// included: a share whose disks sleep takes seconds, one that hangs never
    /// answers. An address is what it says.
    pub async fn look_up(&self, path: &Path, waits: Waits) -> Result<Found, LookUpError> {
        if crate::source::is_remote(path) {
            let key = file_key(path).map_err(LookUpError::Missing)?;
            let path = path.to_owned();
            return Ok(Found { path, key, drive: Drive(None), is_file: false, len: 0, modified: None });
        }
        let because = |why: &dyn std::fmt::Display| LookUpError::Unread(Unread::because(path, why));
        let (file, place, metadata) = (path.to_owned(), self.system.place, self.system.metadata.clone());
        let place = tokio::task::spawn_blocking(move || place(&file)).await.map_err(|err| because(&err))?;
        let file = path.to_owned();
        let told = bounded(self.look_ups.of(&place, waits), FILE_LOOK, move || {
            metadata(&file).map(|meta| Found::told(&file, &meta))
        });
        match told.await.map_err(|err| because(&err))? {
            Some(told) => {
                told.map_err(|err| if says_missing(&err) { LookUpError::Missing(err) } else { because(&err) })
            }
            None => Err(LookUpError::Unread(Unread::no_answer(path))),
        }
    }

    /// The file at `path` a request names ([`Self::look_up`]).
    pub async fn file(&self, path: &str, waits: Waits) -> ApiResult<Found> {
        let found = self.media(path, waits).await?;
        if found.is_file { Ok(found) } else { Err(ApiError::NotFound(format!("not a file: {path}"))) }
    }

    /// [`Self::file`] for media whose tracks are read: a file, or an address
    /// ([`crate::source`]), which only reading tells of.
    pub async fn media(&self, path: &str, waits: Waits) -> ApiResult<Found> {
        match self.look_up(Path::new(path), waits).await {
            Ok(found) if found.is_file || crate::source::is_remote(&found.path) => Ok(found),
            Ok(_) => Err(ApiError::NotFound(format!("not a file: {path}"))),
            Err(LookUpError::Missing(_)) => Err(ApiError::NotFound(format!("file not found: {path}"))),
            Err(LookUpError::Unread(unread)) => Err(ApiError::Internal(unread.into())),
        }
    }

    pub async fn probe(&self, path: &Path) -> anyhow::Result<Arc<MediaInfo>> {
        self.probe_at(path, Waits::Background).await
    }

    async fn probe_at(&self, path: &Path, waits: Waits) -> anyhow::Result<Arc<MediaInfo>> {
        self.probe_found(&self.look_up(path, waits).await.map_err(|err| err.of(path))?, waits).await
    }

    /// [`Self::probe`] of a file looked up already. One a player `waits` for has
    /// slots of its own, not in line behind the others.
    pub async fn probe_found(&self, file: &Found, waits: Waits) -> anyhow::Result<Arc<MediaInfo>> {
        self.probe_unless(file, waits, |_| true).await
    }

    /// [`Self::probe_found`] for the server, which keeps what it says: one a
    /// player waited for, which may not say where the tracks end, isn't taken
    /// unless a player waits for this one too.
    pub async fn probe_to_keep(&self, file: &Found, waits: Waits) -> anyhow::Result<Arc<MediaInfo>> {
        self.probe_unless(file, waits, |known| waits == Waits::Player || known.ends_read || known.video().is_none())
            .await
    }

    /// Probes `file` unless what is known of it `will_do`.
    async fn probe_unless(
        &self,
        file: &Found,
        waits: Waits,
        will_do: impl Fn(&MediaInfo) -> bool,
    ) -> anyhow::Result<Arc<MediaInfo>> {
        let Found { path, key, drive, .. } = file;
        let known = || self.cache.lock().map.get(key).cloned().filter(|info| will_do(info));
        if let Some(hit) = known() {
            return Ok(hit);
        }
        let _slot = match waits {
            Waits::Player => tokio::select! {
                biased;
                slot = self.urgent.take(drive) => slot?,
                slot = self.beside.take(drive) => slot?,
            },
            Waits::Background => self.limiter.take(drive).await?,
        };
        // Probed meanwhile, for a request that asked before this one.
        if let Some(hit) = known() {
            return Ok(hit);
        }
        let started = Instant::now();
        Metrics::inc(&self.metrics.probes);
        let result = self.read(path, drive, waits).await;
        self.metrics
            .probe_ms_total
            .fetch_add(started.elapsed().as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
        match result {
            Ok(info) => {
                let info = Arc::new(info);
                let mut cache = self.cache.lock();
                // Another may have said meanwhile what this one had no time to.
                if let Some(whole) = cache.map.get(key).filter(|known| known.ends_read && !info.ends_read) {
                    return Ok(whole.clone());
                }
                if cache.map.insert(key.clone(), info.clone()).is_none() {
                    cache.order.push_back(key.clone());
                    while cache.order.len() > CACHE_ENTRIES {
                        if let Some(old) = cache.order.pop_front() {
                            cache.map.remove(&old);
                        }
                    }
                }
                Ok(info)
            }
            Err(err) => {
                Metrics::inc(&self.metrics.probe_failures);
                Err(err)
            }
        }
    }

    /// Forgets what probing the file of this [`file_key`] said, so that the
    /// next to ask reads the file again.
    pub fn forget(&self, key: &str) {
        let mut cache = self.cache.lock();
        if cache.map.remove(key).is_some() {
            cache.order.retain(|kept| kept != key);
        }
    }

    /// Takes `info` for what probing `path` says, as if ffprobe had (tests
    /// run without it).
    #[cfg(test)]
    pub fn remember(&self, path: &Path, info: MediaInfo) {
        let key = file_key(path).expect("the file exists");
        let mut cache = self.cache.lock();
        cache.map.insert(key.clone(), Arc::new(info));
        cache.order.push_back(key);
    }

    /// What FFprobe says of the file: [`Rejected`] where the file is damaged,
    /// or [`Unread`] where it can't be read now. FFprobe itself fails alike on
    /// both, and says nothing of a read error once it has the streams: an
    /// MPEG-TS file, whose length it reads off its end, then seems shorter.
    async fn read(&self, path: &Path, drive: &Drive, waits: Waits) -> anyhow::Result<MediaInfo> {
        let looks = &self.looks.of(drive, waits);
        let mut probed = self.run_ffprobe(path, drive, waits).await;
        for again in [true, false] {
            if !probed.as_ref().is_err_and(|err| err.is::<Rejected>()) {
                break;
            }
            if let Some(unread) = look_at(path, looks, read_throughout).await {
                return Err(unread.into());
            }
            // A share that reconnects fails the reads under way, and takes
            // the next ones: a file that is damaged fails again.
            if again {
                probed = self.run_ffprobe(path, drive, waits).await;
            }
        }
        // Not where files that don't answer hold every look at this drive (which
        // may be several, pooled), unless its length could be wrong.
        if probed.as_ref().is_ok_and(|media| looks.available_permits() > 0 || !length_at_start(media))
            && let Some(unread) = look_at(path, looks, read_midway).await
        {
            return Err(unread.into());
        }
        probed
    }

    /// Why `file` can't be read now, where it can't.
    pub async fn unread(&self, file: &Found, waits: Waits) -> Option<Unread> {
        look_at(&file.path, &self.looks.of(&file.drive, waits), read_throughout).await
    }

    /// What comes of `run`, an FFmpeg run over `file`. It fails the same way
    /// on a damaged file and on one that can't be read: the second isn't the
    /// file's failure ([`Unread`]), and is asked for again later.
    pub async fn unless_unread<T>(
        &self,
        file: &Found,
        waiting: &Waiting,
        run: impl Future<Output = ApiResult<T>>,
    ) -> ApiResult<T> {
        let ran = run.await;
        if matches!(ran, Err(ApiError::Failed(_)))
            && let Some(unread) = waiting.first(|waits| self.unread(file, waits)).await
        {
            return Err(ApiError::Internal(unread.into()));
        }
        ran
    }

    /// What comes of `work`, for which someone waits, on the files at `paths`.
    /// Once it has taken most of [`DRIVE_WAIT`], they are looked at: where
    /// one's drive doesn't answer, that is the answer ([`Unread`]), before
    /// whoever asked gives up. Work that is only slow goes on.
    pub async fn unless_silent<T>(
        &self,
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
        work: impl Future<Output = ApiResult<T>>,
    ) -> ApiResult<T> {
        let silent = async {
            tokio::time::sleep(DRIVE_WAIT - LAST_LOOK).await;
            let looks = paths.into_iter().map(|path| async move {
                let path = path.as_ref();
                let unread = tokio::time::timeout(LAST_LOOK, self.unanswered(path)).await;
                unread.unwrap_or_else(|_| Some(Unread::no_answer(path)))
            });
            let mut looks: FuturesUnordered<_> = looks.collect();
            while let Some(answered) = looks.next().await {
                if let Some(unread) = answered {
                    return unread;
                }
            }
            std::future::pending().await
        };
        tokio::select! {
            biased;
            done = work => done,
            unread = silent => Err(ApiError::Internal(unread.into())),
        }
    }

    /// Why the file at `path` can't be read now, where it can't: from a look
    /// at a place in it nothing is likely to have read lately: what the system
    /// keeps of it answers for a drive that doesn't. One that isn't there is
    /// for the work on it to say.
    async fn unanswered(&self, path: &Path) -> Option<Unread> {
        match self.look_up(path, Waits::Player).await {
            Ok(found) => look_at(path, &self.looks.of(&found.drive, Waits::Player), read_anywhere).await,
            Err(LookUpError::Missing(_)) => None,
            Err(LookUpError::Unread(unread)) => Some(unread),
        }
    }

    /// The first bytes of `path`, on `drive`, to tell its format by (none when
    /// they can't be read): [`Unread`] when they don't come within a minute,
    /// as FFprobe would wait for them too.
    async fn head(&self, path: &Path, drive: &Drive, waits: Waits) -> Result<Vec<u8>, Unread> {
        use std::io::Read;
        let file = path.to_owned();
        let read = bounded(self.heads.of(drive, waits), FILE_LOOK, move || {
            let mut head = Vec::with_capacity(12);
            if let Ok(source) = crate::source::Source::open(&file) {
                let _ = source.take(12).read_to_end(&mut head);
            }
            head
        });
        read.await.unwrap_or_default().ok_or_else(|| Unread::no_answer(path))
    }

    async fn run_ffprobe(&self, path: &Path, drive: &Drive, waits: Waits) -> anyhow::Result<MediaInfo> {
        if !self.ff.caps.ffprobe_available {
            bail!("ffprobe is not available");
        }
        let mut cmd = self.ff.probe_command();
        cmd.args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-show_chapters"]);
        // Other containers time frames as they are shown (Matroska) or both
        // ways (MPEG-TS): only MP4 and MOV files have their packets read.
        if crate::mp4::sniff(&self.head(path, drive, waits).await?) {
            cmd.args(["-show_entries", "packet=stream_index,pts,dts", "-read_intervals", TIMED_PACKETS]);
        }
        cmd.args(input_options(path))
            .arg(input_arg(path))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = cmd.spawn().context("spawning ffprobe")?;
        let output = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output())
            .await
            .context("ffprobe timed out")??;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Rejected(format!("ffprobe failed: {}", stderr.trim())).into());
        }
        let mut info = parse_ffprobe_json(&output.stdout, path).map_err(|e| Rejected(format!("{e:#}")))?;
        // The packets' times only point at it: the frames, decoded, tell.
        for stream in info.streams.iter_mut().filter(|s| s.decode_order_times) {
            stream.decode_order_times = self.frames_out_of_order(path, stream.index).await;
            if stream.decode_order_times {
                tracing::info!(
                    "{}: the frames of stream {} carry their decode times, not the times they're shown",
                    path.display(),
                    stream.index
                );
            }
        }
        self.read_first_frames(path, &mut info).await;
        let limit = if waits == Waits::Player { TAIL_WAIT_PLAYER } else { TAIL_WAIT };
        let read = tokio::time::timeout(limit, self.read_ends(path, &mut info)).await;
        if read.is_err() {
            tracing::debug!("{}: where its tracks end was not read in time", path.display());
        }
        // Not tried for as long as it may take: looked for again.
        info.ends_read = read.is_ok() || limit == TAIL_WAIT;
        Ok(info)
    }

    /// Reads where the picture and each sound of `info` end
    /// ([`MediaStream::ends_ms`], which holds what the file says of it until
    /// then): from the file's last packets, and for a track that has none
    /// there, from what the file says, if that is before them, or else by
    /// looking for its last. The container says only how long its longest
    /// track is, and players ask for all of that.
    async fn read_ends(&self, path: &Path, info: &mut MediaInfo) {
        let said: Vec<Option<i64>> = info.streams.iter_mut().map(|s| s.ends_ms.take()).collect();
        let Some(duration) = info.duration_ms.filter(|d| *d > 0) else { return };
        // Whoever relays an address may not have its end.
        if info.video().is_none() || crate::source::is_remote(path) {
            return;
        }
        let start = info.start_ms.unwrap_or(0);
        let tail = (duration - TAIL_MS).max(0);
        let Some(last) = self.last_packets(path, start, tail, false).await else { return };
        let latest = last.values().copied().max().unwrap_or(0);
        for (stream, said) in info.streams.iter_mut().zip(said).filter(|(s, _)| s.kind != StreamKind::Subtitle) {
            stream.ends_ms = match (last.get(&stream.index), said) {
                (Some(end), _) => Some(*end),
                (None, Some(said)) if said <= latest => Some(said),
                (None, _) => self.end_of(path, start, tail, stream.index).await,
            };
        }
    }

    /// Where `stream`, which has no packet from `until` on, ends (in MPEG-TS
    /// up to a third of a second early: a track's last frames come only with
    /// those after them, or the file's end). `None` where it can't be told: a
    /// look that finds nothing may be in a gap of the track's.
    async fn end_of(&self, path: &Path, start: i64, until: i64, stream: i64) -> Option<i64> {
        let (mut end, mut none_from) = (0, until);
        while none_from - end > TRACK_LOOK_MS {
            let middle = i64::midpoint(end, none_from);
            match self.last_packets(path, start, middle, true).await?.get(&stream) {
                Some(&later) if later > middle => end = later,
                _ => none_from = middle,
            }
        }
        let last = self.last_packets(path, start, end, true).await?.get(&stream).copied();
        let end = last.unwrap_or(0).max(end);
        for part in 1..=GAP_LOOKS {
            let at = end + (until - end) * part / (GAP_LOOKS + 1);
            let later = self.last_packets(path, start, at, true).await?.get(&stream).copied();
            if later.is_some_and(|later| later > end + TAIL_MS) {
                tracing::debug!("{}: stream {stream} goes on after a gap", path.display());
                return None;
            }
        }
        Some(end).filter(|end| *end > 0)
    }

    /// When the last packet of each stream ends, from the keyframe at or
    /// before `from` on, to the file's end or a `part` of a little more than
    /// [`TRACK_LOOK_MS`]: times from the container's `start`. `None` when
    /// they can't be read.
    async fn last_packets(&self, path: &Path, start: i64, from: i64, part: bool) -> Option<HashMap<i64, i64>> {
        let mut cmd = self.ff.probe_command();
        cmd.args(["-v", "error", "-show_entries", "packet=stream_index,pts_time,duration_time", "-of", "csv=p=0"]);
        // (Of every stream: with one selected, ffprobe reads on until that
        // one gets there, past its end to the file's.)
        let most = if part { format!("+{}", secs(TRACK_LOOK_MS + TAIL_MS)) } else { String::new() };
        cmd.args(["-read_intervals", &format!("{}%{most}", secs(from + start))])
            .args(input_options(path))
            .arg(input_arg(path))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let output = cmd.spawn().ok()?.wait_with_output().await.ok()?;
        if !output.status.success() {
            tracing::debug!("{}: its last packets were not read", path.display());
            return None;
        }
        let mut ends = HashMap::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut fields = line.split(',');
            let index = fields.next().and_then(|index| index.parse().ok());
            let shown = fields.next().and_then(|at| at.parse::<f64>().ok());
            let (Some(index), Some(shown)) = (index, shown) else { continue };
            let lasts = fields.next().and_then(parse_secs_ms).unwrap_or(0);
            let end = ((shown * 1000.0).round() as i64).saturating_add(lasts).saturating_sub(start);
            let end = end.clamp(-MAX_DURATION_MS, MAX_DURATION_MS);
            ends.entry(index).and_modify(|last: &mut i64| *last = end.max(*last)).or_insert(end);
        }
        Some(ends)
    }

    /// `media` (the server's) with where its picture and sound end, which
    /// it lacks from before probes read that: from the file's own probe,
    /// which the prober keeps (for who `waits`).
    pub async fn with_ends(&self, file: &Found, media: &MediaInfo, waits: Waits) -> MediaInfo {
        let mut known = media.clone();
        if let Ok(probed) = self.probe_found(file, waits).await {
            for stream in &mut known.streams {
                stream.ends_ms = probed.stream(stream.index).and_then(|p| p.ends_ms);
            }
            known.ends_read = probed.ends_read;
        }
        known
    }

    /// `media` (the server's) with what Rockchip's jobs need of its video
    /// where it says nothing of it, as media info from before probes read
    /// it doesn't: from the file's own probe, which the prober keeps
    /// (for who `waits`). The
    /// pixels' shape, which Rockchip's encoder needs said
    /// (`plan::VideoOut::sample_aspect`): anamorphic video is narrower than
    /// 1080p's (DVDs, 1440×1080), so wider video is taken for square,
    /// unread. And whether a turned picture's display matrix mirrors it
    /// too, as RGA's turning doesn't (`MediaStream::mirrored`). Not where
    /// they were read (`MediaStream::rockchip_details`), which those it
    /// reads now say, for the server to keep ([`transcoder_api::JobCreated::learned`]).
    pub async fn with_rockchip_details(&self, file: &Found, media: &MediaInfo, waits: Waits) -> MediaInfo {
        let mut known = media.clone();
        if !Self::lacks_rockchip_details(media) {
            return known;
        }
        let Ok(probed) = self.probe_found(file, waits).await else { return known };
        for stream in known.streams.iter_mut().filter(|s| s.kind == StreamKind::Video && !s.rockchip_details) {
            let Some(file) = probed.streams.iter().find(|p| p.index == stream.index && p.kind == StreamKind::Video)
            else {
                continue;
            };
            if stream.sample_aspect_ratio.is_none() {
                stream.sample_aspect_ratio = file.sample_aspect_ratio.clone();
            }
            if stream.mirrored.is_none() {
                stream.mirrored = file.mirrored;
            }
            stream.rockchip_details = true;
        }
        known
    }

    /// Whether [`Self::with_rockchip_details`] has anything to read for `media`.
    pub fn lacks_rockchip_details(media: &MediaInfo) -> bool {
        media.streams.iter().filter(|s| s.kind == StreamKind::Video && !s.rockchip_details).any(|s| {
            let no_shape = s.sample_aspect_ratio.is_none() && s.width.is_some_and(|w| w < 1920);
            no_shape || (s.rotation_degrees() != 0 && s.mirrored.is_none())
        })
    }

    /// What [`Self::with_rockchip_details`] read of `media`'s video into
    /// `known`, for the server to keep.
    pub fn learned(media: &MediaInfo, known: &MediaInfo) -> Vec<transcoder_api::LearnedVideo> {
        known
            .streams
            .iter()
            .filter(|s| s.kind == StreamKind::Video && s.rockchip_details)
            .filter(|s| media.streams.iter().any(|m| m.index == s.index && !m.rockchip_details))
            .map(|s| transcoder_api::LearnedVideo {
                index: s.index,
                sample_aspect_ratio: s.sample_aspect_ratio.clone(),
                mirrored: s.mirrored,
            })
            .collect()
    }

    /// What only a video's frames say, so the first few are decoded (a
    /// fraction of a second): whether the video carries closed captions
    /// (CEA-608/708) in its frames, whether 10-bit HEVC the container
    /// doesn't name Dolby Vision carries it all the same (RPUs in its
    /// frames, see [`MediaStream::dv_unnamed`]), whether a Dolby Vision or
    /// PQ stream carries HDR10+ (a PQ one is then HDR10+, not HDR10) and
    /// HDR10's static metadata, and what a profile 7 stream's enhancement
    /// layer holds. Left unknown when that fails: whether any frame was read.
    ///
    /// Also for media info a caller had from before one of these was read
    /// (see [`crate::job::JobManager::create`]): what is known stays.
    pub async fn read_first_frames(&self, path: &Path, info: &mut MediaInfo) -> bool {
        let Some(video) = info.streams.iter_mut().find(|s| s.kind == StreamKind::Video) else {
            return false;
        };
        // An ffprobe before 7.1 says whether there are captions itself.
        if !hdr_wanted(video) && video.closed_captions.is_some() {
            return false;
        }
        let mut cmd = self.ff.probe_command();
        cmd.args(["-v", "error", "-select_streams"])
            .arg(video.index.to_string())
            .args(["-read_intervals", "%+#12", "-show_entries", FRAME_ENTRIES])
            .args(["-of", "json"])
            .args(input_options(path))
            .arg(input_arg(path))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(child) = cmd.spawn() else { return false };
        let output = match tokio::time::timeout(Duration::from_secs(30), child.wait_with_output()).await {
            Ok(Ok(output)) if output.status.success() => output.stdout,
            _ => {
                tracing::debug!("{}: the first frames were not read", path.display());
                return false;
            }
        };
        take_first_frames(video, &output);
        if video.dv_unnamed {
            tracing::info!(
                "{}: Dolby Vision profile {} found in the frames of a file that doesn't name it",
                path.display(),
                video.dv_profile.unwrap_or_default()
            );
        }
        // Known, one way or the other, once a frame came.
        captions_in_frames(&output).is_some()
    }

    /// Whether the first frames of `stream`, decoded, come out with times
    /// going back (see [`MediaStream::decode_order_times`]). Unknown when
    /// ffprobe can't tell: no.
    async fn frames_out_of_order(&self, path: &Path, stream: i64) -> bool {
        let mut cmd = self.ff.probe_command();
        cmd.args(["-v", "error", "-select_streams"])
            .arg(stream.to_string())
            .args(["-read_intervals", ORDERED_PACKETS, "-show_entries", "frame=pts", "-of", "csv=p=0"])
            .args(input_options(path))
            .arg(input_arg(path))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let output = match cmd.spawn() {
            Ok(child) => tokio::time::timeout(Duration::from_secs(60), child.wait_with_output()).await,
            Err(err) => {
                tracing::debug!("{}: ffprobe for the frame order did not start: {err}", path.display());
                return false;
            }
        };
        let Ok(Ok(output)) = output else {
            tracing::debug!("{}: ffprobe for the frame order failed or timed out", path.display());
            return false;
        };
        let times: Vec<i64> =
            String::from_utf8_lossy(&output.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect();
        steps_back(&times) > 1
    }
}

/// Why `path` can't be read now, if `look` ([`read_throughout`],
/// [`read_midway`]) fails on it, given its size, with one of `looks`. An
/// address isn't tried.
async fn look_at(
    path: &Path,
    looks: &Arc<Semaphore>,
    look: impl FnOnce(&mut File, u64) -> std::io::Result<()> + Send + 'static,
) -> Option<Unread> {
    if crate::source::is_remote(path) {
        return None;
    }
    let file = path.to_owned();
    let read = bounded(looks.clone(), FILE_LOOK, move || {
        crate::source::open_file(&file).and_then(|mut file| {
            let size = file.metadata()?.len();
            look(&mut file, size)
        })
    });
    match read.await {
        Ok(Some(read)) => read.err().map(|why| Unread::because(path, &why)),
        Ok(None) => Some(Unread::no_answer(path)),
        Err(why) => Some(Unread::because(path, &why)),
    }
}

/// What a probe that failed answers. Only a file ffprobe couldn't read is
/// the file's failure; one that can't be read now, a timeout (a share whose
/// disks sleep) or ffprobe failing to start may pass.
pub fn probe_error(err: anyhow::Error) -> ApiError {
    if err.is::<Rejected>() {
        ApiError::Failed(format!("probe failed: {err:#}"))
    } else {
        ApiError::Internal(err.context("probe failed"))
    }
}

/// How many times are earlier than the one before them.
fn steps_back(times: &[i64]) -> usize {
    times.windows(2).filter(|w| w[1] < w[0]).count()
}

/// Whether `video` may carry Dolby Vision its file doesn't name: 10-bit
/// HEVC (profiles 4, 5, 7 and 8) not named Dolby Vision.
fn unnamed_dolby_vision_wanted(video: &MediaStream) -> bool {
    video.dynamic_range() != DynamicRange::DolbyVision
        && video.codec == "hevc"
        && video.bit_depth.is_none_or(|bits| bits >= 10)
}

/// Whether the first frames of `video` are read for its dynamic range:
/// Dolby Vision its file doesn't name, HDR10+, HDR10's static metadata and
/// the peak it gives, or what profile 7's enhancement layer holds, not known
/// yet.
fn hdr_wanted(video: &MediaStream) -> bool {
    unnamed_dolby_vision_wanted(video)
        || hdr10_peak_unread(video)
        || match video.dynamic_range() {
            DynamicRange::DolbyVision => {
                video.hdr10plus.is_none()
                    || video.hdr10_metadata.is_none()
                    || (video.dv_profile == Some(7) && video.dv_el.is_none())
            }
            DynamicRange::Hdr10 => video.hdr10plus.is_none() || video.hdr10_metadata.is_none(),
            DynamicRange::Hdr10plus => video.hdr10_metadata.is_none(),
            _ => false,
        }
}

/// Whether the peak HDR10's static metadata gives isn't known
/// ([`MediaStream::hdr10_peak`]): media info from before it was read, or
/// frames that say none, which only reading them again tells apart.
pub fn hdr10_peak_unread(video: &MediaStream) -> bool {
    video.has_hdr10_base() && video.hdr10_peak.is_none()
}

/// Takes into `video` what its first frames, as ffprobe shows them
/// ([`FRAME_ENTRIES`]), say ([`Prober::read_first_frames`]). Dolby Vision
/// found in the frames of a stream the file doesn't name so makes it Dolby
/// Vision, its base layer's HDR10+ kept.
fn take_first_frames(video: &mut MediaStream, frames: &[u8]) {
    if video.closed_captions.is_none() {
        video.closed_captions = captions_in_frames(frames);
    }
    if !hdr_wanted(video) {
        return;
    }
    let mut range = video.dynamic_range();
    let profile = dolby_vision_profile_in_frames(frames).filter(|_| unnamed_dolby_vision_wanted(video));
    if let Some(profile) = profile {
        video.dv_profile = Some(profile);
        video.dv_bl_compat = Some(unnamed_compat(profile, range));
        video.dv_unnamed = true;
        range = DynamicRange::DolbyVision;
        video.dynamic_range = Some(range);
        video.hdr = Some(true);
    }
    if video.hdr10plus.is_none() && matches!(range, DynamicRange::DolbyVision | DynamicRange::Hdr10) {
        video.hdr10plus = hdr10plus_in_frames(frames);
    }
    if range == DynamicRange::Hdr10 && video.hdr10plus == Some(true) {
        video.dynamic_range = Some(DynamicRange::Hdr10plus);
    }
    let pq = matches!(video.dynamic_range(), DynamicRange::DolbyVision | DynamicRange::Hdr10 | DynamicRange::Hdr10plus);
    if pq && video.hdr10_metadata.is_none() {
        video.hdr10_metadata = hdr10_metadata_in_frames(frames);
    }
    if pq && video.hdr10_peak.is_none() {
        video.hdr10_peak = hdr10_peak_in_frames(frames);
    }
    if range == DynamicRange::DolbyVision && video.dv_profile == Some(7) && video.dv_el.is_none() {
        video.dv_el = dolby_vision_layer_in_frames(frames);
    }
}

/// Whether frames ffprobe showed (`-show_entries frame_side_data`) carry
/// HDR10+ metadata; `None` without frames.
pub fn hdr10plus_in_frames(json: &[u8]) -> Option<bool> {
    side_data_in_frames(json, "2094-40")
}

/// Whether frames ffprobe showed carry HDR10's static metadata ("Mastering
/// display metadata"); `None` without frames. The content's light levels
/// alone don't count: VAAPI's tone mapping takes the mastering display's.
pub fn hdr10_metadata_in_frames(json: &[u8]) -> Option<bool> {
    side_data_in_frames(json, "Mastering display")
}

/// The brightness HDR10's static metadata in frames ffprobe showed gives,
/// in cd/m², as FFmpeg's tone mappers take it (`ff_determine_signal_peak`):
/// the content's brightest pixel (MaxCLL, "max_content") where it is said,
/// else the mastering display's peak ("max_luminance", a fraction); PQ's
/// 10,000 at most. `None` where neither is.
pub fn hdr10_peak_in_frames(json: &[u8]) -> Option<u32> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let frames = value.get("frames")?.as_array()?;
    let number = |value: &serde_json::Value| match value {
        serde_json::Value::String(s) => match s.split_once('/') {
            Some((num, den)) => Some(num.trim().parse::<f64>().ok()? / den.trim().parse::<f64>().ok()?),
            None => s.trim().parse().ok(),
        },
        value => value.as_f64(),
    };
    let nits = |kind: &str, key: &str| {
        side_data_named(frames, kind)
            .find_map(|sd| number(sd.get(key)?))
            .filter(|nits| nits.is_finite() && *nits >= 1.0)
    };
    let nits = nits("Content light level", "max_content").or_else(|| nits("Mastering display", "max_luminance"))?;
    Some(nits.min(10_000.0).round() as u32)
}

/// Whether frames ffprobe showed carry closed captions ("ATSC A53 Part 4
/// Closed Captions", CEA-608/708); `None` without frames.
pub fn captions_in_frames(json: &[u8]) -> Option<bool> {
    side_data_in_frames(json, "A53")
}

/// Whether any frame ffprobe showed has side data whose type names `kind`;
/// `None` without frames.
fn side_data_in_frames(json: &[u8], kind: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let frames = value.get("frames")?.as_array().filter(|f| !f.is_empty())?;
    Some(side_data_named(frames, kind).next().is_some())
}

/// The side data of `frames`, as ffprobe shows them, whose type names `kind`.
fn side_data_named<'a>(frames: &'a [serde_json::Value], kind: &'a str) -> impl Iterator<Item = &'a serde_json::Value> {
    frames
        .iter()
        .filter_map(|f| f.get("side_data_list")?.as_array())
        .flatten()
        .filter(move |sd| sd.get("side_data_type").and_then(|t| t.as_str()).is_some_and(|t| t.contains(kind)))
}

/// The Dolby Vision profile the RPUs of frames ffprobe showed point to, as
/// FFmpeg (libavcodec/dovi_rpudec.c) and `dovi_tool` guess it when the
/// container doesn't say: 5 for full-range RPUs of RPU profile 0; for RPU
/// profile 1, 7 (12-bit) or 4 with a residual from a resampled
/// enhancement layer, 8 without. `None` without Dolby Vision metadata (the
/// decoder exports it only from RPUs it could read), or for a profile it
/// can't tell.
pub fn dolby_vision_profile_in_frames(json: &[u8]) -> Option<i64> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    value
        .get("frames")?
        .as_array()?
        .iter()
        .flat_map(|frame| frame.get("side_data_list").and_then(|l| l.as_array()).into_iter().flatten())
        .filter(|sd| sd.get("side_data_type").and_then(|t| t.as_str()) == Some("Dolby Vision Metadata"))
        .find_map(|metadata| {
            let int = |key: &str| metadata.get(key).and_then(|n| n.as_i64());
            match int("vdr_rpu_profile")? {
                0 if int("bl_video_full_range_flag") == Some(1) => Some(5),
                1 if int("el_spatial_resampling_filter_flag") == Some(1) && int("disable_residual_flag") != Some(1) => {
                    Some(if int("vdr_bit_depth") == Some(12) { 7 } else { 4 })
                }
                1 => Some(8),
                _ => None,
            }
        })
}

/// The base layer's signal compatibility id of Dolby Vision the file
/// doesn't name, from its profile and what its transfer makes it alone
/// (`base`): none for profile 5, Blu-ray HDR10 for 7, else HDR10 for PQ,
/// HLG for HLG and SDR for the rest.
fn unnamed_compat(profile: i64, base: DynamicRange) -> i64 {
    match (profile, base) {
        (5, _) => 0,
        (7, _) => 6,
        (_, DynamicRange::Hdr10 | DynamicRange::Hdr10plus) => 1,
        (_, DynamicRange::Hlg) => 4,
        _ => 2,
    }
}

/// What a profile 7 stream's enhancement layer holds, from the Dolby
/// Vision metadata of frames ffprobe showed (`-show_entries
/// frame_side_data`): minimal (MEL) when its residual is zero in every
/// component (no offset, an input maximum of one, no dead zone), as
/// `dovi_tool` tells them apart, else full (FEL). `None` without that
/// metadata.
pub fn dolby_vision_layer_in_frames(json: &[u8]) -> Option<DolbyVisionLayer> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let mut found = None;
    for frame in value.get("frames")?.as_array()? {
        let metadata = frame.get("side_data_list").and_then(|l| l.as_array()).into_iter().flatten().filter(|sd| {
            sd.get("side_data_type").and_then(|t| t.as_str()).is_some_and(|t| t == "Dolby Vision Metadata")
        });
        for sd in metadata {
            match enhancement_layer(sd) {
                Some(DolbyVisionLayer::Fel) => return Some(DolbyVisionLayer::Fel),
                layer => found = found.or(layer),
            }
        }
    }
    found
}

fn enhancement_layer(metadata: &serde_json::Value) -> Option<DolbyVisionLayer> {
    let int = |v: &serde_json::Value, key: &str| v.get(key).and_then(|n| n.as_i64());
    // No residual at all: the layer adds nothing to the picture.
    if int(metadata, "disable_residual_flag") == Some(1) {
        return Some(DolbyVisionLayer::Mel);
    }
    // One, in the coefficients' fixed point (or a 32-bit float's bits).
    let one = match int(metadata, "coef_data_type") {
        Some(0) => 1i64.checked_shl(u32::try_from(int(metadata, "coef_log2_denom")?).ok()?)?,
        _ => i64::from(1.0f32.to_bits()),
    };
    let residual: Vec<&serde_json::Value> =
        metadata.get("components")?.as_array()?.iter().filter(|c| c.get("nlq_offset").is_some()).collect();
    if residual.is_empty() {
        return None;
    }
    let minimal = residual.iter().all(|c| {
        int(c, "nlq_offset") == Some(0)
            && int(c, "vdr_in_max") == Some(one)
            && int(c, "linear_deadzone_slope").unwrap_or(0) == 0
            && int(c, "linear_deadzone_threshold").unwrap_or(0) == 0
    });
    Some(if minimal { DolbyVisionLayer::Mel } else { DolbyVisionLayer::Fel })
}

/// The file can't be read now (its share dropped, a disk's read error, no
/// permission): not the file's failure, and worth trying again later.
#[derive(Debug)]
pub struct Unread(String);

impl Unread {
    pub fn because(path: &Path, why: &dyn std::fmt::Display) -> Self {
        Self(format!("{} couldn't be read: {why}", path.display()))
    }

    pub fn no_answer(path: &Path) -> Self {
        Self::because(path, &"no answer within a minute")
    }

    /// The read error that cut short an FFmpeg run, where its `log` says one
    /// did ([`read_error`]).
    pub fn in_log(log: &str) -> Option<Self> {
        read_error(log).map(|error| Self(format!("the file couldn't be read to its end: {error}")))
    }

    /// What cut short an FFmpeg run over a whole file, as its `log` says:
    /// FFmpeg exits as if all were well. A log that couldn't be read to its own
    /// end (`None`) may have said so.
    pub fn cut_short(log: Option<&str>) -> Option<Self> {
        match log {
            Some(log) => Self::in_log(log),
            None => Some(Self("ffmpeg's log couldn't be read to its end".into())),
        }
    }

    /// `err`, which one is behind, as one.
    pub fn again(err: &anyhow::Error) -> Self {
        Self(format!("{err:#}"))
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unread {}

/// ffprobe ran and could not read the file, though it can be read, as opposed
/// to a timeout or a problem starting it. Only this kind of failure is worth
/// remembering.
#[derive(Debug)]
pub struct Rejected(pub String);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Rejected {}

#[derive(Deserialize)]
struct RawOutput {
    #[serde(default)]
    streams: Vec<RawStream>,
    format: Option<RawFormat>,
    #[serde(default)]
    chapters: Vec<RawChapter>,
    #[serde(default)]
    packets: Vec<RawPacket>,
}

/// A packet from the start of the file. Times are `"N/A"` when unknown.
#[derive(Deserialize)]
struct RawPacket {
    stream_index: i64,
    pts: Option<serde_json::Value>,
    dts: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawFormat {
    format_name: Option<String>,
    duration: Option<String>,
    start_time: Option<String>,
    bit_rate: Option<String>,
    size: Option<String>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawChapter {
    start_time: Option<String>,
    end_time: Option<String>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawStream {
    index: i64,
    codec_type: Option<String>,
    codec_name: Option<String>,
    profile: Option<String>,
    width: Option<i64>,
    height: Option<i64>,
    pix_fmt: Option<String>,
    sample_aspect_ratio: Option<String>,
    level: Option<i64>,
    field_order: Option<String>,
    has_b_frames: Option<i64>,
    closed_captions: Option<i64>,
    bits_per_raw_sample: Option<String>,
    r_frame_rate: Option<String>,
    avg_frame_rate: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    color_space: Option<String>,
    channels: Option<i64>,
    channel_layout: Option<String>,
    sample_rate: Option<String>,
    bit_rate: Option<String>,
    duration: Option<String>,
    start_time: Option<String>,
    #[serde(default)]
    disposition: HashMap<String, i64>,
    #[serde(default)]
    tags: HashMap<String, String>,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
}

/// ffprobe's sample aspect ratio as the probe keeps it: `1:1` for square
/// pixels, which says it was read; none where it says none (`0:1`).
fn pixel_shape(text: &str) -> Option<String> {
    if let Some((num, den)) = transcoder_api::sample_aspect(text) {
        return Some(format!("{num}:{den}"));
    }
    let (num, den) = text.split_once(':')?;
    (num.trim() == den.trim() && num.trim().parse::<i64>().is_ok_and(|n| n > 0)).then(|| "1:1".to_owned())
}

/// The rotation of a stream's display matrix, as ffprobe gives it, to the
/// nearest degree; none when it doesn't turn the picture.
fn display_rotation(side_data: &[serde_json::Value]) -> Option<i64> {
    display_matrices(side_data)
        .find_map(|sd| sd.get("rotation").and_then(|r| r.as_f64()))
        .map(|r| r.round() as i64)
        .filter(|r| r.rem_euclid(360) != 0)
}

/// Whether a stream's display matrix mirrors the picture, from the matrix
/// ffprobe prints (`displaymatrix`, a row of three numbers to a line): its
/// top left 2×2's determinant is negative. Its rotation alone doesn't
/// say.
fn display_mirrored(side_data: &[serde_json::Value]) -> Option<bool> {
    let text = display_matrices(side_data).find_map(|sd| sd.get("displaymatrix").and_then(|m| m.as_str()))?;
    let rows: Vec<Vec<i128>> = text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(_, row)| row.split_whitespace().filter_map(|n| n.parse().ok()).collect())
        .collect();
    let (top, middle) = (rows.first()?, rows.get(1)?);
    let (a, b, c, d) = (*top.first()?, *top.get(1)?, *middle.first()?, *middle.get(1)?);
    Some(a * d - b * c < 0)
}

fn display_matrices(side_data: &[serde_json::Value]) -> impl Iterator<Item = &serde_json::Value> {
    side_data.iter().filter(|sd| sd.get("side_data_type").and_then(|t| t.as_str()) == Some("Display Matrix"))
}

pub fn parse_ffprobe_json(json: &[u8], path: &Path) -> anyhow::Result<MediaInfo> {
    let raw: RawOutput = serde_json::from_slice(json).context("parsing ffprobe output")?;
    let format = raw.format.as_ref();
    let format_name = format.and_then(|f| f.format_name.clone());
    let start_ms = format.and_then(|f| parse_start_ms(f.start_time.as_deref()));

    let mut has_cover_art = false;
    let mut streams = Vec::new();
    let mut stream_durations = Vec::new();
    for s in &raw.streams {
        let kind = match s.codec_type.as_deref() {
            Some("video") => StreamKind::Video,
            Some("audio") => StreamKind::Audio,
            Some("subtitle") => StreamKind::Subtitle,
            _ => continue,
        };
        let disposition = |k: &str| s.disposition.get(k).copied().unwrap_or(0) == 1;
        if kind == StreamKind::Video && (disposition("attached_pic") || is_image_codec(s.codec_name.as_deref())) {
            has_cover_art = true;
            continue;
        }
        let tags = lowercase_tags(&s.tags);
        let codec = s.codec_name.clone().unwrap_or_else(|| "unknown".into());
        // Matroska tracks carry theirs as a DURATION tag (mkvmerge, FFmpeg).
        let duration = s
            .duration
            .as_deref()
            .and_then(parse_secs_ms)
            .or_else(|| tags.get("duration").and_then(|d| parse_clock_ms(d)));
        stream_durations.extend(duration);
        // Until its packets say (`Prober::read_ends`): Matroska's tag is
        // when it ends, the others' how long it lasts.
        let began = parse_start_ms(s.start_time.as_deref()).filter(|_| s.duration.is_some());
        let ends_ms = duration.map(|d| d + began.unwrap_or(0) - start_ms.unwrap_or(0));
        let mut stream = MediaStream {
            index: s.index,
            kind,
            language: tags.get("language").filter(|l| !l.is_empty() && l.as_str() != "und").cloned(),
            title: tags.get("title").filter(|t| !t.is_empty()).cloned(),
            default: disposition("default"),
            forced: disposition("forced"),
            commentary: kind != StreamKind::Video && disposition("comment"),
            hearing_impaired: kind != StreamKind::Video && disposition("hearing_impaired"),
            original: kind != StreamKind::Video && disposition("original"),
            bitrate: s
                .bit_rate
                .as_deref()
                .and_then(|b| b.parse().ok())
                .or_else(|| tags.get("bps").and_then(|b| b.parse().ok())),
            profile: s.profile.clone().filter(|p| !p.is_empty() && p != "unknown"),
            codec: codec.clone(),
            ends_ms,
            ..Default::default()
        };
        match kind {
            StreamKind::Video => {
                stream.width = s.width;
                stream.height = s.height;
                stream.frame_rate =
                    parse_rate(s.avg_frame_rate.as_deref()).or_else(|| parse_rate(s.r_frame_rate.as_deref()));
                stream.pix_fmt = s.pix_fmt.clone();
                stream.bit_depth = bit_depth(s.pix_fmt.as_deref(), s.bits_per_raw_sample.as_deref());
                stream.level = s.level.filter(|l| *l > 0);
                stream.interlaced = s.field_order.as_deref().map(|f| !matches!(f, "progressive" | "unknown"));
                stream.rotation = display_rotation(&s.side_data_list);
                stream.mirrored = stream.rotation.and_then(|_| display_mirrored(&s.side_data_list));
                stream.sample_aspect_ratio = s.sample_aspect_ratio.as_deref().and_then(pixel_shape);
                stream.rockchip_details = true;
                stream.has_b_frames = s.has_b_frames.map(|n| n > 0);
                stream.closed_captions = s.closed_captions.map(|n| n > 0);
                // Suspected only: the prober decodes a few frames to know.
                stream.decode_order_times =
                    stream.has_b_frames == Some(true) && decode_times_only(&raw.packets, s.index);
                stream.color_transfer = s.color_transfer.clone();
                stream.color_primaries = s.color_primaries.clone();
                stream.color_space = s.color_space.clone();
                let dovi = s.side_data_list.iter().find(|sd| {
                    sd.get("side_data_type").and_then(|t| t.as_str()).is_some_and(|t| t.contains("DOVI configuration"))
                });
                let hdr10plus = s
                    .side_data_list
                    .iter()
                    .any(|sd| sd.get("side_data_type").and_then(|t| t.as_str()).is_some_and(|t| t.contains("2094-40")));
                let range = if let Some(dovi) = dovi {
                    let get = |k: &str| dovi.get(k).and_then(|v| v.as_i64());
                    stream.dv_profile = get("dv_profile");
                    stream.dv_level = get("dv_level");
                    stream.dv_bl_compat = get("dv_bl_signal_compatibility_id");
                    // Usually only frames say (see `Prober::find_hdr10plus`).
                    stream.hdr10plus = hdr10plus.then_some(true);
                    DynamicRange::DolbyVision
                } else {
                    match s.color_transfer.as_deref() {
                        Some("smpte2084") => {
                            if hdr10plus {
                                stream.hdr10plus = Some(true);
                                DynamicRange::Hdr10plus
                            } else {
                                DynamicRange::Hdr10
                            }
                        }
                        Some("arib-std-b67") => DynamicRange::Hlg,
                        // Untagged transfer but 10+ bit BT.2020: in practice this is PQ (HDR10).
                        // HEVC's depth from its profile where ffprobe gave none.
                        None | Some("unknown") | Some("unspecified")
                            if stream.video_bit_depth().unwrap_or(8) >= 10
                                && (s.color_primaries.as_deref() == Some("bt2020")
                                    || s.color_space.as_deref().is_some_and(|c| c.starts_with("bt2020"))) =>
                        {
                            DynamicRange::Hdr10
                        }
                        _ => DynamicRange::Sdr,
                    }
                };
                stream.dynamic_range = Some(range);
                stream.hdr = Some(range.is_hdr());
            }
            StreamKind::Audio => {
                stream.channels = s.channels;
                stream.channel_layout = s.channel_layout.clone();
                stream.sample_rate = s.sample_rate.as_deref().and_then(|r| r.parse().ok());
                stream.audio_description = disposition("visual_impaired") || disposition("descriptions");
            }
            StreamKind::Subtitle => {
                stream.text_based = Some(is_text_subtitle_codec(&codec));
            }
        }
        streams.push(stream);
    }

    // A damaged or crafted file can claim any length, and jobs are laid out
    // per segment of it: beyond what is plausible, the streams' own durations
    // or the size over the streams' bitrates are believed instead.
    let plausible = |ms: &i64| (1..=MAX_DURATION_MS).contains(ms);
    let format_duration = format.and_then(|f| f.duration.as_deref()).and_then(parse_secs_ms);
    let duration_ms = format_duration
        .filter(plausible)
        .or_else(|| stream_durations.iter().copied().filter(plausible).max())
        .or_else(|| size_over_bitrate(format, &streams).filter(plausible));
    if let Some(claimed) = format_duration.filter(|d| !plausible(d) && *d > 0) {
        tracing::warn!(
            "{}: ignoring an implausible duration of {claimed} ms, using {}",
            path.display(),
            duration_ms.map_or("none".into(), |d| format!("{d} ms"))
        );
    }
    let bitrate = format.and_then(|f| f.bit_rate.as_deref()).and_then(|b| b.parse().ok());
    let tags: BTreeMap<String, String> =
        format.map(|f| lowercase_tags(&f.tags)).unwrap_or_default().into_iter().collect();
    let chapters = raw
        .chapters
        .iter()
        .filter_map(|c| {
            Some(Chapter {
                start_ms: parse_secs_ms(c.start_time.as_deref()?)?,
                end_ms: parse_secs_ms(c.end_time.as_deref()?)?,
                title: c.tags.iter().find(|(k, _)| k.eq_ignore_ascii_case("title")).map(|(_, v)| v.clone()),
            })
        })
        .collect();

    Ok(MediaInfo {
        ends_read: false,
        container: normalize_container(format_name.as_deref(), path, &streams),
        format_name,
        duration_ms,
        start_ms,
        bitrate,
        streams,
        tags,
        chapters,
        has_cover_art,
    })
}

/// Whether every packet of `stream` read is shown at the time it is decoded
/// at, and enough were read to say so. A stream that reorders frames and
/// has them right shows some later than it decodes them.
fn decode_times_only(packets: &[RawPacket], stream: i64) -> bool {
    let time = |t: &Option<serde_json::Value>| t.as_ref().and_then(serde_json::Value::as_i64);
    let mut read = 0;
    for packet in packets.iter().filter(|p| p.stream_index == stream) {
        match (time(&packet.pts), time(&packet.dts)) {
            (Some(pts), Some(dts)) if pts == dts => read += 1,
            _ => return false,
        }
    }
    read >= MIN_TIMED_PACKETS
}

fn lowercase_tags(tags: &HashMap<String, String>) -> HashMap<String, String> {
    tags.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned())).collect()
}

fn is_image_codec(codec: Option<&str>) -> bool {
    matches!(codec, Some("mjpeg" | "png" | "bmp" | "gif" | "webp"))
}

fn parse_secs_ms(value: &str) -> Option<i64> {
    let secs: f64 = value.trim().parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then(|| (secs * 1000.0).round() as i64)
}

/// `"01:02:03.500000000"` (a Matroska `DURATION` tag) → `Some(3_723_500)`.
pub(crate) fn parse_clock_ms(value: &str) -> Option<i64> {
    let mut parts = value.trim().split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let secs = h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?;
    (secs.is_finite() && secs >= 0.0).then(|| (secs * 1000.0).round() as i64)
}

/// How long the file lasts at its streams' declared bitrates.
fn size_over_bitrate(format: Option<&RawFormat>, streams: &[MediaStream]) -> Option<i64> {
    let size: i64 = format?.size.as_deref()?.trim().parse().ok()?;
    let bitrate: i128 = streams.iter().filter_map(|s| s.bitrate).filter(|b| *b > 0).map(i128::from).sum();
    if size <= 0 || bitrate <= 0 {
        return None;
    }
    i64::try_from(i128::from(size) * 8_000 / bitrate).ok()
}

/// Where a file or a stream starts (ms), which may be before 0.
fn parse_start_ms(value: Option<&str>) -> Option<i64> {
    let secs: f64 = value?.trim().parse().ok()?;
    let plausible = secs.is_finite() && secs.abs() * 1000.0 <= MAX_DURATION_MS as f64;
    plausible.then(|| (secs * 1000.0).round() as i64)
}

pub(crate) fn parse_rate(value: Option<&str>) -> Option<f64> {
    let value = value?;
    let (num, den) = value.split_once('/').unwrap_or((value, "1"));
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if den <= 0.0 || num <= 0.0 {
        return None;
    }
    let rate = num / den;
    (rate > 0.0 && rate < 1000.0).then(|| (rate * 1000.0).round() / 1000.0)
}

/// Bits per component from the pixel format (`yuv420p10le` → 10, `p010le` → 10,
/// `nv12` → 8), falling back to `bits_per_raw_sample`.
fn bit_depth(pix_fmt: Option<&str>, raw: Option<&str>) -> Option<i64> {
    if let Some(fmt) = pix_fmt {
        let f = fmt.trim_end_matches("le").trim_end_matches("be");
        if f.starts_with("nv") {
            return Some(8);
        }
        if let Some(depth) = f.strip_prefix("p0").and_then(|d| d.parse().ok()) {
            return Some(depth);
        }
        let digits: String = f.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
        let digits: String = digits.chars().rev().collect();
        return Some(digits.parse::<i64>().ok().filter(|d| (9..=16).contains(d)).unwrap_or(8));
    }
    raw.and_then(|r| r.parse().ok())
}

/// Whether the file's own header or index says how long it is (Matroska,
/// MP4). FFprobe reads others' length off their end, or works it out.
fn length_at_start(media: &MediaInfo) -> bool {
    media.format_name.as_deref().is_some_and(|name| name.starts_with("matroska") || name.starts_with("mov,"))
}

/// Map FFmpeg's demuxer names to the short container names clients understand.
fn normalize_container(format_name: Option<&str>, path: &Path, streams: &[MediaStream]) -> Option<String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let format_name = format_name?;
    let first = format_name.split(',').next().unwrap_or(format_name);
    let container = match first {
        "matroska" => {
            let webm_codecs = streams
                .iter()
                .all(|s| matches!(s.codec.as_str(), "vp8" | "vp9" | "av1" | "opus" | "vorbis" | "webvtt"));
            if ext == "webm" && webm_codecs { "webm" } else { "mkv" }
        }
        "mov" => match ext.as_str() {
            "m4v" | "m4a" | "mov" | "3gp" | "m4b" => leak_ext(&ext),
            _ => "mp4",
        },
        "mpegts" => "ts",
        "mpeg" => "mpeg",
        "asf" => {
            if streams.iter().any(|s| s.kind == StreamKind::Video) {
                "wmv"
            } else {
                "wma"
            }
        }
        "ogg" => "ogg",
        "flac" => "flac",
        "mp3" => "mp3",
        "wav" => "wav",
        "aiff" => "aiff",
        "ape" => "ape",
        "wv" => "wv",
        "avi" => "avi",
        "flv" => "flv",
        "aac" => "aac",
        other => return Some(other.to_owned()),
    };
    Some(container.to_owned())
}

fn leak_ext(ext: &str) -> &'static str {
    match ext {
        "m4v" => "m4v",
        "m4a" => "m4a",
        "mov" => "mov",
        "3gp" => "3gp",
        "m4b" => "m4b",
        _ => "mp4",
    }
}

/// A share that hangs, for tests: the files in folders named `hung` are on a
/// drive of their own, and asking about one ([`Prober::with_hung_share`]), or
/// opening one ([`HungShare::reads`]), takes the thread that does until the
/// share answers. It does by itself after half a minute, or once dropped, so
/// that a test that fails ends.
#[cfg(test)]
#[derive(Default)]
pub struct HungShare(Arc<HungState>);

#[cfg(test)]
type HungState = (Mutex<Hung>, parking_lot::Condvar);

/// The folders whose files hang as they are opened.
#[cfg(test)]
static HUNG_READS: Mutex<Vec<(PathBuf, std::sync::Weak<HungState>)>> = Mutex::new(Vec::new());

#[cfg(test)]
#[derive(Default)]
struct Hung {
    answers: bool,
    held: usize,
    most: usize,
}

#[cfg(test)]
impl HungShare {
    fn has(path: &Path) -> bool {
        path.components().any(|part| part.as_os_str() == "hung")
    }

    /// The files in the folder `hung` in `dir` (made here) can be asked about,
    /// but opening one hangs.
    pub fn reads(dir: &Path) -> (Self, PathBuf) {
        let (share, hung) = (Self::default(), dir.join("hung"));
        std::fs::create_dir_all(&hung).unwrap();
        HUNG_READS.lock().push((hung.clone(), Arc::downgrade(&share.0)));
        (share, hung)
    }

    /// Holds this thread while the share `path` is on hangs, if it is on one
    /// ([`Self::reads`]).
    pub fn opening(path: &Path) {
        let state = {
            let hung = HUNG_READS.lock();
            hung.iter().find(|(dir, _)| path.starts_with(dir)).and_then(|(_, state)| state.upgrade())
        };
        if let Some(state) = state {
            Self::hold(&state);
        }
    }

    fn hold(state: &HungState) {
        let mut hung = state.0.lock();
        hung.held += 1;
        hung.most = hung.most.max(hung.held);
        let timed_out = state.1.wait_while_for(&mut hung, |hung| !hung.answers, Duration::from_secs(30)).timed_out();
        hung.answers |= timed_out;
        hung.held -= 1;
    }

    /// The threads it holds.
    pub fn held(&self) -> usize {
        self.0.0.lock().held
    }

    /// The most it has held at once.
    pub fn most(&self) -> usize {
        self.0.0.lock().most
    }

    /// Whether it answers.
    pub fn answers(&self, answers: bool) {
        self.0.0.lock().answers = answers;
        self.0.1.notify_all();
    }
}

#[cfg(test)]
impl Drop for HungShare {
    fn drop(&mut self) {
        self.answers(true);
    }
}

#[cfg(test)]
impl Prober {
    /// Has the files in folders named `hung` on a share that hangs.
    pub fn with_hung_share(mut self) -> (Self, HungShare) {
        let share = HungShare::default();
        let state = share.0.clone();
        self.system.place = |path| if HungShare::has(path) { Place(Some("hung".into())) } else { Place::of(path) };
        self.system.metadata = Arc::new(move |path| {
            if HungShare::has(path) {
                HungShare::hold(&state);
            }
            std::fs::metadata(path)
        });
        (self, share)
    }

    /// Takes every turn to look up files where `path` is, as files that don't
    /// answer do.
    pub fn hold_look_ups(&self, path: &Path, waits: Waits) -> OwnedSemaphorePermit {
        take_all(self.look_ups.of(&(self.system.place)(path), waits))
    }

    /// Takes every slot for probes no player waits for, as a library scan does.
    pub fn hold_slots(&self) -> OwnedSemaphorePermit {
        take_all(self.limiter.all.clone())
    }
}

/// Every turn there is.
#[cfg(test)]
fn take_all(turns: Arc<Semaphore>) -> OwnedSemaphorePermit {
    let every = turns.available_permits() as u32;
    turns.try_acquire_many_owned(every).unwrap()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use futures::FutureExt as _;

    use super::*;

    /// A player who waits for a pass shared with the background's work has it
    /// done as a player's, until their own is done.
    #[tokio::test]
    async fn a_player_shares_what_others_wait_for_until_their_own_is_done() {
        let (track, pass) = (Waiting::default(), Waiting::default());
        let shared = track.sharing(&pass, async {
            tokio::task::yield_now().await;
            assert_eq!(pass.now(), Waits::Background);
            track.join(Waits::Player);
            tokio::task::yield_now().await;
            assert_eq!(pass.now(), Waits::Player);
        });
        shared.await;
        assert_eq!(pass.now(), Waits::Background);
    }

    /// A prober whose ffprobe isn't there, of so many files at once.
    fn without_ffprobe(dir: &Path, concurrency: usize) -> Prober {
        let [ffmpeg, ffprobe] = ["no-ffmpeg", "no-ffprobe"].map(|name| dir.join(name));
        let ff = Ffmpeg { ffmpeg, ffprobe, caps: Default::default(), segment_times_relative: true };
        Prober::new(Arc::new(ff), Arc::new(Metrics::default()), concurrency)
    }

    #[tokio::test]
    async fn a_probe_a_playback_waits_for_doesnt_wait_behind_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        std::fs::write(&movie, b"frames").unwrap();
        let prober = without_ffprobe(dir.path(), 1);
        // A scan's probe takes the only slot.
        let _busy = prober.hold_slots();
        let waits = Duration::from_millis(200);
        assert!(tokio::time::timeout(waits, prober.probe(&movie)).await.is_err(), "in line");
        // Run at once (and fail: there's no ffprobe here).
        let urgent = tokio::time::timeout(Duration::from_secs(30), prober.probe_at(&movie, Waits::Player)).await;
        assert!(urgent.is_ok_and(|r| r.is_err()), "not in line");
    }

    /// Probes of files on a share that hangs hold half the slots at most, those
    /// for players too: files on another drive are probed meanwhile, and no
    /// more at once in all than without it.
    #[tokio::test]
    async fn probes_on_a_share_that_hangs_leave_slots_to_other_drives() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        std::fs::write(&movie, b"frames").unwrap();
        let prober = without_ffprobe(dir.path(), 4);
        let (own, hung) = (Found::now(&movie).drive, Drive(None));
        let take = |slots: &Slots, drive: &Drive| slots.take(drive).now_or_never().map(Result::unwrap);

        let scanned: Vec<_> = std::iter::from_fn(|| take(&prober.limiter, &hung)).collect();
        let played =
            [&prober.urgent, &prober.beside].map(|slots| std::iter::from_fn(|| take(slots, &hung)).collect::<Vec<_>>());
        assert_eq!((scanned.len(), played[0].len(), played[1].len()), (2, 1, 1));
        // Run at once (and fail: there's no ffprobe here).
        let long = Duration::from_secs(30);
        for waits in [Waits::Background, Waits::Player] {
            let probed = tokio::time::timeout(long, prober.probe_found(&Found::now(&movie), waits)).await;
            assert!(probed.is_ok_and(|r| r.is_err()), "{waits:?}");
        }

        // Four at once in all, whatever the drives, and two kept for players.
        let more = take(&prober.limiter, &own).unwrap();
        assert!(take(&prober.limiter, &own).is_none() && take(&prober.beside, &own).is_none());
        assert_eq!((prober.limiter.all.available_permits(), prober.urgent.all.available_permits()), (0, 1));
        drop((scanned, played, more));

        // Two players' files are probed beside a scan of their own drive.
        let _scanning = [take(&prober.limiter, &own).unwrap(), take(&prober.limiter, &own).unwrap()];
        let _playing = take(&prober.urgent, &own).unwrap();
        assert!(tokio::time::timeout(long, prober.probe_at(&movie, Waits::Player)).await.is_ok_and(|r| r.is_err()));
    }

    /// Reads on a share that hangs hold that share's turns alone, and none of
    /// those all drives share while they wait for one. A drive by itself has as
    /// many as there were for all, and players don't wait behind the background.
    #[tokio::test]
    async fn reads_on_a_share_that_hangs_leave_other_drives_their_turns() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        std::fs::write(&movie, b"frames").unwrap();
        let (own, hung) = (Found::now(&movie).drive, Drive(None));
        let (reads, mut taken) = (Reads::new(4, 4), Vec::new());
        for waits in [Waits::Background, Waits::Player] {
            let take = |drive| reads.take(drive, waits).now_or_never().map(Result::unwrap);
            let held: Vec<_> = std::iter::from_fn(|| take(&hung)).collect();
            assert_eq!(held.len(), 4, "{waits:?}");
            let mut waiting: Vec<_> = (0..8).map(|_| Box::pin(reads.take(&hung, waits))).collect();
            for wait in &mut waiting {
                assert!(wait.now_or_never().is_none());
            }
            let others: Vec<_> = std::iter::from_fn(|| take(&own)).collect();
            assert_eq!(others.len(), 4, "{waits:?}");
            // Held on: the players' come with every turn of the background's
            // taken.
            taken.push((held, others));
        }
    }

    /// Whoever waits on a file whose drive doesn't answer hears so before they
    /// give up, whichever of the work's files it is. Slow work goes on.
    #[tokio::test]
    async fn a_drive_that_does_not_answer_is_told_of_before_the_server_gives_up() {
        let dir = crate::testing::tempdir();
        let (share, hung) = HungShare::reads(dir.path());
        let [film, away] = [dir.path().join("film.mkv"), hung.join("film.srt")];
        for file in [&film, &away] {
            std::fs::write(file, b"not really a movie").unwrap();
        }
        let prober = without_ffprobe(dir.path(), 1);
        tokio::time::pause();
        let asked = tokio::time::Instant::now();
        let slow = async {
            tokio::time::sleep(2 * transcoder_api::ANSWER_WAIT).await;
            Ok(())
        };
        prober.unless_silent([&film], slow).await.unwrap();
        assert!(asked.elapsed() >= 2 * transcoder_api::ANSWER_WAIT);

        let answer = prober.unless_silent([&film, &away], std::future::pending::<ApiResult<()>>());
        // The clock stands from the look on, until that is stuck.
        let looking = |ran| ran > DRIVE_WAIT - LAST_LOOK && share.held() == 0;
        let told = crate::testing::within(transcoder_api::ANSWER_WAIT, looking, answer).await;
        assert!(matches!(told, Err(ApiError::Internal(why)) if why.is::<Unread>()));
        assert_eq!(share.held(), 1);
    }

    /// A file that isn't told of, or whose first bytes don't come, within a
    /// minute can't be read now: it isn't missing, nor damaged.
    #[tokio::test(start_paused = true)]
    async fn a_file_that_does_not_answer_is_not_a_missing_one() {
        let dir = crate::testing::tempdir();
        let (film, ffprobe) = film_and_ffprobe(dir.path());
        let prober = with_ffprobe(ffprobe);
        let name = film.to_string_lossy();

        let held = take_all(prober.heads.of(&Found::now(&film).drive, Waits::Background));
        let asked = tokio::time::Instant::now();
        assert!(prober.probe(&film).await.unwrap_err().is::<Unread>());
        assert!(asked.elapsed() >= FILE_LOOK);
        drop(held);

        let _held = prober.hold_look_ups(&film, Waits::Background);
        assert!(prober.probe(&film).await.unwrap_err().is::<Unread>());
        for told in [prober.file(&name, Waits::Background).await, prober.media(&name, Waits::Background).await] {
            assert!(matches!(told, Err(ApiError::Internal(_))), "{told:?}");
        }
        // A player doesn't wait behind those, and an address isn't asked for
        // here.
        assert!(prober.file(&name, Waits::Player).await.is_ok());
        assert!(prober.media("http://127.0.0.1:9/film.mkv", Waits::Background).await.is_ok());
    }

    /// Nor is one the system can't tell of now: the server would take it for
    /// gone.
    #[tokio::test]
    async fn a_file_the_system_cannot_tell_of_now_is_not_a_missing_one() {
        use std::io::ErrorKind;
        let dir = tempfile::tempdir().unwrap();
        let film = dir.path().join("film.mkv").display().to_string();
        for (kind, missing) in [
            (ErrorKind::NotFound, true),
            (ErrorKind::NotADirectory, true),
            (ErrorKind::TimedOut, false),
            (ErrorKind::StaleNetworkFileHandle, false),
            (ErrorKind::PermissionDenied, false),
            (ErrorKind::Other, false),
        ] {
            let mut prober = without_ffprobe(dir.path(), 1);
            prober.system.metadata = Arc::new(move |_| Err(kind.into()));
            match prober.file(&film, Waits::Player).await {
                Err(ApiError::NotFound(_)) => assert!(missing, "{kind:?}"),
                Err(ApiError::Internal(_)) => assert!(!missing, "{kind:?}"),
                told => panic!("{kind:?}: {told:?}"),
            }
        }
        // A share that isn't there, as Windows says it.
        for code in [53, 67] {
            assert!(!says_missing(&std::io::Error::from_raw_os_error(code)), "{code}");
        }
        let folder = without_ffprobe(dir.path(), 1).media(&dir.path().to_string_lossy(), Waits::Player).await;
        assert!(matches!(folder, Err(ApiError::NotFound(_))), "{folder:?}");
    }

    /// Two requests for a file not probed yet read it once.
    #[tokio::test]
    async fn a_file_probed_while_its_turn_is_waited_for_is_not_probed_again() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        std::fs::write(&movie, b"frames").unwrap();
        let prober = without_ffprobe(dir.path(), 1);
        let scanning = prober.hold_slots();
        let file = Found::now(&movie);
        let waiting = prober.probe_found(&file, Waits::Background);
        tokio::pin!(waiting);
        assert!(futures::poll!(&mut waiting).is_pending());
        prober.remember(&movie, MediaInfo { duration_ms: Some(1_000), ..Default::default() });
        drop(scanning);
        assert_eq!(waiting.await.unwrap().duration_ms, Some(1_000));
    }

    /// The mount a path is under, in the kernel's list.
    #[cfg(unix)]
    #[test]
    fn a_files_mount_is_the_nearest_above_it() {
        let mounts = b"22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
            30 22 8:17 / /mnt/disk rw - ext4 /dev/sdb1 rw\n\
            31 22 0:50 / /mnt/disk/films rw - nfs4 nas:/films rw,hard\n\
            32 22 0:51 / /mnt/two\\040words rw - cifs //nas/words rw\n\
            33 22 0:52 / /mnt/disk/films rw - nfs4 nas:/other rw,hard\n";
        for (path, device) in [
            ("/etc/hosts", "8:1"),
            ("/mnt/disk/film.mkv", "8:17"),
            ("/mnt/disk/films/film.mkv", "0:52"),
            ("/mnt/disk/films2/film.mkv", "8:17"),
            ("/mnt/two words/film.mkv", "0:51"),
        ] {
            assert_eq!(device_in(mounts, Path::new(path)).as_deref(), Some(device), "{path}");
        }
        assert_eq!(device_in(b"", Path::new("/etc/hosts")), None);
        assert_eq!(unescaped(b"a\\134b\\04"), b"a\\b\\04");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_volume_is_a_place_of_its_own() {
        let place = |path: &str| Place::of(Path::new(path));
        assert_eq!(place("/Volumes/films/a.mkv"), place("/Volumes/films/b/c.mkv"));
        assert_ne!(place("/Volumes/films/a.mkv"), place("/Volumes/shows/a.mkv"));
        assert_ne!(place("/Volumes/films/a.mkv"), place("/films/a.mkv"));
    }

    #[cfg(windows)]
    #[test]
    fn a_letter_or_a_share_is_a_place_of_its_own() {
        let place = |path: &str| Place::of(Path::new(path));
        assert_eq!(place(r"D:\films\a.mkv"), place(r"d:\b.mkv"));
        assert_ne!(place(r"D:\films\a.mkv"), place(r"C:\films\a.mkv"));
        assert_eq!(place(r"\\nas\films\a.mkv"), place(r"\\NAS\Films\b\c.mkv"));
        assert_ne!(place(r"\\nas\films\a.mkv"), place(r"\\nas\shows\a.mkv"));
    }

    /// A prober whose ffprobe is `ffprobe`.
    fn with_ffprobe(ffprobe: PathBuf) -> Prober {
        let ff = Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe,
            caps: transcoder_api::Capabilities { ffprobe_available: true, ..Default::default() },
            segment_times_relative: true,
        };
        Prober::new(Arc::new(ff), Arc::new(Metrics::default()), 1)
    }

    /// A film in `dir`, and a stand-in for ffprobe that finds an MPEG-TS file
    /// of a second in it, or rejects it while there is a file `rejects` in
    /// `dir`. A file `drops` there first makes the film go away (`away.ts`),
    /// a file `drops_next` does so after one rejection, and a file
    /// `reconnects` stops the rejections after one. It is a Matroska file with
    /// one named `matroska`.
    fn film_and_ffprobe(dir: &Path) -> (PathBuf, PathBuf) {
        let film = dir.join("film.ts");
        std::fs::write(&film, vec![0x47; 200_000]).unwrap();
        let [drops, drops_next, rejects, reconnects, matroska, away] =
            ["drops", "drops_next", "rejects", "reconnects", "matroska", "away.ts"]
                .map(|name| dir.join(name).display().to_string());
        let json = r#"{"streams":[{"index":0,"codec_name":"mp2","codec_type":"audio"}],"format":{"format_name":"mpegts","duration":"1.0"}}"#;
        let mkv = json.replace("mpegts", "matroska");
        let said = "film.ts: Input/output error";
        let film_name = film.display();
        let ffprobe = crate::testing::program(
            dir,
            &format!(
                "if [ -e '{drops}' ]; then mv '{film_name}' '{away}'; fi\n\
                 if [ -e '{rejects}' ]; then\n\
                 if [ -e '{reconnects}' ]; then rm '{rejects}'; fi\n\
                 if [ -e '{drops_next}' ]; then mv '{drops_next}' '{drops}'; fi\n\
                 echo '{said}' >&2; exit 1\n\
                 fi\n\
                 if [ -e '{matroska}' ]; then echo '{mkv}'; else echo '{json}'; fi"
            ),
            &format!(
                "if exist \"{drops}\" move \"{film_name}\" \"{away}\">nul\n\
                 if not exist \"{rejects}\" goto found\n\
                 if exist \"{reconnects}\" del \"{rejects}\"\n\
                 if exist \"{drops_next}\" move \"{drops_next}\" \"{drops}\">nul\n\
                 echo {said}>&2\n\
                 exit /b 1\n\
                 :found\n\
                 if exist \"{matroska}\" (echo {mkv}) else (echo {json})"
            ),
        );
        (film, ffprobe)
    }

    /// FFprobe fails alike on a damaged file and on one that can't be read,
    /// and doesn't fail at all on one it read the start of. Only the first is
    /// the file's failure, and nothing is kept of the others.
    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_not_a_damaged_one() {
        let dir = crate::testing::tempdir();
        let (film, ffprobe) = film_and_ffprobe(dir.path());
        let prober = with_ffprobe(ffprobe);
        let set = |name: &str| std::fs::write(dir.path().join(name), b"").unwrap();
        let clear = |name: &str| std::fs::remove_file(dir.path().join(name)).unwrap();

        set("rejects");
        let damaged = prober.probe(&film).await.unwrap_err();
        assert!(damaged.is::<Rejected>(), "{damaged:#}");

        // Before FFprobe reads it, before it is run once more, and where it
        // finds a file all the same.
        for (drops, rejects) in [("drops", true), ("drops_next", true), ("drops", false)] {
            if !rejects {
                clear("rejects");
            }
            set(drops);
            let dropped = prober.probe(&film).await.unwrap_err();
            assert!(dropped.is::<Unread>(), "{drops}, rejects: {rejects}, {dropped:#}");
            clear("drops");
            std::fs::rename(dir.path().join("away.ts"), &film).unwrap();
        }
        // The share is back: read again, not taken from what was found then.
        set("rejects");
        assert!(prober.probe(&film).await.unwrap_err().is::<Rejected>());

        // One that failed only the reads under way as it reconnected.
        set("reconnects");
        assert_eq!(prober.probe(&film).await.unwrap().duration_ms, Some(1_000));
    }

    /// Takes every look at files on `drive`, as files that don't answer do.
    fn hold(prober: &Prober, drive: &Drive, waits: Waits) -> tokio::sync::OwnedSemaphorePermit {
        take_all(prober.looks.of(drive, waits))
    }

    /// A share that hangs holds every look at its own files: one on another
    /// drive is told from a damaged one all the same, and a short length is
    /// still found out. Nor does a player wait for the looks a library scan
    /// holds on the file's own drive.
    #[tokio::test]
    async fn looks_at_a_share_that_hangs_hold_up_no_other_drive_nor_a_player() {
        let dir = crate::testing::tempdir();
        let (film, ffprobe) = film_and_ffprobe(dir.path());
        let prober = with_ffprobe(ffprobe);
        let (own, hung) = (Found::now(&film).drive, Drive(None));
        assert_ne!(own, hung);
        assert_eq!(own, Found::now(dir.path()).drive);
        // Each would wait a minute for its look, and pass for a file that
        // can't be read now.
        let started = Instant::now();
        let _hung = [Waits::Player, Waits::Background].map(|waits| hold(&prober, &hung, waits));
        std::fs::write(dir.path().join("rejects"), b"").unwrap();
        assert!(prober.probe(&film).await.unwrap_err().is::<Rejected>());
        let _scanned = hold(&prober, &own, Waits::Background);
        assert!(prober.probe_at(&film, Waits::Player).await.unwrap_err().is::<Rejected>());
        std::fs::remove_file(dir.path().join("rejects")).unwrap();
        assert_eq!(prober.probe_at(&film, Waits::Player).await.unwrap().duration_ms, Some(1_000));
        assert!(started.elapsed() < FILE_LOOK, "{:?}", started.elapsed());
    }

    /// Files that don't answer hold every look at a pool of drives, which
    /// counts as one: a file FFprobe read doesn't wait for them, unless its
    /// length could be wrong.
    #[tokio::test]
    async fn a_file_that_says_how_long_it_is_does_not_wait_for_a_look() {
        let dir = crate::testing::tempdir();
        let (film, ffprobe) = film_and_ffprobe(dir.path());
        std::fs::write(dir.path().join("matroska"), b"").unwrap();
        let prober = with_ffprobe(ffprobe);
        let _held = hold(&prober, &Found::now(&film).drive, Waits::Background);
        assert_eq!(prober.probe(&film).await.unwrap().duration_ms, Some(1_000));
        let media = |format: &str| MediaInfo { format_name: Some(format.into()), ..Default::default() };
        for (format, at_start) in [("matroska,webm", true), ("mov,mp4,m4a,3gp,3g2,mj2", true), ("mpegts", false)] {
            assert_eq!(length_at_start(&media(format)), at_start, "{format}");
        }
    }

    #[tokio::test]
    async fn probe_failures_that_may_pass_are_not_the_files() {
        let rejected = anyhow::Error::from(Rejected("ffprobe failed: Invalid data found".into()));
        assert!(matches!(probe_error(rejected), ApiError::Failed(_)));
        let elapsed = tokio::time::timeout(Duration::ZERO, std::future::pending::<()>()).await.unwrap_err();
        let timed_out = anyhow::Error::from(elapsed).context("ffprobe timed out");
        assert!(matches!(probe_error(timed_out), ApiError::Internal(_)), "a share whose disks sleep");
    }

    /// A file no one may read, with ffprobe's own words, and one that is
    /// damaged.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_without_permission_is_not_a_damaged_one() {
        use std::os::unix::fs::PermissionsExt as _;
        if !crate::testing::has_ffmpeg() {
            return;
        }
        let dir = crate::testing::tempdir();
        let film = dir.path().join("film.mkv");
        std::fs::write(&film, b"not a film").unwrap();
        let prober = with_ffprobe("ffprobe".into());
        assert!(prober.probe(&film).await.unwrap_err().is::<Rejected>());
        std::fs::set_permissions(&film, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&film).is_ok() {
            eprintln!("run as root, who may read every file: skipped");
            return;
        }
        let denied = prober.probe(&film).await.unwrap_err();
        assert!(denied.is::<Unread>(), "{denied:#}");
    }

    /// Where the picture and the sound end is read from the file: from what
    /// it says, and where it says nothing (or wrong) by looking for it. The
    /// server's media info from before gets it too. Needs FFmpeg (skipped
    /// otherwise).
    #[tokio::test]
    async fn where_the_picture_and_the_sound_end_is_read() {
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let dir = crate::testing::tempdir();
        let make = |name: &str, picture: u32, sound: u32| {
            let file = dir.path().join(name);
            let mut ffmpeg = std::process::Command::new("ffmpeg");
            ffmpeg.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"]);
            ffmpeg.arg(format!("color=black:s=64x36:r=10:d={picture}"));
            ffmpeg.args([
                "-f",
                "lavfi",
                "-i",
                &format!("sine=d={sound}"),
                "-c:v",
                "libx264",
                "-tune",
                "zerolatency",
                "-g",
                "20",
                "-c:a",
                "aac",
            ]);
            assert!(ffmpeg.arg(&file).status().unwrap().success());
            file
        };
        let prober = with_ffprobe("ffprobe".into());
        // A sound that pauses for longer than a look isn't taken to end
        // there.
        let pauses = dir.path().join("pauses.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=black:s=64x36:r=10:d=120"])
            .args(["-f", "lavfi", "-i", "sine=d=110", "-bsf:a", "noise=drop=between(pts*tb\\,40\\,75)"])
            .args(["-c:v", "libx264", "-g", "20", "-c:a", "aac"])
            .arg(&pauses)
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(prober.end_of(&pauses, 0, 119_000, 1).await, None);
        for (picture, sound) in [(7, 60), (60, 7), (33, 60), (12, 12)] {
            for kind in ["mkv", "mp4", "ts"] {
                let file = make(&format!("p{picture}s{sound}.{kind}"), picture, sound);
                let info = prober.probe(&file).await.unwrap();
                let near = |end: Option<i64>, s: u32| (end.unwrap() - i64::from(s) * 1_000).abs() < 150;
                let ends = |info: &MediaInfo| info.streams.iter().map(|s| s.ends_ms).collect::<Vec<_>>();
                let found = ends(&info);
                assert!(near(found[0], picture) && near(found[1], sound), "{}: {found:?}", file.display());
                // Looked for, as where the file says nothing of it: MPEG-TS gives
                // the last frames of a track only with those after them.
                let (start, until) = (info.start_ms.unwrap_or(0), info.duration_ms.unwrap() - TAIL_MS);
                let shorter = if picture < sound { 0 } else { 1 };
                if picture != sound {
                    let end = prober.end_of(&file, start, until, shorter).await.unwrap();
                    assert!((end - found[shorter as usize].unwrap()).abs() < 350, "{}: {end}", file.display());
                }
                let mut older = (*info).clone();
                older.streams.iter_mut().for_each(|s| s.ends_ms = None);
                let known = prober.with_ends(&Found::now(&file), &older, Waits::Player).await;
                assert_eq!(ends(&known), found);
                // One that couldn't say in time does for a player, not for
                // the server to keep.
                let at = Found::now(&file);
                older.ends_read = false;
                prober.cache.lock().map.insert(at.key.clone(), Arc::new(older));
                assert!(!prober.probe_to_keep(&at, Waits::Player).await.unwrap().ends_read);
                assert!(!prober.probe_found(&at, Waits::Background).await.unwrap().ends_read);
                assert_eq!(ends(&prober.probe_to_keep(&at, Waits::Background).await.unwrap()), found);
            }
        }
    }

    /// Media info from before probes read the pixels' shape (the server's)
    /// gets an anamorphic DVD's from the file; wider video is left unread.
    #[tokio::test]
    async fn an_older_probe_gets_the_pixels_shape_from_the_file() {
        if !crate::testing::has_encoder("mpeg2video") {
            return;
        }
        let dir = crate::testing::tempdir();
        let dvd = dir.path().join("dvd.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=black:s=720x480:r=25:d=0.2"])
            .args(["-vf", "setsar=32/27", "-c:v", "mpeg2video"])
            .arg(&dvd)
            .status()
            .unwrap();
        assert!(made.success());
        let prober = with_ffprobe("ffprobe".into());
        let video = MediaStream {
            index: 0,
            kind: StreamKind::Video,
            codec: "mpeg2video".into(),
            width: Some(720),
            height: Some(480),
            ..Default::default()
        };
        let older = MediaInfo { streams: vec![video.clone()], ..Default::default() };
        let file = Found::now(&dvd);
        let known = prober.with_rockchip_details(&file, &older, Waits::Player).await;
        assert_eq!(known.streams[0].sample_aspect_ratio.as_deref(), Some("32:27"));
        // Said for the server to keep, and then not read again, even where
        // the file said none.
        assert!(known.streams[0].rockchip_details);
        let learned = Prober::learned(&older, &known);
        assert_eq!(
            learned,
            [transcoder_api::LearnedVideo { index: 0, sample_aspect_ratio: Some("32:27".into()), mirrored: None }]
        );
        let mut kept = older.clone();
        assert!(kept.learn(&learned));
        assert_eq!(kept, known);
        assert!(Prober::learned(&known, &known).is_empty());
        let read =
            MediaInfo { streams: vec![MediaStream { rockchip_details: true, ..video.clone() }], ..Default::default() };
        assert_eq!(prober.with_rockchip_details(&file, &read, Waits::Player).await, read);
        // 1080p's width and wider: taken for square, unread.
        let wide =
            MediaInfo { streams: vec![MediaStream { width: Some(1920), ..video.clone() }], ..Default::default() };
        assert_eq!(
            prober.with_rockchip_details(&file, &wide, Waits::Background).await.streams[0].sample_aspect_ratio,
            None
        );
        // Read before: square pixels say so, and aren't read again.
        let square = MediaInfo {
            streams: vec![MediaStream { sample_aspect_ratio: Some("1:1".into()), ..video }],
            ..Default::default()
        };
        assert_eq!(
            prober.with_rockchip_details(&file, &square, Waits::Player).await.streams[0].sample_aspect_ratio.as_deref(),
            Some("1:1")
        );
        assert_eq!(pixel_shape("1:1").as_deref(), Some("1:1"));
        assert_eq!(pixel_shape("64:45").as_deref(), Some("64:45"));
        assert_eq!((pixel_shape("0:1"), pixel_shape("N/A")), (None, None));
    }

    const SAMPLE: &str = r#"{
      "streams": [
        {"index":0,"codec_name":"hevc","codec_type":"video","profile":"Main 10","width":3840,"height":2160,
         "pix_fmt":"yuv420p10le","level":153,"color_transfer":"smpte2084","color_primaries":"bt2020","color_space":"bt2020nc",
         "field_order":"progressive","r_frame_rate":"24000/1001","avg_frame_rate":"24000/1001",
         "disposition":{"default":1,"forced":0},
         "side_data_list":[{"side_data_type":"DOVI configuration record","dv_version_major":1,"dv_version_minor":0,
           "dv_profile":8,"dv_level":6,"rpu_present_flag":1,"el_present_flag":0,"bl_present_flag":1,"dv_bl_signal_compatibility_id":1}],
         "tags":{"language":"und"}},
        {"index":1,"codec_name":"eac3","codec_type":"audio","channels":6,"channel_layout":"5.1(side)","sample_rate":"48000",
         "disposition":{"default":1},"tags":{"language":"eng","title":"Surround 5.1","BPS":"640000"}},
        {"index":2,"codec_name":"subrip","codec_type":"subtitle","disposition":{"default":0,"forced":1},"tags":{"language":"eng"}},
        {"index":3,"codec_name":"hdmv_pgs_subtitle","codec_type":"subtitle","disposition":{"default":0},"tags":{"language":"fre"}},
        {"index":4,"codec_name":"mjpeg","codec_type":"video","disposition":{"attached_pic":1}}
      ],
      "format": {"format_name":"matroska,webm","start_time":"1.400000","duration":"7265.123000","bit_rate":"25000000","tags":{"TITLE":"Movie"}},
      "chapters": [{"start_time":"0.000000","end_time":"300.500000","tags":{"title":"Opening"}}]
    }"#;

    /// A phone's portrait video: landscape frames, turned by the display
    /// matrix (ffprobe 9.0's output for an MP4 so tagged).
    #[test]
    fn reads_how_far_the_picture_is_turned() {
        let json = |rotation: &str| {
            format!(
                r#"{{"streams":[{{"index":0,"codec_name":"h264","codec_type":"video","width":1920,"height":1080,
                "side_data_list":[{{"side_data_type":"Display Matrix","displaymatrix":"\n00000000:            0      -65536           0\n",
                "rotation":{rotation}}}]}}],"format":{{"duration":"10.0"}}}}"#
            )
        };
        let rotation = |r: &str| {
            let info = parse_ffprobe_json(json(r).as_bytes(), Path::new("/m/clip.mp4")).unwrap();
            let video = info.video().unwrap().clone();
            (video.rotation, video.shown_sideways())
        };
        assert_eq!(rotation("90"), (Some(90), true));
        assert_eq!(rotation("-90"), (Some(-90), true));
        assert_eq!(rotation("-90.0"), (Some(-90), true));
        assert_eq!(rotation("180"), (Some(180), false));
        // A matrix that only flips, or turns nothing.
        assert_eq!(rotation("0"), (None, false));
        assert_eq!(rotation("-0"), (None, false));
        let info = parse_ffprobe_json(SAMPLE.as_bytes(), Path::new("/m/movie.mkv")).unwrap();
        assert_eq!(info.video().unwrap().rotation, None);

        // Whether it mirrors the picture too, which its rotation doesn't
        // say: ffprobe 9.0's matrices for `-display_rotation 90`, with
        // `-display_hflip` and without.
        let mirrored = |matrix: &str| {
            let json = format!(
                r#"{{"streams":[{{"index":0,"codec_name":"h264","codec_type":"video","width":320,"height":240,
                "side_data_list":[{{"side_data_type":"Display Matrix","displaymatrix":"{matrix}","rotation":90}}]}}],
                "format":{{"duration":"10.0"}}}}"#
            );
            parse_ffprobe_json(json.as_bytes(), Path::new("/m/clip.mp4")).unwrap().video().unwrap().mirrored
        };
        let row = |n: u32, values: [i64; 3]| format!("{n:08}: {:>12}{:>12}{:>12}\\n", values[0], values[1], values[2]);
        let matrix = |c: i64| format!("\\n{}{}{}", row(0, [0, -65536, 0]), row(1, [c, 0, 0]), row(2, [0, 0, 1 << 30]));
        assert_eq!(mirrored(&matrix(-65536)), Some(true));
        assert_eq!(mirrored(&matrix(65536)), Some(false));
        // Not read where nothing is turned.
        assert_eq!(
            parse_ffprobe_json(SAMPLE.as_bytes(), Path::new("/m/movie.mkv")).unwrap().video().unwrap().mirrored,
            None
        );
    }

    /// Audio description, as the stream's disposition marks it: Matroska's
    /// FlagVisualImpaired and MPEG-TS's audio type are `visual_impaired`,
    /// an MP4's `kind` box `descriptions`.
    #[test]
    fn reads_whether_audio_is_described() {
        let described = |disposition: &str, title: &str| {
            let json = format!(
                r#"{{"streams":[{{"index":0,"codec_name":"aac","codec_type":"audio","channels":2,
                "disposition":{{{disposition}}},"tags":{{"title":"{title}"}}}}],"format":{{"duration":"10.0"}}}}"#
            );
            let info = parse_ffprobe_json(json.as_bytes(), Path::new("/m/movie.mkv")).unwrap();
            let audio = info.streams[0].clone();
            (audio.audio_description, audio.is_audio_description())
        };
        assert_eq!(described(r#""default":1,"visual_impaired":1"#, "English"), (true, true));
        assert_eq!(described(r#""descriptions":1"#, ""), (true, true));
        assert_eq!(described(r#""default":1,"visual_impaired":0"#, "Surround 5.1"), (false, false));
        // A file that only names it.
        assert_eq!(described(r#""default":0"#, "Audio Description"), (false, true));
        let info = parse_ffprobe_json(SAMPLE.as_bytes(), Path::new("/m/movie.mkv")).unwrap();
        assert!(info.streams.iter().all(|s| !s.audio_description));
    }

    /// Commentary, hearing impaired (SDH) and original language, as the
    /// stream's disposition marks them (Matroska's FlagCommentary,
    /// FlagHearingImpaired and FlagOriginal), and as a title says them.
    #[test]
    fn reads_a_tracks_other_marks() {
        let read = |kind: &str, codec: &str, disposition: &str, title: &str| {
            let json = format!(
                r#"{{"streams":[{{"index":0,"codec_name":"{codec}","codec_type":"{kind}",
                "disposition":{{{disposition}}},"tags":{{"title":"{title}"}}}}],"format":{{"duration":"10.0"}}}}"#
            );
            parse_ffprobe_json(json.as_bytes(), Path::new("/m/movie.mkv")).unwrap().streams[0].clone()
        };
        let marked = read("audio", "aac", r#""comment":1,"original":1,"hearing_impaired":1"#, "English");
        assert!(marked.commentary && marked.original && marked.hearing_impaired);
        assert!(marked.is_commentary() && marked.is_hearing_impaired());
        let plain = read("audio", "aac", r#""comment":0,"original":0"#, "English");
        assert!(!plain.is_commentary() && !plain.original && !plain.is_hearing_impaired());
        let titled = read("audio", "aac", r#""default":0"#, "Director's Commentary");
        assert!(!titled.commentary && titled.is_commentary(), "by its title");
        let sdh = read("subtitle", "subrip", r#""hearing_impaired":1"#, "English");
        assert!(sdh.hearing_impaired && sdh.is_hearing_impaired());
        let titled = read("subtitle", "subrip", r#""default":0"#, "English SDH");
        assert!(!titled.hearing_impaired && titled.is_hearing_impaired(), "by its title");
        let original = read("audio", "aac", r#""default":0"#, "Original Score");
        assert!(!original.original, "only the mark says it's the original");
        let commentary = read("subtitle", "subrip", r#""comment":1"#, "");
        assert!(commentary.is_commentary(), "a commentary's subtitles");
    }

    /// Captions in the frames (a TV recording's CEA-608), as ffprobe says.
    #[test]
    fn reads_whether_the_video_carries_captions() {
        let captions = |cc: &str| {
            let json = format!(
                r#"{{"streams":[{{"index":0,"codec_name":"h264","codec_type":"video","width":1920,"height":1080{cc}}}],
                "format":{{"duration":"10.0"}}}}"#
            );
            parse_ffprobe_json(json.as_bytes(), Path::new("/m/clip.ts")).unwrap().video().unwrap().closed_captions
        };
        assert_eq!(captions(r#","closed_captions":1"#), Some(true));
        assert_eq!(captions(r#","closed_captions":0"#), Some(false));
        assert_eq!(captions(""), None);
    }

    #[test]
    fn parses_streams_and_dolby_vision() {
        let info = parse_ffprobe_json(SAMPLE.as_bytes(), Path::new("/m/Movie.mkv")).unwrap();
        assert_eq!(info.container.as_deref(), Some("mkv"));
        assert_eq!(info.duration_ms, Some(7_265_123));
        assert_eq!(info.start_ms, Some(1_400));
        assert_eq!(info.bitrate, Some(25_000_000));
        assert!(info.has_cover_art);
        assert_eq!(info.streams.len(), 4);
        assert_eq!(info.tags.get("title").map(String::as_str), Some("Movie"));
        assert_eq!(info.chapters.len(), 1);

        let video = info.video().unwrap();
        assert_eq!(video.dynamic_range, Some(DynamicRange::DolbyVision));
        assert_eq!(video.dv_profile, Some(8));
        assert_eq!(video.dv_bl_compat, Some(1));
        assert_eq!(video.bit_depth, Some(10));
        assert_eq!(video.hdr, Some(true));
        assert_eq!(video.interlaced, Some(false));
        assert!((video.frame_rate.unwrap() - 23.976).abs() < 0.001);
        assert_eq!(video.language, None);

        let audio = info.default_audio().unwrap();
        assert_eq!(audio.channels, Some(6));
        assert_eq!(audio.bitrate, Some(640_000));
        assert_eq!(audio.title.as_deref(), Some("Surround 5.1"));

        let srt = info.stream(2).unwrap();
        assert!(srt.forced);
        assert_eq!(srt.text_based, Some(true));
        let pgs = info.stream(3).unwrap();
        assert_eq!(pgs.text_based, Some(false));
    }

    #[test]
    fn container_names() {
        let s = |codec: &str, kind| MediaStream { codec: codec.into(), kind, ..Default::default() };
        let vp9 = vec![s("vp9", StreamKind::Video), s("opus", StreamKind::Audio)];
        assert_eq!(normalize_container(Some("matroska,webm"), Path::new("a.webm"), &vp9).as_deref(), Some("webm"));
        assert_eq!(normalize_container(Some("matroska,webm"), Path::new("a.mkv"), &vp9).as_deref(), Some("mkv"));
        assert_eq!(
            normalize_container(Some("mov,mp4,m4a,3gp,3g2,mj2"), Path::new("a.m4v"), &[]).as_deref(),
            Some("m4v")
        );
        assert_eq!(
            normalize_container(Some("mov,mp4,m4a,3gp,3g2,mj2"), Path::new("a.MP4"), &[]).as_deref(),
            Some("mp4")
        );
        assert_eq!(normalize_container(Some("mpegts"), Path::new("a.m2ts"), &[]).as_deref(), Some("ts"));
    }

    #[test]
    fn bit_depths() {
        assert_eq!(bit_depth(Some("yuv420p"), None), Some(8));
        assert_eq!(bit_depth(Some("yuv420p10le"), None), Some(10));
        assert_eq!(bit_depth(Some("yuv444p12be"), None), Some(12));
        assert_eq!(bit_depth(Some("p010le"), None), Some(10));
        assert_eq!(bit_depth(Some("nv12"), None), Some(8));
        assert_eq!(bit_depth(Some("rgb24"), None), Some(8));
        assert_eq!(bit_depth(None, Some("10")), Some(10));
    }

    #[test]
    fn hdr_classification() {
        let json = r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","color_transfer":"arib-std-b67"}],"format":{"format_name":"mov,mp4","duration":"10"}}"#;
        let info = parse_ffprobe_json(json.as_bytes(), Path::new("a.mp4")).unwrap();
        assert_eq!(info.video().unwrap().dynamic_range, Some(DynamicRange::Hlg));
    }

    fn video_range(stream: &str) -> Option<DynamicRange> {
        let json = format!(r#"{{"streams":[{stream}],"format":{{"format_name":"matroska","duration":"10"}}}}"#);
        parse_ffprobe_json(json.as_bytes(), Path::new("a.mkv")).unwrap().video().unwrap().dynamic_range
    }

    #[test]
    fn more_dynamic_ranges() {
        let hdr10plus = r#"{"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","color_transfer":"smpte2084",
            "side_data_list":[{"side_data_type":"HDR Dynamic Metadata SMPTE2094-40 (HDR10+)"}]}"#;
        assert_eq!(video_range(hdr10plus), Some(DynamicRange::Hdr10plus));
        // Untagged transfer, 10-bit BT.2020: PQ in practice.
        let untagged = r#"{"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le","color_primaries":"bt2020"}"#;
        assert_eq!(video_range(untagged), Some(DynamicRange::Hdr10));
        // So with no pixel format, where HEVC's profile says 10 bits.
        let main10 =
            r#"{"index":0,"codec_type":"video","codec_name":"hevc","profile":"Main 10","color_primaries":"bt2020"}"#;
        assert_eq!(video_range(main10), Some(DynamicRange::Hdr10));
        let main =
            r#"{"index":0,"codec_type":"video","codec_name":"hevc","profile":"Main","color_primaries":"bt2020"}"#;
        assert_eq!(video_range(main), Some(DynamicRange::Sdr));
        let eight_bit =
            r#"{"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","color_primaries":"bt2020"}"#;
        assert_eq!(video_range(eight_bit), Some(DynamicRange::Sdr));
        let bt709 =
            r#"{"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","color_transfer":"bt709"}"#;
        assert_eq!(video_range(bt709), Some(DynamicRange::Sdr));
    }

    #[test]
    fn hdr10_plus_shows_in_frames() {
        let frames = |types: &[&str]| {
            let list: Vec<String> = types.iter().map(|t| format!(r#"{{"side_data_type":"{t}"}}"#)).collect();
            format!(r#"{{"frames":[{{"key_frame":1}},{{"key_frame":0,"side_data_list":[{}]}}]}}"#, list.join(","))
        };
        let hybrid = frames(&["Dolby Vision RPU Data", "HDR Dynamic Metadata SMPTE2094-40 (HDR10+)"]);
        assert_eq!(hdr10plus_in_frames(hybrid.as_bytes()), Some(true));
        assert_eq!(hdr10plus_in_frames(frames(&["Dolby Vision RPU Data"]).as_bytes()), Some(false));
        assert_eq!(hdr10plus_in_frames(br#"{"frames":[]}"#), None, "no frames read: unknown");
        assert_eq!(hdr10plus_in_frames(b"not json"), None);
        // Closed captions in the frames, as the H.264 and MPEG-2 decoders give them.
        let captions = frames(&["ATSC A53 Part 4 Closed Captions"]);
        assert_eq!(captions_in_frames(captions.as_bytes()), Some(true));
        assert_eq!(captions_in_frames(hybrid.as_bytes()), Some(false));
        assert_eq!(captions_in_frames(br#"{"frames":[]}"#), None);
        // Said by the stream itself (rare): no need to look at frames.
        let json = r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le",
            "color_transfer":"smpte2084","side_data_list":[{"side_data_type":"DOVI configuration record","dv_profile":8,
            "dv_level":6,"dv_bl_signal_compatibility_id":1},{"side_data_type":"HDR Dynamic Metadata SMPTE2094-40 (HDR10+)"}]}],
            "format":{"format_name":"matroska","duration":"10"}}"#;
        let info = parse_ffprobe_json(json.as_bytes(), Path::new("a.mkv")).unwrap();
        let video = info.video().unwrap();
        assert_eq!((video.dynamic_range, video.hdr10plus), (Some(DynamicRange::DolbyVision), Some(true)));
        let info = parse_ffprobe_json(SAMPLE.as_bytes(), Path::new("/m/Movie.mkv")).unwrap();
        assert_eq!(info.video().unwrap().hdr10plus, None, "not known before frames are read");
    }

    /// The Dolby Vision metadata ffprobe shows for a profile 7 frame, with
    /// the residual data of each component as given.
    fn profile_7_frame(residual: [(i64, i64, i64, i64); 3]) -> String {
        let components: Vec<String> = residual
            .iter()
            .map(|(offset, max, slope, threshold)| {
                format!(
                    r#"{{"pivots":"0 1023","nlq_offset":{offset},"vdr_in_max":{max},"linear_deadzone_slope":{slope},
                    "linear_deadzone_threshold":{threshold}}}"#
                )
            })
            .collect();
        format!(
            r#"{{"frames":[{{"key_frame":1,"side_data_list":[{{"side_data_type":"Dolby Vision RPU Data"}},
            {{"side_data_type":"Dolby Vision Metadata","rpu_type":2,"coef_data_type":0,"coef_log2_denom":23,
            "disable_residual_flag":0,"nlq_method_idc":0,"components":[{}]}}]}}]}}"#,
            components.join(",")
        )
    }

    #[test]
    fn profile_7_layers_are_told_apart() {
        // What the test clips made with dovi_tool show (`ffprobe -show_entries frame_side_data`).
        let mel = profile_7_frame([(0, 8_388_608, 0, 0); 3]);
        assert_eq!(dolby_vision_layer_in_frames(mel.as_bytes()), Some(DolbyVisionLayer::Mel));
        let fel = profile_7_frame([
            (512, 8_392_704, 16_777_249, 2048),
            (511, 8_392_703, 8_388_640, 2048),
            (510, 8_392_702, 8_388_639, 2048),
        ]);
        assert_eq!(dolby_vision_layer_in_frames(fel.as_bytes()), Some(DolbyVisionLayer::Fel));
        // One component with residual data is enough.
        let partly = profile_7_frame([(0, 8_388_608, 0, 0), (0, 8_388_608, 0, 0), (0, 8_388_608, 0, 2048)]);
        assert_eq!(dolby_vision_layer_in_frames(partly.as_bytes()), Some(DolbyVisionLayer::Fel));
        // Residual turned off: nothing comes from the layer.
        let off = r#"{"frames":[{"side_data_list":[{"side_data_type":"Dolby Vision Metadata","coef_data_type":0,
            "coef_log2_denom":23,"disable_residual_flag":1,"components":[{"pivots":"0 1023"}]}]}]}"#;
        assert_eq!(dolby_vision_layer_in_frames(off.as_bytes()), Some(DolbyVisionLayer::Mel));
        // No Dolby Vision metadata (an RPU FFmpeg didn't read), no frames.
        let none = r#"{"frames":[{"side_data_list":[{"side_data_type":"Dolby Vision RPU Data"}]}]}"#;
        assert_eq!(dolby_vision_layer_in_frames(none.as_bytes()), None);
        assert_eq!(dolby_vision_layer_in_frames(br#"{"frames":[]}"#), None);
        assert_eq!(dolby_vision_layer_in_frames(b"not json"), None);
    }

    /// The first frame of a profile 8.1 stream with HDR10+, as ffprobe shows
    /// it with [`FRAME_ENTRIES`].
    const P81_FRAMES: &str = r#"{"frames":[{"key_frame":1,"side_data_list":[
        {"side_data_type":"Mastering display metadata"},{"side_data_type":"Content light level metadata"},
        {"side_data_type":"HDR Dynamic Metadata SMPTE2094-40 (HDR10+)"},{"side_data_type":"Dolby Vision RPU Data"},
        {"side_data_type":"Dolby Vision Metadata","vdr_rpu_profile":1,"coef_data_type":0,"coef_log2_denom":23,
         "bl_video_full_range_flag":0,"vdr_bit_depth":12,"el_spatial_resampling_filter_flag":0,
         "disable_residual_flag":1,"components":[{},{},{}]}]}]}"#;

    /// The same of a profile 7 stream with a full enhancement layer.
    const P7_FEL_FRAMES: &str = r#"{"frames":[{"key_frame":1,"side_data_list":[
        {"side_data_type":"Mastering display metadata"},{"side_data_type":"Content light level metadata"},
        {"side_data_type":"Dolby Vision RPU Data"},
        {"side_data_type":"Dolby Vision Metadata","vdr_rpu_profile":1,"coef_data_type":0,"coef_log2_denom":23,
         "bl_video_full_range_flag":0,"vdr_bit_depth":12,"el_spatial_resampling_filter_flag":1,
         "disable_residual_flag":0,"components":[
          {"nlq_offset":512,"vdr_in_max":1048576,"linear_deadzone_slope":2048,"linear_deadzone_threshold":0},
          {"nlq_offset":512,"vdr_in_max":1048576,"linear_deadzone_slope":2048,"linear_deadzone_threshold":0},
          {"nlq_offset":512,"vdr_in_max":1048576,"linear_deadzone_slope":2048,"linear_deadzone_threshold":0}]}]}]}"#;

    /// The same of plain HDR10.
    const HDR10_FRAMES: &str = r#"{"frames":[{"key_frame":1,"side_data_list":[
        {"side_data_type":"H.26[45] User Data Unregistered SEI message"},
        {"side_data_type":"Mastering display metadata"},{"side_data_type":"Content light level metadata"}]}]}"#;

    /// Dolby Vision metadata with only the header fields the profile is
    /// told by.
    fn rpu_header(rpu_profile: i64, full_range: i64, el_resampling: i64, no_residual: i64, vdr_bits: i64) -> String {
        format!(
            r#"{{"frames":[{{"side_data_list":[{{"side_data_type":"Dolby Vision RPU Data"}},
            {{"side_data_type":"Dolby Vision Metadata","vdr_rpu_profile":{rpu_profile},
            "bl_video_full_range_flag":{full_range},"el_spatial_resampling_filter_flag":{el_resampling},
            "disable_residual_flag":{no_residual},"vdr_bit_depth":{vdr_bits}}}]}}]}}"#
        )
    }

    #[test]
    fn the_rpus_tell_the_profile() {
        assert_eq!(dolby_vision_profile_in_frames(P81_FRAMES.as_bytes()), Some(8));
        assert_eq!(dolby_vision_profile_in_frames(P7_FEL_FRAMES.as_bytes()), Some(7));
        // FFmpeg's guess (libavcodec/dovi_rpudec.c), as dovi_tool's.
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(0, 1, 0, 1, 12).as_bytes()), Some(5));
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(1, 0, 1, 0, 12).as_bytes()), Some(7));
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(1, 0, 1, 0, 10).as_bytes()), Some(4));
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(1, 0, 0, 0, 12).as_bytes()), Some(8));
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(1, 0, 1, 1, 12).as_bytes()), Some(8), "no residual");
        // Limited-range RPUs of profile 0, and other RPU profiles: unknown.
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(0, 0, 0, 1, 12).as_bytes()), None);
        assert_eq!(dolby_vision_profile_in_frames(rpu_header(2, 0, 0, 1, 12).as_bytes()), None);
        // An RPU FFmpeg couldn't read gives no metadata; no Dolby Vision at all.
        let unread = r#"{"frames":[{"side_data_list":[{"side_data_type":"Dolby Vision RPU Data"}]}]}"#;
        assert_eq!(dolby_vision_profile_in_frames(unread.as_bytes()), None);
        assert_eq!(dolby_vision_profile_in_frames(HDR10_FRAMES.as_bytes()), None);
        assert_eq!(dolby_vision_profile_in_frames(br#"{"frames":[]}"#), None);
        assert_eq!(dolby_vision_profile_in_frames(b"not json"), None);
    }

    /// The video stream ffprobe shows for 10-bit HEVC with `transfer`, its
    /// container naming no Dolby Vision.
    fn hevc(transfer: &str) -> MediaStream {
        let json = format!(
            r#"{{"streams":[{{"index":0,"codec_type":"video","codec_name":"hevc","pix_fmt":"yuv420p10le",
            "width":3840,"height":2160,"avg_frame_rate":"24000/1001","color_transfer":"{transfer}",
            "color_primaries":"bt2020"}}],"format":{{"format_name":"matroska","duration":"10"}}}}"#
        );
        parse_ffprobe_json(json.as_bytes(), Path::new("a.mkv")).unwrap().video().unwrap().clone()
    }

    /// Dolby Vision in the frames of a file that doesn't name it (a remux
    /// without its configuration record): the probe makes it Dolby Vision,
    /// from what the RPUs and the base layer's transfer say.
    #[test]
    fn dolby_vision_the_file_doesnt_name_is_found_in_its_frames() {
        let found = |mut video: MediaStream, frames: &str| {
            take_first_frames(&mut video, frames.as_bytes());
            video
        };
        let p81 = found(hevc("smpte2084"), P81_FRAMES);
        assert_eq!(p81.dynamic_range, Some(DynamicRange::DolbyVision));
        assert_eq!((p81.dv_profile, p81.dv_bl_compat, p81.dv_level), (Some(8), Some(1), None));
        assert!(p81.dv_unnamed && p81.hdr == Some(true));
        // Its HDR10+ is kept: a hybrid, as when the file names it.
        assert_eq!(p81.hdr10plus, Some(true));
        assert_eq!(p81.dynamic_range_label(), "Dolby Vision P8.1 + HDR10+");
        // Named at the level its size and frame rate need.
        assert_eq!(p81.dv_level_named(), Some(6));

        let p7 = found(hevc("smpte2084"), P7_FEL_FRAMES);
        assert_eq!((p7.dv_profile, p7.dv_bl_compat, p7.dv_el), (Some(7), Some(6), Some(DolbyVisionLayer::Fel)));
        assert_eq!((p7.hdr10plus, p7.dynamic_range_label().as_str()), (Some(false), "Dolby Vision P7 FEL"));

        // The base layer's transfer says what it is alone.
        assert_eq!(found(hevc("arib-std-b67"), P81_FRAMES).dolby_vision_label(), "Dolby Vision P8.4");
        assert_eq!(found(hevc("bt709"), P81_FRAMES).dolby_vision_label(), "Dolby Vision P8.2");
        // Without Dolby Vision, HLG isn't looked at for HDR10+.
        assert_eq!(found(hevc("arib-std-b67"), HDR10_FRAMES).hdr10plus, None);
        let p5 = found(hevc("unknown"), &rpu_header(0, 1, 0, 1, 12));
        assert_eq!((p5.dolby_vision_label().as_str(), p5.dv_bl_compat), ("Dolby Vision P5", Some(0)));
        assert!(p5.is_dolby_vision_only());

        // HDR10 and HDR10+ without Dolby Vision stay what they are.
        let hdr10 = found(hevc("smpte2084"), HDR10_FRAMES);
        assert_eq!(
            (hdr10.dynamic_range, hdr10.hdr10plus, hdr10.dv_unnamed),
            (Some(DynamicRange::Hdr10), Some(false), false)
        );
        let hdr10plus =
            r#"{"frames":[{"side_data_list":[{"side_data_type":"HDR Dynamic Metadata SMPTE2094-40 (HDR10+)"}]}]}"#;
        let hdr10plus = found(hevc("smpte2084"), hdr10plus);
        assert_eq!((hdr10plus.dynamic_range, hdr10plus.dv_profile), (Some(DynamicRange::Hdr10plus), None));

        // A file that names its Dolby Vision keeps what it says.
        let named = parse_ffprobe_json(SAMPLE.as_bytes(), Path::new("/m/Movie.mkv")).unwrap().video().unwrap().clone();
        let kept = found(named.clone(), &rpu_header(1, 0, 1, 0, 12));
        assert_eq!(
            (kept.dv_profile, kept.dv_bl_compat, kept.dv_unnamed),
            (named.dv_profile, named.dv_bl_compat, false)
        );

        // 8-bit HEVC and other codecs aren't Dolby Vision's profiles 4 to 8.
        let mut eight_bit = hevc("bt709");
        eight_bit.bit_depth = Some(8);
        assert!(!found(eight_bit, P81_FRAMES).dv_unnamed);
        let mut avc = hevc("smpte2084");
        avc.codec = "h264".into();
        assert!(!found(avc, P81_FRAMES).dv_unnamed);
    }

    /// The peak HDR10's static metadata gives, which `tonemapx` is told: the
    /// content's brightest pixel before the mastering display's peak, as
    /// FFmpeg's own tone mappers take it.
    #[test]
    fn hdr10s_peak_is_read_from_the_frames() {
        // As ffprobe shows it with FRAME_ENTRIES.
        let frames = |mastering: &str, levels: &str| {
            format!(
                r#"{{"frames":[{{"key_frame":1,"side_data_list":[
                {{"side_data_type":"Mastering display metadata"{mastering}}},
                {{"side_data_type":"Content light level metadata"{levels}}}]}}]}}"#
            )
        };
        let peak = |mastering: &str, levels: &str| hdr10_peak_in_frames(frames(mastering, levels).as_bytes());
        let master = r#","max_luminance":"40000000/10000""#;
        assert_eq!(peak(master, r#","max_content":1500"#), Some(1500));
        assert_eq!(peak(master, r#","max_content":0"#), Some(4000), "0 says nothing");
        assert_eq!(peak(master, ""), Some(4000));
        assert_eq!(peak("", r#","max_content":65535"#), Some(10_000), "PQ's peak at most");
        for nothing in ["0/1", "1/0", "0/0", "x"] {
            assert_eq!(peak(&format!(r#","max_luminance":"{nothing}""#), ""), None, "{nothing}");
        }
        assert_eq!(hdr10_peak_in_frames(HDR10_FRAMES.as_bytes()), None, "the types alone");
        assert_eq!(hdr10_peak_in_frames(br#"{"frames":[]}"#), None);

        // Read with the metadata, and again for media info from before.
        let read = |mut video: MediaStream| {
            take_first_frames(&mut video, frames(master, "").as_bytes());
            video
        };
        let hdr10 = read(hevc("smpte2084"));
        assert_eq!((hdr10.hdr10_metadata, hdr10.hdr10_peak), (Some(true), Some(4000)));
        assert!(!hdr10_peak_unread(&hdr10));
        let before = MediaStream { hdr10_peak: None, ..hdr10.clone() };
        assert!(hdr10_peak_unread(&before) && hdr_wanted(&before));
        assert_eq!(read(before), hdr10);
        assert_eq!(read(hevc("arib-std-b67")).hdr10_peak, None);
    }

    /// HDR10's static metadata is looked for in the first frames of PQ
    /// video: Quick Sync's tone mapping does nothing without it.
    #[test]
    fn hdr10s_static_metadata_is_found_in_the_frames() {
        let found = |mut video: MediaStream, frames: &str| {
            take_first_frames(&mut video, frames.as_bytes());
            video
        };
        assert_eq!(found(hevc("smpte2084"), HDR10_FRAMES).hdr10_metadata, Some(true));
        assert_eq!(found(hevc("smpte2084"), P81_FRAMES).hdr10_metadata, Some(true));
        assert_eq!(found(hevc("smpte2084"), P7_FEL_FRAMES).hdr10_metadata, Some(true));
        // PQ video that carries none (some encodes leave it out).
        let bare = r#"{"frames":[{"key_frame":1,"side_data_list":[
            {"side_data_type":"H.26[45] User Data Unregistered SEI message"}]}]}"#;
        assert_eq!(found(hevc("smpte2084"), bare).hdr10_metadata, Some(false));
        // The content's light levels alone aren't enough for VAAPI's.
        let levels = r#"{"frames":[{"side_data_list":[{"side_data_type":"Content light level metadata"}]}]}"#;
        assert_eq!(found(hevc("smpte2084"), levels).hdr10_metadata, Some(false));
        // Not looked for in HLG; unknown without frames.
        assert_eq!(found(hevc("arib-std-b67"), HDR10_FRAMES).hdr10_metadata, None);
        assert_eq!(found(hevc("smpte2084"), r#"{"frames":[]}"#).hdr10_metadata, None);
        // Media info from before it was looked for is read again for it
        // alone, and keeps the rest.
        let mut known = found(hevc("smpte2084"), HDR10_FRAMES);
        known.hdr10_metadata = None;
        assert!(hdr_wanted(&known));
        let again = found(known, bare);
        assert_eq!((again.dynamic_range, again.hdr10plus), (Some(DynamicRange::Hdr10), Some(false)));
        assert_eq!(again.hdr10_metadata, Some(false));
    }

    #[test]
    fn odd_ffprobe_output() {
        let json = r#"{
          "streams": [
            {"index":0,"codec_type":"video","codec_name":"mpeg2video","field_order":"tt","avg_frame_rate":"0/0","r_frame_rate":"30000/1001","tags":{"LANGUAGE":"und"}},
            {"index":1,"codec_type":"audio","codec_name":"mp2","duration":"95.5","tags":{"language":""}},
            {"index":2,"codec_type":"data","codec_name":"bin_data"},
            {"index":3,"codec_type":"attachment","codec_name":"ttf"},
            {"index":4,"codec_type":"audio","codec_name":"ac3","duration":"120.25","profile":"unknown"}
          ],
          "format": {"format_name":"mpeg","start_time":"N/A"},
          "chapters": [{"start_time":"0.0","end_time":"60.0","tags":{"TITLE":"Part 1"}}, {"start_time":"60.0"}]
        }"#;
        let info = parse_ffprobe_json(json.as_bytes(), Path::new("old.vob")).unwrap();
        assert_eq!(info.container.as_deref(), Some("mpeg"));
        assert_eq!(
            info.streams.iter().map(|s| s.index).collect::<Vec<_>>(),
            [0, 1, 4],
            "data and attachments are not streams"
        );
        let video = info.video().unwrap();
        assert_eq!(video.interlaced, Some(true));
        assert_eq!(video.frame_rate, Some(29.97), "the real frame rate when the average is unknown");
        assert_eq!(video.language, None, "und is no language");
        assert_eq!(info.stream(1).unwrap().language, None);
        assert_eq!(info.stream(4).unwrap().profile, None);
        assert_eq!(info.duration_ms, Some(120_250), "the longest stream without a format duration");
        assert_eq!(info.start_ms, None);
        assert_eq!(info.chapters.len(), 1, "a chapter without an end is dropped");
        assert_eq!(info.chapters[0].title.as_deref(), Some("Part 1"));
        assert!(parse_ffprobe_json(b"not json", Path::new("a.mkv")).is_err());
    }

    #[test]
    fn implausible_durations_fall_back_to_the_streams() {
        let parse = |json: &str| parse_ffprobe_json(json.as_bytes(), Path::new("a.mkv")).unwrap();
        // A Matroska Duration patched to 1e12 s (what ffprobe reports for
        // it): the tracks' DURATION tags tell the truth.
        let crafted = r#"{"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","tags":{"DURATION":"00:00:04.000000000"}},
            {"index":1,"codec_type":"audio","codec_name":"aac","tags":{"DURATION":"00:00:04.023000000"}}],
          "format":{"format_name":"matroska,webm","duration":"1000000000000.000000","size":"60953","start_time":"1e300"}}"#;
        let info = parse(crafted);
        assert_eq!(info.duration_ms, Some(4_023));
        assert_eq!(info.start_ms, None, "nor is such a start time believed");
        // No stream durations: the size over the streams' bitrates (1 GB at 8 Mbit/s).
        let sized = r#"{"streams":[
            {"index":0,"codec_type":"video","codec_name":"h264","bit_rate":"7000000"},
            {"index":1,"codec_type":"audio","codec_name":"aac","tags":{"BPS":"1000000"}}],
          "format":{"format_name":"matroska,webm","duration":"1e15","size":"1000000000"}}"#;
        assert_eq!(parse(sized).duration_ms, Some(1_000_000));
        // Nothing believable: unknown (jobs refuse the file).
        let hopeless = r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"h264"}],
          "format":{"format_name":"matroska,webm","duration":"1e15"}}"#;
        assert_eq!(parse(hopeless).duration_ms, None);
        // Long but possible: a nine-day recording is believed, and a zero
        // format duration doesn't hide the streams' one.
        let long = r#"{"streams":[],"format":{"format_name":"mpegts","duration":"777600.0"}}"#;
        assert_eq!(parse(long).duration_ms, Some(777_600_000));
        let zero = r#"{"streams":[{"index":0,"codec_type":"audio","codec_name":"mp3","duration":"95.5"}],
          "format":{"format_name":"mp3","duration":"0.000000"}}"#;
        assert_eq!(parse(zero).duration_ms, Some(95_500));
        assert_eq!(parse_clock_ms("01:02:03.500000000"), Some(3_723_500));
        assert_eq!(parse_clock_ms("03.5"), None);
    }

    #[test]
    fn frame_rates_and_windows_media() {
        assert_eq!(parse_rate(Some("25")), Some(25.0));
        assert_eq!(parse_rate(Some("24000/1001")), Some(23.976));
        assert_eq!(parse_rate(Some("0/0")), None);
        assert_eq!(parse_rate(Some("90000/1")), None, "a time base, not a frame rate");
        assert_eq!(parse_rate(Some("N/A")), None);
        assert_eq!(parse_secs_ms("-1.5"), None);
        assert_eq!(parse_secs_ms(" 1.0006 "), Some(1_001));
        let s = |kind| MediaStream { kind, ..Default::default() };
        assert_eq!(
            normalize_container(Some("asf"), Path::new("a.wmv"), &[s(StreamKind::Video)]).as_deref(),
            Some("wmv")
        );
        assert_eq!(
            normalize_container(Some("asf"), Path::new("a.wma"), &[s(StreamKind::Audio)]).as_deref(),
            Some("wma")
        );
        assert_eq!(normalize_container(Some("matroska,webm"), Path::new("a.webm"), &[]).as_deref(), Some("webm"));
        assert_eq!(
            normalize_container(Some("dv"), Path::new("a.dv"), &[]).as_deref(),
            Some("dv"),
            "unknown names pass through"
        );
        assert_eq!(normalize_container(None, Path::new("a.mkv"), &[]), None);
    }

    #[test]
    fn frames_shown_at_their_decode_times_are_suspected() {
        // Video and audio packets in turn; with `shown_later`, every fifth
        // video frame is shown after the four decoded behind it.
        let json = |b_frames: i64, shown_later: bool, packets: i64| {
            let packets: Vec<String> = (0..packets)
                .flat_map(|n| {
                    let dts = n * 1001;
                    let pts = if shown_later && n % 5 == 0 { dts + 4004 } else { dts };
                    [
                        format!(r#"{{"stream_index":0,"pts":{pts},"dts":{dts}}}"#),
                        format!(r#"{{"stream_index":1,"pts":{n},"dts":{n}}}"#),
                    ]
                })
                .collect();
            format!(
                r#"{{"streams":[{{"index":0,"codec_type":"video","codec_name":"hevc","has_b_frames":{b_frames}}},
                    {{"index":1,"codec_type":"audio","codec_name":"aac"}}],
                  "format":{{"format_name":"mov,mp4","duration":"10"}},"packets":[{}]}}"#,
                packets.join(",")
            )
        };
        let suspected = |json: String| {
            parse_ffprobe_json(json.as_bytes(), Path::new("a.mp4")).unwrap().video().unwrap().decode_order_times
        };
        assert!(suspected(json(2, false, 40)), "B-frames, every one shown when it is decoded");
        assert!(!suspected(json(2, true, 40)), "B-frames with times of their own");
        assert!(!suspected(json(0, false, 40)), "no B-frames: decode order is display order");
        assert!(!suspected(json(2, false, 4)), "too few packets to tell");
        let unknown = json(2, false, 40).replacen(r#""pts":0,"dts":0"#, r#""pts":"N/A","dts":0"#, 1);
        assert!(!suspected(unknown), "a packet without a time says nothing");
        assert!(!suspected(SAMPLE.into()), "nothing read, nothing suspected");

        // What decoding such a file gives: frames shown before frames decoded earlier.
        assert_eq!(steps_back(&[50050, 100099, 0, 150149, 300298, 350347, 250248]), 2);
        assert_eq!(steps_back(&[0, 512, 1024, 1536]), 0);
    }
}
