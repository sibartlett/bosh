//! Choosing subtitles (playback.md#subtitles): the track asked for; else
//! the one like the profile's choice for the show or movie; else, with no
//! choice yet, a forced track in the audio's language, or one the file
//! marks to show.
//!
//! Tracks are a file's subtitle streams, embedded in it, each named by its
//! stream index as audio tracks are. A subtitle file beside the video can
//! join them later as a stream of its own (the transcoder numbers those
//! from 1000), with its path: nothing here depends on where a track is.

use catalog::{SubtitleChoice, TrackLike};
use transcoder_api::{MediaInfo, MediaStream, StreamKind, is_text_subtitle_codec};

use crate::probe::names_hearing_impaired;

/// What a play request wants of the subtitles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Wanted {
    /// None asked for: the profile's choice, else the file's flags.
    #[default]
    Unchosen,
    /// None.
    Off,
    /// This track, by stream index.
    Track(i64),
    /// One like this, as the profile chose before.
    Like(TrackLike),
}

impl Wanted {
    /// What a choice the profile kept wants.
    pub fn kept(choice: Option<SubtitleChoice>) -> Self {
        match choice {
            None => Self::Unchosen,
            Some(SubtitleChoice::Off) => Self::Off,
            Some(SubtitleChoice::Like(like)) => Self::Like(like),
        }
    }
}

/// The file's subtitle tracks, in order.
pub fn tracks(media: &MediaInfo) -> impl Iterator<Item = &MediaStream> {
    media.streams.iter().filter(|s| s.kind == StreamKind::Subtitle)
}

/// Whether a track is text, which becomes WebVTT; else it's pictures (PGS,
/// VobSub, DVB), drawn into the video for players that don't show them.
pub fn is_text(track: &MediaStream) -> bool {
    track.text_based.unwrap_or_else(|| is_text_subtitle_codec(&track.codec))
}

/// A track's language, `None` when undetermined.
pub fn language(track: &MediaStream) -> Option<&str> {
    track.language.as_deref().filter(|l| !l.is_empty() && *l != "und")
}

pub fn is_hearing_impaired(track: &MediaStream) -> bool {
    track.title.as_deref().is_some_and(names_hearing_impaired)
}

/// What a track is like, to be kept as the profile's choice.
pub fn like(track: &MediaStream) -> TrackLike {
    TrackLike {
        language: language(track).map(str::to_owned),
        title: track.title.clone().filter(|t| !t.is_empty()),
        forced: track.forced,
        hearing_impaired: is_hearing_impaired(track),
        codec: Some(track.codec.clone()).filter(|c| !c.is_empty()),
    }
}

/// The subtitle track that shows, given the audio's language, if any.
pub fn choose<'a>(media: &'a MediaInfo, wanted: &Wanted, audio_language: Option<&str>) -> Option<&'a MediaStream> {
    match wanted {
        Wanted::Off => None,
        Wanted::Track(index) => tracks(media).find(|t| t.index == *index),
        Wanted::Like(like) => most_like(media, like),
        Wanted::Unchosen => by_flags(media, audio_language),
    }
}

/// The track most like the one chosen before: of its language (an
/// undetermined one only for an undetermined one) and as forced; then of
/// its title, for the hearing impaired or not, in its codec; then text
/// over pictures, which needn't be drawn into the video; then the file's
/// default, then the first.
fn most_like<'a>(media: &'a MediaInfo, like: &TrackLike) -> Option<&'a MediaStream> {
    tracks(media).filter(|t| language(t) == like.language.as_deref() && t.forced == like.forced).max_by_key(|t| {
        (
            t.title.is_some() && t.title == like.title,
            is_hearing_impaired(t) == like.hearing_impaired,
            like.codec.as_deref() == Some(t.codec.as_str()),
            is_text(t),
            t.default,
            -t.index,
        )
    })
}

