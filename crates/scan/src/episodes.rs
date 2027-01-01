//! What an episode's path says (scanning.md#names), following the naming
//! people use for Plex and Jellyfin:
//!
//! - `Show (2019)/Season 01/Show - S01E02 - Title.mkv`, `Specials/…` and
//!   `Season 00/…` for season 0;
//! - `Show (2019)/Show.S01E02.Title.1080p.mkv`, a show's folder without
//!   seasons, and `Show.S01E02.mkv` alone in the location's root;
//! - `1x02`, several episodes in one file as `S01E01-E02` (a range),
//!   `S01E01E02` or `S01E01-02`;
//! - daily shows by date (`Show - 2026-11-22 - Title.mkv`);
//! - a bare number (`Show - 137.mkv`, `Show - E137.mkv`): the episode of
//!   its season folder, or, without one, its absolute number
//!   (catalog.md#show-orders);
//! - ids in the show folder's name as for movies, with TheTVDB's
//!   (`{tvdb-81189}`, `[tvdbid-81189]`);
//! - parts of one episode as `cd1`, `part2`, as for movies.
//!
//! Paths are relative to the location's root, names split by `/`.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::names::{
    JUNK, PART_SUFFIX, clean_title, cut_at_junk, extract_ids, file_stem, fold_case, names, re, spaces, strip_brackets,
    title_and_year,
};

/// The most episodes one file is taken to hold: a range wider than this
/// is a misreading.
const EPISODES_AT_MOST: u32 = 20;

/// What an episode file's path says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeName {
    /// The show's folder, from the location's root; empty for a file that
    /// isn't in one (a flat folder of episodes).
    pub show_folder: String,
    /// The file's own folder, from the location's root, without the season
    /// folders at its end, when that's deeper than the show folder
    /// (`Doctor Who/Torchwood` for `Doctor Who/Torchwood/Season 1/…`):
    /// another show's files may be kept there. Empty otherwise.
    pub folder: String,
    /// The show's title and year, from its folder, else from the file's
    /// name.
    pub show: String,
    pub year: Option<i32>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    /// Its season: from the name, else its season folder. `None` for an
    /// absolute number, a date, or a name without either.
    pub season: Option<u32>,
    /// The episodes it holds, in order: one, or several for a file of
    /// several (`S01E01-E02`). Empty for a date, or a name without numbers.
    pub episodes: Vec<u32>,
    /// `episodes` are absolute numbers, counted across the seasons.
    pub absolute: bool,
    /// A daily show's episode: its air date, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Its title, where the name gives one after its number.
    pub title: Option<String>,
    /// Its number among the files of one episode (`cd1`, `part2`).
    pub part: Option<u32>,
}

