//! A stubbed `tailscaled`, for tests: its LocalAPI on a port of this
//! computer (as macOS's app serves it, so the tests run everywhere),
//! answering `status` as this server's node and `whois` as each device it
//! was told of (accounts.md#tailscale's test list).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::{Endpoint, LocalApi};

/// This server's node, as the stub says it.
pub const SERVER_NODE: &str = "nServer";
/// Its tailnet name.
pub const SERVER_NAME: &str = "bosh.example.ts.net";
/// Its tailnet addresses.
pub const SERVER_V4: &str = "100.100.1.1";
pub const SERVER_V6: &str = "fd7a:115c:a1e0::1";
/// Its tailnet.
pub const TAILNET: &str = "example.com";

/// A device the stub's `whois` answers for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    /// A person's own device: their user id and login.
    Person { id: u64, login: String },
    /// A tagged device.
    Tagged,
    /// A device shared in from another tailnet, by a user of it.
    SharedIn,
    /// A subnet router.
    SubnetRouter,
    /// This server's own node.
    Server,
}

impl Device {
    pub fn person(id: u64, login: &str) -> Self {
        Self::Person { id, login: login.to_owned() }
    }

    fn whois(&self, ip: IpAddr) -> String {
        let node = |stable: &str, extra: &str, user: u64, login: &str| {
            format!(
                r#"{{"Node":{{"ID":7,"StableID":"{stable}","Name":"device.{TAILNET}.","User":{user},
                    "Addresses":["{ip}/32"],"AllowedIPs":["{ip}/32"]{extra}}},
                    "UserProfile":{{"ID":{user},"LoginName":"{login}","DisplayName":"{login}"}},"CapMap":{{}}}}"#
            )
        };
        match self {
            Self::Person { id, login } => node(&format!("n{id}"), "", *id, login),
            Self::Tagged => node("nTagged", r#","Tags":["tag:server"]"#, 123, "tagged-devices"),
            Self::SharedIn => node("nShared", r#","Sharer":9001"#, 9002, "visitor@elsewhere.example"),
            Self::SubnetRouter => {
                node("nRouter", r#","PrimaryRoutes":["192.168.1.0/24"]"#, 4242, "router-owner@example.com")
            }
            Self::Server => node(SERVER_NODE, "", 1, "owner@example.com"),
        }
    }
}

#[derive(Default)]
struct Told {
    devices: HashMap<IpAddr, Device>,
    paths: HashMap<String, serde_json::Value>,
    /// `status` answers as stopped (`NeedsLogin`).
    stopped: bool,
    /// Another tailnet than [`TAILNET`] it's signed in to.
    tailnet: Option<String>,
    asked: Vec<String>,
}

/// A stubbed `tailscaled`, until it's dropped.
pub struct Stub {
    port: u16,
    token: String,
    told: Arc<Mutex<Told>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Stub {
    /// Starts one, knowing no device.
    pub async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = "stub-token".to_owned();
        let told = Arc::new(Mutex::new(Told::default()));
        let task = tokio::spawn({
            let told = told.clone();
            let token = token.clone();
            async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else { return };
                    tokio::spawn(answer(stream, told.clone(), token.clone()));
                }
            }
        });
        Self { port, token, told, task }
    }

    /// The LocalAPI it serves.
    pub fn api(&self) -> LocalApi {
        LocalApi::at(Endpoint::Port { port: self.port, token: self.token.clone() })
    }

    /// `whois` answers for `ip` as `device`.
    pub fn knows(&self, ip: &str, device: Device) -> &Self {
        self.told.lock().unwrap().devices.insert(ip.parse().unwrap(), device);
        self
    }

    /// What status says about the current path to a peer.
    pub fn path(&self, ip: &str, node: &str, current: &str) {
        self.told.lock().unwrap().paths.insert(
            ip.to_owned(),
            serde_json::json!({
                "ID":node, "TailscaleIPs":[ip], "CurAddr":current, "Relay":"tor", "Addrs":["192.168.1.22:41641"]
            }),
        );
    }

    /// `status` answers as a `tailscaled` that isn't signed in, or again
    /// as one that is.
    pub fn stopped(&self, stopped: bool) {
        self.told.lock().unwrap().stopped = stopped;
    }

    /// `status` answers as signed in to another tailnet.
    pub fn moved_to(&self, tailnet: &str) {
        self.told.lock().unwrap().tailnet = Some(tailnet.to_owned());
    }

    /// The paths it was asked, in order.
    pub fn asked(&self) -> Vec<String> {
        self.told.lock().unwrap().asked.clone()
    }
}

async fn answer(mut stream: tokio::net::TcpStream, told: Arc<Mutex<Told>>, token: String) {
    let mut request = Vec::new();
    let mut buf = [0u8; 2048];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buf[..n]),
        }
    }
    let request = String::from_utf8_lossy(&request).into_owned();
    let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
    let basic = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!(":{token}"));
    let authorized = request.contains(&format!("Authorization: Basic {basic}"));
    let host_ok = request.contains("Host: local-tailscaled.sock");
    let (code, body) = {
        let mut told = told.lock().unwrap();
        told.asked.push(path.clone());
        if !authorized || !host_ok {
            (403, "forbidden".to_owned())
        } else if path.starts_with("/localapi/v0/status") {
            let state = if told.stopped { "NeedsLogin" } else { "Running" };
            let tailnet = told.tailnet.as_deref().unwrap_or(TAILNET);
            let paths = serde_json::json!(told.paths);
            let body = format!(
                r#"{{"BackendState":"{state}","Peer":{paths},"Self":{{"ID":"{SERVER_NODE}","DNSName":"{SERVER_NAME}.",
                    "TailscaleIPs":["{SERVER_V4}","{SERVER_V6}"]}},"CurrentTailnet":{{"Name":"{tailnet}",
                    "MagicDNSSuffix":"example.ts.net","MagicDNSEnabled":true}}}}"#
            );
            (200, body)
        } else if let Some(addr) = path.strip_prefix("/localapi/v0/whois?addr=") {
            // As tailscaled: an IPv4-mapped address isn't its IPv4 address.
            let ip = addr.parse::<std::net::SocketAddr>().map(|a| a.ip()).ok();
            match ip.and_then(|ip| told.devices.get(&ip).map(|d| d.whois(ip))) {
                Some(body) => (200, body),
                None => (404, format!("no match for IP:port {addr}")),
            }
        } else {
            (404, "not found".to_owned())
        }
    };
    let reason = if code == 200 { "OK" } else { "Error" };
    let answer = format!(
        "HTTP/1.0 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
}
