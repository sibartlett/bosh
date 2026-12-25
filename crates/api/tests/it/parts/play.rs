use api::testing::play::{OutputAnswer, PlayBody, ProfileBody, Ranged, range};

#[test]
fn a_profile_says_the_sound_its_streams_take() {
    use playback::output::SegmentFormat::{Fmp4, Ts};
    let said = |hls: serde_json::Value| {
        let body: ProfileBody = serde_json::from_value(serde_json::json!({ "hls": hls })).unwrap();
        body.into_profile()
    };
    let older = said(serde_json::json!({ "segments": ["fmp4"], "variants": true, "audio": ["eac3", "aac"] }));
    assert!(older.streams_audio("eac3", Fmp4) && !older.streams_audio("opus", Fmp4));
    let unknown = said(serde_json::json!({ "segments": ["fmp4"], "audio": ["mp4a.40.2"] }));
    assert!(unknown.streams_audio("aac", Fmp4) && !unknown.streams_audio("opus", Fmp4));
    // One that doesn't say takes whatever it decodes.
    assert!(said(serde_json::json!({ "segments": ["fmp4"] })).streams_audio("opus", Fmp4));
    // MP3 in MPEG-TS alone.
    let mp3 = said(serde_json::json!({ "audio": ["mp3", "aac"], "fmp4_audio": ["aac"] }));
    assert!(mp3.streams_audio("mp3", Ts) && !mp3.streams_audio("mp3", Fmp4));
}

#[test]
fn a_stream_says_what_it_sends_as_it_is_named() {
    let out = playback::StreamOut {
        video: Some(playback::VideoOut {
            copied: false,
            codec: "h264".into(),
            width: Some(1920),
            height: Some(800),
            kbps: Some(11_808),
            dynamic_range: Some(transcoder_api::DynamicRange::Sdr),
            tone_mapped: true,
        }),
        audio: Some(playback::AudioOut { copied: false, codec: "eac3".into(), channels: Some(6) }),
        segments: playback::output::SegmentFormat::Fmp4,
    };
    let answer = serde_json::to_value(OutputAnswer::from(&out)).unwrap();
    assert_eq!(
        answer,
        serde_json::json!({
            "video": { "copied": false, "codec": "h264", "width": 1920, "height": 800, "kbps": 11808, "dynamic_range": "sdr", "tone_mapped": true },
            "audio": { "copied": false, "codec": "eac3", "channels": 6 },
            "segments": "fmp4",
        })
    );
}

#[test]
fn ranges_of_one_part_are_taken() {
    assert_eq!(range(b"bytes=0-499", 1000), Ranged::Part(0..500));
    assert_eq!(range(b"bytes=500-", 1000), Ranged::Part(500..1000));
    assert_eq!(range(b"bytes=-200", 1000), Ranged::Part(800..1000));
    assert_eq!(range(b"bytes=-2000", 1000), Ranged::Part(0..1000));
    assert_eq!(range(b"bytes=900-5000", 1000), Ranged::Part(900..1000), "an end past the file's is its end");
    assert_eq!(range(b"bytes=1000-", 1000), Ranged::Past);
    assert_eq!(range(b"bytes=-0", 1000), Ranged::Past);
    assert_eq!(range(b"bytes=0-", 0), Ranged::Past);
}

#[test]
fn subtitles_left_out_differ_from_none() {
    let body = |subtitles: &str| -> Option<Option<i64>> {
        let json = format!(
            r#"{{"work":"00000000-0000-0000-0000-000000000001","device":"00000000-0000-0000-0000-000000000002",
                "profile":{{}}{subtitles}}}"#
        );
        serde_json::from_str::<PlayBody>(&json).unwrap().subtitles
    };
    assert_eq!(body(""), None);
    assert_eq!(body(r#","subtitles":null"#), Some(None));
    assert_eq!(body(r#","subtitles":3"#), Some(Some(3)));
}

#[test]
fn ranges_it_cant_take_give_the_whole_file() {
    for value in ["bytes=0-1,5-9", "items=0-5", "bytes=5-1", "bytes=a-b", "bytes=-", "bytes=+1-2", "0-5"] {
        assert_eq!(range(value.as_bytes(), 1000), Ranged::Whole, "{value}");
    }
    assert_eq!(range(&[0xff, 0xfe], 1000), Ranged::Whole);
}
