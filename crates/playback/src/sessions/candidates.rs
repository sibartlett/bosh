//! Choosing a copy (playback.md#choosing-a-copy): each that plays on the
//! device, how it plays there, and the order they're tried in; and the
//! parts of a copy of several, made alike so that one stream joins them.

use catalog::{CopyToPlay, TrackLike, WorkToPlay};
use transcoder_api::{AudioCodec, AudioMode, AudioRequest, MediaInfo, OutputRange, SegmentFormat, VideoMode};

use super::asking::{Asking, Subtitled};
use super::{PlayError, PlayRequest, Playback, SubtitlesAsked, Unplayable};
use crate::decide::{Asked, Converter, Decision, Delivery, Input, Method, NoCopy, NotPlayable, decide};
use crate::parts;
use crate::profile::DeviceProfile;
use crate::quality::{self, CopySize, Offered, QualityId};
use crate::reason::Reason;
use crate::settings::PictureSubtitles;
use crate::subtitles::{self, Wanted};

/// A copy that plays here, with its decision.
pub(super) struct Candidate<'a> {
    pub(super) copy: &'a CopyToPlay,
    /// Its first part's probe, with the subtitle files beside it: the
    /// copy's tracks, as its menus list them.
    pub(super) media: Option<MediaInfo>,
    /// The first part's decision, with the method the copy plays by: the
    /// most any part converts.
    pub(super) decision: Decision,
    /// The other parts', in order, each made as the first's.
    pub(super) others: Vec<PartPlan>,
    /// The copy's qualities, and the one it plays at (`None`: the
    /// Original).
    pub(super) offered: Vec<Offered>,
    pub(super) quality: Option<QualityId>,
    /// The server's own quality for the copy where its Original converts
    /// video, and the bitrate the Original plays at.
    pub(super) original_at: Option<QualityId>,
    pub(super) original_kbps: Option<u32>,
    /// The subtitles asked for by name on the copy (`Session::subtitles_asked`).
    pub(super) asked: Option<Option<i64>>,
    /// The profile's choice its subtitles are found for
    /// (`Session::subtitles_for`).
    pub(super) liked: Option<TrackLike>,
    /// Its subtitles drawn in are all that converts its video, or those
    /// named in its stream's playlist all that make it a stream: it's tried
    /// again without them, after every other copy.
    pub(super) unburned_follows: bool,
}

/// Another part of a copy of several, as it plays.
pub(super) struct PartPlan {
    pub(super) media: Option<MediaInfo>,
    pub(super) decision: Decision,
}

/// What [`heard`] gives a part whose sound isn't known: alike to none.
const UNKNOWN_SOUND: &str = "unknown";

/// The sample rate the sound of parts made alike is converted at.
const JOINED_SAMPLE_RATE: u32 = 48_000;

impl Playback {
    /// What the transcoder now running can do, for the decision.
    pub(super) fn converter(&self) -> Converter {
        self.inner.transcoders.current().map_or_else(Converter::default, |t| {
            let caps = &t.info().capabilities;
            let hevc = || caps.encoders.iter().filter(|e| e.hardware && e.codec == transcoder_api::VideoCodec::Hevc);
            Converter {
                hevc_hardware: hevc().next().is_some(),
                fmp4_segments: true,
                hdr_hevc: caps.hdr_transcode && hevc().any(|e| e.main10),
                burn_pictures: caps.subtitle_burn_image && self.settings().picture_subtitles == PictureSubtitles::Burn,
                burn_text: caps.subtitle_burn_text,
                text_subtitles: true,
            }
        })
    }
}

