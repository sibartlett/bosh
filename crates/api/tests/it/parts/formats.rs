use api::testing::formats::{AudioFormatInfo, FormatsInfo, PictureFormatInfo};
use playback::offered::{AudioTrack, Offer};

fn track(index: i64, language: &str, channels: i64) -> AudioTrack {
    AudioTrack {
        index,
        codec: "aac".into(),
        language: Some(language.into()),
        title: None,
        channels: Some(channels),
        default: false,
        audio_description: false,
        commentary: false,
        hearing_impaired: false,
        original: false,
        label_marks: Vec::new(),
    }
}

fn copy(width: i64, height: i64, range: &str, audio: Vec<AudioTrack>) -> Offer {
    Offer { width: Some(width), height: Some(height), dynamic_range: Some(range.into()), audio, ..Offer::default() }
}

fn picture(width: i64, height: i64, range: &str) -> PictureFormatInfo {
    PictureFormatInfo { width: Some(width), height: Some(height), dynamic_range: Some(range.into()) }
}

fn sound(language: &str, channels: i64) -> AudioFormatInfo {
    AudioFormatInfo { language: Some(language.into()), channels: Some(channels) }
}

#[test]
fn a_films_copies_give_each_picture_and_main_audio_once() {
    // A 1080p copy in English 5.1, and a 4K HDR one in English 5.1 and
    // French, described, with a German commentary.
    let hd = copy(1920, 800, "sdr", vec![track(1, "en", 6)]);
    let described = AudioTrack { audio_description: true, ..track(3, "en", 2) };
    let commentary = AudioTrack { commentary: true, title: Some("Director".into()), ..track(4, "de", 2) };
    let uhd = copy(3840, 1600, "hdr10", vec![track(1, "en", 6), track(2, "fre", 2), described, commentary]);
    let formats = FormatsInfo::of_copies(&[hd, uhd]);
    assert_eq!(formats.pictures, [picture(1920, 800, "sdr"), picture(3840, 1600, "hdr10")], "each copy's");
    assert_eq!(formats.audio, [sound("en", 6), sound("fre", 2)], "English once, and not the commentary");
    assert!(formats.audio_description);
}

#[test]
fn a_films_audio_leads_with_the_original_then_the_default_then_the_files() {
    // A French original second in the newest copy, after an English
    // dub; the older copy's German plays by default.
    let original = AudioTrack { original: true, ..track(2, "fr", 6) };
    let default = AudioTrack { default: true, ..track(3, "de", 2) };
    let formats = FormatsInfo::of_copies(&[
        copy(1920, 1080, "sdr", vec![track(1, "en", 6), original]),
        copy(1920, 1080, "sdr", vec![track(1, "ja", 2), track(2, "en", 2), default]),
    ]);
    assert_eq!(formats.pictures, [picture(1920, 1080, "sdr")], "alike pictures once");
    assert_eq!(
        formats.audio,
        [sound("fr", 6), sound("de", 2), sound("en", 6), sound("ja", 2), sound("en", 2)],
        "the original, the default, then by place in the file, newest copy first"
    );
    assert!(!formats.audio_description);
}

#[test]
fn a_films_newest_copy_leads_whatever_its_streams_are_numbered() {
    // The newest copy's audio is after a cover picture; the older's is
    // first. Neither is marked: the newest copy's still lead.
    let formats = FormatsInfo::of_copies(&[
        copy(1920, 1080, "sdr", vec![track(2, "en", 6), track(3, "fr", 6)]),
        copy(1920, 1080, "sdr", vec![track(1, "ja", 2)]),
    ]);
    assert_eq!(formats.audio, [sound("en", 6), sound("fr", 6), sound("ja", 2)]);
}

#[test]
fn a_shows_unmarked_files_lead_with_its_original_language() {
    let stream = |index: i64, language: &str, channels: i64, (default, original): (bool, bool), file_marks: bool| {
        let stream = serde_json::json!({
            "index": index, "kind": "audio", "codec": "", "language": language, "channels": channels,
            "default": default, "original": original,
        });
        catalog::ShowAudio { stream: stream.to_string(), file_marks }
    };
    // One episode's English stereo dub plays by default before its
    // French; the other's file marks its English 5.1 original, so its
    // French 5.1 isn't.
    let formats = |original_language| {
        let audio = vec![
            stream(1, "eng", 2, (true, false), false),
            stream(2, "fre", 2, (false, false), false),
            stream(1, "eng", 6, (false, true), true),
            stream(2, "fre", 6, (false, false), true),
        ];
        FormatsInfo::of_show(catalog::ShowFormats { pictures: Vec::new(), audio }, original_language).audio
    };
    let originals = [sound("eng", 6), sound("fre", 2), sound("eng", 2), sound("fre", 6)];
    assert_eq!(formats(Some("fr")), originals, "the marked English, then the unmarked file's French");
    let marked = [sound("eng", 6), sound("eng", 2), sound("fre", 2), sound("fre", 6)];
    assert_eq!(formats(None), marked, "only the marks");
}

#[test]
fn a_copy_not_yet_read_adds_nothing() {
    let unread = Offer::default();
    let undetermined = AudioTrack { language: None, ..track(1, "en", 2) };
    let formats = FormatsInfo::of_copies(&[unread, copy(1280, 720, "sdr", vec![undetermined])]);
    assert_eq!(formats.pictures, [picture(1280, 720, "sdr")]);
    assert_eq!(formats.audio, [AudioFormatInfo { language: None, channels: Some(2) }], "its channels still count");
    assert_eq!(FormatsInfo::of_copies(&[]), FormatsInfo::default());
}
