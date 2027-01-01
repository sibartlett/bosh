//! Subtitle files beside a movie's file (scanning.md#sidecars):
//! `<name>.<ext>`, or `<name>.<language>[.forced][.sdh][.default].<ext>`
//! with a title's words around the language, in SubRip, WebVTT, ASS or
//! PGS. What a name says is kept in the file's `sidecars`; the file itself
//! is read only when it plays.

use std::collections::HashMap;

use catalog::SubtitleSidecar;
use sources_api::Entry;

use crate::names::fold;

/// Subtitle files kept, by extension in lower case, with the codec the
/// transcoder names each by.
pub const EXTENSIONS: &[(&str, &str)] =
    &[("srt", "subrip"), ("vtt", "webvtt"), ("ass", "ass"), ("ssa", "ssa"), ("sup", "hdmv_pgs_subtitle")];

/// A location's subtitle files, each with its name as
/// [`crate::names::fold`] makes it, and its videos' names without their
/// extensions, folded so too, both by their folders as they're written: a
/// folder named alike in another case is another.
pub struct Listed<'a> {
    pub by_folder: &'a HashMap<String, Vec<(String, Entry)>>,
    pub videos: &'a HashMap<String, Vec<String>>,
}

/// The folder and the name of `path`.
pub fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The path of `name` in `folder`, as [`split`] takes it apart.
pub(crate) fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

/// A name without its extension.
pub fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// The subtitle files of the video at `path`, by path: those named after
/// it beside it, each the longest named video's of its folder (`Heat.en.srt`
/// is `Heat.mkv`'s, `Heat 2.en.srt` isn't).
pub fn subtitles_for<'a>(listed: &Listed<'a>, path: &str) -> Vec<&'a Entry> {
    let (folder, file) = split(path);
    let Some(entries) = listed.by_folder.get(folder) else { return Vec::new() };
    let own = fold(stem(file));
    let others = listed.videos.get(folder);
    let mut found: Vec<&Entry> = entries
        .iter()
        .filter(|(name, _)| {
            let of = |video: &str| name.strip_prefix(video).is_some_and(|rest| rest.starts_with('.'));
            of(&own) && !others.into_iter().flatten().any(|other| other.len() > own.len() && of(other))
        })
        .map(|(_, entry)| entry)
        .collect();
    found.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    found
}

/// What the name of `entry`, a subtitle file of the video `video` (its
/// name without its extension), says.
pub fn read_name(entry: &Entry, video: &str) -> Option<SubtitleSidecar> {
    let name = split(entry.path.as_str()).1;
    let (rest, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    let codec = EXTENSIONS.iter().find(|(e, _)| *e == ext)?.1;
    // What's between the video's name and the extension, as written.
    let middle = rest.get(past(rest, video)..).unwrap_or_default().trim_start_matches('.');
    let mut sidecar = SubtitleSidecar {
        path: entry.path.as_str().to_owned(),
        size: i64::try_from(entry.size).unwrap_or(i64::MAX),
        modified: entry.modified,
        version: entry.version.clone(),
        codec: codec.to_owned(),
        ..SubtitleSidecar::default()
    };
    // A language is the first word, or the last before the flags when it's
    // written as codes are (`Heat.2.en.srt`): a title's words aren't
    // (`Heat.Extended.Cut.srt`, `Commentary.by.Mann`).
    let tokens: Vec<&str> = middle.split('.').filter(|t| !t.is_empty()).collect();
    // `HI` (in any case but `hi`) says SDH wherever it comes; `hi` does
    // after a language, and is Hindi's code before one or with none.
    let always_flag = |token: &str| {
        matches!(token.to_ascii_lowercase().as_str(), "forced" | "foreign" | "sdh" | "cc" | "default")
            || (token.eq_ignore_ascii_case("hi") && token != "hi")
    };
    let flag = |token: &str| always_flag(token) || token == "hi";
    let words = tokens.iter().filter(|t| !flag(t)).count();
    // The first word, when it's written as a code (`en`, `ENG`) or is the
    // only word (`Heat.Eng.srt`, `Heat.IT.srt`): a title's capitalized
    // words aren't (`New.Cut`, Newari's code; `EE.en`, Ewe's).
    let first_is = tokens.first().is_some_and(|t| {
        !always_flag(t) && is_language(t) && (words <= 1 || is_written_as_code(t, Capitals::ThreeLetters))
    });
    let last_word = tokens.iter().rposition(|t| !flag(t));
    let at = if first_is {
        Some(0)
    } else {
        // The only word, after flags (`SDH.ENG`), in any case; else the last
        // in lower case.
        last_word
            .filter(|&at| is_language(tokens[at]) && (words <= 1 || is_written_as_code(tokens[at], Capitals::No)))
            // `hi` with no language before it is Hindi's (`Commentary.hi`).
            .or_else(|| tokens.iter().rposition(|t| *t == "hi"))
    };
    let mut title: Vec<&str> = Vec::new();
    for (n, token) in tokens.iter().enumerate() {
        if Some(n) == at {
            sidecar.language = Some((*token).to_owned());
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "forced" | "foreign" => sidecar.forced = true,
            "sdh" | "cc" => sidecar.hearing_impaired = true,
            // Hindi's code, unless a language came before it.
            "hi" if *token != "hi" || at.is_some_and(|at| at < n) => sidecar.hearing_impaired = true,
            "default" => sidecar.default = true,
            _ => title.push(token),
        }
    }
    sidecar.title = Some(title.join(" ")).filter(|t| !t.is_empty());
    Some(sidecar)
}

/// Where `video` ends at the start of `name`, compared as [`fold`] does: at
/// a dot, or the end; the end when `name` doesn't start with it. Folding a
/// name leaves its dots, so it's the dot after as many as `video` has.
fn past(name: &str, video: &str) -> usize {
    let end = name.match_indices('.').nth(video.matches('.').count()).map_or(name.len(), |(at, _)| at);
    let its = &name[..end];
    if its == video || fold(its) == fold(video) { end } else { name.len() }
}

/// Which codes in capitals are taken as written as codes are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Capitals {
    /// None: release tags at a name's end (`PAL`, `NEW`) are codes too.
    No,
    /// Three letters (`ENG`), not two (`EE`, `SE`, editions' tags).
    ThreeLetters,
}

