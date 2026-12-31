//! Feeds in fragmented MP4, followed as those in MPEG-TS are: what's handed
//! on, and what's asked of the provider for it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use bytes::Bytes;
use futures_util::StreamExt;

use super::feed_tests::serve;
use super::fmp4::Remux;
use super::fmp4::tests::{aac_alone, clocks, fragment, h264_aac, h264_alone, shown};
use super::tests::by_a_still_clock;
use super::{ENCRYPTED, Place, follow_with};
use crate::{LiveError, ts};

const PICTURE: u16 = 0x100;
const SOUND: u16 = 0x101;

/// A provider's files, by name, and what's asked for, in order.
struct Provider {
    files: HashMap<&'static str, Vec<u8>>,
    /// It gives the bytes asked for: else the whole file, from its start.
    parts: bool,
    asked: Mutex<Vec<String>>,
}

async fn answer(State(provider): State<Arc<Provider>>, uri: Uri, headers: HeaderMap) -> (StatusCode, Vec<u8>) {
    let name = uri.path().trim_start_matches('/');
    provider.asked.lock().unwrap().push(name.to_owned());
    let Some(file) = provider.files.get(name) else { return (StatusCode::NOT_FOUND, Vec::new()) };
    let part = headers.get("range").and_then(|r| r.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'));
    match part.filter(|_| provider.parts) {
        Some((from, to)) => {
            let (from, to) = (from.parse::<usize>().unwrap(), to.parse::<usize>().unwrap() + 1);
            (StatusCode::PARTIAL_CONTENT, file[from.min(file.len())..to.min(file.len())].to_vec())
        }
        None => (StatusCode::OK, file.clone()),
    }
}

/// What one connection hands on of a feed, why it broke, and what it asked
/// for beside playlists, sorted.
struct Read {
    chunks: Vec<Bytes>,
    broke: Option<String>,
    asked: Vec<String>,
}

impl Read {
    /// When each picture and sound frame is shown, in seconds.
    fn shown(&self) -> Vec<(u16, u64)> {
        shown(&self.chunks.concat()).into_iter().map(|(pid, at)| (pid, at / 90_000)).collect()
    }
}

/// Reads a feed whose playlist is `live.m3u8` of the `files`.
async fn read(files: Vec<(&'static str, Vec<u8>)>, parts: bool, place: &Place) -> Read {
    let first = String::from_utf8(files.iter().find(|(name, _)| *name == "live.m3u8").unwrap().1.clone()).unwrap();
    let provider = Arc::new(Provider { files: files.into_iter().collect(), parts, asked: Mutex::default() });
    let url = serve(answer, provider.clone()).await;
    let came: Vec<_> = follow_with(by_a_still_clock().1, url, first, place).collect().await;
    let broke = came.iter().find_map(|item| match item {
        Err(LiveError::Unavailable(why)) => Some(why.clone()),
        Err(other) => panic!("{other}"),
        Ok(_) => None,
    });
    let mut asked = provider.asked.lock().unwrap().clone();
    asked.retain(|name| !name.ends_with(".m3u8"));
    asked.sort();
    Read { chunks: came.into_iter().flatten().filter(|chunk| !chunk.is_empty()).collect(), broke, asked }
}

/// Second `at` of a picture (track 1) and its sound (track 2), of those `has`
/// names.
fn m4s(at: u64, has: &[u32]) -> Vec<u8> {
    let picture = [(1000, 0x0200_0000, 0, &[0, 0, 0, 2, 0x65, 0][..])];
    let sound = [(48_000, 0, 0, &[1, 2, 3][..])];
    let tracks = [(1, at * 1000, &picture[..]), (2, at * 48_000, &sound[..])];
    fragment(&tracks.into_iter().filter(|track| has.contains(&track.0)).collect::<Vec<_>>())
}

/// A playlist, `lines` of which are segments of a second or tags.
fn list(lines: &[&str]) -> Vec<u8> {
    let lines: String = lines
        .iter()
        .map(|line| if line.starts_with('#') { format!("{line}\n") } else { format!("#EXTINF:1,\n{line}\n") })
        .collect();
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n{lines}#EXT-X-ENDLIST\n").into_bytes()
}

const A: &str = "#EXT-X-MAP:URI=\"a.mp4\"";

#[tokio::test]
async fn a_feed_in_fragmented_mp4_is_handed_on_as_mpeg_ts() {
    // Of four segments the last three are read: the second of one
    // initialization section, one of the same address after a discontinuity,
    // and one of another.
    let playlist = list(&[A, "0.m4s", "1.m4s", "#EXT-X-DISCONTINUITY", "2.m4s", "#EXT-X-MAP:URI=\"b.mp4\"", "3.m4s"]);
    let files = vec![
        ("live.m3u8", playlist),
        ("a.mp4", h264_aac()),
        ("b.mp4", h264_alone()),
        ("1.m4s", m4s(1, &[1, 2])),
        ("2.m4s", m4s(2, &[1, 2])),
        ("3.m4s", m4s(3, &[1])),
    ];
    let place = Place::default();
    let got = read(files, true, &place).await;
    assert_eq!(got.broke, None);
    assert_eq!(got.shown(), [(PICTURE, 1), (SOUND, 1), (PICTURE, 2), (SOUND, 2), (PICTURE, 3)]);
    assert_eq!(got.asked, ["1.m4s", "2.m4s", "3.m4s", "a.mp4", "a.mp4", "b.mp4"]);
    assert_eq!(place.came(), 3);
}

#[tokio::test]
async fn segments_that_are_parts_of_a_file_are_read_by_their_bytes() {
    let (init, segments) = (h264_aac(), [m4s(1, &[1, 2]), m4s(2, &[1, 2])]);
    let (a, b) = (init.len(), segments[0].len());
    let all = [&init[..], &segments.concat()].concat();
    let playlist = list(&[
        &format!("#EXT-X-MAP:URI=\"all\",BYTERANGE=\"{a}@0\""),
        &format!("#EXT-X-BYTERANGE:{b}@{a}"),
        "all",
        &format!("#EXT-X-BYTERANGE:{b}"),
        "all",
    ]);
    // A server that knows no ranges gives the whole file.
    for parts in [true, false] {
        let place = Place::default();
        let got = read(vec![("live.m3u8", playlist.clone()), ("all", all.clone())], parts, &place).await;
        assert_eq!((got.broke.as_deref(), got.asked.len()), (None, 3), "its initialization section once");
        assert_eq!(got.shown(), [(PICTURE, 1), (SOUND, 1), (PICTURE, 2), (SOUND, 2)]);
        // A connection made again tells one part from another.
        let got = read(vec![("live.m3u8", playlist.clone()), ("all", all.clone())], parts, &place).await;
        assert!(got.chunks.is_empty() && got.asked.is_empty());
        // However much larger than an initialization section it is.
        let large = [&all[..], &[0; 2 << 20]].concat();
        let got = read(vec![("live.m3u8", playlist.clone()), ("all", large)], parts, &Place::default()).await;
        assert_eq!((got.broke.as_deref(), got.shown().len()), (None, 4));
        // The file still lacks the end of what's listed: that isn't handed
        // on cut short.
        let short = all[..all.len() - 1].to_vec();
        let got = read(vec![("live.m3u8", playlist.clone()), ("all", short)], parts, &Place::default()).await;
        assert_eq!(got.shown(), [(PICTURE, 1), (SOUND, 1)]);
        assert!(got.broke.unwrap().contains("isn't all there"));
    }
}

#[tokio::test]
async fn a_feed_in_mpeg_ts_may_have_its_tables_apart() {
    let fake = |n| [ts::fake::keyframe(n), ts::fake::frame()].concat();
    let tables = [ts::fake::pat(), ts::fake::pmt()].concat();
    let files = vec![("live.m3u8", list(&[A, "0", "1"])), ("a.mp4", tables.clone()), ("0", fake(0)), ("1", fake(1))];
    let got = read(files, true, &Place::default()).await;
    assert_eq!(got.broke, None);
    assert_eq!(got.chunks, [[&tables[..], &fake(0)].concat(), [&tables[..], &fake(1)].concat()]);
}

const MASTER: &str = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\",URI=\"a.m3u8\"\n\
                      #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nv.m3u8\n";

#[tokio::test]
async fn sound_kept_apart_is_put_in_from_fragmented_mp4_and_mpeg_ts() {
    let in_ts = |init: &[u8], at, has: &[u32]| {
        let mut remux = Remux::default();
        remux.init(init).unwrap();
        remux.segment(&m4s(at, has)).unwrap()
    };
    let (picture, sound) = (h264_alone(), aac_alone());
    for (picture_in_mp4, sound_in_mp4) in [(true, true), (true, false), (false, true), (false, false)] {
        let of = |in_mp4: bool, init: &[u8], at, track| {
            if in_mp4 { m4s(at, &[track]) } else { in_ts(init, at, &[track]) }
        };
        let listed = |in_mp4: bool, init: &str, names: [&str; 2]| {
            let init = format!("#EXT-X-MAP:URI=\"{init}\"");
            list(&[if in_mp4 { &init } else { "#" }, names[0], names[1]])
        };
        let files = vec![
            ("live.m3u8", MASTER.into()),
            ("v.m3u8", listed(picture_in_mp4, "v", ["v1", "v2"])),
            ("a.m3u8", listed(sound_in_mp4, "a", ["a1", "a2"])),
            ("v", picture.clone()),
            ("a", sound.clone()),
            ("v1", of(picture_in_mp4, &picture, 1, 1)),
            ("v2", of(picture_in_mp4, &picture, 2, 1)),
            ("a1", of(sound_in_mp4, &sound, 1, 2)),
            ("a2", of(sound_in_mp4, &sound, 2, 2)),
        ];
        let got = read(files, true, &Place::default()).await;
        assert_eq!(got.broke, None);
        let mut shown = got.shown();
        shown.sort_unstable();
        let in_mp4 = format!("in MP4: the picture {picture_in_mp4}, the sound {sound_in_mp4}");
        assert_eq!(shown, [(PICTURE, 1), (PICTURE, 2), (SOUND, 1), (SOUND, 2)], "{in_mp4}");
        // The program clock is the picture's alone.
        assert_eq!(clocks(&got.chunks.concat()), [PICTURE, PICTURE], "{in_mp4}");
    }
}

#[tokio::test]
async fn sound_that_cant_be_read_leaves_the_picture_and_the_sound_after_it() {
    // A segment cut short, an initialization section that's a page, and an
    // advertisement in sound that isn't handed on.
    let opus = {
        let mut init = aac_alone();
        let at = init.windows(4).position(|w| w == b"mp4a").unwrap();
        init[at..at + 4].copy_from_slice(b"Opus");
        init
    };
    let whole = m4s(1, &[2]);
    for (init, first) in [("good", whole[..whole.len() - 1].to_vec()), ("page", whole.clone()), ("opus", whole)] {
        let first_init = format!("#EXT-X-MAP:URI=\"{init}\"");
        let good = "#EXT-X-MAP:URI=\"good\"";
        let files = vec![
            ("live.m3u8", MASTER.into()),
            ("v.m3u8", list(&["#EXT-X-MAP:URI=\"v\"", "v1", "v2", "v3"])),
            ("a.m3u8", list(&[&first_init, "a1", good, "a2", "a3"])),
            ("v", h264_alone()),
            ("good", aac_alone()),
            ("page", b"<html>try again</html>".to_vec()),
            ("opus", opus.clone()),
            ("v1", m4s(1, &[1])),
            ("v2", m4s(2, &[1])),
            ("v3", m4s(3, &[1])),
            ("a1", first),
            ("a2", m4s(2, &[2])),
            ("a3", m4s(3, &[2])),
        ];
        let got = read(files, true, &Place::default()).await;
        assert_eq!(got.broke, None, "{init}");
        let mut shown = got.shown();
        shown.sort_unstable();
        assert_eq!(shown, [(PICTURE, 1), (PICTURE, 2), (PICTURE, 3), (SOUND, 2), (SOUND, 3)], "{init}");
    }
}

#[tokio::test]
async fn a_segment_that_cant_be_read_is_said_then_passed_over() {
    let playlist = list(&[A, "0.m4s", "1.m4s", "2.m4s"]);
    let whole = |at| m4s(at, &[1, 2]);
    let files = |init: Vec<u8>| {
        let cut = whole(1)[..whole(1).len() - 1].to_vec();
        vec![("live.m3u8", playlist.clone()), ("a.mp4", init), ("0.m4s", whole(0)), ("1.m4s", cut), ("2.m4s", whole(2))]
    };
    let place = Place::default();
    let first = read(files(h264_aac()), true, &place).await;
    assert_eq!(first.shown(), [(PICTURE, 0), (SOUND, 0)]);
    assert!(first.broke.unwrap().contains("broken"));
    // The next connection's stream goes on from the first's.
    let second = read(files(h264_aac()), true, &place).await;
    assert_eq!((second.shown(), second.broke.as_deref()), (vec![(PICTURE, 2), (SOUND, 2)], None));
    let stream = [first.chunks, second.chunks].concat().concat();
    for pid in [0, PICTURE, SOUND] {
        let packets = stream.as_chunks::<{ ts::PACKET }>().0.iter().filter(|p| ts::packet_pid(*p) == pid);
        assert_eq!(packets.map(|p| p[3] & 0x0f).collect::<Vec<_>>(), [0, 1], "{pid}");
    }
}

#[tokio::test]
async fn a_feed_that_cant_be_handed_on_says_why() {
    let as_kind = |kind: &[u8; 4]| {
        let mut init = h264_aac();
        let at = init.windows(4).position(|w| w == b"avc1").unwrap();
        init[at..at + 4].copy_from_slice(kind);
        init
    };
    for (kind, expected) in [
        // Encrypted without its playlist saying so.
        (b"encv", ENCRYPTED),
        (b"av01", "the provider's video is AV1, which isn't read"),
        (b"vp09", "the provider's video is VP9, which isn't read"),
    ] {
        let files = || {
            let segments = [("0.m4s", m4s(0, &[1, 2])), ("1.m4s", m4s(1, &[1, 2]))];
            let head = [("live.m3u8", list(&[A, "0.m4s", "1.m4s"])), ("a.mp4", as_kind(kind))];
            head.into_iter().chain(segments).collect()
        };
        let place = Place::default();
        // No segment is asked for.
        for _ in 0..2 {
            let got = read(files(), true, &place).await;
            assert_eq!((got.broke.as_deref(), got.chunks.len()), (Some(expected), 0));
            assert_eq!(got.asked, ["a.mp4"]);
        }
        assert_eq!(place.came(), 0);
    }
}
