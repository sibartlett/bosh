//! Playing ([playback.md](../../../specs/playback.md)): asking to play a
//! work, the session's reports, and its streams at keyed addresses
//! ([api.md](../../../specs/api.md#media-addresses)). The decision is
//! `playback`'s; these routes only translate it.

use std::io;
use std::ops::Range;

use axum::Json;
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::TryStreamExt;
use i18n::Text;
use playback::profile::{DeviceProfile, Hdr, Hls, Screen, Segments, VideoDecoder};
use playback::{
    Asked, Delivery, Downloaded, Limit, Lowered, Measures, PlayError, PlayRequest, PlayState, Played, Quality,
    QualityId, Report, StreamAnswer, StreamError, SubtitlesAsked, Unplayable, Wait, Who,
};
use serde::{Deserialize, Deserializer, Serialize};
use sources_api::SourceError;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::activity::SourceView;
use crate::auth::PeerAddress;
use crate::error::{ApiError, ErrorCode};

/// Where the API's stream addresses start.
pub(crate) const STREAMS: &str = "/api/v1/streams";

/// A request to play a work on a device.
#[derive(Deserialize, ToSchema)]
pub(crate) struct PlayBody {
    work: Uuid,
    /// The copy to play; left out, the server chooses.
    copy: Option<Uuid>,
    /// The player's own id for the device it runs on, the same each time:
    /// a device plays one session at a time.
    device: Uuid,
    /// What the device plays.
    profile: ProfileBody,
    /// Where to start, in milliseconds; left out, the resume point. A
    /// queue's `entry` whose place is an old rewatch's starts from 0.
    start_ms: Option<i64>,
    /// The audio track, by its stream index; left out, the server chooses.
    audio: Option<i64>,
    /// `direct` to play the file as it is whatever the decision, `stream`
    /// never to.
    method: Option<AskedMethod>,
    /// The session this one takes over from: a step of Automatic, another
    /// quality or track, a retry.
    replaces: Option<Uuid>,
    /// The replaced session plays on until this one first plays (its first
    /// `playing` report), for 30 seconds at most, so the player can switch
    /// on its last picture.
    #[serde(default)]
    keep_previous: bool,
    /// The quality, kept as the choice for this profile on this device;
    /// left out, the one chosen last on it, else `auto`.
    quality: Option<QualityName>,
    /// The subtitle track, by its stream index, or null for none: kept as
    /// the profile's choice for the show or movie. An index is its copy's:
    /// send `copy` with it, or it isn't kept. Left out, that choice,
    /// else a forced track in the audio's language, or one the file marks
    /// to show in another language than the audio's.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    subtitles: Option<Option<i64>>,
    /// The queue's entry it plays, with `replaces` (playback.md#the-queue):
    /// it leaves Up next, and those before it stay.
    entry: Option<Uuid>,
    /// What it's played from: a show, a playlist or a collection, whose
    /// next titles follow Up next. Left out (and no `entry`), the queue has
    /// no source; Up next stays.
    from: Option<FromBody>,
    /// The player played it on its own, at the end of the one before
    /// (autoplay): after three in a row with nothing touched, the next waits.
    #[serde(default)]
    autoplayed: bool,
    /// The session whose queue goes with it: what played on another device
    /// moved here (a browser's to a cast device). The profile's own only.
    queue_from: Option<Uuid>,
}

/// What a session was started from.
#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub(crate) struct FromBody {
    kind: crate::queue::SourceKindName,
    id: Uuid,
    /// The title's place in a playlist or a collection, from 0, when it was
    /// played from there: a title can be in one twice, and the queue
    /// carries on after this one. Left out, after its first.
    #[serde(default)]
    #[schema(minimum = 0)]
    at: Option<u32>,
}

/// A field that may be null, told apart from one left out: `Some(None)`
/// for null.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(deserializer).map(Some)
}

/// A quality of the menu (playback.md#quality): `original`, `auto`, or a
/// ceiling on bitrate and lines.
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QualityName {
    /// The file as it is, converting only what the device can't play.
    #[serde(rename = "original")]
    Original,
    /// The Original until it doesn't play well.
    #[serde(rename = "auto")]
    Auto,
    /// 30 Mbps 4K.
    #[serde(rename = "30m")]
    M30,
    /// 15 Mbps 4K.
    #[serde(rename = "15m")]
    M15,
    /// 20 Mbps 1080p.
    #[serde(rename = "20m")]
    M20,
    /// 12 Mbps 1080p.
    #[serde(rename = "12m")]
    M12,
    /// 8 Mbps 1080p.
    #[serde(rename = "8m")]
    M8,
    /// 4 Mbps 720p.
    #[serde(rename = "4m")]
    M4,
    /// 2 Mbps 480p.
    #[serde(rename = "2m")]
    M2,
}

impl QualityName {
    fn quality(self) -> Quality {
        match self {
            Self::Original => Quality::Original,
            Self::Auto => Quality::Auto,
            Self::M30 => Quality::Fixed(QualityId::M30),
            Self::M15 => Quality::Fixed(QualityId::M15),
            Self::M20 => Quality::Fixed(QualityId::M20),
            Self::M12 => Quality::Fixed(QualityId::M12),
            Self::M8 => Quality::Fixed(QualityId::M8),
            Self::M4 => Quality::Fixed(QualityId::M4),
            Self::M2 => Quality::Fixed(QualityId::M2),
        }
    }

    pub(crate) fn of(quality: Quality) -> Self {
        match quality {
            Quality::Original => Self::Original,
            Quality::Auto => Self::Auto,
            Quality::Fixed(id) => Self::fixed(Some(id)),
        }
    }

    /// A fixed quality, or the Original for none.
    pub(crate) fn fixed(id: Option<QualityId>) -> Self {
        match id {
            None => Self::Original,
            Some(QualityId::M30) => Self::M30,
            Some(QualityId::M15) => Self::M15,
            Some(QualityId::M20) => Self::M20,
            Some(QualityId::M12) => Self::M12,
            Some(QualityId::M8) => Self::M8,
            Some(QualityId::M4) => Self::M4,
            Some(QualityId::M2) => Self::M2,
        }
    }
}

#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AskedMethod {
    Direct,
    Stream,
}

