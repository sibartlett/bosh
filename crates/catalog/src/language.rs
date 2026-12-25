//! Track languages, for audio and subtitles alike (playback.md#tracks):
//! one code whichever a file gives, and how close one track's tag is to
//! the one wanted, by RFC 4647 lookup.

/// A language code as one code whichever a file gives: ISO 639-2's
/// terminology code (`fra`, `deu`), for its bibliographic one (`fre`,
/// `ger`, as Matroska has them) or a two-letter one (`fr`, as MP4 often
/// has), in lower case; the language alone, any region or script after it
/// left off, but a language its group's code names with it (`zho-yue`,
/// Cantonese, isn't `zho`, Chinese, for which audio a track is in).
/// `None` when undetermined.
pub fn normalized(code: &str) -> Option<String> {
    let (language, rest) = tagged(code)?;
    let first = rest.split('-').next().unwrap_or_default();
    Some(if GROUPED.contains(&(first, language.as_str())) { format!("{language}-{first}") } else { language })
}

/// Whether audio in one language, as [`normalized`] gives it, is heard as
/// the other: the same language, or a group's code and the language it
/// means when no other is named (Mandarin, `zho-cmn`, for Chinese, `zho`;
/// Iranian Persian for Persian). Another of the group's (Cantonese) is
/// another language.
pub fn same_spoken(one: &str, other: &str) -> bool {
    let meant = |group: &str, language: &str| {
        MEANT.iter().any(|(g, l)| *g == group && language.strip_prefix(g).and_then(|r| r.strip_prefix('-')) == Some(l))
    };
    one == other || meant(one, other) || meant(other, one)
}

/// A language code as [`normalized`] gives it, with any region or script
/// after it in lower case (`por-br`, `zho-hant`).
pub fn tag(code: &str) -> Option<String> {
    let (language, rest) = tagged(code)?;
    Some(if rest.is_empty() { language } else { format!("{language}-{rest}") })
}

/// Every code of the language `code` is one of, whichever a file gives, in
/// lower case: its two letters, ISO 639-2's bibliographic and terminology
/// codes, then those withdrawn for it (`he`, `heb`, `iw`). None where it
/// isn't known here, or has a region or script after it.
pub fn codes(code: &str) -> Vec<&'static str> {
    let code = code.trim().to_ascii_lowercase();
    let row = LANGUAGES
        .iter()
        .find(|(two, bibliographic, terminology)| *two == code || *bibliographic == code || *terminology == code);
    let mut codes = Vec::new();
    for (two, bibliographic, terminology) in LANGUAGES.iter().filter(|(.., t)| row.is_some_and(|(.., same)| same == t))
    {
        for code in [*two, *bibliographic, *terminology] {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
    }
    codes
}

/// Downloaders' codes for Brazilian Portuguese, which name its region too.
pub const BRAZILIAN: [&str; 2] = ["pob", "pb"];

/// Every code of each language asked for, as files' tracks and subtitle
/// files' names may have it, in lower case, each with the region asked
/// (`pt-BR` is `por-br` too); one that isn't known, as it is. A group's
/// code asks for each of its languages too (`no` for Bokmål and Nynorsk);
/// one of the group's asks for that one alone, however it's written (`yue`
/// or `zh-yue`).
///
/// A query looks up three forms of a track's tag among them
/// ([`crate::WorksQuery`]): the whole tag; its language alone, so `pt` finds
/// `pt-BR`; and its first two parts with the hyphen after them, so `yue`,
/// which asks for `zh-yue-` too, finds `zh-yue` and `zh-yue-HK`.
pub fn every_code(asked: &[String]) -> Vec<String> {
    asked.iter().flat_map(|code| codes_of(code)).collect()
}

/// Every code of the language `code` is one of, and of those of the group
/// it names, in lower case, each with `code`'s region (`pt-BR` is `por-br`
/// too); `code` alone where it isn't known.
fn codes_of(code: &str) -> Vec<String> {
    let mut code = hyphened(code);
    if BRAZILIAN.contains(&&*code) {
        "por-br".clone_into(&mut code);
    }
    // One of a group's after the group's code is that language.
    let group = grouped(&code).map(|(group, own)| {
        code = own;
        group
    });
    let (base, region) = code.split_at(code.find('-').unwrap_or(code.len()));
    let mut known = codes(base);
    if known.is_empty() {
        known.push(base);
    }
    let mut every: Vec<String> = known.iter().map(|c| format!("{c}{region}")).collect();
    for (language, _) in GROUPED.iter().filter(|(_, group)| known.contains(group)) {
        every.extend(codes_of(&format!("{language}{region}")));
    }
    if let Some(group) = group {
        let older = OLDER.iter().filter(|(_, language)| *language == base).map(|(older, _)| *older);
        for language in known.iter().copied().chain(older) {
            // Without a region, whatever region follows: by two parts, so by
            // `zh-min-` for `zh-min-nan`, which finds a `zh-min` too: Min,
            // spoken by most as Min Nan.
            let own = match language.split('-').next() {
                Some(first) if region.is_empty() => format!("{first}-"),
                _ => format!("{language}{region}"),
            };
            every.extend(codes(group).iter().map(|group| format!("{group}-{own}")));
        }
    }
    if known.contains(&"por") && matches!(region, "" | "-br") {
        every.extend(BRAZILIAN.map(str::to_owned));
    }
    every
}

/// A code as a file gives it, in lower case, without what follows its
/// language: `pt` for `pt-BR`, and for one of a group's after the group's
/// code that one's own (`yue` for `zh-yue`).
pub(crate) fn regionless(code: &str) -> String {
    let mut code = after_group(code).unwrap_or_else(|| hyphened(code));
    code.truncate(code.find('-').unwrap_or(code.len()));
    code
}

