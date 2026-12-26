//! What the rules in `connections` are given: how many connections a
//! provider has (set by hand, or as it says when asked), and who holds
//! each now.

use std::sync::Arc;

use uuid::Uuid;

use super::connections::{Holder, InUse};
use super::feeds::FeedRow;
use super::starting::Own;
use super::tuner::Tuner;
use super::{Inner, KnownLimit, State, Tuning};
use crate::{ConnectionHolder, ConnectionUse};

/// The tuners holding a provider's connections, and who holds each.
pub(super) type Holding = Vec<(Arc<Tuner>, InUse)>;

impl Tuning {
    /// A provider's connections: `set` by hand (its `connection_limit`),
    /// else its own where it says, else 1.
    pub async fn limit(&self, provider: Uuid, set: Option<i64>) -> u32 {
        self.0.provider_limit(provider, set).await
    }

    /// Each provider's own limit, where it says, and its connections in
    /// use now, with who holds each, filled into `providers`. The limit is
    /// the one last asked, never waited on: one not yet known, or due
    /// again, is asked in the background, and null until it's known.
    pub fn fill(&self, providers: &mut [crate::ProviderView]) {
        for provider in providers {
            provider.own_limit = self.0.known_limit(provider.id).map(i64::from);
            provider.in_use = self.in_use(provider.id);
        }
    }

    /// A provider's connections in use now, and who holds each: its
    /// tuners', by channel, and a background retry's last.
    pub fn in_use(&self, provider: Uuid) -> Vec<ConnectionUse> {
        let state = self.0.state();
        let mut tuners: Vec<&Arc<Tuner>> = state.tuners.values().filter(|t| t.holds(provider)).collect();
        tuners.sort_by(|a, b| (&a.channel.name, a.id).cmp(&(&b.channel.name, b.id)));
        let mut out: Vec<ConnectionUse> = tuners
            .into_iter()
            .map(|t| {
                // Each profile once, by its id: two may share a name. One
                // whose channel is still starting holds it too.
                let mut watching: Vec<(&str, Uuid)> = Vec::new();
                for viewer in state.viewers_on(t.id) {
                    if !watching.iter().any(|(_, p)| *p == viewer.profile) {
                        watching.push((&viewer.name, viewer.profile));
                    }
                }
                watching.sort_unstable();
                let viewers: Vec<String> = watching.into_iter().map(|(name, _)| name.to_owned()).collect();
                let holder = if state.records(t.id) {
                    ConnectionHolder::Recording
                } else if !viewers.is_empty() {
                    ConnectionHolder::Viewers
                } else {
                    ConnectionHolder::Idle
                };
                ConnectionUse { channel: Some(t.channel.name.clone()), holder, viewers }
            })
            .collect();
        if state.retrying == Some(provider) {
            out.push(ConnectionUse { channel: None, holder: ConnectionHolder::Retry, viewers: Vec::new() });
        }
        out
    }
}

/// A provider's limit asked in the background, while this is held.
struct Asking<'a>(&'a Inner, Uuid);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.state().asking.remove(&self.1);
    }
}

/// A provider's limit asked, while this is held: its own hold of the ask
/// let go under the state's lock, the provider's entry goes when no one
/// else holds it.
struct AskGone<'a>(&'a Inner, Uuid, Option<Arc<tokio::sync::Mutex<()>>>);

impl Drop for AskGone<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        drop(self.2.take());
        if state.asked.get(&self.1).is_some_and(|a| Arc::strong_count(a) == 1) {
            state.asked.remove(&self.1);
        }
    }
}

impl Inner {
    /// The limit of a provider's connections: set by hand, else what it
    /// says, else one; kept a while.
    pub(super) async fn limit_of(self: &Arc<Self>, feed: &FeedRow) -> u32 {
        self.provider_limit(feed.provider, feed.limit).await
    }

    /// A provider's connections: `set` by hand, else its own where it
    /// says, else 1. While its last ask failed, the limit it gave before
    /// (else 1) is used at once, and it's asked again in the background
    /// ([`Tuning::sweep`]): a tune doesn't wait on a provider that isn't
    /// answering.
    async fn provider_limit(self: &Arc<Self>, provider_id: Uuid, set: Option<i64>) -> u32 {
        if let Some(limit) = set.filter(|l| *l > 0) {
            return u32::try_from(limit).unwrap_or(u32::MAX);
        }
        let failed = self.state().limits.get(&provider_id).is_some_and(|known| known.failed);
        let limit = if failed { self.known_limit(provider_id) } else { self.own_limit(provider_id).await };
        limit.unwrap_or(1).max(1)
    }

