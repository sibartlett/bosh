//! Text subtitles named in an HLS stream's playlist, for players that
//! show only subtitles the playlist names (AVPlayer): a playlist that
//! names them beside the stream's variants, each track as a rendition with
//! a playlist of one segment, its WebVTT. An AirPlay cast's
//! (casting.md#subtitles) and a Jellyfin app's (jellyfin.md#playing) are
//! made so, at their own addresses.

/// The group the subtitles are in.
const GROUP: &str = "subs";
/// A stream's playlist read at most.
const PLAYLIST_AT_MOST: usize = 1024 * 1024;
/// What a variant is said to need when the stream's playlist has no
/// variants to say it.
const BANDWIDTH: u64 = 20_000_000;

/// What the subtitles are called in the player's menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    /// As BCP 47 has it, where the track says.
    pub language: Option<String>,
}

impl Named {
    /// A track as a menu names it: its title, else its language.
    pub fn of(track: &crate::SubtitleTrack) -> Self {
        let name = track.title.clone().or_else(|| track.language.clone()).unwrap_or_else(|| "Subtitles".to_owned());
        Self { name, language: track.language.as_deref().map(language) }
    }
}

/// A stream's playlist read whole, [`PLAYLIST_AT_MOST`] at most; `None`
/// past that, unread or not text.
pub async fn read_playlist(
    body: futures_util::stream::BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
) -> Option<String> {
    use futures_util::StreamExt;
    let mut body = body;
    let mut read: Vec<u8> = Vec::new();
    while let Some(chunk) = body.next().await {
        read.extend_from_slice(&chunk.ok()?);
        if read.len() > PLAYLIST_AT_MOST {
            return None;
        }
    }
    String::from_utf8(read).ok()
}

/// A subtitle track a playlist names: what it's called, the address of
/// its playlist of one segment, and whether it shows at first. Only the
/// one that does is picked by the player itself: the server's choice
/// stands, Off included.
#[derive(Debug, Clone, Copy)]
pub struct Rendition<'a> {
    pub named: &'a Named,
    pub uri: &'a str,
    pub default: bool,
}

/// The stream's playlist `playlist` (at `stream`, the address its
/// relative addresses are of, ending in `/`; empty keeps them relative),
/// naming the subtitles `renditions`: its addresses made whole, the
/// subtitles' group added, and each variant given it. A media playlist
/// (one size, no variants) is named as the one variant of a playlist made
/// here, at `entry`.
pub fn playlist(playlist: &str, stream: &str, entry: &str, renditions: &[Rendition<'_>]) -> String {
    let mut media = String::new();
    let mut names: Vec<String> = Vec::with_capacity(renditions.len());
    for rendition in renditions {
        // Names differ within a group.
        let name = quoted(&rendition.named.name, 100);
        let mut unique = name.clone();
        let mut n = 1;
        while names.contains(&unique) {
            n += 1;
            unique = format!("{name} ({n})");
        }
        media.push_str(&media_line(rendition, &unique));
        names.push(unique);
    }
    let mut out = String::with_capacity(playlist.len() + 512);
    out.push_str("#EXTM3U\n");
    if !playlist.contains("#EXT-X-STREAM-INF") {
        out.push_str(&media);
        out.push_str(&format!("#EXT-X-STREAM-INF:BANDWIDTH={BANDWIDTH},SUBTITLES=\"{GROUP}\"\n"));
        out.push_str(&whole(stream, entry));
        out.push('\n');
        return out;
    }
    let mut named_them = false;
    for line in playlist.lines().map(str::trim_end) {
        if line == "#EXTM3U" || line.is_empty() {
            continue;
        }
        if let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            if !named_them {
                out.push_str(&media);
                named_them = true;
            }
            // A variant names one group of subtitles: ours replaces any.
            let kept: Vec<&str> = split_attributes(attributes).filter(|a| !a.starts_with("SUBTITLES=")).collect();
            out.push_str(&format!("#EXT-X-STREAM-INF:{},SUBTITLES=\"{GROUP}\"\n", kept.join(",")));
        } else if line.starts_with("#EXT-X-MEDIA:") && line.contains("TYPE=SUBTITLES") {
            // The stream's own subtitles, if any, give way.
        } else if line.starts_with('#') {
            out.push_str(&whole_uri_attribute(line, stream));
            out.push('\n');
        } else {
            out.push_str(&whole(stream, line));
            out.push('\n');
        }
    }
    out
}

/// The subtitles' playlist: one segment, the WebVTT at `vtt`, as long as
/// the work (`duration_ms`).
pub fn subtitles(vtt: &str, duration_ms: i64) -> String {
    let seconds = (duration_ms.max(1000) as f64) / 1000.0;
    format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n\
         #EXTINF:{seconds:.3},\n{vtt}\n#EXT-X-ENDLIST\n",
        seconds.ceil() as i64
    )
}

