//! `bosh run` as a program: the lock, the keys, the logs and the listener,
//! end to end.

// Helpers outside `#[test]` functions aren't covered by clippy.toml's
// allowance for tests.
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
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
        .env_remove("BOSH_DISCOVERY_PORT")
        .env_remove("BOSH_LOG")
        .env_remove("BOSH_LOG_FORMAT")
        // No transcoder: these tests are of the server alone, which goes on
        // without one.
        .env("BOSH_TRANSCODER", data.join("no-transcoder"))
        .stdin(Stdio::null());
    command
}

/// `bosh run` on ports the system picks, so tests can run side by side.
fn server(data: &Path) -> Command {
    bosh(data, &["run", "--listen", "127.0.0.1:0", "--discovery-port", "0"])
}

/// Where a started server's stderr goes: beside its data folder, so
/// [`started`] can say why it stopped.
fn stderr_file(data: &Path) -> std::path::PathBuf {
    data.with_extension("stderr")
}

/// [`server`] started, its stdout dropped and its stderr kept in
/// [`stderr_file`].
fn spawn_server(data: &Path) -> Child {
    spawn(data, server(data))
}

fn spawn(data: &Path, mut command: Command) -> Child {
    let stderr = std::fs::File::create(stderr_file(data)).unwrap();
    command.stdout(Stdio::null()).stderr(stderr).spawn().unwrap()
}

/// Waits (10 s at most) for a line of the log holding `words`.
fn log_line(data: &Path, words: &str) -> String {
    let log = data.join("logs").join("bosh.log");
    let read = || std::fs::read_to_string(&log).unwrap_or_default();
    wait_for(|| read().lines().find(|line| line.contains(words)).map(str::to_owned))
        .unwrap_or_else(|| panic!("the log never said {words:?}:\n{}", read()))
}

/// What `poll` gives once it does, tried for 10 s at most.
fn wait_for<T>(mut poll: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..200 {
        if let Some(found) = poll() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Waits (10 s at most) until the log says the server started, and gives
/// the address it listens on.
fn started(data: &Path, child: &mut Child) -> SocketAddr {
    let log = data.join("logs").join("bosh.log");
    for _ in 0..200 {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if let Some(line) = text.lines().find(|line| line.contains("Bosh started")) {
            // The log file is JSON lines (ops.md#logs).
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            return line["fields"]["listen"].as_str().unwrap().parse().unwrap();
        }
        if let Some(status) = child.try_wait().unwrap() {
            let stderr = std::fs::read_to_string(stderr_file(data)).unwrap_or_default();
            panic!(
                "bosh exited before it started ({status})\n--- stderr ---\n{stderr}\n--- {} ---\n{text}",
                log.display()
            );
        }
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
    let mut first = spawn_server(&data);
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
    let mut child = spawn_server(&data);
    let listen = started(&data, &mut child);
    assert!(get(listen, "/health/ready").starts_with("HTTP/1.1 200"));
    let killed = Command::new("kill").args(["-TERM", &child.id().to_string()]).status().unwrap();
    assert!(killed.success());
    assert!(child.wait().unwrap().success());
    let log = std::fs::read_to_string(data.join("logs").join("bosh.log")).unwrap();
    assert!(log.contains("Bosh stopped"), "{log}");
}

/// A plain HTTP/1.1 GET, and the whole answer.
fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn the_server_answers_on_its_address() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut child = spawn_server(&data);
    let listen = started(&data, &mut child);
    let ready = get(listen, "/health/ready");
    let server = get(listen, "/api/v1/server");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready.starts_with("HTTP/1.1 200"), "{ready}");
    assert!(server.starts_with("HTTP/1.1 200") && server.contains("\"api_versions\":[\"v1\"]"), "{server}");
    // As the build found it: none only without git and `BOSH_COMMIT`.
    match option_env!("BOSH_BUILT_FROM") {
        None => {
            assert!(!server.contains("\"commit\""), "{server}");
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let git = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(&root).output();
            let known = root.join(".git").exists() && git.is_ok_and(|out| out.status.success());
            assert!(!known, "the build missed its commit");
        }
        Some(commit) => assert!(server.contains(&format!("\"commit\":\"{commit}\"")), "{server}"),
    }
}

/// Windows gives a program's main thread 1 MiB of stack, against 8 on
/// Linux and macOS, and a debug build's start once overflowed it there
/// alone. Here, the same 1 MiB, so it's caught on every system.
#[cfg(unix)]
#[test]
fn the_server_starts_on_a_windows_sized_stack() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let server = server(&data);
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg("ulimit -s 1024 && exec \"$0\" \"$@\"")
        .arg(server.get_program())
        .args(server.get_args())
        .envs(server.get_envs().filter_map(|(key, value)| Some((key, value?))))
        .env_remove("BOSH_LISTEN")
        .env_remove("BOSH_LOG")
        .env_remove("BOSH_LOG_FORMAT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(stderr_file(&data)).unwrap());
    let mut child = command.spawn().unwrap();
    let listen = started(&data, &mut child);
    let ready = get(listen, "/health/ready");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready.starts_with("HTTP/1.1 200"), "{ready}");
}