/// The copies to try, in order (playback.md#choosing-a-copy): the one
/// asked for alone; else those reachable, then those that play without
/// converting video, then the highest the device's screen shows (not
/// more), then the newest. A copy of several parts ranks by its first.
#[allow(clippy::too_many_arguments, reason = "one choice's parts")]
pub(super) fn candidates<'a>(
    work: &'a WorkToPlay,
    request: &PlayRequest,
    profile: &DeviceProfile,
    converter: Converter,
    can_convert: bool,
    asking: &Asking,
    subtitled: &Subtitled,
    audio_languages: &[String],
) -> Result<Vec<Candidate<'a>>, PlayError> {
    let mut reasons = Vec::new();
    let mut reachable = false;
    let mut found = Vec::new();
    let mut unburned = Vec::new();
    for copy in work.copies.iter().filter(|c| request.copy.is_none_or(|asked| asked == c.id)) {
        if !copy.reachable() {
            continue;
        }
        reachable = true;
        let Some(part) = copy.parts.first() else { continue };
        // Each part's probe; subtitle files beside a part are its tracks too.
        let mut probes = copy.parts.iter().map(|part| crate::offered::media(part, work.original_language.as_deref()));
        let media = probes.next().flatten();
        let rest: Vec<Option<MediaInfo>> = probes.collect();
        let several = !rest.is_empty();
        // A player that plays one file at a time gets a copy of several
        // parts as a stream that joins them.
        let joined = several && !profile.part_lists;
        let video = media.as_ref().and_then(MediaInfo::video);
        let size = CopySize {
            width: video.and_then(|v| v.width).or(part.width),
            height: video.and_then(|v| v.height).or(part.height),
            bitrate: media.as_ref().and_then(|m| m.bitrate),
        };
        // What the replaced session had on its copy, a track it still
        // has; else what's asked for, or the choice. Asked for by name on
        // this copy, a retry here asks again; a choice kept, even Off,
        // isn't.
        let has = |track: i64| media.as_ref().is_some_and(|m| subtitles::tracks(m).any(|t| t.index == track));
        let (wanted, asked, liked) = match &subtitled.replaced {
            Some(r) if r.copy == copy.id && !matches!(r.had, Wanted::Track(t) if !has(t)) => {
                (&r.had, r.asked, r.liked.clone())
            }
            _ => {
                let asked = match request.subtitles {
                    SubtitlesAsked::Track(track) => Some(Some(track)),
                    SubtitlesAsked::Off => Some(None),
                    SubtitlesAsked::Unasked => None,
                };
                let liked = match &subtitled.wanted {
                    Wanted::Like(like) => Some(like.clone()),
                    _ => None,
                };
                (&subtitled.wanted, asked, liked)
            }
        };
        // A file not probed offers none: what it is isn't known. Nor does
        // one where nothing converts: no lower quality could be made.
        let offered =
            if can_convert && media.is_some() && video.is_some() { quality::offered(size) } else { Vec::new() };
        let input = Input {
            media: media.as_ref(),
            container: part.container.as_deref(),
            profile,
            audio: request.audio,
            audio_languages,
            asked: if joined { Some(Asked::Stream) } else { request.asked },
            no_copy: request.no_copy,
            converter,
            quality: None,
            subtitles: wanted,
            fmp4: false,
        };
        // A copy of several parts is planned as a whole: every part decided
        // alike, and the method the most any part converts.
        let planned = |decision: Decision, quality| -> Result<(Decision, Vec<PartPlan>), NotPlayable> {
            if !several {
                return Ok((decision, Vec::new()));
            }
            let (mut lead, others) = plan_parts(copy, media.as_ref(), &rest, decision, &input, quality)?;
            // Streamed for its parts, not because the player asked.
            if request.asked != Some(Asked::Stream) && request.no_copy == NoCopy::default() {
                for reason in &mut lead.reasons {
                    if *reason == Reason::AskedStream {
                        *reason = Reason::SeveralParts;
                    }
                }
            }
            Ok((lead, others))
        };
        // At the Original first: what it plays at decides where Automatic
        // starts, and is what plays when a quality can't be made. Not
        // playable for its parts says so.
        let original = decide(&input)
            .map_err(|NotPlayable(why)| (why, joined))
            .and_then(|d| planned(d, None).map_err(|NotPlayable(why)| (why, true)));
        let original_at = original.as_ref().ok().and_then(|(d, _)| d.converted_at);
        // What the conversion gets, as its request asks (within the copy's
        // own and the decoder's), and its sound.
        let converted_kbps = original.as_ref().ok().filter(|(d, _)| d.converted_at.is_some()).and_then(|(d, _)| {
            let stream = d.stream.as_ref()?;
            Some(stream.video.as_ref()?.max_bitrate_kbps?.saturating_add(stream.sound_kbps))
        });
        let original_kbps = converted_kbps.or(size.kbps());
        // Without a transcoder no quality is made.
        let lowered = asking.on(&offered, original_kbps).filter(|_| can_convert).and_then(|q| {
            let decision = decide(&Input { quality: Some(q), ..input }).ok()?;
            let planned = planned(decision, Some(q)).ok()?;
            planned.0.method.converts_video().then_some((q, planned))
        });
        let ((decision, others), quality) = match lowered {
            Some((q, planned)) => (planned, Some(q)),
            None => match original {
                Ok(planned) => (planned, None),
                Err((why, for_parts)) => {
                    reasons.extend(why);
                    if for_parts {
                        reasons.push(Reason::SeveralParts);
                    }
                    continue;
                }
            },
        };
        // Subtitles drawn in that convert video that would play otherwise,
        // or named in a stream's playlist for a file that would play as it
        // is: the copy is tried again without them, after every other,
        // should the stream not start (a limit, the transcoder).
        let burned = decision.stream.as_ref().is_some_and(|s| s.subtitle.is_some());
        let named = decision.stream.is_some() && decision.subtitles.is_some_and(|s| s.delivery == Delivery::Beside);
        let mut unburned_follows = false;
        if (burned || named)
            && !several
            && let Ok(mut without) = decide(&Input { quality, subtitles: &Wanted::Off, ..input })
            && if burned { !without.method.converts_video() } else { without.method == Method::Direct }
        {
            without.reasons.push(Reason::SubtitlesLeftOut);
            // It plays the file as it is: at no quality of the server's, at
            // the file's own bitrate.
            let media = media.clone();
            unburned.push(Candidate {
                copy,
                media,
                decision: without,
                others: Vec::new(),
                offered: offered.clone(),
                quality: None,
                original_at: None,
                original_kbps: size.kbps(),
                asked,
                liked: liked.clone(),
                unburned_follows: false,
            });
            unburned_follows = true;
        }
        let candidate = Candidate {
            copy,
            media,
            decision,
            others,
            offered,
            quality,
            original_at,
            original_kbps,
            asked,
            liked,
            unburned_follows,
        };
        // Its shorter side, as the screen's: a portrait copy's width. Its
        // size is known only by both sides, as it's named (`CopySize::lines`):
        // one alone ranks it as a copy of unknown size.
        let lines = match (size.width, size.height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => width.min(height),
            _ => 0,
        };
        found.push((candidate, lines));
    }
    if found.is_empty() {
        if !reachable {
            return Err(PlayError::Unavailable(Unplayable::Offline));
        }
        let mut unique = Vec::new();
        for reason in reasons {
            if !unique.contains(&reason) {
                unique.push(reason);
            }
        }
        return Err(PlayError::NotPlayable(unique));
    }
    // Its shorter side, whichever way it's held: a phone's screen is
    // reported upright.
    let screen = profile.screen.map(|s| s.height.min(s.width));
    // Stable: copies come newest first.
    found.sort_by_key(|(c, height)| {
        let over = screen.is_some_and(|s| *height > s);
        (c.decision.method.converts_video(), over, if over { *height } else { -*height })
    });
    Ok(found.into_iter().map(|(c, _)| c).chain(unburned).collect())
}

