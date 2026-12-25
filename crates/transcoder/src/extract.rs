// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/extract.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce; CUDA and Metal from commit 280997b26, #468), Copyright (c) 2026 the Pley authors.
//! One-shot extractions: video frame thumbnails, embedded cover art,
//! subtitles converted to WebVTT (read block by block through a Matroska
//! file's Cues, or else all text tracks of a file in one FFmpeg pass, since
//! extracting any track that way means reading the whole file), and the
//! fonts attached to a file, for burned-in ASS.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures::future::{BoxFuture, FutureExt, Shared};
use parking_lot::Mutex;
use tokio::io::AsyncWriteExt;
use tokio::sync::{AcquireError, watch};
use transcoder_api::{Capabilities, MediaInfo, MediaStream, StreamKind, ThumbnailRequest, Tonemapper};

use crate::background::{Background, read_end};
use crate::error::{ApiError, ApiResult};
use crate::ffmpeg::Ffmpeg;
use crate::matroska;
use crate::metrics::Metrics;
use crate::mks;
use crate::plan::{
    CpuTonemap, MAX_DURATION_MS, PLACEBO_CURVE, PLACEBO_FALLBACK_PEAK, PLACEBO_STATIC_PEAK, TextSource,
    placebo_makes_stills, placebo_still_options, untagged_hdr_fix,
};
use crate::probe::{
    ASKED_AT_ONCE, Asks, Drive, Found, LookUpError, Prober, Reads, Slots, Unread, Waiting, Waits, probe_error,
};
use crate::source::Source;
use crate::trickplay::{FILE_LOOK, bounded, read_anywhere};
use crate::util::{MEDIA_INPUT_OPTIONS, input_arg, input_options, secs, touch, write_atomically};
use crate::webvtt::{self, Event, TextCodec};

pub struct Extractor {
    ff: Arc<Ffmpeg>,
    prober: Arc<Prober>,
    metrics: Arc<Metrics>,
    subs_dir: PathBuf,
    /// Quick FFmpeg runs: thumbnails, cover art, subtitle files. As with the
    /// turns below, each drive has its own, and those for players are apart.
    limiter: Reads,
    /// Tracks read through the Cues at once (each with threads of its own):
    /// a text track's read holds its turn until it is over, a picture
    /// track's lets it go whenever it waits.
    cue_reads: Arc<Reads>,
    /// Reads at players elsewhere at once ([`Extractor::seek`]): apart from
    /// `cue_reads`, so that none waits for a track's read.
    seek_reads: Arc<Reads>,
    /// Small reads of a file on their own ([`Extractor::small_read`]): of a
    /// subtitle file, of the fonts attached to one.
    small_reads: Asks<Drive>,
    /// Reads at players elsewhere in a picture track under way
    /// ([`Extractor::seek`]): the rest of tracks' reads waits for them, as
    /// they read the same disks, which drives and shares apart may too: for
    /// the second or so such a read takes ([`SEEK_WAIT`] at most).
    seeking: Arc<watch::Sender<usize>>,
    /// FFmpeg passes over whole files for their text tracks, which take
    /// hours for a big file on a slow share: apart from the quick runs, so
    /// they never hold those up.
    passes: Reads,
    /// The text tracks being extracted, by file version and index: the
    /// requests for a track wait for its extraction, which goes on without
    /// them...
    extractions: UnderWay<Arc<String>>,
    /// The same of the tracks FFmpeg reads whole files for to burn in, by
    /// [`burned_name`] ([`Extractor::whole_track`]).
    burned: UnderWay<Arc<WholeTrack>>,
    /// Those of them that go on once their job is given up.
    left: Slots,
    /// The picture tracks being copied into Matroska files of their own, by
    /// [`picture_track_name`], each extracted once for all its requests.
    pictures: Mutex<HashMap<String, PictureExtraction>>,
    next_extraction: AtomicU64,
    /// ...and one FFmpeg pass per file (it writes every text track).
    file_locks: Locks,
    /// The latest tracks the Cues couldn't give (by file version and index),
    /// and until when FFmpeg extracts them without another try: for good
    /// (`None`), or for a while ([`OUT_OF_TIME_KEPT`]).
    unreadable: Mutex<VecDeque<(String, Option<tokio::time::Instant>)>>,
    /// The latest tracks whose pass over the whole file failed (by file
    /// version and index), when, and why: for a while, their requests hear
    /// why rather than start another pass each (players ask every few
    /// seconds, a pass on a slow share takes hours).
    failed_passes: Mutex<VecDeque<FailedPass>>,
    /// How often read errors cut each track short, by what its reads are
    /// remembered as ([`Extractor::count_cut`]).
    cuts: Mutex<HashMap<String, Cuts>>,
    /// How often a pass marks its outputs as being written.
    keep_fresh: Duration,
    /// [`LEFT_LOOK`], but in tests.
    left_look: Duration,
    /// How long reading a text track through the Cues may take.
    cue_read_time: Duration,
    /// [`ALONE_WAIT`], but in tests.
    alone_wait: Duration,
    /// How long a pass over a file of so many bytes may take.
    pass_time: fn(u64) -> Duration,
    /// How long a first answer for a picture track waits for FFmpeg to have
    /// written its header.
    header_wait: Duration,
    /// How long an answer for a player elsewhere waits for the read there
    /// ([`SEEK_WAIT`]).
    seek_wait: Duration,
    /// Playbacks starting, which picture tracks wait for (they read the same
    /// disk or share), and the background work subtitles a player waits for
    /// hold while they are read through the Cues.
    background: Option<Arc<Background>>,
}

/// FFmpeg passes over whole files on one drive at once that players wait for,
/// beside one in the background: each reads a file from end to end, so more
/// would only share the disk or the network between them.
const PASSES: usize = 2;
/// How often a read of a whole file for a track to burn in, whose job was given
/// up, looks at whether it still serves.
const LEFT_LOOK: Duration = Duration::from_secs(60);
/// How many tracks the Cues couldn't give are remembered.
const UNREADABLE_KEPT: usize = 1_000;
/// How long a track whose read through the Cues ran out of time is left to
/// FFmpeg: the disk may be less busy after, and a read that runs out again
/// keeps players waiting a minute for nothing.
const OUT_OF_TIME_KEPT: Duration = Duration::from_secs(10 * 60);
/// How long a job waits for the fonts attached to its file.
const FONTS_WAIT: Duration = Duration::from_secs(30);
/// How long the fonts read of a file some of whose couldn't be are used
/// before those are tried again: a disk may take half a minute to give up on a
/// damaged spot, which each job would wait for.
const FONTS_KEPT: Duration = Duration::from_secs(3600);
/// How long a track to burn in is read through a file's Cues before FFmpeg
/// reads the whole file beside that ([`Extractor::extract_ass`]); a quarter of
/// it for an address.
const ALONE_WAIT: Duration = Duration::from_secs(12);
/// How long a job waits for the track of an earlier such read, already in the cache.
const CACHED_WAIT: Duration = Duration::from_secs(1);
/// How long that read may take: longer than its job is waited for, as one that
/// asks again joins it, but it keeps a player's turn.
const ALONE_READ_TIME: Duration = Duration::from_secs(2 * 60);
/// How long FFmpeg may take to convert a track copied out of its film.
const ALONE_TIME: Duration = Duration::from_secs(30);
/// How long a track whose pass failed answers with that failure.
const FAILED_PASS_KEPT: Duration = Duration::from_secs(30 * 60);
/// The same where the file couldn't be read, which may pass: long enough that
/// a player asking every few seconds hears of it, rather than start another
/// pass over a file with a bad sector each time.
const UNREAD_PASS_KEPT: Duration = Duration::from_secs(60);
/// How long a read at a player that a read error stopped is the answer there: a
/// share may be back in a moment, and a bad sector takes a while each time.
const UNREAD_SEEK_KEPT: Duration = Duration::from_secs(15);
/// How many reads in a row a read error cuts a track short before it is taken
/// for a damaged spot's, which cuts each one short: the next is run only after
/// [`FAILED_PASS_KEPT`], and players are told not to ask on. Until then a share
/// may have dropped for a moment, and it is [`UNREAD_PASS_KEPT`]. Where that one
/// is cut short too, the track is kept as far as it goes: a damaged spot would
/// otherwise be read again at every play.
const CUT_SHORT_TRIES: u32 = 2;
/// How long a track kept as far as it goes is taken for all there is, before the
/// file is read for it once more: the drive may read again, or be another.
const CUT_SHORT_KEPT: Duration = Duration::from_secs(7 * 24 * 3600);

/// The age that has a track kept so due [`FAILED_PASS_KEPT`] from now.
const DUE_SOON: Duration = CUT_SHORT_KEPT.saturating_sub(FAILED_PASS_KEPT);
/// How many players' pictures a failed pass keeps.
const WINDOWS_KEPT: usize = 4;
/// How many failed passes are remembered.
const FAILED_PASSES_KEPT: usize = 1_000;
/// How long a first answer for a picture track waits for FFmpeg to have
/// written its header (the extraction may wait for a playback starting,
/// FFmpeg for a sleeping disk), before it is a Matroska file with no block.
const HEADER_WAIT: Duration = Duration::from_secs(30);
/// How long an answer for a player elsewhere waits for the read there
/// ([`Extractor::seek`]): as long as such a read may take
/// ([`SEEK_READ_TIME`]), and a moment for the one before it. The pictures
/// the track's read has meanwhile are those around where it started, not
/// where this player is, and players that replace what they have with each
/// answer would lose the pictures they had there.
const SEEK_WAIT: Duration = Duration::from_secs(12);
/// How often an answer for a picture track looks at how far it has come.
const PICTURE_LOOK_EVERY: Duration = Duration::from_millis(100);

pub struct Image {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

impl Extractor {
    pub fn new(
        ff: Arc<Ffmpeg>,
        prober: Arc<Prober>,
        metrics: Arc<Metrics>,
        subs_dir: PathBuf,
        concurrency: usize,
    ) -> Self {
        let _ = std::fs::create_dir_all(&subs_dir);
        Self {
            ff,
            prober,
            metrics,
            subs_dir,
            limiter: Reads::new(concurrency.max(1), concurrency.max(1)),
            cue_reads: Arc::new(Reads::new(concurrency.max(1), concurrency.max(1))),
            seek_reads: Arc::new(Reads::new(concurrency.max(1), concurrency.max(1))),
            small_reads: Asks::new(ASKED_AT_ONCE, ASKED_AT_ONCE),
            seeking: Arc::new(watch::Sender::default()),
            passes: Reads::new(PASSES, 1),
            extractions: UnderWay::default(),
            burned: UnderWay::default(),
            left: Slots::for_each_drive(1),
            pictures: Mutex::default(),
            next_extraction: AtomicU64::new(0),
            file_locks: Mutex::default(),
            unreadable: Mutex::default(),
            failed_passes: Mutex::default(),
            cuts: Mutex::default(),
            keep_fresh: KEEP_FRESH,
            left_look: LEFT_LOOK,
            cue_read_time: CUE_READ_TIME,
            alone_wait: ALONE_WAIT,
            pass_time: pass_timeout,
            header_wait: HEADER_WAIT,
            seek_wait: SEEK_WAIT,
            background: None,
        }
    }

    /// Picture tracks are extracted once no playback is starting, and reads
    /// through the Cues a player waits for hold background work.
    pub fn with_background(mut self, background: Arc<Background>) -> Self {
        self.background = Some(background);
        self
    }

    pub async fn thumbnail(&self, req: &ThumbnailRequest) -> ApiResult<Image> {
        let file = self.prober.file(&req.path, Waits::Background).await?;
        let path = &file.path;
        let hint = req.duration_ms.filter(|d| (1..=MAX_DURATION_MS).contains(d));
        // The probe (cached per file version) gives the default position, and
        // the colors of HDR video.
        let media = if req.hdr || (hint.is_none() && req.time_ms.is_none()) {
            self.prober.probe_found(&file, Waits::Background).await.ok()
        } else {
            None
        };
        let duration = hint.or_else(|| media.as_ref().and_then(|m| m.duration_ms));
        let at = req.time_ms.unwrap_or_else(|| duration.map(|d| d / 5).unwrap_or(60_000));
        let at = match duration {
            Some(d) if d > 2_000 => at.clamp(0, d - 1_000),
            _ => at.max(0),
        };
        let width = req.width.unwrap_or(640).clamp(64, 1920) & !1;
        let plain = Picture::plain(width);
        let picture = if req.hdr {
            Picture::hdr(width, media.as_deref().and_then(MediaInfo::video), &self.ff.caps)
        } else {
            plain.clone()
        };

        let _turn = self.limiter.take(&file.drive, Waits::Background).await.map_err(closed)?;
        Metrics::inc(&self.metrics.thumbnails);
        let (picture, mut bytes) = match self.grab_frame(path, at, &picture).await {
            // Tone mapping can fail where a plain frame doesn't (no Vulkan
            // device, colors it can't convert): HDR colors beat no picture.
            Err(err) if picture.tone_mapped => {
                tracing::warn!("tone-mapped frame grab of {} failed, taking it as it is: {err:?}", path.display());
                let bytes = self.grab_frame(path, at, &plain).await?;
                (plain, bytes)
            }
            result => (picture, result?),
        };
        if bytes.is_empty() && at > 0 {
            // Some files cannot seek precisely; fall back to the first frame.
            bytes = self.grab_frame(path, 0, &picture).await?;
        }
        if bytes.is_empty() {
            return Err(ApiError::Failed("no frame could be decoded".into()));
        }
        Ok(Image { bytes, content_type: "image/jpeg" })
    }

    async fn grab_frame(&self, path: &Path, at_ms: i64, picture: &Picture) -> ApiResult<Vec<u8>> {
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error"]).args(picture.init);
        if at_ms > 0 {
            cmd.args(["-ss", &secs(at_ms)]);
        }
        cmd.args(MEDIA_INPUT_OPTIONS)
            .arg("-i")
            .arg(input_arg(path))
            .args(["-map", "0:V:0", "-frames:v", "1", "-an", "-sn", "-dn", "-vf", &picture.vf])
            .args(["-c:v", "mjpeg", "-q:v", "3", "-f", "image2pipe", "pipe:1"]);
        run_capture(cmd, Duration::from_secs(60)).await.map(|(out, _)| out)
    }

    /// Embedded cover art of an audio/video file.
    pub async fn cover(&self, path: &str) -> ApiResult<Image> {
        let Found { path, drive, .. } = self.prober.file(path, Waits::Background).await?;
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error"]).args(MEDIA_INPUT_OPTIONS).arg("-i").arg(input_arg(&path)).args([
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "pipe:1",
        ]);
        let _turn = self.limiter.take(&drive, Waits::Background).await.map_err(closed)?;
        let (bytes, _) = run_capture(cmd, Duration::from_secs(30)).await?;
        let content_type = sniff_image(&bytes).ok_or_else(|| ApiError::NotFound("no embedded cover art".into()))?;
        Ok(Image { bytes, content_type })
    }

    /// The file a request names for its subtitle track `stream`, which may be
    /// an address, or for being a subtitle file itself.
    async fn track_file(&self, path: &str, stream: Option<i64>, waits: Waits) -> ApiResult<Found> {
        if stream.is_some() { self.prober.media(path, waits).await } else { self.prober.file(path, waits).await }
    }

    /// The subtitle file at `path` converted to WebVTT.
    pub async fn subtitle_file(self: &Arc<Self>, path: &str, waits: Waits) -> ApiResult<String> {
        let file = self.track_file(path, None, waits).await?;
        Metrics::inc(&self.metrics.subtitle_extractions);
        self.convert_file(&file, waits).await
    }

    /// Text track `index` of the file at `path` as WebVTT, and whether that is
    /// all of it: not where a read error cut it short.
    pub async fn subtitle_track(self: &Arc<Self>, path: &str, index: i64, waits: Waits) -> ApiResult<(String, bool)> {
        let file = self.track_file(path, Some(index), waits).await?;
        self.embedded(&file, index, waits).await
    }

    /// [`Extractor::subtitle_track`] for a `stream`, else
    /// [`Extractor::subtitle_file`].
    #[cfg(test)]
    async fn subtitle(self: &Arc<Self>, path: &str, stream: Option<i64>, waits: Waits) -> ApiResult<String> {
        match stream {
            None => self.subtitle_file(path, waits).await,
            Some(index) => self.subtitle_track(path, index, waits).await.map(|(text, _)| text),
        }
    }

    /// A subtitle track copied as it is into a Matroska file of its own, for
    /// players that show picture subtitles (PGS, VobSub, DVB) next to an HLS
    /// stream, whole: see [`Extractor::subtitle_matroska_so_far`].
    pub async fn subtitle_matroska(
        self: &Arc<Self>,
        path: &str,
        stream: Option<i64>,
        waits: Waits,
    ) -> ApiResult<Vec<u8>> {
        let file = self.track_file(path, stream, waits).await?;
        let track = picture_track_name(&file.key, stream);
        let target = self.subs_dir.join(format!("{track}.mks"));
        if let Some(bytes) = cached_mks(&target).await {
            return Ok(bytes);
        }
        self.recall(&file, &failed_pictures(&track), true).await;
        let start = PictureStart { waits, ..PictureStart::default() };
        match self.picture_extraction(&file, &track, stream, start).result.await {
            Ok(()) => Ok(tokio::fs::read(&target).await?),
            Err(err) => {
                let read = self.unkept(&failed_pictures(&track)).ok_or_else(|| err.again())?;
                tokio::fs::read(&read.0.path).await.map_err(|_| err.again())
            }
        }
    }

    /// A picture subtitle track (`stream`, or the subtitle file at `path`
    /// itself: `.sup`, `.idx`) copied as it is into a Matroska file of its
    /// own, as far as it has been copied, and whether that is all of it,
    /// after `wait` at most. VobSub keeps its palette (the track's codec
    /// private data). Times are the original's from the start of the file
    /// (the file's start time taken off, as the HLS streams do it), so the
    /// track lines up with the playback position.
    ///
    /// The track's extraction (started now, unless it is under way) runs on
    /// its own, past this request. A Matroska file whose Cues list the
    /// track's blocks is read through them: those around where the player is
    /// (`start`) first, at once, answered with as soon as they are written;
    /// the rest once no playback is starting (a minute or so for a remux on
    /// a network share). Otherwise FFmpeg copies it out once no playback is
    /// starting, reading the whole file (minutes for a big one on a network
    /// share). Meanwhile the answer is those blocks (until FFmpeg's copy
    /// comes past them, when a read through the Cues failed), or else the
    /// Matroska FFmpeg has written so far, up to its last whole cluster, and
    /// players ask again for the rest. A first answer waits for the track's
    /// header to be written (the Matroska with no block, after
    /// [`HEADER_WAIT`]): every answer is a file players read.
    ///
    /// A player that says where it is (`start`), away from where the read
    /// through the Cues started, is answered with the blocks around there:
    /// those the read has, when it has them all, else a read of them at once
    /// beside it, waited for as long as such a read takes ([`SEEK_WAIT`]),
    /// or until the track's read has them. With `rest` (a player that
    /// reads the track once), the answer waits `wait` for the whole track,
    /// then is everything read through the Cues so far rather than the
    /// blocks around where the read started.
    pub async fn subtitle_matroska_so_far(
        self: &Arc<Self>,
        path: &str,
        stream: Option<i64>,
        wait: Duration,
        start: PictureStart,
        rest: bool,
    ) -> ApiResult<(Vec<u8>, bool)> {
        let (at_ms, waits) = (start.from_ms, start.waits);
        let file = self.track_file(path, stream, waits).await?;
        let track = picture_track_name(&file.key, stream);
        let target = self.subs_dir.join(format!("{track}.mks"));
        if let Some(bytes) = cached_mks(&target).await {
            return Ok((bytes, true));
        }
        self.recall(&file, &failed_pictures(&track), false).await;
        let extraction = self.picture_extraction(&file, &track, stream, start.clone());
        let mut seek = None;
        if let Some(index) = stream
            && start.asked
            && !near(extraction.from_ms, AROUND_START, start.from_ms)
        {
            // The same answer for the same place: a read there first (once
            // it is over) unless it went over its time, else what the
            // track's read has, else a read.
            let latest = extraction.seeks.answering(start.from_ms);
            if latest.is_some() {
                seek = latest;
            } else if let Some(bytes) = extraction.so_far.lock().around(start.from_ms) {
                return Ok((bytes, false));
            } else if let Some(bytes) = self.kept_around(&track, start.from_ms).await {
                return Ok((bytes, false));
            } else {
                seek = self.seek(&extraction, &file, &track, index, start.clone());
            }
        }
        let (done, first) = (extraction.result.clone(), extraction.first.clone());
        tokio::pin!(done);
        let (window, part) = (self.subs_dir.join(window_name(&track)), self.subs_dir.join(format!("{track}.mks.part")));
        let started = Instant::now();
        loop {
            tokio::select! {
                result = &mut done => {
                    return match result {
                        Ok(()) => Ok((tokio::fs::read(&target).await?, true)),
                        Err(err) => {
                            let left = self.pictures_left(&extraction, &file, &track, stream, start, rest).await;
                            left.ok_or_else(|| err.again())
                        }
                    };
                }
                () = tokio::time::sleep(PICTURE_LOOK_EVERY) => {}
            }
            match seek.as_ref().map(|seek| seek.read.peek().cloned()) {
                Some(Some(Some(bytes))) => return Ok((bytes.to_vec(), false)),
                // Nothing read there (it can't be, it went over its budget,
                // or a later one left it out): what the track's read has
                // there, else what it has.
                Some(Some(None)) => {
                    seek = None;
                    if let Some(bytes) = extraction.so_far.lock().around(at_ms) {
                        return Ok((bytes, false));
                    }
                }
                // Read there as long as such a read takes ([`SEEK_WAIT`]),
                // unless the track's read comes past there meanwhile.
                Some(None) if started.elapsed() < self.seek_wait.min(self.header_wait) => {
                    if let Some(bytes) = extraction.so_far.lock().around(at_ms) {
                        return Ok((bytes, false));
                    }
                    continue;
                }
                _ => {}
            }
            let ready = started.elapsed() >= wait || (!rest && first.load(Ordering::Acquire));
            if ready && rest {
                if let Some(so_far) = so_far_bytes(&extraction.so_far).await {
                    return Ok((so_far, false));
                }
                // All of it is being written whole: it comes in a moment.
                if extraction.so_far.lock().writing && started.elapsed() < self.header_wait {
                    continue;
                }
            }
            // What the player wants first is there: no need to wait for more.
            if ready {
                // Or what a pass before this one copied, until this one has more.
                let before = self.unkept(&failed_pictures(&track)).map(|(read, _)| read);
                let copy = longer(&part, before.as_ref().map(|read| read.path.as_path())).await;
                // As are the blocks around the player, until this one has those: its
                // own, which may be around another player, or a pass's before it.
                let from_ms = extraction.from_ms.saturating_sub(PICTURES_BEFORE_MS);
                let until_ms = extraction.from_ms.saturating_add(PICTURES_AFTER_MS);
                let own = async || read_window(&window).await.map(|bytes| (bytes, until_ms));
                let left = async || {
                    let left = self.window_left(&track, at_ms)?;
                    read_window(&left.file.path).await.map(|bytes| (bytes, left.until_ms))
                };
                // Its own first where the player is in it: it is known as left
                // before it goes there.
                let around = if (from_ms..until_ms).contains(&at_ms) {
                    match own().await {
                        Some(own) => Some(own),
                        None => left().await,
                    }
                } else {
                    match left().await {
                        Some(left) => Some(left),
                        None => own().await,
                    }
                };
                if let Some(so_far) = picture_track_so_far(around, copy).await {
                    return Ok((so_far, false));
                }
            }
            if started.elapsed() >= self.header_wait {
                let codec = self.picture_codec(&file, stream, waits).await;
                return Ok((mks::header_only(codec), false));
            }
        }
    }

    /// The extraction of picture track `track` under way, or one started
    /// now (from `start`, see [`Extractor::subtitle_matroska_so_far`]). It
    /// runs on its own, to the cache: requests waiting for it may go away. A
    /// track whose pass over the file failed lately has that failure for an
    /// answer.
    fn picture_extraction(
        self: &Arc<Self>,
        file: &Found,
        track: &str,
        stream: Option<i64>,
        start: PictureStart,
    ) -> PictureExtraction {
        let mut extractions = self.pictures.lock();
        if let Some(running) = extractions.get(track) {
            running.waiting.join(start.waits);
            return running.clone();
        }
        let failed_key = failed_pictures(track);
        let from_ms = start.from_ms;
        let mut read = PictureRead { waiting: Waiting::new(start.waits), ..PictureRead::default() };
        // One it kept as far as it goes may yet be read through its Cues, after a
        // restart.
        if let Some(err) = self.failed_pass(&failed_key)
            && (self.left_to_ffmpeg(track) || !self.failed_beside(&failed_key))
        {
            // One read at each place, for all who ask.
            read.seeks = self.failed_seeks(&failed_key).unwrap_or_default();
            let failed = async move { Err(err) };
            return PictureExtraction::new(u64::MAX, from_ms, failed.boxed().shared(), read);
        }
        Metrics::inc(&self.metrics.subtitle_extractions);
        let id = self.next_extraction.fetch_add(1, Ordering::Relaxed);
        let (this, file, entry, reading) = (self.clone(), file.clone(), track.to_owned(), read.clone());
        let task = tokio::spawn(async move {
            let _over = ForgetPictures { extractor: this.clone(), track: entry.clone(), id };
            let mut by_ffmpeg = false;
            let result =
                this.extract_pictures(&file, &entry, stream, start, &reading, &mut by_ffmpeg).await.map_err(Arc::new);
            if let Err(err) = &result
                && by_ffmpeg
            {
                this.pass_failed(&failed_key, err).await;
                // The reads at players go on, for who asks after this one is over.
                if let Some(pass) = this.failed_passes.lock().iter_mut().find(|pass| pass.track == failed_key) {
                    pass.seeks = reading.seeks.clone();
                }
                let seek = reading.seeks.latest.lock().clone();
                this.keep_windows(&entry, from_ms, seek).await;
            }
            if result.is_ok() {
                this.is_whole(&failed_key).await;
            }
            result
        });
        let result = async move { task.await.unwrap_or_else(|err| Err(Arc::new(ApiError::Internal(err.into())))) };
        let extraction = PictureExtraction::new(id, from_ms, result.boxed().shared(), read);
        extractions.insert(track.to_owned(), extraction.clone());
        extraction
    }

    /// The blocks of picture track `index` around where a player is
    /// (`start`), read through the Cues beside the track's read
    /// (`extraction`): `None` when the track isn't read through its Cues.
    /// One is read at a time: a later one waits for it, and one a later one
    /// replaces meanwhile isn't read. The latest is the answer where it is one
    /// for there.
    fn seek(
        self: &Arc<Self>,
        extraction: &PictureExtraction,
        file: &Found,
        track: &str,
        index: i64,
        start: PictureStart,
    ) -> Option<Seek> {
        if self.left_to_ffmpeg(track) {
            return None;
        }
        let mut latest = extraction.seeks.latest.lock();
        // Another who asks for the same place may have been first.
        if let Some(answering) = latest.as_ref().filter(|seek| seek.answers(start.from_ms)) {
            return Some(answering.clone());
        }
        let (prober, seek_reads, file) = (self.prober.clone(), self.seek_reads.clone(), file.clone());
        let (seeking, seeks, background) =
            (self.seeking.clone(), extraction.seeks.count.clone(), self.background.clone());
        let before = latest.as_ref().map(|seek| seek.read.clone());
        let this_one = seeks.fetch_add(1, Ordering::Relaxed) + 1;
        let (at_ms, asked, path_name) = (start.from_ms, Instant::now(), file.path.display().to_string());
        let (hold, waiting) = (self.seek_wait, extraction.waiting.clone());
        let again = Arc::new(OnceLock::new());
        let read_again = again.clone();
        let read = async move {
            if let Some(before) = before {
                before.await;
            }
            if seeks.load(Ordering::Relaxed) != this_one {
                let _ = read_again.set(Instant::now());
                return None;
            }
            let media = match start.media {
                Some(media) => media,
                None => match waiting.first(|waits| prober.probe_found(&file, waits)).await {
                    Ok(media) => media,
                    Err(_) => {
                        let _ = read_again.set(Instant::now() + UNREAD_SEEK_KEPT);
                        return None;
                    }
                },
            };
            if !is_matroska(&media) {
                return None;
            }
            let turn = waiting.first(|waits| seek_reads.take(&file.drive, waits)).await.ok()?;
            if seeks.load(Ordering::Relaxed) != this_one {
                let _ = read_again.set(Instant::now());
                return None;
            }
            let seeking = Seeking::new(seeking);
            // A player waits for these: background work makes way.
            let _reading = background.as_ref().map(|background| background.subtitles());
            let mut read = tokio::task::spawn_blocking(move || {
                let _turn = turn;
                window_through_cues(&file.path, &media, index, at_ms)
            });
            // One whose drive doesn't answer holds up other tracks no longer
            // than a read may take.
            let in_time = tokio::time::timeout(hold, &mut read).await;
            drop(seeking);
            let read = match in_time {
                Ok(read) => read,
                Err(_) => read.await,
            };
            match read.ok()? {
                Ok(window) => {
                    let took = asked.elapsed().as_millis();
                    tracing::debug!("picture subtitles of {path_name} at {at_ms} ms read in {took} ms");
                    Some(Arc::new(window))
                }
                Err((reason, read_failed)) => {
                    tracing::debug!("picture subtitles of {path_name} at {at_ms} ms not read: {reason}");
                    if reason == matroska::TOOK_TOO_LONG {
                        let _ = read_again.set(Instant::now());
                    } else if read_failed {
                        let _ = read_again.set(Instant::now() + UNREAD_SEEK_KEPT);
                    }
                    None
                }
            }
        }
        .boxed()
        .shared();
        let seek = Seek { at_ms, read, again };
        *latest = Some(seek.clone());
        // Read on its own: a player that goes away asks again.
        let (this, track, reading) = (self.clone(), track.to_owned(), seek.clone());
        tokio::spawn(async move {
            if let Some(read) = reading.read.clone().await {
                this.keep_seek(&track, &reading, &read).await;
            }
        });
        Some(seek)
    }

    /// Picture track `track` copied into `{track}.mks` in the cache: through
    /// the Cues of a Matroska file that lists its blocks (from around
    /// `start` first, into `read` as it goes), else by FFmpeg (`by_ffmpeg` is
    /// set then). What isn't wanted at once waits for playbacks starting:
    /// they read the same disk or share.
    async fn extract_pictures(
        &self,
        file: &Found,
        track: &str,
        stream: Option<i64>,
        start: PictureStart,
        read: &PictureRead,
        by_ffmpeg: &mut bool,
    ) -> ApiResult<()> {
        let target = self.subs_dir.join(format!("{track}.mks"));
        if cached_mks(&target).await.is_some() {
            return Ok(());
        }
        // What an earlier run left (the transcoder stopped): not this one's.
        let window = self.subs_dir.join(window_name(track));
        for left in [&window, &self.subs_dir.join(format!("{track}.mks.part"))] {
            let _ = tokio::fs::remove_file(left).await;
        }
        if let Some(index) = stream {
            let media = match start.media {
                Some(media) => media,
                None => {
                    let probed = read.waiting.first(|waits| self.prober.probe_found(file, waits)).await;
                    probed.map_err(probe_error)?
                }
            };
            let picture = media
                .streams
                .iter()
                .any(|s| s.index == index && s.kind == StreamKind::Subtitle && !s.is_text_subtitle());
            if !picture {
                return Err(ApiError::BadRequest(format!("stream {index} is not a picture subtitle track")));
            }
            if self.pictures_through_cues(file, track, &media, index, start.from_ms, read, &target).await? {
                return Ok(());
            }
        }
        *by_ffmpeg = true;
        if let Some(err) = self.failed_pass(&failed_pictures(track)) {
            return Err(err.again());
        }
        if let Some(background) = &self.background {
            background.wait_for_starts().await;
        }
        self.pictures_through_ffmpeg(file, track, stream, &read.waiting, &target).await?;
        // A window a failed read through the Cues left stood in till now, and
        // does until a copy comes past it ([`Extractor::keep_windows`]).
        let _ = tokio::fs::remove_file(&window).await;
        Ok(())
    }

    /// Picture track `index` of a Matroska file read through its Cues (from
    /// around `from_ms` first, written whole to its window, then `first`
    /// set; each stretch into `so_far` as it is read) and written to
    /// `target`: whether the file allowed it (else FFmpeg has to read it).
    #[allow(clippy::too_many_arguments)]
    async fn pictures_through_cues(
        &self,
        file: &Found,
        track: &str,
        media: &Arc<MediaInfo>,
        index: i64,
        from_ms: i64,
        read: &PictureRead,
        target: &Path,
    ) -> ApiResult<bool> {
        if !is_matroska(media) || self.left_to_ffmpeg(track) {
            return Ok(false);
        }
        let (cue_reads, drive) = (self.cue_reads.clone(), file.drive.clone());
        let waiting = read.waiting.clone();
        let turn = waiting.first(|waits| cue_reads.take(&drive, waits)).await.map_err(closed)?;
        // A player waits for these: background work makes way.
        let reading = self.background.as_ref().map(|background| background.subtitles());
        let window = self.subs_dir.join(window_name(track));
        let (path, media, target, first) = (file.path.clone(), media.clone(), target.to_owned(), read.first.clone());
        let time = picture_read_timeout(file);
        let (so_far, around_read) = (read.so_far.clone(), read.first.clone());
        let (background, runtime, seeking) =
            (self.background.clone(), tokio::runtime::Handle::current(), self.seeking.clone());
        let (read, read_failed) = tokio::task::spawn_blocking(move || {
            // Its turn let go of whenever it waits, and taken again after:
            // another track's first blocks, and text tracks, needn't wait for
            // this one's rest (minutes for a remux on a busy NAS).
            let turn = Mutex::new(Some(turn));
            // What a player waits for, which may read the same disks: a
            // playback starting, the pictures at a player's seek.
            let busy = || *seeking.borrow() > 0 || background.as_ref().is_some_and(|b| b.starting());
            // Its turn let go of until that is over and the turn comes back:
            // one that starts while it waits for the turn goes first too, the
            // turn given back. How long it waited.
            let wait = || {
                let started = Instant::now();
                drop(turn.lock().take());
                let mut seeking = seeking.subscribe();
                runtime.block_on(async {
                    loop {
                        if let Some(background) = &background {
                            background.wait_for_starts().await;
                        }
                        let _ = seeking.wait_for(|reads| *reads == 0).await;
                        let again = waiting.first(|waits| cue_reads.take(&drive, waits)).await.ok();
                        if !busy() {
                            *turn.lock() = again;
                            break;
                        }
                    }
                });
                started.elapsed()
            };
            let first_written = || {
                first.store(true, Ordering::Release);
                wait()
            };
            // Read by read too, within a stretch.
            let gate = Mutex::new(());
            let aside = |budget: &matroska::Budget| step_aside(&gate, busy, wait, budget);
            let budget = matroska::Budget::new(PICTURE_READ_BYTES, time);
            let written = write_through_cues(
                &path,
                &media,
                index,
                from_ms,
                &so_far,
                &window,
                &target,
                &budget,
                first_written,
                wait,
                &aside,
            );
            (written, budget.read_failed())
        })
        .await
        .unwrap_or_else(|e| (Err(format!("the read through the cues failed: {e}")), false));
        drop(reading);
        match read {
            Ok(()) => Ok(true),
            Err(reason) => {
                // It starts a pass over the whole file: minutes for a big one
                // on a network share.
                tracing::info!("picture subtitles of {} are copied by ffmpeg: {reason}", file.path.display());
                // A read that got the blocks around the player read through
                // these Cues (a busy disk most often runs it out of time):
                // reads at seeks go on while FFmpeg copies the track.
                if !read_failed && !around_read.load(Ordering::Acquire) {
                    self.not_through_cues(track.to_owned(), &reason);
                }
                Ok(false)
            }
        }
    }

    /// A picture track copied by FFmpeg, which reads the whole file: a pass,
    /// which waits for its turn. Written cluster by cluster to
    /// `{track}.mks.part` ([`Extractor::subtitle_matroska_so_far`] reads it
    /// meanwhile), renamed to `target` once whole. Written to a file, not a
    /// pipe, so the Matroska has its Cues and duration and players can seek
    /// in it. Only subtitles come out: any other track leaves FFmpeg nothing
    /// to write, and it fails.
    async fn pictures_through_ffmpeg(
        &self,
        file: &Found,
        track: &str,
        stream: Option<i64>,
        waiting: &Waiting,
        target: &Path,
    ) -> ApiResult<()> {
        let path = file.path.as_path();
        let map = match stream {
            Some(index) => format!("0:{index}"),
            None => "0:s:0".to_owned(),
        };
        let part = self.subs_dir.join(format!("{track}.mks.part"));
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error"])
            .args(input_options(path))
            .arg("-i")
            .arg(input_arg(path))
            .args(["-map", &map, "-vn", "-an", "-dn", "-c", "copy", "-flush_packets", "1", "-f", "matroska", "-y"])
            // Stopped just past the most that is kept.
            .args(["-fs", &(MAX_EXTRACTED + 1).to_string()])
            .arg(input_arg(&part));
        // A window a failed read through the Cues left is served meanwhile.
        let window = self.subs_dir.join(window_name(track));
        let pass = async {
            let turn = waiting.first(|waits| self.passes.take(&file.drive, waits));
            let _turn = turn.await.map_err(closed)?;
            run_capture(cmd, self.whole_file_time(file)).await
        };
        let pass = kept_fresh(pass, self.keep_fresh, || mark_written(&[&window]));
        for read in self.read_whole(file, waiting, &[(part, target.to_owned())], pass).await? {
            self.keep_or_remember(file, &failed_pictures(track), read?).await?;
        }
        Ok(())
    }

    /// The Matroska codec ID of a picture track, for a file with no block
    /// yet: the probe's (cached), a subtitle file's by its extension; PGS
    /// when neither says.
    async fn picture_codec(&self, file: &Found, stream: Option<i64>, waits: Waits) -> &'static str {
        let codec = match stream {
            Some(index) => match self.prober.probe_found(file, waits).await {
                Ok(media) => {
                    media.streams.iter().find(|s| s.index == index).and_then(|s| matroska::picture_codec_id(&s.codec))
                }
                Err(_) => None,
            },
            None => {
                let ext = file.path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                matches!(ext.as_str(), "idx" | "sub").then_some("S_VOBSUB")
            }
        };
        codec.unwrap_or("S_HDMV/PGS")
    }

    /// An embedded text track's WebVTT as far as it has been pulled out of the
    /// file, and whether that is all of it, after `wait` at most: the track's
    /// extraction (started now, unless it is under way) runs on its own, past
    /// this request. A Matroska file whose Cues list the track's blocks is
    /// read whole by then, as a rule. Otherwise FFmpeg reads the whole file
    /// (minutes for a big one on a network share): once it does, the cues it
    /// has found come at once, and players ask again for those found since.
    pub async fn subtitle_so_far(
        self: &Arc<Self>,
        path: &str,
        index: i64,
        wait: Duration,
        waits: Waits,
    ) -> ApiResult<(String, bool)> {
        let file = self.prober.media(path, waits).await?;
        let track = format!("{}_{index}", file.key);
        let target = self.subs_dir.join(vtt_name(&track));
        if let Some(text) = cached_vtt(&target).await {
            return Ok((text, true));
        }
        self.recall(&file, &track, false).await;
        let extraction = self.extraction(&file, index, waits);
        if !extraction.told.load(Ordering::Relaxed)
            && let Ok(done) = tokio::time::timeout(wait, extraction.done()).await
        {
            return match done {
                Ok(text) => Ok((text, true)),
                Err(err) => match self.unkept_text(&track).await {
                    Some((text, all)) => Ok((if all { text } else { whole_cues(&text) }, all)),
                    None => Err(err),
                },
            };
        }
        // Still under way: the cues FFmpeg has found, when it is reading the file.
        let part = self.subs_dir.join(format!("{track}.vtt.part"));
        let found = vtt_at(part).await;
        // Finished (and renamed) meanwhile, or not started yet.
        if found.is_none()
            && let Some(text) = cached_vtt(&target).await
        {
            return Ok((text, true));
        }
        // Or those a pass before this one found, until this one has more.
        let before = self.unkept_text(&track).await.map(|(text, _)| text);
        let most = [found, before].into_iter().flatten().max_by_key(String::len);
        Ok((whole_cues(&most.unwrap_or_default()), false))
    }

    async fn convert_file(self: &Arc<Self>, file: &Found, waits: Waits) -> ApiResult<String> {
        // Not `_file.vtt`: earlier versions wrote those in place, so a crash
        // or a full disk may have left them truncated.
        let track = format!("{}_sidecar", file.key);
        if let Some(text) = cached_vtt(&self.subs_dir.join(vtt_name(&track))).await {
            return Ok(text);
        }
        if let Some(cut) = self.kept_short(&track).await
            && let Some(text) = vtt_at(cut.path.clone()).await
        {
            // Read again for the next request: a damaged spot may take a minute to
            // fail. By that one alone.
            if cut.is_due() && crate::util::mark_written_ago(&cut.path, DUE_SOON).is_ok() {
                let (this, file) = (self.clone(), file.clone());
                tokio::spawn(async move {
                    if let Err(err) = this.read_subtitle_file(&file, Waits::Background, &track).await {
                        this.not_read_again(&track, &err).await;
                        tracing::debug!("{} not read again: {err:?}", file.path.display());
                    }
                });
            }
            return Ok(text);
        }
        self.read_subtitle_file(file, waits, &track).await
    }

    /// [`Self::convert_file`]'s read, kept as `track`.
    async fn read_subtitle_file(&self, file: &Found, waits: Waits, track: &str) -> ApiResult<String> {
        let (path, size) = (&file.path, file.len);
        if size > MAX_SUBTITLE_FILE {
            return Err(ApiError::BadRequest(format!(
                "the subtitle file is {} MB: text subtitles take {} MB at most",
                size >> 20,
                MAX_SUBTITLE_FILE >> 20
            )));
        }
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let head = if ext == "vtt" {
            // Its size may have grown since: no more than that is read.
            match String::from_utf8(
                self.small_read(file, waits, FILE_LOOK, |path| first_bytes(path, MAX_SUBTITLE_FILE)).await?,
            ) {
                Ok(text) => {
                    let text = text.trim_start_matches('\u{feff}').to_owned();
                    return Ok(if text.starts_with("WEBVTT") { text } else { format!("WEBVTT\n\n{text}") });
                }
                Err(err) => {
                    let mut raw = err.into_bytes();
                    raw.truncate(CHARSET_SAMPLE as usize);
                    raw
                }
            }
        } else {
            self.small_read(file, waits, FILE_LOOK, |path| first_bytes(path, CHARSET_SAMPLE)).await?
        };
        let charset = guess_charset(&head);
        let subrip = ext == "srt";
        let convert = async |codec: &str| {
            let mut cmd = self.ff.command();
            cmd.args(["-loglevel", "error"]);
            if let Some(charset) = charset {
                cmd.args(["-sub_charenc", charset]);
            }
            cmd.args(MEDIA_INPUT_OPTIONS).arg("-i").arg(input_arg(path)).args(["-map", "0:s:0"]);
            cmd.args(text_output(codec)).arg("pipe:1");
            let run = async {
                let _turn = self.limiter.take(&file.drive, waits).await.map_err(closed)?;
                run_capture(cmd, Duration::from_secs(60)).await
            };
            let (out, log) = self.prober.unless_unread(file, &Waiting::new(waits), run).await?;
            if out.is_empty() {
                return Err(ApiError::Failed("subtitle conversion produced no output".into()));
            }
            let from = if subrip { TextCodec::Subrip } else { TextCodec::Ass };
            let converted = tokio::task::spawn_blocking(move || as_vtt_of(from, out));
            let text = converted.await.map_err(|err| ApiError::Internal(err.into()))?;
            Ok((text.ok_or_else(|| ApiError::Failed("the subtitles are too long".into()))?, log))
        };
        // FFmpeg's WebVTT leaves out where a SubRip file puts a line: a script keeps it.
        let placed = subrip && says_places(&head);
        let (mut text, mut log) = convert(if placed { "ass" } else { &ext }).await?;
        if text.contains(SCRIPT_ENDED) {
            (text, log) = convert("webvtt").await?;
        }
        // It is small, and asked for once: read again then, until it is kept.
        if !read_to_the_end(path, log.as_deref()) {
            let part = self.subs_dir.join(format!("{track}.{}.part", uuid::Uuid::new_v4().simple()));
            let read = WholeTrack { path: part, whole: false, kept: false };
            let times = self.count_cut(track);
            if tokio::fs::write(&read.path, &text).await.is_ok()
                && let Some(cut) = self.keep_cut_short(file, track, &read, times).await
            {
                return Ok(vtt_at(cut.path.clone()).await.unwrap_or(text));
            }
            return Ok(text);
        }
        self.is_whole(track).await;
        // Cached whole or not at all: a half-written file would keep being served.
        let cached = self.subs_dir.join(vtt_name(track));
        let data = text.clone().into_bytes();
        let write = tokio::task::spawn_blocking(move || write_atomically(&cached, &data)).await;
        if let Ok(Err(err)) = write {
            tracing::debug!("could not cache converted subtitles of {}: {err}", path.display());
        }
        Ok(text)
    }

    /// An embedded text track, whole: see [`Extractor::extract`]. Where a read
    /// error cut it short, what was read of it, and `false`: not where the latest
    /// pass failed otherwise, though one before it left some.
    async fn embedded(self: &Arc<Self>, file: &Found, index: i64, waits: Waits) -> ApiResult<(String, bool)> {
        let track = format!("{}_{index}", file.key);
        if let Some(text) = cached_vtt(&self.subs_dir.join(vtt_name(&track))).await {
            return Ok((text, true));
        }
        self.recall(file, &track, true).await;
        let err = match self.extraction(file, index, waits).done().await {
            Ok(text) => return Ok((text, true)),
            Err(err) => err,
        };
        let Some((read, _)) = self.unkept(&track) else { return Err(err) };
        let whole = read.whole;
        if !whole && err.code() != "unread" {
            return Err(err);
        }
        vtt_at(read.path.clone()).await.map(|text| (text, whole)).ok_or(err)
    }

    /// The extraction of text track `index` of a file version under
    /// way, or one started now. It runs on its own, to the cache: requests
    /// waiting for it may go away. `waits` says who this one is for: once a
    /// player waits, it has a player's turns. A track whose pass over the file
    /// failed lately has that failure for an answer.
    fn extraction(self: &Arc<Self>, file: &Found, index: i64, waits: Waits) -> Extraction<Arc<String>> {
        let track = format!("{}_{index}", file.key);
        let (file, entry) = (file.clone(), track.clone());
        let extract = move |this: Arc<Self>, waiting: Waiting, by_ffmpeg: Arc<AtomicBool>| async move {
            // Another track's pass says nothing of this one's Cues.
            if let Some(err) = this.failed_pass(&entry)
                && (this.left_to_ffmpeg(&entry) || !this.failed_beside(&entry))
            {
                return Err(err);
            }
            Metrics::inc(&this.metrics.subtitle_extractions);
            let result = this.extract(&file, index, &waiting, &by_ffmpeg).await.map(Arc::new).map_err(Arc::new);
            if let Err(err) = &result
                && by_ffmpeg.load(Ordering::Relaxed)
            {
                this.pass_failed(&entry, err).await;
            }
            if result.is_ok() {
                this.is_whole(&entry).await;
            }
            result
        };
        self.going_on(&self.extractions, track, |waiting| waiting.join(waits), extract).0
    }

    /// The extraction of `track` among those `under_way`, or one started now
    /// with `extract`. It runs on its own: what asks for it may go away. `join`
    /// says who asks, before the extraction can be over.
    fn going_on<T, J, F>(
        self: &Arc<Self>,
        under_way: &UnderWay<T>,
        track: String,
        join: impl FnOnce(&Waiting) -> J,
        extract: impl FnOnce(Arc<Self>, Waiting, Arc<AtomicBool>) -> F,
    ) -> (Extraction<T>, J)
    where
        T: Clone + Send + Sync + 'static,
        F: Future<Output = Result<T, Arc<ApiError>>> + Send + 'static,
    {
        let mut extractions = under_way.lock();
        if let Some(running) = extractions.get(&track) {
            return (running.clone(), join(&running.waiting));
        }
        let id = self.next_extraction.fetch_add(1, Ordering::Relaxed);
        let (told, waiting) = (Arc::<AtomicBool>::default(), Waiting::default());
        let joined = join(&waiting);
        let (forget, name) = (under_way.clone(), track.clone());
        let extracting = extract(self.clone(), waiting.clone(), told.clone());
        let task = tokio::spawn(async move {
            // Made here: a runtime that is stopping drops the task as it is
            // spawned, under the lock this takes. It goes once what is to be
            // remembered of the extraction is: no request in between starts
            // another.
            let _over = Forget { under_way: forget, track: name, id };
            extracting.await
        });
        let result = async move { task.await.unwrap_or_else(|err| Err(Arc::new(ApiError::Internal(err.into())))) };
        let extraction = Extraction { id, told, waiting, result: result.boxed().shared() };
        extractions.insert(track, extraction.clone());
        (extraction, joined)
    }

    /// Why the latest pass over a whole file for `track` failed, when it did
    /// lately.
    fn failed_pass(&self, track: &str) -> Option<Arc<ApiError>> {
        let failed = self.failed_passes.lock();
        failed.iter().find(|pass| pass.track == track && pass.is_held()).map(|pass| pass.err.clone())
    }

    /// Whether the latest failed pass for `track` was only ever another's.
    fn failed_beside(&self, track: &str) -> bool {
        self.failed_passes.lock().iter().any(|pass| pass.track == track && !pass.asked)
    }

    /// Remembers that the pass for `track`, which was asked for, failed with `err`.
    async fn pass_failed(&self, track: &str, err: &Arc<ApiError>) {
        // One read whole that couldn't be kept says the file reads.
        if !self.unkept(track).is_some_and(|(read, _)| read.whole) {
            self.not_read_again(track, err).await;
        }
        self.remember_failed_pass(track, err.clone(), None);
    }

    /// A read for `track` gave nothing, as `err` says. Where the track is kept as
    /// far as it goes, one that ran its course counts as the latest: the next would
    /// come to the same. A file that can't be read at all now is tried again sooner.
    async fn not_read_again(&self, track: &str, err: &ApiError) {
        let Some(cut) = self.kept_short(track).await else { return };
        let age = match err {
            ApiError::Timeout(_) | ApiError::Failed(_) => Duration::ZERO,
            ApiError::Internal(_) if cut.is_due() => DUE_SOON,
            _ => return,
        };
        let _ = crate::util::mark_written_ago(&cut.path, age);
    }

    /// Why a pass for `track` failed, and what it `read` of it all the same, with how
    /// long no other pass is run. Without, for the track asked for: a pass that said
    /// so as it ended ([`Self::keep_or_remember`]) stands.
    fn remember_failed_pass(&self, track: &str, err: Arc<ApiError>, read: Option<(WholeTrack, Duration)>) {
        let mut failed = self.failed_passes.lock();
        let before = failed.iter().position(|pass| pass.track == track);
        if let Some(at) = before
            && read.is_none()
            && failed[at].is_held()
        {
            failed[at].asked = true;
            return;
        }
        let asked = read.is_none();
        let before = before.and_then(|at| failed.remove(at));
        let (before, windows) = before.map_or((None, Vec::new()), |pass| (pass.read, pass.windows));
        let (read, held) = match read {
            Some((read, held)) => (Some(Arc::new(read)), held),
            None => (None, failure_kept(&err)),
        };
        tracing::debug!("subtitle track {track}: its pass failed, said for {} s", held.as_secs());
        // The most that was read: the next pass may be cut short sooner.
        let read = match (read, before) {
            (Some(read), Some(before)) if before.is_more_than(&read) => Some(before),
            (read, before) => read.or(before),
        };
        add_failed_pass(&mut failed, FailedPass { read, windows, asked, ..FailedPass::new(track, held, err) });
    }

    /// Whether what a pass `read` of `track` is in the cache now. If not, it is
    /// set aside for who asks for the track, or kept as far as it goes
    /// ([`Self::keep_cut_short`]), and the error says why.
    async fn keep_or_remember(&self, file: &Found, track: &str, mut read: WholeTrack) -> ApiResult<()> {
        if read.kept {
            self.is_whole(track).await;
            return Ok(());
        }
        // Out of the way of the next pass, which writes to the same file.
        let aside = self.subs_dir.join(format!("{track}.{}.part", uuid::Uuid::new_v4().simple()));
        if std::fs::rename(&read.path, &aside).is_ok() {
            read.path = aside;
        }
        let (err, read) = if read.whole {
            (ApiError::Failed("the subtitles can't be kept".into()), (read, FAILED_PASS_KEPT))
        } else {
            let times = self.count_cut(track);
            let before = self.unkept(track).map(|(before, _)| before).filter(|before| before.is_more_than(&read));
            let most = before.as_deref().unwrap_or(&read);
            // One read whole before that couldn't be kept is served.
            let cut = if most.whole { None } else { self.keep_cut_short(file, track, most, times).await };
            let read = cut.map_or((read, held_after(times)), |cut| (cut, CUT_SHORT_KEPT));
            (was_cut_short(file), read)
        };
        let err = Arc::new(err);
        self.remember_failed_pass(track, err.clone(), Some(read));
        Err(err.again())
    }

    /// Counts a read error that cut `track` short: how many have. One that comes
    /// sooner after the last than a pass would is taken for the same trouble, as a
    /// share's would soon use up every try.
    fn count_cut(&self, track: &str) -> u32 {
        let mut cuts = self.cuts.lock();
        // That many: it is the storage that fails, not those files.
        if cuts.len() >= FAILED_PASSES_KEPT && !cuts.contains_key(track) {
            cuts.clear();
        }
        let now = Instant::now();
        let cuts = cuts.entry(track.to_owned()).or_insert(Cuts { times: 0, until: now });
        if now >= cuts.until {
            cuts.times += 1;
            cuts.until = now + held_after(cuts.times);
        }
        cuts.times
    }

    /// Where `track` is kept as far as it goes, where read errors cut it short.
    fn cut_path(&self, track: &str) -> PathBuf {
        let name = if track.ends_with(".mks") { track.to_owned() } else { vtt_name(track) };
        self.subs_dir.join(format!("{name}{CUT}"))
    }

    /// What is kept of `track` as far as it goes, if anything is.
    async fn kept_short(&self, track: &str) -> Option<CutShort> {
        let path = self.cut_path(track);
        let read = tokio::fs::metadata(&path).await.ok()?.modified().ok();
        // Later than now, the clock was wrong then.
        let age = read.and_then(|read| read.elapsed().ok()).unwrap_or(CUT_SHORT_KEPT);
        Some(CutShort { path, age })
    }

    /// Keeps what was `read` of `track`, which read errors cut short so many
    /// `times`, as far as it goes: after [`CUT_SHORT_TRIES`], or where some is kept
    /// already. The one that has more stays, which is the answer.
    async fn keep_cut_short(&self, file: &Found, track: &str, read: &WholeTrack, times: u32) -> Option<WholeTrack> {
        let cut = WholeTrack::cut_short(self.cut_path(track));
        if times <= CUT_SHORT_TRIES && tokio::fs::metadata(&cut.path).await.is_err() {
            return None;
        }
        if read.is_more_than(&cut) {
            // Nothing a player could be given.
            if is_pictures(track) && readable_mks(&read.path).await.is_none() {
                return None;
            }
            let tmp = self.subs_dir.join(format!("{}.cut.tmp", uuid::Uuid::new_v4().simple()));
            let written = async {
                tokio::fs::copy(&read.path, &tmp).await?;
                flush(&tmp).await?;
                tokio::fs::rename(&tmp, &cut.path).await
            };
            if let Err(err) = written.await {
                let _ = tokio::fs::remove_file(&tmp).await;
                tracing::debug!("the subtitles of {} not kept as far as they go: {err}", file.path.display());
                return None;
            }
            tracing::warn!("{} can't be read on, again: its subtitles are kept as far as they go", file.path.display());
        }
        // Its time says when the file was read for it last.
        crate::util::mark_written(&cut.path).ok().map(|()| cut)
    }

    /// `track` was read whole: nothing has to stand in for it.
    async fn is_whole(&self, track: &str) {
        self.failed_passes.lock().retain(|pass| pass.track != track);
        self.cuts.lock().remove(track);
        let _ = tokio::fs::remove_file(self.cut_path(track)).await;
    }

    /// Has what is kept of `track` as far as it goes stand for its latest pass, also
    /// after a restart, until the file is to be read for it again. For who needs the
    /// `whole` of it (a download), that is as soon as after any pass that failed. If
    /// that pass fails some other way, it is what stands for as long as any does.
    async fn recall(&self, file: &Found, track: &str, whole: bool) {
        let looked = Instant::now();
        let cut = self.kept_short(track).await;
        let is_known = |failed: &VecDeque<FailedPass>| failed.iter().any(|pass| pass.track == track);
        if let Some(cut) = &cut
            && !is_known(&self.failed_passes.lock())
        {
            let copy = if is_pictures(track) { readable_mks(&cut.path).await } else { None };
            let read = Some(Arc::new(WholeTrack::cut_short(cut.path.clone())));
            let mut failed = self.failed_passes.lock();
            if !is_known(&failed) {
                let pass = FailedPass::new(track, CUT_SHORT_KEPT, Arc::new(was_cut_short(file)));
                let copied_ms = copy.and_then(|(_, copied_ms)| copied_ms);
                add_failed_pass(&mut failed, FailedPass { at: looked, read, copied_ms, ..pass });
            }
        }
        let mut failed = self.failed_passes.lock();
        // One that ended since is as it says.
        let Some(at) = failed.iter().position(|pass| pass.track == track && pass.at <= looked) else { return };
        let pass = &mut failed[at];
        // Not one let go of below, whose track may be being read for.
        let is_over = !pass.held.is_zero() && !pass.is_held();
        if is_over
            && let Some(cut) = &cut
            && pass.read.as_ref().is_some_and(|read| read.path == cut.path)
        {
            (pass.at, pass.held) = (looked, CUT_SHORT_KEPT);
        }
        if pass.held != CUT_SHORT_KEPT {
            return;
        }
        match cut {
            // Gone from the cache.
            None => {
                failed.remove(at);
            }
            Some(cut) if cut.is_due() || (whole && cut.age >= FAILED_PASS_KEPT) => pass.held = Duration::ZERO,
            Some(_) => {}
        }
    }

    /// The file `key` was read to its end: the tracks of it that are kept as far as
    /// they go are read again when they are next asked for.
    async fn reads_again(&self, key: &str) {
        let (subs_dir, of_file) = (self.subs_dir.clone(), format!("{key}_"));
        let due = move || {
            let Ok(kept) = std::fs::read_dir(subs_dir) else { return };
            for file in kept.flatten() {
                let name = file.file_name();
                if name.to_str().is_some_and(|name| name.starts_with(&of_file) && name.ends_with(CUT)) {
                    let _ = crate::util::mark_written_ago(&file.path(), CUT_SHORT_KEPT);
                }
            }
        };
        let _ = tokio::task::spawn_blocking(due).await;
    }

    /// The reads at players elsewhere that the latest failed pass for `track` has.
    fn failed_seeks(&self, track: &str) -> Option<Seeks> {
        self.failed_passes.lock().iter().find(|pass| pass.track == track).map(|pass| pass.seeks.clone())
    }

    /// What passes read of `track` that couldn't be kept, and whether no more is
    /// to be had for now.
    fn unkept(&self, track: &str) -> Option<(Arc<WholeTrack>, bool)> {
        let failed = self.failed_passes.lock();
        let pass = failed.iter().find(|pass| pass.track == track)?;
        Some((pass.read.clone()?, pass.is_last_for_now()))
    }

    /// Sets aside the blocks of picture track `track` that reads through the Cues
    /// got around players, as its pass failed: those from `from_ms` that its own
    /// read left, and those of the latest `seek`, waited for if it is under way.
    /// Not where the pass copied as much.
    async fn keep_windows(&self, track: &str, from_ms: i64, seek: Option<Seek>) {
        let key = failed_pictures(track);
        let copied_ms = match self.unkept(&key) {
            Some((copy, _)) if copy.whole => Some(i64::MAX),
            Some((copy, _)) => readable_mks(&copy.path).await.and_then(|(_, until_ms)| until_ms),
            None => None,
        };
        if let Some(pass) = self.failed_passes.lock().iter_mut().find(|pass| pass.track == key) {
            pass.copied_ms = copied_ms;
        }
        let window = self.subs_dir.join(window_name(track));
        let own = is_there(&window).await.then(|| self.window_aside(track, from_ms, AROUND_START));
        if let Some(seek) = seek
            && let Ok(Some(read)) = tokio::time::timeout(self.seek_wait, seek.read.clone()).await
        {
            self.keep_seek(track, &seek, &read).await;
        }
        // Known before its own is there: an answer looks for that where it was
        // first.
        if let Some(pass) = self.failed_passes.lock().iter_mut().find(|pass| pass.track == key) {
            pass.add_windows(own.clone());
        }
        if let Some(own) = own {
            let _ = tokio::fs::rename(&window, &own.file.path).await;
        }
    }

    /// Where the blocks of picture track `track` `around` a player at `at_ms` are
    /// set aside.
    fn window_aside(&self, track: &str, at_ms: i64, (before, after): (i64, i64)) -> Arc<Window> {
        let path = self.subs_dir.join(format!("{track}.{}.window.part", uuid::Uuid::new_v4().simple()));
        let file = WholeTrack { path, whole: false, kept: false };
        Arc::new(Window { file, from_ms: at_ms.saturating_sub(before), until_ms: at_ms.saturating_add(after) })
    }

    /// Sets aside the blocks `read` at a player elsewhere (`seek`) with what failed
    /// passes over picture track `track` left. They are let go of in memory: the
    /// passes are remembered for long.
    async fn keep_seek(&self, track: &str, seek: &Seek, read: &[u8]) {
        let key = failed_pictures(track);
        if self.failed_seeks(&key).is_none() {
            return;
        }
        let window = self.window_aside(track, seek.at_ms, AROUND_SEEK);
        if tokio::fs::write(&window.file.path, read).await.is_err() {
            return;
        }
        if let Some(pass) = self.failed_passes.lock().iter_mut().find(|pass| pass.track == key) {
            pass.add_windows([window]);
            pass.seeks.latest.lock().take_if(|latest| latest.read.ptr_eq(&seek.read));
        }
    }

    /// The blocks around a player at `at_ms` that failed passes over picture track
    /// `track` left, where they are all it needs.
    async fn kept_around(&self, track: &str, at_ms: i64) -> Option<Vec<u8>> {
        let mut windows = {
            let failed = self.failed_passes.lock();
            let pass = failed.iter().find(|pass| pass.track == failed_pictures(track))?;
            pass.windows.iter().filter(|window| window.is_around(at_ms)).cloned().collect::<Vec<_>>()
        };
        windows.sort_by_key(|window| std::cmp::Reverse(window.until_ms));
        // One may be gone from the disk, as what is set aside is after some hours.
        for window in windows {
            if let Some(around) = read_window(&window.file.path).await {
                return Some(around);
            }
        }
        None
    }

    /// What [`Self::keep_windows`] left of picture track `track` for a player at
    /// `at_ms`.
    fn window_left(&self, track: &str, at_ms: i64) -> Option<Arc<Window>> {
        let key = failed_pictures(track);
        self.failed_passes.lock().iter().find(|pass| pass.track == key)?.window_around(at_ms)
    }

    /// What a player (`start`) is given of picture track `track` once its pass
    /// failed, and whether no more is to be had for now: what failed passes left,
    /// where that has the pictures around it, and else those, read through the Cues
    /// as they are beside an extraction ([`Extractor::seek`]). Where a track is read
    /// through them, the player asks on, whatever it is given: they have more
    /// elsewhere. `None` where nothing is to be had. A player that reads the track
    /// once (`rest`) has what was copied.
    async fn pictures_left(
        self: &Arc<Self>,
        extraction: &PictureExtraction,
        file: &Found,
        track: &str,
        stream: Option<i64>,
        start: PictureStart,
        rest: bool,
    ) -> Option<(Vec<u8>, bool)> {
        let (at_ms, waits) = (start.from_ms, start.waits);
        // None failed where the track's extraction did before its pass: there is no
        // such track, say.
        let (whole, copied) = {
            let failed = self.failed_passes.lock();
            let pass = failed.iter().find(|pass| pass.track == failed_pictures(track))?;
            (pass.copied_ms == Some(i64::MAX), pass.is_copied_around(at_ms))
        };
        let index = stream.filter(|_| start.asked && !rest && !whole && !self.left_to_ffmpeg(track));
        let Some(index) = index else { return self.unkept_pictures(track, at_ms, rest).await };
        let media = match start.media.clone() {
            Some(media) => Some(media),
            None => self.prober.probe_found(file, waits).await.ok(),
        };
        let Some(media) = media.filter(|media| is_matroska(media)) else {
            return self.unkept_pictures(track, at_ms, rest).await;
        };
        let left = async || self.unkept_pictures(track, at_ms, rest).await.map(|(left, _)| (left, false));
        if copied && let Some(left) = left().await {
            return Some(left);
        }
        if let Some(around) = self.kept_around(track, at_ms).await {
            return Some((around, false));
        }
        let latest = extraction.seeks.answering(at_ms);
        let start = PictureStart { media: Some(media), ..start };
        let Some(seek) = latest.or_else(|| self.seek(extraction, file, track, index, start)) else {
            return left().await;
        };
        let read = tokio::time::timeout(self.seek_wait, seek.read.clone()).await;
        if let Ok(Some(read)) = read {
            return Some((read.to_vec(), false));
        }
        match left().await {
            // Still being read, or to be read there again at once: the pictures may
            // come yet. One the file couldn't be read for has the pass's error.
            None if read.is_err() || seek.again.get().is_some_and(|again| *again <= Instant::now()) => {
                Some((mks::header_only(self.picture_codec(file, stream, waits).await), false))
            }
            left => left,
        }
    }

    /// What failed passes over picture track `track` left for a player at `at_ms`,
    /// and whether no more is to be had for now. A window says there is: the
    /// player asks on, for what was copied once it is elsewhere. One that reads
    /// the track once (`rest`) has that at once, where there is any, and so has one
    /// that is well within it: a window may begin after what still shows there.
    async fn unkept_pictures(&self, track: &str, at_ms: i64, rest: bool) -> Option<(Vec<u8>, bool)> {
        let key = failed_pictures(track);
        let (copy, copy_first, window, all) = {
            let failed = self.failed_passes.lock();
            let pass = failed.iter().find(|pass| pass.track == key)?;
            let copy_first = rest || pass.is_copied_around(at_ms);
            (pass.read.clone(), copy_first, pass.window_around(at_ms), pass.is_last_for_now())
        };
        let copied = async || Some((readable_mks(&copy.as_ref()?.path).await?.0, all));
        if copy_first && let Some(copied) = copied().await {
            return Some(copied);
        }
        if let Some(window) = window
            && let Some(around) = read_window(&window.file.path).await
        {
            return Some((around, false));
        }
        copied().await
    }

    /// [`Self::unkept`] of text track `track`, as WebVTT.
    async fn unkept_text(&self, track: &str) -> Option<(String, bool)> {
        let (read, all) = self.unkept(track)?;
        Some((vtt_at(read.path.clone()).await?, all))
    }

    /// Text track `index` of a file, cached: read through its Cues when they
    /// list its blocks (the track asked for alone: each read is a seek), and
    /// otherwise with every other text track of the file in a single pass of
    /// FFmpeg over it (`by_ffmpeg` is set then).
    async fn extract(&self, file: &Found, index: i64, waiting: &Waiting, by_ffmpeg: &AtomicBool) -> ApiResult<String> {
        // Made meanwhile: by an extraction just over, or another track's pass.
        if let Some(text) = cached_vtt(&self.subs_dir.join(vtt_name(&format!("{}_{index}", file.key)))).await {
            return Ok(text);
        }
        let media = self.text_track(file, index, waiting).await?;
        match self.through_cues(file, &media, index, waiting).await? {
            Some(text) => Ok(text),
            None => {
                by_ffmpeg.store(true, Ordering::Relaxed);
                self.through_ffmpeg(file, &media, index, waiting).await
            }
        }
    }

    /// Text track `index` of a file read through its Cues, and cached; `None`
    /// when the file doesn't allow that (FFmpeg has to read it then).
    async fn through_cues(
        &self,
        file: &Found,
        media: &Arc<MediaInfo>,
        index: i64,
        waiting: &Waiting,
    ) -> ApiResult<Option<String>> {
        let target = self.subs_dir.join(vtt_name(&format!("{}_{index}", file.key)));
        self.read_text(
            file,
            media,
            format!("{}_{index}", file.key),
            waiting,
            self.cue_read_time,
            move |path, media, budget| read_through_cues(path, media, index, &target, budget),
        )
        .await
    }

    /// What `read` makes of a text track of a file, reading it through its
    /// Cues within a budget, for `time` at most: `None` when the file doesn't
    /// allow that, which is remembered of `track`.
    async fn read_text<T: Send + 'static>(
        &self,
        file: &Found,
        media: &Arc<MediaInfo>,
        track: String,
        waiting: &Waiting,
        time: Duration,
        read: impl FnOnce(&Path, &MediaInfo, &matroska::Budget) -> Result<T, String> + Send + 'static,
    ) -> ApiResult<Option<T>> {
        // Only Matroska files have Cues, and a track they couldn't give isn't
        // tried again: no read waits for its turn for those.
        if !is_matroska(media) || self.left_to_ffmpeg(&track) {
            return Ok(None);
        }
        let turn = waiting.first(|waits| self.cue_reads.take(&file.drive, waits)).await.map_err(closed)?;
        // A player waits for these: background work makes way.
        let reading = self.background.as_ref().map(|background| background.subtitles());
        let (path, media) = (file.path.clone(), media.clone());
        let (read, read_failed) = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            let budget = matroska::Budget::new(CUE_READ_BYTES, time);
            (read(&path, &media, &budget), budget.read_failed())
        })
        .await
        .unwrap_or_else(|e| (Err(format!("the read through the cues failed: {e}")), false));
        drop(reading);
        match read {
            Ok(read) => Ok(Some(read)),
            Err(reason) => {
                tracing::debug!("subtitles of {} extracted by ffmpeg: {reason}", file.path.display());
                if !read_failed {
                    self.not_through_cues(track, &reason);
                }
                Ok(None)
            }
        }
    }

    /// Remembers that the Cues can't give `track`, for `reason`: for a while
    /// where the read ran out of time, else for good. Not for a read of the
    /// file that failed ([`matroska::Budget::read_failed`]): the next may go
    /// through, which spares a pass over the whole file.
    fn not_through_cues(&self, track: String, reason: &str) {
        let until = (reason == matroska::TOOK_TOO_LONG).then(|| tokio::time::Instant::now() + OUT_OF_TIME_KEPT);
        let mut unreadable = self.unreadable.lock();
        unreadable.retain(|(known, _)| *known != track);
        if unreadable.len() >= UNREADABLE_KEPT {
            unreadable.pop_front();
        }
        unreadable.push_back((track, until));
    }

    /// Whether FFmpeg extracts `track` without a try through the Cues, which
    /// lately couldn't give it ([`Extractor::not_through_cues`]).
    fn left_to_ffmpeg(&self, track: &str) -> bool {
        let unreadable = self.unreadable.lock();
        let left = unreadable.iter().find(|(known, _)| known == track);
        left.is_some_and(|(_, until)| until.is_none_or(|until| tokio::time::Instant::now() < until))
    }

    /// What `read`, which blocks, gives of `file`: off the async workers, on a
    /// turn of its drive's, and waited for `wait` at most.
    async fn small_read<T: Send + 'static>(
        &self,
        file: &Found,
        waits: Waits,
        wait: Duration,
        read: impl FnOnce(&Path) -> std::io::Result<T> + Send + 'static,
    ) -> ApiResult<T> {
        let path = file.path.clone();
        let read = bounded(self.small_reads.of(&file.drive, waits), wait, move || read(&path));
        match read.await.map_err(|err| ApiError::Internal(err.into()))? {
            Some(read) => Ok(read?),
            None => {
                let why = format!("no answer within {} seconds", wait.as_secs());
                Err(ApiError::Internal(Unread::because(&file.path, &why).into()))
            }
        }
    }

    /// Text track `index` of a file as FFmpeg extracts it, with every other
    /// text track of the file in the same pass over it.
    async fn through_ffmpeg(
        &self,
        file: &Found,
        media: &MediaInfo,
        index: i64,
        waiting: &Waiting,
    ) -> ApiResult<String> {
        let track = format!("{}_{index}", file.key);
        let target = self.subs_dir.join(vtt_name(&track));
        let entry = Lock::acquire(&self.file_locks, &file.key);
        // The pass that holds the lock is this track's too: it is for who
        // waits for any of those it reads.
        let all = &entry.held.waiting;
        let passed = async {
            let _guard = entry.held.lock.lock().await;
            if let Some(text) = cached_vtt(&target).await {
                return Ok(text);
            }
            // By another track's pass too, just over.
            let failed = || self.failed_pass(&track).map_or(Ok(()), |err| Err(err.again()));
            failed()?;
            let texts: Vec<&MediaStream> = media.streams.iter().filter(|s| s.is_text_subtitle()).collect();
            match self.extract_vtt(file, media, &texts, all).await {
                Err(err) if retry_alone(&err, texts.len()) => {
                    tracing::debug!("subtitles of {} extracted alone: {err:?}", file.path.display());
                    let alone: Vec<_> = texts.into_iter().filter(|s| s.index == index).collect();
                    self.extract_vtt(file, media, &alone, all).await?;
                }
                pass => pass?,
            }
            failed()?;
            Ok(tokio::fs::read_to_string(&target).await?)
        };
        waiting.sharing(all, passed).await
    }

    /// How long FFmpeg may take to read the whole of `file`.
    fn whole_file_time(&self, file: &Found) -> Duration {
        if crate::source::is_remote(&file.path) { REMOTE_PASS_TIME } else { (self.pass_time)(file.len) }
    }

    /// The media facts of a file (cached per file version), checking that
    /// stream `index` is a text track.
    async fn text_track(&self, file: &Found, index: i64, waiting: &Waiting) -> ApiResult<Arc<MediaInfo>> {
        let probed = waiting.first(|waits| self.prober.probe_found(file, waits)).await;
        let media = probed.map_err(probe_error)?;
        if !media.streams.iter().any(|s| s.index == index && s.is_text_subtitle()) {
            return Err(ApiError::BadRequest(format!("stream {index} is not a text subtitle track")));
        }
        Ok(media)
    }

    /// Each of the text tracks `streams` kept in the cache, or set aside where a
    /// read error cut them short.
    async fn extract_vtt(
        &self,
        file: &Found,
        media: &MediaInfo,
        streams: &[&MediaStream],
        waiting: &Waiting,
    ) -> ApiResult<()> {
        let (path, key) = (&file.path, &file.key);
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error", "-y"]).args(input_options(path)).arg("-i").arg(input_arg(path));
        let long = media.duration_ms.is_none_or(|ms| ms >= SCRIPT_ENDS_MS);
        let mut outputs = Vec::new();
        for stream in streams {
            let kept = self.subs_dir.join(vtt_name(&format!("{key}_{}", stream.index)));
            let part = self.subs_dir.join(format!("{key}_{}.vtt.part", stream.index));
            // Each cue is written as soon as it is read, for `subtitle_so_far`.
            cmd.args(["-map", &format!("0:{}", stream.index), "-flush_packets", "1"]);
            cmd.args(text_output(if long { "webvtt" } else { &stream.codec }));
            // Stopped just past the most that is kept.
            cmd.args(["-fs", &(MAX_EXTRACTED + 1).to_string()]).arg(&part);
            outputs.push((part, kept));
        }
        let pass = async {
            let turn = waiting.first(|waits| self.passes.take(&file.drive, waits));
            let _turn = turn.await.map_err(closed)?;
            run_capture(cmd, self.whole_file_time(file)).await
        };
        let read = self.read_whole(file, waiting, &outputs, pass).await?;
        for (stream, read) in streams.iter().zip(read) {
            // Said to who asks for the track, as one too big is.
            let Ok(read) = read else { continue };
            let _ = self.keep_or_remember(file, &format!("{key}_{}", stream.index), read).await;
        }
        Ok(())
    }

    /// What FFmpeg's `run` over the whole of `file` wrote: each of `outputs`, a
    /// temporary of its own and what it is kept in the cache as, which is only
    /// where the run came to the end of the file and that is still the one asked
    /// for.
    async fn read_whole(
        &self,
        file: &Found,
        waiting: &Waiting,
        outputs: &[(PathBuf, PathBuf)],
        run: impl Future<Output = ApiResult<(Vec<u8>, Option<String>)>>,
    ) -> ApiResult<Vec<ApiResult<WholeTrack>>> {
        let parts: Vec<&Path> = outputs.iter().map(|(part, _)| part.as_path()).collect();
        // Gone with these, unless they are kept.
        let temporaries: Vec<_> =
            parts.iter().map(|part| WholeTrack { path: part.to_path_buf(), whole: false, kept: false }).collect();
        let run = kept_fresh(run, self.keep_fresh, || mark_written(&parts));
        let (_, log) = self.prober.unless_unread(file, waiting, run).await?;
        let whole = read_to_the_end(&file.path, log.as_deref());
        let keep = whole && self.is_same(file, waiting).await == Some(true);
        let mut tracks = Vec::new();
        for (mut read, (_, kept)) in temporaries.into_iter().zip(outputs) {
            if let Err(err) = not_too_big(&read.path).await {
                tracks.push(Err(err));
                continue;
            }
            read.whole = whole;
            let vtt = kept.extension().is_some_and(|kept| kept == "vtt");
            if keep
                && (!vtt || rewrite_as_vtt(&read.path).await.is_ok())
                && flush(&read.path).await.is_ok()
                && tokio::fs::rename(&read.path, kept).await.is_ok()
            {
                (read.path, read.kept) = (kept.clone(), true);
            }
            tracks.push(Ok(read));
        }
        // FFmpeg ends where every one is too big.
        if whole && tracks.iter().any(Result::is_ok) {
            self.reads_again(&file.key).await;
        }
        Ok(tracks)
    }

    /// Write a subtitle track of `input` (`media` is what a probe says of it)
    /// as ASS into a job directory for libass burn-in. This runs while the job
    /// is made, which the server waits a minute for
    /// ([`transcoder_api::ANSWER_WAIT`]) and gives up after. So an embedded
    /// track is read through the file's Cues where they list its blocks. FFmpeg
    /// reads the whole file only where that can't be done, or takes longer than
    /// [`Self::alone_wait`]: beside it then, as each block is a seek, which
    /// some places take longer over than the file. Both go on when the job is
    /// given up, for the next that asks.
    pub async fn extract_ass(
        self: &Arc<Self>,
        input: &Found,
        media: &Arc<MediaInfo>,
        source: &TextSource,
        out: &Path,
    ) -> ApiResult<()> {
        let index = match source {
            TextSource::Embedded(index) => *index,
            TextSource::File(path) => return self.file_ass(path, out).await,
        };
        let track = burned_name(&input.key, index);
        let kept = self.subs_dir.join(&track);
        if is_kept(&kept).await && tokio::fs::copy(&kept, out).await.is_ok() {
            return Ok(());
        }
        let cut = self.kept_short(&track).await;
        if let Some(cut) = &cut
            && !cut.is_due()
            && tokio::fs::copy(&cut.path, out).await.is_ok()
        {
            return Ok(());
        }
        // Open: another job may have the whole track meanwhile, and it goes then.
        let mut kept_short = match &cut {
            Some(cut) => tokio::fs::File::open(&cut.path).await.ok(),
            None => None,
        };
        let cut = cut.filter(|_| kept_short.is_some());
        // Its blocks are asked for one at a time at an address. A read of the
        // whole file under way is joined at once, or where the job has something
        // without it, once the track would have come from the cache.
        let wait = if self.burned.lock().contains_key(&track) {
            if cut.is_some() { CACHED_WAIT } else { Duration::ZERO }
        } else if crate::source::is_remote(&input.path) {
            self.alone_wait / 4
        } else {
            self.alone_wait
        };
        let alone = async {
            let alone = self.text_track_alone(input, media, index);
            // There is something to give the job after that: the read goes on.
            if cut.is_some() { tokio::time::timeout(wait, alone).await.unwrap_or(Ok(None)) } else { alone.await }
        };
        let whole = async {
            let whole = self.whole_track(input, index);
            let Some(cut) = &cut else { return whole.await };
            // The job doesn't wait for the file to be read again: that goes on as
            // for one given up.
            let _ = whole.now_or_never();
            Ok(Arc::new(WholeTrack::cut_short(cut.path.clone())))
        };
        if let Some(whole) = self.sooner_ass(&track, wait, alone, whole, out).await? {
            match &mut kept_short {
                Some(kept) => {
                    let mut out = tokio::fs::File::create(out).await?;
                    tokio::io::copy(kept, &mut out).await?;
                    out.flush().await?;
                }
                None => {
                    tokio::fs::copy(&whole.path, out).await?;
                }
            }
        }
        Ok(())
    }

    /// Whichever is there first ([`Self::extract_ass`]) of `track`
    /// ([`burned_name`]): the ASS of the track `alone`, written to `out`, or the one of the file read `whole`, begun
    /// after `wait`. One a read error cut short is used only where there is no
    /// other.
    async fn sooner_ass(
        &self,
        track: &str,
        wait: Duration,
        alone: impl Future<Output = ApiResult<Option<PathBuf>>>,
        whole: impl Future<Output = ApiResult<Arc<WholeTrack>>>,
        out: &Path,
    ) -> ApiResult<Option<Arc<WholeTrack>>> {
        tokio::pin!(whole, alone);
        let mut over = None;
        let copied = match tokio::time::timeout(wait, &mut alone).await {
            Ok(track) => track?,
            Err(_) => tokio::select! {
                biased;
                track = &mut alone => track?,
                read = &mut whole => match read {
                    Ok(read) if read.whole => return Ok(Some(read)),
                    read => {
                        over = Some(read);
                        alone.await?
                    }
                },
            },
        };
        if let Some(copied) = copied {
            let mut cmd = self.ff.command();
            // Its times are from the start of the film, as they are to be.
            cmd.args(["-loglevel", "error", "-y", "-copyts"]).args(MEDIA_INPUT_OPTIONS);
            cmd.arg("-i").arg(input_arg(&copied)).args(["-map", "0:0", "-c:s", "ass", "-f", "ass"]).arg(out);
            match run_capture(cmd, ALONE_TIME).await {
                Ok(_) => {
                    self.is_whole(track).await;
                    // So has the next job, and `whole` needn't go on: said
                    // before it is let go.
                    if let Some(read) = self.burned.lock().get(track) {
                        read.told.store(true, Ordering::Relaxed);
                    }
                    return Ok(None);
                }
                Err(err) => tracing::debug!("{} not converted: {err:?}", copied.display()),
            }
        }
        match over {
            Some(read) => read,
            None => whole.await,
        }
        .map(Some)
    }

    /// The subtitle file at `path` written as ASS to `out`.
    async fn file_ass(&self, path: &Path, out: &Path) -> ApiResult<()> {
        let found = self.prober.look_up(path, Waits::Player).await;
        let file = found.map_err(|err| ApiError::Internal(err.of(path)))?;
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error", "-y"]);
        if let Ok(head) =
            self.small_read(&file, Waits::Player, FILE_LOOK, |path| first_bytes(path, CHARSET_SAMPLE)).await
            && let Some(charset) = guess_charset(&head)
        {
            cmd.args(["-sub_charenc", charset]);
        }
        cmd.args(MEDIA_INPUT_OPTIONS).arg("-i").arg(input_arg(path)).args(["-map", "0:s:0"]);
        cmd.args(["-c:s", "ass", "-f", "ass"]).arg(out);
        let run = run_capture(cmd, Duration::from_secs(20 * 60));
        self.prober.unless_unread(&file, &Waiting::new(Waits::Player), run).await.map(|_| ())
    }

    /// Text track `index` of `file` as ASS, which FFmpeg reads the whole file
    /// for: once for all jobs that ask, and into the cache when they are given
    /// up, unless it ends before ([`Self::no_longer_serves`]).
    async fn whole_track(self: &Arc<Self>, file: &Found, index: i64) -> ApiResult<Arc<WholeTrack>> {
        // The job waits for it: reads whose jobs were given up make way.
        let _reading = self.background.as_ref().map(|background| background.subtitles());
        let track = burned_name(&file.key, index);
        let file = file.clone();
        // A failure isn't remembered: it may be the drive's, or the address's,
        // and no job asks every few seconds.
        let read = move |this: Arc<Self>, waiting: Waiting, unneeded: Arc<AtomicBool>| async move {
            this.read_whole_track(&file, index, &waiting, &unneeded).await.map(Arc::new).map_err(Arc::new)
        };
        let (read, _joined) = self.going_on(&self.burned, track, Waiting::joined, read);
        read.result.await.map_err(|err| err.again())
    }

    /// [`Self::whole_track`]'s read, kept in the cache when it came to the end of
    /// the file and that is still the one asked for, or as far as it goes
    /// ([`Self::keep_cut_short`]).
    async fn read_whole_track(
        &self,
        file: &Found,
        index: i64,
        waiting: &Waiting,
        unneeded: &AtomicBool,
    ) -> ApiResult<WholeTrack> {
        let track = burned_name(&file.key, index);
        let kept = self.subs_dir.join(&track);
        // Made meanwhile, by a read just over.
        if is_kept(&kept).await {
            return Ok(WholeTrack { path: kept, whole: true, kept: true });
        }
        // Of its own: a run that is stopped may still write for a moment.
        let part = self.subs_dir.join(format!("{track}.{}.part", uuid::Uuid::new_v4().simple()));
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error", "-y"]).args(input_options(&file.path)).arg("-i").arg(input_arg(&file.path));
        cmd.args(["-map", &format!("0:{index}"), "-c:s", "ass", "-f", "ass"])
            // Stopped just past the most that is kept.
            .args(["-fs", &(MAX_EXTRACTED + 1).to_string()])
            .arg(&part);
        let held = self.background.as_deref().map(|background| (background, waiting));
        let run = capture(cmd, self.whole_file_time(file), held, self.no_longer_serves(file, index, waiting, unneeded));
        let read = self.read_whole(file, waiting, &[(part, kept)], run).await;
        let read = match read.map(|read| read.into_iter().next()) {
            Ok(Some(read)) => read,
            Ok(None) => Err(ApiError::Failed("nothing read".into())),
            Err(err) => Err(err),
        };
        let read = match read {
            Ok(read) => read,
            Err(err) => {
                self.not_read_again(&track, &err).await;
                return Err(err);
            }
        };
        if read.whole {
            self.is_whole(&track).await;
            return Ok(read);
        }
        // The Cues gave the track.
        if unneeded.load(Ordering::Relaxed) {
            return Ok(read);
        }
        let times = self.count_cut(&track);
        Ok(self.keep_cut_short(file, &track, &read, times).await.unwrap_or(read))
    }

    /// Until the read of a whole file for its text track `index` is to end
    /// before it is done, and why: when no job waits for it, and another on the
    /// drive goes on already without one ([`Self::left`]; that one has come
    /// further), or it no longer serves. It is out of those under way then: a job
    /// that asks starts another. One given up keeps its place while a job that
    /// asked again waits for it, or it might be ended for one that has come less
    /// far.
    async fn no_longer_serves(&self, file: &Found, index: i64, waiting: &Waiting, unneeded: &AtomicBool) -> ApiError {
        let mut turn = None;
        loop {
            waiting.no_player().await;
            turn = turn.or_else(|| self.left.try_take(&file.drive));
            let why = if turn.is_none() {
                "another goes on already"
            } else if unneeded.load(Ordering::Relaxed) {
                "a job had the track through the cues"
            } else if self.is_same(file, waiting).await == Some(false) {
                "the file changed"
            } else {
                tokio::time::sleep(self.left_look).await;
                continue;
            };
            // Not where a job has asked again meanwhile.
            if forget_unwaited(&self.burned, &burned_name(&file.key, index), waiting) {
                tracing::debug!("{} no longer read for a track to burn in: {why}", file.path.display());
                return ApiError::Busy(format!("no longer read: {why}"));
            }
        }
    }

    /// Whether `file` is still the version it was when looked up; `None` when
    /// that can't be told now.
    async fn is_same(&self, file: &Found, waiting: &Waiting) -> Option<bool> {
        match waiting.first(|waits| self.prober.look_up(&file.path, waits)).await {
            Ok(now) => Some(now.key == file.key),
            Err(LookUpError::Missing(_)) => Some(false),
            Err(LookUpError::Unread(_)) => None,
        }
    }

    /// Text track `index` of a Matroska file, read through its Cues and copied
    /// as it is into a Matroska file of its own in the cache, its times from
    /// the start of the film; `None` when the file doesn't allow that. The read
    /// goes on when the job is given up, and one that asks again joins it.
    async fn text_track_alone(
        self: &Arc<Self>,
        file: &Found,
        media: &Arc<MediaInfo>,
        index: i64,
    ) -> ApiResult<Option<PathBuf>> {
        if !is_matroska(media) {
            return Ok(None);
        }
        let (this, file, media) = (self.clone(), file.clone(), media.clone());
        let asked = Arc::new(());
        let asking = Arc::downgrade(&asked);
        let reading = tokio::spawn(async move {
            // The times are told from the file's start, which the server may
            // not have said.
            let media = match media.start_ms {
                Some(_) => media,
                None => match this.prober.probe_found(&file, Waits::Player).await {
                    Ok(media) => media,
                    Err(_) => return Ok(None),
                },
            };
            // The server may have been wrong about it: the next it says has a
            // file of its own.
            let track = format!("{}_{index}_{}.text", file.key, media.start_ms.unwrap_or(0));
            let target = this.subs_dir.join(format!("{track}.mks"));
            let entry = Lock::acquire(&this.file_locks, &track);
            let _guard = entry.held.lock.lock().await;
            if cached_mks(&target).await.is_some() {
                return Ok(Some(target));
            }
            // Given up while another read it, which came to nothing.
            if asking.strong_count() == 0 {
                return Ok(None);
            }
            let (player, alone) = (Waiting::new(Waits::Player), target.clone());
            let written = this.read_text(&file, &media, track, &player, ALONE_READ_TIME, move |path, media, budget| {
                let found = matroska::text_tracks(path, media, &[index], budget)?;
                let Stretch { codec, header, mut blocks, .. } = stretch_of(found, media, index)?;
                for block in &mut blocks {
                    block.data = matroska::text_block(codec, std::mem::take(&mut block.data));
                }
                Ok(write_mks(&alone, matroska::text_codec_id(codec), &header, &blocks))
            });
            Ok(match written.await? {
                Some(Ok(())) => {
                    // The next job is to have it rather than what is kept as far as
                    // it goes, and the film needn't be read on for that.
                    let burned = burned_name(&file.key, index);
                    if crate::util::mark_written_ago(&this.cut_path(&burned), CUT_SHORT_KEPT).is_ok()
                        && let Some(read) = this.burned.lock().get(&burned)
                    {
                        read.told.store(true, Ordering::Relaxed);
                    }
                    Some(target)
                }
                Some(Err(err)) => {
                    tracing::debug!("subtitles of {} not cached: {err}", file.path.display());
                    None
                }
                None => None,
            })
        });
        let read = reading.await.unwrap_or(Ok(None));
        drop(asked);
        read
    }

    /// The folder of the fonts attached to `input` (a Matroska file), for
    /// libass to draw burned-in ASS subtitles with the fonts they name;
    /// `None` when it has none. Read once per file version, from the
    /// Attachments element alone (the seek head says where), into the
    /// subtitle cache; whatever goes wrong only means the system's fonts, for
    /// this job alone when it's that the file can't be read now. Those on a
    /// damaged spot are left out, and tried again after [`FONTS_KEPT`], for
    /// later jobs. Waited for [`FONTS_WAIT`] at most: a read that takes longer
    /// is for the next.
    pub async fn attached_fonts(&self, input: &Found) -> Option<PathBuf> {
        let dirs = FontDirs::of(&self.subs_dir, &input.key);
        let read = |dirs: FontDirs| move |path: &Path| read_fonts(path, &dirs);
        let (kept, again) = {
            let dirs = dirs.clone();
            tokio::task::spawn_blocking(move || dirs.kept()).await.ok()?
        };
        if again {
            let (turns, path, read) =
                (self.small_reads.of(&input.drive, Waits::Background), input.path.clone(), read(dirs.clone()));
            tokio::spawn(async move {
                match bounded(turns, FONTS_WAIT, move || (read(&path), path)).await {
                    Ok(Some((Err(err), path))) => tracing::debug!("fonts of {} not read again: {err}", path.display()),
                    Ok(None) => tracing::debug!("a file's fonts not read again within {} s", FONTS_WAIT.as_secs()),
                    _ => {}
                }
            });
        }
        if let Some(fonts) = kept {
            return fonts;
        }
        match self.small_read(input, Waits::Player, FONTS_WAIT, read(dirs)).await {
            Ok(fonts) => fonts,
            Err(err) => {
                tracing::debug!("the fonts attached to {} not read: {err:?}", input.path.display());
                None
            }
        }
    }
}

/// The most attached fonts kept for a file: CJK fonts take tens of
/// megabytes each, and an anime series may attach a few of them.
const MAX_FONT_BYTES: u64 = 256 << 20;

/// The fonts of a file kept in `dir` (`{key}.fonts`): its folder `fonts`
/// (libass takes every file of it for a font), beside an `index.json` listing
/// them, which says the file was read (an empty list, that it has none) and
/// which use refreshes for the cache's pruning. `None` when it wasn't read.
/// Blocking.
fn kept_fonts(dir: &Path) -> Option<Option<PathBuf>> {
    let index = dir.join("index.json");
    let listed = std::fs::read(&index).ok()?;
    touch(&index);
    let names: Vec<String> = serde_json::from_slice(&listed).unwrap_or_default();
    Some((!names.is_empty()).then(|| dir.join("fonts")))
}

/// Where a file's fonts are kept ([`kept_fonts`]).
#[derive(Clone)]
struct FontDirs {
    /// All of them.
    whole: PathBuf,
    /// Those that could be read, where some are on a damaged spot. Its file
    /// `tried` says by its time when they were tried last.
    some: PathBuf,
}

impl FontDirs {
    fn of(subs_dir: &Path, key: &str) -> Self {
        let [whole, some] = ["fonts", "some.fonts"].map(|kind| subs_dir.join(format!("{key}.{kind}")));
        Self { whole, some }
    }

    /// The fonts kept, if any are, and whether the others are to be tried
    /// again now: said once, as of when they are tried. Blocking.
    fn kept(&self) -> (Option<Option<PathBuf>>, bool) {
        if let Some(whole) = kept_fonts(&self.whole) {
            return (Some(whole), false);
        }
        let (some, tried) = (kept_fonts(&self.some), self.some.join("tried"));
        // One job at a time: of those that start together, one tries again.
        static TRYING: Mutex<()> = Mutex::new(());
        let _trying = TRYING.lock();
        let last = std::fs::metadata(&tried).and_then(|tried| tried.modified());
        // Tried later than now, the clock was wrong then.
        let again = some.is_some() && last.is_ok_and(|at| at.elapsed().map_or(true, |since| since >= FONTS_KEPT));
        // A file that isn't this account's can be written, but its time not set.
        let marked = || crate::util::mark_written(&tried).or_else(|_| std::fs::write(&tried, b"tried"));
        (some, again && marked().is_ok())
    }
}

/// The fonts attached to `input`, and whether they are all it has: those a
/// damaged spot of the disk is in are left out. An error when the file can't
/// be read now, which says nothing of its fonts. A share that drops fails a
/// read as a damaged spot does, but the rest of the file then too, and one
/// that reconnects fails only the reads under way: so the rest is looked at,
/// and the fonts read once more. Blocking.
fn fonts_of(input: &Path) -> std::io::Result<(Vec<matroska::Font>, bool)> {
    let mut fonts = Vec::new();
    for _ in 0..2 {
        fonts.clear();
        let whole;
        (fonts, whole) = matroska::attached_fonts(input, MAX_FONT_BYTES);
        if whole {
            return Ok((fonts, true));
        }
        // An address isn't looked at: it is tried again for the next job.
        if crate::source::is_remote(input) {
            return Err(std::io::Error::other("a read of the address failed"));
        }
        let mut file = crate::source::open_file(input)?;
        let size = file.metadata()?.len();
        read_anywhere(&mut file, size)?;
    }
    Ok((fonts, false))
}

/// Reads the fonts attached to `input` into `dirs`. Not when the file can't be
/// read now: that is the error, and the next job tries again. Blocking.
fn read_fonts(input: &Path, dirs: &FontDirs) -> std::io::Result<Option<PathBuf>> {
    let (fonts, whole) = fonts_of(input)?;
    let dir = if whole { &dirs.whole } else { &dirs.some };
    if !whole {
        tracing::warn!(
            "{}: a part of it that can't be read may hold fonts: burned-in subtitles are drawn with the {} read",
            input.display(),
            fonts.len()
        );
    }
    // Made whole beside it, then renamed into place: a reader never sees
    // half of it, and of two made at once, one stays.
    let part = dir.with_file_name(format!(".{}.fonts.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(part.join("fonts"))?;
    let made = (|| {
        let mut names = Vec::new();
        for (n, font) in fonts.iter().enumerate() {
            // Numbered: libass knows a font by what's inside it, and the
            // file's names may be anything.
            let extension = font_extension(&font.name);
            let name = format!("{n}.{extension}");
            std::fs::write(part.join("fonts").join(&name), &font.data)?;
            names.push(name);
        }
        std::fs::write(part.join("index.json"), serde_json::to_vec(&names).unwrap_or_default())?;
        if !whole {
            std::fs::write(part.join("tried"), b"")?;
        }
        std::fs::rename(&part, dir)
    })();
    if made.is_err() {
        // There from the last time: more may have been read now.
        if !whole && let Err(err) = add_fonts(&part, dir) {
            tracing::debug!("fonts of {} not added: {err}", input.display());
        }
        let _ = std::fs::remove_dir_all(&part);
        if !dir.join("index.json").exists() {
            made?;
        }
    }
    Ok((!fonts.is_empty()).then(|| dir.join("fonts")))
}

/// Moves the fonts in `part` that `dir` hasn't yet into it, each at once: jobs
/// may be using those there. Blocking.
fn add_fonts(part: &Path, dir: &Path) -> std::io::Result<()> {
    let fonts = |dir: &Path| -> std::io::Result<Vec<PathBuf>> {
        std::fs::read_dir(dir.join("fonts"))?.map(|font| Ok(font?.path())).collect()
    };
    let kept = fonts(dir)?;
    let mut names: Vec<_> =
        kept.iter().filter_map(|font| Some(font.file_name()?.to_string_lossy().into_owned())).collect();
    for font in fonts(part)? {
        let (size, data) = (std::fs::metadata(&font)?.len(), std::fs::read(&font)?);
        let same = |kept: &PathBuf| {
            std::fs::metadata(kept).is_ok_and(|kept| kept.len() == size) && std::fs::read(kept).is_ok_and(|k| k == data)
        };
        if !kept.iter().any(same) {
            let name = format!("{}.{}", names.len(), font_extension(&font.to_string_lossy()));
            std::fs::rename(&font, dir.join("fonts").join(&name))?;
            names.push(name);
        }
    }
    // Even if none is new: the last time may have ended before this.
    write_atomically(&dir.join("index.json"), &serde_json::to_vec(&names).unwrap_or_default())
}

/// The extension a font is saved with: its own when it's a font's.
fn font_extension(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "otf" => "otf",
        "ttc" => "ttc",
        "otc" => "otc",
        _ => "ttf",
    }
}

/// The extractions under way, by track.
type UnderWay<T> = Arc<Mutex<HashMap<String, Extraction<T>>>>;

/// A text track's extraction under way, and which one it is.
#[derive(Clone)]
struct Extraction<T> {
    id: u64,
    /// Set once FFmpeg reads the whole file for the track: that may take
    /// hours, and the cues it has found are in the track's `.part` file. Of a
    /// track to burn in, once a job has it without that read.
    told: Arc<AtomicBool>,
    /// Who waits for the track.
    waiting: Waiting,
    result: Shared<BoxFuture<'static, Result<T, Arc<ApiError>>>>,
}

impl Extraction<Arc<String>> {
    /// The track's WebVTT once the extraction is over, or why it couldn't be
    /// made.
    async fn done(self) -> ApiResult<String> {
        self.result.await.map(|text| String::clone(&text)).map_err(|err| err.again())
    }
}

/// What a text track to burn in that FFmpeg reads the whole file for is kept as.
fn burned_name(key: &str, index: i64) -> String {
    format!("{key}_{index}.ass")
}

/// Whether the cache has the file `path`, which was renamed into place whole.
async fn is_kept(path: &Path) -> bool {
    let kept = tokio::fs::metadata(path).await.is_ok_and(|kept| kept.is_file() && kept.len() > 0);
    if kept {
        // In use: cache pruning keeps it.
        touch(path);
    }
    kept
}

/// A track as FFmpeg read it from a whole file ([`Extractor::read_whole`]).
struct WholeTrack {
    path: PathBuf,
    /// Whether it was read to the end of the file.
    whole: bool,
    /// Whether `path` is in the cache: a temporary otherwise, for those who wait
    /// for it alone.
    kept: bool,
}

impl WholeTrack {
    /// One kept at `path` as far as it goes.
    fn cut_short(path: PathBuf) -> Self {
        Self { path, whole: false, kept: true }
    }

    /// Whether more of the track is here than in `other`, from another read.
    fn is_more_than(&self, other: &Self) -> bool {
        // None where it is gone, as what is set aside is after some hours.
        let read = |track: &Self| std::fs::metadata(&track.path).ok().map(|file| (track.whole, file.len()));
        read(self) > read(other)
    }
}

impl Drop for WholeTrack {
    fn drop(&mut self) {
        if !self.kept {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// What is at the end of the name of a track kept as far as it goes.
const CUT: &str = ".cut";

/// Whether what is kept or remembered as `track` is a picture track.
fn is_pictures(track: &str) -> bool {
    track.ends_with(".mks")
}

/// Why a track isn't whole.
fn was_cut_short(file: &Found) -> ApiError {
    ApiError::Internal(Unread::because(&file.path, &"its last read for subtitles was cut short").into())
}

/// A track kept as far as it goes ([`Extractor::keep_cut_short`]). Its time isn't
/// refreshed as it is used, unlike other entries of the cache: it says when the
/// file was read for it last.
struct CutShort {
    path: PathBuf,
    /// How long ago that was.
    age: Duration,
}

impl CutShort {
    /// Whether the file is to be read for it again.
    fn is_due(&self) -> bool {
        self.age >= CUT_SHORT_KEPT
    }
}

/// How often read errors cut a track short ([`Extractor::count_cut`]).
struct Cuts {
    times: u32,
    /// Until when another isn't counted.
    until: Instant,
}

/// How long the file isn't read again for a track that read errors cut short so
/// many `times`.
fn held_after(times: u32) -> Duration {
    if times >= CUT_SHORT_TRIES { FAILED_PASS_KEPT } else { UNREAD_PASS_KEPT }
}

/// Adds `pass`, for the oldest where there are too many, and those that say
/// nothing any more.
fn add_failed_pass(failed: &mut VecDeque<FailedPass>, pass: FailedPass) {
    failed.retain(|pass| pass.read.is_some() || !pass.windows.is_empty() || pass.is_held());
    if failed.len() >= FAILED_PASSES_KEPT {
        failed.pop_front();
    }
    failed.push_back(pass);
}

/// A pass over a whole file that failed for a track, or a read error cut short.
struct FailedPass {
    track: String,
    at: Instant,
    /// How long no other pass is run for the track: [`CUT_SHORT_KEPT`] only where
    /// it is kept as far as it goes, and then until its file says otherwise
    /// ([`Extractor::recall`]).
    held: Duration,
    err: Arc<ApiError>,
    /// What it read of the track (or one before it did): served for want of
    /// better.
    read: Option<Arc<WholeTrack>>,
    /// Of a picture track, how far into its time (ms) that goes.
    copied_ms: Option<i64>,
    /// Of a picture track, the blocks around players that reads through the Cues
    /// got before it or an earlier one, where those copied less.
    windows: Vec<Arc<Window>>,
    /// ...and the reads at players elsewhere, which go on after it.
    seeks: Seeks,
    /// Whether it was for this track, and not only beside another.
    asked: bool,
}

impl FailedPass {
    /// One just over that left nothing, and wasn't for `track`.
    fn new(track: &str, held: Duration, err: Arc<ApiError>) -> Self {
        Self {
            track: track.to_owned(),
            at: Instant::now(),
            held,
            err,
            read: None,
            copied_ms: None,
            windows: Vec::new(),
            seeks: Seeks::default(),
            asked: false,
        }
    }

    /// Whether it still answers for the track.
    fn is_held(&self) -> bool {
        self.at.elapsed() < self.held
    }

    /// Whether no more of the track is to be had for now: it is all here, though
    /// the cache couldn't have it, or was cut short too often.
    fn is_last_for_now(&self) -> bool {
        self.held > UNREAD_PASS_KEPT || self.read.as_ref().is_some_and(|read| read.whole)
    }

    /// Whether what was copied has what a player at `at_ms` needs ([`needed`]).
    fn is_copied_around(&self, at_ms: i64) -> bool {
        self.copied_ms.is_some_and(|copied_ms| at_ms.saturating_add(needed(AROUND_SEEK).1) <= copied_ms)
    }

    /// Of its windows, the one for a player at `at_ms`: with what it needs, and
    /// that goes on the longest.
    fn window_around(&self, at_ms: i64) -> Option<Arc<Window>> {
        let around = self.windows.iter().filter(|window| (window.from_ms..window.until_ms).contains(&at_ms));
        around.max_by_key(|window| (window.is_around(at_ms), window.until_ms)).cloned()
    }

    /// Takes in windows, for those they cover, those the copy came past and then
    /// the oldest past [`WINDOWS_KEPT`].
    fn add_windows(&mut self, windows: impl IntoIterator<Item = Arc<Window>>) {
        for new in windows {
            self.windows.retain(|old| old.from_ms < new.from_ms || new.until_ms < old.until_ms);
            self.windows.push(new);
        }
        self.windows.retain(|window| self.copied_ms.is_none_or(|copied_ms| copied_ms < window.until_ms));
        let over = self.windows.len().saturating_sub(WINDOWS_KEPT);
        self.windows.drain(..over);
    }
}

/// Every block of a picture track from and until a time (ms of the track's)
/// around a player.
struct Window {
    file: WholeTrack,
    from_ms: i64,
    until_ms: i64,
}

impl Window {
    /// Whether a player at `at_ms` has what it needs in it ([`needed`]).
    fn is_around(&self, at_ms: i64) -> bool {
        let (before, after) = needed(AROUND_SEEK);
        self.from_ms <= at_ms.saturating_sub(before) && at_ms.saturating_add(after) <= self.until_ms
    }
}

/// What the WebVTT of `track` is kept as. Not `{track}.vtt`: earlier versions
/// kept those without where the file puts each cue.
fn vtt_name(track: &str) -> String {
    format!("{track}_placed.vtt")
}

/// What the failed passes for picture track `track` are remembered as.
fn failed_pictures(track: &str) -> String {
    format!("{track}.mks")
}

/// Whether FFmpeg came to the end of the file at `path`, as its `log` says
/// ([`Unread::cut_short`]).
fn read_to_the_end(path: &Path, log: Option<&str>) -> bool {
    let Some(unread) = Unread::cut_short(log) else { return true };
    tracing::info!("the subtitles of {} aren't whole: {unread}", path.display());
    false
}

/// A film this long, or of unknown length, has none of its tracks read as
/// scripts: FFmpeg writes no later time in one.
const SCRIPT_ENDS_MS: i64 = 10 * 3_600_000;
/// A cue of a subtitle file from past that.
const SCRIPT_ENDED: &str = "\n09:59:59.990 --> ";

/// FFmpeg's options for a text track of `codec` that [`as_vtt`] reads: a script
/// is kept as one, in the order of its times, as what it draws can't be told from
/// its words in the WebVTT FFmpeg makes of it.
fn text_output(codec: &str) -> &'static [&'static str] {
    if matches!(codec, "ass" | "ssa") {
        &["-c:s", "ass", "-ignore_readorder", "1", "-f", "ass"]
    } else {
        &["-c:s", "webvtt", "-f", "webvtt"]
    }
}

/// The WebVTT of what FFmpeg writes with [`text_output`], as far as it has;
/// `None` where a script makes too much of it.
fn as_vtt(written: Vec<u8>) -> Option<String> {
    as_vtt_of(TextCodec::Ass, written)
}

/// [`as_vtt`], for a script made of subtitles in `codec`.
fn as_vtt_of(codec: TextCodec, written: Vec<u8>) -> Option<String> {
    let text = String::from_utf8(written).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned());
    if text.starts_with("WEBVTT") { Some(text) } else { webvtt::script_to_webvtt(&text, codec, MAX_CAPTURE) }
}

/// [`as_vtt`] of what is at `path`.
async fn vtt_at(path: PathBuf) -> Option<String> {
    tokio::task::spawn_blocking(move || std::fs::read(path).ok().and_then(as_vtt)).await.ok()?
}

/// What FFmpeg wrote to `part`, there as WebVTT where it is a script.
async fn rewrite_as_vtt(part: &Path) -> std::io::Result<()> {
    let part = part.to_owned();
    let rewrite = move || {
        let written = std::fs::read(&part)?;
        if written.starts_with(b"WEBVTT") {
            return Ok(());
        }
        let text = as_vtt(written).ok_or_else(|| std::io::Error::other("the subtitles are too long"))?;
        write_atomically(&part, text.as_bytes())
    };
    tokio::task::spawn_blocking(rewrite).await?
}

/// Where a picture track's copy starts: where the player is (ms of the
/// track's time; the blocks around it come first), and the file's media
/// information when the caller has it (no probe then, while a playback
/// starts).
#[derive(Clone, Default)]
pub struct PictureStart {
    pub from_ms: i64,
    pub media: Option<Arc<MediaInfo>>,
    /// Whether the player said where it is.
    pub asked: bool,
    /// Who waits for the copy: whose turns its reads take.
    pub waits: Waits,
}

impl PictureStart {
    /// From `from_ms`, with `media` when it says how long the file is and
    /// when it starts (as a job's media must).
    pub fn new(from_ms: Option<i64>, media: Option<MediaInfo>) -> Self {
        let media = media.filter(|m| {
            m.duration_ms.is_some_and(|d| d > 0 && d <= MAX_DURATION_MS)
                && m.start_ms.is_some()
                && !m.streams.is_empty()
        });
        Self { from_ms: from_ms.unwrap_or(0), media: media.map(Arc::new), asked: from_ms.is_some(), ..Self::default() }
    }
}

/// A picture track's extraction under way, and which one it is.
#[derive(Clone)]
struct PictureExtraction {
    id: u64,
    /// Where its read through the Cues starts (ms of the track's time).
    from_ms: i64,
    result: Shared<BoxFuture<'static, Result<(), Arc<ApiError>>>>,
    /// Set once the blocks from where the player is are written (read
    /// through the Cues): an answer needn't wait any longer.
    first: Arc<AtomicBool>,
    /// The track read through the Cues so far.
    so_far: Arc<Mutex<SoFar>>,
    /// Who waits for the track.
    waiting: Waiting,
    seeks: Seeks,
}

/// The reads of a picture track at players elsewhere ([`Extractor::seek`]):
/// beside its extraction, and after its pass failed.
#[derive(Clone, Default)]
struct Seeks {
    /// The latest...
    latest: Arc<Mutex<Option<Seek>>>,
    /// ...and how many there have been.
    count: Arc<AtomicU64>,
}

impl Seeks {
    /// The latest, where it is the answer for a player at `at_ms`.
    fn answering(&self, at_ms: i64) -> Option<Seek> {
        self.latest.lock().clone().filter(|seek| seek.answers(at_ms))
    }
}

/// What an extraction shares with its answers.
#[derive(Clone, Default)]
struct PictureRead {
    first: Arc<AtomicBool>,
    so_far: Arc<Mutex<SoFar>>,
    /// Who waits for the track.
    waiting: Waiting,
    seeks: Seeks,
}

impl PictureExtraction {
    fn new(
        id: u64,
        from_ms: i64,
        result: Shared<BoxFuture<'static, Result<(), Arc<ApiError>>>>,
        read: PictureRead,
    ) -> Self {
        let PictureRead { first, so_far, waiting, seeks } = read;
        Self { id, from_ms, result, first, so_far, waiting, seeks }
    }
}

/// A picture track as read through the Cues so far: its codec and header,
/// the blocks of the stretches read (each stretch in order of time), and
/// the spans of the track's time whose blocks are all read.
#[derive(Default)]
struct SoFar {
    track: Option<(&'static str, Vec<u8>)>,
    blocks: Vec<mks::Block>,
    /// Apart from one another, from and until (ms).
    spans: Vec<(i64, i64)>,
    /// Its blocks are taken out to be written to the track's file: whole in
    /// a moment, unless that fails.
    writing: bool,
}

impl SoFar {
    /// Takes in a stretch read.
    fn add(&mut self, stretch: Stretch) {
        self.track.get_or_insert((stretch.codec, stretch.header));
        self.blocks.extend(stretch.blocks);
        // Stretches read one after the other make one span.
        let Some((mut from, mut until)) = stretch.span else { return };
        self.spans.retain(|&(a, b)| {
            let apart = b < from || a > until;
            if !apart {
                (from, until) = (from.min(a), until.max(b));
            }
            apart
        });
        self.spans.push((from, until));
    }

    /// The blocks around a player at `at_ms` ([`AROUND_SEEK`]) as a
    /// Matroska file, when they are all read.
    fn around(&self, at_ms: i64) -> Option<Vec<u8>> {
        let (codec, header) = self.track.as_ref()?;
        let (from, until) = (at_ms.saturating_sub(AROUND_SEEK.0), at_ms.saturating_add(AROUND_SEEK.1));
        self.spans.iter().find(|&&(a, b)| a <= from && until <= b)?;
        let mut blocks: Vec<mks::Block> =
            self.blocks.iter().filter(|b| (from..until).contains(&b.time_ms)).cloned().collect();
        blocks.sort_by_key(|b| b.time_ms);
        Some(mks::to_bytes(codec, header, &blocks))
    }

    /// A copy of what is read so far: the track's codec and header, and
    /// the blocks.
    fn copy(&self) -> Option<(&'static str, Vec<u8>, Vec<mks::Block>)> {
        let (codec, header) = self.track.clone()?;
        Some((codec, header, self.blocks.clone()))
    }
}

/// What a read through the Cues has read so far ([`SoFar`]), in order of
/// time, as a Matroska file; `None` before its first stretch is. Copied
/// under the lock, made off the async workers: it is tens of megabytes for
/// a Blu-ray's track.
async fn so_far_bytes(so_far: &Mutex<SoFar>) -> Option<Vec<u8>> {
    let (codec, header, mut blocks) = so_far.lock().copy()?;
    tokio::task::spawn_blocking(move || {
        blocks.sort_by_key(|b| b.time_ms);
        mks::to_bytes(codec, &header, &blocks)
    })
    .await
    .ok()
}

async fn is_there(path: &Path) -> bool {
    tokio::fs::try_exists(path).await.unwrap_or(false)
}

/// The error of turns that are gone, which they never are.
fn closed(err: AcquireError) -> ApiError {
    ApiError::Internal(err.into())
}

/// A read at a player elsewhere under way, counted in
/// [`Extractor::seeking`] while it lasts.
struct Seeking(Arc<watch::Sender<usize>>);

impl Seeking {
    fn new(reads: Arc<watch::Sender<usize>>) -> Self {
        reads.send_modify(|n| *n += 1);
        Self(reads)
    }
}

impl Drop for Seeking {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

/// The blocks of a picture track around where a player is, read beside the
/// track's read ([`Extractor::seek`]).
#[derive(Clone)]
struct Seek {
    /// Where the player is (ms of the track's time).
    at_ms: i64,
    /// The blocks as a Matroska file once read; `None` when they couldn't be.
    read: Shared<BoxFuture<'static, Option<Arc<Vec<u8>>>>>,
    /// Set when the read went over its time ([`matroska::TOOK_TOO_LONG`]), a later
    /// one replaced it or the file couldn't be read: from when it may be read there
    /// again.
    again: Arc<OnceLock<Instant>>,
}

impl Seek {
    /// Whether this read is the answer for a player at `at_ms`: near it,
    /// unless it went over its time. The disk was busy then, and the
    /// player's next ask reads there again, as one does a while after a read
    /// error ([`UNREAD_SEEK_KEPT`]). One that got nothing otherwise
    /// would get nothing again (the blocks there can't be read through the
    /// Cues, or are more than its budget), and stays the answer.
    fn answers(&self, at_ms: i64) -> bool {
        near(self.at_ms, AROUND_SEEK, at_ms) && self.again.get().is_none_or(|again| Instant::now() < *again)
    }
}

/// Whether a player at `at_ms` has what it needs in the blocks read around
/// `from_ms` (`around`: that long before it and after it): what shows
/// there, and a while more, as it asks again every few seconds.
fn near(from_ms: i64, around: (i64, i64), at_ms: i64) -> bool {
    let (before, after) = needed(around);
    (from_ms.saturating_sub(before)..=from_ms.saturating_add(after)).contains(&at_ms)
}

/// How long before and after a player it needs blocks, of those read `around` it.
fn needed((before, after): (i64, i64)) -> (i64, i64) {
    (before / 2, after / 2)
}

/// [`Forget`] for a picture track.
struct ForgetPictures {
    extractor: Arc<Extractor>,
    track: String,
    id: u64,
}

impl Drop for ForgetPictures {
    fn drop(&mut self) {
        let mut extractions = self.extractor.pictures.lock();
        if extractions.get(&self.track).is_some_and(|extraction| extraction.id == self.id) {
            extractions.remove(&self.track);
        }
    }
}

/// What a picture track's files in the cache are named after: the file's
/// version, and the track's index (`file`: the file is a subtitle file).
fn picture_track_name(key: &str, stream: Option<i64>) -> String {
    match stream {
        Some(index) => format!("{key}_{index}"),
        None => format!("{key}_file"),
    }
}

/// A cached picture track, when it is a whole Matroska file (they are
/// renamed into place whole: the EBML header says enough).
async fn cached_mks(path: &Path) -> Option<Vec<u8>> {
    let bytes = tokio::fs::read(path).await.ok()?;
    if !bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return None;
    }
    // In use: cache pruning keeps it.
    touch(path);
    Some(bytes)
}

/// The Matroska FFmpeg is writing at `part`, as far as it can be read, and
/// how far into the track's time that goes ([`mks::readable_to`]); `None`
/// before its header is there.
async fn readable_mks(part: &Path) -> Option<(Vec<u8>, Option<i64>)> {
    let mut bytes = tokio::fs::read(part).await.ok()?;
    let (end, until_ms) = mks::readable_to(&bytes)?;
    bytes.truncate(end);
    Some((bytes, until_ms))
}

/// Where the blocks of picture track `track` around where the player is are
/// kept while the rest is read ([`write_through_cues`]): a temporary.
fn window_name(track: &str) -> String {
    format!("{track}.window.part")
}

/// Which of FFmpeg's copies of a picture track has come further: `part`, or one
/// from `before`.
async fn longer<'a>(part: &'a Path, before: Option<&'a Path>) -> &'a Path {
    let Some(before) = before else { return part };
    let length = async |path| tokio::fs::metadata(path).await.map_or(0, |copy| copy.len());
    if length(part).await < length(before).await { before } else { part }
}

/// The blocks around a player at `window`, where they are there: written whole.
async fn read_window(window: &Path) -> Option<Vec<u8>> {
    tokio::fs::read(window).await.ok().filter(|bytes| mks::readable(bytes) == Some(bytes.len()))
}

/// What players are given of a picture track that isn't whole yet: the blocks
/// `around` where the player is, and up to when (ms of the track's time) those
/// are, else what FFmpeg has written of it at `part`. While FFmpeg copies the
/// track after a read through the Cues failed, and after that if its copy ends
/// before there, the window stays until FFmpeg's copy has come past it: players
/// keep the pictures they were given, then have those after them as FFmpeg goes
/// on.
async fn picture_track_so_far(around: Option<(Vec<u8>, i64)>, part: &Path) -> Option<Vec<u8>> {
    let copy = readable_mks(part).await;
    match (around, copy) {
        (Some((window, until_ms)), Some((bytes, Some(copied_ms)))) => {
            Some(if copied_ms >= until_ms { bytes } else { window })
        }
        (Some((window, _)), _) => Some(window),
        (None, copy) => copy.map(|(bytes, _)| bytes),
    }
}

/// The most a picture track read through the Cues keeps in memory (see
/// [`matroska::Budget`]): a Blu-ray's track takes tens of megabytes, its
/// commentary's as much again. A file whose Cues claim more is left to
/// FFmpeg, which copies it a packet at a time.
const PICTURE_READ_BYTES: u64 = 192 << 20;

/// How long reading a picture track through the Cues of a file of `bytes`
/// may take: as long as FFmpeg, which reads the whole file instead, would
/// take at a gigabit network's pace (100 MB/s), a minute at least. A
/// Blu-ray's track takes thousands of reads, each a seek on a disk: a minute
/// or so on a busy NAS, where FFmpeg would take a quarter of an hour over a
/// remux.
fn picture_read_time(bytes: u64) -> Duration {
    CUE_READ_TIME.max(Duration::from_secs(bytes / 100_000_000))
}

/// How long reading a picture track through the Cues of `file` may take: see
/// [`picture_read_time`].
fn picture_read_timeout(file: &Found) -> Duration {
    if crate::source::is_remote(&file.path) { REMOTE_PICTURE_READ_TIME } else { picture_read_time(file.len) }
}

/// How long reading a picture track through the Cues of an address
/// ([`crate::source`]) may take, and how long FFmpeg may take to read all of
/// one: what a big film's takes from a slow host, its size not being known
/// without asking.
const REMOTE_PICTURE_READ_TIME: Duration = Duration::from_secs(10 * 60);
const REMOTE_PASS_TIME: Duration = Duration::from_secs(2 * 3600);

/// The picture subtitles read through the Cues first: from this long before
/// where the player is (what shows there may have started a while before)
/// to this long after it (the rest comes after; each block more is a read,
/// which is what the first answer waits for).
const PICTURES_BEFORE_MS: i64 = 30_000;
const PICTURES_AFTER_MS: i64 = 2 * 60_000;
/// The blocks read around where a playback starts: see the two above.
const AROUND_START: (i64, i64) = (PICTURES_BEFORE_MS, PICTURES_AFTER_MS);
/// The blocks read around a player elsewhere, beside the track's read
/// ([`Extractor::seek`]): fewer, so they come sooner; the player asks again
/// as it plays on.
const AROUND_SEEK: (i64, i64) = (10_000, 40_000);

/// A reader of a track's rest steps aside while `busy`: the first to pass
/// `gate` waits that out (`wait` says how long) and gives the read's
/// `budget` that time, while the others wait for it, then go on. One that
/// comes while a wait is under way waits for it too, `busy` or not: the turn
/// may not be back yet.
fn step_aside(gate: &Mutex<()>, busy: impl Fn() -> bool, wait: impl FnOnce() -> Duration, budget: &matroska::Budget) {
    if !busy() && !gate.is_locked() {
        return;
    }
    let _gate = gate.lock();
    if busy() {
        budget.extend(wait());
    }
}

/// Picture track `index` of a Matroska file, read through its Cues as FFmpeg
/// would have copied it (its times as [`as_webvtt`] takes them) and written
/// to `target` (to a temporary file beside it, then renamed); an error says
/// why FFmpeg has to read the file instead. The blocks around `from_ms` are
/// read first, at once, and written to `window` the same way, unless they
/// are all of it; then `first_written` hears so, holds the rest up as
/// `between` does, and says how long it waited. Each stretch read is in
/// `so_far` from then on; after each but the last, `between` holds the next
/// up while playbacks start, reads at players elsewhere go on and other
/// reads take the turn, and says how long it waited. Within those stretches,
/// `step_aside` holds the readers up before each block while playbacks start
/// or reads at players elsewhere go on (one of them letting the turn go
/// meanwhile), and gives the budget that time. Blocking.
#[allow(clippy::too_many_arguments)]
fn write_through_cues(
    path: &Path,
    media: &MediaInfo,
    index: i64,
    from_ms: i64,
    so_far: &Mutex<SoFar>,
    window: &Path,
    target: &Path,
    budget: &matroska::Budget,
    first_written: impl FnOnce() -> Duration,
    mut between: impl FnMut() -> Duration,
    step_aside: matroska::StepAside,
) -> Result<(), String> {
    let started = Instant::now();
    let mut first_written = Some(first_written);
    let (mut reads, mut bytes_read, mut first_ms) = (0, 0, None);
    let around = (from_ms.saturating_sub(PICTURES_BEFORE_MS), from_ms.saturating_add(PICTURES_AFTER_MS));
    let read = matroska::picture_tracks(path, media, &[index], budget, around, step_aside, |found| {
        let (reads_now, bytes_now, more) = (found.reads, found.bytes_read, found.more);
        let stretch = stretch_of(found, media, index)?;
        (reads, bytes_read) = (reads + reads_now, bytes_read + bytes_now);
        let mut so_far = so_far.lock();
        so_far.add(stretch);
        if more && let Some(first_written) = first_written.take() {
            first_ms = Some(started.elapsed().as_millis());
            // Written outside the lock, which answers take.
            let (codec, header, blocks) = so_far.copy().ok_or("no track read")?;
            drop(so_far);
            write_mks(window, codec, &header, &blocks)?;
            // Time spent waiting isn't time spent reading.
            budget.extend(first_written());
        } else if more {
            drop(so_far);
            budget.extend(between());
        }
        Ok(())
    });
    // Taken out of the lock (answers meanwhile wait for the file), and let
    // go of once written.
    let writing = SoFar { writing: true, ..SoFar::default() };
    let SoFar { track, mut blocks, .. } = std::mem::replace(&mut *so_far.lock(), writing);
    // Around the player first, then after, then before.
    blocks.sort_by_key(|b| b.time_ms);
    let written = read.and_then(|()| {
        let (codec, header) = track.as_ref().ok_or("no track read")?;
        write_mks(target, codec, header, &blocks)
    });
    if let Err(reason) = written {
        // A window players were given stays theirs until FFmpeg's copy comes
        // past it; what was read stands in only where there was none.
        if first_ms.is_none()
            && let Some((codec, header)) = &track
        {
            let _ = write_mks(window, codec, header, &blocks);
        }
        so_far.lock().writing = false;
        return Err(reason);
    }
    let _ = std::fs::remove_file(window);
    tracing::debug!(
        "picture subtitles of {} read through the cues in {} ms, those from {} s in {} ms ({} blocks, {reads} \
         reads, {} KB)",
        path.display(),
        started.elapsed().as_millis(),
        around.0.max(0) / 1000,
        first_ms.unwrap_or_else(|| started.elapsed().as_millis()),
        blocks.len(),
        bytes_read / 1024
    );
    Ok(())
}

/// A stretch of a track read through the Cues: the track's codec
/// and header, the stretch's blocks as FFmpeg times them, in order, and the
/// span of the track's time (ms, from and until) whose blocks they are all
/// of.
struct Stretch<C = &'static str> {
    codec: C,
    header: Vec<u8>,
    blocks: Vec<mks::Block>,
    /// `None` when it can't be told.
    span: Option<(i64, i64)>,
}

/// The stretch of track `index` (the one asked for) read through the Cues.
fn stretch_of<C>(found: matroska::SubtitleTracks<C>, media: &MediaInfo, index: i64) -> Result<Stretch<C>, String> {
    let out_of_range = || format!("stream {index} has a block at a time out of range");
    let (tick_ns, whole_ms) = (found.tick_ns, found.whole_ms);
    let ms = |ticks: u64| match i64::try_from(ticks) {
        Ok(ticks) => ffmpeg_times(tick_ns, whole_ms, media, ticks, 0).map(|(ms, _)| ms),
        Err(_) => Some(i64::MAX),
    };
    // From the start of the file: from the start of the track, whenever the
    // file starts.
    let span = found.span.and_then(|(from, until)| {
        let from = if from == 0 { Some(i64::MIN) } else { ms(from) };
        Some((from?, ms(until)?))
    });
    let stretch = found.tracks.into_iter().next().ok_or("no track read")?;
    let mut blocks: Vec<mks::Block> = Vec::with_capacity(stretch.blocks.len());
    for block in stretch.blocks {
        let (time_ms, duration_ms) =
            ffmpeg_times(tick_ns, whole_ms, media, block.time, block.duration).ok_or_else(out_of_range)?;
        if time_ms < 0 || blocks.last().is_some_and(|b| b.time_ms > time_ms) {
            return Err(format!("stream {index} has blocks before the start or out of order"));
        }
        blocks.push(mks::Block { time_ms, duration_ms, data: block.data });
    }
    Ok(Stretch { codec: stretch.codec, header: stretch.header, blocks, span })
}

/// What a read of the blocks around a player elsewhere may keep in memory
/// (see [`matroska::Budget`]), the Cues it finds them by included, and how
/// long it may take: a minute or so of a track, read in about a second.
const SEEK_READ_BYTES: u64 = 32 << 20;
const SEEK_READ_TIME: Duration = Duration::from_secs(10);

/// Whether FFmpeg took the file of `media` for Matroska (or WebM): only
/// those are read through their Cues.
fn is_matroska(media: &MediaInfo) -> bool {
    media.format_name.as_deref().is_some_and(|names| names.split(',').any(|n| n == "matroska"))
}

/// What a read of the blocks around a player stops with once it has them.
const WINDOW_READ: &str = "the pictures around the player are read";

/// The blocks of picture track `index` of a Matroska file around `at_ms`
/// ([`AROUND_SEEK`]), read through its Cues within a budget of their own
/// ([`SEEK_READ_BYTES`]), as a Matroska file of their own. Blocking.
fn window_through_cues(path: &Path, media: &MediaInfo, index: i64, at_ms: i64) -> Result<Vec<u8>, (String, bool)> {
    let around = (at_ms.saturating_sub(AROUND_SEEK.0), at_ms.saturating_add(AROUND_SEEK.1));
    let budget = matroska::Budget::new(SEEK_READ_BYTES, SEEK_READ_TIME);
    let mut window = None;
    // Only the first stretch is read: nothing to step aside for.
    let read = matroska::picture_tracks(path, media, &[index], &budget, around, &|_| {}, |found| {
        let stretch = stretch_of(found, media, index)?;
        window = Some(mks::to_bytes(stretch.codec, &stretch.header, &stretch.blocks));
        Err(WINDOW_READ.into())
    });
    match (read, window) {
        (_, Some(window)) => Ok(window),
        (Err(reason), None) => Err((reason, budget.read_failed())),
        (Ok(()), None) => Err(("no track read".into(), false)),
    }
}

/// A subtitle track (`codec`, its `header`, its `blocks` in order of time)
/// written whole to `target`: to a temporary file beside it, then renamed.
fn write_mks(target: &Path, codec: &str, header: &[u8], blocks: &[mks::Block]) -> Result<(), String> {
    let tmp = target.with_file_name(format!(".{}.mks.tmp", uuid::Uuid::new_v4().simple()));
    let written = mks::write(&tmp, codec, header, blocks).and_then(|()| std::fs::rename(&tmp, target));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("the track couldn't be written: {err}"));
    }
    Ok(())
}

/// When a block of a file read through its Cues starts and how long it
/// lasts, in milliseconds, as FFmpeg times it: the file's start time taken
/// off (see [`as_webvtt`]), rounded the way FFmpeg rescales timestamps.
/// `None` when that can't be told the same.
fn ffmpeg_times(tick_ns: u64, whole_ms: bool, media: &MediaInfo, time: i64, duration: u64) -> Option<(i64, u64)> {
    let tick = (i64::try_from(tick_ns).ok()?, 1_000_000_000);
    let (us, ms) = ((1, 1_000_000), (1, 1000));
    if !whole_ms && media.start_ms.is_some() {
        return None;
    }
    let offset = rescale(-media.start_ms.unwrap_or(0) * 1000, us, tick)?;
    let start = rescale(rescale(time.checked_add(offset)?, tick, us)?, us, ms)?;
    let duration = rescale(i64::try_from(duration).ok()?, tick, ms)?;
    Some((start, u64::try_from(duration).ok()?))
}

/// Takes a track's extraction out of those under way once it's over, however
/// it ends: the next request finds the cache, or tries again after a failure.
/// A later extraction in its place stays.
struct Forget<T> {
    under_way: UnderWay<T>,
    track: String,
    id: u64,
}

impl<T> Drop for Forget<T> {
    fn drop(&mut self) {
        let mut extractions = self.under_way.lock();
        if extractions.get(&self.track).is_some_and(|extraction| extraction.id == self.id) {
            extractions.remove(&self.track);
        }
    }
}

/// Takes `track`, which `waiting` wait for, out of those under way unless a
/// player does: whether it did. One that asks joins under the same lock
/// ([`Extractor::going_on`]), or starts another after this.
fn forget_unwaited<T>(under_way: &UnderWay<T>, track: &str, waiting: &Waiting) -> bool {
    let mut extractions = under_way.lock();
    let unwaited = waiting.now() == Waits::Background;
    if unwaited {
        extractions.remove(track);
    }
    unwaited
}

/// Text track `index` of a Matroska file, read block by block through its
/// Cues as FFmpeg would have written it, within `budget`, and cached at
/// `target` (it is served even when it can't be); an error says why FFmpeg
/// has to read the file instead. Blocking.
fn read_through_cues(
    path: &Path,
    media: &MediaInfo,
    index: i64,
    target: &Path,
    budget: &matroska::Budget,
) -> Result<String, String> {
    let (_, text) = cue_tracks(path, media, &[index], budget)?.into_iter().next().ok_or("no track read")?;
    // Cached whole or not at all.
    if let Err(err) = write_atomically(target, text.as_bytes()) {
        tracing::debug!("could not cache the subtitles of {} read through the cues: {err}", path.display());
    }
    Ok(text)
}

/// Whether a pass over every text track of a file that failed with `err` is
/// worth running again for the one asked for alone: when another track
/// couldn't be converted, not when it ran out of time (reading the file
/// again takes as long).
fn retry_alone(err: &ApiError, tracks: usize) -> bool {
    tracks > 1 && matches!(err, ApiError::Failed(_))
}

/// How often work over whole files (a pass, seek previews) marks what it
/// writes as being written. The cache's pruning takes temporaries left
/// alone for hours as abandoned, and such work may run or wait paused longer
/// than that (a big file on a slow share, a long transcode), with outputs
/// that get nothing for a long time (tracks with no cue).
pub(crate) const KEEP_FRESH: Duration = Duration::from_secs(10 * 60);

/// `work`, calling `freshen` (which marks what it writes as being written)
/// as it starts and every `every` while it runs.
pub(crate) async fn kept_fresh<T>(work: impl Future<Output = T>, every: Duration, mut freshen: impl FnMut()) -> T {
    tokio::pin!(work);
    let mut tick = tokio::time::interval(every);
    loop {
        tokio::select! {
            done = &mut work => return done,
            _ = tick.tick() => freshen(),
        }
    }
}

/// Marks the files `parts` as being written.
fn mark_written(parts: &[&Path]) {
    for part in parts {
        let _ = crate::util::mark_written(part);
    }
}

/// 20 minutes, or more for a file too big to read in that time at 10 MB/s
/// (a slow disk or network share; a 70 GB film needs two hours at that pace).
pub(crate) fn pass_timeout(bytes: u64) -> Duration {
    Duration::from_secs((bytes / 10_000_000).max(20 * 60))
}

/// What reading a track through the Cues may keep in memory (see
/// [`matroska::Budget`]). A film's track takes under a megabyte, the most
/// elaborate ASS tens of megabytes; a file whose Cues claim more is left to
/// FFmpeg, which reads it a packet at a time.
const CUE_READ_BYTES: u64 = 64 << 20;
/// How long reading a track through the Cues may take, converting it
/// included: seconds, even on a network share. Longer, FFmpeg reads the file.
const CUE_READ_TIME: Duration = Duration::from_secs(60);

/// The text tracks `streams` of a Matroska file as WebVTT, read through its
/// Cues within `budget`, with FFmpeg's cue times: the file's start time taken
/// off, rounded the way FFmpeg rescales timestamps.
fn cue_tracks(
    path: &Path,
    media: &MediaInfo,
    streams: &[i64],
    budget: &matroska::Budget,
) -> Result<Vec<(i64, String)>, String> {
    let started = Instant::now();
    let found = matroska::text_tracks(path, media, streams, budget)?;
    tracing::debug!(
        "{} subtitle tracks of {} read through the cues in {} ms ({} reads, {} KB)",
        found.tracks.len(),
        path.display(),
        started.elapsed().as_millis(),
        found.reads,
        found.bytes_read / 1024
    );
    as_webvtt(found, media, budget)
}

/// Tracks read through the Cues as the WebVTT files FFmpeg would write.
fn as_webvtt(
    found: matroska::TextTracks,
    media: &MediaInfo,
    budget: &matroska::Budget,
) -> Result<Vec<(i64, String)>, String> {
    let tick_ns = i64::try_from(found.tick_ns).map_err(|_| "the file's timestamp scale is out of range")?;
    let tick = (tick_ns, 1_000_000_000);
    let (us, ms) = ((1, 1_000_000), (1, 1000));
    // FFmpeg takes off the file's start time in microseconds, while the media
    // info keeps it in whole milliseconds (`start_ms`, rounded from ffprobe's
    // microseconds): the same when every time is whole milliseconds.
    // Otherwise a start of a fraction of one (1.833332 s with ticks of
    // 333333 ns) would put some cues 1 ms off FFmpeg's. ffprobe gives any
    // file with audio or video a start time (0 for most), so such a file is
    // left to FFmpeg.
    if !found.whole_ms && media.start_ms.is_some() {
        return Err("the file's start isn't known to the microsecond".into());
    }
    let offset = rescale(-media.start_ms.unwrap_or(0) * 1000, us, tick).ok_or("the file's start is out of range")?;
    let mut out = Vec::new();
    for track in found.tracks {
        let index = track.stream_index;
        let mut events = Vec::with_capacity(track.blocks.len());
        for block in track.blocks {
            let start_ms =
                block.time.checked_add(offset).and_then(|t| rescale(t, tick, us)).and_then(|t| rescale(t, us, ms));
            // FFmpeg keeps how long a cue lasts in 32 bits of milliseconds:
            // a longer one (49 days, a damaged file) is left to it.
            let duration_ms = i64::try_from(block.duration).ok().and_then(|d| rescale(d, tick, ms));
            let (Some(start_ms), Some(duration_ms @ 0..=0xFFFF_FFFF)) = (start_ms, duration_ms) else {
                return Err(format!("stream {index} has a cue at a time out of range"));
            };
            // FFmpeg's muxer would shift a track starting before 0, and
            // refuses one going back in time: left to it.
            if start_ms < 0 || events.last().is_some_and(|e: &Event| e.start_ms > start_ms) {
                return Err(format!("stream {index} has cues before the start or out of order"));
            }
            events.push(Event { start_ms, duration_ms, data: block.data });
        }
        // The WebVTT made so far is kept too.
        let mut held = 0;
        let text = webvtt::to_webvtt(track.codec, &track.header, &events, |size| {
            budget.check()?;
            budget.spend(size.saturating_sub(held) as u64)?;
            held = held.max(size);
            Ok(())
        })?;
        out.push((index, text));
    }
    Ok(out)
}

/// How long a track whose pass failed with `err` answers with it.
fn failure_kept(err: &ApiError) -> Duration {
    match err {
        ApiError::Internal(why) if why.is::<Unread>() => UNREAD_PASS_KEPT,
        _ => FAILED_PASS_KEPT,
    }
}

/// `value` from one time base to another (`(num, den)`), rounded half away
/// from zero, as FFmpeg's `av_rescale_q`; `None` when it doesn't fit.
pub(crate) fn rescale(value: i64, from: (i64, i64), to: (i64, i64)) -> Option<i64> {
    let (b, c) = (from.0 as i128 * to.1 as i128, from.1 as i128 * to.0 as i128);
    let n = (value as i128 * b).abs();
    let q = (n + c / 2) / c;
    i64::try_from(if value < 0 { -q } else { q }).ok()
}

const VULKAN_DEVICE: [&str; 4] = ["-init_hw_device", "vulkan=vk", "-filter_hw_device", "vk"];

/// How a frame grab turns video into the picture: its filters, and the global
/// options they need.
#[derive(Debug, Clone, PartialEq)]
struct Picture {
    init: &'static [&'static str],
    vf: String,
    tone_mapped: bool,
}

impl Picture {
    fn plain(width: u32) -> Self {
        Self { init: &[], vf: format!("scale={width}:-2:flags=bicubic"), tone_mapped: false }
    }

    /// HDR tone-mapped to SDR the best way available. Dolby Vision without a
    /// compatible base layer (profile 5) gets its colors right through
    /// libplacebo, which applies the RPU, or else `tonemapx`; other HDR is
    /// cheaper on the CPU ([`CpuTonemap`]), given the color properties it
    /// needs. Either tone maps as it does the video ([`PLACEBO_FALLBACK_PEAK`]).
    fn hdr(width: u32, video: Option<&MediaStream>, caps: &Capabilities) -> Self {
        let placebo = placebo_makes_stills(video, caps);
        let zscale = caps.tonemappers.contains(&Tonemapper::Zscale);
        if placebo && (!zscale || video.is_some_and(MediaStream::is_dolby_vision_only)) {
            let fallback = if caps.placebo_fallback_peak { format!(":{PLACEBO_FALLBACK_PEAK}") } else { String::new() };
            let still = placebo_still_options(video);
            return Self {
                init: &VULKAN_DEVICE,
                vf: format!(
                    "libplacebo=w={width}:h=-2:format=yuv420p:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:{PLACEBO_CURVE}:{PLACEBO_STATIC_PEAK}{fallback}{still}"
                ),
                tone_mapped: true,
            };
        }
        if zscale {
            let scale = format!("scale={width}:-2:flags=bicubic");
            let cpu = CpuTonemap::of(video, caps);
            let tonemap = cpu.filters(None, false);
            // zimg's chain makes the whole picture linear before it is
            // scaled; the others work on the picture's size.
            let chain = if cpu == CpuTonemap::Zimg { [tonemap, scale] } else { [scale, tonemap] };
            let filters: Vec<String> = video.and_then(untagged_hdr_fix).into_iter().chain(chain).collect();
            return Self { init: &[], vf: filters.join(","), tone_mapped: true };
        }
        Self::plain(width)
    }
}

/// A cached WebVTT file, unless it can't be read or doesn't even start like
/// one (then it is extracted again).
async fn cached_vtt(path: &Path) -> Option<String> {
    let text = tokio::fs::read_to_string(path).await.ok()?;
    if !text.starts_with("WEBVTT") {
        return None;
    }
    // In use: cache pruning keeps it.
    touch(path);
    Some(text)
}

/// WebVTT being written, up to its last complete cue (cues end with a blank line).
fn whole_cues(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    match text.rfind("\n\n") {
        Some(end) if text.starts_with("WEBVTT") => text[..end + 2].to_owned(),
        _ => "WEBVTT\n\n".to_owned(),
    }
}

/// An error where a track FFmpeg wrote is over the most that is kept.
async fn not_too_big(part: &Path) -> ApiResult<()> {
    if tokio::fs::metadata(part).await?.len() > MAX_EXTRACTED {
        return Err(ApiError::Failed(format!("the subtitle track is over {} MB", MAX_EXTRACTED >> 20)));
    }
    Ok(())
}

/// Make sure a file another process wrote is on disk.
async fn flush(path: &Path) -> std::io::Result<()> {
    // (Windows needs write access to flush.)
    tokio::fs::OpenOptions::new().write(true).open(path).await?.sync_all().await
}

/// The most a capture takes from ffmpeg's output (a cover, a thumbnail, a
/// subtitle track): a crafted file's several hundred megabytes of "picture"
/// would otherwise be held whole, here and in the server.
const MAX_CAPTURE: usize = 64 << 20;
/// How much of the end of its log a capture keeps: what ended it is said last.
const MAX_CAPTURE_LOG: usize = 1 << 20;
/// The most a subtitle track extracted to a file may be (a Blu-ray's
/// pictures are tens of megabytes).
const MAX_EXTRACTED: u64 = 512 << 20;

/// How long a capture waits for the rest of FFmpeg's output and log once
/// FFmpeg has ended by itself: what's left in the pipes comes at once,
/// unless a program it started holds them open.
const CAPTURE_DRAIN_WAIT: Duration = Duration::from_secs(2);

/// Run ffmpeg, returning stdout and its log (`None` where that can't be read to
/// its end). Non-zero exit becomes `ApiError::Failed`; output past
/// [`MAX_CAPTURE`] stops it.
pub(crate) async fn run_capture(
    cmd: tokio::process::Command,
    timeout: Duration,
) -> ApiResult<(Vec<u8>, Option<String>)> {
    capture(cmd, timeout, None, std::future::pending()).await
}

/// [`run_capture`], paused as background work is while no player waits for it,
/// where it is `held` ([`Background::ended`]), and ended by `stop`, which says
/// why.
async fn capture(
    mut cmd: tokio::process::Command,
    timeout: Duration,
    held: Option<(&Background, &Waiting)>,
    stop: impl Future<Output = ApiError>,
) -> ApiResult<(Vec<u8>, Option<String>)> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::util::ProcessTree::prepare(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| ApiError::Internal(anyhow::anyhow!("failed to start ffmpeg: {e}")))?;
    // Whatever ends this (a stop below, or the caller giving up) ends what
    // FFmpeg started too.
    let mut tree = crate::util::ProcessTree::of(&child);
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(ApiError::Internal(anyhow::anyhow!("ffmpeg's output isn't piped")));
    };
    // The log is read on its own, so that a full pipe never holds ffmpeg up.
    let mut log = tokio::spawn(read_end(stderr, MAX_CAPTURE_LOG));
    let mut out = Vec::new();
    // Its output, its exit status and whether it wrote too much. FFmpeg's
    // end is watched for alongside its output: a program it started (on
    // Windows, any: it takes every handle FFmpeg can pass on) may hold the
    // output open after it, and the output is then taken as it is.
    let run = async {
        let read = read_capped(stdout, MAX_CAPTURE, &mut out);
        let ended = async {
            let ended = async {
                match held {
                    Some((background, waiting)) => background.ended(&mut child, timeout, waiting).await,
                    None => tokio::time::timeout(timeout, child.wait()).await.ok().transpose(),
                }
            };
            tokio::select! {
                biased;
                status = ended => status?.ok_or_else(|| ApiError::Timeout("ffmpeg took too long".into())),
                why = stop => Err(why),
            }
        };
        tokio::pin!(read, ended);
        let (status, over) = tokio::select! {
            over = &mut read => (None, over?),
            status = &mut ended => {
                let status = status?;
                tree.ended();
                let over = tokio::time::timeout(CAPTURE_DRAIN_WAIT, &mut read).await.unwrap_or(Ok(false))?;
                (Some(status), over)
            }
        };
        let status = match (status, over) {
            (_, true) => None,
            (Some(status), false) => Some(status),
            (None, false) => {
                let status = ended.await?;
                tree.ended();
                Some(status)
            }
        };
        Ok(status)
    };
    let result: ApiResult<_> = run.await;
    // The log is read only when FFmpeg ended by itself, and for a while.
    // Out of time, over the most kept or its output unreadable, it's
    // stopped with what it started and its log isn't waited for: a program
    // it started may hold it open until that ends (never, if it hangs).
    let stderr = if matches!(result, Ok(Some(_))) {
        match tokio::time::timeout(CAPTURE_DRAIN_WAIT, &mut log).await {
            Ok(Ok(Ok(log))) => Some(String::from_utf8_lossy(&log).trim().to_owned()),
            _ => None,
        }
    } else {
        tree.kill();
        let _ = child.start_kill();
        // Its end is waited for, a while: until then, on Windows, the
        // caller can't remove the files it wrote (a pass's `.part`).
        let _ = tokio::time::timeout(CAPTURE_DRAIN_WAIT, child.wait()).await;
        None
    };
    log.abort();
    let Some(status) = result? else {
        return Err(ApiError::Failed(format!("ffmpeg wrote more than {} MB", MAX_CAPTURE >> 20)));
    };
    if !status.success() {
        let stderr = stderr.unwrap_or_default();
        if let Some(unread) = Unread::in_log(&stderr) {
            return Err(ApiError::Internal(unread.into()));
        }
        let message = stderr.lines().last().unwrap_or("ffmpeg failed").to_owned();
        return Err(ApiError::Failed(message));
    }
    Ok((out, stderr))
}

/// Reads `reader` into `kept`, up to `max` bytes: and says whether there was
/// more, which is left (the writer is stopped). What was read stays in `kept`
/// when this is dropped unfinished.
async fn read_capped(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    max: usize,
    kept: &mut Vec<u8>,
) -> std::io::Result<bool> {
    use tokio::io::AsyncReadExt;
    let mut chunk = vec![0; 64 << 10];
    loop {
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            return Ok(false);
        }
        if kept.len() + n > max {
            return Ok(true);
        }
        kept.extend_from_slice(&chunk[..n]);
    }
}

fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

/// The largest subtitle file converted to WebVTT: a film's text track takes
/// well under a megabyte, the most elaborate ASS tens of them. Anything
/// bigger (a picture track's `.sup`, a file that isn't subtitles) is
/// refused before it is read into memory.
const MAX_SUBTITLE_FILE: u64 = 64 << 20;
/// How a SubRip file says where a line goes: `{\an8}`, at the top.
const PLACED: &[u8] = b"{\\an";

/// Whether SubRip text does, in UTF-16 too, where every other byte is nothing.
fn says_places(text: &[u8]) -> bool {
    let bytes: Vec<u8> = text.iter().copied().filter(|&byte| byte != 0).collect();
    bytes.windows(PLACED.len()).any(|at| at == PLACED)
}

/// How much of a subtitle file its charset is told from.
const CHARSET_SAMPLE: u64 = 1 << 20;

/// The first `limit` bytes of the file at `path` (all of a shorter one).
/// Blocking.
fn first_bytes(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let source = Source::open(path)?;
    let mut bytes = Vec::with_capacity(source.len().unwrap_or(0).min(limit) as usize);
    source.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Text subtitle files are frequently not UTF-8. UTF-16 with a BOM is handled by
/// ffmpeg; anything else that is not valid UTF-8 is assumed to be Windows-1252.
/// `raw` may be the start of the file only: a character cut off at its end
/// is no sign of another charset.
fn guess_charset(raw: &[u8]) -> Option<&'static str> {
    let utf8 = std::str::from_utf8(raw).map_or_else(|err| err.error_len().is_none(), |_| true);
    if raw.starts_with(&[0xFF, 0xFE]) || raw.starts_with(&[0xFE, 0xFF]) || utf8 { None } else { Some("CP1252") }
}

pub(crate) type Locks = Mutex<HashMap<String, Arc<Held>>>;

/// What those who want one lock share.
#[derive(Default)]
pub(crate) struct Held {
    pub(crate) lock: tokio::sync::Mutex<()>,
    /// Who waits for what is done under it.
    waiting: Waiting,
}

/// A lock by key (a file's extractions, a set of seek previews), forgotten
/// again once nobody uses it (on every path, including errors).
pub(crate) struct Lock<'a> {
    locks: &'a Locks,
    key: String,
    pub(crate) held: Arc<Held>,
}

impl<'a> Lock<'a> {
    pub(crate) fn acquire(locks: &'a Locks, key: &str) -> Self {
        let held = locks.lock().entry(key.to_owned()).or_default().clone();
        Self { locks, key: key.to_owned(), held }
    }
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        let mut locks = self.locks.lock();
        // Only the map and this guard hold it: nobody else is waiting.
        if Arc::strong_count(&self.held) <= 2 {
            locks.remove(&self.key);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::plan::{ZSCALE_TONEMAP, tonemapx};
    use crate::testing::{eventually, program};
    use crate::util::file_key;

    #[tokio::test]
    async fn attached_fonts_are_kept_once_per_file() {
        let dir = tempfile::tempdir().unwrap();
        let subs = dir.path().join("subtitles");
        let extractor = extractor_without_ffmpeg(dir.path());
        let movie = dir.path().join("a.mkv");
        let files: [(&str, &str, &[u8]); 3] =
            [("A.OTF", "font/otf", b"one"), ("cover.jpg", "image/jpeg", b"picture"), ("b", "font/ttf", b"two")];
        std::fs::write(&movie, matroska::tests::with_attachments(&files)).unwrap();
        let fonts = extractor.attached_fonts(&Found::now(&movie)).await.unwrap();
        assert_eq!(fonts, subs.join(format!("{}.fonts", file_key(&movie).unwrap())).join("fonts"));
        assert_eq!(std::fs::read(fonts.join("0.otf")).unwrap(), b"one");
        assert_eq!(std::fs::read(fonts.join("1.ttf")).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&fonts).unwrap().count(), 2, "the fonts alone, for libass");
        // Read once: the next job finds them, and nothing is left beside them.
        assert_eq!(extractor.attached_fonts(&Found::now(&movie)).await, Some(fonts));
        assert_eq!(std::fs::read_dir(&subs).unwrap().count(), 1);

        // None attached (not Matroska, here): nothing, which is remembered too.
        let plain = dir.path().join("b.mp4");
        std::fs::write(&plain, b"not matroska").unwrap();
        assert_eq!(extractor.attached_fonts(&Found::now(&plain)).await, None);
        assert!(subs.join(format!("{}.fonts", file_key(&plain).unwrap())).join("index.json").exists());
        assert_eq!(extractor.attached_fonts(&Found::now(&plain)).await, None);
    }

    #[test]
    fn sniffs_images() {
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(sniff_image(b"hello"), None);
    }

    #[test]
    fn hdr_frame_grabs_use_a_tone_mapper_that_works() {
        use transcoder_api::{DynamicRange, StreamKind};
        let p5 = MediaStream {
            kind: StreamKind::Video,
            dynamic_range: Some(DynamicRange::DolbyVision),
            dv_profile: Some(5),
            dv_bl_compat: Some(0),
            ..Default::default()
        };
        let hdr10 = MediaStream {
            kind: StreamKind::Video,
            dynamic_range: Some(DynamicRange::Hdr10),
            color_transfer: Some("smpte2084".into()),
            color_primaries: Some("bt2020".into()),
            color_space: Some("bt2020nc".into()),
            ..Default::default()
        };
        let caps =
            |tonemappers: &[Tonemapper]| Capabilities { tonemappers: tonemappers.to_vec(), ..Default::default() };
        let all = caps(&[Tonemapper::Libplacebo, Tonemapper::Opencl, Tonemapper::Zscale]);
        // Profile 5 went through zimg, which fails on its untagged frames
        // ("Nothing was written into output file"): libplacebo applies its RPU.
        let picture = Picture::hdr(640, Some(&p5), &all);
        assert!(picture.vf.starts_with("libplacebo=w=640:h=-2:"), "{picture:?}");
        assert!(!picture.vf.contains("fallback_peak"), "{picture:?}");
        assert_eq!(picture.init, VULKAN_DEVICE.as_slice());
        // Other HDR stays on the CPU.
        let picture = Picture::hdr(640, Some(&hdr10), &all);
        assert_eq!(picture.vf, format!("{ZSCALE_TONEMAP},scale=640:-2:flags=bicubic"));
        assert!(picture.init.is_empty() && picture.tone_mapped);
        // With tonemapx where FFmpeg has it, on the scaled picture, profile
        // 5 reshaped.
        let pley =
            |tonemappers| Capabilities { tonemapx: true, ffmpeg_version: Some("9.1-pley".into()), ..caps(tonemappers) };
        let bright = MediaStream { hdr10_peak: Some(4000), ..hdr10.clone() };
        let picture = Picture::hdr(640, Some(&bright), &pley(&[Tonemapper::Zscale]));
        assert_eq!(picture.vf, format!("scale=640:-2:flags=bicubic,{}", tonemapx(Some(4000), false, false)));
        let picture = Picture::hdr(640, Some(&p5), &pley(&[Tonemapper::Zscale]));
        assert!(picture.vf.ends_with(&format!("scale=640:-2:flags=bicubic,{}", tonemapx(None, true, false))));
        assert!(picture.vf.starts_with("setparams="), "{picture:?}");
        // libplacebo on a CPU's Vulkan makes only what tonemapx can't.
        let both = [Tonemapper::Zscale, Tonemapper::Libplacebo];
        let picture = Picture::hdr(640, Some(&p5), &Capabilities { placebo_software: true, ..pley(&both) });
        assert!(picture.vf.contains("tonemapx=") && picture.init.is_empty(), "{picture:?}");
        let picture = Picture::hdr(640, Some(&p5), &Capabilities { placebo_software: true, ..caps(&both) });
        assert!(picture.vf.starts_with("libplacebo="), "{picture:?}");
        // Without libplacebo, profile 5 frames are tagged for zimg: off
        // colors, but a picture.
        let picture = Picture::hdr(640, Some(&p5), &caps(&[Tonemapper::Zscale]));
        assert!(
            picture.vf.starts_with("setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,zscale="),
            "{picture:?}"
        );
        // Unknown video (the probe failed) or no tone mapper.
        assert_eq!(Picture::hdr(640, None, &caps(&[Tonemapper::Libplacebo])).init, VULKAN_DEVICE.as_slice());
        assert_eq!(Picture::hdr(640, Some(&p5), &caps(&[Tonemapper::Opencl])), Picture::plain(640));
        // HDR10 that says nothing of its brightness, as the video is tone
        // mapped, where libplacebo takes a peak for it.
        let patched = Capabilities { placebo_fallback_peak: true, ..caps(&[Tonemapper::Libplacebo]) };
        let picture = Picture::hdr(640, Some(&hdr10), &patched);
        assert!(picture.vf.ends_with("tonemapping=bt.2390:peak_detect=0:fallback_peak=1000"), "{picture:?}");
        // Profile 7 with a full enhancement layer: its base layer alone, as
        // transcodes make it by default; a minimal layer's metadata is read.
        let fel = MediaStream {
            dynamic_range: Some(transcoder_api::DynamicRange::DolbyVision),
            dv_profile: Some(7),
            dv_bl_compat: Some(6),
            dv_el: Some(transcoder_api::DolbyVisionLayer::Fel),
            ..hdr10.clone()
        };
        let placebo = caps(&[Tonemapper::Libplacebo]);
        assert!(Picture::hdr(640, Some(&fel), &placebo).vf.ends_with(":apply_dolbyvision=0"));
        let mel = MediaStream { dv_el: Some(transcoder_api::DolbyVisionLayer::Mel), ..fel };
        assert!(!Picture::hdr(640, Some(&mel), &placebo).vf.contains("apply_dolbyvision"));
    }

    /// An extractor whose FFmpeg is `ffmpeg` and whose ffprobe doesn't exist.
    fn extractor_with(dir: &Path, ffmpeg: PathBuf) -> Extractor {
        let ff = Arc::new(Ffmpeg {
            ffmpeg,
            ffprobe: dir.join("no-ffprobe"),
            caps: Default::default(),
            segment_times_relative: true,
        });
        let metrics = Arc::new(Metrics::default());
        let prober = Arc::new(Prober::new(ff.clone(), metrics.clone(), 1));
        Extractor::new(ff, prober, metrics, dir.join("subtitles"), 1)
    }

    /// An extractor whose FFmpeg and ffprobe don't exist.
    fn extractor_without_ffmpeg(dir: &Path) -> Arc<Extractor> {
        Arc::new(extractor_with(dir, dir.join("no-ffmpeg")))
    }

    /// `file`, a version of the synthetic film of the Matroska tests (SubRip
    /// as stream 2, ASS as stream 4), written to `dir` and probed as ffprobe
    /// would see it: its path and its key.
    fn movie_in(extractor: &Extractor, dir: &Path, file: &matroska::tests::TestFile) -> (String, String) {
        let movie = file.write(dir);
        extractor.prober.remember(&movie, matroska::tests::movie_media());
        (movie.to_string_lossy().into_owned(), file_key(&movie).unwrap())
    }

    /// An extractor without FFmpeg, and the synthetic film: its path and key.
    fn with_movie(dir: &Path) -> (Arc<Extractor>, String, String) {
        let extractor = extractor_without_ffmpeg(dir);
        let (name, key) = movie_in(&extractor, dir, &matroska::tests::movie());
        (extractor, name, key)
    }

    /// The synthetic film with Cues that don't say where its blocks are in
    /// their clusters: FFmpeg has to read it.
    fn unplaced_movie() -> matroska::tests::TestFile {
        let mut file = matroska::tests::movie();
        file.no_relative = true;
        file
    }

    /// What FFmpeg's log says of a file it couldn't read on.
    const READ_ERROR: &str = "[in#0/matroska,webm @ 0x5580] Error during demuxing: Input/output error";

    /// A stand-in for FFmpeg in `dir`. Each run writes its arguments on a
    /// line of `ffmpeg.log`, then fails at once, or runs on for 10 seconds
    /// when `hang`.
    fn stand_in_ffmpeg(dir: &Path, hang: bool) -> PathBuf {
        let log = dir.join("ffmpeg.log");
        #[cfg(windows)]
        let (path, script) = (
            dir.join("ffmpeg.cmd"),
            format!(
                "@echo %* >> \"{}\"\r\n{}\r\n",
                log.display(),
                if hang { "@ping -n 11 127.0.0.1 > nul" } else { "@exit /b 1" }
            ),
        );
        #[cfg(not(windows))]
        let (path, script) = (
            dir.join("ffmpeg"),
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\n{}\n",
                log.display(),
                if hang { "exec sleep 10" } else { "exit 1" }
            ),
        );
        #[cfg(windows)]
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        crate::testing::write_program(&path, &script);
        path
    }

    #[tokio::test]
    async fn a_capture_that_hangs_is_stopped_when_its_time_runs_out() {
        let dir = crate::testing::tempdir();
        let path = program(dir.path(), "exec sleep 10", "ping -n 11 127.0.0.1 > nul");
        let started = Instant::now();
        let result = run_capture(crate::util::command(path), Duration::from_secs(1)).await;
        assert!(matches!(result, Err(ApiError::Timeout(_))), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_program_left_holding_the_output_doesnt_hold_up_a_capture() {
        // It ends at once, but what it started holds its output and log
        // open for 30 s (on Windows, `ping` takes them however its own
        // output is sent).
        let dir = crate::testing::tempdir();
        let path =
            program(dir.path(), "echo made\nsleep 30 &", "echo made\nstart /b ping -n 31 127.0.0.1 > nul\nexit /b 0");
        let started = Instant::now();
        let (out, _) = run_capture(crate::util::command(path), Duration::from_secs(30)).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out).trim(), "made");
        assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    }

    /// A stopped capture has let go of what it wrote by the time it returns,
    /// so its caller can remove it: on Windows a file a program still holds
    /// can't be. The stand-in opens its file before it writes, and is
    /// stopped by writing too much, so it holds the file when it's stopped
    /// however long it takes to start (PowerShell has taken over 5 s).
    #[tokio::test]
    async fn a_stopped_capture_has_let_go_of_its_files() {
        let dir = crate::testing::tempdir();
        let held = dir.path().join("held.part");
        let cmd = if cfg!(windows) {
            let mut cmd = crate::util::command("powershell");
            let open = format!(
                "$f = [IO.File]::Open('{}', 'Create'); $out = [Console]::OpenStandardOutput(); \
                 $chunk = New-Object byte[] 1MB; while ($true) {{ $out.Write($chunk, 0, $chunk.Length) }}",
                held.display()
            );
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", &open]);
            cmd
        } else {
            let mut cmd = crate::util::command("sh");
            cmd.args(["-c", &format!("exec 3> '{}'; exec cat /dev/zero", held.display())]);
            cmd
        };
        let result = run_capture(cmd, Duration::from_secs(120)).await;
        assert!(matches!(&result, Err(ApiError::Failed(message)) if message.contains("more than")), "{result:?}");
        assert!(held.exists(), "the program never opened the file");
        std::fs::remove_file(&held).unwrap();
    }

    /// A stop takes what the program started with it. (Windows's job
    /// object is shown by the tests above: the stand-ins' `ping` would
    /// otherwise hold their runtime up as it shuts down.)
    #[cfg(unix)]
    #[tokio::test]
    async fn a_stopped_capture_stops_what_it_started() {
        let dir = crate::testing::tempdir();
        let ticks = dir.path().join("ticks");
        let script = format!("( while :; do echo tick >> '{}'; sleep 0.1; done ) &\nexec sleep 10", ticks.display());
        let path = program(dir.path(), &script, "");
        let result = run_capture(crate::util::command(path), Duration::from_secs(1)).await;
        assert!(matches!(result, Err(ApiError::Timeout(_))), "{result:?}");
        let size = || std::fs::metadata(&ticks).map(|m| m.len()).unwrap_or_default();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let stopped = size();
        assert!(stopped > 0, "the started program never ran");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(size(), stopped, "the started program still runs");
    }

    /// The streams each run of the stand-in FFmpeg in `dir` was given.
    fn ffmpeg_runs(dir: &Path) -> Vec<Vec<i64>> {
        let log = std::fs::read_to_string(dir.join("ffmpeg.log")).unwrap_or_default();
        log.lines()
            .map(|line| {
                let args: Vec<&str> = line.split_whitespace().map(|arg| arg.trim_matches('"')).collect();
                let mapped = args.windows(2).filter(|pair| pair[0] == "-map");
                mapped.filter_map(|pair| pair[1].strip_prefix("0:")?.parse().ok()).collect()
            })
            .collect()
    }

    fn extractions(extractor: &Extractor) -> u64 {
        extractor.metrics.subtitle_extractions.load(Ordering::Relaxed)
    }

    #[tokio::test]
    async fn subtitle_caches_are_whole_or_absent() {
        let dir = tempfile::tempdir().unwrap();
        let extractor = extractor_without_ffmpeg(dir.path());
        let subs = dir.path().join("subtitles");
        let srt = dir.path().join("movie.en.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();
        let name = srt.to_string_lossy().into_owned();

        // The conversion fails (no ffmpeg here): nothing is cached.
        assert!(extractor.subtitle(&name, None, Waits::Player).await.is_err());
        assert_eq!(std::fs::read_dir(&subs).unwrap().count(), 0);
        // A cache entry cut short (a crash, a full disk) is not served…
        let cached = subs.join(vtt_name(&format!("{}_sidecar", file_key(&srt).unwrap())));
        std::fs::write(&cached, "WEB").unwrap();
        assert!(extractor.subtitle(&name, None, Waits::Player).await.is_err());
        // …a whole one is.
        std::fs::write(&cached, "WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n").unwrap();
        assert!(extractor.subtitle(&name, None, Waits::Player).await.unwrap().contains("Hello"));
    }

    #[tokio::test]
    async fn a_subrip_file_says_where_its_lines_go() {
        if !crate::testing::has_ffmpeg() {
            return;
        }
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), "ffmpeg".into()));
        let srt = dir.path().join("movie.en.srt");
        let file = "1\n00:00:01,000 --> 00:00:02,000\n{\\an8}HARBOR\n\n2\n00:00:03,000 --> 00:00:04,000\n<i>Said</i>\n{sighs} here\n";
        std::fs::write(&srt, file).unwrap();
        // Kept by a version before this, which left places out.
        let before = format!("{}_sidecar.vtt", file_key(&srt).unwrap());
        std::fs::write(dir.path().join("subtitles").join(before), "WEBVTT\n\n00:01.000 --> 00:02.000\nHARBOR\n")
            .unwrap();
        let vtt = extractor.subtitle(&srt.to_string_lossy(), None, Waits::Player).await.unwrap();
        assert_eq!(
            vtt,
            "WEBVTT\n\n00:01.000 --> 00:02.000 line:0\nHARBOR\n\n00:03.000 --> 00:04.000\n<i>Said</i>\n{sighs} here\n"
        );
    }

    #[tokio::test]
    async fn embedded_subtitles_come_as_far_as_they_are_read() {
        use transcoder_api::StreamKind;
        let dir = tempfile::tempdir().unwrap();
        let extractor = extractor_without_ffmpeg(dir.path());
        let subs = dir.path().join("subtitles");
        let wait = Duration::from_millis(200);

        // An extraction that can't run (no ffprobe here) says so.
        let unknown = dir.path().join("unknown.mkv");
        std::fs::write(&unknown, "not really a movie").unwrap();
        assert!(extractor.subtitle_so_far(&unknown.to_string_lossy(), 2, wait, Waits::Player).await.is_err());

        // A file without Cues: FFmpeg reads all of it for the track, in a
        // pass that waits for its turn (every pass is taken here)...
        let movie = dir.path().join("movie.mp4");
        std::fs::write(&movie, "not really a movie either").unwrap();
        let streams = vec![
            matroska::tests::stream(0, StreamKind::Video, "h264"),
            matroska::tests::stream(1, StreamKind::Subtitle, "subrip"),
        ];
        extractor.prober.remember(
            &movie,
            MediaInfo { format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()), streams, ..Default::default() },
        );
        let (name, key) = (movie.to_string_lossy().into_owned(), file_key(&movie).unwrap());
        let passes = extractor.passes.hold(Path::new(&name)).await;
        let started = extractions(&extractor);
        assert_eq!(
            extractor.subtitle_so_far(&name, 1, wait, Waits::Player).await.unwrap(),
            ("WEBVTT\n\n".to_owned(), false)
        );
        eventually(|| extractor.file_locks.lock().get(&key).is_some_and(|held| held.lock.try_lock().is_err())).await;
        // ...then the cues it has read so far come at once (the pass may take
        // hours), the one being written left out, from that same extraction...
        std::fs::write(
            subs.join(format!("{key}_1.vtt.part")),
            "WEBVTT\r\n\r\n00:01.000 --> 00:02.000\r\nHello\r\n\r\n00:03.0",
        )
        .unwrap();
        let so_far = extractor.subtitle_so_far(&name, 1, Duration::from_secs(60), Waits::Player);
        let (text, complete) = tokio::time::timeout(Duration::from_secs(10), so_far).await.expect("at once").unwrap();
        assert_eq!((text.as_str(), complete), ("WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n\n", false));
        assert_eq!(extractions(&extractor), started + 1);
        // ...and once it's done, all of it.
        std::fs::write(
            subs.join(vtt_name(&format!("{key}_1"))),
            "WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n\n00:03.000 --> 00:04.000\nBye\n",
        )
        .unwrap();
        let (text, complete) = extractor.subtitle_so_far(&name, 1, wait, Waits::Player).await.unwrap();
        assert!(complete && text.contains("Bye"), "{text}");
        drop(passes);
    }

    #[tokio::test]
    async fn subtitles_read_through_the_cues_come_whole_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        let whole = "WEBVTT\n\n00:01.000 --> 00:02.500\nHello\n\n00:04.800 --> 00:05.800\nBefore the cluster\n\n\
            00:09.002 --> 00:09.002\nNo duration\n";

        // The first answer has all of it, so the player stops asking.
        let wait = Duration::from_secs(10);
        assert_eq!(extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap(), (whole.to_owned(), true));
        let cached = dir.path().join("subtitles").join(vtt_name(&format!("{key}_2")));
        assert_eq!(std::fs::read_to_string(cached).unwrap(), whole);
        // Whole-track requests read them the same way.
        assert!(extractor.subtitle(&name, Some(4), Waits::Player).await.unwrap().ends_with("\nHi\n"));
        assert!(
            matches!(extractor.subtitle(&name, Some(3), Waits::Player).await, Err(ApiError::BadRequest(_))),
            "PGS isn't text"
        );
    }

    /// A film at an address ([`crate::source`]) has its tracks read through
    /// its Cues, a range at a time, as a file's are.
    #[tokio::test(flavor = "multi_thread")]
    async fn subtitles_of_an_address_are_read_through_its_cues() {
        let dir = crate::testing::tempdir();
        let extractor = extractor_without_ffmpeg(dir.path());
        let served = crate::source::tests::serve(&matroska::tests::movie().write(dir.path())).await;
        extractor.prober.remember(&served.path(), matroska::tests::movie_media());
        let key = file_key(&served.path()).unwrap();
        let wait = Duration::from_secs(10);

        let (text, complete) = extractor.subtitle_so_far(&served.url, 2, wait, Waits::Player).await.unwrap();
        assert!(
            complete
                && text.contains(
                    "
Hello
"
                )
                && text.ends_with(
                    "
No duration
"
                ),
            "{text}"
        );
        assert!(dir.path().join("subtitles").join(vtt_name(&format!("{key}_2"))).is_file());
        assert!(extractor.subtitle(&served.url, Some(4), Waits::Player).await.unwrap().ends_with(
            "
Hi
"
        ));
        let (bytes, complete) = extractor
            .subtitle_matroska_so_far(&served.url, Some(3), wait, PictureStart::default(), false)
            .await
            .unwrap();
        assert!(complete && bytes.windows(10).any(|w| w == b"S_HDMV/PGS"));
        // Only a file is a subtitle file, a cover or a frame's.
        assert!(matches!(extractor.subtitle(&served.url, None, Waits::Player).await, Err(ApiError::NotFound(_))));
        assert!(matches!(extractor.cover(&served.url).await, Err(ApiError::NotFound(_))));
        let frame = ThumbnailRequest { path: served.url.clone(), ..Default::default() };
        assert!(matches!(extractor.thumbnail(&frame).await, Err(ApiError::NotFound(_))));
    }

    #[tokio::test]
    async fn tracks_of_a_file_are_read_side_by_side() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        let soon = Duration::from_secs(10);
        // While stream 2 is being extracted...
        let (finish, finished) = tokio::sync::oneshot::channel::<String>();
        let result = async move { Ok::<_, Arc<ApiError>>(Arc::new(finished.await.unwrap_or_default())) };
        let running = Extraction {
            id: u64::MAX,
            told: Arc::default(),
            waiting: Waiting::default(),
            result: result.boxed().shared(),
        };
        extractor.extractions.lock().insert(format!("{key}_2"), running);
        // ...stream 4 is read all the same,
        let ass =
            tokio::time::timeout(soon, extractor.subtitle(&name, Some(4), Waits::Player)).await.expect("not held up");
        assert!(ass.unwrap().ends_with("\nHi\n"));
        // and requests for stream 2 wait for that extraction rather than
        // start another one.
        let again = extractor.subtitle(&name, Some(2), Waits::Player);
        tokio::pin!(again);
        assert!(tokio::time::timeout(Duration::from_millis(200), &mut again).await.is_err(), "waits");
        let wait = Duration::from_millis(50);
        assert_eq!(
            extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap(),
            ("WEBVTT\n\n".to_owned(), false)
        );
        finish.send("WEBVTT\n\nread meanwhile\n".to_owned()).unwrap();
        assert_eq!(again.await.unwrap(), "WEBVTT\n\nread meanwhile\n");
        assert_eq!(extractions(&extractor), 1, "stream 4's");
    }

    #[tokio::test]
    async fn tracks_the_cues_list_come_whole_while_ffmpeg_reads_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        // FFmpeg reading the whole file for another of its tracks (one the
        // Cues can't give), or waiting for its turn to...
        let pass = Lock::acquire(&extractor.file_locks, &key);
        let _reading = pass.held.lock.lock().await;
        // ...the SubRip track still comes whole, read through the Cues, rather
        // than as far as that pass has got.
        let (text, complete) =
            extractor.subtitle_so_far(&name, 2, Duration::from_secs(10), Waits::Player).await.unwrap();
        assert!(complete && text.contains("Before the cluster"), "{text}");
    }

    #[tokio::test]
    async fn reads_go_on_when_their_requests_go_away() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        let cached = dir.path().join("subtitles").join(vtt_name(&format!("{key}_2")));
        // While other tracks being read take every turn...
        let turns = extractor.cue_reads.hold(Path::new(&name)).await;
        // ...a player asking for this one hears it isn't there yet, and asks
        // again,
        let wait = Duration::from_millis(50);
        for _ in 0..2 {
            assert_eq!(
                extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap(),
                ("WEBVTT\n\n".to_owned(), false)
            );
        }
        // and a whole-track request stops waiting (its client went away).
        assert!(tokio::time::timeout(wait, extractor.subtitle(&name, Some(2), Waits::Player)).await.is_err());
        // The one read they started goes on when its turn comes, to the
        // cache.
        drop(turns);
        eventually(|| cached.exists()).await;
        assert!(std::fs::read_to_string(&cached).unwrap().contains("Before the cluster"));
        assert_eq!(extractions(&extractor), 1, "one for all the requests");
        let (text, complete) = extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap();
        assert!(complete && text.contains("Before the cluster"), "{text}");
    }

    #[tokio::test]
    async fn long_passes_hold_up_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, _) = with_movie(dir.path());
        let soon = Duration::from_secs(10);
        // Every FFmpeg pass over a whole file taken (hours each on a slow
        // share)...
        let _passes = extractor.passes.hold(Path::new(&name)).await;
        // ...tracks read through the Cues come all the same...
        let subrip =
            tokio::time::timeout(soon, extractor.subtitle(&name, Some(2), Waits::Player)).await.expect("not held up");
        assert!(subrip.unwrap().contains("Hello"));
        // ...and quick FFmpeg runs don't wait for them (they fail here: no
        // FFmpeg).
        let srt = dir.path().join("movie.en.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();
        let srt = srt.to_string_lossy().into_owned();
        assert!(
            tokio::time::timeout(soon, extractor.subtitle(&srt, None, Waits::Player))
                .await
                .expect("not held up")
                .is_err()
        );
        assert!(tokio::time::timeout(soon, extractor.cover(&name)).await.expect("not held up").is_err());
    }

    #[tokio::test]
    async fn quick_runs_hold_up_no_pass() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false)));
        let (name, _) = movie_in(&extractor, dir.path(), &unplaced_movie());
        // Every quick FFmpeg run taken (thumbnails, cover art, subtitle
        // files)...
        let _quick = extractor.limiter.hold(Path::new(&name)).await;
        // ...a pass over a file whose Cues can't be read runs all the same
        // (and fails here).
        let pass =
            tokio::time::timeout(Duration::from_secs(30), extractor.subtitle(&name, Some(2), Waits::Player)).await;
        assert!(pass.expect("not held up").is_err());
        assert_eq!(ffmpeg_runs(dir.path()).first(), Some(&vec![2, 4]), "every text track at once");
    }

    #[tokio::test]
    async fn subtitles_read_through_the_cues_are_served_when_they_cant_be_cached() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        // Something in the way of the cache file (a full disk, a file in use).
        std::fs::create_dir(dir.path().join("subtitles").join(vtt_name(&format!("{key}_2")))).unwrap();
        // Served from memory, not left to FFmpeg (which would fail here).
        assert!(extractor.subtitle(&name, Some(2), Waits::Player).await.unwrap().contains("Before the cluster"));
    }

    #[tokio::test]
    async fn passes_that_ran_out_of_time_arent_run_again() {
        // A pass that fails is run again for the track asked for alone:
        // another track may be what FFmpeg couldn't convert...
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false)));
        let (name, _) = movie_in(&extractor, dir.path(), &unplaced_movie());
        assert!(matches!(extractor.subtitle(&name, Some(2), Waits::Player).await, Err(ApiError::Failed(_))));
        assert_eq!(ffmpeg_runs(dir.path()), [vec![2, 4], vec![2]]);
        // ...but not one that ran out of time: reading the file again would
        // take as long.
        let dir = crate::testing::tempdir();
        let mut slow = extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true));
        slow.pass_time = |_| Duration::from_secs(2);
        let slow = Arc::new(slow);
        let (name, _) = movie_in(&slow, dir.path(), &unplaced_movie());
        let started = Instant::now();
        assert!(matches!(slow.subtitle(&name, Some(2), Waits::Player).await, Err(ApiError::Timeout(_))));
        // Told when its time runs out, not when the stand-in would end (10 s).
        assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        assert_eq!(ffmpeg_runs(dir.path()), [vec![2, 4]]);
    }

    #[tokio::test]
    async fn a_failed_pass_is_told_rather_than_run_again() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false)));
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        let wait = Duration::from_millis(100);
        // A player's first look starts the pass (which fails here, run
        // again for the track alone)...
        let _ = extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await;
        eventually(|| extractor.extractions.lock().is_empty()).await;
        assert_eq!(ffmpeg_runs(dir.path()), [vec![2, 4], vec![2]]);
        // ...and the next ones hear why, rather than read the file again.
        for _ in 0..3 {
            assert!(matches!(extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await, Err(ApiError::Failed(_))));
        }
        assert!(matches!(extractor.subtitle(&name, Some(2), Waits::Player).await, Err(ApiError::Failed(_))));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 2);
        // Another track's failure isn't this one's.
        let track = format!("{key}_2");
        assert!(extractor.failed_pass(&track).is_some() && extractor.failed_pass(&format!("{key}_4")).is_none());
        // For a while: then a pass is tried again.
        set_back(&extractor, FAILED_PASS_KEPT);
        assert!(extractor.failed_pass(&track).is_none());
        assert!(extractor.subtitle(&name, Some(2), Waits::Player).await.is_err());
        assert_eq!(ffmpeg_runs(dir.path()).len(), 4);
        assert!(extractor.failed_pass(&track).is_some());
    }

    /// A share that drops as a track is read through the Cues says nothing of
    /// them: once it is back, the track is read through them, not by a pass
    /// over the whole file.
    #[tokio::test]
    async fn a_read_error_does_not_keep_a_track_from_its_cues() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        let (movie, away) = (PathBuf::from(&name), dir.path().join("away.mkv"));
        let media = Arc::new(matroska::tests::movie_media());
        let pictures = || PictureStart { media: Some(media.clone()), ..PictureStart::default() };

        let file = Found::now(&movie);
        std::fs::rename(&movie, &away).unwrap();
        assert!(extractor.through_cues(&file, &media, 2, &Waiting::new(Waits::Player)).await.unwrap().is_none());
        let track = format!("{key}_3");
        assert!(extractor.picture_extraction(&file, &track, Some(3), pictures()).result.await.is_err());
        assert!(extractor.unreadable.lock().is_empty());

        // FFmpeg isn't here to read them.
        std::fs::rename(&away, &movie).unwrap();
        extractor.failed_passes.lock().clear();
        let text = extractor.through_cues(&file, &media, 2, &Waiting::new(Waits::Player)).await.unwrap();
        assert!(text.is_some_and(|text| text.contains("Hello")));
        extractor.picture_extraction(&file, &track, Some(3), pictures()).result.await.unwrap();

        // Cues that say nothing of where the blocks are never do.
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        assert!(
            extractor
                .through_cues(&Found::now(Path::new(&name)), &media, 2, &Waiting::new(Waits::Player))
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(*extractor.unreadable.lock(), [(format!("{key}_2"), None)]);
    }

    /// FFmpeg fails the same way on a damaged file and on one whose share
    /// has dropped since it was probed: the second is read again soon.
    #[tokio::test]
    async fn a_file_that_cannot_be_read_now_is_read_again_soon() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), crate::testing::failing(dir.path())));
        let [movie, away, drops] = ["movie.mkv", "away.mkv", "drops"].map(|name| dir.path().join(name));
        std::fs::rename(unplaced_movie().write(dir.path()), &movie).unwrap();
        extractor.prober.remember(&movie, matroska::tests::movie_media());
        let (name, file) = (movie.to_string_lossy().into_owned(), Found::now(&movie));
        let srt = dir.path().join("movie.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();

        std::fs::write(&drops, b"").unwrap();
        let (track, ass) = (TextSource::Embedded(4), dir.path().join("burned.ass"));
        for asked in ["text", "pictures", "burned in"] {
            let media = Arc::new(matroska::tests::movie_media());
            let failed = match asked {
                "text" => extractor.subtitle(&name, Some(2), Waits::Player).await.map(|_| ()),
                "pictures" => extractor.subtitle_matroska(&name, None, Waits::Player).await.map(|_| ()),
                _ => extractor.extract_ass(&file, &media, &track, &ass).await,
            };
            assert!(matches!(&failed, Err(ApiError::Internal(_))), "{asked}: {failed:?}");
            std::fs::rename(&away, &movie).unwrap();
        }
        // Not at once: a player asks every few seconds.
        assert!(matches!(extractor.subtitle(&name, Some(2), Waits::Player).await, Err(ApiError::Internal(_))));
        set_back(&extractor, UNREAD_PASS_KEPT);
        // It is back, and damaged after all.
        std::fs::remove_file(&drops).unwrap();
        for failed in [
            extractor.subtitle(&name, Some(2), Waits::Player).await.map(|_| ()),
            extractor.extract_ass(&file, &Arc::new(matroska::tests::movie_media()), &track, &ass).await,
            extractor.subtitle(&srt.to_string_lossy(), None, Waits::Player).await.map(|_| ()),
        ] {
            assert!(matches!(failed, Err(ApiError::Failed(_))), "{failed:?}");
        }
        assert_eq!(extractor.failed_passes.lock().len(), 1);

        // Its log tells of a read error even where it can be read a moment
        // later.
        let cut = program(
            dir.path(),
            &format!("echo '{READ_ERROR}' >&2; exit 1"),
            &format!("echo {READ_ERROR}>&2& exit /b 1"),
        );
        let failed = run_capture(crate::util::command(cut), Duration::from_secs(30)).await.unwrap_err();
        assert_eq!(failure_kept(&failed), UNREAD_PASS_KEPT, "{failed:?}");
    }

    /// A Matroska file of a PGS track, as FFmpeg is writing it: its
    /// segment's size unknown, cut off `into` bytes into its second cluster;
    /// and where that cluster starts.
    fn mks_being_written(dir: &Path, into: usize) -> (Vec<u8>, usize) {
        let path = dir.join("whole.mks");
        let blocks = [
            mks::Block { time_ms: 1_000, duration_ms: 0, data: vec![0x16, 0, 1] },
            mks::Block { time_ms: 60_000, duration_ms: 0, data: vec![0x16, 0, 2] },
        ];
        mks::write(&path, "S_HDMV/PGS", &[], &blocks).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let segment = bytes.windows(4).position(|w| w == [0x18, 0x53, 0x80, 0x67]).unwrap();
        bytes[segment + 4..segment + 12].copy_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        let second = bytes.windows(4).enumerate().filter(|(_, w)| *w == [0x1F, 0x43, 0xB6, 0x75]).nth(1).unwrap().0;
        bytes.truncate(second + into);
        (bytes, second)
    }

    #[tokio::test]
    async fn picture_tracks_the_cues_list_come_whole_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (extractor, name, key) = with_movie(dir.path());
        let wait = Duration::from_secs(10);
        // The first answer is the whole track, read through the Cues, so the
        // player stops asking...
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.unwrap();
        assert!(complete);
        assert_eq!(mks::readable(&bytes), Some(bytes.len()));
        assert!(bytes.windows(10).any(|w| w == b"S_HDMV/PGS"));
        assert!(bytes.windows(9).any(|w| w == [0xA3, 0x87, 0x81, 0, 0, 0x80, 0x16, 0, 0]), "its block, at 1 s");
        // ...cached for every later request, whole ones too.
        let cached = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        assert_eq!(std::fs::read(&cached).unwrap(), bytes);
        assert_eq!(extractor.subtitle_matroska(&name, Some(3), Waits::Player).await.unwrap(), bytes);
        assert_eq!(
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.unwrap(),
            (bytes, true)
        );
        assert_eq!(extractions(&extractor), 1);
        // Text isn't pictures.
        let text = extractor.subtitle_matroska_so_far(&name, Some(2), wait, PictureStart::default(), false).await;
        assert!(matches!(text, Err(ApiError::BadRequest(_))), "{text:?}");
    }

    #[tokio::test]
    async fn picture_tracks_ffmpeg_copies_come_as_far_as_they_are_written() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true));
        extractor.header_wait = Duration::from_millis(500);
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        let wait = Duration::from_millis(100);
        // FFmpeg reads the file (its Cues don't place the blocks): before it
        // has written the track's header, a Matroska file with the track and
        // no block...
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.unwrap();
        assert_eq!((bytes, complete), (mks::header_only("S_HDMV/PGS"), false));
        eventually(|| !ffmpeg_runs(dir.path()).is_empty()).await;
        let log = std::fs::read_to_string(dir.path().join("ffmpeg.log")).unwrap();
        assert!(log.contains("-map 0:3") && log.contains("-flush_packets 1") && log.contains(".mks.part"), "{log}");
        // ...then what it has written, up to its last whole cluster.
        let (written, second) = mks_being_written(dir.path(), 5);
        std::fs::write(dir.path().join("subtitles").join(format!("{key}_3.mks.part")), &written).unwrap();
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.unwrap();
        assert_eq!((bytes.as_slice(), complete), (&written[..second], false));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1, "one copy for every request");
        assert_eq!(extractions(&extractor), 1);
    }

    #[tokio::test]
    async fn picture_tracks_come_from_where_the_player_is_and_the_rest_waits_for_playbacks_starting() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(80));
        // A first answer that would wait this long for the whole track...
        let wait = Duration::from_secs(20);
        // ...comes as soon as the pictures around where the player is (from
        // half a minute before it) are written, while a playback starts...
        let starting = background.start();
        let asked = Instant::now();
        let start = PictureStart { from_ms: 50_000, media: None, asked: true, waits: Waits::Player };
        let (bytes, complete) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert!(!complete && asked.elapsed() < Duration::from_secs(10));
        assert_eq!(picture_seconds(&bytes), (20..80).collect::<Vec<u8>>());
        // ...the rest once it has started, as the player asks again: whole,
        // in order of time.
        drop(starting);
        let cached = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        // Until it is over, and not only written: what stood in for it goes after
        // that, so that players are never without either.
        eventually(|| extractor.pictures.lock().is_empty()).await;
        assert!(cached.exists());
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.unwrap();
        assert!(complete);
        let seconds: Vec<u8> = bytes.windows(4).filter(|w| w[..3] == [0x80, 0x16, 0]).map(|w| w[3]).collect();
        assert_eq!(seconds, (0..80).collect::<Vec<u8>>());
        assert_eq!(extractions(&extractor), 1);
        assert!(!dir.path().join("subtitles").join(window_name(&format!("{key}_3"))).exists());
    }

    #[tokio::test]
    async fn players_elsewhere_have_the_pictures_there_read_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let wait = Duration::from_secs(20);
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        // A playback starts 10 s in: the pictures around there, the rest
        // held up while it starts...
        let starting = background.start();
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(10_000), false).await.unwrap();
        assert!(!complete);
        assert_eq!(picture_seconds(&bytes), (0..130).collect::<Vec<u8>>());
        // ...a player at 1:25 has those the read has there, without another
        // read...
        let read_there = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(85_000), false).await.unwrap();
        assert_eq!(picture_seconds(&read_there.0), (75..125).collect::<Vec<u8>>());
        let seek = || extractor.pictures.lock().get(&format!("{key}_3")).map(|e| e.seeks.latest.lock().is_some());
        assert_eq!(seek(), Some(false));
        // ...and a player that goes to 3:20 has the pictures there at once,
        // read beside it; a moment later, the same ones.
        let asked = Instant::now();
        let (there, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(200_000), false).await.unwrap();
        assert!(!complete && asked.elapsed() < Duration::from_secs(10));
        assert_eq!(picture_seconds(&there), (190..240).collect::<Vec<u8>>());
        let again = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(205_000), false).await.unwrap();
        assert_eq!(again, (there, false));
        assert_eq!(seek(), Some(true));
        // Back near where the read started: what it read there.
        let back = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(15_000), false).await.unwrap();
        assert_eq!(back, (bytes, false));
        // The whole track once the playback has started, from the same read.
        drop(starting);
        let cached = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        eventually(|| cached.exists()).await;
        assert_eq!(extractions(&extractor), 1);
    }

    #[tokio::test]
    async fn what_is_read_so_far_comes_in_order_of_time() {
        let stretch = |seconds: std::ops::Range<u8>, span: (i64, i64)| Stretch {
            codec: "S_HDMV/PGS",
            header: Vec::new(),
            blocks: seconds
                .map(|n| mks::Block { time_ms: i64::from(n) * 1_000, duration_ms: 0, data: vec![0x16, 0, n] })
                .collect(),
            span: Some(span),
        };
        let so_far = Mutex::new(SoFar::default());
        assert_eq!(so_far_bytes(&so_far).await, None, "nothing read yet");
        // Around the player, then after, then before.
        so_far.lock().add(stretch(40..44, (39_001, 44_000)));
        so_far.lock().add(stretch(44..60, (43_001, i64::MAX)));
        so_far.lock().add(stretch(0..2, (0, 2_000)));
        assert_eq!(so_far.lock().spans, [(39_001, i64::MAX), (0, 2_000)]);
        let bytes = so_far_bytes(&so_far).await.unwrap();
        let in_order: Vec<u8> = bytes.windows(4).filter(|w| w[..3] == [0x80, 0x16, 0]).map(|w| w[3]).collect();
        assert_eq!(in_order, [0, 1].into_iter().chain(40..60).collect::<Vec<u8>>());
        // The pictures around a player where all of them are read; none where
        // some may not be.
        assert_eq!(picture_seconds(&so_far.lock().around(50_000).unwrap()), (40..60).collect::<Vec<u8>>());
        assert_eq!(so_far.lock().around(20_000), None);
        assert_eq!(so_far.lock().around(5_000), None);
    }

    #[test]
    fn players_near_where_a_read_started_have_what_they_need() {
        let near_start = |from_ms, at_ms| near(from_ms, AROUND_START, at_ms);
        assert!(near_start(60_000, 60_000) && near_start(60_000, 45_000) && near_start(60_000, 120_000));
        assert!(!near_start(60_000, 44_999), "what shows there may have started before the read's");
        assert!(!near_start(60_000, 120_001), "too little ahead of the player");
        assert!(near_start(0, -5) && !near_start(i64::MAX, 0));
        assert!(near(60_000, AROUND_SEEK, 80_000) && !near(60_000, AROUND_SEEK, 80_001));
    }

    /// A read at a seek at `at_ms` as [`Extractor::seek`] leaves one: run as
    /// far as it goes on its own, and `ran_out` when it went over its time.
    fn seek_read(at_ms: i64, read: BoxFuture<'static, Option<Arc<Vec<u8>>>>, ran_out: bool) -> Seek {
        let read = read.shared();
        let _ = read.clone().now_or_never();
        let again = OnceLock::new();
        if ran_out {
            again.set(Instant::now()).unwrap();
        }
        Seek { at_ms, read, again: Arc::new(again) }
    }

    #[test]
    fn a_read_at_a_seek_answers_players_near_it_unless_it_went_over_its_time() {
        let got_pictures = seek_read(200_000, futures::future::ready(Some(Arc::new(vec![0x16]))).boxed(), false);
        let under_way = seek_read(200_000, futures::future::pending().boxed(), false);
        let got_nothing = seek_read(200_000, futures::future::ready(None).boxed(), false);
        let over_time = seek_read(200_000, futures::future::ready(None).boxed(), true);
        // Near where it read, one that has the pictures there, is still
        // reading them, or can't have them answers; one that went over its
        // time doesn't, so the next ask reads there again...
        assert!(got_pictures.answers(205_000) && under_way.answers(205_000) && got_nothing.answers(205_000));
        assert!(!over_time.answers(205_000));
        // ...at once, or a while after a read error...
        let unread = seek_read(200_000, futures::future::ready(None).boxed(), false);
        unread.again.set(Instant::now() + UNREAD_SEEK_KEPT).unwrap();
        assert!(unread.answers(205_000));
        // ...and away from there, none does.
        assert!([got_pictures, under_way, got_nothing, over_time].iter().all(|seek| !seek.answers(100_000)));
    }

    #[tokio::test]
    async fn a_player_near_a_read_at_a_seek_that_went_over_its_time_has_it_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let extractor = extractor_without_ffmpeg(dir.path());
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(600));
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        // The track's read holds up after the pictures around the player.
        let _seeking = Seeking::new(extractor.seeking.clone());
        extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(0), false).await.unwrap();
        let extraction = extractor.pictures.lock().get(&format!("{key}_3")).cloned().unwrap();
        let latest = || extraction.seeks.latest.lock().as_ref().map(|seek| seek.at_ms);
        // A read at 3:20 that got nothing, the blocks there unreadable: a
        // player near it has that answer, and nothing more is read...
        *extraction.seeks.latest.lock() = Some(seek_read(200_000, futures::future::ready(None).boxed(), false));
        extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(205_000), false).await.unwrap();
        assert_eq!(latest(), Some(200_000));
        // ...while one that went over its time, the disk busy, is read again.
        *extraction.seeks.latest.lock() = Some(seek_read(200_000, futures::future::ready(None).boxed(), true));
        let (there, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(205_000), false).await.unwrap();
        assert_eq!(latest(), Some(205_000));
        assert_eq!(picture_seconds(&there), (195..245).collect::<Vec<u8>>());
    }

    #[tokio::test]
    async fn a_read_at_a_seek_whose_file_cannot_be_probed_answers_for_a_while_only() {
        let dir = tempfile::tempdir().unwrap();
        let extractor = extractor_without_ffmpeg(dir.path());
        let movie = matroska::tests::pictures_every_second(600).write(dir.path());
        let file = extractor.prober.look_up(&movie, Waits::Player).await.unwrap();
        let result = futures::future::pending().boxed().shared();
        let extraction = PictureExtraction::new(7, 0, result, PictureRead::default());
        let start = PictureStart { from_ms: 200_000, asked: true, waits: Waits::Player, ..PictureStart::default() };
        let seek = extractor.seek(&extraction, &file, "film_3", 3, start.clone()).unwrap();
        // Two that ask at once share it.
        assert!(extractor.seek(&extraction, &file, "film_3", 3, start).unwrap().read.ptr_eq(&seek.read));
        assert!(seek.read.clone().await.is_none());
        assert!(seek.answers(200_000) && *seek.again.get().unwrap() <= Instant::now() + UNREAD_SEEK_KEPT);
    }

    /// The seconds of the pictures in a Matroska file of the track of
    /// [`matroska::tests::pictures_every_second`], in order: each picture's
    /// data (after its block's flags) ends in its second.
    fn picture_seconds(bytes: &[u8]) -> Vec<u8> {
        let mut found: Vec<u8> = bytes.windows(4).filter(|w| w[..3] == [0x80, 0x16, 0]).map(|w| w[3]).collect();
        found.sort_unstable();
        found
    }

    #[tokio::test]
    async fn the_pictures_around_the_player_stay_while_ffmpeg_copies_a_track_whose_cues_fail_past_them() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true)));
        let mut file = matroska::tests::pictures_every_second(600);
        // A cue well after them points at the video's block: the read fails
        // there, after a stretch past them.
        file.extra_cues.push((5, 500, 0, 0));
        let (name, key) = movie_in(&extractor, dir.path(), &file);
        let start = PictureStart { from_ms: 50_000, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        let (around, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, start.clone(), false).await.unwrap();
        assert!(!complete);
        assert_eq!(picture_seconds(&around), (20..170).collect::<Vec<u8>>());
        // Neither what FFmpeg writes meanwhile nor more of what was read: the
        // pictures the player was given stay until the track is whole.
        eventually(|| !ffmpeg_runs(dir.path()).is_empty()).await;
        let (written, _) = mks_being_written(dir.path(), 5);
        std::fs::write(dir.path().join("subtitles").join(format!("{key}_3.mks.part")), &written).unwrap();
        let again = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start.clone(), false).await.unwrap();
        assert_eq!(again, (around, false));
        // What was read is in that file, not in memory any more.
        let so_far = extractor.pictures.lock().get(&format!("{key}_3")).map(|e| e.so_far.clone()).unwrap();
        assert!(so_far.lock().track.is_none() && so_far.lock().blocks.is_empty() && !so_far.lock().writing);
        // Once FFmpeg's copy has come past them (2:50), what it has written:
        // the pictures after them as it goes on.
        let past: Vec<mks::Block> =
            (0..200).map(|n| mks::Block { time_ms: n * 1_000, duration_ms: 0, data: vec![0x16, 0, n as u8] }).collect();
        let part = dir.path().join("subtitles").join(format!("{key}_3.mks.part"));
        mks::write(&part, "S_HDMV/PGS", &[], &past).unwrap();
        let later = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert_eq!(later, (std::fs::read(&part).unwrap(), false));
    }

    #[test]
    fn the_readers_of_a_tracks_rest_step_aside_together_one_of_them_waiting() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        let (gate, busy, turn_back) = (Mutex::new(()), AtomicBool::new(true), AtomicBool::new(false));
        let (entered, waits, gone_on) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        // No time of its own: only the wait given to it lets it read on.
        let budget = matroska::Budget::new(u64::MAX, Duration::ZERO);
        // The one that waits has the turn back once a seek is over and the
        // turn comes.
        let wait = || {
            waits.fetch_add(1, Ordering::Relaxed);
            while !turn_back.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Duration::from_secs(60)
        };
        let gone_on_early = std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    entered.fetch_add(1, Ordering::Relaxed);
                    step_aside(&gate, || busy.load(Ordering::Relaxed), wait, &budget);
                    assert!(budget.check().is_ok(), "the read has the time it waited before any goes on");
                    gone_on.fetch_add(1, Ordering::Relaxed);
                });
            }
            while entered.load(Ordering::Relaxed) < 8 {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(100));
            // The seek is over, the turn not back yet: one that comes now
            // waits for it too.
            busy.store(false, Ordering::Relaxed);
            scope.spawn(|| {
                step_aside(&gate, || busy.load(Ordering::Relaxed), || unreachable!(), &budget);
                gone_on.fetch_add(1, Ordering::Relaxed);
            });
            std::thread::sleep(Duration::from_millis(100));
            let early = gone_on.load(Ordering::Relaxed);
            turn_back.store(true, Ordering::Relaxed);
            early
        });
        assert_eq!(gone_on_early, 0, "none goes on before the turn is back");
        assert_eq!((waits.into_inner(), gone_on.into_inner()), (1, 9), "one of them waits");
        // Nothing to step aside for: they go on at once.
        step_aside(&gate, || false, || unreachable!(), &budget);
    }

    #[tokio::test]
    async fn the_rest_of_a_track_holds_while_a_playback_starts() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(1_000));
        // A seek holds the rest up after the pictures around the player, a
        // playback starts meanwhile, and the rest waits for that too once the
        // seek is over.
        let seek = Seeking::new(extractor.seeking.clone());
        let start = PictureStart { from_ms: 0, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        let (around, complete) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert!(!complete);
        let starting = background.start();
        drop(seek);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let so_far = extractor.pictures.lock().get(&format!("{key}_3")).map(|e| e.so_far.clone()).unwrap();
        assert_eq!(so_far.lock().blocks.len(), picture_seconds(&around).len());
        drop(starting);
        let whole = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        eventually(|| whole.exists()).await;
    }

    #[tokio::test]
    async fn the_rest_of_a_track_lets_its_turn_go_while_it_waits() {
        let dir = tempfile::tempdir().unwrap();
        // One turn for reads through the Cues.
        let extractor = extractor_without_ffmpeg(dir.path());
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(1_000));
        // A read at a seek under way holds the track's rest up after the
        // pictures around the player, as it does between stretches: it lets
        // its turn go while it waits. (With nothing to wait for, it takes its
        // turn again at once, behind the reads that asked for it meanwhile:
        // a test file's rest is read too quickly to tell that from keeping
        // it.)
        let seeking = Seeking::new(extractor.seeking.clone());
        let start = PictureStart { from_ms: 0, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        let (_, complete) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert!(!complete);
        // A text track read through the Cues meanwhile has the turn.
        let asked = Instant::now();
        let (_, complete) = extractor.subtitle_so_far(&name, 2, Duration::from_secs(5), Waits::Player).await.unwrap();
        assert!(complete && asked.elapsed() < Duration::from_secs(5), "{:?}", asked.elapsed());
        // The rest goes on once the read at the seek is over.
        drop(seeking);
        let whole = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        eventually(|| whole.exists()).await;
    }

    #[tokio::test]
    async fn the_rest_of_a_track_lets_seeks_go_first_those_that_start_while_it_waits_for_its_turn_too() {
        let dir = tempfile::tempdir().unwrap();
        // One turn for reads through the Cues.
        let extractor = extractor_without_ffmpeg(dir.path());
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(1_000));
        let first_seek = Seeking::new(extractor.seeking.clone());
        let start = PictureStart { from_ms: 0, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        let (around, complete) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert!(!complete);
        // The rest reads nothing past the pictures around the player while
        // the seek goes on, and another read takes the turn it lets go of.
        let turn = extractor.cue_reads.hold(Path::new(&name)).await;
        let so_far = extractor.pictures.lock().get(&format!("{key}_3")).map(|e| e.so_far.clone()).unwrap();
        let read = picture_seconds(&around).len();
        assert_eq!(so_far.lock().blocks.len(), read);
        // Once the seek is over, the rest waits for that turn. A seek that
        // starts meanwhile goes first all the same: the rest gives the turn
        // back, and reads nothing more while that one lasts.
        drop(first_seek);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let second_seek = Seeking::new(extractor.seeking.clone());
        drop(turn);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(so_far.lock().blocks.len(), read);
        assert_eq!(extractor.cue_reads.left(Path::new(&name)), 1, "its turn given back");
        drop(second_seek);
        let whole = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        eventually(|| whole.exists()).await;
    }

    #[tokio::test]
    async fn no_seek_is_read_through_cues_that_fail_around_the_player() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true));
        extractor.header_wait = Duration::from_millis(500);
        let extractor = Arc::new(extractor);
        let mut file = matroska::tests::pictures_every_second(600);
        // A cue among those around the player points at the video's block.
        file.extra_cues.push((5, 60, 0, 0));
        let (name, key) = movie_in(&extractor, dir.path(), &file);
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_millis(100);
        extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(50_000), false).await.unwrap();
        eventually(|| !ffmpeg_runs(dir.path()).is_empty()).await;
        assert!(extractor.left_to_ffmpeg(&format!("{key}_3")));
        // A seek has what FFmpeg has copied, nothing read through those Cues.
        let (there, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(200_000), false).await.unwrap();
        assert!(!complete);
        assert_eq!(picture_seconds(&there), Vec::<u8>::new());
    }

    #[tokio::test]
    async fn reads_at_seeks_go_on_while_ffmpeg_copies_a_track_whose_cues_fail_past_the_player() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true)));
        let mut file = matroska::tests::pictures_every_second(600);
        file.extra_cues.push((5, 500, 0, 0));
        let (name, _) = movie_in(&extractor, dir.path(), &file);
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        let (around, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(50_000), false).await.unwrap();
        assert_eq!(picture_seconds(&around), (20..170).collect::<Vec<u8>>());
        eventually(|| !ffmpeg_runs(dir.path()).is_empty()).await;
        // The Cues gave the pictures around the player: a seek while FFmpeg
        // reads the file has those there, read through them at once.
        let (there, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(200_000), false).await.unwrap();
        assert!(!complete);
        assert_eq!(picture_seconds(&there), (190..240).collect::<Vec<u8>>());
    }

    #[tokio::test]
    async fn reads_at_seeks_wait_for_no_track_read_and_hold_an_answer_while_they_may_take() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let seek_wait = Duration::from_millis(500);
        extractor.seek_wait = seek_wait;
        let extractor = Arc::new(extractor);
        let (name, _) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let _starting = background.start();
        let wait = Duration::from_secs(20);
        let (window, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(10_000), false).await.unwrap();
        // Every read through the Cues under way, as many as there may be: a
        // player at 3:20 has the pictures there all the same.
        let _reads = extractor.cue_reads.hold(Path::new(&name)).await;
        let (there, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(200_000), false).await.unwrap();
        assert_eq!(picture_seconds(&there), (190..240).collect::<Vec<u8>>());
        // A read at a seek that can't start yet holds an answer up for as long
        // as such a read may take, as what the track's read has is elsewhere:
        // then that, and what is there when the player asks again.
        let held = extractor.seek_reads.hold(Path::new(&name)).await;
        let short = Duration::from_millis(100);
        let asked = Instant::now();
        let meanwhile = extractor.subtitle_matroska_so_far(&name, Some(3), short, at(100_000), false).await.unwrap();
        assert!(asked.elapsed() >= seek_wait && asked.elapsed() < Duration::from_secs(5), "{:?}", asked.elapsed());
        assert_eq!(meanwhile, (window, false));
        drop(held);
        let (later, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(100_000), false).await.unwrap();
        assert_eq!(picture_seconds(&later), (90..140).collect::<Vec<u8>>());
    }

    #[tokio::test]
    async fn players_that_read_a_track_once_wait_while_all_that_is_read_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.header_wait = Duration::from_secs(5);
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(10));
        // A read through the Cues that has taken its blocks out to write them.
        let (done, written) = tokio::sync::oneshot::channel::<()>();
        let result = async move { written.await.map_err(|e| Arc::new(ApiError::Internal(e.into()))) };
        let read = PictureRead::default();
        read.so_far.lock().writing = true;
        let extraction = PictureExtraction::new(7, 0, result.boxed().shared(), read);
        extractor.pictures.lock().insert(format!("{key}_3"), extraction);
        let once = Duration::from_millis(100);
        let asking = {
            let (extractor, name) = (extractor.clone(), name.clone());
            tokio::spawn(async move {
                extractor.subtitle_matroska_so_far(&name, Some(3), once, PictureStart::default(), true).await
            })
        };
        // Past its wait, it waits for the file rather than taking what it
        // finds meanwhile...
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!asking.is_finished());
        // ...and has it whole.
        let blocks = [mks::Block { time_ms: 1_000, duration_ms: 0, data: vec![0x16, 0, 1] }];
        let target = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        mks::write(&target, "S_HDMV/PGS", &[], &blocks).unwrap();
        done.send(()).unwrap();
        let (bytes, complete) = asking.await.unwrap().unwrap();
        assert!(complete);
        assert_eq!(bytes, std::fs::read(&target).unwrap());
    }

    #[tokio::test]
    async fn reads_at_seeks_go_one_at_a_time_and_a_replaced_one_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, _) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let wait = Duration::from_secs(20);
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let _starting = background.start();
        let (window, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(10_000), false).await.unwrap();
        // Reads at seeks wait for their turn: seeks to 3:20, 2:40 and 2:00
        // meanwhile, the last of which replaces the others.
        let turn = extractor.seek_reads.hold(Path::new(&name)).await;
        let mut seeks = Vec::new();
        for seconds in [200, 160, 120] {
            let (extractor, name) = (extractor.clone(), name.clone());
            seeks.push(tokio::spawn(async move {
                extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(seconds * 1_000), false).await.unwrap()
            }));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        drop(turn);
        let mut answers = Vec::new();
        for seek in seeks {
            answers.push(seek.await.unwrap().0);
        }
        // Those replaced have what the track's read has; the last, what is
        // there.
        assert_eq!((&answers[0], &answers[1]), (&window, &window));
        assert_eq!(picture_seconds(&answers[2]), (110..160).collect::<Vec<u8>>());
    }

    /// A stand-in for the copy of picture track 3 of `key`, read through the
    /// Cues from 10 s in: what it has read goes in what this gives back, and
    /// it isn't over while the sender is kept.
    fn copy_under_way(extractor: &Extractor, key: &str) -> (Arc<Mutex<SoFar>>, tokio::sync::oneshot::Sender<()>) {
        let (unfinished, never) = tokio::sync::oneshot::channel::<()>();
        let result = async move { never.await.map_err(|e| Arc::new(ApiError::Internal(e.into()))) };
        let read = PictureRead::default();
        let so_far = read.so_far.clone();
        extractor
            .pictures
            .lock()
            .insert(format!("{key}_3"), PictureExtraction::new(7, 10_000, result.boxed().shared(), read));
        (so_far, unfinished)
    }

    /// The pictures of [`matroska::tests::pictures_every_second`]'s track at
    /// `seconds`, read through the Cues from `from_ms` to the end.
    fn read_through(seconds: std::ops::Range<u8>, from_ms: i64) -> Stretch {
        let blocks =
            seconds.map(|n| mks::Block { time_ms: i64::from(n) * 1_000, duration_ms: 0, data: vec![0x16, 0, n] });
        Stretch { codec: "S_HDMV/PGS", header: Vec::new(), blocks: blocks.collect(), span: Some((from_ms, i64::MAX)) }
    }

    #[tokio::test]
    async fn an_answer_held_for_a_read_at_a_seek_comes_once_the_copy_has_the_pictures_there() {
        let dir = tempfile::tempdir().unwrap();
        let extractor = Arc::new(extractor_with(dir.path(), dir.path().join("no-ffmpeg")));
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let (so_far, _unfinished) = copy_under_way(&extractor, &key);
        // A read at 3:20 that can't start yet holds the answer...
        let _held = extractor.seek_reads.hold(Path::new(&name)).await;
        let asking = {
            let (extractor, name) = (extractor.clone(), name.clone());
            let at = PictureStart { from_ms: 200_000, media: None, asked: true, waits: Waits::Player };
            let wait = Duration::from_millis(100);
            tokio::spawn(async move { extractor.subtitle_matroska_so_far(&name, Some(3), wait, at, false).await })
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!asking.is_finished());
        // ...until the copy comes past there: what it has there, at once.
        let came = Instant::now();
        so_far.lock().add(read_through(130..250, 129_001));
        let (bytes, complete) = asking.await.unwrap().unwrap();
        assert!(!complete && came.elapsed() < Duration::from_secs(2), "{:?}", came.elapsed());
        assert_eq!(picture_seconds(&bytes), (190..240).collect::<Vec<u8>>());
    }

    #[tokio::test]
    async fn a_read_at_a_seek_that_gets_nothing_leaves_the_answer_to_what_the_copy_has_there() {
        let dir = tempfile::tempdir().unwrap();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.header_wait = Duration::from_millis(300);
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let (so_far, _unfinished) = copy_under_way(&extractor, &key);
        // Taken for another kind of file than Matroska, nothing is read at
        // 3:20, and the copy has nothing there yet: a header alone.
        let mp4 = Arc::new(MediaInfo { format_name: Some("mov,mp4,m4a,3gp,3g2,mj2".into()), ..Default::default() });
        let at = |from_ms: i64| PictureStart { from_ms, media: Some(mp4.clone()), asked: true, waits: Waits::Player };
        let wait = Duration::from_millis(100);
        let (first, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(200_000), false).await.unwrap();
        assert!(picture_seconds(&first).is_empty());
        // Once the copy has the pictures there, an ask near that read has
        // them, though the read is still the one there.
        so_far.lock().add(read_through(130..250, 129_001));
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(205_000), false).await.unwrap();
        assert!(!complete);
        assert_eq!(picture_seconds(&bytes), (195..245).collect::<Vec<u8>>());
    }

    #[tokio::test]
    async fn reads_a_player_waits_for_hold_background_work() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let at = |from_ms: i64| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let wait = Duration::from_secs(20);
        assert!(!background.held());
        // A track read through its Cues holds seek previews and the like
        // until a moment after it...
        extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(10_000), false).await.unwrap();
        let cached = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        eventually(|| cached.exists()).await;
        assert!(background.held());
        eventually(|| !background.held()).await;
        // ...and so does a read at a seek, beside a copy under way.
        std::fs::remove_file(&cached).unwrap();
        let (_so_far, _unfinished) = copy_under_way(&extractor, &key);
        let (there, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, at(200_000), false).await.unwrap();
        assert_eq!(picture_seconds(&there), (190..240).collect::<Vec<u8>>());
        assert!(background.held());
        eventually(|| !background.held()).await;
    }

    #[tokio::test]
    async fn a_text_track_read_through_the_cues_holds_background_work() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, _) = movie_in(&extractor, dir.path(), &matroska::tests::movie());
        assert!(!background.held());
        // A player's text track, read through the Cues, holds seek previews
        // and the like until a moment after it.
        let (_, complete) = extractor.subtitle_so_far(&name, 2, Duration::from_secs(10), Waits::Player).await.unwrap();
        assert!(complete);
        assert!(background.held());
        eventually(|| !background.held()).await;
    }

    #[test]
    fn spans_start_with_the_track_and_are_none_when_they_cant_be_told() {
        let stretch = |span, whole_ms| {
            let found = matroska::PictureTracks {
                tick_ns: 1_000_000,
                whole_ms,
                tracks: vec![matroska::SubtitleTrack {
                    stream_index: 3,
                    codec: "S_HDMV/PGS",
                    header: Vec::new(),
                    blocks: Vec::new(),
                }],
                reads: 0,
                bytes_read: 0,
                more: true,
                span,
            };
            let media = MediaInfo { start_ms: Some(1_000), ..Default::default() };
            stretch_of(found, &media, 3).unwrap().span
        };
        // From the file's start: from the track's, whenever the file starts.
        assert_eq!(stretch(Some((0, 5_000)), true), Some((i64::MIN, 4_000)));
        assert_eq!(stretch(Some((2_001, u64::MAX)), true), Some((1_001, i64::MAX)));
        assert_eq!(stretch(None, true), None);
        // Times FFmpeg's can't be told from: no span, and no error.
        assert_eq!(stretch(Some((2_001, 5_000)), false), None);
    }

    #[tokio::test]
    async fn players_that_read_a_track_once_have_all_that_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.background = Some(background.clone());
        let extractor = Arc::new(extractor);
        let (name, _) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(250));
        let wait = Duration::from_secs(20);
        let _starting = background.start();
        let start = PictureStart { from_ms: 10_000, media: None, asked: true, waits: Waits::Player };
        let (around, _) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        // A player that reads it once, and says nothing of where it is: after
        // a wait for all of it, what the read has so far, the same pictures
        // while it waits for the playback to start.
        let once = Duration::from_millis(300);
        let asked = Instant::now();
        let (all, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), once, PictureStart::default(), true).await.unwrap();
        assert!(!complete && asked.elapsed() >= once);
        assert_eq!(picture_seconds(&all), picture_seconds(&around));
    }

    #[tokio::test]
    async fn picture_tracks_need_no_probe_with_the_callers_media() {
        let dir = tempfile::tempdir().unwrap();
        let extractor = extractor_without_ffmpeg(dir.path());
        let name = matroska::tests::movie().write(dir.path()).to_string_lossy().into_owned();
        let wait = Duration::from_secs(10);
        // No ffprobe here: without the media, no copy...
        assert!(
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.is_err()
        );
        // ...with it, the track read through the Cues.
        let media = MediaInfo { duration_ms: Some(10_000), start_ms: Some(0), ..matroska::tests::movie_media() };
        let start = PictureStart::new(Some(0), Some(media.clone()));
        let (bytes, complete) = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert!(complete && bytes.windows(10).any(|w| w == b"S_HDMV/PGS"));
        // Media that doesn't say when the file starts is no use.
        assert!(PictureStart::new(None, Some(MediaInfo { start_ms: None, ..media })).media.is_none());
    }

    #[tokio::test]
    async fn picture_copies_by_ffmpeg_wait_for_playbacks_starting() {
        let dir = crate::testing::tempdir();
        let background = Background::new();
        let mut extractor = extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false));
        extractor.background = Some(background.clone());
        extractor.header_wait = Duration::from_millis(300);
        let extractor = Arc::new(extractor);
        let (name, _) = movie_in(&extractor, dir.path(), &unplaced_movie());
        // While a playback starts, FFmpeg doesn't read the file (the
        // playback reads the same disk)...
        let starting = background.start();
        let wait = Duration::from_millis(100);
        let (bytes, complete) =
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await.unwrap();
        assert_eq!((bytes, complete), (mks::header_only("S_HDMV/PGS"), false));
        assert!(ffmpeg_runs(dir.path()).is_empty());
        // ...then it does.
        drop(starting);
        eventually(|| !ffmpeg_runs(dir.path()).is_empty()).await;
    }

    #[tokio::test]
    async fn a_failed_picture_copy_is_told_rather_than_run_again() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false)));
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        let wait = Duration::from_millis(100);
        assert!(matches!(
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, PictureStart::default(), false).await,
            Err(ApiError::Failed(_))
        ));
        for _ in 0..3 {
            assert!(matches!(
                extractor.subtitle_matroska(&name, Some(3), Waits::Player).await,
                Err(ApiError::Failed(_))
            ));
        }
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
        assert!(!dir.path().join("subtitles").join(format!("{key}_3.mks.part")).exists(), "nothing left behind");
        // A subtitle file of its own is copied whole by FFmpeg (which fails here).
        let sup = dir.path().join("movie.en.sup");
        std::fs::write(&sup, b"PG").unwrap();
        assert!(extractor.subtitle_matroska(&sup.to_string_lossy(), None, Waits::Player).await.is_err());
        let log = std::fs::read_to_string(dir.path().join("ffmpeg.log")).unwrap();
        assert!(log.lines().nth(1).is_some_and(|run| run.contains("-map 0:s:0")), "{log}");
    }

    #[tokio::test]
    async fn passes_keep_their_outputs_from_being_pruned() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true));
        extractor.keep_fresh = Duration::from_millis(50);
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        let part = dir.path().join("subtitles").join(format!("{key}_4.vtt.part"));
        std::fs::write(&part, "WEBVTT\n").unwrap();
        crate::testing::set_age(&part, Duration::from_secs(4 * 3600));
        // A track with no cue for hours, its pass still running, is marked as
        // being written...
        let pass = extractor.extraction(&Found::now(Path::new(&name)), 2, Waits::Player);
        eventually(|| {
            let modified = std::fs::metadata(&part).and_then(|m| m.modified());
            modified.is_ok_and(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(3600))
        })
        .await;
        // ...so the cache's pruning, which takes old temporaries for abandoned
        // ones, keeps it.
        let policy = crate::cache::Policy { max_age: Duration::from_secs(3600), max_bytes: u64::MAX };
        crate::cache::prune(&dir.path().join("subtitles"), &policy, SystemTime::now() + Duration::from_secs(60));
        assert!(part.exists());
        drop(pass);
    }

    /// FFmpeg and ffprobe from PATH, and the media facts of `path`.
    async fn tools(path: &Path) -> (Arc<Ffmpeg>, Arc<Prober>, Arc<Metrics>, Arc<MediaInfo>) {
        let caps =
            transcoder_api::Capabilities { ffmpeg_available: true, ffprobe_available: true, ..Default::default() };
        let ff =
            Arc::new(Ffmpeg { ffmpeg: "ffmpeg".into(), ffprobe: "ffprobe".into(), caps, segment_times_relative: true });
        let metrics = Arc::new(Metrics::default());
        let prober = Arc::new(Prober::new(ff.clone(), metrics.clone(), 1));
        let media = prober.probe(path).await.expect("ffprobe reads it");
        (ff, prober, metrics, media)
    }

    /// Room to read every track of a real file, however many it has.
    fn no_limit() -> matroska::Budget {
        matroska::Budget::new(u64::MAX, Duration::from_secs(3600))
    }

    /// Every text track of a local Matroska file, read through its Cues,
    /// is what FFmpeg extracts, byte for byte:
    /// `BOSH_TEST_MKV=<file> cargo test -p bosh-transcoder cues_match_ffmpeg -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn cues_match_ffmpeg() {
        let path = PathBuf::from(std::env::var("BOSH_TEST_MKV").expect("set BOSH_TEST_MKV"));
        let dir = tempfile::tempdir().unwrap();
        let (ff, _, _, media) = tools(&path).await;
        let streams: Vec<i64> = media.streams.iter().filter(|s| s.is_text_subtitle()).map(|s| s.index).collect();
        let started = Instant::now();
        let ours = cue_tracks(&path, &media, &streams, &no_limit()).expect("the cues list the subtitles");
        println!("{} tracks through the cues in {:?}", ours.len(), started.elapsed());
        let theirs = |index: &i64| dir.path().join(format!("{index}.vtt"));
        let mut cmd = ff.command();
        cmd.args(["-loglevel", "error", "-y"]).args(input_options(&path)).arg("-i").arg(input_arg(&path));
        for index in &streams {
            cmd.args(["-map", &format!("0:{index}"), "-c:s", "webvtt", "-f", "webvtt"]).arg(theirs(index));
        }
        let started = Instant::now();
        run_capture(cmd, Duration::from_secs(20 * 60)).await.expect("ffmpeg extracts them");
        println!("{} tracks by ffmpeg in {:?}", streams.len(), started.elapsed());
        for (index, text) in &ours {
            let theirs = std::fs::read_to_string(theirs(index)).unwrap();
            assert_eq!(text, &theirs, "stream {index}");
            println!("stream {index}: {} cues, identical", text.matches(" --> ").count());
        }
    }

    /// How long reading a file's text tracks through its Cues takes, and how
    /// much it reads, with no FFmpeg pass: the first track, then all of them
    /// (or each of `BOSH_TEST_STREAMS=3,5`):
    /// `BOSH_TEST_MKV=<file> cargo test -p bosh-transcoder cues_reading_time -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn cues_reading_time() {
        let path = PathBuf::from(std::env::var("BOSH_TEST_MKV").expect("set BOSH_TEST_MKV"));
        let (_, _, _, media) = tools(&path).await;
        let streams: Vec<i64> = media.streams.iter().filter(|s| s.is_text_subtitle()).map(|s| s.index).collect();
        let only = std::env::var("BOSH_TEST_STREAMS").ok();
        let runs: Vec<Vec<i64>> = match &only {
            Some(list) => list.split(',').map(|s| vec![s.trim().parse().expect("stream indexes")]).collect(),
            None => vec![streams[..1].to_vec(), streams.clone()],
        };
        for wanted in runs {
            let started = Instant::now();
            let budget = no_limit();
            let found = matroska::text_tracks(&path, &media, &wanted, &budget).expect("the cues list the subtitles");
            let took = started.elapsed();
            let (reads, kb) = (found.reads, found.bytes_read / 1024);
            let blocks: usize = found.tracks.iter().map(|t| t.blocks.len()).sum();
            let vtt = as_webvtt(found, &media, &budget).unwrap();
            println!(
                "stream(s) {:?}: {blocks} subtitles in {took:?} ({reads} reads, {kb} KB), {} KB of WebVTT",
                if wanted.len() > 3 { format!("{} tracks", wanted.len()) } else { format!("{wanted:?}") },
                vtt.iter().map(|(_, t)| t.len()).sum::<usize>() / 1024
            );
        }
    }

    /// Stream 2, a SubRip track, as read through the Cues: blocks of
    /// `(time, duration, text)` in ticks of `tick_ns`.
    fn read(tick_ns: u64, blocks: &[(i64, u64, &str)]) -> matroska::TextTracks {
        let blocks = blocks
            .iter()
            .map(|&(time, duration, text)| matroska::TextBlock { time, duration, data: text.as_bytes().to_vec() })
            .collect();
        let track =
            matroska::SubtitleTrack { stream_index: 2, codec: webvtt::TextCodec::Subrip, header: Vec::new(), blocks };
        let whole_ms = tick_ns.is_multiple_of(1_000_000);
        matroska::TextTracks {
            tick_ns,
            whole_ms,
            tracks: vec![track],
            reads: 0,
            bytes_read: 0,
            more: false,
            span: None,
        }
    }

    /// Cue times are FFmpeg's: the file's start time taken off, block times
    /// rounded to microseconds and then to milliseconds, half away from zero.
    #[test]
    fn cue_times_are_ffmpegs() {
        let vtt = |found, start_ms| {
            let media = MediaInfo { start_ms, ..Default::default() };
            as_webvtt(found, &media, &no_limit()).map(|mut tracks| tracks.remove(0).1)
        };
        // Ticks of a millisecond, a file starting at 5.5 s.
        let found = read(1_000_000, &[(5_500, 1_000, "first"), (6_000, 1_500, "second")]);
        let first = "WEBVTT\n\n00:00.000 --> 00:01.000\nfirst\n\n00:00.500 --> 00:02.000\nsecond\n";
        assert_eq!(vtt(found, Some(5_500)).unwrap(), first);
        // Ticks of 100 µs: 0.5 ms is 1 ms, and so is 1.4 ms.
        let found = read(100_000, &[(5, 10, "half"), (14, 5, "rounded")]);
        let rounded = "WEBVTT\n\n00:00.001 --> 00:00.002\nhalf\n\n00:00.001 --> 00:00.002\nrounded\n";
        assert_eq!(vtt(found, None).unwrap(), rounded);
        // Ticks of 333333 ns: 3 of them are 999.999 µs, so 1000, so 1 ms...
        let found = read(333_333, &[(3, 3, "third")]);
        assert_eq!(vtt(found, None).unwrap(), "WEBVTT\n\n00:00.001 --> 00:00.002\nthird\n");
        // ...and 500003 of them, 166667.499999 ms, are 166667500 µs, so
        // 166668 ms (not 166667, as rounded at once).
        let found = read(333_333, &[(500_003, 3, "twice")]);
        assert_eq!(vtt(found, None).unwrap(), "WEBVTT\n\n02:46.668 --> 02:46.669\ntwice\n");
        // With such ticks, a start the media info has in milliseconds
        // (1.833332 s as 1833) may not be FFmpeg's: left to it. So is the
        // start of 0 that ffprobe gives most files with audio or video,
        // which may be a fraction of a millisecond.
        let found = read(333_333, &[(5_500, 3, "a")]);
        assert_eq!(vtt(found, Some(1_833)).unwrap_err(), "the file's start isn't known to the microsecond");
        let found = read(333_333, &[(3, 3, "third")]);
        assert_eq!(vtt(found, Some(0)).unwrap_err(), "the file's start isn't known to the microsecond");
        // A cue before the start, or going back in time: FFmpeg's muxer
        // would shift or refuse them, so they are left to it too.
        assert!(vtt(read(1_000_000, &[(5_000, 100, "early")]), Some(5_500)).is_err());
        assert!(vtt(read(1_000_000, &[(2_000, 100, "b"), (1_000, 100, "a")]), None).is_err());
        assert!(vtt(read(1_000_000, &[(1_000, 100, "a"), (1_000, 100, "b")]), None).is_ok(), "at once");
    }

    #[test]
    fn cues_too_long_or_too_late_are_left_to_ffmpeg() {
        let media = MediaInfo::default();
        let vtt = |found| as_webvtt(found, &media, &no_limit()).map(|mut tracks| tracks.remove(0).1);
        // FFmpeg keeps how long a cue lasts in 32 bits of milliseconds.
        let longest = vtt(read(1_000_000, &[(0, 0xFFFF_FFFF, "a")])).unwrap();
        assert_eq!(longest, "WEBVTT\n\n00:00.000 --> 1193:02:47.295\na\n");
        assert!(vtt(read(1_000_000, &[(0, 0x1_0000_0000, "a")])).is_err());
        assert!(vtt(read(1_000_000, &[(0, u64::MAX, "a")])).is_err());
        assert!(vtt(read(1_000_000, &[(i64::MAX, 1, "a")])).is_err(), "too far to tell in microseconds");
        assert!(vtt(read(u64::MAX, &[(1, 1, "a")])).is_err(), "a timestamp scale out of range");
    }

    #[test]
    fn rescaling_rounds_like_ffmpeg() {
        let (ms, us, ns) = ((1, 1000), (1, 1_000_000), (1, 1_000_000_000));
        assert_eq!(rescale(1_500, ms, us), Some(1_500_000));
        assert_eq!(rescale(1_500, us, ms), Some(2), "half away from zero");
        assert_eq!(rescale(-1_500, us, ms), Some(-2));
        assert_eq!(rescale(1_499, us, ms), Some(1));
        assert_eq!(rescale(3, (100_000, 1_000_000_000), ms), Some(0), "0.3 ms");
        assert_eq!(rescale(6_500_000, ns, ms), Some(7));
        assert_eq!(rescale(i64::MAX / 2, ms, us), None, "too far to tell");
    }

    #[test]
    fn whole_file_passes_get_time_for_big_files() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("small.mkv");
        std::fs::write(&small, b"tiny").unwrap();
        assert_eq!(pass_timeout(5), Duration::from_secs(20 * 60));
        assert_eq!(pass_timeout(5_000_000_000), Duration::from_secs(20 * 60));
        assert_eq!(pass_timeout(77_098_924_052), Duration::from_secs(7_709), "a 77 GB 4K remux: over 2 hours");
        // A picture track's read through the Cues: a minute, or as long as
        // FFmpeg would take at 100 MB/s.
        assert_eq!(picture_read_timeout(&Found::now(&small)), Duration::from_secs(60));
        assert_eq!(picture_read_time(1_100_000_000), Duration::from_secs(60), "an episode");
        assert_eq!(picture_read_time(81_700_000_000), Duration::from_secs(817), "a remux: over 13 minutes");
    }

    #[test]
    fn charset_guess() {
        assert_eq!(guess_charset("héllo".as_bytes()), None);
        assert_eq!(guess_charset(&[b'h', 0xE9, b'l']), Some("CP1252"));
        assert_eq!(guess_charset(&[0xFF, 0xFE, b'h', 0]), None);
        // A first megabyte that cuts "é" in two.
        assert_eq!(guess_charset(&"hé".as_bytes()[..2]), None);
    }

    #[tokio::test]
    async fn subtitle_files_too_big_to_be_text_are_refused_unread() {
        let dir = tempfile::tempdir().unwrap();
        let extractor = extractor_without_ffmpeg(dir.path());
        let sup = dir.path().join("movie.en.sup");
        let name = sup.to_string_lossy().into_owned();
        std::fs::File::create(&sup).unwrap().set_len(MAX_SUBTITLE_FILE + 1).unwrap();
        // Refused as it is, neither read nor given to FFmpeg (not there).
        match extractor.subtitle(&name, None, Waits::Player).await {
            Err(ApiError::BadRequest(message)) => assert!(message.contains("64 MB at most"), "{message}"),
            other => panic!("{other:?}"),
        }
        // One just small enough goes to FFmpeg, its charset told from its start.
        std::fs::File::options().write(true).open(&sup).unwrap().set_len(MAX_SUBTITLE_FILE).unwrap();
        assert!(matches!(extractor.subtitle(&name, None, Waits::Player).await, Err(ApiError::Internal(_))));
        assert_eq!(first_bytes(&sup, CHARSET_SAMPLE).unwrap().len() as u64, CHARSET_SAMPLE);
    }

    /// The synthetic film in the folder `name` of `dir`, made here.
    fn movie_at(extractor: &Extractor, dir: &Path, name: &str, file: &matroska::tests::TestFile) -> (String, String) {
        let dir = dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        movie_in(extractor, &dir, file)
    }

    /// Tracks, subtitle files and fonts read from a share that hangs hold its
    /// own turns alone: those on other drives are read meanwhile.
    #[tokio::test]
    async fn a_share_that_hangs_in_a_read_holds_up_no_other_drive() {
        let dir = crate::testing::tempdir();
        let (share, hung) = crate::probe::HungShare::reads(dir.path());
        let extractor = extractor_without_ffmpeg(dir.path());
        let (stuck, _) = movie_at(&extractor, dir.path(), "hung/a", &matroska::tests::movie());
        let (name, _) = movie_in(&extractor, dir.path(), &matroska::tests::movie());
        let ask = |path: &str, stream: Option<i64>, waits| {
            let (extractor, path) = (extractor.clone(), path.to_owned());
            tokio::spawn(async move { extractor.subtitle(&path, stream, waits).await })
        };
        let soon = Duration::from_secs(10);

        // One read at a time for players here, and one in the background.
        for stream in [2, 4] {
            ask(&stuck, Some(stream), Waits::Player);
        }
        eventually(|| share.held() == 1).await;
        let text = tokio::time::timeout(soon, extractor.subtitle(&name, Some(2), Waits::Player)).await;
        assert!(text.expect("not held up").unwrap().contains("Hello"));
        let (behind, _) = movie_at(&extractor, dir.path(), "hung/b", &matroska::tests::movie());
        for stream in [2, 4] {
            ask(&behind, Some(stream), Waits::Background);
        }
        eventually(|| share.held() == 2).await;

        // Subtitle files, and the fonts attached to a film.
        let subtitle = |dir: &Path, n: usize| {
            let file = dir.join(format!("{n}.vtt"));
            std::fs::write(&file, "WEBVTT\n\n00:01.000 --> 00:02.000\nHello\n").unwrap();
            file.to_string_lossy().into_owned()
        };
        for n in 0..6 {
            ask(&subtitle(&hung, n), None, Waits::Player);
        }
        eventually(|| share.held() == 2 + ASKED_AT_ONCE).await;
        let text = tokio::time::timeout(soon, ask(&subtitle(dir.path(), 0), None, Waits::Player)).await;
        assert!(text.expect("not held up").unwrap().unwrap().contains("Hello"));
        let file = Found::now(Path::new(&name));
        let fonts = extractor.attached_fonts(&file);
        assert_eq!(tokio::time::timeout(soon, fonts).await.expect("not held up"), None);
        assert_eq!(share.most(), 2 + ASKED_AT_ONCE);
    }

    /// FFmpeg's passes over files on one drive leave other drives theirs.
    #[tokio::test]
    async fn passes_over_one_drive_hold_up_none_over_another() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true)));
        let ask = |name: &str| {
            let (name, _) = movie_at(&extractor, dir.path(), name, &unplaced_movie());
            let extractor = extractor.clone();
            tokio::spawn(async move { extractor.subtitle(&name, Some(2), Waits::Player).await })
        };
        let hung = ["hung/a", "hung/b", "hung/c"].map(ask);
        eventually(|| ffmpeg_runs(dir.path()).len() == PASSES).await;
        let other = ask("other");
        let runs = async { eventually(|| ffmpeg_runs(dir.path()).len() == PASSES + 1).await };
        // Each of those under way takes ten seconds.
        tokio::time::timeout(Duration::from_secs(8), runs).await.expect("not held up");
        for asked in hung.iter().chain([&other]) {
            asked.abort();
        }
    }

    /// The rest of picture tracks waits for a read at a player elsewhere, but
    /// not for good where that one's drive doesn't answer.
    #[tokio::test]
    async fn a_seek_on_a_share_that_hangs_holds_up_other_tracks_for_a_moment() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.seek_wait = Duration::from_millis(300);
        let extractor = Arc::new(extractor);
        let pictures = matroska::tests::pictures_every_second(1_000);
        let (stuck, _) = movie_at(&extractor, dir.path(), "hung/a", &pictures);
        let at = |from_ms| PictureStart { from_ms, media: None, asked: true, waits: Waits::Player };
        let ask = |from_ms| {
            let (extractor, stuck) = (extractor.clone(), stuck.clone());
            tokio::spawn(async move {
                extractor.subtitle_matroska_so_far(&stuck, Some(3), Duration::ZERO, at(from_ms), false).await
            })
        };
        ask(0);
        eventually(|| share.held() == 1).await;
        ask(600_000);
        eventually(|| share.held() == 2).await;

        let (name, key) = movie_in(&extractor, dir.path(), &pictures);
        extractor.subtitle_matroska_so_far(&name, Some(3), Duration::from_secs(5), at(0), false).await.unwrap();
        let whole = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        let read = eventually(|| whole.exists());
        tokio::time::timeout(Duration::from_secs(10), read).await.expect("not held up");
        assert_eq!(share.held(), 2, "still stuck");
    }

    /// A read through the Cues that ran out of time says the disk was busy, not
    /// that the Cues can't give the track: they're tried again after a while,
    /// and not at each request.
    #[tokio::test]
    async fn a_track_that_took_too_long_is_read_through_its_cues_again_later() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.cue_read_time = Duration::ZERO;
        let (name, key) = movie_at(&extractor, dir.path(), "hung", &matroska::tests::movie());
        let (file, media) = (Found::now(Path::new(&name)), Arc::new(matroska::tests::movie_media()));
        let player = Waiting::new(Waits::Player);
        {
            let read = extractor.through_cues(&file, &media, 2, &player);
            tokio::pin!(read);
            // The share answers only once the read is past its time.
            let slow = async {
                eventually(|| share.held() == 1).await;
                let since = Instant::now();
                eventually(|| since.elapsed() > Duration::from_millis(5)).await;
                share.answers(true);
            };
            assert!(tokio::join!(read, slow).0.unwrap().is_none());
        }

        extractor.cue_read_time = CUE_READ_TIME;
        let track = format!("{key}_2");
        tokio::time::pause();
        tokio::time::advance(OUT_OF_TIME_KEPT - Duration::from_secs(1)).await;
        assert!(extractor.left_to_ffmpeg(&track));
        assert!(extractor.through_cues(&file, &media, 2, &player).await.unwrap().is_none());
        tokio::time::advance(Duration::from_secs(1)).await;
        let text = extractor.through_cues(&file, &media, 2, &player).await.unwrap();
        assert!(text.is_some_and(|text| text.contains("Hello")));
    }

    /// Fonts a file couldn't be read for aren't kept as none, and a read that
    /// doesn't end keeps a job waiting for a while alone.
    #[tokio::test]
    async fn fonts_that_could_not_be_read_are_read_for_the_next_job() {
        let dir = crate::testing::tempdir();
        let (share, hung) = crate::probe::HungShare::reads(dir.path());
        let extractor = extractor_without_ffmpeg(dir.path());
        let with_font = matroska::tests::with_attachments(&[("a.otf", "font/otf", b"one".as_slice())]);
        let [movie, away, stuck] = [dir.path().join("a.mkv"), dir.path().join("away.mkv"), hung.join("a.mkv")];
        for file in [&movie, &stuck] {
            std::fs::write(file, &with_font).unwrap();
        }
        let found = Found::now(&movie);
        std::fs::rename(&movie, &away).unwrap();
        assert_eq!(extractor.attached_fonts(&found).await, None);
        std::fs::rename(&away, &movie).unwrap();
        assert!(extractor.attached_fonts(&found).await.is_some_and(|fonts| fonts.join("0.otf").exists()));

        let found = Found::now(&stuck);
        let reading = {
            let (extractor, found) = (extractor.clone(), found.clone());
            tokio::spawn(async move { extractor.attached_fonts(&found).await })
        };
        eventually(|| share.held() == 1).await;
        tokio::time::pause();
        tokio::time::advance(FONTS_WAIT).await;
        assert_eq!(reading.await.unwrap(), None);
        // The read goes on, for the next.
        tokio::time::resume();
        share.answers(true);
        let kept = dir.path().join("subtitles").join(format!("{}.fonts", found.key));
        eventually(|| kept.exists()).await;
        assert_eq!(extractor.attached_fonts(&found).await, Some(kept.join("fonts")));
    }

    /// A font on a damaged spot is left out and the others are used, read
    /// again after an hour rather than for each job.
    #[tokio::test]
    async fn fonts_on_a_damaged_spot_are_left_out_for_an_hour() {
        let dir = crate::testing::tempdir();
        let extractor = extractor_without_ffmpeg(dir.path());
        let [first, last] = [vec![7; 200_000], vec![8; 200_000]];
        let fonts: [(&str, &str, &[u8]); 3] =
            [("a.otf", "font/otf", &first), ("b.otf", "font/otf", b"on the spot"), ("c.ttf", "font/ttf", &last)];
        let film = matroska::tests::with_attachments(&fonts);
        let movie = dir.path().join("a.mkv");
        std::fs::write(&movie, &film).unwrap();
        let at = film.windows(11).position(|bytes| bytes == b"on the spot").unwrap() as u64;
        let spot = crate::source::Spot::at(&movie, at..at + 4, None);
        let file = Found::now(&movie);
        let dirs = FontDirs::of(&dir.path().join("subtitles"), &file.key);
        let (some, whole) = (Some(dirs.some.join("fonts")), Some(dirs.whole.join("fonts")));
        let names = |fonts: &Option<PathBuf>| {
            let fonts = std::fs::read_dir(fonts.as_ref().unwrap()).unwrap();
            let mut names: Vec<_> = fonts.map(|font| font.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let turns = extractor.small_reads.of(&file.drive, Waits::Background);
        let idle = || turns.available_permits() == ASKED_AT_ONCE;
        let an_hour_later = || crate::testing::set_age(&dirs.some.join("tried"), FONTS_KEPT);

        assert_eq!(extractor.attached_fonts(&file).await, some);
        assert_eq!(names(&some), ["0.otf", "1.ttf"]);
        assert_eq!(spot.hits(), 2, "read once more, as a share that reconnects needs");
        // Not for the next job.
        assert_eq!(extractor.attached_fonts(&file).await, some);
        assert!(idle());
        assert_eq!(spot.hits(), 2);

        // An hour later they are, once, and one is still damaged. No job waits.
        an_hour_later();
        assert_eq!(extractor.attached_fonts(&file).await, some);
        assert_eq!(extractor.attached_fonts(&file).await, some);
        eventually(|| spot.hits() >= 4 && idle()).await;
        assert_eq!(spot.hits(), 4, "tried again by one job alone");
        assert_eq!(names(&some), ["0.otf", "1.ttf"]);

        // More than one was, and the disk reads some of them: those are added,
        // to the folder jobs are using.
        std::fs::remove_file(dirs.some.join("fonts").join("1.ttf")).unwrap();
        let in_use = dirs.some.join("in use");
        std::fs::write(&in_use, b"").unwrap();
        an_hour_later();
        assert_eq!(extractor.attached_fonts(&file).await, some);
        eventually(|| spot.hits() >= 6 && idle()).await;
        assert_eq!(spot.hits(), 6);
        assert_eq!(names(&some), ["0.otf", "1.ttf"]);
        assert!(in_use.exists());

        // The disk reads it after all.
        an_hour_later();
        drop(spot);
        assert_eq!(extractor.attached_fonts(&file).await, some);
        eventually(|| dirs.whole.exists()).await;
        assert_eq!(extractor.attached_fonts(&file).await, whole);
        assert_eq!(names(&whole), ["0.otf", "1.otf", "2.ttf"]);
    }

    /// Of jobs that start together, one tries the fonts again; and a time still
    /// to come, from a clock that was wrong, doesn't put that off.
    #[test]
    fn one_job_at_a_time_tries_damaged_fonts_again() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = FontDirs::of(dir.path(), "film");
        std::fs::create_dir_all(&dirs.some).unwrap();
        std::fs::write(dirs.some.join("index.json"), b"[]").unwrap();
        let tried = dirs.some.join("tried");
        std::fs::write(&tried, b"").unwrap();
        assert_eq!(dirs.kept(), (Some(None), false), "just now");
        let ahead = std::fs::File::options().write(true).open(&tried).unwrap();
        ahead.set_modified(SystemTime::now() + 24 * FONTS_KEPT).unwrap();
        drop(ahead);
        assert_eq!(dirs.kept(), (Some(None), true));
        for _ in 0..50 {
            crate::testing::set_age(&tried, FONTS_KEPT);
            let start = std::sync::Barrier::new(8);
            let again = std::thread::scope(|scope| {
                let ask = || {
                    start.wait();
                    dirs.kept().1
                };
                let jobs: Vec<_> = (0..8).map(|_| scope.spawn(ask)).collect();
                jobs.into_iter().map(|job| job.join().unwrap()).filter(|again| *again).count()
            });
            assert_eq!(again, 1);
        }
    }

    /// A share that goes away as a font is read isn't a damaged spot: nothing
    /// is kept, and the next job has the fonts. Nor is one that reconnects.
    #[tokio::test]
    async fn fonts_a_share_that_drops_cut_short_are_not_taken_for_damaged() {
        let dir = crate::testing::tempdir();
        let extractor = extractor_without_ffmpeg(dir.path());
        let film = matroska::tests::with_attachments(&[("a.otf", "font/otf", b"on the spot".as_slice())]);
        let [movie, away] = ["a.mkv", "away.mkv"].map(|name| dir.path().join(name));
        std::fs::write(&movie, &film).unwrap();
        let (file, end) = (Found::now(&movie), film.len() as u64);
        let dirs = FontDirs::of(&dir.path().join("subtitles"), &file.key);

        let spot = crate::source::Spot::at(&movie, end - 4..end, Some(&away));
        assert_eq!(extractor.attached_fonts(&file).await, None);
        assert_eq!(spot.hits(), 1, "it went away in the read");
        assert!(!dirs.whole.exists() && !dirs.some.exists());
        drop(spot);
        std::fs::rename(&away, &movie).unwrap();

        // Back at once, under the same name: only the read under way failed.
        let spot = crate::source::Spot::at(&movie, end - 4..end, Some(&movie));
        assert_eq!(extractor.attached_fonts(&file).await, Some(dirs.whole.join("fonts")));
        assert_eq!(spot.hits(), 1);
        assert!(dirs.whole.join("fonts").join("0.otf").exists() && !dirs.some.exists());
    }

    /// What a probe says of the synthetic film, were it to start at `start_ms`.
    fn starts_at(start_ms: i64) -> Arc<MediaInfo> {
        Arc::new(MediaInfo { start_ms: Some(start_ms), ..matroska::tests::movie_media() })
    }

    /// A stand-in for FFmpeg in `dir` that logs as [`stand_in_ffmpeg`]'s does,
    /// and writes to its output whether it read a track `alone` or the film
    /// `whole`. Once there is a file `cut` in `dir`, it says of the film that it
    /// couldn't read it on.
    fn writing_ffmpeg(dir: &Path) -> PathBuf {
        let [log, cut] = ["ffmpeg.log", "cut"].map(|name| dir.join(name).display().to_string());
        program(
            dir,
            &format!(
                "echo \"$@\" >> '{log}'\nfor last; do :; done\n\
                 case \"$*\" in *.text.mks*) echo alone > \"$last\"; exit 0;; esac\n\
                 echo whole > \"$last\"\nif [ -e '{cut}' ]; then echo '{READ_ERROR}' >&2; fi"
            ),
            &format!(
                "echo %* >> \"{log}\"\nfor %%a in (%*) do set \"last=%%~a\"\n\
                 echo %*| findstr .text.mks >nul && (echo alone> \"%last%\"& exit /b 0)\n\
                 echo whole> \"%last%\"\nif exist \"{cut}\" echo {READ_ERROR}>&2\nexit /b 0"
            ),
        )
    }

    /// FFmpeg is given a track to burn in alone, read through the film's Cues:
    /// reading the film whole takes longer than the server waits. The next job
    /// has it from the cache.
    #[tokio::test]
    async fn a_track_to_burn_in_is_read_through_the_cues() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), writing_ffmpeg(dir.path())));
        let media = starts_at(0);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::movie());
        let (file, ass) = (Found::now(Path::new(&name)), dir.path().join("burn.ass"));
        for index in [2, 4, 2] {
            extractor.extract_ass(&file, &media, &TextSource::Embedded(index), &ass).await.unwrap();
        }
        let log = std::fs::read_to_string(dir.path().join("ffmpeg.log")).unwrap();
        assert_eq!(log.lines().count(), 3, "{log}");
        assert!(!log.contains("subs.mkv"), "the film isn't read: {log}");
        assert!(log.lines().all(|run| run.contains(&key) && run.contains(".text.mks") && run.contains("-map 0:0")));

        // One whose Cues don't give it is read whole, and WebVTT's own read of
        // it isn't given up for that.
        let (name, key) = movie_at(&extractor, dir.path(), "unplaced", &unplaced_movie());
        let file = Found::now(Path::new(&name));
        extractor.extract_ass(&file, &media, &TextSource::Embedded(2), &ass).await.unwrap();
        let log = std::fs::read_to_string(dir.path().join("ffmpeg.log")).unwrap();
        assert!(log.lines().last().is_some_and(|run| run.contains("subs.mkv") && run.contains("-map 0:2")), "{log}");
        assert!(extractor.left_to_ffmpeg(&format!("{key}_2_0.text")) && !extractor.left_to_ffmpeg(&format!("{key}_2")));
    }

    /// A job given up while its track is read leaves the read under way, and
    /// one that asks again joins it.
    #[tokio::test]
    async fn a_track_to_burn_in_is_read_once_for_a_job_that_asks_again() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let extractor = extractor_without_ffmpeg(dir.path());
        let (name, key) = movie_at(&extractor, dir.path(), "hung", &matroska::tests::movie());
        let file = Found::now(Path::new(&name));
        let ask = || {
            let (extractor, file) = (extractor.clone(), file.clone());
            tokio::spawn(async move { extractor.text_track_alone(&file, &starts_at(0), 2).await })
        };
        let given_up = ask();
        eventually(|| share.held() == 1).await;
        given_up.abort();
        assert!(given_up.await.unwrap_err().is_cancelled());
        let track = format!("{key}_2_0.text");
        let waiting = || extractor.file_locks.lock().get(&track).map_or(0, Arc::strong_count);
        let alone = waiting();
        let again = ask();
        eventually(|| waiting() > alone).await;
        assert_eq!(share.held(), 1);
        share.answers(true);
        assert_eq!(again.await.unwrap().unwrap(), Some(dir.path().join("subtitles").join(format!("{track}.mks"))));
        assert_eq!(share.most(), 1, "read once");
    }

    /// Jobs given up while they wait for another's read don't each read the
    /// track again where that one failed.
    #[tokio::test]
    async fn a_track_that_could_not_be_read_is_not_read_for_jobs_given_up() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let extractor = extractor_without_ffmpeg(dir.path());
        let (name, key) = movie_at(&extractor, dir.path(), "hung", &matroska::tests::movie());
        let (path, bytes) = (Path::new(&name), std::fs::read(&name).unwrap());
        let at = bytes.windows(5).position(|bytes| bytes == b"Hello").unwrap() as u64;
        let spot = crate::source::Spot::at(path, at..at + 1, None);
        let file = Found::now(path);
        let track = format!("{key}_2_0.text");
        let waiting = || extractor.file_locks.lock().get(&track).map_or(0, Arc::strong_count);
        for n in 1..4 {
            let (extractor, file, before) = (extractor.clone(), file.clone(), waiting());
            let asked = tokio::spawn(async move { extractor.text_track_alone(&file, &starts_at(0), 2).await });
            eventually(|| share.held() == 1 && waiting() > before).await;
            asked.abort();
            assert!(asked.await.unwrap_err().is_cancelled(), "job {n}");
        }
        share.answers(true);
        eventually(|| waiting() == 0).await;
        assert_eq!(spot.hits(), 2, "one read's: it asks for the block twice");
    }

    /// Where a seek takes long (a cloud's drive), reading the film whole may
    /// be sooner than its track alone, which goes on for the next job.
    #[tokio::test]
    async fn a_track_slow_to_read_alone_is_read_with_the_film_too() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let mut extractor = extractor_with(dir.path(), writing_ffmpeg(dir.path()));
        extractor.alone_wait = Duration::from_millis(100);
        let extractor = Arc::new(extractor);
        let (name, key) = movie_at(&extractor, dir.path(), "hung", &matroska::tests::movie());
        let (file, ass) = (Found::now(Path::new(&name)), dir.path().join("burn.ass"));
        let (media, track) = (starts_at(0), TextSource::Embedded(2));
        let burned = extractor.extract_ass(&file, &media, &track, &ass);
        tokio::time::timeout(Duration::from_secs(20), burned).await.expect("FFmpeg's was sooner").unwrap();
        assert_eq!(std::fs::read_to_string(&ass).unwrap().trim(), "whole");
        eventually(|| share.held() == 1).await;
        share.answers(true);
        let alone = dir.path().join("subtitles").join(format!("{key}_2_0.text.mks"));
        eventually(|| alone.exists()).await;

        // One a read error cuts short isn't taken for the whole track.
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        share.answers(false);
        let burned = {
            let (extractor, file, ass) = (extractor.clone(), file.clone(), ass.clone());
            let track = TextSource::Embedded(4);
            tokio::spawn(async move { extractor.extract_ass(&file, &starts_at(0), &track, &ass).await })
        };
        let cut = || ffmpeg_runs(dir.path()).len() == 2 && extractor.burned.lock().is_empty();
        eventually(|| burned.is_finished() || cut()).await;
        share.answers(true);
        burned.await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&ass).unwrap().trim(), "alone");
        // Where there is no other, it is better than none.
        let (name, _) = movie_at(&extractor, dir.path(), "unplaced", &unplaced_movie());
        extractor.extract_ass(&Found::now(Path::new(&name)), &media, &track, &ass).await.unwrap();
        assert_eq!(std::fs::read_to_string(&ass).unwrap().trim(), "whole");
    }

    /// A stand-in for FFmpeg in `dir` that logs as [`stand_in_ffmpeg`]'s does,
    /// writes half a track to its output, and the rest once there is a file `go`
    /// in `dir`; or, once there is a file `cut`, says it couldn't read on. Of a
    /// track read alone it writes that at once.
    fn slow_ffmpeg(dir: &Path) -> PathBuf {
        let [log, go, cut] = ["ffmpeg.log", "go", "cut"].map(|name| dir.join(name).display().to_string());
        program(
            dir,
            &format!(
                "echo \"$@\" >> '{log}'\nfor last; do :; done\n\
                 case \"$*\" in *.text.mks*) echo alone > \"$last\"; exit 0;; esac\necho half > \"$last\"\nn=0\n\
                 while [ ! -e '{go}' ] && [ ! -e '{cut}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done\n\
                 if [ -e '{cut}' ]; then echo '{READ_ERROR}' >&2; exit 0; fi\necho whole >> \"$last\""
            ),
            &format!(
                "echo %* >> \"{log}\"\nfor %%a in (%*) do set \"last=%%~a\"\n\
                 echo %*| findstr .text.mks >nul && (echo alone> \"%last%\"& exit /b 0)\necho half> \"%last%\"\n\
                 for /l %%i in (1,1,30) do if not exist \"{go}\" if not exist \"{cut}\" ping -n 2 127.0.0.1 >nul\n\
                 if exist \"{cut}\" (echo {READ_ERROR}>&2& exit /b 0)\necho whole>> \"%last%\"\nexit /b 0"
            ),
        )
    }

    /// Whether `ass` is what [`slow_ffmpeg`] writes of a film it read whole.
    fn read_whole(ass: &Path) -> bool {
        std::fs::read_to_string(ass).is_ok_and(|text| text.split_whitespace().eq(["half", "whole"]))
    }

    /// A film whose text track 2 only FFmpeg can read, and jobs that burn it in.
    struct Burning {
        extractor: Arc<Extractor>,
        file: Found,
        media: Arc<MediaInfo>,
        ass: PathBuf,
    }

    impl Burning {
        /// In the folder `name` of `dir`, made here.
        fn at(extractor: &Arc<Extractor>, dir: &Path, name: &str) -> Self {
            Self::of(extractor, dir, name, &unplaced_movie())
        }

        fn of(extractor: &Arc<Extractor>, dir: &Path, name: &str, film: &matroska::tests::TestFile) -> Self {
            let (movie, _) = movie_at(extractor, dir, name, film);
            let ass = Path::new(&movie).with_file_name("burn.ass");
            Self { extractor: extractor.clone(), file: Found::now(Path::new(&movie)), media: starts_at(0), ass }
        }

        fn job(&self) -> tokio::task::JoinHandle<ApiResult<()>> {
            let (extractor, track) = (self.extractor.clone(), TextSource::Embedded(2));
            let (file, media, ass) = (self.file.clone(), self.media.clone(), self.ass.clone());
            tokio::spawn(async move { extractor.extract_ass(&file, &media, &track, &ass).await })
        }

        /// Whether the film is read, for a job that waits or for none.
        fn read_for(&self, waits: Waits) -> bool {
            let burned = self.extractor.burned.lock();
            burned.get(&burned_name(&self.file.key, 2)).is_some_and(|read| read.waiting.now() == waits)
        }

        fn is_read(&self) -> bool {
            self.extractor.burned.lock().contains_key(&burned_name(&self.file.key, 2))
        }

        /// A job given up once FFmpeg reads the film for it, the `runs`th to run.
        async fn given_up(&self, dir: &Path, runs: usize) {
            let job = self.job();
            eventually(|| ffmpeg_runs(dir).len() == runs).await;
            assert!(self.read_for(Waits::Player));
            job.abort();
            assert!(job.await.unwrap_err().is_cancelled());
        }

        fn kept(&self) -> PathBuf {
            self.extractor.subs_dir.join(burned_name(&self.file.key, 2))
        }
    }

    /// What FFmpeg is writing in the subtitle cache of `dir`.
    fn parts(dir: &Path) -> usize {
        let files = std::fs::read_dir(dir.join("subtitles")).unwrap();
        files.filter(|file| file.as_ref().unwrap().path().extension().is_some_and(|e| e == "part")).count()
    }

    /// A job whose track FFmpeg reads the whole file for, given up, leaves the
    /// read under way: one that asks again joins it, and later ones have it from
    /// the cache.
    #[tokio::test]
    async fn a_track_read_with_the_film_goes_on_when_its_job_is_given_up() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), slow_ffmpeg(dir.path())));
        let film = Burning::at(&extractor, dir.path(), "film");
        film.given_up(dir.path(), 1).await;
        assert!(film.read_for(Waits::Background));
        let again = film.job();
        eventually(|| film.read_for(Waits::Player)).await;
        std::fs::write(dir.path().join("go"), b"").unwrap();
        again.await.unwrap().unwrap();
        assert!(read_whole(&film.ass) && read_whole(&film.kept()));
        std::fs::remove_file(&film.ass).unwrap();
        film.job().await.unwrap().unwrap();
        assert!(read_whole(&film.ass));
        assert_eq!(ffmpeg_runs(dir.path()), [[2]], "read once");

        // With no job at all, a recording as well.
        std::fs::remove_file(dir.path().join("go")).unwrap();
        let recording = Arc::new(MediaInfo { format_name: Some("mpegts".into()), ..(*starts_at(0)).clone() });
        let film = Burning { media: recording, ..Burning::at(&extractor, dir.path(), "recording") };
        film.given_up(dir.path(), 2).await;
        std::fs::write(dir.path().join("go"), b"").unwrap();
        eventually(|| !film.is_read()).await;
        assert!(read_whole(&film.kept()));
        assert_eq!((ffmpeg_runs(dir.path()).len(), parts(dir.path())), (2, 0));
    }

    /// Of the films tried on one drive and given up, one is read on: the next is
    /// read only while a job waits for it, and other drives have their own.
    #[tokio::test]
    async fn one_film_is_read_on_once_its_job_is_given_up() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), slow_ffmpeg(dir.path())));
        let film = |name: &str| Burning::at(&extractor, dir.path(), name);
        let (first, next, other) = (film("hung/a"), film("hung/b"), film("other"));
        first.given_up(dir.path(), 1).await;
        eventually(|| extractor.left.taken() == 1).await;
        next.given_up(dir.path(), 2).await;
        eventually(|| !next.is_read() && parts(dir.path()) == 1).await;
        other.given_up(dir.path(), 3).await;
        eventually(|| extractor.left.taken() == 2).await;
        assert!(first.read_for(Waits::Background) && other.read_for(Waits::Background));

        let again = next.job();
        eventually(|| ffmpeg_runs(dir.path()).len() == 4).await;
        std::fs::write(dir.path().join("go"), b"").unwrap();
        again.await.unwrap().unwrap();
        eventually(|| extractor.burned.lock().is_empty()).await;
        assert!([first, next, other].iter().all(|film| read_whole(&film.kept())));
        assert_eq!((extractor.left.taken(), parts(dir.path())), (0, 0));
    }

    /// A film replaced while it is read for no job is read no further, and
    /// nothing is kept of one that changed meanwhile or couldn't be read on.
    #[tokio::test]
    async fn nothing_is_kept_of_a_film_that_changed_or_was_cut_short() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), slow_ffmpeg(dir.path()));
        extractor.left_look = Duration::from_millis(10);
        let extractor = Arc::new(extractor);
        for change in ["written", "removed"] {
            let film = Burning::at(&extractor, dir.path(), change);
            let runs = ffmpeg_runs(dir.path()).len();
            film.given_up(dir.path(), runs + 1).await;
            eventually(|| extractor.left.taken() == 1).await;
            match change {
                "written" => std::fs::write(&film.file.path, b"another film").unwrap(),
                _ => std::fs::remove_file(&film.file.path).unwrap(),
            }
            eventually(|| !film.is_read() && extractor.left.taken() == 0).await;
            eventually(|| parts(dir.path()) == 0).await;
            assert!(!film.kept().exists(), "{change}");
        }

        // A job that waits has it all the same.
        let film = Burning::at(&extractor, dir.path(), "played");
        let job = film.job();
        eventually(|| ffmpeg_runs(dir.path()).len() == 3).await;
        std::fs::write(&film.file.path, b"another film").unwrap();
        std::fs::write(dir.path().join("go"), b"").unwrap();
        job.await.unwrap().unwrap();
        assert!(read_whole(&film.ass) && !film.kept().exists());

        // Cut short by a read error: for the job that waits, for want of better.
        std::fs::remove_file(dir.path().join("go")).unwrap();
        let film = Burning::at(&extractor, dir.path(), "cut short");
        film.given_up(dir.path(), 4).await;
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        eventually(|| !film.is_read()).await;
        assert!(!film.kept().exists());
        film.job().await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&film.ass).unwrap().trim(), "half");
        eventually(|| !film.is_read()).await;
        assert!(!film.kept().exists());
        assert_eq!((ffmpeg_runs(dir.path()).len(), parts(dir.path())), (5, 0));
    }

    /// A film read for no job has the time a pass over it has, and is read again
    /// for the next job once that is over.
    #[tokio::test]
    async fn a_film_read_for_no_job_has_its_time() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), slow_ffmpeg(dir.path()));
        extractor.pass_time = |_| Duration::from_millis(500);
        let extractor = Arc::new(extractor);
        let film = Burning::at(&extractor, dir.path(), "film");
        let job = tokio::time::timeout(Duration::ZERO, extractor.whole_track(&film.file, 2)).await;
        assert!(job.is_err() && film.read_for(Waits::Background));
        eventually(|| !film.is_read()).await;
        assert!(!film.kept().exists() && parts(dir.path()) == 0);
        assert!(matches!(film.job().await.unwrap(), Err(ApiError::Timeout(_))));

        std::fs::write(dir.path().join("cut"), b"").unwrap();
        film.job().await.unwrap().unwrap();
    }

    /// The error that cut a read short is told however much FFmpeg said before
    /// it, and what can't be told of isn't kept.
    #[tokio::test]
    async fn no_film_is_kept_whose_log_does_not_say_it_was_read_whole() {
        let dir = crate::testing::tempdir();
        let line = "[h264 @ 0x5580] error while decoding MB 1 2, bytestream -5 ".repeat(20);
        let many = (MAX_CAPTURE_LOG / line.len() + 100).to_string();
        let long = dir.path().join("long");
        std::fs::write(&long, format!("{line}\n").repeat(many.parse().unwrap())).unwrap();
        let long = long.display();
        for (name, unix, windows) in [
            (
                "a long log",
                format!("cat '{long}' >&2\necho '{READ_ERROR}' >&2"),
                format!("type \"{long}\" >&2\necho {READ_ERROR}>&2\nexit /b 0"),
            ),
            ("a log held open", "sleep 30 &".into(), "start /b ping -n 31 127.0.0.1 >nul\nexit /b 0".into()),
        ] {
            let dir = dir.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            let ffmpeg = program(
                &dir,
                &format!("for last; do :; done\necho half > \"$last\"\n{unix}"),
                &format!("for %%a in (%*) do set \"last=%%~a\"\necho half> \"%last%\"\n{windows}"),
            );
            let extractor = Arc::new(extractor_with(&dir, ffmpeg));
            let film = Burning::at(&extractor, &dir, "film");
            film.job().await.unwrap().unwrap();
            assert_eq!(std::fs::read_to_string(&film.ass).unwrap().trim(), "half", "{name}");
            assert!(!film.kept().exists(), "{name}");
        }
    }

    /// A track read alone that FFmpeg can't convert doesn't end the read of the
    /// film for it.
    #[tokio::test]
    async fn a_film_is_read_on_for_a_track_of_no_use_alone() {
        let dir = crate::testing::tempdir();
        let (log, go) = (dir.path().join("ffmpeg.log"), dir.path().join("go"));
        let (log, go) = (log.display(), go.display());
        let ffmpeg = program(
            dir.path(),
            &format!(
                "case \"$*\" in *.text.mks*) exit 1;; esac\necho \"$@\" >> '{log}'\nfor last; do :; done\nn=0\n\
                 while [ ! -e '{go}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done\necho whole > \"$last\""
            ),
            &format!(
                "echo %*| findstr .text.mks >nul && exit /b 1\necho %* >> \"{log}\"\n\
                 for %%a in (%*) do set \"last=%%~a\"\n\
                 for /l %%i in (1,1,30) do if not exist \"{go}\" ping -n 2 127.0.0.1 >nul\n\
                 echo whole> \"%last%\"\nexit /b 0"
            ),
        );
        let mut extractor = extractor_with(dir.path(), ffmpeg);
        extractor.left_look = Duration::from_millis(10);
        let extractor = Arc::new(extractor);
        let film = Burning::of(&extractor, dir.path(), "film", &matroska::tests::movie());
        film.given_up(dir.path(), 1).await;
        assert!(extractor.subs_dir.join(format!("{}_2_0.text.mks", film.file.key)).exists());
        std::fs::write(dir.path().join("go"), b"").unwrap();
        eventually(|| !film.is_read()).await;
        assert!(film.kept().exists());
    }

    /// A stand-in for FFmpeg in `dir` that logs as [`stand_in_ffmpeg`]'s does and
    /// writes each of its outputs whole; or, once there is a file `cut` in `dir`,
    /// their first half, and says it couldn't read on.
    pub fn cut_ffmpeg(dir: &Path) -> PathBuf {
        let blocks =
            [1, 2].map(|n| mks::Block { time_ms: i64::from(n) * 1_000, duration_ms: 500, data: vec![0x16, 0, n] });
        for (name, vtt, blocks) in
            [("half", HALF.to_owned(), &blocks[..1]), ("whole", format!("{HALF}{REST}"), &blocks[..])]
        {
            std::fs::write(dir.join(name).with_extension("vtt"), vtt).unwrap();
            mks::write(&dir.join(name).with_extension("mks"), "S_HDMV/PGS", &[], blocks).unwrap();
        }
        let [log, cut, half, whole] =
            ["ffmpeg.log", "cut", "half", "whole"].map(|name| dir.join(name).display().to_string());
        program(
            dir,
            &format!(
                "echo \"$@\" >> '{log}'\nif [ -e '{cut}' ]; then from='{half}'; else from='{whole}'; fi\n\
                 for a; do case \"$a\" in *.vtt.part) cat \"$from.vtt\" > \"${{a#file:}}\";; *.mks.part) cat \"$from.mks\" > \"${{a#file:}}\";; esac; done\n\
                 if [ -e '{cut}' ]; then echo '{READ_ERROR}' >&2; fi"
            ),
            &format!(
                "echo %* >> \"{log}\"\nset \"from={whole}\"\nif exist \"{cut}\" set \"from={half}\"\nsetlocal enabledelayedexpansion\n\
                 for %%a in (%*) do if \"%%~xa\"==\".part\" for %%b in (\"%%~na\") do (set \"out=%%~a\"& copy /y \"%from%%%~xb\" \"!out:file:=!\" >nul)\n\
                 if exist \"{cut}\" echo {READ_ERROR}>&2\nexit /b 0"
            ),
        )
    }

    pub const HALF: &str = "WEBVTT\n\n00:01.000 --> 00:01.500\nOne\n\n00:02.000 --> 00:02.500\nTwo\n";
    const REST: &str = "\n00:03.000 --> 00:03.500\nThree\n";

    /// Has `extractor`'s failed passes be over for `ago`: no longer held, where
    /// that is as long as they are.
    fn set_back(extractor: &Extractor, ago: Duration) {
        // By their time: a computer's clock may have started after. Not one whose
        // track is kept, which goes by that file's ([`read_ago`]).
        for pass in extractor.failed_passes.lock().iter_mut().filter(|pass| pass.held != CUT_SHORT_KEPT) {
            // Over, not let go of ([`Extractor::recall`]).
            pass.held = pass.held.saturating_sub(ago).max(Duration::from_nanos(1));
        }
        for cuts in extractor.cuts.lock().values_mut() {
            cuts.until = cuts.until.checked_sub(ago).unwrap_or_else(Instant::now);
        }
    }

    /// Text and picture tracks a read error cut short are served for want of
    /// better, and not kept: the file is read again after a minute, then after
    /// half an hour, however often players ask meanwhile, until it is read whole.
    #[tokio::test]
    async fn tracks_a_read_error_cut_short_are_read_again_and_not_kept() {
        let wait = Duration::from_secs(30);
        for pictures in [false, true] {
            let dir = crate::testing::tempdir();
            let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
            let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
            let read = |name: &str| std::fs::read(dir.path().join(name)).unwrap();
            let (half, whole, first) = if pictures {
                (read("half.mks"), read("whole.mks"), read("half.mks"))
            } else {
                // Up to where the rest is sure to follow.
                (read("half.vtt"), read("whole.vtt"), whole_cues(HALF).into_bytes())
            };
            let ask = async || {
                if pictures {
                    let start = PictureStart::default();
                    extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap()
                } else {
                    let (text, complete) = extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap();
                    (text.into_bytes(), complete)
                }
            };
            let kept = || {
                ["2_placed.vtt", "4_placed.vtt", "3.mks"]
                    .map(|n| extractor.subs_dir.join(format!("{key}_{n}")).exists())
            };

            std::fs::write(dir.path().join("cut"), b"").unwrap();
            for _ in 0..3 {
                assert_eq!(ask().await, (first.clone(), false), "more may come");
            }
            assert_eq!((ffmpeg_runs(dir.path()).len(), kept()), (1, [false; 3]));
            set_back(&extractor, UNREAD_PASS_KEPT);
            for _ in 0..3 {
                assert_eq!(ask().await, (half.clone(), true), "no more for now");
            }
            assert_eq!((ffmpeg_runs(dir.path()).len(), kept()), (2, [false; 3]));
            set_back(&extractor, UNREAD_PASS_KEPT);
            assert_eq!(ask().await, (half.clone(), true));
            assert_eq!(ffmpeg_runs(dir.path()).len(), 2);
            // One who asks for the whole of it has what there is too.
            let all = if pictures {
                extractor.subtitle_matroska(&name, Some(3), Waits::Background).await.unwrap()
            } else {
                // The pass was the other text track's as well.
                let (text, whole) = extractor.subtitle_track(&name, 4, Waits::Background).await.unwrap();
                assert!(!whole, "and hears that it isn't all of it");
                text.into_bytes()
            };
            assert_eq!((all, ffmpeg_runs(dir.path()).len()), (half, 2));

            std::fs::remove_file(dir.path().join("cut")).unwrap();
            set_back(&extractor, FAILED_PASS_KEPT);
            assert_eq!(ask().await, (whole, true));
            assert_eq!((ffmpeg_runs(dir.path()).len(), kept()), (3, [!pictures, !pictures, pictures]));
            assert!(extractor.failed_passes.lock().is_empty());
            assert_eq!(parts(dir.path()), 0);
        }
    }

    /// The third time a read error cuts a track short, it is kept as far as it
    /// goes: the file isn't read for it again at every play, nor after a restart.
    #[tokio::test]
    async fn a_track_cut_short_the_third_time_is_kept_as_far_as_it_goes() {
        let wait = Duration::from_secs(30);
        for pictures in [false, true] {
            let dir = crate::testing::tempdir();
            let started = || Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
            let mut extractor = started();
            let (name, _) = movie_in(&extractor, dir.path(), &unplaced_movie());
            std::fs::write(dir.path().join("cut"), b"").unwrap();
            let half = std::fs::read(dir.path().join(if pictures { "half.mks" } else { "half.vtt" })).unwrap();
            let ask = async |extractor: &Arc<Extractor>| {
                if pictures {
                    let start = PictureStart::default();
                    extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap()
                } else {
                    let (text, complete) = extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap();
                    (text.into_bytes(), complete)
                }
            };
            for runs in [1, 2, 3, 3, 3] {
                ask(&extractor).await;
                assert_eq!(ffmpeg_runs(dir.path()).len(), runs);
                set_back(&extractor, FAILED_PASS_KEPT);
            }
            extractor = started();
            extractor.prober.remember(Path::new(&name), matroska::tests::movie_media());
            assert_eq!(ask(&extractor).await, (half, true));
            assert_eq!(ffmpeg_runs(dir.path()).len(), 3);
        }
    }

    /// Has the file been read for `track`, kept as far as it goes, so long `ago`.
    fn read_ago(extractor: &Extractor, track: &str, ago: Duration) {
        crate::testing::set_age(&extractor.cut_path(track), ago);
    }

    /// The film without places in its Cues, of which text track 2 and picture
    /// track 3 are kept as far as they go, and the transcoder started again: its
    /// path and key.
    async fn film_kept_short(dir: &Path) -> (Arc<Extractor>, String, String) {
        let extractor = Arc::new(extractor_with(dir, cut_ffmpeg(dir)));
        let (name, key) = movie_in(&extractor, dir, &unplaced_movie());
        std::fs::write(dir.join("cut"), b"").unwrap();
        for _ in 0..3 {
            extractor.subtitle_track(&name, 2, Waits::Background).await.unwrap();
            extractor.subtitle_matroska(&name, Some(3), Waits::Background).await.unwrap();
            set_back(&extractor, FAILED_PASS_KEPT);
        }
        assert_eq!(ffmpeg_runs(dir).len(), 6);
        std::fs::remove_file(dir.join("ffmpeg.log")).unwrap();
        let extractor = Arc::new(extractor_with(dir, cut_ffmpeg(dir)));
        extractor.prober.remember(Path::new(&name), matroska::tests::movie_media());
        (extractor, name, key)
    }

    /// After a week the file is read once more for a track kept as far as it goes,
    /// which players have meanwhile; and it is kept whole once the drive reads
    /// again.
    #[tokio::test]
    async fn a_track_kept_as_far_as_it_goes_is_read_again_after_a_week() {
        let dir = crate::testing::tempdir();
        let (extractor, name, key) = film_kept_short(dir.path()).await;
        let (text, pictures) = (format!("{key}_2"), format!("{key}_3.mks"));
        let ask = |wait| extractor.subtitle_so_far(&name, 2, wait, Waits::Player);
        let wait = Duration::from_secs(30);
        read_ago(&extractor, &text, CUT_SHORT_KEPT - Duration::from_secs(60));
        assert_eq!(ask(wait).await.unwrap(), (HALF.to_owned(), true));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 0);

        // Cut short once more, it is kept for another week.
        read_ago(&extractor, &text, CUT_SHORT_KEPT);
        let passes = extractor.passes.hold(Path::new(&name)).await;
        assert_eq!(ask(Duration::from_millis(50)).await.unwrap(), (whole_cues(HALF), false));
        drop(passes);
        eventually(|| extractor.extractions.lock().is_empty()).await;
        assert_eq!(ask(wait).await.unwrap(), (HALF.to_owned(), true));
        set_back(&extractor, FAILED_PASS_KEPT);
        assert_eq!(ask(wait).await.unwrap(), (HALF.to_owned(), true));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);

        // Read whole for its pictures, the file is read again for its text.
        std::fs::remove_file(dir.path().join("cut")).unwrap();
        read_ago(&extractor, &pictures, CUT_SHORT_KEPT);
        let start = PictureStart::default();
        let whole = std::fs::read(dir.path().join("whole.mks")).unwrap();
        let read = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
        assert_eq!(read, (whole, true));
        assert_eq!(ask(wait).await.unwrap(), (format!("{HALF}{REST}"), true));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 3);
        assert!(!extractor.cut_path(&text).exists() && !extractor.cut_path(&pictures).exists());
        assert!(extractor.cuts.lock().is_empty() && parts(dir.path()) == 0);
    }

    /// A download hears that a track kept as far as it goes isn't whole, and has
    /// the file read for it again as after any pass that failed, not a week later.
    #[tokio::test]
    async fn a_download_has_no_track_cut_short_for_whole() {
        let dir = crate::testing::tempdir();
        let (extractor, name, key) = film_kept_short(dir.path()).await;
        let ask = || extractor.subtitle_track(&name, 2, Waits::Background);
        assert_eq!(ask().await.unwrap(), (HALF.to_owned(), false));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 0, "a moment ago");
        std::fs::remove_file(dir.path().join("cut")).unwrap();
        read_ago(&extractor, &format!("{key}_2"), FAILED_PASS_KEPT);
        let player = extractor.subtitle_so_far(&name, 2, Duration::from_secs(30), Waits::Player);
        assert_eq!(player.await.unwrap(), (HALF.to_owned(), true));
        assert_eq!(ask().await.unwrap(), (format!("{HALF}{REST}"), true));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
    }

    /// After a restart too, a player is told that no more is to be had of a picture
    /// track whose Cues can't give it, wherever it is.
    #[tokio::test]
    async fn a_player_of_pictures_kept_as_far_as_they_go_does_not_ask_on() {
        let dir = crate::testing::tempdir();
        let (extractor, name, _) = film_kept_short(dir.path()).await;
        let half = std::fs::read(dir.path().join("half.mks")).unwrap();
        for from_ms in [400_000, 1_000] {
            let start = PictureStart { from_ms, asked: true, waits: Waits::Player, ..PictureStart::default() };
            let wait = Duration::from_secs(30);
            let answer = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap();
            assert_eq!(answer, (half.clone(), true));
        }
        assert_eq!(ffmpeg_runs(dir.path()).len(), 0);
    }

    /// A pass a download had run isn't refused by a player that asks meanwhile, and
    /// one that fails otherwise isn't run again for the next download at once.
    #[tokio::test]
    async fn a_download_has_a_kept_track_read_for_again_once() {
        let dir = crate::testing::tempdir();
        let (extractor, name, key) = film_kept_short(dir.path()).await;
        let (track, file) = (format!("{key}_2"), Found::now(Path::new(&name)));
        read_ago(&extractor, &track, FAILED_PASS_KEPT);
        extractor.recall(&file, &track, false).await;
        assert!(extractor.failed_pass(&track).is_some());
        for whole in [true, false] {
            extractor.recall(&file, &track, whole).await;
            assert!(extractor.failed_pass(&track).is_none());
        }
        extractor.pass_failed(&track, &Arc::new(ApiError::Timeout("too long".into()))).await;
        for whole in [false, true] {
            extractor.recall(&file, &track, whole).await;
            assert!(extractor.failed_pass(&track).is_some());
        }
        // It counts as the week's: players have it no sooner run again.
        set_back(&extractor, FAILED_PASS_KEPT);
        extractor.recall(&file, &track, false).await;
        assert!(extractor.failed_pass(&track).is_some());
        assert!(extractor.kept_short(&track).await.unwrap().age < FAILED_PASS_KEPT);
        let player = extractor.subtitle_so_far(&name, 2, Duration::from_secs(30), Waits::Player);
        assert_eq!(player.await.unwrap(), (HALF.to_owned(), true));
        // One of a file that couldn't be read at all is run again in half an hour.
        read_ago(&extractor, &track, CUT_SHORT_KEPT);
        extractor.recall(&file, &track, false).await;
        assert!(extractor.failed_pass(&track).is_none());
        extractor.pass_failed(&track, &Arc::new(was_cut_short(&file))).await;
        for due in [false, true] {
            set_back(&extractor, UNREAD_PASS_KEPT);
            extractor.recall(&file, &track, false).await;
            assert_eq!(extractor.failed_pass(&track).is_none(), due);
            read_ago(&extractor, &track, DUE_SOON + FAILED_PASS_KEPT);
        }
        assert_eq!(ffmpeg_runs(dir.path()).len(), 0);
    }

    /// A film that changed has nothing of what was kept of it before, and what is
    /// gone from the cache is read again.
    #[tokio::test]
    async fn a_changed_film_starts_afresh() {
        let dir = crate::testing::tempdir();
        let (extractor, name, key) = film_kept_short(dir.path()).await;
        let ask = || extractor.subtitle_so_far(&name, 2, Duration::from_secs(30), Waits::Player);
        assert_eq!(ask().await.unwrap().0, HALF);
        std::fs::remove_file(extractor.cut_path(&format!("{key}_2"))).unwrap();
        assert_eq!(ask().await.unwrap(), (whole_cues(HALF), false));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
        let film = std::fs::File::options().append(true).open(&name).unwrap();
        std::io::Write::write_all(&mut &film, b"more").unwrap();
        drop(film);
        extractor.prober.remember(Path::new(&name), matroska::tests::movie_media());
        std::fs::remove_file(dir.path().join("cut")).unwrap();
        assert_eq!(ask().await.unwrap(), (format!("{HALF}{REST}"), true));
    }

    /// A track to burn in is kept as far as it goes the third time too, not for
    /// jobs that come soon after one another. Later jobs have it at once, while the
    /// film is read again when that is due.
    #[tokio::test]
    async fn a_track_to_burn_in_cut_short_the_third_time_is_kept() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), slow_ffmpeg(dir.path())));
        let film = Burning::at(&extractor, dir.path(), "film");
        let track = burned_name(&film.file.key, 2);
        let cut = extractor.cut_path(&track);
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        for (job, kept) in [(1, false), (2, false), (3, false), (4, false), (5, true), (5, true)] {
            film.job().await.unwrap().unwrap();
            assert_eq!(std::fs::read_to_string(&film.ass).unwrap().trim(), "half");
            assert_eq!((ffmpeg_runs(dir.path()).len(), cut.exists()), (job, kept));
            // The first three soon after one another.
            if job >= 3 {
                set_back(&extractor, FAILED_PASS_KEPT);
            }
        }
        assert!(!film.kept().exists() && parts(dir.path()) == 0);

        std::fs::remove_file(dir.path().join("cut")).unwrap();
        read_ago(&extractor, &track, CUT_SHORT_KEPT);
        film.job().await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&film.ass).unwrap().trim(), "half");
        eventually(|| ffmpeg_runs(dir.path()).len() == 6).await;
        assert!(film.read_for(Waits::Background));
        std::fs::write(dir.path().join("go"), b"").unwrap();
        eventually(|| !film.is_read()).await;
        assert!(film.kept().exists() && !cut.exists());
        film.job().await.unwrap().unwrap();
        assert!(read_whole(&film.ass));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 6);
    }

    /// A job doesn't wait for the Cues past [`ALONE_WAIT`] where a track is kept as
    /// far as it goes, and has the track they gave once they have.
    #[tokio::test]
    async fn a_track_kept_as_far_as_it_goes_burns_in_until_the_cues_give_it() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let mut extractor = extractor_with(dir.path(), slow_ffmpeg(dir.path()));
        extractor.alone_wait = Duration::from_millis(100);
        extractor.left_look = Duration::from_millis(10);
        let extractor = Arc::new(extractor);
        let film = Burning::of(&extractor, dir.path(), "hung", &matroska::tests::movie());
        let track = burned_name(&film.file.key, 2);
        std::fs::write(extractor.cut_path(&track), "kept").unwrap();
        read_ago(&extractor, &track, CUT_SHORT_KEPT);
        let burned = || std::fs::read_to_string(&film.ass).unwrap().trim().to_owned();
        film.job().await.unwrap().unwrap();
        assert_eq!((burned(), share.held()), ("kept".into(), 1));
        share.answers(true);
        // The next has it, though the film may still be read.
        let cut = extractor.cut_path(&track);
        eventually(|| {
            std::fs::read_dir(&extractor.subs_dir)
                .unwrap()
                .flatten()
                .any(|file| file.file_name().to_string_lossy().ends_with(".text.mks"))
        })
        .await;
        eventually(|| !film.is_read()).await;
        assert!(cut.exists(), "until it is known to do");
        film.job().await.unwrap().unwrap();
        assert_eq!((burned(), cut.exists()), ("alone".into(), false));
        std::fs::write(dir.path().join("go"), b"").unwrap();
        eventually(|| !film.is_read()).await;
    }

    /// So is a subtitle file.
    #[tokio::test]
    async fn a_subtitle_file_cut_short_the_third_time_is_kept() {
        let dir = crate::testing::tempdir();
        let [log, cut] = ["ffmpeg.log", "cut"].map(|name| dir.path().join(name).display().to_string());
        let (half, whole) = (dir.path().join("half.vtt"), dir.path().join("whole.vtt"));
        std::fs::write(&half, HALF).unwrap();
        std::fs::write(&whole, format!("{HALF}{REST}")).unwrap();
        let (half, whole) = (half.display(), whole.display());
        let ffmpeg = program(
            dir.path(),
            &format!(
                "echo \"$@\" >> '{log}'\nif [ -e '{cut}' ]; then cat '{half}'; echo '{READ_ERROR}' >&2; else cat '{whole}'; fi"
            ),
            &format!(
                "echo %* >> \"{log}\"\nif exist \"{cut}\" (type \"{half}\"& echo {READ_ERROR}>&2) else type \"{whole}\"\nexit /b 0"
            ),
        );
        let extractor = Arc::new(extractor_with(dir.path(), ffmpeg));
        let srt = dir.path().join("movie.en.srt");
        std::fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nOne\n").unwrap();
        let name = srt.to_string_lossy().into_owned();
        let track = format!("{}_sidecar", file_key(&srt).unwrap());
        std::fs::write(&cut, b"").unwrap();
        for (runs, is_kept) in [(1, false), (2, false), (3, true), (3, true)] {
            assert_eq!(extractor.subtitle_file(&name, Waits::Player).await.unwrap(), HALF);
            assert_eq!(ffmpeg_runs(dir.path()).len(), runs);
            assert_eq!(extractor.cut_path(&track).exists(), is_kept);
            set_back(&extractor, FAILED_PASS_KEPT);
        }
        std::fs::remove_file(&cut).unwrap();
        read_ago(&extractor, &track, CUT_SHORT_KEPT);
        // Read again beside the request, for the next.
        assert_eq!(extractor.subtitle_file(&name, Waits::Player).await.unwrap(), HALF);
        eventually(|| extractor.subs_dir.join(vtt_name(&track)).exists()).await;
        assert_eq!(extractor.subtitle_file(&name, Waits::Player).await.unwrap(), format!("{HALF}{REST}"));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 4);
        assert!(!extractor.cut_path(&track).exists() && parts(dir.path()) == 0);
    }

    /// While the file is read again, players have what was read of a track
    /// before, until there is more.
    #[tokio::test]
    async fn a_track_read_again_does_not_start_over_for_players() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        extractor.subtitle(&name, Some(2), Waits::Player).await.unwrap();
        extractor.subtitle_matroska(&name, Some(3), Waits::Player).await.unwrap();
        set_back(&extractor, UNREAD_PASS_KEPT);

        let _passes = extractor.passes.hold(Path::new(&name)).await;
        let wait = Duration::from_millis(50);
        let part = |track: &str| extractor.subs_dir.join(format!("{key}_{track}.part"));
        let text = async || extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap();
        let pictures = async || {
            let start = PictureStart { waits: Waits::Player, ..PictureStart::default() };
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap()
        };
        let half = std::fs::read(dir.path().join("half.mks")).unwrap();
        for begun in ["WEBVTT\n", "WEBVTT\n\n00:01.000 --> 00:01.500\nOne\n"] {
            assert_eq!(text().await, (whole_cues(HALF), false));
            std::fs::write(part("2.vtt"), begun).unwrap();
        }
        assert_eq!(pictures().await, (half.clone(), false));
        std::fs::write(part("3.mks"), mks::header_only("S_HDMV/PGS")).unwrap();
        assert_eq!(pictures().await, (half, false));

        let more = format!("{HALF}{REST}\n");
        std::fs::write(part("2.vtt"), &more).unwrap();
        assert_eq!(text().await, (more, false));
        let whole = std::fs::read(dir.path().join("whole.mks")).unwrap();
        std::fs::write(part("3.mks"), &whole).unwrap();
        assert_eq!(pictures().await, (whole, false));
    }

    /// The pictures around the player stay where both the read through the Cues
    /// and FFmpeg's pass were cut short, the pass before them, and while the file
    /// is read again.
    #[tokio::test]
    async fn the_pictures_around_the_player_stay_when_ffmpeg_is_cut_short_before_them() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, key) = film_cut_short(&extractor, dir.path());
        let ask = async |from_ms: i64, wait: Duration| {
            let start = PictureStart { from_ms, asked: true, waits: Waits::Player, ..PictureStart::default() };
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await.unwrap()
        };
        let copied = |name: &str| std::fs::read(dir.path().join(name)).unwrap();
        let wait = Duration::from_secs(30);
        let (around, complete) = ask(100_000, wait).await;
        assert_eq!((picture_seconds(&around), complete), (seconds(70, 220), false));
        let over = || extractor.pictures.lock().is_empty();
        eventually(over).await;
        assert_eq!(ask(100_000, wait).await, (around.clone(), false));
        // A player further on in them has them too.
        assert_eq!(ask(190_000, wait).await, (around.clone(), false));
        assert_eq!(parts(dir.path()), 2);

        // Read again, by FFmpeg alone: it is waited for no longer than ever.
        set_back(&extractor, UNREAD_PASS_KEPT);
        extractor.unreadable.lock().push_back((format!("{key}_3"), None));
        let passes = extractor.passes.hold(Path::new(&name)).await;
        assert_eq!(ask(100_000, Duration::from_millis(50)).await, (around.clone(), false));
        // Another player's are read where it is meanwhile, and stay as well.
        extractor.unreadable.lock().clear();
        let (elsewhere, _) = ask(300_000, wait).await;
        assert_eq!(picture_seconds(&elsewhere)[0], (290 % 256) as u8);
        drop(passes);
        eventually(over).await;
        assert_eq!(ask(100_000, wait).await, (around, false));
        assert_eq!(ask(310_000, wait).await, (elsewhere, false));
        // So it is where FFmpeg's copy has the pictures: it ends before the film.
        for pass in extractor.failed_passes.lock().iter_mut() {
            pass.copied_ms = Some(40_000);
        }
        assert_eq!(ask(1_000, wait).await, (copied("half.mks"), false));
        // Read through the Cues where the copy is gone from the disk.
        let copy = extractor.failed_passes.lock()[0].read.as_ref().unwrap().path.clone();
        let aside = copy.with_extension("aside");
        std::fs::rename(&copy, &aside).unwrap();
        assert_eq!(picture_seconds(&ask(15_000, wait).await.0), seconds(5, 55));
        std::fs::rename(&aside, &copy).unwrap();
        // Those of a window may begin after what still shows.
        extractor.failed_passes.lock()[0].add_windows([extractor.window_aside("late", 11_000, AROUND_SEEK)]);
        let late = extractor.failed_passes.lock()[0].windows.last().unwrap().file.path.clone();
        std::fs::write(late, mks::header_only("S_HDMV/PGS")).unwrap();
        assert_eq!(ask(2_000, wait).await, (copied("half.mks"), false));
        // For a player that reads the track once there is what FFmpeg copied, and no
        // more for now; so there is elsewhere, once the Cues can't be read.
        extractor.unreadable.lock().push_back((format!("{key}_3"), None));
        assert_eq!(ask(1_000, wait).await, (copied("half.mks"), true));
        extractor.unreadable.lock().clear();
        let start = PictureStart { from_ms: 100_000, waits: Waits::Player, ..PictureStart::default() };
        let once = extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, true).await.unwrap();
        assert_eq!(once, (copied("half.mks"), true));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 2);

        std::fs::remove_file(dir.path().join("cut")).unwrap();
        set_back(&extractor, FAILED_PASS_KEPT);
        // The pictures around the player come first again, FFmpeg's pass held until
        // they have; then its copy, whole.
        let passes = extractor.passes.hold(Path::new(&name)).await;
        let (again, complete) = ask(100_000, wait).await;
        assert_eq!((picture_seconds(&again), complete), (seconds(70, 220), false));
        drop(passes);
        eventually(over).await;
        assert_eq!(ask(100_000, wait).await, (copied("whole.mks"), true));
        assert_eq!(parts(dir.path()), 0);
    }

    /// A film with a picture a second, of which a cue at 500 s points at the
    /// video's block, and FFmpeg's copy of the track is cut short at its start
    /// ([`cut_ffmpeg`]): its path and key.
    fn film_cut_short(extractor: &Extractor, dir: &Path) -> (String, String) {
        let mut file = matroska::tests::pictures_every_second(600);
        file.extra_cues.push((5, 500, 0, 0));
        std::fs::write(dir.join("cut"), b"").unwrap();
        movie_in(extractor, dir, &file)
    }

    /// The pictures of [`film_cut_short`] from and until these seconds, as
    /// [`picture_seconds`] has them.
    fn seconds(from: u32, until: u32) -> Vec<u8> {
        let mut seconds: Vec<u8> = (from..until).map(|second| second as u8).collect();
        seconds.sort_unstable();
        seconds
    }

    /// The pictures a player at `from_ms` is given of [`film_cut_short`], as
    /// [`picture_seconds`] has them, and whether they are all.
    async fn pictures_at(extractor: &Arc<Extractor>, name: &str, from_ms: i64) -> (Vec<u8>, bool) {
        let start = PictureStart { from_ms, asked: true, waits: Waits::Player, ..PictureStart::default() };
        let wait = Duration::from_secs(30);
        let (bytes, complete) = extractor.subtitle_matroska_so_far(name, Some(3), wait, start, false).await.unwrap();
        (picture_seconds(&bytes), complete)
    }

    /// A player far from the pictures a failed pass left has those where it is
    /// read at once, and so does one that plays on to the end of them: they are
    /// read for each place once, and FFmpeg doesn't start again for them.
    #[tokio::test]
    async fn a_player_far_from_the_pictures_a_pass_left_has_its_own_read() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, _) = film_cut_short(&extractor, dir.path());
        let ask = |from_ms: i64| pictures_at(&extractor, &name, from_ms);
        assert_eq!(ask(100_000).await, (seconds(70, 220), false));
        eventually(|| extractor.pictures.lock().is_empty()).await;
        let both = tokio::join!(ask(400_000), ask(400_000));
        assert_eq!(both, ((seconds(390, 440), false), (seconds(390, 440), false)));
        // As it plays on, before they run out.
        assert_eq!(ask(415_000).await, (seconds(390, 440), false));
        assert_eq!(ask(425_000).await, (seconds(415, 465), false));
        // Those of both players stay.
        eventually(|| extractor.failed_passes.lock()[0].windows.len() == 3).await;
        assert_eq!(ask(150_000).await, (seconds(70, 220), false));
        assert_eq!(ask(400_000).await, (seconds(390, 440), false));
        assert_eq!(ask(210_000).await, (seconds(200, 250), false));
        // On disk, and not in memory for as long as the pass is remembered.
        eventually(|| extractor.failed_passes.lock()[0].seeks.latest.lock().is_none()).await;
        // While the file is read again too.
        set_back(&extractor, UNREAD_PASS_KEPT);
        let passes = extractor.passes.hold(Path::new(&name)).await;
        let reads = Seeking::new(extractor.seeking.clone());
        ask(100_000).await;
        assert_eq!(ask(400_000).await, (seconds(390, 440), false));
        let again = extractor.pictures.lock().values().next().unwrap().clone();
        assert!(again.seeks.latest.lock().is_none(), "not read again");
        drop((reads, passes));
        eventually(|| extractor.pictures.lock().is_empty()).await;
        // Where they can't be read, there is what FFmpeg copied; elsewhere they
        // can be: the player asks on.
        assert_eq!(ask(495_000).await, (Vec::new(), false));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 2);
    }

    /// Where FFmpeg copied nothing, a player whose pictures may come yet asks on,
    /// and one there is nothing for hears why.
    #[tokio::test]
    async fn a_player_whose_pictures_may_come_yet_asks_on_with_no_copy() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false));
        extractor.seek_wait = Duration::from_millis(100);
        let extractor = Arc::new(extractor);
        let (name, key) = film_cut_short(&extractor, dir.path());
        pictures_at(&extractor, &name, 100_000).await;
        eventually(|| extractor.pictures.lock().is_empty()).await;
        let seeks = extractor.failed_seeks(&format!("{key}_3.mks")).unwrap();
        let ask = async || {
            let start = PictureStart { from_ms: 400_000, asked: true, waits: Waits::Player, ..PictureStart::default() };
            let wait = Duration::from_secs(30);
            extractor.subtitle_matroska_so_far(&name, Some(3), wait, start, false).await
        };
        *seeks.latest.lock() = Some(seek_read(400_000, futures::future::pending().boxed(), false));
        assert_eq!(ask().await.unwrap(), (mks::header_only("S_HDMV/PGS"), false));
        *seeks.latest.lock() = Some(seek_read(400_000, futures::future::ready(None).boxed(), false));
        assert!(matches!(ask().await, Err(ApiError::Failed(_))));
        let unread = seek_read(400_000, futures::future::ready(None).boxed(), false);
        unread.again.set(Instant::now() + UNREAD_SEEK_KEPT).unwrap();
        *seeks.latest.lock() = Some(unread);
        assert!(matches!(ask().await, Err(ApiError::Failed(_))));
        // One of two whose read a third's replaces.
        let extractor =
            Arc::new(Extractor { seek_wait: SEEK_WAIT, ..extractor_with(dir.path(), dir.path().join("no-ffmpeg")) });
        let (name, key) = film_cut_short(&extractor, dir.path());
        pictures_at(&extractor, &name, 100_000).await;
        eventually(|| extractor.pictures.lock().is_empty()).await;
        let seeks = extractor.failed_seeks(&format!("{key}_3.mks")).unwrap();
        let (over, on) = tokio::sync::oneshot::channel::<()>();
        let under_way = async move {
            let _ = on.await;
            None
        };
        *seeks.latest.lock() = Some(seek_read(250_000, under_way.boxed(), false));
        let latest = |at_ms| seeks.latest.lock().as_ref().is_some_and(|seek| seek.at_ms == at_ms);
        let (replaced, read, ()) = tokio::join!(
            pictures_at(&extractor, &name, 400_000),
            async {
                eventually(|| latest(400_000)).await;
                pictures_at(&extractor, &name, 300_000).await
            },
            async {
                eventually(|| latest(300_000)).await;
                over.send(()).unwrap();
            }
        );
        assert_eq!((replaced, read), ((Vec::new(), false), (seconds(290, 340), false)));
        assert_eq!(pictures_at(&extractor, &name, 400_000).await, (seconds(390, 440), false));
    }

    /// A subtitle file has no Cues to read a player's pictures through: it is served
    /// as far as FFmpeg read it, wherever the player is.
    #[tokio::test]
    async fn a_subtitle_file_cut_short_is_served_as_far_as_it_was_read() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        let sup = dir.path().join("movie.en.sup");
        std::fs::write(&sup, b"PG").unwrap();
        let half = std::fs::read(dir.path().join("half.mks")).unwrap();
        for _ in 0..2 {
            let start = PictureStart { from_ms: 400_000, asked: true, waits: Waits::Player, ..PictureStart::default() };
            let wait = Duration::from_secs(30);
            let sup = sup.to_string_lossy();
            let answer = extractor.subtitle_matroska_so_far(&sup, None, wait, start, false).await.unwrap();
            assert_eq!(answer, (half.clone(), false));
        }
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
    }

    /// A player that seeks once a pass has failed, while what it leaves is still
    /// being kept, has the pictures there.
    #[tokio::test]
    async fn a_player_that_seeks_just_as_a_pass_fails_has_the_pictures_there() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, key) = film_cut_short(&extractor, dir.path());
        let ask = |from_ms: i64| pictures_at(&extractor, &name, from_ms);
        let passes = extractor.passes.hold(Path::new(&name)).await;
        ask(100_000).await;
        // Its latest read elsewhere is still under way as the pass fails, and the
        // failure isn't told before that is over.
        let extraction = extractor.pictures.lock()[&format!("{key}_3")].clone();
        let (over, on) = tokio::sync::oneshot::channel::<()>();
        let under_way = async move {
            let _ = on.await;
            None
        };
        *extraction.seeks.latest.lock() = Some(seek_read(250_000, under_way.boxed(), false));
        drop(passes);
        eventually(|| !extractor.failed_passes.lock().is_empty()).await;
        let (asked, ()) = tokio::join!(ask(400_000), async {
            eventually(|| extraction.seeks.latest.lock().as_ref().is_some_and(|seek| seek.at_ms == 400_000)).await;
            over.send(()).unwrap();
        });
        assert_eq!(asked, (seconds(390, 440), false));
        assert_eq!(ask(400_000).await, asked, "and keeps them");
    }

    /// The pictures at a seek still being read as the track's pass fails are kept
    /// for the player there; and a window goes once another covers it.
    #[tokio::test]
    async fn a_seek_under_way_as_a_pass_fails_is_kept_for_its_player() {
        let dir = crate::testing::tempdir();
        let extractor = extractor_without_ffmpeg(dir.path());
        std::fs::create_dir_all(&extractor.subs_dir).unwrap();
        let failed = || Arc::new(ApiError::Failed("cut short".into()));
        extractor.remember_failed_pass("film_3.mks", failed(), None);
        for data in [1u8, 2] {
            let block = mks::Block { time_ms: 3_000_000, duration_ms: 500, data: vec![0x16, 0, data] };
            let pictures = Arc::new(mks::to_bytes("S_HDMV/PGS", &[], &[block]));
            let (read, on) = tokio::sync::oneshot::channel();
            let seek = seek_read(3_000_000, async { on.await.ok() }.boxed(), false);
            let keep = extractor.keep_windows("film_3", 0, Some(seek));
            let (_, _) = tokio::join!(keep, async { read.send(pictures.clone()).unwrap() });
            assert_eq!(extractor.unkept_pictures("film_3", 3_001_000, false).await, Some((pictures.to_vec(), false)));
            assert_eq!(parts(dir.path()), 1);
        }
        assert_eq!(extractor.unkept_pictures("film_3", 1_000, false).await, None);
        // The oldest go for a fifth, but not for those a copy came past.
        let kept = |at_ms: &[i64]| {
            let failed = extractor.failed_passes.lock();
            let from: Vec<i64> = failed[0].windows.iter().map(|window| window.from_ms + AROUND_SEEK.0).collect();
            assert_eq!(from, at_ms);
        };
        let read_at = |at_ms| seek_read(at_ms, futures::future::pending().boxed(), false);
        for at_ms in [100_000, 200_000, 300_000] {
            extractor.keep_seek("film_3", &read_at(at_ms), b"").await;
        }
        kept(&[3_000_000, 100_000, 200_000, 300_000]);
        extractor.failed_passes.lock()[0].copied_ms = Some(1_000_000);
        extractor.keep_seek("film_3", &read_at(4_000_000), b"").await;
        kept(&[3_000_000, 4_000_000]);

        // Nor is any once the whole track is there, though it isn't in the cache.
        let block = mks::Block { time_ms: 2_999_000, duration_ms: 500, data: vec![0x16, 0, 3] };
        let copy = mks::to_bytes("S_HDMV/PGS", &[], &[block]);
        let path = extractor.subs_dir.join("whole.part");
        std::fs::write(&path, &copy).unwrap();
        extractor.remember_failed_pass(
            "film_3.mks",
            failed(),
            Some((WholeTrack { path, whole: true, kept: false }, FAILED_PASS_KEPT)),
        );
        extractor.keep_windows("film_3", 0, None).await;
        assert_eq!(extractor.unkept_pictures("film_3", 3_001_000, false).await, Some((copy, true)));
        assert_eq!(parts(dir.path()), 1);
    }

    /// The most that was read of a track is served, though the next pass was cut
    /// short sooner.
    #[tokio::test]
    async fn a_read_cut_short_sooner_takes_nothing_back() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, _) = movie_in(&extractor, dir.path(), &unplaced_movie());
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        let begun = whole_cues(HALF);
        for half in [HALF, &begun] {
            std::fs::write(dir.path().join("half.vtt"), half).unwrap();
            set_back(&extractor, UNREAD_PASS_KEPT);
            assert_eq!(extractor.subtitle(&name, Some(2), Waits::Player).await.unwrap(), HALF);
        }
        assert_eq!(ffmpeg_runs(dir.path()).len(), 2);
    }

    /// A track is still read through its Cues where a pass for another track of
    /// the file, which read it too, was cut short.
    #[tokio::test]
    async fn a_pass_cut_short_keeps_no_other_track_from_its_cues() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::movie());
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        extractor.unreadable.lock().push_back((format!("{key}_4"), None));
        assert_eq!(extractor.subtitle(&name, Some(4), Waits::Player).await.unwrap(), HALF);
        assert!(extractor.failed_pass(&format!("{key}_2")).is_some());
        assert!(extractor.subtitle(&name, Some(2), Waits::Player).await.unwrap().contains("Hello"));
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
    }

    /// What a pass cut short left isn't said to be for that once a pass failed
    /// otherwise: a download goes on without the track.
    #[tokio::test]
    async fn a_failure_after_a_pass_cut_short_is_told() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        std::fs::write(dir.path().join("cut"), b"").unwrap();
        let ask = || extractor.subtitle_track(&name, 2, Waits::Background);
        assert_eq!(ask().await.unwrap(), (HALF.into(), false));
        set_back(&extractor, UNREAD_PASS_KEPT);
        let failed = Arc::new(ApiError::Failed("damaged".into()));
        extractor.remember_failed_pass(&format!("{key}_2"), failed, None);
        assert_eq!(ask().await.unwrap_err().code(), "ffmpeg_failed");
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
    }

    /// A track read whole that can't be kept (something in its way, a full disk)
    /// is served all the same, and the file not read again for each request.
    #[tokio::test]
    async fn a_track_read_whole_that_cannot_be_kept_is_served() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), cut_ffmpeg(dir.path())));
        let (name, key) = movie_in(&extractor, dir.path(), &unplaced_movie());
        std::fs::create_dir_all(extractor.subs_dir.join(vtt_name(&format!("{key}_2"))).join("in the way")).unwrap();
        for _ in 0..3 {
            let wait = Duration::from_secs(30);
            let served = extractor.subtitle_so_far(&name, 2, wait, Waits::Player).await.unwrap();
            assert_eq!(served, (format!("{HALF}{REST}"), true));
            assert_eq!(extractor.subtitle_track(&name, 2, Waits::Background).await.unwrap(), served);
        }
        assert_eq!(ffmpeg_runs(dir.path()).len(), 1);
    }

    /// What an ASS script draws is left out whichever way it becomes WebVTT: a
    /// file of its own, read through a film's Cues, or by FFmpeg with the film,
    /// as far as it has come.
    #[tokio::test]
    async fn shapes_are_no_words_whichever_way_a_script_is_read() {
        if !crate::testing::has_ffmpeg() {
            return;
        }
        let dir = crate::testing::tempdir();
        let (script, film) = (dir.path().join("film.ass"), dir.path().join("film.mkv"));
        let shape = r"{\an7\p1}m 0 0 l 100 0 100 100{\p0}";
        let lines = [
            // Out of order, as scripts are.
            ("0:00:07.00,0:00:08.50,Slanted", "Last, said".to_owned()),
            ("0:00:01.00,0:00:02.05,Default", format!("{shape}Beside it")),
            ("0:00:03.00,0:00:04.00,Default", shape.to_owned()),
            ("0:00:05.00,0:00:06.00,Default", format!(r"Over\N{shape}\N{{\i1}}under{{\i0}}")),
        ]
        .map(|(at, text)| format!("Dialogue: 0,{at},,0,0,0,,{text}\n"));
        let head = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Bold, Italic\n\
                    Style: Default,Arial,0,0\nStyle: Slanted,Arial,0,-1\n\n[Events]\n\
                    Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        std::fs::write(&script, format!("{head}{}", lines.concat())).unwrap();
        let made = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-i"])
            .arg(&script)
            .args(["-c:s", "ass"])
            .arg(&film)
            .status();
        assert!(made.unwrap().success());
        // A shape's `\an` is its whole event's, the words beside it too.
        let words = "WEBVTT\n\n00:01.000 --> 00:02.050 line:0 align:left\nBeside it\n\n\
                     00:05.000 --> 00:06.000 line:0 align:left\nOver\n<i>under</i>\n\n\
                     00:07.000 --> 00:08.500\n<i>Last, said</i>\n";

        let (ff, prober, metrics, media) = tools(&film).await;
        let extractor = Arc::new(Extractor::new(ff, prober, metrics, dir.path().join("subtitles"), 1));
        assert_eq!(extractor.subtitle(&script.to_string_lossy(), None, Waits::Player).await.unwrap(), words);
        let (file, waiting) = (Found::now(&film), Waiting::new(Waits::Player));
        let cues = extractor.through_cues(&file, &media, 0, &waiting).await.unwrap();
        assert_eq!(cues.as_deref(), Some(words));
        std::fs::remove_file(extractor.subs_dir.join(vtt_name(&format!("{}_0", file.key)))).unwrap();
        assert_eq!(extractor.through_ffmpeg(&file, &media, 0, &waiting).await.unwrap(), words);

        // Without the line being written, which stops at its `\N`.
        let begun = format!("{head}{}{}{}", lines[1], lines[0], &lines[3][..60]);
        assert_eq!(
            whole_cues(&as_vtt(begun.into_bytes()).unwrap()),
            "WEBVTT\n\n00:01.000 --> 00:02.050 line:0 align:left\nBeside it\n\n"
        );

        // Later than FFmpeg writes a script's times.
        std::fs::write(&script, format!("{head}{}", lines[0].replace("0:00:0", "11:00:0"))).unwrap();
        let late = extractor.subtitle(&script.to_string_lossy(), None, Waits::Player).await.unwrap();
        assert_eq!(late, "WEBVTT\n\n11:00:07.000 --> 11:00:08.500\n<i>Last, said</i>\n");
    }

    /// Asked for as the transcoder stops, a track is refused rather than waited
    /// for: its extraction is dropped as it is started.
    #[test]
    fn a_track_asked_for_as_the_transcoder_stops_holds_nothing_up() {
        let dir = crate::testing::tempdir();
        let (extractor, name, _) = with_movie(dir.path());
        let file = Found::now(Path::new(&name));
        let stopped = tokio::runtime::Runtime::new().unwrap();
        let handle = stopped.handle().clone();
        stopped.shutdown_background();
        let (tx, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _entered = handle.enter();
            let extraction = extractor.extraction(&file, 2, Waits::Player);
            let _ = tx.send(futures::executor::block_on(extraction.done()).is_err());
        });
        assert_eq!(asked.recv_timeout(Duration::from_secs(20)), Ok(true));
    }

    /// A film read beside its track alone is read no further once a job has the
    /// track so.
    #[tokio::test]
    async fn a_film_is_not_read_on_for_a_track_read_alone() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let mut extractor = extractor_with(dir.path(), slow_ffmpeg(dir.path()));
        // At once: not at a later look.
        (extractor.alone_wait, extractor.left_look) = (Duration::from_millis(100), Duration::from_secs(3600));
        let extractor = Arc::new(extractor);
        let film = Burning::of(&extractor, dir.path(), "hung", &matroska::tests::movie());
        let job = film.job();
        eventually(|| ffmpeg_runs(dir.path()).len() == 1).await;
        assert!(film.is_read() && share.held() == 1);
        share.answers(true);
        job.await.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&film.ass).unwrap().trim(), "alone");
        eventually(|| !film.is_read() && parts(dir.path()) == 0).await;
        assert!(!film.kept().exists());
    }

    /// The film's start isn't guessed: where neither the server nor a probe
    /// says it, FFmpeg reads the film.
    #[tokio::test]
    async fn a_track_to_burn_in_has_the_films_times_or_ffmpegs() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), false)));
        let movie = matroska::tests::movie().write(dir.path());
        let (file, media) = (Found::now(&movie), Arc::new(matroska::tests::movie_media()));
        let ass = dir.path().join("burn.ass");
        assert!(extractor.extract_ass(&file, &media, &TextSource::Embedded(2), &ass).await.is_err());
        assert_eq!(ffmpeg_runs(dir.path()), [[2]]);
        // Probed here, with a start: that one is used.
        extractor.prober.remember(&movie, (*starts_at(1_000)).clone());
        let mut made = Vec::new();
        for media in [media, starts_at(1_000), starts_at(0)] {
            let track = extractor.text_track_alone(&file, &media, 4).await.unwrap().unwrap();
            made.push(std::fs::read(&track).unwrap());
        }
        assert!(made[0] == made[1] && made[0] != made[2]);
    }

    /// The burned-in track is the one FFmpeg makes of the whole film, whatever
    /// its codec and wherever the film starts.
    #[tokio::test]
    async fn a_track_read_through_the_cues_burns_in_as_ffmpeg_reads_it() {
        if !crate::testing::has_ffmpeg() {
            return;
        }
        let ffmpeg = |args: &[&str]| {
            let made = std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y"]).args(args).status();
            assert!(made.unwrap().success(), "{args:?}");
        };
        let dir = crate::testing::tempdir();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let extractor = Arc::new(extractor_with(dir.path(), "ffmpeg".into()));
        let (srt, ass) = (at("a.srt"), at("a.ass"));
        std::fs::write(
            &srt,
            "1\n00:00:01,500 --> 00:00:03,000\n<i>Hello</i>\nthere\n\n2\n00:00:02,120 --> 00:00:04,000\n\
             At the same time\n\n3\n00:00:07,001 --> 00:00:09,999\nBye, {braces}\n",
        )
        .unwrap();
        ffmpeg(&["-i", &srt, &ass]);
        let styled = std::fs::read_to_string(&ass).unwrap().replace("Arial", "Attached Font");
        std::fs::write(&ass, styled.replace("Bye", "{\\\\an8}Bye")).unwrap();
        for (codec, start_ms) in [("srt", 0), ("srt", 3_210), ("webvtt", 0)] {
            let film = at(&format!("{codec} {start_ms}.mkv"));
            let (codecs, start) = (format!("-c:v mpeg4 -c:s:0 {codec} -c:s:1 ass"), secs(start_ms));
            let inputs = ["-f", "lavfi", "-i", "testsrc=duration=12:size=64x64:rate=5", "-i", &srt, "-i", &ass];
            let args = inputs.into_iter().chain("-map 0 -map 1 -map 2".split(' ')).chain(codecs.split(' '));
            ffmpeg(&args.chain(["-output_ts_offset", &start, &film]).collect::<Vec<_>>());
            let (.., media) = tools(Path::new(&film)).await;
            assert_eq!(media.start_ms, Some(start_ms), "as made");
            let file = Found::now(Path::new(&film));
            for index in [1, 2] {
                let (ours, whole) = (at("ours.ass"), at("whole.ass"));
                assert!(extractor.text_track_alone(&file, &media, index).await.unwrap().is_some(), "{codec}");
                extractor.extract_ass(&file, &media, &TextSource::Embedded(index), Path::new(&ours)).await.unwrap();
                ffmpeg(&["-i", &film, "-map", &format!("0:{index}"), "-c:s", "ass", &whole]);
                let [ours, whole] = [ours, whole].map(|file| std::fs::read_to_string(file).unwrap());
                assert_eq!(whole.matches("Dialogue:").count(), 3, "{whole}");
                assert_eq!(ours, whole, "stream {index} ({codec}) of a film that starts at {start_ms} ms");
                let read = extractor.whole_track(&file, index).await.unwrap();
                assert!(read.whole && read.kept && std::fs::read_to_string(&read.path).unwrap() == whole);
            }
        }
    }

    /// On a share that gives so many bytes a second, what is read is what is
    /// waited for: a track to burn in takes a small part of the film.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_track_to_burn_in_takes_little_of_a_big_film() {
        if !crate::testing::has_ffmpeg() {
            return;
        }
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), "ffmpeg".into()));
        let mut film = matroska::tests::movie();
        for (_, blocks) in &mut film.clusters {
            blocks.push((1, 20, None, vec![0; 8_000_000]));
        }
        let movie = film.write(dir.path());
        let whole = std::fs::metadata(&movie).unwrap().len();
        let served = crate::source::tests::serve(&movie).await;
        let file = extractor.prober.look_up(&served.path(), Waits::Player).await.unwrap();
        let ass = dir.path().join("burn.ass");
        extractor.extract_ass(&file, &starts_at(0), &TextSource::Embedded(2), &ass).await.unwrap();
        let read = served.sent();
        assert!(std::fs::read_to_string(&ass).unwrap().contains("Hello"));
        assert!(read > 0 && read < whole / 8, "{read} of {whole} bytes");
    }

    /// A player who asks for a track, or for another of the same file, that
    /// waits for its turn behind work in the background, has a player's turn.
    #[tokio::test]
    async fn a_player_who_joins_a_track_does_not_wait_behind_the_background() {
        let dir = crate::testing::tempdir();
        let extractor = Arc::new(extractor_with(dir.path(), stand_in_ffmpeg(dir.path(), true)));
        let movie = |name| movie_at(&extractor, dir.path(), name, &unplaced_movie()).0;
        let ask = |name: &str, stream, waits| {
            let (extractor, name) = (extractor.clone(), name.to_owned());
            tokio::spawn(async move { extractor.subtitle(&name, Some(stream), waits).await })
        };
        let [first, same, other] = ["first", "same", "other"].map(movie);
        // The background's one pass is taken, for ten seconds.
        ask(&first, 2, Waits::Background);
        eventually(|| ffmpeg_runs(dir.path()).len() == 1).await;
        for (runs, name, stream) in [(2, &same, 2), (3, &other, 4)] {
            ask(name, 2, Waits::Background);
            let key = Found::now(Path::new(name)).key;
            eventually(|| extractor.file_locks.lock().get(&key).is_some_and(|held| held.lock.try_lock().is_err()))
                .await;
            assert_eq!(ffmpeg_runs(dir.path()).len(), runs - 1, "in line");
            ask(name, stream, Waits::Player);
            let ran = eventually(|| ffmpeg_runs(dir.path()).len() == runs);
            tokio::time::timeout(Duration::from_secs(8), ran).await.expect("not in line");
        }
    }

    /// So does one who asks for a picture track that waits for its turn.
    #[tokio::test]
    async fn a_player_who_joins_a_picture_track_does_not_wait_behind_the_background() {
        let dir = crate::testing::tempdir();
        let mut extractor = extractor_with(dir.path(), dir.path().join("no-ffmpeg"));
        extractor.header_wait = Duration::from_millis(300);
        let extractor = Arc::new(extractor);
        let (name, key) = movie_in(&extractor, dir.path(), &matroska::tests::pictures_every_second(10));
        let drive = Found::now(Path::new(&name)).drive;
        let mut turns = Vec::new();
        while let Some(turn) = extractor.cue_reads.take(&drive, Waits::Background).now_or_never() {
            turns.push(turn.unwrap());
        }
        let ask = |waits| {
            let start = PictureStart { from_ms: 0, media: None, asked: waits == Waits::Player, waits };
            extractor.subtitle_matroska_so_far(&name, Some(3), Duration::from_millis(50), start, false)
        };
        assert!(!ask(Waits::Background).await.is_ok_and(|(_, complete)| complete), "in line");
        let _ = ask(Waits::Player).await;
        let whole = dir.path().join("subtitles").join(format!("{key}_3.mks"));
        let read = eventually(|| whole.exists());
        tokio::time::timeout(Duration::from_secs(10), read).await.expect("not in line");
    }

    /// One who asks for a track read through the Cues leaves a pass that the
    /// file's other tracks wait for in the background's line: it takes hours.
    #[tokio::test]
    async fn a_player_whose_track_needs_no_pass_moves_none_up() {
        let dir = crate::testing::tempdir();
        let (extractor, name, key) = with_movie(dir.path());
        extractor.not_through_cues(format!("{key}_4"), "no Cues");
        let drive = Found::now(Path::new(&name)).drive;
        let _turn = extractor.passes.take(&drive, Waits::Background).await.unwrap();
        let (background, path) = (extractor.clone(), name.clone());
        tokio::spawn(async move { background.subtitle(&path, Some(4), Waits::Background).await });
        eventually(|| extractor.file_locks.lock().get(&key).is_some_and(|held| held.lock.try_lock().is_err())).await;
        assert!(extractor.subtitle(&name, Some(2), Waits::Player).await.unwrap().contains("Hello"));
        assert_eq!(extractor.file_locks.lock()[&key].waiting.now(), Waits::Background);
    }
}
