//! What may go on the list ([remote.md](../../../specs/remote.md#named-proxies)):
//! what the owner types in Settings → Network is read here, and refused
//! with a reason when trusting it would let too many say who they are.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::{Network, Trusted};

/// The list's length at most: every request is matched against it.
pub const LISTED_AT_MOST: usize = 64;
/// The widest public IPv4 network trusted: Cloudflare's widest range
/// (104.16.0.0/13) fits.
pub const WIDEST_PUBLIC_V4: u8 = 12;
/// The widest public IPv6 network trusted: Cloudflare's 2a06:98c0::/29 fits.
pub const WIDEST_PUBLIC_V6: u8 = 28;

/// Why an entry can't go on the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It isn't an address or a network.
    NotAnAddress,
    /// Every address (`0.0.0.0/0`, `::/0`): anyone could say who they are.
    Everyone,
    /// A public network wider than [`WIDEST_PUBLIC_V4`] or
    /// [`WIDEST_PUBLIC_V6`].
    TooWide,
    /// The home network, or one holding it: everyone at home would count as
    /// a proxy.
    Home,
    /// It's on the list already, however it was written.
    Listed,
    /// It was typed twice.
    Twice,
    /// The list would be longer than [`LISTED_AT_MOST`].
    TooMany,
    /// Nothing was typed.
    Nothing,
}

/// An entry refused, as it was typed, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub entry: String,
    pub why: Refusal,
    /// It's one of several typed: the reason names it.
    pub among_several: bool,
}

/// The blocks a network counts as private in, when all of it lies in one:
/// this computer, the local networks, link-local addresses, and shared
/// space (Tailscale's and carrier NAT's).
fn private_blocks() -> [Network; 9] {
    let v4 = |a, b, prefix| Network { address: IpAddr::V4(Ipv4Addr::new(a, b, 0, 0)), prefix };
    let v6 = |first, prefix| Network { address: IpAddr::V6(Ipv6Addr::new(first, 0, 0, 0, 0, 0, 0, 0)), prefix };
    [
        v4(127, 0, 8),
        v4(10, 0, 8),
        v4(172, 16, 12),
        v4(192, 168, 16),
        v4(169, 254, 16),
        v4(100, 64, 10),
        Network { address: IpAddr::V6(Ipv6Addr::LOCALHOST), prefix: 128 },
        v6(0xfc00, 7),
        v6(0xfe80, 10),
    ]
}

impl Network {
    /// Whether all of `other` lies in it.
    pub fn holds(&self, other: &Network) -> bool {
        other.prefix >= self.prefix && other.address.is_ipv4() == self.address.is_ipv4() && self.contains(other.address)
    }

    /// Whether any of it is on the internet: it isn't wholly inside one
    /// private block (`10.0.0.0/1` is mostly the internet).
    pub fn is_public(&self) -> bool {
        !private_blocks().iter().any(|block| block.holds(self))
    }

    /// Whether it's this computer's own: in `127.0.0.0/8`, or `::1`.
    pub fn is_loopback(&self) -> bool {
        match self.address {
            IpAddr::V4(v4) => v4.is_loopback() && self.prefix >= 8,
            IpAddr::V6(v6) => v6.is_loopback(),
        }
    }

    /// Whether it's in Tailscale's range (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`).
    pub fn is_tailscale(&self) -> bool {
        let tailnet = Network { address: IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0)), prefix: 48 };
        private_blocks()[5].holds(self) || tailnet.holds(self)
    }
}

/// What `typed` adds to `listed`: addresses and networks separated by
/// commas or spaces. The first one refused is said, and then nothing is
/// added. `home` are the home's networks, which no entry may hold.
pub fn read_new(typed: &str, listed: &Trusted, home: &[Network]) -> Result<Vec<Network>, Refused> {
    let entries: Vec<&str> = typed.split([',', ' ', '\t', '\n', '\r']).filter(|s| !s.is_empty()).collect();
    let several = entries.len() > 1;
    let refused = |entry: &str, why| Refused { entry: entry.to_owned(), why, among_several: several };
    if entries.is_empty() {
        return Err(refused("", Refusal::Nothing));
    }
    let mut new: Vec<Network> = Vec::new();
    for entry in &entries {
        let Ok(network) = entry.parse::<Network>() else {
            return Err(refused(entry, Refusal::NotAnAddress));
        };
        if new.contains(&network) {
            return Err(refused(entry, Refusal::Twice));
        }
        if let Some(why) = refusal(&network, listed, home) {
            return Err(refused(entry, why));
        }
        new.push(network);
    }
    if listed.0.len() + new.len() > LISTED_AT_MOST {
        return Err(refused(entries[0], Refusal::TooMany));
    }
    Ok(new)
}

