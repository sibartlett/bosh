//! Device profiles (playback.md#device-profiles): what a device says it
//! plays, the only input about the device. A profile is bounded and checked
//! as it comes in: 64 entries per list at most, known names only, unknown
//! ones dropped rather than refused: a device naming a format Bosh doesn't
//! know still plays what it does.

use std::borrow::Cow;
use std::collections::BTreeMap;

use transcoder_api::SegmentFormat;

/// Entries per list at most.
pub const LIST_AT_MOST: usize = 64;

/// Containers a profile may name.
const CONTAINERS: &[&str] =
    &["mp4", "m4v", "mov", "mkv", "webm", "ts", "avi", "mpeg", "wmv", "flv", "ogg", "mp3", "flac", "aac", "wav"];
/// Video codecs, as FFprobe names them.
const VIDEO_CODECS: &[&str] = &["h264", "hevc", "vp8", "vp9", "av1", "mpeg2video", "mpeg4", "vc1"];
/// Audio codecs, as FFprobe names them.
const AUDIO_CODECS: &[&str] =
    &["aac", "mp3", "opus", "vorbis", "flac", "alac", "ac3", "eac3", "truehd", "dts", "pcm_s16le", "pcm_s24le", "mp2"];
/// Subtitle formats, as FFprobe names them.
const SUBTITLES: &[&str] =
    &["webvtt", "subrip", "ass", "ssa", "mov_text", "hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle"];
/// The most audio channels a limit says.
const CHANNELS_AT_MOST: u32 = 16;
/// Video profiles' names are free text, but short.
const NAME_AT_MOST: usize = 32;

/// What a device plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceProfile {
    /// `mp4`, `mkv`, `webm`…: the container names the transcoder's probe
    /// gives.
    pub containers: Vec<String>,
    /// Every decoder: a stream plays when one entry takes it.
    pub video: Vec<VideoDecoder>,
    /// What the screen shows besides SDR.
    pub hdr: Vec<Hdr>,
    /// Audio decoded on the device.
    pub audio_decode: Vec<String>,
    /// Audio sent as it is to a receiver.
    pub audio_passthrough: Vec<String>,
    /// The most channels it decodes of a codec, for codecs it decodes with
    /// fewer than others: `aac: 2` for a player that plays AAC in stereo
    /// only. A track with more isn't played or copied as it is, unless the
    /// codec is passed through: it's converted. Codecs left out, or at 0,
    /// decode whatever their channels.
    pub audio_decode_channels: BTreeMap<String, u32>,
    /// The most channels its output takes.
    pub audio_channels: u32,
    /// Subtitles the player shows itself.
    pub subtitles: Vec<String>,
    /// It switches a file's audio tracks itself.
    pub audio_track_switching: bool,
    /// It moves to a new stream on the old one's last picture, rather than
    /// going black between them: Automatic changes its stream while it
    /// plays.
    pub seamless_switch: bool,
    /// The HLS it plays; `None` for none.
    pub hls: Option<Hls>,
    pub screen: Option<Screen>,
    /// It plays a list of files as one, one after the other: a copy of
    /// several parts plays as it is (playback.md#streams).
    pub part_lists: bool,
}

/// A video decoder and its limits; a limit left out is no limit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VideoDecoder {
    pub codec: String,
    /// `Main`, `Main 10`, `High`…; none: every profile.
    pub profiles: Vec<String>,
    pub max_width: Option<i64>,
    pub max_height: Option<i64>,
    pub max_fps: Option<f64>,
    pub max_bit_depth: Option<i64>,
    pub max_level: Option<i64>,
    /// Bits a second.
    pub max_bitrate: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hdr {
    Hdr10,
    Hdr10Plus,
    Hlg,
    DolbyVision,
}