/// `S01E02`, `s1e2`, `S01 E02`, `S2026E15`.
static SEASON_EPISODE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:^|[^a-z0-9])s(\d{1,4})[ ._-]?e(\d{1,4})"));
/// More episodes after one: `E02`, `-E02`, ` - E02`.
static MORE_E: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^([ ._]*-[ ._]*|[ ._]*)e(\d{1,4})"));
/// A range's end in digits alone: `-02`, but not `-720p` or `-2026`.
static MORE_DIGITS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^-(\d{1,3})(?:$|[^0-9a-z])"));
/// `1x02`, and a picture's size such as `1920x1080` not.
static CROSS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:^|[^a-z0-9])(\d{1,2})x(\d{2,3})(?:$|[^0-9a-z]|x\d)"));
/// More episodes after one of `1x02`: `x03` or `-03` straight after it,
/// `-1x03`, ` - 1x03`, ` 1x03`; a codec's `x264` after a separator is
/// none, nor a title's number after one (`1x05 - 10 Things`).
static MORE_CROSS: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(?:x|-(?:\d{1,2}x)?|[ ._]*-[ ._]*\d{1,2}x|[ ._]+\d{1,2}x)(\d{2,3})(?:$|[^0-9a-z])"));
/// `Season 2 Episode 5`, `Series 2 Ep 5`.
static SEASON_WORD_EPISODE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(?:^|[^a-z0-9])(?:season|series)[ ._-]*(\d{1,4})[ ._-]*(?:episode|ep|e)[ ._-]*(\d{1,4})(?:$|[^0-9a-z])")
});
/// A date: `2026-11-22`, `2026.11.22`.
static DATE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:^|[^0-9])((?:19|20)\d{2})[-. _](0[1-9]|1[0-2])[-. _](0[1-9]|[12]\d|3[01])(?:$|[^0-9])"));
/// A bare number after a word for one: `E05`, `Ep 5`, `Episode 05`.
static EPISODE_WORD: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)(?:^|[^a-z0-9])(?:e|ep|episode)[ ._-]?(\d{1,4})(?:v\d)?(?:$|[^0-9a-z])"));
/// A bare number after ` - `, as anime is named: `Show - 137`, `137v2`.
static DASH_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i) - (\d{1,4})(?:v\d)?(?:$|[^0-9a-z])"));
/// A name that starts with its number: `01`, `01 - Pilot`, `01. Pilot`.
static LEADING_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"^(\d{1,3})(?:$|[ ._-])"));
/// TheTVDB's id in a name: `{tvdb-81189}`, `[tvdbid-81189]`.
static TVDB_ID: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[\[{(]tvdb(?:id)?[-= ](\d+)[\]})]"));

/// The catalog's, which also ranks shows sharing a folder.
pub use catalog::season_folder;

/// What an episode at `path` in the location at `root` is called, as
/// [`parse_episode`] says: where neither a folder of its own nor its name
/// says which show it is, the location is the show, and names it.
pub fn parse_episode_in(root: &str, path: &str, max_year: i32) -> EpisodeName {
    let mut name = parse_episode(path, max_year);
    if name.show.is_empty() && name.show_folder.is_empty() {
        let location = location_name(root, max_year);
        (name.show, name.year) = (location.title, name.year.or(location.year));
        if (name.tmdb_id, name.tvdb_id, &name.imdb_id) == (None, None, &None) {
            (name.tmdb_id, name.tvdb_id, name.imdb_id) = (location.tmdb_id, location.tvdb_id, location.imdb_id);
        }
    }
    name
}

/// What the folder of a location that is a show says of it.
pub(crate) struct LocationName {
    pub title: String,
    pub year: Option<i32>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub imdb_id: Option<String>,
}

pub(crate) fn location_name(root: &str, max_year: i32) -> LocationName {
    let folder = root.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    let (title, year) = title_and_year(folder, max_year);
    let (tmdb_id, imdb_id) = extract_ids(folder);
    LocationName { title, year, tmdb_id, tvdb_id: tvdb_of(folder), imdb_id }
}

