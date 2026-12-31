//! A tuner's pause buffer (live.md#pausing-and-rewinding): what its feed
//! sent in the last minutes, held on disk in the cache, never in memory,
//! as a run of files each a few seconds long. Its viewers read it from
//! where they are: a viewer that pauses stops reading, and picks up where
//! it was while that's still held; one that rewinds starts again from a
//! keyframe further back; back to live starts from the last keyframe.
//!
//! What's held is bounded by time (the setting, 1 to 60 minutes) and by
//! size: the oldest files go first. A reader whose place went starts again
//! from the oldest keyframe held.
//!
//! Positions are bytes since the tuner started, the same across files and
//! feeds: a feed that fails over to another goes on writing where the
//! last stopped, so viewers keep their place.

use std::collections::VecDeque;
use std::io::{self, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use context::Context;
use live_api::times::Times;
use live_api::ts::{Codecs, Scanner};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::watch;

/// A file is closed for a new one at a keyframe once it's this old, or at
/// any chunk once it's [`FILE_AT_MOST`] old or [`FILE_BYTES`] large.
const FILE_SPAN: Duration = Duration::from_secs(2);
const FILE_AT_MOST: Duration = Duration::from_secs(8);
const FILE_BYTES: u64 = 16 << 20;
/// What a reader reads at once.
const READ_BYTES: usize = 64 << 10;
/// A moment is marked this often without a keyframe, for a feed that marks
/// none.
const MARK_EVERY: Duration = Duration::from_secs(1);
/// What a buffer holds once it has held this long tells the rate its feed
/// comes at, for the room it may still take.
const RATE_KNOWN_AFTER: Duration = Duration::from_secs(30);
/// Marks further apart than this have a stall between them: that time
/// isn't counted in the rate the feed comes at. An HLS feed's segments
/// come up to 12 s or so apart; just under the tuner's own stall
/// (`Timings::stall`, 15 s), after which a silent feed is connected again.
const STALL_AFTER: Duration = Duration::from_secs(14);

/// Where a reader starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// The last keyframe: live.
    Live,
    /// The keyframe at or before this far behind live, in milliseconds.
    Behind(u64),
}

/// What's held, as a viewer's state says it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bounds {
    /// How far back the buffer goes, in milliseconds behind live.
    pub held_ms: u64,
    /// Bytes held on disk.
    pub bytes: u64,
}

/// A moment in the feed: a keyframe, or a time without one.
#[derive(Debug, Clone, Copy)]
struct Mark {
    pos: u64,
    /// When it came, on the context's clock.
    at: Duration,
    keyframe: bool,
}

#[derive(Debug)]
struct Span {
    no: u64,
    start: u64,
    end: u64,
    /// When its last byte came.
    last: Duration,
}

struct State {
    files: VecDeque<Span>,
    marks: VecDeque<Mark>,
    /// The first byte held, and the byte after the last.
    start: u64,
    end: u64,
    /// When the last byte came.
    last: Duration,
    tables: Option<[Bytes; 2]>,
    codecs: Option<Codecs>,
    /// Written no more: readers end at the end.
    closed: bool,
}

/// A tuner's pause buffer. Its writer is the tuner's pull; its readers are
/// viewers' streams and the transcoder's input.
pub struct Buffer {
    dir: PathBuf,
    context: Context,
    held_for: Duration,
    bytes_at_most: u64,
    state: Mutex<State>,
    written: watch::Sender<u64>,
}

