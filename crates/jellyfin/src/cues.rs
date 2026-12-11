//! Subtitles beside a stream in the format an app asks for
//! (jellyfin.md#playing): playback reads them out as WebVTT, a run of whole
//! cues at a time, and each run is written here as WebVTT, SubRip (`.srt`)
//! or Advanced SubStation Alpha (`.ass`), from a place in the stream
//! (`{startTicks}`) as Jellyfin gives them: cues over before it are left
//! out, and the rest moved back by it, unless the app asks to keep their
//! times (`copyTimestamps`).

/// A format subtitles are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    WebVtt,
    SubRip,
    Ass,
}

impl Format {
    /// The format a file name asks for (`stream.srt`), in lower case as
    /// paths are routed.
    pub(crate) fn of_file(file: &str) -> Option<Self> {
        match file.strip_prefix("stream.")? {
            "vtt" => Some(Self::WebVtt),
            "srt" => Some(Self::SubRip),
            "ass" => Some(Self::Ass),
            _ => None,
        }
    }

    /// Its content type, as Jellyfin says it.
    pub(crate) fn content_type(self) -> &'static str {
        match self {
            Self::WebVtt => "text/vtt; charset=utf-8",
            Self::SubRip => "application/x-subrip; charset=utf-8",
            Self::Ass => "text/x-ssa; charset=utf-8",
        }
    }
}

/// The header of an `.ass` file: one style, white text with a black
/// outline at the bottom, as players draw WebVTT.
const ASS_HEADER: &str = "[Script Info]\r\nScriptType: v4.00+\r\nWrapStyle: 0\r\nScaledBorderAndShadow: yes\r\n\
PlayResX: 384\r\nPlayResY: 288\r\n\r\n[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, PrimaryColour, \
SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\nStyle: Default,Arial,16,&H00FFFFFF,\
&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1\r\n\r\n[Events]\r\nFormat: Layer, Start, \
End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n";

/// WebVTT written in a format, from a place, a run of cues at a time.
pub(crate) struct Writer {
    format: Format,
    /// Where it starts, in ms of the stream.
    from_ms: i64,
    /// Whether cues keep their times rather than move back by `from_ms`.
    keep_times: bool,
    /// The cues written: SubRip numbers them.
    written: u64,
    /// Whether the header is written.
    begun: bool,
}

impl Writer {
    pub(crate) fn new(format: Format, from_ms: i64, keep_times: bool) -> Self {
        Self { format, from_ms: from_ms.max(0), keep_times, written: 0, begun: false }
    }

    pub(crate) fn format(&self) -> Format {
        self.format
    }

    /// Whether WebVTT goes out as it comes.
    fn as_it_is(&self) -> bool {
        self.format == Format::WebVtt && self.from_ms == 0
    }

    /// `text`, WebVTT that ends where a cue ends (the first run with its
    /// header), as written.
    pub(crate) fn write(&mut self, text: &str) -> String {
        if self.as_it_is() {
            // A header once: one read again from the start (a part of
            // several not read yet) brings it again.
            let text = if self.begun { without_header(text) } else { text };
            self.begun = true;
            return text.to_owned();
        }
        let mut out = String::new();
        if !self.begun {
            self.begun = true;
            match self.format {
                Format::WebVtt => out.push_str("WEBVTT\n\n"),
                Format::SubRip => {}
                Format::Ass => out.push_str(ASS_HEADER),
            }
        }
        let text = text.replace("\r\n", "\n");
        for block in text.split("\n\n") {
            let block = block.trim_matches('\n');
            if block.is_empty() || block.starts_with("WEBVTT") {
                continue;
            }
            let Some(cue) = Cue::read(block) else {
                // Styles and regions: WebVTT's own. Notes, and what isn't a
                // cue, go.
                if self.format == Format::WebVtt && (block.starts_with("STYLE") || block.starts_with("REGION")) {
                    out.push_str(block);
                    out.push_str("\n\n");
                }
                continue;
            };
            if cue.end <= self.from_ms {
                continue;
            }
            let by = if self.keep_times { 0 } else { self.from_ms };
            let (start, end) = ((cue.start - by).max(0), cue.end - by);
            self.written += 1;
            match self.format {
                Format::WebVtt => {
                    if let Some(id) = cue.id {
                        out.push_str(id);
                        out.push('\n');
                    }
                    out.push_str(&format!("{} --> {}", vtt_time(start), vtt_time(end)));
                    if !cue.settings.is_empty() {
                        out.push(' ');
                        out.push_str(cue.settings);
                    }
                    out.push('\n');
                    for line in &cue.lines {
                        out.push_str(line);
                        out.push('\n');
                    }
                    out.push('\n');
                }
                Format::SubRip => {
                    out.push_str(&format!("{}\r\n{} --> {}\r\n", self.written, srt_time(start), srt_time(end)));
                    for line in &cue.lines {
                        out.push_str(&srt_text(line));
                        out.push_str("\r\n");
                    }
                    out.push_str("\r\n");
                }
                Format::Ass => {
                    let text: Vec<String> = cue.lines.iter().map(|l| ass_text(l)).collect();
                    out.push_str(&format!(
                        "Dialogue: 0,{},{},Default,,0,0,0,,{}\r\n",
                        ass_time(start),
                        ass_time(end),
                        text.join("\\N")
                    ));
                }
            }
        }
        out
    }
}

