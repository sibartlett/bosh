//! Counting attempts in a sliding window, in memory: sign-in failures and
//! setup codes ([accounts.md](../../../specs/accounts.md#passwords)). A
//! restart forgets them, as it makes a new setup code.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

/// What an address's starts are limited by: an IPv4 address, a public
/// IPv6 address's /64 (one home's, which it may rotate through), or a
/// local IPv6 address whole (a tailnet's share one prefix). None when it
/// isn't the client's own: unknown, or this computer (a proxy or tunnel
/// the server isn't told of); everyone then shares a larger limit.
pub(crate) fn address_key(address: Option<IpAddr>) -> Option<IpAddr> {
    let address = address?.to_canonical();
    (!address.is_loopback()).then(|| addresses::client_network(address))
}

/// A unique local (fc00::/7, a tailnet's) or link-local IPv6 address.
fn is_local(v6: Ipv6Addr) -> bool {
    addresses::unique_local(v6) || addresses::link_local_v6(v6)
}

/// Which entry a full table pushes out, so that a flood pushes out its own
/// first: the oldest (`age`, which grows with time) of the entries from
/// the network the most came from (`from`, an [`address_key`], a public
/// IPv6 one taken by its /48, a site's, so a flood from one site's many
/// /64s is one network; a local one stays whole, as each tailnet device
/// is its own); between as many, the oldest of all, as a full table
/// dropped before. A flood of one entry from each of many networks still
/// pushes out what was waiting, as it did.
pub(crate) fn fairest_to_drop<'a, K: Clone + 'a, V: 'a, A: Ord + Copy>(
    entries: impl Iterator<Item = (&'a K, &'a V)> + Clone,
    from: impl Fn(&V) -> Option<IpAddr>,
    age: impl Fn(&V) -> A,
) -> Option<K> {
    let network = |v: &V| match from(v) {
        Some(IpAddr::V6(v6)) if !is_local(v6) => {
            Some(IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 80) - 1))))
        }
        other => other,
    };
    let mut groups: HashMap<Option<IpAddr>, (usize, std::cmp::Reverse<A>)> = HashMap::new();
    for (_, v) in entries.clone() {
        let group = groups.entry(network(v)).or_insert((0, std::cmp::Reverse(age(v))));
        group.0 += 1;
        group.1 = group.1.max(std::cmp::Reverse(age(v)));
    }
    let most = groups.into_iter().max_by_key(|(_, group)| *group)?.0;
    entries.filter(|(_, v)| network(v) == most).min_by_key(|(_, v)| age(v)).map(|(k, _)| k.clone())
}

/// A limit by [`address_key`], with a larger one everyone the server can't
/// tell apart shares.
#[derive(Debug)]
pub(crate) struct AddressWindow {
    by_address: Window<IpAddr>,
    shared: Window<()>,
}

impl AddressWindow {
    pub fn new(window: Duration, from_an_address: usize, shared: usize) -> Self {
        Self { by_address: Window::new(window, from_an_address), shared: Window::new(window, shared) }
    }

    pub fn wait(&mut self, from: Option<IpAddr>, now: Duration) -> Option<Duration> {
        match from {
            Some(key) => self.by_address.wait(&key, now),
            None => self.shared.wait(&(), now),
        }
    }

    pub fn count(&mut self, from: Option<IpAddr>, now: Duration) {
        match from {
            Some(key) => self.by_address.count(key, now),
            None => self.shared.count((), now),
        }
    }

    pub fn uncount(&mut self, from: Option<IpAddr>, at: Duration) {
        match from {
            Some(key) => self.by_address.uncount(&key, at),
            None => self.shared.uncount(&(), at),
        }
    }
}

/// Keys kept at most: a bound on memory, whatever comes.
const KEYS_AT_MOST: usize = 65_536;

/// Attempts by key, each counted for `window`.
#[derive(Debug)]
pub(crate) struct Window<K> {
    window: Duration,
    allowed: usize,
    seen: HashMap<K, VecDeque<Duration>>,
}

impl<K: Hash + Eq + Clone> Window<K> {
    pub fn new(window: Duration, allowed: usize) -> Self {
        Self { window, allowed, seen: HashMap::new() }
    }

