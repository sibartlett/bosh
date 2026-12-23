//! Feeds as providers serve them, followed through their reloads: numbered
//! or not, renamed, repeated, replaced, or with their sound behind. The
//! provider here gives the next of the lists it was told at each request,
//! so a slow run reads the same ones.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use futures_util::StreamExt;
use url::Url;

use super::audio::read_pts;
use super::tests::client;
use super::{Place, follow};
use crate::ts::{self, fake};

/// The lists each playlist gives, one a request, the last again and again;
/// anything else asked for is a segment.
struct Provider {
    lists: Mutex<HashMap<String, VecDeque<String>>>,
    segment: fn(&str) -> Vec<u8>,
}

async fn answer(State(provider): State<Arc<Provider>>, uri: Uri) -> Result<Vec<u8>, StatusCode> {
    let mut lists = provider.lists.lock().unwrap();
    let Some(left) = lists.get_mut(uri.path().trim_start_matches('/')) else {
        let body = (provider.segment)(&uri.to_string());
        return if body.is_empty() { Err(StatusCode::NOT_FOUND) } else { Ok(body) };
    };
    let list = if left.len() > 1 { left.pop_front() } else { left.front().cloned() };
    list.map(String::into_bytes).ok_or(StatusCode::NOT_FOUND)
}

/// What a segment holds: what follows the last `_` or `=` of its address,
/// or all of its name, so one named otherwise can hold the same.
fn named(address: &str) -> Vec<u8> {
    let name = address.rsplit('/').next().unwrap();
    let name = name.split_once("?token").map_or(name, |(name, _)| name);
    name.rsplit(['_', '=']).next().unwrap().trim_end_matches(".ts").as_bytes().to_vec()
}

/// What one connection hands on of a feed whose playlist gives `lists` in
/// turn, the last of which ends it.
async fn handed_on(lists: Vec<String>, place: &Place) -> Vec<String> {
    let mut lists = VecDeque::from(lists);
    let last = lists.back_mut().unwrap();
    last.push_str("#EXT-X-ENDLIST\n");
    let first = lists.pop_front().unwrap();
    let chunks = read(first, HashMap::from([("live.m3u8".to_owned(), lists)]), named, place).await;
    chunks.into_iter().map(|chunk| String::from_utf8(chunk).unwrap()).filter(|chunk| !chunk.is_empty()).collect()
}

/// What a feed's first connection hands on.
async fn played(lists: Vec<String>) -> Vec<String> {
    handed_on(lists, &Place::default()).await
}

async fn read(
    first: String,
    lists: HashMap<String, VecDeque<String>>,
    segment: fn(&str) -> Vec<u8>,
    place: &Place,
) -> Vec<Vec<u8>> {
    let provider = Arc::new(Provider { lists: Mutex::new(lists), segment });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url: Url = format!("http://{}/live.m3u8", listener.local_addr().unwrap()).parse().unwrap();
    let app = Router::new().fallback(answer).with_state(provider);
    tokio::spawn(async move { axum::serve(listener, app).await });
    follow(client(), url, first, place).map(|chunk| chunk.unwrap().to_vec()).collect().await
}

/// A playlist whose first segment is numbered `number`, if it says.
fn list<S: AsRef<str>>(number: Option<u64>, segments: impl IntoIterator<Item = S>) -> String {
    let number = number.map_or(String::new(), |n| format!("#EXT-X-MEDIA-SEQUENCE:{n}\n"));
    let segments: String = segments.into_iter().map(|s| format!("#EXTINF:1,\n{}\n", s.as_ref())).collect();
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n{number}{segments}")
}

/// Windows of a feed's segments, named by `name` from the reload and the
/// segment's own number, each playlist numbered `number`.
fn windows(number: Option<u64>, shown: &[std::ops::Range<u64>], name: impl Fn(usize, u64) -> String) -> Vec<String> {
    shown.iter().enumerate().map(|(at, shown)| list(number, shown.clone().map(|n| name(at, n)))).collect()
}

fn numbers(range: std::ops::Range<u64>) -> Vec<String> {
    range.map(|n| n.to_string()).collect()
}