/// WebVTT without the header that starts it, if it does.
fn without_header(text: &str) -> &str {
    if !text.starts_with("WEBVTT") {
        return text;
    }
    // At the first blank line, however its lines end.
    let end = [text.find("\n\n").map(|e| e + 2), text.find("\r\n\r\n").map(|e| e + 4)].into_iter().flatten().min();
    end.map_or("", |end| &text[end..])
}

/// A WebVTT cue: its id, times (ms), settings and text.
struct Cue<'a> {
    id: Option<&'a str>,
    start: i64,
    end: i64,
    settings: &'a str,
    lines: Vec<&'a str>,
}

impl<'a> Cue<'a> {
    fn read(block: &'a str) -> Option<Self> {
        if block.starts_with("NOTE") || block.starts_with("STYLE") || block.starts_with("REGION") {
            return None;
        }
        let mut lines = block.lines();
        let first = lines.next()?;
        let (id, timing) = if first.contains("-->") { (None, first) } else { (Some(first), lines.next()?) };
        let (from, rest) = timing.split_once("-->")?;
        let rest = rest.trim_start();
        let (to, settings) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        Some(Self {
            id,
            start: timestamp(from.trim())?,
            end: timestamp(to.trim())?,
            settings: settings.trim(),
            lines: lines.collect(),
        })
    }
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
    let seconds =
        fields.iter().try_fold(0_i64, |total, f| Some(total.saturating_mul(60).saturating_add(f.parse().ok()?)))?;
    Some(seconds.saturating_mul(1000).saturating_add(millis.parse::<i64>().ok()?))
}

/// Hours, minutes, seconds and ms.
fn clock(ms: i64) -> (i64, i64, i64, i64) {
    let ms = ms.max(0);
    (ms / 3_600_000, ms % 3_600_000 / 60_000, ms % 60_000 / 1000, ms % 1000)
}

