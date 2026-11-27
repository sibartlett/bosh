//! The Live TV roles' traits
//! ([integrations.md](../../../specs/integrations.md#roles),
//! [live.md](../../../specs/live.md#providers)). So far the `GuideSource`
//! role alone: a guide's channels and their programs. How a guide talks to
//! its service is its own; which guide a channel takes, and how programs
//! are kept, are the `live` part's.
//!
//! A connection with the role hands out a [`GuideSource`]
//! ([`guide_source_of`]).
//!
//! Everything a guide gives is untrusted: it bounds what it reads, and the
//! types here carry text already trimmed to [`TEXT_AT_MOST`] and
//! [`LONG_TEXT_AT_MOST`].

use std::ops::Range;
use std::sync::Arc;

use futures_util::stream::BoxStream;
use integrations::{BoxFuture, Connection, Reason, RoleHandle};
use url::Url;

/// A moment, as guides say when programs start and end.
pub type DateTime = jiff::Timestamp;

/// The most characters a short field (a title, a name, a genre) keeps.
pub const TEXT_AT_MOST: usize = 500;
/// The most characters a long field (a program's description) keeps.
pub const LONG_TEXT_AT_MOST: usize = 10_000;
/// The most names a list (genres, ratings, channel numbers) keeps.
pub const LIST_AT_MOST: usize = 32;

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
}

pub type Result<T, E = GuideError> = std::result::Result<T, E>;

/// A guide's own id for one of its channels: a Schedules Direct station
/// id, an XMLTV channel id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuideChannelId(pub String);

impl GuideChannelId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A channel as a guide lists it, with what `live` needs to match it to a
/// provider's feeds: its numbers and call sign above all, for an antenna's
/// channels ([live.md](../../../specs/live.md#schedules-direct)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideChannel {
    pub id: GuideChannelId,
    pub name: String,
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

/// `text` trimmed, and cut to at most `chars` characters; `None` when
/// nothing is left.
pub fn bounded(text: &str, chars: usize) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(chars) {
        Some((at, _)) => text[..at].trim_end().to_owned(),
        None => text.to_owned(),
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn station(id: &str, call_sign: &str, numbers: &[&str]) -> GuideChannel {
        GuideChannel {
            id: GuideChannelId(id.into()),
            name: call_sign.into(),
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
