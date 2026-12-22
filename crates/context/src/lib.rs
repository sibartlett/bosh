//! What every part is given by what starts it: the clock, the server's
//! time zone ([`zone`]), the source of random numbers, and ids made from
//! both
//! ([practices.md](../../../specs/practices.md#rust)).
//!
//! No part reads the system's time or randomness itself; a lint forbids it
//! outside this crate (`clippy.toml`). Tests give a `ManualClock` and a
//! `SeededRandom` (with the `test-util` feature, which only tests turn on),
//! so they run the queue, recordings, quiet hours and expiry at any time
//! they like, and the same ids come out every run.

use std::{
    fmt,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use uuid::Uuid;

mod listeners;
pub mod time;
pub mod zone;

pub use jiff;
pub use listeners::Listeners;
pub use zone::Zone;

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

    #[allow(clippy::disallowed_methods, reason = "the one place the system's clock is read")]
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

/// A clock that moves only when told to. Tests only.
#[cfg(any(test, feature = "test-util"))]
pub struct ManualClock {
    state: Mutex<(SystemTime, Duration)>,
}

#[cfg(any(test, feature = "test-util"))]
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

#[cfg(any(test, feature = "test-util"))]
impl Clock for ManualClock {
    fn now(&self) -> SystemTime {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn elapsed(&self) -> Duration {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

/// Random numbers that repeat for the same seed (SplitMix64). Tests only:
/// they're predictable, so never for keys or anything secret, and not
/// compiled into the server.
#[cfg(any(test, feature = "test-util"))]
pub struct SeededRandom {
    state: Mutex<u64>,
}

#[cfg(any(test, feature = "test-util"))]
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

#[cfg(any(test, feature = "test-util"))]
impl Random for SeededRandom {
    fn fill(&self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let bytes = self.next().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }
}

/// The random part of a UUIDv7 after its timestamp: 12 bits of `rand_a` and
/// 62 of `rand_b`, as one number.
const RAND_BITS: u32 = 74;
const RAND_MAX: u128 = (1 << RAND_BITS) - 1;

/// The last id made, so the next one sorts after it.
struct LastId {
    millis: u64,
    rand: u128,
}

/// `d` in whole milliseconds, as times and lengths are stored: the largest
/// there is past what fits.
pub fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// `t` in milliseconds since 1970 ([`ms`]): 0 before it, which can only be
/// a clock set wrong.
pub fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, ms)
}

/// The clock and random numbers one server, or one test, runs on.
#[derive(Clone)]
pub struct Context {
    clock: Arc<dyn Clock>,
    random: Arc<dyn Random>,
    /// UTC until the server's is set, as it starts.
    zone: zone::Shared,
    /// None until the first id.
    last_id: Arc<Mutex<Option<LastId>>>,
}

impl Context {
    /// The system's clock and random numbers, for the running server.
    pub fn system() -> Self {
        Self::new(Arc::new(SystemClock::new()), Arc::new(SystemRandom))
    }

    pub fn new(clock: Arc<dyn Clock>, random: Arc<dyn Random>) -> Self {
        Self { clock, random, zone: zone::Shared::default(), last_id: Arc::default() }
    }

    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    pub fn random(&self) -> &dyn Random {
        &*self.random
    }

    /// Now, in milliseconds since 1970, as times are stored ([`unix_ms`]).
    pub fn now_ms(&self) -> i64 {
        unix_ms(self.clock.now())
    }

    /// Today's calendar date in the server's time zone, as YYYY-MM-DD.
    pub fn today(&self) -> String {
        self.zone().date_at(self.now_ms()).to_string()
    }

    /// The server's time zone: UTC until it's set.
    pub fn zone(&self) -> Zone {
        self.zone.get()
    }

    /// Sets the server's time zone, for every part given this context (or
    /// a clone of it), at once.
    pub fn set_zone(&self, zone: Zone) {
        self.zone.set(zone);
    }

    /// A new id: a UUIDv7 from the clock's time and random numbers, so ids
    /// never collide across servers and sort by when they were made
    /// ([overview.md](../../../specs/overview.md#data)).
    ///
    /// While the server runs, each id sorts after the one before, even
    /// within the same millisecond or when the clock is set back: the next
    /// id then keeps the last one's time and adds a random amount, up to
    /// 2^32, to its random part (RFC 9562, section 6.2, method 2), so it
    /// can't be worked out from the one before. The order isn't kept across
    /// a restart after the clock was put back, nor past the year 10889,
    /// where the timestamp runs out.
    ///
    /// Ids aren't secrets: nothing grants access by knowing one.
    pub fn new_id(&self) -> Uuid {
        // Before 1970 can only be a clock set wrong; ids then start at 0.
        let now = self.clock.now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        // A UUIDv7's timestamp is 48 bits of milliseconds: past the year
        // 10889 it stays at the last one.
        let now = u64::try_from(now).unwrap_or(u64::MAX).min((1 << 48) - 1);

        let fresh = || {
            let mut b = [0u8; 16];
            self.random.fill(&mut b);
            u128::from_le_bytes(b) & RAND_MAX
        };
        let mut last = self.last_id.lock().unwrap_or_else(PoisonError::into_inner);
        let (millis, rand) = match &*last {
            Some(l) if now <= l.millis => {
                let step = u128::from(self.random.u64() & 0xFFFF_FFFF) + 1;
                match l.rand.checked_add(step).filter(|&r| r <= RAND_MAX) {
                    Some(r) => (l.millis, r),
                    // The millisecond's ids ran out (about 2^42 of them):
                    // on to the next one.
                    None => (l.millis.saturating_add(1).min((1 << 48) - 1), fresh()),
                }
            }
            _ => (now, fresh()),
        };
        *last = Some(LastId { millis, rand });
        drop(last);

        let rand_a = rand >> 62;
        let rand_b = rand & ((1 << 62) - 1);
        Uuid::from_u128((u128::from(millis) << 80) | (0x7 << 76) | (rand_a << 64) | (0b10 << 62) | rand_b)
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

tokio::task_local! {
    static REQUEST: RequestId;
}

impl RequestId {
    /// Runs `work` as part of this request, so what it asks of the
    /// transcoder carries the id ([`RequestId::current`]).
    pub async fn scope<F: std::future::Future>(self, work: F) -> F::Output {
        REQUEST.scope(self, work).await
    }

    /// The request the running task is part of, if any.
    pub fn current() -> Option<RequestId> {
        REQUEST.try_with(|id| *id).ok()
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
    fn ids_are_v7_rfc_variant_and_carry_the_clock_time() {
        let (_, cx) = test_context();
        let id = cx.new_id();
        assert_eq!(id.get_version_num(), 7);
        assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
        let (secs, _) = id.get_timestamp().map(|t| t.to_unix()).unwrap_or_default();
        assert_eq!(secs, 1_795_000_000);
    }

    #[test]
    fn ids_sort_in_the_order_made_within_one_millisecond() {
        let (_, cx) = test_context();
        let ids: Vec<Uuid> = (0..1000).map(|_| cx.new_id()).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        assert!(ids.iter().all(|id| id.get_version_num() == 7));
    }

    #[test]
    fn ids_in_one_millisecond_dont_follow_by_one() {
        let (_, cx) = test_context();
        let ids: Vec<u128> = (0..100).map(|_| cx.new_id().as_u128()).collect();
        assert!(ids.windows(2).filter(|w| w[1] - w[0] == 1).count() < 5);
    }

    #[test]
    fn ids_keep_sorting_when_the_clock_is_set_back() {
        let (clock, cx) = test_context();
        let a = cx.new_id();
        clock.set(UNIX_EPOCH + Duration::from_secs(1_000));
        let b = cx.new_id();
        assert!(a < b);
        let (secs, _) = b.get_timestamp().map(|t| t.to_unix()).unwrap_or_default();
        assert_eq!(secs, 1_795_000_000, "keeps the last id's time");
    }

    #[test]
    fn ids_sort_by_time_across_milliseconds() {
        let (clock, cx) = test_context();
        let a = cx.new_id();
        clock.advance(Duration::from_millis(1));
        let b = cx.new_id();
        assert!(a < b);
    }

    #[test]
    fn a_full_millisecond_moves_on_to_the_next() {
        let (_, cx) = test_context();
        let first = cx.new_id();
        let millis = first.get_timestamp().map(|t| t.to_unix()).map(|(s, n)| s * 1000 + u64::from(n) / 1_000_000);
        *cx.last_id.lock().unwrap() = Some(LastId { millis: millis.unwrap_or_default(), rand: RAND_MAX });
        let next = cx.new_id();
        assert!(first < next);
        assert_eq!(next.get_version_num(), 7);
    }

    #[test]
    fn clones_share_the_order() {
        let (_, cx) = test_context();
        let other = cx.clone();
        let a = cx.new_id();
        let b = other.new_id();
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
    fn system_context_makes_distinct_ordered_ids() {
        let cx = Context::system();
        let (a, b) = (cx.new_id(), cx.new_id());
        assert!(a < b);
    }
}