/// What an episode at `path` (from its location's root) is called. Years
/// after `max_year` are taken for part of a title.
pub fn parse_episode(path: &str, max_year: i32) -> EpisodeName {
    let names = names(path);
    let (file, folders) = names.split_last().map_or(("", &[][..]), |(f, rest)| (*f, rest));
    // The deepest folder that is a season's.
    let folder_season = folders.iter().rev().find_map(|f| season_folder(f));
    // The show's folder: the first, unless that's a season's (the location
    // is the show).
    let show_folder = folders.first().filter(|f| season_folder(f).is_none()).copied();
    let (part, stem) = part_of(file_stem(file));

    let mut found = numbers(stem);
    if found.season.is_none() && !found.episodes.is_empty() && found.bare {
        // A bare number is its season folder's episode, else absolute.
        match folder_season {
            Some(season) => found.season = Some(season),
            None => found.absolute = true,
        }
    }
    if found.season.is_none() && found.episodes.is_empty() && found.date.is_none() {
        found.season = folder_season;
    }

    let (mut tmdb_id, mut imdb_id) = extract_ids(stem);
    let mut tvdb_id = tvdb_of(stem);
    let (show, year) = match show_folder {
        Some(folder) => {
            let (t, i) = extract_ids(folder);
            tmdb_id = t.or(tmdb_id);
            imdb_id = i.or(imdb_id);
            tvdb_id = tvdb_of(folder).or(tvdb_id);
            title_and_year(folder, max_year)
        }
        None => {
            let before = &stem[..found.at.min(stem.len())];
            // Nothing before the numbers: the location is the show, whose
            // name the catalog takes from the location's folder.
            title_and_year(before, max_year)
        }
    };
    let title = found.after.map(|after| episode_title(stem, after)).unwrap_or_else(|| {
        // A name without numbers is its own title.
        (found.episodes.is_empty() && found.date.is_none()).then(|| clean_title(&strip_brackets(stem)))
    });
    EpisodeName {
        show_folder: show_folder.unwrap_or_default().to_owned(),
        folder: {
            // Its folders but the season folders it's in, when that's
            // deeper than the show folder.
            let kept = folders.iter().rposition(|f| season_folder(f).is_none()).map_or(0, |at| at + 1);
            if kept > 1 { folders[..kept].join("/") } else { String::new() }
        },
        show: show.nfc().collect(),
        year,
        tmdb_id,
        tvdb_id,
        imdb_id,
        season: found.season,
        episodes: found.episodes,
        absolute: found.absolute,
        date: found.date,
        title: title.filter(|t| !t.is_empty()).map(|t| t.nfc().collect()),
        part,
    }
}

/// The key two files of one episode share, as parts: their folder and name
/// without the part number. A `part` or `pt` counts here whatever the
/// name's year: two episodes named alike have two numbers.
pub fn stack_key(path: &str) -> String {
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    format!("{folder}/{}", fold_case(stack_stem(path)))
}

/// The name of the file at `path` without its extension and part number, in
/// its own case.
pub(crate) fn stack_stem(path: &str) -> &str {
    let file = path.rsplit_once('/').map_or(path, |(_, file)| file);
    part_of(file_stem(file)).1
}

/// A stem's part number, and the stem without it (`DVD5` and `DVD9` are
/// sizes, not numbers).
fn part_of(stem: &str) -> (Option<u32>, &str) {
    let Some(caps) = PART_SUFFIX.captures(stem) else { return (None, stem) };
    let start = caps.get(0).map_or(stem.len(), |m| m.start());
    let word = caps[1].to_ascii_lowercase();
    let joined = caps[0].to_ascii_lowercase().ends_with(&format!("dvd{}", &caps[2]));
    if word == "dvd" && matches!(&caps[2], "5" | "9") && joined {
        return (None, stem);
    }
    let rest = &stem[..start];
    // A name that is only a part's ("Part 1") has no episode left.
    if rest.trim().is_empty() {
        return (None, stem);
    }
    (caps[2].parse().ok().filter(|n| *n > 0), rest)
}

pub(crate) fn tvdb_of(name: &str) -> Option<i64> {
    TVDB_ID.captures(name).and_then(|c| c[1].parse().ok()).filter(|id| *id > 0)
}

/// The numbers a stem gives, where they start and end.
#[derive(Default)]
struct Numbers {
    season: Option<u32>,
    episodes: Vec<u32>,
    absolute: bool,
    date: Option<String>,
    /// A number without a season (`E05`, ` - 05`).
    bare: bool,
    /// Where the numbers start: the show's title is before.
    at: usize,
    /// Where they end: the episode's title is after.
    after: Option<usize>,
}