/// The code of one of a group's languages written after the group's code,
/// in lower case, with any region or script after it: `yue-hk` for
/// `zh-yue-HK`. `None` for any other, `zh-HK` and `yue` too.
pub fn after_group(code: &str) -> Option<String> {
    let (group, own) = grouped(code)?;
    codes(group).contains(&hyphened(code).split('-').next()?).then_some(own)
}

/// How close a track's language is to the one wanted, by RFC 4647 lookup:
/// the wanted tag whole, then with a subtag dropped from its end at a time
/// (`sr-Latn-RS`, then `sr-Latn`, then `sr`), the more subtags it keeps
/// when it's the track's own tag, the closer. Another track of the
/// language (`sr-Cyrl`, or `sr-Latn` for `sr`: more than wanted isn't
/// looked up) is the least close, and one of another language, or of none
/// where one is wanted (or of one where none is), not close at all
/// (`None`). Codes are compared as [`tag`] gives them.
///
/// Where the wanted tag is a group's own code that means one of the
/// group's (`zh`, `no`, `fa`), alone or with a script and nothing else
/// (`zh-Hant`), a track in the language it means is looked up as the
/// group's code with the same region or script after it (`cmn-Hans` as
/// `zh-Hans`, `nb-NO` as `no-NO`), and each rank above is one more, so
/// that another of the group's (Cantonese, Nynorsk, Dari) alone is the
/// least close: for `zh-Hant`, `zh-Hant` and `cmn-Hant` rank 3, `zh` and
/// `cmn` 2, `zh-Hans` and `cmn-Hans` 1, `yue` and `yue-Hant` 0. The meant
/// language thus beats another of the group's at every level of detail.
///
/// A wanted region (`zh-HK`, `zh-Hant-HK`, `fa-AF`, `no-NO`) may be where
/// another of the group's is spoken, so there the meant language gains
/// nothing beyond being as close as the group's code alone when it has
/// nothing after it (`cmn` as `zh`): `cmn-HK` and `yue-HK` tie. Wanting
/// one of the group's (`yue`, `nn`, `prs`, or `cmn` itself) ranks
/// the member above an unspecified group, and skips named siblings.
pub fn closeness(wanted: Option<&str>, code: Option<&str>) -> Option<usize> {
    match (wanted.and_then(tag), code.and_then(tag)) {
        (None, None) => Some(0),
        (Some(wanted), Some(found)) => {
            let language = wanted.split('-').next().unwrap_or_default();
            if found.split('-').next() != Some(language) {
                return None;
            }
            // Only a group's code with no other of the group's after it
            // (`zh-hakka` is Hakka, as `hak` is) means the language it means.
            let wanted_language = normalized(&wanted);
            if let Some((_, member)) = wanted_language.as_deref().and_then(|name| name.split_once('-')) {
                // A named sibling isn't the requested language. Let the next
                // preference compete instead. An unspecified group is a fallback.
                let found_language = normalized(&found)?;
                if found_language == language {
                    // An extended language outside GROUPED (zh-gan, for
                    // example) is not an unspecified group either.
                    if found.split('-').nth(1).is_some_and(|first| !names_no_language(first)) {
                        return None;
                    }
                    if !MEANT.contains(&(language, member)) {
                        return Some(0);
                    }
                    let expanded = format!("{language}-{member}{}", &found[language.len()..]);
                    return Some(lookup(&wanted, &expanded).unwrap_or(1));
                }
                if Some(&found_language) != wanted_language.as_ref() {
                    return None;
                }
                return Some(lookup(&wanted, &found).unwrap_or(1));
            }
            let names_other = wanted.split('-').nth(1).is_some_and(|first| !names_no_language(first));
            let Some(meant) = MEANT.iter().find(|(group, _)| !names_other && *group == language).map(|m| m.1) else {
                return Some(lookup(&wanted, &found).unwrap_or(0));
            };
            // With a region, or anything but a script, after the group's
            // code: the meant language with nothing after it is as close
            // as the group's code alone, and no closer than another of the
            // group's otherwise.
            let rest: Vec<&str> = wanted.split('-').skip(1).collect();
            let script = |s: &str| s.len() == 4 && names_no_language(s);
            if !(rest.is_empty() || matches!(rest[..], [only] if script(only))) {
                let bare = found == format!("{language}-{meant}");
                return Some(lookup(&wanted, &found).unwrap_or(usize::from(bare)));
            }
            // The track's subtag after the group's code: the meant language
            // is looked up without it, another of the group's not at all.
            let mut subtags = found.split('-');
            let group = subtags.next().unwrap_or_default();
            let rest: Vec<&str> = subtags.collect();
            let (found, own) = match rest.first().copied() {
                Some(first) if first == meant => {
                    (std::iter::once(group).chain(rest[1..].iter().copied()).collect::<Vec<_>>().join("-"), true)
                }
                Some(first) => (found.clone(), names_no_language(first)),
                None => (found.clone(), true),
            };
            Some(match lookup(&wanted, &found) {
                Some(close) => close + 1,
                None => usize::from(own),
            })
        }
        _ => None,
    }
}

/// A subtag after a group's code as the language of the group's it names,
/// where it names one by its two-letter code (`nb` after `no`, as
/// Bokmål's `nob`); else as it is.
fn member<'a>(group: &str, subtag: &'a str) -> &'a str {
    LANGUAGES
        .iter()
        .find(|(two, _, terminology)| *two == subtag && GROUPED.contains(&(*terminology, group)))
        .map_or(subtag, |(_, _, terminology)| terminology)
}

/// Whether a subtag after a language names no other: a script (`hant`), a
/// region (`tw`, `419`) or the start of a private use (`x`). Another,
/// such as `yue` after `zh`, an extended language (`min-nan`, `hakka`,
/// `gan`) or a variant, names another of the group's, or may.
fn names_no_language(subtag: &str) -> bool {
    let letters = subtag.bytes().all(|b| b.is_ascii_alphabetic());
    match subtag.len() {
        1 => true,
        2 | 4 => letters,
        3 => subtag.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    }
}