fn media_line(rendition: &Rendition<'_>, name: &str) -> String {
    let language =
        rendition.named.language.as_deref().map(|l| format!(",LANGUAGE=\"{}\"", quoted(l, 35))).unwrap_or_default();
    let shown = if rendition.default { "YES" } else { "NO" };
    format!(
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"{GROUP}\",NAME=\"{name}\"{language},DEFAULT={shown},\
         AUTOSELECT={shown},FORCED=NO,URI=\"{}\"\n",
        quoted(rendition.uri, usize::MAX)
    )
}

/// Text fit for a quoted attribute, `at_most` characters: no quotes or
/// line breaks.
fn quoted(text: &str, at_most: usize) -> String {
    text.chars().filter(|c| *c != '"' && !c.is_control()).take(at_most).collect()
}

/// ISO 639-2 codes with a two-letter one, which players' menus prefer
/// (BCP 47 takes the shortest).
const TWO_LETTERS: &[(&str, &str)] = &[
    ("ara", "ar"),
    ("ces", "cs"),
    ("cze", "cs"),
    ("dan", "da"),
    ("deu", "de"),
    ("ger", "de"),
    ("ell", "el"),
    ("gre", "el"),
    ("eng", "en"),
    ("spa", "es"),
    ("fin", "fi"),
    ("fra", "fr"),
    ("fre", "fr"),
    ("heb", "he"),
    ("hin", "hi"),
    ("hun", "hu"),
    ("ita", "it"),
    ("jpn", "ja"),
    ("kor", "ko"),
    ("nld", "nl"),
    ("dut", "nl"),
    ("nor", "no"),
    ("pol", "pl"),
    ("por", "pt"),
    ("ron", "ro"),
    ("rum", "ro"),
    ("rus", "ru"),
    ("swe", "sv"),
    ("tha", "th"),
    ("tur", "tr"),
    ("ukr", "uk"),
    ("vie", "vi"),
    ("zho", "zh"),
    ("chi", "zh"),
];

/// A track's language as a player is told it: BCP 47, two letters where
/// the language has them (`fre-CA` as `fr-CA`).
pub fn language(code: &str) -> String {
    let code = code.trim().replace('_', "-");
    let (first, rest) = code.split_once('-').map_or((code.as_str(), None), |(f, r)| (f, Some(r)));
    let first = first.to_ascii_lowercase();
    let first = TWO_LETTERS.iter().find(|(three, _)| *three == first).map_or(first.as_str(), |(_, two)| two).to_owned();
    match rest {
        Some(rest) => format!("{first}-{rest}"),
        None => first,
    }
}

/// `uri` made whole against `stream` (which ends in `/`).
fn whole(stream: &str, uri: &str) -> String {
    if stream.is_empty() || uri.starts_with("http://") || uri.starts_with("https://") {
        return uri.to_owned();
    }
    if let Some(rest) = uri.strip_prefix('/') {
        // From the server's root: the scheme and host of `stream`.
        let root = stream.find("://").and_then(|at| stream[at + 3..].find('/').map(|slash| &stream[..at + 3 + slash]));
        return format!("{}/{rest}", root.unwrap_or(stream.trim_end_matches('/')));
    }
    format!("{stream}{uri}")
}

/// A tag's `URI="…"` made whole.
fn whole_uri_attribute(line: &str, stream: &str) -> String {
    let Some(at) = line.find("URI=\"") else { return line.to_owned() };
    let start = at + 5;
    let Some(len) = line[start..].find('"') else { return line.to_owned() };
    format!("{}{}{}", &line[..start], whole(stream, &line[start..start + len]), &line[start + len..])
}

