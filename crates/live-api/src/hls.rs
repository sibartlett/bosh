// From Pley's apps/server/src/livetv/tuner.rs (its HLS part), Copyright (c) 2026 the Pley authors.
//! A feed the provider serves as HLS: its media playlist followed, each new
//! segment handed on as it comes, so what's tuned is one MPEG-TS stream as
//! a provider sending MPEG-TS gives it. Segments in fragmented MP4 are made
//! MPEG-TS as they're read ([`segments`], [`fmp4`]). A variant whose audio is
//! a rendition of its own has that rendition's segments put in its own, read
//! alongside them ([`audio`]).
//!
//! A connection goes on where the last one to the feed stopped ([`Place`]),
//! so nothing it handed on comes again. Playlists that don't number their
//! segments, or not as they move on, are followed by their addresses
//! ([`numbering`]).
//!
//! Every request goes through the connection's [`OutsideClient`], so its
//! reach, budget and credentials apply, and no address leaves the server.

mod audio;
#[cfg(test)]
mod feed_tests;
mod fmp4;
#[cfg(test)]
mod fmp4_feed_tests;
mod mpegts;
mod numbering;
mod segments;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use integrations::{Answer, Call, HeaderValue, OutsideClient, OutsideError, StatusCode};
use url::Url;

use crate::{ByteStream, LiveError};

use fmp4::Written;
use numbering::{Contents, Numbering};
use segments::{Init, Of, Part, Segments};

/// The pieces a segment read whole is handed on in.
const PUSH_BYTES: usize = 64 << 10;
/// The most of a playlist read.
const PLAYLIST_BYTES: usize = 2 << 20;
/// How long a provider's HLS playlist and segments may take.
const PLAYLIST_WAIT: Duration = Duration::from_secs(10);
const SEGMENT_WAIT: Duration = Duration::from_secs(20);
/// Chunks held for a reader that's behind before the follower waits.
const AHEAD: usize = 64;

/// Whether an answer is an HLS playlist: by its type, or its address.
pub fn is_playlist(content_type: &str, url: &Url) -> bool {
    content_type.to_ascii_lowercase().contains("mpegurl") || url.path().to_ascii_lowercase().ends_with(".m3u8")
}

/// The provider's requests, as the follower makes them.
pub(crate) struct Fetch {
    http: OutsideClient,
    /// What the feed's requests say they're from, where that isn't Bosh.
    user_agent: Option<HeaderValue>,
    /// The connection's clock, where a test has what's waited go by at
    /// once: [`Fetch::pause`] moves it on instead.
    #[cfg(test)]
    skips: Option<Arc<context::ManualClock>>,
}

impl Fetch {
    /// Time on the connection's clock, for deadlines.
    pub(crate) fn now(&self) -> Duration {
        self.http.context().clock().elapsed()
    }

    /// Waits before asking again.
    async fn pause(&self, wait: Duration) {
        #[cfg(test)]
        if let Some(clock) = &self.skips {
            clock.advance(wait);
            // As a wait does, it lets the reader and a stream dropped go first.
            tokio::task::yield_now().await;
            return;
        }
        tokio::time::sleep(wait).await;
    }

    /// A request for `url`, whichever host the playlist names: players send
    /// a channel's user agent with them all, and the servers of its segments
    /// may check it too.
    fn get(&self, url: &Url) -> Call {
        let mut call = Call::get(url.clone());
        if let Some(agent) = &self.user_agent {
            call.headers.insert("user-agent", agent.clone());
        }
        call
    }

    async fn text(&self, url: &Url, wait: Duration) -> Result<String, String> {
        let call = self.get(url).timeout(wait).at_most(PLAYLIST_BYTES);
        self.answer(call).await.map(|answer| as_text(answer.body))
    }

    async fn answer(&self, call: Call) -> Result<Answer, String> {
        came(self.http.send(call.interactive()).await.map_err(|err| err.to_string())?)
    }

    /// A segment, or an initialization section, of `limit` bytes at most:
    /// the file at `url`, or the `part` of it that it is.
    async fn part(&self, url: &Url, part: Option<Part>, of: Of, limit: usize) -> Result<Vec<u8>, Missed> {
        let mut call = self.get(url).at_most(limit);
        if let Some(Part { start, length }) = part {
            // All of the file may come.
            call = call.at_most(of.at_most());
            if length == 0 {
                return Err(Missed::Failed(BAD_PART.to_owned()));
            }
            if length > limit as u64 {
                return Err(Missed::Failed(fmp4::TOO_LARGE.to_owned()));
            }
            let range = format!("bytes={start}-{}", start.saturating_add(length) - 1);
            call.headers.insert("range", HeaderValue::try_from(range).map_err(|err| Missed::Failed(err.to_string()))?);
        }
        let answer = match of {
            Of::Picture => self.answer(call.timeout(SEGMENT_WAIT)).await.map_err(Missed::Failed)?,
            Of::Sound { within } => self.sound(call, within).await?,
        };
        match part {
            Some(part) => cut(answer, part).map_err(Missed::Failed),
            None => Ok(answer.body),
        }
    }

    /// Sound, which the picture may be waiting for: all of it within `wait`,
    /// a quarter of which is kept from the wait for the connection's turn.
    async fn sound(&self, call: Call, wait: Duration) -> Result<Answer, Missed> {
        let call = call.interactive().waiting_at_most(wait * 3 / 4).timeout(wait);
        match tokio::time::timeout(wait, self.http.send(call)).await {
            Ok(Ok(answer)) => came(answer).map_err(Missed::Failed),
            Ok(Err(OutsideError::Busy)) => Err(Missed::NoTurn),
            Ok(Err(err)) => Err(Missed::Failed(err.to_string())),
            Err(_) => Err(Missed::Failed("the provider didn't answer in time".to_owned())),
        }
    }

    async fn sound_playlist(&self, url: &Url, wait: Duration) -> Result<String, Missed> {
        let call = self.get(url).at_most(PLAYLIST_BYTES);
        self.sound(call, wait).await.map(|answer| as_text(answer.body))
    }
}