impl Buffer {
    /// A buffer in `dir` (made, and emptied, now) holding `held_for` of the
    /// feed, at most `bytes_at_most` bytes of it.
    pub async fn new(
        dir: PathBuf,
        context: Context,
        held_for: Duration,
        bytes_at_most: u64,
    ) -> io::Result<(Arc<Self>, Writer)> {
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::create_dir_all(&dir).await?;
        let now = context.clock().elapsed();
        let buffer = Arc::new(Self {
            dir,
            context,
            held_for,
            bytes_at_most: bytes_at_most.max(FILE_BYTES * 2),
            state: Mutex::new(State {
                files: VecDeque::new(),
                marks: VecDeque::new(),
                start: 0,
                end: 0,
                last: now,
                tables: None,
                codecs: None,
                closed: false,
            }),
            written: watch::channel(0).0,
        });
        let writer = Writer {
            buffer: buffer.clone(),
            file: None,
            times: Times::default(),
            scanner: Scanner::default(),
            last_mark: None,
        };
        Ok((buffer, writer))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Duration {
        self.context.clock().elapsed()
    }

    fn path(&self, no: u64) -> PathBuf {
        file_path(&self.dir, no)
    }

    /// What the feed's PMT says its streams are, once it has come.
    pub fn codecs(&self) -> Option<Codecs> {
        self.state().codecs.clone()
    }

    /// A starting viewer needs the PMT, which may come after the first write.
    pub async fn wait_for_codecs(&self) {
        let mut written = self.written.subscribe();
        let _ = written
            .wait_for(|_| {
                let state = self.state();
                state.codecs.is_some() || state.closed
            })
            .await;
    }

    /// The bytes it may still grow by before its oldest go: to its size
    /// cap, or, once it has held long enough to tell the rate its feed
    /// comes at ([`RATE_KNOWN_AFTER`], stalls left out), to what its time
    /// limit lets it reach at half again that rate, where that's less.
    pub fn room(&self) -> u64 {
        let state = self.state();
        let held = state.end - state.start;
        // Up to the last write, and leaving out stalls, so a feed that
        // stalled, or stalls now, doesn't seem to slow.
        let between: Duration =
            state.marks.iter().zip(state.marks.iter().skip(1)).map(|(a, b)| flowing(a.at, b.at)).sum();
        let span = state.marks.back().map_or(Duration::ZERO, |m| between + flowing(m.at, state.last));
        let mut most = self.bytes_at_most;
        if span >= RATE_KNOWN_AFTER {
            let reach = u128::from(held) * self.held_for.as_millis() * 3 / (2 * span.as_millis());
            most = most.min(u64::try_from(reach).unwrap_or(u64::MAX));
        }
        most.saturating_sub(held)
    }

    /// Whether anything came yet.
    pub fn has_data(&self) -> bool {
        self.state().end > 0
    }

    /// What's held, as far back as it goes.
    pub fn bounds(&self) -> Bounds {
        let state = self.state();
        let now = self.now();
        let oldest = state.marks.front().map_or(now, |m| m.at);
        Bounds {
            held_ms: u64::try_from(now.saturating_sub(oldest).as_millis()).unwrap_or(u64::MAX),
            bytes: state.end - state.start,
        }
    }

    /// How far behind live the byte at `pos` came, in milliseconds.
    pub fn behind_ms(&self, pos: u64) -> u64 {
        let state = self.state();
        let now = self.now();
        let at = state.marks.iter().rev().find(|m| m.pos <= pos).map_or_else(
            || state.marks.front().map_or(now, |m| m.at),
            |m| {
                // A reader at the end is live, however long ago it came.
                if pos >= state.end { now } else { m.at }
            },
        );
        u64::try_from(now.saturating_sub(at).as_millis()).unwrap_or(u64::MAX)
    }

    /// A reader from `from`, with the feed's tables first when it starts
    /// at a keyframe.
    pub fn reader(self: &Arc<Self>, from: From) -> Reader {
        let pos = self.start_at(from);
        let tables = self.state().tables.clone().map(Vec::from).unwrap_or_default();
        Reader { buffer: self.clone(), pos, file: None, pending: tables.into(), seen: self.written.subscribe() }
    }

    /// Where a reader from `from` starts.
    fn start_at(&self, from: From) -> u64 {
        let state = self.state();
        let now = self.now();
        let want = match from {
            From::Live => now,
            From::Behind(ms) => now.saturating_sub(Duration::from_millis(ms)),
        };
        // The newest keyframe at or before the moment wanted; else the
        // newest mark of any kind; else the start.
        let keyframe = state.marks.iter().rev().find(|m| m.keyframe && m.at <= want);
        let any = state.marks.iter().rev().find(|m| m.at <= want);
        match (keyframe, from) {
            (Some(k), _) => k.pos,
            // Further back than anything held: the oldest keyframe.
            (None, From::Behind(_)) => {
                state.marks.iter().find(|m| m.keyframe).or(state.marks.front()).map_or(state.start, |m| m.pos)
            }
            (None, From::Live) => any.map_or(state.end, |m| m.pos),
        }
    }

    /// Where a reader whose place went picks up: the oldest keyframe held.
    fn oldest_keyframe(&self) -> u64 {
        let state = self.state();
        state.marks.iter().find(|m| m.keyframe).map_or(state.start, |m| m.pos)
    }

    /// Written no more: readers end once they reach the end.
    pub fn close(&self) {
        self.state().closed = true;
        self.written.send_modify(|_| {});
    }

    /// Takes the files away: the tuner stopped.
    pub async fn remove(&self) {
        self.close();
        let _ = tokio::fs::remove_dir_all(&self.dir).await;
    }
}

fn file_path(dir: &Path, no: u64) -> PathBuf {
    dir.join(format!("{no:08}.ts"))
}

/// Writes a buffer: the tuner's pull, the one writer.
pub struct Writer {
    buffer: Arc<Buffer>,
    /// The file being written, its number, and when it was opened.
    file: Option<(tokio::fs::File, u64, Duration)>,
    /// Keeps what's written on one clock, whatever the provider's does.
    times: Times,
    scanner: Scanner,
    last_mark: Option<Duration>,
}

impl Writer {
    /// The same feed follows, connected to again: from a packet's start.
    pub fn new_connection(&mut self) {
        self.times.new_connection();
    }

