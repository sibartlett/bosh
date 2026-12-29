// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/testing.rs (https://github.com/pley-media-server/pley, commit
// 58a033afd), Copyright (c) 2026 the Pley authors.
//! What the tests share: FFmpeg, which the tests that run it look for first,
//! programs that stand in for it, and temporary folders for tests whose files
//! stay open after the test (a transcoder's, its jobs' FFmpeg).
//!
//! A test that runs FFmpeg is skipped where FFmpeg, ffprobe, or an encoder or
//! filter it needs isn't there, unless `BOSH_TEST_FFMPEG=1`: then it fails. What only some builds or versions of FFmpeg have (libx265
//! with HDR10+, FFmpeg 7.1's `dovi_rpu` filter) is skipped either way, saying
//! so.
//!
//! A [`tempfile::TempDir`] removes its folder when dropped, but Windows
//! doesn't remove a file that's open, and these close theirs only after the
//! test's own values are gone: whatever the test's runtime spawned holds on
//! to them until that runtime stops, and a killed FFmpeg lets go of them
//! once it has exited. The removal fails, silently, and the folder stays in
//! the temporary folder for good. [`tempdir`]'s folders are removed once the
//! thread that made them ends instead (a test's, after its runtime), trying
//! again while the last files close.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Whether the tests that run FFmpeg must run: `BOSH_TEST_FFMPEG=1`.
pub fn ffmpeg_required() -> bool {
    std::env::var("BOSH_TEST_FFMPEG").is_ok_and(|v| v.trim() == "1")
}

/// Skips a test that needs what `missing` says isn't here, saying so; or,
/// where FFmpeg's tests must run ([`ffmpeg_required`]), fails it.
#[track_caller]
pub fn skip(missing: &str) {
    assert!(!ffmpeg_required(), "{missing}, and BOSH_TEST_FFMPEG=1 needs it: install it, or unset BOSH_TEST_FFMPEG");
    eprintln!("{missing}: skipped");
}

/// Whether FFmpeg and ffprobe run from `PATH`; a test is [skipped](skip)
/// without them.
#[track_caller]
pub fn has_ffmpeg() -> bool {
    let runs = |tool: &str| Command::new(tool).arg("-version").output().is_ok_and(|o| o.status.success());
    let found = runs("ffmpeg") && runs("ffprobe");
    if !found {
        skip("ffmpeg not found");
    }
    found
}

/// What FFmpeg lists with `-encoders`, `-filters` or `-bsfs`.
fn listed(what: &str) -> String {
    let out = Command::new("ffmpeg").args(["-hide_banner", what]).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Whether FFmpeg and ffprobe are here ([`has_ffmpeg`]) and FFmpeg has the
/// encoder `name` (`libx264`); a test is [skipped](skip) otherwise.
#[track_caller]
pub fn has_encoder(name: &str) -> bool {
    has_ffmpeg() && has_named(&listed("-encoders"), name, "encoder")
}

/// Whether FFmpeg and ffprobe are here and FFmpeg has the filter `name`
/// (`subtitles`, which libass brings); a test is [skipped](skip) otherwise.
#[track_caller]
pub fn has_filter(name: &str) -> bool {
    has_ffmpeg() && has_named(&listed("-filters"), name, "filter")
}

/// Whether FFmpeg and ffprobe are here and FFmpeg has the filter `name`
/// that only some builds have (`tonemapx`: Pley's FFmpeg and
/// jellyfin-ffmpeg); skipped either way, saying so, where it hasn't.
#[track_caller]
pub fn has_build_filter(name: &str) -> bool {
    if !has_ffmpeg() {
        return false;
    }
    let found = lists(&listed("-filters"), name);
    if !found {
        eprintln!("FFmpeg without the {name} filter, which only some builds have: skipped");
    }
    found
}

#[track_caller]
fn has_named(list: &str, name: &str, kind: &str) -> bool {
    let found = lists(list, name);
    if !found {
        skip(&format!("FFmpeg without the {name} {kind}"));
    }
    found
}

fn lists(list: &str, name: &str) -> bool {
    names(list).any(|listed| listed == name)
}

/// The names `-encoders` or `-filters` lists, each after its flags.
fn names(list: &str) -> impl Iterator<Item = &str> {
    list.lines().filter_map(|line| line.split_whitespace().nth(1))
}

/// Whether FFmpeg has the bitstream filter `name`, which FFmpeg has had
/// since `version` (major, minor): skipped, saying so, where it is older;
/// [skipped](skip) where it is as new and hasn't it.
#[track_caller]
pub fn has_bitstream_filter(name: &str, version: (u32, u32)) -> bool {
    if listed("-bsfs").lines().any(|line| line.trim() == name) {
        return true;
    }
    let out = Command::new("ffmpeg").arg("-version").output().map(|o| o.stdout).unwrap_or_default();
    match version_of(&String::from_utf8_lossy(&out)) {
        Some(older) if older < version => {
            eprintln!(
                "FFmpeg {}.{} without the {name} filter ({}.{} and later): skipped",
                older.0, older.1, version.0, version.1
            );
        }
        _ => skip(&format!("FFmpeg without the {name} filter")),
    }
    false
}

/// The version (major, minor) `ffmpeg -version` says, when it says one:
/// `ffmpeg version 6.1.1-3ubuntu5`, `n7.1`; a build of FFmpeg's latest code
/// says none.
fn version_of(text: &str) -> Option<(u32, u32)> {
    let version = text.split_whitespace().nth(2)?.trim_start_matches('n');
    let mut numbers = version.split(|c: char| !c.is_ascii_digit()).map(str::parse::<u32>);
    Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
}

#[test]
fn ffmpeg_says_its_version_and_what_it_has() {
    let version = |line: &str| version_of(&format!("ffmpeg version {line} Copyright (c) 2000-2026"));
    assert_eq!(version("6.1.1-3ubuntu5"), Some((6, 1)));
    assert_eq!(version("n7.1"), Some((7, 1)));
    assert_eq!(version("9.0.2-pley"), Some((9, 0)));
    assert_eq!(version("9.0.2-full_build-www.gyan.dev"), Some((9, 0)));
    assert_eq!(version("N-121212-g0123456789"), None);
    let encoders = "Encoders:\n V..... = Video\n ------\n V....D libx264              libx264 H.264\n A....D aac                  AAC";
    assert_eq!(names(encoders).collect::<Vec<_>>(), ["=", "libx264", "aac"]);
    let filters = " TSC subtitles         V->V       Render text subtitles onto input video using the libass library.";
    assert_eq!(names(filters).collect::<Vec<_>>(), ["subtitles"]);
}

/// The keyframe times (ms) ffprobe finds in the video of `file`, packet by
/// packet: none before its start.
pub fn ffprobe_keyframes(file: &Path) -> Vec<i64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    let mut times: Vec<i64> = String::from_utf8_lossy(&out.stdout).lines().filter_map(keyframe_of).collect();
    times.sort_unstable();
    times.dedup();
    times
}