/// The windows of a feed that moves on by one, by more, or not at all
/// between two reloads.
const MOVES: [std::ops::Range<u64>; 5] = [0..5, 1..6, 1..6, 4..9, 5..10];

#[tokio::test]
async fn a_feed_that_doesnt_number_its_segments_plays_on() {
    let plain = |_, n| format!("{n}.ts");
    let (unnumbered, unmoved, query, folder, only_query) = tokio::join!(
        played(windows(None, &MOVES, plain)),
        played(windows(Some(7), &MOVES, plain)),
        // A new token at every reload.
        played(windows(None, &MOVES, |at, n| format!("{n}.ts?token={at}-{n}"))),
        played(windows(None, &MOVES, |at, n| format!("/{at}/{n}.ts"))),
        // Told apart by the query alone.
        played(windows(None, &MOVES, |_, n| format!("segment.ts?n={n}"))),
    );
    for got in [unnumbered, unmoved, query, folder, only_query] {
        assert_eq!(got, numbers(2..10));
    }
}

#[tokio::test]
async fn a_window_replaced_whole_is_read_as_new() {
    let plain = |_, n| format!("{n}.ts");
    let (window, one, one_by_query) = tokio::join!(
        played(windows(None, &[0..5, 0..5, 1..6, 2..7, 7..12, 12..18], plain)),
        played(windows(None, &[0..1, 0..1, 1..2, 2..3], plain)),
        played(windows(None, &[0..1, 0..1, 1..2, 1..2, 2..3], |_, n| format!("live.ts?n={n}"))),
    );
    // One segment of it is an ad that came before: those after are read on.
    let ad = [["ad", "1", "2"], ["ad", "1", "2"], ["3", "ad", "4"], ["3", "ad", "4"], ["5", "6", "7"]];
    let ad = ad.map(|shown| list(None, shown.map(|s| format!("{s}.ts"))));
    assert_eq!(played(ad.into()).await, ["ad", "1", "2", "3", "4", "5", "6", "7"]);
    assert_eq!(window, numbers(2..18));
    assert_eq!(one, numbers(0..3));
    assert_eq!(one_by_query, numbers(0..3));
}

#[tokio::test]
async fn an_address_listed_twice_on_purpose_plays_twice() {
    let lists = |number: Option<u64>| {
        [["ad", "ad", "1"], ["ad", "1", "2"], ["1", "2", "ad"], ["2", "ad", "ad"], ["ad", "ad", "3"]]
            .iter()
            .zip(0..)
            .map(|(shown, at)| list(number.map(|n| n + at), shown.map(|s| format!("{s}.ts"))))
            .collect::<Vec<_>>()
    };
    let (unnumbered, numbered) = tokio::join!(played(lists(None)), played(lists(Some(40))));
    for got in [unnumbered, numbered] {
        assert_eq!(got, ["ad", "ad", "1", "2", "ad", "ad", "3"]);
    }
}

#[tokio::test]
async fn segments_named_anew_at_every_reload_arent_new_ones() {
    // The names say nothing, and what's listed only grows: the numbers hold.
    let anew = |at, n| format!("s{at}_{n}.ts");
    let grows = [0..3, 0..3, 0..4, 0..4, 0..6];
    let (unnumbered, numbered) =
        tokio::join!(played(windows(None, &grows, anew)), played(windows(Some(0), &grows, anew)),);
    assert_eq!(unnumbered, numbers(0..6));
    assert_eq!(numbered, numbers(0..6));
}

#[tokio::test]
async fn segments_made_anew_at_every_request_dont_go_round_for_ever() {
    // Neither their addresses nor what they hold tell.
    let anew = |at, n| format!("s{at}_{at}x{n}.ts");
    assert_eq!(played(windows(None, &[0..3, 0..3, 0..3, 0..3], anew)).await.len(), 3);
}

#[tokio::test]
async fn a_feed_whose_addresses_never_held_goes_on_once_they_do() {
    // The first reload has none of the first read's.
    let got = played(windows(None, &[0..3, 3..6, 4..7, 5..8], |_, n| format!("{n}.ts"))).await;
    assert_eq!(got, ["0", "1", "2", "6", "7"]);
}

