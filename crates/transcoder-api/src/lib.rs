// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's packages/transcoder-api (https://github.com/pley-media-server/pley,
// commit 3eb451cce; Rockchip from commit f1abe05b7, #361, and commit 20334b9a7, #498; CUDA and Metal from commit
// 280997b26, #468), Copyright (c) 2026 the Pley authors, AGPL-3.0-only.

//! Wire protocol between the Bosh media server and a Bosh transcoder node.
//!
//! The transcoder is a separate program that owns every interaction with
//! FFmpeg. The server talks to it over plain HTTP + JSON using the types in
//! this crate. See `docs/TRANSCODER.md` for the endpoint list.
//!
//! Conventions: all timestamps are unix **milliseconds** (`*_ms`), durations are
//! milliseconds, stream indexes are FFmpeg input stream indexes.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Protocol version spoken by this crate. Bumped on breaking changes.
pub const API_VERSION: u32 = 1;

/// The longest the transcoder waits for a drive that doesn't answer before it
/// says so to whoever asked for a job, a conversion or a player's subtitles.
pub const DRIVE_WAIT: Duration = Duration::from_secs(55);
/// How long the server waits for those answers: longer, so that it hears that
/// a file's drive doesn't answer rather than takes the transcoder for busy.
pub const ANSWER_WAIT: Duration = Duration::from_secs(DRIVE_WAIT.as_secs() + 5);

/// Environment variable carrying the shared secret: the server's managed
/// transcoder gets it this way, and one started by hand should too (a
/// command line is in the list of processes, for every account to read).
pub const TOKEN_ENV: &str = "BOSH_TRANSCODER_TOKEN";

/// Line printed on stdout by `bosh-transcoder --announce` once it is listening.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Announce {
    pub event: String,
    pub addr: String,
}

// ---------------------------------------------------------------------------
// Media information
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MediaInfo {
    /// Normalized container name: `mkv`, `mp4`, `webm`, `avi`, `ts`, `mp3`, `flac`, …
    pub container: Option<String>,
    /// Raw FFmpeg demuxer name(s), e.g. `matroska,webm`.
    pub format_name: Option<String>,
    pub duration_ms: Option<i64>,
    /// Container start time (ms, may be negative). FFmpeg's `-ss` and the
    /// output timeline are relative to it, packet timestamps are not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<i64>,
    /// Overall bitrate in bits per second.
    pub bitrate: Option<i64>,
    pub streams: Vec<MediaStream>,
    /// Container level tags with lowercase keys (`title`, `artist`, `album`, …).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
    /// An embedded cover picture exists (MP3/M4A/FLAC artwork, MP4 cover).
    #[serde(default)]
    pub has_cover_art: bool,
    /// Where its tracks end was looked for ([`MediaStream::ends_ms`]),
    /// found or not: a probe a playback waits for may not have.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ends_read: bool,
}

impl MediaInfo {
    /// Takes in what a job read of the file's video
    /// ([`JobCreated::learned`]): whether that changed anything.
    pub fn learn(&mut self, learned: &[LearnedVideo]) -> bool {
        let mut changed = false;
        for found in learned {
            let Some(stream) = self.streams.iter_mut().find(|s| s.index == found.index && s.kind == StreamKind::Video)
            else {
                continue;
            };
            changed |= !stream.rockchip_details
                || stream.sample_aspect_ratio != found.sample_aspect_ratio
                || stream.mirrored != found.mirrored;
            stream.sample_aspect_ratio = found.sample_aspect_ratio.clone();
            stream.mirrored = found.mirrored;
            stream.rockchip_details = true;
        }
        changed
    }

    pub fn video(&self) -> Option<&MediaStream> {
        self.streams.iter().find(|s| s.kind == StreamKind::Video)
    }

    pub fn default_audio(&self) -> Option<&MediaStream> {
        let mut audio = self.streams.iter().filter(|s| s.kind == StreamKind::Audio);
        let first = audio.clone().next();
        audio.find(|s| s.default).or(first)
    }

    pub fn stream(&self, index: i64) -> Option<&MediaStream> {
        self.streams.iter().find(|s| s.index == index)
    }
}

/// A picture that ends more than this before its sound does (ms) stays, as
/// its last frame, until the sound ends; less, the sound just goes on.
pub const PICTURE_HELD_MS: i64 = 2_000;
/// Sound that ends more than this before the picture does (ms) isn't copied:
/// silence follows it, which only converted sound can go on with.
pub const SOUND_COPIED_MS: i64 = 10_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Chapter {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    #[default]
    Video,
    Audio,
    Subtitle,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DynamicRange {
    #[default]
    Sdr,
    Hdr10,
    Hdr10plus,
    Hlg,
    DolbyVision,
}

impl DynamicRange {
    pub fn is_hdr(self) -> bool {
        !matches!(self, DynamicRange::Sdr)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DynamicRange::Sdr => "sdr",
            DynamicRange::Hdr10 => "hdr10",
            DynamicRange::Hdr10plus => "hdr10plus",
            DynamicRange::Hlg => "hlg",
            DynamicRange::DolbyVision => "dolby_vision",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DynamicRange::Sdr => "SDR",
            DynamicRange::Hdr10 => "HDR10",
            DynamicRange::Hdr10plus => "HDR10+",
            DynamicRange::Hlg => "HLG",
            DynamicRange::DolbyVision => "Dolby Vision",
        }
    }
}

/// What a Dolby Vision profile 7 stream's enhancement layer carries, as
/// the RPUs of its first frames say.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum DolbyVisionLayer {
    /// A minimal enhancement layer: no picture of its own (its residual is
    /// zero), so the base layer with the RPU shows all of it.
    Mel,
    /// A full enhancement layer: picture data (12-bit detail) that only
    /// players decoding profile 7 add to the base layer.
    Fel,
}

