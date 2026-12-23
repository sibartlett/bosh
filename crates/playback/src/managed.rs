//! The managed transcoder (ops.md#what-runs): the server starts
//! `bosh-transcoder` beside it, on a loopback address with a token made for
//! each start, restarts it when it stops, and stops it on the way out.
//!
//! It's started with `--listen 127.0.0.1:0 --announce --exit-with-parent`
//! (TRANSCODER.md#managed-and-external-mode): it picks a free port and
//! says which on its standard output, and exits when its standard input
//! closes, so it never outlives the server, even one that's killed. The
//! token goes in its environment, never on its command line, where every
//! account on the computer can read it.

use std::ffi::{OsStr, OsString};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use context::Context;
use reqwest::Url;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::watch;
use transcoder_api::{Announce, TOKEN_ENV};

use crate::transcoder::{Transcoder, Transcoders};

/// The longest a line of the transcoder's log may be; the rest is cut.
const LOG_LINE_AT_MOST: usize = 16 * 1024;

/// Where the transcoder's own log lines go (`logs/transcoder.log`).
pub type LogSink = Arc<dyn Fn(&str) + Send + Sync>;

/// How to run the managed transcoder.
#[derive(Clone)]
pub struct Managed {
    /// The `bosh-transcoder` program.
    pub program: PathBuf,
    /// Its work folder (`transcode/` in the data folder).
    pub work_dir: PathBuf,
    /// Arguments given after the ones it always gets.
    pub args: Vec<OsString>,
    /// Environment variables it's given besides its token: FFmpeg's paths.
    pub env: Vec<(OsString, OsString)>,
    /// How long it may take to say where it listens: its first start
    /// tests the computer's encoders.
    pub announce_wait: Duration,
    /// The wait before the first restart, doubling up to `restart_at_most`.
    pub restart_first: Duration,
    pub restart_at_most: Duration,
    /// How long it must have run for the waits to start again from
    /// `restart_first`.
    pub ran_long: Duration,
    /// How long it gets to stop at the server's stop before it's killed.
    pub stop_wait: Duration,
    pub log: LogSink,
}

/// Whether a `BOSH_…` variable is the server's own: its settings, the mail
/// server's password among them, never reach the transcoder. What the
/// transcoder reads does, but for where it listens and works, which the
/// server says itself.
fn is_the_servers(name: &OsStr) -> bool {
    // Windows' names ignore case.
    let name = name.to_string_lossy().to_ascii_uppercase();
    match name.as_str() {
        "BOSH_TRANSCODER_LISTEN" | "BOSH_TRANSCODER_WORK_DIR" => true,
        "BOSH_FFMPEG" | "BOSH_FFPROBE" | "BOSH_LOG" | "BOSH_VAAPI_DEVICE" => false,
        other => other.starts_with("BOSH_") && !other.starts_with("BOSH_TRANSCODER_"),
    }
}

impl Managed {
    /// The defaults, for `program` working in `work_dir`, logging to `log`.
    pub fn new(program: PathBuf, work_dir: PathBuf, log: LogSink) -> Self {
        Self {
            program,
            work_dir,
            args: Vec::new(),
            env: Vec::new(),
            announce_wait: Duration::from_secs(120),
            restart_first: Duration::from_secs(1),
            restart_at_most: Duration::from_secs(60),
            ran_long: Duration::from_secs(5 * 60),
            stop_wait: Duration::from_secs(5),
            log,
        }
    }

