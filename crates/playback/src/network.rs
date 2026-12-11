//! The network's memory (playback.md#automatic): what a network carried,
//! per profile, device and network, so the next title in Automatic starts
//! there. The network is a keyed hash of the player's address (its /64 for
//! IPv6, whose addresses change within one), never the address; the key
//! is made at start and the memory kept in memory, so a restart forgets
//! both.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use uuid::Uuid;

/// A step's bitrate is kept this long.
pub const STEP_KEPT_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// Networks kept at most; the oldest goes first.
const NETWORKS_AT_MOST: usize = 4096;

/// Whether a player at `address` is at home before the server's networks
/// are known: a local network's address (private, link-local or
/// unique-local) or this computer's. Once the server sets places
/// ([`crate::Playback::set_places`]), home is [`places::Places::at_home`]:
/// this, or the server's own networks. A player through a proxy the owner
/// hasn't named, or a container's address translation, looks at home too;
/// through a named one, its own address counts (remote.md#named-proxies).
pub use places::network::local;

/// Whether a player at `address` is at home: by `places` when the server
/// set them, else by the local rule alone.
pub fn home(places: Option<&places::Places>, address: IpAddr) -> bool {
    places.map_or_else(|| local(address), |places| places.at_home(address))
}

/// Whether `address` stands for many clients rather than one: RFC 6666's
/// discard-only prefix (`100::/64`), which a named proxy's clients it gave
/// no address for are given (remote.md#named-proxies).
pub fn shared(address: IpAddr) -> bool {
    matches!(address, IpAddr::V6(v6) if v6.segments()[..4] == [0x100, 0, 0, 0])
}

/// One profile's device on one network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetworkId([u8; 32]);

/// What networks carried.
pub struct NetworkMemory {
    key: [u8; 32],
    kept: HashMap<NetworkId, (u32, Duration)>,
}

impl NetworkMemory {
    pub fn new(key: [u8; 32]) -> Self {
        Self { key, kept: HashMap::new() }
    }

    /// The network `address` is on, for `profile`'s `device`.
    pub fn id(&self, profile: Uuid, device: Uuid, address: IpAddr) -> NetworkId {
        let network = match address.to_canonical() {
            IpAddr::V4(v4) => v4.octets().to_vec(),
            IpAddr::V6(v6) => v6.octets()[..8].to_vec(),
        };
        let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key) else {
            return NetworkId([0; 32]);
        };
        for part in [profile.as_bytes().as_slice(), device.as_bytes(), &network] {
            mac.update(&u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
            mac.update(part);
        }
        NetworkId(mac.finalize().into_bytes().into())
    }

    /// What the network carried, kbps, and how long ago that was set.
    pub fn get(&self, now: Duration, id: NetworkId) -> Option<(u32, Duration)> {
        let (kbps, at) = self.kept.get(&id)?;
        let age = now.saturating_sub(*at);
        (age < STEP_KEPT_FOR).then_some((*kbps, age))
    }

    /// Keeps what the network carries, or forgets it (`None`).
    pub fn set(&mut self, now: Duration, id: NetworkId, kbps: Option<u32>) {
        match kbps {
            None => {
                self.kept.remove(&id);
            }
            Some(kbps) => {
                if self.kept.len() >= NETWORKS_AT_MOST && !self.kept.contains_key(&id) {
                    self.kept.retain(|_, (_, at)| now.saturating_sub(*at) < STEP_KEPT_FOR);
                    if self.kept.len() >= NETWORKS_AT_MOST
                        && let Some(oldest) = self.kept.iter().min_by_key(|(_, (_, at))| *at).map(|(id, _)| *id)
                    {
                        self.kept.remove(&oldest);
                    }
                }
                self.kept.insert(id, (kbps, now));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_proxys_unknown_clients_share_an_address_that_is_away() {
        let unknown: IpAddr = "100::".parse().unwrap();
        assert!(shared(unknown) && !local(unknown));
        assert!(!shared("2001:db8::1".parse().unwrap()) && !shared("192.0.2.1".parse().unwrap()));
    }

    #[test]
    fn a_network_is_its_address_or_its_64_for_each_profile_and_device() {
        let memory = NetworkMemory::new([7; 32]);
        let (sam, tv) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let home: IpAddr = "203.0.113.9".parse().unwrap();
        let mapped: IpAddr = "::ffff:203.0.113.9".parse().unwrap();
        assert_eq!(memory.id(sam, tv, home), memory.id(sam, tv, mapped));
        assert_ne!(memory.id(sam, tv, home), memory.id(sam, Uuid::from_u128(3), home));
        let a: IpAddr = "2001:db8:1:2::10".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:abcd::1".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::10".parse().unwrap();
        assert_eq!(memory.id(sam, tv, a), memory.id(sam, tv, b));
        assert_ne!(memory.id(sam, tv, a), memory.id(sam, tv, c));
        assert_ne!(NetworkMemory::new([8; 32]).id(sam, tv, home), memory.id(sam, tv, home), "keyed");
    }

    #[test]
    fn local_addresses_and_this_computer_are_home() {
        for at in [
            "192.168.1.20",
            "10.0.0.5",
            "172.20.1.1",
            "169.254.3.4",
            "127.0.0.1",
            "::1",
            "fd00::5",
            "fe80::1",
            "::ffff:192.168.1.20",
        ] {
            assert!(local(at.parse().unwrap()), "{at}");
        }
        for at in ["203.0.113.9", "198.51.100.7", "2001:db8::1", "::ffff:203.0.113.9"] {
            assert!(!local(at.parse().unwrap()), "{at}");
        }
    }

    #[test]
    fn a_step_is_kept_a_day() {
        let mut memory = NetworkMemory::new([7; 32]);
        let id = memory.id(Uuid::from_u128(1), Uuid::from_u128(2), "203.0.113.9".parse().unwrap());
        let hour = Duration::from_secs(3_600);
        memory.set(hour, id, Some(4_000));
        assert_eq!(memory.get(hour * 2, id), Some((4_000, hour)));
        assert_eq!(memory.get(hour * 25, id), None);
        memory.set(hour * 2, id, None);
        assert_eq!(memory.get(hour * 2, id), None);
    }
}
