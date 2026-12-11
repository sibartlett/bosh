//! XMLTV guides, read as they stream (they run to hundreds of megabytes),
//! as Pley reads them: the channels, then only the programs of the channels
//! wanted, within a window of time.
//!
//! ```xml
//! <tv>
//!   <channel id="bbc1.uk"><display-name>BBC One</display-name><icon src="…"/></channel>
//!   <programme start="20261029200000 +0000" stop="20261029210000 +0000" channel="bbc1.uk">
//!     <title>EastEnders</title><sub-title>…</sub-title><desc>…</desc>
//!     <category>Drama</category><episode-num system="xmltv_ns">39.180.</episode-num><new/>
//!   </programme>
//! </tv>
//! ```
//!
//! A guide comes from a provider, so what's read is bounded: each text's
//! length, the channels (at most [`CHANNELS_AT_MOST`]), and only XML's own
//! entities are resolved; no DTD is read. A guide is read to its `</tv>`:
//! one that ends before it was cut off ([`ReadError::CutOff`]), and is
//! never read as whole.

use std::collections::HashSet;
use std::io::BufRead;

use live_api::{
    GuideChannel, GuideChannelId, LIST_AT_MOST, LONG_TEXT_AT_MOST, NAME_AT_MOST, Program, ProgramRating, TITLE_AT_MOST,
    bounded,
};
use quick_xml::errors::{IllFormedError, SyntaxError};
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use url::Url;

/// The most channels a guide lists that are read: a world's worth.
pub const CHANNELS_AT_MOST: usize = 100_000;
/// The most names a channel keeps.
const NAMES_AT_MOST: usize = 8;
/// The most text gathered for one element, in bytes, before it's cut.
const TEXT_BYTES_AT_MOST: usize = LONG_TEXT_AT_MOST * 4;
/// The most categories a program keeps.
const CATEGORIES_AT_MOST: usize = 8;

/// Milliseconds since 1970, as the reader counts.
pub type Millis = i64;

/// A channel as the guide lists it, every name kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: GuideChannelId,
    /// Its names, the first the one to show.
    pub names: Vec<String>,
    pub number: Option<String>,
    pub logo: Option<Url>,
}

impl Channel {
    /// As guides give channels: its first name the one shown, its other
    /// names kept to match by, and its names that are numbers its numbers.
    pub fn into_guide_channel(self) -> GuideChannel {
        let is_number = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-'));
        let name = self.names.iter().find(|n| !is_number(n)).cloned().unwrap_or_else(|| self.id.0.clone());
        let mut numbers: Vec<String> = self.number.into_iter().collect();
        let mut other_names: Vec<String> = Vec::new();
        for n in self.names {
            if is_number(&n) {
                if !numbers.contains(&n) && numbers.len() < LIST_AT_MOST {
                    numbers.push(n);
                }
            } else if n != name && !other_names.contains(&n) {
                other_names.push(n);
            }
        }
        GuideChannel { id: self.id, name, other_names, call_sign: None, numbers, affiliate: None, logo: self.logo }
    }
}

/// A program as the guide lists it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub channel: GuideChannelId,
    pub start: Millis,
    pub stop: Millis,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub image: Option<Url>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub year: Option<u16>,
    pub new: bool,
    pub live: bool,
    pub rating: Option<String>,
}

