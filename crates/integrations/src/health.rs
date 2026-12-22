//! Each connection's health, kept in one place, with every change sent to
//! whoever listens: the event stream, and the administrators' page
//! ([integrations.md](../../../specs/integrations.md#health)).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tokio::sync::broadcast;
use uuid::Uuid;

/// The reason a connection is degraded while its budget waits after a
/// "slow down".
pub const RATE_LIMITED: &str = "rate_limited";
/// The reason while the server's DNS isn't answering: not the
/// connection's own.
pub const DNS_DOWN: &str = "dns_down";

/// Why a connection isn't online: a stable key, and values to fill it in,
/// that the client words in its language (specs/integrations.md#health).
/// Never words, nor text from the outside service as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub key: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
}

impl Reason {
    pub fn new(key: impl Into<String>) -> Self {
        Self { key: key.into(), values: BTreeMap::new() }
    }

    pub fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.values.insert(name.into(), value.into());
        self
    }
}

/// How a connection is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Health {
    Online,
    /// It works, but not well: slow, rate limited, its account expiring
    /// soon.
    Degraded {
        reason: Reason,
    },
    /// It doesn't work, since `since` (milliseconds since 1970).
    Offline {
        reason: Reason,
        since: i64,
    },
}

impl Health {
    pub fn offline(reason: Reason) -> Self {
        // `since` is the board's to set: when it first saw it offline.
        Self::Offline { reason, since: 0 }
    }
}

/// A connection's health changed; `None` when the connection is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthChange {
    pub connection: Uuid,
    pub health: Option<Health>,
}

/// Every connection's health. Cheap to clone.
#[derive(Clone)]
pub struct HealthBoard {
    inner: Arc<Mutex<HashMap<Uuid, Health>>>,
    changes: broadcast::Sender<HealthChange>,
}

impl Default for HealthBoard {
    fn default() -> Self {
        Self::new()
    }
}

impl HealthBoard {
    pub fn new() -> Self {
        let (changes, _) = broadcast::channel(256);
        Self { inner: Arc::default(), changes }
    }

    /// Records `health` for `connection` at `now_ms`, and sends it on if it
    /// changed. An offline connection keeps the time it went offline, unless
    /// that was the server's DNS and this is the connection's own.
    pub fn set(&self, connection: Uuid, health: Health, now_ms: i64) {
        let mut map = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let previous = map.get(&connection);
        let health = match (health, previous) {
            (Health::Offline { reason, .. }, Some(Health::Offline { since, reason: before }))
                if before.key != DNS_DOWN || reason.key == DNS_DOWN =>
            {
                Health::Offline { reason, since: *since }
            }
            (Health::Offline { reason, .. }, _) => Health::Offline { reason, since: now_ms },
            (health, _) => health,
        };
        if previous == Some(&health) {
            return;
        }
        map.insert(connection, health.clone());
        drop(map);
        // No one listening is fine.
        let _ = self.changes.send(HealthChange { connection, health: Some(health) });
    }

    /// The connection's budget is waiting after a "slow down" (`Some`), or
    /// isn't any more (`None`): an online connection shows as degraded
    /// meanwhile. One offline, or degraded for another reason, stays so.
    pub fn rate_limited(&self, connection: Uuid, reason: Option<Reason>, now_ms: i64) {
        let current = self.get(connection);
        let limited = |h: &Health| matches!(h, Health::Degraded { reason } if reason.key == RATE_LIMITED);
        match (current, reason) {
            (Some(Health::Online), Some(reason)) => self.set(connection, Health::Degraded { reason }, now_ms),
            (Some(h), None) if limited(&h) => self.set(connection, Health::Online, now_ms),
            _ => {}
        }
    }

    pub fn get(&self, connection: Uuid) -> Option<Health> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).get(&connection).cloned()
    }

    /// A connection is gone: it has no health.
    pub fn remove(&self, connection: Uuid) {
        let removed = self.inner.lock().unwrap_or_else(PoisonError::into_inner).remove(&connection);
        if removed.is_some() {
            let _ = self.changes.send(HealthChange { connection, health: None });
        }
    }

    pub fn all(&self) -> HashMap<Uuid, Health> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn changes(&self) -> broadcast::Receiver<HealthChange> {
        self.changes.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_are_sent_and_offline_keeps_its_start() {
        let board = HealthBoard::new();
        let mut changes = board.changes();
        let id = Uuid::from_u128(1);
        board.set(id, Health::Online, 1);
        board.set(id, Health::Online, 2);
        board.set(id, Health::offline(Reason::new("unreachable")), 3);
        board.set(id, Health::offline(Reason::new("unreachable")), 4);
        board.set(id, Health::offline(Reason::new("refused")), 5);

        assert_eq!(changes.try_recv().unwrap().health, Some(Health::Online));
        let since = |c: HealthChange| match c.health {
            Some(Health::Offline { since, .. }) => since,
            other => panic!("{other:?}"),
        };
        assert_eq!(since(changes.try_recv().unwrap()), 3);
        assert_eq!(since(changes.try_recv().unwrap()), 3, "a new reason, the same outage");
        assert!(changes.try_recv().is_err());

        board.remove(id);
        assert_eq!(changes.try_recv().unwrap().health, None, "gone");
        board.remove(id);
        assert!(changes.try_recv().is_err(), "once");
    }

    #[test]
    fn a_connection_down_after_the_servers_dns_starts_its_own_outage() {
        let board = HealthBoard::new();
        let id = Uuid::from_u128(1);
        for (reason, at, since) in
            [("cant_connect", 1, 1), (DNS_DOWN, 2, 1), (DNS_DOWN, 3, 1), ("cant_connect", 4, 4), ("cant_connect", 5, 4)]
        {
            board.set(id, Health::offline(Reason::new(reason)), at);
            assert_eq!(board.get(id), Some(Health::Offline { reason: Reason::new(reason), since }), "{at}");
        }
    }

    #[test]
    fn a_rate_limit_degrades_only_an_online_connection() {
        let board = HealthBoard::new();
        let id = Uuid::from_u128(1);
        let limited = || Some(Reason::new(RATE_LIMITED));
        board.rate_limited(id, limited(), 1);
        assert_eq!(board.get(id), None, "not open yet");
        board.set(id, Health::Online, 1);
        board.rate_limited(id, limited(), 2);
        assert!(matches!(board.get(id), Some(Health::Degraded { .. })));
        board.rate_limited(id, None, 3);
        assert_eq!(board.get(id), Some(Health::Online));
        board.set(id, Health::offline(Reason::new("unreachable")), 4);
        board.rate_limited(id, limited(), 5);
        board.rate_limited(id, None, 6);
        assert!(matches!(board.get(id), Some(Health::Offline { .. })), "offline stays offline");
    }

    #[test]
    fn health_reads_as_a_tagged_object() {
        let health = Health::Degraded { reason: Reason::new("rate_limited").with("seconds", "30") };
        let json = serde_json::to_value(&health).unwrap();
        assert_eq!(json["state"], "degraded");
        assert_eq!(json["reason"]["key"], "rate_limited");
        assert_eq!(json["reason"]["values"]["seconds"], "30");
    }
}