impl DolbyVisionLayer {
    pub fn label(self) -> &'static str {
        match self {
            DolbyVisionLayer::Mel => "MEL",
            DolbyVisionLayer::Fel => "FEL",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MediaStream {
    /// FFmpeg stream index inside the file. External subtitle files get 1000+.
    pub index: i64,
    pub kind: StreamKind,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub forced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// When its last packet ends, from the container's start (ms), as read
    /// from the file: its picture or sound may end before the container
    /// says it does. Only in files with a picture, and absent where it
    /// couldn't be read ([`MediaInfo::ends_read`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_ms: Option<i64>,

    // ---- video ----
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pix_fmt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interlaced: Option<bool>,
    /// How far the picture is turned to be shown, in degrees, as ffprobe
    /// reads the stream's display matrix (`rotation`, counterclockwise):
    /// phones record portrait video as landscape frames turned by 90 or
    /// -90. Absent when not turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i64>,
    /// Whether the display matrix that turns the picture mirrors it as
    /// well, as some front cameras' do: its determinant is negative.
    /// Absent when not turned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<bool>,
    /// The shape of its pixels, as ffprobe gives it: `32:27` on an
    /// anamorphic DVD, `1:1` for square ones. Absent where ffprobe gives
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_aspect_ratio: Option<String>,
    /// The pixels' shape and whether a turned picture is mirrored, which
    /// only Rockchip's jobs need, were read from the file: what they say
    /// stands, none included, and isn't read again. A probe reads them;
    /// media info from before one did learns them from a job
    /// ([`JobCreated::learned`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rockchip_details: bool,
    /// Frames are stored out of order (B-frames). FFmpeg then seeks a little
    /// before the point asked for in containers that don't seek by
    /// presentation time (Matroska, MPEG-TS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_b_frames: Option<bool>,
    /// The video carries CEA-608/708 closed captions in its frames, as
    /// ffprobe finds them (`closed_captions`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_captions: Option<bool>,
    /// The frames are stored out of display order (B-frames), but the file
    /// gives each one the time it is decoded at as the time it is shown (an
    /// MP4 muxed from a raw stream, without composition offsets). Players
    /// that trust those times show frames out of order or drop them, and
    /// copying the stream keeps the wrong times: only decoding it puts them
    /// right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decode_order_times: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_range: Option<DynamicRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_profile: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_level: Option<i64>,
    /// Dolby Vision base-layer signal compatibility id (0 none, 1 HDR10, 2 SDR, 4 HLG).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_bl_compat: Option<i64>,
    /// Dolby Vision profile 7's enhancement layer: full (`fel`) or minimal
    /// (`mel`). `None`: another profile, or not known (frames that couldn't
    /// be read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_el: Option<DolbyVisionLayer>,
    /// Dolby Vision found only in the frames (their RPUs): the file doesn't
    /// name it, having no configuration record (some remuxes and older
    /// muxers leave it out). A player given the file as it is decodes its
    /// base layer; a remux names it. The profile is the one the RPUs
    /// point to, the base layer's compatibility the one its transfer
    /// says, and `dv_level` is unknown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dv_unnamed: bool,
    /// HDR10+ dynamic metadata (SMPTE ST 2094-40) in the video's first
    /// frames, looked for in Dolby Vision and PQ (HDR10) streams. `true` on
    /// a Dolby Vision stream is Dolby Vision + HDR10+, which some Dolby
    /// Vision decoders fail on; on a PQ stream it comes with the dynamic
    /// range `hdr10plus`. `None`: not looked for (other streams).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr10plus: Option<bool>,
    /// HDR10's static metadata (the mastering display's colors and
    /// brightness, SMPTE ST 2086) in the video's first frames, looked for
    /// in Dolby Vision and PQ streams. Quick Sync's scaler and VAAPI tone
    /// map by it: without it the first leaves the picture as it is and the
    /// second refuses the frames. `None`: not looked for (other streams).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr10_metadata: Option<bool>,
    /// The brightness (cd/m²) that static metadata gives, as FFmpeg's tone
    /// mappers take it: the content's brightest pixel (MaxCLL) where it is
    /// said, else the mastering display's. `tonemapx`, which is told its
    /// peak, is given it. `None`: not looked for, or neither is said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr10_peak: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_transfer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_primaries: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,

    // ---- audio ----
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<i64>,
    /// The file marks it as audio description, for people who can't see
    /// the picture: ffprobe's `visual_impaired` disposition (Matroska's
    /// FlagVisualImpaired, MPEG-TS's audio type) or `descriptions` (an MP4's
    /// `kind` box). [`MediaStream::is_audio_description`] also reads the
    /// title, for files that only name it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub audio_description: bool,
    /// The file marks it as commentary: ffprobe's `comment` disposition
    /// (Matroska's FlagCommentary). [`MediaStream::is_commentary`] also
    /// reads the title.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commentary: bool,
    /// The file marks it as for the deaf and hard of hearing: ffprobe's
    /// `hearing_impaired` disposition (Matroska's FlagHearingImpaired; SDH
    /// for subtitles). [`MediaStream::is_hearing_impaired`] also reads the
    /// title.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hearing_impaired: bool,
    /// The file marks it as in the work's original language: ffprobe's
    /// `original` disposition (Matroska's FlagOriginal). No title says so
    /// reliably ("Original Score"), so only the mark counts. Where a file
    /// marks none, the server sets it on the tracks in the work's original
    /// language as it reads the probe (playback.md#audio), so past that it
    /// means "the original", marked or not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub original: bool,

    // ---- subtitle ----
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_based: Option<bool>,
    /// Set by the server for sidecar subtitle files; never by the transcoder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// Set by the server for subtitles people added (uploaded, or found on
    /// OpenSubtitles), which are external too; never by the transcoder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
}

/// "Dolby Vision P8.1", "HDR10", … for display: the profile with its base
/// layer's compatibility (profile 8 and up; profile 7's is always Blu-ray
/// HDR10, and profile 5 has none).
pub fn dynamic_range_label(range: DynamicRange, dv_profile: Option<i64>, dv_bl_compat: Option<i64>) -> String {
    match (range, dv_profile) {
        (DynamicRange::DolbyVision, Some(p)) => match dv_bl_compat {
            Some(c @ (1 | 2 | 4)) if p >= 8 => format!("Dolby Vision P{p}.{c}"),
            _ => format!("Dolby Vision P{p}"),
        },
        _ => range.label().to_owned(),
    }
}

/// The whole name of a video's format, as every client shows it: "Dolby
/// Vision P7 FEL", "Dolby Vision P8.1 + HDR10+", "HDR10+", "HDR10"…
pub fn video_range_label(
    range: DynamicRange,
    dv_profile: Option<i64>,
    dv_bl_compat: Option<i64>,
    dv_el: Option<DolbyVisionLayer>,
    hdr10plus: bool,
) -> String {
    let mut label = dynamic_range_label(range, dv_profile, dv_bl_compat);
    if range == DynamicRange::DolbyVision {
        if let Some(el) = dv_el.filter(|_| dv_profile == Some(7)) {
            label.push(' ');
            label.push_str(el.label());
        }
        if hdr10plus {
            label.push_str(" + HDR10+");
        }
    }
    label
}

impl MediaStream {
    /// Whether it's a lossless track that segments can carry
    /// ([`SegmentFormat::carries_audio`]), which takes megabits where a
    /// lossy one takes hundreds of kilobits.
    pub fn copies_lossless(&self) -> bool {
        self.kind == StreamKind::Audio && matches!(self.codec.as_str(), "flac" | "alac")
    }

    /// What a lossless track ([`MediaStream::copies_lossless`]) whose file
    /// doesn't say its bitrate takes, kbit/s: three fifths of its samples
    /// at 24 bits, about what they compress to.
    pub fn lossless_kbps(&self) -> Option<u32> {
        let channels = self.channels.filter(|c| *c > 0).unwrap_or(2);
        let rate = self.sample_rate.filter(|r| *r > 0).unwrap_or(48_000);
        self.copies_lossless()
            .then(|| u32::try_from(channels.saturating_mul(rate).saturating_mul(24) / 1000 * 3 / 5).unwrap_or(u32::MAX))
    }

    /// Whether it's an audio description: marked so
    /// ([`MediaStream::audio_description`]), or titled so. The title counts
    /// for streams from any source: a file that only names it, a probe from
    /// before the mark was read.
    pub fn is_audio_description(&self) -> bool {
        self.kind == StreamKind::Audio && self.audio_description || self.titled_audio_description()
    }

    /// Whether it's commentary: marked so ([`MediaStream::commentary`]),
    /// or titled so ("Director's Commentary").
    pub fn is_commentary(&self) -> bool {
        self.kind != StreamKind::Video && (self.commentary || self.titled_commentary())
    }

    /// Whether its title names it commentary.
    pub fn titled_commentary(&self) -> bool {
        self.kind != StreamKind::Video && self.title.as_deref().is_some_and(|t| t.to_lowercase().contains("commentary"))
    }

    /// Whether it's for the deaf and hard of hearing: marked so
    /// ([`MediaStream::hearing_impaired`]), or titled so ("English SDH",
    /// "Hearing Impaired"), as most containers have no mark for it.
    pub fn is_hearing_impaired(&self) -> bool {
        self.kind != StreamKind::Video && (self.hearing_impaired || self.titled_hearing_impaired())
    }

    /// Whether its title names it for the hearing impaired: the word `SDH`,
    /// "hearing impaired" (or hyphenated), or "hard of hearing".
    pub fn titled_hearing_impaired(&self) -> bool {
        self.kind != StreamKind::Video && {
            let words = self.title_words();
            words.iter().any(|w| w == "sdh")
                || words.windows(2).any(|w| w == ["hearing", "impaired"])
                || words.windows(3).any(|w| w == ["hard", "of", "hearing"])
        }
    }

    /// Whether its title names it an audio description ("Audio
    /// Description", "Descriptive audio").
    pub fn titled_audio_description(&self) -> bool {
        self.kind == StreamKind::Audio
            && self.title.as_deref().is_some_and(|t| {
                let t = t.to_lowercase();
                t.contains("description") || t.contains("descriptive")
            })
    }

    /// Whether its title has the word "original" ("Original mix"): a
    /// label doesn't say the mark again. Not read as the mark itself
    /// ([`MediaStream::original`]).
    pub fn titled_original(&self) -> bool {
        self.title_words().iter().any(|w| w == "original")
    }

    /// Its title's words, in lower case: split at anything not a letter or
    /// a digit ("English_SDH" is two).
    fn title_words(&self) -> Vec<String> {
        self.title.as_deref().map_or_else(Vec::new, |t| {
            t.to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect()
        })
    }

    /// Whether its title says it's forced ("English (Forced)"): a label
    /// doesn't say the mark again.
    pub fn titled_forced(&self) -> bool {
        self.title.as_deref().is_some_and(|t| t.to_lowercase().contains("forced"))
    }

    /// [`MediaStream::rotation`] from 0 to 359 degrees; 0 when not turned.
    pub fn rotation_degrees(&self) -> i64 {
        self.rotation.unwrap_or(0).rem_euclid(360)
    }

    /// Whether the picture is shown on its side: its width and height swap.
    pub fn shown_sideways(&self) -> bool {
        matches!(self.rotation_degrees(), 90 | 270)
    }

    /// [`MediaStream::sample_aspect_ratio`] as numbers; `None` for square
    /// pixels or a shape not known.
    pub fn sample_aspect(&self) -> Option<(i64, i64)> {
        self.sample_aspect_ratio.as_deref().and_then(sample_aspect)
    }

    pub fn dynamic_range(&self) -> DynamicRange {
        self.dynamic_range.unwrap_or_default()
    }

    /// The video's bits per component: as probed, else for HEVC, the one
    /// codec the start-up tests decode in 10 bits as a key of its own
    /// (`hevc10`): 10 where its profile is `Main 10`, the one HEVC profile
    /// FFmpeg names for a depth, and 10 for HDR with no profile either,
    /// which HDR10, HLG and Dolby Vision are in at least. ffprobe says
    /// neither the pixel format nor the depth of a stream whose decoder it
    /// couldn't open, and 10-bit HEVC taken for 8-bit matches no 10-bit
    /// start-up test. A profile that names no depth stands: `Main` is 8
    /// bits whatever the tags say, `Rext` is 12 bits, or 4:2:2, and a
    /// number alone is a profile ffprobe has no name for.
    pub fn video_bit_depth(&self) -> Option<i64> {
        if self.bit_depth.is_some() || self.codec != "hevc" {
            return self.bit_depth;
        }
        let profile = self.profile.as_deref().unwrap_or_default();
        let hdr = self.dynamic_range().is_hdr()
            || matches!(self.color_transfer.as_deref(), Some("smpte2084" | "arib-std-b67"));
        (profile == "Main 10" || (hdr && profile.is_empty())).then_some(10)
    }

    /// [`decode_key`] of this video, at [`MediaStream::video_bit_depth`].
    pub fn decode_key(&self) -> String {
        decode_key(&self.codec, self.video_bit_depth(), self.pix_fmt.as_deref())
    }

    /// The format's whole name ([`video_range_label`]).
    pub fn dynamic_range_label(&self) -> String {
        video_range_label(
            self.dynamic_range(),
            self.dv_profile,
            self.dv_bl_compat,
            self.dv_el,
            self.hdr10plus == Some(true),
        )
    }

    /// The Dolby Vision profile alone: "Dolby Vision P7", "Dolby Vision
    /// P8.1" (no layer, no HDR10+).
    pub fn dolby_vision_label(&self) -> String {
        dynamic_range_label(self.dynamic_range(), self.dv_profile, self.dv_bl_compat)
    }

    /// Dolby Vision without a backward-compatible base layer (profile 5, or
    /// 7/8 with compatibility id 0): only DV-capable decoders show it correctly.
    pub fn is_dolby_vision_only(&self) -> bool {
        self.dynamic_range() == DynamicRange::DolbyVision
            && (self.dv_profile == Some(5) || self.dv_bl_compat == Some(0))
    }

    /// Whether the picture is HDR10 once its scene-by-scene metadata is left
    /// unread: HDR10 and HDR10+, and Dolby Vision over an HDR10 base layer
    /// (compatibility 1, and 6, profile 7's Blu-ray HDR10).
    pub fn has_hdr10_base(&self) -> bool {
        match self.dynamic_range() {
            DynamicRange::Hdr10 | DynamicRange::Hdr10plus => true,
            DynamicRange::DolbyVision => matches!(self.dv_bl_compat, Some(1 | 6)),
            DynamicRange::Hlg | DynamicRange::Sdr => false,
        }
    }

    /// The Dolby Vision level the stream's size and frame rate need: the
    /// lowest whose pixels a second take them, in Dolby's table (1 for 720p
    /// at 24 fps up to 13 for 8K at 120). `None` without a size or a rate.
    pub fn dv_level_needed(&self) -> Option<i64> {
        const PIXEL_RATES: [(i64, f64); 13] = [
            (1, 1280.0 * 720.0 * 24.0),
            (2, 1280.0 * 720.0 * 30.0),
            (3, 1920.0 * 1080.0 * 24.0),
            (4, 1920.0 * 1080.0 * 30.0),
            (5, 1920.0 * 1080.0 * 60.0),
            (6, 3840.0 * 2160.0 * 24.0),
            (7, 3840.0 * 2160.0 * 30.0),
            (8, 3840.0 * 2160.0 * 48.0),
            (9, 3840.0 * 2160.0 * 60.0),
            (10, 3840.0 * 2160.0 * 120.0),
            (11, 7680.0 * 4320.0 * 30.0),
            (12, 7680.0 * 4320.0 * 60.0),
            (13, 7680.0 * 4320.0 * 120.0),
        ];
        let (w, h, fps) = (self.width?, self.height?, self.frame_rate.filter(|f| *f > 0.0)?);
        // A hair over, for rates rounded up (24.0001).
        let rate = (w * h) as f64 * fps / 1.001;
        PIXEL_RATES.iter().find(|(_, most)| rate <= *most).map(|(level, _)| *level)
    }

    /// The level Dolby Vision is named with: the file's, unless its size
    /// and frame rate need less (a re-encode that says 10 for 4K at 24
    /// fps): a decoder that refuses the level the file says takes the one
    /// the stream needs.
    pub fn dv_level_named(&self) -> Option<i64> {
        match (self.dv_level.filter(|l| *l > 0), self.dv_level_needed()) {
            (Some(said), Some(needed)) => Some(said.min(needed)),
            (said, needed) => said.or(needed),
        }
    }

    pub fn is_text_subtitle(&self) -> bool {
        self.kind == StreamKind::Subtitle && self.text_based.unwrap_or(false)
    }
}

/// Subtitle codecs that are text (can be converted to WebVTT / rendered with libass).
pub fn is_text_subtitle_codec(codec: &str) -> bool {
    matches!(
        codec,
        "subrip"
            | "srt"
            | "ass"
            | "ssa"
            | "webvtt"
            | "mov_text"
            | "text"
            | "microdvd"
            | "subviewer"
            | "subviewer1"
            | "sami"
            | "jacosub"
            | "realtext"
            | "stl"
            | "mpl2"
            | "pjs"
            | "vplayer"
    )
}

// ---------------------------------------------------------------------------
// Capabilities, limits, status
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum HwAccel {
    #[default]
    Auto,
    None,
    Nvenc,
    Qsv,
    Amf,
    Vaapi,
    Videotoolbox,
    /// Vulkan Video (`h264_vulkan`), used for fully-GPU tone mapping pipelines.
    Vulkan,
    /// Rockchip's video engines (RK3588, RK3568 and the like): MPP's
    /// decoders and encoders (`h264_rkmpp`), RGA's scaler (`scale_rkrga`).
    Rkmpp,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Tonemapper {
    /// GPU (Vulkan) via libplacebo. Handles Dolby Vision profile 5 reshaping.
    Libplacebo,
    /// GPU via OpenCL (`tonemap_opencl`).
    Opencl,
    /// The CPU's: zimg (`zscale` + `tonemap`), or `tonemapx` and
    /// `tonemap_lut` in its place where FFmpeg has them
    /// ([`Capabilities::tonemapx`], [`Capabilities::tonemap_lut`]). A job's
    /// [`VideoPlan::tonemap`] says which: this one there is zimg.
    Zscale,
    /// The CPU's via `tonemapx` (Pley's FFmpeg, jellyfin-ffmpeg): the
    /// transcoder's choice, never one to ask for; a job's
    /// [`VideoPlan::tonemap`] says it.
    Tonemapx,
    /// The CPU's via `tonemap_lut` (Pley's FFmpeg), as [`Tonemapper::Tonemapx`].
    #[serde(rename = "tonemap_lut")]
    TonemapLut,
    /// Intel's GPU via Quick Sync's scaler (`vpp_qsv`), in place of
    /// libplacebo where the GPU falls behind: the transcoder's choice, never
    /// one to ask for; a job's [`VideoPlan::tonemap`] says it.
    #[serde(rename = "vpp_qsv")]
    QuickSync,
    /// NVIDIA's GPU via CUDA (`tonemap_cuda`, Pley's FFmpeg), between its
    /// decoder and NVENC without the frames leaving it, in place of OpenCL
    /// and the CPU: the transcoder's choice, never one to ask for; a job's
    /// [`VideoPlan::tonemap`] says it.
    #[serde(rename = "tonemap_cuda")]
    Cuda,
    /// The Mac's GPU via Metal (`tonemap_videotoolbox`, Pley's FFmpeg),
    /// between VideoToolbox's decoder and its encoder, as [`Tonemapper::Cuda`]
    /// is on NVIDIA's.
    #[serde(rename = "tonemap_videotoolbox")]
    Videotoolbox,
}

impl Tonemapper {
    pub fn as_str(self) -> &'static str {
        match self {
            Tonemapper::Libplacebo => "libplacebo",
            Tonemapper::Opencl => "opencl",
            Tonemapper::Zscale => "zscale",
            Tonemapper::Tonemapx => "tonemapx",
            Tonemapper::TonemapLut => "tonemap_lut",
            Tonemapper::QuickSync => "vpp_qsv",
            Tonemapper::Cuda => "tonemap_cuda",
            Tonemapper::Videotoolbox => "tonemap_videotoolbox",
        }
    }
}

/// How much of libplacebo's work a tone mapped transcode does: all of it
/// where the GPU has the speed, less where it would fall behind the player
/// (see [`Capabilities::tonemap_speed`]). Ordered from the fastest.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TonemapQuality {
    /// Balanced, with colors outside BT.709 clipped rather than mapped,
    /// no dithering and a bilinear downscaler, which samples the source
    /// directly where the output is at least half its size.
    Fast,
    /// libplacebo's defaults but its two costliest steps: no contrast
    /// recovery, and the chroma upscaled bilinearly.
    Balanced,
    /// libplacebo's defaults.
    #[default]
    High,
}

impl TonemapQuality {
    pub fn as_str(self) -> &'static str {
        match self {
            TonemapQuality::Fast => "fast",
            TonemapQuality::Balanced => "balanced",
            TonemapQuality::High => "high",
        }
    }
}

