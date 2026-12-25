//! What tuning does on its own while the server runs: sessions and tuners
//! looked over, access checked, plays counted, feeds that didn't play tried
//! again, and everything stopped at the end.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::sync::watch;
use uuid::Uuid;

use super::tuner::Tuner;
use super::{EndReason, Inner, Played, Tuning, ZAP_KEPT_FOR};
use crate::Seeing;

/// How long a feed that didn't play is given to send, tried again.
const RETRY_WAIT: Duration = Duration::from_secs(5);

impl Tuning {
    /// Ends the sessions of channels their profiles may no longer watch:
    /// Live TV turned off for them, or the channel's group no longer
    /// theirs. Without [`Tuning::set_allowed`], none. How many ended.
    pub async fn end_revoked(&self) -> usize {
        let inner = &self.0;
        let Some(allowed) = inner.allowed.get() else { return 0 };
        let sessions: Vec<(Uuid, Uuid, Uuid)> =
            inner.state().sessions.values().map(|s| (s.id, s.viewer.profile, s.tuner.channel.id)).collect();
        // Each profile's, read once a pass; `Err` where it can't be.
        let mut seeing: HashMap<Uuid, Result<Option<Seeing>, ()>> = HashMap::new();
        let mut ended = 0;
        for (id, profile, channel) in sessions {
            if let std::collections::hash_map::Entry::Vacant(entry) = seeing.entry(profile) {
                entry.insert(allowed.seeing(profile).await.map_err(|err| {
                    tracing::warn!(%profile, "a profile's Live TV access can't be read: its sessions go on: {err}");
                }));
            }
            let sees = match seeing.get(&profile) {
                Some(Ok(Some(seeing))) => match inner.live.sees_channel(seeing, channel).await {
                    Ok(sees) => sees,
                    Err(err) => {
                        tracing::warn!(%channel, "whether a channel is seen can't be read: its sessions go on: {err}");
                        true
                    }
                },
                Some(Ok(None)) => false,
                Some(Err(())) | None => true,
            };
            if !sees && inner.end(id, EndReason::NotAllowed) {
                ended += 1;
            }
        }
        ended
    }

    /// Looks sessions and tuners over: those gone quiet end, stalled
    /// connections are made again. [`Tuning::run`] does it every
    /// [`super::Timings::sweep_every`]; tests call it with their clock moved on.
    pub fn sweep(&self) {
        let inner = &self.0;
        let now = inner.now();
        let linger = inner.timings.linger;
        let quiet: Vec<Uuid> = {
            let mut state = inner.state();
            state.played_zaps.retain(|_, (_, at)| now.saturating_sub(*at) < ZAP_KEPT_FOR);
            state
                .sessions
                .values()
                .filter(|s| s.readers == 0 && now.saturating_sub(s.last_seen) >= linger)
                .map(|s| s.id)
                .collect()
        };
        for id in quiet {
            inner.end(id, EndReason::Gone);
        }
        let tuners: Vec<Arc<Tuner>> = inner.state().tuners.values().cloned().collect();
        for tuner in tuners {
            if !tuner.is_live() {
                continue;
            }
            let (last_activity, last_byte) = {
                let state = tuner.state();
                (state.last_activity, state.last_byte)
            };
            if inner.unwatched(&tuner) && now.saturating_sub(last_activity) >= linger {
                tracing::debug!(channel = %tuner.channel.id, "a live tuner no one watches stops");
                tuner.halt();
            } else if now.saturating_sub(last_byte) >= inner.timings.stall {
                tuner.kick.notify_waiters();
            }
        }
        // Providers whose limit couldn't be asked are asked again when due,
        // in the background: tunes don't wait on them, and a provider that
        // answers again is known to within a retry.
        let failed: Vec<Uuid> = inner
            .state()
            .limits
            .iter()
            .filter(|(_, known)| known.failed && now >= known.due)
            .map(|(id, _)| *id)
            .collect();
        for id in failed.into_iter().filter(|id| inner.provider(*id).is_some()) {
            inner.known_limit(id);
        }
    }

    /// Counts for the home's Watched most each session that has lasted
    /// [`super::PLAYED_AFTER`], once: those watching still, and those that ended
    /// since. [`Tuning::run`] does it with each sweep; tests call it with
    /// their clock moved on.
    pub async fn count_plays(&self) {
        let inner = &self.0;
        let now = inner.now();
        let played: Vec<Played> = {
            let mut state = inner.state();
            let mut played = std::mem::take(&mut state.to_count);
            for session in state.sessions.values_mut() {
                if session.due(now) {
                    session.counted = true;
                    played.push(Played::of(&session.tuner));
                }
            }
            played
        };
        for Played { channel, feed } in played {
            if let Err(err) = inner.live.played(channel, feed.as_ref().map(|(p, f)| (*p, f.0.as_str()))).await {
                tracing::warn!("a channel watched can't be counted: {err}");
            }
        }
    }

