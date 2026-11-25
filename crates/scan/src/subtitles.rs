//! Subtitle files beside a movie's file (scanning.md#sidecars):
//! `<name>.<ext>`, or `<name>.<language>[.forced][.sdh].<ext>`, in SubRip,
//! WebVTT, ASS or PGS. What a name says is kept in the file's `sidecars`;
//! the file itself is read only when it plays.

use std::collections::HashMap;

use catalog::SubtitleSidecar;
use sources_api::Entry;

/// Subtitle files kept, by extension in lower case, with the codec the
/// transcoder names each by.
pub const EXTENSIONS: &[(&str, &str)] =
    &[("srt", "subrip"), ("vtt", "webvtt"), ("ass", "ass"), ("ssa", "ssa"), ("sup", "hdmv_pgs_subtitle")];

/// A location's subtitle files, and its videos' names without their
/// extensions, both by their folders in lower case.
pub struct Listed<'a> {
    pub by_folder: &'a HashMap<String, Vec<Entry>>,
    pub videos: &'a HashMap<String, Vec<String>>,
}

/// The folder and the name of `path`.
pub fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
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
    let own = stem(file).to_lowercase();
    let key = folder.to_lowercase();
    let others = listed.videos.get(&key);
    let mut found: Vec<&Entry> = listed
        .by_folder
        .get(&key)
        .into_iter()
        .flatten()
        .filter(|entry| {
            let name = split(entry.path.as_str()).1.to_lowercase();
            let of = |video: &str| name.strip_prefix(video).is_some_and(|rest| rest.starts_with('.'));
            of(&own) && !others.into_iter().flatten().any(|other| other.len() > own.len() && of(other))
        })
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
    let middle = rest.get(video.len()..).unwrap_or_default().trim_start_matches('.');
    let mut sidecar = SubtitleSidecar {
        path: entry.path.as_str().to_owned(),
        size: i64::try_from(entry.size).unwrap_or(i64::MAX),
        modified: entry.modified,
        version: entry.version.clone(),
        codec: codec.to_owned(),
        ..SubtitleSidecar::default()
    };
    let mut title: Vec<&str> = Vec::new();
    for token in middle.split('.').filter(|t| !t.is_empty()) {
        match token.to_ascii_lowercase().as_str() {
            "forced" | "foreign" => sidecar.forced = true,
            "sdh" | "cc" | "hi" => sidecar.hearing_impaired = true,
            "default" => {}
            _ if sidecar.language.is_none() && title.is_empty() && is_language(token) => {
                sidecar.language = Some(token.to_owned());
            }
            _ => title.push(token),
        }
    }
    sidecar.title = Some(title.join(" ")).filter(|t| !t.is_empty());
    Some(sidecar)
}

/// Whether `token` reads as a language's code: two or three letters, and
/// a region or script after a hyphen (`pt-BR`, `zh-Hant`).
fn is_language(token: &str) -> bool {
    let mut parts = token.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sources_api::{EntryKind, SourcePath};

    fn entry(path: &str) -> Entry {
        Entry { path: SourcePath::new(path).unwrap(), kind: EntryKind::File, size: 10, modified: None, version: None }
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
        let commentary = named("Heat (1995).eng.Director Commentary.sup");
        assert_eq!(commentary.language.as_deref(), Some("eng"));
        assert_eq!(commentary.title.as_deref(), Some("Director Commentary"));
        assert_eq!(commentary.codec, "hdmv_pgs_subtitle");
        assert_eq!(read_name(&entry("Heat/Heat (1995).en.txt"), "Heat (1995)"), None);
    }

    #[test]
    fn a_file_is_the_longest_named_videos() {
        let subtitles: HashMap<String, Vec<Entry>> = [(
            "films".to_owned(),
            vec![entry("Films/Heat.en.srt"), entry("Films/Heat 2.en.srt"), entry("Films/Heat.Extended.en.srt")],
        )]
        .into();
        let videos: HashMap<String, Vec<String>> =
            [("films".to_owned(), vec!["heat".to_owned(), "heat 2".to_owned(), "heat.extended".to_owned()])].into();
        let listed = Listed { by_folder: &subtitles, videos: &videos };
        let of = |video: &str| -> Vec<String> {
            subtitles_for(&listed, video).iter().map(|e| e.path.as_str().to_owned()).collect()
        };
        assert_eq!(of("Films/Heat.mkv"), ["Films/Heat.en.srt"]);
        assert_eq!(of("Films/Heat 2.mkv"), ["Films/Heat 2.en.srt"]);
        assert_eq!(of("Films/Heat.Extended.mkv"), ["Films/Heat.Extended.en.srt"]);
    }
}