/// The bytes `part` of a file, of the answer to a request for them.
fn cut(answer: Answer, part: Part) -> Result<Vec<u8>, String> {
    let mut data = answer.body;
    if answer.status != StatusCode::PARTIAL_CONTENT {
        // A server that knows no ranges gives the file from its start.
        let start = usize::try_from(part.start).unwrap_or(usize::MAX).min(data.len());
        data.drain(..start);
    }
    data.truncate(usize::try_from(part.length).unwrap_or(usize::MAX));
    // What's kept of the file is no larger than the part.
    data.shrink_to_fit();
    // Fewer: a file still being written.
    if data.len() as u64 == part.length { Ok(data) } else { Err("the provider's segment isn't all there".to_owned()) }
}

fn came(answer: Answer) -> Result<Answer, String> {
    if answer.status.is_success() {
        Ok(answer)
    } else {
        Err(match answer.status.as_u16() {
            404 => NOT_THERE.to_owned(),
            status => format!("the provider answered {status}"),
        })
    }
}

fn as_text(body: Vec<u8>) -> String {
    String::from_utf8_lossy(&body).into_owned()
}

/// Why sound didn't come.
enum Missed {
    /// It wasn't asked for: the connection may send nothing for longer than
    /// the sound may take, as when the provider said to slow down.
    NoTurn,
    Failed(String),
}

impl Missed {
    fn why(self) -> String {
        match self {
            Self::NoTurn => "the provider's connection had no turn for it".to_owned(),
            Self::Failed(why) => why,
        }
    }
}

/// How far a feed served as HLS was read: kept by whoever tunes it from one
/// connection to the next, so what came isn't handed on again. A new one
/// joins a few segments behind the live edge. A feed served otherwise
/// leaves it as it is.
#[derive(Clone, Default)]
pub struct Place(Arc<Mutex<At>>);

impl std::fmt::Debug for Place {
    // Without the playlist, whose addresses may hold credentials.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Place").field("came", &self.came()).finish_non_exhaustive()
    }
}

#[derive(Clone, Default)]
struct At {
    /// The next segment to ask for.
    next: Option<u64>,
    /// The playlist as it was last read, by whose numbers `next` is.
    playlist: Option<Arc<MediaPlaylist>>,
    /// It was asked for already, and hasn't come: once one after it does,
    /// it's passed over, as the provider may never have it.
    missing: bool,
    /// [`Place::came`].
    came: u64,
    /// What the last that came held.
    contents: Contents,
    /// How far the MPEG-TS made of them has got.
    written: Written,
}

impl Place {
    /// How many segments came so far, but for those that may have come
    /// before, when a playlist was joined again. 0 for a feed not served as
    /// HLS.
    pub fn came(&self) -> u64 {
        self.lock().came
    }

    fn lock(&self) -> MutexGuard<'_, At> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the follower sends its reader. The place comes in turn with the
/// bytes, and is kept as the reader gets to it: a stream dropped with
/// segments still unread hasn't gone past them.
enum Sent {
    Bytes(Bytes),
    At(At),
}

type Sender = tokio::sync::mpsc::Sender<Result<Sent, LiveError>>;

/// The playlist `text`, read from `url`, followed from `place` as one
/// MPEG-TS stream until the provider ends it or fails, or the stream is
/// dropped. Its requests are from `user_agent`, where the feed asks for one.
pub fn follow(
    http: OutsideClient,
    user_agent: Option<HeaderValue>,
    url: Url,
    text: String,
    place: &Place,
) -> ByteStream {
    let fetch = Fetch {
        http,
        user_agent,
        #[cfg(test)]
        skips: None,
    };
    follow_with(fetch, url, text, place)
}

fn follow_with(fetch: Fetch, url: Url, text: String, place: &Place) -> ByteStream {
    let (tx, rx) = tokio::sync::mpsc::channel(AHEAD);
    let from = place.lock().clone();
    tokio::spawn(async move {
        // A stream dropped ends its requests with it.
        let sent = tokio::select! {
            sent = pull(&fetch, url, text, from, &tx) => sent,
            () = tx.closed() => return,
        };
        if let Err(why) = sent {
            let _ = tx.send(Err(LiveError::Unavailable(why))).await;
        }
    });
    let place = place.clone();
    futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) })
        .filter_map(move |item| {
            std::future::ready(match item {
                Ok(Sent::Bytes(bytes)) => Some(Ok(bytes)),
                Ok(Sent::At(at)) => {
                    *place.lock() = at;
                    None
                }
                Err(err) => Some(Err(err)),
            })
        })
        .boxed()
}

/// Refreshes of a playlist that came back empty, in a row, before the
/// follower gives up.
const EMPTY_AT_MOST: u32 = 5;

/// Segments past a playlist's last that it's taken to have soon.
const SOON: u64 = 3;

/// The reader went: the follower stops.
const GONE: &str = "the reader went";

/// An answer that says there's nothing there.
const NOT_THERE: &str = "the provider answered 404";

async fn send(tx: &Sender, item: Sent) -> Result<(), String> {
    tx.send(Ok(item)).await.map_err(|_| GONE.to_owned())
}

async fn send_whole(tx: &Sender, data: Vec<u8>) -> Result<(), String> {
    let data = Bytes::from(data);
    for at in (0..data.len()).step_by(PUSH_BYTES) {
        send(tx, Sent::Bytes(data.slice(at..data.len().min(at + PUSH_BYTES)))).await?;
    }
    Ok(())
}

