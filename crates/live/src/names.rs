//! What Live TV reads from names: a group's or a channel's region (by
//! [`clean_name`] and [`clean_channel`]), a channel's time-shift
//! marker and its name without its quality, and names compared loosely
//! with a guide's. Taken from Pley's Live TV, which takes marks that make another
//! letter ("ガ" and "カ") for accents too.

use metadata::score::is_accent;
use unicode_normalization::char::is_combining_mark;

/// A group name's region and the rest, when it begins with one the way
/// providers write them (live.md#a-large-lineup): two or three capital
/// letters before `|` or `:` ("UK| Sport", "|US| News", "DE: Sport"), or in
/// brackets ("[DE] Sport").
pub fn split_region(name: &str) -> Option<(&str, &str)> {
    let name = name.trim().trim_start_matches('|').trim_start();
    let (region, rest) = if let Some(inner) = name.strip_prefix('[') {
        inner.split_once(']')?
    } else {
        let at = name.find(['|', ':'])?;
        (&name[..at], &name[at + 1..])
    };
    let region = region.trim();
    let rest = rest.trim().trim_start_matches(['|', ':', '-']).trim();
    let code = (2..=3).contains(&region.len()) && region.chars().all(|c| c.is_ascii_uppercase());
    (code && !rest.is_empty()).then_some((region, rest))
}

/// A group's name as people see it, and its region: "UK| Sport" is
/// "Sport", region UK. A group without a name is "Other". Channels'
/// names are cleaned by the stricter [`clean_channel`].
pub fn clean_name(source: &str) -> (String, Option<String>) {
    match split_region(source) {
        Some((region, rest)) => (rest.to_owned(), Some(region.to_owned())),
        None if source.trim().is_empty() => (String::new(), None),
        None => (source.trim().to_owned(), None),
    }
}

/// A channel's name as people see it, and its region: as [`clean_name`],
/// but only when the prefix is a country, ISO 3166-1 alpha-2 or alpha-3,
/// or UK (live.md#channels-and-feeds). "CA| A&E HD" is "A&E HD", region
/// CA; "BBC: Earth" and "NFL: RedZone" keep their names. Groups keep the
/// looser rule: their regions are what a large lineup is chosen by.
pub fn clean_channel(source: &str) -> (String, Option<String>) {
    match split_region(source) {
        Some((region, rest)) if is_country_code(region) => (rest.to_owned(), Some(region.to_owned())),
        _ => (source.trim().to_owned(), None),
    }
}

/// Whether `code` is a country as providers prefix names with it: ISO
/// 3166-1 alpha-2 or alpha-3, in capitals, or UK. SD and TV are Sudan's
/// and Tuvalu's, but in a name they're a quality and a word ("[SD] BBC
/// One"), so they're never taken for a country.
pub fn is_country_code(code: &str) -> bool {
    !matches!(code, "SD" | "TV") && country_of(code).is_some()
}

/// The ISO 3166-1 alpha-2 code of the country `code` names: itself, its
/// alpha-3 code's ("CAN" is CA), or GB for UK.
fn country_of(code: &str) -> Option<&'static str> {
    if code == "UK" {
        return Some("GB");
    }
    COUNTRIES.split_ascii_whitespace().find_map(|pair| {
        let (two, three) = pair.split_once('=')?;
        (two == code || three == code).then_some(two)
    })
}

/// ISO 3166-1, every country as alpha-2=alpha-3 (alpha-2 from tzdata's
/// iso3166.tab). The web client reads the same list (web/src/live/region.tsx),
/// to name a region and tell when two are one country.
const COUNTRIES: &str = include_str!("countries.txt");

/// A region as two are compared: its country's alpha-2 code, however it's
/// written (UK and GBR are GB), else the region itself, in capitals.
pub fn one_region(region: &str) -> String {
    let region = region.to_ascii_uppercase();
    country_of(&region).map_or(region, str::to_owned)
}

/// A group's region as regions are listed: two are one row where they're
/// one country, however each is written ("CAN" and "CA"). What a channel's
/// name isn't read by ([`is_country_code`]) is no country's here either, and
/// in lower case, apart from their codes (SD the quality, SDN Sudan's).
pub fn region_row(region: &str) -> String {
    match country_of(region) {
        Some(country) if is_country_code(region) => country.to_owned(),
        _ => region.to_ascii_lowercase(),
    }
}

/// Every way to write `region` that is one row with it ([`region_row`]).
pub fn region_spellings(region: &str) -> Vec<&str> {
    let Some(country) = country_of(region).filter(|_| is_country_code(region)) else { return vec![region] };
    let codes = COUNTRIES.split_ascii_whitespace().filter_map(|pair| pair.split_once('='));
    codes
        .filter(|(two, _)| *two == country)
        .flat_map(|(two, three)| [two, three])
        .chain((country == "GB").then_some("UK"))
        .filter(|code| is_country_code(code))
        .collect()
}

/// Whether a group is one a choice starts without: adult, shopping or
/// radio.
pub fn left_out_at_first(name: &str) -> bool {
    let lower = catalog::alike(name);
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '+').filter(|w| !w.is_empty()).collect();
    const LEFT_OUT: [&str; 10] =
        ["adult", "adults", "xxx", "18+", "porn", "shopping", "shop", "teleshopping", "radio", "radios"];
    words.iter().any(|w| LEFT_OUT.contains(w)) || lower.contains("for adults")
}

