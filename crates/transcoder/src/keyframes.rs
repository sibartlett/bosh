// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/keyframes.rs (https://github.com/pley-media-server/pley, commit
// 3eb451cce), Copyright (c) 2026 the Pley authors.
//! Keyframe index used to segment stream-copied (remuxed) video exactly on
//! keyframes, cached on disk per file version.
//!
//! Matroska and MP4/MOV files carry an index of their own (Cues; sample
//! tables and fragment headers), read in milliseconds when a job is created.
//! Other files, or ones whose index can't be trusted, need every packet
//! read: that runs in the background, one file at a time on each drive and two
//! in all, out of the way of playbacks and transcodes (see
//! [`crate::background`]), and jobs transcode until it is done.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::bail;
use parking_lot::Mutex;
use tokio::sync::mpsc;

use crate::background::Background;
use crate::extract::rescale;
use crate::ffmpeg::Ffmpeg;
use crate::fingerprint::{is_key, time_base};
use crate::metrics::Metrics;
use crate::probe::{ASKED_AT_ONCE, Asks, Drive, Found, Slots, Unread, Waits};
use crate::source::Source;
use crate::util::{MEDIA_INPUT_OPTIONS, background_priority, input_arg, touch, write_atomically};

const MEMORY_ENTRIES: usize = 256;
/// How long creating a job may spend reading a file's own index (only walking
/// thousands of movie fragments on slow storage comes near it); beyond that
/// the job transcodes and the index is finished in the background. Counted
/// from the file's first bytes read: a disk waking from sleep (seconds on a
/// NAS) holds up a transcode as long, so waiting for it costs nothing, and a
/// remux, which reads the file from there at the disk's speed, starts sooner
/// than a transcode would.
const READ_BUDGET: Duration = Duration::from_secs(2);
/// The same for an address ([`crate::source`]), where every seek is a
/// request to wherever the media is: the job transcodes when its index
/// isn't read by then, as when the address stops answering part way. The
/// reading goes on, and the next job has the index.
const REMOTE_READ_BUDGET: Duration = Duration::from_secs(10);
/// The longest a scan of every packet takes, paused time not counted
/// (a whole file read over a slow share; it never stopped before).
const SCAN_TIMEOUT: Duration = Duration::from_secs(12 * 3600);
/// A file whose scan failed or found nothing isn't scanned again this soon:
/// jobs and item pages ask each time, and each scan reads all of the file, or up
/// to its bad sector.
const SCANS_APART: Duration = Duration::from_secs(10 * 60);

pub struct KeyframeStore {
    dir: PathBuf,
    memory: Mutex<HashMap<String, Arc<Vec<i64>>>>,
    pending: Mutex<HashSet<String>>,
    /// The latest scans that left no index, and when ([`SCANS_APART`]).
    failed: Mutex<HashMap<String, Instant>>,
    /// Addresses whose own index is being read ([`Self::get_or_read`]).
    reading: Mutex<HashSet<String>>,
    /// Files whose own index is read at once at most, on one drive.
    turns: Asks<Drive>,
    queue: mpsc::UnboundedSender<Found>,
}

