// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/fingerprint.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce), Copyright (c) 2026 the Pley authors.
//! Audio fingerprints of parts of a file, computed by FFmpeg's `chromaprint`
//! muxer. The server compares them across the episodes of a season to find
//! the intro and credits they share. And how dark the key frames of part of
//! a video are, for credits with no audio in common (text on black).
//! Background work: few at a time, fewer for files on one drive, at low process priority, and paused
//! while a playback starts or a transcode runs (see [`crate::background`]),
//! so playback never waits for it.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use transcoder_api::{Cue, CuesSource, Fingerprint, FingerprintRequest, FrameStats, Frames, FramesRequest};

use crate::background::Background;
use crate::error::{ApiError, ApiResult};
use crate::ffmpeg::Ffmpeg;
use crate::probe::{Prober, Slots, Waiting, Waits};
use crate::util::{MEDIA_INPUT_OPTIONS, background_priority, input_arg, secs};

/// Chromaprint's default algorithm works on 11025 Hz audio in frames that
/// advance by 1365 samples: one value per 0.1238 s.
pub const ITEM_SECONDS: f64 = 1365.0 / 11025.0;
const MAX_DURATION_MS: i64 = 30 * 60_000;
const TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub struct Fingerprinter {
    ff: Arc<Ffmpeg>,
    prober: Arc<Prober>,
    background: Arc<Background>,
    /// Files read at once: half of them on one drive at most, rounded up, so
    /// that one that hangs leaves others the rest.
    limiter: Slots,
}

impl Fingerprinter {
    pub fn new(ff: Arc<Ffmpeg>, prober: Arc<Prober>, background: Arc<Background>, concurrency: usize) -> Self {
        let concurrency = concurrency.max(1);
        Self { ff, prober, background, limiter: Slots::new(concurrency, concurrency.div_ceil(2)) }
    }

    pub async fn fingerprint(&self, req: &FingerprintRequest) -> ApiResult<Fingerprint> {
        if !self.ff.caps.chromaprint {
            return Err(ApiError::BadRequest("this FFmpeg build has no chromaprint muxer".into()));
        }
        let file = self.prober.file(&req.path, Waits::Background).await?;
        let path = file.path.as_path();
        let start_ms = req.start_ms.max(0);
        let duration_ms = req.duration_ms.clamp(1_000, MAX_DURATION_MS);
        let map = match req.stream_index {
            Some(index) => format!("0:{index}"),
            None => "0:a:0".to_owned(),
        };

        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error"]);
        if start_ms > 0 {
            cmd.args(["-ss", &secs(start_ms)]);
        }
        cmd.args(["-t", &secs(duration_ms)]).args(MEDIA_INPUT_OPTIONS).arg("-i").arg(input_arg(path));
        // Mono 11025 Hz is what Chromaprint analyses anyway; resampling here
        // is cheaper than letting it resample a 48 kHz surround track.
        cmd.args(["-map", &map, "-vn", "-sn", "-dn", "-ac", "1", "-ar", "11025"]);
        cmd.args(["-f", "chromaprint", "-fp_format", "raw", "-"]);
        background_priority(&mut cmd);

        let _slot = self.limiter.take(&file.drive).await.map_err(|e| ApiError::Internal(e.into()))?;
        let ran = self.background.run(cmd, TIMEOUT);
        let (raw, _) = self.prober.unless_unread(&file, &Waiting::default(), ran).await?;
        Ok(Fingerprint { start_ms, item_seconds: ITEM_SECONDS, data: parse_raw(&raw) })
    }

