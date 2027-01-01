// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/trickplay.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce; CUDA and Metal from commit 280997b26, #468; read errors from commit a7803020c, #561;
// keyframes read through the Cues and the last thumbnails from commit 81378f263, #630), Copyright (c) 2026
// the Pley authors.
//! Seek-bar preview thumbnails ("trickplay"): one small frame every few
//! seconds, tiled into JPEG sprite sheets. Only keyframes are decoded. A
//! Matroska file's are read through its Cues, only those shown
//! ([`PreviewFrames`]); otherwise the whole file is read, so a set takes as
//! long as its disk or share takes to give it (paused while a playback
//! starts, a transcode runs or a player's subtitles are read, see
//! [`crate::background`]); HDR and Dolby Vision are tone-mapped so previews
//! look like the transcoded picture. Results are cached per file version
//! until every sheet has been fetched (the server keeps its own copy), or for
//! a day (see `cache.rs`).
//!
//! Where the transcoder's own VAAPI pipeline passed its start-up test for
//! the video's codec (Linux, Intel's and AMD's GPUs), the keyframes are
//! decoded and made small on the GPU, and only the thumbnails come down to
//! memory: on a NAS's Celeron, a quarter of the time. HDR, which is tone
//! mapped on the CPU or by libplacebo, and turned video stay in software,
//! and a set the GPU fails to make is made again in software; where that
//! works, every set of that codec is, until a restart. Pley makes
//! its previews in software alone: this differs from its file.
//!
//! A set a read error cuts short (a share that drops) isn't taken for a
//! whole one. Its whole sheets are kept for the next run to go on from,
//! through the Cues too, where Pley makes the set again from the start.
//!
//! Pley's FFmpeg shows every keyframe of an open GOP when it gets no other
//! picture (its patch 1012), and Pley's transcoder looks for that. Here HEVC's
//! are sent so that any FFmpeg does, and an H.264 film with open GOPs is read
//! whole.
//!
//! Up to `--max-previews` sets are made at once ([`default_runs`]): a title
//! someone opened beside the libraries' backlog, which the server
//! spreads over disks. Files on one drive take half of those, rounded up (two
//! of two), so that a share that hangs leaves others the rest. Where runs can't be paused (macOS), one at a time: a
//! second would keep reading through every playback start and transcode.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::process::Command;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::{JoinError, JoinHandle};
use tokio::time::Instant;
use transcoder_api::{
    Capabilities, HwAccel, MediaInfo, MediaStream, Tonemapper, TrickplayInfo, TrickplayProgress, TrickplayRequest,
};

use crate::background::Background;
use crate::cpuload::CpuMeter;
use crate::devices::vaapi_device;
use crate::error::{ApiError, ApiResult};
use crate::extract::{KEEP_FRESH, Lock, Locks, is_matroska, kept_fresh, pass_timeout, step_aside};
use crate::ffmpeg::Ffmpeg;
use crate::matroska::{Budget, PreviewFrames, TOOK_TOO_LONG};
use crate::plan::{
    CpuTonemap, PLACEBO_CURVE, PLACEBO_FALLBACK_PEAK, PLACEBO_STATIC_PEAK, placebo_makes_stills, placebo_still_options,
    untagged_hdr_fix,
};
use crate::probe::{Prober, Slots, Unread, Waits, probe_error};
use crate::util::{MEDIA_INPUT_OPTIONS, background_priority, input_arg, touch};

const COLUMNS: u32 = 10;
const ROWS: u32 = 10;
/// JPEG quality of the sheets (FFmpeg's `-q:v`, 2 to 31, lower is better).
/// Thumbnails are small and seen in passing: at their size 7 looks no
/// different from 5, and takes a fifth less space.
const QUALITY: &str = "7";
/// The version of the sets made here ([`TrickplayInfo::version`]), raised
/// whenever they are made otherwise, so that servers make theirs again. 1:
/// sheets at [`QUALITY`] 7 rather than 5. 2: each thumbnail the last keyframe
/// before its middle, the last ones too, which could be black. Not raised for
/// a change of HDR's tone curve: servers would make every file's sets again,
/// SDR ones too.
pub const VERSION: u32 = 2;
/// The memory the keyframes read through the Cues may take at once.
const KEYFRAME_READ_BYTES: u64 = 256 << 20;
/// The time in ms between two keyframes, at most, in most films: x264 and x265
/// put one every 250 pictures, 10.4 s at 24 a second.
const KEYFRAMES_APART: i64 = 10_500;
/// The shortest time limit a set gets ([`run_limit`]).
const TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How long the file is waited for at first: a share whose disks spin up
/// answers within it.
pub const FILE_LOOK: Duration = Duration::from_secs(60);
/// Sets whose fetched sheets are tracked at once (sets fetched only in part
/// are forgotten beyond that, and left to cache pruning), and files whose read
/// errors are counted (beyond that it is the storage that fails, not those
/// files, and the counts start over).
const MAX_TRACKED: usize = 1000;
/// What FFmpeg (6.1 and later) logs when it can't read its input on (a share
/// that drops, a bad sector, a cloud mount that errors), before the system's
/// words for why. It then makes do with what it has read, and exits as if all
/// were well, or fails if it had read no picture yet. Files that end early get
/// other lines.
const READ_ERROR: &str = "Error during demuxing";
/// How FFmpeg's last line starts where it couldn't open the file, before the
/// words for why.
const UNOPENED: &str = "Error opening input files: ";
/// Its words for why when it is the file that is damaged, not the reading of
/// it that fails (an Ogg file, for one): it won't be whole another time.
const DAMAGED: &str = "Invalid data found when processing input";
/// How many times a set cut short by a read error is given up, to be gone on
/// with when it is asked for again. The next is kept as far as it goes: a bad
/// sector would otherwise be read again at every pass.
const READ_ERROR_TRIES: u32 = 2;
/// A file isn't read again for its previews this soon after a read error:
/// its title may be opened again and again meanwhile, so that a share's short
/// trouble would soon use up every try, and a failing disk would be read over
/// and over while the file plays from it.
const READ_ERRORS_APART: Duration = Duration::from_secs(10 * 60);
/// The places [`read_throughout`] reads a file in, evenly from its start to
/// its end, and how much there. More than its start: what was read of a file
/// before its share dropped may still be in memory.
const PLACES_READ: u64 = 16;
const READ_AT_EACH: u64 = 4096;

pub struct Trickplay {
    ff: Arc<Ffmpeg>,
    prober: Arc<Prober>,
    background: Arc<Background>,
    dir: PathBuf,
    /// `runs` generations at once: the server sends no more, and asks
    /// for what it wants first. Further requests wait their turn. Files on
    /// one drive take half of those, rounded up, and two where there are two:
    /// a title someone opens is made beside its library's others.
    limiter: Slots,
    /// One generation per set, the lock forgotten however it ends.
    locks: Locks,
    /// Sheets fetched so far, per set.
    served: Mutex<HashMap<String, HashSet<u32>>>,
    /// Read errors, by their file's key, until a set of it is kept. Not by
    /// set: a file probed when it can't be read may seem shorter, and its set
    /// then has another interval.
    read_errors: Mutex<HashMap<String, ReadErrors>>,
    /// How busy the processors are: a CPU limit it finds sizes FFmpeg's
    /// threads.
    cpu: Arc<CpuMeter>,
    /// The codecs ([`MediaStream::decode_key`]) VAAPI failed on where software then
    /// succeeded, or timed out on: their sets are made in software until a
    /// restart.
    vaapi_failed: Mutex<HashSet<String>>,
    /// How far each set being made has got, by its file's path as asked
    /// for: 0 to 1 ([`Trickplay::progress`]).
    reading: Arc<Mutex<HashMap<String, f64>>>,
}

/// A file's read errors ([`READ_ERRORS_APART`]).
struct ReadErrors {
    /// Those that cut a set short.
    count: u32,
    /// When the last one was met.
    at: Instant,
}

/// A set's place in [`Trickplay::progress`], let go however its run ends.
struct Reading {
    reading: Arc<Mutex<HashMap<String, f64>>>,
    path: String,
}

impl Reading {
    fn start(reading: &Arc<Mutex<HashMap<String, f64>>>, path: &str) -> Self {
        reading.lock().insert(path.to_owned(), 0.0);
        Self { reading: reading.clone(), path: path.to_owned() }
    }

    /// How far it has got: from the start again for a second run.
    fn set(&self, progress: f64) {
        if let Some(at) = self.reading.lock().get_mut(&self.path) {
            *at = progress;
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.reading.lock().remove(&self.path);
    }
}

/// How far a run has read its file, from a line of FFmpeg's `-progress`
/// output: the furthest of its outputs, the sheets' (which come a hundred
/// thumbnails at a time) or the video copied to nowhere beside them (which
/// keeps up with the reading), after `from_ms`, where it started reading.
/// `None` for other lines.
fn progress_of(line: &str, duration_ms: i64, from_ms: i64) -> Option<f64> {
    let us: f64 = line.strip_prefix("out_time_us=")?.trim().parse().ok()?;
    if duration_ms <= 0 || !us.is_finite() {
        return None;
    }
    Some(((us / 1000.0 + from_ms as f64) / duration_ms as f64).clamp(0.0, 1.0))
}

/// The file in a set's folder that says how many of its sheets were whole
/// when its last run started.
const WHOLE: &str = "whole";

/// The file in a set's folder that says software makes it. A run that goes
/// on with its sheets is software's too, even after a restart: VAAPI may have
/// failed on the set, and would again, and the sheets would be lost.
const IN_SOFTWARE: &str = "software";

/// The whole sheets of a set made in part, in `part`, which a run stopped
/// (a playback starting, the end of quiet hours, a title opened) or a read
/// error cut short: those numbered on from 0 but the last, which may have
/// been cut short, and is removed. Not one that was whole before that run
/// ([`WHOLE`]), which then added none. 0 where there's no such folder, or
/// nothing whole in it. Blocking.
fn sheets_kept(part: &Path) -> u32 {
    let (made, whole) = (count_sheets(part), whole_sheets(part));
    if whole == 0 {
        return 0;
    }
    let last_let_go = whole == made || std::fs::remove_file(part.join(format!("{whole}.jpg"))).is_ok();
    if last_let_go && std::fs::write(part.join(WHOLE), whole.to_string()).is_ok() { whole } else { 0 }
}

/// How many of the sheets in `set`, numbered on from 0, are whole: all but the
/// last, or that too where [`WHOLE`] says so. Blocking.
fn whole_sheets(set: &Path) -> u32 {
    let made = count_sheets(set);
    let before = std::fs::read_to_string(set.join(WHOLE)).ok().and_then(|whole| whole.parse::<u32>().ok()).unwrap_or(0);
    before.min(made).max(made.saturating_sub(1))
}

/// What a set's FFmpeg reads, for thumbnails `interval` ms apart.
#[derive(Debug, Clone, Copy)]
enum Input<'a> {
    /// Video stream `stream` of the file at `path`, whole, or from `from_ms`
    /// on for a set gone on with. `start`: a Matroska file's
    /// ([`matroska_start`]).
    File { path: &'a Path, stream: i64, interval: i64, from_ms: i64, start: Option<i64> },
    /// The keyframes read through its Cues ([`PreviewFrames`]), on its
    /// standard input.
    Keyframes,
}

/// When `media` starts (ms), if it is a Matroska file. Told to decode only
/// keyframes, FFmpeg can't always tell when a video in one starts, and takes
/// the sound's start, or 0, for the file's.
fn matroska_start(media: &MediaInfo) -> Option<i64> {
    is_matroska(media).then(|| media.start_ms.unwrap_or(0))
}

/// What decodes a set's keyframes and makes them small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decoder {
    Software,
    /// VAAPI's decoder and scaler, the thumbnails brought down to memory.
    Vaapi,
}

impl Decoder {
    /// The decoder for `video`: VAAPI where the transcoder's VAAPI pipeline
    /// passed its start-up test for the video's codec, as transcodes take
    /// it, and the video is SDR (HDR is tone mapped on the CPU or by
    /// libplacebo) and not turned (FFmpeg turns frames in memory).
    fn for_video(caps: &Capabilities, video: &MediaStream) -> Self {
        let key = video.decode_key();
        let vaapi = cfg!(target_os = "linux")
            && !video.dynamic_range().is_hdr()
            && video.rotation_degrees() == 0
            && caps.gpu_pipelines.iter().any(|p| p.accel == HwAccel::Vaapi && p.codecs.contains(&key));
        if vaapi { Self::Vaapi } else { Self::Software }
    }

    /// As the log names it.
    fn name(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Vaapi => "VAAPI",
        }
    }
}

/// The filter that makes `video`'s frames thumbnails `width` × `height`
/// with `decoder`, and whether it is libplacebo's (on Vulkan).
fn picture(caps: &Capabilities, video: &MediaStream, width: u32, height: u32, decoder: Decoder) -> (String, bool) {
    if decoder == Decoder::Vaapi {
        // Scaled on the GPU, only the thumbnails brought down: decoded on
        // the GPU but scaled on the CPU took four times software's time.
        return (format!("scale_vaapi=w={width}:h={height}:format=nv12,hwdownload,format=nv12"), false);
    }
    let range = video.dynamic_range();
    if range.is_hdr() && placebo_makes_stills(Some(video), caps) {
        // Handles Dolby Vision profile 5 too (its RPU is on every keyframe).
        // Tone mapped as the video is, by the stream's metadata.
        let fallback = if caps.placebo_fallback_peak { format!(":{PLACEBO_FALLBACK_PEAK}") } else { String::new() };
        let still = placebo_still_options(Some(video));
        let filter = format!(
            "libplacebo=w={width}:h={height}:format=yuv420p:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:{PLACEBO_CURVE}:{PLACEBO_STATIC_PEAK}{fallback}{still}"
        );
        (filter, true)
    } else if range.is_hdr() && caps.tonemappers.contains(&Tonemapper::Zscale) {
        // The CPU's tone mappers need colors: Dolby Vision profile 5 frames have none.
        let tags = untagged_hdr_fix(video).map(|f| format!("{f},")).unwrap_or_default();
        (
            format!(
                "{tags}scale={width}:{height}:flags=bilinear,{}",
                CpuTonemap::of(Some(video), caps).filters(None, false)
            ),
            false,
        )
    } else {
        (format!("scale={width}:{height}:flags=bilinear"), false)
    }
}

/// Whether a set `decoder` failed to make (FFmpeg failed, or made no
/// sheet) is made again in software: one the GPU failed. Not one that took
/// too long, which software would take longer over.
fn again_in_software(decoder: Decoder, result: &ApiResult<u32>) -> bool {
    decoder == Decoder::Vaapi && matches!(result, Err(ApiError::Failed(_)) | Ok(0))
}

/// Thumbnails every 2–10 s: about 360 for a film, more density for short clips.
pub fn default_interval_ms(duration_ms: i64) -> i64 {
    ((duration_ms / 360).clamp(2_000, 10_000) / 1_000) * 1_000
}

