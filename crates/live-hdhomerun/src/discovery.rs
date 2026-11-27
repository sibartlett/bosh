//! Finding HDHomeRun tuners on the local network: SiliconDust's discovery
//! protocol, a UDP broadcast to port 65001 asking every tuner to say what it
//! is, as `libhdhomerun` sends it. Each packet is its type, its length, tags
//! (a byte, a length of one or two bytes, a value), and a CRC-32 of all
//! that, little-endian.
//!
//! What answers is untrusted: each answer is bounded, its checksum checked,
//! and only its id, tuner count and address taken, an address only when
//! it's on the computer that answered.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use integrations::BoxFuture;
use live_api::{Discover, Found};
use url::Url;

/// The port tuners listen on for discovery.
pub const PORT: u16 = 65001;
const DISCOVER_REQUEST: u16 = 0x0002;
const DISCOVER_REPLY: u16 = 0x0003;
const TAG_DEVICE_TYPE: u8 = 0x01;
const TAG_DEVICE_ID: u8 = 0x02;
const TAG_TUNER_COUNT: u8 = 0x10;
const TAG_BASE_URL: u8 = 0x2A;
const WILDCARD: u32 = 0xFFFF_FFFF;
const DEVICE_TYPE_TUNER: u32 = 0x0000_0001;
/// How long discovery listens for answers.
const LISTEN: Duration = Duration::from_millis(1500);
/// The most tuners one discovery keeps.
const FOUND_AT_MOST: usize = 32;

/// The discovery request: any device type, any id.
pub fn request() -> Vec<u8> {
    let mut payload = Vec::new();
    for (tag, value) in [(TAG_DEVICE_TYPE, WILDCARD), (TAG_DEVICE_ID, WILDCARD)] {
        payload.push(tag);
        payload.push(4);
        payload.extend_from_slice(&value.to_be_bytes());
    }
    frame(DISCOVER_REQUEST, &payload)
}

/// A packet of `kind` around `payload`, with its checksum.
pub fn frame(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(payload.len() + 8);
    packet.extend_from_slice(&kind.to_be_bytes());
    packet.extend_from_slice(&u16::try_from(payload.len()).unwrap_or(u16::MAX).to_be_bytes());
    packet.extend_from_slice(payload);
    let crc = crc32fast::hash(&packet);
    packet.extend_from_slice(&crc.to_le_bytes());
    packet
}

/// A tag, its length as the protocol writes it, and its value.
pub fn tag(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = value.len();
    if len <= 0x7F {
        out.push(len as u8);
    } else {
        out.push(((len & 0x7F) | 0x80) as u8);
        out.push((len >> 7) as u8);
    }
    out.extend_from_slice(value);
    out
}

/// What a tuner's answer says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub device_id: String,
    pub tuners: Option<u32>,
    pub base_url: Option<String>,
}

/// A tuner's answer to discovery; `None` for anything else.
pub fn reply(packet: &[u8]) -> Option<Reply> {
    if packet.len() < 8 {
        return None;
    }
    let (body, crc) = packet.split_at(packet.len() - 4);
    if crc32fast::hash(body).to_le_bytes() != crc[..] {
        return None;
    }
    let kind = u16::from_be_bytes([body[0], body[1]]);
    let len = usize::from(u16::from_be_bytes([body[2], body[3]]));
    let payload = body.get(4..)?;
    if kind != DISCOVER_REPLY || payload.len() != len {
        return None;
    }
    let (mut device_type, mut device_id, mut tuners, mut base_url) = (None, None, None, None);
    let mut at = 0;
    while at < payload.len() {
        let tag = payload[at];
        let mut len = usize::from(*payload.get(at + 1)?);
        at += 2;
        if len & 0x80 != 0 {
            len = (len & 0x7F) | (usize::from(*payload.get(at)?) << 7);
            at += 1;
        }
        let value = payload.get(at..at + len)?;
        at += len;
        match (tag, value.len()) {
            (TAG_DEVICE_TYPE, 4) => device_type = Some(u32::from_be_bytes([value[0], value[1], value[2], value[3]])),
            (TAG_DEVICE_ID, 4) => device_id = Some(u32::from_be_bytes([value[0], value[1], value[2], value[3]])),
            (TAG_TUNER_COUNT, 1) => tuners = Some(u32::from(value[0])),
            (TAG_BASE_URL, 1..=256) => base_url = std::str::from_utf8(value).ok().map(str::to_owned),
            _ => {}
        }
    }
    if device_type.is_some_and(|t| t != DEVICE_TYPE_TUNER) {
        return None;
    }
    Some(Reply { device_id: format!("{:08X}", device_id?), tuners, base_url })
}