/// How many subtags of `wanted` are kept where, dropping one from its end
/// at a time, it is `found`; `None` where it never is.
fn lookup(wanted: &str, found: &str) -> Option<usize> {
    let mut range: Vec<&str> = wanted.split('-').collect();
    while !range.is_empty() {
        if range.join("-") == found {
            return Some(range.len());
        }
        range.pop();
        // A one-letter subtag left at the end (`x` of a private use) goes
        // with what followed it.
        if range.last().is_some_and(|s| s.len() == 1) {
            range.pop();
        }
    }
    None
}

/// A code in lower case, with hyphens between its parts, as they're
/// compared: some files' tags join a region with an underscore (`pt_BR`).
pub fn hyphened(code: &str) -> String {
    code.trim().to_ascii_lowercase().replace('_', "-")
}

/// A code's language, as [`normalized`] gives it, and the rest of it in
/// lower case.
fn tagged(code: &str) -> Option<(String, String)> {
    let code = hyphened(code);
    let (code, rest) = code.split_once('-').unwrap_or((&code, ""));
    if code.is_empty() || matches!(code, "und" | "unk" | "mis" | "mul" | "zxx") {
        return None;
    }
    // Downloaders' Brazilian Portuguese, as `pt-BR` is.
    if BRAZILIAN.contains(&code) {
        let region = if rest.is_empty() || rest == "br" || rest.starts_with("br-") {
            rest.to_owned()
        } else {
            format!("br-{rest}")
        };
        return Some(("por".to_owned(), if region.is_empty() { "br".to_owned() } else { region }));
    }
    let same = LANGUAGES.iter().find(|(two, bibliographic, _)| *two == code || *bibliographic == code);
    let code = same.map_or(code, |(_, _, terminology)| terminology);
    // A language ISO 639-3 names that 639-2 groups (or that 639-1 names
    // apart from its group, as `nb` is Bokmål), as its group's with it
    // after, as BCP 47 writes it (`zh-yue`): another of the group's to one
    // who wants the group, the closest to one who wants it.
    if let Some((_, group)) = GROUPED.iter().find(|(language, _)| *language == code) {
        return Some(((*group).to_owned(), if rest.is_empty() { code.to_owned() } else { format!("{code}-{rest}") }));
    }
    // The older Chinese tags name the same languages in either direction,
    // whatever follows them (`zh-min-nan-TW`).
    for (older, language) in OLDER {
        if code == "zho"
            && let Some(tail) = rest.strip_prefix(older).filter(|tail| tail.is_empty() || tail.starts_with('-'))
        {
            return Some((code.to_owned(), format!("{language}{tail}")));
        }
    }
    let first = rest.split('-').next().unwrap_or_default();
    Some((code.to_owned(), format!("{}{}", member(code, first), &rest[first.len()..])))
}

/// The group of the language `code` is, where it's one of a group's, and
/// its own code with any region or script after it: `zho` and `yue-hk` for
/// `zh-yue-HK`.
fn grouped(code: &str) -> Option<(&'static str, String)> {
    let (group, own) = tagged(code)?;
    let language = own.split('-').next()?;
    let (_, group) = GROUPED.iter().find(|of| **of == (language, group.as_str()))?;
    Some((group, own))
}