fn numbers(stem: &str) -> Numbers {
    // A release group in brackets (`[Group] Show - 05 [1080p]`) holds no
    // numbers that count: blanked to spaces, so places in it still hold.
    // A season's and an episode's number together count even in brackets
    // (`Show - [02x05] - Title`), where nothing outside them does.
    let blank = blank_brackets(stem);
    let text = blank.as_str();
    if let Some(found) = season_and_episode(text).or_else(|| season_and_episode(stem)) {
        return found;
    }
    if let Some(caps) = DATE.captures(text) {
        let (Some(y), Some(m), Some(d)) = (caps.get(1), caps.get(2), caps.get(3)) else { return Numbers::default() };
        if valid_date(y.as_str(), m.as_str(), d.as_str()) {
            return Numbers {
                date: Some(format!("{}-{}-{}", y.as_str(), m.as_str(), d.as_str())),
                at: y.start(),
                after: Some(d.end()),
                ..Numbers::default()
            };
        }
    }
    let bare = |caps: regex::Captures<'_>, at: usize| -> Option<Numbers> {
        let number = caps.get(1)?;
        let n: u32 = number.as_str().parse().ok()?;
        // A year isn't an episode's number.
        if number.as_str().len() == 4 && (1900..=2100).contains(&n) {
            return None;
        }
        // A version after the number (`137v2`) is no title's.
        let rest = &text.as_bytes()[number.end()..];
        let version = rest.len() >= 2 && rest[0].eq_ignore_ascii_case(&b'v') && rest[1].is_ascii_digit();
        let end = number.end() + if version { 2 } else { 0 };
        Some(Numbers { episodes: vec![n], bare: true, at, after: Some(end), ..Numbers::default() })
    };
    if let Some(found) = EPISODE_WORD.captures(text).and_then(|c| {
        let at = c.get(0).map_or(0, |m| start_of(text, m.start()));
        bare(c, at)
    }) {
        return found;
    }
    if let Some(found) = DASH_NUMBER.captures(text).and_then(|c| {
        let at = c.get(0).map_or(0, |m| m.start());
        bare(c, at)
    }) {
        return found;
    }
    if let Some(found) = LEADING_NUMBER.captures(text).and_then(|c| bare(c, 0)) {
        return found;
    }
    Numbers { at: text.len(), ..Numbers::default() }
}

/// A season's and an episode's numbers in `text`: `S01E02`, `Season 1
/// Episode 2`, `1x02`, with the episodes after the first.
fn season_and_episode(text: &str) -> Option<Numbers> {
    if let Some(caps) = SEASON_EPISODE.captures(text) {
        let (Some(whole), Some(s), Some(e)) = (caps.get(0), caps.get(1), caps.get(2)) else {
            return None;
        };
        let first: u32 = e.as_str().parse().unwrap_or(0);
        let (episodes, end) = more(text, whole.end(), first, &MORE_E, true);
        return Some(Numbers {
            season: s.as_str().parse().ok(),
            episodes,
            at: start_of(text, whole.start()),
            after: Some(end),
            ..Numbers::default()
        });
    }
    if let Some(caps) = CROSS.captures(text) {
        let (Some(whole), Some(s), Some(e)) = (caps.get(0), caps.get(1), caps.get(2)) else {
            return None;
        };
        let first: u32 = e.as_str().parse().unwrap_or(0);
        let end = e.end();
        let (episodes, end) = more(text, end, first, &MORE_CROSS, false);
        return Some(Numbers {
            season: s.as_str().parse().ok(),
            episodes,
            at: start_of(text, whole.start()),
            after: Some(end),
            ..Numbers::default()
        });
    }
    if let Some(caps) = SEASON_WORD_EPISODE.captures(text) {
        let (Some(whole), Some(s), Some(e)) = (caps.get(0), caps.get(1), caps.get(2)) else { return None };
        return Some(Numbers {
            season: s.as_str().parse().ok(),
            episodes: vec![e.as_str().parse().ok()?],
            at: start_of(text, whole.start()),
            after: Some(e.end()),
            ..Numbers::default()
        });
    }
    None
}