/// Why `network` can't join `listed`, if it can't.
fn refusal(network: &Network, listed: &Trusted, home: &[Network]) -> Option<Refusal> {
    let widest = if network.address.is_ipv4() { WIDEST_PUBLIC_V4 } else { WIDEST_PUBLIC_V6 };
    if network.prefix == 0 {
        Some(Refusal::Everyone)
    } else if network.is_public() && network.prefix < widest {
        Some(Refusal::TooWide)
    } else if home.iter().any(|home| network.holds(home)) {
        Some(Refusal::Home)
    } else if listed.0.contains(network) {
        Some(Refusal::Listed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(text: &str) -> Network {
        text.parse().unwrap()
    }

    fn why(typed: &str, listed: &str) -> Option<Refusal> {
        let home = [net("192.168.1.0/24")];
        read_new(typed, &Trusted::parse(listed).unwrap(), &home).err().map(|r| r.why)
    }

    #[test]
    fn private_only_when_all_of_it_is_in_one_private_block() {
        for private in ["127.0.0.1", "10.0.0.0/8", "172.18.0.0/16", "192.168.2.7", "100.100.1.1", "::1", "fd00::/8"] {
            assert!(!net(private).is_public(), "{private}");
        }
        for public in ["10.0.0.0/1", "172.0.0.0/8", "192.0.0.0/8", "203.0.113.80", "2001:db8::/32", "fc00::/6", "::/1"]
        {
            assert!(net(public).is_public(), "{public}");
        }
        assert!(net("127.0.0.1").is_loopback() && net("::1").is_loopback() && !net("10.0.0.1").is_loopback());
        assert!(net("100.64.0.0/10").is_tailscale() && net("fd7a:115c:a1e0::5").is_tailscale());
        assert!(!net("100.0.0.0/8").is_tailscale());
    }

    #[test]
    fn what_is_refused_and_why() {
        assert_eq!(why("192.168.1.2", ""), None);
        assert_eq!(why("172.18.0.0/16, 127.0.0.1 ::1", ""), None);
        assert_eq!(why("caddy.local", ""), Some(Refusal::NotAnAddress));
        assert_eq!(why("10.0.0.1/33", ""), Some(Refusal::NotAnAddress));
        assert_eq!(why("", ""), Some(Refusal::Nothing));
        assert_eq!(why(" , ", ""), Some(Refusal::Nothing));
        assert_eq!(why("0.0.0.0/0", ""), Some(Refusal::Everyone));
        assert_eq!(why("::/0", ""), Some(Refusal::Everyone));
        assert_eq!(why("::ffff:0.0.0.0/96", ""), Some(Refusal::Everyone), "IPv4-mapped is IPv4");
        assert_eq!(why("198.0.0.0/8", ""), Some(Refusal::TooWide));
        assert_eq!(why("10.0.0.0/1", ""), Some(Refusal::TooWide), "mostly the internet");
        assert_eq!(why("104.16.0.0/13", ""), None, "Cloudflare's widest fits");
        assert_eq!(why("104.16.0.0/11", ""), Some(Refusal::TooWide));
        assert_eq!(why("2a06:98c0::/29", ""), None);
        assert_eq!(why("2a06::/16", ""), Some(Refusal::TooWide));
        assert_eq!(why("10.0.0.0/8", ""), None, "private, however wide");
        assert_eq!(why("192.168.1.0/24", ""), Some(Refusal::Home));
        assert_eq!(why("192.168.0.0/16", ""), Some(Refusal::Home), "holding the home network");
        assert_eq!(why("192.168.1.0/25", ""), None, "part of it");
        assert_eq!(why("127.0.0.1/32", "127.0.0.1"), Some(Refusal::Listed), "however it's written");
        assert_eq!(why("::ffff:127.0.0.1", "127.0.0.1"), Some(Refusal::Listed));
        assert_eq!(why("172.18.9.9/16", "172.18.0.0/16"), Some(Refusal::Listed));
        assert_eq!(why("127.0.0.1, 127.0.0.1/32", ""), Some(Refusal::Twice));
    }

    #[test]
    fn the_first_refused_is_named_among_several() {
        let refused = read_new("127.0.0.1, nope, 0.0.0.0/0", &Trusted::default(), &[]).unwrap_err();
        assert_eq!(refused, Refused { entry: "nope".into(), why: Refusal::NotAnAddress, among_several: true });
        let one = read_new("nope", &Trusted::default(), &[]).unwrap_err();
        assert!(!one.among_several);
    }

    #[test]
    fn the_list_has_a_length_at_most() {
        let full: Trusted = (0..LISTED_AT_MOST).map(|n| net(&format!("10.0.{n}.1"))).collect();
        assert_eq!(read_new("10.1.0.1", &full, &[]).unwrap_err().why, Refusal::TooMany);
    }
}
