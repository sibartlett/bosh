//! What a copy offers to choose before it plays (web.md#a-works-page, How
//! it plays): its picture, its audio tracks and its subtitle tracks (those
//! in the file and the files beside it), numbered as a play request names
//! them, with what plays when nothing is asked: the audio of the profile's
//! languages (else the file's default), and the subtitles the profile's
//! choice or setting finds (else the file's flags), as
//! [`crate::subtitles::choose`] decides at play.

use std::collections::HashSet;

use catalog::{CopyToPlay, PartToPlay};
use transcoder_api::{MediaInfo, MediaStream, StreamKind};

use crate::downloads::{Convertible, Decodes};
use crate::sessions::SubtitleTrack;
use crate::subtitles::{self, Wanted};

/// A copy's choices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offer {
    /// Its picture's size, from its first video stream.
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// `sdr`, `hdr10`, `hlg`, `dolby_vision`…; `None` until it's read.
    pub dynamic_range: Option<String>,
    /// Its video's codec, FFprobe's name (`h264`, `hevc`); `None` until
    /// it's read.
    pub video_codec: Option<String>,
    pub audio: Vec<AudioTrack>,
    pub subtitles: Vec<SubtitleTrack>,
    /// The audio that plays unless another is asked for: of the first of
    /// the profile's languages a copy has (playback.md#audio), else the
    /// one the file marks default, else the first. A device that can't
    /// play it may get another of its language as it plays.
    pub audio_plays: Option<i64>,
    /// The subtitles that show unless others are asked for.
    pub subtitles_show: Option<i64>,
    /// Its video's bitrate, in kbit/s, where a download can copy the video
    /// as it is ([`crate::downloads::original_kbps`]): one file, H.264,
    /// SDR. A picture subtitle burned in still can't be.
    pub original_kbps: Option<u32>,
    /// The subtitles a download has unless others are asked for, for each
    /// audio it can have.
    pub download_usual: Vec<DownloadUsual>,
    /// The languages of the subtitles in the file, as it names them: what
    /// a download can ask for.
    pub download_subtitles: Vec<DownloadSubtitles>,
}

/// Subtitles a download can ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadSubtitles {
    pub language: String,
    /// Whether they're pictures, burned in, rather than text beside it.
    pub burned: bool,
}

/// The subtitles a download has unless others are asked for, over one audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadUsual {
    /// The audio's language as a download asks for it, one of the copy's
    /// tracks'; `None` with none asked for.
    pub audio: Option<String>,
    pub subtitles: UsualSubtitles,
}

/// The usual subtitles of a download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsualSubtitles {
    /// As the file names it; `None` when undetermined.
    pub language: Option<String>,
    /// Only the lines in another language than the audio's, not all of them.
    pub forced: bool,
    /// Whether they're pictures, burned in, rather than text beside it.
    pub burned: bool,
}

/// The subtitles a download of `media` (as [`media`] gives it) has with
/// none asked for, over the audio asked for in `asked` (its language; the
/// usual with none): the track that shows as it plays, if it's in the file
/// (playback.md#converted-downloads).
pub(crate) fn usual_subtitles(
    media: &MediaInfo,
    wanted: &Wanted,
    audio_languages: &[String],
    asked: Option<&str>,
) -> Option<UsualSubtitles> {
    let (_, shown) = defaults_over(media, wanted, audio_languages, asked);
    let shown = shown.map(|chosen| chosen.track).filter(|track| !track.external)?;
    let SubtitleTrack { language, forced, .. } = SubtitleTrack::of(shown);
    Some(UsualSubtitles { language, forced, burned: !subtitles::is_text(shown) })
}

/// [`usual_subtitles`] with no audio asked for, then for each language of
/// the audio; those that have none left out.
fn download_usual(media: &MediaInfo, wanted: &Wanted, audio_languages: &[String]) -> Vec<DownloadUsual> {
    std::iter::once(None)
        .chain(download_audio(media).into_iter().map(Some))
        .filter_map(|audio| {
            let subtitles = usual_subtitles(media, wanted, audio_languages, audio.as_deref())?;
            Some(DownloadUsual { audio, subtitles })
        })
        .collect()
}