/// What a device plays (playback.md#device-profiles). Names the server
/// doesn't know are dropped; lists past 64 entries are cut.
#[derive(Serialize, Deserialize, ToSchema, Default)]
#[serde(default)]
pub(crate) struct ProfileBody {
    /// `mp4`, `mkv`, `webm`, `ts`…
    containers: Vec<String>,
    /// Every decoder: a video plays when one of them takes it.
    video: Vec<VideoDecoderBody>,
    /// `hdr10`, `hdr10plus`, `hlg`, `dolby_vision`: what the screen shows.
    hdr: Vec<String>,
    /// Audio decoded on the device, by FFprobe's names: `aac`, `opus`…
    audio_decode: Vec<String>,
    /// Audio sent as it is to a receiver: `ac3`, `eac3`, `truehd`, `dts`.
    audio_passthrough: Vec<String>,
    /// The most channels it decodes of a codec, for codecs it decodes with
    /// fewer than others: `{"aac": 2}` for a player that plays AAC in
    /// stereo only. A track with more is converted, unless the codec is
    /// passed through; codecs left out, or at 0, decode whatever their
    /// channels.
    audio_decode_channels: std::collections::BTreeMap<String, u32>,
    /// The most channels its output takes; 2 if left out.
    audio_channels: Option<u32>,
    /// Subtitles the player shows itself.
    subtitles: Vec<String>,
    /// It switches a file's audio tracks itself.
    audio_track_switching: bool,
    /// It moves to a new stream on the old one's last picture rather than
    /// going black between them: Automatic changes its stream while it
    /// plays.
    seamless_switch: bool,
    /// The HLS it plays; left out or null, none.
    hls: Option<HlsBody>,
    screen: Option<ScreenBody>,
    /// It plays a list of files one after the other as one: a copy of
    /// several parts plays as it is, at the decision's `parts`.
    part_lists: bool,
}

#[derive(Serialize, Deserialize, ToSchema, Default)]
#[serde(default)]
pub(crate) struct VideoDecoderBody {
    /// FFprobe's name: `h264`, `hevc`, `vp9`, `av1`…
    codec: String,
    /// `Main`, `Main 10`, `High`…; empty, every profile.
    profiles: Vec<String>,
    max_width: Option<i64>,
    max_height: Option<i64>,
    max_fps: Option<f64>,
    max_bit_depth: Option<i64>,
    max_level: Option<i64>,
    /// Bits a second.
    max_bitrate: Option<i64>,
}

#[derive(Serialize, Deserialize, ToSchema, Default)]
#[serde(default)]
pub(crate) struct HlsBody {
    /// `ts`, `fmp4`.
    segments: Vec<String>,
    /// It moves between sizes by itself.
    variants: bool,
    /// The audio codecs its streams take, by FFprobe's names, the first
    /// choice first; empty, every one it decodes. AAC is always taken.
    audio: Vec<String>,
    /// The same of its fMP4 streams alone, where they take fewer; empty,
    /// as `audio`.
    fmp4_audio: Vec<String>,
}

#[derive(Serialize, Deserialize, ToSchema, Default)]
pub(crate) struct ScreenBody {
    width: i64,
    height: i64,
}

impl ProfileBody {
    /// What the device plays, for how a channel is sent to it.
    pub(crate) fn live_plays(&self) -> live::tuning::Plays {
        live::tuning::Plays {
            ts: self.containers.iter().any(|c| matches!(c.as_str(), "ts" | "mpegts")),
            video: self.video.iter().map(|v| v.codec.clone()).collect(),
            audio: self.audio_decode.clone(),
            max_height: self.screen.as_ref().and_then(|s| u32::try_from(s.height).ok()),
            max_kbps: None,
        }
    }

    fn into_profile(self) -> DeviceProfile {
        DeviceProfile {
            containers: self.containers,
            video: self
                .video
                .into_iter()
                .map(|v| VideoDecoder {
                    codec: v.codec,
                    profiles: v.profiles,
                    max_width: v.max_width,
                    max_height: v.max_height,
                    max_fps: v.max_fps,
                    max_bit_depth: v.max_bit_depth,
                    max_level: v.max_level,
                    max_bitrate: v.max_bitrate,
                })
                .collect(),
            hdr: self.hdr.iter().filter_map(|h| Hdr::named(h)).collect(),
            audio_decode: self.audio_decode,
            audio_passthrough: self.audio_passthrough,
            audio_decode_channels: self.audio_decode_channels,
            audio_channels: self.audio_channels.unwrap_or(2),
            subtitles: self.subtitles,
            audio_track_switching: self.audio_track_switching,
            seamless_switch: self.seamless_switch,
            hls: self.hls.map(|h| Hls {
                segments: h
                    .segments
                    .iter()
                    .filter_map(|s| match s.as_str() {
                        "ts" => Some(Segments::Ts),
                        "fmp4" => Some(Segments::Fmp4),
                        _ => None,
                    })
                    .collect(),
                variants: h.variants,
                subtitles: false,
                audio: h.audio,
                fmp4_audio: h.fmp4_audio,
            }),
            screen: self.screen.map(|s| Screen { width: s.width, height: s.height }),
            part_lists: self.part_lists,
        }
        .bounded()
    }
}

/// How a copy plays.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlayMethod {
    /// The file as it is.
    Direct,
    /// Video and audio copied into HLS.
    Remux,
    /// Video copied, audio converted.
    Audio,
    /// Video converted.
    Transcode,
}

impl PlayMethod {
    pub(crate) fn of(method: playback::Method) -> Self {
        match method {
            playback::Method::Direct => Self::Direct,
            playback::Method::Remux => Self::Remux,
            playback::Method::Audio => Self::Audio,
            playback::Method::Transcode => Self::Transcode,
        }
    }
}

