//! Reading a log back: a page at a time from the newest, following what's
//! added, a stretch between two places, and one request's lines.
//!
//! A log is its file and the earlier ones kept beside it (`bosh.log.1` to
//! `bosh.log.3`), renamed as it's rotated. A place in it ([`Pos`]) names
//! its file by its first line, which renaming doesn't change, so a place
//! stays good until its file is deleted.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::areas::Log;
use crate::line::{Level, Line, time_of};

/// Earlier files kept beside a log: `.1`, the latest, to `.3`.
pub const KEEP: usize = 3;

/// The most bytes of a file's first line that name it.
const FIRST_LINE_AT_MOST: usize = 4096;

/// Counts kept in a [`Counted`], at most: both logs' earlier files, under
/// the last ten or so filters asked for.
const COUNTED_AT_MOST: usize = 64;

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

    /// What a file's counts under these are kept as: whatever the level and
    /// the window.
    fn counted_as(&self, log: Log, file: u64, len: u64) -> CountedKey {
        let words = self.words.as_deref().map(str::to_lowercase);
        CountedKey { log, file, len, area: self.area.clone(), words, request: self.request.clone() }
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

/// The counts of the logs' earlier files, kept as they're made: once
/// rotated a file doesn't change, so it's read to be counted once for each
/// area, words and request asked for. Only the file being written and the
/// one the window starts in are read each time.
#[derive(Debug, Default)]
pub struct Counted {
    /// The last used last.
    files: Mutex<VecDeque<(CountedKey, FileCounts)>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CountedKey {
    log: Log,
    file: u64,
    len: u64,
    area: Option<String>,
    words: Option<String>,
    request: Option<String>,
}

/// A whole file's lines asked for, whatever their level and time.
#[derive(Clone, Debug, Default)]
struct FileCounts {
    /// By level, the ones that matter most first.
    levels: [u64; Level::Trace as usize + 1],
    /// The times of its first and last lines, by the clock.
    times: Option<(String, String)>,
}

impl FileCounts {
    fn note(&mut self, level: Level) {
        self.levels[level as usize] += 1;
    }

    fn note_time(&mut self, time: &str) {
        match &mut self.times {
            None => self.times = Some((time.to_owned(), time.to_owned())),
            Some((first, _)) if time < first.as_str() => time.clone_into(first),
            Some((_, last)) if time > last.as_str() => time.clone_into(last),
            Some(_) => {}
        }
    }

    /// Whether every line of the file is in the window of `filters`.
    fn all_in(&self, filters: &Filters) -> bool {
        self.times.as_ref().is_none_or(|(first, last)| filters.in_time(first) && filters.in_time(last))
    }

    /// Those of `level` and the levels that matter more.
    fn to(&self, level: Option<Level>) -> u64 {
        self.levels[..=level.unwrap_or(Level::Trace) as usize].iter().sum()
    }
}

impl Counts {
    fn add(&mut self, file: &FileCounts) {
        let [errors, warnings, ..] = file.levels;
        self.errors += errors;
        self.warnings += warnings;
        self.all += file.to(None);
    }
}

impl Counted {
    fn get(&self, key: &CountedKey) -> Option<FileCounts> {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let at = files.iter().position(|(k, _)| k == key)?;
        let found = files.remove(at)?;
        files.push_back(found.clone());
        Some(found.1)
    }

    fn keep(&self, key: CountedKey, counts: FileCounts) {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        if files.len() >= COUNTED_AT_MOST {
            files.pop_front();
        }
        files.push_back((key, counts));
    }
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

/// One of a log's files, open: a rotation while it's read renames it, and
/// what's read stays this file's.
struct File {
    file: std::fs::File,
    id: u64,
}

impl File {
    fn open(path: &Path) -> io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let id = file_id(&file)?;
        Ok(Self { file, id })
    }

    fn len(&self) -> io::Result<u64> {
        self.file.metadata().map(|m| m.len())
    }

    /// Its bytes from `offset` on.
    fn read_from(&self, offset: u64) -> io::Result<Vec<u8>> {
        // A place someone made up can be past what can be sought.
        if offset > self.len()? {
            return Ok(Vec::new());
        }
        let mut file = &self.file;
        file.seek(io::SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }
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
fn file_id(file: &std::fs::File) -> io::Result<u64> {
    let mut first = Vec::with_capacity(256);
    file.take(FIRST_LINE_AT_MOST as u64).read_to_end(&mut first)?;
    match first.iter().position(|&b| b == b'\n') {
        Some(end) => Ok(hash(&first[..end])),
        None if first.is_empty() => Ok(0),
        // A first line still being written, or longer than read: its
        // start names it.
        None => Ok(hash(&first)),
    }
}

/// The log's files, oldest first. They're opened in the order a rotation
/// moves a file (aside, then from `.1` to `.3`), so that one rotated
/// meanwhile is met further on: none is missed, and one met twice is
/// taken once.
fn files(base: &Path) -> Vec<File> {
    let mut aside = base.as_os_str().to_owned();
    aside.push(".rotating");
    let paths = [base.to_owned(), aside.into()].into_iter().chain((1..=KEEP).map(|n| sibling(base, n)));
    let mut files: Vec<File> = Vec::new();
    for file in paths.filter_map(|path| File::open(&path).ok()) {
        if files.iter().all(|f| f.id != file.id) {
            files.push(file);
        }
    }
    files.reverse();
    files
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
    // Every line starts with its time, so the first is read from the file's
    // first bytes, however long that line runs.
    let first_time = |bytes: &[u8]| {
        time_of(bytes)
            .map(str::to_owned)
            .or_else(|| lines_of(bytes, 0).find_map(|(_, raw)| time_of(raw).map(str::to_owned)))
    };
    for file in files {
        let mut first = Vec::new();
        let mut from = &file.file;
        let read = from.rewind().and_then(|()| from.take(64 * 1024).read_to_end(&mut first));
        if read.is_err() {
            continue;
        }
        if let Some(time) = first_time(&first) {
            return Some(time);
        }
    }
    None
}

fn end_of(files: &[File]) -> Pos {
    files.last().map_or(Pos { file: 0, offset: 0 }, |newest| {
        let len = newest.len().unwrap_or(0);
        Pos { file: newest.id, offset: len }
    })
}

/// Up to `limit` lines asked for, before `before` (from the newest when
/// none), oldest first. With `counted`, the errors and warnings of all that
/// is asked for are counted, back to the window's start, the earlier files'
/// kept there.
pub fn page(
    base: &Path,
    log: Log,
    filters: &Filters,
    before: Option<Pos>,
    limit: usize,
    counted: Option<&Counted>,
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
        let newest = index + 1 == files.len();
        // An earlier file read whole is counted once, and kept.
        let kept_as = match counted {
            Some(counted) if !newest && offset == u64::MAX => {
                Some((counted, filters.counted_as(log, file.id, file.len()?)))
            }
            _ => None,
        };
        let known = kept_as.as_ref().and_then(|(counted, key)| counted.get(key)).filter(|known| known.all_in(filters));
        if let Some(known) = &known {
            counts.add(known);
            if earlier.is_some() || known.to(filters.level) == 0 {
                continue;
            }
        }
        // Read for its lines alone once its counts are known.
        let count = counted.is_some() && known.is_none();
        let mut its = FileCounts::default();
        let bytes = file.read_from(0)?;
        if newest {
            // Following goes on from what was read: its last whole line's end.
            let whole = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
            end = Pos { file: file.id, offset: whole as u64 };
        }
        let until = usize::try_from(offset).unwrap_or(usize::MAX);
        for (at, raw) in lines_back(&bytes, until) {
            let Some(time) = time_of(raw) else { continue };
            if count {
                its.note_time(time);
            }
            if filters.until.as_deref().is_some_and(|until| time > until) {
                continue;
            }
            if filters.since.as_deref().is_some_and(|since| time < since) {
                counts.add(&its);
                break 'files;
            }
            if !count && earlier.is_some() {
                break;
            }
            let Some(line) = parse(raw) else { continue };
            if count && filters.matches_but_level(&line) {
                its.note(line.level);
            }
            if !filters.matches(&line) {
                continue;
            }
            if lines.len() < limit {
                lines.push(Shown { at: Pos { file: file.id, offset: at as u64 }, log, line });
            } else if earlier.is_none() {
                earlier = lines.last().map(|shown| shown.at);
            }
        }
        counts.add(&its);
        if counted.is_none() && earlier.is_some() {
            break;
        }
        if let Some((counted, key)) = kept_as
            && count
            && its.all_in(filters)
        {
            counted.keep(key, its);
        }
    }
    lines.reverse();
    Ok(Page { lines, earlier, end, reaches, counts: counted.is_some().then_some(counts) })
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
        let bytes = file.read_from(0)?;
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
        let bytes = file.read_from(0)?;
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
        // Most often only the file being written has more.
        let files = match File::open(&self.base) {
            Ok(file) if file.id == self.pos.file => vec![file],
            _ => files(&self.base),
        };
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
            let bytes = file.read_from(start)?;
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
    fn a_log_reaches_back_to_its_oldest_line_however_long() {
        let (_dir, base) = log();
        let long = Line {
            time: "2026-12-01T09:00:00.000Z".into(),
            level: Level::Error,
            area: "scan".into(),
            target: "scan".into(),
            message: "x".repeat(100 * 1024),
            fields: Map::new(),
            request: None,
            route: None,
        };
        let oldest = sibling(&base, 2);
        let rest = std::fs::read_to_string(&oldest).unwrap();
        std::fs::write(&oldest, long.to_json() + "\n" + &rest).unwrap();
        assert_eq!(reaches(&base).as_deref(), Some("2026-12-01T09:00:00.000Z"));
    }

    #[test]
    fn pages_go_back_from_the_newest_across_files() {
        let (_dir, base) = log();
        let filters = Filters::default();
        let first = page(&base, Log::Server, &filters, None, 25, Some(&Counted::default())).unwrap();
        assert_eq!(numbers(&first.lines), (75..100).collect::<Vec<_>>(), "oldest first, ending at the newest");
        assert_eq!(first.reaches.as_deref(), Some("2026-12-02T10:00:00.000Z"));
        assert_eq!(first.counts.unwrap().all, 100);
        let second = page(&base, Log::Server, &filters, first.earlier, 25, None).unwrap();
        assert_eq!(numbers(&second.lines), (50..75).collect::<Vec<_>>(), "across a file's start");
        let third = page(&base, Log::Server, &filters, second.earlier, 60, None).unwrap();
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
        let page = page(&base, Log::Server, &filters, None, 100, Some(&Counted::default())).unwrap();
        let expected: Vec<u32> = (40..100).filter(|n| n % 2 == 1 && level_of(*n) <= Level::Warn).collect();
        assert_eq!(numbers(&page.lines), expected);
        let counts = page.counts.unwrap();
        assert_eq!(counts.all, 30, "the odd lines from 40, whatever their level");
        assert_eq!(counts.errors + counts.warnings, expected.len() as u64);
        let words = Filters { words: Some("LINE 7".into()), ..Filters::default() };
        let found = super::page(&base, Log::Server, &words, None, 100, None).unwrap();
        assert_eq!(numbers(&found.lines), vec![7, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79]);
    }

    #[test]
    fn a_place_survives_rotation_and_following_sees_new_lines() {
        let (_dir, base) = log();
        let first = page(&base, Log::Server, &Filters::default(), None, 10, None).unwrap();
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
        // From a place past its end, nothing.
        let past = Pos { offset: u64::MAX, ..tail.pos };
        assert!(Tail::new(&base, Log::Server, past).read(100).unwrap().is_empty());
        // The earlier page's place is still found.
        let again = page(&base, Log::Server, &Filters::default(), first.earlier, 5, None).unwrap();
        assert_eq!(numbers(&again.lines), (85..90).collect::<Vec<_>>());
    }

    #[test]
    fn ranges_and_requests() {
        let (_dir, base) = log();
        let all = page(&base, Log::Server, &Filters::default(), None, 100, None).unwrap();
        let (from, to) = (all.lines[25].at, all.lines[64].at);
        let range = range(&base, Log::Server, &Filters::default(), from, Some(to), 1000).unwrap();
        assert_eq!(numbers(&range), (25..=64).collect::<Vec<_>>());
        assert_eq!(numbers(&request(&base, Log::Server, "r-50").unwrap()), vec![50]);
        let pos: Pos = from.to_string().parse().unwrap();
        assert_eq!(pos, from);
    }

    /// The errors, warnings and every line, counted anew.
    fn counted_anew(base: &Path, filters: &Filters) -> Counts {
        page(base, Log::Server, filters, None, 10, Some(&Counted::default())).unwrap().counts.unwrap()
    }

    fn rotate(base: &Path) {
        for n in (1..KEEP).rev() {
            let _ = std::fs::rename(sibling(base, n), sibling(base, n + 1));
        }
        std::fs::rename(base, sibling(base, 1)).unwrap();
    }

    #[test]
    fn an_earlier_file_is_counted_once_and_counts_the_same() {
        let (_dir, base) = log();
        let counted = Counted::default();
        let since = |n: u32| Some(format!("2026-12-02T10:{:02}:{:02}.000Z", n / 60, n % 60));
        let asked = [
            Filters::default(),
            Filters { level: Some(Level::Error), ..Filters::default() },
            Filters { level: Some(Level::Warn), area: Some("live".into()), ..Filters::default() },
            Filters { words: Some("Line 4".into()), ..Filters::default() },
            Filters { request: Some("r-50".into()), ..Filters::default() },
            // From the start of a file, inside one, and before all of them.
            Filters { since: since(30), ..Filters::default() },
            Filters { since: since(45), ..Filters::default() },
            Filters { since: since(0), until: since(50), ..Filters::default() },
            Filters { until: since(59), ..Filters::default() },
        ];
        // The second and third time from what's kept: counts and lines alike.
        for _ in 0..3 {
            for filters in &asked {
                for limit in [1, 10, 30, 1000] {
                    let anew = page(&base, Log::Server, filters, None, limit, Some(&Counted::default())).unwrap();
                    let kept = page(&base, Log::Server, filters, None, limit, Some(&counted)).unwrap();
                    assert_eq!(kept.counts, anew.counts, "{filters:?}");
                    assert_eq!(numbers(&kept.lines), numbers(&anew.lines), "{filters:?}, {limit}");
                    assert_eq!((kept.earlier, kept.end), (anew.earlier, anew.end), "{filters:?}, {limit}");
                }
            }
        }
        // Counted already, an earlier file isn't read again: its lines spoiled
        // under the same first line and length, the counts stay.
        let before = counted_anew(&base, &Filters::default());
        let path = sibling(&base, 2);
        let mut bytes = std::fs::read(&path).unwrap();
        let first = bytes.iter().position(|&b| b == b'\n').unwrap() + 1;
        bytes[first..].fill(b'x');
        std::fs::write(&path, bytes).unwrap();
        assert_ne!(counted_anew(&base, &Filters::default()), before);
        let kept = page(&base, Log::Server, &Filters::default(), None, 10, Some(&counted)).unwrap();
        assert_eq!(kept.counts, Some(before));
    }

    #[test]
    fn counts_stay_right_as_the_log_is_rotated() {
        let (_dir, base) = log();
        let counted = Counted::default();
        let everything = Filters::default();
        let count = || page(&base, Log::Server, &everything, None, 10, Some(&counted)).unwrap().counts.unwrap();
        assert_eq!(count().all, 100);
        // Rotated twice, the second time with the oldest file going.
        for (range, all) in [(100..130, 130), (130..145, 115)] {
            rotate(&base);
            let text: String = range.map(|n| line(n, level_of(n), "scan")).collect();
            std::fs::write(&base, text).unwrap();
            assert_eq!(count(), counted_anew(&base, &everything));
            assert_eq!(count().all, all);
            // The file being written isn't kept: it goes on.
            let mut file = std::fs::OpenOptions::new().append(true).open(&base).unwrap();
            file.write_all(line(145, Level::Error, "scan").as_bytes()).unwrap();
            assert_eq!(count(), counted_anew(&base, &everything));
            let text = std::fs::read_to_string(&base).unwrap();
            std::fs::write(&base, &text[..text.len() - line(145, Level::Error, "scan").len()]).unwrap();
        }
    }

    #[test]
    fn a_file_being_read_stays_itself_through_a_rotation() {
        let (_dir, base) = log();
        let listed = files(&base);
        let before: Vec<Vec<u8>> = listed.iter().map(|f| f.read_from(0).unwrap()).collect();
        rotate(&base);
        std::fs::write(&base, line(100, Level::Info, "scan")).unwrap();
        let after: Vec<Vec<u8>> = listed.iter().map(|f| f.read_from(0).unwrap()).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn a_file_moved_aside_by_a_rotation_under_way_is_still_read() {
        let (_dir, base) = log();
        // As the logging moves it, before a new file is there.
        let mut aside = base.as_os_str().to_owned();
        aside.push(".rotating");
        std::fs::rename(&base, &aside).unwrap();
        let all = page(&base, Log::Server, &Filters::default(), None, 1000, None).unwrap();
        assert_eq!(numbers(&all.lines), (0..100).collect::<Vec<_>>());
        // Met under two names, it's read once.
        std::fs::copy(&aside, sibling(&base, 3)).unwrap();
        let all = page(&base, Log::Server, &Filters::default(), None, 1000, None).unwrap();
        assert_eq!(numbers(&all.lines), (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn only_so_many_counts_are_kept() {
        let (_dir, base) = log();
        let counted = Counted::default();
        for n in 0..COUNTED_AT_MOST {
            let words = Filters { words: Some(format!("line {n}")), ..Filters::default() };
            page(&base, Log::Server, &words, None, 10, Some(&counted)).unwrap();
        }
        assert_eq!(counted.files.lock().unwrap().len(), COUNTED_AT_MOST);
    }
}
