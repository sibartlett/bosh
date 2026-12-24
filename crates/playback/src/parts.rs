//! Copies of several parts (catalog.md#copies), played as one timeline
//! (playback.md#streams): a movie on two files (`cd1`, `cd2`) runs from
//! the first file's start to the last one's end, and positions, progress
//! and the resume point are in that timeline.
//!
//! - A stream joins the parts' streams: the transcoder makes one job per
//!   part, and the session's playlists are the parts' playlists one after
//!   the other, with a discontinuity between them and each part's files
//!   named `p{n}-` before their own names.
//! - Played as it is, the parts are files one after the other, for players
//!   that play a list.
//! - A part's tracks are found by the first part's: the same place among
//!   its tracks of the kind, or for a subtitle file beside it, the one most
//!   like the first part's.
//! - Text subtitles beside the stream are the parts' WebVTT one after the
//!   other, each part's cues moved to where it starts.

use transcoder_api::{MediaInfo, MediaStream, StreamKind};

use crate::subtitles::{self, Wanted};

/// The part at `position` (ms) of parts starting at `starts`, in order,
/// and where in it: the last part for a position past them all.
pub fn at(starts: &[i64], position: i64) -> (usize, i64) {
    let index = starts.iter().rposition(|start| *start <= position).unwrap_or(0);
    let start = starts.get(index).copied().unwrap_or(0);
    (index, (position - start).max(0))
}

/// Where each part starts in the copy's timeline, from their lengths.
pub fn starts(lengths: &[i64]) -> Vec<i64> {
    lengths
        .iter()
        .scan(0_i64, |at, length| {
            let start = *at;
            *at = at.saturating_add((*length).max(0));
            Some(start)
        })
        .collect()
}

/// How many parts start at a known place: up to the first of unknown
/// length, and it.
pub fn known(lengths: impl IntoIterator<Item = Option<i64>>) -> usize {
    let mut known = 0;
    for length in lengths {
        known += 1;
        if length.is_none() {
            break;
        }
    }
    known
}

/// The name of part `index`'s (0-based) file `name` in the joined stream.
pub fn joined_name(index: usize, name: &str) -> String {
    format!("p{}-{name}", index + 1)
}

/// The part (0-based) and its own file a joined stream's file names;
/// `None` for one that isn't a part's.
pub fn part_file(name: &str) -> Option<(usize, &str)> {
    let rest = name.strip_prefix('p')?;
    let (number, file) = rest.split_once('-')?;
    if number.is_empty() || number.len() > 3 || !number.bytes().all(|b| b.is_ascii_digit()) || file.is_empty() {
        return None;
    }
    let number: usize = number.parse().ok()?;
    Some((number.checked_sub(1)?, file))
}

/// The parts' media playlists, in order, as one: the first's header, the
/// longest segment as the target, a discontinuity before each part after
/// the first, and each part's files named as [`joined_name`] says.
pub fn join_playlists(parts: &[String]) -> String {
    let mut header = Vec::new();
    let mut body = String::new();
    let mut target = 0_u64;
    for (index, playlist) in parts.iter().enumerate() {
        let mut in_body = false;
        if index > 0 {
            body.push_str("#EXT-X-DISCONTINUITY\n");
        }
        for line in playlist.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Some(seconds) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
                target = target.max(seconds.trim().parse().unwrap_or(0));
                continue;
            }
            if line == "#EXT-X-ENDLIST" || line.starts_with("#EXT-X-DISCONTINUITY") {
                continue;
            }
            if line.starts_with("#EXTINF") || line.starts_with("#EXT-X-MAP") || !line.starts_with('#') {
                in_body = true;
            }
            if !in_body {
                if index == 0 {
                    header.push(line);
                }
                continue;
            }
            if let Some(map) = line.strip_prefix("#EXT-X-MAP:") {
                body.push_str("#EXT-X-MAP:");
                body.push_str(&renamed_uri(map, index));
            } else if line.starts_with('#') {
                body.push_str(line);
            } else {
                body.push_str(&joined_name(index, line));
            }
            body.push('\n');
        }
    }
    // The target goes after the version, where the transcoder puts it.
    let after = header.iter().position(|l| l.starts_with("#EXT-X-VERSION")).unwrap_or(0);
    let mut out = String::new();
    for (index, line) in header.iter().enumerate() {
        out.push_str(line);
        out.push('\n');
        if index == after {
            out.push_str(&format!("#EXT-X-TARGETDURATION:{target}\n"));
        }
    }
    out.push_str(&body);
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// A tag's attributes with its `URI="…"` named for part `index`.
fn renamed_uri(attributes: &str, index: usize) -> String {
    match attributes.split_once("URI=\"").and_then(|(before, rest)| Some((before, rest.split_once('"')?))) {
        Some((before, (uri, after))) => format!("{before}URI=\"{}\"{after}", joined_name(index, uri)),
        None => attributes.to_owned(),
    }
}

