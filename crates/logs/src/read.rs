//! Reading a log back: a page at a time from the newest, following what's
//! added, a stretch between two places, and one request's lines.
//!
//! A log is its file and the earlier ones kept beside it (`bosh.log.1` to
//! `bosh.log.3`), renamed as it's rotated. A place in it ([`Pos`]) names
//! its file by its first line, which renaming doesn't change, so a place
//! stays good until its file is deleted.

use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::areas::Log;
use crate::line::{Level, Line, time_of};

/// Earlier files kept beside a log: `.1`, the latest, to `.3`.
pub const KEEP: usize = 3;

/// The most bytes of a file's first line that name it.
const FIRST_LINE_AT_MOST: usize = 4096;

/// A place in a log: a line's start in one of its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    /// The file, by its first line; 0 for a file that was empty.
    pub file: u64,
    pub offset: u64,
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}-{}", self.file, self.offset)
    }
}

impl FromStr for Pos {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let (file, offset) = s.split_once('-').ok_or(())?;
        if file.len() != 16 {
            return Err(());
        }
        Ok(Self { file: u64::from_str_radix(file, 16).map_err(|_| ())?, offset: offset.parse().map_err(|_| ())? })
    }
}

impl Serialize for Pos {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// What's asked for. Empty, everything.
#[derive(Clone, Debug, Default)]
pub struct Filters {
    /// This level and those that matter more.
    pub level: Option<Level>,
    pub area: Option<String>,
    /// From, and until, in a line's form ([`crate::line::normalize_time`]).
    pub since: Option<String>,
    pub until: Option<String>,
    /// Words in the line, any case.
    pub words: Option<String>,
    pub request: Option<String>,
}

impl Filters {
    fn in_time(&self, time: &str) -> bool {
        self.since.as_deref().is_none_or(|since| time >= since)
            && self.until.as_deref().is_none_or(|until| time <= until)
    }

    /// Whether `line` is asked for, whatever its level.
    fn matches_but_level(&self, line: &Line) -> bool {
        self.area.as_deref().is_none_or(|area| line.area == area)
            && self.request.as_deref().is_none_or(|id| line.request.as_deref() == Some(id))
            && self.words.as_deref().is_none_or(|words| line.has_words(&words.to_lowercase()))
            && self.in_time(&line.time)
    }

    pub fn matches(&self, line: &Line) -> bool {
        self.level.is_none_or(|level| line.level <= level) && self.matches_but_level(line)
    }
}

/// A line as read back: where it is, and which log.
#[derive(Serialize, Clone, Debug)]
pub struct Shown {
    pub at: Pos,
    pub log: Log,
    #[serde(flatten)]
    pub line: Line,
}

/// The errors, warnings and every line in what's asked for, whatever the
/// level filter.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub errors: u64,
    pub warnings: u64,
    pub all: u64,
}

/// A page of lines, oldest first.
#[derive(Serialize, Clone, Debug)]
pub struct Page {
    pub lines: Vec<Shown>,
    /// Where the page before this one ends, if there's more.
    pub earlier: Option<Pos>,
    /// The end of the log now, to follow from.
    pub end: Pos,
    /// The time of the log's oldest line.
    pub reaches: Option<String>,
    /// Counted on the first page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<Counts>,
}

/// One of a log's files.
struct File {
    path: PathBuf,
    id: u64,
}

fn sibling(base: &Path, n: usize) -> PathBuf {
    let mut name = base.as_os_str().to_owned();
    name.push(format!(".{n}"));
    name.into()
}

/// FNV-1a, never 0 (an empty file's id).
fn hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash.max(1)
}

/// The file's id: its first line's.
fn file_id(path: &Path) -> io::Result<u64> {
    let mut first = Vec::with_capacity(256);
    std::fs::File::open(path)?.take(FIRST_LINE_AT_MOST as u64).read_to_end(&mut first)?;
    match first.iter().position(|&b| b == b'\n') {
        Some(end) => Ok(hash(&first[..end])),
        None if first.is_empty() => Ok(0),
        // A first line still being written, or longer than read: its
        // start names it.
        None => Ok(hash(&first)),
    }
}

