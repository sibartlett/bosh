//! An item's media sources (jellyfin.md#playing): its copies, their tracks
//! as apps name them, and their seek previews (jellyfin.md#trickplay).

use std::collections::{BTreeMap, HashMap};

use catalog::CopyToPlay;
use serde::Serialize;
use transcoder_api::{DynamicRange, MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use super::{Fields, Item, Listed, TICKS_PER_MS};
use crate::ids::hex;
use crate::{Caller, Jellyfin, JfResult};

/// A set of seek previews (`TrickplayInfoDto`): one thumbnail's pixels,
/// a sheet's columns and rows, the thumbnails in all, the milliseconds
/// between them, and the bits a second the sheets take over the time they
/// cover (Jellyfin's largest sheet's, here the whole set's).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct TrickplayInfo {
    pub(crate) width: i64,
    pub(crate) height: i64,
    pub(crate) tile_width: i64,
    pub(crate) tile_height: i64,
    pub(crate) thumbnail_count: i64,
    pub(crate) interval: i64,
    pub(crate) bandwidth: i64,
}

impl TrickplayInfo {
    /// As Jellyfin gives a set made: its bandwidth from the set's bytes
    /// over its time (only the whole set's are kept).
    pub(crate) fn of(set: &catalog::PreviewSet) -> Self {
        // Jellyfin's is the largest sheet's bits over the time it covers;
        // only the set's bytes are kept, so the set's over its time, which
        // a part-filled last sheet doesn't lower.
        let seconds = (set.interval_ms as f64 / 1000.0) * set.held() as f64;
        let bandwidth = if seconds > 0.0 { (set.bytes as f64 * 8.0 / seconds).ceil() as i64 } else { 0 };
        Self {
            width: set.width,
            height: set.height,
            tile_width: set.columns,
            tile_height: set.rows,
            thumbnail_count: set.held(),
            interval: set.interval_ms,
            bandwidth,
        }
    }
}

/// A copy of a work as a media source.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaSource {
    pub(crate) protocol: &'static str,
    pub(crate) id: String,
    pub(crate) path: String,
    #[serde(rename = "Type")]
    pub(crate) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) container: Option<String>,
    pub(crate) size: i64,
    pub(crate) name: String,
    pub(crate) is_remote: bool,
    pub(crate) e_tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) run_time_ticks: Option<i64>,
    pub(crate) read_at_native_framerate: bool,
    pub(crate) ignore_dts: bool,
    pub(crate) ignore_index: bool,
    pub(crate) gen_pts_input: bool,
    pub(crate) supports_transcoding: bool,
    pub(crate) supports_direct_stream: bool,
    pub(crate) supports_direct_play: bool,
    pub(crate) is_infinite_stream: bool,
    pub(crate) requires_opening: bool,
    pub(crate) requires_closing: bool,
    pub(crate) requires_looping: bool,
    pub(crate) supports_probing: bool,
    pub(crate) video_type: &'static str,
    pub(crate) media_streams: Vec<Stream>,
    pub(crate) media_attachments: [(); 0],
    pub(crate) formats: [(); 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bitrate: Option<i64>,
    pub(crate) required_http_headers: BTreeMap<String, String>,
    pub(crate) transcoding_sub_protocol: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transcoding_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transcoding_container: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_audio_stream_index: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_subtitle_stream_index: Option<i64>,
}

/// A track of a media source.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Stream {
    #[serde(rename = "Type")]
    pub(crate) kind: &'static str,
    pub(crate) index: i64,
    codec: String,
    /// FFprobe's name for its codec, which playback's profiles use.
    #[serde(skip)]
    pub(crate) probe_codec: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    display_title: String,
    is_default: bool,
    is_forced: bool,
    is_hearing_impaired: bool,
    is_interlaced: bool,
    pub(crate) is_external: bool,
    pub(crate) is_text_subtitle_stream: bool,
    pub(crate) supports_external_stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_depth: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    real_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    average_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pixel_format: Option<String>,
    video_range: &'static str,
    video_range_type: &'static str,
    audio_spatial_format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) delivery_method: Option<&'static str>,
    #[serde(rename = "DeliveryUrl", skip_serializing_if = "Option::is_none")]
    pub(crate) delivery_url: Option<String>,
}