/// The time-shift marker a channel's name ends with, lower case: `+1`,
/// `east`, `west`, `pacific`. Feeds whose markers differ are never merged
/// automatically (live.md#channels-and-feeds).
pub fn time_shift(name: &str) -> Option<String> {
    let words: Vec<String> = words(name);
    let without_quality: Vec<&String> = words.iter().filter(|w| !is_quality(w)).collect();
    let last = without_quality.last()?;
    let marker = last.as_str();
    let plus = marker
        .strip_prefix('+')
        .is_some_and(|n| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()));
    (plus || matches!(marker, "east" | "west" | "pacific" | "mountain" | "central")).then(|| marker.to_owned())
}

/// A channel's name without its quality and marker, compared loosely: what
/// variants of one channel share ("BBC One HD" and "BBC One 4K" are both
/// "bbcone").
pub fn base_name(name: &str) -> String {
    let marker = time_shift(name);
    words(name)
        .iter()
        .filter(|w| !is_quality(w) && Some(w.as_str()) != marker.as_deref())
        .flat_map(|w| w.chars().filter(|c| is_lettering(*c)))
        .collect()
}

/// Whether `c` is a letter, a digit, or a mark that makes another letter of the
/// one before it or is its vowel, as a title's are told from accents
/// (scanning.md#identifying).
fn is_lettering(c: char) -> bool {
    c.is_alphanumeric() || (is_combining_mark(c) && !is_accent(c))
}

/// A name as compared with a guide's (Pley's `normalize`): accents (as
/// titles', [`is_accent`]) and compatibility letters folded (`ᴴᴰ` is `HD`),
/// lower case, bracketed tags
/// (`[LIVE]`, `(backup)`, `[Multi Audio]`, but not a feed: `(East)`,
/// `(+1)`) and [`QUALITY_WORDS`] left out, then [`LAST_QUALITY_WORDS`] at
/// the end, then letters, their marks and digits only, and a trailing quality
/// said or not (`BBCOneHD`). A `+` against a number is the feed that much later
/// (`+1` is `plus1`, never the channel numbered 1), and one ending the name
/// is the word (`AMC+` isn't `AMC`, and `AMC (Plus)` is `AMC+`; `(HD+)` is a
/// quality). A region before the name (`ES|`, `UK:`) stays, and one in
/// brackets (`(UK)`, of [`REGION_CODES`]) goes before it, so that a name
/// never finds another country's channel. A name of nothing but tags and
/// quality words stays as it is.
pub fn match_key(name: &str) -> String {
    compared_name(name, Brackets::Drop)
}

/// A name as [`match_key`] compares it, but with every bracketed word kept
/// where it is: `BBC One (Scotland)` is `BBC One Scotland`, and only `BBC
/// One` once compared without its tags.
pub fn tagged_key(name: &str) -> String {
    compared_name(name, Brackets::Keep)
}

/// A guide channel's name as two named alike once their brackets are left
/// out are weighed as one channel or two: with every bracketed word but a
/// provider's stream's (`[Backup]`, `[Multi Audio]`), a region before the
/// name. Alike, they're streams of one channel; else (`ITV (London)`, `ITV
/// (Granada)`) a guess between them.
pub fn weighed_key(name: &str) -> String {
    compared_name(name, Brackets::Weigh)
}

/// A guide id as compared: lower case, letters and digits only, a separator
/// between digits kept as one dot (Pley's `loose_id`): `KIKA.de` is
/// `Kika.de`, and `21.1` isn't `2.11`.
pub fn loose_id(id: &str) -> String {
    let mut loose = String::with_capacity(id.len());
    let mut chars = id.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() {
            loose.extend(c.to_lowercase());
        } else if c == '+' {
            loose.push('+');
        } else if loose.ends_with(|p: char| p.is_ascii_digit()) && chars.peek().is_some_and(|n| n.is_ascii_digit()) {
            loose.push('.');
        }
    }
    loose
}

/// Words saying a stream's quality, not which channel it is: left out of a
/// name wherever they are (`ES| MTV HD`, `Sky Sports F1 1080p 50fps`).
const QUALITY_WORDS: &[&str] = &[
    "uhd", "fhd", "hd", "4k", "8k", "3840p", "2160p", "1080p", "1080i", "720p", "576p", "h264", "h265", "hevc",
    "50fps", "60fps",
];

/// Quality words that are words too (`Raw TV`, `SD Live`): left out only at
/// the end of a name, once the others are.
const LAST_QUALITY_WORDS: &[&str] = &["sd", "raw", "lq", "hq"];

/// Bracketed words that say which feed of a channel it is, not a tag:
/// kept, as numbers and `+` are (`HBO (East)`, `Channel 4 (+1)`).
const FEED_WORDS: &[&str] = &["east", "west", "pacific", "mountain", "central", "atlantic", "north", "south"];

/// Bracketed words saying which of a provider's streams of a channel it is,
/// not which channel: two guide channels named alike but for them
/// (`[Backup]`, `(VIP)`) are one when a name is matched.
const STREAM_WORDS: &[&str] = &["backup", "vip", "alt", "multi"];

