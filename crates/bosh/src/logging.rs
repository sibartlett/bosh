// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/logging.rs (https://github.com/pley-media-server/pley,
// commit 3eb451cce), Copyright (c) 2026 the Pley authors.

//! Logs ([ops.md](../../../specs/ops.md#logs)): standard error always, and
//! `logs/bosh.log` in the data folder, kept as 4 files of 10 MB; the
//! managed transcoder's own in `logs/transcoder.log`, kept alike.

use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use tracing::Metadata;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::writer::EitherWriter;
use tracing_subscriber::prelude::*;
use tracing_subscriber::{EnvFilter, Layer, Registry, fmt};

use crate::config::LogFormat;

/// Start a new log file once the current one is larger than this.
const ROTATE_BYTES: u64 = 10 * 1024 * 1024;
/// Earlier log files kept: `bosh.log.1` (the latest) to `bosh.log.3`.
const KEEP: usize = 3;

/// Target of the events that report panics (see [`install_panic_hook`]).
const PANIC_TARGET: &str = "bosh::panic";

/// Dependencies that say too much at `info`, kept at `warn` when the
/// levels are given as one bare level.
const QUIET: &str = "hyper=warn,sqlx=warn,tower_http=warn,reqwest=warn";

#[derive(Debug, thiserror::Error)]
#[error(
    "`{0}` isn't a list of log levels: give a level (error, warn, info, debug, trace), and areas' as well if you like (`info,scan=debug`)"
)]
pub struct LevelsError(String);

/// The server's log file in `data_dir`.
pub fn log_file(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("bosh.log")
}

/// Where the managed transcoder's lines go: `logs/transcoder.log` in
/// `data_dir`, kept as the server's is. Each line is written whole.
pub fn transcoder_log(data_dir: &Path) -> impl Fn(&str) + Send + Sync + 'static {
    let file = LogFile::open(&data_dir.join("logs").join("transcoder.log"), ROTATE_BYTES, KEEP);
    move |line: &str| {
        let mut writer = file.make_writer();
        let _ = writer.write_all(line.as_bytes()).and_then(|()| writer.write_all(b"\n"));
    }
}

/// Start logging, and log panics, with levels checked by [`filter`].
pub fn init(filter: EnvFilter, format: LogFormat, file: &Path) {
    let stderr = layer(format, std::io::stderr().is_terminal(), Stderr);
    let file = layer(format, false, LogFile::open(file, ROTATE_BYTES, KEEP));
    let _ = tracing_subscriber::registry().with(vec![stderr, file]).with(filter).try_init();
    install_panic_hook();
}

/// The filter for `levels`: a level for everything, and areas' levels
/// (`info,scan=debug`). Without a level for everything it's `info`; with
/// one, noisy dependencies stay at `warn` unless named.
pub fn filter(levels: &str) -> Result<EnvFilter, LevelsError> {
    let invalid = || LevelsError(levels.trim().to_owned());
    let entries: Vec<&str> = levels.split(',').map(str::trim).collect();
    // `EnvFilter` takes an empty string, and a word it doesn't know as the
    // name of an area; neither is what was meant.
    let known = |level: &str| LEVELS.contains(&level.to_lowercase().as_str());
    if entries.iter().any(|entry| entry.is_empty() || (!entry.contains('=') && !known(entry))) {
        return Err(invalid());
    }
    let overall = entries.iter().rev().find(|entry| !entry.contains('='));
    let mut full = match overall {
        None => vec!["info"],
        Some(level) if level.eq_ignore_ascii_case("off") => vec![],
        Some(_) => QUIET.split(',').collect(),
    };
    // Named areas come after, so they win over the quiet defaults.
    full.extend(entries.iter().copied());
    EnvFilter::try_new(full.join(",")).map_err(|_| invalid())
}

const LEVELS: [&str; 6] = ["error", "warn", "info", "debug", "trace", "off"];

fn layer<W>(format: LogFormat, ansi: bool, writer: W) -> Box<dyn Layer<Registry> + Send + Sync>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let layer = fmt::layer().with_ansi(ansi).log_internal_errors(false).with_writer(writer);
    match format {
        LogFormat::Text => layer.with_target(false).compact().boxed(),
        LogFormat::Json => layer.json().boxed(),
    }
}

/// Standard error, without panics: Rust's own message is printed there.
struct Stderr;

impl<'a> MakeWriter<'a> for Stderr {
    type Writer = EitherWriter<io::Stderr, io::Sink>;

    fn make_writer(&'a self) -> Self::Writer {
        EitherWriter::A(io::stderr())
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
        if meta.target() == PANIC_TARGET { EitherWriter::B(io::sink()) } else { self.make_writer() }
    }
}

/// Log panics through tracing, so the log file gets the message, where it
/// happened and a backtrace; then the previous hook prints Rust's usual
/// message to standard error.
fn install_panic_hook() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let payload = info.payload();
            let message = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("Box<dyn Any>");
            let location = info.location().map_or_else(|| "an unknown place".to_owned(), ToString::to_string);
            let thread = std::thread::current();
            let backtrace = std::backtrace::Backtrace::force_capture();
            tracing::error!(
                target: PANIC_TARGET,
                "thread '{}' panicked at {location}: {message}\nbacktrace:\n{backtrace}",
                thread.name().unwrap_or("<unnamed>")
            );
            previous(info);
        }));
    });
}

/// The log file, rotated by size while the server runs: once `bosh.log`
/// reached its limit, it becomes `bosh.log.1` (`.1` becomes `.2` and so on,
/// the oldest is deleted) and a new `bosh.log` is started. The size is
/// checked before each event, so an event is never split over two files.
struct LogFile {
    path: PathBuf,
    limit: u64,
    /// Earlier files kept (at least 1).
    keep: usize,
    current: Mutex<Current>,
}