/// The other parts of a copy of several, each decided as the first was
/// (`lead`): at the same quality, with its tracks found by the first's
/// (`parts::same_track`); and the method the copy plays by, the most any
/// part converts. It plays as it is only where every part does and every
/// part's length is known, to place the next: else every part is a stream.
fn plan_parts(
    copy: &CopyToPlay,
    first: Option<&MediaInfo>,
    rest: &[Option<MediaInfo>],
    lead: Decision,
    input: &Input<'_>,
    quality: Option<QualityId>,
) -> Result<(Decision, Vec<PartPlan>), NotPlayable> {
    let decide_rest = |lead: &Decision, asked: Option<Asked>, fmp4: bool| -> Result<Vec<PartPlan>, NotPlayable> {
        copy.parts
            .iter()
            .skip(1)
            .zip(rest)
            .map(|(part, media)| {
                let (audio, wanted) = match (first, media) {
                    (Some(first), Some(media)) => (
                        lead.audio.and_then(|audio| parts::same_track(first, audio, media)),
                        parts::subtitles_of_part(first, lead.subtitles.map(|s| s.track), media),
                    ),
                    _ => (None, Wanted::Off),
                };
                let decision = decide(&Input {
                    media: media.as_ref(),
                    container: part.container.as_deref(),
                    audio,
                    asked,
                    quality,
                    subtitles: &wanted,
                    fmp4,
                    ..*input
                })?;
                Ok(PartPlan { media: media.clone(), decision })
            })
            .collect()
    };
    let asked = if lead.method.is_stream() { Some(Asked::Stream) } else { input.asked };
    let mut lead = lead;
    let mut others = decide_rest(&lead, asked, false)?;
    let lengths_known = first.and_then(|m| m.duration_ms).is_some_and(|d| d > 0)
        && rest.iter().all(|m| m.as_ref().and_then(|m| m.duration_ms).is_some_and(|d| d > 0));
    if !lead.method.is_stream() && (!lengths_known || others.iter().any(|p| p.decision.method.is_stream())) {
        lead = decide(&Input { asked: Some(Asked::Stream), quality, ..*input })?;
        others = decide_rest(&lead, Some(Asked::Stream), false)?;
    }
    // Joined, the parts' streams are alike: the same segments, and video
    // of one codec, copied or converted alike. Else every part's video is
    // converted, which makes them so.
    let unalike = |lead: &Decision, others: &[PartPlan]| {
        let sent = sent(first, lead);
        lead.method.is_stream() && others.iter().any(|p| self::sent(p.media.as_ref(), &p.decision) != sent)
    };
    // One copied into fMP4, as its picture ends before its sound: so are
    // the others, where that makes them alike.
    if unalike(&lead, &others)
        && let Ok(in_fmp4) = decide(&Input { asked: Some(Asked::Stream), quality, fmp4: true, ..*input })
        && let Ok(rest) = decide_rest(&in_fmp4, Some(Asked::Stream), true)
        && !unalike(&in_fmp4, &rest)
    {
        (lead, others) = (in_fmp4, rest);
    }
    if unalike(&lead, &others) {
        lead = decide(&Input { asked: Some(Asked::Convert), quality, ..*input })?;
        others = decide_rest(&lead, Some(Asked::Convert), false)?;
        // Converted, they can still differ in range (one HDR kept, one
        // SDR): every part is then made SDR.
        if unalike(&lead, &others) {
            let videos = std::iter::once(&mut lead.stream)
                .chain(others.iter_mut().map(|p| &mut p.decision.stream))
                .filter_map(|s| s.as_mut()?.video.as_mut());
            for video in videos {
                video.dynamic_range = OutputRange::Sdr;
            }
        }
    }
    // Their sound alike too: else every part's is converted to one format,
    // the one each would be converted to where they agree, else AAC, in as
    // few channels as the fewest, at 48 kHz. A part without sound is left
    // out of it: converting the others gives it none.
    if lead.method.is_stream() {
        let sounds: Vec<String> = std::iter::once(heard(first, &lead))
            .chain(others.iter().map(|p| heard(p.media.as_ref(), &p.decision)))
            .flatten()
            .map(|(what, rate)| format!("{what} {rate}"))
            .collect();
        if sounds.iter().any(|s| *s != sounds[0] || s.contains(UNKNOWN_SOUND)) {
            let mut parts: Vec<(Option<&MediaInfo>, &mut Decision)> = std::iter::once((first, &mut lead))
                .chain(others.iter_mut().map(|p| (p.media.as_ref(), &mut p.decision)))
                .collect();
            let converted: Vec<AudioRequest> = parts
                .iter()
                .filter_map(|(media, decision)| {
                    let stream = decision.stream.as_ref()?;
                    let request = stream.audio.as_ref()?;
                    match request.mode {
                        AudioMode::Transcode => Some(request.clone()),
                        AudioMode::Copy => {
                            let index = request.stream_index.or(decision.audio)?;
                            let source = (*media)?.streams.iter().find(|s| s.index == index)?;
                            let not_its_own = input.no_copy.audio;
                            Some(crate::decide::convert_audio(source, input.profile, stream.segments, not_its_own))
                        }
                    }
                })
                .collect();
            let codec = match converted.first().map(|r| r.codec) {
                Some(codec) if converted.iter().all(|r| r.codec == codec) => codec,
                _ => AudioCodec::Aac,
            };
            let fewest = converted.iter().filter_map(|r| r.channels).min();
            // AAC no part was converted to keeps to what the device decodes.
            let channels = match codec {
                AudioCodec::Aac => fewest.map(|n| crate::decide::aac_channels(input.profile, n)),
                _ => fewest,
            };
            for (media, decision) in &mut parts {
                let Some(stream) = decision.stream.as_mut() else { continue };
                let Some(audio) = &stream.audio else { continue };
                let stream_index = audio.stream_index.or(decision.audio);
                let made = AudioRequest {
                    stream_index,
                    mode: AudioMode::Transcode,
                    codec,
                    channels,
                    bitrate_kbps: None,
                    sample_rate: Some(JOINED_SAMPLE_RATE),
                };
                stream.set_audio(made, *media);
                if decision.method == Method::Remux {
                    decision.method = Method::Audio;
                }
                if !decision.reasons.contains(&Reason::SeveralParts) {
                    decision.reasons.push(Reason::SeveralParts);
                }
            }
        }
    }
    // Several sizes only where every part's video is the same size, each
    // part then in the first's sizes: the joined stream's renditions are
    // the first part's.
    let size = |media: Option<&MediaInfo>| media.and_then(MediaInfo::video).map(|v| (v.width, v.height));
    let same_size = others.iter().all(|p| size(p.media.as_ref()) == size(first));
    let variants = match &lead.stream {
        Some(stream) if same_size => stream.variants.clone(),
        _ => Vec::new(),
    };
    if let Some(stream) = lead.stream.as_mut() {
        stream.variants.clone_from(&variants);
    }
    for part in &mut others {
        if let Some(stream) = part.decision.stream.as_mut() {
            stream.variants.clone_from(&variants);
        }
        // What the copy plays by, and why: every part's.
        lead.method = heavier(lead.method, part.decision.method);
        lead.converted_at = lead.converted_at.or(part.decision.converted_at);
        for reason in &part.decision.reasons {
            if !lead.reasons.contains(reason) {
                lead.reasons.push(*reason);
            }
        }
    }
    Ok((lead, others))
}

