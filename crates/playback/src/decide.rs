//! The decision (playback.md#how-a-copy-plays): how a copy plays on a
//! device, from the copy's probe and the device's profile alone, so every
//! player plays by the same rules. The first of these that works:
//!
//! - `direct`: the device plays the container, the video, its dynamic
//!   range and the chosen audio, which is the file's default or one the
//!   player switches to itself;
//! - `remux`: it plays the video and audio but not the container, or
//!   needs a track it can't switch to: both copied into HLS;
//! - `audio`: it plays the video but not the audio: the video copied, the
//!   audio converted;
//! - `transcode`: anything else.
//!
//! A fixed quality below the copy (playback.md#quality) converts its video
//! at that quality; at the Original, video that must be converted is made
//! at the server's own quality for the copy. A player that moves between
//! sizes by itself gets a converted stream in several sizes
//! (playback.md#several-sizes). A file not yet probed plays as a
//! transcode.
//!
//! Subtitles (playback.md#subtitles) play beside the stream as WebVTT
//! when they're text and the player shows WebVTT; in the file, played as
//! it is, when the player shows their format itself; else they're drawn
//! into the video, which converts it. ASS loses its styling as WebVTT
//! rather than be drawn in.

use transcoder_api::{
    AudioCodec, AudioMode, AudioRequest, DolbyVisionMode, DynamicRange, MediaInfo, MediaStream, OutputRange,
    SegmentFormat, StreamKind, SubtitleBurnRequest, VariantRequest, VideoCodec, VideoMode, VideoRequest,
};

use crate::language;
use crate::output::{holds_picture, silence_follows};
use crate::profile::{DeviceProfile, Hdr, Hls, Segments, VideoDecoder};
use crate::quality::{self, CopySize, QualityId};
use crate::reason::Reason;
use crate::subtitles::{self, Wanted};

/// How a copy plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// The file as it is.
    Direct,
    /// Video and audio copied into a stream.
    Remux,
    /// Video copied, audio converted.
    Audio,
    /// Video converted.
    Transcode,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Remux => "remux",
            Self::Audio => "audio",
            Self::Transcode => "transcode",
        }
    }

    /// Whether the transcoder makes its stream.
    pub fn is_stream(self) -> bool {
        self != Self::Direct
    }

    /// Whether its video is converted.
    pub fn converts_video(self) -> bool {
        self == Self::Transcode
    }
}

/// A player asking for a method over the decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// The file as it is, whatever the decision: a browser that plays more
    /// than it reports.
    Direct,
    /// Never the file as it is: a player whose direct play failed.
    Stream,
    /// The video converted, whatever the device plays: the parts of a copy
    /// that would stream unalike (one copied, one converted; MPEG-TS and
    /// fMP4) stream alike this way (playback.md#streams).
    Convert,
}

/// What a player asks converted though it plays it, as a Jellyfin app
/// does as it retries after a failure (`AllowVideoStreamCopy=false`, then
/// `AllowAudioStreamCopy=false` too): in a stream, the copy that failed
/// isn't made again. Whether the file plays as it is stays up to the
/// rest of the decision, as in Jellyfin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoCopy {
    /// The video is converted, never copied, and made H.264 where the
    /// device plays it: the player may have failed on HEVC, copied or made.
    /// HDR the device shows is kept, as HEVC Main 10, rather than tone
    /// mapped.
    pub video: bool,
    /// The audio is converted, never copied, nor made E-AC-3 or AC-3 again
    /// in its own codec or the one it was made into, nor one the device
    /// only decodes: a receiver's other one, else AAC.
    pub audio: bool,
}

/// What the transcoder can do that the decision depends on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Converter {
    /// It encodes HEVC in hardware: converted video may be HEVC.
    pub hevc_hardware: bool,
    /// It makes fragmented MP4 segments: every transcoder does, none
    /// without one.
    pub fmp4_segments: bool,
    /// Its hardware HEVC encoder makes Main 10, and it keeps HDR in
    /// transcodes.
    pub hdr_hevc: bool,
    /// It draws picture subtitles into the video.
    pub burn_pictures: bool,
    /// It draws text subtitles into the video.
    pub burn_text: bool,
    /// It reads text subtitles out as WebVTT: one is running.
    pub text_subtitles: bool,
}

/// What a decision is made from.
#[derive(Debug, Clone, Copy)]
pub struct Input<'a> {
    /// The copy's probe; `None` until it's probed.
    pub media: Option<&'a MediaInfo>,
    /// Its container, as the probe names it.
    pub container: Option<&'a str>,
    pub profile: &'a DeviceProfile,
    /// The audio track asked for, by stream index.
    pub audio: Option<i64>,
    /// The audio's languages the profile wants, most wanted first
    /// ([`catalog::AudioWanted::languages`]); after them, the default
    /// track's.
    pub audio_languages: &'a [String],
    pub asked: Option<Asked>,
    /// What's converted though the device plays it.
    pub no_copy: NoCopy,
    pub converter: Converter,
    /// A fixed quality the copy offers ([`quality::offered`]): its video is
    /// converted at it. `None`: the Original.
    pub quality: Option<QualityId>,
    /// The subtitles wanted.
    pub subtitles: &'a Wanted,
    /// Copied video goes into fMP4 wherever the device takes it, as that of
    /// another part of the copy does ([`holds_picture`]).
    pub fmp4: bool,
}

/// The decision: how it plays, which audio, and for a stream what the
/// transcoder is asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub method: Method,
    /// The audio track played, by stream index.
    pub audio: Option<i64>,
    /// What the transcoder makes, for every method but `direct`.
    pub stream: Option<StreamPlan>,
    pub reasons: Vec<Reason>,
    /// The quality its video is converted at: the one asked for, or the
    /// server's own for the copy at the Original. `None` when the video
    /// isn't converted, or a file not yet probed is.
    pub converted_at: Option<QualityId>,
    /// The subtitles that show, and how.
    pub subtitles: Option<Subtitles>,
}

/// The subtitles a decision shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subtitles {
    /// The track, by stream index.
    pub track: i64,
    pub delivery: Delivery,
    /// The person's: asked for, like their choice, or of their setting's
    /// language, rather than the file's flags.
    pub theirs: bool,
}

/// How subtitles reach the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Delivery {
    /// In the file played as it is: the player shows them itself.
    Embedded,
    /// Beside the stream, as WebVTT at an address of the session's.
    Beside,
    /// Drawn into the video.
    Burned,
}

impl Delivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::Beside => "beside",
            Self::Burned => "burned",
        }
    }
}

/// A stream's video, audio and segments.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamPlan {
    pub video: Option<VideoRequest>,
    pub audio: Option<AudioRequest>,
    /// What the sound takes of the stream's bitrate, kbit/s, which
    /// converted video gives up ([`quality::video_kbps`]).
    pub sound_kbps: u32,
    /// What converted video and its sound share, where a quality says.
    pub budget: Option<quality::Budget>,
    pub segments: SegmentFormat,
    /// Lower sizes of converted video, for a player that moves between
    /// them ([`quality::ladder`]).
    pub variants: Vec<VariantRequest>,
    /// Subtitles drawn into the video.
    pub subtitle: Option<SubtitleBurnRequest>,
}

impl StreamPlan {
    /// Sends the sound of `media` as `audio` instead, converted video and
    /// its lower sizes taking or giving up the difference.
    pub(crate) fn set_audio(&mut self, audio: AudioRequest, media: Option<&MediaInfo>) {
        let source = media.and_then(|m| m.streams.iter().find(|s| Some(s.index) == audio.stream_index));
        self.sound_kbps = source.map_or(self.sound_kbps, |source| sound_kbps(&audio, source));
        self.audio = Some(audio);
        let (Some(budget), Some(video)) = (self.budget, self.video.as_mut()) else { return };
        video.max_bitrate_kbps = Some(budget.video_kbps(self.sound_kbps));
        if let Some(shown) = media.and_then(MediaInfo::video).filter(|_| !self.variants.is_empty()) {
            let (width, height) = shown_size(shown);
            self.variants = quality::ladder(width, height, video);
        }
    }
}

/// The copy doesn't play on this device, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotPlayable(pub Vec<Reason>);

/// Decides how a copy plays (the module's rules).
pub fn decide(input: &Input<'_>) -> Result<Decision, NotPlayable> {
    let profile = input.profile;
    let Some(media) = input.media else {
        return not_probed(input);
    };
    let video = media.video();
    // As it is?
    let container_ok = input.container.is_some_and(|c| profile.plays_container(c));
    let video_fits = video.map_or(Ok(()), |v| video_fits(v, media, profile));
    let range_ok = video.is_none_or(|v| shows_range(v, profile));
    // The file plays as it is but for its sound: a device that plays only
    // the default track keeps to it where it plays it.
    let as_it_is = container_ok
        && video_fits.is_ok()
        && range_ok
        && !profile.audio_track_switching
        && input.quality.is_none()
        && !matches!(input.asked, Some(Asked::Stream | Asked::Convert))
        && !input.no_copy.video
        && !input.no_copy.audio;
    let audio = choose_audio(media, profile, input.audio, input.audio_languages, as_it_is);
    let audio_language = audio.and_then(subtitles::language);
    let chosen = subtitles::chosen(media, input.subtitles, audio_language.as_deref());
    let subtitle = chosen.map(|c| c.track);
    let theirs = chosen.is_some_and(|c| c.theirs);
    let mut reasons = Vec::new();

    if !container_ok {
        reasons.push(Reason::Container);
    }
    let audio_plays = audio.is_none_or(|a| profile.plays_track(&a.codec, a.channels.unwrap_or(2)));
    let track_ok = audio.is_none_or(|a| profile.audio_track_switching || is_default_audio(media, a.index));
    if let Err(reason) = video_fits {
        reasons.push(reason);
    }
    if !range_ok {
        reasons.push(Reason::DynamicRange);
    }
    if let Some(audio) = audio.filter(|_| !audio_plays) {
        let decoded = profile.decodes(&audio.codec);
        reasons.push(if decoded { Reason::AudioChannels } else { Reason::AudioCodec });
    }
    if !track_ok {
        reasons.push(Reason::AudioTrack);
    }
    if input.quality.is_some() && video.is_some() {
        reasons.push(Reason::Quality);
    }
    let convert = input.asked == Some(Asked::Convert) && video.is_some();
    if convert {
        reasons.push(Reason::SeveralParts);
    }
    // Converted in a stream as the player asked, after the copy failed on it.
    let recode_video = input.no_copy.video && video.is_some();
    let recode_audio = input.no_copy.audio && audio.is_some();
    let as_it_is = reasons.is_empty() || input.asked == Some(Asked::Direct);
    let shown = chosen.map(|c| show(c.track, c.theirs, input, video.is_some(), as_it_is));
    let burn = match &shown {
        Some(Shown::Burned(request, reason)) => {
            reasons.push(*reason);
            Some(request.clone())
        }
        _ => None,
    };
    let audio_index = audio.map(|a| a.index);
    let direct = Decision {
        method: Method::Direct,
        audio: audio_index,
        stream: None,
        reasons: Vec::new(),
        converted_at: None,
        subtitles: None,
    };
    // Subtitles chosen that don't show: those that can't here, or none like
    // the ones chosen in this copy.
    let named = matches!(input.subtitles, Wanted::Track(_) | Wanted::Like(_));
    let left_out = || (subtitle.is_some() || named).then_some(Reason::SubtitlesLeftOut);
    // Subtitles, unless they'd be drawn in: the file plays as it is.
    let unburned = |track: &MediaStream| match shown {
        Some(Shown::Embedded) => Some(Subtitles { track: track.index, delivery: Delivery::Embedded, theirs }),
        Some(Shown::Beside) => Some(Subtitles { track: track.index, delivery: Delivery::Beside, theirs }),
        _ => None,
    };
    match input.asked {
        Some(Asked::Direct) => {
            let subtitles = subtitle.and_then(unburned);
            let mut reasons = vec![Reason::AskedDirect];
            if subtitles.is_none() {
                reasons.extend(left_out());
            }
            return Ok(Decision { reasons, subtitles, ..direct });
        }
        // Subtitles named in a stream's playlist need one.
        None if reasons.is_empty() && shown != Some(Shown::Named) => {
            let subtitles = subtitle.and_then(unburned);
            let reasons = if subtitles.is_none() { left_out().into_iter().collect() } else { Vec::new() };
            return Ok(Decision { reasons, subtitles, ..direct });
        }
        Some(Asked::Stream) if reasons.is_empty() => reasons.push(Reason::AskedStream),
        _ => {}
    }
    let Some(hls) = &profile.hls else {
        reasons.push(Reason::NoStreams);
        return Err(NotPlayable(dedup(reasons)));
    };
    let fmp4 = video.is_some() && hls.segments.contains(&Segments::Fmp4) && input.converter.fmp4_segments;
    let ts = hls.segments.contains(&Segments::Ts);
    if !fmp4 && !ts {
        // It takes only fMP4, and the transcoder doesn't make it.
        reasons.push(Reason::NoStreams);
        return Err(NotPlayable(dedup(reasons)));
    }

    // Video copied? Never below the copy's quality, nor with subtitles
    // drawn in.
    let fits = video_fits.is_ok() && range_ok && input.quality.is_none() && burn.is_none() && !convert;
    if fits && recode_video || audio_plays && recode_audio {
        reasons.push(Reason::AskedStream);
    }
    let as_it_is = fits && !recode_video;
    let fmp4_first = fmp4 && (input.fmp4 || video.is_some_and(|v| holds_picture(v, audio)));
    let copied = video.filter(|_| as_it_is).and_then(|v| copy_segments(&v.codec, ts && !fmp4_first, fmp4));
    let copy =
        CopySize { width: video.and_then(|v| v.width), height: video.and_then(|v| v.height), bitrate: media.bitrate };
    // Converted video keeps to a bitrate, with its sound: a lossless
    // track's megabits would take most of a low one, so it's converted too.
    let video_converted = video.is_some() && copied.is_none();
    let takes = |a: &MediaStream, segments: SegmentFormat| {
        segments.carries_audio(&a.codec) && profile.streams_audio(&a.codec, segments)
    };
    // The sound in `segments`: copied where it plays as it is and its
    // streams take the codec, else converted. What it takes of the
    // stream's bitrate, the video gives up.
    let audio_in = |segments: SegmentFormat| {
        audio.map(|a| {
            if audio_plays
                && !recode_audio
                && !silence_follows(video, a)
                && takes(a, segments)
                && !(video_converted && a.copies_lossless())
            {
                AudioRequest { stream_index: Some(a.index), mode: AudioMode::Copy, ..AudioRequest::default() }
            } else {
                convert_audio(a, profile, segments, recode_audio)
            }
        })
    };
    let sound_of = |request: Option<&AudioRequest>| audio.zip(request).map_or(0, |(a, r)| sound_kbps(r, a));
    let sound_in = |segments| sound_of(audio_in(segments).as_ref());
    let mut converted_at = None;
    let mut budget = None;
    let mut variants = Vec::new();
    let (method, video_request, segments) = match (video, copied) {
        (None, _) => (None, None, SegmentFormat::Ts),
        (Some(v), Some(segments)) => (None, Some(copy_video(v, profile)), segments),
        (Some(v), None) => {
            // Copyable but not into the segments the device takes.
            if as_it_is {
                reasons.push(Reason::VideoCodec);
            }
            // Converted after a failure, as H.264 where the device plays it,
            // as the player may have failed on HEVC, copied or made; but HDR
            // the device shows is kept, as HEVC, rather than tone mapped.
            let hdr_only = recode_video && profile.video.iter().any(|d| d.codec == "h264");
            let (request, segments, at, shared) = transcode_video(
                v,
                copy,
                profile,
                input.converter,
                input.quality,
                burn.is_some(),
                hdr_only,
                ts,
                fmp4,
                sound_in,
            );
            converted_at = Some(at);
            budget = Some(shared);
            if hls.variants {
                let (width, height) = shown_size(v);
                variants = quality::ladder(width, height, &request);
            }
            (Some(Method::Transcode), Some(request), segments)
        }
    };
    let audio_request = audio_in(segments);
    let audio_copied = audio_request.as_ref().is_some_and(|r| r.mode == AudioMode::Copy);
    let method = method.unwrap_or(if audio_copied || audio.is_none() { Method::Remux } else { Method::Audio });
    if method == Method::Audio && audio_plays && !recode_audio && audio.is_some_and(|a| !takes(a, segments)) {
        // It plays the codec, but not inside these segments, or not in its
        // streams.
        reasons.push(Reason::AudioCodec);
    }
    // A stream carries no subtitles of the file's: they're beside it, or
    // drawn in.
    let subtitles = subtitle.and_then(|track| match shown {
        Some(Shown::Beside | Shown::Named) => {
            Some(Subtitles { track: track.index, delivery: Delivery::Beside, theirs })
        }
        Some(Shown::Burned(..)) => Some(Subtitles { track: track.index, delivery: Delivery::Burned, theirs }),
        _ => None,
    });
    if subtitles.is_none() {
        reasons.extend(left_out());
    }
    Ok(Decision {
        method,
        audio: audio_index,
        stream: Some(StreamPlan {
            video: video_request,
            sound_kbps: sound_of(audio_request.as_ref()),
            budget,
            audio: audio_request,
            segments,
            variants,
            subtitle: burn,
        }),
        reasons: dedup(reasons),
        converted_at,
        subtitles,
    })
}

