//! Which audio tracks are the work's original sound (playback.md#audio):
//! those the file marks original (Matroska's FlagOriginal), and where it
//! marks none, those in the work's original language, as TMDB gives it (a
//! show's for its episodes). One rule for Picture and sound, the audio that
//! plays, a download's and the "Original" a track's label names.

use transcoder_api::{MediaInfo, MediaStream, StreamKind};

use crate::language;

/// Whether `stream` is the original sound by its language alone, as it is
/// where the file marks none of its audio original: the main sound (not
/// commentary or an audio description) in `original_language` (`fr` is
/// `fre` and `fra`). A track of no language (`und`, none) never is, nor any
/// where the original language isn't known.
pub fn in_original_language(stream: &MediaStream, original_language: Option<&str>) -> bool {
    let normalized = |code: Option<&str>| code.and_then(language::normalized);
    match (normalized(stream.language.as_deref()), normalized(original_language)) {
        (Some(track), Some(original)) => !crate::decide::is_extra(stream) && language::same_spoken(&track, &original),
        _ => false,
    }
}

/// `media`'s audio marked original: where the file marks none, each track
/// [`in_original_language`].
pub fn mark(media: &mut MediaInfo, original_language: Option<&str>) {
    let audio = |kind: StreamKind| kind == StreamKind::Audio;
    if media.streams.iter().any(|s| audio(s.kind) && s.original) {
        return;
    }
    for stream in media.streams.iter_mut().filter(|s| audio(s.kind)) {
        stream.original = in_original_language(stream, original_language);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(index: i64, language: Option<&str>) -> MediaStream {
        MediaStream {
            index,
            kind: StreamKind::Audio,
            codec: "aac".into(),
            language: language.map(str::to_owned),
            ..MediaStream::default()
        }
    }

    fn originals(streams: Vec<MediaStream>, original_language: Option<&str>) -> Vec<i64> {
        let mut media = MediaInfo { streams, ..MediaInfo::default() };
        mark(&mut media, original_language);
        media.streams.iter().filter(|s| s.original).map(|s| s.index).collect()
    }

    #[test]
    fn a_files_mark_is_all_that_counts_where_it_marks_any() {
        let mut marked = audio(2, Some("eng"));
        marked.original = true;
        assert_eq!(originals(vec![audio(1, Some("fre")), marked], Some("fr")), [2], "not the French too");
    }

    #[test]
    fn unmarked_the_original_languages_tracks_are_original() {
        let mut dub = audio(1, Some("eng"));
        dub.default = true;
        assert_eq!(originals(vec![dub, audio(2, Some("fre")), audio(3, Some("fre"))], Some("fr")), [2, 3]);
    }

    #[test]
    fn a_two_letter_original_matches_either_three_letter_code() {
        for code in ["fre", "fra", "fr", "FRE", "fr-CA"] {
            assert_eq!(originals(vec![audio(1, Some("eng")), audio(2, Some(code))], Some("fr")), [2], "{code}");
        }
        assert_eq!(originals(vec![audio(1, Some("ger"))], Some("de")), [1], "German's other code");
        assert_eq!(originals(vec![audio(1, Some("cmn"))], Some("zh")), [1], "Mandarin is what zh means");
        assert_eq!(originals(vec![audio(1, Some("chi"))], Some("yue")), [] as [i64; 0], "Cantonese isn't Chinese");
        let norwegian =
            vec![audio(1, Some("eng")), audio(2, Some("nob")), audio(3, Some("nor")), audio(4, Some("nno"))];
        assert_eq!(originals(norwegian, Some("no")), [2, 3], "Bokmål is what no means; Nynorsk isn't");
        for (two, three) in [("rw", "kin"), ("ti", "tir"), ("dz", "dzo"), ("to", "ton")] {
            assert_eq!(originals(vec![audio(1, Some(three))], Some(two)), [1], "{two}, as TMDB has it");
        }
    }

    #[test]
    fn a_track_of_no_language_is_never_original() {
        let tracks = || vec![audio(1, Some("und")), audio(2, None), audio(3, Some("")), audio(4, Some("mul"))];
        assert_eq!(originals(tracks(), Some("fr")), [] as [i64; 0]);
        assert!(!in_original_language(&audio(1, Some("und")), Some("und")), "nor where the original's undetermined");
    }

    #[test]
    fn no_original_language_leaves_the_file_as_it_is() {
        assert_eq!(originals(vec![audio(1, Some("fre")), audio(2, Some("eng"))], None), [] as [i64; 0]);
    }

    #[test]
    fn commentary_and_audio_description_are_not_the_original_sound() {
        let mut commentary = audio(2, Some("fre"));
        commentary.commentary = true;
        let mut described = audio(3, Some("fre"));
        described.title = Some("Audio description".into());
        assert_eq!(originals(vec![audio(1, Some("fre")), commentary, described], Some("fr")), [1]);
    }
}