/// The languages of audio a download can be asked for in, each once as the
/// copy's tracks name it.
pub(crate) fn download_audio(media: &MediaInfo) -> Vec<String> {
    let tracks = media.streams.iter().filter(|s| s.kind == StreamKind::Audio);
    each_once(tracks.filter_map(|track| audio_track(track).language))
}

/// Each of `languages` once, in their order.
pub(crate) fn each_once(languages: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    languages.into_iter().filter(|language| seen.insert(language.clone())).collect()
}

/// The languages of the subtitles in the file, each region's or script's
/// apart, and each once however its tracks code it, as the first of them
/// does. Pictures only where it has no text,
/// which comes first ([`crate::downloads::subtitles_in`]).
pub(crate) fn download_subtitles(media: &MediaInfo) -> Vec<DownloadSubtitles> {
    let mut found: Vec<(String, DownloadSubtitles)> = Vec::new();
    for track in subtitles::tracks(media).filter(|s| !s.external) {
        let Some(tag) = subtitles::tag(track) else { continue };
        let pictures = !subtitles::is_text(track);
        if let Some((_, there)) = found.iter_mut().find(|(there, _)| *there == tag) {
            there.burned &= pictures;
        } else if let Some(language) = SubtitleTrack::of(track).language {
            found.push((tag, DownloadSubtitles { language, burned: pictures }));
        }
    }
    found.into_iter().map(|(_, subtitles)| subtitles).collect()
}

/// An audio track of a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrack {
    /// By stream index, as a play request's `audio` names it.
    pub index: i64,
    /// FFprobe's name: `aac`, `ac3`, `eac3`, `truehd`, `dts`…
    pub codec: String,
    /// As the file names it; `None` when undetermined.
    pub language: Option<String>,
    pub title: Option<String>,
    pub channels: Option<i64>,
    pub default: bool,
    /// Whether it's an audio description
    /// ([`MediaStream::is_audio_description`]).
    pub audio_description: bool,
    /// Whether it's commentary ([`MediaStream::is_commentary`]).
    pub commentary: bool,
    /// Whether it's for the hearing impaired
    /// ([`MediaStream::is_hearing_impaired`]).
    pub hearing_impaired: bool,
    /// Whether it's the work's original sound
    /// ([`crate::original::mark`]).
    pub original: bool,
    /// The marks its label names ([`label_marks`]).
    pub label_marks: Vec<Mark>,
}

/// A mark a track's label names after its language and title
/// (web.md#the-player): "English 5.1 · Audio description".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    AudioDescription,
    Commentary,
    HearingImpaired,
    Original,
    Forced,
}

/// The marks a track's label names, in the order it names them: those it
/// has that its title doesn't already say ("Commentary with the director"
/// isn't followed by "Commentary"). An audio track's audio description,
/// commentary, hearing impaired and original; a subtitle track's forced,
/// hearing impaired (SDH) and commentary.
pub fn label_marks(stream: &MediaStream) -> Vec<Mark> {
    let hearing_impaired = stream.is_hearing_impaired() && !stream.titled_hearing_impaired();
    let commentary = stream.is_commentary() && !stream.titled_commentary();
    let marks: &[(Mark, bool)] = if stream.kind == StreamKind::Audio {
        &[
            (Mark::AudioDescription, stream.is_audio_description() && !stream.titled_audio_description()),
            (Mark::Commentary, commentary),
            (Mark::HearingImpaired, hearing_impaired),
            (Mark::Original, stream.original && !stream.titled_original()),
        ]
    } else {
        &[
            (Mark::Forced, stream.forced && !stream.titled_forced()),
            (Mark::HearingImpaired, hearing_impaired),
            (Mark::Commentary, commentary),
        ]
    };
    marks.iter().filter_map(|&(mark, said)| said.then_some(mark)).collect()
}

