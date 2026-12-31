//! Live TV's roles ([live.md](../../../specs/live.md#providers)): what a
//! provider (an IPTV subscription, a tuner, a source server) and a guide
//! say, and how a feed is tuned. Settings, secrets, "Test", health and
//! budgets are the shared layer's ([`integrations`]); who gets a
//! connection, which feed plays and how feeds become channels are `live`'s.
//!
//! A connection with the `LiveProvider` role hands out a [`LiveProvider`]
//! ([`provider_of`]); one with the `GuideSource` role a [`GuideSource`]
//! ([`guide_source_of`]). How a guide talks to its service is its own;
//! which guide a channel takes, and how programs are kept, are `live`'s.
//!
//! Everything a provider or a guide gives is untrusted: text is trimmed to
//! the lengths here ([`bounded`]), counts are bounded by `live`, and
//! addresses (a stream's, a logo's) never leave the server.

// No `unsafe` but the test build's counting allocator (Cargo.toml).
#![cfg_attr(not(test), forbid(unsafe_code))]

#[cfg(feature = "conformance")]
pub mod conformance;
// The scan's, of which not every kind of input is used here.
#[cfg(test)]
#[path = "../../scan/src/fuzz.rs"]
#[allow(dead_code, reason = "the scan's tests use the rest")]
mod fuzz;
pub mod hls;
pub mod http;
mod mpegts;
mod names;
pub mod origin;
pub mod times;
pub mod ts;

use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use integrations::{BoxFuture, Connection, Reason, Role, RoleHandle};
use url::Url;

pub use hls::Place;
pub use integrations::Locator;
pub use names::{is_divider, local_file, quality_in};
pub use origin::{Origin, listed_address, origin, web_address};

/// The longest name, number or group kept, in characters.
pub const NAME_AT_MOST: usize = 200;
/// The longest program title or episode title kept, in characters.
pub const TITLE_AT_MOST: usize = 300;
/// The most characters a guide's short field (a title, a name, a genre)
/// keeps.
pub const TEXT_AT_MOST: usize = 500;
/// The most characters a guide's long field (a program's description)
/// keeps.
pub const LONG_TEXT_AT_MOST: usize = 10_000;
/// The most names a guide's list (genres, ratings, channel numbers) keeps.
pub const LIST_AT_MOST: usize = 32;
/// The largest playlist or lineup answer read: 64 MiB (live.md#limits).
pub const PLAYLIST_AT_MOST: usize = 64 * 1024 * 1024;
/// The largest guide read, unpacked: 512 MiB (live.md#limits).
pub const GUIDE_AT_MOST: u64 = 512 * 1024 * 1024;
/// The most feeds read from one provider (live.md#limits).
pub const FEEDS_AT_MOST: usize = 50_000;
/// The longest web address a provider lists that's kept, a channel's, a
/// picture's or a guide's a playlist names, in bytes (live.md#limits).
pub const ADDRESS_AT_MOST: usize = 4096;
/// The largest logo or program picture fetched.
pub const PICTURE_AT_MOST: usize = 1024 * 1024;

/// A moment, as guides say when programs start and end.
pub type DateTime = jiff::Timestamp;

/// A tuned feed's bytes, as they come.
pub type ByteStream = BoxStream<'static, Result<Bytes, LiveError>>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LiveError {
    /// The provider can't be reached, or answered with an error.
    #[error("the provider can't be reached: {0}")]
    Unavailable(String),
    /// The provider refused the account (a wrong password, an expired
    /// subscription).
    #[error("the provider refused the account")]
    Refused,
    /// No connection free: the provider's limit, or a tuner's every tuner,
    /// is in use.
    #[error("the provider has no connection free")]
    Limited,
    /// The feed isn't in the provider's lineup (any more), or isn't on:
    /// nothing is at its address.
    #[error("there's no such feed")]
    NotFound,
    /// The feed's playlist isn't there, and may be soon: an encoder started
    /// as it's asked for has none until its first segments are made.
    #[error("the feed's playlist isn't there yet")]
    NotYet,
    /// What the provider sent can't be read.
    #[error("the provider's answer can't be read: {0}")]
    Malformed(String),
    /// What the provider sent stops part way, as a download that broke off
    /// does.
    #[error("the provider's answer stops part way")]
    CutOff,
    /// What the provider sent is past the size it may be.
    #[error("the provider's answer is too large")]
    TooLarge,
    /// The provider can't do it.
    #[error("the provider can't {0}")]
    Unsupported(&'static str),
}