/// Whether `token` is written as codes are: in lower case, or in capitals
/// as `capitals` allows (`en`, `ENG`), its region in capitals or its script
/// capitalized (`pt-BR`, `zh-Hant`): a lower-case word after a hyphen is a
/// title's (`lo-fi`, `co-op`), but for a language of the first's (`zh-yue`).
fn is_written_as_code(token: &str, capitals: Capitals) -> bool {
    let (language, parts) = parts_of(token);
    let lower = language.bytes().all(|b| b.is_ascii_lowercase());
    let in_capitals =
        capitals == Capitals::ThreeLetters && language.len() == 3 && language.bytes().all(|b| b.is_ascii_uppercase());
    (lower || in_capitals) && parts.iter().all(|p| p.len() == 4 || p.bytes().all(|b| !b.is_ascii_lowercase()))
}

/// Whether `token` is a language's code ([`crate::languages`]), with a
/// region (two letters or three digits) or a script (four letters) after a
/// hyphen (`pt-BR`, `es-419`, `zh-Hant`), or a language of its own
/// (`zh-yue`): a word that only looks like one (`The`, `Cut`,
/// `Non-English`) isn't.
fn is_language(token: &str) -> bool {
    let (language, parts) = parts_of(token);
    let subtag = |p: &str| match p.len() {
        2 | 4 => p.bytes().all(|b| b.is_ascii_alphabetic()),
        3 => p.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    };
    crate::languages::is_code(language) && parts.into_iter().all(subtag)
}