/// How a subtitle track can show.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    /// In the file played as it is.
    Embedded,
    /// Beside the stream, as WebVTT.
    Beside,
    /// Beside a stream, as WebVTT its playlist names: the file doesn't
    /// play as it is.
    Named,
    /// Drawn into the video, for this reason.
    Burned(SubtitleBurnRequest, Reason),
    /// Not at all.
    LeftOut,
}

/// How `track` shows on the device: in the file where it's the file's own,
/// the player shows its format and the file plays as it is (`as_it_is`),
/// but for WebVTT,
/// which browsers don't show from a file; beside as WebVTT, text the
/// player shows that way, where a transcoder can read it out; else drawn
/// into converted video, where the transcoder can draw it, there's video
/// to draw it on, and the device plays a stream the transcoder makes.
/// Text is drawn in only when the person chose it (`theirs`): never for a
/// file's flags. A player that shows WebVTT only as its stream's playlist
/// names it (`Hls::subtitles`) has text there rather than drawn in: a
/// stream, copied where it can be, made for it as for drawing it in (only
/// for the person's choice), or named in one made anyway.
fn show(track: &MediaStream, theirs: bool, input: &Input<'_>, has_video: bool, as_it_is: bool) -> Shown {
    let profile = input.profile;
    let text = subtitles::is_text(track);
    // A subtitle file beside the video isn't in the file played.
    if track.codec != "webvtt"
        && !track.external
        && profile.shows_subtitles(&track.codec)
        && as_it_is
        && input.asked != Some(Asked::Stream)
    {
        return Shown::Embedded;
    }
    if text && profile.shows_subtitles("webvtt") && input.converter.text_subtitles {
        return Shown::Beside;
    }
    let can_burn = if text { input.converter.burn_text && theirs } else { input.converter.burn_pictures };
    let streams = profile.hls.as_ref().is_some_and(|hls| any_segments(hls, input.converter).is_some());
    let named = profile.hls.as_ref().is_some_and(|hls| hls.subtitles);
    let streaming = !as_it_is || input.asked == Some(Asked::Stream);
    if text
        && named
        && has_video
        && streams
        && input.converter.text_subtitles
        && input.asked != Some(Asked::Direct)
        && (theirs || streaming)
    {
        return Shown::Named;
    }
    if input.asked == Some(Asked::Direct) || !can_burn || !has_video || !streams {
        return Shown::LeftOut;
    }
    let reason = if text { Reason::SubtitleFormat } else { Reason::SubtitlePictures };
    Shown::Burned(SubtitleBurnRequest { stream_index: Some(track.index), external_path: None }, reason)
}

/// A file not probed yet: a transcode, the transcoder probing it, unless
/// the player asked for it as it is.
fn not_probed(input: &Input<'_>) -> Result<Decision, NotPlayable> {
    if input.asked == Some(Asked::Direct) {
        return Ok(Decision {
            method: Method::Direct,
            audio: None,
            stream: None,
            reasons: vec![Reason::AskedDirect],
            converted_at: None,
            subtitles: None,
        });
    }
    let Some(hls) = &input.profile.hls else {
        return Err(NotPlayable(vec![Reason::NotProbed, Reason::NoStreams]));
    };
    let Some(segments) = any_segments(hls, input.converter) else {
        return Err(NotPlayable(vec![Reason::NotProbed, Reason::NoStreams]));
    };
    // At a quality asked for, its box and bitrate; else as the transcoder
    // makes it.
    let audio = AudioRequest { channels: Some(aac_channels(input.profile, 2)), ..AudioRequest::default() };
    let (_, sound_kbps) = audio.made(2);
    let at = input.quality.map(|q| {
        let lines = q.lines();
        let width = u32::try_from(quality::box_width(i64::from(lines))).ok();
        (width, lines, quality::video_kbps(q, CopySize::default(), sound_kbps))
    });
    let video = VideoRequest {
        mode: VideoMode::Transcode,
        codec: VideoCodec::H264,
        max_width: at.and_then(|a| a.0),
        max_height: at.map(|a| a.1),
        max_bitrate_kbps: at.map(|a| a.2),
        ..VideoRequest::default()
    };
    let mut reasons = vec![Reason::NotProbed];
    if input.quality.is_some() {
        reasons.push(Reason::Quality);
    }
    Ok(Decision {
        method: Method::Transcode,
        audio: None,
        stream: Some(StreamPlan {
            video: Some(video),
            sound_kbps,
            budget: input.quality.map(|q| quality::Budget::new(q, CopySize::default(), None)),
            audio: Some(audio),
            segments,
            variants: Vec::new(),
            subtitle: None,
        }),
        reasons,
        converted_at: input.quality,
        subtitles: None,
    })
}

/// Segments the device takes that the transcoder makes, MPEG-TS first.
fn any_segments(hls: &Hls, converter: Converter) -> Option<SegmentFormat> {
    if hls.segments.contains(&Segments::Ts) {
        Some(SegmentFormat::Ts)
    } else if hls.segments.contains(&Segments::Fmp4) && converter.fmp4_segments {
        Some(SegmentFormat::Fmp4)
    } else {
        None
    }
}

/// Whether the device takes video `v` as it is, rather than converted:
/// one of its decoders takes it, and its screen shows its range. A
/// download's Original asks the same of what every browser plays
/// ([`crate::downloads::original_kbps`]).
pub(crate) fn video_copies(v: &MediaStream, media: &MediaInfo, profile: &DeviceProfile) -> bool {
    video_fits(v, media, profile).is_ok() && shows_range(v, profile)
}

/// Whether one of the device's decoders takes the video; else why the
/// nearest one doesn't (the codec, when none decodes it).
fn video_fits(v: &MediaStream, media: &MediaInfo, profile: &DeviceProfile) -> Result<(), Reason> {
    let mut why = Reason::VideoCodec;
    for decoder in profile.video.iter().filter(|d| d.codec == v.codec) {
        match fits(v, media, decoder) {
            Ok(()) => return Ok(()),
            Err(reason) => why = reason,
        }
    }
    Err(why)
}

fn fits(v: &MediaStream, media: &MediaInfo, d: &VideoDecoder) -> Result<(), Reason> {
    let over = |value: Option<i64>, max: Option<i64>| matches!((value, max), (Some(v), Some(m)) if v > m);
    if let Some(profile) = &v.profile
        && !d.profiles.is_empty()
        && !d.profiles.iter().any(|p| p.eq_ignore_ascii_case(profile))
    {
        return Err(Reason::VideoProfile);
    }
    if !fits_size((v.width, v.height), (d.max_width, d.max_height)) {
        return Err(Reason::VideoSize);
    }
    if let (Some(fps), Some(max)) = (v.frame_rate, d.max_fps)
        && fps > max + 0.01
    {
        return Err(Reason::FrameRate);
    }
    // HDR or Main 10 HEVC whose depth the probe didn't give is 10-bit, as
    // the transcoder takes it ([`MediaStream::video_bit_depth`]).
    if over(v.video_bit_depth(), d.max_bit_depth) {
        return Err(Reason::BitDepth);
    }
    if over(v.level, d.max_level) {
        return Err(Reason::VideoLevel);
    }
    if over(v.bitrate.or(media.bitrate), d.max_bitrate) {
        return Err(Reason::VideoBitrate);
    }
    Ok(())
}

/// Whether a video's size is within a decoder's limits: either way round
/// where both the size and the limits are known (1920×1080 takes a
/// 1080×1920 portrait video, upright or stored sideways), its long side
/// within the limits' long one and its short side within their short one.
/// A limit alone, or a side not known, is taken as it's declared, against
/// the picture as it's stored, which is what the decoder decodes.
fn fits_size(
    (width, height): (Option<i64>, Option<i64>),
    (most_width, most_height): (Option<i64>, Option<i64>),
) -> bool {
    if let (Some(w), Some(h), Some(mw), Some(mh)) = (width, height, most_width, most_height) {
        return w.max(h) <= mw.max(mh) && w.min(h) <= mw.min(mh);
    }
    let over = |value: Option<i64>, max: Option<i64>| matches!((value, max), (Some(v), Some(m)) if v > m);
    !over(width, most_width) && !over(height, most_height)
}

/// Whether the device shows the video's dynamic range: SDR everywhere;
/// HDR10+ and Dolby Vision with an HDR10 base layer where HDR10 shows; an
/// HLG base layer where HLG does; a Dolby Vision SDR base anywhere.
fn shows_range(v: &MediaStream, profile: &DeviceProfile) -> bool {
    match v.dynamic_range() {
        DynamicRange::Sdr => true,
        DynamicRange::Hdr10 => profile.shows(Hdr::Hdr10),
        DynamicRange::Hdr10plus => profile.shows(Hdr::Hdr10Plus) || profile.shows(Hdr::Hdr10),
        DynamicRange::Hlg => profile.shows(Hdr::Hlg),
        DynamicRange::DolbyVision => {
            profile.shows(Hdr::DolbyVision)
                || (v.has_hdr10_base() && profile.shows(Hdr::Hdr10))
                || (v.dv_bl_compat == Some(4) && profile.shows(Hdr::Hlg))
                || v.dv_bl_compat == Some(2)
        }
    }
}

/// The segments copied video goes into, if any the device takes carry it:
/// H.264 in MPEG-TS first, as every HLS player takes it (but see
/// [`holds_picture`]); HEVC, AV1 and VP9 in fMP4, HEVC in MPEG-TS where fMP4
/// isn't taken.
fn copy_segments(codec: &str, ts: bool, fmp4: bool) -> Option<SegmentFormat> {
    match codec {
        "h264" if ts => Some(SegmentFormat::Ts),
        "h264" | "hevc" | "av1" | "vp9" if fmp4 => Some(SegmentFormat::Fmp4),
        "hevc" if ts => Some(SegmentFormat::Ts),
        _ => None,
    }
}

/// What `request` of track `a` takes of a stream's bitrate, kbit/s: a
/// copied track its own (where it isn't known, what a lossless one
/// compresses to, else as much as AC-3 of its channels), a converted one
/// what the transcoder makes it at.
fn sound_kbps(request: &AudioRequest, a: &MediaStream) -> u32 {
    let source = a.channels.and_then(|c| u32::try_from(c).ok()).unwrap_or(2).max(1);
    if request.mode != AudioMode::Copy {
        return request.made(source).1;
    }
    a.bitrate
        .and_then(|b| u32::try_from(b / 1000).ok())
        .filter(|kbps| *kbps > 0)
        .or_else(|| a.lossless_kbps())
        .unwrap_or_else(|| AudioCodec::Ac3.default_kbps(source))
}

fn copy_video(v: &MediaStream, profile: &DeviceProfile) -> VideoRequest {
    let dolby_vision = if v.dynamic_range() == DynamicRange::DolbyVision && profile.shows(Hdr::DolbyVision) {
        DolbyVisionMode::Signal
    } else {
        DolbyVisionMode::Copy
    };
    VideoRequest { stream_index: Some(v.index), mode: VideoMode::Copy, dolby_vision, ..VideoRequest::default() }
}