/// Frames a second one FFmpeg process tone maps from 4K HDR10 to 4K SDR
/// with libplacebo at each [`TonemapQuality`], measured on synthetic
/// frames when the transcoder detects FFmpeg.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct TonemapSpeed {
    pub high: f64,
    pub balanced: f64,
    pub fast: f64,
}

impl TonemapSpeed {
    pub fn at(&self, quality: TonemapQuality) -> f64 {
        match quality {
            TonemapQuality::Fast => self.fast,
            TonemapQuality::Balanced => self.balanced,
            TonemapQuality::High => self.high,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TonemapMode {
    #[default]
    Auto,
    Libplacebo,
    Opencl,
    Zscale,
    None,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    #[default]
    H264,
    Hevc,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EncoderInfo {
    /// FFmpeg encoder name, e.g. `h264_nvenc`.
    pub name: String,
    pub codec: VideoCodec,
    pub hardware: bool,
    pub accel: HwAccel,
    /// An HEVC encoder that passed a 10-bit (Main 10) test encode too: what
    /// transcodes that keep HDR need.
    pub main10: bool,
    /// Quick Sync's encoder passed its test encodes in low-power mode
    /// (Intel's fixed-function encoder, VDEnc), Main 10 too for HEVC: jobs
    /// then encode that way, which leaves the GPU's shader cores to tone
    /// mapping and runs faster at the same picture quality.
    pub low_power: bool,
    /// The sizes it encodes frames within, width by height, where its
    /// start-up test found it stops short of what jobs make: Rockchip's
    /// encoders on RK3568 stop at 1080p, `[[1920, 1080], [1080, 1920]]`
    /// where it encodes portrait frames too. Empty: as large as jobs make
    /// (#306).
    pub max_sizes: Vec<(u32, u32)>,
    /// How many frames a hardware encoder shows a keyframe after it decodes
    /// it, with the options jobs give it: measured at start-up, as its
    /// driver decides on B-frames. `None` where that failed, and for the
    /// software encoders, whose delay the transcoder knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reorder_frames: Option<u8>,
}

impl EncoderInfo {
    /// Whether it encodes `width`×`height` frames: within one of its
    /// [`EncoderInfo::max_sizes`], when it has any.
    pub fn fits(&self, width: i64, height: i64) -> bool {
        self.max_sizes.is_empty()
            || self.max_sizes.iter().any(|&(w, h)| width <= i64::from(w) && height <= i64::from(h))
    }

    /// Its [`EncoderInfo::max_sizes`], for saying so: `1920×1080 or
    /// 1080×1920`; `None` when it has no limit.
    pub fn sizes(&self) -> Option<String> {
        let said: Vec<String> = self.max_sizes.iter().map(|(w, h)| format!("{w}×{h}")).collect();
        (!said.is_empty()).then(|| said.join(" or "))
    }
}

/// A hardware pipeline that keeps frames in GPU memory from decode to encode.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GpuPipeline {
    pub accel: HwAccel,
    /// Input codec keys ([`decode_key`]): `h264`, `hevc`, `hevc10`,
    /// `hevc10-yuv422p10le`, `av1`, `vp9`, `mpeg2video`.
    pub codecs: Vec<String>,
    /// Those whose frames stay on the GPU in 10 bits too, into its HEVC
    /// Main 10 encoder: transcodes that keep HDR. Quick Sync's only.
    pub main10: Vec<String>,
    /// Those whose frames its scaler brings to memory in 10 bits (P010),
    /// for the tone mapper: 8-bit ones too, for HDR stored in 8 bits.
    /// Rockchip's only, whose encoders take 8 bits: RGA3 (RK3588) makes
    /// P010, RGA2 (RK3568 and older) doesn't.
    pub p010: Vec<String>,
    /// Those whose frames its scaler brings to memory (NV12), for the
    /// CPU's filters and encoders, the chip's encoder among them, whether
    /// or not they also go straight into its encoder (`codecs`). Rockchip's
    /// only.
    pub to_memory: Vec<String>,
}

/// A sample aspect ratio as FFmpeg writes it (`64:45`, or `64/45`), where
/// the pixels aren't square: `None` for `1:1`, and for `0:1` and others
/// that say nothing.
pub fn sample_aspect(text: &str) -> Option<(i64, i64)> {
    let (num, den) = text.split_once([':', '/'])?;
    let (num, den): (i64, i64) = (num.trim().parse().ok()?, den.trim().parse().ok()?);
    (num > 0 && den > 0 && num != den && num <= 65_535 && den <= 65_535).then_some((num, den))
}

/// Codec key used for hardware decode capability checks: `hevc10` for
/// 10-bit HEVC; the depth for video deeper than 10 bits (`hevc-12`); and the
/// pixel format after the key for video that isn't 4:2:0 (`h264-yuv422p`).
/// A pipeline tested on 8- and 10-bit 4:2:0 clips isn't used for the others
/// (Intel's decoders can't decode 4:2:2 H.264): the start-up tests try one
/// of them, 10-bit 4:2:2 HEVC (`hevc10-yuv422p10le`), and the rest match no
/// pipeline.
pub fn decode_key(codec: &str, bit_depth: Option<i64>, pix_fmt: Option<&str>) -> String {
    let key = match (codec, bit_depth.unwrap_or(8)) {
        (c, d) if d > 10 => format!("{c}-{d}"),
        ("hevc", d) if d > 8 => "hevc10".into(),
        ("h264", d) if d > 8 => "h264-10".into(),
        ("vp9", d) if d > 8 => "vp9-10".into(),
        (c, _) => c.to_owned(),
    };
    match pix_fmt {
        Some(format) if !is_420(format) => format!("{key}-{format}"),
        _ => key,
    }
}

/// Whether FFmpeg's pixel format halves chroma both ways (4:2:0), as all
/// but one of the start-up tests' clips do.
fn is_420(pix_fmt: &str) -> bool {
    ["yuv420", "yuvj420", "yuva420", "nv12", "nv21", "p010", "p012", "p016"].iter().any(|f| pix_fmt.starts_with(f))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Capabilities {
    pub ffmpeg_available: bool,
    pub ffprobe_available: bool,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
    pub ffmpeg_version: Option<String>,
    /// Video encoders that passed a test encode, best first.
    pub encoders: Vec<EncoderInfo>,
    /// Decoding hwaccels reported by `ffmpeg -hwaccels`.
    pub hwaccels: Vec<String>,
    /// Working tone mappers, best first.
    pub tonemappers: Vec<Tonemapper>,
    /// Dolby Vision profile 5 can be rendered correctly: by libplacebo,
    /// OpenCL with BT.2390's curve, or Pley's FFmpeg's `tonemapx` on the CPU.
    pub dolby_vision: bool,
    /// Codecs the GPU decodes straight into Vulkan memory, enabling a
    /// zero-copy decode → libplacebo tone mapping pipeline.
    pub vulkan_decode: Vec<String>,
    /// `h264_vulkan` encodes libplacebo output without leaving the GPU.
    pub vulkan_encode: bool,
    /// Zero-copy decode → scale → encode pipelines that passed a self-test,
    /// with the input codecs each one handles.
    pub gpu_pipelines: Vec<GpuPipeline>,
    /// Quick Sync's scaler tone maps HDR10 that its decoder decoded to SDR
    /// ([`Tonemapper::QuickSync`]). A start-up test.
    pub qsv_tonemap: bool,
    /// Quick Sync lays picture subtitles on frames its decoder decoded, on
    /// Windows. A start-up test.
    pub qsv_overlay: bool,
    /// CUDA tone maps HDR to SDR between NVIDIA's decoder and NVENC
    /// ([`Tonemapper::Cuda`]). A start-up test.
    pub cuda_tonemap: bool,
    /// CUDA lays picture subtitles on NVIDIA's frames (`overlay_cuda`). A
    /// start-up test.
    pub cuda_overlay: bool,
    /// CUDA draws text subtitles on NVIDIA's frames itself
    /// (`subtitles_cuda`, Pley's FFmpeg). A start-up test.
    pub cuda_subtitles: bool,
    /// Metal tone maps HDR to SDR between VideoToolbox's decoder and its
    /// encoder ([`Tonemapper::Videotoolbox`]). A start-up test.
    pub vt_tonemap: bool,
    /// Metal lays picture subtitles on VideoToolbox's frames
    /// (`overlay_videotoolbox`). A start-up test.
    pub vt_overlay: bool,
    /// libass draws text subtitles on VideoToolbox's frames in their own
    /// memory, which the CPU shares with the GPU (`subtitles_videotoolbox`,
    /// Pley's FFmpeg). A start-up test.
    pub vt_subtitles: bool,
    /// OpenCL tone maps Dolby Vision by its own metadata between FFmpeg's
    /// decoder on Direct3D 11 and Quick Sync's encoder, the frames never
    /// copied (Windows, with Pley's FFmpeg or jellyfin-ffmpeg): where Dolby
    /// Vision goes when libplacebo can't keep up. A start-up test, on a clip
    /// that carries the metadata.
    pub qsv_opencl_dovi: bool,
    /// The same for HDR10 and HDR10+, by HDR10's static metadata, with
    /// HDR10's own curve (BT.2390 on ICtCp's intensity): where HDR10 goes
    /// from the start, and HDR10+ when libplacebo can't keep up. A start-up
    /// test of its own, so that one failing leaves the other.
    pub qsv_opencl_hdr10: bool,
    /// Rockchip's decoder reads Dolby Vision's metadata in 10-bit HEVC, as
    /// FFmpeg's own decoder does, and RGA brings it to memory with every
    /// frame: for OpenCL's tone mapper, which reads it. A start-up test, on
    /// a clip that carries the metadata.
    pub rkmpp_dovi: bool,
    /// RGA turns Rockchip's decoded frames as it scales them, a picture
    /// shown turned (a phone's portrait video) staying on the chip.
    /// Start-up tests, by each of the three turns, in 8 bits and in 10
    /// where RGA makes P010.
    pub rga_turns: bool,
    /// Tone mappers whose frames reach a VAAPI encoder (Linux): libplacebo
    /// on a Vulkan device and OpenCL on a device made from the VAAPI one,
    /// the frames uploaded back to it. A start-up test; zimg always does.
    pub vaapi_tonemappers: Vec<Tonemapper>,
    /// [`Capabilities::vulkan_decode`] on the Vulkan device made from the
    /// VAAPI one, through libplacebo to a VAAPI encoder.
    pub vaapi_vulkan_decode: Vec<String>,
    pub subtitle_burn_image: bool,
    pub subtitle_burn_text: bool,
    /// `-readrate`/`-readrate_initial_burst` are supported (transcode throttling).
    pub readrate: bool,
    /// `-readrate_catchup` is supported: a throttled read that fell behind
    /// (a slow disk or share) catches up faster than real time.
    pub readrate_catchup: bool,
    /// The `noise` bitstream filter takes a `drop` expression (FFmpeg 5.1):
    /// a process restarted partway through cuts the sound it copies, read
    /// apart from the video, with it. Without it, copied sound is read
    /// with the video.
    pub noise_drop: bool,
    /// FFmpeg's `chromaprint` muxer is available: audio fingerprints for
    /// intro and credits detection (`POST /v1/fingerprint`).
    pub chromaprint: bool,
    /// Transcodes of HDR video can keep it, as HEVC Main 10 in HDR10 or HLG
    /// ([`VideoRequest::dynamic_range`]): a 10-bit HEVC encoder works.
    pub hdr_transcode: bool,
    /// libplacebo's speed on this computer's GPU, which sets each tone
    /// mapped transcode's [`TonemapQuality`]. Absent without libplacebo on
    /// a GPU.
    pub tonemap_speed: Option<TonemapSpeed>,
    /// libplacebo runs on a CPU's Vulkan (Mesa's llvmpipe), where no GPU
    /// is: it tone maps at [`TonemapQuality::Fast`] there, which is several
    /// times faster than `High` and looks almost the same.
    pub placebo_software: bool,
    /// libplacebo takes `shader_cache` (FFmpeg 8 and later): compiled
    /// shaders are kept on disk, so tone mapping starts sooner.
    pub placebo_shader_cache: bool,
    /// libplacebo takes `fallback_peak` (Pley's FFmpeg): HDR10 without its
    /// metadata is tone mapped from that peak rather than PQ's 10000 cd/m².
    pub placebo_fallback_peak: bool,
    /// `tonemap_opencl` has BT.2390's curve (jellyfin-ffmpeg's and Pley's
    /// FFmpeg): it then tone maps by the stream's own metadata and applies
    /// Dolby Vision's reshaping, and is given that curve.
    pub opencl_bt2390: bool,
    /// `tonemapx` tone maps on the CPU (Pley's FFmpeg, jellyfin-ffmpeg):
    /// BT.2390 in place of zimg's chain for HDR10 and Dolby Vision, at
    /// about half the CPU time in 4K. A start-up test.
    pub tonemapx: bool,
    /// `tonemap_lut` tone maps on the CPU (Pley's FFmpeg): libplacebo's
    /// picture from a table, the one the Mac's GPU reads. In place of zimg's
    /// chain and `tonemapx`; only where that GPU tone maps
    /// ([`Capabilities::vt_tonemap`]). A start-up test.
    pub tonemap_lut: bool,
    /// AMF encoders get frames FFmpeg uploaded to the AMD GPU (Direct3D 11)
    /// rather than frames in system memory, which AMF copies over itself
    /// several times slower (Windows).
    pub amf_upload: bool,
    /// FFmpeg has RGA's scaler (`scale_rkrga`), which Rockchip's decoder
    /// sends every frame through: without it, MPP decodes nothing.
    pub scale_rkrga: bool,
    /// FFmpeg has the `h264_metadata` bitstream filter, which writes the
    /// color primaries `h264_amf` leaves unsaid, and the sample aspect ratio
    /// `h264_rkmpp` does (where that encoder works, only if the filter
    /// rewrote its stream in a start-up test).
    pub h264_metadata: bool,
    /// FFmpeg has the `hevc_metadata` bitstream filter, which writes the
    /// sample aspect ratio `hevc_rkmpp` leaves unsaid (where that encoder
    /// works, only if the filter rewrote its stream in a start-up test).
    pub hevc_metadata: bool,
    /// Rockchip's video engines are here, but their library (MPP) can't
    /// read the device tree it tells the chip by: a container that hides it
    /// (Docker, without `systempaths=unconfined`), or one whose AppArmor
    /// profile refuses reading it (Docker's, without `apparmor=unconfined`).
    /// MPP then takes the chip for one with H.264 and none of HEVC, VP9 or
    /// AV1: said where `hevc_rkmpp` failed its test.
    pub rockchip_chip_unknown: bool,
    /// Where [`Capabilities::rockchip_chip_unknown`], what hides the device
    /// tree from MPP, as found at the transcoder's start: each has its own
    /// fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rockchip_chip_hidden: Option<ChipHidden>,
    /// The version of the seek previews this transcoder makes
    /// ([`TrickplayInfo::version`]).
    pub trickplay_version: u32,
    /// Seek-preview sets it makes at once (`POST /v1/trickplay`): a client
    /// sends no more, and further requests wait their turn. Files on one drive
    /// have half of them, rounded up, and both of two. A set's time
    /// limit grows with its file, and a set paused through a long transcode
    /// keeps its work.
    pub trickplay_runs: u32,
    /// The version of what `POST /v1/probe` reads: a transcoder that reads
    /// more of a file (HDR10+ in the frames, Dolby Vision's layers) has a
    /// higher one, and the server probes again what an older one probed.
    pub probe_version: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Limits {
    pub max_jobs: u32,
    pub max_hw_jobs: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TranscoderInfo {
    pub name: String,
    pub version: String,
    /// The commit the program was built from, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub api_version: u32,
    /// SPDX license of the transcoder program (Bosh's: `AGPL-3.0-only`).
    pub license: String,
    /// Where its source code can be obtained, if it is offered (Bosh's
    /// transcoder: its repository).
    pub source: Option<String>,
    pub started_at_ms: i64,
    pub capabilities: Capabilities,
    pub limits: Limits,
    /// Whether jobs' segments can be kept in memory
    /// ([`TranscodeOptions::in_memory`]).
    pub memory: MemoryInfo,
}

/// Where a transcoder can keep jobs' segments in memory: a folder in RAM
/// (`/dev/shm` on Linux), with room to spare.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryInfo {
    pub available: bool,
    /// Why not, when not ("works on Linux only").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The folder in RAM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The most segments take there, in bytes: past it, jobs' segments go
    /// to disk.
    #[serde(default)]
    pub budget_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Counters {
    pub jobs_created: u64,
    pub jobs_failed: u64,
    pub processes_started: u64,
    pub process_failures: u64,
    pub segments_produced: u64,
    pub segments_served: u64,
    pub bytes_served: u64,
    pub probes: u64,
    pub probe_failures: u64,
    pub probe_ms_total: u64,
    pub thumbnails: u64,
    pub subtitle_extractions: u64,
    pub keyframe_scans: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TranscoderStatus {
    pub version: String,
    pub uptime_secs: u64,
    pub ffmpeg_version: Option<String>,
    pub max_jobs: u32,
    pub running_processes: u32,
    pub hw_processes: u32,
    pub max_hw_jobs: u32,
    pub work_dir_bytes: u64,
    /// Segments kept in memory now ([`TranscodeOptions::in_memory`]).
    #[serde(default)]
    pub memory_bytes: u64,
    /// Background FFmpeg runs (seek previews, fingerprints, keyframe scans)
    /// paused while a playback starts.
    pub background_paused: u32,
    /// Seek-preview sets being made now, paused ones included.
    pub trickplay_running: u32,
    /// How busy its computer's processors are and the memory it has, where
    /// it can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<Load>,
    pub counters: Counters,
    pub jobs: Vec<JobStatus>,
    /// Live channels being made ([`Capabilities::live`]).
    #[serde(default)]
    pub live: Vec<LiveStatus>,
}

/// What a transcoder's computer has to spare ([`TranscoderStatus::load`]).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Load {
    /// The cores it may use: the processors it may run on, or its control
    /// group's CPU limit (a container's `--cpus`) where that is lower.
    pub cores: f64,
    /// The share of those cores' time that went to any work lately (about
    /// 10 s), 0 to 1. Absent before it has looked twice, and where it can't
    /// tell (macOS).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy: Option<f64>,
    /// The cores other programs' work took lately (not its own, nor its
    /// FFmpeg processes').
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreign: Option<f64>,
    /// Memory it can still take without swapping, in bytes: what the
    /// computer has available, or what its control group's memory limit
    /// leaves, whichever is less.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_available: Option<u64>,
}

// ---------------------------------------------------------------------------
// Live channels (IPTV)
// ---------------------------------------------------------------------------

/// A live channel to make (`POST /v1/live`). Its MPEG-TS comes as the body
/// of `PUT /v1/live/{id}/input`, as the channel sends it; players read
/// `index.m3u8`, a sliding window of segments, and its segments. Every player
/// of a channel reads the same stream, so it is made for all of them: H.264
/// and AAC stereo, the video copied when it is H.264 already (and not
/// interlaced, when `deinterlace`), the audio when it is AAC.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveRequest {
    /// The channel's name, for status pages.
    #[serde(default)]
    pub label: Option<String>,
    /// Who watches it, for status pages.
    #[serde(default)]
    pub owner: Option<String>,
    /// Transcode interlaced video into progressive (double rate where a
    /// hardware encoder makes it), rather than copy it as it is.
    #[serde(default = "default_true")]
    pub deinterlace: bool,
    /// Transcode the video even when it could be copied.
    #[serde(default)]
    pub force_transcode: bool,
    /// The most lines a transcode makes (default: as many as the channel's).
    #[serde(default)]
    pub max_height: Option<u32>,
    /// A transcode's video bitrate cap, kbit/s (default chosen from its size).
    #[serde(default)]
    pub max_bitrate_kbps: Option<u32>,
    #[serde(default)]
    pub hwaccel: HwAccel,
    /// How much is kept behind the live edge for pausing and going back,
    /// in seconds (default 300; at least 30).
    #[serde(default)]
    pub window_seconds: Option<u32>,
}

impl Default for LiveRequest {
    fn default() -> Self {
        Self {
            label: None,
            owner: None,
            deinterlace: true,
            force_transcode: false,
            max_height: None,
            max_bitrate_kbps: None,
            hwaccel: HwAccel::Auto,
            window_seconds: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveCreated {
    pub id: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveState {
    /// No input yet, or not enough of it to tell what it is.
    #[default]
    Waiting,
    /// FFmpeg is making segments.
    Running,
    /// The input ended or the job was stopped.
    Ended,
    /// FFmpeg failed, or the input isn't a stream it reads ([`LiveStatus::error`]).
    Failed,
}

/// What a live channel's input carries and what is made of it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LivePlan {
    /// The input's video codec (`h264`, `mpeg2video`, `hevc`…).
    #[serde(default)]
    pub video_codec: Option<String>,
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    #[serde(default)]
    pub frame_rate: Option<f64>,
    #[serde(default)]
    pub interlaced: bool,
    /// The input's audio codec (`aac`, `mp2`, `ac3`…).
    #[serde(default)]
    pub audio_codec: Option<String>,
    #[serde(default)]
    pub audio_channels: Option<i64>,
    /// `copy`, or the encoder transcoding it (`h264_nvenc`, `libx264`…).
    pub video: String,
    /// `copy` or `aac`.
    pub audio: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LiveStatus {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    pub state: LiveState,
    #[serde(default)]
    pub plan: Option<LivePlan>,
    #[serde(default)]
    pub error: Option<String>,
    /// The code of what it failed with, as an error answer gives it
    /// (`busy`…): for one whose input's answer was lost.
    #[serde(default)]
    pub error_code: Option<String>,
    pub created_at_ms: i64,
    /// Bytes of input received so far.
    pub bytes_in: u64,
    /// Segments made so far.
    pub segments: u64,
    /// How far behind real time the newest segment came out, ms: what the
    /// input or the transcode lags (0 while it keeps up).
    #[serde(default)]
    pub lag_ms: i64,
}

// ---------------------------------------------------------------------------
// Jobs (HLS sessions)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum VideoMode {
    /// Stream copy (remux). Falls back to `Transcode` when the stream cannot be
    /// segmented on keyframes yet; the effective mode is reported in the plan.
    Copy,
    #[default]
    Transcode,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum AudioMode {
    Copy,
    #[default]
    Transcode,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct VideoRequest {
    /// Video stream to use (default: first video stream).
    #[serde(default)]
    pub stream_index: Option<i64>,
    #[serde(default)]
    pub mode: VideoMode,
    #[serde(default)]
    pub codec: VideoCodec,
    #[serde(default)]
    pub max_width: Option<u32>,
    #[serde(default)]
    pub max_height: Option<u32>,
    /// The video bitrate a transcode aims for and keeps under, in kbit/s
    /// (default: its size's, [`default_video_kbps`]).
    #[serde(default)]
    pub max_bitrate_kbps: Option<u32>,
    /// What a remux does with Dolby Vision (ignored when transcoding, and
    /// for other streams).
    #[serde(default)]
    pub dolby_vision: DolbyVisionMode,
    /// A remux leaves out the HDR10+ metadata (SMPTE ST 2094-40 SEI
    /// messages) of an HEVC stream, for Dolby Vision decoders that fail on
    /// streams carrying both (androidx/media#1895).
    #[serde(default)]
    pub strip_hdr10plus: bool,
    /// The dynamic range a transcode of HDR video is made in (ignored for
    /// SDR video and remuxes). HDR10 and HLG need `codec` HEVC: the
    /// transcode is then HEVC Main 10 with the HDR10 metadata of the source
    /// kept (Dolby Vision's left out); video in the other HDR format is
    /// converted with libplacebo (HLG or Dolby Vision profile 5 to HDR10, say).
    /// Where that can't be done (no 10-bit HEVC encoder, no libplacebo for a
    /// conversion, subtitles drawn onto the video) it is tone-mapped to SDR,
    /// with a warning.
    #[serde(default)]
    pub dynamic_range: OutputRange,
}

/// A lower rendition of a job's video ([`JobRequest::variants`]): the video
/// as [`VideoRequest`] asks, made no bigger and with no more bits than this.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct VariantRequest {
    #[serde(default)]
    pub max_width: Option<u32>,
    #[serde(default)]
    pub max_height: Option<u32>,
    /// The video bitrate it aims for and keeps under, in kbit/s (default:
    /// its size's, [`default_video_kbps`]).
    #[serde(default)]
    pub max_bitrate_kbps: Option<u32>,
}

/// The video bitrate a transcode aims for at a size when none is asked
/// for, in kbit/s: by its lines counted as a 16:9 picture's, so a 1920×800
/// film gets 1080p's.
pub fn default_video_kbps(width: i64, height: i64) -> u32 {
    match height.max(width * 9 / 16) {
        h if h >= 2000 => 20_000,
        h if h >= 1400 => 12_000,
        h if h >= 1000 => 8_000,
        h if h >= 700 => 4_000,
        h if h >= 500 => 2_000,
        h if h >= 400 => 1_200,
        _ => 700,
    }
}

/// Why Rockchip's MPP can't read the device tree it tells the chip by
/// ([`Capabilities::rockchip_chip_hidden`]).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChipHidden {
    /// The file is missing or empty, as where Docker hides `/sys/firmware`
    /// (without `systempaths=unconfined`). That also hides whether a
    /// security module would refuse it.
    Masked,
    /// The file is there and AppArmor refuses reading it, as its profile
    /// for Docker does (`deny /sys/firmware/** rwklx`).
    Apparmor,
    /// The file is there and SELinux refuses reading it: the container's
    /// label doesn't reach it.
    Selinux,
}

/// The dynamic range of a transcode of HDR video.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum OutputRange {
    /// Tone-mapped to SDR: what every player shows.
    #[default]
    Sdr,
    /// PQ, BT.2020 (HDR10 static metadata kept when the source has it).
    Hdr10,
    /// Hybrid log-gamma, BT.2020.
    Hlg,
}

impl OutputRange {
    /// The range as [`DynamicRange`] names it.
    pub fn dynamic_range(self) -> DynamicRange {
        match self {
            OutputRange::Sdr => DynamicRange::Sdr,
            OutputRange::Hdr10 => DynamicRange::Hdr10,
            OutputRange::Hlg => DynamicRange::Hlg,
        }
    }
}

/// What a remux does with a Dolby Vision stream. Whatever it is, the
/// stream's Dolby Vision metadata (RPU) stays in the MPEG-TS segments,
/// which can't say what they carry: the master playlist's `CODECS` does.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DolbyVisionMode {
    /// Copied as it is and not named: the base layer's codec only
    /// (`hvc1…`), what a player without Dolby Vision decodes.
    #[default]
    Copy,
    /// Copied as it is and named (`dvh1.05.06`; `hvc1…` with
    /// `SUPPLEMENTAL-CODECS="dvh1.08.06/db1p"` for profile 8): for players
    /// that decode the profile.
    Signal,
    /// Profile 7 made profile 8.1 and named so: the enhancement layer left
    /// out and the RPU rewritten (`dovi_tool`'s mode 2). Other profiles are
    /// signaled as they are.
    To81,
}

/// How a job's warning that it tone maps HDR to SDR ends ([`JobCreated::warnings`]):
/// what said so before [`VideoPlan::dynamic_range_out`].
pub const TONE_MAPPED: &str = "is tone-mapped to SDR";

/// How a job's warning starts that says why the CPU decodes for a GPU's
/// encoder ([`JobCreated::warnings`]): how the job runs, never why its
/// video must be converted.
pub const CPU_DECODING_WARNING: &str = "decoding on the CPU: ";

/// The codec converted audio is encoded to.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    /// AAC-LC: every player decodes it.
    #[default]
    Aac,
    /// Dolby Digital, up to 5.1 at 640 kbit/s.
    Ac3,
    /// Dolby Digital Plus (E-AC-3), for players that decode it or pass it
    /// through to a receiver.
    Eac3,
}

impl AudioCodec {
    /// FFmpeg's name for the codec (and its encoder).
    pub fn as_str(self) -> &'static str {
        match self {
            AudioCodec::Aac => "aac",
            AudioCodec::Ac3 => "ac3",
            AudioCodec::Eac3 => "eac3",
        }
    }

    /// The codec as people know it.
    pub fn display_name(self) -> &'static str {
        codec_display_name(self.as_str())
    }

    /// The bitrate it's made at with `channels` unless another is asked
    /// for, kbit/s: 192 for stereo, 64 per channel for more AAC, 640 for
    /// AC-3 and E-AC-3 above stereo.
    pub fn default_kbps(self, channels: u32) -> u32 {
        match self {
            _ if channels <= 2 => 192,
            AudioCodec::Aac => 64 * channels,
            AudioCodec::Ac3 | AudioCodec::Eac3 => 640,
        }
    }

    /// The most channels it's made with: AC-3 and E-AC-3 (as Dolby makes
    /// them, and FFmpeg's encoders) stop at 5.1; AAC goes to 7.1.
    fn most_channels(self) -> u32 {
        if self == AudioCodec::Aac { 8 } else { 6 }
    }
}

impl AudioRequest {
    /// The channels and bitrate (kbit/s) the transcoder converts a track of
    /// `source_channels` to as asked: never more channels than the source
    /// has or the codec takes; the bitrate asked for, else the codec's own
    /// for those channels, 64 to 640. The server budgets a stream's sound
    /// by it.
    pub fn made(&self, source_channels: u32) -> (u32, u32) {
        let channels = self.channels.unwrap_or(2).clamp(1, self.codec.most_channels()).min(source_channels.max(1));
        let kbps = self.bitrate_kbps.unwrap_or(self.codec.default_kbps(channels)).clamp(64, 640);
        (channels, kbps)
    }
}

/// A codec as people know it, from FFmpeg's name; another as FFmpeg names
/// it. The one table the server's messages and the transcoder's warnings
/// take these names from (the web client's, translated, is its own); a
/// warning's source codec stays FFmpeg's, as FFmpeg's log names it.
pub fn codec_display_name(codec: &str) -> &str {
    match codec {
        "h264" => "H.264",
        "hevc" => "HEVC",
        "av1" => "AV1",
        "vp9" => "VP9",
        "mpeg2video" => "MPEG-2",
        "aac" => "AAC",
        "aac_latm" => "AAC-LATM",
        "mp2" => "MP2",
        "mp3" => "MP3",
        "ac3" => "AC-3",
        "eac3" => "E-AC-3",
        "truehd" => "TrueHD",
        "dts" => "DTS",
        "flac" => "FLAC",
        "alac" => "ALAC",
        "opus" => "Opus",
        other => other,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioRequest {
    /// Audio stream to use (default: the default audio stream).
    #[serde(default)]
    pub stream_index: Option<i64>,
    #[serde(default)]
    pub mode: AudioMode,
    /// Codec when transcoding (default AAC).
    #[serde(default)]
    pub codec: AudioCodec,
    /// Output channels when transcoding (default 2), never more than the
    /// source has.
    #[serde(default)]
    pub channels: Option<u32>,
    /// Default: 192 kbit/s for stereo AAC, 64 per channel for more; 640 for
    /// AC-3 and E-AC-3 above stereo.
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
    /// The sample rate when transcoding, in Hz: 8 000 to 96 000 for AAC;
    /// 32 000, 44 100 or 48 000 for AC-3 and E-AC-3; another is as none
    /// (default: the source's where it's 44.1 or 48 kHz, else 48 kHz).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SubtitleBurnRequest {
    /// Embedded subtitle stream to burn in.
    #[serde(default)]
    pub stream_index: Option<i64>,
    /// Sidecar subtitle file (`.srt`, `.ass`, `.sup`, …) to burn in instead.
    #[serde(default)]
    pub external_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranscodeOptions {
    #[serde(default)]
    pub hwaccel: HwAccel,
    #[serde(default = "default_true")]
    pub hardware_decoding: bool,
    #[serde(default)]
    pub tonemap: TonemapMode,
    /// x264 preset for software encodes (`veryfast` by default), or `auto`:
    /// chosen by the transcoder from its load and how far ahead of the player
    /// it is, and changed as they change.
    #[serde(default)]
    pub preset: Option<String>,
    /// Hold ffmpeg to real time once a buffer has been built.
    #[serde(default = "default_true")]
    pub throttle: bool,
    /// Keep the segments in memory when the transcoder can
    /// ([`TranscoderInfo::memory`]) and has room, else on disk. Throttled
    /// jobs only: their lead on the player is bounded.
    #[serde(default = "default_true")]
    pub in_memory: bool,
}

impl Default for TranscodeOptions {
    fn default() -> Self {
        Self {
            hwaccel: HwAccel::Auto,
            hardware_decoding: true,
            tonemap: TonemapMode::Auto,
            preset: None,
            throttle: true,
            in_memory: true,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct JobRequest {
    /// Absolute path of the input file, as seen by the transcoder, or an
    /// `http://` address ([`Capabilities::remote_inputs`]).
    pub input: String,
    /// Media information the caller already has (skips a probe). Ignored when it
    /// does not contain a duration.
    #[serde(default)]
    pub media: Option<MediaInfo>,
    /// Human readable label for status pages, e.g. `"The Matrix (1999)"`.
    #[serde(default)]
    pub label: Option<String>,
    /// Who the job is for (username), for status pages.
    #[serde(default)]
    pub owner: Option<String>,
    /// `None` = drop video (audio-only output).
    #[serde(default)]
    pub video: Option<VideoRequest>,
    /// `None` = drop audio.
    #[serde(default)]
    pub audio: Option<AudioRequest>,
    #[serde(default)]
    pub subtitle: Option<SubtitleBurnRequest>,
    /// Target segment length (default 4 s).
    #[serde(default)]
    pub segment_seconds: Option<f64>,
    /// Start transcoding at this position right away (playback start / resume).
    #[serde(default)]
    pub start_ms: Option<i64>,
    /// Made without starting: its first process starts at the first
    /// segment asked for, not at `start_ms` (or 0) right away. For a stream
    /// the player may reach later, or never (a copy's later part).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deferred: bool,
    #[serde(default)]
    pub options: TranscodeOptions,
    /// What a conversion's file is (`POST /v1/conversions` only): Matroska
    /// when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<FileContainer>,
    /// Lower renditions of the video, for a player that moves between them
    /// by itself as its connection and the transcoder allow (adaptive
    /// bitrate), highest first. Each is `video` made no bigger and with no
    /// more bits than it says, and everything else the same; the job's
    /// `master.m3u8` lists them after `video`'s `index.m3u8`, as
    /// `v1.m3u8`… with segments `v1-{n}.ts`…, laid out as `index.m3u8`'s,
    /// so the player can move at any segment. Only one makes segments at a
    /// time: the one the player asked last. Ignored unless the video is
    /// transcoded into segments (a copy, a conversion), and a rendition no
    /// smaller than the one above it is left out ([`JobCreated::variants`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<VariantRequest>,
    /// How the segments are packaged: MPEG-TS (`{n}.ts`), or fragmented MP4
    /// (`init.mp4` and `{n}.m4s`); [`JobCreated::segment_format`] says what
    /// the job makes. A conversion, which makes one file, leaves it `ts`.
    #[serde(default)]
    pub segment_format: SegmentFormat,
}

/// How a job's HLS segments are packaged.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum SegmentFormat {
    /// MPEG-TS: `{n}.ts`, each segment playable by itself.
    #[default]
    Ts,
    /// Fragmented MP4: `init.mp4`, then `{n}.m4s`, which play after it.
    Fmp4,
}

impl SegmentFormat {
    /// Whether these segments can carry a track of `codec` without conversion.
    pub fn carries_audio(self, codec: &str) -> bool {
        matches!(codec, "aac" | "mp3" | "ac3" | "eac3")
            || (self == Self::Fmp4 && matches!(codec, "flac" | "opus" | "alac"))
    }

    /// The segments' extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Ts => "ts",
            Self::Fmp4 => "m4s",
        }
    }

    /// The segments' media type (`init.mp4`'s is `video/mp4` too).
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Ts => "video/mp2t",
            Self::Fmp4 => "video/mp4",
        }
    }
}

/// What a conversion's file is: Matroska, which keeps every track, or MP4
/// for players that open no Matroska (QuickTime), its text subtitles made
/// MP4's own and its picture ones left out.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum FileContainer {
    #[default]
    Matroska,
    Mp4,
}

impl FileContainer {
    /// The file's extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Matroska => "mkv",
            Self::Mp4 => "mp4",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Matroska => "video/x-matroska",
            Self::Mp4 => "video/mp4",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct VideoPlan {
    /// Effective mode (a requested copy may fall back to transcode).
    pub mode: VideoMode,
    pub codec_in: String,
    pub codec_out: String,
    pub width_in: Option<i64>,
    pub height_in: Option<i64>,
    pub width_out: Option<i64>,
    pub height_out: Option<i64>,
    pub dynamic_range_in: DynamicRange,
    /// What a transcode comes out as: SDR (tone-mapped, or SDR already),
    /// HDR10 or HLG. `None` for remuxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_range_out: Option<DynamicRange>,
    pub dv_profile: Option<i64>,
    /// Dolby Vision base-layer compatibility id (1 HDR10, 2 SDR, 4 HLG; 0 none).
    pub dv_bl_compat: Option<i64>,
    pub tonemap: Option<Tonemapper>,
    /// What libplacebo does of its work (`tonemap` libplacebo only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tonemap_quality: Option<TonemapQuality>,
    pub encoder: Option<String>,
    /// `cpu`, `cuda`, `qsv`, `vaapi`, `videotoolbox`, `d3d11va`, `vulkan`, …
    pub decoder: Option<String>,
    /// `gpu` (frames never leave the GPU), `hybrid` (GPU decode/filter with a
    /// copy to system memory), `cpu`, or `copy`.
    #[serde(default)]
    pub pipeline: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub subtitle_burn: Option<String>,
    /// What the remux does with Dolby Vision; `None` when the output carries
    /// none (a transcode, or another stream).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dolby_vision: Option<DolbyVisionMode>,
    /// The remux leaves out the stream's HDR10+ metadata.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr10plus_stripped: bool,
    /// Profile 7's enhancement layer, full or minimal, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dv_el: Option<DolbyVisionLayer>,
    /// The stream carries HDR10+ (with Dolby Vision, when
    /// `dynamic_range_in` says Dolby Vision).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr10plus: bool,
}

impl VideoPlan {
    /// The input's format by name, as [`MediaStream::dynamic_range_label`].
    pub fn range_in_label(&self) -> String {
        video_range_label(self.dynamic_range_in, self.dv_profile, self.dv_bl_compat, self.dv_el, self.hdr10plus)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioPlan {
    pub mode: AudioMode,
    pub codec_in: String,
    pub codec_out: String,
    pub channels_in: Option<i64>,
    pub channels_out: Option<i64>,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct JobCreated {
    pub id: String,
    pub duration_ms: i64,
    pub segment_seconds: f64,
    pub segment_count: u32,
    pub video: Option<VideoPlan>,
    pub audio: Option<AudioPlan>,
    /// What the job notes about how it runs, such as why the CPU decodes
    /// ([`CPU_DECODING_WARNING`]).
    pub warnings: Vec<String>,
    /// The lower renditions made of [`JobRequest::variants`]: with any, the
    /// job is played from its `master.m3u8`.
    pub variants: u32,
    /// How its segments are packaged: fragmented MP4 only when asked for
    /// and the job has video.
    pub segment_format: SegmentFormat,
    /// What the job read of its video's file that the media info it was
    /// given didn't say ([`MediaStream::rockchip_details`]): the server keeps
    /// it with the file's probe, so it isn't read again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learned: Vec<LearnedVideo>,
}

/// What a job read of a video stream for Rockchip's encoder and RGA
/// ([`MediaStream::rockchip_details`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearnedVideo {
    /// The stream's index.
    pub index: i64,
    /// [`MediaStream::sample_aspect_ratio`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_aspect_ratio: Option<String>,
    /// [`MediaStream::mirrored`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<bool>,
}

/// Where a conversion is.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ConversionState {
    /// Waiting its turn (one at a time) or for a free transcode slot.
    #[default]
    Queued,
    Running,
    /// The file is whole: `GET /v1/conversions/{id}/file`.
    Done,
    /// FFmpeg failed: see `error`.
    Failed,
}

/// `POST /v1/conversions` and `GET /v1/conversions/{id}`: a [`JobRequest`]
/// made into one Matroska file, at full speed. Its id comes from the input
/// (path, size and time) and what the request asks of it, so asking again
/// finds the same conversion (or the file it made).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ConversionStatus {
    /// What the conversion read for the file's probe, as in [`JobCreated::learned`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learned: Vec<LearnedVideo>,
    pub id: String,
    pub state: ConversionState,
    /// How far it has come, 0 to 1.
    pub progress: f64,
    pub duration_ms: i64,
    /// The file's size, once done.
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
    /// It failed because the input couldn't be read, or not to its end (its
    /// drive gone, its share dropped, a bad sector): worth asking for again
    /// later.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    #[serde(default)]
    pub video: Option<VideoPlan>,
    #[serde(default)]
    pub audio: Option<AudioPlan>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    #[default]
    Starting,
    /// An ffmpeg process is producing segments.
    Running,
    /// No process running (paused client, or everything requested is ready).
    Idle,
    /// The whole file has been produced.
    Finished,
    /// The last process failed; see `last_error`.
    Failed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcessStatus {
    pub pid: Option<u32>,
    pub start_segment: u32,
    pub started_at_ms: i64,
    pub frame: Option<u64>,
    pub fps: Option<f64>,
    pub speed: Option<f64>,
    pub bitrate_kbps: Option<f64>,
    /// Absolute media position (ms) that ffmpeg has produced up to.
    pub out_time_ms: i64,
    pub total_size: Option<u64>,
    pub dup_frames: Option<u64>,
    pub drop_frames: Option<u64>,
    pub hardware: bool,
    /// The software encoder's preset (`veryfast`…), when the video is
    /// encoded in software.
    #[serde(default)]
    pub preset: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct JobStatus {
    pub id: String,
    pub label: Option<String>,
    pub owner: Option<String>,
    pub input: String,
    pub state: JobState,
    pub created_at_ms: i64,
    pub last_access_ms: i64,
    pub duration_ms: i64,
    pub segment_seconds: f64,
    pub segment_count: u32,
    pub segments_ready: u32,
    pub video: Option<VideoPlan>,
    pub audio: Option<AudioPlan>,
    pub process: Option<ProcessStatus>,
    pub restarts: u32,
    pub served_segments: u64,
    pub served_bytes: u64,
    pub last_error: Option<String>,
    pub warnings: Vec<String>,
    /// The rendition the player takes now, of a job with lower ones
    /// ([`JobRequest::variants`]): 0 for `video`, 1 for the first variant…
    /// The rest of the status is that rendition's.
    #[serde(default)]
    pub rendition: u32,
    /// How many lower renditions the job has.
    pub variants: u32,
    /// Its segments go to memory now ([`TranscodeOptions::in_memory`]);
    /// those made before may be on disk, or the other way round.
    #[serde(default)]
    pub in_memory: bool,
    /// Bytes of its segments in memory now.
    #[serde(default)]
    pub memory_bytes: u64,
}

// ---------------------------------------------------------------------------
// One-shot extraction requests
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProbeRequest {
    /// The file, or an `http://` address ([`Capabilities::remote_inputs`]).
    pub path: String,
    /// Someone waits for it to play the media: it doesn't wait for the
    /// playbacks starting, nor in line behind a library scan's probes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub urgent: bool,
}

/// `POST /v1/thumbnail` → `image/jpeg`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ThumbnailRequest {
    pub path: String,
    /// Position of the frame (default: 20 % into the file).
    #[serde(default)]
    pub time_ms: Option<i64>,
    /// Output width in pixels (default 640).
    #[serde(default)]
    pub width: Option<u32>,
    /// Duration hint used to compute the default position.
    #[serde(default)]
    pub duration_ms: Option<i64>,
    /// Tone-map HDR sources so frame grabs are not washed out.
    #[serde(default)]
    pub hdr: bool,
}

/// `POST /v1/cover` → embedded cover art bytes (`image/jpeg` or `image/png`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CoverRequest {
    pub path: String,
}

/// `POST /v1/subtitles` → `text/vtt`. `POST /v1/subtitles/mks` takes it too
/// (`partial` aside): the track (or the subtitle file, `stream_index` left
/// out) copied into Matroska.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SubtitleRequest {
    pub path: String,
    /// Embedded stream index; `None` means `path` is itself a subtitle file.
    #[serde(default)]
    pub stream_index: Option<i64>,
    /// For an embedded track: answer within a few seconds, with the cues
    /// found so far when the track isn't all out by then, rather than wait
    /// for the whole file; `X-Bosh-Complete: 0` says more are coming. For a
    /// picture track's Matroska (any track, a subtitle file's too), the
    /// Matroska copied so far, up to its last whole cluster: always a file
    /// players read, its track's header at least (see
    /// [`Capabilities::subtitle_matroska_partial`]).
    #[serde(default)]
    pub partial: bool,
    /// For a picture track's Matroska: where the player is (ms, the track's
    /// time). A track read through the Cues comes from around there first.
    /// Taken by the request that starts the copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    /// For a picture track's Matroska: media information the caller already
    /// has (skips a probe while a playback starts). Ignored when it does not
    /// contain a duration and a start time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaInfo>,
    /// For a picture track's Matroska, with `partial`, for a player that
    /// reads the track once (Kodi's `.sup`): what a read through the Cues
    /// has read so far, from around `from_ms` on, rather than only the
    /// blocks around `from_ms`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rest: bool,
    /// For an embedded track, with `partial`: only the WebVTT past this
    /// many bytes of it, the bytes an earlier answer gave, which end a cue;
    /// [`SUBTITLES_AFTER_HEADER`] says it was applied. A track read on
    /// asks for what's new alone, not the whole of it each time.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub after: u64,
    /// A player waits for it: the probe the track may need first isn't in line
    /// behind a library scan's. Reading the track that a request without it
    /// started isn't either once one with it asks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub urgent: bool,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Header of a `partial` subtitles answer: `1` when the track is complete, or
/// no more of it is to be had for now. Of a text track's asked for whole: `0`
/// when a read error cut it short.
pub const SUBTITLES_COMPLETE_HEADER: &str = "x-bosh-complete";
/// Header of a `partial` subtitles answer to a request with `after`: the
/// bytes left out, as asked.
pub const SUBTITLES_AFTER_HEADER: &str = "x-bosh-after";

/// `POST /v1/keyframes` → `202` (index is built in the background so later
/// copy-mode jobs can be segmented exactly on keyframes).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KeyframesRequest {
    pub path: String,
}

/// `POST /v1/hold` → `204`: a playback the transcoder doesn't run itself (a
/// direct play) is starting, so its background work (seek previews,
/// fingerprints, key frames, keyframe scans, probes) waits, and its FFmpeg
/// runs under way pause, for `ms` (a minute at most). Its own jobs' starts
/// hold it without asking.
/// `POST /v1/jobs/{id}/bitrate` → [`BitrateChanged`]: the job's video, a
/// conversion, goes on at `max_bitrate_kbps` from the segments its player
/// hasn't fetched yet, the same size and layout.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BitrateRequest {
    pub max_bitrate_kbps: u32,
}

/// The bitrate the job goes on at (kbps): the one asked for, kept within
/// 1 Mbps and the job's own.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BitrateChanged {
    pub bitrate_kbps: u32,
}

/// `PUT /v1/log` → 204: the transcoder's log levels from now on, in
/// tracing's filter syntax (`info,bosh_transcoder::probe=debug`), for an
/// area logging more for an hour (ops.md#logs). Its next start is at its
/// own levels again.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LogFilterRequest {
    pub filter: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct HoldRequest {
    pub ms: u64,
}

/// `POST /v1/prefetch` → [`Prefetched`]: read the parts of a file a playback
/// starting at `start_ms` reads first (its head, its index, the keyframe
/// before the start and a few seconds on), so that they come from a cache
/// when it does: worth seconds on a network share.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PrefetchRequest {
    pub path: String,
    /// Where the playback would start (ms); 0 or none: the beginning.
    #[serde(default)]
    pub start_ms: Option<i64>,
}

