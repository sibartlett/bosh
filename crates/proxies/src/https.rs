//! Addresses that pages on HTTPS come from. Bosh speaks plain HTTP itself,
//! so whatever answered the page on HTTPS is at the connection's peer: a
//! proxy, whether or not it adds a forwarded header, and not a device
//! ([accounts.md](../../../specs/accounts.md#password-sign-in)). Only the
//! owner's password at home goes by it. When Bosh serves HTTPS itself, a
//! connection that came to it that way says nothing here.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// How long after the last such page an address still counts: long enough
/// that a proxy few use isn't forgotten between them, and not for good, as
/// a router may give the address to another device.
pub(crate) const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 3600);

/// How many addresses are kept: the latest.
const AT_MOST: usize = 256;

/// When a page on HTTPS last came from each address, in milliseconds since
/// 1970. Kept in memory: a restart starts it again.
#[derive(Default)]
pub(crate) struct HttpsPeers(Mutex<HashMap<IpAddr, i64>>);

impl HttpsPeers {
    pub(crate) fn note(&self, peer: IpAddr, now: i64) {
        let mut peers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if peers.len() >= AT_MOST
            && !peers.contains_key(&peer)
            && let Some(oldest) = peers.iter().min_by_key(|(_, at)| **at).map(|(ip, _)| *ip)
        {
            peers.remove(&oldest);
        }
        peers.insert(peer, now);
    }

    /// Whether one came from `peer` in the `time` before `now`.
    pub(crate) fn within(&self, peer: IpAddr, time: Duration, now: i64) -> bool {
        let peers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        peers.get(&peer).is_some_and(|at| now.saturating_sub(*at) < context::ms(time))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_addresses_are_kept_for_a_month() {
        let peers = HttpsPeers::default();
        let ip = |n: usize| IpAddr::from([10, 0, u8::try_from(n / 256).unwrap(), u8::try_from(n % 256).unwrap()]);
        peers.note(ip(0), 0);
        let (month, holds) = (context::ms(KEPT_FOR), |n, now| peers.within(ip(n), KEPT_FOR, now));
        assert!(holds(0, month - 1) && !holds(0, month) && !holds(1, 0));
        for n in 1..AT_MOST {
            peers.note(ip(n), 1);
        }
        // Seen again, it isn't the oldest, and makes room for no one.
        peers.note(ip(0), 2);
        assert!((0..AT_MOST).all(|n| holds(n, 2)));
        peers.note(ip(AT_MOST), 3);
        assert!(holds(0, 3) && holds(AT_MOST, 3));
        assert_eq!((0..=AT_MOST).filter(|n| holds(*n, 3)).count(), AT_MOST);
    }
}