    /// A provider's own limit as last asked, without asking: asked in the
    /// background when it isn't known or is due again.
    pub(super) fn known_limit(self: &Arc<Self>, provider_id: Uuid) -> Option<u32> {
        let now = self.now();
        let cached = {
            let mut state = self.state();
            let cached = state.limits.get(&provider_id).copied();
            let due = cached.is_none_or(|known| now >= known.due);
            // One ask at a time: a slow provider isn't asked again meanwhile.
            if due && state.asking.insert(provider_id) {
                let inner = self.clone();
                tokio::spawn(async move {
                    // Let go however the ask ends.
                    let _asking = Asking(&inner, provider_id);
                    inner.own_limit(provider_id).await;
                });
            }
            cached
        };
        cached.and_then(|known| known.limit)
    }

    /// A provider's own limit, where it says: asked at most once a
    /// [`super::Timings::limit_for`]. While it can't be asked, the last it said is
    /// kept (`None` if it never said), and it's asked again a
    /// [`super::Timings::limit_retry`] on.
    async fn own_limit(&self, provider_id: Uuid) -> Option<u32> {
        let fresh = || {
            let now = self.now();
            self.state().limits.get(&provider_id).copied().filter(|known| now < known.due).map(|known| known.limit)
        };
        if let Some(limit) = fresh() {
            return limit;
        }
        // One ask of a provider at a time: a tune meeting the background's
        // ask waits for its answer rather than asking again.
        // However this ends: no one else waiting, the provider's ask goes,
        // so one removed leaves nothing behind. Let go after the lock.
        let gone = AskGone(self, provider_id, Some(self.state().asked.entry(provider_id).or_default().clone()));
        let _held = match &gone.2 {
            Some(asking) => Some(asking.lock().await),
            None => None,
        };
        if let Some(limit) = fresh() {
            return limit;
        }
        let now = self.now();
        // `None` where the ask failed: no provider, an error, no answer.
        let answer = match self.provider(provider_id) {
            Some(provider) if !provider.capabilities().limit_known => Some(None),
            Some(provider) => match tokio::time::timeout(self.timings.tune_wait, provider.connections()).await {
                Ok(Ok(status)) => Some(status.limit),
                _ => None,
            },
            None => None,
        };
        // Due again counted from the answer: a slow ask isn't due at once.
        let answered = self.now();
        // An answer asked for later, already kept, isn't overwritten.
        let mut state = self.state();
        let before = state.limits.get(&provider_id).copied();
        let known = match answer {
            Some(limit) => KnownLimit { limit, at: now, due: answered + self.timings.limit_for, failed: false },
            None => KnownLimit {
                limit: before.and_then(|known| known.limit),
                at: now,
                due: answered + self.timings.limit_retry,
                failed: true,
            },
        };
        if before.is_none_or(|known| known.at <= now) {
            state.limits.insert(provider_id, known);
        }
        known.limit
    }

    /// The tuners holding a provider's connections, and who holds each, but
    /// for what is `own`: a viewer changing channel lets its own connection
    /// go.
    pub(super) fn in_use_but(&self, provider: Uuid, own: Option<&Own>) -> Holding {
        holding(&self.state(), provider, None, own)
    }

    /// What the rules see of a provider's connections: its tuners', and the
    /// one a background retry holds, last, which nothing takes.
    pub(super) fn uses(&self, holding: &Holding, provider: Uuid) -> Vec<InUse> {
        uses(&self.state(), holding, provider)
    }

    /// Claims `provider`'s connection for a background retry, unless a
    /// tuner holds one of its: in one look, so a tuner failing over to it
    /// meanwhile is seen, or sees the claim.
    pub(super) fn claim_retry(&self, provider: Uuid) -> bool {
        let mut state = self.state();
        if state.tuners.values().any(|t| t.holds(provider)) {
            return false;
        }
        state.retrying = Some(provider);
        true
    }
}

/// The tuners holding a provider's connections, and who holds each: but
/// the tuner `except`, and with what is `own` not counted as watching. The
/// first idle one is let go, so those no one is on come first, and one whose
/// channel plays on the device last, of a cast's two the one that isn't only
/// loading there: it goes on should the next not play.
pub(super) fn holding(state: &State, provider: Uuid, except: Option<Uuid>, own: Option<&Own>) -> Holding {
    let mut holding: Holding = state
        .tuners
        .values()
        .filter(|t| Some(t.id) != except && t.holds(provider))
        .map(|t| {
            let recording = state.records(t.id);
            let watched = state.sessions.values().any(|s| s.tuner.id == t.id && !own.is_some_and(|own| own.watches(s)))
                || state.starting(t.id).any(|j| !own.is_some_and(|own| own.starts(j)));
            let holder = if recording { Holder::LocalRecording } else { Holder::LocalViewers };
            (t.clone(), InUse { holder, idle: !recording && !watched })
        })
        .collect();
    holding.sort_by_cached_key(|(t, _)| {
        let watched = state.sessions.values().filter(|s| s.tuner.id == t.id).map(|s| s.zap).min();
        (watched.is_some(), std::cmp::Reverse(watched), state.starting(t.id).next().is_some())
    });
    holding
}