    /// Darkness and contrast of the key frames of part of the first video
    /// stream. Only key frames are decoded (a few seconds apart), shrunk
    /// before measuring: cheap next to reading the file.
    pub async fn frames(&self, req: &FramesRequest) -> ApiResult<Frames> {
        let file = self.prober.file(&req.path, Waits::Background).await?;
        let path = file.path.as_path();
        let start_ms = req.start_ms.max(0);
        let duration_ms = req.duration_ms.clamp(1_000, MAX_DURATION_MS);
        // An embedded picture track is read with the key frames, in the same
        // pass over the file: its packets' times and sizes, as `framecrc`.
        let picture = req.subtitles.as_ref().filter(|s| !s.text).and_then(|s| s.stream);
        let command = |with_picture: bool| {
            let mut cmd = self.ff.command();
            // The measurements come through the log.
            cmd.args(["-nostats", "-loglevel", "info", "-skip_frame", "nokey"]);
            if start_ms > 0 {
                cmd.args(["-ss", &secs(start_ms)]);
            }
            cmd.args(["-t", &secs(duration_ms)]).args(MEDIA_INPUT_OPTIONS).arg("-i").arg(input_arg(path));
            cmd.args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf", FRAME_STATS, "-f", "null", "-"]);
            if let (true, Some(stream)) = (with_picture, picture) {
                cmd.args(["-map", &format!("0:{stream}"), "-c", "copy", "-f", "framecrc", "pipe:1"]);
            }
            background_priority(&mut cmd);
            cmd
        };

        let _slot = self.limiter.take(&file.drive).await.map_err(|e| ApiError::Internal(e.into()))?;
        let ran = self.background.run_limited(command(picture.is_some()), TIMEOUT, MAX_CUES_BYTES);
        let (out, log, read_picture) = match self.prober.unless_unread(&file, &Waiting::default(), ran).await {
            Ok((out, log)) => (out, log, picture.is_some()),
            // The subtitles in the way: the key frames alone. A pass that ran
            // out of time, or a file that can't be read, isn't run again.
            Err(err @ ApiError::Failed(_)) if picture.is_some() => {
                tracing::debug!("key frames of {} without their subtitles: {err:?}", req.path);
                let ran = self.background.run(command(false), TIMEOUT);
                let (out, log) = self.prober.unless_unread(&file, &Waiting::default(), ran).await?;
                (out, log, false)
            }
            Err(err) => return Err(err),
        };
        let frames = parse_frame_stats(&log, start_ms);
        // Subtitles that can't be read leave the cues unknown, not empty.
        let cues = match (&req.subtitles, picture) {
            (Some(_), Some(_)) => {
                read_picture.then(|| picture_cues(&parse_framecrc(&String::from_utf8_lossy(&out), start_ms)))
            }
            (Some(source), None) => {
                match self.text_cues(path, source, start_ms, duration_ms).await {
                    Ok(cues) => Some(cues),
                    Err(err) => {
                        // Not unknown for good: all of it is asked for again.
                        // A bad sector alone, maybe far past the part asked
                        // for, doesn't lose the key frames.
                        if let Some(unread) = self.prober.unread(&file, Waits::Background).await {
                            return Err(ApiError::Internal(unread.into()));
                        }
                        tracing::debug!("no subtitle cues for {}: {err:?}", req.path);
                        None
                    }
                }
            }
            (None, _) => None,
        };
        Ok(Frames { frames, cues: cues.and_then(bounded) })
    }

    /// The lines of an embedded text track over part of a file. `-copyts`
    /// keeps their times as they are in the file: seeking otherwise shifts
    /// them by the lines between the key frame before the start and the
    /// start. Without a length FFmpeg reads only the subtitle packets to the
    /// end of the file, many times faster than with one.
    async fn text_cues(
        &self,
        video: &Path,
        source: &CuesSource,
        start_ms: i64,
        duration_ms: i64,
    ) -> ApiResult<Vec<Cue>> {
        let Some(stream) = source.stream.filter(|_| source.text) else {
            return Err(ApiError::BadRequest("no text subtitles to read".into()));
        };
        let end_ms = start_ms + duration_ms;
        let mut cmd = self.ff.command();
        cmd.args(["-loglevel", "error", "-copyts", "-ss", &secs(start_ms)])
            .args(MEDIA_INPUT_OPTIONS)
            .arg("-i")
            .arg(input_arg(video))
            .args(["-map", &format!("0:{stream}"), "-f", "srt", "-"]);
        background_priority(&mut cmd);
        let (out, _) = self.background.run_limited(cmd, CUES_TIMEOUT, MAX_CUES_BYTES).await?;
        let cues = parse_srt(&String::from_utf8_lossy(&out), 0);
        Ok(cues.into_iter().filter(|c| c.end_ms > start_ms && c.start_ms < end_ms).collect())
    }
}