/// The profile's audio and subtitle settings, and the subtitles it chose
/// for a listing's works: read once for the listing, when an item first
/// needs them.
pub(super) struct ListingTracks {
    settings: catalog::TracksWanted,
    chosen: HashMap<Uuid, catalog::SubtitleChoice>,
}

/// A movie's or an episode's copies as its media sources, the first's
/// file and tracks as the item's, as `fields` asks; and their seek
/// previews, by media source id. The version it was asked for as is first,
/// its length the item's. `tracks` are the listing's, read on
/// first need for all its `works`.
#[allow(clippy::too_many_arguments, reason = "a listing's state, passed down")]
pub(super) async fn sources(
    jellyfin: &Jellyfin,
    caller: &Caller,
    listed: &Listed,
    fields: Fields,
    tracks: &mut Option<ListingTracks>,
    works: &[Uuid],
    item: &mut Item,
) -> JfResult<()> {
    let work = listed.id;
    let Some(mut full) = jellyfin.inner.catalog.work_to_play(&caller.limits.access, work).await? else {
        return Ok(());
    };
    if let Some(at) = listed.version.and_then(|version| full.copies.iter().position(|c| c.id == version)) {
        full.copies[..=at].rotate_right(1);
        if let Some(duration) = full.copies[0].duration {
            item.run_time_ticks = Some(duration * TICKS_PER_MS);
        }
    }
    if fields.trickplay {
        item.trickplay = trickplay(jellyfin, caller, work, &full.copies).await?;
    }
    if !fields.sources {
        return Ok(());
    }
    let catalog = &jellyfin.inner.catalog;
    let tracks = match tracks {
        Some(tracks) => tracks,
        None => {
            let profile = caller.token.profile;
            let chosen = playback::subtitles::chosen_of(catalog, profile, works).await;
            tracks.insert(ListingTracks { settings: catalog.tracks_wanted(profile).await, chosen })
        }
    };
    let audio = tracks.settings.audio.languages(full.original_language.as_deref());
    let subtitles =
        playback::subtitles::Wanted::kept(tracks.chosen.get(&work).cloned(), tracks.settings.subtitles.clone());
    let sources: Vec<MediaSource> =
        full.copies.iter().map(|copy| media_source(jellyfin, caller, &full, copy, &audio, &subtitles)).collect();
    if let Some(first) = sources.first() {
        item.path = Some(first.path.clone());
        item.container = first.container.clone();
        item.media_streams = Some(first.media_streams.clone());
    }
    item.media_sources = Some(sources);
    Ok(())
}

/// The seek previews of `copies`, as `Trickplay` gives them: by media
/// source id, then by width (the one the server makes). Copies of one file
/// with previews made; `None` when none has, as apps take that as nothing
/// to show (jellyfin.md#trickplay).
pub(crate) async fn trickplay(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: Uuid,
    copies: &[CopyToPlay],
) -> JfResult<Option<BTreeMap<String, BTreeMap<String, TrickplayInfo>>>> {
    let files: Vec<Uuid> =
        copies.iter().filter_map(|c| if let [part] = c.parts.as_slice() { Some(part.file) } else { None }).collect();
    let made = jellyfin.inner.catalog.previews_of_files(&files).await?;
    let mut by_source = BTreeMap::new();
    for copy in copies {
        let [part] = copy.parts.as_slice() else { continue };
        let Some(set) = made.get(&part.file) else { continue };
        let id = jellyfin.inner.keys.media_source(caller.token.id, copy.id);
        let mut widths = BTreeMap::new();
        widths.insert(set.width.to_string(), TrickplayInfo::of(set));
        if let Some(player) = jellyfin.inner.syncplay.bound(caller.token.id) {
            for stream in player.preview_sources(jellyfin, work, copy.id) {
                by_source.insert(stream, widths.clone());
            }
        }
        by_source.insert(id, widths);
    }
    Ok((!by_source.is_empty()).then_some(by_source))
}

/// Jellyfin's container names.
fn container_name(container: &str) -> String {
    match container {
        c if c.starts_with("matroska") => "mkv".into(),
        c if c.starts_with("mov,mp4") || c == "mov" => "mp4".into(),
        "mpegts" => "ts".into(),
        c => c.split(',').next().unwrap_or(c).to_owned(),
    }
}