/// With no choice yet: a forced track in the audio's language (the parts
/// spoken in another, translated); else a track the file marks default in
/// another language than the audio's, as a film made to be shown with
/// subtitles is. A default track in the audio's own language is left
/// off: files often mark one by habit, and the person hears the audio.
fn by_flags<'a>(media: &'a MediaInfo, audio_language: Option<&str>) -> Option<&'a MediaStream> {
    let best = |t: &&MediaStream| (is_text(t), -t.index);
    if let Some(audio) = audio_language
        && let Some(forced) = tracks(media).filter(|t| t.forced && language(t) == Some(audio)).max_by_key(best)
    {
        return Some(forced);
    }
    tracks(media).filter(|t| t.default && (audio_language.is_none() || language(t) != audio_language)).max_by_key(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subtitle(index: i64, codec: &str, language: &str) -> MediaStream {
        MediaStream {
            index,
            kind: StreamKind::Subtitle,
            codec: codec.into(),
            language: Some(language.into()),
            text_based: Some(is_text_subtitle_codec(codec)),
            ..MediaStream::default()
        }
    }

    fn media(streams: Vec<MediaStream>) -> MediaInfo {
        MediaInfo { streams, ..MediaInfo::default() }
    }

    fn chosen(media: &MediaInfo, wanted: &Wanted, audio: Option<&str>) -> Option<i64> {
        choose(media, wanted, audio).map(|t| t.index)
    }

    #[test]
    fn a_forced_track_in_the_audios_language_shows_unasked() {
        let mut forced_pictures = subtitle(2, "hdmv_pgs_subtitle", "eng");
        forced_pictures.forced = true;
        let mut forced_text = subtitle(3, "subrip", "eng");
        forced_text.forced = true;
        let mut forced_french = subtitle(4, "subrip", "fre");
        forced_french.forced = true;
        let m = media(vec![subtitle(1, "subrip", "eng"), forced_pictures, forced_text, forced_french]);
        assert_eq!(chosen(&m, &Wanted::Unchosen, Some("eng")), Some(3), "text over pictures");
        assert_eq!(chosen(&m, &Wanted::Unchosen, Some("fre")), Some(4));
        assert_eq!(chosen(&m, &Wanted::Unchosen, Some("ger")), None);
        assert_eq!(chosen(&m, &Wanted::Off, Some("eng")), None, "off is a choice");
    }

    #[test]
    fn a_default_track_shows_only_in_another_language_than_the_audios() {
        let mut english = subtitle(1, "subrip", "eng");
        english.default = true;
        let m = media(vec![english]);
        assert_eq!(chosen(&m, &Wanted::Unchosen, Some("eng")), None, "marked by habit");
        assert_eq!(chosen(&m, &Wanted::Unchosen, Some("jpn")), Some(1), "a Japanese film with English subtitles");
        assert_eq!(chosen(&m, &Wanted::Unchosen, None), Some(1));
        assert_eq!(chosen(&media(vec![subtitle(1, "subrip", "eng")]), &Wanted::Unchosen, Some("jpn")), None);
    }

    #[test]
    fn a_track_asked_for_shows() {
        let m = media(vec![subtitle(1, "subrip", "eng"), subtitle(2, "ass", "fre")]);
        assert_eq!(chosen(&m, &Wanted::Track(2), Some("eng")), Some(2));
        assert_eq!(chosen(&m, &Wanted::Track(0), Some("eng")), None, "not a subtitle track");
    }

    #[test]
    fn a_choice_carries_to_the_track_most_like_it() {
        let mut sdh = subtitle(1, "subrip", "eng");
        sdh.title = Some("English SDH".into());
        let plain = subtitle(2, "hdmv_pgs_subtitle", "eng");
        let mut forced = subtitle(3, "subrip", "eng");
        forced.forced = true;
        let undetermined = subtitle(4, "subrip", "und");
        let m = media(vec![sdh.clone(), plain.clone(), forced, undetermined]);
        assert_eq!(chosen(&m, &Wanted::Like(like(&sdh)), None), Some(1));
        assert_eq!(chosen(&m, &Wanted::Like(like(&plain)), None), Some(2), "not for the hearing impaired");
        let any_english = TrackLike { language: Some("eng".into()), ..TrackLike::default() };
        assert_eq!(chosen(&m, &Wanted::Like(any_english), None), Some(2), "neither forced nor SDH");
        assert_eq!(chosen(&m, &Wanted::Like(TrackLike::default()), None), Some(4), "undetermined for undetermined");
        let german = TrackLike { language: Some("ger".into()), ..TrackLike::default() };
        assert_eq!(chosen(&m, &Wanted::Like(german), None), None);
    }
}