/// `part`'s tracks as playback numbers and marks them: its probe's, the
/// subtitle files beside it joined ([`crate::sidecars::join`]) and the
/// audio marked original ([`crate::original::mark`]). None for a part not
/// yet read.
pub fn media(part: &PartToPlay, original_language: Option<&str>) -> Option<MediaInfo> {
    let mut media: MediaInfo = serde_json::from_str(part.probe.as_deref()?).ok()?;
    crate::sidecars::join(&mut media, &part.subtitles);
    crate::original::mark(&mut media, original_language);
    Some(media)
}

/// What `copy` offers, with `wanted` the subtitles the profile wants of
/// the work ([`Wanted::kept`]: its choice, else its setting),
/// `audio_languages` the audio's languages it wants
/// ([`catalog::AudioWanted::languages`]) and `original_language` the
/// work's, which marks its tracks original where the file marks none
/// ([`crate::original::mark`]). A copy of several files offers its first
/// file's, whose track numbers a play request names (the parts are made
/// alike, as [`crate::parts::same_track`] matches them). A copy not yet
/// read offers its size as the scan found it and no tracks.
pub fn offer(copy: &CopyToPlay, wanted: &Wanted, audio_languages: &[String], original_language: Option<&str>) -> Offer {
    let Some(part) = copy.parts.first() else { return Offer::default() };
    let Some(media) = media(part, original_language) else {
        return Offer { width: part.width, height: part.height, ..Offer::default() };
    };
    let video = media.video();
    let (audio_plays, shown) = defaults(&media, wanted, audio_languages);
    let shown = shown.map(|c| c.track);
    Offer {
        width: video.and_then(|v| v.width).or(part.width),
        height: video.and_then(|v| v.height).or(part.height),
        dynamic_range: video.map(|v| v.dynamic_range().as_str().to_owned()),
        video_codec: video.map(|v| v.codec.clone()),
        audio: media.streams.iter().filter(|s| s.kind == StreamKind::Audio).map(audio_track).collect(),
        subtitles: subtitles::tracks(&media).map(SubtitleTrack::of).collect(),
        audio_plays: audio_plays.map(|a| a.index),
        subtitles_show: shown.map(|s| s.index),
        original_kbps: Convertible::of(copy, &media, Decodes::default()).and_then(|made| made.original_kbps),
        download_usual: download_usual(&media, wanted, audio_languages),
        download_subtitles: download_subtitles(&media),
    }
}

/// The audio that plays and the subtitles that show unless others are
/// asked for, whatever the device: the audio of `audio_languages`
/// ([`crate::decide::audio_plays`]), and the subtitles `wanted` finds over
/// it, and whose choice they are ([`subtitles::chosen`]).
pub fn defaults<'a>(
    media: &'a MediaInfo,
    wanted: &Wanted,
    audio_languages: &[String],
) -> (Option<&'a MediaStream>, Option<subtitles::Chosen<'a>>) {
    defaults_over(media, wanted, audio_languages, None)
}

/// [`defaults`], over the audio of the language asked for in `asked`, where
/// there's one.
fn defaults_over<'a>(
    media: &'a MediaInfo,
    wanted: &Wanted,
    audio_languages: &[String],
    asked: Option<&str>,
) -> (Option<&'a MediaStream>, Option<subtitles::Chosen<'a>>) {
    let audio = audio_heard(media, asked, audio_languages);
    let language = audio.and_then(subtitles::language);
    (audio, subtitles::chosen(media, wanted, language.as_deref()))
}

/// The audio a download has: of the language `asked` for
/// ([`crate::decide::audio_of_language`]), else what plays ([`crate::decide::audio_plays`]).
pub(crate) fn audio_heard<'a>(
    media: &'a MediaInfo,
    asked: Option<&str>,
    languages: &[String],
) -> Option<&'a MediaStream> {
    asked
        .and_then(|asked| crate::decide::audio_of_language(media, asked))
        .or_else(|| crate::decide::audio_plays(media, languages))
}

