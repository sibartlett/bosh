// From Pley's apps/server/src/livetv/tuner.rs (its HLS part), Copyright (c) 2026 the Pley authors.
//! A feed the provider serves as HLS: its media playlist followed, each new
//! segment handed on as it comes, so what's tuned is one MPEG-TS stream as
//! a provider sending MPEG-TS gives it. A variant whose audio is a
//! rendition of its own has that rendition's segments put in its own, read
//! alongside them ([`audio`]).
//!
//! Every request goes through the connection's [`OutsideClient`], so its
//! reach, budget and credentials apply, and no address leaves the server.

mod audio;

use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use integrations::{Call, OutsideClient};
use url::Url;

use crate::{ByteStream, LiveError};

/// The most of a provider's HLS segment read whole.
const SEGMENT_BYTES: usize = 64 << 20;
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
}

impl Fetch {
    /// Time on the connection's clock, for deadlines.
    pub(crate) fn now(&self) -> Duration {
        self.http.context().clock().elapsed()
    }

    async fn get(&self, url: &Url, wait: Duration, limit: usize) -> Result<Vec<u8>, String> {
        let call = Call::get(url.clone()).interactive().timeout(wait).at_most(limit);
        let answer = self.http.send(call).await.map_err(|err| err.to_string())?;
        if !answer.status.is_success() {
            return Err(format!("the provider answered {}", answer.status.as_u16()));
        }
        Ok(answer.body)
    }

    pub(crate) async fn text(&self, url: &Url, wait: Duration) -> Result<String, String> {
        let body = self.get(url, wait, PLAYLIST_BYTES).await?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    pub(crate) async fn segment(&self, url: &Url, wait: Duration, limit: usize) -> Result<Vec<u8>, String> {
        self.get(url, wait, limit).await
    }
}

/// The playlist `text`, read from `url`, followed as one MPEG-TS stream
/// until the provider ends it or fails, or the stream is dropped.
pub fn follow(http: OutsideClient, url: Url, text: String) -> ByteStream {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, LiveError>>(AHEAD);
    tokio::spawn(async move {
        let fetch = Fetch { http };
        let sent = pull(&fetch, url, text, &tx).await;
        if let Err(why) = sent {
            let _ = tx.send(Err(LiveError::Unavailable(why))).await;
        }
    });
    futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) }).boxed()
}

/// Refreshes of a playlist that came back empty, in a row, before the
/// follower gives up.
const EMPTY_AT_MOST: u32 = 5;

/// The reader went: the follower stops.
const GONE: &str = "the reader went";

async fn send(tx: &tokio::sync::mpsc::Sender<Result<Bytes, LiveError>>, data: Vec<u8>) -> Result<(), String> {
    let data = Bytes::from(data);
    for at in (0..data.len()).step_by(PUSH_BYTES) {
        tx.send(Ok(data.slice(at..data.len().min(at + PUSH_BYTES)))).await.map_err(|_| GONE.to_owned())?;
    }
    Ok(())
}

async fn pull(
    fetch: &Fetch,
    mut url: Url,
    mut text: String,
    tx: &tokio::sync::mpsc::Sender<Result<Bytes, LiveError>>,
) -> Result<(), String> {
    let mut sound = None;
    if let Some(variant) = best_variant(&text) {
        if let Some(uri) = variant.audio.and_then(|group| audio::rendition(&text, &group)) {
            sound = Some(audio::Rendition::new(url.join(&uri).map_err(|_| BAD_ADDRESS.to_owned())?));
        }
        url = url.join(&variant.uri).map_err(|_| BAD_ADDRESS.to_owned())?;
        let (got, ()) = tokio::join!(fetch.text(&url, PLAYLIST_WAIT), refresh(&mut sound, fetch));
        text = got?;
    }
    let mut next: Option<u64> = None;
    let mut held = false;
    let mut empty = 0;
    let mut wait = Duration::from_secs(1);
    // When a segment last came, and how long one lasts: an empty chunk says
    // the provider still answers, so the gap between long segments isn't
    // taken for a stall, for as long as a new one is due.
    let mut last_new = fetch.now();
    let mut target = 2.0f64;
    let alive = |last_new: Duration, target: f64| {
        fetch.now().saturating_sub(last_new) < Duration::from_secs_f64((target * 2.0).clamp(4.0, 30.0))
    };
    loop {
        if tx.is_closed() {
            return Ok(());
        }
        let playlist = match media_playlist(&text) {
            Ok(playlist) => {
                empty = 0;
                playlist
            }
            // A live playlist may be empty a moment (an encoder starting
            // again): read again, a few times.
            Err(why) if why == NO_SEGMENTS && next.is_some() && empty < EMPTY_AT_MOST => {
                empty += 1;
                tokio::time::sleep(wait).await;
                let (got, ()) = tokio::join!(fetch.text(&url, PLAYLIST_WAIT), refresh(&mut sound, fetch));
                text = got?;
                if alive(last_new, target) {
                    tx.send(Ok(Bytes::new())).await.map_err(|_| GONE.to_owned())?;
                }
                continue;
            }
            Err(why) => return Err(why),
        };
        // Join a few segments behind the live edge, as players do.
        let first = next.unwrap_or_else(|| playlist.last_sequence().saturating_sub(2));
        for segment in playlist.segments.iter().filter(|s| s.sequence >= first) {
            let at = url.join(&segment.uri).map_err(|_| BAD_ADDRESS.to_owned())?;
            let video = match sound.as_mut().filter(|r| r.wanted()) {
                Some(rendition) => {
                    let video = fetch.segment(&at, SEGMENT_WAIT, SEGMENT_BYTES);
                    // The audio has about the segment's length: the picture
                    // waits for it no longer.
                    let started = fetch.now();
                    let round = started + Duration::from_secs_f64(segment.duration.clamp(2.0, 10.0));
                    let (video, mut heard) =
                        tokio::join!(video, rendition.take(fetch, segment.sequence, segment.duration, round));
                    let video = video?;
                    // The transcoder decides from the first moment whether
                    // the channel has sound: the first segment waits a
                    // little for its own, unless it has sound of its own.
                    if !held {
                        held = true;
                        rendition.look(&video);
                        let by = started + audio::FIRST_SOUND_WAIT;
                        while heard.is_empty() && rendition.active(fetch.now()) && fetch.now() < by {
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            rendition.refresh(fetch, by).await;
                            heard = rendition.take(fetch, segment.sequence, 0.0, by).await;
                        }
                    }
                    rendition.join(&video, &heard)
                }
                None => fetch.segment(&at, SEGMENT_WAIT, SEGMENT_BYTES).await?,
            };
            send(tx, video).await?;
            next = Some(segment.sequence + 1);
            last_new = fetch.now();
        }
        target = playlist.target_duration;
        if playlist.ended {
            return Ok(());
        }
        wait = Duration::from_secs_f64((playlist.target_duration / 2.0).clamp(1.0, 5.0));
        tokio::time::sleep(wait).await;
        let (got, ()) = tokio::join!(fetch.text(&url, PLAYLIST_WAIT), refresh(&mut sound, fetch));
        text = got?;
        // A provider whose playlist stops moving on sends no more of them,
        // and the tuner takes it for stalled.
        if alive(last_new, target) {
            tx.send(Ok(Bytes::new())).await.map_err(|_| GONE.to_owned())?;
        }
    }
}

