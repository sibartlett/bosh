//! What a stream sends (playback.md#streams): the transcoder's job as it
//! was asked for and as it said it made it, for a player's How it plays.

use transcoder_api::{
    AudioMode, DynamicRange, JobCreated, JobRequest, MediaInfo, MediaStream, OutputRange, PICTURE_HELD_MS,
    SOUND_COPIED_MS, VideoCodec, VideoMode,
};

pub use transcoder_api::SegmentFormat;

/// What a stream sends: the job of the file it plays, or of one part of
/// several it joins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamOut {
    /// `None`: the stream has no video.
    pub video: Option<VideoOut>,
    /// `None`: the stream has no sound.
    pub audio: Option<AudioOut>,
    pub segments: SegmentFormat,
}

/// A stream's video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoOut {
    /// Copied as it is, not converted.
    pub copied: bool,
    /// FFmpeg's name: what it's converted to (`h264`, `hevc`), or the
    /// file's own when copied; empty when not known.
    pub codec: String,
    /// Its size as it comes out, turned upright; `None` when not known.
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Converted, the bitrate it aims for and keeps under, kbps; the
    /// largest size's in a stream of several.
    pub kbps: Option<u32>,
    /// What it comes out as: SDR, HDR10 or HLG; `None` copied.
    pub dynamic_range: Option<DynamicRange>,
    /// HDR made SDR (tone mapped).
    pub tone_mapped: bool,
}

/// A stream's sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOut {
    /// Copied as it is, not converted.
    pub copied: bool,
    /// FFmpeg's name: what it's converted to (`aac`, `ac3`, `eac3`), or
    /// the file's own when copied; empty when not known.
    pub codec: String,
    /// `None` when not known.
    pub channels: Option<i64>,
}

/// Whether the last picture of `video` stays while its sound goes on
/// ([`transcoder_api::PICTURE_HELD_MS`]). Copied, it is a frame a second:
/// fMP4 says how long each is shown and MPEG-TS doesn't, which Chrome's own
/// player stops at.
pub(crate) fn holds_picture(video: &MediaStream, sound: Option<&MediaStream>) -> bool {
    video.ends_ms.zip(sound.and_then(|s| s.ends_ms)).is_some_and(|(picture, sound)| sound - picture > PICTURE_HELD_MS)
}

/// Whether silence follows `sound` for so long, while the picture of `video`
/// goes on, that it can't be copied ([`transcoder_api::SOUND_COPIED_MS`]).
pub(crate) fn silence_follows(video: Option<&MediaStream>, sound: &MediaStream) -> bool {
    let ends = video.and_then(|v| v.ends_ms).zip(sound.ends_ms);
    ends.is_some_and(|(picture, sound)| picture - sound > SOUND_COPIED_MS)
}

impl StreamOut {
    /// What the job `request` makes, as `created` says it made it where it
    /// says (a copy it fell back to converting, the size it came to).
    pub fn of(request: &JobRequest, created: &JobCreated) -> Self {
        let media = request.media.as_ref();
        // A file without video makes none, whatever was asked.
        let video = request.video.as_ref().filter(|_| media.is_none_or(|m| m.video().is_some())).map(|asked| {
            let source = stream(media, asked.stream_index, MediaInfo::video);
            let made = created.video.as_ref();
            let copied = made.map_or(asked.mode, |m| m.mode) == VideoMode::Copy;
            // Dolby Vision on an SDR base layer (profile 8.2) is SDR
            // underneath, as the transcoder takes it.
            let hdr = match made {
                Some(m) => hdr_underneath(m.dynamic_range_in, m.dv_bl_compat),
                None => source.is_some_and(|s| hdr_underneath(s.dynamic_range(), s.dv_bl_compat)),
            };
            if copied {
                let codec = made
                    .map(|m| m.codec_out.clone())
                    .filter(|c| !c.is_empty())
                    .or_else(|| source.map(|s| s.codec.clone()))
                    .unwrap_or_default();
                let (width, height) = source.map_or((None, None), shown);
                return VideoOut { copied, codec, width, height, kbps: None, dynamic_range: None, tone_mapped: false };
            }
            let codec = made
                .map(|m| m.codec_out.clone())
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| codec_name(asked.codec).to_owned());
            let (width, height) = match made.map(|m| (m.width_out, m.height_out)) {
                Some((Some(w), Some(h))) => (Some(w), Some(h)),
                _ => source.map_or((None, None), |s| fitted(shown(s), asked.max_width, asked.max_height)),
            };
            // Asked, until the transcoder says what it made.
            let range = made.and_then(|m| m.dynamic_range_out).unwrap_or(if hdr {
                asked.dynamic_range.dynamic_range()
            } else {
                OutputRange::Sdr.dynamic_range()
            });
            VideoOut {
                copied,
                codec,
                width,
                height,
                kbps: made.and_then(|m| m.bitrate_kbps).or(asked.max_bitrate_kbps),
                dynamic_range: Some(range),
                // Made SDR with no tone mapper (tone mapping off, or none
                // to be had) isn't tone mapped.
                tone_mapped: hdr && range == DynamicRange::Sdr && made.is_none_or(|m| m.tonemap.is_some()),
            }
        });
        let audio = request.audio.as_ref().map(|asked| {
            let source = stream(media, asked.stream_index, |m| {
                m.streams.iter().find(|s| s.kind == transcoder_api::StreamKind::Audio)
            });
            let made = created.audio.as_ref();
            let copied = made.map_or(asked.mode, |m| m.mode) == AudioMode::Copy;
            let made_codec = made.map(|m| m.codec_out.clone()).filter(|c| !c.is_empty());
            let source_channels = source.and_then(|s| s.channels);
            if copied {
                return AudioOut {
                    copied,
                    codec: made_codec.or_else(|| source.map(|s| s.codec.clone())).unwrap_or_default(),
                    channels: made.and_then(|m| m.channels_out).or(source_channels),
                };
            }
            // Never more than the source has (AudioRequest::channels).
            let asked_channels = i64::from(asked.channels.unwrap_or(2));
            AudioOut {
                copied,
                codec: made_codec.unwrap_or_else(|| asked.codec.as_str().to_owned()),
                channels: made
                    .and_then(|m| m.channels_out)
                    .or(Some(source_channels.map_or(asked_channels, |s| s.min(asked_channels)))),
            }
        });
        Self { video, audio, segments: created.segment_format }
    }
}