/// The first part's multivariant playlist, with its renditions past the
/// `kept` lower ones left out: every part has those.
pub fn keep_renditions(master: &str, kept: u32) -> String {
    let lines: Vec<&str> = master.lines().collect();
    let mut out = String::new();
    let mut skip = false;
    for (index, line) in lines.iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF") {
            // The next line names the playlist: `index.m3u8`, `v1.m3u8`…
            let next = lines.get(index + 1).copied().unwrap_or_default();
            if let Some(k) = next.trim().strip_prefix('v').and_then(|n| n.strip_suffix(".m3u8"))
                && k.parse::<u32>().is_ok_and(|k| k > kept)
            {
                skip = true;
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The parts' WebVTT, in order, as one: the first's header, then every
/// part's cues moved to where it starts (`starts`, ms).
pub fn join_webvtt(parts: &[(i64, String)]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (start, text) in parts {
        out.push_str(&moved_cues(text, *start));
    }
    out
}

/// WebVTT's cues (a whole file's, or cues alone) moved by `by` ms, each
/// ending with a blank line; the header, notes, styles and regions left
/// out.
pub fn moved_cues(text: &str, by: i64) -> String {
    let mut out = String::new();
    let text = text.replace("\r\n", "\n");
    for block in text.split("\n\n") {
        let block = block.trim_matches('\n');
        // The header, notes, styles and regions: none moves.
        if !block.contains("-->") || block.starts_with("NOTE") {
            continue;
        }
        for line in block.lines() {
            match moved_timing(line, by) {
                Some(moved) => out.push_str(&moved),
                None => out.push_str(line),
            }
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// A cue's timing line moved by `by` ms; `None` for another line.
fn moved_timing(line: &str, by: i64) -> Option<String> {
    let (from, rest) = line.split_once("-->")?;
    let rest = rest.trim_start();
    let (to, settings) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(to, s)| (to, s));
    let from = timestamp(from.trim())? + by;
    let to = timestamp(to.trim())? + by;
    let settings = if settings.trim().is_empty() { String::new() } else { format!(" {}", settings.trim()) };
    Some(format!("{} --> {}{settings}", format_timestamp(from), format_timestamp(to)))
}

/// A WebVTT timestamp (`hh:mm:ss.ttt` or `mm:ss.ttt`) in ms.
fn timestamp(text: &str) -> Option<i64> {
    let (clock, millis) = text.split_once('.')?;
    if millis.len() != 3 || !millis.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fields: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&fields.len()) || fields.iter().any(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let numbers: Vec<i64> = fields.iter().map(|f| f.parse().ok()).collect::<Option<_>>()?;
    let seconds = numbers.iter().fold(0_i64, |total, n| total.saturating_mul(60).saturating_add(*n));
    Some(seconds.saturating_mul(1000).saturating_add(millis.parse::<i64>().ok()?))
}

fn format_timestamp(ms: i64) -> String {
    let ms = ms.max(0);
    let (hours, rest) = (ms / 3_600_000, ms % 3_600_000);
    format!("{hours:02}:{:02}:{:02}.{:03}", rest / 60_000, rest % 60_000 / 1000, rest % 1000)
}

/// The track of `other` at the place `index` has among `first`'s tracks of
/// its kind (embedded ones only): the parts of a stack are made alike.
pub fn same_track(first: &MediaInfo, index: i64, other: &MediaInfo) -> Option<i64> {
    let track = first.stream(index)?;
    let place = first.streams.iter().filter(|s| same_kind(s, track)).position(|s| s.index == index)?;
    other.streams.iter().filter(|s| same_kind(s, track)).nth(place).map(|s| s.index)
}

fn same_kind(stream: &MediaStream, track: &MediaStream) -> bool {
    stream.kind == track.kind && !stream.external && !track.external
}

/// The subtitles another part shows, for the first part's `track` (`None`:
/// none): its own track at the same place, or a subtitle file beside it
/// most like the first part's.
pub fn subtitles_of_part(first: &MediaInfo, track: Option<i64>, other: &MediaInfo) -> Wanted {
    let Some(shown) = track.and_then(|t| first.stream(t)) else { return Wanted::Off };
    if shown.kind != StreamKind::Subtitle {
        return Wanted::Off;
    }
    if !shown.external
        && let Some(index) = same_track(first, shown.index, other)
    {
        return Wanted::Track(index);
    }
    Wanted::Like(subtitles::like(shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_in_the_part_it_falls_in() {
        let starts = starts(&[3_000, 2_000, 1_000]);
        assert_eq!(starts, vec![0, 3_000, 5_000]);
        assert_eq!(at(&starts, 0), (0, 0));
        assert_eq!(at(&starts, 2_999), (0, 2_999));
        assert_eq!(at(&starts, 3_000), (1, 0));
        assert_eq!(at(&starts, 5_500), (2, 500));
        assert_eq!(at(&starts, 9_000), (2, 4_000), "past the end: the last part");
        assert_eq!(at(&starts, -5), (0, 0));
    }

    #[test]
    fn a_parts_files_are_named_by_its_number() {
        assert_eq!(joined_name(0, "12.ts"), "p1-12.ts");
        assert_eq!(part_file("p2-v1-12.ts"), Some((1, "v1-12.ts")));
        assert_eq!(part_file("p1-init.mp4"), Some((0, "init.mp4")));
        for name in ["p0-1.ts", "p-1.ts", "px-1.ts", "p1-", "12.ts", "p1234-1.ts", "index.m3u8"] {
            assert_eq!(part_file(name), None, "{name}");
        }
    }

    #[test]
    fn parts_playlists_join_with_a_discontinuity() {
        let one = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:0\n\
                   #EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:4.000,\n0.ts\n#EXTINF:2.100,\n1.ts\n#EXT-X-ENDLIST\n";
        let two = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:7\n#EXT-X-MEDIA-SEQUENCE:0\n\
                   #EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:6.500,\n0.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(
            join_playlists(&[one.into(), two.into()]),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:7\n#EXT-X-MEDIA-SEQUENCE:0\n\
             #EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF:4.000,\np1-0.ts\n#EXTINF:2.100,\np1-1.ts\n\
             #EXT-X-DISCONTINUITY\n#EXTINF:6.500,\np2-0.ts\n#EXT-X-ENDLIST\n"
        );
    }

    #[test]
    fn each_parts_init_is_its_own() {
        let part = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:0\n\
                    #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MAP:URI=\"v1-init.mp4\"\n#EXTINF:4.000,\nv1-0.m4s\n#EXT-X-ENDLIST\n";
        let joined = join_playlists(&[part.into(), part.into()]);
        assert!(
            joined.contains(
                "#EXT-X-MAP:URI=\"p1-v1-init.mp4\"\n#EXTINF:4.000,\np1-v1-0.m4s\n#EXT-X-DISCONTINUITY\n\
                 #EXT-X-MAP:URI=\"p2-v1-init.mp4\"\n#EXTINF:4.000,\np2-v1-0.m4s\n#EXT-X-ENDLIST\n"
            ),
            "{joined}"
        );
        assert_eq!(joined.matches("#EXT-X-VERSION").count(), 1);
    }

    #[test]
    fn renditions_not_every_part_has_are_left_out() {
        let master = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nindex.m3u8\n\
                      #EXT-X-STREAM-INF:BANDWIDTH=4000000\nv1.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2000000\nv2.m3u8\n";
        assert_eq!(
            keep_renditions(master, 1),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nindex.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=4000000\nv1.m3u8\n"
        );
        assert_eq!(keep_renditions(master, 2), master);
    }

    #[test]
    fn webvtt_of_parts_moves_each_parts_cues_to_where_it_starts() {
        let one = "WEBVTT\n\nNOTE made here\n\n1\n00:00:01.000 --> 00:00:02.500\nHello\n\n";
        let two = "WEBVTT\r\n\r\n00:01.000 --> 00:02.000 line:90%\r\nAgain\r\nTwice\r\n";
        assert_eq!(
            join_webvtt(&[(0, one.into()), (3_600_000, two.into())]),
            "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.500\nHello\n\n\
             01:00:01.000 --> 01:00:02.000 line:90%\nAgain\nTwice\n\n"
        );
    }

    #[test]
    fn a_parts_tracks_are_found_by_their_place() {
        let stream = |index: i64, kind: StreamKind, external: bool| MediaStream {
            index,
            kind,
            external,
            language: Some("eng".into()),
            codec: "subrip".into(),
            ..MediaStream::default()
        };
        let first = MediaInfo {
            streams: vec![
                stream(0, StreamKind::Video, false),
                stream(1, StreamKind::Audio, false),
                stream(2, StreamKind::Audio, false),
                stream(3, StreamKind::Subtitle, false),
                stream(1_234, StreamKind::Subtitle, true),
            ],
            ..MediaInfo::default()
        };
        let other = MediaInfo {
            streams: vec![
                stream(0, StreamKind::Video, false),
                stream(1, StreamKind::Subtitle, false),
                stream(2, StreamKind::Audio, false),
                stream(3, StreamKind::Audio, false),
                stream(5_678, StreamKind::Subtitle, true),
            ],
            ..MediaInfo::default()
        };
        assert_eq!(same_track(&first, 2, &other), Some(3));
        assert_eq!(same_track(&first, 9, &other), None);
        assert_eq!(subtitles_of_part(&first, Some(3), &other), Wanted::Track(1));
        assert!(matches!(subtitles_of_part(&first, Some(1_234), &other), Wanted::Like(_)));
        assert_eq!(subtitles_of_part(&first, None, &other), Wanted::Off);
    }
}