/// The start of a match whose pattern takes the character before it as a
/// boundary: past that character.
fn start_of(text: &str, at: usize) -> usize {
    match text[at..].chars().next() {
        Some(c) if !c.is_alphanumeric() => at + c.len_utf8(),
        _ => at,
    }
}

/// The episodes after the first one: each `more` finds; a dash before one
/// makes a range (`S01E01-E03` is 1, 2 and 3) where `ranges`, and digits
/// alone after a dash end a range (`S01E01-03`).
fn more(text: &str, mut end: usize, first: u32, more: &Regex, ranges: bool) -> (Vec<u32>, usize) {
    let mut episodes = vec![first];
    loop {
        let rest = &text[end..];
        let next = more.captures(rest).and_then(|c| {
            // A dash anywhere before the number makes a range; the number
            // is the last group.
            let n = c.get(c.len() - 1)?;
            let dash = rest[..n.start()].contains('-');
            Some((dash, n.as_str().parse::<u32>().ok()?, n.end()))
        });
        let next = next.or_else(|| {
            ranges.then(|| MORE_DIGITS.captures(rest)).flatten().and_then(|c| {
                let n = c.get(1)?;
                Some((true, n.as_str().parse::<u32>().ok()?, n.end()))
            })
        });
        let Some((dash, n, len)) = next else { break };
        let last = episodes.last().copied().unwrap_or(first);
        if n <= last {
            break;
        }
        if dash && n - last <= EPISODES_AT_MOST {
            episodes.extend(last + 1..=n);
        } else {
            episodes.push(n);
        }
        end += len;
        if episodes.len() as u32 > EPISODES_AT_MOST {
            episodes.truncate(EPISODES_AT_MOST as usize);
            break;
        }
    }
    (episodes, end)
}

fn valid_date(y: &str, m: &str, d: &str) -> bool {
    let (Ok(y), Ok(m), Ok(d)) = (y.parse::<i64>(), m.parse::<i64>(), d.parse::<i64>()) else { return false };
    context::time::days_from_civil(y, m, d).is_some()
}

/// Brackets and braces and what's in them as spaces, the same length.
fn blank_brackets(stem: &str) -> String {
    let mut out = String::with_capacity(stem.len());
    let mut depth = 0_u32;
    for c in stem.chars() {
        match c {
            '[' | '{' => {
                depth += 1;
                out.extend(std::iter::repeat_n(' ', c.len_utf8()));
            }
            ']' | '}' if depth > 0 => {
                depth -= 1;
                out.extend(std::iter::repeat_n(' ', c.len_utf8()));
            }
            c if depth > 0 => out.extend(std::iter::repeat_n(' ', c.len_utf8())),
            c => out.push(c),
        }
    }
    out
}

