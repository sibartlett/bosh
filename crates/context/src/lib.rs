//! What every part is given by what starts it: the clock, the source of
//! random numbers, and ids made from both
//! ([practices.md](../../../specs/practices.md#rust)).
//!
//! No part reads the system's time or randomness itself; a lint forbids it
//! outside this crate (`clippy.toml`). Tests give a [`ManualClock`] and a
//! [`SeededRandom`], so they run the queue, recordings, quiet hours and
//! expiry at any time they like, and the same ids come out every run.

use std::{
    fmt,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use uuid::Uuid;

/// Where time comes from.
pub trait Clock: Send + Sync + 'static {
    /// The time of day, for what people see and what's stored.
    fn now(&self) -> SystemTime;

    /// Time since the clock started, for measuring how long something
    /// takes: it never goes back, whatever happens to the time of day.
    fn elapsed(&self) -> Duration;
}

/// Where random numbers come from.
pub trait Random: Send + Sync + 'static {
    /// Fills `buf` with random bytes.
    fn fill(&self, buf: &mut [u8]);

    fn u64(&self) -> u64 {
        let mut b = [0; 8];
        self.fill(&mut b);
        u64::from_le_bytes(b)
    }
}

/// The computer's own clock.
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    #[allow(clippy::disallowed_methods, reason = "the one place the system's clock is read")]
    pub fn new() -> Self {
        Self { start: Instant::now() }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    #[allow(clippy::disallowed_methods, reason = "the one place the system's clock is read")]
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
}

/// The operating system's random numbers.
#[derive(Default)]
pub struct SystemRandom;

impl Random for SystemRandom {
    #[allow(clippy::disallowed_methods, reason = "the one place the system's random numbers are read")]
    fn fill(&self, buf: &mut [u8]) {
        // The operating system's source failing leaves nothing safe to do:
        // keys and ids would repeat. It doesn't fail on the platforms the
        // server runs on.
        #[allow(clippy::expect_used, reason = "no safe way on without random numbers")]
        getrandom::fill(buf).expect("the operating system's random numbers");
    }
}

/// A clock that moves only when told to.
pub struct ManualClock {
    state: Mutex<(SystemTime, Duration)>,
}

impl ManualClock {
    /// A clock showing `now`.
    pub fn new(now: SystemTime) -> Self {
        Self { state: Mutex::new((now, Duration::ZERO)) }
    }

    /// A clock showing a whole number of seconds after 1970.
    pub fn at_unix_secs(secs: u64) -> Self {
        Self::new(UNIX_EPOCH + Duration::from_secs(secs))
    }

    /// Moves both the time of day and the elapsed time on by `d`.
    pub fn advance(&self, d: Duration) {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.0 += d;
        s.1 += d;
    }

    /// Sets the time of day, as a person or a time server might; the
    /// elapsed time doesn't change.
    pub fn set(&self, now: SystemTime) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 = now;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> SystemTime {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn elapsed(&self) -> Duration {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

/// Random numbers that repeat for the same seed (SplitMix64), for tests.
/// Never for keys or anything secret.
pub struct SeededRandom {
    state: Mutex<u64>,
}

impl SeededRandom {
    pub fn new(seed: u64) -> Self {
        Self { state: Mutex::new(seed) }
    }

    fn next(&self) -> u64 {
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl Random for SeededRandom {
    fn fill(&self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let bytes = self.next().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }
}

/// The clock and random numbers one server, or one test, runs on.
#[derive(Clone)]
pub struct Context {
    clock: Arc<dyn Clock>,
    random: Arc<dyn Random>,
}

impl Context {
    /// The system's clock and random numbers, for the running server.
    pub fn system() -> Self {
        Self::new(Arc::new(SystemClock::new()), Arc::new(SystemRandom))
    }

    pub fn new(clock: Arc<dyn Clock>, random: Arc<dyn Random>) -> Self {
        Self { clock, random }
    }

    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    pub fn random(&self) -> &dyn Random {
        &*self.random
    }

    /// A new id: a UUIDv7 from the clock's time and random numbers, so ids
    /// sort by when they were made and never collide across servers
    /// ([overview.md](../../../specs/overview.md#data)).
    pub fn new_id(&self) -> Uuid {
        // Before 1970 can only be a clock set wrong; ids then start at 0.
        let millis = self.clock.now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let mut rand = [0; 10];
        self.random.fill(&mut rand);
        uuid::Builder::from_unix_timestamp_millis(u64::try_from(millis).unwrap_or(u64::MAX), &rand).into_uuid()
    }

    /// A new request id, for a request where it enters the server.
    pub fn new_request_id(&self) -> RequestId {
        RequestId(self.new_id())
    }
}

/// The id a request carries across the server, the transcoder and paired
/// servers, and on every log line it causes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RequestId(Uuid);

impl RequestId {
    pub fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context() -> (Arc<ManualClock>, Context) {
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        let cx = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
        (clock, cx)
    }

    #[test]
    fn manual_clock_moves_only_when_told() {
        let (clock, cx) = test_context();
        let t0 = cx.clock().now();
        assert_eq!(cx.clock().now(), t0);
        clock.advance(Duration::from_secs(90));
        assert_eq!(cx.clock().now(), t0 + Duration::from_secs(90));
        assert_eq!(cx.clock().elapsed(), Duration::from_secs(90));
    }

    #[test]
    fn setting_the_time_of_day_leaves_elapsed_time_alone() {
        let (clock, cx) = test_context();
        clock.advance(Duration::from_secs(5));
        clock.set(UNIX_EPOCH);
        assert_eq!(cx.clock().now(), UNIX_EPOCH);
        assert_eq!(cx.clock().elapsed(), Duration::from_secs(5));
    }

    #[test]
    fn ids_are_v7_carry_the_clock_time_and_sort_by_it() {
        let (clock, cx) = test_context();
        let a = cx.new_id();
        clock.advance(Duration::from_millis(1));
        let b = cx.new_id();
        assert_eq!(a.get_version_num(), 7);
        let (secs, _) = a.get_timestamp().map(|t| t.to_unix()).unwrap_or_default();
        assert_eq!(secs, 1_795_000_000);
        assert!(a < b);
    }

    #[test]
    fn seeded_ids_repeat_and_different_seeds_differ() {
        let ids = |seed| {
            let cx = Context::new(Arc::new(ManualClock::at_unix_secs(0)), Arc::new(SeededRandom::new(seed)));
            (cx.new_id(), cx.new_id())
        };
        assert_eq!(ids(1), ids(1));
        assert_ne!(ids(1), ids(2));
        assert_ne!(ids(1).0, ids(1).1);
    }

    #[test]
    fn seeded_random_fills_odd_lengths() {
        let r = SeededRandom::new(3);
        let mut buf = [0u8; 13];
        r.fill(&mut buf);
        assert!(buf.iter().any(|&b| b != 0));
    }

    #[test]
    fn system_context_makes_distinct_ids() {
        let cx = Context::system();
        assert_ne!(cx.new_id(), cx.new_id());
    }
}