/// What a prefetch read.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Prefetched {
    /// The byte ranges read, in the order they were read.
    pub ranges: Vec<PrefetchedRange>,
    /// Bytes read in all.
    pub bytes: u64,
    pub elapsed_ms: u64,
    /// Why nothing was read, as far as is known: a playback is starting, the
    /// file is being read already, or its drive or other files took the time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    /// Stopped before the end: a playback started, or time ran out.
    #[serde(default)]
    pub stopped: bool,
}

/// A byte range a prefetch read: `part` is `head`, `index` (Matroska Cues or
/// MP4 movie box) or `start` (where the playback starts).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PrefetchedRange {
    pub part: String,
    pub start: u64,
    /// Exclusive.
    pub end: u64,
}

/// `POST /v1/fingerprint` → [`Fingerprint`]: a Chromaprint fingerprint of the
/// audio in part of a file. The server compares the fingerprints of episodes
/// to find the intro and credits they share.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FingerprintRequest {
    pub path: String,
    /// Audio stream to analyze (default: the first audio stream).
    #[serde(default)]
    pub stream_index: Option<i64>,
    /// Where to start, ms from the beginning of the file.
    #[serde(default)]
    pub start_ms: i64,
    /// How much audio to analyze; the end of the file may stop it earlier.
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Fingerprint {
    /// Position of the first value, ms from the beginning of the file.
    pub start_ms: i64,
    /// Seconds between consecutive values (1365 samples at 11025 Hz).
    pub item_seconds: f64,
    /// Raw Chromaprint values of the default algorithm, one per `item_seconds`.
    pub data: Vec<u32>,
}

