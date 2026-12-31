//! The local server the outside-request tests talk to, and their clients.

#![allow(clippy::unwrap_used, dead_code)]

use std::net::SocketAddr;
use std::time::Duration;

use context::Context;
use integrations::{Budget, Limits, OutsideClient, Reach, Redactor, Secret};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

/// A small HTTP server: each path answers its own way.
pub async fn serve() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let mut buf = vec![0; 8192];
                let mut read = 0;
                while !buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf[read..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => read += n,
                    }
                }
                let head = String::from_utf8_lossy(&buf[..read]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let agent = head
                    .lines()
                    .find_map(|l| l.strip_prefix("user-agent: ").or_else(|| l.strip_prefix("User-Agent: ")))
                    .unwrap_or("")
                    .to_owned();
                let route = path.split('?').next().unwrap_or("/");
                let answer = match route {
                    "/ok" => ok(&agent),
                    "/to-loopback" => redirect(&format!("http://127.0.0.1:{}/ok", addr.port())),
                    "/to-localhost" => redirect(&format!("http://localhost:{}/ok", addr.port())),
                    "/to-file" => redirect("file:///etc/passwd"),
                    "/to-other" => redirect(&format!("http://other.test:{}/key", addr.port())),
                    "/to-same" => redirect("/key"),
                    "/key" => {
                        let sent = |name: &str| {
                            head.lines()
                                .find_map(|l| l.to_ascii_lowercase().strip_prefix(name).map(str::to_owned))
                                .unwrap_or_default()
                        };
                        ok(&format!("{}{}", sent("x-api-key: "), sent("range: ")))
                    }
                    "/loop" => redirect("/loop"),
                    "/big" => {
                        let body = "x".repeat(64 * 1024);
                        format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
                    }
                    "/big-unsized" => {
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n").await;
                        for _ in 0..64 {
                            let _ = stream.write_all(&[b'x'; 1024]).await;
                        }
                        return;
                    }
                    "/slow" => {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        ok(&agent)
                    }
                    "/limited" => "HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
                    _ => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
                };
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    addr
}

pub fn ok(agent: &str) -> String {
    format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{agent}", agent.len())
}

pub fn redirect(to: &str) -> String {
    format!("HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
}

pub fn context() -> Context {
    Context::system()
}

pub fn client(reach: Reach) -> OutsideClient {
    let budget = Budget::new(context(), Limits::default());
    OutsideClient::new(context(), reach, budget, Redactor::default()).unwrap()
}

/// A client that believes `public.test` and `other.test` are public
/// addresses, though both are the local server: the first request goes, and what it's redirected to
/// is checked.
pub fn public_pinned(addr: SocketAddr, secret: &str) -> OutsideClient {
    let budget = Budget::new(context(), Limits::default());
    let redactor = Redactor::new([&Secret::new(secret.into())]);
    OutsideClient::pinned(context(), Reach::Public, budget, redactor, &[("public.test", addr), ("other.test", addr)])
        .unwrap()
}

pub fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}