impl Entry {
    /// As guides give programs; `None` for times past what a moment holds.
    pub fn into_program(self) -> Option<Program> {
        Some(Program {
            channel: self.channel,
            start: jiff::Timestamp::from_millisecond(self.start).ok()?,
            end: jiff::Timestamp::from_millisecond(self.stop).ok()?,
            title: self.title,
            episode_title: self.subtitle,
            description: self.description,
            kind: None,
            program_id: None,
            series_id: None,
            season: self.season,
            episode: self.episode,
            original_air_date: None,
            year: self.year.and_then(|y| i16::try_from(y).ok()),
            new: self.new,
            live: self.live,
            genres: self.categories,
            ratings: self.rating.map(|code| ProgramRating { body: None, code }).into_iter().collect(),
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("the guide isn't XMLTV: {0}")]
    Xml(String),
    #[error("the guide is too large")]
    TooLarge,
    /// It ends before its `</tv>`: a download that broke off, or a provider
    /// that stopped writing part way. Read as whole, the programs of every
    /// channel after the cut would go.
    #[error("the guide stops part way through, as a download that broke off does")]
    CutOff,
    /// Its file can't be read whole: a gzipped guide whose data or check
    /// is wrong, a disk's error.
    #[error("the guide's file can't be read: {0}")]
    Unreadable(String),
    /// The reader was told to stop.
    #[error("stopped")]
    Stopped,
}

/// Reads the guide in `input`. Each channel is given to `channel_read` as
/// it's read (they come first); then, at the first program, `wanted` says
/// which channels' programs to keep (`None`: none, and stop reading), and
/// each program of those overlapping `window` is given to `program_read`,
/// which says whether to go on. Reading stops at `</tv>`; a guide that
/// ends before it is [`ReadError::CutOff`], but for a read that `wanted`
/// stopped at its first program (its channels alone).
pub fn read<R: BufRead>(
    input: R,
    window: std::ops::Range<Millis>,
    mut channel_read: impl FnMut(Channel),
    wanted: impl FnOnce() -> Option<HashSet<String>>,
    mut program_read: impl FnMut(Entry) -> bool,
) -> Result<(), ReadError> {
    let mut reader = Reader::from_reader(input);
    // Providers write `Tom & Jerry` as it is: read as written, rather than
    // the whole guide refused for it.
    reader.config_mut().allow_dangling_amp = true;
    let mut wanted_fn = Some(wanted);
    let mut keep: HashSet<String> = HashSet::new();
    let mut buf = Vec::new();
    let mut channels = 0usize;
    let mut channel: Option<Channel> = None;
    let mut program: Option<Entry> = None;
    let mut text_of: Option<String> = None;
    let mut episode_system = String::new();
    let mut text = String::new();
    let mut bad_times = 0usize;
    // The first element is `<tv>`, or this isn't a guide (a web page, say).
    let mut rooted = false;
    let fail = |rooted: bool| {
        move |err: quick_xml::Error| match err {
            quick_xml::Error::Io(io) => io_error(&io),
            // Each says the guide ended within something it had begun: a
            // tag, a reference, an element skipped to its end. (`<!` and
            // something unknown may be anything.)
            quick_xml::Error::Syntax(s) if rooted && !matches!(s, SyntaxError::InvalidBangMarkup) => ReadError::CutOff,
            quick_xml::Error::IllFormed(IllFormedError::MissingEndTag(_)) if rooted => ReadError::CutOff,
            err => ReadError::Xml(err.to_string()),
        }
    };
    // The elements open: the root's own end, not a `<tv>` within it, ends
    // the guide.
    let mut depth = 0usize;
    loop {
        let event = reader.read_event_into(&mut buf).map_err(fail(rooted))?;
        match &event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        if !rooted {
            match &event {
                Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "tv" => rooted = true,
                Event::Start(_) | Event::Empty(_) | Event::Eof => return Err(ReadError::Xml("no <tv>".into())),
                _ => {}
            }
        }
        match event {
            // Before its root closed: never read as a whole guide.
            Event::Eof => return Err(ReadError::CutOff),
            // Its end; what a provider writes after it isn't the guide.
            Event::End(_) if depth == 0 => break,
            Event::Empty(e) if depth == 0 && e.name().as_ref() == "tv" => break,
            Event::Start(e) if e.name().as_ref() == "channel" => {
                let id = attribute(&e, "id").and_then(|id| bounded(&id, NAME_AT_MOST)).unwrap_or_default();
                channel = Some(Channel { id: GuideChannelId(id), names: Vec::new(), number: None, logo: None });
            }
            Event::Empty(e) if e.name().as_ref() == "channel" => {}
            Event::Start(e) if e.name().as_ref() == "programme" => {
                if let Some(wanted) = wanted_fn.take() {
                    match wanted() {
                        Some(wanted) => keep = wanted,
                        None => return Ok(()),
                    }
                }
                let id = attribute(&e, "channel").unwrap_or_default();
                let (start, stop) = (attribute(&e, "start"), attribute(&e, "stop"));
                // An empty stop is no stop: the program lasts an hour.
                let stop = stop.filter(|s| !s.trim().is_empty());
                let (start_at, stop_at) = (start.as_deref().and_then(parse_time), stop.as_deref().and_then(parse_time));
                // A time that isn't one (the 31st of February, the 25th
                // hour) leaves its program out.
                let bad = (start.is_some() && start_at.is_none()) || (stop.is_some() && stop_at.is_none());
                bad_times += usize::from(bad && keep.contains(&id));
                let (start, stop) = if bad { (None, None) } else { (start_at, stop_at) };
                program = match (start, stop) {
                    (Some(start), Some(stop))
                        if keep.contains(&id) && stop > window.start && start < window.end && stop > start =>
                    {
                        Some(Entry { channel: GuideChannelId(id), start, stop, ..Entry::default() })
                    }
                    // A program without its end lasts an hour, as said.
                    (Some(start), None) if keep.contains(&id) && start + HOUR > window.start && start < window.end => {
                        Some(Entry { channel: GuideChannelId(id), start, stop: start + HOUR, ..Entry::default() })
                    }
                    _ => {
                        reader.read_to_end_into(e.name(), &mut Vec::new()).map_err(fail(true))?;
                        depth -= 1;
                        None
                    }
                };
            }
            Event::Empty(e) => {
                let name = e.name().as_ref().to_owned();
                if let Some(c) = channel.as_mut()
                    && name == "icon"
                {
                    c.logo = c.logo.take().or_else(|| web_address(attribute(&e, "src")));
                }
                if let Some(p) = program.as_mut() {
                    match name.as_str() {
                        "icon" | "image" => p.image = p.image.take().or_else(|| web_address(attribute(&e, "src"))),
                        "new" => p.new = true,
                        "live" => p.live = true,
                        _ => {}
                    }
                }
            }
            Event::Start(e) => {
                let name = e.name().as_ref().to_owned();
                if program.is_some() || channel.is_some() {
                    if name == "episode-num" {
                        episode_system = attribute(&e, "system").unwrap_or_default();
                    }
                    if let Some(p) = program.as_mut() {
                        match name.as_str() {
                            "icon" => p.image = p.image.take().or_else(|| web_address(attribute(&e, "src"))),
                            "new" => p.new = true,
                            "live" => p.live = true,
                            _ => {}
                        }
                    }
                    if let Some(c) = channel.as_mut()
                        && name == "icon"
                    {
                        c.logo = c.logo.take().or_else(|| web_address(attribute(&e, "src")));
                    }
                    text.clear();
                    text_of = Some(name);
                }
            }
            Event::Text(t) => {
                if text_of.is_some() && text.len() < TEXT_BYTES_AT_MOST {
                    text.push_str(&t.xml10_content());
                }
            }
            // `&amp;`, `&#233;`: XML's own; others (HTML's `&nbsp;`) are
            // left out.
            Event::GeneralRef(r) => {
                if text_of.is_some() && text.len() < TEXT_BYTES_AT_MOST {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        text.push(c);
                    } else if let Some(s) = resolve_predefined_entity(&r) {
                        text.push_str(s);
                    }
                }
            }
            Event::CData(t) => {
                if text_of.is_some() && text.len() < TEXT_BYTES_AT_MOST {
                    text.push_str(&t.xml10_content());
                }
            }
            Event::End(e) => {
                let name = e.name().as_ref().to_owned();
                if name == "channel" {
                    if let Some(c) = channel.take().filter(|c| !c.id.0.is_empty())
                        && channels < CHANNELS_AT_MOST
                    {
                        channels += 1;
                        channel_read(c);
                    }
                } else if name == "programme" {
                    if let Some(p) = program.take().filter(|p| !p.title.is_empty())
                        && !program_read(p)
                    {
                        return Err(ReadError::Stopped);
                    }
                } else if text_of.as_deref() == Some(name.as_str()) {
                    let value = std::mem::take(&mut text);
                    text_of = None;
                    if let Some(c) = channel.as_mut() {
                        if name == "display-name"
                            && c.names.len() < NAMES_AT_MOST
                            && let Some(value) = bounded(&value, NAME_AT_MOST)
                        {
                            c.names.push(value);
                        }
                    } else if let Some(p) = program.as_mut() {
                        read_program_text(p, &name, &value, &episode_system);
                    }
                }
            }
            _ => {}
        }
        buf.clear();
    }
    // The rest read, unparsed, so a gzipped stream's check is made: data
    // damaged on its way is refused.
    let mut after = AfterEnd::default();
    std::io::copy(&mut reader.into_inner(), &mut after).map_err(|err| io_error(&err))?;
    if after.more {
        // Two guides joined in one file, say: only the first is read.
        tracing::warn!("the guide goes on after its </tv>: what follows is left out");
    }
    if bad_times > 0 {
        tracing::warn!(programs = bad_times, "programs whose times aren't real times were left out of the guide");
    }
    if let Some(wanted) = wanted_fn.take() {
        let _ = wanted();
    }
    Ok(())
}

const HOUR: Millis = 3_600_000;

/// What follows a guide's `</tv>`, read to its end: whether it's more than
/// whitespace (or NUL padding).
#[derive(Default)]
struct AfterEnd {
    more: bool,
}

impl std::io::Write for AfterEnd {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // NULs pad some guides' files.
        self.more = self.more || !buf.iter().all(|b| b.is_ascii_whitespace() || *b == 0);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn io_error(err: &std::io::Error) -> ReadError {
    match err.kind() {
        std::io::ErrorKind::FileTooLarge => ReadError::TooLarge,
        // A gzipped stream that stops short.
        std::io::ErrorKind::UnexpectedEof => ReadError::CutOff,
        _ => ReadError::Unreadable(err.to_string()),
    }
}

fn read_program_text(p: &mut Entry, name: &str, value: &str, episode_system: &str) {
    match name {
        "title" if p.title.is_empty() => p.title = bounded(value, TITLE_AT_MOST).unwrap_or_default(),
        "sub-title" if p.subtitle.is_none() => p.subtitle = bounded(value, TITLE_AT_MOST),
        "desc" if p.description.is_none() => p.description = bounded(value, LONG_TEXT_AT_MOST),
        "category" => {
            if let Some(value) = bounded(value, NAME_AT_MOST)
                && p.categories.len() < CATEGORIES_AT_MOST
                && !p.categories.contains(&value)
            {
                p.categories.push(value);
            }
        }
        "value" if p.rating.is_none() => p.rating = bounded(value, NAME_AT_MOST),
        "date" if p.year.is_none() => {
            p.year = value.trim().get(..4).and_then(|y| y.parse().ok()).filter(|y| (1880..=2200).contains(y));
        }
        "episode-num" => {
            let (season, episode) = match episode_system {
                "xmltv_ns" => xmltv_ns(value),
                "onscreen" | "" => onscreen(value),
                _ => (None, None),
            };
            p.season = p.season.or(season);
            p.episode = p.episode.or(episode);
        }
        _ => {}
    }
}

fn attribute(e: &BytesStart, name: &str) -> Option<String> {
    let mut attributes = e.attributes();
    // The first of a name counts: looking for repeats takes time quadratic
    // in the number of attributes, which a guide can make large.
    attributes.with_checks(false);
    attributes
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.trim().to_owned()))
        .filter(|v| !v.is_empty())
}