/// What a provider's calls give.
pub type LiveResult<T, E = LiveError> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuideError {
    /// The service won't serve the account: its password refused, the
    /// account lapsed or locked. `reason` is the key the connection's
    /// health shows.
    #[error("the service refused the account ({})", .0.key)]
    Refused(Reason),
    /// The service asked to slow down, or is busy; the connection's budget
    /// waits.
    #[error("the service asked to slow down")]
    RateLimited,
    /// The service couldn't be reached, or failed: worth trying later.
    #[error("the service can't be reached: {0}")]
    Unavailable(String),
    /// The service answered with something that isn't what it should be,
    /// or refused this request alone: asking again won't help.
    #[error("the service's answer can't be read: {0}")]
    Malformed(String),
    /// There's nothing at the guide's address.
    #[error("the guide isn't there")]
    NotFound,
    /// The guide is past the size it may be.
    #[error("the guide is too large")]
    TooLarge,
    /// The guide stops part way: what came before is good, and the next
    /// read may be whole.
    #[error("the guide stops part way")]
    CutOff,
}

/// What a guide's calls give.
pub type Result<T, E = GuideError> = std::result::Result<T, E>;

/// A provider's error, as its guide says it: for a provider that's a
/// guide too (an Xtream account's EPG, a tuner's guide).
pub fn guide_error(err: LiveError) -> GuideError {
    match err {
        LiveError::Unavailable(why) => GuideError::Unavailable(why),
        LiveError::Refused => GuideError::Refused(Reason::new("live.refused")),
        LiveError::Limited => GuideError::RateLimited,
        // Only a feed's playlist is said not to be there yet.
        LiveError::NotFound | LiveError::NotYet => GuideError::NotFound,
        LiveError::Malformed(why) => GuideError::Malformed(why),
        LiveError::CutOff => GuideError::CutOff,
        LiveError::TooLarge => GuideError::TooLarge,
        LiveError::Unsupported(what) => GuideError::Malformed(format!("can't {what}")),
    }
}

/// A feed's id: the provider's own, stable across refreshes. Never an
/// address: one that holds credentials is kept as a hash of it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FeedId(pub String);

impl fmt::Display for FeedId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A guide's channel: its own id (an XMLTV channel's, a tuner's guide
/// number, a Schedules Direct station).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuideChannelId(pub String);

impl GuideChannelId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for GuideChannelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A feed's resolution, read from its name or said by the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quality {
    Sd,
    Hd,
    Fhd,
    Uhd,
}

impl Quality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sd => "sd",
            Self::Hd => "hd",
            Self::Fhd => "fhd",
            Self::Uhd => "uhd",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "sd" => Self::Sd,
            "hd" => Self::Hd,
            "fhd" => Self::Fhd,
            "uhd" => Self::Uhd,
            _ => return None,
        })
    }
}

/// One provider's stream of one channel, in one quality.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub id: FeedId,
    pub name: String,
    pub number: Option<String>,
    /// The provider's group, as it names it ("UK| Sport").
    pub group: Option<String>,
    /// Fetched only through [`LiveProvider::logo`], when first shown.
    pub logo: Option<Url>,
    /// Its guide channel as the provider says: `tvg-id`, Xtream's EPG id,
    /// the tuner's guide number.
    pub guide_id: Option<String>,
    pub quality: Option<Quality>,
    /// A divider row ("##### UK #####"), not a channel.
    pub divider: bool,
}

/// Every feed a provider lists, in its order, divider rows included.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lineup {
    pub feeds: Vec<Feed>,
    /// A guide the lineup names (an M3U playlist's `url-tvg`): a web
    /// address, kept as a secret by whoever saves it.
    pub guide: Option<Url>,
}

