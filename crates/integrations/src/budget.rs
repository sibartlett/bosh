//! A connection's request budget, shared by all its roles
//! ([integrations.md](../../../specs/integrations.md#budgets)): so many
//! requests a window, so many at once, interactive calls before background
//! ones, and waiting when the service says to slow down.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use context::Context;
use tokio::sync::Notify;

use crate::health::{RATE_LIMITED, Reason};

/// The first wait after a "slow down" that doesn't say how long; each after
/// it doubles, up to [`SLOW_DOWN_AT_MOST`].
pub const SLOW_DOWN_FIRST: Duration = Duration::from_secs(1);
pub const SLOW_DOWN_AT_MOST: Duration = Duration::from_secs(5 * 60);

/// What a connection may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Requests each `window`.
    pub per_window: u32,
    pub window: Duration,
    /// Requests or reads at once.
    pub at_once: u32,
}

impl Default for Limits {
    /// A polite default: 10 a second, 4 at once.
    fn default() -> Self {
        Self { per_window: 10, window: Duration::from_secs(1), at_once: 4 }
    }
}

/// Whether someone is waiting on a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Playback, tuning, a person's search.
    Interactive,
    /// Scans, guide refreshes, automation's searches: they wait while
    /// interactive calls need the room.
    Background,
}

/// One connection's budget. Cheap to clone; clones share it.
#[derive(Clone)]
pub struct Budget {
    inner: Arc<Inner>,
}

/// Told when the budget starts waiting after a "slow down" (with why) and
/// when a request goes through after one (`None`).
pub type SlowDownListener = Arc<dyn Fn(Option<Reason>) + Send + Sync>;

struct Inner {
    context: Context,
    state: Mutex<State>,
    changed: Notify,
    listener: Mutex<Option<SlowDownListener>>,
}

struct State {
    limits: Limits,
    running: u32,
    /// When each request in the current window started (clock elapsed).
    started: VecDeque<Duration>,
    interactive_waiting: u32,
    /// No requests before this (clock elapsed), after a "slow down".
    paused_until: Option<Duration>,
    slow_downs: u32,
    /// A "slow down" was told to the listener, and its end not yet.
    told: bool,
}

/// Room for one request; the room is given back when it's dropped.
pub struct Permit {
    inner: Arc<Inner>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.running = state.running.saturating_sub(1);
        drop(state);
        self.inner.changed.notify_waiters();
    }
}

/// Counts an interactive caller as waiting until it's served or gives up.
struct Waiting<'a> {
    inner: &'a Inner,
    counted: bool,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.counted {
            let mut state = self.inner.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.interactive_waiting = state.interactive_waiting.saturating_sub(1);
            drop(state);
            self.inner.changed.notify_waiters();
        }
    }
}

