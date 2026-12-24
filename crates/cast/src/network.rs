//! Whether devices can reach the server (casting.md#network): they fetch
//! the stream themselves, so the server must listen on an address of their
//! network. The address a device gets is the server's own on the way to it,
//! on the port it listens on.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

/// Where the server listens.
#[derive(Debug, Clone, Copy)]
pub struct Listening {
    pub address: SocketAddr,
    /// Devices on this computer are taken as reachable: tests' fake devices.
    pub loopback: bool,
}

impl Listening {
    /// Whether a device on the network may reach the server at all: not
    /// while it listens only on this computer (behind a reverse proxy).
    pub fn reachable(&self) -> bool {
        self.loopback || !self.address.ip().is_loopback()
    }

    /// The address the device at `device` fetches from: `http://` and the
    /// server's address on the way to it. `None` when it listens on another
    /// address than that one, or only on this computer.
    pub fn base_url(&self, device: SocketAddr) -> Option<String> {
        if !self.reachable() {
            return None;
        }
        let ip = toward(device)?;
        let listened = self.address.ip();
        // Listening on every address of one family: `0.0.0.0` takes no
        // IPv6 device, while `[::]` takes IPv4 ones too where the system
        // lets it (most do).
        let every = listened.is_unspecified() && (listened.is_ipv6() || ip.is_ipv4());
        if !(every || listened == ip) {
            return None;
        }
        if ip.is_loopback() && !self.loopback {
            return None;
        }
        Some(format!("http://{}", SocketAddr::new(ip, self.address.port())))
    }

    /// The address a service at `service` (Radarr, Sonarr) calls the server
    /// at, as [`Self::base_url`] gives devices: only for one on this
    /// computer, its local network or a shared one (Tailscale's 100.64.0.0/10).
    /// None at an address in a container's bridge network (the `home`'s
    /// [`places::Home::reached_at`]), which changes when the container is
    /// made again, and from elsewhere the host's port is called, which the
    /// server can't know. A service at this computer's own address may be in
    /// a container whose port is published here, where that address is the
    /// container's own: it's given the server's address on its network (on
    /// the way to a documentation address, which nothing answers: no packet
    /// is sent, only the route is looked up), which this computer's programs
    /// reach too. Only a server listening on this computer alone is given
    /// this computer's address.
    pub fn toward_service(&self, service: SocketAddr, home: &places::Home) -> Option<String> {
        let ip = service.ip();
        let shared =
            |ip: IpAddr| matches!(ip, IpAddr::V4(v4) if v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64);
        // This computer's own address, or the shared network's where it's on it.
        let from = || toward(service);
        let base_url = |to| self.base_url(to).filter(|_| toward(to).is_some_and(|ip| home.reached_at(ip)));
        if !(local(ip, true) || from().is_some_and(|from| from == ip || (shared(ip) && shared(from)))) {
            return None;
        }
        if service.ip().is_loopback() {
            let network = match service {
                SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::new(192, 0, 2, 1), 9)),
                SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1), 9)),
            };
            if self.base_url(network).is_some() {
                // The way out may be the bridge's, beside an address at home.
                let others = home.own.iter().filter(|own| own.is_ipv4() == ip.is_ipv4());
                return base_url(network).or_else(|| others.map(|own| (*own, 9).into()).find_map(base_url));
            }
        }
        base_url(service)
    }
}

/// This computer's address on the way to `device`: a UDP socket connected
/// to it sends nothing, but takes the address the route gives.
fn toward(device: SocketAddr) -> Option<IpAddr> {
    let any: SocketAddr = match device {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = UdpSocket::bind(any).ok()?;
    socket.connect(device).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Whether an address is one of a local network, where a device may be
/// added by address: private, link-local, or unique-local. `loopback`
/// takes this computer's too (tests).
pub fn local(ip: IpAddr, loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || (loopback && v4.is_loopback()),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 || (loopback && v6.is_loopback())
        }
    }
}

/// Whether the server runs in Docker (or Podman) on a bridge network alone,
/// where mDNS doesn't reach the home network, nor devices the server: as
/// places tells it ([`places::Home::cut_off`], ops.md#places-for-addresses).
pub fn docker_bridge() -> bool {
    places::Home::of_this_computer().cut_off
}