/// A subscription's state, where the provider says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionState {
    Active,
    Trial,
    Expired,
    /// Banned or disabled.
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subscription {
    pub state: SubscriptionState,
    /// Milliseconds since 1970.
    pub expires: Option<i64>,
}

/// A provider's connections, as far as it says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectionStatus {
    /// Its limit, where it says ([`LiveCapabilities::limit_known`]).
    pub limit: Option<u32>,
    /// How many are in use, where it says: by this server's leases at
    /// least.
    pub in_use: Option<u32>,
    pub subscription: Option<Subscription>,
}

/// What a provider can do, said up front.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LiveCapabilities {
    /// It reports its connection limit.
    pub limit_known: bool,
    /// It reports a subscription's state: active, expired, trial, expiry.
    pub subscription_status: bool,
    /// It can be asked for a quality (a source server's transcodes).
    pub qualities: bool,
    /// Past programs can be played (later).
    pub catch_up: bool,
    /// Its feeds come from a tuner: their channels are matched to a guide's
    /// stations by number and call sign ([`match_channel`]), and the same
    /// number in two markets is two channels.
    pub tuner: bool,
}

/// A paired server took back a connection it lent (the `server` provider
/// only: live.md#taken-back).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakenBack;

/// Holds a provider's connection while it's kept; dropping it ends the
/// stream and frees the connection.
pub struct Lease {
    _held: Box<dyn Send + Sync>,
}

impl Lease {
    /// A lease that holds `held` (a guard whose drop frees the
    /// connection) until it's dropped.
    pub fn new(held: impl Send + Sync + 'static) -> Self {
        Self { _held: Box::new(held) }
    }
}

impl fmt::Debug for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Lease")
    }
}

/// A feed tuned.
pub struct Tuned {
    /// Usually [`Locator::Proxy`]: a provider's addresses hold credentials,
    /// so its stream is read through the server's read proxy.
    pub locator: Locator,
    /// The stream's bytes, for a [`Locator::Proxy`]: what the read proxy
    /// serves. It ends when the provider stops sending, or the lease is
    /// dropped.
    pub stream: Option<ByteStream>,
    /// Dropping it ends the stream and frees the connection.
    pub lease: Lease,
    /// The `server` provider only: when the source server takes the
    /// connection back.
    pub taken_back: Option<BoxStream<'static, TakenBack>>,
}

impl fmt::Debug for Tuned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tuned").field("locator", &self.locator).finish_non_exhaustive()
    }
}

/// A connection's `LiveProvider` role: reading its lineup, its
/// connections, and tuning.
pub trait LiveProvider: Send + Sync {
    fn capabilities(&self) -> &LiveCapabilities;

    /// Every feed the provider lists, divider rows included (marked).
    fn lineup(&self) -> BoxFuture<'_, LiveResult<Lineup>>;

    /// The connection limit and how many are in use, where the provider
    /// says.
    fn connections(&self) -> BoxFuture<'_, LiveResult<ConnectionStatus>>;

    /// Starts one feed. The connection is held until the lease is dropped.
    /// A provider with no connection free says [`LiveError::Limited`].
    /// `place` is how far the connections before this one read the feed: a
    /// new one for the first.
    fn tune<'a>(
        &'a self,
        feed: &'a FeedId,
        quality: Option<Quality>,
        place: &'a Place,
    ) -> BoxFuture<'a, LiveResult<Tuned>>;

    /// A logo the lineup gave ([`Feed::logo`]), fetched through the
    /// provider's own connection, so its reach, budget and credentials
    /// apply: at most [`PICTURE_AT_MOST`] bytes, whatever they are (the
    /// caller checks they're a picture).
    fn logo<'a>(&'a self, logo: &'a Url) -> BoxFuture<'a, LiveResult<Bytes>> {
        let _ = logo;
        Box::pin(std::future::ready(Err(LiveError::Unsupported("fetch logos"))))
    }
}

