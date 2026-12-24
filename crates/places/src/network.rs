//! Which network an address is on, before any list is asked
//! ([ops.md](../../../specs/ops.md#places-for-addresses)): the home network
//! (the server's own networks, this computer, link-local addresses), a
//! private network (Tailscale's range named), or neither; and whether a
//! player there is at home ([`at_home`]), as playback and `server.home`
//! tell it.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::links::{self, Link};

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
    /// The server's addresses are a container's bridge network's, where it
    /// can't see the home's: any private address counts as home, as before
    /// places. A home's own network can read the same ([`Self::cut_off`]
    /// tells it): what counts as home goes by the addresses alone, so that
    /// a link misread never makes home of a bridge's gateway, which
    /// connections from outside may come from.
    pub bridged: bool,
    /// Devices at home can't reach the server at an address of its own, nor
    /// does what they broadcast reach it: every IPv4 one but a
    /// tunnel's is among `behind`.
    pub cut_off: bool,
    /// Those of `own` that are a container's on a bridge network: none on
    /// the host's network, nor one whose link is on the home network itself
    /// (macvlan, ipvlan), though its address reads the same.
    pub behind: Vec<IpAddr>,
    /// This computer's own addresses, all but loopback: its Tailscale,
    /// public and link-local ones too, which no subnet above holds.
    pub own: Vec<IpAddr>,
    /// Those of `subnets` that are this computer's bridges for containers
    /// and virtual machines (`docker0`, `br-…`, `virbr0`), which hold no
    /// one's home, so naming a proxy there isn't refused as the home's.
    pub bridges: Vec<Subnet>,
    /// In a container not on its host's own network, where a published
    /// port's connections can come from: its default gateways, and Docker
    /// Desktop's and Podman's virtual machines'. Other computers' and the host's own software's come from
    /// there too, so a proxy seen at one isn't told from them.
    pub gateways: Vec<IpAddr>,
}

impl Home {
    /// Whether `ip` is one of this computer's own addresses.
    pub fn is_own(&self, ip: IpAddr) -> bool {
        self.own.contains(&ip) || self.subnets.iter().any(|s| s.address == ip)
    }

    /// Whether other computers on the network of the server's own address
    /// `ip` reach it there, for as long as it has it.
    pub fn reached_at(&self, ip: IpAddr) -> bool {
        !self.cut_off && !self.behind.contains(&ip)
    }

    /// The server's own addresses on the home network: none in a tunnel or
    /// on a bridge.
    pub fn at_home(&self) -> impl Iterator<Item = IpAddr> {
        self.subnets.iter().filter(|s| !self.bridges.contains(s)).map(|s| s.address).filter(|ip| self.reached_at(*ip))
    }

    /// This computer's, as its network interfaces say now.
    pub fn of_this_computer() -> Self {
        let container = if std::path::Path::new("/run/.containerenv").exists() {
            Some(Container::Podman)
        } else if std::path::Path::new("/.dockerenv").exists() {
            Some(Container::Docker)
        } else {
            None
        };
        let interfaces: Vec<Seen> = if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| !i.is_loopback())
            .map(|i| {
                let (ip, prefix) = match &i.addr {
                    if_addrs::IfAddr::V4(v4) => (IpAddr::V4(v4.ip), prefix_v4(v4.netmask)),
                    if_addrs::IfAddr::V6(v6) => (IpAddr::V6(v6.ip), prefix_v6(v6.netmask)),
                };
                Seen { tunnel: i.is_p2p(), name: i.name, ip, prefix }
            })
            .collect();
        let mut home = Self::of(&interfaces, &on_link_routes(), container, links::of_this_computer);
        home.gateways = passed_on_from(container, !home.bridges.is_empty(), default_gateways);
        home
    }

    /// The home of a computer with `interfaces` (not loopback) and on-link
    /// IPv6 `routes`, in a `container` or not. Its `links` are asked for
    /// only where an address could be a bridge network's.
    fn of(
        interfaces: &[Seen],
        routes: &[OnLink],
        container: Option<Container>,
        links: impl FnOnce() -> HashMap<String, Link>,
    ) -> Self {
        let mut subnets = Vec::new();
        let mut own_v4 = Vec::new();
        let mut own = Vec::new();
        let mut bridges = Vec::new();
        for interface in interfaces {
            own.push(interface.ip);
            // A tunnel's (WireGuard, OpenVPN, PPP) network is where it
            // sends, the far side's, not a network this computer is on with
            // the home: its own address alone is the server's, and it says
            // nothing of whether the container is in a bridge network.
            if interface.tunnel {
                continue;
            }
            if let IpAddr::V4(v4) = interface.ip {
                own_v4.push((v4, interface));
            }
            let subnet = match interface.ip {
                IpAddr::V4(v4) => subnet_v4(v4, interface.prefix),
                IpAddr::V6(v6) => on_link_of(v6, interface.prefix, &interface.name, routes)
                    .or_else(|| subnet_v6(v6, interface.prefix)),
            };
            if let Some(subnet) = subnet {
                if is_bridge(&interface.name) {
                    bridges.push(subnet);
                }
                subnets.push(subnet);
            }
        }
        // A container that sees its host's bridges is on the host's
        // network, not in a bridge network of its own.
        let hosts = interfaces.iter().any(|i| is_bridge(&i.name));
        let mut behind = own_v4.clone();
        behind.retain(|(v4, i)| container.is_some_and(|c| !hosts && in_pools(*v4, i.prefix, c == Container::Podman)));
        let bridged = !behind.is_empty() && behind.len() == own_v4.len();
        if !behind.is_empty() {
            let links = links();
            behind.retain(|(_, i)| !links.get(i.interface()).is_some_and(Link::on_its_network));
        }
        let cut_off = !behind.is_empty() && behind.len() == own_v4.len();
        // An interface's IPv6 addresses are where its IPv4 one is.
        let is_behind =
            |i: &&Seen| behind.iter().any(|(_, b)| b.ip == i.ip || (i.ip.is_ipv6() && b.interface() == i.interface()));
        let behind = interfaces.iter().filter(is_behind).map(|i| i.ip).collect();
        Self { subnets, bridged, cut_off, behind, own, bridges, gateways: Vec::new() }
    }
}