/// `POST /v1/frames` → [`Frames`]: how dark the key frames of part of a video
/// are and how much contrast they have. The server looks for credits in
/// them: text on black.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FramesRequest {
    pub path: String,
    /// Where to start, ms from the beginning of the file.
    #[serde(default)]
    pub start_ms: i64,
    /// How much video to look at; the end of the file may stop it earlier.
    pub duration_ms: i64,
    /// Subtitles whose cues to report over the same part of the file
    /// ([`Frames::cues`]), for when people speak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<CuesSource>,
}

/// Embedded subtitles to read the cues of.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CuesSource {
    /// FFmpeg stream index of the subtitle stream.
    pub stream: Option<i64>,
    /// Text subtitles give their lines; picture ones (PGS, DVD) only when
    /// each shows.
    pub text: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Frames {
    /// Key frames in order of time.
    pub frames: Vec<FrameStats>,
    /// The cues of [`FramesRequest::subtitles`] in the same part of the file,
    /// in order of time; `None` when not asked for, not readable, or from a
    /// transcoder that can't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cues: Option<Vec<Cue>>,
}

/// A subtitle cue: when it shows, ms from the beginning of the file, and its
/// text (empty for picture subtitles).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

/// One key frame, its luma in 8-bit studio range (black is 16).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct FrameStats {
    /// Ms from the beginning of the file.
    pub ms: i64,
    /// Share of pixels at most 32 (near black), in percent.
    pub black: f32,
    /// Luma of the darkest and brightest 10 % of pixels, and the extremes.
    pub ylow: f32,
    pub yhigh: f32,
    pub ymax: f32,
    /// Average saturation.
    pub sat: f32,
}