impl KeyframeStore {
    pub fn new(ff: Arc<Ffmpeg>, metrics: Arc<Metrics>, background: Arc<Background>, dir: PathBuf) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        let (tx, mut rx) = mpsc::unbounded_channel::<Found>();
        let store = Arc::new(Self {
            dir,
            memory: Mutex::default(),
            pending: Mutex::default(),
            failed: Mutex::default(),
            reading: Mutex::default(),
            turns: Asks::new(ASKED_AT_ONCE, ASKED_AT_ONCE),
            queue: tx,
        });
        let worker = Arc::downgrade(&store);
        tokio::spawn(async move {
            // One file at a time on each drive, so that one that doesn't
            // answer leaves the others a turn.
            let turns = Arc::new(Slots::for_each_drive(1));
            while let Some(file) = rx.recv().await {
                let (turns, worker) = (turns.clone(), worker.clone());
                let (ff, background, metrics) = (ff.clone(), background.clone(), metrics.clone());
                tokio::spawn(async move {
                    let Ok(_turn) = turns.take(&file.drive).await else { return };
                    background.wait().await;
                    let Some(store) = worker.upgrade() else { return };
                    Metrics::inc(&metrics.keyframe_scans);
                    store.build(&ff, &background, file).await;
                });
            }
        });
        store
    }

    /// Builds and saves the index of `file` in the background: its own, or
    /// else by reading every packet.
    async fn build(&self, ff: &Ffmpeg, background: &Background, file: Found) {
        let Found { path, key, .. } = file;
        let started = Instant::now();
        let own = {
            let path = path.clone();
            tokio::task::spawn_blocking(move || container_index(&path, None)).await.ok().flatten()
        };
        let result = match own {
            Some((times, _)) => Ok(times),
            None => scan(ff, background, &path).await,
        };
        match result {
            Ok(times) if !times.is_empty() => {
                tracing::debug!(
                    "keyframe index for {} ({} keyframes) built in {:.1}s",
                    path.display(),
                    times.len(),
                    started.elapsed().as_secs_f32()
                );
                self.save(&key, times).await;
            }
            ended => {
                match ended {
                    Err(err) => tracing::warn!("keyframe scan failed for {}: {err:#}", path.display()),
                    Ok(_) => tracing::debug!("no keyframe of {} has a time", path.display()),
                }
                let mut failed = self.failed.lock();
                failed.retain(|_, at| at.elapsed() < SCANS_APART);
                failed.insert(key.clone(), Instant::now());
            }
        }
        self.pending.lock().remove(&key);
    }

    /// Cached keyframe times (ms) for `file`, if an index exists.
    pub fn get(&self, file: &Found) -> Option<Arc<Vec<i64>>> {
        let key = &file.key;
        if let Some(hit) = self.memory.lock().get(key) {
            return Some(hit.clone());
        }
        let file = self.dir.join(format!("{key}.txt"));
        let text = std::fs::read_to_string(&file).ok()?;
        let times: Vec<i64> = text.lines().filter_map(|l| l.trim().parse().ok()).collect();
        if times.is_empty() {
            return None;
        }
        // In use: cache pruning keeps it.
        touch(&file);
        let times = Arc::new(times);
        self.remember(key.clone(), times.clone());
        Some(times)
    }

    /// Like [`get`](Self::get), but without a cached index first reads the
    /// file's own (Matroska cues, MP4 sample tables), which takes
    /// milliseconds once the file's drive has a turn, for who `waits`.
    pub async fn get_or_read(self: &Arc<Self>, found: &Found, waits: Waits) -> Option<Arc<Vec<i64>>> {
        if let Some(hit) = self.get(found) {
            return Some(hit);
        }
        let (path, key) = (found.path.clone(), found.key.clone());
        let remote = crate::source::is_remote(&path);
        // An address that stops answering ends its reading by itself.
        let turn = if remote { None } else { Some(self.turns.of(&found.drive, waits).acquire_owned().await.ok()?) };
        let budget = if remote { REMOTE_READ_BUDGET } else { READ_BUDGET };
        let deadline = Instant::now() + budget;
        // An address is read once at a time: another job waits for that
        // reading, as long as it would for its own.
        if remote && !self.reading.lock().insert(key.clone()) {
            while Instant::now() < deadline && self.reading.lock().contains(&key) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            return self.get(found);
        }
        let (store, file, started) = (self.clone(), path, Instant::now());
        // A file's index past the budget is the background scan's; an
        // address has none, so its reading goes on to the end.
        let until = (!remote).then_some(budget);
        let reading = tokio::spawn(async move {
            let index = {
                let file = file.clone();
                let read = tokio::task::spawn_blocking(move || {
                    let _turn = turn;
                    container_index(&file, until)
                });
                read.await.ok().flatten()
            };
            if let Some((times, source)) = &index {
                tracing::debug!(
                    "keyframe index for {} read from {source} ({} keyframes, {:.0} ms)",
                    file.display(),
                    times.len(),
                    started.elapsed().as_secs_f64() * 1000.0
                );
                store.save(&key, times.clone()).await;
            }
            store.reading.lock().remove(&key);
            index.map(|(times, _)| Arc::new(times))
        });
        // An address may take longer than the job can wait: what it reads
        // is kept all the same.
        let read = if remote { tokio::time::timeout(budget, reading).await.ok()? } else { reading.await };
        read.ok().flatten()
    }

    /// Queue an index build unless one exists or is already queued. Never
    /// for an address ([`crate::source`]): reading every packet would fetch
    /// all of its media. Nor for a file whose scan has just failed
    /// ([`SCANS_APART`]).
    pub fn request(&self, file: &Found) {
        let Found { path, key, .. } = file;
        if crate::source::is_remote(path) {
            return;
        }
        if self.memory.lock().contains_key(key) || self.dir.join(format!("{key}.txt")).exists() {
            return;
        }
        if self.failed.lock().get(key).is_some_and(|at| at.elapsed() < SCANS_APART) {
            return;
        }
        if self.pending.lock().insert(key.clone()) {
            let _ = self.queue.send(file.clone());
        }
    }

    async fn save(&self, key: &str, times: Vec<i64>) {
        if times.is_empty() {
            return;
        }
        let text: String = times.iter().map(|t| format!("{t}\n")).collect();
        // Whole or not at all (a truncated index would misplace segment
        // boundaries), even when a job and the background worker save the
        // same one at once.
        let path = self.dir.join(format!("{key}.txt"));
        let _ = tokio::task::spawn_blocking(move || write_atomically(&path, text.as_bytes())).await;
        self.remember(key.to_owned(), Arc::new(times));
    }

    fn remember(&self, key: String, times: Arc<Vec<i64>>) {
        let mut memory = self.memory.lock();
        if memory.len() >= MEMORY_ENTRIES {
            memory.clear();
        }
        memory.insert(key, times);
    }
}