/// A channel as a guide lists it, with what `live` needs to match it to a
/// provider's feeds: its numbers and call sign above all, for an antenna's
/// channels ([live.md](../../../specs/live.md#schedules-direct)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideChannel {
    pub id: GuideChannelId,
    pub name: String,
    /// Other names it goes by (an XMLTV channel's other display names):
    /// they match feeds by name too.
    pub other_names: Vec<String>,
    /// A broadcast station's call sign: "WLS", "KABCDT".
    pub call_sign: Option<String>,
    /// The numbers it's on, in the lineups chosen: "7.1" for an antenna's
    /// virtual channel, "507" on cable.
    pub numbers: Vec<String>,
    /// The network it carries: "ABC", "PBS".
    pub affiliate: Option<String>,
    pub logo: Option<Url>,
}

/// What a program is, as guides tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramKind {
    /// An episode of a series.
    Episode,
    /// A show that has no episodes (a series' entry, a special).
    Show,
    Movie,
    Sports,
}

/// An age rating, by the body that gave it: ("USA Parental Rating",
/// "TV14").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramRating {
    pub body: Option<String>,
    pub code: String,
}

/// One airing of a program on a guide channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub channel: GuideChannelId,
    pub start: DateTime,
    pub end: DateTime,
    pub title: String,
    pub episode_title: Option<String>,
    pub description: Option<String>,
    pub kind: Option<ProgramKind>,
    /// The guide's id for the program: one episode, movie or event.
    pub program_id: Option<String>,
    /// The guide's id for the series the program is of, shared by its
    /// episodes: for "new episodes only" rules and matching to a show.
    pub series_id: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// When it first aired anywhere.
    pub original_air_date: Option<jiff::civil::Date>,
    /// A movie's year.
    pub year: Option<i16>,
    /// A first airing, rather than a repeat.
    pub new: bool,
    /// Shown as it happens.
    pub live: bool,
    pub genres: Vec<String>,
    pub ratings: Vec<ProgramRating>,
}

/// The `GuideSource` role: a guide's channels, and their programs.
pub trait GuideSource: Send + Sync {
    /// Every channel the guide has.
    fn guide_channels(&self) -> BoxFuture<'_, Result<Vec<GuideChannel>>>;

    /// The programs of `channels` that overlap `window`, by channel and
    /// then by start.
    fn programs<'a>(
        &'a self,
        channels: &'a [GuideChannelId],
        window: Range<DateTime>,
    ) -> BoxStream<'a, Result<Program>>;
}

/// The [`GuideSource`] a connection hands out, if it takes the role.
pub fn guide_source_of(connection: &dyn Connection) -> Option<Arc<dyn GuideSource>> {
    let handle = connection.role(integrations::Role::GuideSource)?;
    handle.downcast_ref::<GuideHandle>().map(|handle| handle.0.clone())
}

/// What a connection's [`Connection::role`] returns for the role.
pub fn guide_source_handle(source: Arc<dyn GuideSource>) -> RoleHandle {
    Arc::new(GuideHandle(source))
}

struct GuideHandle(Arc<dyn GuideSource>);

/// The [`LiveProvider`] a connection hands out, if it takes that role.
pub fn provider_of(connection: &dyn Connection) -> Option<Arc<dyn LiveProvider>> {
    let handle = connection.role(Role::LiveProvider)?;
    handle.downcast_ref::<ProviderHandle>().map(|handle| handle.0.clone())
}

/// What a connection's [`Connection::role`] returns for `LiveProvider`.
pub fn provider_handle(provider: Arc<dyn LiveProvider>) -> RoleHandle {
    Arc::new(ProviderHandle(provider))
}

struct ProviderHandle(Arc<dyn LiveProvider>);

/// `text` trimmed, its control characters taken out, and cut to `at_most`
/// characters; `None` if nothing is left.
pub fn bounded(text: &str, at_most: usize) -> Option<String> {
    let cleaned: String = text.trim().chars().filter(|c| !c.is_control() || *c == '\n').take(at_most).collect();
    let cleaned = cleaned.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_owned())
}