/// Words that say more of a stream beside [`STREAM_WORDS`] (`[Multi Audio]`,
/// `(Multi-Sub)`), never alone.
const STREAM_DETAILS: &[&str] = &["audio", "sub", "subs"];

/// Countries and regions as providers write them in brackets (`Sky Sports
/// (UK)`): taken as the region written before a name (`UK| Sky Sports`), so a
/// name in brackets never finds another country's channel either. A closed
/// list, as most bracketed words are tags; `TV`, `FM` and the like are words
/// there, not the countries they could be.
const REGION_CODES: &[&str] = &[
    "uk", "us", "usa", "ca", "mx", "br", "ar", "cl", "co", "pe", "ve", "lat", "de", "at", "ch", "fr", "be", "nl", "lu",
    "es", "pt", "it", "pl", "ro", "gr", "tr", "cy", "ie", "se", "no", "dk", "fi", "is", "cz", "sk", "hu", "hr", "rs",
    "ba", "si", "mk", "al", "bg", "ua", "ru", "lt", "lv", "ee", "exyu", "au", "nz", "za", "ng", "eg", "ma", "dz", "tn",
    "sa", "ae", "qa", "kw", "il", "iq", "ir", "arb", "pk", "in", "bd", "ph", "id", "my", "th", "vn", "cn", "hk", "tw",
    "jp", "kr", "sg",
];

/// What a compared name keeps of the words in its brackets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brackets {
    /// A feed's, a shift's and Plus, as [`match_key`] compares a name; a
    /// region goes before the name.
    Drop,
    /// Every one, where it is, as [`tagged_key`] compares a name.
    Keep,
    /// Every one but those of [`STREAM_WORDS`] alone (`[Backup 2]`), a
    /// region before the name, as [`weighed_key`] compares a name.
    Weigh,
}

fn compared_name(name: &str, brackets: Brackets) -> String {
    use unicode_normalization::UnicodeNormalization;
    // Greek's sigma is written otherwise at a word's end, in small letters
    // only. A name in ASCII has nothing to fold but its case.
    let folded: String = if name.is_ascii() {
        name.to_ascii_lowercase()
    } else {
        // Lowered after NFKD, which makes `ᴿᴬᵂ` capitals, so not by
        // catalog::alike: İ is an I here once its dot is gone, and the
        // dotless ı is mapped below.
        name.nfkd()
            .filter(|c| !is_accent(*c))
            .flat_map(char::to_lowercase)
            .map(|c| match c {
                'ς' => 'σ',
                'ı' => 'i',
                c => c,
            })
            .collect()
    };
    // A `+` is a word of its own, and with the number it is written against,
    // the channel that much later (`+1`, `+24`).
    let mut spaced = String::with_capacity(folded.len() + 8);
    let mut chars = folded.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '+' if chars.peek().is_some_and(char::is_ascii_digit) => spaced.push_str(" plus"),
            '+' => spaced.push_str(" + "),
            c => spaced.push(c),
        }
    }
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !is_lettering(c) && c != '+').filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    let (untagged, region) = without_tags(&spaced, brackets);
    let named = words(&untagged);
    let mut kept: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < named.len() {
        // Written as two: `Full HD`, `H.265`.
        let pair = named.get(i + 1).map(|next| format!("{}{next}", named[i]));
        if matches!(pair.as_deref(), Some("fullhd" | "h264" | "h265")) {
            i += 2;
            continue;
        }
        if !QUALITY_WORDS.contains(&named[i].as_str()) {
            kept.push(&named[i]);
        } else if named.get(i + 1).is_some_and(|next| next == "+") {
            // `4K+`: the quality's own.
            i += 1;
        }
        i += 1;
    }
    while kept.last().is_some_and(|w| LAST_QUALITY_WORDS.contains(w)) {
        // `WWE Raw` is a name.
        if kept.ends_with(&["wwe", "raw"]) {
            break;
        }
        kept.pop();
    }
    // A `+` that ends the name is part of it (`AMC+` isn't `AMC`), as the
    // word is (`Sport1+`, `Sport 1 Plus`); within it, it only joins words
    // (`M+ Acción`, `Crime+Investigation`).
    let ends_with_plus = kept.len() > 1 && kept.last() == Some(&"+");
    kept.retain(|w| *w != "+");
    if ends_with_plus {
        kept.push("plus");
    }
    // A region in brackets comes first, as one written before the name does,
    // unless the name begins with it already (`UK: Sky One (UK)`).
    if let Some(region) = region.filter(|r| kept.first() != Some(r)) {
        kept.insert(0, region);
    }
    let mut s = kept.concat();
    if s.is_empty() {
        s = words(&folded).concat().replace('+', "");
    }
    for suffix in ["uhd", "fhd", "hd", "sd", "4k"] {
        if s.len() > suffix.len() + 1 && s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
            break;
        }
    }
    s
}

