//! Which network an address is on, before any list is asked
//! ([ops.md](../../../specs/ops.md#places-for-addresses)): the home network
//! (the server's own networks, this computer, link-local addresses), a
//! private network (Tailscale's range named), or neither; and whether a
//! player there is at home ([`at_home`]), as playback and `server.home`
//! tell it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Where an address is, as far as networks tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// The home network: one of the server's own, this computer, or a
    /// link-local address.
    Home,
    /// A private network that isn't the home's: a VPN, another subnet.
    Private,
    /// Tailscale's range (100.64.0.0/10, fd7a:115c:a1e0::/48).
    Tailscale,
    /// Neither: the list may know its country.
    Outside,
}

/// A network, as an address and a prefix's length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subnet {
    pub address: IpAddr,
    pub prefix: u8,
}

impl Subnet {
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.address, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let bits = u32::from(self.prefix.min(32));
                let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let bits = u32::from(self.prefix.min(128));
                let mask = u128::MAX.checked_shl(128 - bits).unwrap_or(0);
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

/// The networks the server is on, as the home's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Home {
    /// The networks of this computer's own addresses: private IPv4 ones
    /// (a public one is a hosting provider's, shared with strangers) no
    /// wider than their private block, and IPv6 ones (a home's IPv6
    /// network is public) but link-local and Tailscale's, no wider than /48.
    pub subnets: Vec<Subnet>,
    /// The server runs in a container's bridge network, where it can't
    /// see the home's: any private address counts as home, as before
    /// places.
    pub bridged: bool,
    /// This computer's own addresses, all but loopback: its Tailscale,
    /// public and link-local ones too, which no subnet above holds.
    pub own: Vec<IpAddr>,
    /// Those of `subnets` that are this computer's bridges for containers
    /// and virtual machines (`docker0`, `br-…`, `virbr0`), which hold no
    /// one's home: a proxy's network among them may be trusted whole.
    pub bridges: Vec<Subnet>,
}

impl Home {
    /// Whether `ip` is one of this computer's own addresses.
    pub fn is_own(&self, ip: IpAddr) -> bool {
        self.own.contains(&ip) || self.subnets.iter().any(|s| s.address == ip)
    }

    /// This computer's, as its network interfaces say now.
    pub fn of_this_computer() -> Self {
        let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
        let mut subnets = Vec::new();
        let mut own_v4 = Vec::new();
        let mut own = Vec::new();
        let mut bridges = Vec::new();
        for interface in interfaces.iter().filter(|i| !i.is_loopback()) {
            own.push(interface.ip());
            let subnet = match &interface.addr {
                if_addrs::IfAddr::V4(v4) => {
                    own_v4.push(v4.ip);
                    subnet_v4(v4.ip, v4.netmask)
                }
                if_addrs::IfAddr::V6(v6) => subnet_v6(v6.ip, v6.netmask),
            };
            if let Some(subnet) = subnet {
                if is_bridge(&interface.name) {
                    bridges.push(subnet);
                }
                subnets.push(subnet);
            }
        }
        let docker = std::path::Path::new("/.dockerenv").exists();
        let podman = std::path::Path::new("/run/.containerenv").exists();
        Self { subnets, bridged: (docker || podman) && bridged(&own_v4, podman), own, bridges }
    }
}

/// The network of an interface's private IPv4 address, as the home's: none
/// for a public one, and one wider than its private block (10.0.0.0/8,
/// 172.16.0.0/12, 192.168.0.0/16) narrowed to it, as an interface that
/// gives no netmask reads as /0 and would hold every address.
fn subnet_v4(ip: Ipv4Addr, netmask: Ipv4Addr) -> Option<Subnet> {
    let prefix = prefix_v4(netmask);
    let block = match ip.octets() {
        [10, ..] => 8,
        [172, b, ..] if (b & 0xf0) == 16 => 12,
        [192, 168, ..] => 16,
        _ => return None,
    };
    Some(Subnet { address: IpAddr::V4(ip), prefix: prefix.max(block) })
}

/// The network of an interface's IPv6 address, as the home's: none for a
/// link-local or Tailscale one, or one wider than a site's /48, which is a
/// provider's (or no netmask at all).
fn subnet_v6(ip: Ipv6Addr, netmask: Ipv6Addr) -> Option<Subnet> {
    let prefix = prefix_v6(netmask);
    let link_local = (ip.segments()[0] & 0xffc0) == 0xfe80;
    (!link_local && !tailscale_v6(ip) && prefix >= 48).then_some(Subnet { address: IpAddr::V6(ip), prefix })
}

/// Whether an interface named `name` is a bridge for containers or virtual
/// machines, as Docker, Podman, libvirt, LXD and Incus name theirs.
fn is_bridge(name: &str) -> bool {
    // Docker names a network's bridge `br-` and 12 hex digits of its id; a
    // LAN bridge such as OpenWrt's `br-lan` isn't one.
    let docker_network =
        name.strip_prefix("br-").is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    docker_network
        || ["docker", "virbr", "podman", "cni", "lxdbr", "lxcbr", "incusbr"].iter().any(|start| name.starts_with(start))
}