/// A copy as a media source, its id made for the caller's sign-in. Played
/// as it is unless `PlaybackInfo` decides otherwise; a copy of several
/// parts never is, as an app plays one file: its stream joins them
/// (jellyfin.md#playing). Its path is the first file's name alone, never
/// where it is. Its tracks are `work`'s original where the file marks none
/// and they're in its original language (playback.md#audio).
pub(crate) fn media_source(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: &catalog::WorkToPlay,
    copy: &CopyToPlay,
    audio_languages: &[String],
    subtitles: &playback::subtitles::Wanted,
) -> MediaSource {
    let id = jellyfin.inner.keys.media_source(caller.token.id, copy.id);
    jellyfin.plays().source_given(&id, caller.token.id, work.id, copy.id);
    let part = copy.parts.first();
    // The subtitle files beside it are tracks too, numbered as playback
    // numbers them.
    let info: Option<MediaInfo> = part.and_then(|p| playback::offered::media(p, work.original_language.as_deref()));
    let streams = info.as_ref().map(|i| i.streams.iter().map(stream).collect()).unwrap_or_default();
    let (audio, subtitle) =
        info.as_ref().map(|i| playback::offered::defaults(i, subtitles, audio_languages)).unwrap_or_default();
    let file_name = part.and_then(|p| p.path.rsplit('/').next()).unwrap_or(&work.title).to_owned();
    let stem = file_name.rsplit_once('.').map_or(file_name.as_str(), |(stem, _)| stem).to_owned();
    let one_file = copy.parts.len() <= 1;
    MediaSource {
        protocol: "File",
        id,
        path: format!("/{file_name}"),
        kind: "Default",
        container: part.and_then(|p| p.container.as_deref()).map(container_name),
        size: copy.parts.iter().map(|p| p.size).sum(),
        name: copy.edition.clone().unwrap_or(stem),
        is_remote: false,
        e_tag: hex(copy.id),
        run_time_ticks: copy.duration.map(|d| d * TICKS_PER_MS),
        read_at_native_framerate: false,
        ignore_dts: false,
        ignore_index: false,
        gen_pts_input: false,
        supports_transcoding: true,
        supports_direct_stream: one_file,
        supports_direct_play: one_file,
        is_infinite_stream: false,
        requires_opening: false,
        requires_closing: false,
        requires_looping: false,
        supports_probing: true,
        video_type: "VideoFile",
        media_streams: streams,
        media_attachments: [],
        formats: [],
        bitrate: info.as_ref().and_then(|i| i.bitrate),
        required_http_headers: BTreeMap::new(),
        transcoding_sub_protocol: "http",
        transcoding_url: None,
        transcoding_container: None,
        // The tracks the server plays unless asked: apps ask for them by
        // name.
        default_audio_stream_index: audio.map(|s| s.index),
        // Only the person's: apps send it back as the track asked for,
        // which a forced or flagged track isn't.
        default_subtitle_stream_index: subtitle.filter(|s| s.theirs).map(|s| s.track.index),
    }
}

/// Jellyfin's codec names: FFprobe's, but a few.
fn codec_name(codec: &str) -> String {
    match codec {
        "subrip" => "srt".into(),
        "hdmv_pgs_subtitle" => "pgssub".into(),
        "dvd_subtitle" => "dvdsub".into(),
        "dvb_subtitle" => "dvbsub".into(),
        c => c.to_ascii_lowercase(),
    }
}

/// Jellyfin's name for a video's dynamic range (`VideoRangeType`).
pub(crate) fn range_type(s: &MediaStream) -> &'static str {
    let plus = s.hdr10plus == Some(true);
    match s.dynamic_range.unwrap_or_default() {
        DynamicRange::Sdr => "SDR",
        DynamicRange::Hdr10 => "HDR10",
        DynamicRange::Hdr10plus => "HDR10Plus",
        DynamicRange::Hlg => "HLG",
        DynamicRange::DolbyVision => match (s.dv_profile, s.dv_bl_compat) {
            (Some(7), _) if plus => "DOVIWithELHDR10Plus",
            (Some(7), _) => "DOVIWithEL",
            (_, Some(1 | 6)) if plus => "DOVIWithHDR10Plus",
            (_, Some(1 | 6)) => "DOVIWithHDR10",
            (_, Some(2)) => "DOVIWithSDR",
            (_, Some(4)) => "DOVIWithHLG",
            _ => "DOVI",
        },
    }
}