    /// Tries feeds that didn't play again, one each of providers with a
    /// connection free: one that sends is online again.
    pub async fn retry_offline(&self) {
        let inner = &self.0;
        if inner.retrying.swap(true, Ordering::SeqCst) {
            return;
        }
        // Let go however it ends, a panic or a cancel among them.
        struct Done<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done(&inner.retrying);
        self.retry_feeds().await;
    }

    async fn retry_feeds(&self) {
        let inner = &self.0;
        let feeds = match inner.live.unplayable_feeds(8).await {
            Ok(feeds) => feeds,
            Err(err) => {
                tracing::warn!("feeds that didn't play can't be read: {err}");
                return;
            }
        };
        for (provider_id, feed) in feeds {
            // Tried now, whatever comes of it: the next round tries others.
            if let Err(err) = inner.live.mark_retried(provider_id, &feed).await {
                tracing::warn!("a feed's retry can't be noted: {err}");
            }
            // As a tuner starting does, so no viewer's tuner meets the
            // connection this holds; a few seconds at most.
            let _starting = inner.starting.lock().await;
            let Some(provider) = inner.provider(provider_id) else { continue };
            // Counted as a connection held, so a tuner failing over doesn't
            // take the provider for free meanwhile: claimed in one look with
            // seeing no tuner on it, as failing over moves a tuner in one
            // look with seeing no claim.
            if !inner.claim_retry(provider_id) {
                continue;
            }
            // Let go however the try ends, a panic or a cancel among them.
            struct Held<'a>(&'a Inner);
            impl Drop for Held<'_> {
                fn drop(&mut self) {
                    self.0.state().retrying = None;
                }
            }
            let held = Held(inner);
            let plays = async {
                let tuned = provider.tune(&feed, None, &live_api::Place::default()).await.ok()?;
                let mut stream = tuned.stream?;
                let _lease = tuned.lease;
                futures_util::StreamExt::next(&mut stream).await?.ok().filter(|b| !b.is_empty())
            };
            let wait = inner.timings.tune_wait.min(RETRY_WAIT);
            let played = tokio::time::timeout(wait, plays).await.ok().flatten().is_some();
            drop(held);
            if played {
                tracing::info!(provider = %provider_id, "a feed that didn't play plays again");
                if let Err(err) = inner.live.mark_played(provider_id, &feed).await {
                    tracing::warn!("a feed can't be marked online: {err}");
                }
            }
        }
    }

    /// Sweeps until `stopping`, trying offline feeds now and then, then
    /// stops every tuner.
    pub async fn run(self, mut stopping: watch::Receiver<bool>) {
        let mut retrying: Option<tokio::task::JoinHandle<()>> = None;
        let mut checking: Option<tokio::task::JoinHandle<()>> = None;
        let mut counting: Option<tokio::task::JoinHandle<()>> = None;
        let mut sweep = tokio::time::interval(self.0.timings.sweep_every);
        sweep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut retry = tokio::time::interval(self.0.timings.retry_every);
        retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        retry.tick().await;
        let mut allowed = tokio::time::interval(self.0.timings.allowed_every);
        allowed.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        allowed.tick().await;
        loop {
            tokio::select! {
                _ = sweep.tick() => {
                    self.sweep();
                    // Apart, one at a time, as it writes.
                    if counting.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
                        let tuning = self.clone();
                        counting = Some(tokio::spawn(async move { tuning.count_plays().await }));
                    }
                }
                // Apart, one at a time, so a slow read never holds the sweep.
                _ = allowed.tick(), if checking.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) => {
                    let tuning = self.clone();
                    checking = Some(tokio::spawn(async move {
                        let _ = tuning.end_revoked().await;
                    }));
                }
                // One at a time: a retry still under way is the one held.
                _ = retry.tick(), if retrying.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) => {
                    let tuning = self.clone();
                    retrying = Some(tokio::spawn(async move { tuning.retry_offline().await }));
                }
                () = self.0.woken.notified() => self.sweep(),
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
        }
        // A retry under way lets its connection go.
        if let Some(retrying) = retrying {
            retrying.abort();
            let _ = retrying.await;
        }
        if let Some(checking) = checking {
            checking.abort();
            let _ = checking.await;
        }
        if let Some(counting) = counting {
            let _ = counting.await;
        }
        self.stop_all().await;
        // What ended with the stop counts too.
        self.count_plays().await;
    }

    /// Ends every session and stops every tuner: at the server's stop.
    pub async fn stop_all(&self) {
        let inner = &self.0;
        let ids: Vec<Uuid> = inner.state().sessions.keys().copied().collect();
        for id in ids {
            inner.end(id, EndReason::Gone);
        }
        let tuners: Vec<Arc<Tuner>> = inner.state().tuners.values().cloned().collect();
        futures_util::future::join_all(tuners.iter().map(|t| inner.halt(t))).await;
    }
}
