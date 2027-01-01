// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/library/parse.rs and walk.rs
// (https://github.com/pley-media-server/pley, commit 224a4fff5), Copyright (c)
// 2026 the Pley authors: their movie parts; and the fuzz test of names from
// parse.rs at commit 58a033afd.
//! What a movie's path says (scanning.md#names): its title and year, ids
//! written in it, its edition, which part of a stack it is, and whether
//! it's bonus material, following the naming people use for Plex and
//! Jellyfin:
//!
//! - `Movies/The Matrix (1999)/The Matrix (1999) - 1080p.mkv`
//! - `The.Matrix.1999.1080p.BluRay.x264.mkv`
//! - `Inception (2010) {tmdb-27205}/Inception.mkv`, `[imdbid-tt1375666]`
//! - `Blade Runner (1982) {edition-Final Cut}.mkv`, `Heat (1995) - Director's Cut.mkv`
//! - `Heat (1995)/Heat (1995) - cd1.avi`
//! - `Heat (1995)/Trailers/…`, `Heat (1995)-trailer.mkv`
//!
//! Paths are relative to the location's root, names split by `/`.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

/// What a movie file's path says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieName {
    pub title: String,
    pub year: Option<i32>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    /// As it's shown: "Director's Cut".
    pub edition: Option<String>,
    /// Its number in a stack (`cd1`, `part2`), where it's one.
    pub part: Option<u32>,
}

/// Kinds of bonus material (Plex's extra types; catalog.md#kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtraKind {
    Trailer,
    BehindTheScenes,
    DeletedScene,
    Featurette,
    Interview,
    Scene,
    Short,
    Other,
}

impl ExtraKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ExtraKind::Trailer => "trailer",
            ExtraKind::BehindTheScenes => "behind_the_scenes",
            ExtraKind::DeletedScene => "deleted_scene",
            ExtraKind::Featurette => "featurette",
            ExtraKind::Interview => "interview",
            ExtraKind::Scene => "scene",
            ExtraKind::Short => "short",
            ExtraKind::Other => "other",
        }
    }

    /// A bonus-material folder name (lower case).
    fn from_folder(name: &str) -> Option<Self> {
        Some(match name {
            "trailers" => ExtraKind::Trailer,
            "behind the scenes" => ExtraKind::BehindTheScenes,
            "deleted scenes" => ExtraKind::DeletedScene,
            "featurettes" => ExtraKind::Featurette,
            "interviews" => ExtraKind::Interview,
            "scenes" => ExtraKind::Scene,
            "shorts" => ExtraKind::Short,
            "extras" | "other" | "bonus" | "special features" | "specials features" => ExtraKind::Other,
            _ => return None,
        })
    }

    /// A file named with a bonus-material suffix (`…-trailer`). Only
    /// `trailer` is matched in any case and after `.` or `_` too; the
    /// others must be Plex's lower-case `-suffix`, so that release groups
    /// (`…x264-SCENE`) aren't taken for extras.
    fn from_stem(stem: &str) -> Option<Self> {
        const SUFFIXES: &[(&str, ExtraKind)] = &[
            ("-behindthescenes", ExtraKind::BehindTheScenes),
            ("-deleted", ExtraKind::DeletedScene),
            ("-featurette", ExtraKind::Featurette),
            ("-interview", ExtraKind::Interview),
            ("-scene", ExtraKind::Scene),
            ("-short", ExtraKind::Short),
            ("-other", ExtraKind::Other),
        ];
        let lower = stem.to_ascii_lowercase();
        if ["-trailer", ".trailer", "_trailer"].iter().any(|tail| lower.ends_with(tail)) {
            return Some(ExtraKind::Trailer);
        }
        SUFFIXES.iter().find(|(tail, _)| stem.ends_with(tail)).map(|(_, kind)| *kind)
    }
}

pub(crate) static YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"\b((?:19|20)\d{2})\b"));
pub(crate) static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:2160p|1440p|1080p|1080i|720p|576p|480p|4k|uhd|hdr10\+?|hdr|dv|dovi|sdr|blu-?ray|bdrip|brrip|bdremux|webrip|web-?dl|webdl|hdtv|pdtv|dvdrip|dvdscr|dvd|hdrip|remux|x264|x265|h\.?264|h\.?265|hevc|avc|xvid|divx|aac(?:2\.0|5\.1)?|ac3|eac3|ddp?5\.1|dts(?:-hd)?|truehd|atmos|flac|10bit|8bit|proper|repack|rerip|extended|unrated|internal|limited|multi|dubbed|subbed|imax|amzn|nf|dsnp|hmax|atvp|hulu|criterion)\b",
    )
});
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| re(r"\[[^\]]*\]|\{[^}]*\}"));
static TMDB_ID: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[\[{(]tmdb(?:id)?[-= ](\d+)[\]})]"));
static IMDB_ID: LazyLock<Regex> = LazyLock::new(|| re(r"\b(tt\d{7,9})\b"));
/// Plex's edition tag: `Blade Runner (1982) {edition-Final Cut}`.
static EDITION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\{edition-([^}]+)\}"));
/// Words that name an edition of a film: `Director's Cut`, `Extended
/// Edition`, `Unrated`, `Remastered`, `25th Anniversary Edition`, `IMAX`.
/// Words alone that are as likely a title's (`Final`, `Special`) only count
/// with the word after them.
const EDITION_WORDS: &str = concat!(
    r"(?:director(?:['’]?s)?[ ._-]+cut",
    r"|(?:extended|theatrical|unrated)(?:[ ._-]+(?:cut|edition|version))?",
    r"|(?:ultimate|final)[ ._-]+cut",
    r"|(?:ultimate|special|collector(?:['’]?s)?)[ ._-]+edition",
    r"|\d{1,3}(?:st|nd|rd|th)[ ._-]+anniversary(?:[ ._-]+edition)?|anniversary[ ._-]+edition",
    r"|uncut|remaster(?:ed)?|imax(?:[ ._-]+edition)?)"
);
/// One edition, or several in a row that name one together (`Unrated
/// Director's Cut`).
static EDITIONS: LazyLock<String> = LazyLock::new(|| format!(r"{EDITION_WORDS}(?:[ ._-]+{EDITION_WORDS})*"));
static EDITION_IN: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)\b{}\b", *EDITIONS)));
static EDITION_START: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i)^{}\b", *EDITIONS)));
/// What is in brackets, parentheses or braces.
static GROUPS: LazyLock<Regex> = LazyLock::new(|| re(r"\[([^\]]*)\]|\(([^)]*)\)|\{([^}]*)\}"));
pub(crate) static PART_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)[ ._-]+(cd|dvd|disc|disk|part|pt)[ ._-]?(\d{1,2})$"));

