//! What `tailscaled` answered, read: this server's own node, a peer, and
//! who that peer is for signing in (accounts.md#tailscale).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::Deserialize;
use serde_json::Value;

/// Whether `ip` is in Tailscale's ranges: 100.64.0.0/10 (shared with
/// carrier-grade NAT) or fd7a:115c:a1e0::/48. An IPv4-mapped IPv6 address
/// is its IPv4 address, as a dual-stack listener gives it.
pub fn is_tailnet_address(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => u32::from(v4) & 0xffc0_0000 == u32::from(Ipv4Addr::new(100, 64, 0, 0)),
        IpAddr::V6(v6) => {
            let ula = Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0);
            v6.segments()[..3] == ula.segments()[..3]
        }
    }
}

/// This server's own node, as `status` says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// `tailscaled` is connected to its tailnet (`Running`).
    pub running: bool,
    /// The tailnet's name (`example.com`, or a person's login), if it says.
    pub tailnet: Option<String>,
    /// Its MagicDNS name, without the last dot (`bosh.example.ts.net`).
    pub dns_name: Option<String>,
    /// Its Tailscale addresses.
    pub addresses: Vec<IpAddr>,
    /// Its stable node id.
    pub node: String,
}

impl Status {
    /// Reads `status`'s answer; none when it isn't one.
    pub(crate) fn read(body: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Raw {
            backend_state: Option<String>,
            #[serde(rename = "Self")]
            me: Option<RawSelf>,
            current_tailnet: Option<RawTailnet>,
            #[serde(rename = "TailscaleIPs")]
            tailscale_ips: Option<Vec<String>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct RawSelf {
            #[serde(rename = "ID")]
            id: Option<Value>,
            #[serde(rename = "DNSName")]
            dns_name: Option<String>,
            #[serde(rename = "TailscaleIPs")]
            tailscale_ips: Option<Vec<String>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct RawTailnet {
            name: Option<String>,
        }
        let raw: Raw = serde_json::from_slice(body).ok()?;
        let me = raw.me?;
        let ips = me.tailscale_ips.or(raw.tailscale_ips).unwrap_or_default();
        Some(Self {
            running: raw.backend_state.as_deref() == Some("Running"),
            tailnet: raw.current_tailnet.and_then(|t| t.name).filter(|n| !n.is_empty()),
            dns_name: me.dns_name.map(|n| n.trim_end_matches('.').to_ascii_lowercase()).filter(|n| !n.is_empty()),
            addresses: ips.iter().filter_map(|ip| ip.parse::<IpAddr>().ok()).collect(),
            node: me.id.as_ref().map(id_text).unwrap_or_default(),
        })
    }

    /// Whether `host` (a request's `Host`, without its port) names this
    /// node: its MagicDNS name, the name's first label (which MagicDNS's
    /// search domain resolves), or one of its Tailscale addresses.
    pub fn names(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            return false;
        }
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = bare.parse::<IpAddr>() {
            return self.addresses.iter().any(|a| a.to_canonical() == ip.to_canonical());
        }
        self.dns_name.as_deref().is_some_and(|name| name == host || name.split('.').next() == Some(host.as_str()))
    }

    /// Whether `ip` is one of this node's own addresses.
    pub fn is_own(&self, ip: IpAddr) -> bool {
        self.addresses.iter().any(|a| a.to_canonical() == ip.to_canonical())
    }
}

/// A person at a device, as Tailscale knows them.
#[derive(Clone, PartialEq, Eq)]
pub struct User {
    /// Their stable user id: what a link is made by, never the login.
    pub id: String,
    /// Their login name (`sam@example.com`): shown, never matched.
    pub login: String,
    pub display_name: String,
}

impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("User(…)")
    }
}

/// A peer, as `whois` says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Its stable node id.
    pub node: String,
    /// It has tags: it's the tailnet's, not a person's.
    pub tagged: bool,
    /// It's shared in from another tailnet.
    pub shared_in: bool,
    /// It routes others' traffic: a subnet router, an exit node or an app
    /// connector, whose own address others' connections arrive from.
    pub routes: bool,
    /// Its user, if `whois` names one.
    pub user: Option<User>,
}