/// Languages by their two-letter code, ISO 639-2 bibliographic code where
/// it differs (else the terminology code again), and terminology code.
const LANGUAGES: &[(&str, &str, &str)] = &[
    ("aa", "aar", "aar"),
    ("ab", "abk", "abk"),
    ("ae", "ave", "ave"),
    ("af", "afr", "afr"),
    ("ak", "aka", "aka"),
    ("am", "amh", "amh"),
    ("an", "arg", "arg"),
    ("ar", "ara", "ara"),
    ("as", "asm", "asm"),
    ("av", "ava", "ava"),
    ("ay", "aym", "aym"),
    ("az", "aze", "aze"),
    ("ba", "bak", "bak"),
    ("be", "bel", "bel"),
    ("bg", "bul", "bul"),
    ("bi", "bis", "bis"),
    ("bm", "bam", "bam"),
    ("bn", "ben", "ben"),
    ("bo", "tib", "bod"),
    ("br", "bre", "bre"),
    ("bs", "bos", "bos"),
    ("ca", "cat", "cat"),
    ("ce", "che", "che"),
    ("ch", "cha", "cha"),
    ("co", "cos", "cos"),
    ("cr", "cre", "cre"),
    ("cs", "cze", "ces"),
    ("cu", "chu", "chu"),
    ("cv", "chv", "chv"),
    ("cy", "wel", "cym"),
    ("da", "dan", "dan"),
    ("de", "ger", "deu"),
    ("dv", "div", "div"),
    ("dz", "dzo", "dzo"),
    ("ee", "ewe", "ewe"),
    ("el", "gre", "ell"),
    ("en", "eng", "eng"),
    ("eo", "epo", "epo"),
    ("es", "spa", "spa"),
    ("et", "est", "est"),
    ("eu", "baq", "eus"),
    ("fa", "per", "fas"),
    ("ff", "ful", "ful"),
    ("fi", "fin", "fin"),
    ("fj", "fij", "fij"),
    ("fo", "fao", "fao"),
    ("fr", "fre", "fra"),
    ("fy", "fry", "fry"),
    ("ga", "gle", "gle"),
    ("gd", "gla", "gla"),
    ("gl", "glg", "glg"),
    ("gn", "grn", "grn"),
    ("gu", "guj", "guj"),
    ("gv", "glv", "glv"),
    ("ha", "hau", "hau"),
    ("he", "heb", "heb"),
    ("hi", "hin", "hin"),
    ("ho", "hmo", "hmo"),
    ("hr", "hrv", "hrv"),
    ("ht", "hat", "hat"),
    ("hu", "hun", "hun"),
    ("hy", "arm", "hye"),
    ("hz", "her", "her"),
    ("ia", "ina", "ina"),
    ("id", "ind", "ind"),
    ("ie", "ile", "ile"),
    ("ig", "ibo", "ibo"),
    ("ii", "iii", "iii"),
    ("ik", "ipk", "ipk"),
    ("io", "ido", "ido"),
    ("is", "ice", "isl"),
    ("it", "ita", "ita"),
    ("iu", "iku", "iku"),
    ("ja", "jpn", "jpn"),
    ("jv", "jav", "jav"),
    ("ka", "geo", "kat"),
    ("kg", "kon", "kon"),
    ("ki", "kik", "kik"),
    ("kj", "kua", "kua"),
    ("kk", "kaz", "kaz"),
    ("kl", "kal", "kal"),
    ("km", "khm", "khm"),
    ("kn", "kan", "kan"),
    ("ko", "kor", "kor"),
    ("kr", "kau", "kau"),
    ("ks", "kas", "kas"),
    ("ku", "kur", "kur"),
    ("kv", "kom", "kom"),
    ("kw", "cor", "cor"),
    ("ky", "kir", "kir"),
    ("la", "lat", "lat"),
    ("lb", "ltz", "ltz"),
    ("lg", "lug", "lug"),
    ("li", "lim", "lim"),
    ("ln", "lin", "lin"),
    ("lo", "lao", "lao"),
    ("lt", "lit", "lit"),
    ("lu", "lub", "lub"),
    ("lv", "lav", "lav"),
    ("mg", "mlg", "mlg"),
    ("mh", "mah", "mah"),
    ("mi", "mao", "mri"),
    ("mk", "mac", "mkd"),
    ("ml", "mal", "mal"),
    ("mn", "mon", "mon"),
    ("mr", "mar", "mar"),
    ("ms", "may", "msa"),
    ("mt", "mlt", "mlt"),
    ("my", "bur", "mya"),
    ("na", "nau", "nau"),
    ("nb", "nob", "nob"),
    ("nd", "nde", "nde"),
    ("ne", "nep", "nep"),
    ("ng", "ndo", "ndo"),
    ("nl", "dut", "nld"),
    ("nn", "nno", "nno"),
    ("no", "nor", "nor"),
    ("nr", "nbl", "nbl"),
    ("nv", "nav", "nav"),
    ("ny", "nya", "nya"),
    ("oc", "oci", "oci"),
    ("oj", "oji", "oji"),
    ("om", "orm", "orm"),
    ("or", "ori", "ori"),
    ("os", "oss", "oss"),
    ("pa", "pan", "pan"),
    ("pi", "pli", "pli"),
    ("pl", "pol", "pol"),
    ("ps", "pus", "pus"),
    ("pt", "por", "por"),
    ("qu", "que", "que"),
    ("rm", "roh", "roh"),
    ("rn", "run", "run"),
    ("ro", "rum", "ron"),
    ("ru", "rus", "rus"),
    ("rw", "kin", "kin"),
    ("sa", "san", "san"),
    ("sc", "srd", "srd"),
    ("sd", "snd", "snd"),
    ("se", "sme", "sme"),
    ("sg", "sag", "sag"),
    ("si", "sin", "sin"),
    ("sk", "slo", "slk"),
    ("sl", "slv", "slv"),
    ("sm", "smo", "smo"),
    ("sn", "sna", "sna"),
    ("so", "som", "som"),
    ("sq", "alb", "sqi"),
    ("sr", "srp", "srp"),
    ("ss", "ssw", "ssw"),
    ("st", "sot", "sot"),
    ("su", "sun", "sun"),
    ("sv", "swe", "swe"),
    ("sw", "swa", "swa"),
    ("ta", "tam", "tam"),
    ("te", "tel", "tel"),
    ("tg", "tgk", "tgk"),
    ("th", "tha", "tha"),
    ("ti", "tir", "tir"),
    ("tk", "tuk", "tuk"),
    ("tl", "tgl", "tgl"),
    ("tn", "tsn", "tsn"),
    ("to", "ton", "ton"),
    ("tr", "tur", "tur"),
    ("ts", "tso", "tso"),
    ("tt", "tat", "tat"),
    ("tw", "twi", "twi"),
    ("ty", "tah", "tah"),
    ("ug", "uig", "uig"),
    ("uk", "ukr", "ukr"),
    ("ur", "urd", "urd"),
    ("uz", "uzb", "uzb"),
    ("ve", "ven", "ven"),
    ("vi", "vie", "vie"),
    ("vo", "vol", "vol"),
    ("wa", "wln", "wln"),
    ("wo", "wol", "wol"),
    ("xh", "xho", "xho"),
    ("yi", "yid", "yid"),
    ("yo", "yor", "yor"),
    ("za", "zha", "zha"),
    ("zh", "chi", "zho"),
    ("zu", "zul", "zul"),
    // Codes withdrawn that files still have, as the code they became
    // (`iw`, as YouTube writes Hebrew): two letters by IANA's Language
    // Subtag Registry (`Preferred-Value`), three by ISO 639-2's change
    // notice (loc.gov/standards/iso639-2/php/code_changes.php).
    ("in", "ind", "ind"),
    ("iw", "heb", "heb"),
    ("ji", "yid", "yid"),
    ("jw", "jav", "jav"),
    ("mo", "mol", "ron"),
    // Serbo-Croatian, written in Latin letters as Croatian is.
    ("sh", "scr", "hrv"),
    ("sr", "scc", "srp"),
];

/// ISO 639-3's languages that files name and 639-2 groups, with their
/// group's terminology code.
const GROUPED: &[(&str, &str)] = &[
    ("cmn", "zho"),
    ("yue", "zho"),
    ("wuu", "zho"),
    ("hak", "zho"),
    ("nan", "zho"),
    ("pes", "fas"),
    ("prs", "fas"),
    ("arz", "ara"),
    ("ckb", "kur"),
    ("kmr", "kur"),
    // Norwegian's two written standards, which files name more often than
    // Norwegian itself, and TMDB never does (it says `no`).
    ("nob", "nor"),
    ("nno", "nor"),
];

