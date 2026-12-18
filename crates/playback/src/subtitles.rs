//! Choosing subtitles (playback.md#subtitles): the track asked for; else
//! the one like the profile's choice for the show or movie; else, with no
//! choice yet, by the profile's setting (Off, When it isn't my language,
//! Always) a track of its subtitle language; else a forced track in the
//! audio's language, or one the file marks to show.
//!
//! Tracks are a file's subtitle streams, each named by its stream index as
//! audio tracks are: those embedded in it, and the subtitle files beside
//! it, joined as streams of their own (`crate::sidecars`). Nothing here
//! depends on where a track is; how it shows does (`crate::decide`).

use std::collections::HashMap;

use catalog::{Catalog, SubtitleChoice, SubtitlesShow, SubtitlesWanted, TrackLike};
use transcoder_api::{MediaInfo, MediaStream, StreamKind, is_text_subtitle_codec};
use uuid::Uuid;

/// What a play request wants of the subtitles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Wanted {
    /// None asked for, and no profile's setting known: the file's flags.
    #[default]
    Unchosen,
    /// None.
    Off,
    /// This track, by stream index.
    Track(i64),
    /// One like this, as the profile chose before.
    Like(TrackLike),
    /// None chosen for the work: as the profile's setting has them.
    Setting(SubtitlesWanted),
}

impl Wanted {
    /// What a choice the profile kept wants; with none, its `setting`.
    pub fn kept(choice: Option<SubtitleChoice>, setting: Option<SubtitlesWanted>) -> Self {
        match (choice, setting) {
            (Some(SubtitleChoice::Off), _) => Self::Off,
            (Some(SubtitleChoice::Like(like)), _) => Self::Like(like),
            (None, Some(setting)) => Self::Setting(setting),
            (None, None) => Self::Unchosen,
        }
    }
}

/// What `profile` wants of `work`'s subtitles with none asked for: its
/// choice for the show or movie, else its `setting`
/// ([`Catalog::tracks_wanted`]). A choice that can't be read goes by the
/// setting.
pub async fn wanted(catalog: &Catalog, profile: Uuid, work: Uuid, setting: Option<SubtitlesWanted>) -> Wanted {
    let chosen = catalog.subtitles_chosen(profile, work).await.unwrap_or_else(|err| {
        tracing::warn!(%work, "the subtitles chosen can't be read: {err}");
        None
    });
    Wanted::kept(chosen, setting)
}

/// The subtitles `profile` chose for each of `works`, read at once for
/// several (a listing, a season's downloads): those it chose for. Choices
/// that can't be read go by the setting, as [`wanted`]'s do.
pub async fn chosen_of(catalog: &Catalog, profile: Uuid, works: &[Uuid]) -> HashMap<Uuid, SubtitleChoice> {
    catalog.subtitles_chosen_of(profile, works).await.unwrap_or_else(|err| {
        tracing::warn!(%profile, "the subtitles chosen can't be read: {err}");
        HashMap::new()
    })
}

/// The subtitle track chosen, and whether the person chose it (a track
/// asked for, one like their choice, or of their setting's language)
/// rather than the file's flags: only theirs are drawn in as text.
#[derive(Debug, Clone, Copy)]
pub struct Chosen<'a> {
    pub track: &'a MediaStream,
    pub theirs: bool,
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

/// A track's language, `None` when undetermined, as
/// [`crate::language::normalized`] gives it.
pub fn language(track: &MediaStream) -> Option<String> {
    crate::language::normalized(track.language.as_deref()?)
}

/// A track's language with any region or script after it (`por-br`,
/// `zho-hant`), `None` when undetermined: what a choice keeps, so Brazilian
/// Portuguese is chosen over European where a file has both.
pub fn tag(track: &MediaStream) -> Option<String> {
    crate::language::tag(track.language.as_deref()?)
}

/// For the deaf and hard of hearing: as the file marks it, else as its
/// title says ([`MediaStream::is_hearing_impaired`]).
pub fn is_hearing_impaired(track: &MediaStream) -> bool {
    track.is_hearing_impaired()
}

/// What a track is like, to be kept as the profile's choice.
pub fn like(track: &MediaStream) -> TrackLike {
    TrackLike {
        language: tag(track),
        title: track.title.clone().filter(|t| !t.is_empty()),
        forced: track.forced,
        hearing_impaired: is_hearing_impaired(track),
        commentary: track.is_commentary(),
        codec: Some(track.codec.clone()).filter(|c| !c.is_empty()),
    }
}

