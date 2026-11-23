//! `bosh run` as a program: the lock, the keys and the logs, end to end.

// Helpers outside `#[test]` functions aren't covered by clippy.toml's
// allowance for tests.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

fn bosh(data: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bosh"));
    command
        .args(args)
        .arg("--data-dir")
        .arg(data)
        .env_remove("BOSH_LISTEN")
        .env_remove("BOSH_LOG")
        .env_remove("BOSH_LOG_FORMAT")
        .stdin(Stdio::null());
    command
}

/// Waits (10 s at most) until the log says the server started.
fn started(data: &Path, child: &mut Child) {
    let log = data.join("logs").join("bosh.log");
    for _ in 0..200 {
        if std::fs::read_to_string(&log).is_ok_and(|text| text.contains("Bosh started")) {
            return;
        }
        assert!(child.try_wait().unwrap().is_none(), "bosh exited before it started");
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("bosh didn't start within 10 s");
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_second_server_on_the_same_data_folder_stops_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut first = bosh(&data, &["run"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    started(&data, &mut first);
    assert!(data.join("identity.key").exists() && data.join("secret.key").exists());

    let second = bosh(&data, &[]).output().unwrap();
    first.kill().unwrap();
    first.wait().unwrap();
    assert_eq!(second.status.code(), Some(1));
    let message = stderr(&second);
    let holder = if cfg!(windows) { String::new() } else { format!(" (process {})", first.id()) };
    assert!(message.contains(&format!("another Bosh{holder} uses the data folder")), "{message}");
    let log = std::fs::read_to_string(data.join("logs").join("bosh.log")).unwrap();
    assert_eq!(log.matches("Bosh started").count(), 1, "the second wrote nothing to the first's log");
}

#[cfg(unix)]
#[test]
fn sigterm_stops_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut child = bosh(&data, &[]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    started(&data, &mut child);
    let killed = Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    assert!(killed.success());
    assert!(child.wait().unwrap().success());
    let log = std::fs::read_to_string(data.join("logs").join("bosh.log")).unwrap();
    assert!(log.contains("Bosh stopped"), "{log}");
}

#[test]
fn bad_configuration_is_explained() {
    let dir = tempfile::tempdir().unwrap();
    let output = bosh(dir.path(), &["--log", "loud"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("`loud` isn't a list of log levels"), "{}", stderr(&output));

    std::fs::write(dir.path().join("bosh.toml"), "listen = \"somewhere\"\n").unwrap();
    let output = bosh(dir.path(), &[]).output().unwrap();
    assert!(stderr(&output).contains("`somewhere` isn't an address to listen on"), "{}", stderr(&output));
}

#[test]
fn version_and_unknown_commands() {
    let dir = tempfile::tempdir().unwrap();
    let output = bosh(dir.path(), &["--version"]).output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), format!("bosh {}", env!("CARGO_PKG_VERSION")));
    let output = bosh(dir.path(), &["frobnicate"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[cfg(unix)]
#[test]
fn an_error_after_logging_starts_is_said_once() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("secret.key"), [0; 32]).unwrap();
    std::fs::set_permissions(dir.path().join("secret.key"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let output = bosh(dir.path(), &[]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stderr(&output).matches("chmod 600").count(), 1, "{}", stderr(&output));
    let log = std::fs::read_to_string(dir.path().join("logs").join("bosh.log")).unwrap();
    assert!(log.contains("chmod 600"), "and it's in the log: {log}");
}