/// Reads an audio rendition's playlist again, if there is one.
async fn refresh(sound: &mut Option<audio::Rendition>, fetch: &Fetch) {
    if let Some(rendition) = sound {
        rendition.refresh(fetch, fetch.now() + audio::PLAYLIST_WAIT).await;
    }
}

const BAD_ADDRESS: &str = "the provider's playlist names a bad address";

pub(crate) struct MediaPlaylist {
    target_duration: f64,
    segments: Vec<Segment>,
    ended: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Segment {
    sequence: u64,
    /// Its `#EXTINF`, in seconds.
    duration: f64,
    uri: String,
}

impl MediaPlaylist {
    fn last_sequence(&self) -> u64 {
        self.segments.last().map_or(0, |s| s.sequence)
    }
}

struct Variant {
    uri: String,
    /// The audio group it names (`AUDIO="…"`).
    audio: Option<String>,
}

/// The variant with the most bits of a multivariant playlist.
fn best_variant(text: &str) -> Option<Variant> {
    let mut best: Option<(u64, Variant)> = None;
    let mut lines = text.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = audio::attribute(attrs, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            if let Some(uri) = lines.by_ref().find(|l| !l.is_empty() && !l.starts_with('#'))
                && best.as_ref().is_none_or(|(b, _)| bandwidth > *b)
            {
                let audio = audio::attribute(attrs, "AUDIO").map(str::to_owned);
                best = Some((bandwidth, Variant { uri: uri.to_owned(), audio }));
            }
        }
    }
    best.map(|(_, variant)| variant)
}

pub(crate) fn media_playlist(text: &str) -> Result<MediaPlaylist, String> {
    let mut sequence = 0u64;
    let mut target_duration = 6.0;
    let mut segments = Vec::new();
    let mut ended = false;
    let mut duration = None;
    for line in text.lines().map(str::trim) {
        if let Some(n) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = n.parse().unwrap_or(0);
        } else if let Some(d) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration = seconds(d).unwrap_or(6.0);
        } else if line.starts_with("#EXT-X-MAP") {
            return Err("the provider sends fragmented MP4, which isn't read yet".into());
        } else if let Some(key) = line.strip_prefix("#EXT-X-KEY:") {
            if !key.contains("METHOD=NONE") {
                return Err("the provider's stream is encrypted".into());
            }
        } else if line.starts_with("#EXT-X-ENDLIST") {
            ended = true;
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            duration = Some(info.split(',').next().and_then(seconds).unwrap_or(target_duration));
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some(duration) = duration.take()
        {
            segments.push(Segment { sequence: sequence + segments.len() as u64, duration, uri: line.to_owned() });
        }
    }
    if segments.is_empty() && !ended {
        return Err(NO_SEGMENTS.into());
    }
    Ok(MediaPlaylist { target_duration, segments, ended })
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
    use super::*;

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
    fn media_playlists_number_their_segments() {
        let text =
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:100\n#EXTINF:4.0,\na.ts\n#EXTINF:3.5,\nb.ts\n";
        let p = media_playlist(text).unwrap();
        let segment = |sequence, duration, uri: &str| Segment { sequence, duration, uri: uri.to_owned() };
        assert_eq!(p.segments, [segment(100, 4.0, "a.ts"), segment(101, 3.5, "b.ts")]);
        assert_eq!((p.target_duration, p.ended, p.last_sequence()), (4.0, false, 101));
        assert!(media_playlist("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\na.ts\n").is_err());
        assert!(media_playlist("#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n").is_err());
        // Durations that aren't a number of seconds above 0 are the target.
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:NaN\n#EXTINF:0,\na.ts\n#EXTINF:-3,\nb.ts\n#EXTINF:inf,\nc.ts\n";
        let p = media_playlist(text).unwrap();
        assert_eq!(p.target_duration, 6.0);
        assert!(p.segments.iter().all(|s| s.duration == 6.0));
        assert_eq!(media_playlist("#EXTM3U\n#EXT-X-TARGETDURATION:2\n").err().as_deref(), Some(NO_SEGMENTS));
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