/// Cues a track may have, and the length of their text: a track can't make
/// the reply or the server's cache grow without end.
const MAX_CUES: usize = 4_000;
const MAX_CUE_TEXT: usize = 200;
/// The most of a track read for its cues, as SRT or a `framecrc` listing:
/// [`MAX_CUES`] cues take far less. A track with more leaves them unknown.
const MAX_CUES_BYTES: usize = 4 << 20;
/// Reading a text track's lines takes seconds; a stuck read is given up.
const CUES_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// The cues with their text cut short, or none for a track with too many:
/// cutting the list would drop its last cues, which tell whether anyone
/// speaks after the credits.
fn bounded(mut cues: Vec<Cue>) -> Option<Vec<Cue>> {
    if cues.len() > MAX_CUES {
        return None;
    }
    for cue in &mut cues {
        if let Some((cut, _)) = cue.text.char_indices().nth(MAX_CUE_TEXT) {
            cue.text.truncate(cut);
        }
    }
    Some(cues)
}

/// The cues of SRT text, `offset_ms` added to their times. Each block is a
/// number, a `00:00:01,000 --> 00:00:02,500` line and the text.
fn parse_srt(srt: &str, offset_ms: i64) -> Vec<Cue> {
    let time = |s: &str| -> Option<i64> {
        let (hms, ms) = s.trim().split_once([',', '.'])?;
        let mut parts = hms.split(':').map(|p| p.trim().parse::<i64>());
        let (h, m, s) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
        Some(((h * 60 + m) * 60 + s) * 1000 + ms.trim().get(..3.min(ms.trim().len()))?.parse::<i64>().ok()?)
    };
    let mut cues = Vec::new();
    for block in srt.replace('\r', "").split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some((from, to)) = lines.next().and_then(|l| l.split_once("-->")) else { continue };
        let (Some(start), Some(end)) = (time(from), time(to.split_whitespace().next().unwrap_or(""))) else { continue };
        let text = lines.collect::<Vec<_>>().join("\n");
        cues.push(Cue { start_ms: start + offset_ms, end_ms: end + offset_ms, text });
    }
    cues
}

/// The time base a line of a `framecrc` listing gives its first stream.
pub(crate) fn time_base(line: &str) -> Option<(i64, i64)> {
    let (num, den) = line.trim().strip_prefix("#tb 0:")?.trim().split_once('/')?;
    let base = (num.parse().ok()?, den.parse().ok()?);
    (base.0 > 0 && base.1 > 0).then_some(base)
}

/// Whether a packet a `framecrc` listing gives is a keyframe, by the `fields`
/// past its size: its flags (`F=0x1`) are left out where they are a
/// keyframe's alone. `None` where they make no sense.
pub(crate) fn is_key<'a>(mut fields: impl Iterator<Item = &'a str>) -> Option<bool> {
    match fields.find_map(|field| field.strip_prefix("F=0x")) {
        Some(flags) => Some(u32::from_str_radix(flags, 16).ok()? & 1 == 1),
        None => Some(true),
    }
}