/// Keyframe times from the file's own index, recognized by content rather
/// than by name: Matroska cues or MP4/MOV sample tables. `None` when it has
/// none that can be trusted (the caller scans packets instead). Blocking.
/// With `budget`, it gives up on a walk that takes longer, counted once the
/// file's first bytes are read (see [`READ_BUDGET`]).
fn container_index(path: &Path, budget: Option<Duration>) -> Option<(Vec<i64>, &'static str)> {
    use std::io::Read;
    let mut head = Vec::with_capacity(12);
    Source::open(path).ok()?.take(12).read_to_end(&mut head).ok()?;
    let deadline = budget.map(|budget| Instant::now() + budget);
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return crate::matroska::cue_keyframes(path).map(|times| (times, "Matroska cues"));
    }
    if crate::mp4::sniff(&head) {
        return match crate::mp4::keyframes(path, deadline) {
            Ok(times) => Some((times, "MP4 sample tables")),
            Err(why) => {
                tracing::debug!("no keyframe index in {}: {why}", path.display());
                None
            }
        };
    }
    None
}

/// Keeps each packet's time as the file has it. To write packets, FFmpeg
/// moves up times that go back (recordings joined into one file) and fills in
/// missing ones (AVI), by their decode times: with ones in order, all before
/// any real time, it has nothing to mend.
const TIMES_AS_THEY_ARE: &str = "setts=pts=PTS:dts=N-1000000000000";

/// Read every video packet and collect keyframe timestamps. By FFmpeg rather
/// than FFprobe, which says nothing of a read error that ends the file early:
/// FFmpeg's log does ([`Unread::in_log`]).
pub(crate) async fn scan(ff: &Ffmpeg, background: &Background, path: &Path) -> anyhow::Result<Vec<i64>> {
    let mut cmd = ff.command();
    cmd.args(["-loglevel", "error", "-copyts"]).args(MEDIA_INPUT_OPTIONS).arg("-i").arg(input_arg(path)).args([
        "-map",
        "0:v:0",
        "-c",
        "copy",
        "-bsf:v",
        TIMES_AS_THEY_ARE,
        "-f",
        "framecrc",
        "-",
    ]);
    // Background work: playback comes first.
    background_priority(&mut cmd);
    let (mut base, mut times) = ((1, 1_000), Vec::new());
    let packet = |line: &str| match time_base(line) {
        Some(said) => base = said,
        None => times.extend(keyframe(line, base)),
    };
    // Paused while a playback starts, a transcode runs or a player's
    // subtitles are read.
    let ran = background.run_reading(cmd, SCAN_TIMEOUT, packet).await;
    let (status, log) = ran.map_err(|e| anyhow::anyhow!("{e:?}"))?;
    if let Some(unread) = Unread::in_log(&log) {
        return Err(unread.into());
    }
    if !status.success() {
        bail!("ffmpeg exited with {status}: {}", log.lines().last().unwrap_or_default());
    }
    times.sort_unstable();
    times.dedup();
    Ok(times)
}