/// A picture's address, when it's a web address: never a file or another
/// scheme a guide chose. At most 2048 bytes, tighter than a channel's
/// ([`live_api::ADDRESS_AT_MOST`]), as a guide may name one for each program.
fn web_address(text: Option<String>) -> Option<Url> {
    live_api::listed_address(&text?).filter(|url| url.as_str().len() <= PICTURE_ADDRESS_AT_MOST)
}

/// The longest picture address a guide's kept, in bytes.
const PICTURE_ADDRESS_AT_MOST: usize = 2048;

/// `20261029200000 +0100` (seconds and the offset may be missing; no
/// offset is UTC) as milliseconds since 1970.
pub fn parse_time(text: &str) -> Option<Millis> {
    let text = text.trim();
    let (stamp, offset) = match text.split_once(' ') {
        Some((stamp, offset)) => (stamp, Some(offset.trim())),
        None => match text.find(['+', '-']) {
            Some(i) if i >= 12 => (&text[..i], Some(&text[i..])),
            _ => (text, None),
        },
    };
    let digits = |range: std::ops::Range<usize>| stamp.get(range).and_then(|s| s.parse::<i64>().ok());
    let (year, month, day) = (digits(0..4)?, digits(4..6)?, digits(6..8)?);
    let (hour, minute) = (digits(8..10).unwrap_or(0), digits(10..12).unwrap_or(0));
    let second = digits(12..14).unwrap_or(0);
    // A leap second is read as the second before it.
    let mut ms = context::time::utc_ms(year, month, day, hour, minute, if second == 60 { 59 } else { second })?;
    if let Some(offset) = offset.filter(|o| o.len() >= 5) {
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        let h: i64 = offset.get(1..3)?.parse().ok()?;
        let m: i64 = offset.get(3..5)?.parse().ok()?;
        ms -= sign * (h * 3600 + m * 60) * 1000;
    }
    Some(ms)
}