/// A pattern of this file's: constants, each built by a test.
#[allow(clippy::expect_used, reason = "the patterns are constants, and a test builds every one")]
pub(crate) fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern")
}

/// The names of `path`, from its root.
pub(crate) fn names(path: &str) -> Vec<&str> {
    path.split('/').filter(|n| !n.is_empty()).collect()
}

/// A file's name without its extension.
pub(crate) fn file_stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// Release names use dots or underscores as spaces ("The.Matrix.1999").
pub(crate) fn spaces(s: &str) -> String {
    let dots = s.matches(['.', '_']).count();
    let spaces = s.matches(' ').count();
    let s = if dots > spaces { s.replace(['_', '.'], " ") } else { s.replace('_', " ") };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The last tidying of a title.
pub(crate) fn clean_title(s: &str) -> String {
    let separator = |c: char| c.is_whitespace() || matches!(c, '-' | '–' | '(' | '[' | ',' | '_' | ':');
    let s = spaces(s);
    let mut s = s.trim_start_matches(|c: char| separator(c) || c == '.').trim_end_matches(separator);
    // A final dot after a letter is part of the title ("Sherlock Jr.",
    // "Crazy, Stupid, Love."); a stray one isn't.
    while let Some(rest) = s.strip_suffix('.') {
        if rest.ends_with(char::is_alphanumeric) {
            break;
        }
        s = rest.trim_end_matches(separator);
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn strip_brackets(s: &str) -> String {
    BRACKETS.replace_all(s, " ").into_owned()
}

pub(crate) fn cut_at_junk(s: &str) -> &str {
    match JUNK.find(s) {
        Some(m) if m.start() > 0 => &s[..m.start()],
        _ => s,
    }
}

/// `"The Matrix (1999) - 1080p"` → `("The Matrix", Some(1999))`.
pub(crate) fn title_and_year(raw: &str, max_year: i32) -> (String, Option<i32>) {
    let s = spaces(&strip_brackets(raw));
    match year_in(&s, max_year) {
        Some((start, _, year)) => {
            let title = clean_title(&s[..start]);
            if title.is_empty() { (clean_title(cut_at_junk(&s)), Some(year)) } else { (title, Some(year)) }
        }
        None => (clean_title(cut_at_junk(&s)), None),
    }
}

/// The year a name (without its brackets, spaced) gives, where it starts
/// and ends: the last one after the start of it.
fn year_in(s: &str, max_year: i32) -> Option<(usize, usize, i32)> {
    let mut chosen = None;
    for caps in YEAR.captures_iter(s) {
        let Some(m) = caps.get(1) else { continue };
        let year: i32 = m.as_str().parse().unwrap_or(0);
        if m.start() > 0 && (1900..=max_year).contains(&year) {
            chosen = Some((m.start(), m.end(), year));
        }
    }
    chosen
}

/// An edition's words as they're shown: `directors.cut` → "Director's Cut".
fn edition_name(words: &str) -> String {
    words
        .split([' ', '.', '_', '-'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let lower = word.to_lowercase();
            if lower.starts_with("director") {
                "Director's".to_owned()
            } else if lower.starts_with("collector") {
                "Collector's".to_owned()
            } else if lower == "imax" {
                "IMAX".to_owned()
            } else {
                let mut chars = lower.chars();
                chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The edition `text` names when it names nothing else, release details
/// after it aside (`Director's Cut 1080p`).
fn edition_alone(text: &str) -> Option<String> {
    let separator = |c: char| c.is_whitespace() || matches!(c, '-' | '.' | '_' | ',');
    let text = text.trim_matches(separator);
    // Release details may begin with one of an edition's words (`Extended
    // 1080p`), so they're what follows the edition, not what a cut at the
    // first of them leaves.
    let words = EDITION_START.find(text)?;
    let rest = text[words.end()..].trim_start_matches(separator);
    (rest.is_empty() || JUNK.find(rest).is_some_and(|junk| junk.start() == 0)).then(|| edition_name(words.as_str()))
}

/// The edition a movie's name gives in words, apart from its title: after
/// its year, or without one, after where release details begin; alone in
/// brackets or parentheses; or without a year, alone after ` - `. Words
/// before a year are the title's ("The Final Cut (2004)").
fn edition_words(name: &str, max_year: i32) -> Option<String> {
    let s = spaces(&strip_brackets(name));
    let year = year_in(&s, max_year);
    let details = match year {
        Some((_, end, _)) => Some(end),
        None => JUNK.find(&s).map(|m| m.start()).filter(|start| *start > 0),
    };
    if let Some(found) = details.and_then(|start| EDITION_IN.find(&s[start..])) {
        return Some(edition_name(found.as_str()));
    }
    let grouped =
        GROUPS.captures_iter(name).find_map(|c| c.iter().skip(1).flatten().find_map(|g| edition_alone(g.as_str())));
    grouped.or_else(|| year.is_none().then(|| s.rsplit_once(" - ").and_then(|(_, rest)| edition_alone(rest))).flatten())
}

/// A title without a year, less an edition set apart at its end
/// (`Film - Director's Cut`, `Film (Uncut)`); the title itself when that
/// would leave nothing.
fn without_edition(title: &str) -> String {
    let rest = if let Some(open) = title.strip_suffix(')').and_then(|t| t.rfind('(')) {
        edition_alone(&title[open + 1..title.len() - 1]).map(|_| &title[..open])
    } else {
        title.rsplit_once(" - ").and_then(|(left, right)| edition_alone(right).map(|_| left))
    };
    rest.map(clean_title).filter(|t| !t.is_empty()).unwrap_or_else(|| title.to_owned())
}

/// The edition after the title of the folder a file is in, when the file
/// is named as that film and the edition, without a year
/// (`Film/Film Directors Cut.mkv`).
fn edition_after_folder(stem: &str, folder: &str, max_year: i32) -> Option<String> {
    let (title, year) = title_and_year(stem, max_year);
    if year.is_some() {
        return None;
    }
    let (folder, _) = title_and_year(folder, max_year);
    // Both as one character an accent, as a Mac writes "é" as two in its
    // names: "e" and its accent key as "e" and an accent, not "é".
    let (title, folder): (String, String) = (title.nfc().collect(), folder.nfc().collect());
    edition_alone(&title[prefix_end(&title, &folder)?..])
}

/// Where `name` ends at the start of `text`, compared as
/// [`normalize_key`] does; `None` when `text` doesn't start with it as whole
/// words ("Lost" doesn't start "Lostboys").
fn prefix_end(text: &str, name: &str) -> Option<usize> {
    let wanted = normalize_key(name);
    if wanted.is_empty() {
        return None;
    }
    // `text` is keyed a character at a time, each key the last one and
    // more, so the first end whose key is `wanted` is found in one pass,
    // which stops where the key no longer starts `wanted`: keying each
    // prefix anew took a second for a long name in a debug build.
    let mut key = Key::default();
    for (i, c) in text.char_indices() {
        key.push(c);
        if key.out == wanted {
            let end = i + c.len_utf8();
            let more = |c: char| c.is_alphanumeric() || is_combining_mark(c);
            return (!text[end..].starts_with(more)).then_some(end);
        }
        if !wanted.starts_with(key.out.as_str()) {
            return None;
        }
    }
    None
}

/// Lower-case letters ([`fold_char`]) and digits, words apart by one space:
/// `"The.Office (US)!"` → `"the office us"`. Apostrophes go, so "Gray's" is
/// "grays"; a combining mark stays with the letter before it (`"m\u{301}"`).
pub fn normalize_key(value: &str) -> String {
    let mut key = Key { out: String::with_capacity(value.len()), pending_space: false };
    value.chars().for_each(|c| key.push(c));
    key.out
}

/// A key as [`normalize_key`] makes it, a character at a time.
#[derive(Default)]
struct Key {
    out: String,
    pending_space: bool,
}

impl Key {
    fn push(&mut self, ch: char) {
        if ch.is_alphanumeric() {
            if self.pending_space && !self.out.is_empty() {
                self.out.push(' ');
            }
            self.pending_space = false;
            self.out.extend(fold_char(ch));
        } else if is_combining_mark(ch) {
            // Part of the letter it follows, which no other letter is: a
            // word's end only where it follows none.
            if !self.pending_space && !self.out.is_empty() {
                self.out.push(ch);
            }
        } else if ch == '\'' || ch == '\u{2019}' {
            // "Gray's" and "Greys" match.
        } else {
            self.pending_space = true;
        }
    }
}

pub(crate) fn extract_ids(s: &str) -> (Option<i64>, Option<String>) {
    let tmdb = TMDB_ID.captures(s).and_then(|c| c[1].parse().ok()).filter(|id| *id > 0);
    let imdb = IMDB_ID.captures(s).map(|c| c[1].to_owned());
    (tmdb, imdb)
}

/// The edition a file is tagged with (`{edition-Director's Cut}`), in its
/// name or its folder's, else the one its name or its folder's gives in
/// words (`Film (2010) - Director's Cut`, see [`edition_words`]).
fn edition(stem: &str, folder: Option<&str>, max_year: i32) -> Option<String> {
    let tagged = |name: &str| EDITION.captures(name).map(|c| c[1].trim().to_owned()).filter(|e| !e.is_empty());
    tagged(stem)
        .or_else(|| folder.and_then(tagged))
        .or_else(|| edition_words(stem, max_year))
        .or_else(|| folder.and_then(|folder| edition_after_folder(stem, folder, max_year)))
        .or_else(|| folder.and_then(|folder| edition_words(folder, max_year)))
}

fn is_generic_name(stem: &str) -> bool {
    is_generic_word(stem) || stem.chars().all(|c| c.is_ascii_digit() || c == '_' || c == '-')
}

/// A name a disc rip or a camera gives every file: never a film's title.
fn is_generic_word(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    matches!(lower.as_str(), "movie" | "video" | "film" | "main" | "feature" | "title" | "untitled")
        || lower.starts_with("title_t")
}

/// A stem's part number (`Heat - cd2` → 2), and the stem without it
/// (`DVD5` and `DVD9` aren't numbers). A
/// "part" or "pt" is a disc's only when the name or its `folder` gives a
/// year: `… Deathly Hallows - Part 1` and `- Part 2` are two films.
fn part_of<'a>(stem: &'a str, folder: Option<&str>) -> (Option<u32>, &'a str) {
    let Some(caps) = PART_SUFFIX.captures(stem) else { return (None, stem) };
    let start = caps.get(0).map_or(stem.len(), |m| m.start());
    let rest = &stem[..start];
    let word = caps[1].to_ascii_lowercase();
    if (word == "part" || word == "pt") && !YEAR.is_match(rest) && !folder.is_some_and(|f| YEAR.is_match(f)) {
        return (None, stem);
    }
    // DVD5 and DVD9, written as one word, are a release's discs' sizes,
    // not its numbers; `DVD 5` is a disc.
    let joined = caps[0].to_ascii_lowercase().ends_with(&format!("dvd{}", &caps[2]));
    if word == "dvd" && matches!(&caps[2], "5" | "9") && joined {
        return (None, stem);
    }
    (caps[2].parse().ok().filter(|n| *n > 0), rest)
}

/// Whether a folder's files can share its NFO and pictures. A single
/// file needs no name comparison, and two different movies settle it.
pub(crate) fn one_movie(paths: &[&str], max_year: i32) -> bool {
    let [first, rest @ ..] = paths else { return false };
    let title = |path: &str| {
        let name = parse_movie(path, max_year);
        (catalog::alike(&name.title), name.year)
    };
    if rest.is_empty() {
        return true;
    }
    let movie = title(first);
    rest.iter().all(|path| title(path) == movie)
}

/// What a movie file at `path` (from its location's root) is called. Years
/// after `max_year` are taken for part of a title (`2049`).
pub fn parse_movie(path: &str, max_year: i32) -> MovieName {
    let names = names(path);
    let file = names.last().copied().unwrap_or_default();
    let folder = (names.len() >= 2).then(|| names[names.len() - 2]);
    let (part, stem) = part_of(file_stem(file), folder);

    let (mut tmdb_id, mut imdb_id) = extract_ids(stem);
    if let Some(f) = folder {
        let (t, i) = extract_ids(f);
        tmdb_id = tmdb_id.or(t);
        imdb_id = imdb_id.or(i);
    }

    // An edition set apart at the end of a name without a year is no part
    // of its title, as one after a year isn't: copies of a film in its
    // editions are one movie.
    let mut from_file = title_and_year(stem, max_year);
    let mut from_folder = folder.map(|f| title_and_year(f, max_year));
    if from_file.1.is_none() {
        from_file.0 = without_edition(&from_file.0);
        if let Some((folder_title, _)) = &from_folder
            && let Some(f) = folder
            && edition_after_folder(stem, f, max_year).is_some()
        {
            from_file.0 = folder_title.clone();
        }
    }
    if let Some((folder_title, None)) = &mut from_folder {
        *folder_title = without_edition(folder_title);
    }
    let (title, year) = match (from_file, from_folder) {
        // A title of digits alone ("300", "1917") is the film's when the
        // name gives its year too, as a renamed file's does.
        ((t, Some(y)), _) if !t.is_empty() && !is_generic_word(&t) => (t, Some(y)),
        (_, Some((t, Some(y)))) if !t.is_empty() => (t, Some(y)),
        ((t, None), Some((ft, None))) if (t.is_empty() || is_generic_name(stem)) && !ft.is_empty() => (ft, None),
        ((t, y), _) => (if t.is_empty() { clean_title(stem) } else { t }, y),
    };
    let title = if title.is_empty() { stem.to_owned() } else { title };
    MovieName {
        // As one character, as a Mac gives "é" as two in its names.
        title: title.nfc().collect(),
        year,
        tmdb_id,
        imdb_id,
        edition: edition(stem, folder, max_year),
        part,
    }
}

/// The bonus material `path` is, if it is: inside a bonus folder, or named
/// with a bonus suffix. A location's own `Shorts` or `Other` folder holds
/// films: those count only inside a movie's folder.
pub fn extra_of(path: &str) -> Option<ExtraKind> {
    let names = names(path);
    let (file, folders) = names.split_last()?;
    folders
        .iter()
        .enumerate()
        .map(|(depth, folder)| (depth, folder.to_ascii_lowercase()))
        .filter(|(depth, folder)| *depth > 0 || !matches!(folder.as_str(), "shorts" | "other"))
        .find_map(|(_, folder)| ExtraKind::from_folder(&folder))
        .or_else(|| ExtraKind::from_stem(file_stem(file)))
}

/// `name` as the names of files that go together are matched
/// (scanning.md#paths): in lower case ([`fold_case`]), an accent and its
/// letter as one character (NFC), as a Mac may write them as two. Lowered
/// first: some letters are one character with their accent only in lower
/// case (`ǰ`).
pub fn fold(name: &str) -> String {
    let lower = fold_case(name);
    if lower.is_ascii() {
        return lower;
    }
    // Most names are written so already, and looking is quicker.
    if is_nfc_quick(lower.chars()) == IsNormalized::Yes { lower } else { lower.nfc().collect() }
}

/// `name` in lower case ([`fold_char`]), its accents as they're written.
pub(crate) fn fold_case(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    let mut lower = String::with_capacity(name.len());
    lower.extend(name.chars().flat_map(fold_char));
    lower
}

/// A character in lower case. Greek's sigma is `σ` wherever it comes: in
/// small letters it's written `ς` at a word's end, which a name's end no
/// longer is with `.nfo` after it, and capitals have one for both.
fn fold_char(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().map(|c| if c == 'ς' { 'σ' } else { c })
}

/// `path` with its last name folded ([`fold`]) and its folders as they're
/// written, as the files beside a video are found by: a folder named alike
/// in another case is another.
pub(crate) fn fold_file(path: &str) -> String {
    match path.rsplit_once('/') {
        // Written in place: a scan does this for each name it looks for.
        Some((folder, name)) if name.is_ascii() => {
            let mut path = path.to_owned();
            if let Some(name) = path.get_mut(folder.len()..) {
                name.make_ascii_lowercase();
            }
            path
        }
        Some((folder, name)) => format!("{folder}/{}", fold(name)),
        None => fold(path),
    }
}

/// How unlike `wanted` a name that folds the same is written, the least
/// first: as it is, but for how its accents are, or in another case.
pub(crate) fn unlike(name: &str, wanted: &str) -> u8 {
    if name == wanted {
        0
    } else if name.nfc().eq(wanted.nfc()) {
        1
    } else {
        2
    }
}

/// The key two files of one stack share: their folder and name without the
/// part number (`Heat (1995)/Heat (1995) - cd1.avi` and `… - cd2.avi`), but
/// for case. Accents written in two ways make two keys, unlike for sidecars:
/// with one, a stray disc written the other way would take a disc from a
/// stack that's whole without it.
pub fn stack_key(path: &str) -> String {
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    format!("{folder}/{}", fold_case(stack_stem(path)))
}

/// The name of the file at `path` without its extension and part number, in
/// its own case.
pub(crate) fn stack_stem(path: &str) -> &str {
    let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
    part_of(file_stem(file), folder.rsplit('/').next()).1
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fuzz::{self, Rng};

    const MAX_YEAR: i32 = 2028;

    /// What release names and folders are made of, in any order.
    const PIECES: &[&str] = &[
        "Some",
        "Film",
        "Title",
        "The",
        "Part",
        "pt",
        "Disc",
        "CD",
        "DVD",
        "DVD5",
        "cd1",
        "part2",
        "Sample",
        "movie",
        "title_t00",
        "Trailers",
        "Extras",
        "Shorts",
        "Other",
        "Behind The Scenes",
        "-trailer",
        ".trailer",
        "-deleted",
        "-featurette",
        "-scene",
        "Director's",
        "Directors",
        "Cut",
        "Extended",
        "Uncut",
        "IMAX",
        "Final",
        "Collector's",
        "Edition",
        "Remastered",
        "1999",
        "2024",
        "1900",
        "2049",
        "2099",
        "0",
        "01",
        "1",
        "12",
        "300",
        "9999",
        "12345",
        "1080p",
        "2160p",
        "x264",
        "BluRay",
        "WEB-DL",
        "HDR",
        "DV",
        "Remux",
        "tt0000001",
        "tt123456789",
        "tmdb-123",
        "tmdbid=9",
        "tmdb-0",
        "tmdb-99999999999999999999",
        "{edition-Cut}",
        "{edition-}",
        "{edition-",
        "tmdb-",
        "imdbid-tt",
        "{tmdb-1}",
        "[tmdbid-2]",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        "-",
        " - ",
        ".",
        "..",
        "_",
        " ",
        ",",
        ":",
        "!",
        "#",
        "&",
        "'",
        "\u{2019}",
        "–",
        "e\u{301}",
        "İ",
        "ß",
        "\u{958}",
        "日本",
        "/",
    ];
    const EXTENSIONS: &[&str] = &["mkv", "MP4", "avi", "ts", "nfo", "srt", "en.srt", "jpg", "part", "", "x"];

    /// A file's path in a location, from its root: folders and a name made
    /// of [`PIECES`], with an extension; now and then one as long as a
    /// path may be, of a piece over and over (what makes slow code slow),
    /// or with a name that no source gives (empty, `..`, after a `/`).
    pub(crate) fn arbitrary_path(rng: &mut Rng) -> String {
        let mut path = String::new();
        if rng.one_in(20) {
            path.push('/');
        }
        for _ in 0..rng.len(6) {
            path.push_str(&rng.text(PIECES, 12));
            path.push('/');
        }
        if rng.one_in(30) {
            let piece = rng.text(PIECES, 3);
            let times = sources_api::MAX_PATH.saturating_sub(path.len() + 8) / piece.len().max(1);
            path.push_str(&piece.repeat(times));
        } else {
            path.push_str(&rng.text(PIECES, 40));
        }
        let ext = rng.pick(EXTENSIONS);
        if !ext.is_empty() {
            path.push('.');
            path.push_str(ext);
        }
        path
    }

    /// What reading a name may hold: some for the patterns' own caches, the
    /// rest a few times the name's length.
    #[allow(clippy::ptr_arg, reason = "a check's limit takes its input as it is made")]
    pub(crate) fn path_limit(path: &String) -> usize {
        (16 << 20) + 64 * path.len()
    }

    /// A name as long as a path may be, in a folder of another title, reads
    /// at once: its start is keyed once, not each prefix of it anew (a
    /// second a name in a debug build).
    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test's own time")]
    fn a_long_name_in_a_folder_reads_at_once() {
        let started = std::time::Instant::now();
        for piece in ["r", "Cut ", "1080p", "é", "Some-", "x'", "日本", "1900i", "ß.", "Disc"] {
            let path = format!("Film/{}.mkv", piece.repeat(4000 / piece.len()));
            assert_eq!(movie(&path).edition, None, "{piece}");
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
        assert_eq!(prefix_end("Film Director's Cut", "film"), Some(4));
        assert_eq!(prefix_end("Filmstar", "Film"), None);
        assert_eq!(prefix_end("The.Film! Cut", "the film"), Some(8));
        assert_eq!(prefix_end("Gray's Cut", "Grays"), Some(6));
        assert_eq!(prefix_end("Other", "Film"), None);
        assert_eq!(prefix_end("Film", "?"), None);
    }

    /// A folder and its file named in decomposed form, as a Mac names them,
    /// or one so and one not, give the edition after the folder's title
    /// as composed ones do.
    #[test]
    fn an_accent_of_two_characters_is_one() {
        let (nfd, nfc) = ("Cafe\u{301}", "Caf\u{e9}");
        for (folder, file) in [(nfd, nfd), (nfc, nfd), (nfd, nfc), (nfc, nfc)] {
            let name = movie(&format!("{folder}/{file} Uncut.mkv"));
            assert_eq!((name.title.as_str(), name.edition.as_deref()), (nfc, Some("Uncut")), "{folder:?} {file:?}");
        }
    }

    /// A mark that combines with the letter before it, with no character
    /// of the two in one, is part of that letter: `Film\u{301}` is no
    /// film's title followed by more.
    #[test]
    fn a_mark_is_its_letters() {
        assert_eq!(movie("Film/Film\u{301} Uncut.mkv").edition, None);
        assert_eq!(movie("Film/Film Uncut.mkv").edition.as_deref(), Some("Uncut"));
        assert_eq!(normalize_key("Am\u{301}lie m\u{301}"), "am\u{301}lie m\u{301}");
        assert_eq!(normalize_key("\u{301}a - \u{301}b"), "a b", "after no letter, nothing");
        assert_eq!(prefix_end("Film\u{308}", "Film"), None);
        // A tagged edition stays as it's written: catalog's edition keys,
        // and the progress saved under them, are made from it as it is.
        let tagged = movie("Film (2010) {edition-Cafe\u{301} Cut}.mkv");
        assert_eq!(tagged.edition.as_deref(), Some("Cafe\u{301} Cut"));
    }

    /// Any name, made of what names are made of, reads within its time
    /// and memory, without a panic, and gives no more than it has.
    #[test]
    fn any_name_reads() {
        fuzz::check("movie names", 2000, arbitrary_path, path_limit, |path| {
            let name = parse_movie(path, MAX_YEAR);
            // As one character an accent (NFC), which may take more bytes.
            let composed = path.nfc().map(char::len_utf8).sum::<usize>();
            assert!(name.title.len() <= composed + 16, "{name:?}");
            assert!(name.tmdb_id.is_none_or(|id| id > 0), "{name:?}");
            assert!(name.part.is_none_or(|part| (1..100).contains(&part)), "{name:?}");
            extra_of(path);
            stack_key(path);
            for name in path.split('/') {
                normalize_key(name);
                title_and_year(name, MAX_YEAR);
                super::edition(file_stem(name), path.rsplit('/').nth(1), MAX_YEAR);
            }
        });
    }

    fn movie(path: &str) -> MovieName {
        parse_movie(path, MAX_YEAR)
    }

    fn edition(path: &str) -> Option<String> {
        movie(path).edition
    }

    #[test]
    fn every_pattern_compiles() {
        for pattern in
            [&YEAR, &JUNK, &BRACKETS, &TMDB_ID, &IMDB_ID, &EDITION, &EDITION_IN, &EDITION_START, &GROUPS, &PART_SUFFIX]
        {
            LazyLock::force(pattern);
        }
    }

    #[test]
    fn editions_are_read_from_the_file_or_its_folder() {
        assert_eq!(edition("Blade Runner (1982) {edition-Final Cut}.mkv").as_deref(), Some("Final Cut"));
        assert_eq!(
            edition("Blade Runner (1982) {Edition-Director's Cut}/Blade Runner (1982).mkv").as_deref(),
            Some("Director's Cut")
        );
        assert_eq!(edition("Alien (1979) {edition- }.mkv"), None, "an empty tag is no edition");
        assert_eq!(edition("Alien (1979) {tmdb-348}.mkv"), None);
        // The tag stays out of the title, as every brace tag does.
        assert_eq!(movie("Blade Runner (1982) {edition-Final Cut}.mkv").title, "Blade Runner");
    }

    #[test]
    fn editions_are_read_from_the_words_after_a_title() {
        for (name, expected) in [
            ("Film Name (2010) - Director's Cut.mkv", "Director's Cut"),
            ("Film.Name.2010.Directors.Cut.1080p.BluRay.x264-GRP.mkv", "Director's Cut"),
            ("Film Name (2010) [Extended Edition].mkv", "Extended Edition"),
            ("Film Name (2010) EXTENDED.mkv", "Extended"),
            ("Film Name (2010) Unrated Version.mkv", "Unrated Version"),
            ("Film Name 2010 Remastered 2160p.mkv", "Remastered"),
            ("Film Name (2010) 25th Anniversary Edition.mkv", "25th Anniversary Edition"),
            ("Film Name (2010) IMAX.mkv", "IMAX"),
            ("Film Name (2010) - Special Edition.mkv", "Special Edition"),
            ("Film Name (2010) Collectors Edition.mkv", "Collector's Edition"),
            ("Film Name (2010) Theatrical Cut - cd1.mkv", "Theatrical Cut"),
            ("Film Name (2010) Theatrical Cut/Film Name (2010).mkv", "Theatrical Cut"),
            ("Film Name (2010) {edition-Final Cut} Extended.mkv", "Final Cut"),
            // An edition of several of the words has them all.
            ("Film Name (2010) Unrated Director's Cut.mkv", "Unrated Director's Cut"),
            ("Film.Name.2010.EXTENDED.UNRATED.1080p.BluRay.x264-GRP.mkv", "Extended Unrated"),
            ("Film Name (2010) - 25th Anniversary Extended Edition.mkv", "25th Anniversary Extended Edition"),
            ("Film Name - Extended Director's Cut.mkv", "Extended Director's Cut"),
            ("Film Name (Unrated Extended Cut).mkv", "Unrated Extended Cut"),
            // Release details after it, whichever word they begin with.
            ("Film Name (2010) [Extended 1080p].mkv", "Extended"),
            ("Film Name (2010) [Director's Cut 1080p].mkv", "Director's Cut"),
            ("Film Name [Unrated 1080p].mkv", "Unrated"),
            ("Film Name - IMAX 2160p.mkv", "IMAX"),
            // Without a year: set apart, or after the folder's title.
            ("Film Name - Director's Cut.mkv", "Director's Cut"),
            ("Film Name (Uncut).mkv", "Uncut"),
            ("Film Name [Remastered].mkv", "Remastered"),
            ("Film Name Unrated 1080p.mkv", "Unrated"),
            ("Film Name/Film Name Directors Cut.mkv", "Director's Cut"),
        ] {
            assert_eq!(edition(name).as_deref(), Some(expected), "{name}");
            assert_eq!(movie(name).title, "Film Name", "{name}");
        }
        assert_eq!(movie("Film Name (2010) - Director's Cut.mkv").year, Some(2010));
    }

    #[test]
    fn titles_with_edition_words_in_them_are_no_editions() {
        for (name, title) in [
            ("The Final Cut Society (2004).mkv", "The Final Cut Society"),
            ("Director's Cut (2027).mkv", "Director's Cut"),
            ("Extended Family Picnic (2019).mkv", "Extended Family Picnic"),
            ("Uncut Diamonds (2019)/Uncut Diamonds (2019).mkv", "Uncut Diamonds"),
            ("Special Edition Blues (2005).mkv", "Special Edition Blues"),
            ("Theatrical Lives - The Final Cut (1983).mkv", "Theatrical Lives - The Final Cut"),
            ("The Uncut Story.mkv", "The Uncut Story"),
            ("Remastered Hearts.mkv", "Remastered Hearts"),
            ("A Night - Special Guests.mkv", "A Night - Special Guests"),
            ("Final Cut/Final Cut.mkv", "Final Cut"),
            ("Ultimate Lanterns (2012).mkv", "Ultimate Lanterns"),
            ("Film Name [Extended Family 1080p].mkv", "Film Name"),
        ] {
            assert_eq!(edition(name), None, "{name}");
            assert_eq!(movie(name).title, title, "{name}");
        }
    }

    #[test]
    fn movies() {
        let m = movie("The Matrix (1999)/The Matrix (1999) - 1080p.mkv");
        assert_eq!((m.title.as_str(), m.year), ("The Matrix", Some(1999)));
        let m = movie("The.Matrix.1999.1080p.BluRay.x264-GROUP.mkv");
        assert_eq!((m.title.as_str(), m.year), ("The Matrix", Some(1999)));
        let m = movie("Blade.Runner.2049.2017.2160p.UHD.mkv");
        assert_eq!((m.title.as_str(), m.year), ("Blade Runner 2049", Some(2017)));
        let m = movie("1917 (2019)/1917 (2019).mp4");
        assert_eq!((m.title.as_str(), m.year), ("1917", Some(2019)));
        // The file's year wins over a folder's that is out of date.
        let m = movie("300 (2006)/300 (2007) Remux-1080p.mkv");
        assert_eq!((m.title.as_str(), m.year), ("300", Some(2007)));
        let m = movie("Some Movie (2019)/01.mkv");
        assert_eq!((m.title.as_str(), m.year), ("Some Movie", Some(2019)));
        let m = movie("2001 A Space Odyssey (1968).mkv");
        assert_eq!((m.title.as_str(), m.year), ("2001 A Space Odyssey", Some(1968)));
        let m = movie("Some Movie/movie.mkv");
        assert_eq!((m.title.as_str(), m.year), ("Some Movie", None));
        let m = movie("Inception (2010) {tmdb-27205}/Inception.mkv");
        assert_eq!((m.title.as_str(), m.year, m.tmdb_id), ("Inception", Some(2010), Some(27205)));
        let m = movie("Heat (1995) [imdbid-tt0113277]/Heat.mkv");
        assert_eq!(m.imdb_id.as_deref(), Some("tt0113277"));
        let m = movie("Heat (1995) [tmdbid-949]/Heat.mkv");
        assert_eq!(m.tmdb_id, Some(949));
        let m = movie("Heat (1995)/Heat (1995) - cd1.avi");
        assert_eq!((m.title.as_str(), m.year, m.part), ("Heat", Some(1995), Some(1)));
        let m = movie("Heat (1995)/Heat (1995) part2.avi");
        assert_eq!((m.title.as_str(), m.part), ("Heat", Some(2)));
        assert_eq!(movie("Movie (2010)/Movie (2010) DVD9.mkv").part, None, "a size, not a number");
        assert_eq!(movie("Box (2001)/Box (2001) - DVD 5.mkv").part, Some(5), "a disc");
        // Joined by `-`, it's disc 5 of a box set as often as a size: a disc.
        assert_eq!(movie("Box (2001)/Box (2001) - DVD-5.mkv").part, Some(5));
        let m = movie("Kill Bill (2003)/Kill Bill - pt1.mkv");
        assert_eq!((m.title.as_str(), m.part), ("Kill Bill", Some(1)), "the folder's year");
        let m = movie("Harry Potter/Harry Potter and the Deathly Hallows - Part 2.mkv");
        assert_eq!((m.title.as_str(), m.part), ("Harry Potter and the Deathly Hallows - Part 2", None), "a title's");
        assert_ne!(
            stack_key("Harry Potter/Harry Potter and the Deathly Hallows - Part 1.mkv"),
            stack_key("Harry Potter/Harry Potter and the Deathly Hallows - Part 2.mkv")
        );
        let m = movie("The Matrix (1999)/Matrix.mkv");
        assert_eq!((m.title.as_str(), m.year), ("The Matrix", Some(1999)), "the folder names it");
        assert_eq!(extra_of("Shorts/Bao (2018).mkv"), None, "a location's folder of films");
        assert_eq!(extra_of("Other/Heat (1995).mkv"), None);
        assert_eq!(extra_of("Bao (2018)/Shorts/Making of.mkv"), Some(ExtraKind::Short));
        assert_eq!(extra_of("Trailers/Heat Teaser.mkv"), Some(ExtraKind::Trailer), "a location's trailers");
        assert_eq!(extra_of("Extras/Making of.mkv"), Some(ExtraKind::Other));
        let m = movie("Amélie.2001.1080p.mkv");
        assert_eq!((m.title.as_str(), m.year), ("Amélie", Some(2001)));
        let m = movie("Untitled Home Video.mp4");
        assert_eq!((m.title.as_str(), m.year), ("Untitled Home Video", None));
        let m = movie("[Group] Movie Name 2020 [1080p].mkv");
        assert_eq!((m.title.as_str(), m.year), ("Movie Name", Some(2020)));
        // A final dot after a word belongs to the title; stray ones don't.
        let m = movie("Sherlock Jr. (1924)/Sherlock Jr. (1924).mkv");
        assert_eq!((m.title.as_str(), m.year), ("Sherlock Jr.", Some(1924)));
        let m = movie("Crazy, Stupid, Love. (2011).mkv");
        assert_eq!((m.title.as_str(), m.year), ("Crazy, Stupid, Love.", Some(2011)));
        let m = movie("Some Title . - (2005).mkv");
        assert_eq!((m.title.as_str(), m.year), ("Some Title", Some(2005)));
        // A year past the one given is the title's.
        let m = movie("Blade Runner 2049.mkv");
        assert_eq!((m.title.as_str(), m.year), ("Blade Runner 2049", None));
    }

    #[test]
    fn extras_by_folder_or_suffix() {
        assert_eq!(extra_of("Heat (1995)/Trailers/Teaser.mkv"), Some(ExtraKind::Trailer));
        assert_eq!(extra_of("Heat (1995)/Behind The Scenes/Making of.mkv"), Some(ExtraKind::BehindTheScenes));
        assert_eq!(extra_of("Heat (1995)/extras/x.mkv"), Some(ExtraKind::Other));
        assert_eq!(extra_of("Heat (1995)/Heat (1995)-trailer.mkv"), Some(ExtraKind::Trailer));
        assert_eq!(extra_of("Heat (1995)/Heat (1995).Trailer.mkv"), Some(ExtraKind::Trailer));
        assert_eq!(extra_of("Heat (1995)/Heat (1995)-deleted.mkv"), Some(ExtraKind::DeletedScene));
        // A release group isn't a suffix.
        assert_eq!(extra_of("Heat.1995.1080p.x264-SCENE.mkv"), None);
        assert_eq!(extra_of("Heat (1995)/Heat (1995).mkv"), None);
        // The file's own name isn't a folder.
        assert_eq!(extra_of("Trailers.mkv"), None);
    }

    #[test]
    fn stacks_share_a_key() {
        assert_eq!(stack_key("Heat (1995)/Heat (1995) - cd1.avi"), stack_key("Heat (1995)/Heat (1995) - CD2.avi"));
        assert_ne!(stack_key("Heat (1995)/Heat (1995) - cd1.avi"), stack_key("Other/Heat (1995) - cd2.avi"));
        assert_ne!(stack_key("Heat (1995)/Heat (1995).mkv"), stack_key("Heat (1995)/Heat (1995) 4K.mkv"));
        assert_eq!(stack_key("Films/Τελος.Extended - cd1.avi"), stack_key("Films/ΤΕΛΟΣ.EXTENDED - cd2.avi"));
        assert_ne!(stack_key("Films/Am\u{e9}lie - cd1.avi"), stack_key("Films/Ame\u{301}lie - cd2.avi"));
    }

    #[test]
    fn names_alike_fold_the_same() {
        for (one, other) in [
            ("Heat (1995).NFO", "heat (1995).nfo"),
            ("ΟΔΥΣΣΕΥΣ.nfo", "Οδυσσευς.nfo"),
            ("Am\u{e9}lie.nfo", "AME\u{301}LIE.nfo"),
            ("J\u{30c}", "\u{1f0}"),
        ] {
            assert_eq!(fold(one), fold(other));
        }
        assert_ne!(fold("Amelie"), fold("Am\u{e9}lie"), "an accent counts");
        assert_eq!(fold_file("Films/ΤΕΛΟΣ/ΤΕΛΟΣ.NFO"), "Films/ΤΕΛΟΣ/τελοσ.nfo");
        assert_eq!(fold_file("IT.nfo"), "it.nfo");
    }

    /// Whichever way a letter is written, with its marks or apart from
    /// them, and folded once or twice.
    #[test]
    fn every_letter_folds_the_same_as_its_parts() {
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            let folded = fold(&c.to_string());
            assert_eq!(folded, fold(&std::iter::once(c).nfd().collect::<String>()), "{c:?}");
            assert_eq!(folded, fold(&folded), "{c:?}");
        }
    }

    /// Greek's sigma is written `ς` at a word's end in small letters, and
    /// `Σ` in capitals wherever it comes.
    #[test]
    fn an_edition_is_read_after_a_greek_folder_in_another_case() {
        for (folder, file) in [("Οδυσσευς", "ΟΔΥΣΣΕΥΣ"), ("ΟΔΥΣΣΕΥΣ", "Οδυσσευς"), ("Οδυσσευς", "Οδυσσευς")]
        {
            let name = movie(&format!("{folder}/{file} Uncut.mkv"));
            assert_eq!((name.title.as_str(), name.edition.as_deref()), (folder, Some("Uncut")), "{file}");
        }
    }
}