/// Sets made at once unless `--max-previews` says otherwise: one for a title
/// someone opened and four for the libraries' backlog (the server sends
/// no more). Where runs can't be paused (macOS), one: a second would keep
/// reading through every playback start and transcode.
pub fn default_runs() -> u32 {
    if cfg!(any(windows, target_os = "linux")) { 5 } else { 1 }
}

/// How long a set may take to make, paused time not counted: an hour, or
/// longer for a file too big to read in that time at 10 MB/s (a slow disk or
/// share, read by others meanwhile), as passes over whole files get
/// ([`pass_timeout`]). A 70 GB file gets about 2 hours.
fn run_limit(bytes: u64) -> Duration {
    pass_timeout(bytes).max(TIMEOUT)
}

/// FFmpeg's thread counts under a CPU limit (a container's `--cpus`), which
/// it doesn't see: it counts the processors it may run on, and threads past
/// the limit only get the whole control group throttled, the server in
/// it too. None without one: FFmpeg's own counts serve best (4 threads of 16
/// made a run slower, and four runs no faster).
fn threads(quota: Option<f64>) -> Option<String> {
    quota.map(|cores| (cores.ceil().max(1.0) as u32).to_string())
}

/// `look`, which blocks, run off the async workers with one of `permits`,
/// and its answer if that comes within `wait`, the wait for a permit
/// included (`None` if not). It keeps its permit until it ends, answered
/// in time or not, so that no more than the permits ever block at once.
pub async fn bounded<T: Send + 'static>(
    permits: Arc<Semaphore>,
    wait: Duration,
    look: impl FnOnce() -> T + Send + 'static,
) -> Result<Option<T>, JoinError> {
    let run = async move {
        let Ok(permit) = permits.acquire_owned().await else { return Ok(None) };
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            Some(look())
        })
        .await
    };
    tokio::time::timeout(wait, run).await.unwrap_or(Ok(None))
}

/// The read error that cut short an FFmpeg run, whether it went through or
/// failed for it, as its `log` says it.
pub fn read_error(log: &str) -> Option<&str> {
    log.lines()
        // Its input's own lines: a title in the file can say anything.
        .filter(|line| line.starts_with("[in#"))
        .filter_map(|line| line.find(READ_ERROR).map(|at| line[at..].trim_end()))
        .find(|error| !error.ends_with(DAMAGED))
}

/// Reads a little of `file`, of `size` bytes, at one of its places
/// ([`PLACES_READ`]).
fn read_at(file: &mut (impl Read + Seek), size: u64, place: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(size.saturating_sub(READ_AT_EACH) * place / (PLACES_READ - 1)))?;
    io::copy(&mut file.take(READ_AT_EACH), &mut io::sink())?;
    Ok(())
}

/// Reads a little of `file`, of `size` bytes, in several places, and says
/// what fails.
pub fn read_throughout(file: &mut (impl Read + Seek), size: u64) -> io::Result<()> {
    (0..PLACES_READ).try_for_each(|place| read_at(file, size, place))
}

/// Reads a little of `file`, of `size` bytes, in its middle, where neither a
/// scan nor FFprobe has: one seek, for each file probed. What fails, where it
/// does in two places more: a bad sector alone doesn't keep a file from
/// playing, and a share that dropped fails them all.
pub fn read_midway(file: &mut (impl Read + Seek), size: u64) -> io::Result<()> {
    let middle = PLACES_READ / 2;
    read_at(file, size, middle)
        .or_else(|_| read_at(file, size, middle / 2))
        .or_else(|_| read_at(file, size, middle + middle / 2))
}

/// Reads a little of `file`, of `size` bytes, at a place that differs each
/// time. What fails, where it does in two places more, as for
/// [`read_midway`].
pub fn read_anywhere(file: &mut (impl Read + Seek), size: u64) -> io::Result<()> {
    let mut read = || {
        let at = uuid::Uuid::new_v4().as_u64_pair().1 % size.max(1);
        file.seek(SeekFrom::Start(at))?;
        io::copy(&mut file.by_ref().take(READ_AT_EACH), &mut io::sink())?;
        Ok(())
    };
    read().or_else(|_: io::Error| read()).or_else(|_| read())
}

/// Marks a set's folder as being written, for the cache's pruning: a marker
/// made and removed in it changes the folder's time on every system.
fn freshen(part: &Path) {
    let marker = part.join(".fresh");
    if std::fs::write(&marker, b"").is_ok() {
        let _ = std::fs::remove_file(&marker);
    }
}