/// One of this computer's addresses, as its interfaces list it.
#[derive(Debug, Clone)]
struct Seen {
    /// Its interface's name.
    name: String,
    ip: IpAddr,
    /// Its network's prefix length.
    prefix: u8,
    /// Whether its interface is a tunnel: point-to-point.
    tunnel: bool,
}

impl Seen {
    /// Its interface's own name: an address may be listed by a label of its
    /// own (`eth0:1`).
    fn interface(&self) -> &str {
        self.name.split(':').next().unwrap_or_default()
    }
}

/// Where Docker Desktop and Podman's virtual machine pass connections on
/// from, unless their networks were changed in their settings.
const DESKTOPS: [IpAddr; 2] = [IpAddr::V4(Ipv4Addr::new(192, 168, 65, 1)), IpAddr::V4(Ipv4Addr::new(192, 168, 127, 1))];

/// What the server runs in, when it's a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    Docker,
    Podman,
}

/// The network of an interface's private IPv4 address, as the home's: none
/// for a public one, and one wider than its private block (10.0.0.0/8,
/// 172.16.0.0/12, 192.168.0.0/16) narrowed to it, as an interface that
/// gives no netmask reads as /0 and would hold every address.
fn subnet_v4(ip: Ipv4Addr, prefix: u8) -> Option<Subnet> {
    let block = match ip.octets() {
        [10, ..] => 8,
        [172, b, ..] if (b & 0xf0) == 16 => 12,
        [192, 168, ..] => 16,
        _ => return None,
    };
    Some(Subnet { address: IpAddr::V4(ip), prefix: prefix.max(block) })
}

/// The network of an interface's IPv6 address `ip`, `prefix` long, as the
/// home's: none for a link-local or Tailscale one, or one wider than a
/// site's /48, which is a provider's (or no netmask at all).
fn subnet_v6(ip: Ipv6Addr, prefix: u8) -> Option<Subnet> {
    let link_local = addresses::link_local_v6(ip);
    (!link_local && !addresses::tailscale_v6(ip) && prefix >= 48).then_some(Subnet { address: IpAddr::V6(ip), prefix })
}

/// An on-link IPv6 route: a network its interface reaches directly, as a
/// router's advertisement says (the routing table's, not the address's).
#[derive(Debug, Clone, PartialEq, Eq)]
struct OnLink {
    interface: String,
    network: Ipv6Addr,
    prefix: u8,
}

/// This computer's on-link IPv6 routes: Linux's, from its routing table;
/// none elsewhere, where an address keeps its own prefix.
fn on_link_routes() -> Vec<OnLink> {
    if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/net/ipv6_route").map(|table| on_link_v6(&table)).unwrap_or_default()
    } else {
        Vec::new()
    }
}