/// An audio track as a copy offers it: its language as a tag, its marks
/// read from the file and its title.
pub fn audio_track(stream: &MediaStream) -> AudioTrack {
    AudioTrack {
        index: stream.index,
        codec: stream.codec.clone(),
        language: stream
            .language
            .as_deref()
            .filter(|_| subtitles::language(stream).is_some())
            .map(|l| l.trim().replace('_', "-")),
        title: stream.title.clone().filter(|t| !t.is_empty()),
        channels: stream.channels,
        default: stream.default,
        audio_description: stream.is_audio_description(),
        commentary: stream.is_commentary(),
        hearing_impaired: stream.is_hearing_impaired(),
        original: stream.original,
        label_marks: label_marks(stream),
    }
}

#[cfg(test)]
mod tests {
    use catalog::{PartToPlay, SubtitleSidecar, TrackLike};
    use uuid::Uuid;

    use super::*;

    fn stream(index: i64, kind: StreamKind, codec: &str, language: &str) -> MediaStream {
        MediaStream {
            index,
            kind,
            codec: codec.into(),
            language: Some(language.into()).filter(|l: &String| !l.is_empty()),
            ..MediaStream::default()
        }
    }

    fn copy(media: Option<&MediaInfo>, subtitles: Vec<SubtitleSidecar>, parts: usize) -> CopyToPlay {
        let part = PartToPlay {
            file: Uuid::from_u128(1),
            connection: Uuid::from_u128(2),
            root: "/media".into(),
            path: "Heat (1995).mkv".into(),
            size: 1,
            reachable: true,
            missing: false,
            container: Some("matroska".into()),
            width: Some(1920),
            height: Some(800),
            probe: media.map(|m| serde_json::to_string(m).unwrap_or_default()),
            start: None,
            end: None,
            subtitles,
        };
        CopyToPlay {
            id: Uuid::from_u128(3),
            edition: None,
            edition_key: String::new(),
            duration: Some(1),
            added: 0,
            parts: vec![part; parts],
        }
    }

    fn media() -> MediaInfo {
        let mut video = stream(0, StreamKind::Video, "hevc", "");
        video.width = Some(3840);
        video.height = Some(1600);
        let mut commentary = stream(2, StreamKind::Audio, "aac", "eng");
        commentary.title = Some("Commentary".into());
        let mut main = stream(1, StreamKind::Audio, "eac3", "eng");
        main.channels = Some(6);
        main.default = true;
        let mut forced = stream(4, StreamKind::Subtitle, "subrip", "eng");
        forced.forced = true;
        MediaInfo {
            container: Some("matroska".into()),
            streams: vec![video, main, commentary, stream(3, StreamKind::Subtitle, "subrip", "fre"), forced],
            ..MediaInfo::default()
        }
    }