impl Peer {
    /// Reads `whois`'s answer; none when it isn't one.
    pub(crate) fn read(body: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Raw {
            node: Option<RawNode>,
            user_profile: Option<RawUser>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct RawNode {
            #[serde(rename = "StableID")]
            stable_id: Option<String>,
            tags: Option<Vec<String>>,
            sharer: Option<Value>,
            addresses: Option<Vec<String>>,
            #[serde(rename = "AllowedIPs")]
            allowed_ips: Option<Vec<String>>,
            primary_routes: Option<Vec<String>>,
            hostinfo: Option<Value>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct RawUser {
            #[serde(rename = "ID")]
            id: Option<Value>,
            login_name: Option<String>,
            display_name: Option<String>,
        }
        let raw: Raw = serde_json::from_slice(body).ok()?;
        let node = raw.node?;
        let own = node.addresses.unwrap_or_default();
        // Routes beyond its own addresses (a subnet's, an exit node's
        // 0.0.0.0/0), which others' traffic comes through.
        let routes_others = node.allowed_ips.unwrap_or_default().iter().any(|ip| !own.contains(ip))
            || !node.primary_routes.unwrap_or_default().is_empty()
            || node.hostinfo.as_ref().and_then(|h| h.get("AppConnector")).is_some_and(truthy);
        let user = raw.user_profile.and_then(|u| {
            let id = u.id.as_ref().map(id_text).filter(|id| !id.is_empty() && id != "0")?;
            Some(User { id, login: u.login_name.unwrap_or_default(), display_name: u.display_name.unwrap_or_default() })
        });
        Some(Self {
            node: node.stable_id.unwrap_or_default(),
            tagged: !node.tags.unwrap_or_default().is_empty(),
            shared_in: node.sharer.as_ref().is_some_and(|s| !matches!(id_text(s).as_str(), "" | "0")),
            routes: routes_others,
            user,
        })
    }
}

/// An id as text: Tailscale's are numbers (users) or strings (nodes').
fn id_text(value: &Value) -> String {
    match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// `true`, or `"true"`, as Tailscale's optional booleans are written.
fn truthy(value: &Value) -> bool {
    matches!(value, Value::Bool(true)) || value.as_str() == Some("true")
}

/// Who a peer is, for signing in: only a person's own device names
/// anyone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// A person's device, theirs alone to sign in from.
    Person(User),
    /// A tagged device: it isn't anyone's.
    Tagged,
    /// Shared in from another tailnet: `whois` would name someone not of
    /// this one.
    SharedIn,
    /// It routes others' traffic, which would arrive as its user.
    Routes,
    /// This server's own node: a proxy or tunnel on it, never a person.
    Server,
}

impl Who {
    /// Who `peer` is, as this server's node (`status`) sees it.
    pub fn of(peer: &Peer, status: &Status) -> Self {
        if !peer.node.is_empty() && peer.node == status.node {
            return Self::Server;
        }
        if peer.tagged {
            return Self::Tagged;
        }
        if peer.shared_in {
            return Self::SharedIn;
        }
        if peer.routes {
            return Self::Routes;
        }
        match &peer.user {
            Some(user) => Self::Person(user.clone()),
            // No one: as good as a tagged device.
            None => Self::Tagged,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailnet_addresses_are_tailscale_s_ranges() {
        for ip in ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::1", "::ffff:100.100.1.2"] {
            assert!(is_tailnet_address(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["100.63.255.255", "100.128.0.0", "192.168.1.2", "127.0.0.1", "fd7a:115c:a1e1::1", "::1"] {
            assert!(!is_tailnet_address(ip.parse().unwrap()), "{ip}");
        }
    }

    const STATUS: &str = r#"{"BackendState":"Running","Self":{"ID":"nSelf","DNSName":"Bosh.example.ts.net.",
        "TailscaleIPs":["100.100.1.1","fd7a:115c:a1e0::1"]},"CurrentTailnet":{"Name":"example.com"}}"#;

    #[test]
    fn status_says_the_server_s_own_node() {
        let status = Status::read(STATUS.as_bytes()).unwrap();
        assert!(status.running);
        assert_eq!(status.tailnet.as_deref(), Some("example.com"));
        assert_eq!(status.dns_name.as_deref(), Some("bosh.example.ts.net"));
        assert_eq!(status.node, "nSelf");
        assert!(status.names("bosh.example.ts.net"));
        assert!(status.names("BOSH.example.ts.net."));
        assert!(status.names("bosh"), "MagicDNS's short name");
        assert!(status.names("100.100.1.1"));
        assert!(status.names("[fd7a:115c:a1e0::1]"));
        assert!(!status.names("bosh.example.com"));
        assert!(!status.names("100.100.1.2"));
        assert!(!status.names(""));
        assert!(Status::read(b"{}").is_none());
        assert!(Status::read(b"not json").is_none());
    }

    #[test]
    fn whois_says_who_a_peer_is() {
        let status = Status::read(STATUS.as_bytes()).unwrap();
        let read = |node: &str| {
            let body = format!(
                r#"{{"Node":{{"StableID":"nPhone","Addresses":["100.100.1.2/32"],{node}}},
                   "UserProfile":{{"ID":4242,"LoginName":"sam@example.com","DisplayName":"Sam"}}}}"#
            );
            Who::of(&Peer::read(body.as_bytes()).unwrap(), &status)
        };
        match read(r#""AllowedIPs":["100.100.1.2/32"]"#) {
            Who::Person(user) => {
                assert_eq!(user.id, "4242");
                assert_eq!(user.login, "sam@example.com");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(read(r#""Tags":["tag:server"]"#), Who::Tagged);
        assert_eq!(read(r#""Sharer":77"#), Who::SharedIn);
        assert_eq!(read(r#""AllowedIPs":["100.100.1.2/32","192.168.1.0/24"]"#), Who::Routes);
        assert_eq!(read(r#""PrimaryRoutes":["192.168.1.0/24"]"#), Who::Routes);
        assert_eq!(read(r#""Hostinfo":{"AppConnector":true}"#), Who::Routes);
        assert_eq!(read(r#""Hostinfo":{"AppConnector":"true"}"#), Who::Routes);
        assert!(matches!(read(r#""Hostinfo":{"AppConnector":false},"Sharer":0"#), Who::Person(_)));
        let own = br#"{"Node":{"StableID":"nSelf"},"UserProfile":{"ID":1,"LoginName":"simon@example.com"}}"#;
        assert_eq!(Who::of(&Peer::read(own).unwrap(), &status), Who::Server);
        let nobody = br#"{"Node":{"StableID":"nX"},"UserProfile":{"ID":0}}"#;
        assert_eq!(Who::of(&Peer::read(nobody).unwrap(), &status), Who::Tagged);
    }
}