/// Where a published port's connections come from, in a `container` whose
/// default gateways are `defaults`. Those are left out when it sees its
/// `hosts` bridges: it's on the host's own network, and that's the home's
/// router. Not told by `bridged`, which knows only the networks Docker and
/// Podman make by themselves: in doubt, a proxy there is added by hand.
fn passed_on_from(container: Option<Container>, hosts: bool, defaults: impl Fn() -> Vec<IpAddr>) -> Vec<IpAddr> {
    if container.is_none() {
        return Vec::new();
    }
    let mut from = if hosts { Vec::new() } else { defaults() };
    from.extend(DESKTOPS);
    from
}

/// This computer's default gateways: Linux's, from its routing tables; none
/// elsewhere.
fn default_gateways() -> Vec<IpAddr> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let table = |path| std::fs::read_to_string(path).unwrap_or_default();
    let mut gateways: Vec<IpAddr> = gateways_v4(&table("/proc/net/route")).into_iter().map(IpAddr::V4).collect();
    gateways.extend(gateways_v6(&table("/proc/net/ipv6_route")).into_iter().map(IpAddr::V6));
    gateways
}

/// A route in Linux's tables that's up, and one through a gateway.
const ROUTE_UP: u32 = 0x1;
const ROUTE_GATEWAY: u32 = 0x2;
const ROUTE_REJECT: u32 = 0x200;

/// Whether a route's `flags` say it's in use, through a gateway.
fn through_gateway(flags: u32) -> bool {
    flags & ROUTE_UP != 0 && flags & ROUTE_GATEWAY != 0 && flags & ROUTE_REJECT == 0
}

/// The gateways of the default routes in `/proc/net/route`, whose addresses
/// are hexadecimal in the computer's own byte order.
fn gateways_v4(table: &str) -> Vec<Ipv4Addr> {
    table
        .lines()
        .filter_map(|line| {
            // Interface, destination, gateway, flags, references, use, metric, mask.
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [_, "00000000", gateway, flags, _, _, _, "00000000", ..] = fields.as_slice() else {
                return None;
            };
            let gateway = u32::from_str_radix(gateway, 16).ok()?;
            through_gateway(u32::from_str_radix(flags, 16).ok()?).then(|| Ipv4Addr::from(gateway.to_ne_bytes()))
        })
        .collect()
}

/// The gateways of the default routes in `/proc/net/ipv6_route`.
fn gateways_v6(table: &str) -> Vec<Ipv6Addr> {
    table
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [destination, "00", _, _, gateway, _, _, _, flags, _] = fields.as_slice() else {
                return None;
            };
            let everywhere = destination.bytes().all(|b| b == b'0');
            let gateway = Ipv6Addr::from(u128::from_str_radix(gateway, 16).ok()?);
            (everywhere && through_gateway(u32::from_str_radix(flags, 16).ok()?)).then_some(gateway)
        })
        .collect()
}

/// The on-link IPv6 routes in Linux's routing table, as
/// `/proc/net/ipv6_route` lists them: up, with no gateway, not rejecting.
fn on_link_v6(table: &str) -> Vec<OnLink> {
    table
        .lines()
        .filter_map(|line| {
            // Destination, its prefix, source, its prefix, next hop,
            // metric, references, use, flags, interface.
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [destination, prefix, _, _, _, _, _, _, flags, interface] = fields.as_slice() else {
                return None;
            };
            let network = Ipv6Addr::from(u128::from_str_radix(destination, 16).ok()?);
            let prefix = u8::from_str_radix(prefix, 16).ok()?;
            let flags = u32::from_str_radix(flags, 16).ok()?;
            (flags & ROUTE_UP != 0 && flags & (ROUTE_GATEWAY | ROUTE_REJECT) == 0).then(|| OnLink {
                interface: (*interface).to_owned(),
                network,
                prefix,
            })
        })
        .collect()
}

