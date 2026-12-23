//! Feeds as providers serve them, followed through their reloads: numbered
//! or not, renamed, repeated, replaced, or with their sound behind. The
//! provider here gives the next of the lists it was told at each request,
//! so a slow run reads the same ones.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use context::{Context, ManualClock, Random, SeededRandom, SystemRandom};
use futures_util::StreamExt;
use integrations::Limits;
use url::Url;

use super::audio::{FAILURES, PAUSE, PTS_MASK, ROUND_BYTES, Rendition, SEGMENT_BYTES, SHORT_SEGMENTS, read_pts};
use super::numbering::Numbering;
use super::tests::{client, client_with};
use super::{Fetch, Place, Segment, follow, read_segment};
use crate::ts::{self, fake};

/// The lists each playlist gives, one a request, the last again and again;
/// anything else asked for is a segment.
struct Provider {
    lists: Mutex<HashMap<String, VecDeque<String>>>,
    segment: fn(&str) -> Vec<u8>,
    /// The segments asked for.
    asked: Mutex<Vec<String>>,
}

impl Provider {
    fn take_asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

async fn answer(State(provider): State<Arc<Provider>>, uri: Uri) -> Result<Vec<u8>, StatusCode> {
    let mut lists = provider.lists.lock().unwrap();
    let Some(left) = lists.get_mut(uri.path().trim_start_matches('/')) else {
        provider.asked.lock().unwrap().push(uri.path().trim_start_matches('/').to_owned());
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
    let url = serve(Arc::new(Provider { lists: Mutex::new(lists), segment, asked: Mutex::default() })).await;
    follow(client(), url, first, place).map(|chunk| chunk.unwrap().to_vec()).collect().await
}

/// The provider's address, once it's served.
async fn serve(provider: Arc<Provider>) -> Url {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/live.m3u8", listener.local_addr().unwrap()).parse().unwrap();
    let app = Router::new().fallback(answer).with_state(provider);
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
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
    let sound = sound_of(0, [0, 2, 4], 2);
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

/// A feed whose sound is apart, its picture's segments read one at a time on
/// a clock of its own: outages pass at once, and a slow run hears the same.
struct Apart {
    provider: Arc<Provider>,
    clock: Arc<ManualClock>,
    fetch: Fetch,
    url: Url,
    numbering: Numbering,
    sound: Option<Rendition>,
}

impl Apart {
    /// Its sound's playlist is `sound`.
    async fn new(sound: String, segment: fn(&str) -> Vec<u8>) -> Self {
        let provider = Arc::new(Provider { lists: Mutex::default(), segment, asked: Mutex::default() });
        let url = serve(provider.clone()).await;
        let clock = Arc::new(ManualClock::at_unix_secs(1_800_000_000));
        let context = Context::new(clock.clone(), Arc::new(SystemRandom));
        // The clock stands still: no request may wait for its turn.
        let limits = Limits { per_window: 10_000, ..Limits::default() };
        let http = client_with(context, limits);
        let rendition = Rendition::new(url.join("sound.m3u8").unwrap());
        let numbering = Numbering::default();
        let mut feed = Self { provider, clock, fetch: Fetch { http }, url, numbering, sound: Some(rendition) };
        feed.reload(sound).await;
        feed
    }

    /// Its sound's playlist is read again, and is now `sound`.
    async fn reload(&mut self, sound: String) {
        self.provider.lists.lock().unwrap().insert("sound.m3u8".to_owned(), [sound].into());
        super::refresh(&mut self.sound, &self.fetch).await;
    }

    /// Its sound's playlist can't be read until it's let be, and that time
    /// passes, while the picture goes on.
    async fn outage(&mut self) {
        self.provider.lists.lock().unwrap().insert("sound.m3u8".to_owned(), VecDeque::new());
        for _ in 0..FAILURES {
            super::refresh(&mut self.sound, &self.fetch).await;
        }
        assert!(!self.sound.as_ref().unwrap().active(self.fetch.now()), "it's let be");
        for at in 0..PAUSE.as_secs() {
            assert!(self.picture(1_000 + at, 1, 2).await.is_empty(), "it isn't asked for meanwhile");
            self.clock.advance(Duration::from_secs(1));
        }
    }

    /// The seconds of sound put in each second of the picture `seconds`, with
    /// `behind` listed after it, the sound's playlist read before each and
    /// then as `sound` gives it.
    async fn seconds(
        &mut self,
        seconds: std::ops::Range<u64>,
        behind: u64,
        sound: impl Fn(u64) -> String,
    ) -> Vec<Vec<u64>> {
        let mut heard = Vec::new();
        for at in seconds {
            self.reload(sound(at)).await;
            heard.push(self.picture(at, 1, behind).await);
        }
        heard
    }

    /// The seconds of sound put in the picture's segment that starts at
    /// second `at` and lasts `lasts`, numbered by it, with `behind` listed
    /// after it.
    async fn picture(&mut self, at: u64, lasts: u32, behind: u64) -> Vec<u64> {
        self.read(&Segment { sequence: at, duration: lasts.into(), uri: format!("v{at}") }, behind).await
    }

    /// The seconds of sound put in the picture's `segment`.
    async fn read(&mut self, segment: &Segment, behind: u64) -> Vec<u64> {
        let video = read_segment(&self.fetch, &self.url, segment, (behind, 0.0), &mut self.numbering, &mut self.sound);
        // Should its sound never come, the clock doesn't end the wait for it.
        let video = tokio::time::timeout(Duration::from_secs(30), video).await.expect("it waits on");
        seconds(&video.unwrap().unwrap())
    }
}

/// A playlist of sound numbered from `number`: a segment at each second
/// `starts`, of `lasts` seconds.
fn sound_of(number: u64, starts: impl IntoIterator<Item = u64>, lasts: u32) -> String {
    let segments = starts.into_iter().map(|at| format!("a{at}"));
    list(Some(number), segments).replace("#EXTINF:1,", &format!("#EXTINF:{lasts},"))
}

#[tokio::test]
async fn sound_picked_up_after_an_outage_starts_with_the_picture() {
    // Numbered otherwise than the picture, and listed two seconds behind it.
    for kind in ["a", "t"] {
        let sound = |last: u64| sound_of(900 + last, last - 5..=last, 1).replace("\na", &format!("\n{kind}"));
        let mut feed = Apart::new(sound(12), second).await;
        assert_eq!(feed.picture(10, 1, 2).await, [10]);
        feed.outage().await;
        let heard = feed.seconds(40..46, 2, sound).await;
        assert_eq!(heard, [vec![], vec![], vec![42], vec![43], vec![44], vec![45]]);
    }
}

#[tokio::test]
async fn sound_numbered_as_the_picture_misses_nothing_after_an_outage() {
    let sound = |last: u64| sound_of(last - 5, last - 5..=last, 1);
    let mut feed = Apart::new(sound(12), second).await;
    assert_eq!(feed.picture(10, 1, 2).await, [10]);
    feed.outage().await;
    assert_eq!(feed.seconds(40..44, 0, sound).await, [[40], [41], [42], [43]]);
}

#[tokio::test]
async fn sound_always_behind_the_picture_goes_on_from_its_newest_after_an_outage() {
    let sound = |last: u64| sound_of(900 + last, last - 5..=last, 1);
    let mut feed = Apart::new(sound(12), second).await;
    assert_eq!(feed.picture(10, 1, 2).await, [10]);
    feed.outage().await;
    let heard = feed.seconds(40..46, 2, |at| sound(at - 2)).await;
    // Seconds 36 to 39 are passed over for a newer one; there's none than 40.
    assert_eq!(heard, [vec![], vec![], vec![40], vec![41], vec![42], vec![43]]);
}

#[tokio::test]
async fn sound_too_slow_to_catch_up_after_an_outage_is_heard_all_the_same() {
    // Its segments are so short that a round's worth doesn't cover one of the picture's.
    let sound = |last: u64| sound_of(last - 50, last - 50..=last, 1);
    let mut feed = Apart::new(sound(200), second).await;
    assert_eq!(feed.picture(200, 20, 0).await, [200]);
    feed.outage().await;
    let mut heard = Vec::new();
    for at in (300..400).step_by(20) {
        feed.reload(sound(at + 20)).await;
        let segment = Segment { sequence: at - 30, duration: 20.0, uri: format!("v{at}") };
        heard.push(feed.read(&segment, 2).await.len());
    }
    // It's passed over for 15 s of the picture at most.
    assert_eq!(heard, [0, 12, 12, 12, 12]);
}

#[tokio::test]
async fn sound_on_another_clock_isnt_passed_over_after_an_outage() {
    // Its timestamps are an hour behind the picture's, or ahead of them.
    for (picture, sound_at) in [(3_700, 100), (100, 3_700)] {
        let sound = |on: u64| sound_of(on, sound_at + on..sound_at + on + 3, 1);
        let mut feed = Apart::new(sound(0), second).await;
        assert_eq!(feed.picture(picture, 1, 2).await, [sound_at]);
        feed.outage().await;
        for on in 40..43 {
            feed.reload(sound(on)).await;
            assert_eq!(feed.picture(picture + on, 1, 2).await, [sound_at + on]);
        }
    }
}

#[tokio::test]
async fn sound_in_longer_segments_than_the_picture_is_there_in_time() {
    // The picture's segments last 2 s, the sound's 10 s. Each is put in the
    // segment of the picture, counted from 0, that its first second is in.
    // Cut where the picture is, half way through its first segment, near its
    // end, and where timestamps wrap.
    let wrap = PTS_MASK / SECOND;
    for (from, first, expected) in [
        (10, 10, [(0, 10), (5, 20), (10, 30)].as_slice()),
        (15, 10, &[(0, 10), (2, 20), (7, 30), (12, 40)]),
        (18, 10, &[(0, 10), (1, 20), (6, 30), (11, 40)]),
        (wrap - 3, wrap - 8, &[(0, wrap - 8), (2, 1), (7, 11), (12, 21)]),
    ] {
        let mut feed = Apart::new(sound_of(900, (first..first + 60).step_by(10), 10), second).await;
        let mut heard = Vec::new();
        for (segment, at) in (0..13).zip((from..).step_by(2)) {
            // First looked for at the start of what's listed.
            heard.extend(feed.picture(at, 2, 5).await.into_iter().map(|sound| (segment, sound)));
        }
        assert_eq!(heard, expected, "from {from}");
    }
}

#[tokio::test]
async fn sound_cut_a_little_apart_from_the_picture_is_read_beside_it() {
    // At once, a few frames later, or shorter than its playlist says: a
    // segment for each of the picture's 2 s, however long it goes on.
    for (kind, lasts) in [("a", 2), ("l", 2), ("a", 3)] {
        let sound = sound_of(10, (10..40).step_by(2), lasts).replace("\na", &format!("\n{kind}"));
        let mut feed = Apart::new(sound, second).await;
        for (number, at) in (10..20).zip((10..).step_by(2)) {
            let segment = Segment { sequence: number, duration: 2.0, uri: format!("v{at}") };
            assert_eq!(feed.read(&segment, 4).await, [at], "{kind}, {lasts} s");
        }
    }
}

#[tokio::test]
async fn sound_from_a_server_far_behind_repeats_and_loses_nothing() {
    // By so many segments, for so many reads.
    for lag in [5, 7, 9, 15, 30, 70] {
        for reads in [1, 2, 3, 5, 12] {
            let sound = |last: u64| sound_of(last - 25, last - 25..=last, 1);
            let mut feed = Apart::new(sound(102), second).await;
            let shown = |at| sound(if (104..104 + reads).contains(&at) { at - lag } else { at + 2 });
            let heard = feed.seconds(100..130, 2, shown).await.concat();
            assert_eq!(heard, (100..130).collect::<Vec<_>>(), "{lag} behind for {reads}");
        }
    }
}

#[tokio::test]
async fn sound_whose_playlist_is_empty_at_first_is_waited_for() {
    let mut feed = Apart::new(list::<&str>(None, []), second).await;
    feed.provider.lists.lock().unwrap().insert("sound.m3u8".to_owned(), [sound_of(1, 1..7, 1)].into());
    assert_eq!(feed.picture(3, 1, 3).await, [3]);
}

#[tokio::test]
async fn sound_whose_playlist_is_empty_after_an_outage_isnt_made_up_for() {
    let mut feed = Apart::new(sound_of(5, 5..13, 1), second).await;
    assert_eq!(feed.picture(10, 1, 2).await, [10]);
    feed.outage().await;
    let sound = |at: u64| if at < 45 { list::<&str>(None, []) } else { sound_of(at - 5, at - 5..at + 4, 1) };
    let heard = feed.seconds(40..48, 3, sound).await;
    assert_eq!(heard, [vec![], vec![], vec![], vec![], vec![], vec![45], vec![46], vec![47]]);
}

#[tokio::test]
async fn sound_missed_in_an_outage_isnt_made_up_for() {
    // It lists more than the picture does once it's back.
    let sound = |last: u64| sound_of(900 + last, last - 9..=last, 1);
    let mut feed = Apart::new(sound(12), second).await;
    assert_eq!(feed.picture(10, 1, 2).await, [10]);
    feed.outage().await;
    let heard = feed.seconds(40..47, 5, |at| sound(if at < 42 { at + 1 } else { at + 3 })).await;
    // Three seconds went by to find it, and the next is due beside its own.
    assert_eq!(heard, [vec![], vec![], vec![], vec![43, 44, 45], vec![], vec![], vec![46]]);
}

#[tokio::test]
async fn sound_keeps_its_place_past_a_break_in_the_timestamps() {
    // Second 38 is followed by 10, the sound's a segment before the
    // picture's.
    let at = |n: u64| if n < 20 { n * 2 } else { n * 2 - 30 };
    let sound = sound_of(1, (0..40).map(|n| at(n + 2)), 2);
    let mut feed = Apart::new(sound, second).await;
    for number in 1..38 {
        let segment = Segment { sequence: number, duration: 2.0, uri: format!("v{}", at(number)) };
        assert_eq!(feed.read(&segment, 4).await, [at(number + 1)], "{number}");
    }
}

#[tokio::test]
async fn sound_in_shorter_segments_than_the_picture_starts_with_it() {
    // Of 2 s, the picture's of 6 s: as many behind the live edge, it starts
    // 12 s after the picture.
    let sound = |last: u64| sound_of(900, (0..=last).step_by(2), 2);
    let mut feed = Apart::new(sound(40), second).await;
    assert_eq!(feed.picture(24, 6, 2).await, [24, 26, 28]);
    assert_eq!(feed.picture(30, 6, 1).await, [30, 32, 34]);
    // After an outage the picture doesn't wait, so it starts with the next.
    feed.outage().await;
    let mut heard = Vec::new();
    for at in (60..84).step_by(6) {
        feed.reload(sound(at + 16)).await;
        heard.push(feed.picture(at, 6, 2).await);
    }
    assert_eq!(heard, [vec![], vec![66, 68, 70], vec![72, 74, 76], vec![78, 80, 82]]);
}

#[tokio::test]
async fn sound_that_starts_after_the_picture_is_heard_when_none_before_it_comes() {
    // Those it lists before can't be read, or aren't listed.
    let sound = |last: u64, readable: u64| {
        let missing = (0..readable).step_by(2);
        missing.fold(sound_of(900, (0..=last).step_by(2), 2), |sound, at| {
            sound.replace(&format!("\na{at}\n"), "\nmissing\n")
        })
    };
    let mut feed = Apart::new(sound(40, 36), second).await;
    assert_eq!(feed.picture(24, 6, 2).await, [36, 38, 40]);
    feed.outage().await;
    let mut heard = Vec::new();
    for at in (60..84).step_by(6) {
        feed.reload(sound(at + 16, 72)).await;
        heard.extend(feed.picture(at, 6, 2).await);
    }
    assert_eq!(heard, (72..72 + 2 * heard.len() as u64).step_by(2).collect::<Vec<_>>(), "none lost");
    assert!(heard.len() >= 6, "{heard:?}");

    let mut feed = Apart::new(sound_of(900, (34..=40).step_by(2), 2), second).await;
    assert_eq!(feed.picture(24, 6, 2).await, [34, 36, 38], "from the first there is");
}

#[tokio::test]
async fn sound_further_back_of_which_some_doesnt_come_is_heard_all_the_same() {
    // Second 26 comes the second time it's asked for, or never does.
    let sound = |missing: &str| sound_of(900, (0..=60).step_by(2), 2).replace("\na26\n", missing);
    let mut feed = Apart::new(sound("\nmissing\n"), second).await;
    assert_eq!(feed.picture(24, 6, 2).await, [24]);
    feed.reload(sound("\na26\n")).await;
    let mut heard = Vec::new();
    for at in (30..54).step_by(6) {
        heard.extend(feed.picture(at, 6, 2).await);
    }
    assert_eq!(heard, (26..54).step_by(2).collect::<Vec<_>>(), "nothing is lost");

    // One before the picture never does, gone back to as its durations are
    // half as long as it lasts.
    let sound = sound_of(900, (0..=60).step_by(2), 1).replace("\na20\n", "\nmissing\n");
    let mut feed = Apart::new(sound, second).await;
    let first = feed.picture(24, 6, 12).await;
    assert_eq!(first[..3], [36, 38, 40], "what was found first");
}

#[tokio::test]
async fn sound_in_many_short_segments_keeps_up_with_the_picture() {
    let sound = |last: u64| sound_of(900 + last / 2, (last - 60..=last).step_by(2), 2);
    let mut feed = Apart::new(sound(68), second).await;
    for at in (40..240).step_by(10) {
        feed.reload(sound(at + 28)).await;
        assert_eq!(feed.picture(at, 10, 2).await, (at..at + 10).step_by(2).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn sound_whose_durations_are_short_doesnt_run_further_and_further_ahead() {
    // Its segments last 2 s, a second longer than they say, and all are
    // listed; the picture's durations are right.
    for lasts in [2u32, 4, 6] {
        let mut feed = Apart::new(sound_of(900, (0..400).step_by(2), 1), second).await;
        let mut heard = Vec::new();
        for (sequence, at) in (0..).zip((0..180).step_by(lasts as usize)) {
            let segment = Segment { sequence, duration: lasts.into(), uri: format!("v{at}") };
            heard.extend(feed.read(&segment, 200 - sequence).await);
            let (now, last) = (at + u64::from(lasts), heard.last().unwrap() + 2);
            assert!((now..=now + 12).contains(&last), "{lasts} s: until {last} at {now}");
        }
        assert_eq!(heard, (heard[0]..).step_by(2).take(heard.len()).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn sound_whose_durations_are_as_far_off_as_the_pictures_stays_beside_it() {
    // Both last twice as long as they say.
    let mut feed = Apart::new(sound_of(0, (0..200).step_by(2), 1), second).await;
    for number in 0..80 {
        let segment = Segment { sequence: number, duration: 1.0, uri: format!("v{}", number * 2) };
        assert_eq!(feed.read(&segment, 4).await, [number * 2]);
    }
    // The same after an outage, listed a little later than the picture.
    feed.outage().await;
    for number in 100..110 {
        let sound = if number < 102 { list::<&str>(None, []) } else { sound_of(95, (190..240).step_by(2), 1) };
        feed.reload(sound).await;
        let segment = Segment { sequence: number, duration: 1.0, uri: format!("v{}", number * 2) };
        let heard = feed.read(&segment, 4).await;
        assert_eq!(heard, if number < 102 { vec![] } else { vec![number * 2] });
    }

    // Three of it to each of the picture's, which says 3 s of its 6.
    let mut feed = Apart::new(sound_of(900, (0..200).step_by(2), 1), second).await;
    for (sequence, at) in (0..30).zip((0..).step_by(6)) {
        let heard = feed.read(&Segment { sequence, duration: 3.0, uri: format!("v{at}") }, 99).await;
        assert_eq!(heard, [at, at + 2, at + 4]);
    }

    // Both last a second less than they say.
    let mut feed = Apart::new(sound_of(0, (0..200).step_by(5), 6), second).await;
    for (sequence, at) in (0..30).zip((0..).step_by(5)) {
        let heard = feed.read(&Segment { sequence, duration: 6.0, uri: format!("v{at}") }, 9).await;
        assert_eq!(heard, [at]);
    }
}

#[tokio::test]
async fn sound_on_another_clock_is_due_by_its_durations_alone() {
    // They're a second short, but an hour from the picture's timestamps.
    let mut feed = Apart::new(sound_of(900, (3_600..3_800).step_by(2), 1), second).await;
    let mut heard = Vec::new();
    for sequence in 0..20 {
        let segment = Segment { sequence, duration: 2.0, uri: format!("v{}", sequence * 2) };
        heard.push(feed.read(&segment, 60).await.len());
    }
    assert_eq!(heard, [2; 20]);
}

#[tokio::test]
async fn sound_timed_and_numbered_at_random_asks_for_no_more_than_a_rounds_worth() {
    let random = SeededRandom::new(1);
    fn pick<T: Copy>(random: &SeededRandom, from: &[T]) -> T {
        from[(random.u64() % from.len() as u64) as usize]
    }
    let edges = [0, 1, 7, 3_600, PTS_MASK / SECOND, u64::from(u32::MAX), 1 << 40];
    let second_near = || pick(&random, &edges) + random.u64() % 9;
    for _ in 0..20 {
        let mut feed = Apart::new(sound_of(0, 0..8, 1), second).await;
        assert_eq!(feed.picture(0, 1, 7).await, [0]);
        let mut sequence = 0;
        for _ in 0..12 {
            // Of any length, or none shorter than the picture's.
            let lasts = pick(&random, &[&["1e-300", "0.001", "1", "2.5", "599", "600", "NaN", "-1"][..], &["600"]]);
            let most = if lasts.len() == 1 { 4 } else { SHORT_SEGMENTS };
            let segments: String = (0..8)
                .map(|_| {
                    let lasts = pick(&random, lasts);
                    format!("#EXTINF:{lasts},\na{}\n", second_near())
                })
                .collect();
            let first = pick(&random, &[0, 5, 900, u64::MAX - 4]);
            feed.reload(format!("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:{first}\n{segments}")).await;
            sequence = pick(&random, &[sequence + 1, sequence + 9, u64::MAX - 1_000]).max(sequence);
            let duration = pick(&random, &[0.001, 1.0, 6.0, 600.0]);
            feed.provider.take_asked();
            feed.read(&Segment { sequence, duration, uri: format!("v{}", second_near()) }, random.u64() % 9).await;
            let asked = feed.provider.take_asked().len();
            assert!(asked <= 1 + most, "{asked} asked for");
        }
    }
}

/// The same feed, its sound's segments as large as they may be.
fn heavy(address: &str) -> Vec<u8> {
    let mut segment = second(address);
    if !address.contains("/v") {
        segment.resize(SEGMENT_BYTES, 0);
    }
    segment
}

#[tokio::test]
async fn the_bytes_of_sound_read_for_one_segment_of_the_picture_are_bounded() {
    let sound = |again: std::ops::Range<u64>, new: std::ops::Range<u64>| {
        list(None, again.map(|n| format!("again{n}")).chain(new.map(|n| format!("a{n}"))))
    };
    // What came before counts, whether anything new comes after it or not:
    // 8 MiB are read, then the picture goes on.
    for (again, came) in [(0..8, [vec![], vec![8, 9, 10, 11]]), (5..8, [vec![8], vec![9, 10, 11]])] {
        let mut feed = Apart::new(sound(0..0, 0..8), heavy).await;
        for at in 0..8 {
            assert_eq!(feed.picture(at, 1, 7 - at).await, [at]);
        }
        feed.reload(sound(0..0, 0..8)).await;
        for at in 8..11 {
            assert!(feed.picture(at, 1, 0).await.is_empty(), "none is listed");
        }
        feed.reload(sound(again.clone(), 8..12)).await;
        for (at, came) in (11..).zip(came) {
            feed.provider.take_asked();
            assert_eq!(feed.picture(at, 1, 0).await, came, "{again:?} at {at}");
            let asked = feed.provider.take_asked().iter().filter(|name| name.starts_with('a')).count();
            assert!(asked <= ROUND_BYTES / SEGMENT_BYTES, "{again:?} at {at}: {asked} asked for");
        }
    }
}
