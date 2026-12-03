//! Running the managed transcoder, with a small program standing in for
//! it: it says where a fake transcoder listens, writes down the token it
//! was given, and runs until its input closes, as `--exit-with-parent`
//! has the real one do.

#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Fake, Token};
use context::Context;
use playback::{Managed, Transcoders};
use tokio::sync::watch;

/// A program that announces `addr`, writes its token to `token`, counts
/// its starts in `starts`, logs a line, and then waits for its input to
/// close; or, with `exit`, ends at once.
fn stand_in(dir: &Path, addr: &str, exit: bool) -> PathBuf {
    let program = dir.join("bosh-transcoder");
    let token = dir.join("token");
    let starts = dir.join("starts");
    let args = dir.join("args");
    let wait = if exit { "exit 3" } else { "exec cat >/dev/null" };
    let script = format!(
        "#!/bin/sh\n\
         echo started >> '{starts}'\n\
         printf '%s ' \"$@\" > '{args}'\n\
         printf '%s' \"$BOSH_TRANSCODER_TOKEN\" > '{token}'\n\
         echo 'a log line' >&2\n\
         echo '{{\"event\":\"listening\",\"addr\":\"{addr}\"}}'\n\
         {wait}\n",
        starts = starts.display(),
        args = args.display(),
        token = token.display(),
    );
    write_program(&program, &script);
    program
}

/// Writes `script` to `path` as a program, by a shell this process starts,
/// so this process never has it open for writing. Linux refuses to run a
/// file open for writing ("text file busy"), and a program another test
/// starts meanwhile holds this process's open files from forking until it
/// runs: one written here could be refused for that moment (#364).
fn write_program(path: &Path, script: &str) {
    use std::io::Write as _;
    let mut sh = std::process::Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    sh.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    assert!(sh.wait().unwrap().success(), "{} wasn't written", path.display());
}

fn starts(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("starts")).map(|s| s.lines().count()).unwrap_or(0)
}

fn managed(program: PathBuf, work: &Path, log: Arc<Mutex<Vec<String>>>) -> Managed {
    let mut managed =
        Managed::new(program, work.to_owned(), Arc::new(move |line: &str| log.lock().unwrap().push(line.to_owned())));
    managed.restart_first = Duration::from_millis(50);
    managed.restart_at_most = Duration::from_millis(200);
    managed.announce_wait = Duration::from_secs(10);
    managed
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("{what} didn't happen");
}

#[tokio::test]
async fn it_comes_up_with_its_own_token_and_stops_with_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake { token: Token::InFile(dir.path().join("token")), ..Fake::new("") };
    let addr = fake.clone().serve().await;
    let program = stand_in(dir.path(), &addr.to_string(), false);
    let log = Arc::new(Mutex::new(Vec::new()));
    let transcoders = Transcoders::new();
    let (stop, stopping) = watch::channel(false);
    let running = tokio::spawn(managed(program, &dir.path().join("work"), log.clone()).run(
        Context::system(),
        transcoders.clone(),
        stopping,
    ));

    let mut changes = transcoders.changes();
    tokio::time::timeout(Duration::from_secs(10), changes.wait_for(Option::is_some)).await.unwrap().unwrap();
    let token = std::fs::read_to_string(dir.path().join("token")).unwrap();
    assert_eq!(token.len(), 64, "a token of its own, in its environment");
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    assert!(args.starts_with("--listen 127.0.0.1:0 --announce --exit-with-parent --work-dir "), "{args}");
    assert!(!args.contains(&token), "never on its command line");
    assert_eq!(transcoders.current().unwrap().probe_version(), 1);
    wait_until("its log line", || log.lock().unwrap().iter().any(|l| l == "a log line")).await;

    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), running).await.unwrap().unwrap();
    assert!(transcoders.current().is_none());
    assert_eq!(starts(dir.path()), 1);
}

#[tokio::test]
async fn one_that_ends_is_started_again_with_a_new_token() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake { token: Token::InFile(dir.path().join("token")), ..Fake::new("") };
    let addr = fake.serve().await;
    let program = stand_in(dir.path(), &addr.to_string(), true);
    let (stop, stopping) = watch::channel(false);
    let running = tokio::spawn(managed(program, &dir.path().join("work"), Arc::default()).run(
        Context::system(),
        Transcoders::new(),
        stopping,
    ));
    let mut tokens = Vec::new();
    wait_until("three starts", || {
        if let Ok(token) = std::fs::read_to_string(dir.path().join("token"))
            && tokens.last() != Some(&token)
        {
            tokens.push(token);
        }
        starts(dir.path()) >= 3
    })
    .await;
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), running).await.unwrap().unwrap();
    assert!(tokens.len() >= 2, "each start has its own token");
}

#[tokio::test]
async fn one_that_says_it_listens_elsewhere_is_not_spoken_to() {
    let dir = tempfile::tempdir().unwrap();
    let program = stand_in(dir.path(), "192.0.2.1:7540", false);
    let transcoders = Transcoders::new();
    let (stop, stopping) = watch::channel(false);
    let running = tokio::spawn(managed(program, &dir.path().join("work"), Arc::default()).run(
        Context::system(),
        transcoders.clone(),
        stopping,
    ));
    wait_until("a second start", || starts(dir.path()) >= 2).await;
    assert!(transcoders.current().is_none());
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(10), running).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_program_that_isnt_there_is_tried_again_until_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let (stop, stopping) = watch::channel(false);
    let running = tokio::spawn(managed(dir.path().join("missing"), &dir.path().join("work"), Arc::default()).run(
        Context::system(),
        Transcoders::new(),
        stopping,
    ));
    tokio::time::sleep(Duration::from_millis(150)).await;
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), running).await.unwrap().unwrap();
}