/// The server's decision, with the session it started.
#[derive(Serialize, ToSchema)]
pub(crate) struct Decision {
    /// The playback session: its reports go to `/playback/{session}/report`.
    session: Uuid,
    /// The copy that plays.
    copy: Uuid,
    method: PlayMethod,
    /// Where the stream is: the file for `direct` (its first part's, for a
    /// copy of several), else an HLS multivariant playlist. On this server,
    /// and keyed for this session alone: it takes no cookie or token, and
    /// answers `gone` once the session ends.
    url: String,
    /// What plays, in order, in one timeline: one part for a copy of one
    /// file. A stream joins a copy's parts; played as it is, each part is
    /// a file of its own, played one after the other.
    parts: Vec<PartAnswer>,
    /// Whether the player may seek.
    seekable: bool,
    /// Where to start, in milliseconds: as asked, or the resume point.
    start_ms: i64,
    duration_ms: Option<i64>,
    /// The audio track that plays, by its stream index.
    audio: Option<i64>,
    quality: QualityAnswer,
    /// The stream comes in several sizes the player moves between.
    adaptive: bool,
    /// The server converts no video: the Original alone is offered.
    original_only: bool,
    /// Why it plays this way, as keys: `container`, `video_codec`,
    /// `video_profile`, `video_size`, `frame_rate`, `bit_depth`,
    /// `video_level`, `video_bitrate`, `dynamic_range`, `audio_codec`,
    /// `audio_channels` (the device decodes the audio's codec, but not
    /// that many channels), `audio_track`, `not_probed`, `several_parts` (the copy is several
    /// files, joined into one stream), `no_streams`,
    /// `asked_direct`, `asked_stream`, `quality` (a quality below the copy
    /// was chosen), `lowered_network` and `lowered_device` (Automatic
    /// lowered it for the connection, or for the device),
    /// `started_network` (Automatic started below the Original at what
    /// this network carried last time, away from home, and hasn't stepped
    /// since; in place of `lowered_network`),
    /// `subtitle_pictures` (the subtitles are pictures, drawn into the
    /// video), `subtitle_format` (the device shows neither the subtitles'
    /// format nor WebVTT: drawn in), `subtitles_left_out` (they can't
    /// show here), `copy_unreachable` (the copy asked for is offline or
    /// out of reach: another plays). A client says something general for
    /// one it doesn't know.
    reasons: Vec<String>,
    /// The subtitles that show; null for none.
    subtitles: Option<SubtitlesAnswer>,
    /// The copy's subtitle tracks, for the player's menu.
    subtitle_tracks: Vec<SubtitleTrackInfo>,
    /// What the stream sends, as the transcoder was asked for it and made
    /// it; null for `direct`, which sends the file as it is.
    output: Option<OutputAnswer>,
    /// Up next's count, when this session picked up the queue the device
    /// left earlier: said once ("Your queue from earlier is still here").
    #[serde(skip_serializing_if = "Option::is_none")]
    queue_kept: Option<usize>,
    /// The copy's seek previews, once made; null until then, and for a
    /// copy of several parts. Previews made while it plays come as
    /// `previews_ready` on the event stream.
    previews: Option<PreviewsAnswer>,
    /// The copy's intro and credits, in order, in the timeline of `parts`
    /// (playback.md#progress-and-markers): the owner's, else from its
    /// named chapters, else brought from Plex. Players offer Skip intro in
    /// the intro; watched and Up next come at the last credits in the
    /// copy's second half.
    markers: Vec<MarkerAnswer>,
    /// The copy's chapters, in order, in the same timeline; a chapter's
    /// `name` is empty where the file names none.
    chapters: Vec<ChapterAnswer>,
}

/// An intro or the credits.
#[derive(Serialize, ToSchema, Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarkerAnswer {
    kind: MarkerKind,
    start_ms: i64,
    end_ms: i64,
}

#[derive(Serialize, ToSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MarkerKind {
    Intro,
    Credits,
}

/// A chapter.
#[derive(Serialize, ToSchema, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChapterAnswer {
    start_ms: i64,
    name: String,
}

/// Seek previews: thumbnails tiled into JPEG sheets
/// (playback.md#progress-and-markers). Thumbnail `k` shows `k ×
/// interval_ms`, left to right and top to bottom across the sheets in
/// order: sheet `k ÷ (columns × rows)`, at column `k mod columns` and row
/// `(k ÷ columns) mod rows` in it.
#[derive(Serialize, ToSchema, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewsAnswer {
    /// One thumbnail's pixels.
    pub(crate) width: i64,
    pub(crate) height: i64,
    /// The time between thumbnails, in milliseconds.
    pub(crate) interval_ms: i64,
    /// A sheet's thumbnails across and down.
    pub(crate) columns: i64,
    pub(crate) rows: i64,
    /// Thumbnails in all; the last sheet may have fewer than the others. A
    /// file that couldn't be read to its end has fewer sheets than they fill:
    /// a time whose sheet isn't there has no picture.
    pub(crate) count: i64,
    /// The sheets' addresses, in order: keyed for this session, as `url`.
    pub(crate) sheets: Vec<String>,
}

/// What a stream sends.
#[derive(Serialize, ToSchema)]
pub(crate) struct OutputAnswer {
    /// Null when the stream has no video.
    video: Option<VideoOutput>,
    /// Null when the stream has no sound.
    audio: Option<AudioOutput>,
    /// How its HLS segments are packaged.
    segments: SegmentsOutput,
}

/// A stream's video.
#[derive(Serialize, ToSchema)]
pub(crate) struct VideoOutput {
    /// Copied as it is, not converted.
    copied: bool,
    /// FFmpeg's name: what it's converted to (`h264`, `hevc`), or the
    /// file's own when copied; empty when not known.
    codec: String,
    /// Its size as it comes out, turned upright; null when not known.
    width: Option<i64>,
    height: Option<i64>,
    /// Converted, the bitrate it aims for and keeps under, kbps: the
    /// largest size's in a stream of several (`adaptive`). Null copied.
    kbps: Option<u32>,
    /// Converted, what it comes out as: `sdr`, `hdr10` or `hlg`. Null
    /// copied.
    dynamic_range: Option<String>,
    /// HDR made SDR (tone mapped).
    tone_mapped: bool,
}

/// A stream's sound.
#[derive(Serialize, ToSchema)]
pub(crate) struct AudioOutput {
    /// Copied as it is, not converted.
    copied: bool,
    /// FFmpeg's name: what it's converted to (`aac`, `ac3`, `eac3`), or
    /// the file's own when copied; empty when not known.
    codec: String,
    /// Null when not known.
    channels: Option<i64>,
}

/// How a stream's HLS segments are packaged.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SegmentsOutput {
    /// MPEG-TS.
    Ts,
    /// Fragmented MP4.
    Fmp4,
}

impl From<&playback::StreamOut> for OutputAnswer {
    fn from(out: &playback::StreamOut) -> Self {
        Self {
            video: out.video.as_ref().map(|v| VideoOutput {
                copied: v.copied,
                codec: v.codec.clone(),
                width: v.width,
                height: v.height,
                kbps: v.kbps,
                dynamic_range: v.dynamic_range.map(|r| r.as_str().to_owned()),
                tone_mapped: v.tone_mapped,
            }),
            audio: out.audio.as_ref().map(|a| AudioOutput {
                copied: a.copied,
                codec: a.codec.clone(),
                channels: a.channels,
            }),
            segments: match out.segments {
                playback::output::SegmentFormat::Ts => SegmentsOutput::Ts,
                playback::output::SegmentFormat::Fmp4 => SegmentsOutput::Fmp4,
            },
        }
    }
}

/// A part of the copy that plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct PartAnswer {
    /// Played as it is, the part's file, keyed as `url` is; null for a
    /// stream, which joins the parts.
    url: Option<String>,
    /// Where it starts in the copy's timeline, in milliseconds.
    start_ms: i64,
    /// How long it is, in milliseconds; null when not known.
    duration_ms: Option<i64>,
    /// What the stream that joins the parts sends in this one; null for a
    /// copy of one file, or played as it is.
    output: Option<OutputAnswer>,
    /// Its file as it is, with the audio track of its own that plays; null
    /// for a copy of one file, or where it wasn't read.
    source: Option<SourceView>,
}

/// The subtitles a session shows.
#[derive(Serialize, ToSchema)]
pub(crate) struct SubtitlesAnswer {
    /// The track, by its stream index.
    track: i64,
    delivery: SubtitleDelivery,
    /// For `beside`: the subtitles as WebVTT, keyed as the stream is. An
    /// answer with `X-Bosh-Complete: 0` has the cues read so far: ask
    /// again for the rest.
    url: Option<String>,
}