/// Finds tuners on the local network.
#[derive(Debug, Clone)]
pub struct Discovery {
    /// Where the request goes: the broadcast address, or a test's.
    to: SocketAddr,
}

impl Default for Discovery {
    fn default() -> Self {
        Self { to: SocketAddr::from((Ipv4Addr::BROADCAST, PORT)) }
    }
}

impl Discovery {
    /// Discovery that asks `to` alone: for tests.
    pub fn at(to: SocketAddr) -> Self {
        Self { to }
    }

    /// The tuners that answer within a moment and a half.
    pub async fn find(&self) -> Vec<Found> {
        let socket = match tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await {
            Ok(socket) => socket,
            Err(err) => {
                tracing::warn!("HDHomeRun discovery can't listen: {err}");
                return Vec::new();
            }
        };
        let _ = socket.set_broadcast(true);
        if let Err(err) = socket.send_to(&request(), self.to).await {
            tracing::warn!("HDHomeRun discovery can't ask the network: {err}");
            return Vec::new();
        }
        let mut found: Vec<Found> = Vec::new();
        let mut buf = [0u8; 1500];
        let listening = async {
            loop {
                let Ok((n, from)) = socket.recv_from(&mut buf).await else { return };
                let Some(reply) = reply(&buf[..n]) else { continue };
                if found.iter().any(|f| f.device_id == reply.device_id) {
                    continue;
                }
                let Some(address) = address_of(&reply, from) else { continue };
                found.push(Found {
                    integration: "hdhomerun",
                    device_id: reply.device_id,
                    address,
                    name: None,
                    tuners: reply.tuners,
                });
                if found.len() >= FOUND_AT_MOST {
                    return;
                }
            }
        };
        let _ = tokio::time::timeout(LISTEN, listening).await;
        found
    }
}

/// Where a tuner that answered from `from` is: the address it says, when
/// it's on the computer that answered, else that computer's port 80.
fn address_of(reply: &Reply, from: SocketAddr) -> Option<Url> {
    let said = reply.base_url.as_deref().and_then(|b| Url::parse(b).ok()).filter(|url| {
        url.scheme() == "http" && url.host_str().and_then(|h| h.parse::<std::net::IpAddr>().ok()) == Some(from.ip())
    });
    said.or_else(|| Url::parse(&format!("http://{}/", from.ip())).ok())
}

impl Discover for Discovery {
    fn integration(&self) -> &'static str {
        "hdhomerun"
    }

    fn discover(&self) -> BoxFuture<'_, Vec<Found>> {
        Box::pin(self.find())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_read_and_checked() {
        let mut payload = tag(TAG_DEVICE_TYPE, &DEVICE_TYPE_TUNER.to_be_bytes());
        payload.extend(tag(TAG_DEVICE_ID, &0x1040_ABCD_u32.to_be_bytes()));
        payload.extend(tag(TAG_TUNER_COUNT, &[4]));
        payload.extend(tag(TAG_BASE_URL, b"http://192.168.1.20:80"));
        let packet = frame(DISCOVER_REPLY, &payload);
        let reply = reply(&packet).unwrap();
        assert_eq!(reply.device_id, "1040ABCD");
        assert_eq!(reply.tuners, Some(4));
        assert_eq!(reply.base_url.as_deref(), Some("http://192.168.1.20:80"));

        let mut damaged = packet.clone();
        damaged[10] ^= 1;
        assert_eq!(super::reply(&damaged), None, "a bad checksum");
        assert_eq!(super::reply(&request()), None, "a request isn't a reply");
        assert_eq!(super::reply(&[1, 2, 3]), None);

        let long = tag(0x7F, &[0; 200]);
        assert_eq!(&long[..3], &[0x7F, 0xC8, 0x01], "a long tag's length takes two bytes");
    }

    #[test]
    fn an_address_elsewhere_isnt_taken() {
        let reply = Reply { device_id: "1".into(), tuners: None, base_url: Some("http://10.9.9.9/".into()) };
        let from: SocketAddr = "192.168.1.20:65001".parse().unwrap();
        assert_eq!(address_of(&reply, from).unwrap().as_str(), "http://192.168.1.20/");
    }
}