impl Budget {
    pub fn new(context: Context, limits: Limits) -> Self {
        let limits = Limits { per_window: limits.per_window.max(1), at_once: limits.at_once.max(1), ..limits };
        let state = State {
            limits,
            running: 0,
            started: VecDeque::new(),
            interactive_waiting: 0,
            paused_until: None,
            slow_downs: 0,
            told: false,
        };
        let inner = Inner { context, state: Mutex::new(state), changed: Notify::new(), listener: Mutex::new(None) };
        Self { inner: Arc::new(inner) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Duration {
        self.inner.context.clock().elapsed()
    }

    /// Tells `listener` of each "slow down", and of the first request
    /// through after one.
    pub fn on_slow_down(&self, listener: SlowDownListener) {
        *self.inner.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(listener);
    }

    fn tell(&self, reason: Option<Reason>) {
        let listener = self.inner.listener.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(listener) = listener {
            listener(reason);
        }
    }

    /// New limits: from the owner's settings, or the service's own headers.
    pub fn set_limits(&self, limits: Limits) {
        self.state().limits = Limits { per_window: limits.per_window.max(1), at_once: limits.at_once.max(1), ..limits };
        self.inner.changed.notify_waiters();
    }

    pub fn limits(&self) -> Limits {
        self.state().limits
    }

    /// Waits for room for one request, and takes it.
    pub async fn acquire(&self, priority: Priority) -> Permit {
        let mut waiting = Waiting { inner: &self.inner, counted: false };
        loop {
            let notified = self.inner.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let wait = {
                let mut state = self.state();
                let now = self.now();
                let window = state.limits.window;
                while state.started.front().is_some_and(|&t| now.saturating_sub(t) >= window) {
                    state.started.pop_front();
                }
                if let Some(until) = state.paused_until.filter(|&until| until > now) {
                    Some(until - now)
                } else if state.running >= state.limits.at_once {
                    None
                } else if state.started.len() >= state.limits.per_window as usize {
                    state.started.front().map(|&t| (t + window).saturating_sub(now))
                } else if priority == Priority::Background && state.interactive_waiting > 0 {
                    None
                } else {
                    state.running += 1;
                    state.started.push_back(now);
                    // `waiting` stops counting as it's dropped, after this
                    // lock is let go.
                    return Permit { inner: self.inner.clone() };
                }
            };
            if priority == Priority::Interactive && !waiting.counted {
                self.state().interactive_waiting += 1;
                waiting.counted = true;
            }
            match wait {
                Some(wait) => {
                    tokio::select! {
                        () = &mut notified => {}
                        () = tokio::time::sleep(wait.max(Duration::from_millis(1))) => {}
                    }
                }
                None => notified.await,
            }
        }
    }

    /// Room for one request within `wait`, or none: at once when a "slow
    /// down" lasts longer.
    pub async fn acquire_within(&self, priority: Priority, wait: Duration) -> Option<Permit> {
        if self.paused().is_some_and(|left| left > wait) {
            return None;
        }
        tokio::time::timeout(wait, self.acquire(priority)).await.ok()
    }

    /// How much longer a "slow down" lasts, if one does.
    pub fn paused(&self) -> Option<Duration> {
        let now = self.now();
        self.state().paused_until.filter(|&until| until > now).map(|until| until - now)
    }

    /// The service said to slow down (a `429`, a `503`, its own words):
    /// no requests for `retry_after`, or else a wait that grows each time.
    pub fn slow_down(&self, retry_after: Option<Duration>) {
        let mut state = self.state();
        let wait = retry_after.unwrap_or_else(|| {
            let doubled = SLOW_DOWN_FIRST.saturating_mul(1 << state.slow_downs.min(16));
            doubled.min(SLOW_DOWN_AT_MOST)
        });
        state.slow_downs = state.slow_downs.saturating_add(1);
        let until = self.now().saturating_add(wait.min(SLOW_DOWN_AT_MOST.saturating_mul(12)));
        state.paused_until = Some(state.paused_until.map_or(until, |was| was.max(until)));
        state.told = true;
        drop(state);
        self.inner.changed.notify_waiters();
        self.tell(self.degraded());
    }

    /// A request went through: the next "slow down" starts small again.
    pub fn went_well(&self) {
        let mut state = self.state();
        state.slow_downs = 0;
        let told = std::mem::take(&mut state.told);
        drop(state);
        if told {
            self.tell(None);
        }
    }

    /// Why the connection is degraded by its budget, if it is: waiting
    /// after a "slow down".
    pub fn degraded(&self) -> Option<Reason> {
        let seconds = self.paused()?.as_millis().div_ceil(1000).max(1);
        Some(Reason::new(RATE_LIMITED).with("seconds", seconds.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use context::{ManualClock, SeededRandom};

    use super::*;

    fn manual() -> (Arc<ManualClock>, Context) {
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        (clock.clone(), Context::new(clock, Arc::new(SeededRandom::new(1))))
    }

    /// Whether `acquire` would wait now.
    async fn waits(budget: &Budget, priority: Priority) -> bool {
        tokio::time::timeout(Duration::from_millis(30), budget.acquire(priority)).await.is_err()
    }

    #[tokio::test]
    async fn no_more_at_once_than_allowed() {
        let (_, context) = manual();
        let budget = Budget::new(context, Limits { per_window: 100, window: Duration::from_secs(1), at_once: 2 });
        let a = budget.acquire(Priority::Background).await;
        let _b = budget.acquire(Priority::Background).await;
        assert!(waits(&budget, Priority::Interactive).await);
        drop(a);
        assert!(!waits(&budget, Priority::Interactive).await, "room again once one ends");
    }

    #[tokio::test]
    async fn no_more_each_window_than_allowed() {
        let (clock, context) = manual();
        let budget = Budget::new(context, Limits { per_window: 3, window: Duration::from_secs(10), at_once: 10 });
        for _ in 0..3 {
            drop(budget.acquire(Priority::Background).await);
        }
        assert!(waits(&budget, Priority::Background).await);
        clock.advance(Duration::from_secs(10));
        assert!(!waits(&budget, Priority::Background).await, "a new window");
    }

    #[tokio::test]
    async fn background_waits_while_interactive_needs_the_room() {
        let (_, context) = manual();
        let budget = Budget::new(context, Limits { per_window: 100, window: Duration::from_secs(1), at_once: 1 });
        let held = budget.acquire(Priority::Background).await;
        let interactive = tokio::spawn({
            let budget = budget.clone();
            async move { budget.acquire(Priority::Interactive).await }
        });
        let background = tokio::spawn({
            let budget = budget.clone();
            async move { budget.acquire(Priority::Background).await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(held);
        let permit = tokio::time::timeout(Duration::from_secs(5), interactive).await.unwrap().unwrap();
        assert!(!background.is_finished(), "the background call still waits");
        drop(permit);
        drop(tokio::time::timeout(Duration::from_secs(5), background).await.unwrap().unwrap());
    }

    #[tokio::test]
    async fn an_interactive_caller_that_gives_up_stops_holding_back_background() {
        let (_, context) = manual();
        let budget = Budget::new(context, Limits { per_window: 100, window: Duration::from_secs(1), at_once: 1 });
        let held = budget.acquire(Priority::Background).await;
        assert!(waits(&budget, Priority::Interactive).await);
        drop(held);
        assert!(!waits(&budget, Priority::Background).await);
    }

    #[tokio::test]
    async fn a_slow_down_pauses_and_shows_as_degraded() {
        let (clock, context) = manual();
        let budget = Budget::new(context, Limits::default());
        budget.slow_down(Some(Duration::from_secs(30)));
        assert_eq!(budget.degraded().unwrap().values["seconds"], "30");
        assert!(waits(&budget, Priority::Interactive).await);
        clock.advance(Duration::from_secs(30));
        assert!(budget.degraded().is_none());
        assert!(!waits(&budget, Priority::Interactive).await);
    }

    #[tokio::test]
    async fn a_caller_that_cant_wait_out_a_slow_down_is_told_at_once() {
        let (clock, context) = manual();
        let budget = Budget::new(context, Limits { at_once: 1, ..Limits::default() });
        budget.slow_down(Some(Duration::from_secs(3600)));
        let asked = budget.acquire_within(Priority::Background, Duration::from_secs(60));
        assert!(tokio::time::timeout(Duration::from_secs(5), asked).await.unwrap().is_none());
        clock.advance(Duration::from_secs(3600));
        let held = budget.acquire_within(Priority::Background, Duration::from_millis(30)).await;
        assert!(held.is_some());
        assert!(budget.acquire_within(Priority::Background, Duration::from_millis(30)).await.is_none());
    }

    #[tokio::test]
    async fn the_listener_hears_a_slow_down_and_its_end() {
        let (_, context) = manual();
        let budget = Budget::new(context, Limits::default());
        let heard = Arc::new(Mutex::new(Vec::new()));
        budget.on_slow_down({
            let heard = heard.clone();
            Arc::new(move |reason: Option<Reason>| heard.lock().unwrap().push(reason.map(|r| r.key)))
        });
        budget.went_well();
        budget.slow_down(Some(Duration::from_secs(5)));
        budget.went_well();
        budget.went_well();
        assert_eq!(*heard.lock().unwrap(), [Some(RATE_LIMITED.to_owned()), None]);
    }

    #[tokio::test]
    async fn slow_downs_without_a_time_grow() {
        let (_, context) = manual();
        let budget = Budget::new(context, Limits::default());
        budget.slow_down(None);
        assert_eq!(budget.degraded().unwrap().values["seconds"], "1");
        budget.slow_down(None);
        assert_eq!(budget.degraded().unwrap().values["seconds"], "2");
        budget.went_well();
        budget.slow_down(None);
        assert_eq!(budget.degraded().unwrap().values["seconds"], "2", "never shortens a wait already set");
    }
}