#[tokio::test]
async fn numbers_that_move_are_followed_whatever_the_names() {
    let numbered = |shown: &[std::ops::Range<u64>], name: fn(usize, u64) -> String| {
        shown.iter().enumerate().map(|(at, s)| list(Some(s.start), s.clone().map(|n| name(at, n)))).collect::<Vec<_>>()
    };
    let (anew, pool, behind, again) = tokio::join!(
        played(numbered(&MOVES, |at, n| format!("s{at}_{n}.ts"))),
        // Three names in turn, a window of three.
        played(numbered(&[0..3, 1..4, 3..6, 3..6, 5..8], |_, n| format!("{}.ts", n % 3))),
        // Two servers, one a segment behind the other.
        played(numbered(&[1..6, 0..5, 2..7, 1..6, 3..8], |_, n| format!("{n}.ts"))),
        // Numbered from the start again: the next connection's to join.
        played(numbered(&[90..95, 0..5, 1..6], |_, n| format!("{n}.ts"))),
    );
    assert_eq!(anew, numbers(2..10));
    assert_eq!(pool, ["0", "1", "2", "0", "1", "2", "0", "1"]);
    assert_eq!(behind, numbers(3..8));
    assert_eq!(again, numbers(92..95));
}

#[tokio::test]
async fn a_number_that_moves_late_repeats_nothing() {
    // The window moves before its number does.
    let lists = [(0, 0..5), (0, 1..6), (2, 2..7), (2, 3..8), (4, 4..9)]
        .map(|(number, shown)| list(Some(number), shown.map(|n| format!("{n}.ts"))));
    assert_eq!(played(lists.into()).await, numbers(2..9));
}

#[tokio::test]
async fn a_server_behind_the_last_brings_nothing_again() {
    let shown = [1..6, 0..5, 1..6, 0..5, 2..7];
    let got = played(windows(None, &shown, |_, n| format!("{n}.ts"))).await;
    assert_eq!(got, numbers(3..7));
}

#[tokio::test]
async fn a_feed_unnumbered_plays_on_past_a_discontinuity() {
    let lists = [["a7", "a8", "a9"], ["a8", "a9", "b0"], ["a9", "b0", "b1"], ["b0", "b1", "b2"]].map(|shown| {
        list(None, shown.map(|s| format!("{s}.ts"))).replace("#EXTINF:1,\nb0", "#EXT-X-DISCONTINUITY\n#EXTINF:1,\nb0")
    });
    assert_eq!(played(lists.into()).await, ["a7", "a8", "a9", "b0", "b1", "b2"]);
}

#[tokio::test]
async fn a_stuck_feed_joined_again_sends_nothing_again() {
    // Whatever it numbers and names its segments, connection by connection.
    let feeds: [fn(u64) -> String; 4] = [
        |_| list(None, ["0.ts", "1.ts", "2.ts"]),
        |connection| list(Some(connection * 100), ["0.ts", "1.ts", "2.ts"]),
        |connection| list(None, (0..3).map(|n| format!("c{connection}_{n}.ts"))),
        |connection| list(Some(connection * 100), (0..3).map(|n| format!("c{connection}_{n}.ts"))),
    ];
    for feed in feeds {
        let place = Place::default();
        assert_eq!(handed_on(vec![feed(1)], &place).await, numbers(0..3));
        for connection in 2..5 {
            assert!(handed_on(vec![feed(connection)], &place).await.is_empty());
        }
        assert_eq!(place.came(), 3);
    }
}

#[tokio::test]
async fn a_feed_unnumbered_goes_on_at_the_next_connection() {
    async fn feed(number: Option<u64>) {
        let plain = |_, n| format!("{n}.ts");
        let place = Place::default();
        assert_eq!(handed_on(windows(number, &[0..5, 1..6, 2..7], plain), &place).await, numbers(2..7));
        // It stands still, then has moved on.
        assert!(handed_on(windows(number, &[2..7, 2..7], plain), &place).await.is_empty());
        assert_eq!(handed_on(windows(number, &[6..11, 7..12], plain), &place).await, numbers(7..12));
        assert_eq!(place.came(), 10);
    }
    tokio::join!(feed(None), feed(Some(0)));
}