/// `token`'s language, and the regions and scripts after it. A group's
/// language after the group's code (`yue` in `zh-yue-HK`) is left out.
fn parts_of(token: &str) -> (&str, Vec<&str>) {
    let mut parts: Vec<&str> = token.split('-').collect();
    let language = parts.remove(0);
    if let Some(own) = catalog::language::after_group(token) {
        let regions = own.split('-').count() - 1;
        parts.drain(..parts.len().saturating_sub(regions));
    }
    (language, parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Rng};
    use sources_api::{EntryKind, SourcePath};

    fn entry(path: &str) -> Entry {
        let path = SourcePath::new(path).unwrap();
        Entry { path, kind: EntryKind::File, size: 10, modified: None, version: None, drive: None }
    }

    /// The words between a video's name and a subtitle file's extension.
    const TOKENS: &[&str] = &[
        "en",
        "EN",
        "eng",
        "ENG",
        "Eng",
        "fre",
        "pt-BR",
        "es-419",
        "zh-Hant",
        "zh-Hant-TW",
        "yue",
        "hi",
        "Hi",
        "HI",
        "iw",
        "und",
        "it",
        "IT",
        "ITA",
        "forced",
        "FORCED",
        "foreign",
        "sdh",
        "SDH",
        "cc",
        "default",
        "Default",
        "Commentary",
        "commentary",
        "by",
        "Mann",
        "New",
        "Cut",
        "Extended",
        "The",
        "EE",
        "PAL",
        "DVD",
        "Non-English",
        "lo-fi",
        "no-go",
        "en-",
        "-en",
        "en-x",
        "en-x-sdh",
        "pt-BRA",
        "zh-1234",
        "e",
        "",
        "2",
        "Heat",
    ];

    /// A subtitle file's path beside a video's: the video's name (perhaps
    /// in another case, or cut short), words of [`TOKENS`] between dots,
    /// and a subtitle file's extension, in any case; or such a name
    /// changed; and the video's name.
    fn subtitle_file(rng: &mut Rng) -> (String, String) {
        let video = crate::names::tests::arbitrary_path(rng);
        let video = stem(split(&video).1).to_owned();
        let mut name = match rng.below(4) {
            0 => video.to_uppercase(),
            1 => video.chars().take(rng.len(video.chars().count())).collect(),
            _ => video.clone(),
        };
        for _ in 0..rng.len(8) {
            name.push('.');
            if rng.one_in(8) {
                name.push_str(&rng.text(TOKENS, 3));
            } else {
                name.push_str(rng.pick(TOKENS));
            }
        }
        let ext = rng.pick(EXTENSIONS).0;
        name.push('.');
        name.push_str(&if rng.one_in(3) { ext.to_uppercase() } else { ext.to_owned() });
        if rng.one_in(6) {
            name = String::from_utf8_lossy(&rng.mutate(name.as_bytes())).into_owned();
        }
        // As a source names it: one name, no NUL, within a path's length.
        let mut name = name.replace(['/', '\0'], "_");
        let end = (0..=sources_api::MAX_PATH - 16).rev().find(|&i| name.is_char_boundary(i)).unwrap_or(0);
        name.truncate(end);
        (format!("Film (2000)/{}", if matches!(name.as_str(), "" | "." | "..") { "_" } else { &name }), video)
    }

    /// Whatever a subtitle file is named, reading its name takes little
    /// time and memory; and of one a scan finds beside its video, what it
    /// gives is in the name.
    #[test]
    fn any_name_reads() {
        let limit = |(path, video): &(String, String)| (1 << 20) + 64 * (path.len() + video.len());
        fuzz::check("subtitle files' names", 2000, subtitle_file, limit, |(path, video)| {
            let file = entry(path);
            let (folder, name) = split(path);
            let by_folder = HashMap::from([(folder.to_owned(), vec![(fold(name), file.clone())])]);
            let found = |videos: Vec<String>| {
                let videos = HashMap::from([(folder.to_owned(), videos)]);
                subtitles_for(&Listed { by_folder: &by_folder, videos: &videos }, &format!("{folder}/{video}.mkv"))
                    .len()
            };
            // Its video's, unless a longer video's name is its start too.
            let its = found(vec![fold(video)]) == 1;
            let longer = format!("{}.en", fold(video));
            let longers = fold(name).strip_prefix(&longer).is_some_and(|rest| rest.starts_with('.'));
            assert_eq!(found(vec![fold(video), longer]) == 1, its && !longers);
            let Some(read) = read_name(&file, video) else { return };
            assert!(EXTENSIONS.iter().any(|(_, codec)| *codec == read.codec), "{read:?}");
            assert!(read.language.as_deref().is_none_or(is_language), "{read:?}");
            assert!(read.title.as_ref().is_none_or(|t| t.len() <= name.len()), "{read:?}");
            if its {
                let words: Vec<&str> = name.split('.').collect();
                assert!(read.language.as_deref().is_none_or(|l| words.contains(&l)), "{read:?}");
                assert!(read.title.iter().flat_map(|t| t.split(' ')).all(|w| name.contains(w)), "{read:?}");
            }
        });
    }

    fn named(name: &str) -> SubtitleSidecar {
        read_name(&entry(&format!("Heat/{name}")), "Heat (1995)").unwrap()
    }

    #[test]
    fn a_name_gives_its_language_and_flags() {
        let plain = named("Heat (1995).srt");
        assert_eq!((plain.language, plain.forced, plain.codec.as_str()), (None, false, "subrip"));
        let forced = named("Heat (1995).en.forced.srt");
        assert_eq!((forced.language.as_deref(), forced.forced), (Some("en"), true));
        let sdh = named("Heat (1995).pt-BR.sdh.ASS");
        assert_eq!((sdh.language.as_deref(), sdh.hearing_impaired, sdh.codec.as_str()), (Some("pt-BR"), true, "ass"));
        let hindi = named("Heat (1995).hi.srt");
        assert_eq!((hindi.language.as_deref(), hindi.hearing_impaired), (Some("hi"), false), "Hindi");
        let sdh = named("Heat (1995).en.hi.default.srt");
        assert_eq!((sdh.language.as_deref(), sdh.hearing_impaired, sdh.default), (Some("en"), true, true));
        let cut = named("Heat (1995).Extended.Cut.srt");
        assert_eq!((cut.language, cut.title.as_deref()), (None, Some("Extended Cut")));
        let the = named("Heat (1995).The.Extended.Cut.srt");
        assert_eq!((the.language, the.title.as_deref()), (None, Some("The Extended Cut")));
        let lower = named("Heat (1995).extended.cut.srt");
        assert_eq!((lower.language, lower.title.as_deref()), (None, Some("extended cut")));
        let by = named("Heat (1995).commentary.by.me.srt");
        assert_eq!((by.language, by.title.as_deref()), (None, Some("commentary by me")));
        let upper = named("Heat (1995).ENG.FORCED.srt");
        assert_eq!((upper.language.as_deref(), upper.forced), (Some("ENG"), true));
        for (name, language, title) in [
            ("Heat (1995).New.Cut.srt", None, Some("New Cut")),
            ("Heat (1995).Fan.Edit.en.srt", Some("en"), Some("Fan Edit")),
            ("Heat (1995).Non-English.forced.srt", None, Some("Non-English")),
            ("Heat (1995).es-419.srt", Some("es-419"), None),
            ("Heat (1995).Commentary.ENG.srt", None, Some("Commentary ENG")),
            ("Heat (1995).DVD.PAL.srt", None, Some("DVD PAL")),
            ("Heat (1995).EE.en.srt", Some("en"), Some("EE")),
            ("Heat (1995).ENG.Commentary.srt", Some("ENG"), Some("Commentary")),
            ("Heat (1995).Commentary.pt-BR.srt", Some("pt-BR"), Some("Commentary")),
            ("Heat (1995).commentary.lo-fi.srt", None, Some("commentary lo-fi")),
            ("Heat (1995).no-go.cut.srt", None, Some("no-go cut")),
            ("Heat (1995).SDH.ENG.srt", Some("ENG"), None),
            ("Heat (1995).FORCED.ITA.srt", Some("ITA"), None),
            ("Heat (1995).Commentary.IT.srt", None, Some("Commentary IT")),
            ("Heat (1995).IT.srt", Some("IT"), None),
            ("Heat (1995).Eng.srt", Some("Eng"), None),
            ("Heat (1995).yue.srt", Some("yue"), None),
            ("Heat (1995).zh-yue.srt", Some("zh-yue"), None),
            ("Heat (1995).Commentary.zh-yue-HK.srt", Some("zh-yue-HK"), Some("Commentary")),
            ("Heat (1995).zh-min-nan.Commentary.srt", Some("zh-min-nan"), Some("Commentary")),
            ("Heat (1995).en-yue.srt", None, Some("en-yue")),
            ("Heat (1995).iw.srt", Some("iw"), None),
        ] {
            let read = named(name);
            assert_eq!((read.language.as_deref(), read.title.as_deref()), (language, title), "{name}");
        }
        let hearing = named("Heat (1995).Hi.srt");
        assert_eq!((hearing.language, hearing.hearing_impaired), (None, true), "any case but hi");
        let hearing = named("Heat (1995).English.HI.srt");
        assert_eq!((hearing.language, hearing.hearing_impaired), (None, true), "HI in capitals is SDH");
        let cantonese = named("Heat (1995).yue.hi.srt");
        assert_eq!((cantonese.language.as_deref(), cantonese.hearing_impaired), (Some("yue"), true));
        let by = named("Heat (1995).Commentary.by.Mann.srt");
        assert_eq!((by.language, by.title.as_deref()), (None, Some("Commentary by Mann")));
        let after = named("Heat (1995).Commentary.en.forced.srt");
        assert_eq!(
            (after.language.as_deref(), after.title.as_deref(), after.forced),
            (Some("en"), Some("Commentary"), true)
        );
        let turkish = read_name(&entry("Heat/i\u{307}stanbul.en.srt"), "İstanbul").unwrap();
        assert_eq!((turkish.language.as_deref(), turkish.title), (Some("en"), None));
        let hindi = named("Heat (1995).Commentary.hi.srt");
        assert_eq!((hindi.language.as_deref(), hindi.title.as_deref()), (Some("hi"), Some("Commentary")));
        let hindi = named("Heat (1995).hi.forced.srt");
        assert_eq!((hindi.language.as_deref(), hindi.forced, hindi.hearing_impaired), (Some("hi"), true, false));
        let greek = read_name(&entry("Heat/ΟΔΥΣΣΕΑΣ (2020).en.forced.srt"), "ΟΔΥΣΣΕΑΣ (2020)").unwrap();
        assert_eq!((greek.language.as_deref(), greek.forced, greek.title), (Some("en"), true, None));
        let small = read_name(&entry("Heat/Οδυσσεας.en.srt"), "ΟΔΥΣΣΕΑΣ").unwrap();
        assert_eq!((small.language.as_deref(), small.title), (Some("en"), None));
        let mac = read_name(&entry("Heat/AME\u{301}LIE 2.0.en.Cut.srt"), "Am\u{e9}lie 2.0").unwrap();
        assert_eq!((mac.language.as_deref(), mac.title.as_deref()), (Some("en"), Some("Cut")));
        let numbered = named("Heat (1995).2.en.srt");
        assert_eq!((numbered.language.as_deref(), numbered.title.as_deref()), (Some("en"), Some("2")));
        let other_case = read_name(&entry("Heat/heat (1995).en.srt"), "Heat (1995)").unwrap();
        assert_eq!(other_case.language.as_deref(), Some("en"));
        let commentary = named("Heat (1995).eng.Director Commentary.sup");
        assert_eq!(commentary.language.as_deref(), Some("eng"));
        assert_eq!(commentary.title.as_deref(), Some("Director Commentary"));
        assert_eq!(commentary.codec, "hdmv_pgs_subtitle");
        assert_eq!(read_name(&entry("Heat/Heat (1995).en.txt"), "Heat (1995)"), None);
    }

    #[test]
    fn a_file_is_the_longest_named_videos() {
        let lower = |path: &str| (fold(split(path).1), entry(path));
        let subtitles: HashMap<String, Vec<(String, Entry)>> = [
            (
                "Films".to_owned(),
                vec![lower("Films/Heat.en.srt"), lower("Films/Heat 2.en.srt"), lower("Films/Heat.Extended.en.srt")],
            ),
            ("films".to_owned(), vec![lower("films/Heat.fr.srt")]),
            ("Greek".to_owned(), vec![lower("Greek/ΟΔΥΣΣΕΑΣ.en.srt")]),
        ]
        .into();
        let videos: HashMap<String, Vec<String>> = [
            ("Films".to_owned(), vec!["heat".to_owned(), "heat 2".to_owned(), "heat.extended".to_owned()]),
            ("Greek".to_owned(), vec![fold("ΟΔΥΣΣΕΑΣ")]),
        ]
        .into();
        let listed = Listed { by_folder: &subtitles, videos: &videos };
        let of = |video: &str| -> Vec<String> {
            subtitles_for(&listed, video).iter().map(|e| e.path.as_str().to_owned()).collect()
        };
        assert_eq!(of("Films/Heat.mkv"), ["Films/Heat.en.srt"], "not another folder's, named alike");
        assert_eq!(of("Films/Heat 2.mkv"), ["Films/Heat 2.en.srt"]);
        assert_eq!(of("Films/Heat.Extended.mkv"), ["Films/Heat.Extended.en.srt"]);
        assert_eq!(of("Greek/ΟΔΥΣΣΕΑΣ.mkv"), ["Greek/ΟΔΥΣΣΕΑΣ.en.srt"], "a final sigma as any other");
        assert_eq!(of("Greek/Οδυσσεας.mkv"), ["Greek/ΟΔΥΣΣΕΑΣ.en.srt"], "in any case");
    }
}