    /// Runs the transcoder until `stop` turns true, putting it in
    /// `transcoders` whenever it's up, and taking it out when it goes.
    pub async fn run(self, context: Context, transcoders: Transcoders, mut stop: watch::Receiver<bool>) {
        let mut wait = self.restart_first;
        loop {
            let stopping = *stop.borrow();
            if stopping {
                return;
            }
            let started = context.clock().elapsed();
            // It watches `stop` itself, to stop the transcoder kindly.
            let outcome = self.run_once(&context, &transcoders, &mut stop).await;
            transcoders.set(None);
            match outcome {
                Outcome::Stopped => return,
                Outcome::Ended(why) => tracing::warn!("the transcoder stopped: {why}"),
                Outcome::Failed(why) => tracing::error!("the transcoder can't start: {why}"),
            }
            if context.clock().elapsed().saturating_sub(started) >= self.ran_long {
                wait = self.restart_first;
            }
            tracing::info!("starting the transcoder again in {} s", wait.as_secs_f32());
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = stopped(&mut stop) => return,
            }
            wait = wait.saturating_mul(2).min(self.restart_at_most);
        }
    }

    /// Starts it once, and runs it until it ends or `stop` turns true.
    async fn run_once(
        &self,
        context: &Context,
        transcoders: &Transcoders,
        stop: &mut watch::Receiver<bool>,
    ) -> Outcome {
        let token = new_token(context);
        let mut child = match self.command(&token).spawn() {
            Ok(child) => child,
            Err(err) => return Outcome::Failed(format!("{} can't be run: {err}", self.program.display())),
        };
        // Kept open while it runs: closing it is the sign to stop.
        let stdin = child.stdin.take();
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(relay_log(stderr, self.log.clone()));
        }
        let Some(stdout) = child.stdout.take() else {
            return Outcome::Failed("its output can't be read".into());
        };
        let mut lines = BufReader::new(stdout).lines();
        let announced = tokio::select! {
            announced = tokio::time::timeout(self.announce_wait, lines.next_line()) => announced,
            () = stopped(stop) => return self.stop(child, stdin).await,
        };
        let addr = match announced {
            Ok(Ok(Some(line))) => match listening_at(&line) {
                Ok(addr) => addr,
                Err(why) => return self.fail(child, stdin, why).await,
            },
            Ok(Ok(None)) => {
                let why = "its output ended before it said where it listens".to_owned();
                return self.fail(child, stdin, why).await;
            }
            Ok(Err(err)) => return self.fail(child, stdin, format!("its output can't be read: {err}")).await,
            Err(_) => {
                let secs = self.announce_wait.as_secs();
                return self.fail(child, stdin, format!("it didn't say where it listens within {secs} s")).await;
            }
        };
        // Whatever else it prints goes nowhere, but is read, so it never
        // waits on a full pipe.
        let mut rest = lines.into_inner();
        tokio::spawn(async move { tokio::io::copy(&mut rest, &mut tokio::io::sink()).await });
        let base = match Url::parse(&format!("http://{addr}/")) {
            Ok(base) => base,
            Err(err) => return self.fail(child, stdin, format!("its address can't be used: {err}")).await,
        };
        let transcoder = tokio::select! {
            connected = Transcoder::connect(base, &token) => connected,
            () = stopped(stop) => return self.stop(child, stdin).await,
        };
        match transcoder {
            Ok(transcoder) => {
                let info = transcoder.info();
                tracing::info!(
                    version = %info.version,
                    probe = info.capabilities.ffprobe_available,
                    transcode = info.capabilities.ffmpeg_available,
                    "the transcoder is up"
                );
                if !transcoder.can_probe() {
                    tracing::warn!("the transcoder found no FFprobe: files can't be probed until it's installed");
                }
                transcoders.set(Some(transcoder));
            }
            Err(err) => return self.fail(child, stdin, err.to_string()).await,
        }
        tokio::select! {
            outcome = ended(&mut child) => outcome,
            () = stopped(stop) => self.stop(child, stdin).await,
        }
    }

    fn command(&self, token: &str) -> Command {
        let mut command = Command::new(&self.program);
        for (name, _) in std::env::vars_os().filter(|(name, _)| is_the_servers(name)) {
            command.env_remove(name);
        }
        command
            .arg("--listen")
            .arg("127.0.0.1:0")
            .arg("--announce")
            .arg("--exit-with-parent")
            .arg("--work-dir")
            .arg(&self.work_dir)
            // Its lines go to `logs/transcoder.log` as JSON (ops.md#logs).
            .arg("--log-format")
            .arg("json")
            .args(&self.args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .env(TOKEN_ENV, token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    /// Closes its input, which tells it to stop, and kills it if it hasn't
    /// within `stop_wait`.
    async fn stop(&self, child: Child, stdin: Option<ChildStdin>) -> Outcome {
        self.end(child, stdin).await;
        Outcome::Stopped
    }

    /// Stops it, and says why it failed and how it ended.
    async fn fail(&self, child: Child, stdin: Option<ChildStdin>, why: String) -> Outcome {
        match self.end(child, stdin).await {
            Some(status) => Outcome::Failed(format!("{why} ({status})")),
            None => Outcome::Failed(why),
        }
    }

    /// Closes its input and waits for it to exit, killing it after
    /// `stop_wait`: how it exited, if that can be told.
    async fn end(&self, mut child: Child, stdin: Option<ChildStdin>) -> Option<std::process::ExitStatus> {
        drop(stdin);
        match tokio::time::timeout(self.stop_wait, child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                let _ = child.kill().await;
                None
            }
        }
    }
}

enum Outcome {
    /// The server is stopping.
    Stopped,
    /// It ran, then ended.
    Ended(String),
    /// It never came up.
    Failed(String),
}

/// Waits for `stop` to turn true (or its sender to go).
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// Waits for it to end by itself.
async fn ended(child: &mut Child) -> Outcome {
    match child.wait().await {
        Ok(status) => Outcome::Ended(format!("it exited ({status})")),
        Err(err) => Outcome::Ended(format!("it can't be waited for: {err}")),
    }
}

/// Where its announcement says it listens: only ever a loopback address,
/// as it was told, so the token never goes anywhere else.
fn listening_at(line: &str) -> Result<SocketAddr, String> {
    let announce: Announce =
        serde_json::from_str(line.trim()).map_err(|_| "its first line isn't where it listens".to_owned())?;
    if announce.event != "listening" {
        return Err("its first line isn't where it listens".into());
    }
    let addr: SocketAddr = announce.addr.parse().map_err(|_| "it gave no address it listens at".to_owned())?;
    if !addr.ip().is_loopback() {
        return Err(format!("it listens at {addr}, not on this computer alone"));
    }
    Ok(addr)
}

/// A new token: 32 random bytes, as hex.
fn new_token(context: &Context) -> String {
    let mut bytes = [0_u8; 32];
    context.random().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Sends each line it writes to `log`, cut to [`LOG_LINE_AT_MOST`]: what
/// comes past that before the line ends is read and dropped.
async fn relay_log(output: impl AsyncRead + Unpin, log: LogSink) {
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        let (used, ended) = match reader.fill_buf().await {
            Ok([]) | Err(_) => {
                if !line.is_empty() {
                    log(text(&line).trim_end());
                }
                return;
            }
            Ok(buf) => match buf.iter().position(|b| *b == b'\n') {
                Some(at) => {
                    keep(&mut line, buf.get(..at).unwrap_or_default());
                    (at + 1, true)
                }
                None => {
                    keep(&mut line, buf);
                    (buf.len(), false)
                }
            },
        };
        reader.consume(used);
        if ended {
            log(text(&line).trim_end());
            line.clear();
        }
    }
}

/// A line as text, less a character cut short at its end (the cut fell
/// in it across two reads).
fn text(line: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(line) {
        Err(err) if err.error_len().is_none() => {
            String::from_utf8_lossy(line.get(..err.valid_up_to()).unwrap_or_default())
        }
        _ => String::from_utf8_lossy(line),
    }
}

/// Adds `bytes` to `line`, up to [`LOG_LINE_AT_MOST`], never cutting a
/// character of UTF-8 in two.
fn keep(line: &mut Vec<u8>, bytes: &[u8]) {
    let room = LOG_LINE_AT_MOST.saturating_sub(line.len());
    let mut end = bytes.len().min(room);
    if end < bytes.len() {
        // Back to the start of the character cut through, if one is.
        while end > 0 && bytes.get(end).is_some_and(|b| b & 0b1100_0000 == 0b1000_0000) {
            end -= 1;
        }
    }
    line.extend_from_slice(bytes.get(..end).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_own_variables_never_reach_it() {
        for hidden in [
            "BOSH_SMTP_PASSWORD",
            "BOSH_TMDB_API_KEY",
            "BOSH_LISTEN",
            "bosh_smtp_password",
            "BOSH_TRANSCODER",
            "BOSH_TRANSCODER_LISTEN",
        ] {
            assert!(is_the_servers(OsStr::new(hidden)), "{hidden}");
        }
        for given in ["PATH", "TZ", "BOSH_LOG", "BOSH_VAAPI_DEVICE", "BOSH_TRANSCODER_MAX_JOBS"] {
            assert!(!is_the_servers(OsStr::new(given)), "{given}");
        }
    }

    #[test]
    fn it_must_listen_on_this_computer_alone() {
        let line = |addr: &str| format!(r#"{{"event":"listening","addr":"{addr}"}}"#);
        assert_eq!(listening_at(&line("127.0.0.1:7540")).unwrap(), "127.0.0.1:7540".parse().unwrap());
        assert_eq!(listening_at(&line("[::1]:7540")).unwrap(), "[::1]:7540".parse().unwrap());
        assert!(listening_at(&line("0.0.0.0:7540")).is_err());
        assert!(listening_at(&line("192.168.1.2:7540")).is_err());
        assert!(listening_at(&line("localhost:7540")).is_err(), "an address, not a name");
        assert!(listening_at(r#"{"event":"ready","addr":"127.0.0.1:1"}"#).is_err());
        assert!(listening_at("bosh-transcoder 0.0.0 listening").is_err());
    }

    #[tokio::test]
    async fn log_lines_are_relayed_whole_and_cut_when_too_long() {
        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink: LogSink = {
            let lines = lines.clone();
            Arc::new(move |line: &str| lines.lock().unwrap().push(line.to_owned()))
        };
        let long = "é".repeat(LOG_LINE_AT_MOST * 3);
        let output = format!("first\r\n{long}\nlast without an end");
        relay_log(output.as_bytes(), sink).await;
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "first");
        assert!(lines[1].len() <= LOG_LINE_AT_MOST && lines[1].len() > LOG_LINE_AT_MOST - 4);
        assert!(lines[1].chars().all(|c| c == 'é'), "no character is cut in two");
        assert_eq!(lines[2], "last without an end");
    }

    #[test]
    fn a_character_cut_short_at_a_lines_end_is_dropped() {
        let bytes = "abé".as_bytes();
        assert_eq!(text(&bytes[..bytes.len() - 1]), "ab");
        assert_eq!(text(bytes), "abé");
    }

    #[test]
    fn tokens_are_long_and_new_each_time() {
        let context = Context::system();
        let (a, b) = (new_token(&context), new_token(&context));
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