    /// Another feed's stream follows from here (a failover): its packets and
    /// tables are read afresh, and its times go on from the last feed's.
    pub fn new_stream(&mut self) {
        self.times.new_stream();
        self.scanner = Scanner::default();
    }

    /// Adds `chunk`, its times following on from what's there, then lets go
    /// of what's past the buffer's time and size.
    pub async fn write(&mut self, chunk: &[u8]) -> io::Result<()> {
        let chunk = &self.times.follow_on(chunk);
        if chunk.is_empty() {
            return Ok(());
        }
        let buffer = self.buffer.clone();
        let now = buffer.now();
        let keyframe = self.scanner.scan(chunk);
        let (end, size) = {
            let state = buffer.state();
            let size = state.files.back().map_or(0, |f| f.end - f.start);
            (state.end, size)
        };
        let rotate = match &self.file {
            None => true,
            Some((_, _, opened)) => {
                let age = now.saturating_sub(*opened);
                (keyframe.is_some() && age >= FILE_SPAN) || age >= FILE_AT_MOST || size >= FILE_BYTES
            }
        };
        if rotate {
            if let Some((mut file, _, _)) = self.file.take() {
                file.flush().await?;
            }
            let no = buffer.state().files.back().map_or(0, |f| f.no + 1);
            let file = tokio::fs::File::create(buffer.path(no)).await?;
            buffer.state().files.push_back(Span { no, start: end, end, last: now });
            self.file = Some((file, no, now));
        }
        if let Some((file, _, _)) = self.file.as_mut() {
            file.write_all(chunk).await?;
            file.flush().await?;
        }
        let gone = {
            let mut state = buffer.state();
            let start_of_chunk = state.end;
            state.end += chunk.len() as u64;
            state.last = now;
            let end = state.end;
            if let Some(span) = state.files.back_mut() {
                span.end = end;
                span.last = now;
            }
            if let Some(at) = keyframe {
                let pos = start_of_chunk.saturating_add_signed(at);
                state.marks.push_back(Mark { pos, at: now, keyframe: true });
                self.last_mark = Some(now);
            } else if self.last_mark.is_none_or(|m| now.saturating_sub(m) >= MARK_EVERY) {
                state.marks.push_back(Mark { pos: start_of_chunk, at: now, keyframe: false });
                self.last_mark = Some(now);
            }
            if let Some(tables) = self.scanner.tables() {
                state.tables = Some(tables);
            }
            if let Some(codecs) = self.scanner.codecs() {
                state.codecs = Some(codecs);
            }
            evict(&mut state, now, buffer.held_for, buffer.bytes_at_most)
        };
        for no in gone {
            // A reader holding it open keeps reading it; it goes when that
            // closes (Windows too: files are opened to allow it).
            let _ = tokio::fs::remove_file(buffer.path(no)).await;
        }
        let end = buffer.state().end;
        buffer.written.send_replace(end);
        Ok(())
    }
}

/// The time from one mark to the next that counts for the feed's rate:
/// none where it stalled between them.
fn flowing(from: Duration, to: Duration) -> Duration {
    let gap = to.saturating_sub(from);
    if gap > STALL_AFTER { Duration::ZERO } else { gap }
}

/// Lets go of the oldest files past `held_for` or `bytes_at_most`, never
/// the one being written: the numbers of those to take away.
fn evict(state: &mut State, now: Duration, held_for: Duration, bytes_at_most: u64) -> Vec<u64> {
    let mut gone = Vec::new();
    while state.files.len() > 1 {
        let Some(front) = state.files.front() else { break };
        let old = now.saturating_sub(front.last) > held_for;
        let large = state.end - state.start > bytes_at_most;
        if !old && !large {
            break;
        }
        let no = front.no;
        state.files.pop_front();
        state.start = state.files.front().map_or(state.end, |f| f.start);
        while state.marks.front().is_some_and(|m| m.pos < state.start) {
            state.marks.pop_front();
        }
        gone.push(no);
    }
    gone
}

/// Reads a buffer from a place, following it as it's written.
pub struct Reader {
    buffer: Arc<Buffer>,
    pos: u64,
    /// The file open, its number, and where in the stream it starts.
    file: Option<(tokio::fs::File, u64)>,
    /// The tables, before what follows a keyframe.
    pending: VecDeque<Bytes>,
    seen: watch::Receiver<u64>,
}

impl Reader {
    /// Where it is.
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// The next bytes, waiting for them at the end; `None` once the
    /// buffer is closed and read to its end.
    pub async fn next(&mut self) -> Option<io::Result<Bytes>> {
        loop {
            let (start, end, closed, span) = {
                let state = self.buffer.state();
                let span = state
                    .files
                    .iter()
                    .find(|f| f.start <= self.pos && self.pos < f.end)
                    .map(|f| (f.no, f.start, f.end));
                (state.start, state.end, state.closed, span)
            };
            if self.pos < start {
                // Its place went: the oldest keyframe held, with the tables.
                self.pos = self.buffer.oldest_keyframe();
                self.file = None;
                self.pending = self.buffer.state().tables.clone().map(Vec::from).unwrap_or_default().into();
            }
            if let Some(tables) = self.pending.pop_front() {
                return Some(Ok(tables));
            }
            if self.pos < end
                && let Some((no, file_start, file_end)) = span
            {
                match self.read(no, file_start, file_end).await {
                    Ok(Some(bytes)) => return Some(Ok(bytes)),
                    // Gone meanwhile: looked at again.
                    Ok(None) => continue,
                    Err(err) => return Some(Err(err)),
                }
            }
            if closed {
                return None;
            }
            if self.seen.changed().await.is_err() {
                return None;
            }
        }
    }