/// Whether video in `range` is HDR to a conversion: Dolby Vision on an
/// SDR base layer isn't.
fn hdr_underneath(range: DynamicRange, bl_compat: Option<i64>) -> bool {
    range.is_hdr() && !(range == DynamicRange::DolbyVision && bl_compat == Some(2))
}

/// FFmpeg's name for a codec video is converted to.
fn codec_name(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "h264",
        VideoCodec::Hevc => "hevc",
    }
}

/// The stream of `media` at `index`, else the one `first` finds.
fn stream(
    media: Option<&MediaInfo>,
    index: Option<i64>,
    first: impl Fn(&MediaInfo) -> Option<&MediaStream>,
) -> Option<&MediaStream> {
    let media = media?;
    match index {
        Some(index) => media.streams.iter().find(|s| s.index == index),
        None => first(media),
    }
}

/// A video's size as it's shown, turned upright.
fn shown(v: &MediaStream) -> (Option<i64>, Option<i64>) {
    if v.shown_sideways() { (v.height, v.width) } else { (v.width, v.height) }
}

/// A size fitted into a box, keeping its shape and never made larger; even
/// sides, as encoders make them.
fn fitted(
    (width, height): (Option<i64>, Option<i64>),
    most_w: Option<u32>,
    most_h: Option<u32>,
) -> (Option<i64>, Option<i64>) {
    let (Some(w), Some(h)) = (width.filter(|w| *w > 0), height.filter(|h| *h > 0)) else { return (None, None) };
    let scale = [most_w.map(|m| f64::from(m) / w as f64), most_h.map(|m| f64::from(m) / h as f64)]
        .into_iter()
        .flatten()
        .fold(1.0_f64, f64::min);
    let even = |side: i64| ((side as f64 * scale / 2.0).round() as i64 * 2).max(2);
    (Some(even(w)), Some(even(h)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcoder_api::{AudioCodec, AudioPlan, AudioRequest, StreamKind, VideoPlan, VideoRequest};

    fn media(range: Option<DynamicRange>) -> MediaInfo {
        MediaInfo {
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: "hevc".into(),
                    width: Some(3840),
                    height: Some(1600),
                    dynamic_range: range,
                    ..MediaStream::default()
                },
                MediaStream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: "truehd".into(),
                    channels: Some(8),
                    ..MediaStream::default()
                },
            ],
            ..MediaInfo::default()
        }
    }

    #[test]
    fn a_conversion_says_what_its_video_and_sound_are_made_into() {
        let request = JobRequest {
            media: Some(media(Some(DynamicRange::Hdr10))),
            video: Some(VideoRequest {
                stream_index: Some(0),
                mode: VideoMode::Transcode,
                codec: VideoCodec::H264,
                max_width: Some(1920),
                max_height: Some(1080),
                max_bitrate_kbps: Some(11_808),
                ..VideoRequest::default()
            }),
            audio: Some(AudioRequest {
                stream_index: Some(1),
                mode: AudioMode::Transcode,
                codec: AudioCodec::Aac,
                channels: Some(6),
                ..AudioRequest::default()
            }),
            ..JobRequest::default()
        };
        let out = StreamOut::of(&request, &JobCreated { segment_format: SegmentFormat::Fmp4, ..JobCreated::default() });
        let video = out.video.unwrap();
        assert_eq!((video.copied, video.codec.as_str()), (false, "h264"));
        assert_eq!((video.width, video.height, video.kbps), (Some(1920), Some(800), Some(11_808)));
        assert!(video.tone_mapped, "HDR10 made SDR");
        // Asked to keep HDR.
        let keep = JobRequest {
            video: request.video.clone().map(|v| VideoRequest {
                codec: VideoCodec::Hevc,
                dynamic_range: OutputRange::Hdr10,
                ..v
            }),
            ..request.clone()
        };
        assert!(!StreamOut::of(&keep, &JobCreated::default()).video.unwrap().tone_mapped, "kept HDR10");
        let audio = out.audio.unwrap();
        assert_eq!((audio.copied, audio.codec.as_str(), audio.channels), (false, "aac", Some(6)));
        assert_eq!(out.segments, SegmentFormat::Fmp4);
    }

    #[test]
    fn what_the_transcoder_made_comes_before_what_was_asked() {
        let request = JobRequest {
            media: Some(media(None)),
            video: Some(VideoRequest { stream_index: Some(0), mode: VideoMode::Copy, ..VideoRequest::default() }),
            audio: Some(AudioRequest { stream_index: Some(1), mode: AudioMode::Copy, ..AudioRequest::default() }),
            ..JobRequest::default()
        };
        let copied = StreamOut::of(&request, &JobCreated::default());
        let video = copied.video.clone().unwrap();
        assert_eq!((video.copied, video.codec.as_str(), video.height), (true, "hevc", Some(1600)));
        let audio = copied.audio.unwrap();
        assert_eq!((audio.copied, audio.codec.as_str(), audio.channels), (true, "truehd", Some(8)));
        assert_eq!(copied.segments, SegmentFormat::Ts);

        // A copy it couldn't segment yet, converted instead.
        let created = JobCreated {
            video: Some(VideoPlan {
                mode: VideoMode::Transcode,
                codec_out: "h264".into(),
                width_out: Some(3840),
                height_out: Some(1600),
                ..VideoPlan::default()
            }),
            audio: Some(AudioPlan {
                mode: AudioMode::Transcode,
                codec_out: "eac3".into(),
                channels_out: Some(6),
                ..AudioPlan::default()
            }),
            ..JobCreated::default()
        };
        // Dolby Vision on an SDR base layer is SDR underneath: nothing is
        // tone mapped.
        let mut sdr_base = media(Some(DynamicRange::DolbyVision));
        sdr_base.streams[0].dv_bl_compat = Some(2);
        let converted = JobRequest {
            media: Some(sdr_base),
            video: Some(VideoRequest { stream_index: Some(0), ..VideoRequest::default() }),
            ..JobRequest::default()
        };
        assert!(!StreamOut::of(&converted, &JobCreated::default()).video.unwrap().tone_mapped);

        // Made SDR with tone mapping off: not tone mapped.
        let hdr = JobRequest {
            media: Some(media(Some(DynamicRange::Hdr10))),
            video: Some(VideoRequest { stream_index: Some(0), ..VideoRequest::default() }),
            ..JobRequest::default()
        };
        let untoned = JobCreated {
            video: Some(VideoPlan {
                mode: VideoMode::Transcode,
                dynamic_range_in: DynamicRange::Hdr10,
                dynamic_range_out: Some(DynamicRange::Sdr),
                tonemap: None,
                ..VideoPlan::default()
            }),
            ..JobCreated::default()
        };
        assert!(!StreamOut::of(&hdr, &untoned).video.unwrap().tone_mapped);
        // A file without video sends none, whatever was asked.
        let mut sound = media(None);
        sound.streams.remove(0);
        let audio_only = JobRequest { media: Some(sound), ..request.clone() };
        assert_eq!(StreamOut::of(&audio_only, &JobCreated::default()).video, None);

        let fell_back = StreamOut::of(&request, &created);
        assert!(!fell_back.video.as_ref().unwrap().tone_mapped, "SDR already");
        let video = fell_back.video.unwrap();
        assert_eq!((video.copied, video.codec.as_str(), video.height), (false, "h264", Some(1600)));
        let audio = fell_back.audio.unwrap();
        assert_eq!((audio.copied, audio.codec.as_str(), audio.channels), (false, "eac3", Some(6)));
    }
}
