//! Addresses that pages on HTTPS come from. Bosh speaks plain HTTP itself,
//! so whatever answered the page on HTTPS is at the connection's peer: a
//! proxy, whether or not it adds a forwarded header, and not a device
//! ([accounts.md](../../../specs/accounts.md#password-sign-in)). Only the
//! owner's password at home goes by it. When Bosh serves HTTPS itself, a
//! connection that came to it that way says nothing here.
//!
//! What counts is in memory: a page counts at once, and no request waits for
//! the database or reads it. It's written from there for the next start,
//! seldom: when an address is new, and when its time has moved by an hour.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use db::Db;

use crate::store::{self, StoreError};

/// How long after the last such page an address still counts: long enough
/// that a proxy few use isn't forgotten between them, and not for good, as
/// a router may give the address to another device.
pub(crate) const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 3600);

/// How many addresses are kept: the latest.
const AT_MOST: usize = 256;

/// How far an address's time moves before it's written again. And how long
/// the clock stays behind a time before it's taken to be right.
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub(crate) struct HttpsPeers {
    peers: Mutex<Peers>,
    /// Where they're kept for the next start, once [`HttpsPeers::remember`]
    /// says.
    db: OnceLock<Db>,
    /// Whether [`HttpsPeers::keep`] was asked for and hasn't begun.
    asked: AtomicBool,
    /// Held while they're read or written: one at a time, the latest last.
    keeping: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Peers {
    of: HashMap<IpAddr, Seen>,
    /// Whether those from before this start couldn't be read yet.
    unread: bool,
    /// Whether something is to be written.
    changed: bool,
    /// Since when a time has been ahead of the clock.
    ahead: Option<i64>,
}

/// When a page on HTTPS last came from an address, in milliseconds since
/// 1970.
#[derive(Clone, Copy)]
struct Seen {
    at: i64,
    /// The time last written, or given to be.
    kept: i64,
}

impl Peers {
    /// Only the latest `most`.
    fn trim_to(&mut self, most: usize) {
        while self.of.len() > most
            && let Some(oldest) = self.of.iter().min_by_key(|(_, seen)| seen.at).map(|(ip, _)| *ip)
        {
            self.of.remove(&oldest);
            self.changed = true;
        }
    }

    /// Takes out those too old to count. A time ahead of the clock (since
    /// set back) counts as now; once the clock has stood behind it for an
    /// hour it's made now, so it ends like any other. Not at once: a
    /// computer that starts with no clock of its own is behind until it has
    /// asked the network.
    fn tidy(&mut self, now: i64) {
        let before = self.of.len();
        self.of.retain(|_, seen| counts(seen.at, KEPT_FOR, now));
        self.changed |= self.of.len() != before;
        if self.of.values().all(|seen| seen.at <= now) {
            self.ahead = None;
            return;
        }
        let since = *self.ahead.get_or_insert(now);
        if since > now {
            self.ahead = Some(now);
        } else if now - since >= context::ms(HOUR) {
            for seen in self.of.values_mut().filter(|seen| seen.at > now) {
                seen.at = now;
            }
            self.changed = true;
            self.ahead = None;
        }
    }
}

/// Whether `at` is in the `time` before `now`, or ahead of it.
fn counts(at: i64, time: Duration, now: i64) -> bool {
    now.saturating_sub(at) < context::ms(time)
}

impl HttpsPeers {
    fn peers(&self) -> MutexGuard<'_, Peers> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that one came from `peer`. Whether [`HttpsPeers::keep`] is to
    /// be called, which it isn't while it's already asked for.
    pub(crate) fn note(&self, peer: IpAddr, now: i64) -> bool {
        let mut peers = self.peers();
        if let Some(seen) = peers.of.get_mut(&peer) {
            seen.at = now;
            if now.abs_diff(seen.kept) < context::ms(HOUR).unsigned_abs() {
                return false;
            }
            seen.kept = now;
        } else {
            // Room first, so this one isn't what goes when others' times are
            // ahead of the clock.
            peers.trim_to(AT_MOST - 1);
            peers.of.insert(peer, Seen { at: now, kept: now });
        }
        peers.changed = true;
        self.db.get().is_some() && !self.asked.swap(true, Ordering::Relaxed)
    }

    /// Whether one came from `peer` in the `time` before `now`: taken to be
    /// so until those from before this start have been read.
    pub(crate) fn within(&self, peer: IpAddr, time: Duration, now: i64) -> bool {
        let peers = self.peers();
        peers.unread || peers.of.get(&peer).is_some_and(|seen| counts(seen.at, time, now))
    }

    /// Reads those `db` has from before this start, and keeps them there
    /// from now on. If they can't be read, each [`HttpsPeers::keep`] tries
    /// again.
    pub(crate) async fn remember(&self, db: Db, now: i64) -> Result<(), StoreError> {
        if self.db.set(db).is_ok() {
            self.peers().unread = true;
        }
        self.keep(now).await
    }

    /// Clears those too old to count, and writes what's changed.
    pub(crate) async fn keep(&self, now: i64) -> Result<(), StoreError> {
        let Some(db) = self.db.get() else { return Ok(()) };
        let _one = self.keeping.lock().await;
        self.asked.store(false, Ordering::Relaxed);
        if self.peers().unread {
            let before = store::https(db).await?;
            let mut peers = self.peers();
            for (ip, at) in before {
                // One noted since is later.
                peers.of.entry(ip).or_insert(Seen { at, kept: at });
            }
            peers.trim_to(AT_MOST);
            peers.unread = false;
        }
        let kept = {
            let mut peers = self.peers();
            peers.tidy(now);
            if !peers.changed {
                return Ok(());
            }
            peers.changed = false;
            for seen in peers.of.values_mut() {
                seen.kept = seen.at;
            }
            peers.of.iter().map(|(ip, seen)| (*ip, seen.at)).collect()
        };
        let written = store::keep_https(db, &kept).await;
        if written.is_err() {
            self.peers().changed = true;
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_addresses_are_kept_for_a_month() {
        let peers = HttpsPeers::default();
        let ip = |n: usize| IpAddr::from([10, 0, u8::try_from(n / 256).unwrap(), u8::try_from(n % 256).unwrap()]);
        assert!(!peers.note(ip(0), 0), "nowhere to keep it");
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