/// A tag's attributes, commas inside quotes kept.
fn split_attributes(attributes: &str) -> impl Iterator<Item = &str> {
    let mut parts = Vec::new();
    let (mut quoted, mut from) = (false, 0);
    for (i, c) in attributes.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                parts.push(&attributes[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&attributes[from..]);
    parts.into_iter().filter(|p| !p.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = "http://192.0.2.1:8096/api/v1/streams/KEY/";

    fn named() -> Named {
        Named { name: "English \"SDH\"".into(), language: Some("en".into()) }
    }

    #[test]
    fn a_multivariant_playlist_names_the_subtitles_for_every_variant() {
        let master = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Main\",URI=\"audio/index.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=8000000,CODECS=\"avc1.640028,mp4a.40.2\",RESOLUTION=1920x1080\n\
            v0/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.64001f,mp4a.40.2\",SUBTITLES=\"old\"\n\
            /api/v1/streams/KEY/v1/index.m3u8\n";
        let named = named();
        let uri = "http://192.0.2.1:8096/api/v1/cast/streams/K/subtitles.m3u8";
        let out = playlist(master, STREAM, "master.m3u8", &[Rendition { named: &named, uri, default: true }]);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "#EXTM3U");
        assert!(lines.contains(&"#EXT-X-VERSION:7"));
        assert!(lines.contains(&"#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Main\",URI=\"http://192.0.2.1:8096/api/v1/streams/KEY/audio/index.m3u8\""));
        let media = lines.iter().filter(|l| l.starts_with("#EXT-X-MEDIA:TYPE=SUBTITLES")).collect::<Vec<_>>();
        assert_eq!(media.len(), 1);
        assert!(media[0].contains("NAME=\"English SDH\",LANGUAGE=\"en\""));
        assert!(media[0].ends_with("URI=\"http://192.0.2.1:8096/api/v1/cast/streams/K/subtitles.m3u8\""));
        assert_eq!(
            lines.iter().filter(|l| l.starts_with("#EXT-X-STREAM-INF")).copied().collect::<Vec<_>>(),
            [
                "#EXT-X-STREAM-INF:BANDWIDTH=8000000,CODECS=\"avc1.640028,mp4a.40.2\",RESOLUTION=1920x1080,SUBTITLES=\"subs\"",
                "#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS=\"avc1.64001f,mp4a.40.2\",SUBTITLES=\"subs\"",
            ]
        );
        assert!(lines.contains(&"http://192.0.2.1:8096/api/v1/streams/KEY/v0/index.m3u8"));
        assert!(lines.contains(&"http://192.0.2.1:8096/api/v1/streams/KEY/v1/index.m3u8"));
    }

    #[test]
    fn a_media_playlist_is_named_as_the_one_variant() {
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\nseg0.ts\n";
        let named = Named { name: "Français".into(), language: None };
        let out = playlist(media, STREAM, "master.m3u8", &[Rendition { named: &named, uri: "S", default: true }]);
        assert_eq!(
            out,
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Français\",DEFAULT=YES,AUTOSELECT=YES,\
             FORCED=NO,URI=\"S\"\n#EXT-X-STREAM-INF:BANDWIDTH=20000000,SUBTITLES=\"subs\"\n\
             http://192.0.2.1:8096/api/v1/streams/KEY/master.m3u8\n"
        );
    }

    #[test]
    fn languages_are_told_in_two_letters_where_they_have_them() {
        assert_eq!(language("eng"), "en");
        assert_eq!(language("fre-CA"), "fr-CA");
        assert_eq!(language("pt_BR"), "pt-BR");
        assert_eq!(language("tlh"), "tlh");
    }

    #[test]
    fn a_long_address_is_named_whole() {
        let uri = format!("http://192.0.2.1:8096/api/v1/cast/streams/{}/subtitles.m3u8", "k".repeat(64));
        let named = named();
        let rendition = Rendition { named: &named, uri: &uri, default: true };
        assert!(media_line(&rendition, "English").contains(&format!("URI=\"{uri}\"")));
    }

    #[test]
    fn several_tracks_are_named_with_only_the_one_shown_picked() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nv0/index.m3u8\n";
        let (english, again, french) = (
            Named { name: "English".into(), language: Some("en".into()) },
            Named { name: "English".into(), language: Some("en".into()) },
            Named { name: "Français".into(), language: Some("fr".into()) },
        );
        let out = playlist(
            master,
            "",
            "master.m3u8",
            &[
                Rendition { named: &english, uri: "subtitles-2.m3u8", default: false },
                Rendition { named: &again, uri: "subtitles-3.m3u8", default: false },
                Rendition { named: &french, uri: "subtitles-4.m3u8", default: true },
            ],
        );
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            &lines[1..],
            [
                "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=NO,AUTOSELECT=NO,\
                 FORCED=NO,URI=\"subtitles-2.m3u8\"",
                "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English (2)\",LANGUAGE=\"en\",DEFAULT=NO,\
                 AUTOSELECT=NO,FORCED=NO,URI=\"subtitles-3.m3u8\"",
                "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Français\",LANGUAGE=\"fr\",DEFAULT=YES,\
                 AUTOSELECT=YES,FORCED=NO,URI=\"subtitles-4.m3u8\"",
                "#EXT-X-STREAM-INF:BANDWIDTH=8000000,SUBTITLES=\"subs\"",
                "v0/index.m3u8",
            ],
            "relative addresses stay relative"
        );
    }

    #[test]
    fn the_subtitles_are_one_segment_as_long_as_the_work() {
        let out = subtitles("http://h/api/v1/streams/KEY/subtitles.vtt", 5_400_500);
        assert!(out.contains("#EXT-X-TARGETDURATION:5401\n"));
        assert!(out.contains("#EXTINF:5400.500,\nhttp://h/api/v1/streams/KEY/subtitles.vtt\n#EXT-X-ENDLIST"));
    }
}