/// How subtitles reach the player.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SubtitleDelivery {
    /// In the file played as it is: the player shows them itself.
    Embedded,
    /// At `url`, as WebVTT, beside the stream.
    Beside,
    /// Drawn into the video.
    Burned,
}

/// A subtitle track of a copy.
#[derive(Serialize, ToSchema)]
pub(crate) struct SubtitleTrackInfo {
    /// Its stream index: what a play request's `subtitles` names.
    id: i64,
    /// FFprobe's name: `subrip`, `ass`, `mov_text`, `webvtt`,
    /// `hdmv_pgs_subtitle`, `dvd_subtitle`, `dvb_subtitle`…
    codec: String,
    /// As the file names it (`eng`, `fre`…); null when undetermined.
    language: Option<String>,
    title: Option<String>,
    /// Shown for what's spoken in another language than the audio's.
    forced: bool,
    /// The file marks it to show.
    default: bool,
    /// For the deaf and hard of hearing (SDH): as the file marks it, else
    /// as its title says.
    hearing_impaired: bool,
    /// A commentary's subtitles: as the file marks it, else as its title
    /// says.
    commentary: bool,
    /// Pictures rather than text: they're drawn into the video where the
    /// player doesn't show them.
    picture: bool,
    /// A subtitle file beside the video, rather than a track in it.
    external: bool,
    /// The marks its label names after its language and title, in order:
    /// `forced`, `hearing_impaired`, `commentary`, each it has that its
    /// title doesn't already say (web.md#the-player).
    label_marks: Vec<TrackMark>,
}

/// A mark a track's label names: "English 5.1 · Audio description".
#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TrackMark {
    AudioDescription,
    Commentary,
    HearingImpaired,
    Original,
    Forced,
}

impl From<playback::offered::Mark> for TrackMark {
    fn from(mark: playback::offered::Mark) -> Self {
        use playback::offered::Mark;
        match mark {
            Mark::AudioDescription => Self::AudioDescription,
            Mark::Commentary => Self::Commentary,
            Mark::HearingImpaired => Self::HearingImpaired,
            Mark::Original => Self::Original,
            Mark::Forced => Self::Forced,
        }
    }
}

impl From<&playback::SubtitleTrack> for SubtitleTrackInfo {
    fn from(t: &playback::SubtitleTrack) -> Self {
        Self {
            id: t.index,
            codec: t.codec.clone(),
            language: t.language.clone(),
            title: t.title.clone(),
            forced: t.forced,
            default: t.default,
            hearing_impaired: t.hearing_impaired,
            commentary: t.commentary,
            picture: !t.text,
            external: t.external,
            label_marks: t.label_marks.iter().copied().map(TrackMark::from).collect(),
        }
    }
}

/// The quality it plays at.
#[derive(Serialize, ToSchema)]
pub(crate) struct QualityAnswer {
    /// The quality chosen.
    chosen: QualityName,
    /// What plays: `original`, or a fixed quality.
    playing: QualityName,
    /// The fixed qualities the copy offers besides `original` and `auto`,
    /// in the menu's order, each named by the bitrate and lines it plays at
    /// for this copy.
    offered: Vec<OfferedQuality>,
    /// The server's own quality for the copy, when it converts the
    /// Original's video; `original` when the Original plays unconverted.
    server_choice: QualityName,
}

/// A quality a copy offers.
#[derive(Serialize, ToSchema)]
pub(crate) struct OfferedQuality {
    id: QualityName,
    /// Kilobits a second.
    kbps: u32,
    /// Its height in lines: 2160, 1080, 720 or 480, or the copy's own
    /// when shorter. Null when the copy's size isn't known: the quality is
    /// named by its bitrate alone.
    lines: Option<u32>,
}

impl Decision {
    fn new(played: Played) -> Self {
        Self {
            session: played.session,
            copy: played.copy,
            method: PlayMethod::of(played.method),
            url: format!("{STREAMS}/{}/{}", played.key, played.entry),
            parts: played
                .parts
                .iter()
                .map(|p| PartAnswer {
                    url: p.file.as_ref().map(|file| format!("{STREAMS}/{}/{file}", played.key)),
                    start_ms: p.start_ms,
                    duration_ms: p.duration_ms,
                    output: p.output.as_ref().map(OutputAnswer::from),
                    source: p.source.as_ref().map(SourceView::from),
                })
                .collect(),
            seekable: true,
            start_ms: played.start_ms,
            duration_ms: played.duration_ms,
            audio: played.audio,
            quality: QualityAnswer {
                chosen: QualityName::of(played.quality.chosen),
                playing: QualityName::fixed(played.quality.playing),
                offered: played
                    .quality
                    .offered
                    .iter()
                    .map(|o| OfferedQuality { id: QualityName::fixed(Some(o.id)), kbps: o.kbps, lines: o.lines })
                    .collect(),
                server_choice: QualityName::fixed(played.quality.server_choice),
            },
            adaptive: played.adaptive,
            original_only: played.original_only,
            reasons: played.reasons.iter().map(|r| r.as_str().to_owned()).collect(),
            subtitles: played.subtitles.as_ref().map(|s| SubtitlesAnswer {
                track: s.track,
                delivery: match s.delivery {
                    Delivery::Embedded => SubtitleDelivery::Embedded,
                    Delivery::Beside => SubtitleDelivery::Beside,
                    Delivery::Burned => SubtitleDelivery::Burned,
                },
                url: s.file.map(|file| format!("{STREAMS}/{}/{file}", played.key)),
            }),
            subtitle_tracks: played.subtitle_tracks.iter().map(SubtitleTrackInfo::from).collect(),
            output: played.output.as_ref().map(OutputAnswer::from),
            queue_kept: played.queue_kept,
            previews: played.previews.as_ref().map(|set| crate::background::previews_answer(STREAMS, &played.key, set)),
            markers: played
                .markers
                .iter()
                .map(|m| MarkerAnswer {
                    kind: match m.kind {
                        catalog::MarkerKind::Intro => MarkerKind::Intro,
                        catalog::MarkerKind::Credits => MarkerKind::Credits,
                    },
                    start_ms: m.start,
                    end_ms: m.end,
                })
                .collect(),
            chapters: played
                .chapters
                .iter()
                .map(|c| ChapterAnswer { start_ms: c.start, name: c.name.clone() })
                .collect(),
        }
    }
}