impl Trickplay {
    pub fn new(
        ff: Arc<Ffmpeg>,
        prober: Arc<Prober>,
        background: Arc<Background>,
        dir: PathBuf,
        runs: u32,
        cpu: Arc<CpuMeter>,
    ) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let runs = runs.max(1) as usize;
        Self {
            ff,
            prober,
            background,
            dir,
            limiter: Slots::new(runs, runs.div_ceil(2).max(2).min(runs)),
            locks: Mutex::default(),
            served: Mutex::default(),
            read_errors: Mutex::default(),
            cpu,
            vaapi_failed: Mutex::default(),
            reading: Arc::default(),
        }
    }

    /// How far each set being made now has got, by its file's path as asked
    /// for; those waiting their turn aren't there.
    pub fn progress(&self) -> Vec<TrickplayProgress> {
        let mut sets: Vec<TrickplayProgress> = self
            .reading
            .lock()
            .iter()
            .map(|(path, progress)| TrickplayProgress { path: path.clone(), progress: *progress })
            .collect();
        sets.sort_by(|a, b| a.path.cmp(&b.path));
        sets
    }

    /// Sets being made now, those paused or waiting for a playback's start
    /// or a transcode included.
    pub fn running(&self) -> usize {
        self.limiter.taken()
    }

    pub fn sheet_path(&self, id: &str, n: u32) -> Option<PathBuf> {
        valid_id(id).then(|| self.dir.join(id).join(format!("{n}.jpg"))).filter(|p| p.is_file())
    }

    /// Note that sheet `n` of set `id` has been read for a client. Once every
    /// sheet of the set has been, the set is deleted: the server stores the
    /// sheets it fetches, so this copy would only take space. Blocking.
    pub fn sheet_served(&self, id: &str, n: u32) {
        if !valid_id(id) {
            return;
        }
        let dir = self.dir.join(id);
        let Some(info) = read_index(&dir) else { return };
        let complete = {
            let mut served = self.served.lock();
            if served.len() >= MAX_TRACKED && !served.contains_key(id) {
                served.clear();
            }
            let sheets = served.entry(id.to_owned()).or_default();
            sheets.insert(n);
            let complete = (0..info.sheets).all(|k| sheets.contains(&k));
            if complete {
                served.remove(id);
            }
            complete
        };
        if complete {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => tracing::debug!("seek previews {id} fetched in full, removed"),
                Err(err) => tracing::debug!("could not remove seek previews {id}: {err}"),
            }
        }
    }

    /// Counts a read error that cut a set of the file `key` short; whether
    /// the set is given up for it, to be gone on with when it is asked for
    /// again.
    fn given_up(&self, key: &str) -> bool {
        self.read_failed(key, 1) <= READ_ERROR_TRIES
    }

    /// Notes that the file `key` couldn't be read just now, `sets` of it cut
    /// short: how many have been.
    fn read_failed(&self, key: &str, sets: u32) -> u32 {
        let mut files = self.read_errors.lock();
        if files.len() >= MAX_TRACKED && !files.contains_key(key) {
            files.clear();
        }
        let count = files.get(key).map_or(0, |errors| errors.count) + sets;
        files.insert(key.to_owned(), ReadErrors { count, at: Instant::now() });
        count
    }

    /// What to answer where the file `key` can't be read now: not the file's
    /// failure, which the server would keep. It is asked for again later, and
    /// probed again then.
    fn unread(&self, key: &str, unread: anyhow::Error) -> ApiError {
        // Not counted as a try: nothing was made that could be kept.
        self.read_failed(key, 0);
        self.prober.forget(key);
        ApiError::Internal(unread)
    }

    /// Refuses the file `key` (at `path`) for a while after a read error
    /// ([`READ_ERRORS_APART`]).
    fn readable(&self, path: &Path, key: &str) -> ApiResult<()> {
        match self.read_errors.lock().get(key) {
            Some(errors) if errors.at.elapsed() < READ_ERRORS_APART => Err(ApiError::Internal(
                Unread::because(path, &"it failed a few minutes ago, and is read again later").into(),
            )),
            _ => Ok(()),
        }
    }

    pub async fn generate(&self, req: &TrickplayRequest) -> ApiResult<TrickplayInfo> {
        let path = Path::new(&req.path);
        // One on a share that doesn't answer is taken for one that isn't
        // there (it may be later).
        let file = match self.prober.look_up(path, Waits::Background).await {
            Ok(found) if found.is_file => found,
            _ => return Err(ApiError::NotFound(format!("file not found: {}", req.path))),
        };
        let (key, size) = (&file.key, file.len);
        self.readable(path, key)?;
        let probe = async || match self.prober.probe_found(&file, Waits::Background).await {
            Ok(media) => Ok(media),
            Err(err) if err.is::<Unread>() => Err(self.unread(key, err)),
            Err(err) => Err(probe_error(err)),
        };
        let mut media = probe().await?;
        // Sheets that reach further than the file does: its probe met a read
        // error, and took an MPEG-TS file for a shorter one.
        let reached = {
            let (dir, key) = (self.dir.clone(), key.clone());
            tokio::task::spawn_blocking(move || reached_ms(&dir, &key)).await.unwrap_or_default()
        };
        if media.duration_ms.is_some_and(|duration| duration <= reached) {
            self.prober.forget(key);
            media = probe().await?;
        }
        let video = media.video().ok_or_else(|| ApiError::BadRequest("the file has no video".into()))?;
        let duration =
            media.duration_ms.filter(|d| *d > 0).ok_or_else(|| ApiError::BadRequest("unknown duration".into()))?;
        let interval = req.interval_ms.unwrap_or_else(|| default_interval_ms(duration)).clamp(1_000, 60_000);
        let width = req.width.unwrap_or(320).clamp(96, 640) & !1;
        let (src_w, src_h) = (video.width.unwrap_or(1920).max(2), video.height.unwrap_or(1080).max(2));
        let height = ((width as f64 * src_h as f64 / src_w as f64 / 2.0).round() as u32 * 2).max(2);

        // A set made by another version is another set.
        let id = format!("{key}-{interval}-{width}-v{VERSION}");
        let dir = self.dir.join(&id);
        if let Some(info) = read_index(&dir) {
            touch(&dir.join("index.json"));
            return Ok(info);
        }
        let entry = Lock::acquire(&self.locks, &id);
        let _guard = entry.held.lock.lock().await;
        if let Some(info) = read_index(&dir) {
            touch(&dir.join("index.json"));
            return Ok(info);
        }
        let _slot = self.limiter.take(&file.drive).await.map_err(|e| ApiError::Internal(e.into()))?;
        // The run this one waited for may have met a read error.
        self.readable(path, key)?;

        let caps = &self.ff.caps;
        let codec = video.decode_key();
        let mut decoder = match Decoder::for_video(caps, video) {
            Decoder::Vaapi if self.vaapi_failed.lock().contains(&codec) => Decoder::Software,
            decoder => decoder,
        };
        let count = ((duration + interval - 1) / interval) as u32;
        let start = matroska_start(&media);

        // The set's folder is made once the run may start: made before
        // waiting out a transcode, which may last hours, it would look
        // abandoned. One a run made in part and stopped is gone on with,
        // from its last whole sheet (decision 55 in #492).
        self.background.wait().await;
        let part = self.dir.join(format!("{id}.part"));
        let per_sheet = COLUMNS * ROWS;
        let (mut from, in_software) = {
            let part = part.clone();
            tokio::task::spawn_blocking(move || (sheets_kept(&part), part.join(IN_SOFTWARE).is_file()))
                .await
                .unwrap_or_default()
        };
        // The file is taken for a shorter one than it was then, though probed
        // again since.
        if from * per_sheet >= count {
            from = 0;
        }
        if from == 0 {
            let _ = tokio::fs::remove_dir_all(&part).await;
        } else if in_software {
            decoder = Decoder::Software;
        }
        tokio::fs::create_dir_all(&part).await?;
        let threads = threads(self.cpu.quota());
        let started = std::time::Instant::now();
        let reading = Reading::start(&self.reading, &req.path);
        let (mut fell_back, mut reopened) = (false, false);
        let mut through_cues = start.is_some();
        let limit = run_limit(size);
        let (sheets, cut_short) = loop {
            if decoder == Decoder::Software {
                tokio::fs::write(part.join(IN_SOFTWARE), b"").await?;
            }
            let from_ms = i64::from(from * per_sheet) * interval;
            let input = if through_cues {
                Input::Keyframes
            } else {
                Input::File { path, stream: video.index, interval, from_ms, start }
            };
            let (picture, placebo) = picture(caps, video, width, height, decoder);
            let filter = thumbnails(interval, count - from * per_sheet, &picture, &input);
            let cmd = self.command(input, &filter, placebo, decoder, threads.as_deref(), &part, from);
            // The run writes nothing while it is paused (a transcode may last
            // hours): its folder is marked as being written meanwhile.
            reading.set(from_ms as f64 / duration as f64);
            let progress = |line: &str| {
                if let Some(progress) = progress_of(line, duration, from_ms) {
                    reading.set(progress);
                }
            };
            let run = async {
                if !through_cues {
                    return self.background.run_reading(cmd, limit, progress).await.map(Ok);
                }
                let (film, media, first) = (path.to_owned(), media.clone(), from * per_sheet);
                let frames = move |budget: &Budget| PreviewFrames::new(&film, &media, interval, first, count, budget);
                self.run_on_keyframes(cmd, limit, frames, progress).await
            };
            let ended = match kept_fresh(run, KEEP_FRESH, || freshen(&part)).await {
                Ok(Ok(ended)) => Ok(ended),
                // The pass over the whole file says what is wrong with it,
                // where something is.
                Ok(Err(why)) => {
                    tracing::debug!("seek previews for {} read the whole file: {why}", path.display());
                    through_cues = false;
                    remove_sheets(&part, from).await?;
                    continue;
                }
                Err(err) => Err(err),
            };
            let made = {
                let part = part.clone();
                tokio::task::spawn_blocking(move || count_sheets(&part))
                    .await
                    .map_err(|e| ApiError::Internal(e.into()))?
            };
            let error = match &ended {
                Ok((_, log)) => Unread::in_log(log),
                Err(ApiError::Internal(err)) if err.is::<Unread>() => Some(Unread::again(err)),
                Err(_) => None,
            };
            let went_through = matches!(&ended, Ok((status, _)) if status.success());
            // Its keyframes alone don't do. Whether that is the file's fault, or
            // the GPU's, shows over the whole of it. Where they can't be read to
            // the first sheet's end, time after time, it may still give one.
            let falls_short = match &ended {
                Ok((_, log)) if !went_through || error.is_some() => {
                    Some(format!("FFmpeg failed on its keyframes: {}", log.lines().last().unwrap_or_default()))
                }
                Ok(_) if made < count.div_ceil(per_sheet) => Some(format!("its keyframes made {made} sheets")),
                Err(_) if made == 0 && self.read_errors.lock().contains_key(key) => {
                    error.as_ref().map(ToString::to_string)
                }
                _ => None,
            };
            if through_cues && let Some(why) = falls_short {
                tracing::debug!("seek previews for {} read the whole file: {why}", path.display());
                through_cues = false;
                remove_sheets(&part, from).await?;
                continue;
            }
            // Software made what VAAPI couldn't: the GPU's failure, not the
            // file's.
            if fell_back && made > 0 && (went_through || error.is_some()) {
                self.vaapi_failed.lock().insert(codec.clone());
            }
            // Whether the file couldn't be read, before the GPU or where the
            // run went on from is blamed for it. What was made stays, for the
            // next run to go on with ([`sheets_kept`]). FFmpeg fails for a
            // read error only where it had nothing to write yet.
            if let Some(error) = error {
                // The probe may have met the same trouble: ffprobe then takes
                // an MPEG-TS file, whose length is read off its end, for a
                // shorter one, and says nothing.
                self.prober.forget(key);
                if made > 0 && !self.given_up(key) {
                    break (made, Some(error));
                }
                // The last keyframe's copies ([`thumbnails`]) may have filled
                // a sheet and gone on into this one: the next run makes both.
                if !through_cues && made > from + 1 {
                    tokio::fs::remove_file(part.join(format!("{}.jpg", made - 1))).await?;
                }
                if made == 0 {
                    // Not counted as a try: there is nothing to keep.
                    self.read_failed(key, 0);
                }
                // Not the file's failure: the server asks again later.
                return Err(ApiError::Internal(error.into()));
            }
            let result = match ended {
                Ok(_) if went_through => Ok(made),
                Ok((_, log)) => Err(ApiError::Failed(log.lines().last().unwrap_or("ffmpeg failed").to_owned())),
                Err(err) => Err(err),
            };
            // FFmpeg fails the same way on a damaged file and on one that
            // can't be read (its share dropped before enough of it was).
            if matches!(result, Err(ApiError::Failed(_)))
                && let Some(unread) = self.prober.unread(&file, Waits::Background).await
            {
                return Err(self.unread(key, unread.into()));
            }
            // It couldn't be opened, and reads now: a share that reconnected,
            // unless it fails again.
            if let Err(ApiError::Failed(said)) = &result
                && !reopened
                && said.starts_with(UNOPENED)
                && !said.trim_end().ends_with(DAMAGED)
            {
                reopened = true;
                continue;
            }
            // Gone on with but nothing added: no keyframe follows where it
            // went on from, and FFmpeg may fail for it. Made again from the
            // start, on the same decoder.
            let stalled = made <= from && matches!(result, Ok(_) | Err(ApiError::Failed(_)));
            if from > 0 && stalled {
                empty(&part).await?;
                from = 0;
                continue;
            }
            // Too long on the GPU: software, which would take longer still,
            // isn't tried now, but makes that codec's next sets. Not where the
            // keyframes took too long to read.
            if decoder == Decoder::Vaapi && matches!(&result, Err(ApiError::Timeout(why)) if why != TOOK_TOO_LONG) {
                self.vaapi_failed.lock().insert(codec.clone());
            }
            if again_in_software(decoder, &result) {
                let said = match &result {
                    Err(ApiError::Failed(said)) => said.as_str(),
                    _ => "no sheets",
                };
                tracing::warn!(
                    "seek previews for {} failed on {}, made in software instead: {said}",
                    path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                    decoder.name()
                );
                empty(&part).await?;
                (decoder, fell_back, from) = (Decoder::Software, true, 0);
                continue;
            }
            match result {
                Ok(0) => {
                    let _ = tokio::fs::remove_dir_all(&part).await;
                    return Err(ApiError::Failed("no thumbnails could be made".into()));
                }
                Ok(sheets) => break (sheets, None),
                Err(err) => {
                    let _ = tokio::fs::remove_dir_all(&part).await;
                    return Err(err);
                }
            }
        };
        // A set cut short counts the whole file's thumbnails all the same:
        // clients find no sheet for the times it doesn't reach, and show
        // none, rather than its last one. Its last sheet, black past the read
        // error, isn't kept, unless it's all there is.
        let (sheets, count) = match cut_short {
            None => (sheets, count.min(sheets * per_sheet)),
            Some(_) if sheets > from.max(1) => {
                tokio::fs::remove_file(part.join(format!("{}.jpg", sheets - 1))).await?;
                (sheets - 1, count)
            }
            Some(_) => (sheets, count),
        };
        let info = TrickplayInfo {
            id: id.clone(),
            interval_ms: interval,
            width,
            height,
            columns: COLUMNS,
            rows: ROWS,
            count,
            sheets,
            cut_short: cut_short.is_some(),
            version: VERSION,
        };
        for mark in [WHOLE, IN_SOFTWARE] {
            let _ = tokio::fs::remove_file(part.join(mark)).await;
        }
        tokio::fs::write(part.join("index.json"), serde_json::to_vec(&info).map_err(anyhow::Error::from)?).await?;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::rename(&part, &dir).await?;
        self.read_errors.lock().remove(key);
        if let Some(error) = cut_short {
            tracing::warn!("{}: {error}, again: its seek previews are kept as far as they go", path.display());
        }
        tracing::info!(
            "seek previews for {} ({} thumbnails, {}{}{}{}) made in {:.1}s",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
            info.count.min(sheets * per_sheet),
            decoder.name(),
            if fell_back { " after VAAPI failed" } else { "" },
            if through_cues { ", through the cues" } else { "" },
            if from > 0 { format!(", on from sheet {from}") } else { String::new() },
            started.elapsed().as_secs_f32()
        );
        Ok(info)
    }

    /// Runs `cmd` on the keyframes `frames` finds, read as FFmpeg takes them:
    /// how it ended and its log, or why the whole file has to be read instead.
    /// An error, where FFmpeg can't run or either runs out of time (the whole
    /// file would take longer still), or the file can't be read on ([`Unread`]):
    /// the sheets made until then stay.
    async fn run_on_keyframes(
        &self,
        cmd: Command,
        limit: Duration,
        frames: impl FnOnce(&Budget) -> Result<PreviewFrames, String> + Send + 'static,
        progress: impl FnMut(&str),
    ) -> ApiResult<Result<(ExitStatus, String), String>> {
        let budget = Arc::new(Budget::new(KEYFRAME_READ_BYTES, limit));
        let found = tokio::task::spawn_blocking({
            let budget = budget.clone();
            move || frames(&budget)
        });
        let frames = match in_time(limit, found).await? {
            Ok(frames) => frames,
            Err(why) => return Ok(Err(why)),
        };
        // Two pieces wait for FFmpeg at most: a paused one holds the readers up.
        let (pieces, input) = mpsc::channel(2);
        let (background, runtime) = (self.background.clone(), tokio::runtime::Handle::current());
        let reads = budget.clone();
        let read = tokio::task::spawn_blocking(move || {
            // Until the run is let go of, at most.
            let wait = || {
                let started = std::time::Instant::now();
                runtime.block_on(async {
                    tokio::select! {
                        () = background.wait() => {}
                        () = pieces.closed() => {}
                    }
                });
                started.elapsed()
            };
            let gate = Mutex::new(());
            let busy = || background.held() && !pieces.is_closed();
            let aside = |budget: &Budget| step_aside(&gate, busy, wait, budget);
            frames.send(&budget, &aside, |piece| pieces.blocking_send(piece).is_ok())
        });
        let ran = self.background.run_fed(cmd, limit, input, progress).await?;
        match in_time(limit, read).await? {
            Ok(()) => Ok(Ok(ran)),
            Err(why) if reads.read_failed() => Err(ApiError::Internal(Unread::to_its_end(&why).into())),
            Err(why) if why == TOOK_TOO_LONG => Err(ApiError::Timeout(why)),
            Err(why) => Ok(Err(why)),
        }
    }

    /// FFmpeg's command for a set: `filter` over `input`, decoded by
    /// `decoder`, its sheets written into `part` from number `first` on. Under
    /// a CPU limit, its decoder and filters take `threads`.
    #[allow(clippy::too_many_arguments)]
    fn command(
        &self,
        input: Input,
        filter: &str,
        placebo: bool,
        decoder: Decoder,
        threads: Option<&str>,
        part: &Path,
        first: u32,
    ) -> Command {
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error", "-nostats", "-progress", "pipe:1", "-stats_period", "2"]);
        if let Some(threads) = threads {
            cmd.args(["-filter_threads", threads]);
        }
        if placebo {
            cmd.args(["-init_hw_device", "vulkan=vk", "-filter_hw_device", "vk"]);
        }
        if let Some(threads) = threads {
            // Before the input: the decoder's.
            cmd.args(["-threads", threads]);
        }
        if decoder == Decoder::Vaapi {
            // Frames kept on the GPU for its scaler, as transcodes' are.
            cmd.args(["-hwaccel", "vaapi", "-hwaccel_device", vaapi_device(), "-hwaccel_output_format", "vaapi"]);
        }
        // Decoding keyframes only is what makes this cheap.
        cmd.args(["-skip_frame", "nokey"]).args(MEDIA_INPUT_OPTIONS);
        let stream = match input {
            Input::File { path, stream, interval, from_ms, start } => {
                if start.is_some() {
                    cmd.arg("-copyts");
                }
                if from_ms > 0 {
                    // A set made in part goes on where its last whole sheet
                    // ends, from the keyframe before: the one shown there.
                    let at = from_ms + start.unwrap_or(0);
                    cmd.args(["-seek_timestamp", if start.is_some() { "1" } else { "0" }, "-noaccurate_seek"]);
                    cmd.args(["-ss", &format!("{at}ms")]);
                }
                // Half a thumbnail later, for `thumbnails`. A file's own times
                // (`-copyts`) count from its start here.
                let shift = interval / 2 - start.map_or(0, |start| start + from_ms);
                cmd.args(["-itsoffset", &format!("{shift}ms")]);
                // Where a file only says when to decode its pictures (AVI), a
                // keyframe would be shown at the next one's time.
                cmd.args(["-fflags", "+genpts"]).arg("-i").arg(input_arg(path));
                stream
            }
            Input::Keyframes => {
                cmd.args(["-f", "matroska", "-i", "pipe:0"]);
                0
            }
        };
        cmd.args(["-map", &format!("0:{stream}"), "-an", "-sn", "-dn", "-vf", filter]);
        let first = first.to_string();
        cmd.args(["-fps_mode", "passthrough", "-c:v", "mjpeg", "-q:v", QUALITY, "-start_number", &first]);
        cmd.arg(part.join("%d.jpg"));
        // How far it has read, for Activity: the sheets' output says so a
        // hundred thumbnails at a time, so the video is copied to nowhere
        // beside it too, which costs no decoding and keeps up with the
        // reading ([`progress_of`]).
        cmd.args(["-map", &format!("0:{stream}"), "-c", "copy", "-f", "null", "-"]);
        background_priority(&mut cmd);
        cmd
    }
}

/// Set ids are file keys plus numbers: nothing that could leave the folder.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn read_index(dir: &Path) -> Option<TrickplayInfo> {
    serde_json::from_slice(&std::fs::read(dir.join("index.json")).ok()?).ok()
}

/// The filter that makes `slots` thumbnails `interval` ms apart, tiled into
/// sheets, with `picture` of the keyframes read from `input`. Each shows the
/// last keyframe before the middle of its time and the next one's: over the
/// file, the keyframes come half a thumbnail late, and `fps` rounds down. Were
/// it to round to the nearest instead, it would drop a last keyframe that comes
/// before its thumbnail: all it knows of the video's end is that keyframe's own.
/// Those read through the Cues come at their thumbnails' own times.
///
/// The last keyframe fills the thumbnails after it. Through the Cues, it comes
/// again at the last one's time. A read of the file may have been cut short, so
/// there it only fills those until the next keyframe would have come
/// ([`KEYFRAMES_APART`]).
fn thumbnails(interval: i64, slots: u32, picture: &str, input: &Input) -> String {
    let copies = match input {
        Input::Keyframes => String::new(),
        Input::File { .. } => format!(",tpad=stop={}:stop_mode=clone", KEYFRAMES_APART / interval + 1),
    };
    format!(
        "fps=1000/{interval}:start_time=0:round=down:eof_action=pass,{picture}{copies},\
         trim=end_frame={slots},tile={COLUMNS}x{ROWS}"
    )
}

/// What `read` found, within `limit`: one of a share that hangs never ends, and
/// is left behind.
async fn in_time<T>(limit: Duration, read: JoinHandle<Result<T, String>>) -> ApiResult<Result<T, String>> {
    let read = tokio::time::timeout(limit, read).await.map_err(|_| ApiError::Timeout(TOOK_TOO_LONG.into()))?;
    Ok(read.unwrap_or_else(|e| Err(e.to_string())))
}

/// Empties a set's folder, to make it again from the start.
async fn empty(part: &Path) -> io::Result<()> {
    let _ = tokio::fs::remove_dir_all(part).await;
    tokio::fs::create_dir_all(part).await
}

/// Removes the sheets of a set's folder from number `from` on.
async fn remove_sheets(part: &Path, from: u32) -> io::Result<()> {
    for n in from.. {
        match tokio::fs::remove_file(part.join(format!("{n}.jpg"))).await {
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            removed => removed?,
        }
    }
    Ok(())
}

fn count_sheets(dir: &Path) -> u32 {
    (0..).take_while(|n| dir.join(format!("{n}.jpg")).is_file()).count() as u32
}