/// What a part's stream sends, for parts joined to be alike: its segments,
/// and its video, whether copied and what it is: codec, profile, bit depth
/// and dynamic range (a player takes the first part's for them all);
/// `None` played as it is.
fn sent(media: Option<&MediaInfo>, decision: &Decision) -> Option<(SegmentFormat, Option<(bool, String)>)> {
    let stream = decision.stream.as_ref()?;
    let source = media.and_then(MediaInfo::video);
    let video = stream.video.as_ref().map(|v| match v.mode {
        VideoMode::Copy => (
            true,
            source.map_or_else(String::new, |s| {
                format!("{} {:?} {:?} {:?}", s.codec, s.profile, s.bit_depth, s.dynamic_range())
            }),
        ),
        // Made SDR from SDR, whatever range it's asked in.
        VideoMode::Transcode => {
            let hdr = source.is_some_and(|s| s.dynamic_range().is_hdr());
            let range = if hdr { v.dynamic_range } else { OutputRange::Sdr };
            (false, format!("{:?} {range:?}", v.codec))
        }
    });
    Some((stream.segments, video))
}

/// What a part's stream sends as sound, for parts joined to be alike, and
/// at which sample rate: copied, the source's codec, channels and rate;
/// converted, what it's converted to, at the rate the transcoder makes
/// (the source's at 44.1 or 48 kHz, else 48 kHz, unless asked); `None`
/// without.
fn heard(media: Option<&MediaInfo>, decision: &Decision) -> Option<(String, String)> {
    let request = decision.stream.as_ref()?.audio.as_ref()?;
    let index = request.stream_index.or(decision.audio);
    let source = media.and_then(|m| m.streams.iter().find(|s| Some(s.index) == index));
    Some(match request.mode {
        AudioMode::Copy => source.map_or_else(
            || (UNKNOWN_SOUND.to_owned(), UNKNOWN_SOUND.to_owned()),
            // Copied, two not known are alike, as their files are.
            |s| (format!("copied {} {:?}", s.codec, s.channels), format!("{:?}", s.sample_rate)),
        ),
        AudioMode::Transcode => {
            // Not known, it's as no other's, not even another not known:
            // the transcoder keeps a 44.1 kHz it finds.
            let rate = match (request.sample_rate, source.and_then(|s| s.sample_rate)) {
                (Some(rate), _) => i64::from(rate).to_string(),
                (None, Some(rate @ (44_100 | 48_000))) => rate.to_string(),
                (None, Some(_)) => JOINED_SAMPLE_RATE.to_string(),
                (None, None) => UNKNOWN_SOUND.to_owned(),
            };
            (format!("converted {:?} {:?}", request.codec, request.channels), rate)
        }
    })
}