struct Current {
    /// `None` while the file can't be opened; tried again at the next event.
    file: Option<File>,
    /// Size of the file when it was opened plus what was written since.
    size: u64,
}

impl LogFile {
    fn open(path: &Path, limit: u64, keep: usize) -> Self {
        let log = Self {
            path: path.to_owned(),
            limit,
            keep: keep.max(1),
            current: Mutex::new(Current { file: None, size: 0 }),
        };
        log.reopen(&mut log.lock());
        log
    }

    fn lock(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `bosh.log` with `suffix` added, e.g. `bosh.log.1`.
    fn sibling(&self, suffix: impl std::fmt::Display) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(format!(".{suffix}"));
        name.into()
    }

    /// Open the file (again), appending to it.
    fn reopen(&self, current: &mut Current) {
        let file = match self.path.parent() {
            Some(dir) => std::fs::create_dir_all(dir),
            None => Ok(()),
        }
        .and_then(|()| OpenOptions::new().create(true).append(true).open(&self.path));
        current.size = file.as_ref().ok().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        current.file = file.ok();
    }

    fn rotate(&self, current: &mut Current) {
        // Closed first: Windows renames open files only when every program
        // that has them open allows it.
        current.file = None;
        // Moved aside before anything else, so that when another program
        // holds it, the earlier files are left as they are.
        let staged = self.sibling("rotating");
        let moved = std::fs::rename(&self.path, &staged).is_ok();
        if moved {
            let _ = std::fs::remove_file(self.sibling(self.keep));
            for n in (1..self.keep).rev() {
                let _ = std::fs::rename(self.sibling(n), self.sibling(n + 1));
            }
            let _ = std::fs::rename(&staged, self.sibling(1));
        }
        self.reopen(current);
        if !moved {
            // Keep appending to it, and try again after another `limit` bytes.
            current.size = 0;
        }
    }
}

impl<'a> MakeWriter<'a> for LogFile {
    type Writer = LogWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        let mut current = self.lock();
        if current.file.is_none() {
            self.reopen(&mut current);
        } else if current.size >= self.limit {
            self.rotate(&mut current);
        }
        LogWriter(current)
    }
}

/// Writes one event to the log file, which it holds meanwhile.
struct LogWriter<'a>(MutexGuard<'a, Current>);

impl Write for LogWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let current = &mut *self.0;
        let Some(file) = current.file.as_mut() else { return Ok(buf.len()) };
        let written = file.write(buf)?;
        current.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.file.as_mut().map_or(Ok(()), Write::flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(log: &LogFile, line: &str) {
        log.make_writer().write_all(line.as_bytes()).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// Lines of 40 bytes: "07 xxx…\n".
    fn line(n: usize) -> String {
        format!("{n:02} {}\n", "x".repeat(36))
    }

    #[test]
    fn levels() {
        for good in ["info", "DEBUG", "warn,scan=debug", "scan=trace", " off ", "info, scan=debug"] {
            assert!(filter(good).is_ok(), "{good}");
        }
        for bad in ["", "loud", "info,scan=loudest", "inof,scan=debug", "info,", ",info"] {
            assert!(filter(bad).is_err(), "{bad}");
        }
        let shown = |levels| filter(levels).unwrap().to_string();
        // Without a level for everything, it's info; `off` is off.
        assert!(shown("scan=debug").contains("info"), "{}", shown("scan=debug"));
        assert!(!shown("off").contains("hyper"), "{}", shown("off"));
        assert!(shown("debug").contains("hyper=warn"), "{}", shown("debug"));
    }

    #[test]
    fn the_transcoders_lines_have_a_file_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let log = transcoder_log(dir.path());
        log("first");
        log("second");
        assert_eq!(read(&dir.path().join("logs").join("transcoder.log")), "first\nsecond\n");
    }

    #[test]
    fn the_log_is_rotated_by_size_while_it_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("bosh.log");
        let log = LogFile::open(&path, 100, 2);
        for n in 0..12 {
            event(&log, &line(n));
        }
        // Three whole lines per file (the size is checked before each one);
        // the two files before the current one are kept.
        assert_eq!(read(&path), [9, 10, 11].map(line).concat());
        assert_eq!(read(&log.sibling(1)), [6, 7, 8].map(line).concat());
        assert_eq!(read(&log.sibling(2)), [3, 4, 5].map(line).concat());
        assert!(!log.sibling(3).exists() && !log.sibling("rotating").exists());
    }

    #[test]
    fn a_large_log_of_an_earlier_run_is_rotated_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bosh.log");
        std::fs::write(&path, "x".repeat(150)).unwrap();
        std::fs::write(dir.path().join("bosh.log.1"), "older").unwrap();
        let log = LogFile::open(&path, 100, 3);
        event(&log, "new\n");
        assert_eq!(read(&path), "new\n");
        assert_eq!(read(&log.sibling(1)).len(), 150);
        assert_eq!(read(&log.sibling(2)), "older");
    }

    #[test]
    fn a_log_that_cannot_be_opened_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let in_the_way = dir.path().join("logs");
        std::fs::write(&in_the_way, "a file where the folder goes").unwrap();
        let path = in_the_way.join("bosh.log");
        let log = LogFile::open(&path, 100, 3);
        event(&log, "lost\n");
        std::fs::remove_file(&in_the_way).unwrap();
        event(&log, "back\n");
        assert_eq!(read(&path), "back\n");
    }
}
