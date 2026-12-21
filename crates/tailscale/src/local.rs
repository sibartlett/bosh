//! Asking the local `tailscaled`'s LocalAPI: finding it as Tailscale's
//! own clients do, or where the configuration says, and a request over
//! HTTP/1.0 (the answer ends when the connection does).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{Peer, Status, TailscaleError};

/// How long `tailscaled` has to answer, connecting included.
const ANSWER_WITHIN: Duration = Duration::from_secs(3);
/// The most of an answer read: `status` without its peers, and `whois`,
/// are a few kilobytes.
const ANSWER_AT_MOST: u64 = 1024 * 1024;
/// The LocalAPI's own host name, which it checks (so a web page that
/// rebinds its name to this computer can't ask it).
const LOCALAPI_HOST: &str = "local-tailscaled.sock";

/// Where the LocalAPI is.
#[derive(Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix socket (Linux, the BSDs, macOS's open-source `tailscaled`),
    /// or on Windows a named pipe.
    Socket(PathBuf),
    /// A port on this computer and its token: macOS's app.
    Port { port: u16, token: String },
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Socket(path) => write!(f, "Socket({})", path.display()),
            Self::Port { port, .. } => write!(f, "Port({port}, …)"),
        }
    }
}

impl Endpoint {
    fn describe(&self) -> String {
        match self {
            Self::Socket(path) => path.display().to_string(),
            Self::Port { port, .. } => format!("127.0.0.1:{port}"),
        }
    }
}

/// The local `tailscaled`'s LocalAPI.
#[derive(Debug, Clone, Default)]
pub struct LocalApi {
    /// Where the configuration says it is; else it's found at each request
    /// (the macOS app's port changes when it starts again).
    given: Option<Endpoint>,
}

impl LocalApi {
    /// The LocalAPI at `socket` (a Unix socket's path, or on Windows a
    /// named pipe's), or found as Tailscale's clients find it.
    pub fn new(socket: Option<PathBuf>) -> Self {
        Self { given: socket.map(Endpoint::Socket) }
    }

    /// The LocalAPI at `endpoint`, wherever that is.
    pub fn at(endpoint: Endpoint) -> Self {
        Self { given: Some(endpoint) }
    }

    /// Where it's asked: the configuration's, else the first of the
    /// platform's that's there, else the platform's usual one.
    pub fn endpoint(&self) -> Endpoint {
        self.given.clone().unwrap_or_else(found)
    }

    /// Where it's asked, for what the server says (never the token).
    pub fn describe(&self) -> String {
        self.endpoint().describe()
    }

    /// The current direct endpoint of the peer at this tailnet address.
    /// A relay or a list of candidate endpoints says nothing about where
    /// the device is. Check the stable id too, in case the address moved.
    pub async fn direct_endpoint(&self, ip: std::net::IpAddr) -> Option<std::net::IpAddr> {
        let (endpoint, node) = {
            let (code, body) = self.get("/localapi/v0/status").await.ok()?;
            if code != 200 {
                return None;
            }
            let status: serde_json::Value = serde_json::from_slice(&body).ok()?;
            if status["BackendState"] != "Running" {
                return None;
            }
            let peer = status["Peer"].as_object()?.values().find(|p| {
                p["TailscaleIPs"]
                    .as_array()
                    .is_some_and(|ips| ips.iter().any(|a| a.as_str().and_then(|a| a.parse().ok()) == Some(ip)))
            })?;
            let endpoint = peer["CurAddr"].as_str()?.parse::<SocketAddr>().ok()?;
            let node = peer["ID"].as_str().filter(|id| !id.is_empty())?;
            (endpoint, node.to_owned())
        };
        let who = self.whois(SocketAddr::new(ip, 0)).await.ok()??;
        (who.node == node).then(|| endpoint.ip().to_canonical())
    }

    /// This server's own node.
    pub async fn status(&self) -> Result<Status, TailscaleError> {
        let (code, body) = self.get("/localapi/v0/status?peers=false").await?;
        if code != 200 {
            return Err(TailscaleError::Answered(format!("{code} to status")));
        }
        Status::read(&body).ok_or_else(|| TailscaleError::Answered("a status that can't be read".to_owned()))
    }

    /// Who the connection from `peer` is: none when `tailscaled` knows no
    /// node at that address.
    pub async fn whois(&self, peer: SocketAddr) -> Result<Option<Peer>, TailscaleError> {
        // A dual-stack listener gives an IPv4 peer as `::ffff:100.x.y.z`,
        // which tailscaled knows only as its IPv4 address.
        let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
        let (code, body) = self.get(&format!("/localapi/v0/whois?addr={peer}")).await?;
        match code {
            200 => Peer::read(&body)
                .map(Some)
                .ok_or_else(|| TailscaleError::Answered("a whois that can't be read".to_owned())),
            // "no match for IP:port"
            404 => Ok(None),
            code => Err(TailscaleError::Answered(format!("{code} to whois"))),
        }
    }

    async fn get(&self, path: &str) -> Result<(u16, Vec<u8>), TailscaleError> {
        let endpoint = self.endpoint();
        tokio::time::timeout(ANSWER_WITHIN, ask(&endpoint, path))
            .await
            .map_err(|_| TailscaleError::TimedOut(endpoint.describe()))?
    }
}