/// This computer's IPv4 addresses, but loopback.
pub fn own_v4() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_on_this_computer_alone_is_unreachable() {
        let only_here = Listening { address: "127.0.0.1:8096".parse().unwrap(), loopback: false };
        assert!(!only_here.reachable());
        assert_eq!(only_here.base_url("127.0.0.1:8009".parse().unwrap()), None);
        let everywhere = Listening { address: "0.0.0.0:8096".parse().unwrap(), loopback: false };
        assert!(everywhere.reachable());
        // A device on this computer is no device on the network.
        assert_eq!(everywhere.base_url("127.0.0.1:8009".parse().unwrap()), None);
        let tests = Listening { address: "127.0.0.1:8096".parse().unwrap(), loopback: true };
        assert_eq!(tests.base_url("127.0.0.1:8009".parse().unwrap()).as_deref(), Some("http://127.0.0.1:8096"));
    }

    #[test]
    fn services_call_the_server_only_from_this_computer_or_its_network() {
        let home = places::Home::default();
        let here = "127.0.0.1:7878".parse().unwrap();
        let tests = Listening { address: "127.0.0.1:2674".parse().unwrap(), loopback: true };
        assert_eq!(tests.toward_service(here, &home).as_deref(), Some("http://127.0.0.1:2674"));
        let only_here = Listening { address: "127.0.0.1:2674".parse().unwrap(), loopback: false };
        assert_eq!(only_here.toward_service(here, &home), None);
        // A seedbox's Radarr can't reach this network's address.
        let everywhere = Listening { address: "0.0.0.0:2674".parse().unwrap(), loopback: true };
        assert_eq!(everywhere.toward_service("93.184.216.34:7878".parse().unwrap(), &home), None);
        // Tailscale's addresses are a network of their own: given where this
        // computer is on it.
        let tailscale: SocketAddr = "100.101.102.103:7878".parse().unwrap();
        let on_it = toward(tailscale).is_some_and(|from| matches!(from, IpAddr::V4(v4) if v4.octets()[0] == 100));
        let given = everywhere.toward_service(tailscale, &home);
        assert_eq!(given.is_some(), on_it && everywhere.base_url(tailscale).is_some());
        // In a bridge network, the server's address there changes.
        let bridge = places::Home { cut_off: true, ..places::Home::default() };
        assert_eq!(everywhere.toward_service("172.18.0.4:7878".parse().unwrap(), &bridge), None);
        assert_eq!(everywhere.toward_service(here, &bridge), None);
        // On the home network too: only the address on the bridge isn't given.
        let both = places::Home { behind: vec!["127.0.0.1".parse().unwrap()], ..places::Home::default() };
        assert_eq!(tests.toward_service(here, &home).as_deref(), Some("http://127.0.0.1:2674"));
        assert_eq!(tests.toward_service(here, &both), None);
    }

    #[test]
    fn a_device_of_the_other_family_gets_no_address_where_nothing_listens() {
        let v4 = Listening { address: "0.0.0.0:8096".parse().unwrap(), loopback: true };
        assert_eq!(v4.base_url("[::1]:7000".parse().unwrap()), None);
        let v6 = Listening { address: "[::]:8096".parse().unwrap(), loopback: true };
        assert_eq!(v6.base_url("127.0.0.1:8009".parse().unwrap()).as_deref(), Some("http://127.0.0.1:8096"));
    }

    #[test]
    fn devices_are_added_only_at_local_addresses() {
        for ip in ["192.168.1.20", "10.0.0.5", "172.16.4.1", "169.254.3.3", "fd00::1", "fe80::1"] {
            assert!(local(ip.parse().unwrap(), false), "{ip}");
        }
        for ip in ["8.8.8.8", "127.0.0.1", "::1", "2001:db8::1", "0.0.0.0", "224.0.0.251"] {
            assert!(!local(ip.parse().unwrap(), false), "{ip}");
        }
        assert!(local("127.0.0.1".parse().unwrap(), true));
    }
}