/// Plays a work, or one of its copies, on a device (playback.md#asking-to-play):
/// the server chooses the copy, decides how it plays from the device's
/// profile, and starts a session, ending the device's last one.
#[utoipa::path(
    post,
    path = "/play",
    operation_id = "play",
    tag = "playback",
    request_body = PlayBody,
    responses(
        (status = 200, description = "The decision", body = Decision),
        (status = 400, description = "The body isn't a play request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such work, or one the profile doesn't see", body = ApiError),
        (status = 422, description = "`not_playable`: no copy plays on this device; `details.reasons` says why", body = ApiError),
        (status = 429, description = "`limit_reached`: a stream or conversion limit (`no_conversion`: the profile's limits allow none, and no copy plays as it is); `details.limit` names it and `details.sessions` the profile's own sessions holding it. Or `too_many_requests`", body = ApiError),
        (status = 503, description = "Every copy is offline, or a stream is needed and the transcoder isn't running", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn play(
    State(state): State<AppState>,
    headers: HeaderMap,
    address: PeerAddress,
    body: Result<Json<PlayBody>, JsonRejection>,
) -> Response {
    let Some((viewer, sign_in)) = state.auth.signed_in(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "play.notARequest").into_response();
    };
    let Some(playback) = state.playback.get() else {
        return unavailable();
    };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    // What the person named the browser, for History.
    let named = crate::history::chosen_name(&state, viewer.account, body.device).await;
    let request = PlayRequest {
        no_copy: playback::NoCopy::default(),
        work: body.work,
        copy: body.copy,
        profile: body.profile.into_profile(),
        start_ms: body.start_ms,
        audio: body.audio,
        asked: body.method.map(|m| match m {
            AskedMethod::Direct => Asked::Direct,
            AskedMethod::Stream => Asked::Stream,
        }),
        replaces: body.replaces,
        keep_previous: body.keep_previous,
        carries: None,
        quality: body.quality.map(QualityName::quality),
        choose_quality: true,
        address: address.ip,
        subtitles: match body.subtitles {
            None => SubtitlesAsked::Unasked,
            Some(None) => SubtitlesAsked::Off,
            Some(Some(track)) => SubtitlesAsked::Track(track),
        },
        choose_subtitles: true,
        direct_only: false,
        limits: effective.into(),
        client: playback::Client {
            path_home: address.path_home,
            device: named.clone().unwrap_or_default(),
            account_device: Some(body.device),
            user_agent: headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).map(str::to_owned),
            sign_in,
            ..playback::Client::default()
        },
        queued: playback::Queued {
            entry: body.entry,
            from: body.from.map(|f| playback::SourceRef {
                kind: f.kind.kind(),
                id: f.id,
                at: f.at.and_then(|at| usize::try_from(at).ok()),
            }),
            autoplayed: body.autoplayed,
            queue_from: body.queue_from,
            ..playback::Queued::default()
        },
    };
    let who = Who { profile: viewer.profile, device: body.device };
    crate::history::describe_browser(&state, &headers, who, named).await;
    match playback.play(who, request).await {
        Ok(played) => {
            // One thing plays on a device: the channel it watched ends.
            if let Some(tuning) = state.tuning.get() {
                tuning.end_device(viewer.profile, body.device);
            }
            // Played before its seek previews were made: they're made now,
            // and come on the event stream (`previews_ready`).
            if played.previews.is_none() {
                tokio::spawn({
                    let (state, work) = (state.clone(), body.work);
                    async move { crate::background::opened(&state, work).await }
                });
            }
            Json(Decision::new(played)).into_response()
        }
        Err(err) => play_error(err),
    }
}

/// What a player may soon ask to play: as a play request says it.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ReadAheadBody {
    work: Uuid,
    /// The copy it would play; left out, the server chooses.
    copy: Option<Uuid>,
    /// The player's own id for the device it runs on.
    device: Uuid,
    /// What the device plays.
    profile: ProfileBody,
    /// Where it would start, in milliseconds; left out, the resume point.
    start_ms: Option<i64>,
    /// The audio track, by its stream index; left out, the server chooses.
    audio: Option<i64>,
    /// The quality; left out, the one chosen last on the device.
    quality: Option<QualityName>,
    /// The subtitle track, or null for none; left out, the profile's
    /// choice. Subtitles drawn in are read from their own file.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>)]
    subtitles: Option<Option<i64>>,
}

/// Reads ahead what playing a work would read first (playback.md#reading-ahead):
/// the transcoder reads the start of the file the server would play, from
/// where it would start, so that a play asked for soon after starts sooner
/// (a disk woken, the file's index read). Asked as a work's page opens and
/// as its Play is pointed at; it starts no session, so what the device
/// plays plays on. The reading goes on after the answer.
#[utoipa::path(
    post,
    path = "/play/ahead",
    operation_id = "read_ahead",
    tag = "playback",
    request_body = ReadAheadBody,
    responses(
        (status = 202, description = "The file is being read ahead"),
        (status = 204, description = "Nothing to read: read lately, played from elsewhere, or not played now"),
        (status = 400, description = "The body isn't a request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such work, or one the profile doesn't see", body = ApiError),
        (status = 429, description = "`too_many_requests`: counted with the profile's play requests", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn read_ahead(
    State(state): State<AppState>,
    headers: HeaderMap,
    address: PeerAddress,
    body: Result<Json<ReadAheadBody>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "play.notARequest").into_response();
    };
    let Some(playback) = state.playback.get() else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let request = PlayRequest {
        no_copy: playback::NoCopy::default(),
        work: body.work,
        copy: body.copy,
        profile: body.profile.into_profile(),
        start_ms: body.start_ms,
        audio: body.audio,
        asked: None,
        replaces: None,
        keep_previous: false,
        carries: None,
        quality: body.quality.map(QualityName::quality),
        choose_quality: true,
        address: address.ip,
        subtitles: match body.subtitles {
            None => SubtitlesAsked::Unasked,
            Some(None) => SubtitlesAsked::Off,
            Some(Some(track)) => SubtitlesAsked::Track(track),
        },
        choose_subtitles: true,
        direct_only: false,
        limits: effective.into(),
        client: playback::Client { path_home: address.path_home, ..playback::Client::default() },
        queued: playback::Queued::default(),
    };
    match playback.read_ahead(Who { profile: viewer.profile, device: body.device }, request).await {
        Ok(true) => StatusCode::ACCEPTED.into_response(),
        Err(PlayError::NotFound) => ApiError::not_found().into_response(),
        Err(err @ PlayError::TooMany) => play_error(err),
        Ok(false) => StatusCode::NO_CONTENT.into_response(),
        // Nothing that plays now, or a catalog that can't be read: a play
        // asked for says why.
        Err(err) => {
            tracing::debug!(work = %body.work, "nothing read ahead: {err:?}");
            StatusCode::NO_CONTENT.into_response()
        }
    }
}