async fn pull(fetch: &Fetch, mut url: Url, mut text: String, mut at: At, tx: &Sender) -> Result<(), String> {
    let mut sound = None;
    if let Some(variant) = best_variant(&text) {
        if let Some(uri) = variant.audio.and_then(|group| audio::rendition(&text, &group)) {
            sound = Some(audio::Rendition::new(url.join(&uri).map_err(|_| BAD_ADDRESS.to_owned())?));
        }
        url = url.join(&variant.uri).map_err(|_| BAD_ADDRESS.to_owned())?;
        let (got, ()) = tokio::join!(fetch.text(&url, PLAYLIST_WAIT), refresh(&mut sound, fetch));
        text = match got {
            // An encoder still starting has yet to write it.
            Err(why) if why == NOT_THERE => {
                let _ = tx.send(Err(LiveError::NotYet)).await;
                return Ok(());
            }
            got => got?,
        };
    }
    let mut numbering = Numbering::after(at.contents);
    let mut segments = Segments::new(url.clone(), at.written);
    let mut joined = false;
    let mut empty = 0;
    let mut wait = Duration::from_secs(1);
    // When a segment last came, and how long one lasts: an empty chunk says
    // the provider still answers, so the gap between long segments isn't
    // taken for a stall, for as long as a new one is due.
    let mut last_new = fetch.now();
    let mut target = 2.0f64;
    let alive = |last_new: Duration, target: f64| {
        fetch.now().saturating_sub(last_new) < Duration::from_secs_f64((target * 2.0).max(4.0))
    };
    loop {
        if tx.is_closed() {
            return Ok(());
        }
        let mut playlist = match media_playlist(&text) {
            Ok(playlist) => {
                empty = 0;
                playlist
            }
            // A live playlist may be empty a moment (an encoder starting
            // again): read again, a few times.
            Err(why) if why == NO_SEGMENTS && at.next.is_some() && empty < EMPTY_AT_MOST => {
                empty += 1;
                fetch.pause(wait).await;
                let (got, ()) = tokio::join!(fetch.text(&url, PLAYLIST_WAIT), refresh(&mut sound, fetch));
                text = got?;
                if alive(last_new, target) {
                    send(tx, Sent::Bytes(Bytes::new())).await?;
                }
                continue;
            }
            Err(why) => return Err(why),
        };
        match (&at.playlist, at.next) {
            (Some(before), Some(next)) if !joined => {
                if !numbering.resumes(before, &mut playlist, next) {
                    at = At { next: None, missing: false, ..at };
                }
            }
            (Some(before), _) => {
                if let Some(next) = numbering.goes_on(before, &mut playlist) {
                    at = At { next: Some(next), missing: false, ..at };
                }
            }
            (None, _) => {}
        }
        joined = true;
        let playlist = Arc::new(playlist);
        at.playlist = Some(playlist.clone());
        let last = playlist.last_sequence();
        // Join a few segments behind the live edge, as players do.
        let first = at.next.unwrap_or_else(|| last.saturating_sub(2));
        // The first that didn't come since the last that did, and the
        // seconds of picture that went with them.
        let (mut missing, mut lacked) = (None, 0.0);
        for segment in playlist.segments.iter().filter(|s| s.sequence >= first) {
            let following = segment.sequence.saturating_add(1);
            // Said before it's asked for: a connection given up on while
            // the segment hangs has asked for it too, and one asked for
            // again that hangs isn't waited for a third time.
            let again = at.missing;
            at = At { next: Some(if again { following } else { segment.sequence }), missing: true, ..at };
            send(tx, Sent::At(at.clone())).await?;
            let behind = last.saturating_sub(segment.sequence);
            match read_segment(fetch, &mut segments, segment, (behind, lacked), &mut numbering, &mut sound).await {
                Ok(video) => {
                    let (contents, written) = (numbering.contents, segments.written());
                    at = At { next: Some(following), missing: false, contents, written, ..at };
                    (missing, lacked) = (None, 0.0);
                    match video {
                        Some(video) => {
                            send_whole(tx, video).await?;
                            at.came += u64::from(numbering.is_new(segment));
                            last_new = fetch.now();
                        }
                        // Nothing to hand on, but the provider answers.
                        None => send(tx, Sent::Bytes(Bytes::new())).await?,
                    }
                    send(tx, Sent::At(at.clone())).await?;
                }
                // Asked for again on a new connection, whose playlist may
                // give it another address (one that ran out).
                Err(why) if !again => return Err(why),
                Err(why) => {
                    lacked += segment.duration;
                    missing.get_or_insert((segment.sequence, why));
                }
            }
        }
        target = playlist.target_duration;
        // None after it came either: a provider may list its newest before
        // they can be read, so it's asked for again as the playlist is, for
        // as long as a new one is due. One of which nothing ever came is
        // given up on at once.
        if let Some((sequence, why)) = missing {
            at = At { next: Some(sequence), missing: true, ..at };
            send(tx, Sent::At(at.clone())).await?;
            if playlist.ended || at.came == 0 || !alive(last_new, target) {
                return Err(why);
            }
        }
        if playlist.ended {
            return Ok(());
        }
        wait = Duration::from_secs_f64((playlist.target_duration / 2.0).clamp(1.0, 5.0));
        fetch.pause(wait).await;
        let (got, ()) = tokio::join!(fetch.text(&url, PLAYLIST_WAIT), refresh(&mut sound, fetch));
        text = got?;
        // A provider whose playlist stops moving on sends no more of them,
        // and the tuner takes it for stalled.
        if alive(last_new, target) {
            send(tx, Sent::Bytes(Bytes::new())).await?;
        }
    }
}