/// What older tags name languages of Chinese by after its code, with their
/// codes in [`GROUPED`].
const OLDER: [(&str, &str); 2] = [("hakka", "hak"), ("min-nan", "nan")];

/// The language a group's code means when no other is named, of those in
/// [`GROUPED`]: as a file or a profile says `zh` for Mandarin, and `no`
/// for Bokmål, which most Norwegian is written in.
const MEANT: &[(&str, &str)] = &[("zho", "cmn"), ("fas", "pes"), ("nor", "nob")];

#[cfg(test)]
mod tests {
    use super::*;

    /// Codes of any shape, as a file or a person may give them, from a
    /// seeded generator (SplitMix64) so every run tries the same: known
    /// codes in any case, with subtags of any length after `-` or `_`, now
    /// and then very many, and any characters. A small copy of the scan's
    /// fuzz tests' generator (crates/scan/src/fuzz.rs), which this crate
    /// can't reach: that one is built only for the scan's own tests.
    struct Codes(u64);

    impl Codes {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn code(&mut self) -> String {
            const PIECES: &[&str] = &[
                "-", "_", "x", "br", "BR", "419", "Hant", "hans", "TW", "und", "pb", "pob", "yue", "zh", "", " ", "İ",
                "ß", "\u{301}", "😀",
            ];
            let (one, _, three) = LANGUAGES[self.below(LANGUAGES.len())];
            let mut code = match self.below(4) {
                0 => one.to_uppercase(),
                1 => three.to_owned(),
                2 => GROUPED[self.below(GROUPED.len())].0.to_owned(),
                _ => String::new(),
            };
            let many = if self.below(30) == 0 { 2000 } else { 6 };
            for _ in 0..self.below(many) {
                if self.below(6) == 0 {
                    code.push(char::from_u32(self.next() as u32 % 0x11_0000).unwrap_or('?'));
                } else {
                    code.push_str(PIECES[self.below(PIECES.len())]);
                }
            }
            code
        }
    }