/// `(ms, size)` of each packet of a `framecrc` listing of one stream, its
/// `#tb` time base turned into ms and `offset_ms` added.
fn parse_framecrc(listing: &str, offset_ms: i64) -> Vec<(i64, usize)> {
    let mut base = (1_i64, 1_000_i64);
    let mut packets = Vec::new();
    for line in listing.lines().map(str::trim) {
        if let Some(said) = time_base(line) {
            base = said;
            continue;
        }
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        // A packet without a time (`i64::MIN`), or one too far out to be in
        // the file, is left out.
        if let [_, _, pts, _, size, ..] = fields[..]
            && let (Ok(pts), Ok(size)) = (pts.parse::<i64>(), size.parse::<usize>())
            && let Some(ms) = pts
                .checked_mul(base.0)
                .and_then(|t| t.checked_mul(1_000))
                .and_then(|t| offset_ms.checked_add(t / base.1))
        {
            packets.push((ms, size));
        }
    }
    packets
}

/// When picture subtitles show, from their packets: a picture (more than
/// [`PICTURE_PACKET`] bytes, the largest packet at its time: a picture can
/// come in several segments) shows until the next time a packet comes, often
/// the small one that clears it.
fn picture_cues(packets: &[(i64, usize)]) -> Vec<Cue> {
    let mut times: Vec<(i64, usize)> = packets.to_vec();
    times.sort_unstable();
    times.dedup_by(|later, earlier| {
        let same = later.0 == earlier.0;
        if same {
            earlier.1 = earlier.1.max(later.1);
        }
        same
    });
    times
        .iter()
        .enumerate()
        .filter(|(_, (_, size))| *size > PICTURE_PACKET)
        .map(|(i, &(t, _))| Cue {
            start_ms: t,
            end_ms: times.get(i + 1).map_or(t + 3_000, |p| p.0),
            text: String::new(),
        })
        .collect()
}

/// Picture subtitle packets larger than this hold a picture; smaller ones
/// clear the screen.
const PICTURE_PACKET: usize = 200;

/// Small 8-bit frames (HDR ones too), then the share of near-black pixels and
/// the luma and saturation statistics of each.
const FRAME_STATS: &str = "scale=320:-2,format=yuv420p,blackframe=amount=0:threshold=32,signalstats,metadata=print";

/// The `metadata=print` lines of an FFmpeg log: a `frame:… pts_time:…` line
/// opens each frame, `lavfi.<filter>.<key>=<value>` lines follow.
fn parse_frame_stats(log: &str, start_ms: i64) -> Vec<FrameStats> {
    let mut frames: Vec<FrameStats> = Vec::new();
    for line in log.lines().filter(|l| l.contains("Parsed_metadata")) {
        let text = line.split_once("] ").map_or(line, |(_, rest)| rest).trim();
        if let Some(time) = text.split_whitespace().find_map(|w| w.strip_prefix("pts_time:")) {
            if let Ok(seconds) = time.parse::<f64>() {
                frames.push(FrameStats { ms: start_ms + (seconds * 1000.0).round() as i64, ..Default::default() });
            }
            continue;
        }
        let (Some(frame), Some((key, value))) = (frames.last_mut(), text.split_once('=')) else { continue };
        let Ok(value) = value.parse::<f32>() else { continue };
        match key {
            "lavfi.blackframe.pblack" => frame.black = value,
            "lavfi.signalstats.YLOW" => frame.ylow = value,
            "lavfi.signalstats.YHIGH" => frame.yhigh = value,
            "lavfi.signalstats.YMAX" => frame.ymax = value,
            "lavfi.signalstats.SATAVG" => frame.sat = value,
            _ => {}
        }
    }
    frames.sort_by_key(|f| f.ms);
    frames
}