/// Whether `own` (not loopback) are all a bridge network's, as a
/// container's are: Docker's (172.16.0.0/12), or, in Podman, its own
/// (10.88.0.0/16, and 10.89.0.0/16 for networks it makes).
fn bridged(own: &[Ipv4Addr], podman: bool) -> bool {
    !own.is_empty()
        && own.iter().all(|ip| {
            let [a, b, ..] = ip.octets();
            (a == 172 && (b & 0xf0) == 16) || (podman && a == 10 && (b == 88 || b == 89))
        })
}

fn prefix_v4(mask: Ipv4Addr) -> u8 {
    u8::try_from(u32::from(mask).leading_ones()).unwrap_or(32)
}

fn prefix_v6(mask: Ipv6Addr) -> u8 {
    u8::try_from(u128::from(mask).leading_ones()).unwrap_or(128)
}

fn tailscale_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

fn tailscale_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
}

/// Whether `ip` is a local network's (private, unique-local, link-local)
/// or this computer's loopback: home whatever the server's networks, as a
/// player through a proxy the owner hasn't named, or a container's address
/// translation, looks (remote.md#named-proxies).
pub fn local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 || v6.is_loopback()
        }
    }
}

/// Whether a player at `ip` is at home, for a server on `home`: a local
/// network's address, or one places calls home (the server's own networks,
/// its global IPv6 prefix among them, and its own addresses, Tailscale's
/// too). One rule for playback's home or away and Activity's places.
/// Another device on the tailnet is away, over IPv6 too, though
/// Tailscale's IPv6 range is unique-local: it may be anywhere.
pub fn at_home(ip: IpAddr, home: &Home) -> bool {
    match network(ip, home) {
        Network::Home => true,
        Network::Tailscale => false,
        Network::Private | Network::Outside => local(ip),
    }
}

