//! Counting attempts in a sliding window, in memory: sign-in failures and
//! setup codes ([accounts.md](../../../specs/accounts.md#passwords)). A
//! restart forgets them, as it makes a new setup code.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::time::Duration;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