/// The picture's segment, and the sound of the rendition read alongside put
/// in; `None` for one that came before. The playlist has `behind` more after
/// it, and `lacked` seconds just before it didn't come.
async fn read_segment(
    fetch: &Fetch,
    segments: &mut Segments,
    segment: &Segment,
    (behind, lacked): (u64, f64),
    numbering: &mut Numbering,
    sound: &mut Option<audio::Rendition>,
) -> Result<Option<Vec<u8>>, String> {
    let video = async {
        let video = segments.fetch(fetch, segment, Of::Picture).await.map_err(Missed::why)?;
        if video.is_empty() {
            return Err("the provider's segment is empty".to_owned());
        }
        if numbering.came_before(segment, &video) {
            return Ok(None);
        }
        segments.in_ts(segment, video).await.map(Some)
    };
    let Some(rendition) = sound.as_mut().filter(|r| r.wanted()) else { return video.await };
    // The audio has about the segment's length: the picture waits for it no
    // longer.
    let started = fetch.now();
    let round = started + Duration::from_secs_f64(segment.duration.clamp(2.0, 10.0));
    let read = rendition.read_so_far();
    let timed = |video: &[u8]| {
        let starts = audio::picture_starts(video);
        audio::Timed { sequence: segment.sequence, starts, duration: segment.duration }
    };
    let seconds = lacked + segment.duration;
    let (video, mut heard) = if rendition.is_after_skip(segment) {
        let Some(video) = video.await? else { return Ok(None) };
        rendition.skip(&timed(&video), lacked);
        let by = round.max(fetch.now() + audio::AFTER_SKIP);
        let heard = rendition.take(fetch, segment, behind, seconds, by).await;
        (Some(video), heard)
    } else {
        let (video, heard) = tokio::join!(video, rendition.take(fetch, segment, behind, seconds, round));
        (video.inspect_err(|_| rendition.go_back(read))?, heard)
    };
    let Some(video) = video else {
        rendition.go_back(read);
        return Ok(None);
    };
    // The transcoder decides from the first moment whether the channel has
    // sound: the first segment waits a little for its own, unless it has
    // sound of its own.
    let picture = timed(&video);
    if rendition.is_first(&video) {
        let by = started + audio::FIRST_SOUND_WAIT;
        // Sound from before the picture is passed over, but there if no
        // other comes in time.
        let mut early = None;
        loop {
            if let Some(found) = rendition.go_further_back(&heard, picture.starts, picture.duration, read) {
                let by = by.min(fetch.now() + audio::FURTHER_BACK_WAIT);
                let further = rendition.take(fetch, segment, behind, 0.0, by).await;
                if further.is_empty() {
                    rendition.go_back(found);
                } else {
                    heard = further;
                }
            }
            let passed = rendition.line_up(&mut heard, picture);
            // There may be more listed already after what was passed over.
            let more = passed.is_some();
            early = passed.or(early);
            if !heard.is_empty() || !rendition.active(fetch.now()) || fetch.now() >= by {
                break;
            }
            if !more {
                fetch.pause(Duration::from_millis(500)).await;
                rendition.refresh(fetch, by).await;
            }
            heard = rendition.take(fetch, segment, behind, 0.0, by).await;
        }
        if heard.is_empty() {
            rendition.waited(fetch.now());
            heard.extend(early);
        }
    } else {
        // Picked up again, the sound starts with the picture too, which goes
        // on meanwhile.
        rendition.line_up_again(&mut heard, picture, read);
    }
    Ok(Some(rendition.join(&video, picture, &heard)))
}

/// Reads an audio rendition's playlist again, if there is one.
async fn refresh(sound: &mut Option<audio::Rendition>, fetch: &Fetch) {
    if let Some(rendition) = sound {
        rendition.refresh(fetch, fetch.now() + audio::PLAYLIST_WAIT).await;
    }
}

const BAD_ADDRESS: &str = "the provider's playlist names a bad address";
const BAD_PART: &str = "the provider's playlist names bytes that can't be";
const ENCRYPTED: &str = "the provider's stream is encrypted";

pub(crate) struct MediaPlaylist {
    target_duration: f64,
    segments: Vec<Segment>,
    ended: bool,
    /// Its first segment's number, if it says: else they start at 0
    /// whatever went before.
    said: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Segment {
    /// Its number: the provider's, or our own ([`numbering`]).
    sequence: u64,
    /// Its `#EXTINF`, in seconds.
    duration: f64,
    uri: String,
    /// The bytes of the file it is, when it isn't all of it.
    part: Option<Part>,
    /// The initialization section it needs (`#EXT-X-MAP`).
    init: Option<Arc<Init>>,
    /// The breaks in the stream up to it that the playlist told of
    /// (`#EXT-X-DISCONTINUITY`).
    discontinuities: u64,
}

#[cfg(test)]
impl Segment {
    /// One that's all of the file at `uri`, and lasts `duration`.
    fn of(sequence: u64, uri: &str, duration: f64) -> Self {
        Self { sequence, duration, uri: uri.to_owned(), part: None, init: None, discontinuities: 0 }
    }
}

impl MediaPlaylist {
    fn first_said(&self) -> u64 {
        self.said.unwrap_or(0)
    }

    fn first_sequence(&self) -> u64 {
        self.segments.first().map_or(0, |s| s.sequence)
    }

    fn last_sequence(&self) -> u64 {
        self.segments.last().map_or(0, |s| s.sequence)
    }

    /// Whether its segments have numbers of our own, not those it says.
    fn counted(&self) -> bool {
        !self.segments.is_empty() && self.first_sequence() != self.first_said()
    }

    fn number_from(&mut self, first: u64) {
        for (segment, at) in self.segments.iter_mut().zip(0..) {
            segment.sequence = first.saturating_add(at);
        }
    }

    /// Numbers its segments as those of `before`, which it's `by` past.
    fn move_from(&mut self, before: &Self, by: isize) {
        if by < 0 {
            // From a server a little behind: what's older than the last
            // playlist's first is long gone by.
            self.segments.drain(..by.unsigned_abs());
        }
        self.number_from(before.first_sequence().saturating_add(by.max(0).unsigned_abs() as u64));
    }

    /// Whether a new connection goes on from segment `next`: the playlist
    /// has it, or will soon (a provider's servers may be a few segments
    /// apart). Any other number is of a stream started again, or one long
    /// gone by.
    fn goes_on_from(&self, next: u64) -> bool {
        let soon = self.last_sequence().saturating_add(SOON);
        let Some(first) = self.segments.first() else { return true };
        (first.sequence..=soon).contains(&next)
    }
}

struct Variant {
    uri: String,
    /// The audio group it names (`AUDIO="…"`).
    audio: Option<String>,
}

/// How the codecs begin that aren't handed on: they come in fragmented MP4,
/// and no MPEG-TS that players read carries them. Of pictures AV1, VP8, VP9
/// and Dolby Vision without a picture for other players; of sound Opus, FLAC,
/// AC-4 and xHE-AAC. Not MP3 and DTS, which variants in MPEG-TS are in too.
const PICTURE_LEFT_OUT: [&str; 5] = ["av01", "vp09", "vp08", "dvh1", "dvhe"];
const SOUND_LEFT_OUT: [&str; 4] = ["opus", "flac", "ac-4", "mp4a.40.42"];
/// How the codecs of sound begin.
const SOUND: [&str; 7] = ["mp4a", "ac-3", "ec-3", "ac-4", "opus", "flac", "dts"];

/// How much of a variant in these codecs (`CODECS="…"`) is handed on: whether
/// its picture is, then its sound. One that doesn't say is taken to be.
fn carried(codecs: &str) -> (bool, bool) {
    let codecs = codecs.to_ascii_lowercase();
    let listed = || codecs.split(',').map(str::trim).filter(|codec| !codec.is_empty());
    let any = |of: &[&str]| listed().any(|codec| of.iter().any(|start| codec.starts_with(start)));
    let sound_alone =
        listed().next().is_some() && listed().all(|codec| SOUND.iter().any(|start| codec.starts_with(start)));
    (!sound_alone && !any(&PICTURE_LEFT_OUT), !any(&SOUND_LEFT_OUT))
}

/// The variant with the most bits of a multivariant playlist, of those whose
/// picture and sound are handed on if there are any.
fn best_variant(text: &str) -> Option<Variant> {
    let mut best: Option<((bool, bool, u64), Variant)> = None;
    let mut lines = text.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = audio::attribute(attrs, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            let (picture, sound) = carried(audio::attribute(attrs, "CODECS").unwrap_or_default());
            let rank = (picture, sound, bandwidth);
            if let Some(uri) = lines.by_ref().find(|l| !l.is_empty() && !l.starts_with('#'))
                && best.as_ref().is_none_or(|(b, _)| rank > *b)
            {
                let audio = audio::attribute(attrs, "AUDIO").map(str::to_owned);
                best = Some((rank, Variant { uri: uri.to_owned(), audio }));
            }
        }
    }
    best.map(|(_, variant)| variant)
}

