//! What kind of network an address is on, by the address alone, with no
//! knowledge of the server's own networks: the local rule that `places`
//! (home or away) and `accounts` (Quick Connect's bound on codes) share
//! ([ops.md](../../../specs/ops.md#places-for-addresses)).
//!
//! An IPv4-mapped IPv6 address (`::ffff:192.0.2.1`), as a dual-stack
//! listener gives it, is taken as its IPv4 address throughout.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether `ip` is a local network's (private, unique-local, link-local)
/// or this computer's loopback. Tailscale's IPv6 range is unique-local, so
/// it counts here; [`tailscale`] tells it apart.
pub fn local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => unique_local(v6) || link_local_v6(v6) || v6.is_loopback(),
    }
}

/// Whether `ip` is in one of Tailscale's ranges: 100.64.0.0/10 (shared
/// with carrier NAT) or fd7a:115c:a1e0::/48.
pub fn tailscale(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => tailscale_v4(v4),
        IpAddr::V6(v6) => tailscale_v6(v6),
    }
}

/// Whether `ip` is link-local: 169.254.0.0/16 or fe80::/10.
pub fn link_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => link_local_v6(v6),
    }
}

/// Whether `ip` is a private network's: RFC 1918's or fc00::/7.
pub fn private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => unique_local(v6),
    }
}

fn tailscale_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

pub fn tailscale_v6(ip: Ipv6Addr) -> bool {
    ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0]
}

pub fn link_local_v6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

pub fn unique_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xfe00) == 0xfc00
}

/// The network a client at `ip` is counted by, for limits that hold each
/// client's together: an IPv4 address alone; a public IPv6 address's /64
/// (one home's, which it may rotate through); a unique-local or
/// link-local IPv6 address alone (each tailnet device is its own).
pub fn client_network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) if !unique_local(v6) && !link_local_v6(v6) => {
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1)))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn local_is_private_link_local_unique_local_or_loopback() {
        for a in ["10.1.2.3", "172.16.0.1", "192.168.1.2", "169.254.3.3", "127.0.0.1", "fd00::1", "fe80::1", "::1"] {
            assert!(local(ip(a)), "{a}");
        }
        assert!(local(ip("::ffff:192.168.1.20")), "IPv4-mapped");
        assert!(local(ip("fd7a:115c:a1e0::5")), "Tailscale's IPv6 range is unique-local");
        for a in ["203.0.113.42", "100.64.0.1", "2001:db8::1", "::ffff:8.8.8.8", "100::"] {
            assert!(!local(ip(a)), "{a}");
        }
    }

    #[test]
    fn tailscale_is_its_two_ranges() {
        for a in ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::5", "::ffff:100.100.1.1"] {
            assert!(tailscale(ip(a)), "{a}");
        }
        for a in ["100.63.255.255", "100.128.0.1", "fd7a:115c:a1e1::1", "fd00::1"] {
            assert!(!tailscale(ip(a)), "{a}");
        }
    }

    #[test]
    fn link_local_and_private() {
        assert!(link_local(ip("169.254.1.1")) && link_local(ip("fe80::1")) && !link_local(ip("fec0::1")));
        assert!(private(ip("fd00::1")) && private(ip("10.0.0.1")) && !private(ip("169.254.1.1")));
    }
}