/// The log's files, oldest first.
fn files(base: &Path) -> Vec<File> {
    let mut paths: Vec<PathBuf> = (1..=KEEP).rev().map(|n| sibling(base, n)).collect();
    paths.push(base.to_owned());
    paths.into_iter().filter_map(|path| file_id(&path).ok().map(|id| File { path, id })).collect()
}

/// Whether the log has a file at all.
pub fn exists(base: &Path) -> bool {
    base.exists() || sibling(base, 1).exists()
}

/// Its complete lines from `from`, with where each starts.
fn lines_of(bytes: &[u8], from: usize) -> impl Iterator<Item = (usize, &[u8])> {
    let mut start = from.min(bytes.len());
    std::iter::from_fn(move || {
        let end = start + bytes.get(start..)?.iter().position(|&b| b == b'\n')?;
        let line = (start, &bytes[start..end]);
        start = end + 1;
        Some(line)
    })
}

/// Its lines before `end`, newest first, with where each starts.
fn lines_back(bytes: &[u8], end: usize) -> impl Iterator<Item = (usize, &[u8])> {
    let bytes = &bytes[..end.min(bytes.len())];
    // A line still being written isn't one yet.
    let mut end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
    std::iter::from_fn(move || {
        if end == 0 {
            return None;
        }
        let body_end = end - 1;
        let start = bytes[..body_end].iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
        let line = (start, &bytes[start..body_end]);
        end = start;
        Some(line)
    })
}

fn parse(raw: &[u8]) -> Option<Line> {
    serde_json::from_slice(raw).ok()
}

fn oldest_time(files: &[File]) -> Option<String> {
    let first_time = |bytes: &[u8]| lines_of(bytes, 0).find_map(|(_, raw)| time_of(raw).map(str::to_owned));
    for file in files {
        let mut first = Vec::new();
        let read = std::fs::File::open(&file.path).and_then(|f| f.take(64 * 1024).read_to_end(&mut first));
        if read.is_err() {
            continue;
        }
        if let Some(time) = first_time(&first) {
            return Some(time);
        }
        // Lines from before the files were JSON lines, at its start: the
        // rest of it.
        if first.len() == 64 * 1024
            && let Some(time) = later_first_time(file)
        {
            return Some(time);
        }
    }
    None
}

/// A file's first time, past its first 64 KB: found once for each file
/// (its first line, and so its id, never changes).
fn later_first_time(file: &File) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock, PoisonError};
    type Found = HashMap<(PathBuf, u64), Option<String>>;
    static FOUND: OnceLock<Mutex<Found>> = OnceLock::new();
    let found = FOUND.get_or_init(Mutex::default);
    let key = (file.path.clone(), file.id);
    if let Some(time) = found.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return time.clone();
    }
    let bytes = std::fs::read(&file.path).ok()?;
    let time = lines_of(&bytes, 0).find_map(|(_, raw)| time_of(raw).map(str::to_owned));
    // Only a time found: a file without one yet may have one later.
    if let Some(time) = &time {
        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
        // Files rotate out: only the few kept are remembered.
        if found.len() > 16 {
            found.clear();
        }
        found.insert(key, Some(time.clone()));
    }
    time
}