/// Converted video: HEVC where the transcoder encodes it in hardware and
/// the device plays it, else H.264; at the quality asked for, or else the
/// server's own for the copy, within the device's decoder; HDR kept only
/// in HEVC, where the device shows it, and without subtitles drawn in
/// (`burn`), which the transcoder draws on SDR. The video gives up what
/// the sound takes in the segments chosen (`sound_kbps`).
#[allow(clippy::too_many_arguments, reason = "the decision's parts, passed down")]
fn transcode_video(
    v: &MediaStream,
    copy: CopySize,
    profile: &DeviceProfile,
    converter: Converter,
    asked: Option<QualityId>,
    burn: bool,
    hevc_for_hdr_only: bool,
    ts: bool,
    fmp4: bool,
    sound_kbps: impl Fn(SegmentFormat) -> u32,
) -> (VideoRequest, SegmentFormat, QualityId, quality::Budget) {
    let hevc = converter.hevc_hardware && (fmp4 || ts) && profile.video.iter().any(|d| d.codec == "hevc");
    // HDR is kept only as HEVC Main 10, which the transcoder must make and
    // one of the device's HEVC decoders take: that decoder's limits then.
    let main10 = profile.video.iter().find(|d| {
        hevc && converter.hdr_hevc
            && !burn
            && d.codec == "hevc"
            && (d.profiles.is_empty() || d.profiles.iter().any(|p| p.eq_ignore_ascii_case("Main 10")))
            && d.max_bit_depth.is_none_or(|b| b >= 10)
    });
    let dynamic_range = match v.dynamic_range() {
        _ if main10.is_none() => OutputRange::Sdr,
        DynamicRange::Hlg if profile.shows(Hdr::Hlg) => OutputRange::Hlg,
        range if range.is_hdr() && profile.shows(Hdr::Hdr10) => OutputRange::Hdr10,
        _ => OutputRange::Sdr,
    };
    // Made again after a failure: HEVC only where it keeps HDR.
    let hevc = hevc && !(hevc_for_hdr_only && dynamic_range == OutputRange::Sdr);
    let (codec, name) = if hevc { (VideoCodec::Hevc, "hevc") } else { (VideoCodec::H264, "h264") };
    let decoder = match dynamic_range {
        // For 8-bit HEVC, a decoder that takes Main.
        OutputRange::Sdr => profile
            .video
            .iter()
            .find(|d| {
                d.codec == name
                    && (name != "hevc"
                        || d.profiles.is_empty()
                        || d.profiles.iter().any(|p| p.eq_ignore_ascii_case("Main")))
            })
            .or_else(|| profile.video.iter().find(|d| d.codec == name)),
        _ => main10,
    };
    let segments = match codec {
        VideoCodec::H264 if ts => SegmentFormat::Ts,
        _ if fmp4 => SegmentFormat::Fmp4,
        _ => SegmentFormat::Ts,
    };
    // The box stands as the picture is shown: a portrait video's on its
    // side.
    let (width, height) = shown_size(v);
    // Portrait only when both sides say so: one alone says nothing.
    let portrait = matches!((width, height), (Some(w), Some(h)) if h > w);
    // The decoder's own limits, and the lines they allow; both given, they
    // stand as the picture does (fits_size).
    let most_width = decoder.and_then(|d| d.max_width).and_then(|w| u32::try_from(w).ok());
    let most_height = decoder.and_then(|d| d.max_height).and_then(|h| u32::try_from(h).ok());
    let (most_width, most_height) = match (most_width, most_height) {
        (Some(w), Some(h)) if portrait != (h > w) => (Some(h), Some(w)),
        limits => limits,
    };
    let most_lines = (most_width.is_some() || most_height.is_some())
        .then(|| quality::lines(most_width.map(i64::from), most_height.map(i64::from)));
    let at = asked.unwrap_or_else(|| quality::server_choice(copy, most_lines));
    let lines = at.lines();
    let box_width = u32::try_from(quality::box_width(i64::from(lines))).unwrap_or(u32::MAX);
    let (box_width, box_height) = if portrait { (lines, box_width) } else { (box_width, lines) };
    let decoder_kbps = decoder.and_then(|d| d.max_bitrate).and_then(|b| u32::try_from(b / 1000).ok());
    let budget = quality::Budget::new(at, copy, decoder_kbps);
    let request = VideoRequest {
        stream_index: Some(v.index),
        mode: VideoMode::Transcode,
        codec,
        max_width: Some(most_width.map_or(box_width, |w| w.min(box_width))),
        max_height: Some(most_height.map_or(box_height, |h| h.min(box_height))),
        max_bitrate_kbps: Some(budget.video_kbps(sound_kbps(segments))),
        dynamic_range,
        ..VideoRequest::default()
    };
    (request, segments, at, budget)
}

/// A video's width and height as it's shown, turned upright: a phone's
/// portrait video is often stored sideways, to be turned on playing, and
/// the transcoder turns it.
fn shown_size(v: &MediaStream) -> (Option<i64>, Option<i64>) {
    if v.shown_sideways() { (v.height, v.width) } else { (v.width, v.height) }
}

/// Converted audio (playback.md#how-a-copy-plays): of E-AC-3, AC-3 and
/// AAC, the one with the most channels, up to 5.1 and no more than the
/// source has; of as many, the first its streams name
/// ([`DeviceProfile::streams_named`]), else E-AC-3, AC-3, AAC. E-AC-3 or AC-3 where the
/// device passes it through, or decodes it into an output of more than two
/// channels (no more than it decodes of it), and only for more than two,
/// and only where its streams take it ([`DeviceProfile::streams_audio`]);
/// AAC at the device's output, no more than it decodes of it. With
/// `not_its_own` (the player failed on the track, copied or made,
/// [`NoCopy::audio`]), no E-AC-3 or AC-3 of its own codec, nor the one it
/// was made into where it doesn't play as it is, nor one only decoded: a
/// receiver's other one, else AAC, the last resort, even where AAC
/// failed.
pub(crate) fn convert_audio(
    a: &MediaStream,
    profile: &DeviceProfile,
    segments: SegmentFormat,
    not_its_own: bool,
) -> AudioRequest {
    let source = a.channels.and_then(|c| u32::try_from(c).ok()).unwrap_or(2);
    // What it was made into, which may be what failed: none where it
    // plays the track's own, copied.
    let failed = (not_its_own && !profile.plays_track(&a.codec, a.channels.unwrap_or(2)))
        .then(|| convert_audio(a, profile, segments, false).codec);
    let surround = |codec: AudioCodec| {
        let name = codec.as_str();
        if (not_its_own && a.codec == name) || failed == Some(codec) || !profile.streams_audio(name, segments) {
            return None;
        }
        let most = if profile.passes_through(name) {
            6
        } else if profile.decodes(name) && !not_its_own {
            profile.audio_channels.min(profile.decoded_channels(name).unwrap_or(u32::MAX))
        } else {
            return None;
        };
        Some((codec, source.min(most).min(6))).filter(|(_, channels)| *channels > 2)
    };
    // Of as many channels, the first its streams name, else this order.
    let named = profile.streams_named(segments);
    let order = [AudioCodec::Eac3, AudioCodec::Ac3, AudioCodec::Aac];
    let rank = |codec: AudioCodec| {
        let fixed = order.iter().position(|c| *c == codec).unwrap_or(order.len());
        named.iter().position(|c| c == codec.as_str()).unwrap_or(named.len() + fixed)
    };
    let aac = (AudioCodec::Aac, aac_channels(profile, source));
    let (codec, channels) = [surround(AudioCodec::Eac3), surround(AudioCodec::Ac3)]
        .into_iter()
        .flatten()
        .fold(aac, |best, next| if (next.1, rank(best.0)) > (best.1, rank(next.0)) { next } else { best });
    AudioRequest {
        stream_index: Some(a.index),
        mode: AudioMode::Transcode,
        codec,
        channels: Some(channels),
        bitrate_kbps: None,
        sample_rate: None,
    }
}

/// The channels of AAC made from `wanted`: no more than the device's
/// output takes or it decodes of AAC, up to 5.1, at least one.
pub(crate) fn aac_channels(profile: &DeviceProfile, wanted: u32) -> u32 {
    let decoded = profile.decoded_channels("aac").unwrap_or(u32::MAX);
    wanted.min(profile.audio_channels).min(decoded).clamp(1, 6)
}

/// The audio track played (playback.md#audio): the one asked for; else of
/// the first of `languages` (the profile's, [`Input::audio_languages`])
/// that a main track has, else of the default track's language. Languages
/// are compared as subtitles' are (`eng` is `en`), the closest to the tag
/// by RFC 4647 lookup, the language a group's code means looked up as it
/// ([`language::closeness`]); an undetermined track is
/// never taken for a language. Of that language: the main sound (not
/// commentary), the one the device plays as it is (its codec, with no more
/// channels than it decodes of it), at no more channels than its output
/// takes, then the most channels, then the one the file marks as the
/// original (a film's own English over a re-recorded one), then the
/// default; one for the hearing impaired (clearer dialogue) only where the
/// language has nothing else. With
/// `default_plays` (the file would play as it is on a device that plays
/// only its default track), the default where the device plays it comes
/// before the channels: another track would convert the stream, a device
/// mixes more channels down itself.
fn choose_audio<'a>(
    media: &'a MediaInfo,
    profile: &DeviceProfile,
    asked: Option<i64>,
    languages: &[String],
    default_plays: bool,
) -> Option<&'a MediaStream> {
    let tracks: Vec<&MediaStream> = media.streams.iter().filter(|s| s.kind == StreamKind::Audio).collect();
    if let Some(asked) = asked.and_then(|i| tracks.iter().find(|s| s.index == i)) {
        return Some(asked);
    }
    let default = media.default_audio()?;
    let candidates = wanted_tracks(&tracks, default, languages);
    let channels = |s: &MediaStream| s.channels.unwrap_or(2);
    candidates
        .into_iter()
        .max_by_key(|(s, close)| {
            let plays = profile.plays_track(&s.codec, channels(s));
            let kept = default_plays && s.index == default.index;
            let fits = channels(s) <= i64::from(profile.audio_channels) || profile.passes_through(&s.codec);
            let most = channels(s).min(i64::from(profile.audio_channels));
            (*close, !s.is_hearing_impaired(), plays, kept, fits, most, s.original, s.index == default.index, -s.index)
        })
        .map(|(s, _)| s)
        .or(Some(default))
}

/// The audio that plays unless another is asked for, whatever the device
/// ([`choose_audio`] without one): of the profile's `languages`, else the
/// default's, the main sound, one not for the hearing impaired, the one
/// marked original, the default, then the first.
pub fn audio_plays<'a>(media: &'a MediaInfo, languages: &[String]) -> Option<&'a MediaStream> {
    let tracks: Vec<&MediaStream> = media.streams.iter().filter(|s| s.kind == StreamKind::Audio).collect();
    let default = media.default_audio()?;
    wanted_tracks(&tracks, default, languages)
        .into_iter()
        .max_by_key(|(s, close)| (*close, !s.is_hearing_impaired(), s.original, s.index == default.index, -s.index))
        .map(|(s, _)| s)
        .or(Some(default))
}

/// The track of `wanted`'s language (a download's asked for), the main
/// sound first, then the closest, one not for the hearing impaired, the
/// one marked original, the default, the first; an extra
/// (commentary) only where it's all the language has. None for a code
/// that names no language.
pub fn audio_of_language<'a>(media: &'a MediaInfo, wanted: &str) -> Option<&'a MediaStream> {
    language::tag(wanted)?;
    let tracks: Vec<&MediaStream> = media.streams.iter().filter(|s| s.kind == StreamKind::Audio).collect();
    of_language(&tracks, Some(wanted))
        .into_iter()
        .max_by_key(|(s, close)| (!is_extra(s), *close, !s.is_hearing_impaired(), s.original, s.default, -s.index))
        .map(|(s, _)| s)
}

/// The tracks to choose among, with how close each is to the language:
/// those of the first of `languages` a main track has, else of the
/// default's language; the main sound alone where there's one.
fn wanted_tracks<'a>(
    tracks: &[&'a MediaStream],
    default: &MediaStream,
    languages: &[String],
) -> Vec<(&'a MediaStream, usize)> {
    // A code that names no language (`und`, `mul`, empty) isn't one to
    // look for: it would take the undetermined tracks for it.
    let found = languages
        .iter()
        .filter(|wanted| language::tag(wanted).is_some())
        .map(|wanted| of_language(tracks, Some(wanted)))
        .find(|found| found.iter().any(|(s, _)| !is_extra(s)))
        .unwrap_or_else(|| of_language(tracks, default.language.as_deref()));
    let main: Vec<(&MediaStream, usize)> = found.iter().copied().filter(|(s, _)| !is_extra(s)).collect();
    if main.is_empty() { found } else { main }
}

/// The tracks of `wanted`'s language, with how close each is to it; for
/// none, the undetermined ones.
fn of_language<'a>(tracks: &[&'a MediaStream], wanted: Option<&str>) -> Vec<(&'a MediaStream, usize)> {
    tracks.iter().filter_map(|s| Some((*s, language::closeness(wanted, s.language.as_deref())?))).collect()
}

/// Whether `index` is the track a player plays when it doesn't choose:
/// the one marked default, else the first.
fn is_default_audio(media: &MediaInfo, index: i64) -> bool {
    media.default_audio().is_some_and(|d| d.index == index)
}

/// Commentary or audio description: as the file marks it, else by its
/// title.
pub(crate) fn is_extra(s: &MediaStream) -> bool {
    s.is_audio_description() || s.is_commentary()
}