/// A stream that ends when its lease is dropped: what a provider gives as
/// [`Tuned::stream`], with the [`Lease`] that holds `held` (its count of
/// connections in use, say) until it's dropped. Dropping the lease drops
/// the stream underneath at once, read or not, so the provider's
/// connection closes then, not when the reader next looks.
pub fn leased(stream: ByteStream, held: impl Send + Sync + 'static) -> (ByteStream, Lease) {
    let shared = Arc::new(std::sync::Mutex::new(Shared { inner: Some(stream), waker: None }));
    let reader = Reader(shared.clone());
    (Box::pin(reader), Lease::new((held, Ender(shared))))
}

struct Shared {
    inner: Option<ByteStream>,
    waker: Option<std::task::Waker>,
}

fn lock(shared: &std::sync::Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Reader(Arc<std::sync::Mutex<Shared>>);

impl futures_util::Stream for Reader {
    type Item = LiveResult<Bytes>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let mut shared = lock(&self.0);
        shared.waker = Some(cx.waker().clone());
        match shared.inner.as_mut() {
            Some(inner) => inner.as_mut().poll_next(cx),
            None => std::task::Poll::Ready(None),
        }
    }
}

/// Drops the stream when the lease goes, and wakes its reader to see it.
struct Ender(Arc<std::sync::Mutex<Shared>>);

impl Drop for Ender {
    fn drop(&mut self) {
        let (inner, waker) = {
            let mut shared = lock(&self.0);
            (shared.inner.take(), shared.waker.take())
        };
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// How [`match_channel`] found a feed's guide channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchedBy {
    Number,
    CallSign,
}

/// The guide channel a tuner's channel is, by its number, then its name
/// read as a call sign ("WLS-HD" is WLS): only where exactly one channel
/// has it. `None` is for the administrator to choose
/// ([live.md](../../../specs/live.md#schedules-direct)).
pub fn match_channel<'a>(
    channels: &'a [GuideChannel],
    number: Option<&str>,
    name: &str,
) -> Option<(&'a GuideChannel, MatchedBy)> {
    fn only<'a>(mut found: impl Iterator<Item = &'a GuideChannel>) -> Option<&'a GuideChannel> {
        let first = found.next()?;
        found.all(|other| other.id == first.id).then_some(first)
    }
    if let Some(number) = number.and_then(channel_number) {
        let found = channels.iter().filter(|c| c.numbers.iter().filter_map(|n| channel_number(n)).any(|n| n == number));
        if let Some(channel) = only(found) {
            return Some((channel, MatchedBy::Number));
        }
    }
    let (whole, base) = call_sign(name)?;
    let has = |want: &str, by: fn(&GuideChannel) -> Option<String>| {
        only(channels.iter().filter(move |c| by(c).as_deref() == Some(want)))
    };
    let whole_of = |c: &GuideChannel| c.call_sign.as_deref().and_then(call_sign).map(|(whole, _)| whole);
    let base_of = |c: &GuideChannel| c.call_sign.as_deref().and_then(call_sign).map(|(_, base)| base);
    has(&whole, whole_of).or_else(|| has(&base, base_of)).map(|channel| (channel, MatchedBy::CallSign))
}

/// A channel number as one form: "7-1", "7.1" and "07.01" are "7.1".
fn channel_number(number: &str) -> Option<String> {
    let parts: Vec<&str> = number.trim().split(['.', '-', '_', ' ']).collect();
    if parts.is_empty()
        || parts.len() > 2
        || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let parts: Vec<&str> =
        parts.iter().map(|p| p.trim_start_matches('0')).map(|p| if p.is_empty() { "0" } else { p }).collect();
    Some(parts.join("."))
}

/// A name read as a call sign: its letters and digits in capitals, whole,
/// and without what stations add for a digital or HD service ("DT2", "HD",
/// "LD", "CD", "LP"). `None` for a name that can't be one.
fn call_sign(name: &str) -> Option<(String, String)> {
    let first = name.split_whitespace().next()?;
    let whole: String = first.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
    if whole.len() < 3 || !whole.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut base = whole.trim_end_matches(|c: char| c.is_ascii_digit()).to_owned();
    for suffix in ["DT", "HD", "LD", "CD", "LP"] {
        if base.len() >= suffix.len() + 3 && base.ends_with(suffix) {
            base.truncate(base.len() - suffix.len());
            break;
        }
    }
    if base.len() < 3 {
        base.clone_from(&whole);
    }
    Some((whole, base))
}

