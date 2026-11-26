//! A plain HTTP `GET` to a device on the network, for what it says of
//! itself (a Cast device's setup API): no proxies, no redirects, the
//! answer's head and body bounded and read within a time, as anything on
//! the network may answer.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The most of an answer's head read.
const MAX_HEAD: usize = 16 * 1024;

/// The body of a `200` answer to `GET path` at `address`, if it comes
/// within `within` and holds at most `max` bytes.
pub async fn get(address: SocketAddr, path: &str, max: usize, within: Duration) -> Option<Vec<u8>> {
    tokio::time::timeout(within, async {
        let mut stream = TcpStream::connect(address).await.ok()?;
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nAccept: application/json\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut read = Vec::new();
        let limit = MAX_HEAD + max;
        let mut buf = [0u8; 4096];
        loop {
            let got = stream.read(&mut buf).await.ok()?;
            if got == 0 {
                break;
            }
            read.extend_from_slice(&buf[..got]);
            if read.len() > limit {
                return None;
            }
        }
        body(&read, max)
    })
    .await
    .ok()
    .flatten()
}

/// The body of a whole answer, read until the connection closed: `None`
/// unless it's a `200` without chunks whose body fits in `max`.
fn body(answer: &[u8], max: usize) -> Option<Vec<u8>> {
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
    if end > MAX_HEAD {
        return None;
    }
    let head = std::str::from_utf8(&answer[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?;
    if status != "200" {
        return None;
    }
    let mut length = None;
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        let (name, value) = (name.trim(), value.trim());
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.parse::<usize>().ok()?);
        }
    }
    let rest = &answer[end + 4..];
    let body = match length {
        Some(length) => rest.get(..length)?,
        None => rest,
    };
    (body.len() <= max).then(|| body.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_200_within_bounds_is_taken() {
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}", 10), Some(b"{}".to_vec()));
        assert_eq!(body(b"HTTP/1.1 200 OK\r\n\r\n{}", 10), Some(b"{}".to_vec()), "to the close");
        assert_eq!(body(b"HTTP/1.1 404 Not Found\r\n\r\n", 10), None);
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{}", 10), None, "cut short");
        assert_eq!(body(b"HTTP/1.1 200 OK\r\n\r\n0123456789A", 10), None, "too long");
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n", 10), None);
        assert_eq!(body(b"no head at all", 10), None);
    }

    #[tokio::test]
    async fn a_device_that_says_too_much_or_nothing_is_left() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let mut request = [0u8; 1024];
                let _ = tcp.read(&mut request).await;
                let path = String::from_utf8_lossy(&request);
                if path.contains("/silent") {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                } else if path.contains("/huge") {
                    let _ = tcp.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
                    let _ = tcp.write_all(&vec![b'x'; 100_000]).await;
                } else {
                    let _ = tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").await;
                }
            }
        });
        let within = Duration::from_millis(500);
        assert_eq!(get(address, "/", 1024, within).await, Some(b"{}".to_vec()));
        assert_eq!(get(address, "/huge", 1024, within).await, None);
        assert_eq!(get(address, "/silent", 1024, within).await, None);
    }
}
