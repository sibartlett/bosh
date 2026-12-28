//! A Jellyfin app's `DeviceProfile` as the server's device profile
//! (jellyfin.md#playing, playback.md#device-profiles): its direct-play
//! profiles as what it plays, its first HLS transcoding profile as what it
//! takes converted, its codec profiles as limits. The decision is then
//! the server's own.
//!
//! An app that sends no profile (players built on mpv or VLC, Infuse) is
//! taken to play files as they are: it's asked to play directly.
//!
//! HDR stays HDR where a codec profile's `VideoRangeType` shows the range;
//! a profile that names no ranges has it tone mapped.
//!
//! Not yet: codec profiles' `ApplyConditions` (their limits apply to every
//! video of the codec, and its audio channels every track), and limits by
//! bitrate per codec.

use playback::profile::{DeviceProfile, Hdr, Hls, Segments, VideoDecoder};
use serde_json::Value;

use crate::client::field;

/// Every container, video and audio codec the server's profiles name: what
/// a direct-play profile without a list plays.
const CONTAINERS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "ts", "avi", "mpeg", "wmv", "flv", "ogg"];
pub(crate) const VIDEO_CODECS: &[&str] = &["h264", "hevc", "vp8", "vp9", "av1", "mpeg2video", "mpeg4", "vc1"];
pub(crate) const AUDIO_CODECS: &[&str] =
    &["aac", "mp3", "opus", "vorbis", "flac", "alac", "ac3", "eac3", "truehd", "dts", "pcm_s16le", "pcm_s24le", "mp2"];
/// The most audio channels a profile that says nothing of them plays.
const CHANNELS_UNSAID: u32 = 8;

/// Jellyfin's codec names as FFprobe's.
fn codec(name: &str) -> String {
    match name.trim().to_ascii_lowercase().as_str() {
        "h265" | "hevc" => "hevc".into(),
        "dca" | "dts" => "dts".into(),
        "mpeg2" => "mpeg2video".into(),
        "srt" | "subrip" => "subrip".into(),
        "vtt" | "webvtt" => "webvtt".into(),
        "pgs" | "pgssub" => "hdmv_pgs_subtitle".into(),
        "dvdsub" | "vobsub" => "dvd_subtitle".into(),
        "dvbsub" => "dvb_subtitle".into(),
        other => other.to_owned(),
    }
}

/// Jellyfin's container names as the probe's.
fn containers(name: &str) -> Vec<String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "matroska" | "mkv" => vec!["mkv".into()],
        "mp4" | "m4v" | "mov" => vec!["mp4".into(), "m4v".into(), "mov".into()],
        "mpegts" | "ts" | "m2ts" => vec!["ts".into()],
        other => vec![other.to_owned()],
    }
}