    #[test]
    fn a_copy_offers_its_tracks_and_what_plays_unasked() {
        let sidecar = SubtitleSidecar {
            path: "Heat (1995).de.srt".into(),
            codec: "subrip".into(),
            language: Some("ger".into()),
            ..SubtitleSidecar::default()
        };
        let offer = offer(&copy(Some(&media()), vec![sidecar], 1), &Wanted::Unchosen, &[], None);
        assert_eq!((offer.width, offer.height), (Some(3840), Some(1600)), "the video's own size");
        assert_eq!(offer.dynamic_range.as_deref(), Some("sdr"));
        assert_eq!(offer.audio.iter().map(|a| a.index).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(offer.audio[0].channels, Some(6));
        assert_eq!(offer.audio[1].title.as_deref(), Some("Commentary"));
        assert_eq!(offer.audio_plays, Some(1), "the default");
        assert_eq!(offer.subtitles.len(), 3, "the file's two and the one beside it");
        assert!(offer.subtitles[2].external);
        assert_eq!(offer.subtitles_show, Some(4), "with no choice, forced in the audio's language");
    }

    #[test]
    fn the_profiles_choice_finds_its_track() {
        let like = TrackLike { language: Some("fre".into()), ..TrackLike::default() };
        let offer = offer(&copy(Some(&media()), Vec::new(), 1), &Wanted::Like(like), &[], None);
        assert_eq!(offer.subtitles_show, Some(3));
        let off = super::offer(&copy(Some(&media()), Vec::new(), 1), &Wanted::Off, &[], None);
        assert_eq!(off.subtitles_show, None);
    }

    /// What `offer` says a download's usual subtitles are, over each audio.
    fn usual(offer: &Offer) -> Vec<(Option<&str>, Option<&str>, bool)> {
        let of = |u| {
            let DownloadUsual { audio, subtitles }: &DownloadUsual = u;
            (audio.as_deref(), subtitles.language.as_deref(), subtitles.burned)
        };
        offer.download_usual.iter().map(of).collect()
    }

    #[test]
    fn a_downloads_usual_subtitles_are_said_over_each_audio() {
        let mut english = stream(1, StreamKind::Audio, "aac", "eng");
        english.default = true;
        let media = MediaInfo {
            streams: vec![
                stream(0, StreamKind::Video, "h264", ""),
                english,
                stream(2, StreamKind::Audio, "aac", "jpn"),
                // Another of the first's language, said once; one of none can't be asked for.
                stream(3, StreamKind::Audio, "aac", "eng"),
                stream(4, StreamKind::Audio, "aac", ""),
                stream(5, StreamKind::Subtitle, "hdmv_pgs_subtitle", "eng"),
            ],
            ..MediaInfo::default()
        };
        let setting = catalog::SubtitlesWanted {
            language: Some("en".into()),
            own: Some("en".into()),
            ..catalog::SubtitlesWanted::default()
        };
        let offered = |sidecars| offer(&copy(Some(&media), sidecars, 1), &Wanted::Setting(setting.clone()), &[], None);
        // English is the profile's own: none, unless the audio picked is Japanese.
        assert_eq!(usual(&offered(Vec::new())), [(Some("jpn"), Some("eng"), true)]);
        // Forced ones, over the audio they go with.
        let mut forced = media.clone();
        forced.streams.push(MediaStream { forced: true, ..stream(6, StreamKind::Subtitle, "subrip", "eng") });
        let offer = offer(&copy(Some(&forced), Vec::new(), 1), &Wanted::Setting(setting.clone()), &[], None);
        assert_eq!(usual(&offer)[0], (None, Some("eng"), false));
        assert!(offer.download_usual[0].subtitles.forced);
        // Text beside the file shows as it plays, and doesn't come with a download.
        let beside =
            SubtitleSidecar { codec: "subrip".into(), language: Some("eng".into()), ..SubtitleSidecar::default() };
        assert_eq!(usual(&offered(vec![beside])), []);
    }

    #[test]
    fn a_downloads_usual_subtitles_can_have_no_language() {
        let mut media = media();
        media.streams.push(stream(5, StreamKind::Subtitle, "hdmv_pgs_subtitle", "und"));
        // As the profile chose them before.
        let offer = offer(&copy(Some(&media), Vec::new(), 1), &Wanted::Like(TrackLike::default()), &[], None);
        assert_eq!(usual(&offer), [(None, None, true), (Some("eng"), None, true)]);
        assert!(offer.download_subtitles.iter().all(|s| !s.burned), "not one to ask for by its language");
    }

    #[test]
    fn a_copy_not_read_offers_no_tracks() {
        let unread = offer(&copy(None, Vec::new(), 1), &Wanted::Unchosen, &[], None);
        assert_eq!((unread.width, unread.height), (Some(1920), Some(800)), "as the scan found it");
        assert!(unread.audio.is_empty() && unread.subtitles.is_empty());
    }

    #[test]
    fn a_copy_of_several_files_offers_the_firsts_tracks() {
        let one = offer(&copy(Some(&media()), Vec::new(), 1), &Wanted::Unchosen, &[], None);
        let parts = offer(&copy(Some(&media()), Vec::new(), 2), &Wanted::Unchosen, &[], None);
        assert!(!parts.audio.is_empty());
        assert_eq!(parts, one);
    }

    #[test]
    fn unmarked_tracks_in_the_works_original_language_are_offered_as_original() {
        let mut dub = stream(1, StreamKind::Audio, "aac", "eng");
        dub.default = true;
        let media = MediaInfo {
            streams: vec![stream(0, StreamKind::Video, "h264", ""), dub, stream(2, StreamKind::Audio, "aac", "fre")],
            ..MediaInfo::default()
        };
        let copy = copy(Some(&media), Vec::new(), 1);
        let offer = offer(&copy, &Wanted::Unchosen, &[], Some("fr"));
        let originals = |o: &Offer| o.audio.iter().map(|a| (a.original, a.label_marks.clone())).collect::<Vec<_>>();
        assert_eq!(originals(&offer), [(false, vec![]), (true, vec![Mark::Original])], "the menu says so too");
        let unknown = super::offer(&copy, &Wanted::Unchosen, &[], None);
        assert_eq!(originals(&unknown), [(false, vec![]), (false, vec![])], "no original language: as the file has it");
    }

    fn titled(kind: StreamKind, title: Option<&str>) -> MediaStream {
        MediaStream { kind, title: title.map(Into::into), ..stream(1, kind, "aac", "eng") }
    }

    #[test]
    fn a_label_names_the_marks_its_title_doesnt_say() {
        use Mark::*;
        let marks = |kind: StreamKind, title: Option<&str>, set: fn(&mut MediaStream)| {
            let mut s = titled(kind, title);
            set(&mut s);
            label_marks(&s)
        };
        let audio = |title, set| marks(StreamKind::Audio, title, set);
        assert_eq!(audio(None, |_| {}), []);
        assert_eq!(audio(None, |s| s.audio_description = true), [AudioDescription]);
        assert_eq!(audio(Some("Descriptive audio"), |s| s.audio_description = true), [], "the title says it");
        assert_eq!(audio(Some("Audio Description"), |_| {}), [], "titled only: the title says it");
        assert_eq!(audio(None, |s| s.commentary = true), [Commentary]);
        assert_eq!(audio(Some("Commentary with the director"), |s| s.commentary = true), []);
        assert_eq!(audio(Some("Director"), |s| s.commentary = true), [Commentary]);
        assert_eq!(audio(None, |s| s.hearing_impaired = true), [HearingImpaired]);
        assert_eq!(audio(None, |s| s.original = true), [Original]);
        assert_eq!(audio(Some("Original mix"), |s| s.original = true), [], "the word original");
        assert_eq!(audio(Some("Unoriginal"), |s| s.original = true), [Original], "a word, not inside one");
        assert_eq!(
            audio(None, |s| {
                s.commentary = true;
                s.audio_description = true;
            }),
            [AudioDescription, Commentary],
            "in a label's order"
        );

        let subtitle = |title, set| marks(StreamKind::Subtitle, title, set);
        assert_eq!(subtitle(None, |s| s.forced = true), [Forced]);
        assert_eq!(subtitle(Some("English (Forced)"), |s| s.forced = true), []);
        assert_eq!(subtitle(None, |s| s.hearing_impaired = true), [HearingImpaired]);
        assert_eq!(subtitle(Some("English SDH"), |s| s.hearing_impaired = true), []);
        assert_eq!(subtitle(Some("Hard of hearing"), |s| s.hearing_impaired = true), []);
        // "SDH" as a word, not inside another; words end at "_" too.
        assert_eq!(subtitle(Some("Sdhfoo"), |s| s.hearing_impaired = true), [HearingImpaired]);
        assert_eq!(subtitle(Some("English_SDH"), |s| s.hearing_impaired = true), []);
        assert_eq!(subtitle(Some("Director's commentary"), |s| s.commentary = true), []);
        assert_eq!(
            subtitle(None, |s| {
                s.commentary = true;
                s.hearing_impaired = true;
                s.forced = true;
            }),
            [Forced, HearingImpaired, Commentary],
            "in a label's order"
        );
        assert_eq!(subtitle(None, |s| s.original = true), [], "a subtitle's label doesn't say original");
    }
}