#[test]
fn a_port_in_use_is_explained() {
    let dir = tempfile::tempdir().unwrap();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = taken.local_addr().unwrap().to_string();
    let output = bosh(dir.path(), &["run", "--listen", &addr]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(
        message.contains(&format!("can't listen on {addr}")) && message.contains("another program has it"),
        "{message}"
    );
}

/// Jellyfin apps on this computer find the server: the question on its
/// discovery port, answered with its address, id and name.
#[test]
fn jellyfin_apps_find_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut child = spawn_server(&data);
    let listen = started(&data, &mut child);
    let line = log_line(&data, "answering Jellyfin apps looking for servers");
    let line: serde_json::Value = serde_json::from_str(&line).unwrap();
    let at: SocketAddr = line["fields"]["address"].as_str().unwrap().parse().unwrap();
    let app = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    app.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    app.send_to(b"who is JellyfinServer?", at).unwrap();
    let mut answer = [0u8; 1024];
    let got = app.recv_from(&mut answer);
    let info = get(listen, "/System/Info/Public");
    child.kill().unwrap();
    child.wait().unwrap();
    let (length, from) = got.unwrap();
    assert_eq!(from, at);
    let answer = String::from_utf8_lossy(&answer[..length]).into_owned();
    assert!(answer.starts_with(&format!("{{\"Address\":\"http://{listen}\",\"Id\":\"")), "{answer}");
    assert!(answer.ends_with("\",\"Name\":\"Bosh\",\"EndpointAddress\":null}"), "{answer}");
    let id = answer.split('"').nth(7).unwrap();
    assert!(info.contains(&format!("\"Id\":\"{id}\"")), "the same id as /System/Info/Public: {info}");
}

/// A Jellyfin on the same computer has the discovery port: the server
/// starts all the same, and says so.
#[test]
fn a_discovery_port_in_use_is_said_and_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let mut child = spawn(&data, bosh(&data, &["run", "--listen", "127.0.0.1:0", "--discovery-port", &port]));
    let listen = started(&data, &mut child);
    let warning = log_line(&data, &format!("UDP port {port} is another program's"));
    let ready = get(listen, "/health/ready");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(warning.contains("\"level\":\"warn\""), "{warning}");
    assert!(ready.starts_with("HTTP/1.1 200"), "{ready}");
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
fn a_mail_server_only_partly_set_stops_the_start_and_only_that() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let partly = |args: &[&str]| {
        bosh(&data, args).env("BOSH_SMTP_HOST", "smtp.example.com").env("BOSH_SMTP_PASSWORD", "hunter2").output()
    };
    let output = partly(&["run"]).unwrap();
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(message.contains("set BOSH_SMTP_FROM, BOSH_SMTP_USERNAME (or BOSH_SMTP_USERNAME_FILE) too"), "{message}");
    assert!(!message.contains("hunter2"), "{message}");
    assert!(!data.exists(), "nothing was made");
    // The other commands don't read it.
    assert!(!stderr(&partly(&["health"]).unwrap()).contains("BOSH_SMTP"));
}