/// Of two methods, the one that converts more.
fn heavier(a: Method, b: Method) -> Method {
    let rank = |m: Method| match m {
        Method::Direct => 0,
        Method::Remux => 1,
        Method::Audio => 2,
        Method::Transcode => 3,
    };
    if rank(b) > rank(a) { b } else { a }
}

#[cfg(test)]
mod tests {
    use transcoder_api::MediaStream;

    use super::*;

    #[test]
    fn parts_copied_are_alike_only_in_codec_profile_depth_and_range() {
        let video = |profile: &str, range| MediaInfo {
            streams: vec![MediaStream {
                kind: transcoder_api::StreamKind::Video,
                codec: "hevc".into(),
                profile: Some(profile.into()),
                dynamic_range: Some(range),
                ..MediaStream::default()
            }],
            ..MediaInfo::default()
        };
        let copied = |mode| Decision {
            method: Method::Remux,
            audio: None,
            stream: Some(crate::decide::StreamPlan {
                video: Some(transcoder_api::VideoRequest { mode, ..Default::default() }),
                audio: None,
                sound_kbps: 0,
                budget: None,
                segments: SegmentFormat::Fmp4,
                variants: Vec::new(),
                subtitle: None,
            }),
            reasons: Vec::new(),
            converted_at: None,
            subtitles: None,
        };
        let hdr = video("Main 10", transcoder_api::DynamicRange::Hdr10);
        let sdr = video("Main", transcoder_api::DynamicRange::Sdr);
        let copy = copied(VideoMode::Copy);
        assert_eq!(sent(Some(&hdr), &copy), sent(Some(&hdr), &copy));
        assert_ne!(sent(Some(&hdr), &copy), sent(Some(&sdr), &copy));
        // Converted: HDR tone-mapped is SDR as SDR is, whatever range it's
        // asked in; HDR kept isn't.
        let convert = copied(VideoMode::Transcode);
        assert_eq!(sent(Some(&hdr), &convert), sent(Some(&sdr), &convert));
        let mut kept = copied(VideoMode::Transcode);
        if let Some(video) = kept.stream.as_mut().and_then(|s| s.video.as_mut()) {
            video.dynamic_range = OutputRange::Hdr10;
        }
        assert_ne!(sent(Some(&hdr), &kept), sent(Some(&sdr), &kept));
        assert_eq!(sent(Some(&sdr), &kept), sent(Some(&sdr), &convert));
        assert_ne!(sent(Some(&sdr), &copy), sent(Some(&sdr), &convert));
    }
}