/// `POST /v1/trickplay`: seek-bar preview thumbnails of a video, tiled into
/// JPEG sprite sheets fetched with `GET /v1/trickplay/{id}/{n}`. Cached until
/// every sheet has been fetched (callers keep their own copy), or for a day:
/// asking again for the same file version meanwhile returns at once.
/// Transcoders with [`Capabilities::trickplay_runs`] make that many at once,
/// fewer for files on one drive; further requests wait their turn.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrickplayRequest {
    pub path: String,
    /// Time between thumbnails (default: 2–10 s depending on the length).
    #[serde(default)]
    pub interval_ms: Option<i64>,
    /// Thumbnail width in pixels (default 320).
    #[serde(default)]
    pub width: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrickplayInfo {
    /// Identifies the sheets on the transcoder.
    pub id: String,
    pub interval_ms: i64,
    /// Size of one thumbnail.
    pub width: u32,
    pub height: u32,
    /// Thumbnails per sheet: `columns × rows`, left to right, top to bottom.
    pub columns: u32,
    pub rows: u32,
    /// Number of thumbnails; thumbnail `k` shows the video at `k × interval_ms`.
    pub count: u32,
    /// Number of sheets, `0.jpg` to `{sheets - 1}.jpg`: fewer than `count`
    /// fills for a set [cut short](Self::cut_short).
    pub sheets: u32,
    /// The file couldn't be read to its end, time after time: the sheets
    /// reach as far as it could, `count` still the whole file's.
    #[serde(default)]
    pub cut_short: bool,
    /// How the sheets were made: a transcoder making them otherwise (their
    /// quality, size or spacing) has a higher one
    /// ([`Capabilities::trickplay_version`]).
    pub version: u32,
}