/// How far (ms) into the file `key` the whole sheets of its sets in `dir`
/// reach, however far apart their thumbnails are. 0 with none. Blocking.
fn reached_ms(dir: &Path, key: &str) -> i64 {
    let reached = |set: std::fs::DirEntry| {
        let interval: i64 = set.file_name().to_str()?.strip_prefix(key)?.split('-').nth(1)?.parse().ok()?;
        Some(i64::from(whole_sheets(&set.path()) * COLUMNS * ROWS).saturating_mul(interval))
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(reached).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use transcoder_api::StreamKind;

    use super::*;
    use crate::util::file_key;

    #[test]
    fn intervals_scale_with_length() {
        assert_eq!(default_interval_ms(2 * 3_600_000), 10_000);
        assert_eq!(default_interval_ms(45 * 60_000), 7_000);
        assert_eq!(default_interval_ms(20 * 60_000), 3_000);
        assert_eq!(default_interval_ms(60_000), 2_000);
    }

    /// Several sets at once only where a run can be paused: elsewhere a
    /// second would keep reading through every playback start.
    #[tokio::test]
    async fn runs_default_to_five_where_they_can_be_paused() {
        let mut cmd = if cfg!(windows) {
            let mut cmd = Command::new("ping");
            cmd.args(["-n", "30", "127.0.0.1"]);
            cmd
        } else {
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            cmd
        };
        let mut child = cmd.kill_on_drop(true).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pauses = crate::background::pause(&child, true);
        if pauses {
            assert!(crate::background::pause(&child, false));
        }
        child.kill().await.unwrap();
        assert_eq!(default_runs(), if pauses { 5 } else { 1 });
    }

    #[test]
    fn progress_is_read_from_ffmpegs_lines() {
        assert_eq!(progress_of("out_time_us=30000000", 60_000, 0), Some(0.5));
        assert_eq!(progress_of("out_time_us=90000000", 60_000, 0), Some(1.0), "never past the end");
        assert_eq!(progress_of("out_time_us=N/A", 60_000, 0), None);
        assert_eq!(progress_of("out_time_us=-5", 60_000, 0), Some(0.0));
        assert_eq!(progress_of("frame=12", 60_000, 0), None);
        assert_eq!(progress_of("out_time_us=1000", 0, 0), None, "no length");
        assert_eq!(progress_of("out_time_us=15000000", 60_000, 30_000), Some(0.75), "after where it started");
    }

    /// A set's run says how far it has read as it goes, not only a sheet at
    /// a time, and makes the same sheets as without.
    #[tokio::test]
    async fn a_run_reports_how_far_it_has_read() {
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=duration=240:size=320x180:rate=12"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "24"])
            .arg(&movie)
            .status()
            .unwrap();
        assert!(made.success());
        let ff = Arc::new(Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            caps: Default::default(),
            segment_times_relative: true,
        });
        let prober = Arc::new(Prober::new(ff.clone(), Arc::new(crate::metrics::Metrics::default()), 1));
        let background = Background::new();
        let trickplay = Trickplay::new(ff, prober, background.clone(), dir.path().join("trickplay"), 1, Arc::default());
        let part = dir.path().join("set.part");
        std::fs::create_dir(&part).unwrap();
        // Two seconds apart: 120 thumbnails, two sheets.
        let filter = "fps=1000/2000,scale=160:90:flags=bilinear,tile=10x10";
        let cmd = trickplay.command(whole(&movie), filter, false, Decoder::Software, None, &part, 0);
        let mut seen = Vec::new();
        let run = background.run_reading(cmd, Duration::from_secs(120), |line| {
            if let Some(progress) = progress_of(line, 240_000, 0) {
                seen.push(progress);
            }
        });
        let (status, log) = run.await.unwrap();
        assert!(status.success(), "{log}");
        assert_eq!(count_sheets(&part), 2);
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
        // The copy beside the sheets reads to the end, which the sheets'
        // output alone says only as its last sheet comes.
        assert!(seen.last().is_some_and(|last| *last > 0.99), "{seen:?}");
    }

    /// A set a run made in part and stopped is gone on with from its last
    /// whole sheet, the one after it made again (decision 55 in #492).
    #[tokio::test]
    async fn a_set_made_in_part_is_gone_on_with() {
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=duration=240:size=320x180:rate=12"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "12"])
            .arg(&movie)
            .status()
            .unwrap();
        assert!(made.success());
        let ff = Arc::new(Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            caps: transcoder_api::Capabilities { ffprobe_available: true, ..Default::default() },
            segment_times_relative: true,
        });
        let prober = Arc::new(Prober::new(ff.clone(), Arc::new(crate::metrics::Metrics::default()), 1));
        let sets = dir.path().join("trickplay");
        let trickplay = Trickplay::new(ff, prober, Background::new(), sets.clone(), 1, Arc::default());
        // A thumbnail a second: 240, in three sheets.
        let req =
            TrickplayRequest { path: movie.to_string_lossy().into_owned(), interval_ms: Some(1000), width: Some(96) };
        let whole = trickplay.generate(&req).await.unwrap();
        assert_eq!((whole.sheets, whole.count), (3, 240));
        let set = sets.join(&whole.id);
        let second = std::fs::read(set.join("1.jpg")).unwrap();

        // Stopped as it made its third sheet: the first two kept, the third
        // cut short.
        let part = sets.join(format!("{}.part", whole.id));
        std::fs::create_dir(&part).unwrap();
        std::fs::write(part.join("0.jpg"), b"kept").unwrap();
        std::fs::copy(set.join("1.jpg"), part.join("1.jpg")).unwrap();
        std::fs::write(part.join("2.jpg"), b"cut sh").unwrap();
        std::fs::remove_dir_all(&set).unwrap();
        let again = trickplay.generate(&req).await.unwrap();
        assert_eq!(again, whole);
        assert_eq!(std::fs::read(set.join("0.jpg")).unwrap(), b"kept", "not made again");
        assert_eq!(std::fs::read(set.join("1.jpg")).unwrap(), second);
        let third = std::fs::read(set.join("2.jpg")).unwrap();
        assert!(third.len() > 100 && third.ends_with(&[0xFF, 0xD9]), "made again whole");

        // One sheet alone, maybe cut short: made from the start.
        std::fs::remove_dir_all(&set).unwrap();
        std::fs::create_dir(&part).unwrap();
        std::fs::write(part.join("0.jpg"), b"cut sh").unwrap();
        trickplay.generate(&req).await.unwrap();
        assert_ne!(std::fs::read(set.join("0.jpg")).unwrap(), b"cut sh");

        // A file with no keyframe after where it would go on from (its
        // keyframes are at 0 and 190 s): made from the start.
        let sparse = dir.path().join("sparse.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=duration=240:size=320x180:rate=12"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "2280", "-sc_threshold", "0"])
            .arg(&sparse)
            .status()
            .unwrap();
        assert!(made.success());
        let req = TrickplayRequest { path: sparse.to_string_lossy().into_owned(), ..req };
        let whole = trickplay.generate(&req).await.unwrap();
        let set = sets.join(&whole.id);
        let part = sets.join(format!("{}.part", whole.id));
        std::fs::remove_dir_all(&set).unwrap();
        std::fs::create_dir(&part).unwrap();
        for sheet in 0..3 {
            std::fs::write(part.join(format!("{sheet}.jpg")), b"kept").unwrap();
        }
        assert_eq!(trickplay.generate(&req).await.unwrap(), whole);
        assert_ne!(std::fs::read(set.join("0.jpg")).unwrap(), b"kept", "made again");
    }

    #[tokio::test]
    async fn a_set_is_in_progress_only_while_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, background, req) = without_ffmpeg(dir.path());
        let starting = background.start();
        let run = tokio::spawn({
            let trickplay = trickplay.clone();
            async move { trickplay.generate(&req).await }
        });
        // Waiting for a playback's start: not yet.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(trickplay.progress().is_empty());
        let reading = Reading::start(&trickplay.reading, "other.mkv");
        reading.set(0.38);
        assert_eq!(trickplay.progress(), [TrickplayProgress { path: "other.mkv".into(), progress: 0.38 }]);
        drop(reading);
        // FFmpeg isn't there: once it has run, it's gone.
        drop(starting);
        assert!(run.await.unwrap().is_err());
        assert!(trickplay.progress().is_empty());
    }

    #[test]
    fn the_time_limit_grows_with_the_file() {
        assert_eq!(run_limit(0), Duration::from_secs(3600));
        assert_eq!(run_limit(1_000_000_000), Duration::from_secs(3600), "1 GB: an hour");
        assert_eq!(run_limit(70_000_000_000), Duration::from_secs(7000), "a 70 GB remux: nearly 2 hours");
    }

    #[test]
    fn threads_follow_a_cpu_limit() {
        assert_eq!(threads(Some(2.0)).as_deref(), Some("2"));
        assert_eq!(threads(Some(2.5)).as_deref(), Some("3"));
        assert_eq!(threads(Some(0.5)).as_deref(), Some("1"));
        assert_eq!(threads(None), None, "FFmpeg's own counts");
        // Before the input, they are the decoder's; the filters' are global.
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, _, _) = without_ffmpeg(dir.path());
        let args = |threads| {
            let cmd = trickplay.command(
                whole(Path::new("movie.mkv")),
                "fps=1",
                false,
                Decoder::Software,
                threads,
                Path::new("set.part"),
                0,
            );
            cmd.as_std().get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        let limited = args(Some("2"));
        assert!(
            limited.starts_with(
                "-hide_banner -nostdin -loglevel error -nostats -progress pipe:1 -stats_period 2 -filter_threads 2 -threads 2 "
            ),
            "{limited}"
        );
        assert!(limited.contains(" -threads 2 -skip_frame nokey -format_whitelist "), "{limited}");
        let free = args(None);
        assert!(!free.contains("threads"), "{free}");
    }

    /// Capabilities whose VAAPI pipeline passed its start-up test for `codecs`.
    fn vaapi_for(codecs: &[&str]) -> Capabilities {
        Capabilities {
            gpu_pipelines: vec![transcoder_api::GpuPipeline {
                accel: HwAccel::Vaapi,
                codecs: codecs.iter().map(|&c| c.to_owned()).collect(),
                ..Default::default()
            }],
            tonemappers: vec![Tonemapper::Zscale],
            ..Default::default()
        }
    }

    #[test]
    fn vaapi_decodes_what_its_pipeline_passed_for() {
        let h264 = crate::matroska::tests::stream(0, StreamKind::Video, "h264");
        let vaapi = vaapi_for(&["h264"]);
        let gpu = if cfg!(target_os = "linux") { Decoder::Vaapi } else { Decoder::Software };
        assert_eq!(Decoder::for_video(&vaapi, &h264), gpu);
        // Not a codec its test didn't pass for, nor without a pipeline.
        let hevc = crate::matroska::tests::stream(0, StreamKind::Video, "hevc");
        assert_eq!(Decoder::for_video(&vaapi, &hevc), Decoder::Software);
        assert_eq!(Decoder::for_video(&Capabilities::default(), &h264), Decoder::Software);
        // Nor another accelerator's pipeline.
        let mut cuda = vaapi_for(&["h264"]);
        cuda.gpu_pipelines[0].accel = HwAccel::Nvenc;
        assert_eq!(Decoder::for_video(&cuda, &h264), Decoder::Software);
        // HDR is tone mapped in software, and turned video turned there.
        let hdr = MediaStream { dynamic_range: Some(transcoder_api::DynamicRange::Hdr10), ..h264.clone() };
        assert_eq!(Decoder::for_video(&vaapi, &hdr), Decoder::Software);
        let turned = MediaStream { rotation: Some(90), ..h264.clone() };
        assert_eq!(Decoder::for_video(&vaapi, &turned), Decoder::Software);
        // 4:2:2 is another key, which the pipeline's test didn't try.
        let camera = MediaStream { pix_fmt: Some("yuv422p".into()), ..h264 };
        assert_eq!(Decoder::for_video(&vaapi, &camera), Decoder::Software);
    }

    /// Thumbnails of HDR are tone mapped as the CPU tone maps the video.
    #[test]
    fn thumbnails_of_hdr_are_tone_mapped_as_the_video_is() {
        let mut caps = Capabilities { tonemappers: vec![Tonemapper::Zscale], ..Default::default() };
        let mut hdr10 = crate::matroska::tests::stream(0, StreamKind::Video, "hevc");
        hdr10.dynamic_range = Some(transcoder_api::DynamicRange::Hdr10);
        let made = |caps: &Capabilities| picture(caps, &hdr10, 320, 180, Decoder::Software).0;
        let scaled = "colorspace=bt2020nc,scale=320:180:flags=bilinear,";
        assert!(made(&caps).ends_with(&format!("{scaled}{}", crate::plan::ZSCALE_TONEMAP)), "{}", made(&caps));
        caps.tonemapx = true;
        let curve = crate::plan::tonemapx(None, false, false);
        assert!(made(&caps).ends_with(&format!("{scaled}{curve}")), "{}", made(&caps));
        // By libplacebo on a GPU, not on a CPU's Vulkan, which is slower.
        caps.tonemappers.push(Tonemapper::Libplacebo);
        assert!(made(&caps).starts_with("libplacebo="), "{}", made(&caps));
        caps.placebo_software = true;
        assert!(made(&caps).contains("tonemapx="), "{}", made(&caps));
    }

    #[test]
    fn vaapi_scales_on_the_gpu_and_brings_down_only_thumbnails() {
        let h264 = crate::matroska::tests::stream(0, StreamKind::Video, "h264");
        let caps = vaapi_for(&["h264"]);
        let (gpu, placebo) = picture(&caps, &h264, 320, 180, Decoder::Vaapi);
        assert_eq!(gpu, "scale_vaapi=w=320:h=180:format=nv12,hwdownload,format=nv12");
        assert!(!placebo);
        assert_eq!(picture(&caps, &h264, 320, 180, Decoder::Software).0, "scale=320:180:flags=bilinear");
        // HDR keeps its tone mapper.
        let hdr = MediaStream { dynamic_range: Some(transcoder_api::DynamicRange::Hdr10), ..h264 };
        assert!(picture(&caps, &hdr, 320, 180, Decoder::Software).0.contains("zscale"));

        let dir = tempfile::tempdir().unwrap();
        let (trickplay, _, _) = without_ffmpeg(dir.path());
        let args = |decoder| {
            let cmd = trickplay.command(
                whole(Path::new("movie.mkv")),
                "fps=1",
                false,
                decoder,
                None,
                Path::new("set.part"),
                0,
            );
            cmd.as_std().get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
        };
        let vaapi = args(Decoder::Vaapi);
        let device = vaapi_device();
        assert!(
            vaapi.contains(&format!(
                "-hwaccel vaapi -hwaccel_device {device} -hwaccel_output_format vaapi -skip_frame nokey "
            )),
            "{vaapi}"
        );
        let software = args(Decoder::Software);
        assert!(!software.contains("hwaccel"), "{software}");
        assert!(software.contains("-stats_period 2 -skip_frame nokey "), "{software}");
    }

    #[test]
    fn what_the_gpu_fails_is_made_again_in_software() {
        let failed = || Err(ApiError::Failed("Failed to initialise VAAPI connection".into()));
        assert!(again_in_software(Decoder::Vaapi, &failed()));
        assert!(again_in_software(Decoder::Vaapi, &Ok(0)), "no sheets");
        assert!(!again_in_software(Decoder::Vaapi, &Ok(3)));
        // Not what took too long, nor what software failed.
        assert!(!again_in_software(Decoder::Vaapi, &Err(ApiError::Timeout("ffmpeg took too long".into()))));
        assert!(!again_in_software(Decoder::Software, &failed()));
        assert!(!again_in_software(Decoder::Software, &Ok(0)));
    }

    #[tokio::test]
    async fn probe_failures_that_may_pass_are_not_failures() {
        // ffprobe can't start.
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, _, _) = without_ffmpeg(dir.path());
        let unprobed = dir.path().join("unprobed.mkv");
        std::fs::write(&unprobed, b"not probed yet").unwrap();
        let req = TrickplayRequest { path: unprobed.to_string_lossy().into_owned(), ..Default::default() };
        assert!(matches!(trickplay.generate(&req).await, Err(ApiError::Internal(_))));
    }

    #[tokio::test(start_paused = true)]
    async fn kept_fresh_marks_its_folder_while_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("set.part");
        std::fs::create_dir(&part).unwrap();
        let made = std::fs::metadata(&part).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        // A run paused through a long transcode writes nothing...
        let mut marked = 0;
        let paused = kept_fresh(std::future::pending::<()>(), KEEP_FRESH, || {
            marked += 1;
            freshen(&part);
        });
        assert!(tokio::time::timeout(Duration::from_secs(25 * 60), paused).await.is_err());
        // ...but its folder is marked as being written as it starts and every
        // 10 minutes: its time changes, and nothing is left in it.
        assert_eq!(marked, 3);
        assert!(std::fs::metadata(&part).unwrap().modified().unwrap() > made);
        assert_eq!(std::fs::read_dir(&part).unwrap().count(), 0);
    }

    /// Previews without FFmpeg (it isn't there): see [`with_ffmpeg`].
    fn without_ffmpeg(dir: &Path) -> (Arc<Trickplay>, Arc<Background>, TrickplayRequest) {
        with_ffmpeg(dir, dir.join("no-ffmpeg"))
    }

    /// Previews made with `ffmpeg`, one at a time, and a film ffprobe would
    /// have read: the request for it, and the background work it waits for.
    fn with_ffmpeg(dir: &Path, ffmpeg: PathBuf) -> (Arc<Trickplay>, Arc<Background>, TrickplayRequest) {
        with_tools(dir, ffmpeg, dir.join("no-ffprobe"), Capabilities::default())
    }

    /// [`with_ffmpeg`], what FFmpeg can do, and `ffprobe` for files not probed
    /// yet.
    fn with_tools(
        dir: &Path,
        ffmpeg: PathBuf,
        ffprobe: PathBuf,
        caps: Capabilities,
    ) -> (Arc<Trickplay>, Arc<Background>, TrickplayRequest) {
        let caps = Capabilities { ffprobe_available: ffprobe.is_file(), ..caps };
        let ff = Arc::new(Ffmpeg { ffmpeg, ffprobe, caps, segment_times_relative: true });
        let prober = Arc::new(Prober::new(ff.clone(), Arc::new(crate::metrics::Metrics::default()), 1));
        let background = Background::new();
        let trickplay =
            Trickplay::new(ff, prober.clone(), background.clone(), dir.join("trickplay"), 1, Arc::default());
        let movie = dir.join("movie.mkv");
        std::fs::write(&movie, b"not really a movie").unwrap();
        probed(&prober, &movie);
        let req = TrickplayRequest { path: movie.to_string_lossy().into_owned(), ..Default::default() };
        (Arc::new(trickplay), background, req)
    }

    /// Takes `movie` for 1,000 seconds of video, as if ffprobe had read it:
    /// 500 thumbnails, in five sheets.
    fn probed(prober: &Prober, movie: &Path) {
        let video = crate::matroska::tests::stream(0, StreamKind::Video, "h264");
        let media = MediaInfo { duration_ms: Some(1_000_000), streams: vec![video], ..Default::default() };
        prober.remember(movie, media);
    }

    #[tokio::test]
    async fn files_that_do_not_answer_hold_a_few_threads_at_most() {
        let permits = Arc::new(Semaphore::new(2));
        let wait = Duration::from_millis(100);
        // Files on a share that doesn't answer are taken for files that
        // aren't there, but keep their threads and permits...
        let mut releases = Vec::new();
        for _ in 0..2 {
            let (release, held) = std::sync::mpsc::channel::<()>();
            assert_eq!(bounded(permits.clone(), wait, move || held.recv().ok()).await.unwrap(), None);
            releases.push(release);
        }
        // ...so that no other file is looked at, however often it is asked for.
        let looked = Arc::new(AtomicBool::new(false));
        for _ in 0..3 {
            let looked = looked.clone();
            let look = move || {
                looked.store(true, Ordering::SeqCst);
            };
            assert_eq!(bounded(permits.clone(), wait, look).await.unwrap(), None);
        }
        assert!(!looked.load(Ordering::SeqCst));
        // Once the share answers, files are looked at again.
        for release in releases {
            release.send(()).unwrap();
        }
        assert_eq!(bounded(permits, Duration::from_secs(10), || 3).await.unwrap(), Some(3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_is_waited_for_a_minute_at_most_its_turn_included() {
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, _, req) = without_ffmpeg(dir.path());
        // Every look is taken by files that don't answer.
        let _taken = trickplay.prober.hold_look_ups(Path::new(&req.path), Waits::Background);
        let asked = tokio::time::Instant::now();
        assert!(matches!(trickplay.generate(&req).await, Err(ApiError::NotFound(_))));
        assert!(asked.elapsed() >= FILE_LOOK);
    }

    /// A drive that hangs holds its own turns: sets of files on another are
    /// made meanwhile.
    #[tokio::test]
    async fn sets_of_one_drive_hold_up_none_of_another() {
        let dir = crate::testing::tempdir();
        let hung = crate::testing::hanging(dir.path(), 3);
        let (first, background, req) = with_ffmpeg(dir.path(), hung.program.clone());
        let (ff, prober) = (first.ff.clone(), first.prober.clone());
        let sets = Trickplay::new(ff, prober.clone(), background, dir.path().join("sets"), 5, Arc::default());
        let sets = Arc::new(sets);
        let mut stuck: Vec<_> = (0..5)
            .map(|n| {
                let movie = dir.path().join("hung").join(format!("{n}.mkv"));
                std::fs::write(&movie, b"not really a movie").unwrap();
                probed(&prober, &movie);
                let req = TrickplayRequest { path: movie.to_string_lossy().into_owned(), ..Default::default() };
                let sets = sets.clone();
                tokio::spawn(async move { sets.generate(&req).await })
            })
            .collect();
        crate::testing::eventually(|| sets.running() == 3 && sets.locks.lock().len() == 5).await;
        hung.waiting().await;
        // FFmpeg fails at once on this one: it had its turn.
        let other = tokio::time::timeout(Duration::from_secs(8), sets.generate(&req)).await;
        assert!(matches!(other.expect("not held up"), Err(ApiError::Failed(_))));
        assert_eq!(sets.running(), 3, "no more of the drive that hangs");
        hung.cancel(&mut stuck).await;
        assert_eq!(sets.running(), 0);
    }

    #[tokio::test]
    async fn failed_generations_leave_no_lock_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, _, req) = without_ffmpeg(dir.path());
        // FFmpeg isn't there: the set isn't made, and its lock goes.
        assert!(trickplay.generate(&req).await.is_err());
        assert!(trickplay.locks.lock().is_empty());
    }

    #[tokio::test]
    async fn a_sets_folder_is_made_once_it_may_run() {
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, background, req) = without_ffmpeg(dir.path());
        let folders = || std::fs::read_dir(dir.path().join("trickplay")).unwrap().count();
        // A playback starts: the set has its turn, but waits, and has no
        // folder yet that would look abandoned were the wait long.
        let starting = background.start();
        let run = tokio::spawn({
            let trickplay = trickplay.clone();
            async move { trickplay.generate(&req).await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((trickplay.running(), folders()), (1, 0));
        // Then it runs: FFmpeg isn't there, so the set isn't made, and
        // neither its folder nor its lock stays.
        drop(starting);
        assert!(run.await.unwrap().is_err());
        assert_eq!((trickplay.running(), folders()), (0, 0));
        assert!(trickplay.locks.lock().is_empty());
    }

    #[test]
    fn a_read_error_is_told_from_a_file_that_ends_early_or_is_damaged() {
        let mkv = "[in#0/matroska,webm @ 0000019a8cdf4c80] Error during demuxing: Permission denied";
        assert_eq!(read_error(mkv), Some("Error during demuxing: Permission denied"));
        let ts = "[h264 @ 0x5581] error while decoding MB 6 0\r\n\
                  [in#0/mpegts @ 0x5580] Error during demuxing: Input/output error\r\n\
                  [h264 @ 0x5582] error while decoding MB 6 0";
        assert_eq!(read_error(ts), Some("Error during demuxing: Input/output error"));
        // An MP4 says of both that a sample isn't whole.
        let mp4 = "[in#0/mov,mp4,m4a,3gp,3g2,mj2 @ 0x5580] stream 0, offset 0x3000c0: partial file\n";
        let decoding = "[vist#0:0/h264 @ 0x5590] [dec:h264 @ 0x5591] Decoding error: Invalid data found when \
                        processing input";
        let unread =
            format!("{mp4}[in#0/mov,mp4,m4a,3gp,3g2,mj2 @ 0x5580] Error during demuxing: I/O error\n{decoding}");
        assert_eq!(read_error(&unread), Some("Error during demuxing: I/O error"));
        let early = "[in#0/matroska,webm @ 0x5580] File ended prematurely";
        for ended in [format!("{mp4}{decoding}").as_str(), early, ""] {
            assert_eq!(read_error(ended), None, "{ended}");
        }
        let damaged = "[in#0/ogg @ 0x5580] Error during demuxing: Invalid data found when processing input\r\n";
        assert_eq!(read_error(damaged), None);
        assert_eq!(read_error(&format!("{damaged}{mkv}")), Some("Error during demuxing: Permission denied"));
        // What the file says of itself, as FFmpeg lists it.
        assert_eq!(read_error("    title           : [in#0 @ 0x5580] Error during demuxing: I/O error"), None);
    }

    /// What FFmpeg logs when a file can't be read on.
    const CUT: &str = "[in#0/matroska,webm @ 0x5580] Error during demuxing: Input/output error";

    /// A stand-in for FFmpeg in `dir`, for one set at a time: it writes the
    /// sheets the test last [asked for](makes), says that its input couldn't
    /// be read on, and exits as if all were well, or fails if it wrote none,
    /// as FFmpeg does. Once there is a file `readable` in `dir`, it says
    /// nothing.
    fn cut_short(dir: &Path) -> PathBuf {
        let [sets, makes, readable] =
            ["trickplay", "makes", "readable"].map(|name| dir.join(name).display().to_string());
        crate::testing::program(
            dir,
            &format!(
                "for set in '{sets}'/*.part; do\n\
                 while read -r n; do echo sheet > \"$set/$n.jpg\"; done < '{makes}'\n\
                 done\n\
                 if [ ! -e '{readable}' ]; then echo '{CUT}' >&2; echo 'Nothing was written' >&2; [ -s '{makes}' ]; fi"
            ),
            &format!(
                "for /d %%s in (\"{sets}\\*.part\") do (\n\
                 for /f \"usebackq\" %%n in (\"{makes}\") do echo sheet> \"%%s\\%%n.jpg\"\n\
                 )\n\
                 if exist \"{readable}\" exit /b 0\n\
                 echo {CUT}>&2\n\
                 echo Nothing was written>&2\n\
                 for %%f in (\"{makes}\") do if %%~zf==0 exit /b 1\n\
                 exit /b 0"
            ),
        )
    }

    /// A stand-in for FFmpeg in `dir` whose VAAPI always fails. In software
    /// it does as [`cut_short`]'s, or fails for a reason of its own once
    /// there is a file `fails` in `dir`.
    #[cfg(target_os = "linux")]
    fn vaapi_failing(dir: &Path) -> PathBuf {
        let software = dir.join("software");
        std::fs::create_dir(&software).unwrap();
        let cut_short = cut_short(dir);
        std::fs::rename(&cut_short, software.join("ffmpeg")).unwrap();
        let (software, fails) = (software.join("ffmpeg"), dir.join("fails"));
        crate::testing::program(
            dir,
            &format!(
                "case \"$*\" in *vaapi*) echo 'Failed to initialise VAAPI' >&2; exit 1;; esac\n\
                 if [ ! -e '{fails}' ]; then exec '{software}'; fi\n\
                 '{software}' 2>/dev/null\n\
                 echo 'No space left on device' >&2\n\
                 exit 1",
                software = software.display(),
                fails = fails.display()
            ),
            "",
        )
    }

    /// The sheets the next run of [`cut_short`]'s FFmpeg writes.
    fn makes(dir: &Path, sheets: std::ops::Range<u32>) {
        let lines: String = sheets.map(|n| format!("{n}\n")).collect();
        std::fs::write(dir.join("makes"), lines).unwrap();
    }

    /// Whether the set `req` asks for was given up for a read error, to be
    /// asked for again, its file's probe forgotten (the file is probed again
    /// for the next time).
    async fn given_up(trickplay: &Trickplay, req: &TrickplayRequest) -> bool {
        let made = trickplay.generate(req).await;
        let movie = Path::new(&req.path);
        let clean = trickplay.running() == 0
            && trickplay.locks.lock().is_empty()
            && trickplay.prober.probe(movie).await.is_err();
        probed(&trickplay.prober, movie);
        matches!(&made, Err(ApiError::Internal(err)) if err.to_string().contains(READ_ERROR)) && clean
    }

    /// The one folder of `trickplay`'s sets, if there is one.
    fn folder(trickplay: &Trickplay) -> Option<PathBuf> {
        let mut folders: Vec<_> = std::fs::read_dir(&trickplay.dir).unwrap().map(|f| f.unwrap().path()).collect();
        assert!(folders.len() <= 1, "{folders:?}");
        folders.pop()
    }

    /// The sheets in that folder, sorted.
    fn left(trickplay: &Trickplay) -> Vec<String> {
        let files = folder(trickplay).into_iter().flat_map(|folder| std::fs::read_dir(folder).unwrap());
        let mut names: Vec<_> = files.map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.retain(|name| name.ends_with(".jpg"));
        names.sort();
        names
    }

    /// Time goes on by [`READ_ERRORS_APART`].
    async fn later() {
        tokio::time::pause();
        tokio::time::advance(READ_ERRORS_APART).await;
        tokio::time::resume();
    }

    #[tokio::test]
    async fn a_set_a_read_error_cuts_short_is_kept_only_the_third_time() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, req) = with_ffmpeg(dir.path(), cut_short(dir.path()));
        makes(dir.path(), 0..1);
        for _ in 0..2 {
            assert!(given_up(&trickplay, &req).await);
            // Its one sheet isn't whole: there is nothing to go on with.
            assert_eq!(sheets_kept(&folder(&trickplay).unwrap()), 0);
            later().await;
        }
        // The file can't be read, now as then: what was made of it is kept,
        // and counts no fewer thumbnails, so that no time after it is shown
        // the last one.
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count, info.cut_short), (1, 500, true));
        assert!(trickplay.sheet_path(&info.id, 0).is_some());
        assert!(trickplay.read_errors.lock().is_empty());
    }

    /// The whole sheets of a set cut short are gone on with, never made
    /// again, and the last of all, black past the read error, isn't kept.
    #[tokio::test]
    async fn a_set_cut_short_keeps_its_whole_sheets() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, req) = with_ffmpeg(dir.path(), cut_short(dir.path()));
        makes(dir.path(), 0..4);
        assert!(given_up(&trickplay, &req).await);
        // The last keyframe may have been repeated to the end of the third
        // and into the fourth.
        assert_eq!(left(&trickplay), ["0.jpg", "1.jpg", "2.jpg"]);
        let part = folder(&trickplay).unwrap();
        for whole in ["0.jpg", "1.jpg"] {
            std::fs::write(part.join(whole), b"whole").unwrap();
        }
        // The share drops before the next run makes any: both stay whole.
        later().await;
        makes(dir.path(), 2..2);
        assert!(given_up(&trickplay, &req).await);
        // The third gets further, and is kept, its last sheet left out.
        later().await;
        makes(dir.path(), 2..4);
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count), (3, 500));
        assert_eq!(left(&trickplay), ["0.jpg", "1.jpg", "2.jpg"]);
        assert!(!folder(&trickplay).unwrap().join(WHOLE).exists());
        for whole in 0..2 {
            assert_eq!(std::fs::read(trickplay.sheet_path(&info.id, whole).unwrap()).unwrap(), b"whole");
        }
    }

    /// Runs stopped before they add a sheet, one after another, take none of
    /// those there were.
    #[test]
    fn runs_that_add_nothing_lose_no_whole_sheet() {
        let part = tempfile::tempdir().unwrap();
        let sheet = |n: u32| std::fs::write(part.path().join(format!("{n}.jpg")), b"sheet").unwrap();
        assert_eq!(sheets_kept(&part.path().join("none")), 0);
        sheet(0);
        assert_eq!(sheets_kept(part.path()), 0, "one, maybe cut short");
        (1..3).for_each(sheet);
        for _ in 0..3 {
            assert_eq!(sheets_kept(part.path()), 2);
            assert_eq!(count_sheets(part.path()), 2);
        }
        // One added, maybe cut short, then another after it.
        sheet(2);
        assert_eq!(sheets_kept(part.path()), 2);
        (2..4).for_each(sheet);
        assert_eq!(sheets_kept(part.path()), 3);
    }

    /// A codec whose set software makes, cut short or not, where VAAPI failed
    /// is software's from then on, so that the next run goes on in software
    /// from the sheets there are. Not one software failed too.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_set_cut_short_after_vaapi_failed_is_gone_on_with_in_software() {
        let dir = crate::testing::tempdir();
        let ffmpeg = vaapi_failing(dir.path());
        let (trickplay, _, req) = with_tools(dir.path(), ffmpeg, dir.path().join("no-ffprobe"), vaapi_for(&["h264"]));
        makes(dir.path(), 0..4);
        std::fs::write(dir.path().join("fails"), b"").unwrap();
        assert!(matches!(trickplay.generate(&req).await, Err(ApiError::Failed(_))));
        assert!(trickplay.vaapi_failed.lock().is_empty());
        std::fs::remove_file(dir.path().join("fails")).unwrap();
        for _ in 0..2 {
            assert!(given_up(&trickplay, &req).await);
            assert!(trickplay.vaapi_failed.lock().contains("h264"));
            assert!(left(&trickplay).starts_with(&["0.jpg".into(), "1.jpg".into()]));
            makes(dir.path(), 2..2);
            later().await;
        }
        assert_eq!(trickplay.generate(&req).await.unwrap().sheets, 2);
    }

    /// A stand-in for FFmpeg in `dir`, on Linux, that writes in the file
    /// `runs` there what decodes each run and which sheet it starts at. VAAPI
    /// fails on every run, but where there is a file `goes_on_only` in `dir`,
    /// only on those that go on from a sheet, and takes the film away
    /// (`away.mkv`) once there is a file `drops`. A run that goes through
    /// writes its sheets up to the fifth. In software it stops after the
    /// third, until it is killed, while there is a file `waits`.
    #[cfg(target_os = "linux")]
    fn numbered_runs(dir: &Path) -> PathBuf {
        crate::testing::program(
            dir,
            &format!(
                "cd '{}' || exit 1\n\
                 by=software; from=0; resumed=; last=\n\
                 for arg in \"$@\"; do\n\
                 case \"$last\" in -hwaccel) by=$arg;; -start_number) from=$arg;; -ss) resumed=1;; esac\n\
                 last=$arg\n\
                 done\n\
                 echo \"$by $from\" >> runs\n\
                 if [ $by = vaapi ]; then\n\
                 if [ -e drops ]; then mv movie.mkv away.mkv; fi\n\
                 if [ ! -e goes_on_only ] || [ -n \"$resumed\" ]; then\n\
                 echo 'Failed to initialise VAAPI' >&2; exit 1\n\
                 fi\n\
                 fi\n\
                 for n in 0 1 2 3 4; do\n\
                 if [ $by = software ] && [ $n = 3 ] && [ -e waits ]; then exec sleep 600; fi\n\
                 if [ $n -ge $from ]; then echo \"$by $from\" > \"$(echo trickplay/*.part)/$n.jpg\"; fi\n\
                 done",
                dir.display()
            ),
            "",
        )
    }

    /// The folder of `movie`'s set, made in part: three sheets.
    fn made_in_part(trickplay: &Trickplay, movie: &Path) -> PathBuf {
        let part = trickplay.dir.join(format!("{}-2000-320-v{VERSION}.part", file_key(movie).unwrap()));
        std::fs::create_dir(&part).unwrap();
        for sheet in 0..3 {
            std::fs::write(part.join(format!("{sheet}.jpg")), b"sheet").unwrap();
        }
        part
    }

    /// The runs of [`numbered_runs`]'s FFmpeg so far, no longer listed after.
    #[cfg(target_os = "linux")]
    fn runs(dir: &Path) -> Vec<String> {
        let runs = std::fs::read_to_string(dir.join("runs")).unwrap();
        std::fs::remove_file(dir.join("runs")).unwrap();
        runs.lines().map(str::to_owned).collect()
    }

    /// What made each sheet of the set `info`, and from which sheet on, by
    /// [`numbered_runs`]'s FFmpeg.
    #[cfg(target_os = "linux")]
    fn made_by(trickplay: &Trickplay, info: &TrickplayInfo) -> Vec<String> {
        let sheet = |n| std::fs::read_to_string(trickplay.sheet_path(&info.id, n).unwrap()).unwrap();
        (0..info.sheets).map(|n| sheet(n).trim().to_owned()).collect()
    }

    /// The request ends while software makes a set, VAAPI having failed on it
    /// or on another of its codec. The next goes on in software, from the
    /// sheets it made, and so does the one after, each in a transcoder
    /// started again, which doesn't know what VAAPI failed on.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_set_software_makes_is_gone_on_with_in_software() {
        for failed_before in [false, true] {
            let dir = crate::testing::tempdir();
            let ffmpeg = numbered_runs(dir.path());
            let (trickplay, _, req) =
                with_tools(dir.path(), ffmpeg, dir.path().join("no-ffprobe"), vaapi_for(&["h264"]));
            let started_again = || {
                let (ff, prober) = (trickplay.ff.clone(), trickplay.prober.clone());
                Trickplay::new(ff, prober, Background::new(), trickplay.dir.clone(), 1, Arc::default())
            };
            std::fs::write(dir.path().join("waits"), b"").unwrap();
            let first = if failed_before { &["software 0"][..] } else { &["vaapi 0", "software 0"] };
            for (goes_on, expected) in [(0, first), (2, &["software 2"])] {
                let trickplay = started_again();
                if failed_before && goes_on == 0 {
                    trickplay.vaapi_failed.lock().insert("h264".into());
                }
                let making = trickplay.generate(&req);
                tokio::pin!(making);
                // Its third sheet made (again), by the run that goes on.
                let made = || {
                    let third = folder(&trickplay).map(|part| std::fs::read_to_string(part.join("2.jpg")));
                    matches!(third, Some(Ok(by)) if by == format!("software {goes_on}\n"))
                };
                let deadline = Instant::now() + Duration::from_secs(60);
                while !made() {
                    assert!(Instant::now() < deadline, "no third sheet");
                    tokio::select! {
                        ended = &mut making => panic!("{ended:?}"),
                        () = tokio::time::sleep(Duration::from_millis(5)) => {}
                    }
                }
                assert_eq!(runs(dir.path()), expected);
            }
            std::fs::remove_file(dir.path().join("waits")).unwrap();
            let trickplay = started_again();
            let info = trickplay.generate(&req).await.unwrap();
            assert_eq!(runs(dir.path()), ["software 2"]);
            assert_eq!(
                made_by(&trickplay, &info),
                ["software 0", "software 0", "software 2", "software 2", "software 2"]
            );
            assert!(!folder(&trickplay).unwrap().join(IN_SOFTWARE).exists());
            // The codec's other sets are still tried on VAAPI.
            assert!(trickplay.vaapi_failed.lock().is_empty());
        }
    }

    /// VAAPI fails to go on with a set it made in part. The set is made from
    /// the start, on VAAPI where only going on failed (no keyframe follows),
    /// and in software where it fails again. Its sheets stay where it is the
    /// file that can't be read, and VAAPI isn't blamed.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn vaapi_that_fails_to_go_on_with_a_set_makes_it_again() {
        let dir = crate::testing::tempdir();
        let ffmpeg = numbered_runs(dir.path());
        let (trickplay, _, req) = with_tools(dir.path(), ffmpeg, dir.path().join("no-ffprobe"), vaapi_for(&["h264"]));
        let [drops, goes_on_only, movie, away] =
            ["drops", "goes_on_only", "movie.mkv", "away.mkv"].map(|name| dir.path().join(name));

        let part = made_in_part(&trickplay, &movie);
        std::fs::write(&drops, b"").unwrap();
        assert!(matches!(trickplay.generate(&req).await, Err(ApiError::Internal(_))));
        assert_eq!(runs(dir.path()), ["vaapi 2"]);
        assert_eq!(left(&trickplay), ["0.jpg", "1.jpg"]);
        assert!(trickplay.vaapi_failed.lock().is_empty());
        std::fs::remove_file(&drops).unwrap();
        std::fs::rename(&away, &movie).unwrap();
        std::fs::remove_dir_all(&part).unwrap();
        probed(&trickplay.prober, &movie);
        later().await;

        made_in_part(&trickplay, &movie);
        std::fs::write(&goes_on_only, b"").unwrap();
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!(runs(dir.path()), ["vaapi 2", "vaapi 0"]);
        assert_eq!(made_by(&trickplay, &info), ["vaapi 0"; 5]);
        assert!(trickplay.vaapi_failed.lock().is_empty());
        std::fs::remove_file(&goes_on_only).unwrap();
        std::fs::remove_dir_all(trickplay.dir.join(&info.id)).unwrap();

        made_in_part(&trickplay, &movie);
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!(runs(dir.path()), ["vaapi 2", "vaapi 0", "software 0"]);
        assert_eq!(made_by(&trickplay, &info), ["software 0"; 5]);
        assert!(trickplay.vaapi_failed.lock().contains("h264"));
    }

    /// A share that reconnects as FFmpeg opens the file: it can be read again
    /// once FFmpeg has failed, and is, from the sheets there are.
    #[tokio::test]
    async fn a_file_that_fails_to_open_and_reads_again_keeps_its_sheets() {
        let dir = crate::testing::tempdir();
        let [sets, opened] = ["trickplay", "opened"].map(|name| dir.path().join(name).display().to_string());
        let said = "Error opening input files: Host is down";
        let ffmpeg = crate::testing::program(
            dir.path(),
            &format!(
                "if [ ! -e '{opened}' ]; then : > '{opened}'; echo '{said}' >&2; exit 1; fi\n\
                 for n in 2 3 4; do echo again > \"$(echo '{sets}'/*.part)/$n.jpg\"; done"
            ),
            &format!(
                "if exist \"{opened}\" goto opened\n\
                 echo.>\"{opened}\"\n\
                 echo {said}>&2\n\
                 exit /b 1\n\
                 :opened\n\
                 for /d %%d in (\"{sets}\\*.part\") do for %%n in (2 3 4) do echo again>\"%%d\\%%n.jpg\""
            ),
        );
        let (trickplay, _, req) = with_ffmpeg(dir.path(), ffmpeg);
        made_in_part(&trickplay, Path::new(&req.path));
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.cut_short), (5, false));
        let first = std::fs::read(trickplay.sheet_path(&info.id, 0).unwrap()).unwrap();
        assert_eq!(first, b"sheet", "made before");
    }

    /// Where the third run adds nothing, the whole sheets there were are
    /// the set.
    #[tokio::test]
    async fn a_third_run_that_adds_nothing_keeps_what_there_is() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, req) = with_ffmpeg(dir.path(), cut_short(dir.path()));
        makes(dir.path(), 0..4);
        for _ in 0..2 {
            assert!(given_up(&trickplay, &req).await);
            makes(dir.path(), 2..2);
            later().await;
        }
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count), (2, 500));
        assert_eq!(left(&trickplay), ["0.jpg", "1.jpg"]);
    }

    /// A file nothing can be made of for read errors is never taken for a
    /// damaged one, however often it is tried.
    #[tokio::test]
    async fn a_file_unread_from_its_start_is_not_damaged() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, req) = with_ffmpeg(dir.path(), cut_short(dir.path()));
        makes(dir.path(), 0..0);
        for _ in 0..4 {
            assert!(given_up(&trickplay, &req).await);
            later().await;
        }
        // Nor do those tries count: the first to make a sheet is a first one.
        makes(dir.path(), 0..1);
        assert!(given_up(&trickplay, &req).await);
        later().await;
        std::fs::write(dir.path().join("readable"), b"").unwrap();
        makes(dir.path(), 0..5);
        assert_eq!(trickplay.generate(&req).await.unwrap().sheets, 5);
    }

    #[tokio::test]
    async fn a_set_is_made_whole_once_its_file_can_be_read() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, req) = with_ffmpeg(dir.path(), cut_short(dir.path()));
        makes(dir.path(), 0..4);
        assert!(given_up(&trickplay, &req).await);
        std::fs::write(dir.path().join("readable"), b"").unwrap();
        makes(dir.path(), 2..5);
        // Not read again at once, however often it is asked for.
        // The answer is the first one's meanwhile: it is the file that can't be
        // read, not the transcoder that fails.
        for _ in 0..3 {
            assert_eq!(trickplay.generate(&req).await.unwrap_err().code(), "unread");
            assert_eq!(left(&trickplay), ["0.jpg", "1.jpg", "2.jpg"]);
        }
        later().await;
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count, info.cut_short), (5, 500, false));
        assert!(trickplay.read_errors.lock().is_empty(), "the next read error is a first one");
    }

    /// FFmpeg and ffprobe fail alike on a damaged file and on one whose share
    /// drops: only the first is the file's failure, and takes the sheets of a
    /// set made in part with it.
    #[tokio::test]
    async fn a_failure_is_the_files_own_only_if_it_can_be_read() {
        let dir = crate::testing::tempdir();
        let tool = crate::testing::failing(dir.path());
        let (trickplay, _, req) = with_tools(dir.path(), tool.clone(), tool, Capabilities::default());
        let [drops, movie, away] = ["drops", "movie.mkv", "away.mkv"].map(|name| dir.path().join(name));
        let key = file_key(&movie).unwrap();
        for failing in ["ffmpeg", "ffprobe"] {
            if failing == "ffprobe" {
                trickplay.prober.forget(&key);
            }
            let damaged = trickplay.generate(&req).await;
            assert!(matches!(damaged, Err(ApiError::Failed(_))), "{failing}: {damaged:?}");
            assert!(left(&trickplay).is_empty(), "{failing}");
            let part = made_in_part(&trickplay, &movie);
            // Asked for again, it is read again at once: nothing kept it from
            // being read.
            std::fs::write(&drops, b"").unwrap();
            let dropped = trickplay.generate(&req).await;
            let unread =
                matches!(&dropped, Err(ApiError::Internal(err)) if err.to_string().contains("couldn't be read"));
            assert!(unread, "{failing}: {dropped:?}");
            // Its whole sheets stay.
            assert_eq!(sheets_kept(&part), 2, "{failing}");
            std::fs::remove_dir_all(&part).unwrap();
            // The share is back. The film isn't read again at once, and is
            // probed again when it is.
            std::fs::remove_file(&drops).unwrap();
            std::fs::rename(&away, &movie).unwrap();
            assert_eq!(file_key(&movie).unwrap(), key);
            assert_eq!(trickplay.generate(&req).await.unwrap_err().code(), "unread", "{failing}");
            assert!(trickplay.prober.probe(&movie).await.is_err(), "{failing}");
            // No set was cut short: none is kept for it sooner.
            assert_eq!(trickplay.read_errors.lock()[&key].count, 0);
            probed(&trickplay.prober, &movie);
            later().await;
        }
    }

    #[test]
    fn a_file_is_read_from_its_start_to_its_end() {
        /// A file whose first `readable` bytes can be read.
        struct Dropped {
            at: u64,
            readable: u64,
            /// Where a bad sector is, too.
            bad: u64,
        }
        impl Read for Dropped {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                let bad = (self.at..self.at + bytes.len() as u64).contains(&self.bad);
                self.at += bytes.len() as u64;
                if bad || self.at > self.readable {
                    Err(io::ErrorKind::ConnectionReset.into())
                } else {
                    Ok(bytes.len())
                }
            }
        }
        impl Seek for Dropped {
            fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
                let SeekFrom::Start(at) = to else { unreachable!("read from its start") };
                self.at = at;
                Ok(at)
            }
        }
        let size = 70_000_000_000;
        let read = |readable| read_throughout(&mut Dropped { at: 0, readable, bad: u64::MAX }, size);
        assert!(read(size).is_ok());
        for readable in [0, READ_AT_EACH, size / 100, size / 2, size - 1] {
            assert!(read(readable).is_err(), "{readable}");
        }
        // In the middle, past what is read of the start: a bad sector there
        // isn't a share that dropped.
        let midway = |readable, bad| read_midway(&mut Dropped { at: 0, readable, bad }, size);
        assert!(midway(size, u64::MAX).is_ok());
        assert!(midway(size / 5, u64::MAX).is_err());
        assert!(midway(size, (size - READ_AT_EACH) * 8 / 15).is_ok());
        // Files shorter than what is read of each place, too.
        for bytes in [&b""[..], b"short"] {
            assert!(read_throughout(&mut io::Cursor::new(bytes), bytes.len() as u64).is_ok());
            assert!(read_anywhere(&mut io::Cursor::new(bytes), bytes.len() as u64).is_ok());
        }
        /// A file whose first reads fail, so many.
        struct Damaged(u32);
        impl Read for Damaged {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                let failing = self.0 > 0;
                self.0 = self.0.saturating_sub(1);
                if failing { Err(io::ErrorKind::ConnectionReset.into()) } else { Ok(0) }
            }
        }
        impl Seek for Damaged {
            fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
                Ok(0)
            }
        }
        // At places taken at random, two may be damaged.
        assert!(read_anywhere(&mut Damaged(2), size).is_ok());
        assert!(read_anywhere(&mut Damaged(3), size).is_err());
    }

    /// The whole of the file at `path`, for thumbnails 2 s apart.
    fn whole(path: &Path) -> Input<'_> {
        Input::File { path, stream: 0, interval: 2_000, from_ms: 0, start: None }
    }

    /// `seconds` of film FFmpeg writes at `dir/name` with `encoder`, 10
    /// pictures a second, as `more` says. None without the encoder.
    fn film(dir: &Path, name: &str, seconds: u32, encoder: &str, more: &[&str]) -> Option<PathBuf> {
        if !crate::testing::has_encoder(encoder) {
            return None;
        }
        let movie = dir.join(name);
        let source = format!("testsrc2=duration={seconds}:size=320x180:rate=10");
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", &source, "-c:v", encoder])
            .args(more)
            .arg(&movie)
            .status()
            .unwrap();
        assert!(made.success());
        Some(movie)
    }

    /// `movie`, `seconds` long, as ffprobe reads it, its video in `codec`.
    fn known(movie: &Path, seconds: i64, codec: &str) -> MediaInfo {
        let format = if movie.extension().is_some_and(|ext| ext == "mkv") { "matroska,webm" } else { "avi" };
        MediaInfo {
            format_name: Some(format.into()),
            duration_ms: Some(seconds * 1_000),
            streams: vec![crate::matroska::tests::stream(0, StreamKind::Video, codec)],
            ..Default::default()
        }
    }

    /// The thumbnails of the film at `movie`, one every 2 s, from number
    /// `first` on, made through its Cues (`cued`), or why they weren't, or of
    /// the whole file.
    async fn thumbnails_of(
        trickplay: &Trickplay,
        movie: &Path,
        media: &MediaInfo,
        first: u32,
        cued: bool,
    ) -> Result<Vec<Vec<u8>>, String> {
        let part = tempfile::tempdir().unwrap();
        let count = (media.duration_ms.unwrap() as u32).div_ceil(2_000);
        let from_ms = i64::from(first) * 2_000;
        let file = Input::File { path: movie, stream: 0, interval: 2_000, from_ms, start: matroska_start(media) };
        let input = if cued { Input::Keyframes } else { file };
        let filter = thumbnails(2_000, count - first, "scale=96:54", &input);
        let filter = filter.strip_suffix(",tile=10x10").unwrap();
        let cmd = trickplay.command(input, filter, false, Decoder::Software, Some("1"), part.path(), 0);
        let (status, log) = if cued {
            let (film, media) = (movie.to_owned(), media.clone());
            let frames = move |budget: &Budget| PreviewFrames::new(&film, &media, 2_000, first, count, budget);
            trickplay.run_on_keyframes(cmd, TIMEOUT, frames, |_| {}).await.unwrap()?
        } else {
            trickplay.background.run_reading(cmd, TIMEOUT, |_| {}).await.unwrap()
        };
        assert!(status.success() && log.is_empty(), "{log}");
        Ok(pictures(part.path()))
    }

    /// What they should be where the film's keyframes are `apart` ms apart:
    /// each the last keyframe before its middle, every picture decoded.
    fn right(movie: &Path, media: &MediaInfo, apart: i64) -> Vec<Vec<u8>> {
        let part = tempfile::tempdir().unwrap();
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(movie)
            .args(["-vf", "select=key,scale=96:54", "-fps_mode", "passthrough", "-c:v", "mjpeg", "-q:v", QUALITY])
            .args(["-start_number", "0"])
            .arg(part.path().join("%d.jpg"))
            .status()
            .unwrap();
        assert!(made.success());
        let keyframes = pictures(part.path());
        let duration = media.duration_ms.unwrap();
        assert_eq!(keyframes.len() as i64, (duration + apart - 1) / apart);
        (0..duration / 2_000).map(|slot| keyframes[((slot * 2_000 + 999) / apart) as usize].clone()).collect()
    }

    /// The pictures `0.jpg`, `1.jpg`... of `dir`.
    fn pictures(dir: &Path) -> Vec<Vec<u8>> {
        (0..count_sheets(dir)).map(|n| std::fs::read(dir.join(format!("{n}.jpg"))).unwrap()).collect()
    }

    /// Which of the thumbnails `made` aren't the `right` ones.
    fn wrong(made: &[Vec<u8>], right: &[Vec<u8>]) -> Vec<usize> {
        assert_eq!(made.len(), right.len());
        (0..made.len()).filter(|&n| made[n] != right[n]).collect()
    }

    /// Each thumbnail is the last keyframe before its middle, the last ones
    /// too, which come after the film's last keyframe: 57.5 s in, 57.6, and
    /// 50 for the last five. Made through the Cues, over the whole file, or
    /// gone on with, they are the same.
    #[tokio::test]
    async fn the_last_keyframe_is_shown_to_the_end() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, _) = with_ffmpeg(dir.path(), "ffmpeg".into());
        let made = |name: &str, encoder: &str, keyframes: u32, more: &[&str]| {
            let keyframes = keyframes.to_string();
            film(dir.path(), name, 60, encoder, &[&["-g", &keyframes, "-keyint_min", &keyframes], more].concat())
        };
        let h264 = ["-preset", "ultrafast", "-sc_threshold", "0", "-bf", "2"];
        let late = ["-preset", "ultrafast", "-sc_threshold", "0", "-bf", "0", "-output_ts_offset", "30"];
        let timed = ["-bf", "2", "-q:v", "2", "-g", "600", "-force_key_frames", "expr:gte(t,n_forced*2.4)"];
        let av1 = ["-preset", "12", "-crf", "50", "-svtav1-params", "log=0"];
        let films = [
            ("slots.mkv", "mpeg4", "mpeg4", 20, 0, &["-q:v", "2"][..]),
            ("between.mkv", "mpeg4", "mpeg4", 25, 0, &["-q:v", "2"]),
            ("sparse.mkv", "mpeg4", "mpeg4", 100, 0, &["-q:v", "2"]),
            ("closed.mkv", "libx264", "h264", 24, 0, &h264),
            // FFmpeg can't tell when this one starts.
            ("late.mkv", "libx264", "h264", 24, 30_000, &late),
            // Its pictures only say when they are decoded.
            ("decoding.avi", "mpeg4", "mpeg4", 24, 0, &timed),
            ("av1.mkv", "libsvtav1", "av1", 24, 0, &av1),
        ];
        for (name, encoder, codec, keyframes, start, more) in films {
            let Some(movie) = made(name, encoder, keyframes, more) else { continue };
            let media = MediaInfo { start_ms: Some(start), ..known(&movie, 60, codec) };
            let right = right(&movie, &media, i64::from(keyframes) * 100);
            for first in [0, 13] {
                let right = &right[first as usize..];
                let whole = thumbnails_of(&trickplay, &movie, &media, first, false).await.unwrap();
                assert_eq!(wrong(&whole, right), [0; 0], "{name} from {first}, over the file");
                let cued = thumbnails_of(&trickplay, &movie, &media, first, true).await;
                match name {
                    // Reading only those would have thumbnails repeat.
                    "sparse.mkv" => {
                        assert_eq!(cued.unwrap_err(), "the cues list 6 keyframes for 30 previews");
                    }
                    "decoding.avi" => assert!(cued.is_err()),
                    _ => assert_eq!(wrong(&cued.unwrap(), right), [0; 0], "{name} from {first}, through the cues"),
                }
            }
        }
    }

    /// Every keyframe of an open-GOP HEVC film makes its thumbnails, though
    /// its orders (POC) come round again between them: 63 pictures apart, with
    /// 6-bit ones, a decoder given keyframes alone loses or swaps some.
    #[tokio::test]
    async fn open_gop_keyframes_each_make_their_thumbnails() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, _) = with_ffmpeg(dir.path(), "ffmpeg".into());
        let params = "log-level=error:keyint=21:min-keyint=21:scenecut=0:open-gop=1:bframes=3:log2-max-poc-lsb=4";
        let Some(movie) = film(dir.path(), "open.mkv", 60, "libx265", &["-x265-params", params]) else { return };
        let media = known(&movie, 60, "hevc");
        let right = right(&movie, &media, 2_100);
        let cued = thumbnails_of(&trickplay, &movie, &media, 0, true).await.unwrap();
        assert_eq!(wrong(&cued, &right), [0; 0]);

        // H.264's can't be sent so.
        let params = "keyint=21:min-keyint=21:scenecut=0:open-gop=1:bframes=3";
        let Some(movie) = film(dir.path(), "open264.mkv", 60, "libx264", &["-x264-params", params]) else { return };
        let why = thumbnails_of(&trickplay, &movie, &known(&movie, 60, "h264"), 0, true).await.unwrap_err();
        assert_eq!(why, "FFmpeg may lose keyframes of its open GOPs");
    }

    /// A set is made through a film's Cues, gone on with where it was cut
    /// short, and over the whole file where the Cues can't be used, the same
    /// each time.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_set_is_made_through_the_cues_where_they_serve() {
        let dir = crate::testing::tempdir();
        // An FFmpeg that says which of the two it read.
        let log = dir.path().join("inputs");
        let script = format!(
            "case \"$*\" in *pipe:0*) echo cues;; *) echo file;; esac >> '{}'\nexec ffmpeg \"$@\"",
            log.display()
        );
        let tool = crate::testing::program(dir.path(), &script, "");
        let (trickplay, _, req) = with_ffmpeg(dir.path(), tool);
        let more = ["-preset", "ultrafast", "-sc_threshold", "0", "-g", "20"];
        let Some(movie) = film(dir.path(), "movie.mkv", 1_000, "libx264", &more) else { return };
        let inputs = || std::fs::read_to_string(&log).unwrap().lines().map(str::to_owned).collect::<Vec<_>>();
        trickplay.prober.remember(&movie, known(&movie, 1_000, "h264"));
        let sheets = |info: &TrickplayInfo| pictures(&trickplay.dir.join(&info.id));

        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count, info.cut_short), (5, 500, false));
        assert_eq!(inputs(), ["cues"]);
        let whole = sheets(&info);
        assert_eq!(whole.len(), 5);

        // Two whole sheets and one cut short: the third is made again.
        let (set, part) = (trickplay.dir.join(&info.id), trickplay.dir.join(format!("{}.part", info.id)));
        std::fs::rename(&set, &part).unwrap();
        std::fs::remove_file(part.join("index.json")).unwrap();
        (3..5).for_each(|n| std::fs::remove_file(part.join(format!("{n}.jpg"))).unwrap());
        std::fs::write(part.join("2.jpg"), b"cut sh").unwrap();
        std::fs::write(part.join("0.jpg"), b"kept").unwrap();
        assert_eq!(trickplay.generate(&req).await.unwrap(), info);
        let gone_on = sheets(&info);
        assert_eq!(gone_on[0], b"kept", "not made again");
        assert!(gone_on[1..] == whole[1..]);
        assert_eq!(inputs(), ["cues", "cues"]);

        // Its last keyframes damaged so that they aren't flagged as such: what
        // was made through the Cues is let go, but not what was there before.
        let mut bytes = std::fs::read(&movie).unwrap();
        std::fs::rename(&set, &part).unwrap();
        std::fs::remove_file(part.join("index.json")).unwrap();
        std::fs::remove_file(part.join("4.jpg")).unwrap();
        // SimpleBlocks of track 1: their id and size, then their track, time
        // and flags.
        for at in bytes.len() * 9 / 10..bytes.len() - 12 {
            let flags = at + bytes[at + 1].leading_zeros() as usize + 5;
            if bytes[at] == 0xA3 && flags < at + 9 && bytes[flags - 3] == 0x81 && bytes[flags] == 0x80 {
                bytes[flags] = 0;
            }
        }
        std::fs::write(&movie, &bytes).unwrap();
        trickplay.prober.remember(&movie, known(&movie, 1_000, "h264"));
        let again = trickplay.generate(&req).await.unwrap();
        assert_eq!((again.sheets, again.count, again.cut_short), (5, 500, false));
        assert_eq!(inputs()[2..], ["cues", "file"]);
    }

    /// A share that drops while a film is read through its Cues leaves the whole
    /// sheets made until then for the next run, which goes on from them.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_share_that_drops_leaves_what_the_cues_gave() {
        let dir = crate::testing::tempdir();
        let (trickplay, _, req) = with_ffmpeg(dir.path(), "ffmpeg".into());
        let more = ["-preset", "ultrafast", "-sc_threshold", "0", "-g", "20"];
        let Some(movie) = film(dir.path(), "movie.mkv", 1_000, "libx264", &more) else { return };
        let read = || trickplay.prober.remember(&movie, known(&movie, 1_000, "h264"));
        read();
        let bad = std::fs::metadata(&movie).unwrap().len() * 7 / 10;
        let spot = crate::source::Spot::at(&movie, bad..bad + 20_000, None);
        let err = trickplay.generate(&req).await.unwrap_err();
        assert!(matches!(&err, ApiError::Internal(err) if err.is::<Unread>()), "{err:?}");
        assert!(spot.hits() > 0);
        let kept = left(&trickplay);
        assert_eq!(kept[..3], ["0.jpg", "1.jpg", "2.jpg"]);
        let part = folder(&trickplay).unwrap();
        std::fs::write(part.join("0.jpg"), b"kept").unwrap();
        // It is back.
        drop(spot);
        later().await;
        read();
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.cut_short), (5, false));
        assert_eq!(std::fs::read(trickplay.sheet_path(&info.id, 0).unwrap()).unwrap(), b"kept");
    }

    /// A bad spot under a film's first keyframes, for good: the whole file is
    /// read from the second time on, as the first may have been a share that
    /// dropped, and the third sheet of what comes before the spot is kept.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_bad_spot_near_the_start_leaves_a_sheet() {
        let dir = crate::testing::tempdir();
        // FFmpeg reads the file itself: it is cut off for it, as it says.
        let script = format!("case \"$*\" in *pipe:0*) exec ffmpeg \"$@\";; esac\nffmpeg \"$@\"; echo '{CUT}' >&2");
        let tool = crate::testing::program(dir.path(), &script, "");
        let (trickplay, _, req) = with_ffmpeg(dir.path(), tool);
        let more = ["-preset", "ultrafast", "-sc_threshold", "0", "-g", "20"];
        let Some(movie) = film(dir.path(), "movie.mkv", 100, "libx264", &more) else { return };
        let bad = std::fs::metadata(&movie).unwrap().len() / 10;
        let _spot = crate::source::Spot::at(&movie, bad..bad + 20_000, None);
        for run in 0..3 {
            trickplay.prober.remember(&movie, known(&movie, 100, "h264"));
            let err = trickplay.generate(&req).await.unwrap_err();
            assert!(matches!(&err, ApiError::Internal(err) if err.is::<Unread>()), "{err:?}");
            assert_eq!(left(&trickplay).len(), usize::from(run > 0), "run {run}");
            later().await;
        }
        trickplay.prober.remember(&movie, known(&movie, 100, "h264"));
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.cut_short), (1, true));
    }

    /// A film on a share that hangs holds its set's turn until the time limit,
    /// not for as long as the share does.
    #[tokio::test]
    async fn a_share_that_hangs_holds_a_set_no_longer_than_its_time() {
        let dir = crate::testing::tempdir();
        let (share, hung) = crate::probe::HungShare::reads(dir.path());
        let (trickplay, _, _) = without_ffmpeg(dir.path());
        let movie = hung.join("movie.mkv");
        std::fs::write(&movie, b"a film").unwrap();
        let (film, media) = (movie.clone(), known(&movie, 60, "h264"));
        let frames = move |budget: &Budget| PreviewFrames::new(&film, &media, 2_000, 0, 30, budget);
        let run = trickplay.run_on_keyframes(Command::new("none"), Duration::from_millis(50), frames, |_| {});
        assert!(matches!(run.await, Err(ApiError::Timeout(_))));
        assert_eq!(share.held(), 1);
    }

    /// The readers of a run let go of while a transcode goes on don't wait for
    /// its end.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_run_let_go_of_leaves_no_reader_waiting() {
        let dir = crate::testing::tempdir();
        let (trickplay, background, _) = without_ffmpeg(dir.path());
        let more = ["-preset", "ultrafast", "-g", "20"];
        let Some(movie) = film(dir.path(), "movie.mkv", 60, "libx264", &more) else { return };
        let (film, media) = (movie.clone(), known(&movie, 60, "h264"));
        let frames = move |budget: &Budget| PreviewFrames::new(&film, &media, 2_000, 0, 30, budget);
        let _transcoding = background.transcode();
        let users = || Arc::strong_count(&background);
        let before = users();
        let run = tokio::spawn({
            let trickplay = trickplay.clone();
            let cmd = Command::new("never-run");
            async move { trickplay.run_on_keyframes(cmd, TIMEOUT, frames, |_| {}).await.map(|_| ()) }
        });
        crate::testing::eventually(|| users() > before).await;
        // Time for it to come to its first block.
        tokio::time::sleep(Duration::from_millis(200)).await;
        run.abort();
        assert!(run.await.unwrap_err().is_cancelled());
        let gone = crate::testing::eventually(|| users() == before);
        tokio::time::timeout(Duration::from_secs(10), gone).await.expect("its reader is gone");
    }

    /// A stand-in for ffprobe in `dir` that finds a video of `seconds` in every
    /// file.
    fn finds(dir: &Path, seconds: u32) -> PathBuf {
        let json = format!(
            r#"{{"streams":[{{"index":0,"codec_name":"h264","codec_type":"video"}}],"format":{{"format_name":"avi","duration":"{seconds}.0"}}}}"#
        );
        let dir = dir.join("ffprobe");
        std::fs::create_dir_all(&dir).unwrap();
        crate::testing::program(&dir, &format!("echo '{json}'"), &format!("echo {json}"))
    }

    /// Takes the film of `req` for one of `seconds`, as a probe does that met a
    /// read error in an MPEG-TS file, whose length is read off its end.
    fn taken_for(trickplay: &Trickplay, req: &TrickplayRequest, seconds: i64) {
        let media = MediaInfo { format_name: None, ..known(Path::new(&req.path), seconds, "h264") };
        trickplay.prober.remember(Path::new(&req.path), media);
    }

    /// Where the sheets there are reach further than the film is taken to, a
    /// probe met a read error: the file is probed again, and the set gone on
    /// with, rather than a shorter one kept as whole.
    #[tokio::test]
    async fn a_film_shorter_than_its_sheets_is_probed_again() {
        let dir = crate::testing::tempdir();
        // 720 thumbnails 10 s apart.
        let ffprobe = finds(dir.path(), 7_200);
        // The six whole sheets reach 6,000 s. The shorter film's thumbnails are 10 s
        // apart too, or 2 s: another set's.
        for (at, shorter) in [5_500, 4_000, 700].into_iter().enumerate() {
            let dir = dir.path().join(at.to_string());
            std::fs::create_dir(&dir).unwrap();
            let (trickplay, _, req) = with_tools(&dir, cut_short(&dir), ffprobe.clone(), Capabilities::default());
            taken_for(&trickplay, &req, 7_200);
            makes(&dir, 0..8);
            assert!(trickplay.generate(&req).await.is_err());
            assert_eq!(left(&trickplay).len(), 7, "{shorter}");
            // A run that adds nothing to those.
            later().await;
            makes(&dir, 0..0);
            assert!(trickplay.generate(&req).await.is_err());
            assert_eq!(left(&trickplay).len(), 6, "{shorter}");
            std::fs::write(folder(&trickplay).unwrap().join("0.jpg"), b"whole").unwrap();

            taken_for(&trickplay, &req, shorter);
            later().await;
            std::fs::write(dir.join("readable"), b"").unwrap();
            makes(&dir, 6..8);
            let info = trickplay.generate(&req).await.unwrap();
            assert_eq!((info.sheets, info.count, info.interval_ms), (8, 720, 10_000), "{shorter}");
            let first = std::fs::read(trickplay.sheet_path(&info.id, 0).unwrap()).unwrap();
            assert_eq!(first, b"whole", "gone on with, {shorter}");
        }
    }

    /// A set whose file is still taken for a shorter one than when it was begun,
    /// once probed again, is made from the start.
    #[tokio::test]
    async fn a_set_that_has_more_than_its_film_starts_again() {
        let dir = crate::testing::tempdir();
        let ffprobe = finds(dir.path(), 700);
        let (trickplay, _, req) = with_tools(dir.path(), cut_short(dir.path()), ffprobe, Capabilities::default());
        makes(dir.path(), 0..6);
        assert!(trickplay.generate(&req).await.is_err());
        assert_eq!(left(&trickplay).len(), 5);
        let part = folder(&trickplay).unwrap();
        // 350 of its 500 thumbnails.
        later().await;
        std::fs::write(dir.path().join("readable"), b"").unwrap();
        makes(dir.path(), 0..4);
        std::fs::write(part.join("0.jpg"), b"old").unwrap();
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count), (4, 350));
        assert_ne!(std::fs::read(trickplay.sheet_path(&info.id, 0).unwrap()).unwrap(), b"old");
    }

    /// FFmpeg's own words, for a file whose reading fails part way (served
    /// over a connection that is cut, the same on every system) and for one
    /// that ends there: it exits as if all were well either way, unless the
    /// reading fails before the first picture.
    #[tokio::test]
    async fn ffmpeg_says_when_it_could_not_read_a_file_on() {
        use crate::testing::serve_once;
        if !crate::testing::has_ffmpeg() {
            return;
        }
        let dir = crate::testing::tempdir();
        let movie =
            film(dir.path(), "whole.mkv", 60, "mpeg4", &["-g", "10", "-q:v", "2"]).expect("every FFmpeg has it");
        let movie = std::fs::read(movie).unwrap();
        let (start, len) = (movie[..movie.len() * 4 / 10].to_vec(), movie.len());
        let header = movie[..2_000].to_vec();
        let ended = dir.path().join("ended.mkv");
        std::fs::write(&ended, &start).unwrap();
        let (unread, served) = (serve_once(start, len).await, serve_once(movie, len).await);
        let nothing = serve_once(header, len).await;

        let (trickplay, background, _) = with_ffmpeg(dir.path(), "ffmpeg".into());
        let set = dir.path().join("set.part");
        // How many sheets each has, and which is said to be cut short.
        let runs = [
            (Path::new(&unread), 1..8, true),
            (Path::new(&served), 8..9, false),
            (&ended, 1..8, false),
            (Path::new(&nothing), 0..1, true),
        ];
        for (path, sheets, cut_short) in runs {
            // FFmpeg fails where it could read no picture.
            let made = !sheets.contains(&0);
            std::fs::create_dir(&set).unwrap();
            let filter = "fps=1/2,scale=96:54,tile=2x2";
            let cmd = trickplay.command(whole(path), filter, false, Decoder::Software, Some("1"), &set, 0);
            let (status, log) = background.run_reading(cmd, TIMEOUT, |_| {}).await.unwrap();
            assert_eq!(status.success(), made, "{}: {log}", path.display());
            assert_eq!(read_error(&log).is_some(), cut_short, "{}: {log}", path.display());
            let found = count_sheets(&set);
            assert!(sheets.contains(&found), "{}: {found}, {log}", path.display());
            std::fs::remove_dir_all(&set).unwrap();
        }
    }

    /// A share that drops part way and comes back, with FFmpeg's own sheets:
    /// the set ends the same as one made in one go.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_set_cut_short_and_gone_on_with_is_the_set_made_whole() {
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let dir = crate::testing::tempdir();
        // FFmpeg reads the first 60% of the film, and says why no more, until
        // it can be read.
        let [movie, start, readable] =
            ["movie.mkv", "start.mkv", "readable"].map(|name| dir.path().join(name).display().to_string());
        let tool = crate::testing::program(
            dir.path(),
            &format!(
                "if [ -e '{readable}' ]; then exec ffmpeg \"$@\"; fi\n\
                 for arg in \"$@\"; do\n\
                 shift\n\
                 if [ \"$arg\" = 'file:{movie}' ]; then arg='file:{start}'; fi\n\
                 set -- \"$@\" \"$arg\"\n\
                 done\n\
                 ffmpeg \"$@\"\n\
                 echo '{CUT}' >&2"
            ),
            "",
        );
        let (trickplay, _, req) = with_ffmpeg(dir.path(), tool);
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=duration=1000:size=160x90:rate=4"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "4"])
            .arg(&movie)
            .status()
            .unwrap();
        assert!(made.success());
        let bytes = std::fs::read(&movie).unwrap();
        std::fs::write(&start, &bytes[..bytes.len() * 6 / 10]).unwrap();
        probed(&trickplay.prober, Path::new(&movie));

        assert!(given_up(&trickplay, &req).await);
        let part = folder(&trickplay).unwrap();
        let cut = count_sheets(&part);
        assert!((2..5).contains(&cut), "{cut}");
        let whole: Vec<_> = (0..cut - 1).map(|n| std::fs::read(part.join(format!("{n}.jpg"))).unwrap()).collect();
        std::fs::write(&readable, b"").unwrap();
        later().await;
        let info = trickplay.generate(&req).await.unwrap();
        assert_eq!((info.sheets, info.count), (5, 500));
        let sheets = |info: &TrickplayInfo| -> Vec<_> {
            (0..info.sheets).map(|n| std::fs::read(trickplay.sheet_path(&info.id, n).unwrap()).unwrap()).collect()
        };
        let gone_on = sheets(&info);
        assert!(gone_on.starts_with(&whole), "whole sheets aren't made again");
        std::fs::remove_dir_all(trickplay.dir.join(&info.id)).unwrap();
        let info = trickplay.generate(&req).await.unwrap();
        assert!(sheets(&info) == gone_on, "each thumbnail where a run in one go puts it");
    }
}