/// The subtitle track that shows, given the audio's language (as
/// [`language`] gives it), if any.
pub fn choose<'a>(media: &'a MediaInfo, wanted: &Wanted, audio_language: Option<&str>) -> Option<&'a MediaStream> {
    chosen(media, wanted, audio_language).map(|c| c.track)
}

/// The subtitle track that shows, as [`choose`] has it, and whose choice
/// it is.
pub fn chosen<'a>(media: &'a MediaInfo, wanted: &Wanted, audio_language: Option<&str>) -> Option<Chosen<'a>> {
    let theirs = |track| Chosen { track, theirs: true };
    let flags = |track| Chosen { track, theirs: false };
    match wanted {
        Wanted::Off => None,
        Wanted::Track(index) => tracks(media).find(|t| t.index == *index).map(theirs),
        Wanted::Like(like) => most_like(media, like).map(theirs),
        Wanted::Unchosen => by_flags(media, audio_language).map(flags),
        Wanted::Setting(setting) => {
            if !shows(setting, audio_language) {
                return forced_in(media, audio_language?).map(flags);
            }
            // A forced track is the file's, never drawn in for the setting.
            of_language(media, setting.language.as_deref())
                .map(|track| Chosen { track, theirs: !track.forced })
                .or_else(|| by_flags(media, audio_language).map(flags))
        }
    }
}

/// Whether the profile's setting shows subtitles over audio in
/// `audio_language`: Always does; When it isn't my language, where the
/// audio's language and the profile's own are known and differ; Off never.
fn shows(setting: &SubtitlesWanted, audio_language: Option<&str>) -> bool {
    match setting.show {
        SubtitlesShow::Off => false,
        SubtitlesShow::Always => true,
        SubtitlesShow::Foreign => {
            let own = setting.own.as_deref().and_then(crate::language::normalized);
            matches!((audio_language, own), (Some(audio), Some(own)) if !crate::language::same_spoken(audio, &own))
        }
    }
}

/// The track of `wanted`'s language for the whole film, as a setting asks:
/// not forced before forced; the closest to the tag by RFC 4647 lookup;
/// text over pictures, which may not show; not for the hearing impaired;
/// the default; the first. None for no language.
fn of_language<'a>(media: &'a MediaInfo, wanted: Option<&str>) -> Option<&'a MediaStream> {
    let wanted = crate::language::tag(wanted?)?;
    tracks(media)
        .filter_map(|t| Some((t, crate::language::closeness(Some(&wanted), t.language.as_deref())?)))
        .max_by_key(|(t, close)| {
            (!t.forced, *close, !t.is_commentary(), is_text(t), !is_hearing_impaired(t), t.default, -t.index)
        })
        .map(|(t, _)| t)
}

/// The track most like the one chosen before: of its language (an
/// undetermined one only for an undetermined one) and as forced; then the
/// closest to its tag by RFC 4647 lookup (`zh-Hant-TW`, else `zh-Hant`,
/// else `zh`; for a group's code, the language it means looked up as it:
/// [`crate::language::closeness`]); then of its title, for the
/// hearing impaired or not, in its codec; then a commentary's or not, as
/// it was; then text over pictures, which
/// needn't be drawn into the video; then the file's default, then the
/// first.
fn most_like<'a>(media: &'a MediaInfo, like: &TrackLike) -> Option<&'a MediaStream> {
    let wanted = like.language.as_deref();
    let close = |t: &MediaStream| crate::language::closeness(wanted, t.language.as_deref());
    tracks(media)
        .filter(|t| t.forced == like.forced)
        .filter_map(|t| Some((t, close(t)?)))
        .max_by_key(|(t, close)| {
            (
                *close,
                t.title.is_some() && t.title == like.title,
                is_hearing_impaired(t) == like.hearing_impaired,
                like.codec.as_deref() == Some(t.codec.as_str()),
                t.is_commentary() == like.commentary,
                is_text(t),
                t.default,
                -t.index,
            )
        })
        .map(|(t, _)| t)
}

/// With no choice yet: a forced track in the audio's language (the parts
/// spoken in another, translated); else a track the file marks default in
/// another language than the audio's, as a film made to be shown with
/// subtitles is. A default track in the audio's own language is left
/// off: files often mark one by habit, and the person hears the audio.
/// So is one whose language, or the audio's, isn't known: Matroska marks
/// tracks default unless told otherwise.
fn by_flags<'a>(media: &'a MediaInfo, audio_language: Option<&str>) -> Option<&'a MediaStream> {
    let audio = audio_language?;
    forced_in(media, audio).or_else(|| {
        tracks(media)
            .filter(|t| t.default && language(t).is_some_and(|l| !crate::language::same_spoken(&l, audio)))
            .max_by_key(|t| best(t))
    })
}