/// A line of ffprobe's `packet=pts_time,flags`: `"12.345000,K__"` →
/// `Some(12345)` for keyframes.
fn keyframe_of(line: &str) -> Option<i64> {
    let (pts, _) = line.split_once(',').filter(|(_, flags)| flags.starts_with('K'))?;
    let secs: f64 = pts.trim().parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then(|| (secs * 1000.0).round() as i64)
}

#[test]
fn keyframes_are_told_from_what_ffprobe_lists() {
    assert_eq!(keyframe_of("12.345000,K__"), Some(12_345));
    assert_eq!(keyframe_of("12.345000,___"), None);
    assert_eq!(keyframe_of("N/A,K__"), None);
    assert_eq!(keyframe_of("garbage"), None);
    assert_eq!(keyframe_of("-0.042000,K__"), None, "before the start");
    assert_eq!(keyframe_of(" 0.5 ,KD_"), Some(500));
}

/// Waits for `check` to hold (work running on its own), a minute at most.
pub async fn eventually(check: impl Fn() -> bool) {
    for _ in 0..6_000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached");
}

/// What comes of `work` within `limit`, on a paused clock moved on by hand:
/// Tokio doesn't move one on by itself while a thread is stuck in a read. It
/// stands still while `stands` says so, given how long it has run: until a
/// read is stuck, say, as a thread may start only after the clock ran out.
pub async fn within<T>(limit: Duration, stands: impl Fn(Duration) -> bool, work: impl Future<Output = T>) -> T {
    let (asked, started) = (tokio::time::Instant::now(), std::time::Instant::now());
    tokio::pin!(work);
    loop {
        let standing = stands(asked.elapsed());
        let moved = async {
            if standing {
                tokio::task::yield_now().await;
            } else {
                tokio::time::advance(Duration::from_millis(500)).await;
            }
        };
        tokio::select! {
            biased;
            done = &mut work => return done,
            () = moved => {}
        }
        if standing {
            std::thread::sleep(Duration::from_millis(1));
            assert!(started.elapsed() < Duration::from_secs(25), "the clock still stands");
        }
        assert!(asked.elapsed() < limit, "not done within {limit:?}");
    }
}

/// How long a thread's folders may take to be let go of once it ends.
const GRACE: Duration = Duration::from_secs(10);

/// Writes `script` to `path` as a program a test runs in FFmpeg's place,
/// by a shell this process starts, so this process never has it open for
/// writing. Linux refuses to run a file open for writing ("text file
/// busy"), and a program another test starts meanwhile holds this
/// process's open files from forking until it runs: one written here could
/// be refused for that moment (#364).
#[cfg(unix)]
pub fn write_program(path: &Path, script: &str) {
    use std::io::Write as _;
    let mut sh = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    sh.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    assert!(sh.wait().unwrap().success(), "{} wasn't written", path.display());
}