    /// Reads from file `no` (starting at `file_start`, held up to
    /// `file_end`); `None` when it's gone.
    async fn read(&mut self, no: u64, file_start: u64, file_end: u64) -> io::Result<Option<Bytes>> {
        if self.file.as_ref().is_none_or(|(_, open)| *open != no) {
            let mut file = match tokio::fs::File::open(self.buffer.path(no)).await {
                Ok(file) => file,
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    // Let go of while it was being found: what's held now.
                    let start = self.buffer.state().start;
                    if self.pos < start {
                        return Ok(None);
                    }
                    return Err(err);
                }
                Err(err) => return Err(err),
            };
            file.seek(SeekFrom::Start(self.pos - file_start)).await?;
            self.file = Some((file, no));
        }
        let Some((file, _)) = self.file.as_mut() else { return Ok(None) };
        let want = usize::try_from(file_end - self.pos).unwrap_or(READ_BYTES).min(READ_BYTES);
        let mut out = vec![0; want];
        let read = file.read(&mut out).await?;
        if read == 0 {
            // At the end of what it holds: the next file, or more of this.
            self.file = None;
            return Ok(None);
        }
        out.truncate(read);
        self.pos += read as u64;
        Ok(Some(Bytes::from(out)))
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use live_api::ts::fake::{SECOND, gop, keyframe, steps, timed};

    use super::*;