/// `text` without what is between `[` and `]` or `(` and `)`, unless it
/// names a feed (a number alone, a shift such as `+1`, one of [`FEED_WORDS`]);
/// a bracket that isn't closed stays. With the first region in brackets, one
/// of [`REGION_CODES`], taken out of its place. [`Brackets`] says which
/// brackets' words stay where they are instead.
fn without_tags(text: &str, brackets: Brackets) -> (String, Option<&str>) {
    let mut region = None;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['[', '(']) {
        let close = if rest[at..].starts_with('[') { ']' } else { ')' };
        out.push_str(&rest[..at]);
        match rest[at..].find(close) {
            Some(end) => {
                let inside = &rest[at + 1..at + end];
                // A number alone (`[2]`), a shift (`(+1)`, by now `plus1`) or a
                // feed word; any other digit is a tag's (`(Backup 1)`, a date).
                let inner = inside.trim();
                let number = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
                // A shift said with more words (`(+1 hour)`, `(Plus 1)`) is the
                // shift; `(+4K)` isn't one.
                let hours = inner.strip_prefix("plus").map(str::trim_start).and_then(|after| {
                    let digits = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
                    let whole = !after[digits..].starts_with(char::is_alphanumeric);
                    (digits > 0 && whole).then(|| &after[..digits])
                });
                let feed =
                    number(inner) || inside.split(|c: char| !c.is_alphanumeric()).any(|w| FEED_WORDS.contains(&w));
                // The word alone, a quality aside (`(Plus)`, `[+ HD]`), but not
                // a quality's own (`(HD+)`, `[4K+]`).
                let words: Vec<&str> =
                    inner.split(|c: char| !c.is_alphanumeric() && c != '+').filter(|w| !w.is_empty()).collect();
                let said: Vec<&str> = words
                    .iter()
                    .enumerate()
                    .filter(|&(i, w)| {
                        let after_quality = i > 0 && QUALITY_WORDS.contains(&words[i - 1]);
                        // `Full HD`, written as two.
                        let full_hd = *w == "full" && words.get(i + 1) == Some(&"hd");
                        !QUALITY_WORDS.contains(w) && !(*w == "+" && after_quality) && !full_hd
                    })
                    .map(|(_, w)| *w)
                    .collect();
                let plus = matches!(said.as_slice(), ["plus" | "+"]);
                if brackets != Brackets::Drop && out.trim_end().ends_with('+') {
                    // A `+` ending the name before its bracket is still the word
                    // (`AMC+ (US)` isn't `AMC (US)`).
                    out.truncate(out.trim_end().len() - 1);
                    out.push_str("plus");
                }
                // Words of a provider's stream alone, and a number or what
                // more they say of it with them.
                let stream = words.iter().any(|w| STREAM_WORDS.contains(w))
                    && words.iter().all(|w| number(w) || STREAM_WORDS.contains(w) || STREAM_DETAILS.contains(w));
                out.push(' ');
                if feed {
                    out.push_str(inside);
                    out.push(' ');
                } else if brackets != Brackets::Keep && region.is_none() && REGION_CODES.contains(&inner) {
                    region = Some(inner);
                } else if brackets == Brackets::Weigh && stream {
                    // Left out: a stream of the channel, as its quality is.
                } else if let Some(hours) = hours {
                    // The shift alone, however it's said (`(+1 hour)`).
                    out.push_str("plus");
                    out.push_str(hours);
                    out.push(' ');
                } else if brackets != Brackets::Drop {
                    out.push_str(inside);
                    out.push(' ');
                } else if plus {
                    // The word, said in brackets: `AMC (Plus)` is `AMC+`.
                    out.push_str("plus ");
                }
                rest = &rest[at + end + 1..];
            }
            None => {
                out.push_str(&rest[at..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    (out, region)
}

/// A channel number to sort by: `5.1` is 5,001; one that isn't a number
/// sorts after those that are.
pub fn number_key(number: Option<&str>) -> Option<i64> {
    let number = number?.trim();
    let (major, minor) = number.split_once(['.', '-']).unwrap_or((number, "0"));
    let major: i64 = major.parse().ok().filter(|n: &i64| (0..1_000_000_000).contains(n))?;
    let minor: i64 = minor.parse().ok().filter(|n: &i64| (0..1000).contains(n)).unwrap_or(0);
    Some(major * 1000 + minor)
}

/// A name's words, lower case; a `+1` stays one word.
fn words(name: &str) -> Vec<String> {
    catalog::alike(name)
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '|' | ':' | '-' | '_'))
        .map(|w| w.trim_matches(|c: char| !is_lettering(c) && c != '+').to_owned())
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_quality(word: &str) -> bool {
    matches!(word, "sd" | "hd" | "fhd" | "uhd" | "4k" | "8k" | "hevc" | "h265" | "1080p" | "720p" | "2160p" | "raw")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkish_names_match_whatever_their_capitals() {
        // The dotted İ and the dotless ı are an i, in capitals or not.
        assert_eq!(match_key("TRT İSTANBUL"), match_key("TRT Istanbul"));
        assert_eq!(match_key("IŞIK TV"), match_key("Işık TV"));
        assert_eq!(weighed_key("IŞIK TV"), weighed_key("ışık tv"));
        assert!(left_out_at_first("RADYO | RADİOS"));
    }

    #[test]
    fn regions_are_two_or_three_capitals() {
        assert_eq!(split_region("UK| Sport"), Some(("UK", "Sport")));
        assert_eq!(split_region("|US| News"), Some(("US", "News")));
        assert_eq!(split_region("DE: Sport"), Some(("DE", "Sport")));
        assert_eq!(split_region("[FR] Cinéma"), Some(("FR", "Cinéma")));
        assert_eq!(split_region("ARA| MBC"), Some(("ARA", "MBC")));
        assert_eq!(split_region("Live: Sport"), None);
        assert_eq!(split_region("24/7| Shows"), None);
        assert_eq!(split_region("UK|"), None);
        assert_eq!(clean_name("UK| Sport"), ("Sport".to_owned(), Some("UK".to_owned())));
        assert_eq!(clean_name("News"), ("News".to_owned(), None));
        for (written, country) in
            [("UK", "GB"), ("gb", "GB"), ("GBR", "GB"), ("CAN", "CA"), ("CA", "CA"), ("DEU", "DE"), ("USA", "US")]
        {
            assert_eq!(one_region(written), one_region(country), "{written} is {country}");
        }
        // Capitals that aren't a country are no other region's.
        assert_eq!(one_region("ARA"), "ARA");
        assert_ne!(one_region("US"), one_region("GB"));
    }

    #[test]
    fn channels_are_cleaned_of_a_country_only() {
        let clean = |s: &str| clean_channel(s);
        let with = |name: &str, region: &str| (name.to_owned(), Some(region.to_owned()));
        assert_eq!(clean("CA| A&E HD"), with("A&E HD", "CA"));
        assert_eq!(clean("CA| ABC EAST HD"), with("ABC EAST HD", "CA"));
        assert_eq!(clean("UK| BBC 1 HD"), with("BBC 1 HD", "UK"));
        assert_eq!(clean("|US| News"), with("News", "US"));
        assert_eq!(clean("DE: Sport"), with("Sport", "DE"));
        assert_eq!(clean("[FR] TF1"), with("TF1", "FR"));
        // Names that only start with capitals keep them.
        assert_eq!(clean("AMC HD"), ("AMC HD".to_owned(), None));
        assert_eq!(clean("BBC One"), ("BBC One".to_owned(), None));
        assert_eq!(clean("Sky Sports: F1"), ("Sky Sports: F1".to_owned(), None));
        assert_eq!(clean("ESP: La 1"), with("La 1", "ESP"), "alpha-3 too");
        // Capitals that aren't a country are part of the name.
        assert_eq!(clean("BBC: Earth"), ("BBC: Earth".to_owned(), None));
        assert_eq!(clean("NFL: RedZone"), ("NFL: RedZone".to_owned(), None));
        assert_eq!(clean("[HD] BBC One"), ("[HD] BBC One".to_owned(), None));
        assert_eq!(clean("VIP | US: ESPN"), ("VIP | US: ESPN".to_owned(), None));
        // A group keeps the looser rule its large-lineup choice is made by.
        assert_eq!(clean_name("BBC: Earth"), with("Earth", "BBC"));
        assert_eq!(clean_name("ARA| MBC"), with("MBC", "ARA"));
        assert_eq!(clean("[SD] BBC One"), ("[SD] BBC One".to_owned(), None), "a quality, not Sudan");
        assert_eq!(clean("TV| Movies"), ("TV| Movies".to_owned(), None));
        assert!(is_country_code("UK") && is_country_code("GB") && is_country_code("GBR") && !is_country_code("EU"));
        assert_eq!((country_of("CAN"), country_of("CA"), country_of("UK")), (Some("CA"), Some("CA"), Some("GB")));
        assert_eq!(COUNTRIES.split_ascii_whitespace().count(), 249);
        assert_eq!(clean("CA|"), ("CA|".to_owned(), None), "a region alone is the name");
    }

    #[test]
    fn markers_and_variants() {
        assert_eq!(time_shift("BBC One East"), Some("east".into()));
        assert_eq!(time_shift("ITV +1 HD"), Some("+1".into()));
        assert_eq!(time_shift("Channel 4+1"), None, "only a word of its own");
        assert_eq!(time_shift("BBC One HD"), None);
        assert_eq!(base_name("BBC One HD"), base_name("BBC One 4K"));
        assert_eq!(base_name("BBC One FHD"), "bbcone");
        assert_ne!(time_shift("ITV +1"), time_shift("ITV"), "a +1 is kept apart by its marker");
        assert_eq!(base_name("BBC One East"), "bbcone");
    }

    #[test]
    fn names_and_ids_compared_loosely() {
        assert_eq!(match_key("BBC One HD"), match_key("bbc one"));
        assert_eq!(loose_id("KIKA.de"), loose_id("Kika.de"));
        assert_ne!(loose_id("21.1"), loose_id("2.11"));
        assert!(left_out_at_first("XXX Adults") && left_out_at_first("Radio") && left_out_at_first("Teleshopping"));
        assert!(!left_out_at_first("Sport") && !left_out_at_first("Radiohead live"));
    }

    #[test]
    fn numbers_sort_as_numbers() {
        assert!(number_key(Some("9")) < number_key(Some("10")));
        assert!(number_key(Some("5.1")) < number_key(Some("5.2")));
        assert_eq!(number_key(Some("abc")), None);
    }

    #[test]
    fn names_compared_as_pley_does() {
        assert_eq!(match_key("BBC One HD"), match_key("bbc one"));
        assert_eq!(match_key("Sky Sports F1 FHD"), "skysportsf1");
        assert_eq!(match_key("HD"), "hd");
        // Quality words and tags wherever they are, and letters folded; the
        // region stays.
        assert_eq!(match_key("UK: BBC One 1080p 50fps"), "ukbbcone");
        assert_eq!(match_key("ES| M.DEPORTES 3 SD [LIVEEVENT]"), "esmdeportes3");
        assert_eq!(match_key("STC| BLIPPI AND FRIENDS ʰᵉᵛᶜ"), "stcblippiandfriends");
        assert_eq!(match_key("NL| Discovery Full HD (backup)"), "nldiscovery");
        assert_eq!(match_key("Sky Cinema H.265"), "skycinema");
        assert_eq!(match_key("Télé Sud"), "telesud");
        assert_ne!(match_key("PT| DISCOVERY HD"), match_key("PL| DISCOVERY HD"));
        assert_ne!(match_key("ESPN Plus"), match_key("ESPN"));
        // A bracket left open stays; one of nothing else too.
        assert_eq!(match_key("Sport (live"), "sportlive");
        assert_eq!(match_key("[HD]"), "hd");
        // A feed in brackets stays: another channel's programs.
        assert_ne!(match_key("HBO (East)"), match_key("HBO (West)"));
        assert_ne!(match_key("Channel 4 (+1)"), match_key("Channel 4 HD"));
        assert_eq!(match_key("US| ABC [2] HD"), "usabc2");
        // Quality words that are words too, only at the end.
        assert_eq!(match_key("Raw TV"), "rawtv");
        assert_eq!(match_key("SD Live HD"), "sdlive");
        assert_eq!(match_key("ES| MTV SD RAW"), "esmtv");
    }

    #[test]
    fn names_with_odd_brackets_are_compared() {
        // Nested, crossed, unclosed and empty: what is outside them stays.
        assert_eq!(match_key("Sport [HD (backup)] 1"), "sport1");
        assert_eq!(match_key("Sport (live (HD)) 1"), "sport1");
        assert_eq!(match_key("Sport (HD] 1"), "sport1");
        assert_eq!(match_key("Sport ) HD ( 1"), "sport1");
        assert_eq!(match_key("HBO ()"), "hbo");
        assert_eq!(match_key("HBO [] ( )"), "hbo");
        assert_eq!(match_key("HBO (East"), "hboeast");
        assert_eq!(match_key("HBO East)"), "hboeast");
        // A feed in brackets is the feed said without them, wherever it is.
        for name in ["HBO (East)", "HBO [EAST]", "HBO ((East))", "HBO [(East)]", "HBO (East) HD", "HBO HD (East)"] {
            assert_eq!(match_key(name), match_key("HBO East"), "{name}");
        }
        assert_eq!(match_key("HBO (Pacific)"), match_key("HBO Pacific HD"));
        assert_eq!(match_key("Channel 4 (+1)"), match_key("Channel 4 +1"));
        assert_ne!(match_key("HBO (West)"), match_key("HBO"));
        assert_ne!(match_key("HBO (West)"), match_key("HBO (Pacific)"));
        // Brackets written wide are brackets; other pairs aren't tags.
        assert_eq!(match_key("HBO （West） ＨＤ"), match_key("HBO (West)"));
        assert_eq!(match_key("HBO （backup）"), "hbo");
        assert_eq!(match_key("BBC One {HD}"), "bbcone");
        assert_eq!(match_key("BBC One <backup>"), "bbconebackup");
        // A quality in brackets, with digits or without, goes as outside them.
        for name in
            ["Sky Cinema (1080p)", "Sky Cinema [4K]", "Sky Cinema (UHD/4K)", "Sky Cinema (H.265)", "Sky Cinema [FHD]"]
        {
            assert_eq!(match_key(name), "skycinema", "{name}");
        }
        // Nothing but brackets: nothing to compare.
        for name in ["()", "[]", "[]()", "(((", ")))", "( [ ) ]"] {
            assert_eq!(match_key(name), "", "{name}");
        }
    }

    #[test]
    fn names_of_nothing_or_of_quality_words_alone_are_compared() {
        for name in ["", " ", "\t\n", "|||", "###", "-- ** --", "\u{200b}", "🇬🇧"] {
            assert_eq!(match_key(name), "", "{name:?}");
        }
        // A name of quality words alone stays one, and stays apart from the others.
        let alone =
            ["HD", "FHD", "UHD", "4K", "8K", "SD", "RAW", "LQ", "HQ", "HEVC", "1080p", "H.265", "Full HD", "ᴴᴰ"];
        for name in alone {
            assert!(!match_key(name).is_empty(), "{name}");
        }
        assert_eq!(match_key("HD"), match_key("[HD]"));
        assert_eq!(match_key("HD"), match_key("ᴴᴰ"));
        assert_ne!(match_key("HD"), match_key("SD"));
        assert_ne!(match_key("4K"), match_key("HD"));
        // After a region, only the region is left.
        assert_eq!(match_key("ES| HD"), "es");
        assert_eq!(match_key("ES| SD RAW"), "es");
    }

    #[test]
    fn names_in_other_scripts_and_letters_are_compared() {
        assert_eq!(match_key("Первый канал HD"), match_key("первый канал"));
        assert_eq!(match_key("الجزيرة HD"), match_key("الجزيرة"));
        // Arabic's vowel marks are left out as accents are.
        assert_eq!(match_key("الجَزِيرَة"), match_key("الجزيرة"));
        assert_eq!(match_key("CCTV-1 综合 HD"), "cctv1综合");
        assert_eq!(match_key("ΕΡΤ1 HD"), match_key("ερτ1"));
        assert_eq!(match_key("TRT İZLE"), match_key("trt izle"));
        assert_eq!(match_key("Ａｒｔｅ　ＨＤ"), "arte");
        assert_eq!(match_key("BBC\u{a0}One\u{200b}HD"), "bbcone");
        assert_eq!(match_key("🇬🇧 BBC One ⭐"), "bbcone");
        assert_eq!(match_key("Canal ﬁlm"), "canalfilm");
        assert_eq!(match_key("ČT1 ᴿᴬᵂ"), match_key("CT 1 HEVC"));
        assert_eq!(match_key("Ñandú Señal Ö Å Ø"), "nandusenaloaø");
        // Small letters written above the line are the quality they spell.
        for name in ["MTV ᴴᴰ", "MTV ᶠᴴᴰ", "MTV ᵁᴴᴰ", "MTV ⁴ᴷ", "MTV ʰᵉᵛᶜ", "MTV ᴴᴰ ᴿᴬᵂ"]
        {
            assert_eq!(match_key(name), "mtv", "{name}");
        }
        // A region in another script stays, as one in Latin letters does.
        assert_ne!(match_key("РФ| Первый"), match_key("УКР| Первый"));
    }

    /// Marks that make another letter, or are its vowel, tell channels apart, as
    /// they do titles; those often left out don't.
    #[test]
    fn marks_that_are_not_accents_tell_channels_apart() {
        for (one, other) in
            [("ガンダム TV", "カンタム TV"), ("काला TV", "कला TV"), ("क्ल", "कल"), ("ป่า", "ปา"), ("ไม่", "ไม")]
        {
            for key in [match_key, tagged_key, weighed_key, base_name] {
                assert_ne!(key(one), key(other), "{one} and {other}");
                assert_eq!(key(&format!("{one} HD")), key(one), "{one}");
            }
        }
        // Written with marks of their own, or in half-width letters.
        assert_eq!(match_key("カ\u{3099}ンダム"), match_key("ガンダム"));
        assert_eq!(match_key("ｶﾞﾝﾀﾞﾑ"), match_key("ガンダム"));
        assert_eq!(match_key("फ़िल्म TV"), match_key("फिल्म TV"));
        assert_eq!(match_key("أبو ظبي"), match_key("ابو ظبي"));
        assert_eq!(match_key("기생충 TV"), match_key("기생충 tv"));
    }

    #[test]
    fn very_long_names_are_compared() {
        let long = format!("{} HD", "a".repeat(1_000_000));
        assert_eq!(match_key(&long).len(), 1_000_000);
        assert_eq!(match_key(&format!("{}BBC", "(x)".repeat(200_000))), "bbc");
        assert_eq!(match_key(&format!("BBC{}", "(".repeat(500_000))), "bbc");
        assert_eq!(match_key(&format!("BBC{}", "[(".repeat(250_000))), "bbc");
        assert_eq!(match_key(&format!("BBC{})", "( ".repeat(250_000))), "bbc");
        assert_eq!(match_key(&format!("BBC {}", "HD ".repeat(200_000))), "bbc");
        assert_eq!(match_key(&format!("BBC {}", "(1) ".repeat(100_000))).len(), 3 + 100_000);
        assert_eq!(loose_id(&"A.".repeat(500_000)).len(), 500_000);
    }

    #[test]
    fn a_shift_said_with_a_plus_is_not_a_number() {
        // `+1` is the channel an hour later, not the channel numbered 1.
        assert_ne!(match_key("UK| ITV +1 GRANADA"), match_key("UK| ITV 1 Granada FHD"));
        assert_ne!(match_key("Channel 4 +1"), match_key("Channel 41"));
        assert_ne!(match_key("ITV (+1)"), match_key("ITV1 HD"));
        // Said in brackets or not, it is one feed.
        assert_eq!(match_key("Channel 4 (+1)"), match_key("Channel 4 +1 HD"));
        // A number after a + set apart from it is the channel's number.
        assert_eq!(match_key("FR| LIGUE 1+ 1 HD"), match_key("FR| LIGUE1 + 1"));
    }

    #[test]
    fn a_plus_ending_a_name_is_part_of_it() {
        assert_ne!(match_key("US| AMC +"), match_key("US| AMC HD"));
        assert_ne!(match_key("US| BET+"), match_key("US| BET HD"));
        assert_ne!(match_key("US| MGM+ HD"), match_key("US| MGM HD"));
        // Said as a word, it is the same channel.
        assert_eq!(match_key("DE| SPORT 1 PLUS HD"), match_key("DE| SPORT1+ FHD"));
        // Within a name it only joins its words.
        assert_eq!(match_key("ES| M+ ACCIÓN FHD"), match_key("ES| M.ACCION HD"));
        assert_eq!(match_key("BE| CRIME+INVESTIGATION"), match_key("BE| CRIME INVESTIGATION"));
        // In brackets, it is still the word.
        assert_eq!(match_key("US| AMC (Plus)"), match_key("US| AMC+"));
        assert_eq!(match_key("ESPN [+]"), match_key("ESPN Plus"));
        assert_ne!(match_key("AMC (Plus)"), match_key("AMC"));
        assert_eq!(match_key("AMC (Plus HD)"), match_key("AMC+"));
        assert_eq!(match_key("AMC [+ FHD]"), match_key("AMC+"));
        assert_eq!(match_key("AMC (Plus Full HD)"), match_key("AMC+"));
        // A quality's own plus is the quality's.
        assert_eq!(match_key("DE| RTL (HD+)"), match_key("DE| RTL HD"));
        assert_eq!(match_key("Sky Sports [4K+]"), "skysports");
    }

    #[test]
    fn greek_names_are_compared_whatever_their_case() {
        // A capital sigma is a small one wherever it stands in its word.
        assert_eq!(match_key("ΕΛΛΗΝΙΚΟΣ FM"), match_key("Ελληνικός FM"));
    }

    #[test]
    fn a_region_in_brackets_is_the_region_before_the_name() {
        assert_eq!(match_key("Sky Sports (UK)"), match_key("UK| Sky Sports HD"));
        assert_eq!(match_key("Sky Sports [UK] FHD"), "ukskysports");
        assert_ne!(match_key("Sky Sports (UK)"), match_key("Sky Sports (DE)"));
        assert_ne!(match_key("Sky Sports (UK)"), match_key("Sky Sports"));
        // Said twice, it is said once.
        assert_eq!(match_key("UK: Sky One (UK)"), match_key("UK: Sky One"));
        // Other words in brackets are tags, a country's code within more words too.
        assert_eq!(match_key("Disney (Kids)"), "disney");
        assert_eq!(match_key("Sky News (TV)"), "skynews");
        assert_eq!(match_key("Sky News (UK backup)"), "skynews");
        // A feed comes before a region, which a name of nothing else keeps.
        assert_ne!(match_key("HBO (US) (East)"), match_key("HBO (US)"));
        assert_eq!(match_key("(UK)"), "uk");
    }

    #[test]
    fn raw_after_wwe_is_its_name() {
        assert_ne!(match_key("US| WWE Raw"), match_key("US| WWE HD"));
        assert_eq!(match_key("US| WWE RAW FHD"), match_key("US| WWE Raw"));
        // Anywhere else at a name's end it is the stream's quality.
        assert_eq!(match_key("PL-VIP| AXN RAW"), match_key("PL-VIP| AXN HD"));
        assert_eq!(match_key("ES| MTV HD ᴿᴬᵂ"), "esmtv");
    }

    #[test]
    fn a_bracket_holding_a_digit_is_a_tag_unless_a_number_or_a_shift() {
        assert_eq!(match_key("GR| NOVASPORTS 1 (B1)"), match_key("GR| NOVASPORTS 1 HD"));
        assert_eq!(match_key("Sky Sport (Backup 1)"), "skysport");
        assert_eq!(match_key("Sky Sport [VIP 24/7]"), "skysport");
        assert_eq!(match_key("Sky Sport (2026-12-12 11:55:00)"), "skysport");
        assert_eq!(match_key("US (ESPN+ 289) | Football"), "usfootball");
        // A number alone, a shift and a feed stay.
        assert_eq!(match_key("US| ABC [2] HD"), "usabc2");
        assert_ne!(match_key("Channel 4 (+1)"), match_key("Channel 4"));
        assert_ne!(match_key("Sky Cinema (+24)"), match_key("Sky Cinema"));
        assert_ne!(match_key("HBO (West)"), match_key("HBO"));
    }

    #[test]
    fn names_with_their_brackets_and_weighed() {
        assert_eq!(tagged_key("BBC One (Scotland)"), match_key("BBC One Scotland"));
        assert_eq!(match_key("BBC One (Scotland)"), match_key("BBC One"));
        assert_eq!(match_key("Channel 5 (+1 hour)"), match_key("Channel 5 +1"));
        assert_eq!(match_key("ITV (+1 North)"), match_key("ITV +1 North"));
        assert_eq!(match_key("Sky Cinema (+4K)"), "skycinema");
        // A provider's streams weigh as the channel; other brackets don't.
        assert_eq!(weighed_key("UK| BBC One [Backup]"), weighed_key("UK| BBC One HD"));
        assert_eq!(weighed_key("US| ESPN [Multi Audio]"), weighed_key("US| ESPN (Multi-Sub)"));
        assert_eq!(weighed_key("BBC One ［Backup］"), weighed_key("BBC One"));
        assert_ne!(weighed_key("ITV (London)"), weighed_key("ITV (Wales)"));
        assert_ne!(weighed_key("ES| CUATRO [LIVEEVENT]"), weighed_key("ES| CUATRO"));
        assert_eq!(weighed_key("BBC One (UK)"), match_key("UK| BBC One"), "a region goes before the name");
    }
}