async fn ask(endpoint: &Endpoint, path: &str) -> Result<(u16, Vec<u8>), TailscaleError> {
    let unreachable =
        |why: std::io::Error| TailscaleError::Unreachable { at: endpoint.describe(), why: why.to_string() };
    let mut request = format!("GET {path} HTTP/1.0\r\nHost: {LOCALAPI_HOST}\r\n");
    let raw = match endpoint {
        Endpoint::Socket(path) => {
            request.push_str("\r\n");
            let stream = connect_socket(path).await.map_err(unreachable)?;
            exchange(stream, &request).await.map_err(unreachable)?
        }
        Endpoint::Port { port, token } => {
            // As Tailscale's CLI sends it: no user, the token as password.
            let basic = base64::engine::general_purpose::STANDARD.encode(format!(":{token}"));
            request.push_str(&format!("Authorization: Basic {basic}\r\n\r\n"));
            let stream = tokio::net::TcpStream::connect(("127.0.0.1", *port)).await.map_err(unreachable)?;
            exchange(stream, &request).await.map_err(unreachable)?
        }
    };
    read_answer(&raw)
}

async fn exchange(mut stream: impl AsyncRead + AsyncWrite + Unpin, request: &str) -> std::io::Result<Vec<u8>> {
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    let mut raw = Vec::new();
    stream.take(ANSWER_AT_MOST).read_to_end(&mut raw).await?;
    Ok(raw)
}

#[cfg(unix)]
async fn connect_socket(path: &Path) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(path).await
}

#[cfg(windows)]
async fn connect_socket(path: &Path) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    // Every instance of the pipe busy: wait a moment and try again, as
    // Tailscale's own client does, within the answer's time.
    const ERROR_PIPE_BUSY: i32 = 231;
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(path) {
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            other => return other,
        }
    }
}

#[cfg(not(any(unix, windows)))]
async fn connect_socket(_: &Path) -> std::io::Result<tokio::net::TcpStream> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no Unix sockets here"))
}

/// An HTTP answer's status code and body: chunked or not.
fn read_answer(raw: &[u8]) -> Result<(u16, Vec<u8>), TailscaleError> {
    let bad = || TailscaleError::Answered("something that isn't HTTP".to_owned());
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(bad)?;
    let head = std::str::from_utf8(raw.get(..end).ok_or_else(bad)?).map_err(|_| bad())?;
    let body = raw.get(end + 4..).ok_or_else(bad)?;
    let mut lines = head.split("\r\n");
    let status = lines.next().ok_or_else(bad)?;
    let code = status.split(' ').nth(1).and_then(|c| c.parse::<u16>().ok()).ok_or_else(bad)?;
    let chunked = lines.any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding") && value.to_ascii_lowercase().contains("chunked")
        })
    });
    let body = if chunked { unchunk(body).ok_or_else(bad)? } else { body.to_vec() };
    Ok((code, body))
}

/// A chunked body's bytes.
fn unchunk(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line_end = rest.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(rest.get(..line_end)?).ok()?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        rest = rest.get(line_end + 2..)?;
        if size == 0 {
            return Some(body);
        }
        body.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

/// The LocalAPI as Tailscale's clients find it on this platform.
fn found() -> Endpoint {
    if cfg!(windows) {
        return Endpoint::Socket(PathBuf::from(r"\\.\pipe\ProtectedPrefix\Administrators\Tailscale\tailscaled"));
    }
    let sockets: &[&str] = if cfg!(target_os = "macos") {
        // The open-source tailscaled's, and a Linux-style one.
        &["/var/run/tailscaled.socket", "/var/run/tailscale/tailscaled.sock"]
    } else {
        &[
            "/var/run/tailscale/tailscaled.sock",
            "/run/tailscale/tailscaled.sock",
            // Synology's package (DSM 7, then 6), and QNAP's.
            "/var/packages/Tailscale/var/tailscaled.sock",
            "/var/packages/Tailscale/etc/tailscaled.sock",
            "/tmp/tailscale/tailscaled.sock",
        ]
    };
    if let Some(socket) = sockets.iter().map(Path::new).find(|path| path.exists()) {
        return Endpoint::Socket(socket.to_owned());
    }
    if cfg!(target_os = "macos")
        && let Some(app) = macos_app(Path::new("/Library/Tailscale"))
    {
        return app;
    }
    Endpoint::Socket(PathBuf::from(sockets.first().copied().unwrap_or("/var/run/tailscale/tailscaled.sock")))
}

/// The macOS app's LocalAPI, as it says it in `dir`: `ipnport`, a link
/// whose target is the port, and `sameuserproof-<port>`, holding its token.
fn macos_app(dir: &Path) -> Option<Endpoint> {
    let port = std::fs::read_link(dir.join("ipnport")).ok()?;
    let port = port.to_str()?.trim().to_owned();
    let token = std::fs::read_to_string(dir.join(format!("sameuserproof-{port}"))).ok()?;
    let token = token.trim().to_owned();
    (!token.is_empty()).then_some(Endpoint::Port { port: port.parse().ok()?, token })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_plain_or_chunked() {
        let plain = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":1}";
        assert_eq!(read_answer(plain).unwrap(), (200, b"{\"a\":1}".to_vec()));
        let chunked =
            b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nno m\r\n5\r\natch.\r\n0\r\n\r\n";
        assert_eq!(read_answer(chunked).unwrap(), (404, b"no match.".to_vec()));
        assert!(read_answer(b"nonsense").is_err());
        assert!(read_answer(b"HTTP/1.0 x\r\n\r\n").is_err());
        assert!(read_answer(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_macos_app_is_found_by_its_port_and_token() {
        let dir = std::env::temp_dir().join(format!("bosh-tailscale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(macos_app(&dir), None);
        std::os::unix::fs::symlink("41641", dir.join("ipnport")).unwrap();
        assert_eq!(macos_app(&dir), None, "no token");
        std::fs::write(dir.join("sameuserproof-41641"), "abc123\n").unwrap();
        assert_eq!(macos_app(&dir), Some(Endpoint::Port { port: 41641, token: "abc123".into() }));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