/// Where a player is, and what it measured since its last report, for
/// Automatic (playback.md#automatic). Measure only while it plays or waits
/// for data to play (not paused, seeking or starting a stream); leave out
/// what it can't measure.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ReportBody {
    /// Its position, in milliseconds.
    position_ms: i64,
    state: ReportState,
    /// Milliseconds loaded ahead of the position.
    buffered_ms: Option<i64>,
    /// Waits for data that ended since the last report (at most 32).
    #[serde(default)]
    waits: Vec<WaitBody>,
    /// A wait for data under way.
    waiting: Option<WaitBody>,
    /// Seconds of video arriving a second, over the last 20 seconds.
    delivery: Option<f64>,
    /// What it downloaded since the last report.
    downloaded: Option<DownloadedBody>,
    /// Frames dropped, and frames shown and dropped, since the last report.
    dropped_frames: Option<u64>,
    frames: Option<u64>,
    /// Decoder errors since the last report.
    decoder_errors: Option<u32>,
    /// Someone touched the player since its last report (a key, a tap):
    /// autoplay counts its titles in a row afresh.
    #[serde(default)]
    touched: bool,
}

/// A wait for data while the player was meant to play.
#[derive(Deserialize, ToSchema, Clone, Copy)]
pub(crate) struct WaitBody {
    /// How long it lasted, or has so far.
    duration_ms: i64,
    /// Milliseconds loaded ahead when it began.
    ahead_ms: Option<i64>,
}

/// Bytes downloaded, the milliseconds they took from each answer's first
/// byte, and how many answers.
#[derive(Deserialize, ToSchema, Clone, Copy)]
pub(crate) struct DownloadedBody {
    bytes: u64,
    ms: u64,
    count: u32,
}

/// Waits a report carries at most.
const WAITS_AT_MOST: usize = 32;
/// A wait, or what's loaded ahead, is counted up to a day.
const MS_AT_MOST: i64 = 86_400_000;

impl ReportBody {
    /// What it measured, bounded.
    fn measures(&self) -> Measures {
        let ms = |n: i64| n.clamp(0, MS_AT_MOST);
        let wait = |w: &WaitBody| Wait { duration_ms: ms(w.duration_ms), ahead_ms: w.ahead_ms.map(ms) };
        Measures {
            buffered_ms: self.buffered_ms.map(ms),
            waits: self.waits.iter().take(WAITS_AT_MOST).map(wait).collect(),
            waiting: self.waiting.as_ref().map(wait),
            delivery: self.delivery.filter(|d| d.is_finite() && *d >= 0.0).map(|d| d.min(1_000.0)),
            downloaded: self.downloaded.map(|d| Downloaded { bytes: d.bytes, ms: d.ms, count: d.count }),
            dropped_frames: self.dropped_frames,
            frames: self.frames,
            decoder_errors: self.decoder_errors,
        }
    }
}

#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReportState {
    Playing,
    Paused,
    Buffering,
    /// The player stopped: the session ends.
    Stopped,
}

/// The answer to a report. Stops from a remote come in it later.
#[derive(Serialize, ToSchema)]
pub(crate) struct ReportAnswer {
    /// A step of Automatic: play again at `quality`, with `replaces` this
    /// session and `quality: "auto"`. Said again in each answer until then.
    change: Option<QualityChange>,
    /// What plays next, from 30 seconds before the end (playback.md#the-queue):
    /// played with `replaces` this session and its `entry`.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<NextAnswer>,
}

/// What plays next, near the end.
#[derive(Serialize, ToSchema)]
pub(crate) struct NextAnswer {
    entry: crate::queue::EntryAnswer,
    /// From the source (the show, playlist or collection), rather than Up
    /// next.
    from_source: bool,
    /// Count down `count_s` seconds, with Play now and Stay, then play it.
    /// False: offer it and wait (autoplay off, or Still watching?).
    autoplay: bool,
    count_s: u32,
    /// Three titles played on their own in a row: ask "Still watching?"
    /// and wait for a press.
    still_watching: bool,
}

/// A step of Automatic.
#[derive(Serialize, ToSchema)]
pub(crate) struct QualityChange {
    /// What plays next: `original`, or a fixed quality.
    quality: QualityName,
    /// Why it goes down: `network` (for the connection) or `device` (the
    /// device fell behind); null for a step back up.
    reason: Option<LoweredFor>,
}

#[derive(Serialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LoweredFor {
    Network,
    Device,
}

/// A player's report (playback.md#sessions): every 10 seconds while it
/// plays, and on a pause, a seek and a stop. A session without one for 90
/// seconds ends.
#[utoipa::path(
    post,
    path = "/playback/{id}/report",
    operation_id = "report_playback",
    tag = "playback",
    params(("id" = Uuid, Path, description = "The session's id")),
    request_body = ReportBody,
    responses(
        (status = 200, description = "Taken", body = ReportAnswer),
        (status = 400, description = "The body isn't a report", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "No such session of the profile's", body = ApiError),
        (status = 410, description = "The session ended. Stopped by an administrator in Activity, `details.stopped_by` names them and `details.message` is their message (plain text, or null)", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn report(
    State(state): State<AppState>,
    address: PeerAddress,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<ReportBody>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "play.notAReport").into_response();
    };
    let Some(playback) = state.playback.get() else {
        return unavailable();
    };
    let report = Report {
        measures: body.measures(),
        position_ms: body.position_ms,
        state: match body.state {
            ReportState::Playing => PlayState::Playing,
            ReportState::Paused => PlayState::Paused,
            ReportState::Buffering => PlayState::Buffering,
            ReportState::Stopped => PlayState::Stopped,
        },
        touched: body.touched,
    };
    if let Some(ip) = address.ip {
        playback.seen_from(viewer.profile, id, ip, address.path_home);
    }
    match playback.report(viewer.profile, id, report).await {
        Ok(reported) => Json(ReportAnswer {
            change: reported.change.map(|c| QualityChange {
                quality: QualityName::fixed(c.quality),
                reason: c.reason.map(|r| match r {
                    Lowered::Network => LoweredFor::Network,
                    Lowered::Device => LoweredFor::Device,
                }),
            }),
            next: reported.next.map(|n| NextAnswer {
                entry: crate::queue::entry_answer(&n.entry),
                from_source: n.from_source,
                autoplay: n.autoplay,
                count_s: playback::AUTOPLAY_COUNT_S,
                still_watching: n.still_watching,
            }),
        })
        .into_response(),
        Err(PlayError::Gone) => match playback.stopped_note(viewer.profile, id) {
            Some(note) => ApiError::new(ErrorCode::Gone, "play.stoppedByAdministrator")
                .with_details(serde_json::json!({ "stopped_by": note.by, "message": note.message }))
                .into_response(),
            None => gone(),
        },
        Err(err) => play_error(err),
    }
}

/// A player's last position, sent with a request that ends what it plays
/// for (signing out, switching profile): its stop report, which after the
/// request would be refused.
#[derive(Deserialize, ToSchema, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub(crate) struct LastPosition {
    /// The playback session.
    id: Uuid,
    /// Where it stopped.
    position_ms: i64,
}