    fn clock() -> (Context, Arc<context::ManualClock>) {
        let clock = Arc::new(context::ManualClock::new(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000)));
        (Context::new(clock.clone(), Arc::new(context::SeededRandom::new(1))), clock)
    }

    #[tokio::test]
    async fn a_clock_that_starts_again_goes_on_in_what_its_viewers_read() {
        let dir = tempfile::tempdir().unwrap();
        let (context, _) = clock();
        let (buffer, mut writer) =
            Buffer::new(dir.path().join("b"), context, Duration::from_secs(300), 1 << 30).await.unwrap();
        let mut reader = buffer.reader(From::Live);
        let hour = 3600 * SECOND;
        // A break within a connection, another connection cut short in a
        // packet, then another feed.
        for t in [hour, hour + SECOND, 5 * SECOND, 6 * SECOND] {
            writer.write(&timed(t)).await.unwrap();
        }
        writer.write(&timed(7 * SECOND)[..700]).await.unwrap();
        writer.new_connection();
        writer.write(&timed(20 * hour)).await.unwrap();
        writer.new_stream();
        writer.write(&timed(20 * hour + 30 * SECOND)).await.unwrap();
        let end = buffer.state().end;
        let read = read_all(&mut reader, end).await;
        // Another feed's frames may last any time: it's a frame on, at 25 a second.
        let second = SECOND as i64;
        assert_eq!(steps(&read), [second, second, second, second, second, second / 25]);
    }

    async fn read_all(reader: &mut Reader, end: u64) -> Vec<u8> {
        let mut out = Vec::new();
        while reader.position() < end || !reader.pending.is_empty() {
            out.extend_from_slice(&reader.next().await.unwrap().unwrap());
        }
        out
    }

    #[tokio::test]
    async fn a_starting_viewer_wakes_on_the_tables_or_the_end_of_the_feed() {
        let dir = tempfile::tempdir().unwrap();
        for closes in [false, true] {
            let (buffer, mut writer) =
                Buffer::new(dir.path().join("b"), clock().0, Duration::from_secs(60), 1 << 30).await.unwrap();
            let mut wait = std::pin::pin!(buffer.wait_for_codecs());
            assert!(futures_util::poll!(&mut wait).is_pending());
            writer.write(&live_api::ts::fake::pat()).await.unwrap();
            assert!(futures_util::poll!(&mut wait).is_pending());
            if closes {
                buffer.close();
            } else {
                writer.write(&gop(1, 2)).await.unwrap();
            }
            assert!(futures_util::poll!(&mut wait).is_ready());
            // A write or close before the viewer subscribes is seen too.
            assert!(futures_util::poll!(std::pin::pin!(buffer.wait_for_codecs())).is_ready());
            assert_eq!(buffer.codecs().is_none(), closes);
        }
    }

    #[tokio::test]
    async fn readers_start_at_a_keyframe_and_go_back_within_it() {
        let dir = tempfile::tempdir().unwrap();
        let (context, clock) = clock();
        let (buffer, mut writer) =
            Buffer::new(dir.path().join("b"), context, Duration::from_secs(60), 1 << 30).await.unwrap();
        // A second of feed each, ten seconds.
        for n in 0..10 {
            writer.write(&gop(n, 5)).await.unwrap();
            clock.advance(Duration::from_secs(1));
        }
        let end = buffer.state().end;
        let size = gop(0, 5).len() as u64;
        // Live: the last keyframe, after the tables.
        let mut live = buffer.reader(From::Live);
        assert_eq!(live.position(), 9 * size + 2 * 188);
        let read = read_all(&mut live, end).await;
        assert!(read.starts_with(&[gop(0, 0)[..2 * 188].to_vec(), keyframe(9)].concat()), "tables, then the keyframe");
        // Three seconds back: the keyframe that came then.
        let back = buffer.reader(From::Behind(3_000));
        assert_eq!(back.position(), 7 * size + 2 * 188);
        assert_eq!(buffer.behind_ms(back.position()), 3_000);
        // Further back than it goes: the oldest.
        assert_eq!(buffer.reader(From::Behind(3_600_000)).position(), 2 * 188);
        assert_eq!(buffer.bounds().held_ms, 10_000);
    }