/// A program in `dir` that runs `unix`, a shell script's body, or
/// `windows`, a `.cmd`'s.
pub fn program(dir: &Path, unix: &str, windows: &str) -> PathBuf {
    let (path, script) = if cfg!(windows) {
        (dir.join("program.cmd"), format!("@echo off\r\n{}\r\n", windows.replace('\n', "\r\n")))
    } else {
        (dir.join("program"), format!("#!/bin/sh\n{unix}\n"))
    };
    // Written by another process on Unix, so no test's fork holds it
    // open for writing as it runs (#364).
    #[cfg(unix)]
    write_program(&path, &script);
    #[cfg(not(unix))]
    std::fs::write(&path, script).unwrap();
    path
}

/// A stand-in for FFmpeg and ffprobe in `dir` that fails on the film
/// there. Once there is a file `drops` in `dir`, the film goes away
/// (`away.mkv`) while it is read.
pub fn failing(dir: &Path) -> PathBuf {
    let [drops, movie, away] = ["drops", "movie.mkv", "away.mkv"].map(|name| dir.join(name).display().to_string());
    let log = "Error opening input files: Input/output error";
    program(
        dir,
        &format!("if [ -e '{drops}' ]; then mv '{movie}' '{away}'; fi\necho '{log}' >&2\nexit 1"),
        &format!("if exist \"{drops}\" move \"{movie}\" \"{away}\">nul\necho {log}>&2\nexit /b 1"),
    )
}

/// Has the file at `path` last written `age` ago.
pub fn set_age(path: &Path, age: Duration) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(std::time::SystemTime::now() - age).unwrap();
}

/// A stand-in for FFmpeg that hangs over files in the folder `hung` and
/// fails at once over others.
pub struct Hanging {
    pub program: PathBuf,
    #[cfg(windows)]
    pipes: Vec<tokio::net::windows::named_pipe::NamedPipeServer>,
}

pub fn hanging(dir: &Path, slots: usize) -> Hanging {
    std::fs::create_dir(dir.join("hung")).unwrap();
    // The shell itself must block. Killing cmd.exe leaves a ping it
    // started running, with the log pipe open until the last reply.
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ServerOptions;
        let name = format!(r"\\.\pipe\bosh-{}", uuid::Uuid::new_v4());
        let pipes = (0..slots).map(|_| ServerOptions::new().create(&name).unwrap()).collect();
        let script = format!(
            r#":next
if "%~1"=="" exit /b 1
if "%~1"=="-i" goto input
shift
goto next
:input
set "file=%~2"
if not "%file:\hung\=%"=="%file%" set /p "wait=" <"{name}"
exit /b 1"#
        );
        Hanging { program: program(dir, "", &script), pipes }
    }
    #[cfg(not(windows))]
    {
        let _ = slots;
        Hanging { program: program(dir, "case \"$*\" in */hung/*) exec sleep 10;; esac\nexit 1", "") }
    }
}

impl Hanging {
    /// On Windows each shell must have opened its pipe before the test
    /// asks the other drive. The test writes nothing to any of them.
    pub async fn waiting(&self) {
        #[cfg(windows)]
        for pipe in &self.pipes {
            tokio::time::timeout(GRACE, pipe.connect()).await.expect("the fake FFmpeg never read").unwrap();
        }
    }

    /// Cancel queued requests too before any running one frees its turn.
    pub async fn cancel<T>(self, stuck: &mut [tokio::task::JoinHandle<T>]) {
        for task in stuck.iter() {
            task.abort();
        }
        for task in stuck {
            assert!(task.await.is_err_and(|err| err.is_cancelled()), "a hung read ended on its own");
        }
    }
}

/// Serves `served` as a file of `len` bytes, once: its address. With
/// less than `len`, the connection is cut there.
pub async fn serve_once(served: Vec<u8>, len: usize) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/movie.mkv", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        drop(listener);
        let mut asked = Vec::new();
        while !asked.ends_with(b"\r\n\r\n") {
            asked.push(stream.read_u8().await.unwrap());
        }
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        let _ = stream.write_all(&served).await;
        let _ = stream.shutdown().await;
    });
    address
}

/// A temporary folder, removed when this thread ends.
pub fn tempdir() -> tempfile::TempDir {
    let mut dir = tempfile::tempdir().unwrap();
    dir.disable_cleanup(true);
    LEFT.with(|left| left.0.borrow_mut().push(dir.path().to_owned()));
    dir
}

/// The folders this thread made, removed when it ends.
struct Left(RefCell<Vec<PathBuf>>);

impl Drop for Left {
    fn drop(&mut self) {
        let deadline = Instant::now() + GRACE;
        for dir in self.0.take() {
            loop {
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => break,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                    Err(err) if Instant::now() >= deadline => {
                        eprintln!("could not remove {}: {err}", dir.display());
                        break;
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }
    }
}

thread_local! {
    static LEFT: Left = const { Left(RefCell::new(Vec::new())) };
}
