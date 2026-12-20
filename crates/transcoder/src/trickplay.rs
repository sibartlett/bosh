// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/trickplay.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce; CUDA and Metal from commit 280997b26, #468), Copyright (c) 2026 the Pley authors.
//! Seek-bar preview thumbnails ("trickplay"): one small frame every few
//! seconds, tiled into JPEG sprite sheets. Only keyframes are decoded, but
//! the whole file is read, so a set takes as long as its disk or share takes
//! to give it (paused while a playback starts, a transcode runs or a
//! player's subtitles are read, see [`crate::background`]); HDR and Dolby
//! Vision are tone-mapped so previews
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
//! Up to `--max-previews` sets are made at once ([`default_runs`]): a title
//! someone opened beside the libraries' backlog, which the server
//! spreads over disks. Where runs can't be paused (macOS), one at a time: a
//! second would keep reading through every playback start and transcode.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinError;
use transcoder_api::{
    Capabilities, HwAccel, MediaStream, Tonemapper, TrickplayInfo, TrickplayProgress, TrickplayRequest,
};

use crate::background::Background;
use crate::cpuload::CpuMeter;
use crate::devices::vaapi_device;
use crate::error::{ApiError, ApiResult};
use crate::extract::{KEEP_FRESH, Lock, Locks, kept_fresh, pass_timeout};
use crate::ffmpeg::Ffmpeg;
use crate::plan::{
    PLACEBO_CURVE, PLACEBO_FALLBACK_PEAK, PLACEBO_STATIC_PEAK, ZSCALE_TONEMAP, placebo_still_options, untagged_hdr_fix,
};
use crate::probe::{Prober, Rejected};
use crate::util::{MEDIA_INPUT_OPTIONS, background_priority, file_key, input_arg, touch};

const COLUMNS: u32 = 10;
const ROWS: u32 = 10;
/// JPEG quality of the sheets (FFmpeg's `-q:v`, 2 to 31, lower is better).
/// Thumbnails are small and seen in passing: at their size 7 looks no
/// different from 5, and takes a fifth less space.
const QUALITY: &str = "7";
/// The version of the sets made here ([`TrickplayInfo::version`]), raised
/// whenever they are made otherwise, so that servers make theirs again. 1:
/// sheets at [`QUALITY`] 7 rather than 5. Not raised for a change of HDR's
/// tone curve: servers would make every file's sets again, SDR ones too.
pub const VERSION: u32 = 1;
/// The shortest time limit a set gets ([`run_limit`]).
const TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How long the file is waited for at first: a share whose disks spin up
/// answers within it.
const FILE_LOOK: Duration = Duration::from_secs(60);
/// Files looked at at once at most: a share that doesn't answer holds a
/// blocking thread for each, and no more than these, however often its
/// files are asked for again.
const LOOKS_AT_ONCE: usize = 4;
/// Sets whose fetched sheets are tracked at once (sets fetched only in part
/// are forgotten beyond that, and left to cache pruning).
const MAX_TRACKED: usize = 1000;