    /// Whatever code is given, it reads at once, as one code, and is as
    /// close to itself as its subtags make it. `BOSH_FUZZ_CASES` and
    /// `BOSH_FUZZ_SEED` choose other cases, as the scan's checks do; a
    /// failure names the codes.
    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test's own time")]
    fn any_code_reads() {
        // As the scan's: other cases, and more of them, to look further.
        let number = |var: &str| std::env::var(var).ok().and_then(|v| v.trim().parse::<u64>().ok());
        let cases = number("BOSH_FUZZ_CASES").unwrap_or(3000);
        let mut codes = Codes(number("BOSH_FUZZ_SEED").unwrap_or(0x504C_4559));
        let started = std::time::Instant::now();
        for _ in 0..cases {
            let (wanted, found) = (codes.code(), codes.code());
            let (normal, tagged) = (normalized(&wanted), tag(&wanted));
            assert_eq!(normal.is_some(), tagged.is_some(), "{wanted:?}");
            let language = |code: &str| code.split('-').next().map(str::to_owned);
            assert_eq!(normal.as_deref().and_then(language), tagged.as_deref().and_then(language), "{wanted:?}");
            // A code of letters, digits and hyphens is its own tag; one with
            // spaces in it, which no file names, is no tag anyway.
            if wanted.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                assert_eq!(tag(tagged.as_deref().unwrap_or("und")), tagged, "a tag is its own: {wanted:?}");
            }
            let subtags = tagged.as_deref().map_or(0, |t| t.split('-').count());
            let own = closeness(Some(&wanted), Some(&wanted));
            // One more for a group's own code that means one of the group's.
            let most = subtags + usize::from(normal.as_deref().is_some_and(|n| MEANT.iter().any(|(g, _)| *g == n)));
            assert!(tagged.is_none() || own.is_some_and(|n| n <= most), "{wanted:?}: {own:?}");
            let close = closeness(Some(&wanted), Some(&found));
            assert!(close.is_none_or(|n| n <= most), "{wanted:?}, {found:?}: {close:?}");
            closeness(None, Some(&found));
        }
        // Five seconds for the cases run by default, and a second a thousand
        // for those asked for besides.
        let most = std::time::Duration::from_secs(5 + cases.saturating_sub(3000) / 1000);
        assert!(started.elapsed() < most, "{:?}", started.elapsed());
    }

    #[test]
    fn a_groups_code_is_heard_as_the_language_it_means() {
        let heard = |a: &str, b: &str| same_spoken(&normalized(a).unwrap(), &normalized(b).unwrap());
        assert!(heard("cmn", "zh"), "Mandarin is what zh means");
        assert!(heard("zh-Hans", "cmn"));
        assert!(heard("pes", "fa"));
        assert!(heard("fre", "fr"));
        assert!(!heard("yue", "zh"), "Cantonese isn't");
        assert!(!heard("yue", "cmn"));
        assert!(!heard("prs", "fa"), "nor Dari");
        assert!(!heard("en", "zh"));
        for bokmal in ["nob", "nb", "nb-NO", "no-nb"] {
            assert!(heard(bokmal, "no"), "{bokmal} is what no means");
            assert!(heard("nor", bokmal), "{bokmal}");
        }
        assert!(!heard("nno", "no"), "Nynorsk isn't");
        assert!(!heard("nn", "nob"));
    }

    #[test]
    fn one_language_is_one_whichever_code_the_file_gives() {
        for code in ["fre", "fra", "fr", "FR", "fr-CA"] {
            assert_eq!(normalized(code).as_deref(), Some("fra"), "{code}");
        }
        assert_eq!(normalized("und"), None);
        assert_eq!(normalized("tlh").as_deref(), Some("tlh"), "one it doesn't know, as it is");
        assert_eq!(tag("pt_BR").as_deref(), Some("por-br"));
        assert_eq!(tag("zh-Hant-TW").as_deref(), Some("zho-hant-tw"));
        assert_eq!(normalized("bn"), normalized("ben"));
        for (old, new) in [
            ("iw", "he"),
            ("in", "id"),
            ("ji", "yi"),
            ("jw", "jv"),
            ("mo", "ro"),
            ("mol", "ro"),
            ("scr", "hr"),
            ("scc", "sr"),
        ] {
            assert_eq!(normalized(old), normalized(new), "{old}");
        }
        assert_eq!((tag("pob").as_deref(), tag("pb").as_deref()), (Some("por-br"), Some("por-br")));
        assert_eq!(tag("yue").as_deref(), Some("zho-yue"));
        assert_eq!(tag("pb-BR").as_deref(), Some("por-br"));
        assert_eq!(normalized("yue").as_deref(), Some("zho-yue"), "Cantonese audio isn't Chinese subtitles'");
        assert_eq!(normalized("zh-yue"), normalized("yue"));
        assert_eq!(normalized("zh-Hant").as_deref(), Some("zho"));
        assert_eq!(closeness(Some("zh"), Some("yue")), Some(0), "another of the group's");
        assert_eq!(closeness(Some("yue"), Some("zh-yue")), Some(2));
        assert_eq!(closeness(Some("yue"), Some("cmn")), None, "of the group, not it");
        assert_eq!(closeness(Some("pt-BR"), Some("pob")), Some(2));
        assert_eq!(normalized("nb").as_deref(), Some("nor-nob"), "Bokmål, as its group's");
        assert_eq!(normalized("nn"), normalized("nno"));
        assert_eq!(closeness(Some("no"), Some("nob")), closeness(Some("no"), Some("no")), "what no means");
        assert_eq!(closeness(Some("no"), Some("nno")), Some(0), "another of the group's");
        assert_eq!(closeness(Some("zh"), Some("cmn")), closeness(Some("zh"), Some("zh")), "what zh means");
        assert_eq!(closeness(Some("nb"), Some("nob")), Some(2));
        for (two, _, terminology) in LANGUAGES {
            let grouped = GROUPED.iter().find(|(language, _)| language == terminology);
            let wanted =
                grouped.map_or_else(|| (*terminology).to_owned(), |(language, group)| format!("{group}-{language}"));
            assert_eq!(normalized(two), Some(wanted), "{two}");
        }
    }

    #[test]
    fn a_languages_codes_are_found_by_any_of_them() {
        for (codes_of, all) in [
            ("fr", &["fr", "fre", "fra"][..]),
            ("eng", &["en", "eng"]),
            (" IW ", &["he", "heb", "iw"]),
            ("ron", &["ro", "rum", "ron", "mo", "mol"]),
            ("ab", &["ab", "abk"]),
            ("nb", &["nb", "nob"]),
            ("tlh", &[]),
            ("pt-BR", &[]),
            ("", &[]),
        ] {
            assert_eq!(codes(codes_of), all, "{codes_of}");
        }
        for (two, bibliographic, terminology) in LANGUAGES {
            for code in [two, bibliographic, terminology] {
                assert!(codes(two).contains(code) && codes(code) == codes(two), "{code} is one language's");
            }
        }
    }

    /// How a query looks a track's language up among [`every_code`]'s, and a
    /// subtitle file's beside a video, both as
    /// [`crate::sql_copies::unnumbered`] has them.
    const LOOKUPS: [&str; 2] = [
        "lower(replace(ft.language, '_', '-')) IN (SELECT value FROM json_each(?R)) \
         OR lower(substr(ft.language, 1, instr(replace(ft.language, '_', '-') || '-', '-') - 1)) \
         IN (SELECT value FROM json_each(?R)) \
         OR length(ft.language) > 3 AND lower(substr(replace(ft.language, '_', '-') || '-', 1, instr(replace(ft.language, '_', '-') || '-', '-') \
         + instr(substr(replace(ft.language, '_', '-') || '-', instr(replace(ft.language, '_', '-') || '-', '-') + 1), '-'))) \
         IN (SELECT value FROM json_each(?R)))",
        "json_extract(b.value, '$.kind') = 'subtitle' \
         AND (lower(json_extract(b.value, '$.language')) IN (SELECT value FROM json_each(?R)) \
         OR lower(substr(json_extract(b.value, '$.language'), 1, \
         instr(json_extract(b.value, '$.language') || '-', '-') - 1)) IN (SELECT value FROM json_each(?R)) \
         OR length(json_extract(b.value, '$.language')) > 3 AND lower(substr(json_extract(b.value, '$.language') || '-', 1, instr(json_extract(b.value, '$.language') || '-', '-') \
         + instr(substr(json_extract(b.value, '$.language') || '-', \
         instr(json_extract(b.value, '$.language') || '-', '-') + 1), '-'))) IN (SELECT value FROM json_each(?R)))",
    ];

    #[test]
    fn every_query_looks_languages_up_alike() {
        // Smart rules and listings' filters find the same titles.
        let starts = ["lower(replace(ft.language,", "lower(json_extract(b.value, '$.language')) IN"];
        for ((lookup, start), at_least) in LOOKUPS.into_iter().zip(starts).zip([5, 3]) {
            let mut looked = 0;
            for (name, source) in crate::sql_copies::sources().into_iter().filter(|(name, _)| name != "language.rs") {
                let source = crate::sql_copies::unnumbered(&source);
                let found = source.matches(start).count();
                assert_eq!(source.matches(lookup).count(), found, "a query in {name} looks a language up differently");
                looked += found;
            }
            assert!(looked >= at_least, "{looked} found: {lookup}");
        }
    }

    #[test]
    fn a_groups_code_asks_for_its_languages_and_theirs_for_themselves() {
        for (asked, all) in [
            ("no", &["no", "nor", "nb", "nob", "nn", "nno"][..]),
            ("NOR-no", &["no-no", "nor-no", "nb-no", "nob-no", "nn-no", "nno-no"]),
            ("nob", &["nb", "nob"]),
            ("nn", &["nn", "nno"]),
            ("zho", &["zh", "chi", "zho", "cmn", "yue", "wuu", "hak", "nan"]),
            ("cmn", &["cmn"]),
            ("ZH_cmn", &["cmn"]),
            ("zh-hakka-TW", &["hak-tw"]),
            ("fr", &["fr", "fre", "fra"]),
            ("pt", &["pt", "por", "pob", "pb"]),
        ] {
            // But for those after a group's code, looked at below.
            let (after, alone): (Vec<String>, Vec<String>) =
                every_code(&[asked.to_owned()]).into_iter().partition(|c| after_group(c).is_some() || c.ends_with('-'));
            assert_eq!(alone, all, "{asked}");
            assert_eq!(after.is_empty(), ["fr", "pt"].contains(&asked), "{asked}: {after:?}");
        }
        for (asked, all) in [
            ("yue", &["yue", "zh-yue-", "chi-yue-", "zho-yue-"][..]),
            ("chi-yue-HK", &["yue-hk", "zh-yue-hk", "chi-yue-hk", "zho-yue-hk"]),
            ("nn", &["nn", "nno", "no-nn-", "nor-nn-", "no-nno-", "nor-nno-"]),
            ("zh-min-nan", &["nan", "zh-nan-", "chi-nan-", "zho-nan-", "zh-min-", "chi-min-", "zho-min-"]),
            ("nan-TW", &["nan-tw", "zh-nan-tw", "chi-nan-tw", "zho-nan-tw", "zh-min-nan-tw"]),
            ("zh-gan", &["zh-gan", "chi-gan", "zho-gan"]),
        ] {
            let every = every_code(&[asked.to_owned()]);
            assert_eq!(every.iter().take(all.len()).collect::<Vec<_>>(), all.iter().collect::<Vec<_>>(), "{asked}");
        }
        for (code, language) in [
            ("zh_yue_HK", "yue"),
            ("no-nb", "nob"),
            ("zh-min-nan", "nan"),
            ("yue-HK", "yue"),
            ("NB", "nb"),
            ("zh-Hant", "zh"),
            ("pt_BR", "pt"),
            ("en-yue", "en"),
            ("und", "und"),
        ] {
            assert_eq!(regionless(code), language, "{code}");
        }
        for (language, group) in GROUPED {
            let of_group = every_code(&[(*group).to_owned()]);
            assert!(every_code(&[(*language).to_owned()]).iter().all(|c| of_group.contains(c)), "{language}");
        }
    }

    #[test]
    fn a_tag_is_looked_up_dropping_a_subtag_at_a_time() {
        let wanted = Some("sr-Latn-RS");
        assert_eq!(closeness(wanted, Some("sr-Latn-RS")), Some(3));
        assert_eq!(closeness(wanted, Some("srp-latn")), Some(2));
        assert_eq!(closeness(wanted, Some("srp")), Some(1));
        assert_eq!(closeness(wanted, Some("sr-Cyrl")), Some(0), "another of the language");
        assert_eq!(closeness(wanted, Some("sr-Latn-ME")), Some(0));
        assert_eq!(closeness(wanted, Some("jpn")), None);
        assert_eq!(closeness(wanted, None), None, "undetermined");
        assert_eq!(closeness(Some("sr"), Some("sr-Latn")), Some(0), "more than wanted isn't looked up");
        assert_eq!(closeness(Some("pt"), Some("pt-BR")), Some(0));
        assert_eq!(closeness(Some("ar"), Some("ar-EG")), Some(0), "a group with no language it means");
        assert_eq!(closeness(Some("ar"), Some("arz")), Some(0));
        assert_eq!(closeness(None, Some("und")), Some(0), "undetermined for undetermined");
        assert_eq!(closeness(None, Some("eng")), None);
        assert_eq!(closeness(Some("en-x-sdh-a"), Some("en")), Some(1), "a private use goes whole");
        assert_eq!(closeness(Some("en-x-sdh"), Some("en-x")), Some(0));
    }

    #[test]
    fn a_groups_code_is_looked_up_with_the_language_it_means_in_it() {
        // Wanted, then the tracks from closest to least close; those in one
        // slice rank the same.
        let cases: &[(&str, &[&[&str]])] = &[
            (
                "zh",
                &[
                    &["zh", "cmn", "zh-cmn"],
                    &["cmn-Hans", "zh-Hans", "cmn-Hant-TW", "zh-419", "zh-x-sdh"],
                    &["yue", "yue-Hant", "nan", "zh-min-nan", "zh-hakka", "zh-gan"],
                ],
            ),
            (
                "zh-Hant",
                &[
                    &["zh-Hant", "cmn-Hant", "zh-cmn-Hant"],
                    &["zh", "cmn"],
                    &["cmn-Hans", "zh-Hans", "cmn-Hant-HK"],
                    &["yue", "yue-Hant", "yue-HK"],
                ],
            ),
            ("zh-Hans", &[&["zh-Hans", "cmn-Hans"], &["zh", "cmn"], &["cmn-Hant", "zh-TW"], &["yue-Hans", "yue"]]),
            ("no", &[&["no", "nob", "nb", "no-nb"], &["nb-NO", "no-NO", "no-nb-NO"], &["nn", "nno", "nn-NO", "no-nn"]]),
            ("fa", &[&["fa", "pes"], &["pes-IR", "fa-IR"], &["prs", "prs-AF"]]),
        ];
        for (wanted, ranks) in cases {
            let mut above = None;
            for same in *ranks {
                let close = closeness(Some(wanted), Some(same[0])).expect(same[0]);
                for track in *same {
                    assert_eq!(closeness(Some(wanted), Some(track)), Some(close), "{wanted}: {track} as {}", same[0]);
                }
                assert!(above.is_none_or(|a| a > close), "{wanted}: {} isn't below the one before", same[0]);
                above = Some(close);
            }
        }
        assert_eq!(closeness(Some("zh-Hant"), Some("cmn-Hant")), Some(3));
        assert_eq!(closeness(Some("zh-Hant"), Some("yue")), Some(0));
    }

    /// A specific language beats an unspecified group and excludes siblings.
    #[test]
    fn wanting_one_of_a_group_skips_other_languages() {
        let cases = [
            ("yue", "yue", Some(2)),
            ("yue", "zh-yue", Some(2)),
            ("yue", "zh", Some(0)),
            ("yue", "yue-HK", Some(1)),
            ("yue", "cmn", None),
            ("yue", "cmn-Hans", None),
            ("yue", "nn", None),
            ("yue-HK", "yue-HK", Some(3)),
            ("yue-HK", "yue", Some(2)),
            ("yue-HK", "zh", Some(0)),
            ("yue-HK", "yue-TW", Some(1)),
            ("yue-HK", "cmn", None),
            ("yue-HK", "cmn-HK", None),
            ("yue-HK", "zh-HK", Some(0)),
            ("nn", "nno", Some(2)),
            ("nn", "no-nn", Some(2)),
            ("cmn-Hans", "zh-Hans", Some(3)),
            ("nn", "no", Some(0)),
            ("nn", "nb", None),
            ("nn", "nb-NO", None),
            ("nn", "nn-NO", Some(1)),
            ("prs", "prs", Some(2)),
            ("prs", "fa", Some(0)),
            ("prs", "pes", None),
            ("prs", "pes-IR", None),
            ("cmn", "cmn", Some(2)),
            ("cmn", "zh", Some(2)),
            ("cmn", "zh-Hans", Some(1)),
            ("cmn", "yue", None),
            ("cmn", "zh-gan", None),
            ("yue", "zh-hakka", None),
            ("zh-min-nan", "zh-min-nan", Some(2)),
            ("zh-min-nan", "zh", Some(0)),
            ("zh-min-nan", "cmn", None),
            ("zh-min-nan", "nan", Some(2)),
            ("zh-hakka", "cmn", None),
            ("hak", "zh-hakka", Some(2)),
            ("nan", "zh-min-nan-TW", Some(1)),
            ("zh-min-nan-TW", "nan-TW", Some(3)),
            ("hak-TW", "zh-hakka-TW", Some(3)),
            ("zh-hakka-TW", "cmn-TW", None),
            ("nan", "zh-min-nan", Some(2)),
        ];
        for (wanted, track, close) in cases {
            assert_eq!(closeness(Some(wanted), Some(track)), close, "{wanted}: {track}");
        }
        let cantonese = Some("yue-HK");
        assert!(closeness(cantonese, Some("cmn")) <= closeness(cantonese, Some("yue-TW")), "Mandarin is no closer");
    }

    /// Wanting a group's code with a region, where another of the group's
    /// may be spoken, the meant language gains nothing from it: ranks are
    /// lookup's, and the meant language with nothing after it is as close
    /// as the group's code alone.
    #[test]
    fn a_groups_code_with_a_region_ranks_by_lookup() {
        let cases = [
            ("zh-HK", "zh-HK", 2),
            ("zh-HK", "zh", 1),
            ("zh-HK", "cmn", 1),
            ("zh-HK", "cmn-HK", 0),
            ("zh-HK", "yue-HK", 0),
            ("zh-HK", "yue", 0),
            ("zh-HK", "zh-Hant", 0),
            ("zh-MO", "cmn-MO", 0),
            ("zh-MO", "yue-MO", 0),
            ("zh-TW", "cmn-TW", 0),
            ("zh-Hant-HK", "zh-Hant-HK", 3),
            ("zh-Hant-HK", "zh-Hant", 2),
            ("zh-Hant-HK", "zh", 1),
            ("zh-Hant-HK", "cmn", 1),
            ("zh-Hant-HK", "cmn-Hant", 0),
            ("zh-Hant-HK", "cmn-Hant-HK", 0),
            ("zh-Hant-HK", "yue-Hant-HK", 0),
            ("zh-Hant-HK", "yue", 0),
            ("fa-AF", "fa-AF", 2),
            ("fa-AF", "fa", 1),
            ("fa-AF", "pes", 1),
            ("fa-AF", "pes-AF", 0),
            ("fa-AF", "prs-AF", 0),
            ("fa-AF", "prs", 0),
            ("no-NO", "no", 1),
            ("no-NO", "nb", 1),
            ("no-NO", "nb-NO", 0),
            ("no-NO", "nn-NO", 0),
            ("no-NO", "no-nb", 1),
            ("fa-IR", "fa-IR", 2),
            ("fa-IR", "pes", 1),
            ("fa-IR", "pes-IR", 0),
            ("fa-IR", "prs", 0),
            ("zh-Hant-TW", "zh-Hant-TW", 3),
            ("zh-Hant-TW", "cmn", 1),
            ("zh-Hant-TW", "cmn-Hant-TW", 0),
            ("zh-Hant-TW", "yue-Hant-TW", 0),
            ("zh-Hans-CN", "zh-Hans-CN", 3),
            ("zh-Hans-CN", "cmn", 1),
            ("zh-Hans-CN", "cmn-Hans-CN", 0),
            ("zh-Hans-CN", "yue", 0),
        ];
        for (wanted, track, close) in cases {
            assert_eq!(closeness(Some(wanted), Some(track)), Some(close), "{wanted}: {track}");
        }
        for (wanted, meant, other) in [("zh-HK", "cmn-HK", "yue-HK"), ("fa-AF", "pes-AF", "prs-AF")] {
            assert_eq!(closeness(Some(wanted), Some(meant)), closeness(Some(wanted), Some(other)), "{wanted}");
        }
    }
}