pub(crate) fn media_playlist(text: &str) -> Result<MediaPlaylist, String> {
    let mut said = None;
    let mut target_duration = 6.0;
    let mut segments = Vec::new();
    let mut ended = false;
    let mut duration = None;
    let (mut init, mut part, mut discontinuities) = (None, None, 0u64);
    // The file the last segment is part of, and where it ends in it.
    let mut end: Option<(&str, u64)> = None;
    for line in text.lines().map(str::trim) {
        if let Some(n) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            said = n.parse().ok();
        } else if let Some(d) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = seconds(d).unwrap_or(6.0);
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-MAP:") {
            let uri = audio::attribute(attrs, "URI").ok_or(BAD_ADDRESS)?.to_owned();
            let part = match audio::attribute(attrs, "BYTERANGE") {
                Some(part) => Some(Part::read(part, 0).ok_or(BAD_PART)?),
                None => None,
            };
            init = Some(Arc::new(Init { uri, part }));
        } else if let Some(bytes) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            part = Some(bytes);
        } else if let Some(n) = line.strip_prefix("#EXT-X-DISCONTINUITY-SEQUENCE:") {
            discontinuities = n.parse().unwrap_or(0);
        } else if line == "#EXT-X-DISCONTINUITY" {
            discontinuities = discontinuities.saturating_add(1);
        } else if let Some(key) = line.strip_prefix("#EXT-X-KEY:") {
            if !key.contains("METHOD=NONE") {
                return Err(ENCRYPTED.into());
            }
        } else if line.starts_with("#EXT-X-ENDLIST") {
            ended = true;
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            duration = Some(info.split(',').next().and_then(seconds).unwrap_or(target_duration));
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some(duration) = duration.take()
        {
            let after = end.filter(|(uri, _)| *uri == line).map_or(0, |(_, end)| end);
            // One of bytes that can't be keeps its number, and never comes.
            let part = part.take().map(|bytes| Part::read(bytes, after).unwrap_or(Part::NONE));
            end = part.map(|part| (line, part.end()));
            let init = init.clone();
            segments.push(Segment { sequence: 0, duration, uri: line.to_owned(), part, init, discontinuities });
        }
    }
    if segments.is_empty() && !ended {
        return Err(NO_SEGMENTS.into());
    }
    let mut playlist = MediaPlaylist { target_duration, segments, ended, said };
    playlist.number_from(playlist.first_said());
    Ok(playlist)
}

/// Why a media playlist isn't read, when it has no segments (a live one
/// may be so for a moment).
pub(crate) const NO_SEGMENTS: &str = "the provider's playlist has no segments";

