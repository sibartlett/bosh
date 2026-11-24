//! `bosh health`: whether the server on this computer takes requests, from
//! its `/health/ready`, for Docker's health check and other supervisors
//! that run a command ([ops.md](../../../specs/ops.md#the-command-line)).
//! Plain HTTP over the loopback with the standard library, so the image
//! needs no `curl`.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// How long connecting, sending and reading may each take.
const WAIT: Duration = Duration::from_secs(5);
/// The most of the answer read: its status line is all that's wanted.
const READ_AT_MOST: u64 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum HealthError {
    #[error("nothing answers on {0}: {1}")]
    Connect(SocketAddr, #[source] io::Error),
    #[error("{0} didn't answer: {1}")]
    Answer(SocketAddr, #[source] io::Error),
    #[error("{0} isn't ready (it answered `{1}`)")]
    NotReady(SocketAddr, String),
}

/// Where to reach a server listening on `listen` from this computer: the
/// loopback when it listens on every address.
pub fn address(listen: SocketAddr) -> SocketAddr {
    let ip = match listen.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, listen.port())
}

/// Asks the server at `at` whether it's ready.
pub fn check(at: SocketAddr) -> Result<(), HealthError> {
    let mut stream = TcpStream::connect_timeout(&at, WAIT).map_err(|err| HealthError::Connect(at, err))?;
    let answer = |err| HealthError::Answer(at, err);
    stream.set_read_timeout(Some(WAIT)).map_err(answer)?;
    stream.set_write_timeout(Some(WAIT)).map_err(answer)?;
    stream.write_all(b"GET /health/ready HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").map_err(answer)?;
    let status = status_line(stream.take(READ_AT_MOST)).map_err(answer)?;
    if is_ok(&status) { Ok(()) } else { Err(HealthError::NotReady(at, status)) }
}

/// The answer's first line, read only that far, so a connection kept open
/// after it doesn't matter.
fn status_line(mut answer: impl Read) -> io::Result<String> {
    let mut head = Vec::new();
    let mut chunk = [0; 256];
    while !head.contains(&b'\n') {
        let read = answer.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        head.extend_from_slice(chunk.get(..read).unwrap_or_default());
    }
    let line = head.split(|&b| b == b'\n').next().unwrap_or_default();
    Ok(String::from_utf8_lossy(line).trim().to_owned())
}

/// Whether an HTTP status line says 200.
fn is_ok(status: &str) -> bool {
    let mut parts = status.split(' ');
    parts.next().is_some_and(|version| version.starts_with("HTTP/")) && parts.next() == Some("200")
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn every_address_is_reached_on_the_loopback() {
        assert_eq!(address("0.0.0.0:2674".parse().unwrap()), "127.0.0.1:2674".parse().unwrap());
        assert_eq!(address("[::]:2674".parse().unwrap()), "[::1]:2674".parse().unwrap());
        assert_eq!(address("192.168.1.10:80".parse().unwrap()), "192.168.1.10:80".parse().unwrap());
    }

    #[test]
    fn only_200_is_ready() {
        assert!(is_ok("HTTP/1.1 200 OK"));
        assert!(!is_ok("HTTP/1.1 503 Service Unavailable"));
        assert!(!is_ok("HTTP/1.1 2000"));
        assert!(!is_ok(""));
    }

    /// A server that answers one request with `answer`.
    fn answering(answer: &'static str) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 512];
            let _ = stream.read(&mut request);
            stream.write_all(answer.as_bytes()).unwrap();
        });
        at
    }

    #[test]
    fn asks_the_server() {
        check(answering("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")).unwrap();
        let busy = check(answering("HTTP/1.1 503 Service Unavailable\r\n\r\n"));
        assert!(matches!(busy, Err(HealthError::NotReady(_, ref status)) if status.contains("503")), "{busy:?}");
    }

    #[test]
    fn a_connection_left_open_still_answers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 512];
            let _ = stream.read(&mut request);
            stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").unwrap();
            // Kept open until the check is done.
            let _ = stream.read(&mut request);
        });
        check(at).unwrap();
    }

    #[test]
    fn nothing_listening_is_unhealthy() {
        let at = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(matches!(check(at), Err(HealthError::Connect(..))));
    }
}