/// A forced track in the audio's language: the parts spoken in another,
/// translated. Text over pictures, then the first.
fn forced_in<'a>(media: &'a MediaInfo, audio: &str) -> Option<&'a MediaStream> {
    tracks(media)
        .filter(|t| t.forced && language(t).is_some_and(|l| crate::language::same_spoken(&l, audio)))
        .max_by_key(|t| best(t))
}

fn best(track: &MediaStream) -> (bool, i64) {
    (is_text(track), -track.index)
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
        assert_eq!(chosen(&m, &Wanted::Unchosen, Some("fra")), Some(4), "its audio is French");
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
        assert_eq!(chosen(&m, &Wanted::Unchosen, None), None, "the audio's language isn't known");
        let mut undetermined = subtitle(2, "hdmv_pgs_subtitle", "und");
        undetermined.default = true;
        assert_eq!(chosen(&media(vec![undetermined]), &Wanted::Unchosen, Some("eng")), None, "Matroska's default");
        assert_eq!(chosen(&media(vec![subtitle(1, "subrip", "eng")]), &Wanted::Unchosen, Some("jpn")), None);
    }

    fn setting(show: SubtitlesShow, language: &str, own: &str) -> Wanted {
        Wanted::Setting(SubtitlesWanted { show, language: Some(language.into()), own: Some(own.into()) })
    }

    #[test]
    fn with_no_choice_the_profiles_setting_chooses() {
        let mut forced = subtitle(1, "subrip", "jpn");
        forced.forced = true;
        let mut sdh = subtitle(2, "subrip", "en-US");
        sdh.title = Some("English SDH".into());
        let pictures = subtitle(3, "hdmv_pgs_subtitle", "eng");
        let text = subtitle(4, "subrip", "eng");
        let mut forced_english = subtitle(5, "subrip", "eng");
        forced_english.forced = true;
        let m = media(vec![forced, sdh, pictures, text, forced_english]);
        let (off, foreign, always) = (SubtitlesShow::Off, SubtitlesShow::Foreign, SubtitlesShow::Always);
        assert_eq!(
            chosen(&m, &setting(always, "en", "en"), Some("eng")),
            Some(4),
            "text, not for the hearing impaired"
        );
        assert_eq!(chosen(&m, &setting(always, "en-US", "en"), Some("eng")), Some(2), "its region first");
        assert_eq!(chosen(&m, &setting(foreign, "en", "en"), Some("jpn")), Some(4), "Japanese isn't English");
        assert_eq!(chosen(&m, &setting(foreign, "en", "en"), Some("eng")), Some(5), "English is: forced only");
        assert_eq!(chosen(&m, &setting(foreign, "en", "en"), None), None, "the audio's language isn't known");
        assert_eq!(chosen(&m, &setting(off, "en", "en"), Some("jpn")), Some(1), "off: forced in the audio's language");
        assert_eq!(chosen(&m, &setting(off, "en", "en"), Some("fra")), None);
        assert_eq!(chosen(&m, &Wanted::Off, Some("jpn")), None, "off chosen for the work hides forced ones too");
        let like_text = Wanted::kept(Some(SubtitleChoice::Like(like(&m.streams[2]))), None);
        assert_eq!(chosen(&m, &like_text, Some("eng")), Some(3), "a choice for the work wins");

        // No track of the language: the file's flags.
        let mut french = subtitle(6, "subrip", "fre");
        french.default = true;
        let flagged = media(vec![french]);
        assert_eq!(chosen(&flagged, &setting(always, "de", "de"), Some("jpn")), Some(6));
        assert_eq!(chosen(&flagged, &setting(always, "de", "de"), Some("fra")), None);
        // A setting's track is the person's; the flags' isn't.
        assert!(super::chosen(&m, &setting(always, "en", "en"), Some("eng")).unwrap().theirs);
        assert!(!super::chosen(&m, &setting(off, "en", "en"), Some("jpn")).unwrap().theirs);
        assert!(!super::chosen(&flagged, &setting(always, "de", "de"), Some("jpn")).unwrap().theirs);
        // Mandarin audio, tagged `cmn`, is a `zh` profile's own language; Cantonese isn't.
        let chinese = media(vec![subtitle(10, "subrip", "chi")]);
        assert_eq!(chosen(&chinese, &setting(foreign, "zh", "zh"), Some("zho-cmn")), None);
        assert_eq!(chosen(&chinese, &setting(foreign, "zh", "zh"), Some("zho-yue")), Some(10));
        // The setting's language has only a forced track: it shows, but as the file's.
        let mut forced_german = subtitle(7, "subrip", "ger");
        forced_german.forced = true;
        let only_forced = media(vec![forced_german]);
        let found = super::chosen(&only_forced, &setting(always, "de", "de"), Some("deu")).unwrap();
        assert_eq!((found.track.index, found.theirs), (7, false));
        // Text that shows before pictures that may not, though it's for the hearing impaired.
        let mut sdh_text = subtitle(8, "subrip", "eng");
        sdh_text.title = Some("SDH".into());
        let pgs = media(vec![subtitle(9, "hdmv_pgs_subtitle", "eng"), sdh_text]);
        assert_eq!(chosen(&pgs, &setting(always, "en", "en"), Some("eng")), Some(8));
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
        // An untitled commentary's subtitles never take the place of the
        // main ones a choice was like.
        let mut commentary = subtitle(3, "subrip", "eng");
        commentary.commentary = true;
        let main = subtitle(4, "subrip", "eng");
        let episode = media(vec![commentary, main.clone()]);
        assert_eq!(chosen(&episode, &Wanted::Like(like(&main)), None), Some(4));
        // And one chosen stays chosen.
        let commentary = episode.streams[0].clone();
        assert_eq!(chosen(&episode, &Wanted::Like(like(&commentary)), None), Some(3));
        assert_eq!(chosen(&m, &Wanted::Like(TrackLike::default()), None), Some(4), "undetermined for undetermined");
        let german = TrackLike { language: Some("ger".into()), ..TrackLike::default() };
        assert_eq!(chosen(&m, &Wanted::Like(german), None), None);
    }

    #[test]
    fn one_language_is_one_whichever_code_the_file_gives() {
        let mkv = subtitle(1, "subrip", "fre");
        let mp4 = media(vec![subtitle(4, "mov_text", "fra")]);
        assert_eq!(chosen(&mp4, &Wanted::Like(like(&mkv)), None), Some(4), "chosen in an MKV, found in an MP4");
        let mut french = subtitle(2, "subrip", "fre");
        french.default = true;
        assert_eq!(chosen(&media(vec![french]), &Wanted::Unchosen, Some("fra")), None, "the audio's own language");
    }

    #[test]
    fn a_region_or_script_is_kept_and_preferred() {
        let brazil = subtitle(2, "subrip", "pt-BR");
        let portugal = subtitle(3, "subrip", "pt-PT");
        assert_eq!(like(&brazil).language.as_deref(), Some("por-br"));
        let m = media(vec![portugal.clone(), brazil.clone()]);
        assert_eq!(chosen(&m, &Wanted::Like(like(&brazil)), None), Some(2));
        assert_eq!(chosen(&m, &Wanted::Like(like(&portugal)), None), Some(3));
        let plain = media(vec![subtitle(4, "subrip", "por")]);
        assert_eq!(chosen(&plain, &Wanted::Like(like(&brazil)), None), Some(4), "one Portuguese is still Portuguese");
        let mut forced = subtitle(5, "subrip", "zh-Hant");
        forced.forced = true;
        assert_eq!(chosen(&media(vec![forced]), &Wanted::Unchosen, Some("zho")), Some(5));
    }

    #[test]
    fn a_kept_tag_is_looked_up_a_subtag_at_a_time() {
        let kept = Wanted::Like(TrackLike { language: Some("zho-hant-tw".into()), ..TrackLike::default() });
        let simplified = subtitle(1, "subrip", "zh-Hans");
        let plain = subtitle(2, "subrip", "chi");
        let traditional = subtitle(3, "subrip", "zh-Hant");
        let hong_kong = subtitle(4, "subrip", "zh-Hant-HK");
        let m = media(vec![simplified.clone(), plain.clone(), traditional, hong_kong]);
        assert_eq!(chosen(&m, &kept, None), Some(3), "zh-Hant, the kept tag less its region");
        let m = media(vec![simplified.clone(), plain]);
        assert_eq!(chosen(&m, &kept, None), Some(2), "zh, less its script too");
        assert_eq!(chosen(&media(vec![simplified]), &kept, None), Some(1), "any of the language, last");
    }
}