/// The on-link network holding an interface's IPv6 address `ip`, when it's
/// wider than the address's own `prefix`, as a home handing out addresses
/// by DHCPv6 gives each a /128 and advertises its /64 as on-link. Only a
/// route on the same interface that holds the address counts, so a VPN's
/// routes to other networks never make them home (a tunnel's interface
/// isn't asked: it has no home network); none wider than a LAN's /64; and
/// no link-local or Tailscale one, as with `subnet_v6`.
fn on_link_of(ip: Ipv6Addr, prefix: u8, interface: &str, routes: &[OnLink]) -> Option<Subnet> {
    routes
        .iter()
        .filter(|route| {
            route.interface == interface
                && (64..prefix).contains(&route.prefix)
                && Subnet { address: IpAddr::V6(route.network), prefix: route.prefix }.contains(IpAddr::V6(ip))
        })
        .map(|route| route.prefix)
        .max()
        .and_then(|prefix| subnet_v6(ip, prefix))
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

/// Whether an address of the server's own, `prefix` long, reads as a bridge
/// network's, as a container's does: Docker's, from its default bridge
/// pools (172.17.0.0/16 to 172.31.0.0/16, and 192.168.0.0/16 cut into
/// /20s, which a network it makes may take; pools an owner moves elsewhere
/// aren't known), or, in Podman, its own (10.88.0.0/16, and 10.89.0.0/16
/// for networks it makes). A network of another size there is a home's,
/// as a container on the home's network (the host's, or macvlan) has; a
/// home's of the same size reads as a bridge's, which only the links tell.
fn in_pools(ip: Ipv4Addr, prefix: u8, podman: bool) -> bool {
    let [a, b, ..] = ip.octets();
    (a == 172 && (17..=31).contains(&b) && prefix == 16)
        || (a == 192 && b == 168 && prefix == 20)
        || (podman && a == 10 && (b == 88 || b == 89))
}

fn prefix_v4(mask: Ipv4Addr) -> u8 {
    u8::try_from(u32::from(mask).leading_ones()).unwrap_or(32)
}

fn prefix_v6(mask: Ipv6Addr) -> u8 {
    u8::try_from(u128::from(mask).leading_ones()).unwrap_or(128)
}

/// Whether `ip` is a local network's (private, unique-local, link-local)
/// or this computer's loopback: home whatever the server's networks, as a
/// player through a container's address translation looks. One through a
/// proxy the owner hasn't named looks so too, but counts as away
/// ([`counts_home`], remote.md#named-proxies). The rule Quick Connect
/// shares (`addresses::local`).
pub use addresses::local;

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

/// Whether a request counts as at home: by how it reached the server
/// (`path_home`: a proxy nobody named, away; a tailnet device straight
/// from the home network, home) where that says, or else by its address
/// ([`at_home`]). `None` with neither: what that counts as is the
/// caller's.
pub fn counts_home(path_home: Option<bool>, address: Option<IpAddr>, home: &Home) -> Option<bool> {
    path_home.or_else(|| address.map(|ip| at_home(ip, home)))
}

/// Which network `ip` is on, for a server on `home`.
pub fn network(ip: IpAddr, home: &Home) -> Network {
    let ip = ip.to_canonical();
    let (link_local, loopback, tailscale, private) =
        (addresses::link_local(ip), ip.is_loopback(), addresses::tailscale(ip), addresses::private(ip));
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
    fn how_a_request_came_counts_before_its_address() {
        use super::counts_home;
        let home = super::Home::default();
        let lan = "192.168.1.20".parse().ok();
        assert_eq!(counts_home(None, lan, &home), Some(true));
        assert_eq!(counts_home(None, "203.0.113.9".parse().ok(), &home), Some(false));
        assert_eq!(counts_home(Some(false), lan, &home), Some(false), "through a proxy nobody named");
        assert_eq!(counts_home(Some(true), "100.101.7.20".parse().ok(), &home), Some(true), "a tailnet device at home");
        assert_eq!(counts_home(None, None, &home), None);
    }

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
            own: vec![ip("100.101.102.103")],
            ..Home::default()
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

    /// Whether a container with these addresses reads as on a bridge network.
    fn bridged(own: &[(Ipv4Addr, u8)], podman: bool) -> bool {
        let own: Vec<Seen> = own.iter().map(|(a, prefix)| seen("eth0", &a.to_string(), *prefix, false)).collect();
        let container = if podman { Container::Podman } else { Container::Docker };
        Home::of(&own, &[], Some(container), HashMap::new).bridged
    }

    fn at(a: &str, prefix: u8) -> (Ipv4Addr, u8) {
        (a.parse().unwrap(), prefix)
    }

    fn bridged_check() -> bool {
        bridged(&[at("172.17.0.2", 16)], false)
            && bridged(&[at("10.88.0.5", 16)], true)
            && !bridged(&[at("10.88.0.5", 16)], false)
            && !bridged(&[at("172.17.0.2", 16), at("192.168.1.2", 24)], false)
    }

    #[test]
    fn a_docker_network_from_its_192_168_pool_is_a_bridge_a_home_network_there_isnt() {
        assert!(bridged(&[at("192.168.16.2", 20)], false), "a network Docker made");
        assert!(bridged(&[at("172.18.0.2", 16), at("192.168.32.2", 20)], false), "two of them");
        assert!(!bridged(&[at("192.168.1.40", 24)], false), "the home's, by macvlan");
        assert!(!bridged(&[at("172.17.0.1", 16), at("192.168.0.5", 16)], false), "the host's, a /16 home");
        // So a network made 192.168.0.0/16 by hand reads as the home's too:
        // Docker's own pools cut it in /20s.
        assert!(!bridged(&[at("192.168.0.2", 16)], false), "made by hand, it can't be told from a home's");
        assert!(!bridged(&[at("192.168.16.2", 20), at("192.168.1.40", 24)], false), "and both");
    }

    fn seen(name: &str, a: &str, prefix: u8, tunnel: bool) -> Seen {
        Seen { name: name.to_owned(), ip: ip(a), prefix, tunnel }
    }

    #[test]
    fn a_tunnels_network_isnt_home_its_own_address_is() {
        let interfaces = [
            seen("eth0", "192.168.1.10", 24, false),
            seen("wg0", "10.8.0.2", 24, true),
            seen("wg0", "2001:db8:8::2", 64, true),
        ];
        let routes = [OnLink { interface: "wg0".to_owned(), network: "2001:db8:8::".parse().unwrap(), prefix: 64 }];
        let home = Home::of(&interfaces, &routes, None, HashMap::new);
        assert_eq!(home.subnets, vec![Subnet { address: ip("192.168.1.10"), prefix: 24 }]);
        assert!(home.is_own(ip("10.8.0.2")) && home.is_own(ip("2001:db8:8::2")));
        assert_eq!(network(ip("10.8.0.3"), &home), Network::Private, "another on the tunnel");
        assert!(!at_home(ip("2001:db8:8::3"), &home), "its global IPv6 prefix too");
    }

    #[test]
    fn a_container_that_sees_its_hosts_bridges_is_on_the_hosts_network() {
        // The host's /20 home beside Docker's bridge, with the host's network.
        let host = [seen("docker0", "172.17.0.1", 16, false), seen("eth0", "192.168.0.5", 20, false)];
        assert!(!Home::of(&host, &[], Some(Container::Docker), HashMap::new).bridged);
        // A bridge network of its own: one `eth0` in Docker's pools.
        let own = [seen("eth0", "192.168.16.2", 20, false)];
        assert!(Home::of(&own, &[], Some(Container::Docker), HashMap::new).bridged);
        assert!(!Home::of(&own, &[], None, HashMap::new).bridged, "not in a container");
        assert!(Home::of(&[seen("eth0", "10.88.0.5", 16, false)], &[], Some(Container::Podman), HashMap::new).bridged);
        // Beside a VPN's tunnel, as with a Tailscale or Gluetun container's
        // network.
        let vpn = [seen("eth0", "172.18.0.2", 16, false), seen("tailscale0", "100.101.1.2", 32, true)];
        assert!(Home::of(&vpn, &[], Some(Container::Docker), HashMap::new).bridged);
    }

    /// A container's interface as measured: its name, address and link.
    type Reading<'a> = (&'a str, &'a str, u8, Link);

    /// One of the `kind` the kernel names.
    fn kind(kind: &str) -> Link {
        Link { kind: Some(kind.to_owned()), ..Link::default() }
    }

    fn ipvlan(mode: u16) -> Link {
        Link { ipvlan_mode: Some(mode), ..kind("ipvlan") }
    }

    /// A network card: the kernel names no kind.
    fn card() -> Link {
        Link { device: true, ..Link::default() }
    }

    fn read(container: Container, readings: &[Reading<'_>]) -> Home {
        let interfaces: Vec<Seen> = readings.iter().map(|(name, a, prefix, _)| seen(name, a, *prefix, false)).collect();
        let links = || readings.iter().map(|(name, .., link)| ((*name).to_owned(), link.clone())).collect();
        let home = Home::of(&interfaces, &[], Some(container), links);
        // What counts as home doesn't go by the links.
        let unread = Home::of(&interfaces, &[], Some(container), HashMap::new);
        assert_eq!(Home { cut_off: unread.cut_off, behind: unread.behind.clone(), ..home.clone() }, unread);
        home
    }

    /// Whether a container with `readings` is cut off from its home's devices.
    fn cut_off(container: Container, readings: &[Reading<'_>]) -> bool {
        read(container, readings).cut_off
    }

    // What each kind of network showed inside real containers: Docker 29.5
    // and Podman 4.9 on Linux 6.8.

    #[test]
    fn a_container_on_a_bridge_is_cut_off() {
        use Container::{Docker, Podman};
        assert!(cut_off(Docker, &[("eth0", "172.17.0.2", 16, kind("veth"))]), "the default bridge");
        assert!(cut_off(Docker, &[("eth0", "172.18.0.2", 16, kind("veth"))]), "a network someone made");
        assert!(cut_off(Docker, &[("eth0", "192.168.16.2", 20, kind("veth"))]), "one, once the 172s are used");
        assert!(cut_off(Docker, &[("eth0", "172.19.0.2", 16, kind("veth"))]), "Compose's");
        assert!(cut_off(Podman, &[("eth0", "10.88.0.2", 16, kind("veth"))]), "rootful");
        assert!(cut_off(Podman, &[("eth0", "10.89.0.2", 24, kind("veth"))]), "one made, rootful or rootless");
    }

    #[test]
    fn a_container_with_an_address_of_its_own_on_the_home_network_isnt_cut_off() {
        use Container::{Docker, Podman};
        assert!(!cut_off(Docker, &[("eth0", "192.168.0.2", 20, kind("macvlan"))]));
        assert!(!cut_off(Docker, &[("eth0", "172.20.1.0", 16, kind("macvlan"))]));
        assert!(!cut_off(
            Docker,
            &[("eth0:1", "172.20.1.0", 16, kind("macvlan")), ("eth0", "192.168.0.2", 20, kind("macvlan"))]
        ));
        assert!(!cut_off(Docker, &[("eth0", "172.20.1.0", 16, ipvlan(0))]), "L2");
        assert!(!cut_off(Podman, &[("eth0", "192.168.48.2", 20, kind("macvlan"))]));
    }

    #[test]
    fn a_container_on_a_bridge_too_is_reached_only_at_its_address_at_home() {
        for home in [("eth1", "192.168.0.2", 20, kind("macvlan")), ("eth1", "192.168.1.40", 24, kind("macvlan"))] {
            let at_home = ip(home.1);
            let on_bridge = [("eth0", "172.18.0.2", 16, kind("veth")), ("eth0", "fd00:1::2", 64, kind("veth"))];
            let v6 = (home.0, "fd00:2::2", 64, kind("macvlan"));
            let home = read(Container::Docker, &[on_bridge.as_slice(), &[home, v6]].concat());
            assert!(!home.cut_off && home.reached_at(at_home), "{at_home}");
            assert_eq!(home.at_home().collect::<Vec<_>>(), [at_home, ip("fd00:2::2")]);
            assert!(!home.reached_at(ip("172.18.0.2")) && !home.reached_at(ip("fd00:1::2")), "{at_home}");
        }
    }

    #[test]
    fn an_ipvlan_behind_its_host_is_cut_off() {
        assert!(cut_off(Container::Docker, &[("eth0", "192.168.32.1", 20, ipvlan(1))]), "L3");
        assert!(cut_off(Container::Docker, &[("eth0", "192.168.32.1", 20, ipvlan(2))]), "L3S");
    }

    #[test]
    fn a_container_on_its_hosts_network_isnt_cut_off() {
        use Container::{Docker, Podman};
        assert!(!cut_off(Podman, &[("eth0", "192.168.0.5", 20, card())]), "none of its bridges up");
        assert!(!cut_off(Podman, &[("eth0", "10.88.0.5", 24, card())]), "nor here");
        for lan in ["bridge", "bond", "vlan", "dsa"] {
            assert!(!cut_off(Podman, &[("lan0", "192.168.0.7", 20, kind(lan))]), "{lan}");
        }
        // With one of the host's bridges in sight, whatever the links say.
        for (container, bridge, a) in [(Podman, "podman0", "10.88.0.1"), (Docker, "docker0", "172.17.0.1")] {
            for link in [card(), Link::default()] {
                let home = read(container, &[("eth0", "192.168.0.5", 20, link), (bridge, a, 16, kind("bridge"))]);
                assert!(!home.cut_off && home.reached_at(ip("192.168.0.5")), "{bridge}");
            }
        }
    }

    #[test]
    fn rootless_podmans_networks_go_by_the_address() {
        // slirp4netns has a network of its own, and pasta copies the host's
        // address: neither is a network Podman makes, unless the home's is.
        assert!(!cut_off(Container::Podman, &[("tap0", "10.0.2.100", 24, kind("tun"))]));
        assert!(!cut_off(Container::Podman, &[("eth0", "192.168.1.5", 24, kind("tun"))]));
        assert!(cut_off(Container::Podman, &[("eth0", "192.168.0.5", 20, kind("tun"))]));
    }

    #[test]
    fn a_link_that_cant_be_read_goes_by_the_address() {
        // Most people's is a bridge: so is one the kernel names no kind for
        // with no device behind it, as a sandbox's own kernel may say.
        assert!(cut_off(Container::Docker, &[("eth0", "172.17.0.2", 16, Link::default())]));
        assert!(cut_off(Container::Docker, &[("eth0", "192.168.16.2", 20, Link::default())]));
        assert!(cut_off(Container::Docker, &[("eth0", "172.17.0.2", 16, kind("netkit"))]));
        assert!(!cut_off(Container::Docker, &[("eth0", "192.168.1.40", 24, Link::default())]));
        // A veth on the host's network, the host a container itself, can't
        // be told from one on a bridge.
        assert!(cut_off(Container::Podman, &[("eth0", "192.168.0.6", 20, kind("veth"))]));
    }

    #[test]
    fn a_tunnels_and_a_bridges_addresses_arent_the_servers_at_home() {
        let interfaces = [
            seen("wg0", "10.2.0.2", 24, true),
            seen("docker0", "172.17.0.1", 16, false),
            seen("eth0", "192.168.1.10", 24, false),
        ];
        let home = Home::of(&interfaces, &[], None, HashMap::new);
        assert_eq!(home.at_home().collect::<Vec<_>>(), [ip("192.168.1.10")]);
    }

    #[test]
    fn links_are_asked_for_only_where_an_address_could_be_a_bridges() {
        let never = || panic!("not asked");
        Home::of(&[seen("eth0", "172.17.0.2", 16, false)], &[], None, never);
        Home::of(&[seen("eth0", "192.168.1.40", 24, false)], &[], Some(Container::Docker), never);
        let host = [seen("docker0", "172.17.0.1", 16, false), seen("eth0", "192.168.0.5", 20, false)];
        Home::of(&host, &[], Some(Container::Docker), never);
    }

    #[test]
    fn a_172_network_is_a_bridge_only_as_dockers_pools_cut_it() {
        assert!(bridged(&[at("172.17.0.2", 16)], false), "the default bridge");
        assert!(bridged(&[at("172.31.0.2", 16)], false), "the pools' last");
        assert!(!bridged(&[at("172.16.5.2", 24)], false), "a home's /24 there");
        assert!(!bridged(&[at("172.20.0.2", 14)], false), "a /14");
        assert!(!bridged(&[at("172.16.0.2", 16)], false), "172.16.0.0/16 isn't in the pools");
    }

    #[test]
    fn on_link_routes_are_read_from_the_routing_table() {
        // `/proc/net/ipv6_route`: a router's /64 on eth0, the default
        // route through it, a VPN's route to another site, a rejected one,
        // a link-local one and the server's own /128 (a local one).
        let table = "\
20010db8000100000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001     eth0
00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000002 00000000 00000003     eth0
20010db8000200000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001      wg0
20010db8000300000000000000000000 30 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000201     eth0
fe800000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001     eth0
20010db8000100000000000000000010 80 00000000000000000000000000000000 00 00000000000000000000000000000000 00000000 00000002 00000000 80200001     eth0
";
        let routes = on_link_v6(table);
        let on = |a: &str| routes.iter().find(|r| r.network == a.parse::<Ipv6Addr>().unwrap()).map(|r| r.prefix);
        assert_eq!(on("2001:db8:1::"), Some(64));
        assert_eq!(on("2001:db8:2::"), Some(64), "the VPN's, on its own interface");
        assert_eq!(on("::"), None, "through a gateway");
        assert_eq!(on("2001:db8:3::"), None, "rejected");
        assert_eq!(on("2001:db8:1::10"), Some(128), "the server's own, which no address is narrower than");
        assert_eq!(on("fe80::"), Some(64), "kept, though no address takes it");
        assert_eq!(on_link_v6("garbage\n\n"), Vec::new());
    }

    #[test]
    fn a_published_ports_connections_come_from_the_gateways_of_a_containers_own_network() {
        let defaults = || vec!["172.17.0.1".parse().unwrap()];
        let from = |container, hosts| passed_on_from(container, hosts, defaults);
        assert_eq!(from(Some(Container::Docker), false), [defaults(), DESKTOPS.to_vec()].concat());
        // On the host's own network it's the router, where a proxy may run, unless the host is a virtual machine.
        assert_eq!(from(Some(Container::Docker), true), DESKTOPS);
        assert!(from(None, false).is_empty());
    }

    #[test]
    fn default_gateways_are_read_from_the_routing_tables() {
        // `/proc/net/route` in a container: the default route, its own
        // network, and a route to another network through another gateway.
        let hex = |a: &str| format!("{:08X}", u32::from_ne_bytes(a.parse::<Ipv4Addr>().unwrap().octets()));
        let (gateway, other) = (hex("172.17.0.1"), hex("172.17.0.9"));
        let (network, vpn, mask) = (hex("172.17.0.0"), hex("10.8.0.0"), hex("255.255.0.0"));
        let table = format!(
            "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n\
             eth0 00000000 {gateway} 0003 0 0 0 00000000 0 0 0\n\
             eth0 {network} 00000000 0001 0 0 0 {mask} 0 0 0\n\
             eth0 {vpn} {other} 0003 0 0 0 {mask} 0 0 0\n\
             eth0 00000000 {other} 0203 0 0 0 00000000 0 0 0\n"
        );
        assert_eq!(gateways_v4(&table), vec!["172.17.0.1".parse::<Ipv4Addr>().unwrap()]);
        let table = "\
fd000000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001     eth0
00000000000000000000000000000000 00 00000000000000000000000000000000 00 fd000000000000000000000000000001 00000400 00000002 00000000 00000003     eth0
00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200       lo
";
        assert_eq!(gateways_v6(table), vec!["fd00::1".parse::<Ipv6Addr>().unwrap()]);
        assert!(gateways_v4("garbage\n").is_empty() && gateways_v6("garbage\n").is_empty());
    }

    #[test]
    fn a_dhcpv6_address_takes_the_on_link_network_holding_it_on_its_interface() {
        let route = |network: &str, prefix: u8, interface: &str| OnLink {
            interface: interface.to_owned(),
            network: network.parse().unwrap(),
            prefix,
        };
        let routes = [route("2001:db8:1::", 64, "eth0"), route("2001:db8:2::", 64, "wg0"), route("fe80::", 64, "eth0")];
        let dhcp = "2001:db8:1::10".parse().unwrap();
        let held = |interface: &str| on_link_of(dhcp, 128, interface, &routes).map(|s| s.prefix);
        assert_eq!(held("eth0"), Some(64), "DHCPv6's /128 takes the router's /64");
        assert_eq!(held("wg0"), None, "a route on another interface never counts");
        assert_eq!(on_link_of(dhcp, 64, "eth0", &routes), None, "no wider than the address's own");
        assert_eq!(on_link_of("2001:db8:9::10".parse().unwrap(), 128, "eth0", &routes), None, "not its network");
        assert_eq!(on_link_of("fe80::10".parse().unwrap(), 128, "eth0", &routes), None, "link-local");
        assert_eq!(on_link_of(dhcp, 128, "eth0", &[route("2001:db8::", 56, "eth0")]), None, "wider than a LAN");
        // On the home's /56, the /64 the router advertises is still taken.
        let both = [route("2001:db8::", 56, "eth0"), route("2001:db8:1::", 64, "eth0")];
        assert_eq!(on_link_of(dhcp, 128, "eth0", &both).map(|s| s.prefix), Some(64));
    }

    #[test]
    fn public_addresses_are_outside() {
        for a in ["203.0.113.42", "8.8.8.8", "2001:4860::1", "::ffff:8.8.8.8"] {
            assert_eq!(network(ip(a), &home()), Network::Outside, "{a}");
        }
    }

    #[test]
    fn an_interfaces_network_is_no_wider_than_its_private_block_or_a_site() {
        let v4 = |a: &str, m: &str| subnet_v4(a.parse().unwrap(), prefix_v4(m.parse().unwrap())).map(|s| s.prefix);
        assert_eq!(v4("192.168.1.10", "255.255.255.0"), Some(24));
        assert_eq!(v4("10.1.2.3", "255.0.0.0"), Some(8));
        assert_eq!(v4("172.17.0.2", "255.240.0.0"), Some(12));
        assert_eq!(v4("172.17.0.2", "255.0.0.0"), Some(12), "no wider than 172.16.0.0/12");
        assert_eq!(v4("192.168.1.10", "255.254.0.0"), Some(16), "no wider than 192.168.0.0/16");
        assert_eq!(v4("10.1.2.3", "0.0.0.0"), Some(8), "no netmask");
        assert_eq!(v4("203.0.113.5", "255.255.255.0"), None, "public");
        let v6 = |a: &str, m: &str| subnet_v6(a.parse().unwrap(), prefix_v6(m.parse().unwrap())).map(|s| s.prefix);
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