    fn sweep(&mut self, now: Duration) {
        let window = self.window;
        self.seen.retain(|_, times| {
            while times.front().is_some_and(|&t| now.saturating_sub(t) >= window) {
                times.pop_front();
            }
            !times.is_empty()
        });
    }

    /// How long until `key` may try again, if it can't now.
    pub fn wait(&mut self, key: &K, now: Duration) -> Option<Duration> {
        let window = self.window;
        let times = self.seen.get_mut(key)?;
        while times.front().is_some_and(|&t| now.saturating_sub(t) >= window) {
            times.pop_front();
        }
        if times.len() < self.allowed {
            return None;
        }
        let oldest = times.front().copied().unwrap_or(now);
        Some((oldest + window).saturating_sub(now).max(Duration::from_secs(1)))
    }

    /// Count a completed failure. Only the one filling the window alerts.
    pub fn reached(&mut self, key: K, now: Duration) -> bool {
        if self.wait(&key, now).is_some() {
            return false;
        }
        self.count(key.clone(), now);
        self.wait(&key, now).is_some()
    }

    /// Counts an attempt by `key`.
    pub fn count(&mut self, key: K, now: Duration) {
        if self.seen.len() >= KEYS_AT_MOST && !self.seen.contains_key(&key) {
            self.sweep(now);
            // Still full of keys within the window: the one whose last try
            // is oldest goes, so memory stays bounded whatever comes.
            if self.seen.len() >= KEYS_AT_MOST {
                let stalest = self.seen.iter().min_by_key(|(_, times)| times.back().copied()).map(|(k, _)| k.clone());
                if let Some(stalest) = stalest {
                    self.seen.remove(&stalest);
                }
            }
        }
        self.seen.entry(key).or_default().push_back(now);
    }

    /// Takes back one attempt `key` made at `at`: it didn't count after
    /// all.
    pub fn uncount(&mut self, key: &K, at: Duration) {
        if let Some(times) = self.seen.get_mut(key) {
            if let Some(i) = times.iter().rposition(|&t| t == at) {
                times.remove(i);
            }
            if times.is_empty() {
                self.seen.remove(key);
            }
        }
    }

    /// `key` did it right: its count starts again.
    pub fn forget(&mut self, key: &K) {
        self.seen.remove(key);
    }
}

/// Attempts by key, each counted for a short window, where using them up
/// locks the key out for longer: wrong Quick Connect codes
/// (jellyfin.md#quick-connect), 10 in a minute locking for 10 minutes.
#[derive(Debug)]
pub(crate) struct Lockout<K> {
    window: Window<K>,
    locked_for: Duration,
    /// Until when each locked key waits.
    locked: HashMap<K, Duration>,
}

impl<K: Hash + Eq + Clone> Lockout<K> {
    pub fn new(window: Duration, allowed: usize, locked_for: Duration) -> Self {
        Self { window: Window::new(window, allowed), locked_for, locked: HashMap::new() }
    }

    /// How long until `key` may try again, if it can't now: locked out, or
    /// with its attempts in flight all used.
    pub fn wait(&mut self, key: &K, now: Duration) -> Option<Duration> {
        if let Some(&until) = self.locked.get(key) {
            if until > now {
                return Some((until - now).max(Duration::from_secs(1)));
            }
            self.locked.remove(key);
        }
        self.window.wait(key, now)
    }

    /// Counts an attempt by `key`, before it's checked.
    pub fn count(&mut self, key: K, now: Duration) {
        self.window.count(key, now);
    }

    /// Takes back one attempt `key` made at `at`.
    pub fn uncount(&mut self, key: &K, at: Duration) {
        self.window.uncount(key, at);
    }