/// What the rules see of a provider's connections: its tuners', and the one
/// a background retry holds, last, which nothing takes.
pub(super) fn uses(state: &State, holding: &Holding, provider: Uuid) -> Vec<InUse> {
    let mut uses: Vec<InUse> = holding.iter().map(|(_, u)| *u).collect();
    if state.retrying == Some(provider) {
        uses.push(InUse { holder: Holder::LocalRecording, idle: false });
    }
    uses
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use context::Context;
    use live_api::{LiveProvider, Quality};
    use tokio::sync::{Notify, watch};

    use super::*;
    use crate::tuning::ChannelRow;
    use crate::tuning::buffer::Buffer;
    use crate::tuning::connections::{Decision, decide};
    use crate::tuning::starting::Joiner;
    use crate::tuning::tuner::TunerState;

    /// A provider that's never asked anything.
    struct Idle(live_api::LiveCapabilities);

    impl LiveProvider for Idle {
        fn capabilities(&self) -> &live_api::LiveCapabilities {
            &self.0
        }

        fn lineup(&self) -> integrations::BoxFuture<'_, live_api::LiveResult<live_api::Lineup>> {
            unreachable!()
        }

        fn connections(&self) -> integrations::BoxFuture<'_, live_api::LiveResult<live_api::ConnectionStatus>> {
            unreachable!()
        }

        fn tune<'a>(
            &'a self,
            _: &'a live_api::FeedId,
            _: Option<Quality>,
            _: &'a live_api::Place,
        ) -> integrations::BoxFuture<'a, live_api::LiveResult<live_api::Tuned>> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn the_connection_a_tuner_moves_off_is_held_till_it_lets_it_go() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let feed = |provider: Uuid, name: &str| FeedRow {
            provider,
            feed: live_api::FeedId(name.into()),
            name: name.into(),
            quality: None,
            unplayable: false,
            withdrawn: false,
            position: 0,
            limit: Some(1),
            reserve: 0,
        };
        let (buffer, _writer) =
            Buffer::new(dir.path().join("b"), Context::system(), Duration::from_secs(60), 1 << 30).await.unwrap();
        let tuner = Arc::new(Tuner {
            id: Uuid::from_u128(9),
            channel: ChannelRow {
                id: Uuid::from_u128(8),
                name: "Sport".into(),
                number: None,
                group: None,
                shown: true,
            },
            feeds: vec![feed(old, "uhd"), feed(new, "fhd")],
            buffer,
            state: Mutex::new(TunerState {
                // Moved to the 1080p feed, still reading the 4K one.
                feed: 1,
                provider: Arc::new(Idle(live_api::LiveCapabilities::default())),
                provider_name: String::new(),
                left: std::collections::BTreeMap::new(),
                connected: false,
                failing_over: false,
                offline: false,
                ended: false,
                error: None,
                bytes_in: 0,
                last_byte: Duration::ZERO,
                last_played: Duration::ZERO,
                last_activity: Duration::ZERO,
                rate: (Duration::ZERO, 0, 0),
                switch_to: Some(1),
                leaving: Some(old),
                picture: None,
                moves: 0,
                not_there: false,
                waited_out: false,
            }),
            stop: watch::channel(false).0,
            kick: Notify::new(),
            switch: Notify::new(),
            done: watch::channel(false).0,
            hls: tokio::sync::Mutex::default(),
            making: Mutex::default(),
            asked: Mutex::default(),
            no_slot: Mutex::default(),
        });
        let mut state = State::default();
        state.tuners.insert(tuner.id, tuner.clone());
        // Watched: not idle, so its connections aren't let go.
        state.joining.insert(Uuid::from_u128(7), Joiner { tuner: tuner.id, viewer: None, taken: None });
        // Both connections are held: neither provider's one is free.
        for provider in [old, new] {
            let held = uses(&state, &holding(&state, provider, None, None), provider);
            assert_eq!(held.len(), 1, "{provider} holds one");
            assert_eq!(decide(Holder::LocalViewers, 1, 0, &held), Decision::Full, "{provider}'s isn't free");
        }
        // Let go: only the new one's is.
        tuner.state().leaving = None;
        assert!(holding(&state, old, None, None).is_empty());
        assert_eq!(holding(&state, new, None, None).len(), 1);
    }
}