#[test]
fn boshs_address_from_the_environment_is_used_until_its_taken_out() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut command = server(&data);
    command.env("BOSH_ADDRESS", "bosh.example.com").env("BOSH_ADDRESS_WAY", "proxy");
    for (command, said) in [
        (command, "Bosh's address changed: bosh.example.com (proxy), as the environment sets it"),
        (server(&data), "Bosh's address changed: none (home), as Settings has it"),
    ] {
        let mut child = spawn(&data, command);
        log_line(&data, said);
        child.kill().unwrap();
        child.wait().unwrap();
    }
}

#[test]
fn backups_go_where_the_environment_says() {
    let dir = tempfile::tempdir().unwrap();
    let (data, mounted) = (dir.path().join("data"), dir.path().join("mounted"));
    let mut command = server(&data);
    command.env("BOSH_BACKUP_DIR", &mounted);
    let mut child = spawn(&data, command);
    started(&data, &mut child);
    log_line(&data, "backups can't be made where BOSH_BACKUP_DIR says: the backups folder");
    child.kill().unwrap();
    child.wait().unwrap();

    let back_up = |folder: &Path| bosh(&data, &["backup"]).env("BOSH_BACKUP_DIR", folder).output().unwrap();
    let missing = back_up(&mounted);
    assert_eq!(missing.status.code(), Some(1));
    assert!(stderr(&missing).contains("isn't there: mount it"), "{}", stderr(&missing));
    std::fs::create_dir(&mounted).unwrap();
    let made = back_up(&mounted);
    assert!(made.status.success(), "{}", stderr(&made));
    assert_eq!(std::fs::read_dir(&mounted).unwrap().count(), 1);
    assert!(!data.join("backups").exists());
}

#[cfg(unix)]
#[test]
fn the_environments_secrets_are_never_written_nor_handed_to_the_transcoder() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let transcoder = dir.path().join("transcoder");
    std::fs::write(&transcoder, "#!/bin/sh\nenv > \"$0.tmp\" && mv \"$0.tmp\" \"$0.env\"\n").unwrap();
    std::fs::set_permissions(&transcoder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let password = dir.path().join("password");
    std::fs::write(&password, "hunter2-from-a-file\n").unwrap();
    let mut command = server(&data);
    command
        .env("BOSH_TRANSCODER", &transcoder)
        .env("BOSH_VAAPI_DEVICE", "/dev/dri/renderD129")
        .env("BOSH_SMTP_HOST", "127.0.0.1")
        .env("BOSH_SMTP_PORT", "1")
        .env("BOSH_SMTP_FROM", "bosh@example.com")
        .env("BOSH_SMTP_USERNAME", "sam-the-user")
        .env("BOSH_SMTP_PASSWORD_FILE", &password)
        .env("BOSH_OIDC_ISSUER", "https://127.0.0.1:1")
        .env("BOSH_OIDC_CLIENT_ID", "bosh")
        .env("BOSH_OIDC_CLIENT_SECRET", "hunter2-for-sign-on")
        .env("BOSH_OIDC_NAME", "Authentik");
    let mut child = spawn(&data, command);
    started(&data, &mut child);
    // It goes on without the provider, saying so.
    log_line(&data, "the sign-in provider the environment sets: the provider can't be reached");
    let given = wait_for(|| std::fs::read_to_string(dir.path().join("transcoder.env")).ok());
    child.kill().unwrap();
    child.wait().unwrap();
    let given = given.expect("the transcoder started");
    assert!(!given.contains("BOSH_SMTP") && !given.contains("sam-the-user"), "{given}");
    assert!(!given.contains("BOSH_OIDC") && !given.contains("hunter2"), "{given}");
    assert!(given.contains("BOSH_VAAPI_DEVICE=/dev/dri/renderD129"), "{given}");
    let mut files = vec![data.clone()];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
            continue;
        }
        let held = std::fs::read(&path).unwrap_or_default();
        for secret in ["hunter2-from-a-file", "sam-the-user", "hunter2-for-sign-on"] {
            let found = held.windows(secret.len()).any(|bytes| bytes == secret.as_bytes());
            assert!(!found, "{secret} is in {}", path.display());
        }
    }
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