/// Stops `last`'s session at its position, as a stop report would. A
/// session gone, or not the profile's, is let be: the request it came with
/// goes on.
pub(crate) async fn stop_at(state: &AppState, profile: Uuid, last: Option<LastPosition>) {
    let (Some(last), Some(playback)) = (last, state.playback.get()) else { return };
    let report = Report {
        measures: Measures::default(),
        position_ms: last.position_ms,
        state: PlayState::Stopped,
        touched: false,
    };
    if let Err(err) = playback.report(profile, last.id, report).await {
        tracing::debug!("a last position wasn't taken: {err}");
    }
}

/// A session's stream (playback.md#streams): its file, with ranges, or its
/// HLS playlists and segments. The key is the session's own; it takes no
/// cookie or token, and answers any origin.
#[utoipa::path(
    get,
    path = "/streams/{key}/{file}",
    operation_id = "get_stream",
    tag = "playback",
    params(
        ("key" = String, Path, description = "The session's stream key"),
        ("file" = String, Path, description = "The file, as the decision's `url`, its subtitles' `url`, its previews' `sheets` or a playlist names it"),
        ("Range" = Option<String>, Header, description = "One range of bytes, for the file of a direct play"),
    ),
    responses(
        (status = 200, description = "The file, a playlist, a segment, subtitles as WebVTT (`X-Bosh-Complete: 0` when more are to come), or a sheet of seek previews as JPEG", content_type = "application/octet-stream", body = Vec<u8>),
        (status = 206, description = "The range asked for", content_type = "application/octet-stream", body = Vec<u8>),
        (status = 404, description = "No such stream or file", body = ApiError),
        (status = 410, description = "The session ended", body = ApiError),
        (status = 416, description = "The range is past the end", body = ApiError),
        (status = 503, description = "The stream can't be made now", body = ApiError),
    ),
    extensions(("x-access" = json!("key"))),
)]
pub(crate) async fn stream(
    State(state): State<AppState>,
    method: Method,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
) -> Response {
    let mut response = match path {
        Ok(Path((key, file))) => serve(&state, &method, &headers, &key, &file).await,
        Err(_) => ApiError::not_found().into_response(),
    };
    keyed_cors(response.headers_mut());
    response
}

/// A keyed address answers any origin: the key is what opens it.
pub(crate) fn keyed_cors(headers: &mut HeaderMap) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("content-length, content-range, accept-ranges, x-bosh-complete"),
    );
}

/// The bytes a request's `Range` asks of a file `size` bytes long: `None`
/// for the whole file, or the 416 answer for a range past its end.
pub(crate) fn wanted(headers: &HeaderMap, size: u64) -> Result<Option<Range<u64>>, Box<Response>> {
    match headers.get(header::RANGE).map(|v| range(v.as_bytes(), size)) {
        None | Some(Ranged::Whole) => Ok(None),
        Some(Ranged::Part(part)) => Ok(Some(part)),
        Some(Ranged::Past) => {
            let mut response = ApiError::new(ErrorCode::BadRequest, "play.rangePastTheEnd").into_response();
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            Err(Box::new(response))
        }
    }
}

/// A file's answer: the whole of it (200) or the range asked for (206),
/// with its type, length and range.
pub(crate) fn file_answer(body: Body, size: u64, part: Option<&Range<u64>>, content_type: &'static str) -> Response {
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(part.map_or(size, |p| p.end - p.start)));
    if let Some(part) = part {
        if let Ok(value) = HeaderValue::from_str(&format!("bytes {}-{}/{size}", part.start, part.end - 1)) {
            headers.insert(header::CONTENT_RANGE, value);
        }
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    response
}

async fn serve(state: &AppState, method: &Method, headers: &HeaderMap, key: &str, file: &str) -> Response {
    let Some(playback) = state.playback.get() else {
        return unavailable();
    };
    let answer = match playback.stream(key, file).await {
        Ok(answer) => answer,
        Err(StreamError::NotFound) => return ApiError::not_found().into_response(),
        Err(StreamError::Gone) => return gone(),
        Err(StreamError::Unavailable(why)) => {
            tracing::warn!("a stream can't be made: {why}");
            return ApiError::new(ErrorCode::Unavailable, "play.streamNotMade").into_response();
        }
    };
    match answer {
        StreamAnswer::Hls { content_type, length, body } => {
            let mut response =
                Response::new(if method == Method::HEAD { Body::empty() } else { Body::from_stream(body) });
            let headers = response.headers_mut();
            if let Ok(value) = HeaderValue::from_str(&content_type) {
                headers.insert(header::CONTENT_TYPE, value);
            }
            if let Some(length) = length {
                headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
            }
            response
        }
        StreamAnswer::Picture { body } => {
            let length = body.len();
            let mut response = Response::new(if method == Method::HEAD { Body::empty() } else { Body::from(body) });
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            // Its address is the session's alone, and ends with it.
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
            response
        }
        StreamAnswer::Subtitles { length, complete, body } => {
            let mut response =
                Response::new(if method == Method::HEAD { Body::empty() } else { Body::from_stream(body) });
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/vtt; charset=utf-8"));
            // Read again as more cues come.
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            headers.insert(
                header::HeaderName::from_static("x-bosh-complete"),
                HeaderValue::from_static(if complete { "1" } else { "0" }),
            );
            if let Some(length) = length {
                headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
            }
            response
        }
        StreamAnswer::File { source, path, size, content_type, cut } => {
            let range = match wanted(headers, size) {
                Ok(range) => range,
                Err(response) => return *response,
            };
            let body = if method == Method::HEAD {
                Body::empty()
            } else {
                match source.read(&path, range.clone()).await {
                    // Stopped short once its session is cut off.
                    Ok(bytes) => Body::from_stream(cut.guard(bytes.map_err(io::Error::other))),
                    Err(SourceError::NotFound) => return ApiError::not_found().into_response(),
                    Err(err) => {
                        tracing::warn!("a stream's file can't be read: {err}");
                        return ApiError::new(ErrorCode::Unavailable, "play.fileUnreadable").into_response();
                    }
                }
            };
            file_answer(body, size, range.as_ref(), content_type)
        }
    }
}

/// What a `Range` header asks of a file `size` bytes long.
#[derive(Debug, PartialEq, Eq)]
enum Ranged {
    /// The whole file: no range it can take (several ranges, another
    /// unit, one it can't read), which the server may ignore (RFC 9110).
    Whole,
    /// These bytes, the end exclusive.
    Part(Range<u64>),
    /// It starts past the end.
    Past,
}