/// A device found on the local network for an integration that finds its
/// own (an HDHomeRun): offered when a provider is added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The integration that takes it: `hdhomerun`.
    pub integration: &'static str,
    /// The device's own id, which stays when its address changes.
    pub device_id: String,
    /// Where it answers.
    pub address: Url,
    /// What it calls itself ("HDHomeRun FLEX 4K").
    pub name: Option<String>,
    /// Tuners, where it says.
    pub tuners: Option<u32>,
}

/// Finds an integration's devices on the local network.
pub trait Discover: Send + Sync {
    fn integration(&self) -> &'static str;
    fn discover(&self) -> BoxFuture<'_, Vec<Found>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_bounded() {
        assert_eq!(bounded("  BBC\u{0}One  ", 200).as_deref(), Some("BBCOne"));
        assert_eq!(bounded("   ", 200), None);
        assert_eq!(bounded("abcdef", 3).as_deref(), Some("abc"));
    }

    #[tokio::test]
    async fn a_leased_stream_ends_when_its_lease_is_dropped() {
        use futures_util::StreamExt;
        let forever = futures_util::stream::repeat_with(|| Ok(Bytes::from_static(b"x"))).boxed();
        let (mut stream, lease) = leased(forever, ());
        assert!(stream.next().await.is_some());
        drop(lease);
        assert!(stream.next().await.is_none(), "ended");
    }

    fn station(id: &str, call_sign: &str, numbers: &[&str]) -> GuideChannel {
        GuideChannel {
            id: GuideChannelId(id.into()),
            name: call_sign.into(),
            other_names: Vec::new(),
            call_sign: Some(call_sign.into()),
            numbers: numbers.iter().map(|n| (*n).to_owned()).collect(),
            affiliate: None,
            logo: None,
        }
    }

    #[test]
    fn numbers_read_as_one_form() {
        assert_eq!(channel_number("7-1").as_deref(), Some("7.1"));
        assert_eq!(channel_number(" 07.01 ").as_deref(), Some("7.1"));
        assert_eq!(channel_number("507").as_deref(), Some("507"));
        assert_eq!(channel_number("0").as_deref(), Some("0"));
        assert_eq!(channel_number("7.1.2"), None);
        assert_eq!(channel_number("HD"), None);
        assert_eq!(channel_number(""), None);
    }

    #[test]
    fn a_channel_is_matched_by_number_then_call_sign() {
        let stations = [
            station("19651", "WLSDT", &["7.1"]),
            station("19652", "WLSDT2", &["7.2"]),
            station("11299", "WTTWDT", &["11.1"]),
            station("10000", "WGNDT", &["9.1", "509"]),
        ];
        let id = |m: Option<(&GuideChannel, MatchedBy)>| m.map(|(c, by)| (c.id.as_str().to_owned(), by));
        assert_eq!(id(match_channel(&stations, Some("7-1"), "anything")), Some(("19651".into(), MatchedBy::Number)));
        assert_eq!(id(match_channel(&stations, Some("509"), "")), Some(("10000".into(), MatchedBy::Number)));
        assert_eq!(
            id(match_channel(&stations, Some("44.1"), "WTTW-HD")),
            Some(("11299".into(), MatchedBy::CallSign)),
            "no such number: by call sign"
        );
        assert_eq!(id(match_channel(&stations, None, "WLS-DT2")), Some(("19652".into(), MatchedBy::CallSign)));
        assert_eq!(id(match_channel(&stations, None, "Weather")), None);
    }

    #[test]
    fn what_two_channels_share_matches_neither() {
        let stations = [station("1", "WLSDT", &["7.1"]), station("2", "WLSDT", &["7.1"])];
        assert!(match_channel(&stations, Some("7.1"), "WLS").is_none());
        let stations = [station("1", "WLSDT", &["7.1"]), station("1", "WLSDT", &["7.1"])];
        assert!(match_channel(&stations, Some("7.1"), "WLS").is_some(), "the same channel twice is one");
    }
}