/// `fp_format=raw` writes the values as native-endian (little-endian on every
/// platform FFmpeg runs on) 32-bit integers.
fn parse_raw(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for FFmpeg in `dir` that writes a few bytes. A file
    /// `cut` there makes it say its input couldn't be read on, one `fails`
    /// makes it fail, and one `drops` first makes the film go away. One
    /// `cut_next` or `drops_next` does so from its next run on.
    fn ffmpeg(dir: &Path) -> std::path::PathBuf {
        let [cut, fails, drops, cut_next, drops_next, film, away] =
            ["cut", "fails", "drops", "cut_next", "drops_next", "film.mkv", "away.mkv"]
                .map(|name| dir.join(name).display().to_string());
        let error = "[in#0/matroska,webm @ 0x5580] Error during demuxing: Input/output error";
        crate::testing::program(
            dir,
            &format!(
                "if [ -e '{drops}' ]; then mv '{film}' '{away}'; fi\n\
                 echo abc\n\
                 if [ -e '{cut}' ]; then echo '{error}' >&2; fi\n\
                 if [ -e '{fails}' ]; then echo 'Nothing was written' >&2; exit 1; fi\n\
                 if [ -e '{cut_next}' ]; then mv '{cut_next}' '{cut}'; fi\n\
                 if [ -e '{drops_next}' ]; then mv '{drops_next}' '{drops}'; fi"
            ),
            &format!(
                "if exist \"{drops}\" move \"{film}\" \"{away}\">nul\n\
                 echo abc\n\
                 if exist \"{cut}\" echo {error}>&2\n\
                 if exist \"{fails}\" (echo Nothing was written>&2& exit /b 1)\n\
                 if exist \"{cut_next}\" move \"{cut_next}\" \"{cut}\">nul\n\
                 if exist \"{drops_next}\" move \"{drops_next}\" \"{drops}\">nul\n\
                 exit /b 0"
            ),
        )
    }

    /// A drive that hangs holds one turn, of fingerprints and credits' key
    /// frames together: those of files on another are read meanwhile.
    #[tokio::test]
    async fn a_drive_that_hangs_holds_up_none_of_another() {
        let dir = crate::testing::tempdir();
        let ff = Arc::new(Ffmpeg {
            ffmpeg: crate::testing::hanging(dir.path()),
            ffprobe: dir.path().join("no-ffprobe"),
            caps: transcoder_api::Capabilities { chromaprint: true, ..Default::default() },
            segment_times_relative: true,
        });
        let prober = Arc::new(Prober::new(ff.clone(), Arc::default(), 1));
        let fingerprinter = Arc::new(Fingerprinter::new(ff, prober, Background::new(), 2));
        std::fs::create_dir(dir.path().join("hung")).unwrap();
        let file = |name: &str| {
            let film = dir.path().join(name);
            std::fs::write(&film, b"not really a film").unwrap();
            film.to_string_lossy().into_owned()
        };
        let audio = |name| FingerprintRequest { path: file(name), duration_ms: 60_000, ..Default::default() };
        let video = |name| FramesRequest { path: file(name), duration_ms: 60_000, ..Default::default() };

        let (first, second) = (audio("hung/a.mkv"), video("hung/b.mkv"));
        let stuck = [
            tokio::spawn({
                let fingerprinter = fingerprinter.clone();
                async move { fingerprinter.fingerprint(&first).await.map(|_| ()) }
            }),
            tokio::spawn({
                let fingerprinter = fingerprinter.clone();
                async move { fingerprinter.frames(&second).await.map(|_| ()) }
            }),
        ];
        crate::testing::eventually(|| fingerprinter.limiter.taken(2) == 1).await;
        // FFmpeg fails at once on these: they had their turns.
        let soon = Duration::from_secs(8);
        let (audio, video) = (audio("a.mkv"), video("b.mkv"));
        let read = tokio::time::timeout(soon, fingerprinter.fingerprint(&audio)).await.expect("not held up");
        assert!(matches!(read, Err(ApiError::Failed(_))));
        let read = tokio::time::timeout(soon, fingerprinter.frames(&video)).await.expect("not held up");
        assert!(matches!(read, Err(ApiError::Failed(_))));
        assert_eq!(fingerprinter.limiter.taken(2), 1, "one of the drive that hangs at a time");
        stuck.iter().for_each(|read| read.abort());
    }

    /// FFmpeg exits as if all were well where a read error cuts its input
    /// short: what it made of it isn't the whole part's. Nor is a file that
    /// can't be read a damaged one.
    #[tokio::test]
    async fn what_a_read_error_cuts_short_is_not_taken_for_whole() {
        let dir = crate::testing::tempdir();
        let caps = transcoder_api::Capabilities { chromaprint: true, ..Default::default() };
        let ff = Arc::new(Ffmpeg {
            ffmpeg: ffmpeg(dir.path()),
            ffprobe: dir.path().join("no-ffprobe"),
            caps,
            segment_times_relative: true,
        });
        let prober = Arc::new(Prober::new(ff.clone(), Arc::default(), 1));
        let fingerprinter = Fingerprinter::new(ff, prober, Background::new(), 1);
        let film = dir.path().join("film.mkv");
        std::fs::write(&film, b"not really a film").unwrap();
        let path = film.to_string_lossy().into_owned();
        let audio = FingerprintRequest { path: path.clone(), duration_ms: 60_000, ..Default::default() };
        let subtitles = Some(CuesSource { stream: Some(2), text: false });
        let video = FramesRequest { path, duration_ms: 60_000, subtitles, ..Default::default() };

        for (there, whole, damaged) in [
            (&[][..], true, false),
            (&["cut"][..], false, false),
            (&["cut", "fails"][..], false, false),
            (&["fails"][..], false, true),
            (&["fails", "drops"][..], false, false),
        ] {
            for frames in [false, true] {
                for name in there {
                    std::fs::write(dir.path().join(name), b"").unwrap();
                }
                let answer = if frames {
                    fingerprinter.frames(&video).await.map(|_| ())
                } else {
                    fingerprinter.fingerprint(&audio).await.map(|_| ())
                };
                assert_eq!(answer.is_ok(), whole, "{there:?}, frames: {frames}, {answer:?}");
                let failed = matches!(answer, Err(ApiError::Failed(_)));
                assert_eq!(failed, damaged, "{there:?}, frames: {frames}, {answer:?}");
                for name in there {
                    std::fs::remove_file(dir.path().join(name)).unwrap();
                }
                if there.contains(&"drops") {
                    std::fs::rename(dir.path().join("away.mkv"), &film).unwrap();
                }
            }
        }

        // The cues of a text track take a run of their own, after the key
        // frames': unknown where a read error cuts it short, and all of it
        // asked for again where the file can't be read at all.
        let subtitles = Some(CuesSource { stream: Some(2), text: true });
        let video = FramesRequest { subtitles, ..video };
        assert_eq!(fingerprinter.frames(&video).await.unwrap().cues, Some(Vec::new()));
        std::fs::write(dir.path().join("cut_next"), b"").unwrap();
        assert_eq!(fingerprinter.frames(&video).await.unwrap().cues, None);
        std::fs::remove_file(dir.path().join("cut")).unwrap();
        for next in ["cut_next", "drops_next"] {
            std::fs::write(dir.path().join(next), b"").unwrap();
        }
        let answer = fingerprinter.frames(&video).await;
        assert!(matches!(answer, Err(ApiError::Internal(_))), "{answer:?}");
    }

    #[test]
    fn parses_srt_cues() {
        let srt = "1\r\n00:00:02,562 --> 00:00:04,062\r\nWhere were you?\r\n\r\n\
            2\n00:00:04,097 --> 00:00:06,630 X1:0\n<i>Out.</i>\nLate.\n\n3\nbroken\n\n";
        let cues = parse_srt(srt, 2_529_000);
        assert_eq!(
            cues,
            [
                Cue { start_ms: 2_531_562, end_ms: 2_533_062, text: "Where were you?".into() },
                Cue { start_ms: 2_533_097, end_ms: 2_535_630, text: "<i>Out.</i>\nLate.".into() },
            ]
        );
        assert!(parse_srt("", 0).is_empty());
    }

    #[test]
    fn cues_are_bounded_and_too_many_are_unknown() {
        let cue = |i: i64, text: String| Cue { start_ms: i * 1_000, end_ms: i * 1_000 + 900, text };
        let long = bounded(vec![cue(0, "é".repeat(500))]).expect("one cue");
        assert_eq!(long[0].text.chars().count(), MAX_CUE_TEXT);
        let full: Vec<Cue> = (0..MAX_CUES as i64).map(|i| cue(i, "Line.".into())).collect();
        assert_eq!(bounded(full.clone()).map(|c| c.len()), Some(MAX_CUES));
        // One more and the last ones would be missing: whether anyone speaks
        // at the end is unknown.
        let over = [full, vec![cue(MAX_CUES as i64, "Hello?".into())]].concat();
        assert_eq!(bounded(over), None);
    }

    #[test]
    fn picture_cues_show_until_the_next_packet() {
        // A picture, the small packet clearing it, a picture at the end.
        let listing = "#tb 0: 1/1000
#media_type 0: subtitle
#codec_id 0: hdmv_pgs_subtitle
            0,          0,          0,        0,     4810, 0x5e3a20c1
            0,       2550,       2550,        0,       30, 0x0aa30c2b
            0,       4754,       4754,        0,     5120, 0x1c0f4e22
";
        let packets = parse_framecrc(listing, 2_526_808);
        assert_eq!(packets, [(2_526_808, 4810), (2_529_358, 30), (2_531_562, 5120)]);
        assert_eq!(
            picture_cues(&packets),
            [
                Cue { start_ms: 2_526_808, end_ms: 2_529_358, text: String::new() },
                Cue { start_ms: 2_531_562, end_ms: 2_534_562, text: String::new() },
            ]
        );
        // A 90 kHz time base.
        assert_eq!(
            parse_framecrc(
                "#tb 0: 1/90000
0, 900000, 900000, 0, 500, 0x0
",
                0
            ),
            [(10_000, 500)]
        );
        // A packet without a time, and one whose time can't be in a file.
        let listing = format!(
            "#tb 0: 1/1000\n0, {min}, {min}, 0, 500, 0x0\n0, {max}, {max}, 0, 500, 0x0\n0, 7, 7, 0, 500, 0x0\n",
            min = i64::MIN,
            max = i64::MAX
        );
        assert_eq!(parse_framecrc(&listing, 1_000), [(1_007, 500)]);
    }

    #[test]
    fn parses_frame_stats_from_the_log() {
        let log = "Input #0, matroska,webm, from 'x.mkv':\n\
            [Parsed_metadata_4 @ 000002341e3513c0] frame:0    pts:259     pts_time:0.259\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.blackframe.pblack=95\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.signalstats.YMIN=16\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.signalstats.YLOW=16\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.signalstats.YHIGH=16\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.signalstats.YMAX=194\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.signalstats.SATAVG=0.119403\n\
            [Parsed_metadata_4 @ 000002341e3513c0] frame:1    pts:4096    pts_time:4.096\n\
            [Parsed_metadata_4 @ 000002341e3513c0] lavfi.blackframe.pblack=8\n";
        let frames = parse_frame_stats(log, 3_220_000);
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0],
            FrameStats { ms: 3_220_259, black: 95.0, ylow: 16.0, yhigh: 16.0, ymax: 194.0, sat: 0.119403 }
        );
        assert_eq!((frames[1].ms, frames[1].black), (3_224_096, 8.0));
    }

    #[test]
    fn parses_little_endian_values() {
        assert_eq!(parse_raw(&[1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 9]), vec![1, u32::MAX]);
        assert!((ITEM_SECONDS - 0.1238).abs() < 0.0001);
    }
}