    /// An attempt `key` made at `at` was wrong: with the window's attempts
    /// used up, the key is locked out from then.
    pub fn wrong(&mut self, key: &K, at: Duration) {
        if self.window.wait(key, at).is_none() {
            return;
        }
        if self.locked.len() >= KEYS_AT_MOST {
            self.locked.retain(|_, until| *until > at);
            if self.locked.len() >= KEYS_AT_MOST {
                let soonest = self.locked.iter().min_by_key(|(_, until)| **until).map(|(k, _)| k.clone());
                if let Some(soonest) = soonest {
                    self.locked.remove(&soonest);
                }
            }
        }
        self.locked.insert(key.clone(), at + self.locked_for);
        self.window.forget(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_table_drops_from_the_network_most_came_from_then_the_oldest() {
        let entries: Vec<(u32, (&str, u32))> =
            vec![(1, ("192.0.2.1", 1)), (2, ("192.0.2.2", 5)), (3, ("192.0.2.2", 6)), (4, ("192.0.2.3", 9))];
        let drop = |entries: &[(u32, (&str, u32))]| {
            fairest_to_drop(entries.iter().map(|(k, v)| (k, v)), |v| Some(v.0.parse().unwrap()), |v| v.1)
        };
        assert_eq!(drop(&entries), Some(2), "the oldest of the most");
        // One each: the oldest goes, as a full table always dropped.
        assert_eq!(drop(&[entries[0], entries[3]]), Some(1));
        // A site's /64s are one network: its flood goes before someone's.
        let flood: Vec<(u32, (String, u32))> =
            (0..3).map(|n| (10 + n, (format!("2001:db8:1:{n}::1"), 5 + n))).collect();
        let mut all: Vec<(u32, (&str, u32))> = flood.iter().map(|(k, (a, t))| (*k, (a.as_str(), *t))).collect();
        all.push((1, ("192.0.2.1", 1)));
        all.push((2, ("2001:db8:2::1", 2)));
        assert_eq!(drop(&all), Some(10));
        // Tailnet devices share a /48 but are each their own.
        let tailnet = [(20, ("fd7a:115c:a1e0::1", 1)), (21, ("fd7a:115c:a1e0::2", 2)), (22, ("192.0.2.9", 3))];
        assert_eq!(drop(&tailnet), Some(20), "a tie: the oldest");
    }

    #[test]
    fn a_key_waits_once_it_has_used_its_attempts() {
        let mut window = Window::new(Duration::from_secs(900), 2);
        let t = Duration::from_secs(1000);
        window.count("a", t);
        assert_eq!(window.wait(&"a", t), None);
        window.count("a", t + Duration::from_secs(100));
        assert_eq!(window.wait(&"a", t + Duration::from_secs(100)), Some(Duration::from_secs(800)));
        assert_eq!(window.wait(&"b", t), None, "another key isn't held back");
        assert_eq!(window.wait(&"a", t + Duration::from_secs(900)), None, "the first one has gone");
        window.forget(&"a");
        assert!(window.seen.is_empty());
    }

    #[test]
    fn an_attempt_can_be_taken_back() {
        let mut window = Window::new(Duration::from_secs(900), 1);
        let t = Duration::from_secs(5);
        window.count("a", t);
        assert!(window.wait(&"a", t).is_some());
        window.uncount(&"a", t);
        assert_eq!(window.wait(&"a", t), None);
    }

    #[test]
    fn keys_stay_bounded() {
        let mut window = Window::new(Duration::from_secs(900), 5);
        for n in 0..KEYS_AT_MOST + 10 {
            window.count(n, Duration::from_secs(1) + Duration::from_millis(n as u64));
        }
        assert_eq!(window.seen.len(), KEYS_AT_MOST);
        assert!(!window.seen.contains_key(&0), "the stalest went");
    }

    #[test]
    fn using_up_the_attempts_locks_out_for_longer() {
        let mut lockout = Lockout::new(Duration::from_secs(60), 2, Duration::from_secs(600));
        let t = Duration::from_secs(1000);
        lockout.count("a", t);
        lockout.wrong(&"a", t);
        assert_eq!(lockout.wait(&"a", t), None, "one wrong attempt isn't enough");
        lockout.count("a", t + Duration::from_secs(10));
        lockout.wrong(&"a", t + Duration::from_secs(10));
        assert_eq!(lockout.wait(&"a", t + Duration::from_secs(10)), Some(Duration::from_secs(600)));
        assert_eq!(lockout.wait(&"a", t + Duration::from_secs(70)), Some(Duration::from_secs(540)), "past the window");
        assert_eq!(lockout.wait(&"b", t), None);
        assert_eq!(lockout.wait(&"a", t + Duration::from_secs(610)), None, "then it's over");
        lockout.count("a", t + Duration::from_secs(611));
        lockout.uncount(&"a", t + Duration::from_secs(611));
        lockout.wrong(&"a", t + Duration::from_secs(612));
        assert_eq!(lockout.wait(&"a", t + Duration::from_secs(612)), None, "a right one isn't counted");
    }
}