pub struct Trickplay {
    ff: Arc<Ffmpeg>,
    prober: Arc<Prober>,
    background: Arc<Background>,
    dir: PathBuf,
    /// `runs` generations at once: the server sends no more, and asks
    /// for what it wants first. Further requests wait their turn.
    limiter: Semaphore,
    runs: usize,
    /// First looks at files ([`LOOKS_AT_ONCE`]).
    looks: Arc<Semaphore>,
    /// One generation per set, the lock forgotten however it ends.
    locks: Locks,
    /// Sheets fetched so far, per set.
    served: Mutex<HashMap<String, HashSet<u32>>>,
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

/// The whole sheets of a set made in part, in `part`, which a run stopped
/// (a playback starting, the end of quiet hours, a title opened): those
/// numbered on from 0 but the last, which may have been cut short, and is
/// removed. None where there's no such folder, or fewer than two sheets.
/// Blocking.
fn sheets_kept(part: &Path) -> u32 {
    let made = count_sheets(part);
    if made < 2 {
        return 0;
    }
    let last = made - 1;
    match std::fs::remove_file(part.join(format!("{last}.jpg"))) {
        Ok(()) => last,
        Err(_) => 0,
    }
}

/// Where a set's run starts: its first sheet's number, and the time in the
/// file that sheet starts at; 0 for a set made from the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Resume {
    sheet: u32,
    ms: i64,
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
    if range.is_hdr() && caps.tonemappers.contains(&Tonemapper::Libplacebo) {
        // Handles Dolby Vision profile 5 too (its RPU is on every keyframe).
        // Tone mapped as the video is, by the stream's metadata.
        let fallback = if caps.placebo_fallback_peak { format!(":{PLACEBO_FALLBACK_PEAK}") } else { String::new() };
        let still = placebo_still_options(Some(video));
        let filter = format!(
            "libplacebo=w={width}:h={height}:format=yuv420p:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:{PLACEBO_CURVE}:{PLACEBO_STATIC_PEAK}{fallback}{still}"
        );
        (filter, true)
    } else if range.is_hdr() && caps.tonemappers.contains(&Tonemapper::Zscale) {
        // zimg needs colors: Dolby Vision profile 5 frames have none.
        let tags = untagged_hdr_fix(video).map(|f| format!("{f},")).unwrap_or_default();
        (format!("{tags}scale={width}:{height}:flags=bilinear,{ZSCALE_TONEMAP}"), false)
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

/// What a probe that failed answers. Only a file ffprobe couldn't read is
/// one previews can't be made of; a timeout (a share whose disks sleep) or
/// ffprobe failing to start may pass, and isn't the file's failure.
fn probe_error(err: anyhow::Error) -> ApiError {
    if err.downcast_ref::<Rejected>().is_some() {
        ApiError::Failed(format!("probe failed: {err:#}"))
    } else {
        ApiError::Internal(err.context("probe failed"))
    }
}

/// `look`, which blocks, run off the async workers with one of `permits`,
/// and its answer if that comes within `wait`, the wait for a permit
/// included (`None` if not). It keeps its permit until it ends, answered
/// in time or not, so that no more than the permits ever block at once.
async fn bounded<T: Send + 'static>(
    permits: Arc<Semaphore>,
    wait: Duration,
    look: impl FnOnce() -> Option<T> + Send + 'static,
) -> Result<Option<T>, JoinError> {
    let run = async move {
        let Ok(permit) = permits.acquire_owned().await else { return Ok(None) };
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            look()
        })
        .await
    };
    tokio::time::timeout(wait, run).await.unwrap_or(Ok(None))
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
            limiter: Semaphore::new(runs),
            runs,
            looks: Arc::new(Semaphore::new(LOOKS_AT_ONCE)),
            locks: Mutex::default(),
            served: Mutex::default(),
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
        self.runs.saturating_sub(self.limiter.available_permits())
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

    pub async fn generate(&self, req: &TrickplayRequest) -> ApiResult<TrickplayInfo> {
        let path = Path::new(&req.path);
        // One look at the file, off the async workers: a share whose disks
        // sleep takes seconds to answer, and one that doesn't answer in a
        // minute, its turn included, is taken for one that isn't there (it
        // may be later).
        let file = path.to_owned();
        let looked = bounded(self.looks.clone(), FILE_LOOK, move || {
            let meta = std::fs::metadata(&file).ok().filter(|meta| meta.is_file())?;
            Some(file_key(&file).map(|key| (key, meta.len())))
        })
        .await;
        let (key, size) = match looked.map_err(|e| ApiError::Internal(e.into()))? {
            Some(found) => found?,
            None => return Err(ApiError::NotFound(format!("file not found: {}", req.path))),
        };
        let media = self.prober.probe(path).await.map_err(probe_error)?;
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
        let _guard = entry.lock.lock().await;
        if let Some(info) = read_index(&dir) {
            touch(&dir.join("index.json"));
            return Ok(info);
        }
        let _permit = self.limiter.acquire().await.map_err(|e| ApiError::Internal(e.into()))?;

        let caps = &self.ff.caps;
        let key = video.decode_key();
        let mut decoder = match Decoder::for_video(caps, video) {
            Decoder::Vaapi if self.vaapi_failed.lock().contains(&key) => Decoder::Software,
            decoder => decoder,
        };
        let filter = |decoder, resumed| {
            let (picture, placebo) = picture(caps, video, width, height, decoder);
            (format!("{},{picture},tile={COLUMNS}x{ROWS}", thumbnails_every(interval, resumed)), placebo)
        };

        // The set's folder is made once the run may start: made before
        // waiting out a transcode, which may last hours, it would look
        // abandoned. One a run made in part and stopped is gone on with,
        // from its last whole sheet (decision 55 in #492).
        self.background.wait().await;
        let part = self.dir.join(format!("{id}.part"));
        let mut kept = {
            let part = part.clone();
            tokio::task::spawn_blocking(move || sheets_kept(&part)).await.unwrap_or(0)
        };
        if kept == 0 {
            let _ = tokio::fs::remove_dir_all(&part).await;
        }
        tokio::fs::create_dir_all(&part).await?;
        let per_sheet = COLUMNS * ROWS;
        let threads = threads(self.cpu.quota());
        let started = std::time::Instant::now();
        let reading = Reading::start(&self.reading, &req.path);
        let mut fell_back = false;
        let mut from = kept;
        let sheets = loop {
            let (filter, placebo) = filter(decoder, from > 0);
            let from_ms = i64::from(from * per_sheet) * interval;
            let at = Resume { sheet: from, ms: from_ms };
            let cmd = self.command(path, video.index, &filter, placebo, decoder, threads.as_deref(), &part, at);
            // The run writes nothing while it is paused (a transcode may last
            // hours): its folder is marked as being written meanwhile.
            reading.set(from_ms as f64 / duration as f64);
            let progress = |line: &str| {
                if let Some(progress) = progress_of(line, duration, from_ms) {
                    reading.set(progress);
                }
            };
            let run = self.background.run_reading(cmd, run_limit(size), progress);
            let result = kept_fresh(run, KEEP_FRESH, || freshen(&part)).await;
            let result = result.map(|_| count_sheets(&part));
            // Gone on with but nothing added: no keyframe follows where it
            // went on from, and FFmpeg may fail for it. Made again from the
            // start, on the same decoder.
            let stalled = match &result {
                Ok(sheets) => *sheets <= from,
                Err(ApiError::Failed(_)) => {
                    let part = part.clone();
                    tokio::task::spawn_blocking(move || count_sheets(&part)).await.unwrap_or(0) <= from
                }
                Err(_) => false,
            };
            if from > 0 && stalled {
                let _ = tokio::fs::remove_dir_all(&part).await;
                tokio::fs::create_dir_all(&part).await?;
                (from, kept) = (0, 0);
                continue;
            }
            // Too long on the GPU: software, which would take longer still,
            // isn't tried now, but makes that codec's next sets.
            if decoder == Decoder::Vaapi && matches!(result, Err(ApiError::Timeout(_))) {
                self.vaapi_failed.lock().insert(key.clone());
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
                let _ = tokio::fs::remove_dir_all(&part).await;
                tokio::fs::create_dir_all(&part).await?;
                (decoder, fell_back, from) = (Decoder::Software, true, 0);
                continue;
            }
            match result {
                Ok(0) => {
                    let _ = tokio::fs::remove_dir_all(&part).await;
                    return Err(ApiError::Failed("no thumbnails could be made".into()));
                }
                Ok(sheets) => {
                    // Software made what VAAPI couldn't: the GPU's failure,
                    // not the file's.
                    if fell_back {
                        self.vaapi_failed.lock().insert(key);
                    }
                    break sheets;
                }
                Err(err) => {
                    let _ = tokio::fs::remove_dir_all(&part).await;
                    return Err(err);
                }
            }
        };
        let count = ((duration + interval - 1) / interval) as u32;
        let info = TrickplayInfo {
            id: id.clone(),
            interval_ms: interval,
            width,
            height,
            columns: COLUMNS,
            rows: ROWS,
            count: count.min(sheets * per_sheet),
            sheets,
            version: VERSION,
        };
        tokio::fs::write(part.join("index.json"), serde_json::to_vec(&info).map_err(anyhow::Error::from)?).await?;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::rename(&part, &dir).await?;
        tracing::info!(
            "seek previews for {} ({} thumbnails, {}{}{}) made in {:.1}s",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
            info.count,
            decoder.name(),
            if fell_back { " after VAAPI failed" } else { "" },
            if kept > 0 && !fell_back { format!(", on from sheet {kept}") } else { String::new() },
            started.elapsed().as_secs_f32()
        );
        Ok(info)
    }

    /// FFmpeg's command for a set: `filter` over the video stream `stream` of
    /// `path`, decoded by `decoder`, its sheets written into `part` from
    /// `at` on. Under a CPU limit, its decoder and filters take `threads`.
    #[allow(clippy::too_many_arguments)]
    fn command(
        &self,
        path: &Path,
        stream: i64,
        filter: &str,
        placebo: bool,
        decoder: Decoder,
        threads: Option<&str>,
        part: &Path,
        at: Resume,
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
        if at.ms > 0 {
            // A set made in part goes on where its last whole sheet ends.
            cmd.args(["-ss", &format!("{:.3}", at.ms as f64 / 1000.0)]);
        }
        cmd.arg("-i").arg(input_arg(path));
        cmd.args(["-map", &format!("0:{stream}"), "-an", "-sn", "-dn", "-vf", filter]);
        let first = at.sheet.to_string();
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

/// The filter taking a thumbnail every `interval` ms. A run gone on with
/// starts at a time of the file that needn't be a keyframe, and only
/// keyframes are decoded: its first thumbnails are the first keyframe after
/// it, so that each lands where its time says (FFmpeg starts at the first
/// frame's time otherwise, putting every thumbnail after a slot late).
fn thumbnails_every(interval: i64, resumed: bool) -> String {
    if resumed { format!("fps=1000/{interval}:start_time=0") } else { format!("fps=1000/{interval}") }
}

fn count_sheets(dir: &Path) -> u32 {
    (0..).take_while(|n| dir.join(format!("{n}.jpg")).is_file()).count() as u32
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use transcoder_api::{MediaInfo, StreamKind};

    use super::*;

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
        let cmd = trickplay.command(&movie, 0, filter, false, Decoder::Software, None, &part, Resume::default());
        let mut seen = Vec::new();
        let run = background.run_reading(cmd, Duration::from_secs(120), |line| {
            if let Some(progress) = progress_of(line, 240_000, 0) {
                seen.push(progress);
            }
        });
        run.await.unwrap();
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
                Path::new("movie.mkv"),
                0,
                "fps=1",
                false,
                Decoder::Software,
                threads,
                Path::new("set.part"),
                Resume::default(),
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
                Path::new("movie.mkv"),
                0,
                "fps=1",
                false,
                decoder,
                None,
                Path::new("set.part"),
                Resume::default(),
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
        let rejected = anyhow::Error::from(Rejected("ffprobe failed: Invalid data found".into()));
        assert!(matches!(probe_error(rejected), ApiError::Failed(_)));
        let elapsed = tokio::time::timeout(Duration::ZERO, std::future::pending::<()>()).await.unwrap_err();
        let timed_out = anyhow::Error::from(elapsed).context("ffprobe timed out");
        assert!(matches!(probe_error(timed_out), ApiError::Internal(_)), "a share whose disks sleep");
        // Nor is ffprobe that can't start the file's failure.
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

    /// Previews without FFmpeg (it isn't there), with one at a time, and a
    /// film ffprobe would have read: the request for it, and the background
    /// work it waits for.
    fn without_ffmpeg(dir: &Path) -> (Arc<Trickplay>, Arc<Background>, TrickplayRequest) {
        let ff = Arc::new(Ffmpeg {
            ffmpeg: dir.join("no-ffmpeg"),
            ffprobe: dir.join("no-ffprobe"),
            caps: Default::default(),
            segment_times_relative: true,
        });
        let prober = Arc::new(Prober::new(ff.clone(), Arc::new(crate::metrics::Metrics::default()), 1));
        let background = Background::new();
        let trickplay =
            Trickplay::new(ff, prober.clone(), background.clone(), dir.join("trickplay"), 1, Arc::default());
        let movie = dir.join("movie.mkv");
        std::fs::write(&movie, b"not really a movie").unwrap();
        let video = crate::matroska::tests::stream(0, StreamKind::Video, "h264");
        prober.remember(&movie, MediaInfo { duration_ms: Some(60_000), streams: vec![video], ..Default::default() });
        let req = TrickplayRequest { path: movie.to_string_lossy().into_owned(), ..Default::default() };
        (Arc::new(trickplay), background, req)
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
                Some(())
            };
            assert_eq!(bounded(permits.clone(), wait, look).await.unwrap(), None);
        }
        assert!(!looked.load(Ordering::SeqCst));
        // Once the share answers, files are looked at again.
        for release in releases {
            release.send(()).unwrap();
        }
        assert_eq!(bounded(permits, Duration::from_secs(10), || Some(3)).await.unwrap(), Some(3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_is_waited_for_a_minute_at_most_its_turn_included() {
        let dir = tempfile::tempdir().unwrap();
        let (trickplay, _, req) = without_ffmpeg(dir.path());
        // Every look is taken by files that don't answer.
        let _taken = trickplay.looks.clone().acquire_many_owned(LOOKS_AT_ONCE as u32).await.unwrap();
        let asked = tokio::time::Instant::now();
        assert!(matches!(trickplay.generate(&req).await, Err(ApiError::NotFound(_))));
        assert!(asked.elapsed() >= FILE_LOOK);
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
}