/// A picture's size as its qualities are named, by their lines ([`playback::quality::lines`]), its width counted too: a 1920×800
/// film is "1080p". Smaller than 720p, by the lines it has, a wide one's as
/// a 16:9 picture's; with one side unknown, by none.
fn size_name(width: Option<i64>, height: Option<i64>) -> Option<String> {
    let size = playback::quality::CopySize { width, height, bitrate: None };
    let (long, short) = (width.max(height)?, width.min(height)?);
    Some(match size.lines()? {
        2160 => "4K".into(),
        lines @ (1080 | 720) => format!("{lines}p"),
        _ => format!("{}p", short.max((long * 9 + 8) / 16)),
    })
}

pub(crate) fn stream_title(s: &MediaStream) -> String {
    let mut parts: Vec<String> = Vec::new();
    match s.kind {
        StreamKind::Video => {
            parts.extend(size_name(s.width, s.height));
            parts.push(codec_name(&s.codec).to_uppercase());
            if s.dynamic_range.is_some_and(DynamicRange::is_hdr) {
                parts.push(range_type(s).to_owned());
            }
        }
        StreamKind::Audio | StreamKind::Subtitle => {
            parts.push(s.language.clone().unwrap_or_else(|| "Unknown".into()));
            parts.push(codec_name(&s.codec).to_uppercase());
            match (s.kind, s.channels) {
                (StreamKind::Audio, Some(1)) => parts.push("Mono".into()),
                (StreamKind::Audio, Some(2)) => parts.push("Stereo".into()),
                (StreamKind::Audio, Some(6)) => parts.push("5.1".into()),
                (StreamKind::Audio, Some(8)) => parts.push("7.1".into()),
                (StreamKind::Audio, Some(n)) => parts.push(format!("{n} ch")),
                _ => {}
            }
            if s.forced {
                parts.push("Forced".into());
            }
            // Jellyfin's streams have no flag for these: a track the file
            // marks so, but titles otherwise, says so here.
            if s.is_audio_description() && !s.titled_audio_description() {
                parts.push("Audio Description".into());
            }
            if s.is_commentary() && !s.titled_commentary() {
                parts.push("Commentary".into());
            }
        }
    }
    let base = parts.join(" - ");
    match &s.title {
        Some(title) if !title.trim().is_empty() && s.kind != StreamKind::Video => format!("{title} - {base}"),
        _ => base,
    }
}