impl Hdr {
    /// By its name in a profile; `None` for one this server doesn't know.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "hdr10" => Some(Self::Hdr10),
            "hdr10plus" => Some(Self::Hdr10Plus),
            "hlg" => Some(Self::Hlg),
            "dolby_vision" => Some(Self::DolbyVision),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Segments {
    Ts,
    Fmp4,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hls {
    pub segments: Vec<Segments>,
    /// It moves between sizes by itself.
    pub variants: bool,
    /// It shows WebVTT its playlists name (`#EXT-X-MEDIA` subtitles), and
    /// only so: text subtitles go beside the stream, named in its
    /// playlist, rather than drawn in.
    pub subtitles: bool,
    /// The audio codecs its streams take, where it says (a Jellyfin app's
    /// HLS profile, the web client): a track is copied into one, or converted to E-AC-3 or
    /// AC-3, only in a codec named; AAC, the last resort, always. Empty:
    /// any it plays.
    pub audio: Vec<String>,
    /// The same of its fMP4 streams alone, where it says and they take
    /// fewer (browsers play MP3 in MPEG-TS, and not in fMP4). Empty: as
    /// `audio`.
    pub fmp4_audio: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    pub width: i64,
    pub height: i64,
}

impl DeviceProfile {
    /// The profile as it can be used: unknown names dropped, names in
    /// lower case, lists cut to [`LIST_AT_MOST`] without repeats, limits
    /// that can't be (zero, negative) left out.
    pub fn bounded(mut self) -> Self {
        self.containers = known(self.containers, CONTAINERS);
        self.audio_decode = known(self.audio_decode, AUDIO_CODECS);
        self.audio_passthrough = known(self.audio_passthrough, AUDIO_CODECS);
        // Names in lower case, the lowest where two name one codec.
        let mut limits = BTreeMap::new();
        for (codec, most) in std::mem::take(&mut self.audio_decode_channels) {
            // None is no limit, as for video's.
            let Some(codec) = known_name(&codec, AUDIO_CODECS).filter(|_| most > 0) else { continue };
            let most = most.min(CHANNELS_AT_MOST);
            limits.entry(codec).and_modify(|was: &mut u32| *was = (*was).min(most)).or_insert(most);
        }
        self.audio_decode_channels = limits;
        self.subtitles = known(self.subtitles, SUBTITLES);
        self.video.retain(|v| VIDEO_CODECS.contains(&v.codec.to_ascii_lowercase().as_str()));
        self.video.truncate(LIST_AT_MOST);
        for video in &mut self.video {
            video.codec = video.codec.to_ascii_lowercase();
            video.profiles.retain(|p| !p.is_empty() && p.len() <= NAME_AT_MOST);
            video.profiles.truncate(LIST_AT_MOST);
            video.max_width = video.max_width.filter(|n| *n > 0);
            video.max_height = video.max_height.filter(|n| *n > 0);
            video.max_fps = video.max_fps.filter(|n| n.is_finite() && *n > 0.0);
            video.max_bit_depth = video.max_bit_depth.filter(|n| *n > 0);
            video.max_level = video.max_level.filter(|n| *n > 0);
            video.max_bitrate = video.max_bitrate.filter(|n| *n > 0);
        }
        self.hdr = dedup(self.hdr);
        self.audio_channels = self.audio_channels.clamp(1, CHANNELS_AT_MOST);
        if let Some(hls) = &mut self.hls {
            hls.segments = dedup(std::mem::take(&mut hls.segments));
            if hls.segments.is_empty() {
                hls.segments.push(Segments::Ts);
            }
            for audio in [&mut hls.audio, &mut hls.fmp4_audio] {
                let said = !audio.is_empty();
                *audio = known(std::mem::take(audio), AUDIO_CODECS);
                // Only names the server doesn't know: AAC, not any it plays.
                if said && audio.is_empty() {
                    audio.push("aac".into());
                }
            }
        }
        self.screen = self.screen.filter(|s| s.width > 0 && s.height > 0);
        self
    }

    /// Whether it plays a track of `codec` with `channels` as it is: passes
    /// the codec through, or decodes it with no more channels than
    /// [`DeviceProfile::decoded_channels`] says.
    pub fn plays_track(&self, codec: &str, channels: i64) -> bool {
        self.passes_through(codec)
            || self.decodes(codec) && self.decoded_channels(codec).is_none_or(|most| channels <= i64::from(most))
    }

    /// Whether it decodes `codec` itself, whatever its channels.
    pub fn decodes(&self, codec: &str) -> bool {
        self.audio_decode.iter().any(|c| c == codec)
    }

    /// The most channels it decodes of `codec`, when it says
    /// ([`DeviceProfile::audio_decode_channels`]).
    pub fn decoded_channels(&self, codec: &str) -> Option<u32> {
        self.audio_decode_channels.get(codec).copied()
    }

    /// Whether it passes `codec` through to a receiver.
    pub fn passes_through(&self, codec: &str) -> bool {
        self.audio_passthrough.iter().any(|c| c == codec)
    }

    /// Whether its streams take sound in `codec`: AAC, or its HLS names
    /// it, or names none ([`Hls::audio`]).
    pub fn streams_audio(&self, codec: &str) -> bool {
        codec == "aac"
            || self.hls.as_ref().is_none_or(|hls| hls.audio.is_empty() || hls.audio.iter().any(|c| c == codec))
    }

    /// The profile for a stream in `segments`: its streams' sound is what
    /// they take in those ([`Hls::fmp4_audio`]).
    pub(crate) fn streaming(&self, segments: SegmentFormat) -> Cow<'_, Self> {
        match &self.hls {
            Some(hls) if segments == SegmentFormat::Fmp4 && !hls.fmp4_audio.is_empty() => {
                let hls = Hls { audio: hls.fmp4_audio.clone(), ..hls.clone() };
                Cow::Owned(Self { hls: Some(hls), ..self.clone() })
            }
            _ => Cow::Borrowed(self),
        }
    }

    pub fn shows(&self, hdr: Hdr) -> bool {
        self.hdr.contains(&hdr)
    }

    /// Whether the player shows subtitles in `format` itself.
    pub fn shows_subtitles(&self, format: &str) -> bool {
        self.subtitles.iter().any(|s| s == format)
    }

    pub fn plays_container(&self, container: &str) -> bool {
        self.containers.iter().any(|c| c == container)
    }
}

fn known(names: Vec<String>, among: &[&str]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for name in names {
        let Some(name) = known_name(&name, among) else { continue };
        if !kept.contains(&name) {
            kept.push(name);
            if kept.len() == LIST_AT_MOST {
                break;
            }
        }
    }
    kept
}

/// `name` in lower case, if it's `among` them.
fn known_name(name: &str, among: &[&str]) -> Option<String> {
    let name = name.to_ascii_lowercase();
    among.contains(&name.as_str()).then_some(name)
}

fn dedup<T: PartialEq>(items: Vec<T>) -> Vec<T> {
    let mut kept = Vec::new();
    for item in items {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_names_are_dropped_and_lists_bounded() {
        let profile = DeviceProfile {
            containers: vec!["MP4".into(), "mp4".into(), "betamax".into()],
            audio_decode: (0..200).map(|_| "aac".to_owned()).chain(["mp3".to_owned()]).collect(),
            video: vec![
                VideoDecoder { codec: "H264".into(), max_width: Some(0), ..VideoDecoder::default() },
                VideoDecoder { codec: "smell-o-vision".into(), ..VideoDecoder::default() },
            ],
            hls: Some(Hls {
                segments: vec![],
                variants: false,
                subtitles: false,
                audio: vec!["AC3".into(), "betamax".into()],
                fmp4_audio: vec!["betamax".into()],
            }),
            audio_channels: 0,
            ..DeviceProfile::default()
        }
        .bounded();
        assert_eq!(profile.containers, ["mp4"]);
        assert_eq!(profile.audio_decode, ["aac", "mp3"]);
        assert_eq!(profile.video.len(), 1);
        assert_eq!(profile.video[0].codec, "h264");
        assert_eq!(profile.video[0].max_width, None, "a width of 0 is no limit");
        let hls = profile.hls.unwrap();
        assert_eq!(hls.segments, [Segments::Ts], "HLS without a format is MPEG-TS");
        assert_eq!(hls.audio, ["ac3"]);
        assert_eq!(hls.fmp4_audio, ["aac"], "none it knows: the last resort, not any");
        assert_eq!(profile.audio_channels, 1);
    }

    #[test]
    fn a_codecs_channels_are_kept_by_its_name() {
        let profile = DeviceProfile {
            audio_decode: vec!["aac".into(), "ac3".into()],
            audio_passthrough: vec!["eac3".into()],
            audio_decode_channels: [("AAC", 6), ("aac", 2), ("ac3", 0), ("eac3", 2), ("smell", 2)]
                .map(|(c, n)| (c.to_owned(), n))
                .into(),
            audio_channels: 6,
            ..DeviceProfile::default()
        }
        .bounded();
        let limits: Vec<(&str, u32)> = profile.audio_decode_channels.iter().map(|(c, n)| (c.as_str(), *n)).collect();
        assert_eq!(limits, [("aac", 2), ("eac3", 2)], "the lowest of a codec's; none is no limit");
        assert!(profile.plays_track("aac", 2) && !profile.plays_track("aac", 6) && profile.plays_track("ac3", 8));
        assert!(profile.plays_track("eac3", 8), "passed through, its decoded channels don't count");
        assert!(!profile.plays_track("mp3", 2), "not decoded");
    }

    #[test]
    fn many_decoders_are_cut_to_the_limit() {
        let profile = DeviceProfile {
            video: (0..100).map(|_| VideoDecoder { codec: "h264".into(), ..VideoDecoder::default() }).collect(),
            ..DeviceProfile::default()
        }
        .bounded();
        assert_eq!(profile.video.len(), LIST_AT_MOST);
    }
}