/// Which network `ip` is on, for a server on `home`.
pub fn network(ip: IpAddr, home: &Home) -> Network {
    let ip = ip.to_canonical();
    let (link_local, loopback, tailscale, private) = match ip {
        IpAddr::V4(v4) => (v4.is_link_local(), v4.is_loopback(), tailscale_v4(v4), v4.is_private()),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            ((first & 0xffc0) == 0xfe80, v6.is_loopback(), tailscale_v6(v6), (first & 0xfe00) == 0xfc00)
        }
    };
    // This computer: loopback, or one of its own addresses (its Tailscale
    // or public one, reached from the computer itself).
    if loopback || link_local || home.is_own(ip) {
        return Network::Home;
    }
    // Before the server's own: a Tailscale address of the server's own
    // doesn't make every other one home.
    if tailscale {
        return Network::Tailscale;
    }
    if home.subnets.iter().any(|s| s.contains(ip)) || (home.bridged && private) {
        return Network::Home;
    }
    if private { Network::Private } else { Network::Outside }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_bridge_is_a_containers_or_a_virtual_machines_not_the_lan() {
        for name in ["docker0", "br-0123456789ab", "virbr0", "podman0", "cni0", "lxdbr0", "lxcbr0", "incusbr0"] {
            assert!(super::is_bridge(name), "{name}");
        }
        for name in ["br-lan", "br-home", "br0", "eth0", "en0"] {
            assert!(!super::is_bridge(name), "{name}");
        }
    }

    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn home() -> Home {
        Home {
            subnets: vec![
                Subnet { address: ip("192.168.1.10"), prefix: 24 },
                Subnet { address: ip("2a02:8010:1::10"), prefix: 64 },
            ],
            bridged: false,
            own: vec![ip("100.101.102.103")],
            bridges: Vec::new(),
        }
    }

    #[test]
    fn the_servers_own_addresses_are_known_tailscale_and_public_too() {
        let home = home();
        assert!(home.is_own(ip("192.168.1.10")));
        assert!(home.is_own(ip("2a02:8010:1::10")));
        assert!(home.is_own(ip("100.101.102.103")));
        assert!(!home.is_own(ip("192.168.1.11")), "a neighbor on its network isn't it");
    }

    #[test]
    fn the_servers_own_networks_this_computer_and_link_local_are_home() {
        for a in
            ["192.168.1.34", "127.0.0.1", "::1", "169.254.3.3", "fe80::1", "::ffff:192.168.1.20", "2a02:8010:1::99"]
        {
            assert_eq!(network(ip(a), &home()), Network::Home, "{a}");
        }
    }

    #[test]
    fn other_private_networks_are_private_and_tailscale_is_named() {
        for a in ["10.8.0.6", "192.168.2.1", "172.16.4.1", "fd00::1"] {
            assert_eq!(network(ip(a), &home()), Network::Private, "{a}");
        }
        for a in ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::5"] {
            assert_eq!(network(ip(a), &home()), Network::Tailscale, "{a}");
        }
        assert_eq!(network(ip("100.128.0.1"), &home()), Network::Outside, "past Tailscale's range");
    }

    #[test]
    fn a_tailscale_address_of_the_servers_own_doesnt_make_the_tailnet_home() {
        let mut on_tailnet = home();
        on_tailnet.subnets.push(Subnet { address: ip("100.101.102.103"), prefix: 10 });
        assert_eq!(network(ip("100.64.0.9"), &on_tailnet), Network::Tailscale);
        assert_eq!(network(ip("100.101.102.103"), &on_tailnet), Network::Home, "the server itself");
    }

    #[test]
    fn this_computers_own_addresses_are_home_its_public_ones_too() {
        let mut public = home();
        public.own.push(ip("203.0.113.5"));
        assert_eq!(network(ip("203.0.113.5"), &public), Network::Home);
        assert_eq!(network(ip("203.0.113.6"), &public), Network::Outside, "a neighbor at the host isn't");
    }

    #[test]
    fn at_home_is_a_local_address_or_what_places_calls_home() {
        let home = home();
        for a in ["192.168.1.34", "10.8.0.6", "fd00::1", "fe80::1", "::1", "2a02:8010:1::99", "100.101.102.103"] {
            assert!(at_home(ip(a), &home), "{a}");
        }
        for a in ["100.64.0.9", "fd7a:115c:a1e0::5", "2a02:8010:2::1", "203.0.113.42", "100::"] {
            assert!(!at_home(ip(a), &home), "{a}");
        }
        assert!(local(ip("::ffff:192.168.1.20")) && !local(ip("2a02:8010:1::99")));
    }

    #[test]
    fn in_a_containers_bridge_network_every_private_address_is_home() {
        let bridged =
            Home { subnets: vec![Subnet { address: ip("172.17.0.2"), prefix: 16 }], bridged: true, ..Home::default() };
        assert_eq!(network(ip("192.168.1.34"), &bridged), Network::Home);
        assert_eq!(network(ip("10.8.0.6"), &bridged), Network::Home);
        assert_eq!(network(ip("100.64.0.1"), &bridged), Network::Tailscale);
        assert_eq!(network(ip("203.0.113.42"), &bridged), Network::Outside);
        assert!(bridged_check());
    }

    fn bridged_check() -> bool {
        bridged(&["172.17.0.2".parse().unwrap()], false)
            && bridged(&["10.88.0.5".parse().unwrap()], true)
            && !bridged(&["10.88.0.5".parse().unwrap()], false)
            && !bridged(&["172.17.0.2".parse().unwrap(), "192.168.1.2".parse().unwrap()], false)
    }

    #[test]
    fn public_addresses_are_outside() {
        for a in ["203.0.113.42", "8.8.8.8", "2001:4860::1", "::ffff:8.8.8.8"] {
            assert_eq!(network(ip(a), &home()), Network::Outside, "{a}");
        }
    }

    #[test]
    fn an_interfaces_network_is_no_wider_than_its_private_block_or_a_site() {
        let v4 = |a: &str, m: &str| subnet_v4(a.parse().unwrap(), m.parse().unwrap()).map(|s| s.prefix);
        assert_eq!(v4("192.168.1.10", "255.255.255.0"), Some(24));
        assert_eq!(v4("10.1.2.3", "255.0.0.0"), Some(8));
        assert_eq!(v4("172.17.0.2", "255.240.0.0"), Some(12));
        assert_eq!(v4("172.17.0.2", "255.0.0.0"), Some(12), "no wider than 172.16.0.0/12");
        assert_eq!(v4("192.168.1.10", "255.254.0.0"), Some(16), "no wider than 192.168.0.0/16");
        assert_eq!(v4("10.1.2.3", "0.0.0.0"), Some(8), "no netmask");
        assert_eq!(v4("203.0.113.5", "255.255.255.0"), None, "public");
        let v6 = |a: &str, m: &str| subnet_v6(a.parse().unwrap(), m.parse().unwrap()).map(|s| s.prefix);
        assert_eq!(v6("2001:db8:1::10", "ffff:ffff:ffff:ffff::"), Some(64));
        assert_eq!(v6("2001:db8:1::10", "ffff:ffff:ffff::"), Some(48));
        assert_eq!(v6("2001:db8:1::10", "ffff:ffff:fffe::"), None, "wider than a site");
        assert_eq!(v6("2001:db8:1::10", "::"), None, "no netmask");
        assert_eq!(v6("2001:db8:1::10", "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"), Some(128), "DHCPv6's");
        assert_eq!(v6("fe80::1", "ffff:ffff:ffff:ffff::"), None);
        assert_eq!(v6("fd7a:115c:a1e0::1", "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"), None);
    }

    #[test]
    fn subnets_hold_their_own_addresses_only() {
        let s = Subnet { address: ip("10.1.2.3"), prefix: 8 };
        assert!(s.contains(ip("10.200.0.1")));
        assert!(!s.contains(ip("11.0.0.1")));
        assert!(!s.contains(ip("::1")));
        let all = Subnet { address: ip("10.1.2.3"), prefix: 0 };
        assert!(all.contains(ip("8.8.8.8")));
        assert_eq!(prefix_v4("255.255.255.0".parse().unwrap()), 24);
        assert_eq!(prefix_v6("ffff:ffff:ffff:ffff::".parse().unwrap()), 64);
    }
}