/// Ninety thousand to the second, as timestamps count.
const SECOND: u64 = 90_000;

fn pes(id: u8, pts: u64) -> Vec<u8> {
    let bits = |shift: u32, mask: u64| u8::try_from((pts >> shift) & mask).unwrap();
    let stamp =
        [0x21 | bits(30, 7) << 1, bits(22, 0xff), bits(15, 0x7f) << 1 | 1, bits(7, 0xff), bits(0, 0x7f) << 1 | 1];
    [&[0, 0, 1, id, 0, 0, 0x80, 0x80, 5][..], &stamp].concat()
}

fn tables(kind: u8) -> Vec<u8> {
    let [high, low] = fake::VIDEO_PID.to_be_bytes();
    let pid = 0xe0 | high;
    let section = [0, 2, 0xb0, 18, 0, 1, 0xc1, 0, 0, pid, low, 0xf0, 0, kind, pid, low, 0xf0, 0, 0, 0, 0, 0];
    [fake::pat(), fake::packet(fake::PMT_PID, true, None, &section)].concat()
}

/// Second `n` of a feed whose sound is apart: a picture `v<n>`, packed
/// audio `a<n>` (`l<n>` a little late), or audio in MPEG-TS `t<n>`.
fn second(address: &str) -> Vec<u8> {
    let name = address.rsplit('/').next().unwrap();
    if name == "missing" {
        return Vec::new();
    }
    let name = name.strip_prefix("agai").unwrap_or(name);
    let at = name[1..].parse::<u64>().unwrap() * SECOND;
    let at = if name.starts_with('l') { at + SECOND / 50 } else { at };
    match &name[..1] {
        "v" => [tables(0x1b), fake::packet(fake::VIDEO_PID, true, Some(0x40), &pes(0xe0, at)), fake::frame()].concat(),
        "t" => [tables(0x03), fake::packet(fake::VIDEO_PID, true, None, &pes(0xc0, at))].concat(),
        _ => {
            let owner = b"com.apple.streaming.transportStreamTimestamp\0";
            let size = u8::try_from(owner.len() + 8).unwrap();
            let tag = [&b"ID3\x04\0\0\0\0\0"[..], &[size + 10], b"PRIV", &[0, 0, 0, size, 0, 0], owner].concat();
            let frame = [0xff, 0xf1, 0x4c, 0x80, 1, 0x1f, 0xfc, 0];
            [tag, at.to_be_bytes().to_vec(), frame.to_vec()].concat()
        }
    }
}

const MASTER: &str = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"a\",URI=\"sound.m3u8\"\n\
                      #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\npicture.m3u8\n";

/// The seconds there is sound of in what's handed on.
fn seconds(chunk: &[u8]) -> Vec<u64> {
    let packets = chunk.as_chunks::<{ ts::PACKET }>().0.iter();
    packets
        .filter(|p| ![0, fake::PMT_PID, fake::VIDEO_PID].contains(&ts::packet_pid(*p)))
        .filter_map(|p| ts::payload(p).filter(|pes| pes.starts_with(&[0, 0, 1, 0xc0])))
        .map(|pes| read_pts(&pes[9..]) / SECOND)
        .collect()
}

/// The seconds of sound in a feed whose sound is apart, and the seconds of
/// it in the first segment of the picture: joined at second 3, while the
/// sound's playlist gives `sound` in turn.
async fn heard(sound: Vec<String>) -> (Vec<u64>, Vec<u64>) {
    heard_from(sound, 100, &Place::default()).await
}