/// The time (ms) of the packet on a line of a `framecrc` listing, in `base`,
/// when it is a keyframe's and has one: `"0, 0, 126000, 3600, 8772,
/// 0x2bc810ed"`, with its flags after (`F=0x0`) when it is anything else or
/// more.
fn keyframe(line: &str, base: (i64, i64)) -> Option<i64> {
    let mut fields = line.split(',').map(str::trim);
    let pts: i64 = fields.nth(2)?.parse().ok()?;
    if pts < 0 || !is_key(fields)? {
        return None;
    }
    rescale(pts, base, (1, 1_000))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::file_key;

    fn store(dir: &Path) -> Arc<KeyframeStore> {
        store_with(dir, dir.join("no-ffmpeg"))
    }

    #[tokio::test]
    async fn indexes_are_kept_per_file_version() {
        let dir = tempfile::tempdir().unwrap();
        let movie = dir.path().join("movie.mp4");
        std::fs::write(&movie, b"frames").unwrap();
        let keyframes = store(dir.path());
        assert!(keyframes.get(&Found::now(&movie)).is_none());
        keyframes.save(&file_key(&movie).unwrap(), vec![0, 2_002, 4_004]).await;
        assert_eq!(keyframes.get(&Found::now(&movie)).as_deref(), Some(&vec![0, 2_002, 4_004]));
        // On disk too: a new store (a restarted transcoder) finds it.
        let restarted = store(dir.path());
        assert_eq!(restarted.get(&Found::now(&movie)).as_deref(), Some(&vec![0, 2_002, 4_004]));
        // An index exists: no scan is queued.
        restarted.request(&Found::now(&movie));
        assert!(restarted.pending.lock().is_empty());
        // A replaced file needs a new index; empty ones are never stored.
        std::fs::write(&movie, b"other frames").unwrap();
        assert!(restarted.get(&Found::now(&movie)).is_none());
        restarted.save(&file_key(&movie).unwrap(), vec![]).await;
        assert!(restarted.get(&Found::now(&movie)).is_none());
        // Neither Matroska nor MP4 inside: it waits for a scan.
        assert!(restarted.get_or_read(&Found::now(&movie), Waits::Player).await.is_none());
        // Nothing half-written is left behind.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("keyframes"))
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn keyframes_are_told_from_what_ffmpeg_lists() {
        let base = (1, 90_000);
        assert_eq!(keyframe("0,  -10,     126000,     3600,     8772, 0x2bc810ed", base), Some(1_400));
        // The rest of a line is its side data.
        let side = "S=1, MPEGTS Stream ID,        1, 0x00e000e0";
        assert_eq!(keyframe(&format!("0, -10, 126045, 3600, 8772, 0x2bc810ed, {side}"), base), Some(1_401));
        assert_eq!(keyframe(&format!("0, -9, 129600, 3600, 4462, 0x2da53e22, F=0x0, {side}"), base), None);
        // Damaged, and a keyframe or not.
        assert_eq!(keyframe("0, -9, 90000, 3600, 4462, 0x2da53e22, F=0x3", base), Some(1_000));
        assert_eq!(keyframe("0, -9, 90000, 3600, 4462, 0x2da53e22, F=0x2", base), None);
        // Before the start, without a time, and what isn't a packet.
        assert_eq!(keyframe("0, -10, -3600, 3600, 8772, 0x2bc810ed", base), None);
        assert_eq!(keyframe(&format!("0, -10, {}, 1, 8766, 0xb8390ff3", i64::MIN), base), None);
        assert_eq!(keyframe("#extradata 0:       37, 0xb61009f5", base), None);
    }

    /// A store whose FFmpeg is `ffmpeg`.
    fn store_with(dir: &Path, ffmpeg: PathBuf) -> Arc<KeyframeStore> {
        let ff =
            Ffmpeg { ffmpeg, ffprobe: dir.join("no-ffprobe"), caps: Default::default(), segment_times_relative: true };
        KeyframeStore::new(Arc::new(ff), Arc::new(Metrics::default()), Background::new(), dir.join("keyframes"))
    }

    /// Waits until no scan of `store`'s is queued or runs.
    async fn scanned(store: &KeyframeStore) {
        crate::testing::eventually(|| store.pending.lock().is_empty()).await;
    }

    /// FFmpeg exits as if all were well where a read error ends a file part
    /// way: the keyframes before it aren't the file's index.
    #[tokio::test]
    async fn a_scan_a_read_error_cuts_short_leaves_no_index() {
        let dir = crate::testing::tempdir();
        let [movie, cut, runs] = ["movie.ts", "cut", "runs"].map(|name| dir.path().join(name));
        std::fs::write(&movie, b"not really a recording").unwrap();
        let listing =
            ["#tb 0: 1/1000", "0, -2, 0, 40, 9, 0x1", "0, -1, 40, 40, 9, 0x1, F=0x0", "0, 0, 2000, 40, 9, 0x1"];
        let said = "[in#0/mpegts @ 0x5580] Error during demuxing: Input/output error";
        let (cut_at, runs_at) = (cut.display(), runs.display());
        let ffmpeg = crate::testing::program(
            dir.path(),
            &format!(
                "echo run >> '{runs_at}'\n{}\nif [ -e '{cut_at}' ]; then echo '{said}' >&2; fi",
                listing.map(|line| format!("echo '{line}'")).join("\n")
            ),
            &format!(
                "echo run>>\"{runs_at}\"\n{}\nif exist \"{cut_at}\" echo {said}>&2\nexit /b 0",
                listing.map(|line| format!("echo {line}")).join("\n")
            ),
        );
        let keyframes = store_with(dir.path(), ffmpeg);
        let runs = || std::fs::read_to_string(&runs).unwrap().lines().count();

        std::fs::write(&cut, b"").unwrap();
        keyframes.request(&Found::now(&movie));
        scanned(&keyframes).await;
        assert_eq!((keyframes.get(&Found::now(&movie)), runs()), (None, 1));
        assert_eq!(std::fs::read_dir(dir.path().join("keyframes")).unwrap().count(), 0);
        // Not read again at once, as each job and item page asks...
        std::fs::remove_file(&cut).unwrap();
        keyframes.request(&Found::now(&movie));
        assert!(keyframes.pending.lock().is_empty());
        // ...but a while later.
        let Some(long_ago) = Instant::now().checked_sub(SCANS_APART) else { return };
        keyframes.failed.lock().values_mut().for_each(|at| *at = long_ago);
        keyframes.request(&Found::now(&movie));
        scanned(&keyframes).await;
        assert_eq!((keyframes.get(&Found::now(&movie)).as_deref(), runs()), (Some(&vec![0, 2_000]), 2));
    }

    /// H.264 in AVI has no times, however often it is read through.
    #[tokio::test]
    async fn a_file_without_keyframe_times_is_not_scanned_at_every_request() {
        let dir = crate::testing::tempdir();
        let movie = dir.path().join("movie.avi");
        std::fs::write(&movie, b"not really a film").unwrap();
        let ffmpeg = crate::testing::program(dir.path(), "exit 0", "exit /b 0");
        let keyframes = store_with(dir.path(), ffmpeg);
        keyframes.request(&Found::now(&movie));
        scanned(&keyframes).await;
        assert!(keyframes.get(&Found::now(&movie)).is_none());
        keyframes.request(&Found::now(&movie));
        assert!(keyframes.pending.lock().is_empty());
    }

    /// FFmpeg's own listing and log: every keyframe at the time FFprobe gives
    /// it, whatever the file does with its times, and a read error told.
    #[tokio::test]
    async fn scans_find_the_times_ffprobe_does() {
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let dir = crate::testing::tempdir();
        let at = |name: &str| dir.path().join(name);
        let make = |name: &str, more: &[&str]| {
            let made = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=duration=6:size=160x90:rate=25"])
                .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "25", "-bf", "2"])
                .args(more)
                .arg(at(name))
                .status()
                .unwrap();
            assert!(made.success(), "{name}");
            std::fs::read(at(name)).unwrap()
        };
        // Its times go back as the second recording begins, by less than
        // FFmpeg takes for a new start.
        let (first, later) = (make("first.ts", &[]), make("later.ts", &["-output_ts_offset", "4"]));
        std::fs::write(at("joined.ts"), [&later[..], &first].concat()).unwrap();
        make("no-times.avi", &["-bf", "0"]);
        make("disc.m2ts", &["-f", "mpegts", "-mpegts_m2ts_mode", "1"]);
        make("before-the-start.mkv", &["-output_ts_offset", "-0.5", "-avoid_negative_ts", "disabled"]);
        let ff = Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            caps: Default::default(),
            segment_times_relative: true,
        };
        let background = Background::new();
        for (name, count) in
            [("first.ts", 6), ("joined.ts", 12), ("no-times.avi", 0), ("disc.m2ts", 6), ("before-the-start.mkv", 5)]
        {
            let theirs = crate::testing::ffprobe_keyframes(&at(name));
            assert_eq!(scan(&ff, &background, &at(name)).await.unwrap(), theirs, "{name}");
            assert_eq!(theirs.len(), count, "{name}: {theirs:?}");
        }
        let (start, len) = (first[..first.len() * 6 / 10].to_vec(), first.len());
        let cut = crate::testing::serve_once(start, len).await;
        let err = scan(&ff, &background, Path::new(&cut)).await.unwrap_err();
        assert!(err.to_string().contains("couldn't be read to its end"), "{err:#}");
    }

    /// The smallest MP4 with a video track of three keyframes, 1 s apart.
    fn tiny_mp4() -> Vec<u8> {
        fn bx(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
            let payload = parts.concat();
            [&((payload.len() + 8) as u32).to_be_bytes()[..], kind, &payload].concat()
        }
        fn full(kind: &[u8; 4], words: &[u32]) -> Vec<u8> {
            let payload: Vec<u8> = [0u32].iter().chain(words).flat_map(|w| w.to_be_bytes()).collect();
            bx(kind, &[&payload])
        }
        let stbl = bx(
            b"stbl",
            &[
                &full(b"stsd", &[1, 16, u32::from_be_bytes(*b"avc1"), 0]),
                &full(b"stts", &[1, 3, 1000]),
                &full(b"stsc", &[1, 1, 1, 1]),
                &full(b"stsz", &[0, 3]),
                &full(b"stco", &[3]),
            ],
        );
        let hdlr = full(b"hdlr", &[0, u32::from_be_bytes(*b"vide"), 0, 0, 0]);
        let mdia = bx(b"mdia", &[&full(b"mdhd", &[0, 0, 1000, 3000, 0]), &hdlr, &bx(b"minf", &[&stbl])]);
        let trak = bx(b"trak", &[&full(b"tkhd", &[0, 0, 1, 0, 0]), &mdia]);
        let moov = bx(b"moov", &[&full(b"mvhd", &[0, 0, 1000, 3000]), &trak]);
        [bx(b"ftyp", &[b"isom"]), moov, bx(b"mdat", &[&[0; 8]])].concat()
    }

    #[tokio::test]
    async fn mp4_indexes_are_read_on_the_spot() {
        let dir = tempfile::tempdir().unwrap();
        // Recognized by its content, whatever its name.
        let movie = dir.path().join("movie.m4v.part");
        std::fs::write(&movie, tiny_mp4()).unwrap();
        let keyframes = store(dir.path());
        assert_eq!(
            keyframes.get_or_read(&Found::now(&movie), Waits::Player).await.as_deref(),
            Some(&vec![0, 1_000, 2_000])
        );
        // Saved: a restarted transcoder has it without reading the file.
        assert_eq!(store(dir.path()).get(&Found::now(&movie)).as_deref(), Some(&vec![0, 1_000, 2_000]));
        // A damaged one is left to the background scan.
        let broken = dir.path().join("broken.mp4");
        std::fs::write(&broken, &tiny_mp4()[..60]).unwrap();
        assert!(keyframes.get_or_read(&Found::now(&broken), Waits::Player).await.is_none());
    }

    /// A share that hangs holds one scan and a few reads of files' own
    /// indexes, and those of files on other drives go on.
    #[tokio::test]
    async fn a_share_that_hangs_holds_up_no_index_of_other_drives() {
        let dir = crate::testing::tempdir();
        let (share, _) = crate::probe::HungShare::reads(dir.path());
        let found = |name: String| {
            let file = dir.path().join(name);
            std::fs::write(&file, b"neither Matroska nor MP4").unwrap();
            Found::now(&file)
        };
        let keyframes = store(dir.path());
        for n in 0..3 {
            keyframes.request(&found(format!("hung/scanned {n}.ts")));
        }
        crate::testing::eventually(|| share.held() == 1).await;
        let other = found("other.ts".into());
        keyframes.request(&other);
        crate::testing::eventually(|| keyframes.failed.lock().contains_key(&other.key)).await;

        for n in 0..6 {
            let (keyframes, file) = (keyframes.clone(), found(format!("hung/played {n}.ts")));
            tokio::spawn(async move { keyframes.get_or_read(&file, Waits::Player).await });
        }
        crate::testing::eventually(|| share.held() == 1 + ASKED_AT_ONCE).await;
        let read = keyframes.get_or_read(&other, Waits::Player);
        assert_eq!(tokio::time::timeout(Duration::from_secs(10), read).await, Ok(None));
        assert_eq!(share.most(), 1 + ASKED_AT_ONCE);
    }
}