/// A playlist's duration: a number of seconds above 0 and no more than ten
/// minutes. Others (NaN, infinite, 0, negative) aren't taken: what they
/// would pace would never end, or never start.
fn seconds(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|d| d.is_finite() && *d > 0.0 && *d <= 600.0)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ops::Range;

    use axum::Router;
    use axum::extract::{Path, State};
    use axum::http::StatusCode;
    use axum::routing::get;
    use context::{Context, ManualClock, SystemRandom};
    use integrations::{Budget, Limits, Reach, Redactor};

    use super::*;
    use crate::fuzz::{self, Rng};

    /// A playlist of the segments numbered `shown`, 1 s each.
    fn playlist_of(shown: Range<u64>) -> String {
        let segments: String = shown.clone().map(|n| format!("#EXTINF:1,\n{n}.ts\n")).collect();
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{}\n{segments}", shown.start)
    }

    /// What a provider does with a segment that doesn't come.
    #[derive(Clone, Copy)]
    enum Lacks {
        Answers404,
        AnswersNothing,
        Hangs,
    }

    /// A provider whose segments are their own names, but for those it
    /// lacks, and the segments asked of it.
    #[derive(Clone, Default)]
    struct Provider {
        lacks: Arc<HashMap<&'static str, Lacks>>,
        asked: Arc<Mutex<Vec<String>>>,
        hanging: Arc<tokio::sync::Notify>,
    }

    impl Provider {
        async fn segment(State(provider): State<Self>, Path(name): Path<String>) -> Result<String, StatusCode> {
            provider.asked.lock().unwrap().push(name.clone());
            match provider.lacks.get(name.as_str()) {
                None => Ok(name),
                Some(Lacks::Answers404) => Err(StatusCode::NOT_FOUND),
                Some(Lacks::AnswersNothing) => Ok(String::new()),
                Some(Lacks::Hangs) => {
                    provider.hanging.notify_one();
                    std::future::pending().await
                }
            }
        }

        fn take_asked(&self) -> Vec<String> {
            std::mem::take(&mut *self.asked.lock().unwrap())
        }

        /// Its playlist's address, once it's served.
        async fn serve(&self) -> Url {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/live.m3u8", listener.local_addr().unwrap()).parse().unwrap();
            let app = Router::new().route("/{segment}", get(Self::segment)).with_state(self.clone());
            tokio::spawn(async move { axum::serve(listener, app).await });
            url
        }
    }

    fn client() -> OutsideClient {
        client_with(Context::system(), Limits::default())
    }

    fn client_with(context: Context, limits: Limits) -> OutsideClient {
        let budget = Budget::new(context.clone(), limits);
        OutsideClient::new(context, Reach::Local, budget, Redactor::default()).unwrap()
    }

    /// Requests by a clock that stands still, but for what a test and the
    /// follower's waits move it on: these take no time, and a slow run
    /// waits no longer than a quick one.
    pub(super) fn by_a_still_clock() -> (Arc<ManualClock>, Fetch) {
        let clock = Arc::new(ManualClock::at_unix_secs(1_800_000_000));
        let context = Context::new(clock.clone(), Arc::new(SystemRandom));
        // No request may wait for its turn, which wouldn't come.
        let limits = Limits { per_window: 10_000, ..Limits::default() };
        let fetch = Fetch { http: client_with(context, limits), user_agent: None, skips: Some(clock.clone()) };
        (clock, fetch)
    }

    /// What a connection hands on until it ends, and why it broke.
    async fn read(http: &OutsideClient, url: &Url, text: String, place: &Place) -> (Vec<String>, Option<LiveError>) {
        let mut stream = follow(http.clone(), None, url.clone(), text, place);
        let mut got = Vec::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(bytes) => got.push(String::from_utf8(bytes.to_vec()).unwrap()),
                Err(why) => return (got, Some(why)),
            }
        }
        (got, None)
    }

    #[tokio::test]
    async fn a_connection_hands_on_nothing_the_ones_before_did() {
        let lacks = [("2.ts", Lacks::Answers404), ("4.ts", Lacks::Answers404), ("5.ts", Lacks::AnswersNothing)];
        let provider = Provider { lacks: Arc::new(lacks.into()), ..Provider::default() };
        let (url, http, place) = (provider.serve().await, client(), Place::default());
        // What each connection finds, before the provider ends it, and the
        // segments that come of it.
        for (found, expected, broke) in [
            (9..13, vec!["10.ts", "11.ts", "12.ts"], false),
            (9..13, vec![], false),
            (11..15, vec!["13.ts", "14.ts"], false),
            // Its servers are a few segments apart: this one is behind.
            (10..14, vec![], false),
            // It has gone by what's next: from its live edge.
            (30..40, vec!["37.ts", "38.ts", "39.ts"], false),
            // It started the stream again.
            (0..2, vec!["0.ts", "1.ts"], false),
            // One it doesn't have is asked for again, then passed over with
            // those after it that don't come, once one does.
            (0..4, vec![], true),
            (0..5, vec!["3.ts"], true),
            (0..5, vec![], true),
            (0..6, vec![], true),
            (1..7, vec!["6.ts"], false),
        ] {
            let text = playlist_of(found.clone()) + "#EXT-X-ENDLIST\n";
            let (got, why) = read(&http, &url, text, &place).await;
            assert_eq!(got, expected, "{found:?}");
            assert_eq!(why.is_some(), broke, "{found:?}: {why:?}");
        }
        let asked = provider.take_asked();
        let times = |name: &str| asked.iter().filter(|a| *a == name).count();
        assert_eq!(["2.ts", "4.ts", "5.ts", "3.ts"].map(times), [2, 4, 2, 1]);
        assert_eq!(place.came(), 7, "but for the five joined with again");
    }

    #[tokio::test]
    async fn a_segment_listed_before_it_can_be_read_isnt_lost() {
        let provider = Provider { lacks: Arc::new([("3.ts", Lacks::Answers404)].into()), ..Provider::default() };
        let (url, http, place) = (provider.serve().await, client(), Place::default());
        assert_eq!(read(&http, &url, playlist_of(0..4), &place).await.0, ["1.ts", "2.ts"]);
        let ended = playlist_of(0..4) + "#EXT-X-ENDLIST\n";
        assert!(read(&http, &url, ended, &place).await.0.is_empty());
        // Now it can.
        let (url, text) = (Provider::default().serve().await, playlist_of(0..5) + "#EXT-X-ENDLIST\n");
        assert_eq!(read(&http, &url, text, &place).await.0, ["3.ts", "4.ts"]);
    }

    #[tokio::test]
    async fn a_playlist_that_doesnt_number_its_segments_goes_on_by_their_addresses() {
        let provider = Provider { lacks: Arc::new([("9.ts", Lacks::Answers404)].into()), ..Provider::default() };
        let (url, http, place) = (provider.serve().await, client(), Place::default());
        // The window moves on, its numbers don't.
        for (shown, came, broke) in [
            (0..5, 2..5, false),
            (4..9, 5..9, false),
            // One it doesn't have is passed over as another's is.
            (5..11, 0..0, true),
            (5..11, 10..11, false),
            // It has gone by what's next: from its live edge.
            (20..25, 22..25, false),
        ] {
            let text = playlist_of(shown.clone()).replace("#EXT-X-MEDIA-SEQUENCE", "#") + "#EXT-X-ENDLIST\n";
            let (got, why) = read(&http, &url, text, &place).await;
            assert_eq!(got, came.map(|n| format!("{n}.ts")).collect::<Vec<_>>(), "{shown:?}");
            assert_eq!(why.is_some(), broke, "{shown:?}: {why:?}");
        }
        assert_eq!(place.came(), 8, "but for the three joined with again");
    }

    #[tokio::test]
    async fn addresses_made_for_a_connection_arent_new_segments() {
        let (url, http, place) = (Provider::default().serve().await, client(), Place::default());
        for (session, expected) in [(1, vec!["1_102.ts", "1_103.ts", "1_104.ts"]), (2, vec![]), (3, vec![])] {
            let segments: String = (100..105).map(|n| format!("#EXTINF:1,\n{session}_{n}.ts\n")).collect();
            let text = format!("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:100\n{segments}#EXT-X-ENDLIST\n");
            assert_eq!(read(&http, &url, text, &place).await.0, expected);
        }
        assert_eq!(place.came(), 3);
    }

    #[tokio::test]
    async fn a_playlist_numbered_afresh_each_time_brings_nothing_new() {
        let (url, http, place) = (Provider::default().serve().await, client(), Place::default());
        for start in [100, 200, 300] {
            let text = playlist_of(start..start + 3) + "#EXT-X-ENDLIST\n";
            assert_eq!(read(&http, &url, text, &place).await.0.len(), 3);
        }
        assert_eq!(place.came(), 3, "they may be the same three");
    }

    #[tokio::test]
    async fn a_feed_none_of_whose_segments_come_is_given_up_on_at_once() {
        let lacks = ["0.ts", "1.ts", "2.ts"].map(|name| (name, Lacks::Answers404));
        let provider = Provider { lacks: Arc::new(lacks.into()), ..Provider::default() };
        let (url, http, place) = (provider.serve().await, client(), Place::default());
        // The playlist isn't read again to wait for them.
        for asked in [vec!["0.ts"], vec!["0.ts", "1.ts", "2.ts"], vec!["0.ts", "1.ts", "2.ts"]] {
            let (got, why) = read(&http, &url, playlist_of(0..3), &place).await;
            assert!(got.is_empty() && why.is_some(), "{got:?} {why:?}");
            assert_eq!(provider.take_asked(), asked);
        }
    }

    #[tokio::test]
    async fn a_stream_dropped_ends_its_request() {
        /// Says when the provider's answer is given up on.
        struct Dropped(Arc<tokio::sync::Notify>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.notify_one();
            }
        }
        let (asked, dropped) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
        let (told, gone) = (asked.clone(), dropped.clone());
        let hang = move || async move {
            let _dropped = Dropped(gone);
            told.notify_one();
            std::future::pending::<()>().await;
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url: Url = format!("http://{}/live.m3u8", listener.local_addr().unwrap()).parse().unwrap();
        let app = Router::new().route("/{segment}", get(hang));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let stream = follow(client(), None, url, playlist_of(0..3), &Place::default());
        asked.notified().await;
        drop(stream);
        // Well before the request would run out by itself.
        tokio::time::timeout(SEGMENT_WAIT / 2, dropped.notified()).await.expect("the request goes on");
    }

    #[tokio::test]
    async fn a_segment_that_hangs_is_passed_over_once_two_connections_were_given_up_on() {
        let lacks = [("2.ts", Lacks::Hangs), ("3.ts", Lacks::Hangs)];
        let provider = Provider { lacks: Arc::new(lacks.into()), ..Provider::default() };
        let (url, http, place) = (provider.serve().await, client(), Place::default());
        for expected in ["2.ts", "2.ts", "3.ts"] {
            let mut stream = follow(http.clone(), None, url.clone(), playlist_of(0..5), &place);
            // Read as a tuner does, until it's given up on.
            tokio::select! {
                item = stream.next() => panic!("{item:?} came"),
                () = provider.hanging.notified() => {}
            }
            assert!(tokio::time::timeout(Duration::ZERO, stream.next()).await.is_err());
            assert_eq!(provider.take_asked(), [expected]);
        }
        let (got, why) = read(&http, &url, playlist_of(0..5) + "#EXT-X-ENDLIST\n", &place).await;
        assert_eq!((got.as_slice(), why), (["4.ts".to_owned()].as_slice(), None));
    }

    #[tokio::test]
    async fn what_a_dropped_stream_left_unread_comes_again() {
        let provider = Provider::default();
        let (url, http, place) = (provider.serve().await, client(), Place::default());
        let text = || playlist_of(0..3) + "#EXT-X-ENDLIST\n";
        let mut stream = follow(http.clone(), None, url.clone(), text(), &place);
        assert_eq!(stream.next().await.unwrap().unwrap(), "0.ts");
        assert_eq!(stream.next().await.unwrap().unwrap(), "1.ts");
        drop(stream);
        // Whether the last one read was all of its segment isn't known.
        assert_eq!(read(&http, &url, text(), &place).await.0, ["1.ts", "2.ts"]);
    }

    #[test]
    fn a_connection_goes_on_only_from_a_segment_the_playlist_has_or_will_soon() {
        let goes_on = |shown: Range<u64>| {
            let playlist = media_playlist(&playlist_of(shown)).unwrap();
            (0..2_000).filter(|&next| playlist.goes_on_from(next)).collect::<Vec<_>>()
        };
        assert_eq!(goes_on(100..103), [100, 101, 102, 103, 104, 105]);
        assert_eq!(goes_on(100..700), (100..703).collect::<Vec<_>>(), "however long the playlist is");
        let empty = media_playlist("#EXTM3U\n#EXT-X-ENDLIST\n").unwrap();
        assert!(empty.goes_on_from(7), "nothing says otherwise");
    }

    #[test]
    fn the_best_variant_is_the_one_with_most_bits() {
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow.m3u8\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhigh/index.m3u8\n";
        let best = best_variant(text).unwrap();
        assert_eq!((best.uri.as_str(), best.audio), ("high/index.m3u8", None));
        assert!(best_variant("#EXTM3U\n#EXTINF:2,\na.ts\n").is_none());
        // Its audio group, its codecs' commas notwithstanding.
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=8500800,CODECS=\"avc1.64002a,mp4a.40.2\",AUDIO=\"program_audio\"\n\
                    1080p.m3u8\n";
        assert_eq!(best_variant(text).unwrap().audio.as_deref(), Some("program_audio"));
    }

    #[test]
    fn a_variant_that_can_be_handed_on_goes_before_one_with_more_bits() {
        // Each with fewer bits than the one before.
        let best = |variants: &[&str]| {
            let list = variants
                .iter()
                .zip((1..=9).rev())
                .map(|(codecs, bits)| format!("#EXT-X-STREAM-INF:BANDWIDTH={bits},CODECS=\"{codecs}\"\n{codecs}\n"));
            best_variant(&list.collect::<String>()).unwrap().uri
        };
        let (h264, hevc, aac) = ("avc1.640028,mp4a.40.2", "hvc1.1.6.L93.B0, ec-3", "mp4a.40.2");
        for left_out in ["av01.0.08M.08,mp4a.40.2", "vp09.00.10.08,mp4a.40.2", "mp4a.40.2, dvh1.05.06"] {
            assert_eq!(best(&[left_out, hevc, h264]), hevc);
            assert_eq!(best(&[left_out, aac]), left_out, "nothing else has a picture, so it's refused for that one");
        }
        assert_eq!(best(&["avc1.640028,Opus", h264, aac]), h264);
        assert_eq!(best(&["hvc1.1.6,fLaC", aac]), "hvc1.1.6,fLaC", "a picture without its sound");
        assert_eq!(best(&["mp4a.40.42", aac]), aac);
        assert_eq!(best(&["avc1.640028,mp4a.40.34", h264]), "avc1.640028,mp4a.40.34", "MPEG-TS carries MP3");
        assert_eq!(carried(""), (true, true), "one that doesn't say may be");
    }

    #[test]
    fn media_playlists_number_their_segments() {
        let text =
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:100\n#EXTINF:4.0,\na.ts\n#EXTINF:3.5,\nb.ts\n";
        let p = media_playlist(text).unwrap();
        let segment = |sequence, duration, uri| Segment::of(sequence, uri, duration);
        assert_eq!(p.segments, [segment(100, 4.0, "a.ts"), segment(101, 3.5, "b.ts")]);
        assert_eq!((p.target_duration, p.ended, p.last_sequence()), (4.0, false, 101));
        assert!(media_playlist("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\na.ts\n").is_err());
        // Durations that aren't a number of seconds above 0 are the target.
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:NaN\n#EXTINF:0,\na.ts\n#EXTINF:-3,\nb.ts\n#EXTINF:inf,\nc.ts\n";
        let p = media_playlist(text).unwrap();
        assert_eq!(p.target_duration, 6.0);
        assert!(p.segments.iter().all(|s| s.duration == 6.0));
        assert_eq!(media_playlist("#EXTM3U\n#EXT-X-TARGETDURATION:2\n").err().as_deref(), Some(NO_SEGMENTS));
    }

    #[test]
    fn media_playlists_name_initialization_sections_and_parts_of_files() {
        let text = "#EXTM3U\n#EXT-X-DISCONTINUITY-SEQUENCE:4\n#EXT-X-MAP:URI=\"a.mp4\",BYTERANGE=\"700@20\"\n\
                    #EXTINF:4,\n#EXT-X-BYTERANGE:100@720\nb.mp4\n#EXT-X-BYTERANGE:50\n#EXTINF:4,\nb.mp4\n\
                    #EXT-X-DISCONTINUITY\n#EXT-X-MAP:URI=\"c.mp4\"\n#EXTINF:4,\n1.m4s\n\
                    #EXTINF:4,\n#EXT-X-BYTERANGE:9\n2.m4s\n";
        let part = |start, length| Some(Part { start, length });
        let segments = media_playlist(text).unwrap().segments;
        let read: Vec<_> = segments
            .iter()
            .map(|s| (s.init.as_deref().map(|init| (init.uri.as_str(), init.part)), s.part, s.discontinuities))
            .collect();
        // Bytes without a start go on from the segment before, in its file.
        let (a, c) = (Some(("a.mp4", part(20, 700))), Some(("c.mp4", None)));
        assert_eq!(read, [(a, part(720, 100), 4), (a, part(820, 50), 4), (c, None, 5), (c, part(0, 9), 5)]);
        // A segment of bytes that can't be keeps its number.
        for bad in ["0", "", "x", "5@", "5@x", "-1@0", "0@0", "2@18446744073709551615"] {
            let text = format!("#EXTM3U\n#EXTINF:4,\n#EXT-X-BYTERANGE:{bad}\na.ts\n#EXTINF:4,\nb.ts\n");
            let segments = media_playlist(&text).unwrap().segments;
            assert_eq!(segments.iter().map(|s| s.part).collect::<Vec<_>>(), [Some(Part::NONE), None], "{bad}");
            let text = format!("#EXTM3U\n#EXT-X-MAP:URI=\"a\",BYTERANGE=\"{bad}\"\n#EXTINF:4,\na\n");
            assert_eq!(media_playlist(&text).err().as_deref(), Some(BAD_PART), "{bad}");
        }
        assert_eq!(Part::read(" 100 @ 7 ", 0), part(7, 100));
        assert_eq!(media_playlist("#EXTM3U\n#EXT-X-MAP:X=1\n#EXTINF:4,\na\n").err().as_deref(), Some(BAD_ADDRESS));
        // Encrypted, whatever the segments are.
        let text = "#EXTM3U\n#EXT-X-MAP:URI=\"a\"\n#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"k\"\n#EXTINF:4,\n1.m4s\n";
        assert_eq!(media_playlist(text).err().as_deref(), Some(ENCRYPTED));
    }

    #[test]
    fn any_playlist_is_read_or_refused() {
        const PIECES: [&str; 24] = [
            "#EXTM3U\n",
            "#EXT-X-STREAM-INF:BANDWIDTH=",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",URI=\"s.m3u8\"\n",
            ",CODECS=\"",
            ",AUDIO=\"a\"\n",
            "#EXT-X-TARGETDURATION:",
            "#EXT-X-MEDIA-SEQUENCE:",
            "#EXT-X-DISCONTINUITY-SEQUENCE:",
            "#EXT-X-DISCONTINUITY\n",
            "#EXT-X-MAP:URI=\"",
            "\",BYTERANGE=\"",
            "#EXT-X-BYTERANGE:",
            "#EXTINF:",
            "#EXT-X-KEY:METHOD=NONE\n",
            "#EXT-X-ENDLIST\n",
            "18446744073709551615",
            "9",
            "@",
            "\"",
            ",",
            "\n",
            "a.m4s\n",
            "b.ts?token=1\n",
            "av01",
        ];
        let input = |rng: &mut Rng| [(); 2].map(|()| rng.text(&PIECES, 400));
        let limit = |texts: &[String; 2]| (1 << 20) + 64 * texts.iter().map(String::len).sum::<usize>();
        fuzz::check("HLS playlists", 3000, input, limit, |[text, later]| {
            if let Some(Variant { audio: Some(group), .. }) = best_variant(text) {
                audio::rendition(text, &group);
            }
            let (Ok(before), Ok(mut now)) = (media_playlist(text), media_playlist(later)) else { return };
            for segment in &before.segments {
                let parts = [segment.part, segment.init.as_ref().and_then(|init| init.part)];
                assert!(parts.into_iter().flatten().all(|part| part.start.checked_add(part.length).is_some()));
            }
            Numbering::default().goes_on(&before, &mut now);
        });
    }

    #[test]
    fn playlists_are_told_by_type_or_address() {
        let url: Url = "http://provider.invalid/live/1.m3u8?token=x".parse().unwrap();
        assert!(is_playlist("", &url));
        let ts: Url = "http://provider.invalid/live/1.ts".parse().unwrap();
        assert!(is_playlist("application/vnd.apple.mpegURL", &ts));
        assert!(!is_playlist("video/mp2t", &ts));
    }
}