fn stream(s: &MediaStream) -> Stream {
    let text = s.kind == StreamKind::Subtitle
        && s.text_based.unwrap_or_else(|| transcoder_api::is_text_subtitle_codec(&s.codec));
    let video = s.kind == StreamKind::Video;
    let hdr = s.dynamic_range.is_some_and(DynamicRange::is_hdr);
    Stream {
        kind: match s.kind {
            StreamKind::Video => "Video",
            StreamKind::Audio => "Audio",
            StreamKind::Subtitle => "Subtitle",
        },
        index: s.index,
        codec: codec_name(&s.codec),
        probe_codec: s.codec.clone(),
        language: s.language.clone(),
        title: s.title.clone(),
        display_title: stream_title(s),
        is_default: s.default,
        is_forced: s.forced,
        is_hearing_impaired: s.is_hearing_impaired(),
        is_interlaced: s.interlaced.unwrap_or(false),
        is_external: s.external,
        is_text_subtitle_stream: text,
        // `PlaybackInfo` says which one comes beside the stream.
        supports_external_stream: false,
        profile: s.profile.clone(),
        level: s.level.map(|l| l as f64),
        width: s.width,
        height: s.height,
        bit_rate: s.bitrate,
        // The depth the server decides by, where the probe gave none: apps
        // decide (which version plays as it is, what a download takes) and
        // label by this field.
        bit_depth: if video { s.video_bit_depth() } else { s.bit_depth },
        real_frame_rate: s.frame_rate,
        average_frame_rate: s.frame_rate,
        pixel_format: s.pix_fmt.clone(),
        video_range: match (video, hdr) {
            (false, _) => "Unknown",
            (true, true) => "HDR",
            (true, false) => "SDR",
        },
        video_range_type: if video { range_type(s) } else { "Unknown" },
        audio_spatial_format: "None",
        channels: s.channels,
        channel_layout: s.channel_layout.clone(),
        sample_rate: s.sample_rate,
        // Listed, a track of the file's shows from it; how a file beside it
        // comes is for `PlaybackInfo` to say.
        delivery_method: (s.kind == StreamKind::Subtitle && !s.external).then_some("Embed"),
        delivery_url: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_marked_as_audio_description_says_so_once() {
        let audio = |title: Option<&str>| MediaStream {
            index: 1,
            kind: StreamKind::Audio,
            codec: "aac".into(),
            language: Some("eng".into()),
            title: title.map(str::to_owned),
            channels: Some(2),
            audio_description: true,
            ..Default::default()
        };
        assert_eq!(stream_title(&audio(None)), "eng - AAC - Stereo - Audio Description");
        assert_eq!(stream_title(&audio(Some("Audio Description"))), "Audio Description - eng - AAC - Stereo");
    }

    #[test]
    fn marked_commentary_and_sdh_reach_the_apps() {
        let commentary = MediaStream {
            kind: StreamKind::Audio,
            codec: "aac".into(),
            channels: Some(2),
            commentary: true,
            ..Default::default()
        };
        assert_eq!(stream_title(&commentary), "Unknown - AAC - Stereo - Commentary");
        let sdh = MediaStream {
            kind: StreamKind::Subtitle,
            codec: "subrip".into(),
            hearing_impaired: true,
            ..Default::default()
        };
        assert!(stream(&sdh).is_hearing_impaired, "as the file marks it");
        let titled = MediaStream { title: Some("English SDH".into()), hearing_impaired: false, ..sdh };
        assert!(stream(&titled).is_hearing_impaired, "as its title says");
    }

    #[test]
    fn a_picture_is_named_by_its_width_too() {
        for (width, height, name) in [
            (3840, 2160, "4K - H264"),
            (3840, 1600, "4K - H264"),
            (2560, 1440, "1080p - H264"),
            (1920, 1080, "1080p - H264"),
            (1920, 800, "1080p - H264"),
            (1280, 720, "720p - H264"),
            (1280, 534, "720p - H264"),
            // 4:3, and portrait, whose lines are its width.
            (1440, 1080, "1080p - H264"),
            (960, 720, "720p - H264"),
            (640, 480, "480p - H264"),
            (720, 576, "576p - H264"),
            (1080, 1920, "1080p - H264"),
            (720, 1280, "720p - H264"),
            (608, 1080, "608p - H264"),
            // A wide one below 720p, as a 16:9 picture as wide.
            (854, 480, "480p - H264"),
            (854, 356, "480p - H264"),
        ] {
            let video = MediaStream {
                kind: StreamKind::Video,
                codec: "h264".into(),
                width: Some(width),
                height: Some(height),
                ..Default::default()
            };
            assert_eq!(stream_title(&video), name, "{width}x{height}");
        }
        let unsized_one = MediaStream { kind: StreamKind::Video, codec: "h264".into(), ..Default::default() };
        assert_eq!(stream_title(&unsized_one), "H264");
    }

    #[test]
    fn apps_get_the_depth_the_server_decides_by() {
        // HDR HEVC ffprobe gave no depth or profile for: 10 bits to the
        // server ([`MediaStream::video_bit_depth`]), so to the apps too,
        // which decide and label by `BitDepth`.
        let video = |codec: &str, depth: Option<i64>| MediaStream {
            kind: StreamKind::Video,
            codec: codec.into(),
            bit_depth: depth,
            dynamic_range: Some(DynamicRange::DolbyVision),
            ..Default::default()
        };
        assert_eq!(stream(&video("hevc", None)).bit_depth, Some(10));
        // The probe's depth stands, and other codecs and streams get none
        // made up.
        assert_eq!(stream(&video("hevc", Some(8))).bit_depth, Some(8));
        assert_eq!(stream(&video("h264", None)).bit_depth, None);
        let audio = MediaStream { kind: StreamKind::Audio, ..video("hevc", None) };
        assert_eq!(stream(&audio).bit_depth, None);
    }

    #[test]
    fn containers_and_codecs_take_jellyfins_names() {
        assert_eq!(container_name("matroska,webm"), "mkv");
        assert_eq!(container_name("mov,mp4,m4a"), "mp4");
        assert_eq!(container_name("mp4"), "mp4");
        assert_eq!(codec_name("subrip"), "srt");
        assert_eq!(codec_name("HEVC"), "hevc");
    }
}