    #[tokio::test]
    async fn its_room_is_what_its_time_limit_lets_it_reach_once_its_rate_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let (context, clock) = clock();
        let cap = 1 << 30;
        let (buffer, mut writer) =
            Buffer::new(dir.path().join("b"), context, Duration::from_secs(60), cap).await.unwrap();
        assert_eq!(buffer.room(), cap, "nothing held: its cap");
        for n in 0..10 {
            writer.write(&gop(n, 5)).await.unwrap();
            clock.advance(Duration::from_secs(1));
        }
        let held = buffer.bounds().bytes;
        assert_eq!(buffer.room(), cap - held, "its rate not known yet: up to its cap");
        for n in 10..40 {
            writer.write(&gop(n, 5)).await.unwrap();
            clock.advance(Duration::from_secs(1));
        }
        // Written over 39 s, its first write to its last.
        let (held, span) = (buffer.bounds().bytes, 39_000);
        // Its minute at half again the rate it came at, less what it holds.
        let reach = held * 60_000 * 3 / (2 * span);
        assert_eq!(buffer.room(), reach - held);
        assert!(buffer.room() < cap / 1000, "far under its cap: {}", buffer.room());
        // Its feed stalled: the rate it came at stays.
        clock.advance(Duration::from_secs(600));
        assert_eq!(buffer.room(), reach - held, "a stall doesn't slow its rate");
    }

    #[tokio::test]
    async fn a_stall_that_ended_doesnt_slow_its_rate() {
        let dir = tempfile::tempdir().unwrap();
        let (context, clock) = clock();
        let (buffer, mut writer) =
            Buffer::new(dir.path().join("b"), context, Duration::from_secs(600), 1 << 30).await.unwrap();
        for n in 0..20 {
            writer.write(&gop(n, 5)).await.unwrap();
            clock.advance(Duration::from_secs(1));
        }
        // Silent a minute, then on again: the minute isn't counted.
        clock.advance(Duration::from_secs(60));
        for n in 20..40 {
            writer.write(&gop(n, 5)).await.unwrap();
            clock.advance(Duration::from_secs(1));
        }
        // Written over 38 s, a second a write, the stall left out.
        let (held, span) = (buffer.bounds().bytes, 38_000);
        assert_eq!(buffer.room(), held * 600_000 * 3 / (2 * span) - held);
    }

    #[tokio::test]
    async fn what_is_past_its_time_goes_and_a_reader_there_moves_on() {
        let dir = tempfile::tempdir().unwrap();
        let (context, clock) = clock();
        let (buffer, mut writer) =
            Buffer::new(dir.path().join("b"), context, Duration::from_secs(5), 1 << 30).await.unwrap();
        let mut paused = None;
        for n in 0..30 {
            writer.write(&gop(n, 5)).await.unwrap();
            if n == 1 {
                paused = Some(buffer.reader(From::Live));
            }
            clock.advance(Duration::from_secs(1));
        }
        // Five seconds and the file being written are held, no more.
        let held = buffer.bounds().held_ms;
        assert!((5_000..=10_000).contains(&held), "{held}");
        let files = std::fs::read_dir(dir.path().join("b")).unwrap().count();
        assert!(files <= 6, "{files} files");
        // The paused reader's place went: it starts again from the oldest
        // keyframe, with the tables.
        let mut paused = paused.unwrap();
        let first = paused.next().await.unwrap().unwrap();
        assert_eq!(first.len(), 188, "the PAT first");
        assert!(paused.position() >= buffer.state().start);
        buffer.remove().await;
        assert!(!dir.path().join("b").exists());
    }

    #[tokio::test]
    async fn a_reader_at_the_end_waits_for_more() {
        let dir = tempfile::tempdir().unwrap();
        let (context, _clock) = clock();
        let (buffer, mut writer) =
            Buffer::new(dir.path().join("b"), context, Duration::from_secs(60), 1 << 30).await.unwrap();
        writer.write(&gop(0, 1)).await.unwrap();
        let mut reader = buffer.reader(From::Live);
        let end = buffer.state().end;
        read_all(&mut reader, end).await;
        let waiting = tokio::spawn(async move { reader.next().await.map(|b| b.unwrap().len()) });
        tokio::task::yield_now().await;
        writer.write(&[0x47; 188]).await.unwrap();
        assert_eq!(waiting.await.unwrap(), Some(188));
        buffer.close();
    }
}