fn vtt_time(ms: i64) -> String {
    let (h, m, s, ms) = clock(ms);
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

fn srt_time(ms: i64) -> String {
    let (h, m, s, ms) = clock(ms);
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

/// `h:mm:ss.cc`: hundredths.
fn ass_time(ms: i64) -> String {
    let (h, m, s, ms) = clock(ms);
    format!("{h}:{m:02}:{s:02}.{:02}", ms / 10)
}

/// A cue's line as SubRip: italics, bold and underline kept, WebVTT's
/// other tags left out, its escapes read. SubRip has no escapes of its own,
/// so every `<` and `{` of the text (`&lt;b&gt;` is text, not a tag; so is
/// `{\an8}` in WebVTT) is written with a word joiner after it, which
/// players don't read as a tag and don't show.
fn srt_text(line: &str) -> String {
    let text = |plain: &str| unescape(plain).replace('<', "<\u{2060}").replace('{', "{\u{2060}");
    tags_with(line, text, |tag, closing| match tag {
        "i" | "b" | "u" => Some(format!("<{}{tag}>", if closing { "/" } else { "" })),
        _ => None,
    })
}

/// A cue's line as ASS: italics, bold and underline as its overrides,
/// WebVTT's other tags left out, its escapes read. Its own braces and
/// backslashes are written so ASS reads them as text: `\{`, `\}`, and a
/// backslash a word joiner keeps from starting `\N` or `\h`.
fn ass_text(line: &str) -> String {
    let text = |plain: &str| unescape(plain).replace('\\', "\\\u{2060}").replace('{', "\\{").replace('}', "\\}");
    tags_with(line, text, |tag, closing| match tag {
        "i" | "b" | "u" => Some(format!("{{\\{tag}{}}}", if closing { 0 } else { 1 })),
        _ => None,
    })
}

/// `line` with each tag `<name …>` or `</name>` written as `tag` says (none
/// for left out), and the text between them by `text`.
fn tags_with(line: &str, text: impl Fn(&str) -> String, tag: impl Fn(&str, bool) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        out.push_str(&text(&rest[..open]));
        let Some(close) = rest[open..].find('>') else {
            out.push_str(&text(&rest[open..]));
            return out;
        };
        let inner = &rest[open + 1..open + close];
        let (closing, inner) = match inner.strip_prefix('/') {
            Some(inner) => (true, inner),
            None => (false, inner),
        };
        // `<c.yellow>`, `<v Sam>`: the name before a class or a space.
        let name = inner.split(['.', ' ', '\t']).next().unwrap_or_default();
        if let Some(written) = tag(name, closing) {
            out.push_str(&written);
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(&text(rest));
    out
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", "\u{a0}")
        .replace("&lrm;", "\u{200e}")
        .replace("&rlm;", "\u{200f}")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const VTT: &str = "WEBVTT\n\nSTYLE\n::cue { color: yellow }\n\n1\n00:00:01.000 --> 00:00:02.500 line:90%\n\
<i>Hello</i> &amp; <c.loud>welcome</c>\nsecond line\n\nNOTE a note\n\n00:01:03.250 --> 01:00:04.000\n<v Sam>Bye</v>\n\n";

    fn all(format: Format, from_ms: i64, keep: bool, runs: &[&str]) -> String {
        let mut writer = Writer::new(format, from_ms, keep);
        runs.iter().map(|run| writer.write(run)).collect()
    }

    #[test]
    fn file_names_say_the_format() {
        assert_eq!(Format::of_file("stream.vtt"), Some(Format::WebVtt));
        assert_eq!(Format::of_file("stream.srt"), Some(Format::SubRip));
        assert_eq!(Format::of_file("stream.ass"), Some(Format::Ass));
        assert_eq!(Format::of_file("stream.ttml"), None);
        assert_eq!(Format::of_file("other.vtt"), None);
    }

    #[test]
    fn webvtt_from_the_start_goes_as_it_is() {
        assert_eq!(all(Format::WebVtt, 0, false, &[VTT]), VTT);
        // A header read again comes once.
        assert_eq!(
            all(Format::WebVtt, 0, false, &["WEBVTT\n\n", "WEBVTT\n\n", VTT]),
            format!("WEBVTT\n\n{}", &VTT[8..])
        );
        let kept = all(Format::WebVtt, 2600, true, &[VTT]);
        assert!(!kept.contains("Hello") && kept.contains("00:01:03.250 --> 01:00:04.000"), "times kept: {kept}");
    }

    #[test]
    fn webvtt_from_a_place_leaves_out_cues_over_before_it_and_moves_the_rest() {
        let text = all(Format::WebVtt, 2000, false, &[VTT]);
        assert_eq!(
            text,
            "WEBVTT\n\nSTYLE\n::cue { color: yellow }\n\n1\n00:00:00.000 --> 00:00:00.500 line:90%\n\
<i>Hello</i> &amp; <c.loud>welcome</c>\nsecond line\n\n00:01:01.250 --> 01:00:02.000\n<v Sam>Bye</v>\n\n"
        );
        let later = all(Format::WebVtt, 3000, false, &[VTT]);
        assert!(!later.contains("Hello") && later.contains("00:01:00.250 --> 01:00:01.000"), "{later}");
    }

    #[test]
    fn subrip_numbers_cues_across_runs() {
        let (first, rest) = VTT.split_at(VTT.find("NOTE").unwrap());
        assert_eq!(
            all(Format::SubRip, 0, false, &[first, rest]),
            "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i> & welcome\r\nsecond line\r\n\r\n\
2\r\n00:01:03,250 --> 01:00:04,000\r\nBye\r\n\r\n"
        );
    }

    #[test]
    fn subrip_keeps_escaped_tags_as_text() {
        let cue = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n&lt;b&gt;not bold&lt;/b&gt; <b>bold</b> {\\an8}\n\n";
        let text = all(Format::SubRip, 0, false, &[cue]);
        assert!(
            text.contains("<\u{2060}b>not bold<\u{2060}/b> <b>bold</b> {\u{2060}\\an8}\r\n"),
            "escaped, they stay text: {text:?}"
        );
    }

    #[test]
    fn ass_has_its_header_then_a_dialogue_line_for_each_cue() {
        let text = all(Format::Ass, 1000, false, &[VTT]);
        assert!(text.starts_with("[Script Info]\r\nScriptType: v4.00+\r\n"), "{text}");
        let events: Vec<&str> = text.lines().filter(|l| l.starts_with("Dialogue:")).collect();
        assert_eq!(
            events,
            [
                "Dialogue: 0,0:00:00.00,0:00:01.50,Default,,0,0,0,,{\\i1}Hello{\\i0} & welcome\\Nsecond line",
                "Dialogue: 0,0:01:02.25,1:00:03.00,Default,,0,0,0,,Bye",
            ]
        );
        assert_eq!(all(Format::Ass, 0, false, &["WEBVTT\n\n"]), ASS_HEADER, "no cues yet: the header");
        let own = all(Format::Ass, 0, false, &["WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{laughs} C:\\new\n\n"]);
        assert!(own.contains(",,\\{laughs\\} C:\\\u{2060}new\r\n"), "as text: {own}");
    }

    #[test]
    fn timestamps_are_read_short_or_long() {
        assert_eq!(timestamp("01:02.003"), Some(62_003));
        assert_eq!(timestamp("1:00:00.000"), Some(3_600_000));
        assert_eq!(timestamp("00:00.5"), None);
        assert_eq!(timestamp("aa:00.000"), None);
    }
}