/// A profile's list: `"a,b"`.
fn names(value: Option<&Value>) -> Vec<String> {
    text(value)
        .map(|s| s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// A profile's value, written as text or as a number.
fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn push_new(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Profiles as FFprobe names them ("Main 10"): apps write them in lower
/// case, with or without their spaces.
fn ffprobe_profile(name: &str) -> String {
    const PROFILES: &[&str] = &[
        "Main",
        "Main 10",
        "Main Still Picture",
        "Rext",
        "Baseline",
        "Constrained Baseline",
        "High",
        "High 10",
        "High 4:2:2",
        "High 4:4:4 Predictive",
        "Profile 0",
        "Profile 1",
        "Profile 2",
        "Profile 3",
    ];
    let squeezed = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    let wanted = squeezed(name);
    PROFILES.iter().find(|p| squeezed(p) == wanted).map_or_else(|| name.trim().to_owned(), |p| (*p).to_owned())
}

/// The device's default when a playback request gives no bitrate.
pub(crate) fn max_bitrate(profile: &Value) -> Option<i64> {
    let value = field(profile, "MaxStreamingBitrate")?;
    value.as_i64().or_else(|| value.as_str()?.trim().parse().ok())
}

/// What the app asked for besides its profile.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Asked {
    /// `MaxStreamingBitrate`, in bits a second.
    pub(crate) max_bitrate: Option<i64>,
    pub(crate) max_width: Option<i64>,
    pub(crate) max_height: Option<i64>,
}

/// The app's `DeviceProfile` as the server's; `None` when it sent none, or
/// one that says nothing of what it plays (no direct-play profiles and no
/// transcoding profiles): it plays files as they are. One with
/// transcoding profiles and no direct-play profiles plays nothing as it is
/// (apps send it to have everything converted), and decodes what its HLS
/// profile names.
pub(crate) fn device_profile(profile: Option<&Value>, asked: Asked) -> Option<DeviceProfile> {
    let profile = profile?;
    let direct = array(field(profile, "DirectPlayProfiles"));
    let mut out = DeviceProfile { audio_channels: CHANNELS_UNSAID, audio_track_switching: true, ..Default::default() };
    let mut video_codecs: Vec<String> = Vec::new();
    if direct.is_empty() {
        // Nor any transcoding profile: it says nothing of what it plays.
        if array(field(profile, "TranscodingProfiles")).is_empty() {
            return None;
        }
        if let Some(hls) = hls_profile(profile) {
            names(field(hls, "VideoCodec")).iter().for_each(|c| push_new(&mut video_codecs, codec(c)));
            names(field(hls, "AudioCodec")).iter().for_each(|c| push_new(&mut out.audio_decode, codec(c)));
        }
    }
    for p in direct {
        let kind = text(field(p, "Type")).unwrap_or_else(|| "Video".into());
        if !kind.eq_ignore_ascii_case("video") {
            continue;
        }
        let listed = names(field(p, "Container"));
        if listed.is_empty() {
            CONTAINERS.iter().for_each(|c| push_new(&mut out.containers, (*c).to_owned()));
        }
        listed.iter().flat_map(|c| containers(c)).for_each(|c| push_new(&mut out.containers, c));
        let videos = names(field(p, "VideoCodec"));
        if videos.is_empty() {
            VIDEO_CODECS.iter().for_each(|c| push_new(&mut video_codecs, (*c).to_owned()));
        }
        videos.iter().for_each(|c| push_new(&mut video_codecs, codec(c)));
        let audios = names(field(p, "AudioCodec"));
        if audios.is_empty() {
            AUDIO_CODECS.iter().for_each(|c| push_new(&mut out.audio_decode, (*c).to_owned()));
        }
        audios.iter().for_each(|c| push_new(&mut out.audio_decode, codec(c)));
    }
    out.video = video_codecs
        .into_iter()
        .map(|codec| VideoDecoder {
            codec,
            max_width: asked.max_width,
            max_height: asked.max_height,
            max_bitrate: asked.max_bitrate,
            ..VideoDecoder::default()
        })
        .collect();
    let mut per_codec_channels: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    for p in array(field(profile, "CodecProfiles")) {
        let kind = text(field(p, "Type")).unwrap_or_default().to_ascii_lowercase();
        let codecs: Vec<String> = names(field(p, "Codec")).iter().map(|c| codec(c)).collect();
        for condition in array(field(p, "Conditions")) {
            let (Some(how), Some(property)) = (text(field(condition, "Condition")), text(field(condition, "Property")))
            else {
                continue;
            };
            let (how, property) = (how.to_ascii_lowercase(), property.to_ascii_lowercase());
            let value = text(field(condition, "Value")).unwrap_or_default();
            let number = value.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0);
            let at_most = matches!(how.as_str(), "lessthanequal" | "equals");
            // A video's audio: a limit for every codec is the device's
            // output's; a limit for codecs alone is kept for each (a track
            // of one with more channels is converted), and once every codec
            // it decodes has one, the largest of them is the output's. A
            // limit for some files only (a container, `ApplyConditions`) is
            // taken for all: a track converted needlessly, or in fewer
            // channels, beats one played with no sound.
            // Audio profiles are music's.
            if kind.starts_with("videoaudio") {
                if property == "audiochannels"
                    && at_most
                    && let Some(n) = number
                {
                    // A part of a channel is one.
                    let n = (n.ceil() as u32).max(1);
                    if codecs.is_empty() {
                        out.audio_channels = out.audio_channels.min(n);
                    }
                    for codec in &codecs {
                        let limit = per_codec_channels.entry(codec.clone()).or_insert(n);
                        *limit = (*limit).min(n);
                    }
                }
                continue;
            }
            if kind != "video" {
                continue;
            }
            if property == "videorangetype" && matches!(how.as_str(), "equals" | "equalsany") {
                for range in value.split('|') {
                    let range = range.trim().to_ascii_lowercase();
                    // `DOVIWith…` is Dolby Vision played as its base layer
                    // (playback checks a file's base layer), `DOVI` alone a
                    // Dolby Vision display.
                    let hdr = match range.as_str() {
                        "hdr10" | "doviwithhdr10" => Some(Hdr::Hdr10),
                        "hdr10plus" | "doviwithhdr10plus" => Some(Hdr::Hdr10Plus),
                        "hlg" | "doviwithhlg" => Some(Hdr::Hlg),
                        "dovi" => Some(Hdr::DolbyVision),
                        _ => None,
                    };
                    if let Some(hdr) = hdr
                        && !out.hdr.contains(&hdr)
                    {
                        out.hdr.push(hdr);
                    }
                }
                continue;
            }
            let lower = |was: Option<i64>| match (was, number.map(|n| n as i64)) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            for decoder in out.video.iter_mut().filter(|d| codecs.is_empty() || codecs.contains(&d.codec)) {
                match property.as_str() {
                    "videoprofile" if matches!(how.as_str(), "equals" | "equalsany") => {
                        decoder.profiles = value.split('|').map(ffprobe_profile).filter(|p| !p.is_empty()).collect();
                    }
                    "videolevel" if at_most => decoder.max_level = lower(decoder.max_level),
                    "videobitdepth" if at_most => decoder.max_bit_depth = lower(decoder.max_bit_depth),
                    "width" if at_most => decoder.max_width = lower(decoder.max_width),
                    "height" if at_most => decoder.max_height = lower(decoder.max_height),
                    "videoframerate" if at_most => {
                        decoder.max_fps = match (decoder.max_fps, number) {
                            (Some(a), Some(b)) => Some(a.min(b)),
                            (a, b) => a.or(b),
                        };
                    }
                    _ => {}
                }
            }
        }
    }
    let every_codec = out.audio_decode.iter().map(|c| per_codec_channels.get(c).copied()).collect::<Option<Vec<u32>>>();
    if let Some(most) = every_codec.and_then(|limits| limits.into_iter().max()) {
        out.audio_channels = out.audio_channels.min(most);
    }
    out.audio_decode_channels = per_codec_channels;
    if let Some(p) = hls_profile(profile) {
        let container = text(field(p, "Container")).unwrap_or_default().to_ascii_lowercase();
        let segments = if matches!(container.as_str(), "mp4" | "fmp4") { Segments::Fmp4 } else { Segments::Ts };
        // Sound is converted to a codec it names: an app may decode AC-3
        // in a file and take only AAC in its streams.
        // Names the server doesn't know alone: AAC, not any it plays.
        let named = names(field(p, "AudioCodec"));
        let mut audio: Vec<String> =
            named.iter().map(|c| codec(c)).filter(|c| AUDIO_CODECS.contains(&c.as_str())).collect();
        if audio.is_empty() && !named.is_empty() {
            audio.push("aac".into());
        }
        out.hls = Some(Hls { segments: vec![segments], variants: false, subtitles: false, audio, ..Hls::default() });
        if let Some(n) = text(field(p, "MaxAudioChannels")).and_then(|n| n.trim().parse::<u32>().ok()) {
            out.audio_channels = out.audio_channels.min(n.max(1));
        }
    }
    // Subtitles: those it shows from the file (`Embed`), WebVTT beside the
    // stream (`External`), which is how the server sends text, and WebVTT
    // named in the stream's playlist (`Hls`), as AVPlayer shows it.
    for p in array(field(profile, "SubtitleProfiles")) {
        let method = text(field(p, "Method")).unwrap_or_default();
        for format in names(field(p, "Format")).iter().map(|f| codec(f)) {
            let webvtt = format == "webvtt";
            if method.eq_ignore_ascii_case("hls") && webvtt {
                if let Some(hls) = &mut out.hls {
                    hls.subtitles = true;
                }
                continue;
            }
            let shown = if method.eq_ignore_ascii_case("embed") {
                !webvtt
            } else {
                method.eq_ignore_ascii_case("external") && webvtt
            };
            if shown {
                push_new(&mut out.subtitles, format);
            }
        }
    }
    Some(out.bounded())
}

/// Subtitle formats a player that sends no profile shows itself, taken to
/// be all of them, WebVTT beside the file too: such players (built on mpv
/// or VLC, Infuse) read subtitles from the file and load a file's beside it.
const EVERY_SUBTITLE: &[&str] =
    &["subrip", "ass", "ssa", "webvtt", "mov_text", "hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle"];

/// The profile of an app that sent none: it plays files as they are
/// (they're asked for so), showing their subtitles itself.
pub(crate) fn as_they_are() -> DeviceProfile {
    DeviceProfile { subtitles: EVERY_SUBTITLE.iter().map(|s| (*s).to_owned()).collect(), ..DeviceProfile::default() }
        .bounded()
}

/// The profile's first HLS video transcoding profile.
fn hls_profile(profile: &Value) -> Option<&Value> {
    array(field(profile, "TranscodingProfiles")).iter().find(|p| {
        let hls = text(field(p, "Protocol")).is_some_and(|p| p.eq_ignore_ascii_case("hls"));
        let kind = text(field(p, "Type")).unwrap_or_else(|| "Video".into());
        hls && kind.eq_ignore_ascii_case("video")
    })
}

#[cfg(test)]
mod tests {
    use playback::decide::{Converter, Input, decide};
    use playback::subtitles::Wanted;
    use playback::{Method, NoCopy};
    use serde_json::json;
    use transcoder_api::{AudioCodec, AudioMode, MediaInfo, MediaStream, StreamKind};

    use super::*;

    #[test]
    fn a_profile_says_what_plays_and_what_it_takes_converted() {
        let profile = json!({
            "MaxStreamingBitrate": 120000000,
            "DirectPlayProfiles": [
                { "Type": "Video", "Container": "mp4,m4v,mov", "VideoCodec": "h264,hevc", "AudioCodec": "aac,ac3,eac3" },
                { "Type": "Audio", "Container": "mp3" }
            ],
            "TranscodingProfiles": [
                { "Type": "Video", "Protocol": "hls", "Container": "mp4", "VideoCodec": "hevc,h264", "AudioCodec": "aac", "MaxAudioChannels": "6" }
            ],
            "CodecProfiles": [
                { "Type": "Video", "Codec": "h264", "Conditions": [
                    { "Condition": "EqualsAny", "Property": "VideoProfile", "Value": "high|main|baseline|constrained baseline" },
                    { "Condition": "LessThanEqual", "Property": "VideoLevel", "Value": "52" }
                ] },
                { "Type": "VideoAudio", "Codec": "aac", "Conditions": [
                    { "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }
                ] },
                { "Type": "Audio", "Conditions": [
                    { "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }
                ] },
                { "Type": "Video", "Codec": "hevc", "Conditions": [
                    { "Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR|HDR10|DOVIWithHDR10" },
                    { "Condition": "LessThanEqual", "Property": "VideoBitDepth", "Value": "10" }
                ] }
            ],
            "SubtitleProfiles": [ { "Format": "srt", "Method": "Embed" }, { "Format": "vtt", "Method": "External" } ]
        });
        assert_eq!(max_bitrate(&profile), Some(120_000_000));
        let asked = Asked { max_bitrate: Some(90_000_000), ..Asked::default() };
        let out = device_profile(Some(&profile), asked).unwrap();
        assert_eq!(out.containers, ["mp4", "m4v", "mov"]);
        assert_eq!(out.audio_decode, ["aac", "ac3", "eac3"]);
        let h264 = out.video.iter().find(|v| v.codec == "h264").unwrap();
        assert_eq!(h264.profiles, ["High", "Main", "Baseline", "Constrained Baseline"]);
        assert_eq!(h264.max_level, Some(52));
        assert_eq!(h264.max_bitrate, Some(90_000_000));
        let hevc = out.video.iter().find(|v| v.codec == "hevc").unwrap();
        assert_eq!(hevc.max_bit_depth, Some(10));
        assert_eq!(out.hdr, [Hdr::Hdr10], "Dolby Vision only as its HDR10 base layer");
        assert_eq!(out.hls.as_ref().unwrap().segments, [Segments::Fmp4]);
        assert_eq!(out.audio_channels, 6, "one codec's limit, and music's, aren't the device's");
        assert_eq!(out.decoded_channels("aac"), Some(2), "but AAC's is kept");
        assert!(out.plays_track("aac", 2) && !out.plays_track("aac", 6) && out.plays_track("ac3", 6));
        let stereo = json!({
            "DirectPlayProfiles": [{ "Type": "Video", "Container": "mp4", "VideoCodec": "h264", "AudioCodec": "aac,ac3" }],
            "CodecProfiles": [
                { "Type": "VideoAudio", "Codec": "aac", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }] },
                { "Type": "VideoAudio", "Codec": "ac3", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }] }
            ]
        });
        assert_eq!(
            device_profile(Some(&stereo), Asked::default()).unwrap().audio_channels,
            2,
            "every codec's limit is"
        );
        // A Roku's: AAC in stereo, AC-3 in 5.1. 5.1 AAC is converted, not
        // played as it is with no sound; a device that says nothing of a
        // codec decodes it whatever its channels.
        let roku = json!({
            "DirectPlayProfiles": [{ "Type": "Video", "Container": "mkv,mp4", "VideoCodec": "h264", "AudioCodec": "aac,ac3,mp3" }],
            "CodecProfiles": [
                { "Type": "VideoAudio", "Codec": "aac", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }] },
                { "Type": "VideoAudio", "Codec": "AAC,ac3", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "6" }] }
            ]
        });
        let roku = device_profile(Some(&roku), Asked::default()).unwrap();
        assert_eq!(roku.audio_channels, CHANNELS_UNSAID, "not every codec has a limit");
        let limits: Vec<(&str, u32)> = roku.audio_decode_channels.iter().map(|(c, n)| (c.as_str(), *n)).collect();
        assert_eq!(limits, [("aac", 2), ("ac3", 6)], "the lowest of a codec's");
        assert!(!roku.plays_track("aac", 6) && roku.plays_track("ac3", 6) && roku.plays_track("mp3", 6));
        // A limit for some files only is taken for all.
        let some = json!({
            "DirectPlayProfiles": [{ "Type": "Video", "Container": "mkv,ts", "VideoCodec": "h264", "AudioCodec": "aac,ac3" }],
            "CodecProfiles": [
                { "Type": "VideoAudio", "Codec": "aac", "Container": "ts", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }] },
                { "Type": "VideoAudio", "Codec": "ac3", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }],
                  "ApplyConditions": [{ "Condition": "Equals", "Property": "IsSecondaryAudio", "Value": "true" }] },
                { "Type": "VideoAudio", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "0.5" }],
                  "ApplyConditions": [{ "Condition": "Equals", "Property": "IsSecondaryAudio", "Value": "true" }] }
            ]
        });
        let some = device_profile(Some(&some), Asked::default()).unwrap();
        let limits: Vec<(&str, u32)> = some.audio_decode_channels.iter().map(|(c, n)| (c.as_str(), *n)).collect();
        assert_eq!((limits.as_slice(), some.audio_channels), (&[("aac", 2), ("ac3", 2)][..], 1));
        let half = json!({
            "DirectPlayProfiles": [{ "Type": "Video", "Container": "mkv", "AudioCodec": "aac" }],
            "CodecProfiles": [{ "Type": "VideoAudio", "Codec": "aac", "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "0.5" }] }]
        });
        assert_eq!(
            device_profile(Some(&half), Asked::default()).unwrap().decoded_channels("aac"),
            Some(1),
            "a part is one"
        );
        assert_eq!(out.subtitles, ["subrip", "webvtt"], "WebVTT beside");
        let hls_only = json!({
            "DirectPlayProfiles": [{ "Type": "Video", "Container": "mp4" }],
            "SubtitleProfiles": [
                { "Format": "vtt", "Method": "Hls" }, { "Format": "srt", "Method": "External" },
                { "Format": "pgssub", "Method": "Encode" }, { "Format": "vtt", "Method": "Embed" }
            ]
        });
        assert!(device_profile(Some(&hls_only), Asked::default()).unwrap().subtitles.is_empty(), "nothing beside");
        assert!(device_profile(Some(&hls_only), Asked::default()).unwrap().hls.is_none(), "no stream to name them");
        let mut streamed = hls_only;
        streamed["TranscodingProfiles"] = json!([{ "Type": "Video", "Protocol": "hls", "Container": "mp4" }]);
        let streamed = device_profile(Some(&streamed), Asked::default()).unwrap();
        assert!(streamed.subtitles.is_empty() && streamed.hls.unwrap().subtitles, "WebVTT named in the playlist");
        assert!(!out.hls.as_ref().unwrap().subtitles);
    }

    #[test]
    fn a_roku_gets_ac_3_5_1_for_dts_5_1_rather_than_stereo_aac() {
        // As the Jellyfin app on a Roku says: AAC in stereo only, AC-3 and
        // E-AC-3 decoded, a 5.1 output, AC-3 but not E-AC-3 in its streams.
        let mut roku = json!({
            "DirectPlayProfiles": [
                { "Type": "Video", "Container": "mp4,m4v,mov,mkv", "VideoCodec": "h264", "AudioCodec": "aac,mp3,ac3,eac3" }
            ],
            "TranscodingProfiles": [
                { "Type": "Video", "Protocol": "hls", "Container": "ts", "VideoCodec": "h264", "AudioCodec": "ac3,aac,mp3", "MaxAudioChannels": "6" }
            ],
            "CodecProfiles": [{
                "Type": "VideoAudio", "Codec": "aac",
                "Conditions": [{ "Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2" }]
            }]
        });
        let made = |profile: &Value| {
            let profile = device_profile(Some(profile), Asked::default()).unwrap();
            let streams = vec![
                MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: "h264".into(),
                    width: Some(1920),
                    height: Some(1080),
                    ..MediaStream::default()
                },
                MediaStream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: "dts".into(),
                    channels: Some(6),
                    ..MediaStream::default()
                },
            ];
            let media =
                MediaInfo { container: Some("mkv".into()), duration_ms: Some(60_000), streams, ..MediaInfo::default() };
            let decision = decide(&Input {
                media: Some(&media),
                container: Some("mkv"),
                profile: &profile,
                audio: None,
                audio_languages: &[],
                asked: None,
                no_copy: NoCopy::default(),
                converter: Converter { fmp4_segments: true, ..Converter::default() },
                quality: None,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap();
            assert_eq!(decision.method, Method::Audio, "the video copied");
            let audio = decision.stream.unwrap().audio.unwrap();
            (audio.mode, audio.codec, audio.channels)
        };
        assert_eq!(made(&roku), (AudioMode::Transcode, AudioCodec::Ac3, Some(6)));
        // Its streams naming E-AC-3 too: E-AC-3.
        roku["TranscodingProfiles"][0]["AudioCodec"] = json!("eac3,ac3,aac,mp3");
        assert_eq!(made(&roku), (AudioMode::Transcode, AudioCodec::Eac3, Some(6)));
        // A stereo output: stereo AAC, as before.
        roku["TranscodingProfiles"][0]["MaxAudioChannels"] = json!("2");
        assert_eq!(made(&roku), (AudioMode::Transcode, AudioCodec::Aac, Some(2)));
        // Its streams taking AAC alone: stereo AAC.
        roku["TranscodingProfiles"][0]["MaxAudioChannels"] = json!("6");
        roku["TranscodingProfiles"][0]["AudioCodec"] = json!("aac");
        assert_eq!(made(&roku), (AudioMode::Transcode, AudioCodec::Aac, Some(2)));
        // Or codecs the server doesn't know: as AAC alone.
        roku["TranscodingProfiles"][0]["AudioCodec"] = json!("aac_latm");
        assert_eq!(made(&roku), (AudioMode::Transcode, AudioCodec::Aac, Some(2)));
    }

    #[test]
    fn no_profile_plays_files_as_they_are() {
        assert!(device_profile(None, Asked::default()).is_none());
        assert!(device_profile(Some(&json!({})), Asked::default()).is_none(), "says nothing");
        let progressive =
            json!({ "DirectPlayProfiles": [], "TranscodingProfiles": [{ "Type": "Video", "Protocol": "http" }] });
        let progressive = device_profile(Some(&progressive), Asked::default()).unwrap();
        assert!(!progressive.plays_container("mp4") && progressive.hls.is_none(), "nothing it takes");
        let converted = json!({
            "DirectPlayProfiles": [],
            "TranscodingProfiles": [{ "Type": "Video", "Protocol": "hls", "Container": "ts", "VideoCodec": "h264", "AudioCodec": "aac" }]
        });
        let converted = device_profile(Some(&converted), Asked::default()).unwrap();
        assert!(!converted.plays_container("mp4"), "nothing plays as it is");
        assert_eq!(
            (converted.video[0].codec.as_str(), converted.audio_decode.as_slice()),
            ("h264", ["aac".to_owned()].as_slice())
        );
        assert!(converted.hls.is_some());
        let any = device_profile(Some(&json!({ "DirectPlayProfiles": [{ "Type": "Video" }] })), Asked::default());
        let any = any.unwrap();
        assert!(any.plays_container("mkv"));
        assert!(any.video.iter().any(|v| v.codec == "av1"));
        assert!(any.hls.is_none(), "no HLS profile: nothing converted");
    }
}