/// The title after an episode's numbers: release details cut off.
fn episode_title(stem: &str, after: usize) -> Option<String> {
    let rest = stem.get(after..)?;
    let rest = spaces(&strip_brackets(rest));
    let rest = rest
        .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '.' | '_' | ':' | '–' | ']' | ')' | '}'));
    if rest.is_empty() || JUNK.find(rest).is_some_and(|m| m.start() == 0) {
        return None;
    }
    let title = clean_title(cut_at_junk(rest));
    (!title.is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX_YEAR: i32 = 2028;

    fn episode(path: &str) -> EpisodeName {
        parse_episode(path, MAX_YEAR)
    }

    #[test]
    fn a_folder_in_the_show_folder_that_isnt_a_seasons_is_kept() {
        assert_eq!(episode("Doctor Who/Torchwood/Torchwood - S01E01.mkv").folder, "Doctor Who/Torchwood");
        assert_eq!(episode("Doctor Who/Season 2/Doctor Who - S02E01.mkv").folder, "");
        assert_eq!(episode("Doctor Who/Doctor Who - S02E01.mkv").folder, "");
        assert_eq!(episode("Doctor Who/Torchwood/Season 1/Torchwood - S01E01.mkv").folder, "Doctor Who/Torchwood");
        assert_eq!(episode("Season 1/Show - S01E01.mkv").folder, "");
    }

    #[test]
    fn every_pattern_compiles() {
        for pattern in [
            &SEASON_EPISODE,
            &SEASON_WORD_EPISODE,
            &MORE_E,
            &MORE_DIGITS,
            &CROSS,
            &MORE_CROSS,
            &DATE,
            &EPISODE_WORD,
            &DASH_NUMBER,
            &LEADING_NUMBER,
            &TVDB_ID,
        ] {
            LazyLock::force(pattern);
        }
    }

    #[test]
    fn a_show_folder_with_seasons() {
        let e = episode("Slow Horses (2022)/Season 01/Slow Horses - S01E02 - Failure's Contagious.mkv");
        assert_eq!(e.show_folder, "Slow Horses (2022)");
        assert_eq!((e.show.as_str(), e.year), ("Slow Horses", Some(2022)));
        assert_eq!((e.season, e.episodes.as_slice(), e.absolute), (Some(1), &[2][..], false));
        assert_eq!(e.title.as_deref(), Some("Failure's Contagious"));
        assert_eq!(e.part, None);
    }

    #[test]
    fn specials_are_season_0() {
        let e = episode("Doctor Who (2005)/Specials/Doctor Who - S00E03 - The Runaway Bride.mkv");
        assert_eq!((e.season, e.episodes.as_slice()), (Some(0), &[3][..]));
        let e = episode("Doctor Who (2005)/Specials/The Runaway Bride.mkv");
        assert_eq!((e.season, e.episodes.as_slice()), (Some(0), &[][..]));
        assert_eq!(e.title.as_deref(), Some("The Runaway Bride"));
        assert_eq!(season_folder("Season 00"), Some(0));
        assert_eq!(season_folder("Series 2"), Some(2));
        assert_eq!(season_folder("S03"), Some(3));
        assert_eq!(season_folder("Seasonal"), None);
    }

    #[test]
    fn a_show_folder_without_seasons_and_release_names() {
        let e = episode("The Office (US)/The.Office.US.S02E01.The.Dundies.1080p.WEB-DL.x264.mkv");
        assert_eq!(e.show, "The Office (US)");
        assert_eq!((e.season, e.episodes.as_slice()), (Some(2), &[1][..]));
        assert_eq!(e.title.as_deref(), Some("The Dundies"));
    }

    #[test]
    fn a_flat_folder_names_the_show_in_each_file() {
        let e = episode("Severance.2022.S01E01.Good.News.About.Hell.2160p.mkv");
        assert_eq!(e.show_folder, "");
        assert_eq!((e.show.as_str(), e.year), ("Severance", Some(2022)));
        assert_eq!((e.season, e.episodes.as_slice()), (Some(1), &[1][..]));
        assert_eq!(e.title.as_deref(), Some("Good News About Hell"));
        let e = episode("Season 2/Andor - 2x03 - Harvest.mkv");
        assert_eq!(e.show_folder, "");
        assert_eq!((e.show.as_str(), e.season, e.episodes.as_slice()), ("Andor", Some(2), &[3][..]));
    }

    #[test]
    fn several_episodes_in_one_file() {
        let numbers = |path: &str| episode(path).episodes;
        assert_eq!(numbers("Show/Season 1/Show - S01E01-E02 - Pilot.mkv"), [1, 2]);
        assert_eq!(numbers("Show/Season 1/Show - S01E01E02.mkv"), [1, 2]);
        assert_eq!(numbers("Show/Season 1/Show - S01E01-E03.mkv"), [1, 2, 3]);
        assert_eq!(numbers("Show/Season 1/Show - S01E01-03.mkv"), [1, 2, 3]);
        assert_eq!(numbers("Show/Season 1/Show - S01E01 - E02.mkv"), [1, 2]);
        assert_eq!(numbers("Show/Season 1/Show - 1x01-1x02.mkv"), [1, 2]);
        // Release details aren't episodes.
        assert_eq!(numbers("Show/Season 1/Show.S01E01-720p.mkv"), [1]);
        assert_eq!(numbers("Show/Season 1/Show.S01E05.1920x1080.mkv"), [5]);
        // A range wider than a file holds isn't one.
        assert_eq!(numbers("Show/Season 1/Show - S01E01-E99.mkv"), [1, 99]);
    }

    #[test]
    fn cross_numbers_and_their_lookalikes() {
        let e = episode("Show/Show - 1x02.mkv");
        assert_eq!((e.season, e.episodes.as_slice()), (Some(1), &[2][..]));
        let e = episode("Show/Show 1920x1080.mkv");
        assert!(e.episodes.is_empty());
    }

    #[test]
    fn daily_shows_by_date() {
        let e = episode("The Daily Show/Season 2026/The Daily Show - 2026-11-22 - Guest.mkv");
        assert_eq!(e.date.as_deref(), Some("2026-11-22"));
        assert_eq!((e.season, e.episodes.as_slice()), (None, &[][..]));
        assert_eq!(e.title.as_deref(), Some("Guest"));
        assert_eq!(episode("Show/Show.2026.02.30.mkv").date, None);
        assert_eq!(episode("Show/Show.2024.02.29.mkv").date.as_deref(), Some("2024-02-29"));
    }

    #[test]
    fn a_bare_number_is_its_season_folders_else_absolute() {
        let e = episode("One Piece/[Group] One Piece - 1071 [1080p].mkv");
        assert_eq!((e.season, e.episodes.as_slice(), e.absolute), (None, &[1071][..], true));
        assert_eq!(e.show, "One Piece");
        let e = episode("Show/Season 2/05 - The Fifth.mkv");
        assert_eq!((e.season, e.episodes.as_slice(), e.absolute), (Some(2), &[5][..], false));
        assert_eq!(e.title.as_deref(), Some("The Fifth"));
        let e = episode("Show/Show - E137.mkv");
        assert_eq!((e.episodes.as_slice(), e.absolute), (&[137][..], true));
        // A year isn't one.
        let e = episode("Show/Show - 2019.mkv");
        assert!(e.episodes.is_empty());
    }

    #[test]
    fn ids_in_the_show_folder() {
        let e = episode("Lost (2004) {tvdb-73739}/Season 1/Lost - S01E01.mkv");
        assert_eq!((e.show.as_str(), e.year, e.tvdb_id), ("Lost", Some(2004), Some(73739)));
        let e = episode("Lost (2004) [tmdbid-4607]/Lost - S01E01.mkv");
        assert_eq!(e.tmdb_id, Some(4607));
        let e = episode("Lost (2004) [imdbid-tt0411008]/Lost - S01E01.mkv");
        assert_eq!(e.imdb_id.as_deref(), Some("tt0411008"));
    }

    #[test]
    fn parts_of_one_episode_share_a_key() {
        let one = episode("Show/Season 1/Show - S01E05 - Finale - pt1.mkv");
        let two = episode("Show/Season 1/Show - S01E05 - Finale - pt2.mkv");
        assert_eq!((one.part, two.part), (Some(1), Some(2)));
        assert_eq!(one.episodes, two.episodes);
        assert_eq!(
            stack_key("Show/Season 1/Show - S01E05 - Finale - pt1.mkv"),
            stack_key("Show/Season 1/Show - S01E05 - Finale - pt2.mkv")
        );
        assert_ne!(stack_key("Show/Season 1/Show - S01E05.mkv"), stack_key("Show/Season 1/Show - S01E06.mkv"));
    }

    #[test]
    fn a_name_without_numbers_is_titled_from_the_file() {
        let e = episode("Show (2020)/Season 1/Behind the scenes.mkv");
        assert_eq!((e.season, e.episodes.as_slice()), (Some(1), &[][..]));
        assert_eq!(e.title.as_deref(), Some("Behind the scenes"));
    }

    #[test]
    fn any_name_reads() {
        for path in ["", "/", "S", "s1e", "x", "-", "1x", "[", "]]", "S01E01-", "S01E01E", "2026-01-01", "é/É"] {
            let _ = episode(path);
            let _ = stack_key(path);
        }
    }

    #[test]
    fn a_codec_after_a_number_is_no_episode() {
        let name = episode("Show/Show.1x05.x264-GRP.mkv");
        assert_eq!((name.season, name.episodes.as_slice()), (Some(1), [5].as_slice()));
        let name = episode("Show/Show - 1x05 - x265.mkv");
        assert_eq!(name.episodes, [5]);
        let name = episode("Show/Show.1x05x06.mkv");
        assert_eq!(name.episodes, [5, 6], "straight after it, another episode");
        let name = episode("Show/Show - 1x05-1x06 - Title.mkv");
        assert_eq!((name.episodes.as_slice(), name.title.as_deref()), ([5, 6].as_slice(), Some("Title")));
        let name = episode("Show/Show - 1x05-07.mkv");
        assert_eq!(name.episodes, [5, 6, 7]);
        let name = episode("Show/Show.1x05x07-Title.mkv");
        assert_eq!(name.episodes, [5, 7], "a dash after the second isn't a range");
        // A title's number isn't another episode.
        let name = episode("Show/Show - 1x05 - 10 Things I Hate.mkv");
        assert_eq!((name.episodes.as_slice(), name.title.as_deref()), ([5].as_slice(), Some("10 Things I Hate")));
        let name = episode("Show/Show - 1x05 - 100 Days.mkv");
        assert_eq!(name.episodes, [5]);
    }

    #[test]
    fn numbers_in_brackets_count_when_theyre_a_season_and_an_episode() {
        let name = episode("Show/Season 2/Show - [02x05] - Title.avi");
        assert_eq!((name.season, name.episodes.as_slice()), (Some(2), [5].as_slice()));
        assert_eq!(name.title.as_deref(), Some("Title"));
        let name = episode("Show/Show [S01E05].mkv");
        assert_eq!((name.season, name.episodes.as_slice()), (Some(1), [5].as_slice()));
        // A group's numbers alone still don't.
        let name = episode("Show/[Group 2] Show - 07 [1080p].mkv");
        assert_eq!((name.episodes.as_slice(), name.absolute), ([7].as_slice(), true));
    }

    #[test]
    fn season_and_episode_written_as_words() {
        let name = episode("Show/Show Season 2 Episode 5.mkv");
        assert_eq!((name.season, name.episodes.as_slice(), name.absolute), (Some(2), [5].as_slice(), false));
    }

    #[test]
    fn a_location_that_is_the_show_names_it() {
        let root = "/media/Severance (2022) {tmdb-95396} {tvdb-371980}/";
        let name = parse_episode_in(root, "Season 1/S01E02.mkv", 2028);
        assert_eq!((name.show.as_str(), name.year), ("Severance", Some(2022)));
        assert_eq!((name.tmdb_id, name.tvdb_id, name.imdb_id), (Some(95396), Some(371980), None));
        // A name of its own, in its folder or its file, is the show's.
        for path in ["Kestrel/Season 1/S01E02.mkv", "Season 1/Kestrel S01E02.mkv"] {
            let name = parse_episode_in(root, path, 2028);
            assert_eq!((name.show.as_str(), name.year, name.tmdb_id), ("Kestrel", None, None), "{path}");
        }
    }

    #[test]
    fn a_location_that_is_the_show_leaves_its_name_to_the_catalog() {
        let first = episode("Season 1/01 - Good News.mkv");
        let second = episode("Season 1/S01E02.mkv");
        assert_eq!((first.show.as_str(), second.show.as_str()), ("", ""), "one show, the location's");
        assert_eq!(first.show_folder, "");
    }
}