/// One range of bytes: `bytes=0-499`, `bytes=500-`, `bytes=-500`.
fn range(value: &[u8], size: u64) -> Ranged {
    let Ok(value) = std::str::from_utf8(value) else { return Ranged::Whole };
    let Some(spec) = value.trim().strip_prefix("bytes=") else { return Ranged::Whole };
    if spec.contains(',') {
        return Ranged::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else { return Ranged::Whole };
    let number = |s: &str| -> Option<u64> {
        let s = s.trim();
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) { None } else { s.parse().ok() }
    };
    match (first.trim().is_empty(), last.trim().is_empty()) {
        // The last `n` bytes.
        (true, false) => match number(last) {
            Some(0) => Ranged::Past,
            Some(_) if size == 0 => Ranged::Past,
            Some(n) => Ranged::Part(size.saturating_sub(n)..size),
            None => Ranged::Whole,
        },
        (false, open) => {
            let Some(start) = number(first) else { return Ranged::Whole };
            let end = if open {
                size
            } else {
                match number(last) {
                    Some(last) if last >= start => last.saturating_add(1).min(size),
                    _ => return Ranged::Whole,
                }
            };
            if start >= size { Ranged::Past } else { Ranged::Part(start..end) }
        }
        (true, true) => Ranged::Whole,
    }
}

fn unavailable() -> Response {
    ApiError::new(ErrorCode::Unavailable, "play.notYet").into_response()
}

fn gone() -> Response {
    ApiError::new(ErrorCode::Gone, "play.ended").into_response()
}

/// "This can't play now", and why.
fn can_t_play_now(why: Unplayable) -> Text {
    Text::new("play.unavailable").with_words("why", Text::new(why.words()))
}

fn play_error(err: PlayError) -> Response {
    match err {
        PlayError::NotFound => ApiError::new(ErrorCode::NotFound, "play.notInYourLibraries").into_response(),
        PlayError::NotPlayable(reasons) => ApiError::new(ErrorCode::NotPlayable, "play.notPlayable")
            .with_details(serde_json::json!({ "reasons": reasons.iter().map(|r| r.as_str()).collect::<Vec<_>>() }))
            .into_response(),
        PlayError::Unavailable(why) => ApiError::new(ErrorCode::Unavailable, can_t_play_now(why))
            .with_details(serde_json::json!({ "why": why.as_str() }))
            .into_response(),
        PlayError::LimitReached { limit, sessions } => {
            let message = match limit {
                Limit::Streams => "play.limit.streams",
                Limit::Conversions | Limit::VideoConversions => "play.limit.conversions",
                Limit::NoVideoConversion => "play.limit.noVideoConversion",
                Limit::NoConversion => "play.limit.noConversion",
            };
            ApiError::new(ErrorCode::LimitReached, message)
                .with_details(serde_json::json!({ "limit": limit.as_str(), "sessions": sessions }))
                .into_response()
        }
        PlayError::Gone => gone(),
        PlayError::TooMany => {
            let mut response = ApiError::new(ErrorCode::TooManyRequests, "play.tooManyRequests").into_response();
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        PlayError::Catalog(err) => {
            tracing::error!("playing can't read or write the catalog: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_says_the_sound_its_streams_take() {
        use playback::output::SegmentFormat::{Fmp4, Ts};
        let said = |hls: serde_json::Value| {
            let body: ProfileBody = serde_json::from_value(serde_json::json!({ "hls": hls })).unwrap();
            body.into_profile()
        };
        let older = said(serde_json::json!({ "segments": ["fmp4"], "variants": true, "audio": ["eac3", "aac"] }));
        assert!(older.streams_audio("eac3", Fmp4) && !older.streams_audio("opus", Fmp4));
        let unknown = said(serde_json::json!({ "segments": ["fmp4"], "audio": ["mp4a.40.2"] }));
        assert!(unknown.streams_audio("aac", Fmp4) && !unknown.streams_audio("opus", Fmp4));
        // One that doesn't say takes whatever it decodes.
        assert!(said(serde_json::json!({ "segments": ["fmp4"] })).streams_audio("opus", Fmp4));
        // MP3 in MPEG-TS alone.
        let mp3 = said(serde_json::json!({ "audio": ["mp3", "aac"], "fmp4_audio": ["aac"] }));
        assert!(mp3.streams_audio("mp3", Ts) && !mp3.streams_audio("mp3", Fmp4));
    }

    #[test]
    fn a_stream_says_what_it_sends_as_it_is_named() {
        let out = playback::StreamOut {
            video: Some(playback::VideoOut {
                copied: false,
                codec: "h264".into(),
                width: Some(1920),
                height: Some(800),
                kbps: Some(11_808),
                dynamic_range: Some(transcoder_api::DynamicRange::Sdr),
                tone_mapped: true,
            }),
            audio: Some(playback::AudioOut { copied: false, codec: "eac3".into(), channels: Some(6) }),
            segments: playback::output::SegmentFormat::Fmp4,
        };
        let answer = serde_json::to_value(OutputAnswer::from(&out)).unwrap();
        assert_eq!(
            answer,
            serde_json::json!({
                "video": { "copied": false, "codec": "h264", "width": 1920, "height": 800, "kbps": 11808, "dynamic_range": "sdr", "tone_mapped": true },
                "audio": { "copied": false, "codec": "eac3", "channels": 6 },
                "segments": "fmp4",
            })
        );
    }

    #[test]
    fn ranges_of_one_part_are_taken() {
        assert_eq!(range(b"bytes=0-499", 1000), Ranged::Part(0..500));
        assert_eq!(range(b"bytes=500-", 1000), Ranged::Part(500..1000));
        assert_eq!(range(b"bytes=-200", 1000), Ranged::Part(800..1000));
        assert_eq!(range(b"bytes=-2000", 1000), Ranged::Part(0..1000));
        assert_eq!(range(b"bytes=900-5000", 1000), Ranged::Part(900..1000), "an end past the file's is its end");
        assert_eq!(range(b"bytes=1000-", 1000), Ranged::Past);
        assert_eq!(range(b"bytes=-0", 1000), Ranged::Past);
        assert_eq!(range(b"bytes=0-", 0), Ranged::Past);
    }

    #[test]
    fn subtitles_left_out_differ_from_none() {
        let body = |subtitles: &str| -> Option<Option<i64>> {
            let json = format!(
                r#"{{"work":"00000000-0000-0000-0000-000000000001","device":"00000000-0000-0000-0000-000000000002",
                    "profile":{{}}{subtitles}}}"#
            );
            serde_json::from_str::<PlayBody>(&json).unwrap().subtitles
        };
        assert_eq!(body(""), None);
        assert_eq!(body(r#","subtitles":null"#), Some(None));
        assert_eq!(body(r#","subtitles":3"#), Some(Some(3)));
    }

    #[test]
    fn ranges_it_cant_take_give_the_whole_file() {
        for value in ["bytes=0-1,5-9", "items=0-5", "bytes=5-1", "bytes=a-b", "bytes=-", "bytes=+1-2", "0-5"] {
            assert_eq!(range(value.as_bytes(), 1000), Ranged::Whole, "{value}");
        }
        assert_eq!(range(&[0xff, 0xfe], 1000), Ranged::Whole);
    }
}