/// A file's bytes from `offset` on.
fn read_from(path: &Path, offset: u64) -> io::Result<Vec<u8>> {
    use std::io::Seek;
    let mut file = std::fs::File::open(path)?;
    if offset > file.metadata()?.len() {
        return Ok(Vec::new());
    }
    file.seek(io::SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn end_of(files: &[File]) -> Pos {
    files.last().map_or(Pos { file: 0, offset: 0 }, |newest| {
        let len = std::fs::metadata(&newest.path).map_or(0, |m| m.len());
        Pos { file: newest.id, offset: len }
    })
}

/// Up to `limit` lines asked for, before `before` (from the newest when
/// none), oldest first; `count` counts the errors and warnings of all that
/// is asked for, which reads back to the window's start.
pub fn page(
    base: &Path,
    log: Log,
    filters: &Filters,
    before: Option<Pos>,
    limit: usize,
    count: bool,
) -> io::Result<Page> {
    let files = files(base);
    let mut end = end_of(&files);
    let reaches = oldest_time(&files);
    let mut lines: Vec<Shown> = Vec::new();
    let mut earlier = None;
    let mut counts = Counts::default();
    let start = match before {
        None => files.len().checked_sub(1).map(|n| (n, u64::MAX)),
        Some(pos) => files.iter().position(|f| f.id == pos.file).map(|n| (n, pos.offset)),
    };
    'files: for (index, offset) in start
        .into_iter()
        .flat_map(|(n, offset)| (0..=n).rev().map(move |i| (i, if i == n { offset } else { u64::MAX })))
    {
        let file = &files[index];
        let bytes = std::fs::read(&file.path)?;
        if index + 1 == files.len() {
            // Following goes on from what was read: its last whole line's end.
            let whole = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
            end = Pos { file: file.id, offset: whole as u64 };
        }
        let until = usize::try_from(offset).unwrap_or(usize::MAX);
        for (at, raw) in lines_back(&bytes, until) {
            let Some(time) = time_of(raw) else { continue };
            if filters.until.as_deref().is_some_and(|until| time > until) {
                continue;
            }
            if filters.since.as_deref().is_some_and(|since| time < since) {
                break 'files;
            }
            if !count && earlier.is_some() {
                break 'files;
            }
            let Some(line) = parse(raw) else { continue };
            if count && filters.matches_but_level(&line) {
                counts.all += 1;
                match line.level {
                    Level::Error => counts.errors += 1,
                    Level::Warn => counts.warnings += 1,
                    _ => {}
                }
            }
            if !filters.matches(&line) {
                continue;
            }
            if lines.len() < limit {
                lines.push(Shown { at: Pos { file: file.id, offset: at as u64 }, log, line });
            } else if earlier.is_none() {
                earlier = lines.last().map(|shown| shown.at);
                if !count {
                    break 'files;
                }
            }
        }
    }
    lines.reverse();
    Ok(Page { lines, earlier, end, reaches, counts: count.then_some(counts) })
}

/// The lines asked for from `from` to `to` (both included; to the end
/// when none), at most `limit`, oldest first.
pub fn range(
    base: &Path,
    log: Log,
    filters: &Filters,
    from: Pos,
    to: Option<Pos>,
    limit: usize,
) -> io::Result<Vec<Shown>> {
    let files = files(base);
    let Some(first) = files.iter().position(|f| f.id == from.file) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for (index, file) in files.iter().enumerate().skip(first) {
        let bytes = std::fs::read(&file.path)?;
        let start = if index == first { usize::try_from(from.offset).unwrap_or(usize::MAX) } else { 0 };
        for (at, raw) in lines_of(&bytes, start) {
            let pos = Pos { file: file.id, offset: at as u64 };
            if to.is_some_and(|to| to.file == pos.file && pos.offset > to.offset) {
                return Ok(out);
            }
            if let Some(line) = parse(raw).filter(|line| filters.matches(line)) {
                out.push(Shown { at: pos, log, line });
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
        if to.is_some_and(|to| to.file == file.id) {
            break;
        }
    }
    Ok(out)
}

/// Every line of request `id` in the log, oldest first.
pub fn request(base: &Path, log: Log, id: &str) -> io::Result<Vec<Shown>> {
    let mut out = Vec::new();
    for file in files(base) {
        let bytes = std::fs::read(&file.path)?;
        for (at, raw) in lines_of(&bytes, 0) {
            if !std::str::from_utf8(raw).is_ok_and(|text| text.contains(id)) {
                continue;
            }
            if let Some(line) = parse(raw).filter(|line| line.request.as_deref() == Some(id)) {
                out.push(Shown { at: Pos { file: file.id, offset: at as u64 }, log, line });
            }
        }
    }
    Ok(out)
}

/// The time of the log's oldest line.
pub fn reaches(base: &Path) -> Option<String> {
    oldest_time(&files(base))
}

/// Follows a log from a place: each [`Tail::read`] gives what was added.
pub struct Tail {
    base: PathBuf,
    log: Log,
    pos: Pos,
}

impl Tail {
    /// From `pos`, a page's `end`.
    pub fn new(base: &Path, log: Log, pos: Pos) -> Self {
        Self { base: base.to_owned(), log, pos }
    }

    /// From the log's end now.
    pub fn at_end(base: &Path, log: Log) -> Self {
        Self::new(base, log, end_of(&files(base)))
    }

    /// The lines added since, up to `limit`, and where it's read to.
    pub fn read(&mut self, limit: usize) -> io::Result<Vec<Shown>> {
        let files = files(&self.base);
        let Some(newest) = files.last() else { return Ok(Vec::new()) };
        let first = match files.iter().position(|f| f.id == self.pos.file) {
            Some(n) => n,
            // An empty file has had its first line since.
            None if self.pos.file == 0 => {
                self.pos = Pos { file: newest.id, offset: 0 };
                files.len() - 1
            }
            None => {
                // Gone: from the end now.
                self.pos = end_of(&files);
                return Ok(Vec::new());
            }
        };
        let mut out = Vec::new();
        for (index, file) in files.iter().enumerate().skip(first) {
            // Only what's new: from where it's read to.
            let start = if index == first { self.pos.offset } else { 0 };
            let bytes = read_from(&file.path, start)?;
            self.pos = Pos { file: file.id, offset: start };
            for (at, raw) in lines_of(&bytes, 0) {
                let at = start + at as u64;
                self.pos.offset = at + raw.len() as u64 + 1;
                if let Some(line) = parse(raw) {
                    out.push(Shown { at: Pos { file: file.id, offset: at }, log: self.log, line });
                    if out.len() >= limit {
                        return Ok(out);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Where a log is: the server's data folder and which log.
pub fn path_of(data_dir: &Path, log: Log) -> PathBuf {
    match log {
        Log::Server => crate::server_log(data_dir),
        Log::Transcoder => crate::transcoder_log(data_dir),
    }
}

/// [`Pos`] from text that may not be one.
pub fn pos(text: &str) -> Option<Pos> {
    text.parse().ok()
}

impl<'de> Deserialize<'de> for Pos {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(|()| serde::de::Error::custom("not a place in a log"))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::Map;

    use super::*;

    fn line(n: u32, level: Level, area: &str) -> String {
        let line = Line {
            time: format!("2026-12-02T10:{:02}:{:02}.000Z", n / 60, n % 60),
            level,
            area: area.into(),
            target: area.into(),
            message: format!("line {n}"),
            fields: Map::new(),
            request: n.is_multiple_of(10).then(|| format!("r-{n}")),
            route: None,
        };
        line.to_json() + "\n"
    }

    fn level_of(n: u32) -> Level {
        match n % 7 {
            0 => Level::Error,
            1 => Level::Warn,
            _ => Level::Info,
        }
    }

    /// A log of 100 lines over three files: .2 has 0–29, .1 30–59, the
    /// current 60–99.
    fn log() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("bosh.log");
        let write = |path: PathBuf, range: std::ops::Range<u32>| {
            let text: String = range.map(|n| line(n, level_of(n), if n % 2 == 0 { "scan" } else { "live" })).collect();
            std::fs::write(path, text).unwrap();
        };
        write(sibling(&base, 2), 0..30);
        write(sibling(&base, 1), 30..60);
        write(base.clone(), 60..100);
        (dir, base)
    }

    fn numbers(lines: &[Shown]) -> Vec<u32> {
        lines.iter().map(|s| s.line.message.trim_start_matches("line ").parse().unwrap()).collect()
    }

    #[test]
    fn pages_go_back_from_the_newest_across_files() {
        let (_dir, base) = log();
        let filters = Filters::default();
        let first = page(&base, Log::Server, &filters, None, 25, true).unwrap();
        assert_eq!(numbers(&first.lines), (75..100).collect::<Vec<_>>(), "oldest first, ending at the newest");
        assert_eq!(first.reaches.as_deref(), Some("2026-12-02T10:00:00.000Z"));
        assert_eq!(first.counts.unwrap().all, 100);
        let second = page(&base, Log::Server, &filters, first.earlier, 25, false).unwrap();
        assert_eq!(numbers(&second.lines), (50..75).collect::<Vec<_>>(), "across a file's start");
        let third = page(&base, Log::Server, &filters, second.earlier, 60, false).unwrap();
        assert_eq!(numbers(&third.lines), (0..50).collect::<Vec<_>>());
        assert_eq!(third.earlier, None);
    }

    #[test]
    fn filters_and_counts() {
        let (_dir, base) = log();
        let filters = Filters {
            level: Some(Level::Warn),
            area: Some("live".into()),
            since: Some("2026-12-02T10:00:40.000Z".into()),
            ..Filters::default()
        };
        let page = page(&base, Log::Server, &filters, None, 100, true).unwrap();
        let expected: Vec<u32> = (40..100).filter(|n| n % 2 == 1 && level_of(*n) <= Level::Warn).collect();
        assert_eq!(numbers(&page.lines), expected);
        let counts = page.counts.unwrap();
        assert_eq!(counts.all, 30, "the odd lines from 40, whatever their level");
        assert_eq!(counts.errors + counts.warnings, expected.len() as u64);
        let words = Filters { words: Some("LINE 7".into()), ..Filters::default() };
        let found = super::page(&base, Log::Server, &words, None, 100, false).unwrap();
        assert_eq!(numbers(&found.lines), vec![7, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79]);
    }

    #[test]
    fn a_place_survives_rotation_and_following_sees_new_lines() {
        let (_dir, base) = log();
        let first = page(&base, Log::Server, &Filters::default(), None, 10, false).unwrap();
        let mut tail = Tail::new(&base, Log::Server, first.end);
        assert!(tail.read(100).unwrap().is_empty());
        // Half a line isn't one yet.
        let mut file = std::fs::OpenOptions::new().append(true).open(&base).unwrap();
        file.write_all(line(100, Level::Info, "scan").as_bytes()).unwrap();
        let half = line(101, Level::Info, "scan");
        file.write_all(&half.as_bytes()[..10]).unwrap();
        assert_eq!(numbers(&tail.read(100).unwrap()), vec![100]);
        file.write_all(&half.as_bytes()[10..]).unwrap();
        drop(file);
        // Rotated: the current file becomes .1, a new one starts.
        std::fs::rename(sibling(&base, 1), sibling(&base, 2)).unwrap();
        std::fs::rename(&base, sibling(&base, 1)).unwrap();
        std::fs::write(&base, line(102, Level::Info, "scan")).unwrap();
        assert_eq!(numbers(&tail.read(100).unwrap()), vec![101, 102]);
        // The earlier page's place is still found.
        let again = page(&base, Log::Server, &Filters::default(), first.earlier, 5, false).unwrap();
        assert_eq!(numbers(&again.lines), (85..90).collect::<Vec<_>>());
    }

    #[test]
    fn ranges_and_requests() {
        let (_dir, base) = log();
        let all = page(&base, Log::Server, &Filters::default(), None, 100, false).unwrap();
        let (from, to) = (all.lines[25].at, all.lines[64].at);
        let range = range(&base, Log::Server, &Filters::default(), from, Some(to), 1000).unwrap();
        assert_eq!(numbers(&range), (25..=64).collect::<Vec<_>>());
        assert_eq!(numbers(&request(&base, Log::Server, "r-50").unwrap()), vec![50]);
        let pos: Pos = from.to_string().parse().unwrap();
        assert_eq!(pos, from);
    }
}