/// `GET /v1/trickplay/progress`: how far each set being made now has got
/// ([`Capabilities::trickplay_progress`]), those waiting their turn left out.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrickplayProgress {
    /// The file, as `POST /v1/trickplay` named it.
    pub path: String,
    /// How far through the file it has read, 0 to 1: it starts again if a
    /// set the GPU failed is made again in software.
    pub progress: f64,
}

/// Error body returned by the transcoder for non-2xx responses.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An encoder's sizes, as they were tested; none said, any size.
    #[test]
    fn encoders_fit_frames_within_their_sizes() {
        let json = r#"{"name":"h264_rkmpp","codec":"h264","hardware":true,"accel":"rkmpp","main10":false,
                       "low_power":false,"max_sizes":[[1920,1080]]}"#;
        let rk3568: EncoderInfo = serde_json::from_str(json).unwrap();
        assert_eq!(rk3568.max_sizes, [(1920, 1080)]);
        assert!(rk3568.fits(1920, 1080) && rk3568.fits(1080, 1080) && rk3568.fits(1280, 720));
        assert!(!rk3568.fits(3840, 2160) && !rk3568.fits(2048, 1080) && !rk3568.fits(1920, 1200));
        assert!(!rk3568.fits(1080, 1920), "portrait wasn't tested");
        let both = EncoderInfo { max_sizes: vec![(1920, 1080), (1080, 1920)], ..rk3568.clone() };
        assert!(both.fits(1080, 1920) && both.fits(1920, 1080) && !both.fits(1920, 1920));
        assert_eq!(both.sizes().as_deref(), Some("1920×1080 or 1080×1920"));
        let rk3588 = EncoderInfo { max_sizes: Vec::new(), ..rk3568 };
        assert!(rk3588.fits(7680, 4320) && rk3588.sizes().is_none());
    }

    #[test]
    fn rockchip_is_rkmpp_on_the_wire() {
        assert_eq!(serde_json::to_string(&HwAccel::Rkmpp).unwrap(), r#""rkmpp""#);
        assert_eq!(serde_json::from_str::<HwAccel>(r#""rkmpp""#).unwrap(), HwAccel::Rkmpp);
    }

    #[test]
    fn sample_aspect_ratios_say_only_pixels_that_arent_square() {
        assert_eq!(sample_aspect("64:45"), Some((64, 45)));
        assert_eq!(sample_aspect("32/27"), Some((32, 27)));
        assert_eq!(sample_aspect("1:1"), None);
        assert_eq!(sample_aspect("0:1"), None);
        assert_eq!(sample_aspect("N/A"), None);
        assert_eq!(sample_aspect("70000:1"), None);
    }

    #[test]
    fn job_request_defaults_are_lenient() {
        let req: JobRequest =
            serde_json::from_str(r#"{"input":"/m/a.mkv","video":{},"audio":{"mode":"copy"},"segment_format":"ts"}"#)
                .unwrap();
        assert_eq!(req.video.as_ref().unwrap().mode, VideoMode::Transcode);
        let audio = req.audio.unwrap();
        assert_eq!((audio.mode, audio.codec), (AudioMode::Copy, AudioCodec::Aac), "AAC unless asked");
        let audio: AudioRequest = serde_json::from_str(r#"{"codec":"eac3","channels":6}"#).unwrap();
        assert_eq!((audio.codec, audio.codec.as_str()), (AudioCodec::Eac3, "eac3"));
        assert!(req.options.hardware_decoding);
        assert!(req.options.throttle);
        assert_eq!(req.options.hwaccel, HwAccel::Auto);
        // Dolby Vision copied as it is unless asked.
        let video = req.video.unwrap();
        assert_eq!((video.dolby_vision, video.strip_hdr10plus), (DolbyVisionMode::Copy, false));
        let video: VideoRequest =
            serde_json::from_str(r#"{"mode":"copy","dolby_vision":"to81","strip_hdr10plus":true}"#).unwrap();
        assert_eq!((video.dolby_vision, video.strip_hdr10plus), (DolbyVisionMode::To81, true));
        assert_eq!(serde_json::to_value(DolbyVisionMode::Signal).unwrap(), "signal");
        // Transcodes are SDR unless asked.
        assert_eq!(video.dynamic_range, OutputRange::Sdr);
        let video: VideoRequest = serde_json::from_str(r#"{"codec":"hevc","dynamic_range":"hdr10"}"#).unwrap();
        assert_eq!((video.codec, video.dynamic_range), (VideoCodec::Hevc, OutputRange::Hdr10));
        assert_eq!(OutputRange::Hlg.dynamic_range(), DynamicRange::Hlg);
    }

    #[test]
    fn video_that_isnt_4_2_0_has_a_decode_key_of_its_own() {
        assert_eq!(decode_key("h264", Some(8), Some("yuv420p")), "h264");
        assert_eq!(decode_key("hevc", Some(10), Some("yuv420p10le")), "hevc10");
        assert_eq!(decode_key("mjpeg", None, Some("yuvj420p")), "mjpeg");
        assert_eq!(decode_key("hevc", Some(10), None), "hevc10", "unknown: as before");
        // 10-bit 4:2:2 HEVC has a start-up test of its own.
        assert_eq!(decode_key("hevc", Some(10), Some("yuv422p10le")), "hevc10-yuv422p10le");
        // What the start-up tests never decode: no GPU pipeline matches it.
        assert_eq!(decode_key("h264", Some(8), Some("yuv422p")), "h264-yuv422p");
        assert_eq!(decode_key("h264", Some(8), Some("yuv444p")), "h264-yuv444p");
        assert_eq!(decode_key("h264", Some(8), Some("gray")), "h264-gray");
        assert_eq!(decode_key("hevc", Some(12), Some("yuv420p12le")), "hevc-12");
        assert_eq!(decode_key("av1", Some(12), Some("yuv444p12le")), "av1-12-yuv444p12le");
        // A depth ffprobe didn't say: 10 bits where HEVC's profile or HDR
        // says so, else 8.
        let stream = |profile: Option<&str>, range: DynamicRange, transfer: Option<&str>| MediaStream {
            codec: "hevc".into(),
            profile: profile.map(Into::into),
            dynamic_range: Some(range),
            color_transfer: transfer.map(Into::into),
            ..Default::default()
        };
        assert_eq!(stream(None, DynamicRange::Hdr10, None).decode_key(), "hevc10");
        assert_eq!(stream(None, DynamicRange::Sdr, Some("arib-std-b67")).decode_key(), "hevc10");
        assert_eq!(stream(Some("Main 10"), DynamicRange::Sdr, None).decode_key(), "hevc10");
        assert_eq!(stream(Some("Main"), DynamicRange::Sdr, Some("bt709")).decode_key(), "hevc");
        // A number alone is a profile ffprobe has no name for, not a depth
        // (no HEVC profile is named for 12 bits: that is Rext).
        assert_eq!(stream(Some("12"), DynamicRange::Hdr10, None).video_bit_depth(), None);
        assert_eq!(stream(Some("10"), DynamicRange::Hdr10, None).video_bit_depth(), None);
        // A profile that names no depth stands: Main is 8 bits whatever the
        // tags say, and Rext is 12 bits or 4:2:2.
        assert_eq!(stream(Some("Main"), DynamicRange::Hdr10, Some("smpte2084")).decode_key(), "hevc");
        assert_eq!(stream(Some("Rext"), DynamicRange::Hdr10, None).video_bit_depth(), None);
        let probed = MediaStream { bit_depth: Some(8), ..stream(None, DynamicRange::Hdr10, None) };
        assert_eq!(probed.decode_key(), "hevc", "the probe's depth stands");
        // Other codecs have no 10-bit start-up test of their own: VP9's
        // profile 2 and Dolby Vision's profile 9 (8-bit H.264) keep theirs.
        let vp9 = MediaStream { codec: "vp9".into(), ..stream(Some("Profile 2"), DynamicRange::Hdr10, None) };
        assert_eq!(vp9.decode_key(), "vp9");
        let h264 = MediaStream { codec: "h264".into(), ..stream(Some("High"), DynamicRange::DolbyVision, None) };
        assert_eq!(h264.decode_key(), "h264");
    }

    #[test]
    fn segment_formats_are_ts_unless_asked_and_known() {
        assert_eq!(JobRequest::default().segment_format, SegmentFormat::Ts);
        let ts = serde_json::to_value(JobRequest { input: "/m/a.mkv".into(), ..Default::default() }).unwrap();
        assert_eq!(ts["segment_format"], "ts");
        let fmp4 = JobRequest { segment_format: SegmentFormat::Fmp4, ..Default::default() };
        assert_eq!(serde_json::to_value(&fmp4).unwrap()["segment_format"], "fmp4");
        assert_eq!((SegmentFormat::Ts.extension(), SegmentFormat::Fmp4.extension()), ("ts", "m4s"));
        assert_eq!((SegmentFormat::Ts.content_type(), SegmentFormat::Fmp4.content_type()), ("video/mp2t", "video/mp4"));
    }

    #[test]
    fn media_stream_round_trip_skips_empty_fields() {
        let s = MediaStream {
            index: 1,
            kind: StreamKind::Audio,
            codec: "aac".into(),
            channels: Some(2),
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("width"));
        assert!(!json.contains("external"));
        let back: MediaStream = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn dolby_vision_labels() {
        assert_eq!(dynamic_range_label(DynamicRange::DolbyVision, Some(8), Some(1)), "Dolby Vision P8.1");
        assert_eq!(dynamic_range_label(DynamicRange::DolbyVision, Some(8), Some(4)), "Dolby Vision P8.4");
        assert_eq!(dynamic_range_label(DynamicRange::DolbyVision, Some(5), Some(0)), "Dolby Vision P5");
        assert_eq!(dynamic_range_label(DynamicRange::Hdr10, None, None), "HDR10");
        // Profile 7's base layer is Blu-ray HDR10 (compatibility 6): no ".6".
        assert_eq!(dynamic_range_label(DynamicRange::DolbyVision, Some(7), Some(6)), "Dolby Vision P7");
        let dv = |profile, compat, el, hdr10plus| MediaStream {
            dynamic_range: Some(DynamicRange::DolbyVision),
            dv_profile: Some(profile),
            dv_bl_compat: Some(compat),
            dv_el: el,
            hdr10plus,
            ..Default::default()
        };
        assert_eq!(dv(7, 6, Some(DolbyVisionLayer::Fel), None).dynamic_range_label(), "Dolby Vision P7 FEL");
        assert_eq!(dv(7, 6, Some(DolbyVisionLayer::Mel), Some(false)).dynamic_range_label(), "Dolby Vision P7 MEL");
        assert_eq!(dv(7, 6, None, None).dynamic_range_label(), "Dolby Vision P7");
        assert_eq!(dv(8, 1, None, Some(true)).dynamic_range_label(), "Dolby Vision P8.1 + HDR10+");
        assert_eq!(dv(8, 1, None, Some(true)).dolby_vision_label(), "Dolby Vision P8.1");
        let hdr10plus =
            MediaStream { dynamic_range: Some(DynamicRange::Hdr10plus), hdr10plus: Some(true), ..Default::default() };
        assert_eq!(hdr10plus.dynamic_range_label(), "HDR10+");
        // What is HDR10 under its scene-by-scene metadata: HDR10+, and
        // Dolby Vision over an HDR10 base layer, profile 7's included.
        assert!(hdr10plus.has_hdr10_base());
        assert!(dv(8, 1, None, None).has_hdr10_base() && dv(7, 6, Some(DolbyVisionLayer::Fel), None).has_hdr10_base());
        assert!(!dv(5, 0, None, None).has_hdr10_base(), "profile 5 has no picture without its metadata");
        assert!(!dv(8, 4, None, None).has_hdr10_base() && !dv(8, 2, None, None).has_hdr10_base(), "HLG and SDR bases");
        assert!(!MediaStream::default().has_hdr10_base());
        let p5 =
            MediaStream { dynamic_range: Some(DynamicRange::DolbyVision), dv_profile: Some(5), ..Default::default() };
        assert!(p5.is_dolby_vision_only());
        let p81 = MediaStream {
            dynamic_range: Some(DynamicRange::DolbyVision),
            dv_profile: Some(8),
            dv_bl_compat: Some(1),
            ..Default::default()
        };
        assert!(!p81.is_dolby_vision_only());
    }

    #[test]
    fn codecs_are_named_as_people_know_them_else_as_ffmpeg_does() {
        assert_eq!(AudioCodec::Eac3.display_name(), "E-AC-3");
        assert_eq!(codec_display_name("mpeg2video"), "MPEG-2");
        assert_eq!(codec_display_name("prores"), "prores");
    }

    #[test]
    fn default_audio_prefers_flagged_stream() {
        let info = MediaInfo {
            streams: vec![
                MediaStream { index: 0, kind: StreamKind::Video, codec: "h264".into(), ..Default::default() },
                MediaStream { index: 1, kind: StreamKind::Audio, codec: "aac".into(), ..Default::default() },
                MediaStream {
                    index: 2,
                    kind: StreamKind::Audio,
                    codec: "ac3".into(),
                    default: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(info.default_audio().unwrap().index, 2);
    }

    #[test]
    fn dolby_vision_is_named_at_the_level_its_stream_needs() {
        let dv = |w, h, fps, level| MediaStream {
            width: Some(w),
            height: Some(h),
            frame_rate: Some(fps),
            dv_level: level,
            ..Default::default()
        };
        // 4K at 24 fps (scope or not) needs 6, at 30 fps 7, at 60 fps 9.
        assert_eq!(dv(3840, 2160, 24_000.0 / 1001.0, None).dv_level_needed(), Some(6));
        assert_eq!(dv(3840, 2160, 24.0, None).dv_level_needed(), Some(6));
        assert_eq!(dv(3840, 2072, 30.0, None).dv_level_needed(), Some(7));
        assert_eq!(dv(3840, 2160, 59.94, None).dv_level_needed(), Some(9));
        assert_eq!(dv(1920, 1080, 60.0, None).dv_level_needed(), Some(5));
        assert_eq!(dv(1920, 804, 24.0, None).dv_level_needed(), Some(3));
        // A re-encode that says 10 for 4K at 24 fps is named 6; a level said
        // lower than the size needs stays as said.
        assert_eq!(dv(3840, 1632, 24_000.0 / 1001.0, Some(10)).dv_level_named(), Some(6));
        assert_eq!(dv(3840, 2160, 24.0, Some(6)).dv_level_named(), Some(6));
        assert_eq!(dv(1920, 1080, 60.0, Some(4)).dv_level_named(), Some(4));
        // Nothing to go by: the file's.
        let unknown = MediaStream { dv_level: Some(10), ..Default::default() };
        assert_eq!((unknown.dv_level_needed(), unknown.dv_level_named()), (None, Some(10)));
    }

    #[test]
    fn subtitles_nobody_says_they_wait_for_arent_urgent() {
        let asked = r#"{"path":"/m/a.mkv","stream_index":2}"#;
        assert!(!serde_json::from_str::<SubtitleRequest>(asked).unwrap().urgent);
        let request = SubtitleRequest { path: "/m/a.mkv".into(), ..Default::default() };
        assert!(!serde_json::to_string(&request).unwrap().contains("urgent"));
        let urgent = SubtitleRequest { urgent: true, ..request };
        assert_eq!(serde_json::from_str::<SubtitleRequest>(&serde_json::to_string(&urgent).unwrap()).unwrap(), urgent);
    }

    #[test]
    fn a_status_leaves_out_what_it_cant_measure() {
        // What it can't measure is left out, and read back as unknown.
        let load = Load { cores: 2.0, ..Default::default() };
        assert_eq!(serde_json::to_string(&load).unwrap(), r#"{"cores":2.0}"#);
        let status = TranscoderStatus { trickplay_running: 3, load: Some(load), ..Default::default() };
        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(serde_json::from_str::<TranscoderStatus>(&json).unwrap(), status);
    }
}