/// The same, the picture's segments numbered from `number`, on a connection
/// that goes on from `place`.
async fn heard_from(sound: Vec<String>, number: u64, place: &Place) -> (Vec<u64>, Vec<u64>) {
    let picture = |shown: std::ops::Range<u64>| list(Some(number + shown.start), shown.map(|n| format!("v{n}")));
    let lists = HashMap::from([
        ("picture.m3u8".to_owned(), [picture(0..6), picture(0..6), picture(1..7) + "#EXT-X-ENDLIST\n"].into()),
        ("sound.m3u8".to_owned(), sound.into()),
    ]);
    let chunks = read(MASTER.to_owned(), lists, second, place).await;
    // The first with anything in it: one that came before is empty.
    let first = chunks.iter().find(|chunk| !chunk.is_empty());
    (chunks.iter().flat_map(|c| seconds(c)).collect(), first.map(|c| seconds(c)).unwrap_or_default())
}

#[tokio::test]
async fn sound_listed_behind_the_picture_starts_with_it() {
    // It has got to second 1 when the picture is joined at second 3.
    let behind = |number: u64, kind: &str| {
        [0..2, 0..2, 0..3, 0..4, 1..7]
            .map(|shown| list(Some(number + shown.start), shown.map(|n| format!("{kind}{n}"))))
            .to_vec()
    };
    // Numbered as the picture is, and otherwise.
    let (alike, otherwise, in_ts, late) = tokio::join!(
        heard(behind(100, "a")),
        heard(behind(900, "a")),
        heard(behind(100, "t")),
        // Each ends a little after the picture's next starts.
        heard(behind(100, "l")),
    );
    for (all, first) in [alike, otherwise, in_ts, late] {
        assert_eq!(first, [3]);
        assert_eq!(all, [3, 4, 5, 6]);
    }
}

#[tokio::test]
async fn sound_that_doesnt_number_its_segments_plays_on() {
    let sound = |shown: [std::ops::Range<u64>; 3]| windows(None, &shown, |_, n| format!("a{n}")).to_vec();
    // Its playlist moves on, and has none of what it had.
    let (moved, replaced) = tokio::join!(heard(sound([0..6, 0..6, 1..7])), heard(sound([1..4, 1..4, 4..7])));
    for (all, first) in [moved, replaced] {
        assert_eq!(first, [3]);
        assert_eq!(all, [3, 4, 5, 6]);
    }
}

#[tokio::test]
async fn sound_read_with_a_picture_that_came_before_is_read_again() {
    // Seconds 2 to 4 came; then the same feed under other numbers, 3 and 4
    // sent again. The sound's segments hold two seconds each.
    let place = Place::default();
    let first = list(Some(100), (0..5).map(|n| format!("v{n}"))) + "#EXT-X-ENDLIST\n";
    read(first, HashMap::new(), second, &place).await;
    let sound = list(Some(0), ["a0", "a2", "a4"]).replace("#EXTINF:1,", "#EXTINF:2,");
    let (_, first) = heard_from(vec![sound], 500, &place).await;
    assert_eq!(first, [4], "what covers second 5");
}

#[tokio::test]
async fn sound_not_readable_yet_is_waited_for() {
    // Its address answers 404, until the playlist gives another. Asked for
    // again and again at once, the sound would be let be.
    let sound = |third: &str| list(Some(100), ["a0", "a1", "a2", third, "a4", "a5", "a6"]);
    assert_eq!(heard(vec![sound("missing"), sound("a3")]).await.1, [3]);
}

#[tokio::test]
async fn sound_listed_again_under_other_addresses_doesnt_hold_back_whats_new() {
    // Seconds 3 to 5 came with the picture's. Its playlist is replaced by
    // one that lists 4 and 5 again, named otherwise, then 6.
    let sound = vec![
        list(None, (0..6).map(|n| format!("a{n}"))),
        list(None, (0..6).map(|n| format!("a{n}"))),
        list(None, ["again4", "again5", "a6"]),
    ];
    assert_eq!(heard(sound).await, (vec![3, 4, 5, 6], vec![3]));
}

#[tokio::test]
async fn sound_too_far_behind_to_wait_for_is_there_from_the_start() {
    // The transcoder decides from the first segment whether there's sound.
    let (_, first) = heard(vec![list(Some(100), ["a0", "a1"])]).await;
    assert_eq!(first, [1], "the nearest there is");
}