fn dedup(reasons: Vec<Reason>) -> Vec<Reason> {
    let mut kept = Vec::new();
    for reason in reasons {
        if !kept.contains(&reason) {
            kept.push(reason);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(codec: &str, width: i64, height: i64) -> MediaStream {
        MediaStream {
            index: 0,
            kind: StreamKind::Video,
            codec: codec.into(),
            width: Some(width),
            height: Some(height),
            ..MediaStream::default()
        }
    }

    fn audio(index: i64, codec: &str, channels: i64, language: &str) -> MediaStream {
        MediaStream {
            index,
            kind: StreamKind::Audio,
            codec: codec.into(),
            channels: Some(channels),
            language: Some(language.into()),
            ..MediaStream::default()
        }
    }

    fn media(streams: Vec<MediaStream>) -> MediaInfo {
        MediaInfo { container: Some("mkv".into()), duration_ms: Some(60_000), streams, ..MediaInfo::default() }
    }

    /// A browser: MP4 and WebM, H.264 and VP9 up to 4K, AAC and Opus in
    /// stereo, HLS by MPEG-TS and fMP4.
    fn browser() -> DeviceProfile {
        DeviceProfile {
            containers: vec!["mp4".into(), "webm".into()],
            video: vec![
                VideoDecoder { codec: "h264".into(), max_width: Some(3840), ..VideoDecoder::default() },
                VideoDecoder { codec: "vp9".into(), ..VideoDecoder::default() },
            ],
            audio_decode: vec!["aac".into(), "opus".into(), "mp3".into()],
            audio_channels: 2,
            hls: Some(Hls {
                segments: vec![Segments::Ts, Segments::Fmp4],
                variants: true,
                subtitles: false,
                audio: Vec::new(),
                ..Hls::default()
            }),
            ..DeviceProfile::default()
        }
    }

    fn asked_of<'a>(media: &'a MediaInfo, container: &'a str, profile: &'a DeviceProfile) -> Input<'a> {
        Input {
            media: Some(media),
            container: Some(container),
            profile,
            audio: None,
            audio_languages: &[],
            asked: None,
            no_copy: NoCopy::default(),
            converter: Converter { hevc_hardware: false, fmp4_segments: true, hdr_hevc: false, ..Converter::default() },
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        }
    }

    fn decided(media: &MediaInfo, container: &str, profile: &DeviceProfile) -> Result<Decision, NotPlayable> {
        decide(&asked_of(media, container, profile))
    }

    #[test]
    fn an_mp4_the_browser_plays_plays_as_it_is() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decided(&m, "mp4", &browser()).unwrap();
        assert_eq!(d.method, Method::Direct);
        assert_eq!(d.audio, Some(1));
        assert!(d.stream.is_none() && d.reasons.is_empty());
    }

    #[test]
    fn matroska_is_remuxed_into_mpeg_ts() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decided(&m, "mkv", &browser()).unwrap();
        assert_eq!(d.method, Method::Remux);
        assert_eq!(d.reasons, [Reason::Container]);
        let stream = d.stream.unwrap();
        assert_eq!(stream.segments, SegmentFormat::Ts);
        assert_eq!(stream.video.unwrap().mode, VideoMode::Copy);
        assert_eq!(stream.audio.unwrap().mode, AudioMode::Copy);
    }

    #[test]
    fn audio_the_device_lacks_is_converted_alone() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "dts", 6, "eng")]);
        let d = decided(&m, "mp4", &browser()).unwrap();
        assert_eq!(d.method, Method::Audio);
        assert_eq!(d.reasons, [Reason::AudioCodec]);
        let audio = d.stream.unwrap().audio.unwrap();
        assert_eq!((audio.mode, audio.codec, audio.channels), (AudioMode::Transcode, AudioCodec::Aac, Some(2)));
    }

    #[test]
    fn a_receiver_gets_e_ac_3_for_more_than_two_channels() {
        let mut tv = browser();
        tv.audio_passthrough = vec!["eac3".into()];
        let m = media(vec![video("h264", 1920, 1080), audio(1, "truehd", 8, "eng")]);
        let audio = decided(&m, "mkv", &tv).unwrap().stream.unwrap().audio.unwrap();
        assert_eq!((audio.codec, audio.channels), (AudioCodec::Eac3, Some(6)));
    }

    #[test]
    fn copies_a_player_turned_off_are_converted_and_e_ac_3_not_made_again() {
        let mut tv = browser();
        tv.audio_passthrough = vec!["eac3".into(), "ac3".into()];
        let m = media(vec![video("h264", 1920, 1080), audio(1, "eac3", 6, "eng")]);
        let with = |no_copy| {
            decide(&Input {
                media: Some(&m),
                container: Some("mp4"),
                profile: &tv,
                audio: None,
                audio_languages: &[],
                asked: None,
                no_copy,
                converter: Converter { fmp4_segments: true, ..Converter::default() },
                quality: None,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap()
        };
        assert_eq!(with(NoCopy::default()).method, Method::Direct);
        // Whether it plays as it is stays up to the rest, as in Jellyfin.
        assert_eq!(with(NoCopy { video: true, audio: true }).method, Method::Direct);
        let with = |no_copy| {
            decide(&Input {
                media: Some(&m),
                container: Some("mp4"),
                profile: &tv,
                audio: None,
                audio_languages: &[],
                asked: Some(Asked::Stream),
                no_copy,
                converter: Converter { fmp4_segments: true, ..Converter::default() },
                quality: None,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap()
        };
        assert_eq!(with(NoCopy::default()).method, Method::Remux);
        // The video converted, the sound copied as it plays.
        let d = with(NoCopy { video: true, audio: false });
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Transcode, &[Reason::AskedStream][..]));
        assert_eq!(d.stream.unwrap().audio.unwrap().mode, AudioMode::Copy);
        // The sound converted, never to E-AC-3 again: AC-3 5.1.
        let d = with(NoCopy { video: false, audio: true });
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Audio, &[Reason::AskedStream][..]));
        let stream = d.stream.unwrap();
        assert_eq!(stream.video.unwrap().mode, VideoMode::Copy);
        let sound = stream.audio.unwrap();
        assert_eq!((sound.mode, sound.codec, sound.channels), (AudioMode::Transcode, AudioCodec::Ac3, Some(6)));
        // Asked for as it is, it plays so whatever else.
        let d = decide(&Input {
            media: Some(&m),
            container: Some("mp4"),
            profile: &tv,
            audio: None,
            audio_languages: &[],
            asked: Some(Asked::Direct),
            no_copy: NoCopy { video: true, audio: true },
            converter: Converter::default(),
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        assert_eq!(d.method, Method::Direct);
        // Converted after a failure, it's H.264, though HEVC is made in
        // hardware and the device lists it.
        let mut hevc_tv = tv.clone();
        hevc_tv.video.push(VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() });
        let m = media(vec![video("hevc", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let converted = |no_copy, quality| {
            let d = decide(&Input {
                media: Some(&m),
                container: Some("mp4"),
                profile: &hevc_tv,
                audio: None,
                audio_languages: &[],
                asked: Some(Asked::Stream),
                no_copy,
                converter: Converter { fmp4_segments: true, hevc_hardware: true, ..Converter::default() },
                quality,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap();
            d.stream.unwrap().video.unwrap().codec
        };
        assert_eq!(converted(NoCopy::default(), Some(QualityId::M4)), VideoCodec::Hevc, "a lower quality is HEVC");
        assert_eq!(converted(NoCopy { video: true, audio: false }, None), VideoCodec::H264);
        // So is a source of another codec, which a first try might have made
        // HEVC; a device with no H.264 decoder still gets HEVC.
        let m = media(vec![video("av1", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let mut only_hevc = hevc_tv.clone();
        only_hevc.video.retain(|d| d.codec == "hevc");
        for (profile, codec) in [(&hevc_tv, VideoCodec::H264), (&only_hevc, VideoCodec::Hevc)] {
            let d = decide(&Input {
                media: Some(&m),
                container: Some("mp4"),
                profile,
                audio: None,
                audio_languages: &[],
                asked: Some(Asked::Stream),
                no_copy: NoCopy { video: true, audio: false },
                converter: Converter { fmp4_segments: true, hevc_hardware: true, ..Converter::default() },
                quality: None,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap();
            assert_eq!(d.stream.unwrap().video.unwrap().codec, codec);
        }
        // HDR the device shows stays HDR, as HEVC Main 10, rather than tone
        // mapped into H.264.
        let mut hdr = video("hevc", 3840, 2160);
        hdr.dynamic_range = Some(DynamicRange::Hdr10);
        hdr.profile = Some("Main 10".into());
        let m = media(vec![hdr, audio(1, "aac", 2, "eng")]);
        let mut hdr_tv = hevc_tv.clone();
        hdr_tv.hdr = vec![Hdr::Hdr10];
        let retried = |profile: &DeviceProfile, hdr_hevc| {
            let d = decide(&Input {
                media: Some(&m),
                container: Some("mkv"),
                profile,
                audio: None,
                audio_languages: &[],
                asked: Some(Asked::Stream),
                no_copy: NoCopy { video: true, audio: false },
                converter: Converter { fmp4_segments: true, hevc_hardware: true, hdr_hevc, ..Converter::default() },
                quality: None,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap();
            let video = d.stream.unwrap().video.unwrap();
            (video.codec, video.dynamic_range)
        };
        assert_eq!(retried(&hdr_tv, true), (VideoCodec::Hevc, OutputRange::Hdr10));
        assert_eq!(retried(&hdr_tv, false), (VideoCodec::H264, OutputRange::Sdr), "Main 10 isn't made");
        assert_eq!(retried(&hevc_tv, true), (VideoCodec::H264, OutputRange::Sdr), "the device shows no HDR");
    }

    #[test]
    fn hevc_the_browser_lacks_is_transcoded_to_h264() {
        let m = media(vec![video("hevc", 3840, 2160), audio(1, "aac", 2, "eng")]);
        let d = decided(&m, "mkv", &browser()).unwrap();
        assert_eq!(d.method, Method::Transcode);
        assert!(d.reasons.contains(&Reason::VideoCodec));
        let stream = d.stream.unwrap();
        let video = stream.video.unwrap();
        assert_eq!((video.mode, video.codec, video.max_width), (VideoMode::Transcode, VideoCodec::H264, Some(3840)));
        assert_eq!(video.dynamic_range, OutputRange::Sdr);
        assert_eq!(stream.audio.unwrap().mode, AudioMode::Copy, "AAC is copied beside converted video");
        assert_eq!(stream.segments, SegmentFormat::Ts);
    }

    #[test]
    fn hdr_the_screen_doesnt_show_is_tone_mapped() {
        let mut v = video("h264", 1920, 1080);
        v.dynamic_range = Some(DynamicRange::Hdr10);
        let m = media(vec![v, audio(1, "aac", 2, "eng")]);
        let d = decided(&m, "mp4", &browser()).unwrap();
        assert_eq!(d.method, Method::Transcode);
        assert_eq!(d.reasons, [Reason::DynamicRange]);
        let mut hdr = browser();
        hdr.hdr = vec![Hdr::Hdr10];
        assert_eq!(decided(&m, "mp4", &hdr).unwrap().method, Method::Direct);
    }

    #[test]
    fn dolby_vision_with_an_hdr10_base_plays_where_hdr10_shows() {
        let mut v = video("hevc", 3840, 2160);
        v.dynamic_range = Some(DynamicRange::DolbyVision);
        v.dv_profile = Some(8);
        v.dv_bl_compat = Some(1);
        let mut tv = browser();
        tv.containers.push("mkv".into());
        tv.video.push(VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() });
        tv.hdr = vec![Hdr::Hdr10];
        let m = media(vec![v, audio(1, "aac", 2, "eng")]);
        assert_eq!(decided(&m, "mkv", &tv).unwrap().method, Method::Direct);
        tv.hdr.clear();
        assert_eq!(decided(&m, "mkv", &tv).unwrap().method, Method::Transcode);
    }

    #[test]
    fn a_decoders_limits_count() {
        let mut v = video("h264", 1920, 1080);
        v.profile = Some("High 10".into());
        let mut p = browser();
        p.video[0].profiles = vec!["High".into(), "Main".into()];
        let m = media(vec![v, audio(1, "aac", 2, "eng")]);
        assert!(decided(&m, "mp4", &p).unwrap().reasons.contains(&Reason::VideoProfile));
        let m = media(vec![video("h264", 7680, 4320), audio(1, "aac", 2, "eng")]);
        assert!(decided(&m, "mp4", &browser()).unwrap().reasons.contains(&Reason::VideoSize));
    }

    /// A device whose H.264 decoder declares 1920×1080.
    fn full_hd() -> DeviceProfile {
        let mut p = browser();
        p.video[0].max_width = Some(1920);
        p.video[0].max_height = Some(1080);
        p
    }

    #[test]
    fn a_decoders_size_fits_either_way_round() {
        let portrait = media(vec![video("h264", 1080, 1920), audio(1, "aac", 2, "eng")]);
        assert_eq!(decided(&portrait, "mp4", &full_hd()).unwrap().method, Method::Direct, "a phone's video");
        let mut sideways = video("h264", 1920, 1080);
        sideways.rotation = Some(270);
        let m = media(vec![sideways, audio(1, "aac", 2, "eng")]);
        assert_eq!(decided(&m, "mp4", &full_hd()).unwrap().method, Method::Direct, "stored sideways");
        // Its long side over the limits' long one, or its short over their
        // short one.
        for (w, h) in [(1080, 2400), (1200, 1920), (2400, 1080)] {
            let m = media(vec![video("h264", w, h), audio(1, "aac", 2, "eng")]);
            assert!(decided(&m, "mp4", &full_hd()).unwrap().reasons.contains(&Reason::VideoSize), "{w}×{h}");
        }
        // A limit alone is its own side's.
        let mut wide_only = browser();
        wide_only.video[0].max_width = Some(1920);
        let m = media(vec![video("h264", 1080, 2400), audio(1, "aac", 2, "eng")]);
        assert_eq!(decided(&m, "mp4", &wide_only).unwrap().method, Method::Direct);
        // Against the picture as stored, which the decoder decodes.
        let mut short_only = browser();
        short_only.video[0].max_height = Some(1080);
        let mut sideways = video("h264", 1920, 1080);
        sideways.rotation = Some(90);
        let m = media(vec![sideways, audio(1, "aac", 2, "eng")]);
        assert_eq!(decided(&m, "mp4", &short_only).unwrap().method, Method::Direct);
    }

    #[test]
    fn a_video_of_one_side_known_isnt_taken_for_portrait() {
        let mut v = video("hevc", 1920, 1080);
        v.width = None;
        let mut m = media(vec![v, audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(10_000_000);
        let v = decided(&m, "mkv", &browser()).unwrap().stream.unwrap().video.unwrap();
        assert_eq!((v.max_width, v.max_height), (Some(1920), Some(1080)));
    }

    #[test]
    fn a_portrait_conversion_is_kept_to_a_decoders_limits_turned() {
        let mut m = media(vec![video("hevc", 2160, 3840), audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(40_000_000);
        let d = decided(&m, "mkv", &full_hd()).unwrap();
        let v = d.stream.unwrap().video.unwrap();
        assert_eq!((v.max_width, v.max_height), (Some(1080), Some(1920)), "not 1080 lines tall");
        assert_eq!(d.converted_at, Some(QualityId::M20), "the decoder's 1080p");
        let mut m = media(vec![video("hevc", 3840, 2160), audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(40_000_000);
        let v = decided(&m, "mkv", &full_hd()).unwrap().stream.unwrap().video.unwrap();
        assert_eq!((v.max_width, v.max_height), (Some(1920), Some(1080)), "landscape as before");
    }

    #[test]
    fn hevc_in_fmp4_is_copied_where_the_device_decodes_it() {
        let mut p = browser();
        p.video.push(VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() });
        let m = media(vec![video("hevc", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decided(&m, "mkv", &p).unwrap();
        assert_eq!(d.method, Method::Remux);
        assert_eq!(d.stream.unwrap().segments, SegmentFormat::Fmp4);
    }

    #[test]
    fn a_copied_picture_that_ends_before_its_sound_goes_into_fmp4_where_the_device_takes_it() {
        let mut m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let mut segments = |picture: Option<i64>, sound: i64, profile: &DeviceProfile| {
            m.streams[0].ends_ms = picture;
            m.streams[1].ends_ms = Some(sound);
            decided(&m, "mkv", profile).unwrap().stream.unwrap().segments
        };
        assert_eq!(segments(Some(3_000_000), 3_060_000, &browser()), SegmentFormat::Fmp4);
        for (picture, sound) in [(Some(3_000_000), 3_001_000), (Some(3_060_000), 3_000_000), (None, 3_000_000)] {
            assert_eq!(segments(picture, sound, &browser()), SegmentFormat::Ts, "{picture:?} {sound}");
        }
        let mut ts_only = browser();
        ts_only.hls.as_mut().unwrap().segments = vec![Segments::Ts];
        assert_eq!(segments(Some(3_000_000), 3_060_000, &ts_only), SegmentFormat::Ts);
    }

    #[test]
    fn sound_that_ends_well_before_the_picture_is_converted_to_what_the_device_takes() {
        let mut tv = browser();
        tv.audio_passthrough = vec!["eac3".into()];
        let mut m = media(vec![video("h264", 1920, 1080), audio(1, "eac3", 6, "eng")]);
        let mut sound = |ends: Option<i64>| {
            (m.streams[0].ends_ms, m.streams[1].ends_ms) = (Some(3_060_000), ends);
            let d = decided(&m, "mkv", &tv).unwrap();
            let made = d.stream.unwrap().audio.unwrap();
            (d.method, d.reasons, made.mode, made.codec, made.channels)
        };
        let copied = sound(Some(3_055_000));
        assert_eq!((copied.0, copied.2), (Method::Remux, AudioMode::Copy));
        assert_eq!(sound(None), copied);
        let made = sound(Some(3_045_000));
        assert_eq!((made.0, made.2, made.3, made.4), (Method::Audio, AudioMode::Transcode, AudioCodec::Eac3, Some(6)));
        assert_eq!(made.1, copied.1, "no fault of the codec's");
    }

    #[test]
    fn the_main_sound_in_the_default_language_is_chosen() {
        let mut commentary = audio(1, "aac", 2, "eng");
        commentary.title = Some("Director's commentary".into());
        let mut main = audio(2, "dts", 6, "eng");
        main.default = true;
        let stereo = audio(3, "aac", 2, "eng");
        let french = audio(4, "aac", 2, "fre");
        let m = media(vec![video("h264", 1920, 1080), commentary, main, stereo, french]);
        let d = decided(&m, "mp4", &browser()).unwrap();
        assert_eq!(d.audio, Some(3), "the main sound the browser plays as it is");
        assert_eq!(d.method, Method::Remux, "not the default track, and a browser doesn't switch: remuxed");
        assert_eq!(d.reasons, [Reason::AudioTrack]);
    }

    #[test]
    fn audio_description_is_chosen_only_where_its_language_has_nothing_else() {
        // Marked so by the file, untitled, and first of its language.
        let mut described = audio(1, "aac", 2, "eng");
        described.audio_description = true;
        let m = media(vec![video("h264", 1920, 1080), described.clone(), audio(2, "aac", 2, "eng")]);
        assert_eq!(chosen_for(&m, None, &["en"]), Some(2));
        assert_eq!(audio_of_language(&m, "eng").map(|s| s.index), Some(2));
        let alone = media(vec![video("h264", 1920, 1080), described]);
        assert_eq!(audio_of_language(&alone, "eng").map(|s| s.index), Some(1));
    }

    #[test]
    fn marked_commentary_is_passed_over_and_the_original_preferred() {
        // Untitled, but marked so by the file.
        let mut commentary = audio(1, "aac", 2, "eng");
        commentary.commentary = true;
        let mut dub = audio(2, "aac", 2, "eng");
        dub.default = true;
        let mut original = audio(3, "aac", 2, "eng");
        original.original = true;
        let m = media(vec![video("h264", 1920, 1080), commentary.clone(), dub, original]);
        assert_eq!(chosen_for(&m, None, &["en"]), Some(3), "the original over the default, never the commentary");
        assert_eq!(audio_of_language(&m, "eng").map(|s| s.index), Some(3), "a download's too");
        // Clearer dialogue, marked for the hearing impaired, isn't the
        // main sound's first choice even marked original.
        let mut clearer = audio(4, "aac", 2, "eng");
        (clearer.hearing_impaired, clearer.original) = (true, true);
        let mut with_clearer = m.clone();
        with_clearer.streams.push(clearer);
        assert_eq!(chosen_for(&with_clearer, None, &["en"]), Some(3));
        assert_eq!(audio_of_language(&with_clearer, "eng").map(|s| s.index), Some(3));
        // Even where it's the one a stereo browser plays as it is.
        let mut main = audio(1, "eac3", 6, "eng");
        main.default = true;
        let mut sdh = audio(2, "aac", 2, "eng");
        sdh.title = Some("English SDH".into());
        let m = media(vec![video("h264", 1920, 1080), main, sdh]);
        assert_eq!(chosen_for(&m, None, &["en"]), Some(1));
        let alone = media(vec![video("h264", 1920, 1080), commentary, audio(2, "aac", 2, "fre")]);
        assert_eq!(audio_of_language(&alone, "eng").map(|s| s.index), Some(1), "all the language has");
        assert_eq!(chosen_for(&alone, None, &["en"]), Some(1), "no main English: the default's language");
    }

    /// The audio chosen for a profile wanting `languages`, on a browser,
    /// with `asked` the track asked for.
    fn chosen_for(m: &MediaInfo, asked: Option<i64>, languages: &[&str]) -> Option<i64> {
        let languages: Vec<String> = languages.iter().map(|l| (*l).to_owned()).collect();
        let d = decide(&Input {
            media: Some(m),
            container: Some("mkv"),
            profile: &browser(),
            audio: asked,
            audio_languages: &languages,
            asked: None,
            no_copy: NoCopy::default(),
            converter: Converter { fmp4_segments: true, ..Converter::default() },
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        if asked.is_none() {
            assert_eq!(audio_plays(m, &languages).map(|s| s.index), d.audio, "a work's page offers what plays");
        }
        d.audio
    }

    #[test]
    fn the_profiles_languages_choose_the_audio_in_order() {
        // An English film whose file's default track is a Russian dub.
        let mut russian = audio(1, "aac", 2, "rus");
        russian.default = true;
        let mut commentary = audio(2, "aac", 2, "eng");
        commentary.title = Some("Commentary".into());
        let mut m = media(vec![video("h264", 1920, 1080), russian, commentary, audio(3, "aac", 2, "eng")]);
        // The work's original language, then the profile's own.
        assert_eq!(chosen_for(&m, None, &["en", "fr"]), Some(3), "the original, its main sound");
        assert_eq!(chosen_for(&m, None, &["ja", "en-GB"]), Some(3), "no Japanese: the profile's English");
        assert_eq!(chosen_for(&m, None, &["ja", "de"]), Some(1), "neither: the file's default");
        assert_eq!(chosen_for(&m, None, &[]), Some(1), "none wanted: the file's default");
        assert_eq!(chosen_for(&m, Some(1), &["en"]), Some(1), "a track asked for comes first");
        // A language only a commentary has isn't the work's sound, but a
        // download that asks for it by name gets it.
        m.streams.truncate(3);
        assert_eq!(chosen_for(&m, None, &["en"]), Some(1));
        assert_eq!(audio_of_language(&m, "eng").map(|s| s.index), Some(2));
        assert_eq!(audio_of_language(&m, "und"), None);
        // An undetermined track is never taken for a language.
        let unknown = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "und"), audio(2, "aac", 2, "rus")]);
        assert_eq!(chosen_for(&unknown, None, &["en"]), Some(1), "the default, not because it may be English");
        // Nor is a code that names no language looked for.
        let mut russian = audio(2, "aac", 2, "rus");
        russian.default = true;
        let unknown = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "und"), russian]);
        assert_eq!(chosen_for(&unknown, None, &["und", "mul", ""]), Some(2), "the default, not the undetermined");
    }

    #[test]
    fn a_groups_code_takes_the_language_it_means_with_a_region_over_another_of_the_groups() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "nn"), audio(2, "aac", 2, "nb-NO")]);
        assert_eq!(chosen_for(&m, None, &["no"]), Some(2), "Bokmål, not the Nynorsk before it");
        assert_eq!(chosen_for(&m, None, &["nn"]), Some(1));
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "yue"), audio(2, "aac", 2, "cmn-Hans")]);
        assert_eq!(chosen_for(&m, None, &["zh"]), Some(2), "Mandarin, not the Cantonese before it");
        assert_eq!(chosen_for(&m, None, &["zh-Hant"]), Some(2));
        assert_eq!(chosen_for(&m, None, &["yue-HK"]), Some(1), "Mandarin is never closer to Cantonese");
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "cmn"), audio(2, "aac", 2, "yue-TW")]);
        assert_eq!(chosen_for(&m, None, &["yue-HK"]), Some(2));
        let m = media(vec![audio(1, "aac", 2, "zh"), audio(2, "aac", 2, "yue-HK")]);
        assert_eq!(chosen_for(&m, None, &["yue"]), Some(2));
        let m = media(vec![audio(1, "aac", 2, "cmn"), audio(2, "aac", 2, "fr")]);
        assert_eq!(chosen_for(&m, None, &["yue", "fr"]), Some(2));
    }

    #[test]
    fn a_default_track_the_device_plays_keeps_the_file_playing_as_it_is_whatever_its_channels() {
        // Safari: AC-3 and E-AC-3 decoded, stereo out (as it said before it
        // said 5.1, which it mixes down).
        let mut safari = browser();
        safari.audio_decode.extend(["ac3".into(), "eac3".into()]);
        let mut main = audio(1, "ac3", 6, "eng");
        main.default = true;
        let stereo = audio(2, "aac", 2, "eng");
        let m = media(vec![video("h264", 1920, 1080), main, stereo]);
        let d = decided(&m, "mp4", &safari).unwrap();
        assert_eq!((d.method, d.audio), (Method::Direct, Some(1)), "the stereo track would convert it: {d:?}");
        // Streamed anyway (Matroska), the track that fits is copied.
        let d = decided(&m, "mkv", &safari).unwrap();
        assert_eq!((d.method, d.audio), (Method::Remux, Some(2)));
        // Saying 5.1, the default fits too.
        safari.audio_channels = 6;
        let d = decided(&m, "mkv", &safari).unwrap();
        assert_eq!((d.method, d.audio), (Method::Remux, Some(1)));
        // A quality asked for converts the video anyway: the track that fits.
        safari.audio_channels = 2;
        let lowered = decide(&Input {
            media: Some(&m),
            container: Some("mp4"),
            profile: &safari,
            audio: None,
            audio_languages: &[],
            asked: None,
            no_copy: NoCopy::default(),
            converter: Converter { fmp4_segments: true, ..Converter::default() },
            quality: Some(QualityId::M4),
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        assert_eq!(lowered.audio, Some(2), "{lowered:?}");
        // A player that switches tracks itself still gets the one that fits.
        let mut switches = browser();
        switches.audio_decode.push("ac3".into());
        switches.audio_track_switching = true;
        assert_eq!(decided(&m, "mp4", &switches).unwrap().audio, Some(2));
    }

    /// A Roku Ultra's profile: 1080p H.264, AAC decoded in stereo only,
    /// AC-3 and E-AC-3 decoded too, and passed through to a 5.1 system
    /// with `surround`.
    fn roku(surround: bool) -> DeviceProfile {
        let (channels, passthrough) = if surround { (6, vec!["ac3".into(), "eac3".into()]) } else { (2, vec![]) };
        DeviceProfile {
            containers: ["mp4", "m4v", "mov", "mkv"].map(str::to_owned).to_vec(),
            video: vec![VideoDecoder { codec: "h264".into(), max_height: Some(1080), ..VideoDecoder::default() }],
            audio_decode: ["aac", "mp3", "ac3", "eac3"].map(str::to_owned).to_vec(),
            audio_decode_channels: [("aac".to_owned(), 2)].into(),
            audio_passthrough: passthrough,
            audio_channels: channels,
            hls: Some(Hls { segments: vec![Segments::Ts], variants: true, subtitles: false, ..Hls::default() }),
            ..DeviceProfile::default()
        }
        .bounded()
    }

    #[test]
    fn under_a_quality_cap_surround_is_kept_and_the_video_gives_up_its_bitrate() {
        let at = |m: &MediaInfo, profile: &DeviceProfile, quality| {
            decide(&Input {
                media: Some(m),
                container: Some("mkv"),
                profile,
                audio: None,
                audio_languages: &[],
                asked: None,
                no_copy: NoCopy::default(),
                converter: Converter::default(),
                quality: Some(quality),
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap()
            .stream
            .unwrap()
        };
        // DTS 5.1 on a Roku with a receiver: E-AC-3 5.1 at 640 kbit/s, and
        // the video 2 Mbps less that, so the stream keeps to 2 Mbps.
        let dts = media(vec![video("h264", 1920, 1080), audio(1, "dts", 6, "eng")]);
        let stream = at(&dts, &roku(true), QualityId::M2);
        let a = stream.audio.as_ref().unwrap();
        assert_eq!((a.codec, a.channels), (AudioCodec::Eac3, Some(6)));
        assert_eq!(stream.sound_kbps, 640);
        assert_eq!(stream.video.unwrap().max_bitrate_kbps, Some(2_000 - 640));
        // Stereo AAC: 192 of it.
        let stream = at(&dts, &roku(false), QualityId::M2);
        assert_eq!(stream.sound_kbps, 192);
        assert_eq!(stream.video.unwrap().max_bitrate_kbps, Some(2_000 - 192));
        // A track copied gives up its own bitrate.
        let mut ac3 = audio(1, "ac3", 6, "eng");
        ac3.bitrate = Some(448_000);
        let m = media(vec![video("h264", 1920, 1080), ac3]);
        let stream = at(&m, &roku(true), QualityId::M2);
        assert_eq!(stream.audio.as_ref().unwrap().mode, AudioMode::Copy);
        assert_eq!(stream.sound_kbps, 448);
        assert_eq!(stream.video.unwrap().max_bitrate_kbps, Some(2_000 - 448));
    }

    #[test]
    fn surround_sound_copied_into_fmp4_takes_its_own_bitrate() {
        let mut profile = browser();
        profile.audio_channels = 6;
        for codec in ["flac", "opus", "alac"] {
            profile.audio_decode = vec![codec.into(), "aac".into()];
            let mut track = audio(1, codec, 6, "eng");
            track.bitrate = Some(2_500_000);
            let m = media(vec![video("vp9", 1920, 1080), track.clone()]);
            let decision = decided(&m, "mkv", &profile).unwrap();
            assert_eq!(decision.method, Method::Remux);
            let stream = decision.stream.unwrap();
            assert_eq!((stream.segments, stream.sound_kbps), (SegmentFormat::Fmp4, 2_500));
            let m = media(vec![video("h264", 1920, 1080), track]);
            let decision = decided(&m, "mkv", &profile).unwrap();
            assert_eq!(decision.method, Method::Audio);
            assert_eq!(decision.stream.unwrap().segments, SegmentFormat::Ts);
        }
    }

    #[test]
    fn a_lossless_track_is_converted_beside_converted_video() {
        let converter = Converter { hevc_hardware: true, fmp4_segments: true, ..Converter::default() };
        let mut profile = browser();
        profile.audio_channels = 6;
        profile.audio_decode = vec!["flac".into(), "eac3".into(), "aac".into()];
        profile.video.push(crate::profile::VideoDecoder { codec: "hevc".into(), ..Default::default() });
        let plan = |profile: &DeviceProfile, codec, bitrate, quality| {
            let mut track = audio(1, "flac", 6, "eng");
            track.bitrate = bitrate;
            let m = media(vec![video(codec, 1920, 1080), track]);
            let input = Input {
                media: Some(&m),
                container: Some("mkv"),
                profile,
                audio: None,
                audio_languages: &[],
                asked: None,
                no_copy: NoCopy::default(),
                converter,
                quality,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            };
            decide(&input).unwrap().stream.unwrap()
        };
        // A codec the browser doesn't play: its video is converted.
        profile.hls.as_mut().unwrap().variants = false;
        let at_2m = plan(&profile, "mpeg2video", Some(2_500_000), Some(QualityId::M2));
        assert_eq!(at_2m.segments, SegmentFormat::Fmp4);
        let sound = at_2m.audio.unwrap();
        assert_eq!((sound.mode, sound.codec, sound.channels), (AudioMode::Transcode, AudioCodec::Eac3, Some(6)));
        assert_eq!((at_2m.sound_kbps, at_2m.video.unwrap().max_bitrate_kbps), (640, Some(2_000 - 640)));
        // At the Original too, which is made at a quality the server picks.
        let original = plan(&profile, "mpeg2video", None, None);
        assert_eq!((original.audio.unwrap().mode, original.sound_kbps), (AudioMode::Transcode, 640));
        // Beside video sent as it is it stays, and what it takes is
        // reckoned where the file doesn't say.
        let copied = plan(&profile, "hevc", None, None);
        assert_eq!((copied.audio.unwrap().mode, copied.sound_kbps), (AudioMode::Copy, 4_147));
        profile.hls.as_mut().unwrap().variants = true;
        let sized = plan(&profile, "mpeg2video", None, None);
        assert!(!sized.variants.is_empty());
        assert_eq!(sized.audio.unwrap().mode, AudioMode::Transcode);
    }

    #[test]
    fn audio_with_more_channels_than_the_player_decodes_is_converted() {
        let aac = |channels| media(vec![video("h264", 1920, 1080), audio(1, "aac", channels, "eng")]);
        // Stereo AAC plays as it is; 5.1 AAC is converted, the video copied.
        assert_eq!(decided(&aac(2), "mkv", &roku(false)).unwrap().method, Method::Direct);
        let converted = |profile: &DeviceProfile| {
            let d = decided(&aac(6), "mkv", profile).unwrap();
            assert_eq!((d.method, d.reasons.as_slice()), (Method::Audio, &[Reason::AudioChannels][..]));
            let stream = d.stream.unwrap();
            assert_eq!(stream.video.map(|v| v.mode), Some(VideoMode::Copy));
            let a = stream.audio.unwrap();
            assert_eq!(a.mode, AudioMode::Transcode);
            (a.codec, a.channels)
        };
        assert_eq!(converted(&roku(false)), (AudioCodec::Aac, Some(2)));
        assert_eq!(converted(&roku(true)), (AudioCodec::Eac3, Some(6)));
        // A surround output with nothing but AAC: stereo AAC, what it
        // decodes.
        let mut only_aac = roku(true);
        (only_aac.audio_decode, only_aac.audio_passthrough) = (vec!["aac".into()], vec![]);
        assert_eq!(converted(&only_aac), (AudioCodec::Aac, Some(2)));
        // In a stream it needs anyway, it isn't copied either.
        let d = decide(&Input {
            media: Some(&aac(6)),
            container: Some("mkv"),
            profile: &roku(false),
            audio: None,
            audio_languages: &[],
            asked: None,
            no_copy: NoCopy::default(),
            converter: Converter { fmp4_segments: true, ..Converter::default() },
            quality: Some(QualityId::M4),
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        let a = d.stream.unwrap().audio.unwrap();
        assert_eq!((a.mode, a.codec, a.channels), (AudioMode::Transcode, AudioCodec::Aac, Some(2)));
        // Passed through, a codec's decoded channels don't count.
        let mut tv = roku(true);
        tv.audio_decode_channels = [("aac".to_owned(), 2), ("eac3".to_owned(), 2)].into();
        let eac3 = media(vec![video("h264", 1920, 1080), audio(1, "eac3", 6, "eng")]);
        assert_eq!(decided(&eac3, "mkv", &tv).unwrap().method, Method::Direct);
        tv.audio_passthrough = vec![];
        assert_eq!(decided(&eac3, "mkv", &tv).unwrap().reasons, [Reason::AudioChannels]);
        // Players that don't say, or say more, play it as before.
        let mut unsaid = roku(false);
        unsaid.audio_decode_channels.clear();
        assert_eq!(decided(&aac(6), "mkv", &unsaid).unwrap().method, Method::Direct);
        let mut more = roku(false);
        more.audio_decode_channels = [("aac".to_owned(), 6)].into();
        assert_eq!(decided(&aac(6), "mkv", &more).unwrap().method, Method::Direct);
        assert_eq!(decided(&aac(8), "mkv", &more).unwrap().reasons, [Reason::AudioChannels]);
        // A codec it doesn't decode at all is the reason, whatever its channels.
        let dts = media(vec![video("h264", 1920, 1080), audio(1, "dts", 6, "eng")]);
        assert_eq!(decided(&dts, "mkv", &more).unwrap().reasons, [Reason::AudioCodec]);
    }

    /// What 5.1 DTS in Matroska is converted to on `profile`, the video
    /// copied.
    fn surround_made(profile: &DeviceProfile, channels: i64) -> (AudioCodec, Option<u32>) {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "dts", channels, "eng")]);
        let d = decided(&m, "mkv", profile).unwrap();
        assert_eq!(d.method, Method::Audio);
        assert!(d.reasons.contains(&Reason::AudioCodec), "{:?}", d.reasons);
        let a = d.stream.unwrap().audio.unwrap();
        assert_eq!(a.mode, AudioMode::Transcode);
        (a.codec, a.channels)
    }

    #[test]
    fn surround_is_converted_to_the_ac_3_or_e_ac_3_a_device_decodes() {
        // A Roku with no receiver: AAC in stereo only, AC-3 and E-AC-3
        // decoded at its 5.1 output.
        let mut tv = roku(false);
        tv.audio_channels = 6;
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Eac3, Some(6)));
        assert_eq!(surround_made(&tv, 8), (AudioCodec::Eac3, Some(6)), "5.1 at most");
        // Its streams take AC-3 but not E-AC-3 (a Jellyfin app's HLS
        // profile), or AAC alone.
        tv.hls.as_mut().unwrap().audio = vec!["aac".into(), "ac3".into()];
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Ac3, Some(6)));
        tv.hls.as_mut().unwrap().audio = vec!["aac".into()];
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Aac, Some(2)));
        tv.hls.as_mut().unwrap().audio.clear();
        // E-AC-3 decoded in stereo only: AC-3 5.1; both, stereo AAC.
        tv.audio_decode_channels.insert("eac3".into(), 2);
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Ac3, Some(6)));
        tv.audio_decode_channels.insert("ac3".into(), 2);
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Aac, Some(2)));
        // A codec decoded in fewer channels than AAC: AAC's.
        tv.audio_decode_channels = [("aac".to_owned(), 6), ("eac3".to_owned(), 4), ("ac3".to_owned(), 4)].into();
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Aac, Some(6)));
        // As many: E-AC-3.
        tv.audio_decode_channels = [("aac".to_owned(), 6)].into();
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Eac3, Some(6)));
        // A stereo source stays stereo AAC.
        assert_eq!(surround_made(&tv, 2), (AudioCodec::Aac, Some(2)));
        // A stereo output, though it decodes AC-3 and E-AC-3: unchanged,
        // stereo AAC.
        assert_eq!(surround_made(&roku(false), 6), (AudioCodec::Aac, Some(2)));
        // The player failed on the track or what it was made into: AAC,
        // never E-AC-3 or AC-3 it decodes again.
        let mut tv = roku(false);
        tv.audio_channels = 6;
        for track in [audio(1, "eac3", 6, "eng"), audio(1, "dts", 6, "eng")] {
            let again = convert_audio(&track, &tv, SegmentFormat::Ts, true);
            assert_eq!((again.codec, again.channels), (AudioCodec::Aac, Some(2)), "{}", track.codec);
        }
        // Passed through, the receiver's other one: DTS made E-AC-3
        // failed, so AC-3.
        let mut receiver = tv.clone();
        receiver.audio_passthrough = vec!["eac3".into(), "ac3".into()];
        let dts = audio(1, "dts", 6, "eng");
        assert_eq!(convert_audio(&dts, &receiver, SegmentFormat::Ts, false).codec, AudioCodec::Eac3);
        let again = convert_audio(&dts, &receiver, SegmentFormat::Ts, true);
        assert_eq!((again.codec, again.channels), (AudioCodec::Ac3, Some(6)));
        // AC-3 it passes through failed copied: E-AC-3, never made.
        let again = convert_audio(&audio(1, "ac3", 6, "eng"), &receiver, SegmentFormat::Ts, true);
        assert_eq!((again.codec, again.channels), (AudioCodec::Eac3, Some(6)));
        // AAC is copied into its streams whatever they name.
        let mut mp3 = tv.clone();
        mp3.hls.as_mut().unwrap().audio = vec!["mp3".into()];
        let aac = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decided(&aac, "webm", &mp3).unwrap();
        assert_eq!((d.method, d.stream.unwrap().audio.unwrap().mode), (Method::Remux, AudioMode::Copy));
        // Of as many channels, the first its streams name.
        tv.audio_decode_channels.clear();
        tv.hls.as_mut().unwrap().audio = vec!["aac".into(), "ac3".into(), "eac3".into()];
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Aac, Some(6)));
        tv.hls.as_mut().unwrap().audio = vec!["ac3".into(), "eac3".into(), "aac".into()];
        assert_eq!(surround_made(&tv, 6), (AudioCodec::Ac3, Some(6)));
        // A track it decodes in files is copied into a stream only where
        // its streams take the codec: else converted.
        tv.hls.as_mut().unwrap().audio = vec!["ac3".into(), "aac".into()];
        let m = media(vec![video("h264", 1920, 1080), audio(1, "eac3", 6, "eng")]);
        let d = decided(&m, "webm", &tv).unwrap();
        assert_eq!(d.method, Method::Audio);
        let a = d.stream.unwrap().audio.unwrap();
        assert_eq!((a.mode, a.codec, a.channels), (AudioMode::Transcode, AudioCodec::Ac3, Some(6)));
        tv.hls.as_mut().unwrap().audio.push("eac3".into());
        let d = decided(&m, "webm", &tv).unwrap();
        assert_eq!((d.method, d.stream.unwrap().audio.unwrap().mode), (Method::Remux, AudioMode::Copy));
    }

    /// As web/src/profile.ts says of Safari: E-AC-3 and AC-3 decoded, 5.1
    /// out (it mixes down to the speakers it has).
    fn safari() -> DeviceProfile {
        DeviceProfile {
            containers: ["mp4", "m4v", "mov"].map(str::to_owned).to_vec(),
            video: vec![VideoDecoder { codec: "h264".into(), ..VideoDecoder::default() }],
            audio_decode: ["aac", "mp3", "flac", "ac3", "eac3"].map(str::to_owned).to_vec(),
            audio_channels: 6,
            hls: Some(Hls {
                segments: vec![Segments::Ts, Segments::Fmp4],
                variants: true,
                subtitles: false,
                audio: ["eac3", "ac3", "mp3", "flac", "aac"].map(str::to_owned).to_vec(),
                ..Hls::default()
            }),
            ..DeviceProfile::default()
        }
    }

    #[test]
    fn a_browser_that_leaves_out_what_it_refused_ends_at_aac() {
        // The web client's ladder (player/refused.ts): each codec it refused is
        // left out of what it decodes, not of what its streams name.
        let mut safari = safari();
        for source in ["dts", "truehd", "eac3", "ac3"] {
            let m = media(vec![video("h264", 1920, 1080), audio(1, source, 6, "eng")]);
            let mut profile = safari.clone();
            let mut sent = Vec::new();
            loop {
                let made = decided(&m, "mkv", &profile).unwrap().stream.unwrap().audio.unwrap();
                let codec = if made.mode == AudioMode::Copy { source } else { made.codec.as_str() }.to_owned();
                assert!(!sent.contains(&codec), "{source}: {codec} sent again after {sent:?}");
                sent.push(codec.clone());
                if codec == "aac" {
                    assert_eq!(made.channels, Some(6));
                    break;
                }
                profile.audio_decode.retain(|c| *c != codec);
            }
            let ladder: &[&str] = if source == "ac3" { &["ac3", "eac3", "aac"] } else { &["eac3", "ac3", "aac"] };
            assert_eq!(sent, ladder, "{source}");
        }
        // Stereo goes to AAC at once: nothing else is made of it.
        assert_eq!(surround_made(&safari, 2), (AudioCodec::Aac, Some(2)));
        safari.audio_channels = 2;
        assert_eq!(surround_made(&safari, 6), (AudioCodec::Aac, Some(2)));
    }

    #[test]
    fn sound_a_browser_takes_in_mpeg_ts_alone_is_converted_in_fmp4() {
        // As web/src/profile.ts says of Chrome: MP3 in its streams, and not
        // in fMP4's.
        let mut chrome = browser();
        chrome.video.push(VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() });
        let sent = |profile: &DeviceProfile, codec: &str, sound: &str| {
            let d = decided(&media(vec![video(codec, 1920, 1080), audio(1, sound, 2, "eng")]), "mkv", profile).unwrap();
            let stream = d.stream.unwrap();
            (d.method, stream.segments, stream.audio.unwrap().mode)
        };
        let copied = |segments| (Method::Remux, segments, AudioMode::Copy);
        // One that says nothing of fMP4 (an older client, a Jellyfin app)
        // gets it copied, as one that says it takes it there.
        chrome.hls.as_mut().unwrap().segments = vec![Segments::Ts, Segments::Fmp4];
        chrome.hls.as_mut().unwrap().audio = ["mp3", "opus", "aac"].map(str::to_owned).to_vec();
        assert_eq!(sent(&chrome, "hevc", "mp3"), copied(SegmentFormat::Fmp4));
        chrome.hls.as_mut().unwrap().fmp4_audio = ["mp3", "opus", "aac"].map(str::to_owned).to_vec();
        assert_eq!(sent(&chrome, "hevc", "mp3"), copied(SegmentFormat::Fmp4));
        chrome.hls.as_mut().unwrap().fmp4_audio.remove(0);
        assert_eq!(sent(&chrome, "hevc", "mp3"), (Method::Audio, SegmentFormat::Fmp4, AudioMode::Transcode));
        // Copied still in MPEG-TS, and what fMP4 takes in it.
        assert_eq!(sent(&chrome, "h264", "mp3"), copied(SegmentFormat::Ts));
        assert_eq!(sent(&chrome, "hevc", "opus"), copied(SegmentFormat::Fmp4));
    }

    #[test]
    fn safari_gets_e_ac_3_for_surround_and_other_browsers_stereo_aac() {
        let safari = safari();
        assert_eq!(surround_made(&safari, 6), (AudioCodec::Eac3, Some(6)));
        // Chrome or Edge, AC-3 decoded or not: two channels out.
        let mut edge = browser();
        edge.audio_decode.push("ac3".into());
        assert_eq!(surround_made(&edge, 6), (AudioCodec::Aac, Some(2)));
        assert_eq!(surround_made(&browser(), 6), (AudioCodec::Aac, Some(2)));
    }

    #[test]
    fn a_file_not_probed_is_converted_to_the_aac_it_decodes() {
        let mut mono = roku(false);
        mono.audio_decode_channels = [("aac".to_owned(), 1)].into();
        let d = decide(&Input {
            media: None,
            container: None,
            profile: &mono,
            audio: None,
            audio_languages: &[],
            asked: None,
            no_copy: NoCopy::default(),
            converter: Converter::default(),
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        assert_eq!(d.stream.unwrap().audio.unwrap().channels, Some(1));
    }

    #[test]
    fn of_a_languages_tracks_the_one_decoded_with_its_channels_is_chosen() {
        // AAC 5.1 (the default) and AC-3 5.1 in English, for a player that
        // decodes AAC in stereo only and switches tracks itself.
        let mut main = audio(1, "aac", 6, "eng");
        main.default = true;
        let m = media(vec![video("h264", 1920, 1080), main, audio(2, "ac3", 6, "eng")]);
        let mut roku = roku(false);
        roku.audio_track_switching = true;
        let d = decided(&m, "mkv", &roku).unwrap();
        assert_eq!((d.audio, d.method), (Some(2), Method::Direct), "the AC-3, as it is");
        roku.audio_decode_channels.clear();
        assert_eq!(decided(&m, "mkv", &roku).unwrap().audio, Some(1), "the default AAC, as it is");
    }

    #[test]
    fn the_default_audios_language_is_one_whichever_code_tracks_give() {
        let mut main = audio(1, "dts", 6, "eng");
        main.default = true;
        let stereo = audio(2, "aac", 2, "en");
        let french = audio(3, "aac", 2, "fr");
        let m = media(vec![video("h264", 1920, 1080), main, stereo, french]);
        assert_eq!(decided(&m, "mp4", &browser()).unwrap().audio, Some(2), "en is eng");
        // The closest tag first: Brazilian before European Portuguese.
        let mut brazil = audio(1, "dts", 6, "pt-BR");
        brazil.default = true;
        let portugal = audio(2, "aac", 2, "por-PT");
        let brazil_stereo = audio(3, "aac", 2, "pt_BR");
        let m = media(vec![video("h264", 1920, 1080), brazil, portugal, brazil_stereo]);
        assert_eq!(decided(&m, "mp4", &browser()).unwrap().audio, Some(3));
    }

    #[test]
    fn a_track_asked_for_is_played() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), audio(2, "aac", 2, "fre")]);
        let profile = browser();
        let d = decide(&Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("mp4"),
            profile: &profile,
            audio: Some(2),
            audio_languages: &[],
            asked: None,
            converter: Converter::default(),
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        assert_eq!((d.audio, d.method), (Some(2), Method::Remux));
    }

    #[test]
    fn players_can_ask_over_the_decision() {
        let m = media(vec![video("hevc", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let profile = browser();
        let input = |asked| Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("mkv"),
            profile: &profile,
            audio: None,
            audio_languages: &[],
            asked: Some(asked),
            converter: Converter::default(),
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        };
        let direct = decide(&input(Asked::Direct)).unwrap();
        assert_eq!((direct.method, direct.reasons), (Method::Direct, vec![Reason::AskedDirect]));
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decide(&Input { media: Some(&m), container: Some("mp4"), ..input(Asked::Stream) }).unwrap();
        assert_eq!((d.method, d.reasons), (Method::Remux, vec![Reason::AskedStream]));
        // A part converted like the others converts its video it'd copy.
        let d = decide(&Input { media: Some(&m), container: Some("mp4"), ..input(Asked::Convert) }).unwrap();
        assert_eq!((d.method, d.reasons), (Method::Transcode, vec![Reason::SeveralParts]));
        assert_eq!(d.stream.and_then(|s| s.video).map(|v| v.mode), Some(VideoMode::Transcode));
    }

    #[test]
    fn a_device_without_hls_plays_only_what_it_plays_as_it_is() {
        let mut p = browser();
        p.hls = None;
        let m = media(vec![video("hevc", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let NotPlayable(reasons) = decided(&m, "mkv", &p).unwrap_err();
        assert!(reasons.contains(&Reason::NoStreams) && reasons.contains(&Reason::VideoCodec), "{reasons:?}");
    }

    #[test]
    fn a_file_not_yet_probed_is_transcoded() {
        let profile = browser();
        let d = decide(&Input {
            no_copy: NoCopy::default(),
            media: None,
            container: None,
            profile: &profile,
            audio: None,
            audio_languages: &[],
            asked: None,
            converter: Converter::default(),
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        assert_eq!((d.method, d.reasons), (Method::Transcode, vec![Reason::NotProbed]));
    }

    #[test]
    fn hdr_hevc_with_no_probed_depth_is_10_bit_to_a_decoder() {
        // ffprobe gave no depth (it couldn't open the stream's decoder): HDR
        // or Main 10 HEVC is 10-bit, as the transcoder takes it, so an 8-bit
        // decoder doesn't take it as it is.
        let eight = VideoDecoder { codec: "hevc".into(), max_bit_depth: Some(8), ..VideoDecoder::default() };
        let mut v = video("hevc", 1920, 1080);
        v.bit_depth = None;
        let m = media(vec![v.clone()]);
        assert_eq!(fits(&v, &m, &eight), Ok(()), "SDR with no profile: 8 bits");
        v.dynamic_range = Some(DynamicRange::Hdr10);
        assert_eq!(fits(&v, &m, &eight), Err(Reason::BitDepth));
        let main10 = MediaStream { dynamic_range: None, profile: Some("Main 10".into()), ..v.clone() };
        assert_eq!(fits(&main10, &m, &eight), Err(Reason::BitDepth));
        // The probe's depth stands, and Main is 8 bits whatever the tags say.
        let probed = MediaStream { bit_depth: Some(8), ..v.clone() };
        assert_eq!(fits(&probed, &m, &eight), Ok(()));
        let main = MediaStream { profile: Some("Main".into()), ..v };
        assert_eq!(fits(&main, &m, &eight), Ok(()));
    }

    #[test]
    fn hevc_is_encoded_only_with_hardware_and_keeps_hdr_where_shown() {
        let mut v = video("hevc", 3840, 2160);
        v.dynamic_range = Some(DynamicRange::Hdr10);
        v.profile = Some("Main 10".into());
        let mut p = browser();
        p.video.push(VideoDecoder { codec: "hevc".into(), profiles: vec!["Main".into()], ..VideoDecoder::default() });
        p.hdr = vec![Hdr::Hdr10];
        let m = media(vec![v, audio(1, "aac", 2, "eng")]);
        let hardware = Converter { hevc_hardware: true, fmp4_segments: true, hdr_hevc: true, ..Converter::default() };
        let decided = |p: &DeviceProfile, converter| {
            let d = decide(&Input {
                no_copy: NoCopy::default(),
                media: Some(&m),
                container: Some("mkv"),
                profile: p,
                audio: None,
                audio_languages: &[],
                asked: None,
                converter,
                quality: None,
                subtitles: &Wanted::Unchosen,
                fmp4: false,
            })
            .unwrap();
            let stream = d.stream.unwrap();
            let video = stream.video.unwrap();
            (video.codec, video.dynamic_range, stream.segments)
        };
        assert_eq!(
            decided(&p, hardware),
            (VideoCodec::Hevc, OutputRange::Sdr, SegmentFormat::Fmp4),
            "its decoder takes Main only: no HDR"
        );
        // Main 10 decoded, but not at 4K: still converted.
        p.video[2].profiles.push("Main 10".into());
        p.video[2].max_width = Some(1920);
        assert_eq!(decided(&p, hardware), (VideoCodec::Hevc, OutputRange::Hdr10, SegmentFormat::Fmp4));
        let eight_bit = Converter { hdr_hevc: false, ..hardware };
        assert_eq!(decided(&p, eight_bit).1, OutputRange::Sdr, "the encoder doesn't make Main 10");
    }

    #[test]
    fn sdr_hevc_takes_the_limits_of_a_decoder_of_main() {
        let mut p = browser();
        p.video.push(VideoDecoder {
            codec: "hevc".into(),
            profiles: vec!["Main 10".into()],
            max_width: Some(3840),
            ..VideoDecoder::default()
        });
        p.video.push(VideoDecoder {
            codec: "hevc".into(),
            profiles: vec!["Main".into()],
            max_width: Some(1280),
            ..VideoDecoder::default()
        });
        let m = media(vec![video("mpeg4", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decide(&Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("avi"),
            profile: &p,
            audio: None,
            audio_languages: &[],
            asked: None,
            converter: Converter { hevc_hardware: true, fmp4_segments: true, hdr_hevc: true, ..Converter::default() },
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        let video = d.stream.unwrap().video.unwrap();
        assert_eq!((video.codec, video.max_width), (VideoCodec::Hevc, Some(1280)));
    }

    #[test]
    fn hdr_kept_takes_the_limits_of_the_decoder_that_plays_it() {
        let mut v = video("hevc", 3840, 2160);
        v.dynamic_range = Some(DynamicRange::Hdr10);
        v.profile = Some("Main 10".into());
        let mut p = browser();
        p.video.push(VideoDecoder {
            codec: "hevc".into(),
            profiles: vec!["Main".into()],
            max_width: Some(1280),
            ..VideoDecoder::default()
        });
        p.video.push(VideoDecoder {
            codec: "hevc".into(),
            profiles: vec!["Main 10".into()],
            max_width: Some(1920),
            ..VideoDecoder::default()
        });
        p.hdr = vec![Hdr::Hdr10];
        let m = media(vec![v, audio(1, "aac", 2, "eng")]);
        let d = decide(&Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("mkv"),
            profile: &p,
            audio: None,
            audio_languages: &[],
            asked: None,
            converter: Converter { hevc_hardware: true, fmp4_segments: true, hdr_hevc: true, ..Converter::default() },
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        let video = d.stream.unwrap().video.unwrap();
        assert_eq!((video.dynamic_range, video.max_width), (OutputRange::Hdr10, Some(1920)));
    }

    #[test]
    fn a_device_taking_only_fmp4_gets_no_mpeg_ts() {
        let mut p = browser();
        p.hls = Some(Hls { segments: vec![Segments::Fmp4], variants: true, subtitles: false, ..Hls::default() });
        let m = media(vec![video("mpeg4", 640, 480), audio(1, "aac", 2, "eng")]);
        let without = Converter { hevc_hardware: false, fmp4_segments: false, hdr_hevc: false, ..Converter::default() };
        let input = Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("avi"),
            profile: &p,
            audio: None,
            audio_languages: &[],
            asked: None,
            converter: without,
            quality: None,
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        };
        assert!(decide(&input).unwrap_err().0.contains(&Reason::NoStreams));
        assert!(decide(&Input { media: None, ..input }).unwrap_err().0.contains(&Reason::NoStreams), "not probed");
        let with = Converter { fmp4_segments: true, ..without };
        let audio_only = media(vec![audio(0, "opus", 2, "eng")]);
        assert!(
            decide(&Input { converter: with, media: Some(&audio_only), ..input })
                .unwrap_err()
                .0
                .contains(&Reason::NoStreams)
        );
        let d = decide(&Input { converter: with, ..input }).unwrap();
        assert_eq!(d.stream.unwrap().segments, SegmentFormat::Fmp4);
    }

    #[test]
    fn a_quality_below_the_copy_converts_its_video_at_it() {
        let mut m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(20_000_000);
        let mut p = browser();
        p.hls = Some(Hls { segments: vec![Segments::Ts], variants: false, subtitles: false, ..Hls::default() });
        let d = decide(&Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("mp4"),
            profile: &p,
            audio: None,
            audio_languages: &[],
            asked: None,
            converter: Converter::default(),
            quality: Some(QualityId::M4),
            subtitles: &Wanted::Unchosen,
            fmp4: false,
        })
        .unwrap();
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Transcode, [Reason::Quality].as_slice()));
        assert_eq!(d.converted_at, Some(QualityId::M4));
        let stream = d.stream.unwrap();
        let v = stream.video.unwrap();
        assert_eq!((v.max_width, v.max_height, v.max_bitrate_kbps), (Some(1280), Some(720), Some(3_808)));
        assert_eq!(stream.audio.unwrap().mode, AudioMode::Copy, "the sound is copied still");
        assert!(stream.variants.is_empty(), "the player doesn't move between sizes");
    }

    #[test]
    fn the_original_converted_is_made_at_the_servers_own_quality_in_several_sizes() {
        let mut m = media(vec![video("hevc", 3840, 2160), audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(16_000_000);
        let d = decided(&m, "mkv", &browser()).unwrap();
        assert_eq!(d.converted_at, Some(QualityId::M15), "4K, up to half again 16 Mbps");
        let stream = d.stream.unwrap();
        let v = stream.video.unwrap();
        assert_eq!((v.max_width, v.max_height, v.max_bitrate_kbps), (Some(3840), Some(2160), Some(14_808)));
        let sizes: Vec<_> = stream.variants.iter().map(|s| s.max_height).collect();
        assert_eq!(sizes, [Some(1080), Some(720), Some(540), Some(360)]);
    }

    #[test]
    fn a_portrait_video_is_fitted_to_a_box_on_its_side() {
        let mut m = media(vec![video("hevc", 1080, 1920), audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(10_000_000);
        let d = decided(&m, "mkv", &browser()).unwrap();
        let stream = d.stream.unwrap();
        let v = stream.video.unwrap();
        assert_eq!((v.max_width, v.max_height), (Some(1080), Some(1920)), "not shrunk to 1080 lines tall");
        let sizes: Vec<_> = stream.variants.iter().map(|s| (s.max_width, s.max_height)).collect();
        assert!(sizes.contains(&(Some(720), Some(1280))), "{sizes:?}");
    }

    #[test]
    fn a_phones_video_stored_sideways_is_fitted_upright() {
        let mut v = video("hevc", 1920, 1080);
        v.rotation = Some(90);
        let mut m = media(vec![v, audio(1, "aac", 2, "eng")]);
        m.bitrate = Some(10_000_000);
        let d = decided(&m, "mkv", &browser()).unwrap();
        let v = d.stream.unwrap().video.unwrap();
        assert_eq!((v.max_width, v.max_height), (Some(1080), Some(1920)));
    }

    #[test]
    fn a_copy_played_as_it_is_is_converted_at_no_quality() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let d = decided(&m, "mkv", &browser()).unwrap();
        assert_eq!((d.method, d.converted_at), (Method::Remux, None));
        assert!(d.stream.unwrap().variants.is_empty());
    }

    fn subtitle(index: i64, codec: &str) -> MediaStream {
        MediaStream {
            index,
            kind: StreamKind::Subtitle,
            codec: codec.into(),
            language: Some("eng".into()),
            text_based: Some(transcoder_api::is_text_subtitle_codec(codec)),
            ..MediaStream::default()
        }
    }

    fn with_subtitles(
        m: &MediaInfo,
        container: &str,
        profile: &DeviceProfile,
        wanted: &Wanted,
        asked: Option<Asked>,
    ) -> Result<Decision, NotPlayable> {
        decide(&Input {
            no_copy: NoCopy::default(),
            media: Some(m),
            container: Some(container),
            profile,
            audio: None,
            audio_languages: &[],
            asked,
            converter: Converter {
                fmp4_segments: true,
                burn_pictures: true,
                burn_text: true,
                text_subtitles: true,
                hevc_hardware: true,
                hdr_hevc: true,
            },
            quality: None,
            subtitles: wanted,
            fmp4: false,
        })
    }

    #[test]
    fn text_subtitles_go_beside_whatever_plays() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "ass")]);
        let mut p = browser();
        p.subtitles = vec!["webvtt".into()];
        let d = with_subtitles(&m, "mp4", &p, &Wanted::Track(2), None).unwrap();
        assert_eq!(d.method, Method::Direct);
        assert_eq!(
            d.subtitles,
            Some(Subtitles { track: 2, delivery: Delivery::Beside, theirs: true }),
            "ASS as WebVTT"
        );
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(2), None).unwrap();
        assert_eq!((d.method, d.subtitles.map(|s| s.delivery)), (Method::Remux, Some(Delivery::Beside)));
        assert!(d.stream.unwrap().subtitle.is_none());
    }

    #[test]
    fn subtitles_the_player_shows_itself_stay_in_the_file_played_as_it_is() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "hdmv_pgs_subtitle")]);
        let mut p = browser();
        p.containers.push("mkv".into());
        p.subtitles = vec!["hdmv_pgs_subtitle".into()];
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(2), None).unwrap();
        assert_eq!((d.method, d.subtitles.map(|s| s.delivery)), (Method::Direct, Some(Delivery::Embedded)));
        // A stream can't carry them: drawn in.
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(2), Some(Asked::Stream)).unwrap();
        assert_eq!((d.method, d.subtitles.map(|s| s.delivery)), (Method::Transcode, Some(Delivery::Burned)));
    }

    #[test]
    fn a_subtitle_file_beside_the_video_is_never_in_the_file() {
        let mut beside = subtitle(1000, "hdmv_pgs_subtitle");
        beside.external = true;
        let mut text = subtitle(1001, "subrip");
        text.external = true;
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), beside, text]);
        let mut p = browser();
        p.containers.push("mkv".into());
        p.subtitles = vec!["hdmv_pgs_subtitle".into(), "subrip".into(), "webvtt".into()];
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(1000), None).unwrap();
        assert_eq!((d.method, d.subtitles.map(|s| s.delivery)), (Method::Transcode, Some(Delivery::Burned)));
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(1001), None).unwrap();
        assert_eq!((d.method, d.subtitles.map(|s| s.delivery)), (Method::Direct, Some(Delivery::Beside)));
    }

    #[test]
    fn picture_subtitles_are_drawn_into_sdr_video() {
        let mut v = video("hevc", 3840, 2160);
        v.dynamic_range = Some(DynamicRange::Hdr10);
        v.profile = Some("Main 10".into());
        let m = media(vec![v, audio(1, "aac", 2, "eng"), subtitle(2, "dvd_subtitle")]);
        let mut p = browser();
        p.containers.push("mkv".into());
        p.video.push(VideoDecoder { codec: "hevc".into(), ..VideoDecoder::default() });
        p.hdr = vec![Hdr::Hdr10];
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(2), None).unwrap();
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Transcode, [Reason::SubtitlePictures].as_slice()));
        let stream = d.stream.unwrap();
        assert_eq!(stream.subtitle.and_then(|s| s.stream_index), Some(2));
        assert_eq!(stream.video.unwrap().dynamic_range, OutputRange::Sdr, "the transcoder draws on SDR");
        assert!(with_subtitles(&m, "mkv", &p, &Wanted::Off, None).unwrap().subtitles.is_none());
        assert_eq!(with_subtitles(&m, "mkv", &p, &Wanted::Off, None).unwrap().method, Method::Direct);
    }

    #[test]
    fn a_file_asked_for_as_it_is_plays_without_subtitles_it_cant_show() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "hdmv_pgs_subtitle")]);
        let d = with_subtitles(&m, "mp4", &browser(), &Wanted::Track(2), Some(Asked::Direct)).unwrap();
        assert_eq!((d.method, d.subtitles), (Method::Direct, None));
        assert_eq!(d.reasons, [Reason::AskedDirect, Reason::SubtitlesLeftOut]);
    }

    #[test]
    fn text_a_player_shows_no_way_is_drawn_in() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "subrip")]);
        let d = with_subtitles(&m, "mp4", &browser(), &Wanted::Track(2), None).unwrap();
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Transcode, [Reason::SubtitleFormat].as_slice()));
    }

    #[test]
    fn text_a_player_shows_only_in_a_streams_playlist_is_named_there() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "subrip")]);
        let mut p = browser();
        p.hls = Some(Hls { segments: vec![Segments::Ts], variants: false, subtitles: true, ..Hls::default() });
        // Chosen, a stream is made for it, copying the file.
        let d = with_subtitles(&m, "mp4", &p, &Wanted::Track(2), None).unwrap();
        assert_eq!(
            (d.method, d.subtitles),
            (Method::Remux, Some(Subtitles { track: 2, delivery: Delivery::Beside, theirs: true }))
        );
        assert!(d.reasons.is_empty(), "{:?}", d.reasons);
        assert!(d.stream.unwrap().subtitle.is_none(), "nothing drawn in");
        // Shown by the file's flags alone, it isn't: the file plays as it
        // is, without them.
        let mut forced = subtitle(2, "subrip");
        forced.forced = true;
        let flagged = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), forced]);
        let d = with_subtitles(&flagged, "mp4", &p, &Wanted::Unchosen, None).unwrap();
        assert_eq!((d.method, d.subtitles), (Method::Direct, None));
        // In a stream made anyway, they're named.
        let d = with_subtitles(&flagged, "mkv", &p, &Wanted::Unchosen, None).unwrap();
        assert_eq!((d.method, d.subtitles.map(|s| s.delivery)), (Method::Remux, Some(Delivery::Beside)));
        // Asked for as it is, it plays without them.
        let d = with_subtitles(&m, "mp4", &p, &Wanted::Track(2), Some(Asked::Direct)).unwrap();
        assert_eq!((d.method, d.subtitles), (Method::Direct, None));
    }

    #[test]
    fn text_is_drawn_in_only_when_chosen() {
        let mut forced = subtitle(2, "subrip");
        forced.forced = true;
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), forced]);
        let d = with_subtitles(&m, "mp4", &browser(), &Wanted::Unchosen, None).unwrap();
        assert_eq!((d.method, d.subtitles), (Method::Direct, None), "shown by its flag, but not drawn in");
        assert_eq!(d.reasons, [Reason::SubtitlesLeftOut]);
    }

    #[test]
    fn a_player_that_shows_ass_gets_it_from_the_file_with_its_styling() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "ass")]);
        let mut p = browser();
        p.containers.push("mkv".into());
        p.subtitles = vec!["webvtt".into(), "ass".into()];
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(2), None).unwrap();
        assert_eq!(d.subtitles.map(|s| s.delivery), Some(Delivery::Embedded));
        // A file asked for as it is plays them from the file too.
        p.containers.clear();
        let d = with_subtitles(&m, "mkv", &p, &Wanted::Track(2), Some(Asked::Direct)).unwrap();
        assert_eq!(d.subtitles.map(|s| s.delivery), Some(Delivery::Embedded));
    }

    #[test]
    fn subtitles_arent_drawn_in_for_a_device_that_takes_no_stream_made() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng"), subtitle(2, "hdmv_pgs_subtitle")]);
        let mut p = browser();
        p.hls = Some(Hls { segments: vec![Segments::Fmp4], variants: false, subtitles: false, ..Hls::default() });
        let d = decide(&Input {
            no_copy: NoCopy::default(),
            media: Some(&m),
            container: Some("mp4"),
            profile: &p,
            audio: None,
            audio_languages: &[],
            asked: None,
            converter: Converter { burn_pictures: true, ..Converter::default() },
            quality: None,
            subtitles: &Wanted::Track(2),
            fmp4: false,
        })
        .unwrap();
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Direct, [Reason::SubtitlesLeftOut].as_slice()));
    }

    #[test]
    fn subtitles_chosen_that_a_copy_lacks_say_so() {
        let m = media(vec![video("h264", 1920, 1080), audio(1, "aac", 2, "eng")]);
        let like = Wanted::Like(catalog::TrackLike { language: Some("eng".into()), ..catalog::TrackLike::default() });
        let d = with_subtitles(&m, "mp4", &browser(), &like, None).unwrap();
        assert_eq!((d.method, d.reasons.as_slice()), (Method::Direct, [Reason::SubtitlesLeftOut].as_slice()));
        let d = with_subtitles(&m, "mp4", &browser(), &Wanted::Unchosen, None).unwrap();
        assert!(d.reasons.is_empty());
    }
}