/// `xmltv_ns`: `season.episode.part`, counted from 0, each maybe `n/total`.
fn xmltv_ns(text: &str) -> (Option<u32>, Option<u32>) {
    let mut parts = text.split('.');
    let number = |part: Option<&str>| {
        part.and_then(|p| p.split('/').next())
            .and_then(|n| n.trim().parse::<u32>().ok())
            .filter(|n| *n < 10_000)
            .map(|n| n + 1)
    };
    (number(parts.next()), number(parts.next()))
}

/// `S01E05`, `S1 E5`, `1x05`.
fn onscreen(text: &str) -> (Option<u32>, Option<u32>) {
    let upper = text.to_ascii_uppercase();
    let number_after = |s: &str, tag: char| -> Option<u32> {
        let i = s.find(tag)?;
        let digits: String = s[i + 1..].trim_start().chars().take_while(char::is_ascii_digit).take(5).collect();
        digits.parse().ok()
    };
    if upper.contains('S') && upper.contains('E') {
        return (number_after(&upper, 'S'), number_after(&upper, 'E'));
    }
    if let Some((s, e)) = upper.split_once('X') {
        return (s.trim().parse().ok(), e.trim().parse().ok());
    }
    (None, None)
}

/// A whole guide's channels and its programs for `channels` in `window`,
/// read from `input`: for tests and small guides.
pub fn read_all<R: BufRead>(
    input: R,
    window: std::ops::Range<Millis>,
    channels: &[&str],
) -> Result<(Vec<Channel>, Vec<Entry>), ReadError> {
    let wanted: HashSet<String> = channels.iter().map(|c| (*c).to_owned()).collect();
    let (mut found, mut programs) = (Vec::new(), Vec::new());
    read(
        input,
        window,
        |c| found.push(c),
        || Some(wanted),
        |p| {
            programs.push(p);
            true
        },
    )?;
    Ok((found, programs))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUIDE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE tv SYSTEM "xmltv.dtd">
<tv generator-info-name="test">
  <channel id="bbc1.uk"><display-name lang="en">BBC One</display-name><display-name>BBC1</display-name><icon src="https://l/bbc1.png"/></channel>
  <channel id="itv.uk"><display-name>ITV</display-name><icon src="file:///etc/passwd"/></channel>
  <programme start="20261029200000 +0100" stop="20261029210000 +0100" channel="bbc1.uk">
    <title lang="en">EastEnders &amp; Friends</title>
    <sub-title>Episode 7</sub-title>
    <desc><![CDATA[Drama <in> the square.]]></desc>
    <category>Drama</category><category>Soap</category>
    <episode-num system="xmltv_ns">39.6.</episode-num>
    <icon src="https://i/ee.jpg" />
    <rating system="UK"><value>12</value></rating>
    <new />
  </programme>
  <programme start="20261029210000 +0100" stop=" " channel="bbc1.uk"><title>News</title><live/>
    <episode-num system="onscreen">S2 E14</episode-num></programme>
  <programme start="20261029200000 +0000" stop="20261029210000 +0000" channel="itv.uk"><title>Not wanted</title></programme>
  <programme start="20200101000000 +0000" stop="20200101010000 +0000" channel="bbc1.uk"><title>Long gone</title></programme>
  <programme start="20261029250000 +0000" stop="20261029260000 +0000" channel="bbc1.uk"><title>No such hour</title></programme>
  <programme start="20261030200000 +0000" stop="20261031246000 +0000" channel="bbc1.uk"><title>No such end</title></programme>
</tv>"#;

    #[test]
    fn a_channel_keeps_its_other_names_to_match_by() {
        let channel = Channel {
            id: GuideChannelId("bbc1.uk".into()),
            names: ["101", "BBC One", "BBC1", "BBC One", "BBC One London"].map(str::to_owned).to_vec(),
            number: None,
            logo: None,
        };
        let channel = channel.into_guide_channel();
        assert_eq!(channel.name, "BBC One", "the first that isn't a number");
        assert_eq!(channel.other_names, ["BBC1", "BBC One London"], "the rest, once each");
        assert_eq!(channel.numbers, ["101"]);
    }

    #[test]
    fn reads_the_programmes_of_the_channels_wanted() {
        let (channels, programs) = read_all(GUIDE.as_bytes(), window(), &["bbc1.uk"]).unwrap();
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0].names, ["BBC One", "BBC1"]);
        assert_eq!(channels[0].logo.as_ref().map(Url::as_str), Some("https://l/bbc1.png"));
        assert_eq!(channels[1].logo, None, "never a file");
        assert_eq!(programs.len(), 2);
        let ee = &programs[0];
        assert_eq!(ee.title, "EastEnders & Friends");
        assert_eq!(ee.start, parse_time("20261029190000 +0000").unwrap_or_default());
        assert_eq!(ee.stop - ee.start, HOUR);
        assert_eq!(ee.description.as_deref(), Some("Drama <in> the square."));
        assert_eq!(ee.categories, ["Drama", "Soap"]);
        assert_eq!((ee.season, ee.episode), (Some(40), Some(7)));
        assert_eq!((ee.rating.as_deref(), ee.new), (Some("12"), true));
        let news = &programs[1];
        assert_eq!((news.live, news.season, news.episode, news.stop - news.start), (true, Some(2), Some(14), HOUR));
        assert!(news.clone().into_program().unwrap().live, "kept as a program");
        assert!(!ee.clone().into_program().unwrap().live);
    }

    #[test]
    fn references_are_xmls_own_and_no_dtd_is_read() {
        let guide = r#"<!DOCTYPE tv [<!ENTITY x "expanded">]><tv><channel id="a&amp;b"><display-name>Caf&#233; &lt;TV&gt;&x;</display-name></channel></tv>"#;
        let (channels, _) = read_all(guide.as_bytes(), 0..1, &[]).unwrap();
        assert_eq!(channels[0].names, ["Café <TV>"]);
        assert_eq!(channels[0].id.0, "a&b");
    }

    fn window() -> std::ops::Range<Millis> {
        let from = parse_time("20261029000000").unwrap_or_default();
        from..from + 14 * 86_400_000
    }

    #[test]
    fn a_guide_cut_off_before_its_end_is_refused() {
        let cut = |at: usize| read_all(&GUIDE.as_bytes()[..at], window(), &["bbc1.uk"]);
        let after = |s: &str| GUIDE.find(s).unwrap() + s.len();
        for (at, why) in [
            (GUIDE.find("<sub-title>").unwrap(), "within a programme"),
            (after("</programme>"), "between elements"),
            (GUIDE.rfind("</tv>").unwrap(), "only its </tv> missing"),
            (GUIDE.find("Not wanted").unwrap(), "within a programme skipped"),
            (GUIDE.find("channel=\"itv.uk\"").unwrap(), "within a tag"),
            (GUIDE.find("<channel id=\"itv.uk\"").unwrap(), "among its channels"),
        ] {
            assert!(matches!(cut(at), Err(ReadError::CutOff)), "cut {why}");
        }
        assert!(cut(GUIDE.len()).is_ok());
        // A provider's `&` alone is read as written.
        let amp = GUIDE.replace("Episode 7", "Tom & Jerry");
        let (_, programs) = read_all(amp.as_bytes(), window(), &["bbc1.uk"]).unwrap();
        assert_eq!(programs[0].subtitle.as_deref(), Some("Tom & Jerry"));
    }

    #[test]
    fn a_guide_cut_anywhere_never_reads_as_whole() {
        // What a provider writes after its end, cut too.
        let trailed = format!("{GUIDE}\n<b>Warning</b>: a &amp; <unclosed");
        // Its root's own tag, until whole, isn't yet a guide.
        let tv = GUIDE.find("<tv ").unwrap();
        let root = tv + GUIDE[tv..].find('>').unwrap();
        let end = GUIDE.rfind("</tv>").unwrap() + "</tv>".len();
        let (_, whole) = read_all(GUIDE.as_bytes(), window(), &["bbc1.uk"]).unwrap();
        for at in 0..=trailed.len() {
            match read_all(&trailed.as_bytes()[..at], window(), &["bbc1.uk"]) {
                Ok((_, programs)) => {
                    assert!(at >= end, "cut at {at} read as a whole guide");
                    assert_eq!(programs, whole, "cut at {at}");
                }
                Err(err) => {
                    assert!(at < end, "cut at {at}, after its end, refused");
                    // Within its root, a cut says so; `<!` alone may be
                    // anything.
                    let bang = trailed[..at].ends_with("<!");
                    assert!(at <= root || bang || matches!(err, ReadError::CutOff), "cut at {at}: {err}");
                }
            }
        }
    }

    #[test]
    fn reading_its_channels_alone_stops_at_its_first_programme() {
        // Opening reads only the channels; the programs' read sees the cut.
        let cut = &GUIDE.as_bytes()[..GUIDE.find("<sub-title>").unwrap()];
        let mut channels = 0;
        assert!(read(cut, 0..0, |_| channels += 1, || None, |_| false).is_ok());
        assert_eq!(channels, 2);
    }

    #[test]
    fn what_comes_after_its_end_is_left_alone() {
        let trailed = format!("{GUIDE}\n<b>Warning</b>: a provider's & <unclosed>");
        let (_, programs) = read_all(trailed.as_bytes(), window(), &["bbc1.uk"]).unwrap();
        assert_eq!(programs.len(), 2);
        let (channels, _) = read_all(r#"<?xml version="1.0"?><tv/>"#.as_bytes(), window(), &[]).unwrap();
        assert!(channels.is_empty(), "a guide of nothing is whole");
        // A `<tv>` within it isn't its end.
        let nested = GUIDE.replace("<new />", "<tv/><tv></tv>");
        let (_, programs) = read_all(nested.as_bytes(), window(), &["bbc1.uk"]).unwrap();
        assert_eq!(programs.len(), 2);
        let cut = &nested[..nested.rfind("</tv>").unwrap()];
        assert!(matches!(read_all(cut.as_bytes(), window(), &["bbc1.uk"]), Err(ReadError::CutOff)));
    }

    #[test]
    fn two_guides_joined_are_read_to_the_first_end_and_said_to_go_on() {
        let joined = format!("{GUIDE}\n{}", GUIDE.replace("bbc1.uk", "itv1.uk"));
        let (channels, programs) = read_all(joined.as_bytes(), window(), &["bbc1.uk", "itv1.uk"]).unwrap();
        assert!(channels.iter().all(|c| c.id.0 != "itv1.uk"), "the second's channels aren't read");
        assert!(programs.iter().all(|p| p.channel.0 == "bbc1.uk"));
        let after = |text: &str| {
            let mut after = AfterEnd::default();
            std::io::copy(&mut text.as_bytes(), &mut after).unwrap();
            after.more
        };
        assert!(!after(" \r\n\t\0\0"), "whitespace and padding alone are nothing more");
        assert!(after("\n<tv>"));
    }

    #[test]
    fn a_gzipped_guide_cut_off_is_refused() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(GUIDE.as_bytes()).unwrap();
        let gz = gz.finish().unwrap();
        let read_gz = |bytes: &[u8]| {
            read_all(std::io::BufReader::new(flate2::bufread::MultiGzDecoder::new(bytes)), window(), &["bbc1.uk"])
        };
        assert_eq!(read_gz(&gz).unwrap().1.len(), 2);
        assert!(matches!(read_gz(&gz[..gz.len() / 2]), Err(ReadError::CutOff)), "its stream stops short");
        // Its data damaged on the way.
        let mut damaged = gz.clone();
        for b in &mut damaged[20..60] {
            *b = !*b;
        }
        assert!(matches!(read_gz(&damaged), Err(ReadError::Unreadable(_))));
        // Damaged where it still reads as XML: its check, after `</tv>`,
        // finds it.
        let mut stored = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
        stored.write_all(GUIDE.as_bytes()).unwrap();
        let mut stored = stored.finish().unwrap();
        assert_eq!(read_gz(&stored).unwrap().1.len(), 2);
        let title = 15 + GUIDE.find("EastEnders").unwrap();
        stored[title] = b'W';
        assert!(matches!(read_gz(&stored), Err(ReadError::Unreadable(_))), "{:?}", read_gz(&stored));
    }

    #[test]
    fn times_are_read_with_their_offsets() {
        assert_eq!(parse_time("19700101000000 +0000"), Some(0));
        assert_eq!(parse_time("19700101010000 +0100"), Some(0));
        assert_eq!(parse_time("19700101000000 -0130"), Some(5_400_000));
        assert_eq!(parse_time("197001010100+0100"), Some(0));
        assert_eq!(parse_time("2026"), None);
        assert_eq!(parse_time("20260231120000 +0000"), None);
        assert_eq!(parse_time("20261029240000 +0000"), None);
        assert_eq!(parse_time("20261029236000 +0000"), None);
        assert_eq!(parse_time("20261029235960 +0000"), parse_time("20261029235959 +0000"));
        assert_eq!(onscreen("1x05"), (Some(1), Some(5)));
    }
}
