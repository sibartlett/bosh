// From Pley's apps/server/src/livetv/tuner/audio.rs, Copyright (c) 2026 the Pley authors.
//! The sound of an HLS channel kept apart from its picture: a variant that
//! names an audio group (`AUDIO="…"`) whose rendition has a playlist of its
//! own (`#EXT-X-MEDIA:TYPE=AUDIO,…,URI="…"`). Many broadcasters serve their
//! channels this way; followed alone, the variant plays without sound.
//!
//! The rendition's segments are put into the variant's MPEG-TS as one more
//! stream of its program, so what the tuner hands on (to the transcoder and
//! to players reading `stream.ts`) is one stream with sound, as a provider
//! sending MPEG-TS gives it.
//!
//! - Packed audio (ADTS AAC, its first timestamp in an ID3 tag before it) is
//!   made into PES packets; audio in MPEG-TS, or made so from fragmented MP4
//!   as it's read, has its stream moved to a PID of its own.
//! - The picture's PMT names the new stream. A picture that has audio of its
//!   own already keeps it, and the rendition is no longer read.
//! - A segment of the picture gets the audio of its own moments, when the two
//!   are cut alike, spread among its packets from its keyframe on. The timestamps keep them together;
//!   this only keeps a demuxer from waiting for one, or, started at the last
//!   keyframe, from finding no sound.
//! - The two number their segments each their own way, so the sound starts
//!   with the picture by their timestamps (RFC 8216, 6.3.2 and 6.2.4); its
//!   numbers are only where it's first looked for. Sound picked up again is
//!   lined up the same way, but the picture doesn't wait for it. How far the
//!   sound was read goes by them too: the two may be cut at other places, and
//!   their durations rounded.
//! - What either playlist skips is measured by its own timestamps: the other's
//!   may be on another clock, or not past a break in them yet. The sound passes
//!   over what the picture skipped, and waits after a skip of its own.
//! - The picture leads. Audio is read alongside it, given about a segment's
//!   time, and let be for a while after failing a few times in a row: a
//!   provider whose audio doesn't answer leaves gaps in the sound, not in the
//!   picture. What a round reads and makes is bounded.

use std::time::Duration;

use crate::ts::{
    PACKET as TS_PACKET, SYNC as TS_SYNC, is_video_stream, payload as ts_payload, pmt_pid, sync as ts_sync,
};

use super::fmp4::Written;
use super::mpegts::{self, ADTS_AAC, AUDIO_STREAM_ID, Packet, SECOND, TIME_MASK, crc32};
use super::numbering::{Contents, Numbering};
use super::segments::{Of, Segments};
use super::{Fetch, MediaPlaylist, Missed, NO_SEGMENTS, Segment, media_playlist};

/// The most of an audio segment read: a few seconds of AAC are tens of
/// kilobytes.
pub(super) const SEGMENT_BYTES: usize = 2 << 20;
/// The most audio segments, and bytes of them, read for one segment of the
/// picture: enough to catch up after a gap. Segments that came before
/// ([`Numbering::came_before`]) count among the bytes alone. Of shorter ones,
/// as many as the picture's takes and one more, but no more than so many.
const ROUND_SEGMENTS: usize = 4;
pub(super) const SHORT_SEGMENTS: usize = 12;
pub(super) const ROUND_BYTES: usize = 8 << 20;
/// The most audio packets put into one segment of the picture (packing
/// makes tiny frames a packet each).
const ROUND_PACKETS: usize = (16 << 20) / TS_PACKET;
/// How long the audio playlist may take.
pub(super) const PLAYLIST_WAIT: Duration = Duration::from_secs(5);
/// How long at least the sound may take after the picture's playlist skipped
/// some: that segment of the picture is read before it.
pub(super) const AFTER_SKIP: Duration = Duration::from_secs(1);
/// Less time than this left for a round starts no request.
const MIN_REQUEST: Duration = Duration::from_millis(250);
/// Failures in a row after which the audio is let be, for so long.
pub(super) const FAILURES: u32 = 3;
pub(super) const PAUSE: Duration = Duration::from_secs(30);
/// How long the first segment of the picture waits for its sound: the
/// transcoder decides from it whether the channel has any.
pub(super) const FIRST_SOUND_WAIT: Duration = Duration::from_secs(5);
/// How much of that goes on sound from further back, with some there already.
pub(super) const FURTHER_BACK_WAIT: Duration = Duration::from_secs(2);
/// Sound that ends more seconds than this before the picture, or starts more
/// than this after it, isn't on the picture's clock: when it plays can't be
/// told.
const APART_AT_MOST: f64 = 60.0;
/// How much of the picture may go by, in seconds, while sound picked up again
/// is passed over to line it up: after it, the sound is taken as it comes.
const LINE_UP_AT_MOST: f64 = 15.0;
/// How long its playlist may list only segments before the one that's due: one
/// from a server that's behind catches up. After it, its numbers are taken to
/// have started again, and it's looked for afresh.
const BEHIND_AT_MOST: Duration = Duration::from_secs(15);
/// Seconds the sound may be further behind than its durations add up to:
/// they're rounded, and it isn't cut where the picture is.
const ROUNDED: f64 = 0.5;
/// Seconds a segment may last longer than its duration, or less long: one cut
/// to whole seconds is off by one at most, and a frame. More is a break in the
/// timestamps.
const LONGER_AT_MOST: f64 = 1.1;
/// How far into a segment of the picture its first timestamp is looked for.
const TIMED_WITHIN: usize = 2 << 20;
/// How often a segment of sound is asked for before one after it is tried too:
/// a provider may list its newest before it can be read. And how often in all
/// while none after it is listed.
const ASKED_ALONE: u32 = 2;
const ASKED_AT_MOST: u32 = 3;
/// How often the sound past a skip is aimed at, for one segment of the picture.
const AIMS: u32 = 3;
/// Packed audio segments without a timestamp, before any had one, after
/// which the rendition is given up on.
const UNTIMED: u32 = 3;

/// Samples in an AAC frame's raw data block.
const AAC_SAMPLES: u64 = 1024;
/// The owner of the ID3 frame that gives packed audio's first timestamp.
const TIMESTAMP_OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
/// The URI of an audio group's rendition: the default one, else one chosen
/// automatically, else the first. `None` when the group has none with a URI
/// (its audio is in the variant's segments).
pub(super) fn rendition(master: &str, group: &str) -> Option<String> {
    let mut best: Option<(u8, String)> = None;
    for line in master.lines().map(str::trim) {
        let Some(attrs) = line.strip_prefix("#EXT-X-MEDIA:") else { continue };
        if attribute(attrs, "TYPE") != Some("AUDIO") || attribute(attrs, "GROUP-ID") != Some(group) {
            continue;
        }
        let Some(uri) = attribute(attrs, "URI").filter(|u| !u.is_empty()) else { continue };
        let rank = if attribute(attrs, "DEFAULT") == Some("YES") {
            2
        } else {
            u8::from(attribute(attrs, "AUTOSELECT") == Some("YES"))
        };
        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
            best = Some((rank, uri.to_owned()));
        }
    }
    best.map(|(_, uri)| uri)
}

/// An attribute of an HLS tag's attribute list, without its quotes. Quoted
/// values may hold commas (`CODECS="avc1.64002a,mp4a.40.2"`).
pub(super) fn attribute<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let end = quoted.find('"')?;
                let next = quoted[end + 1..].split_once(',').map_or("", |(_, n)| n);
                (&quoted[..end], next)
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if key.trim() == name {
            return Some(value.trim());
        }
        rest = next;
    }
    None
}

/// An audio rendition's playlist, followed beside the picture's.
pub(super) struct Rendition {
    segments: Segments,
    playlist: Option<MediaPlaylist>,
    numbering: Numbering,
    at: Position,
    join: Join,
    /// The picture's first segment was looked at.
    looked: bool,
    /// It can't be put in (and why was said): no longer read.
    given_up: bool,
    /// Playlists and segments that failed in a row.
    failures: u32,
    /// Let be until then after failing.
    paused_until: Option<Duration>,
    /// A pause was said in the log (once is enough).
    said_paused: bool,
}

/// How far a rendition was read beside the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Position {
    /// The next segment to read; set by the picture's first segment.
    next: Option<u64>,
    /// The last segment read, to tell whether the next follows it.
    last: Option<Timed>,
    /// The picture's last segment, the same way.
    picture: Option<Timed>,
    /// How long the segments of each last, by their durations.
    lengths: Lengths,
    picture_lengths: Lengths,
    /// Seconds of audio read less those of the picture.
    ahead: f64,
    /// Seconds the timestamps took off that.
    lowered: f64,
    /// Seconds to add to that once it's known how much longer than its duration
    /// the picture's last segment lasted: how much longer the sound put in it
    /// did, but for the last of it. The two may be rounded alike.
    held: f64,
    /// Seconds of the sound to come that go with picture its playlist skipped:
    /// passed over once the sound after them is listed. `ahead` lacks them.
    skipped: f64,
    /// The picture's playlist skipped some, and how much can't be told: what
    /// the sound's skips in so many more seconds is taken to be the same.
    unsure: f64,
    /// The sound goes on after a gap in it that's counted already: `last` is
    /// where the one after it starts.
    gap: bool,
    /// Sound that was waited for was gone from the playlist by when it was
    /// due: it's always listed later than the picture, and not waited for.
    late: bool,
    failing: Option<Failing>,
    /// Since when its playlist has listed only segments before the next.
    behind_since: Option<Duration>,
    /// Until the two are lined up.
    lining_up: Option<LiningUp>,
}

/// The shortest and the longest segment there was, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lengths {
    short: f64,
    long: f64,
}

impl Lengths {
    const NONE: Self = Self { short: f64::INFINITY, long: 0.0 };

    fn with(self, duration: f64) -> Self {
        Self { short: self.short.min(duration), long: self.long.max(duration) }
    }
}

/// Sound that's to start with the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LiningUp {
    /// What's from before the picture is passed over, for so many more seconds
    /// of it.
    left: f64,
    /// It isn't looked for further back any more, but from this segment on
    /// should one before it not come.
    from: Option<u64>,
}

/// A segment of sound that didn't come.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Failing {
    sequence: u64,
    /// How often it was asked for.
    asked: u32,
    /// It took all the time there was.
    hung: bool,
}

/// A segment read, of the sound or the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Timed {
    pub(super) sequence: u64,
    /// When it starts, by its first timestamp.
    pub(super) starts: Option<u64>,
    /// Its `#EXTINF`, in seconds.
    pub(super) duration: f64,
}

impl Timed {
    fn is_before(&self, next: &Self) -> bool {
        self.sequence.checked_add(1) == Some(next.sequence)
    }

    /// How many segments the numbers leave out before a later `sequence`.
    fn between(&self, sequence: u64) -> u64 {
        sequence.saturating_sub(self.sequence).saturating_sub(1)
    }

    /// Seconds it lasts longer than its duration says (below 0: less long),
    /// by when `next` starts; `None` when that can't be told.
    fn longer(&self, next: &Self) -> Option<f64> {
        let lasts = next.starts.zip(self.starts).filter(|_| self.is_before(next));
        let longer = lasts.map(|(next, this)| apart(next, this) - self.duration);
        longer.filter(|longer| longer.abs() <= LONGER_AT_MOST)
    }

    /// Seconds from the end of this one, by its duration, to `next`, which the
    /// playlist skipped some before; `None` when that can't be told. It goes by
    /// this stream's timestamps alone, as the other may be on another clock or
    /// not past a break yet, and only as far as the numbers bear them out, by
    /// the `lengths` of its segments and the seconds `listed` for those between.
    fn until(&self, next: &Self, lengths: Lengths, listed: f64) -> Option<f64> {
        let between = Some(self.between(next.sequence)).filter(|between| *between > 0)? as f64;
        let until = apart(next.starts?, self.starts?) - self.duration;
        let lengths = lengths.with(self.duration).with(next.duration);
        let Lengths { short, long } = if listed > 0.0 { lengths.with(listed / between) } else { lengths };
        let at_least = between * short / 2.0;
        let at_most = between * (long * 1.5).max(long + LONGER_AT_MOST) + LONGER_AT_MOST;
        // There may be none at all between the two.
        (until.abs() <= LONGER_AT_MOST || (at_least..=at_most).contains(&until)).then_some(until)
    }

    /// One that would end where this starts.
    fn one_before(&self) -> Self {
        let starts = self.starts.map(|starts| starts.wrapping_sub((self.duration * 90_000.0) as u64) & TIME_MASK);
        Self { sequence: self.sequence.saturating_sub(1), starts, ..*self }
    }
}

impl Position {
    /// Looked for beside the picture's next segment, and lined up with it.
    const AFRESH: Self = Self {
        next: None,
        last: None,
        picture: None,
        lengths: Lengths::NONE,
        picture_lengths: Lengths::NONE,
        ahead: 0.0,
        lowered: 0.0,
        held: 0.0,
        skipped: 0.0,
        unsure: 0.0,
        gap: false,
        late: false,
        failing: None,
        behind_since: None,
        lining_up: Some(LiningUp { left: LINE_UP_AT_MOST, from: None }),
    };
}

impl Position {
    /// Whether the sound is behind the picture, for its next `segment` to be
    /// read. A few frames don't count: the two are cut at slightly different
    /// moments. Another segment read for those would come one segment of the
    /// picture early, and leave a later one, where a viewer may join, with none.
    /// Until the two are lined up, a `picture` shorter than that many seconds
    /// counts, as it waits for its sound.
    fn is_due(&self, segment: &Segment, picture: f64) -> bool {
        let shortest = if self.lining_up.is_some() { picture / 4.0 } else { f64::INFINITY };
        self.ahead < -rounded(segment.duration).min(shortest)
    }

    /// So many more seconds of sound went by.
    fn goes_on(&mut self, seconds: f64) {
        self.ahead += seconds;
        self.skipped = (self.skipped - seconds).clamp(0.0, (-self.ahead).max(0.0));
    }

    /// Whether the picture's playlist skipped some just before `sequence`, and
    /// the sound has to do the same. Not when its own was replaced since it was
    /// last read: it goes on with what that lists.
    fn is_after_skip(&self, sequence: u64) -> bool {
        self.last.is_some()
            && self.lining_up.is_none()
            && self.picture.is_some_and(|before| before.between(sequence) > 0)
    }

    /// Counts what the sound left out before `next`, by its timestamps: what
    /// its playlist skipped, and what was `passed` over. False when that's
    /// nothing.
    fn count_gap(&mut self, next: &Timed, passed: f64) -> bool {
        // Until the two are lined up, it's looked for by its timestamps.
        let lined_up = self.lining_up.is_none();
        let Some(last) = self.last.filter(|last| lined_up && last.between(next.sequence) > 0) else { return false };
        // Not one that didn't come.
        let own = passed == 0.0 && self.failing.is_none();
        // Not when the picture skipped some since.
        self.late |= self.gap && own && self.skipped == 0.0;
        let unsure = own && std::mem::take(&mut self.unsure) > 0.0;
        let Some(gone) = last.until(next, self.lengths, passed).filter(|_| !unsure) else {
            // Both playlists are taken to have skipped the same.
            self.goes_on(passed.max(self.skipped));
            return true;
        };
        if passed == 0.0 && (self.late && self.ahead + gone >= 0.0 || self.ahead + gone > APART_AT_MOST) {
            self.goes_on(self.skipped);
        } else {
            self.goes_on(gone);
        }
        true
    }

    /// Counts what the picture's playlist skipped before its next segment, by
    /// its timestamps, but for the seconds that `lacked` there: they're counted
    /// with it.
    fn count_skipped(&mut self, picture: &Timed, lacked: f64) {
        let Some(gone) = self.picture.and_then(|before| before.until(picture, self.picture_lengths, lacked)) else {
            // Those that didn't come are taken to be all it left out.
            if lacked == 0.0 {
                self.unsure = APART_AT_MOST;
            }
            return;
        };
        let gone = gone - lacked;
        self.ahead += std::mem::take(&mut self.held);
        self.ahead -= gone;
        if gone > ROUNDED {
            // Some of it may have been read already; and what's from before it,
            // not read yet, is too late to be heard with its picture.
            self.skipped = (-self.ahead).max(0.0);
        }
    }

    /// How many of the segments `listed` from the next on go with what the
    /// picture's playlist skipped; none when what comes after isn't listed.
    fn past_skip(&self, listed: &[Segment], aim: Aim) -> usize {
        let timed = self.last.is_some_and(|last| {
            last.starts.is_some() && last.sequence.checked_add(1) == listed.first().map(|first| first.sequence)
        });
        if self.skipped <= 0.0 || !timed || aim.tried >= AIMS {
            return 0;
        }
        let mut starts = 0.0;
        for (at, segment) in listed.iter().enumerate() {
            starts += aim.each.unwrap_or(segment.duration);
            if starts > self.skipped + rounded(segment.duration) {
                return at;
            }
        }
        0
    }

    /// Where to aim next, `None` when `next` is the one past the skip: by how
    /// long each of the `past` before it lasts. When that can't be told, at none
    /// (as after [`AIMS`]).
    fn aim_again(&self, next: &Timed, past: usize, passed: f64, aim: Aim) -> Option<Aim> {
        let Some(gone) = self.last.and_then(|last| last.until(next, self.lengths, passed)).filter(|gone| *gone > 0.0)
        else {
            return Some(Aim { tried: AIMS, ..aim });
        };
        let until = self.skipped + rounded(next.duration);
        let each = gone / past as f64;
        let found = (gone..gone + next.duration).contains(&until) || (until / each).floor() == past as f64;
        (!found).then_some(Aim { each: Some(each), tried: aim.tried + 1 })
    }

    /// How often segment `sequence` was asked for and didn't come: the one that
    /// was due, or one tried in its place, each once less than the one before it.
    fn asked(&self, sequence: u64) -> u32 {
        let failing = self.failing.filter(|failing| failing.sequence <= sequence);
        failing.map_or(0, |failing| {
            let after = u32::try_from(sequence - failing.sequence).unwrap_or(u32::MAX);
            failing.asked.saturating_sub(after)
        })
    }

    /// Segment `sequence`, the one due, didn't come: gives back how often it was
    /// asked for.
    fn didnt_come(&mut self, sequence: u64, hung: bool) -> u32 {
        let asked = self.asked(sequence) + 1;
        self.failing = Some(Failing { sequence, asked, hung });
        asked
    }
}

/// A segment of sound to ask for.
struct Pick {
    segment: Segment,
    /// The seconds of those listed before it that are passed over.
    passed: f64,
    /// How many those are, when it's thought to be the one past a skip.
    aimed: Option<usize>,
    /// It's asked for in place of the one before it, which doesn't come.
    instead: bool,
}

/// How the sound past a skip is looked for: by the durations listed, or once
/// some of it was read, by how long each segment lasts.
#[derive(Debug, Clone, Copy, Default)]
struct Aim {
    each: Option<f64>,
    tried: u32,
}

impl Rendition {
    pub(super) fn new(url: url::Url) -> Self {
        Self {
            segments: Segments::new(url, Written::default()),
            playlist: None,
            numbering: Numbering::default(),
            at: Position::AFRESH,
            join: Join::default(),
            looked: false,
            given_up: false,
            failures: 0,
            paused_until: None,
            said_paused: false,
        }
    }

    /// Whether it is still read.
    pub(super) fn wanted(&self) -> bool {
        !self.given_up && self.join.wanted()
    }

    /// Whether it is read now: not let be after failing.
    pub(super) fn active(&self, now: Duration) -> bool {
        self.wanted() && self.paused_until.is_none_or(|until| now >= until)
    }

    /// Whether `video` is the picture's first segment. Its tables are read
    /// then, before its sound is waited for: a picture with sound of its own
    /// doesn't wait.
    pub(super) fn is_first(&mut self, video: &[u8]) -> bool {
        if std::mem::replace(&mut self.looked, true) {
            return false;
        }
        if let Some(start) = ts_sync(video) {
            // A PMT it can't use is said when the segment is joined.
            let _ = self.join.read_tables(video[start..].as_chunks::<TS_PACKET>().0);
        }
        true
    }

    /// Reads its playlist again, by `by`. Only one it can never read
    /// (encrypted) gives it up; one empty for a moment keeps the last.
    pub(super) async fn refresh(&mut self, fetch: &Fetch, by: Duration) {
        if !self.active(fetch.now()) {
            return;
        }
        let Some(wait) = within(PLAYLIST_WAIT, by, fetch.now()) else { return };
        let text = match fetch.sound_playlist(&self.segments.playlist, wait).await {
            Ok(text) => text,
            // The last goes on.
            Err(Missed::NoTurn) => return,
            Err(Missed::Failed(why)) => {
                self.at.behind_since = None;
                return self.failed(fetch.now(), &why);
            }
        };
        match media_playlist(&text) {
            Ok(mut playlist) => {
                if let Some(before) = &self.playlist
                    && let Some(from) = self.numbering.goes_on(before, &mut playlist)
                {
                    self.at.next = self.at.next.map(|next| next.max(from));
                    // What was still to be passed over went with the old one.
                    self.at.goes_on(self.at.skipped);
                    self.at.last = None;
                }
                self.look_afresh(&playlist, fetch.now());
                self.playlist = Some(playlist);
            }
            Err(why) if why == NO_SEGMENTS => {
                self.at.behind_since = None;
                tracing::debug!("a live channel's audio playlist is empty for now");
            }
            Err(why) => self.give_up(&why),
        }
    }

    /// Looks for the sound beside the picture again when its `playlist` was
    /// behind what's due for [`BEHIND_AT_MOST`]. One that lists nothing new, up
    /// to the last that came, isn't: there's none to be found.
    fn look_afresh(&mut self, playlist: &MediaPlaylist, now: Duration) {
        let Some(next) = self.at.next.filter(|next| *next > playlist.last_sequence().saturating_add(1)) else {
            self.at.behind_since = None;
            return;
        };
        if now.saturating_sub(*self.at.behind_since.get_or_insert(now)) >= BEHIND_AT_MOST {
            tracing::debug!("a live channel's separate audio numbers its segments anew: looked for afresh");
            self.at = Position::AFRESH;
            self.segments.forget();
            // Should it be a server that's behind after all, the last that came aren't heard again.
            self.numbering.joins_again(next - 1);
        }
    }

    /// Whether the picture's playlist skipped some before `segment`, which is
    /// then read before its sound: only its timestamps say how much.
    pub(super) fn is_after_skip(&self, segment: &Segment) -> bool {
        self.at.is_after_skip(segment.sequence)
    }

    /// The sound goes on past what the picture's playlist skipped before its
    /// segment `picture`, but for `lacked` seconds that were listed there and
    /// didn't come.
    pub(super) fn skip(&mut self, picture: &Timed, lacked: f64) {
        self.at.count_skipped(picture, lacked);
    }

    /// The audio segments that cover `seconds` more of the picture, whose
    /// `beside` is read alongside, with `behind` more after it in
    /// the picture's playlist: as many as come by `by`. Each may take about
    /// its own length; for one that fails see [`pick`](Self::pick).
    pub(super) async fn take(
        &mut self,
        fetch: &Fetch,
        beside: &Segment,
        behind: u64,
        seconds: f64,
        by: Duration,
    ) -> Vec<Sound> {
        if !self.active(fetch.now()) {
            return Vec::new();
        }
        self.paused_until = None;
        if seconds > 0.0 && self.at.next.is_none() {
            // What went by before any was listed isn't made up for.
            self.at.ahead = 0.0;
        }
        self.at.ahead -= seconds;
        let mut out = Vec::new();
        let (mut bytes, mut read) = (0, 0);
        let (mut aim, mut failed, mut missed) = (Aim::default(), Vec::new(), None);
        let mut left_out = false;
        while let Some(Pick { segment, passed, aimed, instead }) = self.pick(beside, behind, aim, &failed) {
            let short = (beside.duration / segment.duration).ceil() as usize;
            if bytes >= ROUND_BYTES || read >= short.saturating_add(1).clamp(ROUND_SEGMENTS, SHORT_SEGMENTS) {
                break;
            }
            read += 1;
            let Some(wait) = within(Duration::from_secs_f64(segment.duration.clamp(2.0, 10.0)), by, fetch.now()) else {
                break;
            };
            if self.segments.at(&segment.uri).is_err() {
                self.at.next = Some(segment.sequence.saturating_add(1));
                continue;
            }
            let contents = self.numbering.contents;
            let data = match self.segments.fetch(fetch, &segment, Of::Sound { within: wait }).await {
                Ok(data) => {
                    bytes += data.len();
                    if self.numbering.came_before(&segment, &data) {
                        (self.failures, missed) = (0, None);
                        // The one after it is due in its place.
                        self.at.next = Some(segment.sequence.saturating_add(1));
                        read -= 1;
                        continue;
                    }
                    self.segments.in_ts(&segment, data).await.map_err(Missed::Failed)
                }
                missed => missed,
            };
            let data = match data {
                Ok(data) => data,
                Err(Missed::NoTurn) => {
                    tracing::debug!("a live channel's audio had no turn on the provider's connection");
                    break;
                }
                Err(Missed::Failed(why)) => {
                    missed = Some(why);
                    self.numbering.contents = contents;
                    // What was found before looking further back is there.
                    let from = self.at.lining_up.and_then(|lining_up| lining_up.from);
                    if out.is_empty() && from > self.at.next {
                        self.at.next = from;
                        break;
                    }
                    let hung = within(MIN_REQUEST, by, fetch.now()).is_none();
                    if !instead && self.at.didnt_come(segment.sequence, hung) < ASKED_ALONE {
                        break;
                    }
                    failed.push(segment.sequence);
                    continue;
                }
            };
            (self.failures, missed) = (0, None);
            let mut sound = Sound::new(data, &segment, self.at.last);
            sound.follows &= !self.at.gap && !std::mem::take(&mut left_out);
            if let Some(again) = aimed.and_then(|past| self.at.aim_again(&sound.timed, past, passed, aim)) {
                aim = again;
                self.numbering.contents = contents;
                continue;
            }
            if self.at.count_gap(&sound.timed, passed) && !self.at.is_due(&segment, beside.duration) {
                // It isn't due yet: read again when it is.
                (self.at.next, self.at.last) = (Some(segment.sequence), Some(sound.timed.one_before()));
                (self.at.gap, self.at.failing) = (true, None);
                self.numbering.contents = contents;
                break;
            }
            let to_leave_out = !sound.follows && sound.timed.duration <= self.at.skipped + rounded(segment.duration);
            (self.at.last, self.at.gap, self.at.failing) = (Some(sound.timed), false, None);
            self.read(&segment);
            // After a gap, it may still go with what the picture skipped.
            left_out = to_leave_out && self.lists_past_skip();
            if !left_out {
                out.push(sound);
            }
        }
        if let Some(why) = missed {
            match self.at.failing.filter(|_| self.waits_for_more()) {
                // Those listed from here on are another matter.
                Some(Failing { hung: false, .. }) => self.failures = 0,
                Some(_) => {}
                None => self.failed(fetch.now(), &why),
            }
        }
        out
    }

    /// The segment to ask for: the next one due, or the one past what the
    /// picture's playlist skipped. When it didn't come [`ASKED_ALONE`] times, one
    /// after it that does takes its place, a further one each time. None of
    /// those that `failed` just now.
    fn pick(&mut self, beside: &Segment, behind: u64, aim: Aim, failed: &[u64]) -> Option<Pick> {
        let due = self.due(beside, behind)?;
        let listed = &self.playlist.as_ref()?.segments[due..];
        let past = self.at.past_skip(listed, aim);
        let asked = self.at.asked(listed[past].sequence);
        let after = asked.saturating_sub(ASKED_ALONE - 1) as usize;
        let after = past + 1..(past + 1 + after).min(listed.len());
        // The first segment of the picture waits for it only so long anyway.
        if after.is_empty() && asked >= ASKED_AT_MOST && self.at.lining_up.is_none() {
            return None;
        }
        // One that takes all the time there is isn't asked for first again.
        let hung = asked > 0 && self.at.failing.is_some_and(|failing| failing.hung);
        let (first, last) = if hung { (None, Some(past)) } else { (Some(past), None) };
        let mut may = first.into_iter().chain(after).chain(last);
        let at = may.find(|at| !failed.contains(&listed[*at].sequence))?;
        Some(Pick {
            segment: listed[at].clone(),
            passed: listed[..at].iter().map(|segment| segment.duration).sum(),
            aimed: (at == past && at > 0).then_some(at),
            instead: at != past,
        })
    }

    /// Whether its playlist lists more than what's still to be passed over.
    fn lists_past_skip(&self) -> bool {
        let segments = self.playlist.iter().flat_map(|playlist| &playlist.segments);
        let listed = segments.filter(|segment| Some(segment.sequence) >= self.at.next);
        listed.map(|segment| segment.duration).sum::<f64>() > self.at.skipped + ROUNDED
    }

    /// Whether the next segment was asked for as often as it may be until one
    /// after it is listed.
    fn waits_for_more(&self) -> bool {
        let last = self.playlist.as_ref().map(MediaPlaylist::last_sequence);
        self.at.failing.is_some_and(|failing| failing.asked >= ASKED_AT_MOST && Some(failing.sequence) == last)
    }

    /// Which of the listed segments the audio goes on with, while it's behind
    /// the picture. At first that's the picture's own when the two number their
    /// segments alike, as packagers do (at the live edge, it may be listed a
    /// moment later); else one as far behind its live edge as the picture.
    fn due(&mut self, beside: &Segment, behind: u64) -> Option<usize> {
        let sequence = beside.sequence;
        let playlist = self.playlist.as_ref()?;
        let next = *self.at.next.get_or_insert_with(|| {
            let last = playlist.last_sequence();
            let soon = behind == 0 && last.checked_add(1) == Some(sequence);
            if soon || playlist.segments.iter().any(|s| s.sequence == sequence) {
                sequence
            } else {
                last.saturating_sub(behind)
            }
        });
        playlist
            .segments
            .iter()
            .position(|s| s.sequence >= next)
            .filter(|at| self.at.is_due(&playlist.segments[*at], beside.duration))
    }

    /// Takes the sound that ends before the `picture`'s segment out of
    /// `heard`, until the two are lined up, and gives back the last of it: it
    /// covers none of the picture, whose own is read after it. What doesn't say
    /// when it plays is left.
    pub(super) fn line_up(&mut self, heard: &mut Vec<Sound>, picture: Timed) -> Option<Sound> {
        let lining_up = self.at.lining_up.as_mut().filter(|_| !heard.is_empty())?;
        let early =
            picture.starts.map_or(0, |starts| heard.iter().take_while(|sound| sound.ends_before(starts)).count());
        let mut passed = None;
        let continuity = self.join.continuity;
        for sound in heard.drain(..early) {
            self.at.ahead -= sound.timed.duration;
            lining_up.from.get_or_insert(sound.timed.sequence);
            // One after it may be timed from it alone.
            let _ = self.join.audio_packets(&sound.data, 0, &mut Vec::new());
            passed = Some(sound);
        }
        // Its packets aren't sent.
        self.join.continuity = continuity;
        if !heard.is_empty() {
            // The picture that went by without is made up for by none.
            self.at.ahead = heard.iter().map(|sound| sound.timed.duration).sum::<f64>() - picture.duration;
            (self.at.picture, self.at.held) = (None, 0.0);
            self.at.lining_up = None;
        }
        passed
    }

    /// Goes further back for the sound that plays at `from`, when what was
    /// `heard` first starts later by a segment of it or more, and gives back how
    /// far was read before. The two may be cut into segments of other lengths,
    /// so what's as many behind the live edge isn't at the same time. All since
    /// `read` is then to be read again, for `seconds` of the picture.
    pub(super) fn go_further_back(
        &mut self,
        heard: &[Sound],
        from: Option<u64>,
        seconds: f64,
        read: ReadSoFar,
    ) -> Option<ReadSoFar> {
        let found = self.read_so_far();
        let lining_up = self.at.lining_up.as_mut().filter(|lining_up| lining_up.from.is_none())?;
        let first = heard.first()?.timed;
        let mut left = Some(apart(first.starts?, from?)).filter(|left| *left <= APART_AT_MOST)?;
        let mut back = None;
        for segment in self.playlist.as_ref()?.segments.iter().rev().filter(|s| s.sequence < first.sequence) {
            let rounded = rounded(segment.duration);
            // Part of one alone isn't worth reading it all again for.
            let more = if back.is_none() { left + rounded >= segment.duration } else { left > rounded };
            if !more {
                break;
            }
            left -= segment.duration;
            back = Some(segment.sequence);
        }
        self.at.next = Some(back?);
        self.at.ahead = -seconds;
        lining_up.from = Some(first.sequence);
        self.numbering.contents = read.contents;
        Some(found)
    }

    /// The picture's first segment waited for its sound in vain. The sound is
    /// slow or behind, so none of what comes now is left out; let be
    /// meanwhile, it's lined up when it's picked up again.
    pub(super) fn waited(&mut self, now: Duration) {
        if self.active(now) {
            self.at.lining_up = None;
        }
    }

    /// Lines up sound picked up again with the `picture`'s segment, which
    /// doesn't wait for it: what covers it may come with the next. When the
    /// newest there is ended before the picture starts, the sound is always so
    /// far behind, and goes on from there. When it starts after the picture's
    /// segment is over, what its playlist lists before it is read for the next.
    pub(super) fn line_up_again(&mut self, heard: &mut Vec<Sound>, picture: Timed, read: ReadSoFar) {
        let ends = picture.starts.map(|starts| starts.wrapping_add((picture.duration * 90_000.0) as u64) & TIME_MASK);
        if self.go_further_back(heard, ends, 0.0, read).is_some() {
            heard.clear();
        }
        let Some(newest) = self.line_up(heard, picture) else { return };
        if heard.is_empty() && self.read_all() {
            heard.push(newest);
            self.at.lining_up = None;
        }
        if let Some(lining_up) = &mut self.at.lining_up {
            lining_up.left -= picture.duration;
            if lining_up.left <= 0.0 {
                self.at.lining_up = None;
            }
        }
    }

    /// Whether every segment its playlist lists was read.
    fn read_all(&self) -> bool {
        let last = self.playlist.as_ref().map(MediaPlaylist::last_sequence);
        self.at.next.zip(last).is_some_and(|(next, last)| next > last)
    }

    /// Sees by the timestamps how far the last of the `audio` reaches past the
    /// `picture`'s segment: less far than its durations say when it started
    /// before the picture did, and the next is then due sooner. They're off by
    /// no more than a segment at once: anything else is sound on another clock,
    /// or one of the two past a break in it. The next is due later than the
    /// durations say only by what its own timestamps say they leave out, more
    /// than the picture's do.
    fn measure(&mut self, audio: &[Sound], picture: Timed) {
        let at = &mut self.at;
        let on = at.last.and_then(|last| last.starts).zip(picture.starts).map(|(sound, picture)| apart(sound, picture));
        let one_clock = on.is_some_and(|on| on.abs() <= APART_AT_MOST);
        let before = at.picture.replace(picture);
        at.picture_lengths = at.picture_lengths.with(picture.duration);
        at.unsure = (at.unsure - picture.duration).max(0.0);
        if one_clock {
            // When the picture's can't be told, it may be as much again.
            if let Some(longer) = before.and_then(|before| before.longer(&picture)) {
                // The first tells of the last put in before.
                at.ahead += at.held + audio.first().map_or(0.0, |sound| sound.longer) - longer;
            }
            let longer = audio.iter().skip(1).map(|sound| sound.longer).sum::<f64>();
            // Sooner needn't wait.
            at.ahead += longer.min(0.0);
            at.held = longer.max(0.0);
        }
        // Sound that waits after a gap wasn't put in.
        let last = audio.last().filter(|_| !at.gap).map(|sound| sound.timed);
        let (Some(last), Some(on)) = (last, on) else { return };
        let off = on + last.duration - picture.duration - at.ahead - at.held;
        if (ROUNDED..=last.duration + ROUNDED).contains(&off.abs()) {
            let off = off.min(at.lowered);
            at.ahead += off;
            at.lowered -= off;
        }
    }

    /// How far it was read, for [`go_back`](Self::go_back).
    pub(super) fn read_so_far(&self) -> ReadSoFar {
        ReadSoFar { at: self.at, contents: self.numbering.contents }
    }

    /// What was read since `read` wasn't put in, as its segment of the
    /// picture didn't come: it's read again for the next. Not once it's let
    /// be, which picks it up elsewhere.
    pub(super) fn go_back(&mut self, read: ReadSoFar) {
        if self.paused_until.is_none() {
            self.at = read.at;
            self.numbering.contents = read.contents;
        }
    }

    fn read(&mut self, segment: &Segment) {
        self.at.next = Some(segment.sequence.saturating_add(1));
        self.at.lengths = self.at.lengths.with(segment.duration);
        self.at.goes_on(segment.duration);
    }

    /// A playlist or segment didn't come: after a few in a row, the audio
    /// is let be for a while, then picked up at its live edge, from a
    /// playlist read after the pause.
    fn failed(&mut self, now: Duration, why: &str) {
        tracing::debug!("a live channel's audio didn't come: {why}");
        self.failures += 1;
        if self.failures >= FAILURES {
            if !self.said_paused {
                tracing::warn!("a live channel's separate audio isn't answering ({why}): tried again later");
                self.said_paused = true;
            }
            self.failures = 0;
            self.paused_until = Some(now + PAUSE);
            (self.playlist, self.at) = (None, Position::AFRESH);
            self.segments.forget();
        }
    }

    /// The picture's segment `video` with `audio` put in; as it is when the
    /// audio can't be.
    pub(super) fn join(&mut self, video: &[u8], picture: Timed, audio: &[Sound]) -> Vec<u8> {
        self.measure(audio, picture);
        match self.join.join(video, audio) {
            Ok(joined) => joined,
            Err(Unsupported(why)) => {
                self.give_up(why);
                video.to_vec()
            }
        }
    }

    fn give_up(&mut self, why: &str) {
        tracing::warn!("a live channel's separate audio can't be played: {why}");
        self.given_up = true;
    }
}

/// How far a rendition was read.
#[derive(Clone, Copy)]
pub(super) struct ReadSoFar {
    at: Position,
    contents: Contents,
}

/// An audio segment read, and whether it follows the last one read: one
/// that doesn't (after a gap or a pause) isn't timed from it.
pub(super) struct Sound {
    data: Vec<u8>,
    timed: Timed,
    follows: bool,
    /// Seconds the one it follows lasts longer than its duration says.
    longer: f64,
}

impl Sound {
    /// The `segment`, read after `last`.
    fn new(data: Vec<u8>, segment: &Segment, last: Option<Timed>) -> Self {
        let (timestamp, packets) = id3_timestamp(&data);
        let starts = timestamp.or_else(|| first_pts(packets, |id| !is_video_stream(id)));
        let timed = Timed { sequence: segment.sequence, starts, duration: segment.duration };
        let follows = last.is_some_and(|last| last.is_before(&timed));
        Self { data, timed, follows, longer: last.and_then(|last| last.longer(&timed)).unwrap_or(0.0) }
    }

    /// Whether it's over by `starts`, give or take what's [`rounded`].
    fn ends_before(&self, starts: u64) -> bool {
        let Timed { starts: Some(from), duration, .. } = self.timed else { return false };
        (0.0..=APART_AT_MOST).contains(&(apart(starts, from) - duration + rounded(duration)))
    }
}

/// Seconds a segment of sound may be shorter than its `duration` says: a few
/// frames, as it's cut where one ends. One in whole seconds may be rounded, by
/// half a one.
fn rounded(duration: f64) -> f64 {
    let at_most = if duration.fract() == 0.0 { 0.5 } else { 0.1 };
    (duration / 4.0).min(at_most)
}

/// When a segment of the picture starts, by its first timestamp, which is
/// near its start: one without isn't read to its end for it.
pub(super) fn picture_starts(video: &[u8]) -> Option<u64> {
    let start = &video[..video.len().min(TIMED_WITHIN)];
    first_pts(&start[ts_sync(start)?..], is_video_stream)
}

/// The seconds from timestamp `b` to `a`, below 0 when `a` is the earlier:
/// they wrap, so it's the shorter way round.
fn apart(a: u64, b: u64) -> f64 {
    let on = a.wrapping_sub(b) & TIME_MASK;
    let back = b.wrapping_sub(a) & TIME_MASK;
    if on <= back { on as f64 / 90_000.0 } else { -(back as f64) / 90_000.0 }
}

/// The first presentation timestamp in MPEG-TS of a stream whose id
/// `wanted` takes.
fn first_pts(data: &[u8], wanted: impl Fn(u8) -> bool) -> Option<u64> {
    data.as_chunks::<TS_PACKET>().0.iter().filter(|p| p[0] == TS_SYNC && p[1] & 0x40 != 0).find_map(|p| {
        let pes = ts_payload(p)?.first_chunk::<14>()?;
        // A PES header with a timestamp in it.
        let timed = pes[..3] == [0, 0, 1] && wanted(pes[3]) && pes[6] & 0xc0 == 0x80 && pes[7] & 0x80 != 0;
        timed.then(|| read_pts(&pes[9..]))
    })
}

pub(super) fn read_pts(p: &[u8]) -> u64 {
    u64::from(p[0] & 0x0e) << 29
        | u64::from(p[1]) << 22
        | u64::from(p[2] & 0xfe) << 14
        | u64::from(p[3]) << 7
        | u64::from(p[4]) >> 1
}

/// How long a request may take to be done by `by`: `wait`, or what is left
/// if that is less; `None` when too little is left to start one.
fn within(wait: Duration, by: Duration, now: Duration) -> Option<Duration> {
    let left = by.checked_sub(now)?;
    (left >= MIN_REQUEST).then(|| wait.min(left))
}

/// Why a rendition's audio can't be put in: it is no longer read.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unsupported(pub &'static str);

/// Puts a rendition's audio segments into the picture's, segment after
/// segment, keeping what it learned of the streams between them.
#[derive(Default)]
pub(super) struct Join {
    /// The picture's PMT PID, from its PAT.
    pmt_pid: Option<u16>,
    /// The PID the audio goes out on, chosen free in the picture's PMT.
    pid: Option<u16>,
    /// The audio's stream type and descriptors, for the PMT: known from its
    /// first segment.
    stream: Option<(u8, Vec<u8>)>,
    /// The audio packets' continuity counter.
    continuity: u8,
    /// The timestamp after the last packed audio frame, for a segment
    /// without one of its own.
    next_pts: Option<u64>,
    /// Packed audio segments without a timestamp, before any had one.
    untimed: u32,
    /// The picture carries audio of its own: nothing is put in.
    own_audio: bool,
}

impl Join {
    /// Whether the rendition is still wanted.
    pub(super) fn wanted(&self) -> bool {
        !self.own_audio
    }

    /// The picture's segment `video` with the audio segments `audio` put in.
    pub(super) fn join(&mut self, video: &[u8], audio: &[Sound]) -> Result<Vec<u8>, Unsupported> {
        let Some(start) = ts_sync(video) else { return Ok(video.to_vec()) };
        let packets = video[start..].as_chunks::<TS_PACKET>().0;
        self.read_tables(packets)?;
        if self.own_audio {
            return Ok(video.to_vec());
        }
        let Some(pid) = self.pid else { return Ok(video.to_vec()) };
        let mut sound = Vec::new();
        for segment in audio {
            if !segment.follows {
                self.next_pts = None;
            }
            self.audio_packets(&segment.data, pid, &mut sound)?;
        }
        let mut out = Vec::with_capacity(video.len() + sound.len() * TS_PACKET);
        out.extend_from_slice(&video[..start]);
        // From the first of the picture on, which is its keyframe: a viewer who
        // joins there has all of the sound.
        let first = packets.iter().position(starts_pes).unwrap_or(0);
        let (n, m) = (packets.len() - first, sound.len());
        let mut given = 0;
        for (i, packet) in packets.iter().enumerate() {
            match self.with_audio(packet, pid)? {
                Some(pmt) => out.extend_from_slice(&pmt),
                None => out.extend_from_slice(packet),
            }
            while given * n < i.saturating_sub(first) * m {
                out.extend_from_slice(&sound[given]);
                given += 1;
            }
        }
        for packet in &sound[given..] {
            out.extend_from_slice(packet);
        }
        out.extend_from_slice(&video[start + packets.len() * TS_PACKET..]);
        Ok(out)
    }

    /// Reads the picture's PAT and PMT: the PID to put the audio on, and
    /// whether it has audio of its own.
    fn read_tables(&mut self, packets: &[Packet]) -> Result<(), Unsupported> {
        for packet in packets {
            if packet[0] != TS_SYNC || packet[1] & 0x40 == 0 {
                continue;
            }
            let pid = packet_pid(packet);
            if pid == 0 {
                self.pmt_pid = pmt_pid(packet).or(self.pmt_pid);
            } else if Some(pid) == self.pmt_pid {
                let Some(pmt) = Pmt::read(packet) else {
                    if pmt_spans(packet) {
                        return Err(Unsupported("its picture's PMT spans several packets"));
                    }
                    continue;
                };
                if pmt.streams.iter().any(Stream::is_audio) {
                    self.own_audio = true;
                    return Ok(());
                }
                if self.pid.is_none_or(|p| pmt.streams.iter().any(|s| s.pid == p)) {
                    let taken = |p: u16| p == pid || p == pmt.pcr_pid || pmt.streams.iter().any(|s| s.pid == p);
                    self.pid = (0x100..0x1fff).find(|&p| !taken(p));
                }
            }
        }
        Ok(())
    }

    /// A PMT packet of the picture with the audio stream named in it; `None`
    /// for any other packet, or before the audio's stream is known.
    fn with_audio(&self, packet: &Packet, pid: u16) -> Result<Option<Packet>, Unsupported> {
        if packet[1] & 0x40 == 0 || Some(packet_pid(packet)) != self.pmt_pid {
            return Ok(None);
        }
        let Some((stream_type, descriptors)) = &self.stream else { return Ok(None) };
        let Some(at) = section_at(packet) else { return Ok(None) };
        let section = &packet[at..];
        if section.len() < 12 || section[0] != 0x02 {
            return Ok(None);
        }
        if section[6] != 0 || section[7] != 0 {
            return Err(Unsupported("its picture's PMT has several sections"));
        }
        let length = usize::from(u16::from(section[1] & 0x0f) << 8 | u16::from(section[2]));
        if length < 13 || 3 + length > section.len() {
            return Ok(None);
        }
        // Where the CRC is: the new stream goes there, the CRC after it.
        let crc_at = at + 3 + length - 4;
        let mut entry = vec![*stream_type, 0xe0 | (pid >> 8) as u8, pid as u8];
        entry.extend_from_slice(&[0xf0 | (descriptors.len() >> 8) as u8, descriptors.len() as u8]);
        entry.extend_from_slice(descriptors);
        if crc_at + entry.len() + 4 > TS_PACKET {
            return Err(Unsupported("its picture's PMT has no room for another stream"));
        }
        let mut out = *packet;
        out[crc_at..crc_at + entry.len()].copy_from_slice(&entry);
        let length = length + entry.len();
        out[at + 1] = (section[1] & 0xf0) | (length >> 8) as u8;
        out[at + 2] = length as u8;
        let end = crc_at + entry.len();
        let crc = crc32(&out[at..end]);
        out[end..end + 4].copy_from_slice(&crc.to_be_bytes());
        Ok(Some(out))
    }

    /// One audio segment's packets, on `pid`.
    fn audio_packets(&mut self, segment: &[u8], pid: u16, out: &mut Vec<Packet>) -> Result<(), Unsupported> {
        let (timestamp, data) = id3_timestamp(segment);
        if data.len() >= TS_PACKET && data[0] == TS_SYNC && ts_sync(data) == Some(0) {
            self.ts_audio(data, pid, out)
        } else if is_adts(data) {
            self.adts_audio(data, timestamp, pid, out)
        } else if data.is_empty() {
            Ok(())
        } else {
            Err(Unsupported("its audio is neither AAC nor MPEG-TS"))
        }
    }

    /// Audio in MPEG-TS: its first audio stream's packets, moved to `pid`.
    fn ts_audio(&mut self, data: &[u8], pid: u16, out: &mut Vec<Packet>) -> Result<(), Unsupported> {
        let packets = data.as_chunks::<TS_PACKET>().0;
        let mut pmt_at = None;
        let mut source = None;
        for packet in packets.iter().filter(|p| p[0] == TS_SYNC && p[1] & 0x40 != 0) {
            let at = packet_pid(packet);
            if at == 0 {
                pmt_at = pmt_pid(packet).or(pmt_at);
            } else if Some(at) == pmt_at
                && let Some(pmt) = Pmt::read(packet)
            {
                source = pmt.streams.into_iter().find(Stream::is_audio);
                break;
            }
        }
        let Some(source) = source else {
            return Err(Unsupported("its audio segments name no audio stream"));
        };
        self.stream = Some((source.kind, source.descriptors));
        for packet in packets.iter().filter(|p| p[0] == TS_SYNC && packet_pid(*p) == source.pid) {
            let mut p = *packet;
            // The clock is the picture's: another beside it would be taken
            // for it by a reader that doesn't look whose it is.
            if p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x18 != 0 {
                p[5] &= 0xe0;
                let end = (5 + usize::from(p[4])).min(TS_PACKET);
                p[6..end].fill(0xff);
            }
            p[1] = (p[1] & 0xe0) | (pid >> 8) as u8;
            p[2] = pid as u8;
            if p[3] & 0x10 != 0 {
                p[3] = (p[3] & 0xf0) | self.continuity;
                self.continuity = (self.continuity + 1) & 0x0f;
            } else {
                p[3] = (p[3] & 0xf0) | (self.continuity.wrapping_sub(1) & 0x0f);
            }
            push(out, p)?;
        }
        Ok(())
    }

    /// Packed ADTS AAC: each frame a PES packet of its own, timed from the
    /// segment's timestamp (or the last segment's end) by the frames before.
    fn adts_audio(
        &mut self,
        mut data: &[u8],
        timestamp: Option<u64>,
        pid: u16,
        out: &mut Vec<Packet>,
    ) -> Result<(), Unsupported> {
        let Some(mut pts) = timestamp.or(self.next_pts) else {
            // Nothing to time it by: left out, unless none ever is.
            self.untimed += 1;
            if self.untimed >= UNTIMED {
                return Err(Unsupported("its audio segments carry no timestamp"));
            }
            return Ok(());
        };
        self.stream = Some((ADTS_AAC, Vec::new()));
        // Samples since `pts`, at `rate`: exact however many frames.
        let (mut samples, mut rate) = (0u64, 0u64);
        let mut pes = Vec::new();
        while is_adts(data) {
            let length = usize::from(data[3] & 0x03) << 11 | usize::from(data[4]) << 3 | usize::from(data[5] >> 5);
            let Some(frame_rate) = mpegts::sample_rate(data[2] >> 2 & 0x0f).map(u64::from) else { break };
            if length < 7 || length > data.len() {
                break;
            }
            if frame_rate != rate {
                // A new rate counts from where the old one got to.
                pts += (samples * SECOND).checked_div(rate).unwrap_or(0);
                (samples, rate) = (0, frame_rate);
            }
            let at = (pts + samples * SECOND / rate) & TIME_MASK;
            pes.clear();
            mpegts::pes_header(&mut pes, AUDIO_STREAM_ID, at, None, Some(length));
            pes.extend_from_slice(&data[..length]);
            mpegts::cut(&pes, pid, &mut self.continuity, None, |packet| push(out, packet))?;
            samples += AAC_SAMPLES * (u64::from(data[6] & 0x03) + 1);
            data = &data[length..];
        }
        if let Some(elapsed) = (samples * SECOND).checked_div(rate) {
            self.next_pts = Some((pts + elapsed) & TIME_MASK);
        }
        Ok(())
    }
}

/// Whether the packet starts a PES packet, not a table.
fn starts_pes(packet: &Packet) -> bool {
    packet[1] & 0x40 != 0 && ts_payload(packet).is_some_and(|payload| payload.starts_with(&[0, 0, 1]))
}

/// One more audio packet for a segment of the picture, [`ROUND_PACKETS`] at
/// most.
fn push(out: &mut Vec<Packet>, packet: Packet) -> Result<(), Unsupported> {
    if out.len() >= ROUND_PACKETS {
        return Err(Unsupported("its audio is far larger than sound can be"));
    }
    out.push(packet);
    Ok(())
}

/// What a PMT section says: the PCR's PID and its streams.
struct Pmt {
    pcr_pid: u16,
    streams: Vec<Stream>,
}

struct Stream {
    kind: u8,
    pid: u16,
    descriptors: Vec<u8>,
}

impl Stream {
    /// MPEG-1 and -2 audio, AAC (ADTS and LATM), AC-3 and E-AC-3; or private
    /// data that DVB's descriptors say is AC-3, E-AC-3, DTS or AAC.
    fn is_audio(&self) -> bool {
        match self.kind {
            0x03 | 0x04 | 0x0f | 0x11 | 0x81 | 0x87 => true,
            0x06 => descriptor_tags(&self.descriptors).any(|tag| matches!(tag, 0x6a | 0x7a | 0x7b | 0x7c)),
            _ => false,
        }
    }
}

impl Pmt {
    /// From a packet holding the start of a PMT; `None` for one that isn't
    /// whole in it.
    fn read(packet: &[u8]) -> Option<Self> {
        let section = packet.get(section_at(packet)?..)?;
        if *section.first()? != 0x02 {
            return None;
        }
        let length = usize::from(u16::from(*section.get(1)? & 0x0f) << 8 | u16::from(*section.get(2)?));
        let section = section.get(..3 + length)?;
        let pcr_pid = u16::from(*section.get(8)? & 0x1f) << 8 | u16::from(*section.get(9)?);
        let info = usize::from(u16::from(*section.get(10)? & 0x0f) << 8 | u16::from(*section.get(11)?));
        let mut rest = section.get(12 + info..section.len().checked_sub(4)?)?;
        let mut streams = Vec::new();
        while rest.len() >= 5 {
            let pid = u16::from(rest[1] & 0x1f) << 8 | u16::from(rest[2]);
            let info = usize::from(u16::from(rest[3] & 0x0f) << 8 | u16::from(rest[4]));
            let descriptors = rest.get(5..5 + info)?.to_vec();
            streams.push(Stream { kind: rest[0], pid, descriptors });
            rest = &rest[5 + info..];
        }
        Some(Self { pcr_pid, streams })
    }
}

/// Where the table section a packet starts begins in it, after its pointer
/// field; `None` for a packet with no room for one.
fn section_at(packet: &[u8]) -> Option<usize> {
    let payload = ts_payload(packet)?;
    let pointer = usize::from(*payload.first()?);
    let at = packet.len() - payload.len() + 1 + pointer;
    (at < packet.len()).then_some(at)
}

/// A PMT that goes on in the packets after this one.
fn pmt_spans(packet: &[u8]) -> bool {
    let Some(section) = section_at(packet).map(|at| &packet[at..]) else { return false };
    section.len() >= 3
        && section[0] == 0x02
        && 3 + usize::from(u16::from(section[1] & 0x0f) << 8 | u16::from(section[2])) > section.len()
}

/// The tags of a run of descriptors.
fn descriptor_tags(mut descriptors: &[u8]) -> impl Iterator<Item = u8> + '_ {
    std::iter::from_fn(move || {
        let (&tag, rest) = descriptors.split_first()?;
        let (&length, rest) = rest.split_first()?;
        descriptors = rest.get(usize::from(length)..)?;
        Some(tag)
    })
}

fn packet_pid(packet: &[u8]) -> u16 {
    u16::from(packet[1] & 0x1f) << 8 | u16::from(packet[2])
}

/// An ADTS header starts `data`: its sync word, MPEG layer 0.
fn is_adts(data: &[u8]) -> bool {
    data.len() >= 7 && data[0] == 0xff && data[1] & 0xf6 == 0xf0
}

/// The ID3 tags before packed audio: the timestamp of its first frame, if
/// one gives it, and what follows them.
fn id3_timestamp(mut data: &[u8]) -> (Option<u64>, &[u8]) {
    let mut timestamp = None;
    while data.len() >= 10 && data.starts_with(b"ID3") {
        // A synchsafe size: seven bits a byte. A footer adds ten bytes.
        let size = data[6..10].iter().fold(0usize, |size, &b| size << 7 | usize::from(b & 0x7f));
        let end = (10 + size + if data[5] & 0x10 != 0 { 10 } else { 0 }).min(data.len());
        let tag = &data[10.min(end)..end];
        if let Some(at) = tag.windows(TIMESTAMP_OWNER.len()).position(|w| w == TIMESTAMP_OWNER)
            && let Some(bytes) = tag.get(at + TIMESTAMP_OWNER.len()..at + TIMESTAMP_OWNER.len() + 8)
        {
            timestamp = Some(u64::from_be_bytes(bytes.try_into().unwrap_or_default()) & TIME_MASK);
        }
        data = &data[end..];
    }
    (timestamp, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASTER: &str = "#EXTM3U\n\
        #EXT-X-STREAM-INF:BANDWIDTH=8500800,CODECS=\"avc1.64002a,mp4a.40.2\",RESOLUTION=1920x1080,AUDIO=\"program_audio\",SUBTITLES=\"subs\"\n\
        master1080p.m3u8\n\
        #EXT-X-MEDIA:TYPE=AUDIO,LANGUAGE=\"de\",NAME=\"Clear speech\",AUTOSELECT=YES,DEFAULT=NO,GROUP-ID=\"program_audio\",URI=\"masteraudio2.m3u8\"\n\
        #EXT-X-MEDIA:TYPE=AUDIO,LANGUAGE=\"de\",NAME=\"German\",AUTOSELECT=YES,DEFAULT=YES,CHANNELS=\"2\",GROUP-ID=\"program_audio\",URI=\"masteraudio1.m3u8\"\n\
        #EXT-X-MEDIA:TYPE=SUBTITLES,NAME=\"German\",DEFAULT=YES,GROUP-ID=\"subs\",URI=\"mastersubs.m3u8\"\n";

    #[test]
    fn attributes_are_read_past_quoted_commas() {
        let attrs = "BANDWIDTH=1,CODECS=\"avc1.64002a,mp4a.40.2\",AUDIO=\"aac\",FRAME-RATE=50.000";
        assert_eq!(attribute(attrs, "AUDIO"), Some("aac"));
        assert_eq!(attribute(attrs, "CODECS"), Some("avc1.64002a,mp4a.40.2"));
        assert_eq!(attribute(attrs, "FRAME-RATE"), Some("50.000"));
        assert_eq!(attribute(attrs, "RESOLUTION"), None);
    }

    #[test]
    fn the_default_rendition_of_the_group_is_read() {
        assert_eq!(rendition(MASTER, "program_audio").as_deref(), Some("masteraudio1.m3u8"));
        assert_eq!(rendition(MASTER, "subs"), None);
        assert_eq!(rendition(MASTER, "other"), None);
        // Without a default: one chosen automatically; a rendition without a
        // URI is in the variant.
        let master = "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\",URI=\"x.m3u8\"\n\
                      #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"y\",AUTOSELECT=YES,URI=\"y.m3u8\"\n\
                      #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"b\",NAME=\"z\",DEFAULT=YES\n";
        assert_eq!(rendition(master, "a").as_deref(), Some("y.m3u8"));
        assert_eq!(rendition(master, "b"), None);
    }

    /// The picture's segment `sequence`, of 2 s.
    fn beside(sequence: u64) -> Segment {
        Segment::of(sequence, "", 2.0)
    }

    fn segments(text: &str) -> MediaPlaylist {
        media_playlist(text).unwrap()
    }

    #[test]
    fn audio_is_read_as_far_as_the_picture_goes() {
        let mut r = Rendition::new("http://provider.invalid/a.m3u8".parse().unwrap());
        assert_eq!(r.due(&beside(10), 2), None);
        let text =
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:8\n".to_owned() + &"#EXTINF:2,\na.aac\n".repeat(8);
        r.playlist = Some(segments(&text));
        // It starts where the picture does, when the numbers match.
        r.at.ahead = -2.0;
        let due = r.pick(&beside(10), 2, Aim::default(), &[]).unwrap().segment;
        assert_eq!(due.sequence, 10);
        r.read(&due);
        // Caught up: nothing until the picture goes on.
        assert_eq!(r.due(&beside(11), 2), None);
        r.at.ahead = -60.0;
        assert_eq!(r.due(&beside(11), 2), Some(3));
        // Numbered otherwise: as far behind the live edge as the picture.
        let start = |sequence, behind| {
            let mut r = Rendition::new("http://provider.invalid/a.m3u8".parse().unwrap());
            r.playlist = Some(segments(&text));
            r.at.ahead = -2.0;
            r.pick(&beside(sequence), behind, Aim::default(), &[]).map(|pick| pick.segment.sequence)
        };
        assert_eq!(start(500, 2), Some(13));
        assert_eq!(start(500, 0), Some(15), "a connection made again goes on at the edge");
        // Numbered alike, and not listed yet: it waits for it.
        assert_eq!(start(16, 0), None);
        assert_eq!(start(16, 2), Some(13), "further behind, its numbers are others");
    }

    #[test]
    fn a_segment_that_doesnt_come_gives_way_to_the_one_after_it() {
        let mut r = Rendition::new("http://provider.invalid/a.m3u8".parse().unwrap());
        r.playlist = Some(segments(&("#EXTM3U\n".to_owned() + &"#EXTINF:2,\na.aac\n".repeat(8))));
        (r.at.next, r.at.ahead, r.at.lining_up) = (Some(5), -2.0, None);
        let mut picked = |sequence, asked, hung, failed: &[u64]| {
            (r.at.next, r.at.failing) = (Some(sequence), Some(Failing { sequence, asked, hung }));
            r.pick(&beside(100), 2, Aim::default(), failed).map(|pick| pick.segment.sequence)
        };
        // Asked for once, the next round asks for it alone.
        assert_eq!(picked(5, 1, false, &[]), Some(5));
        assert_eq!(picked(5, 1, false, &[5]), None);
        // It may be there by now, unless it takes all the time there is.
        assert_eq!((picked(5, 2, false, &[]), picked(5, 2, false, &[5])), (Some(5), Some(6)));
        assert_eq!((picked(5, 2, true, &[]), picked(5, 2, true, &[6])), (Some(6), Some(5)));
        assert_eq!((picked(5, 3, true, &[]), picked(5, 3, true, &[6])), (Some(6), Some(7)));
        // A further one each time, should that not come either.
        assert_eq!((picked(5, 2, false, &[5, 6]), picked(5, 3, false, &[5, 6])), (None, Some(7)));
        // The newest is asked for three times, then one after it waited for.
        assert_eq!((picked(7, 2, false, &[]), picked(7, 3, false, &[])), (Some(7), None));
        assert!(r.waits_for_more());
    }

    fn timed(sequence: u64) -> Option<Timed> {
        Some(Timed { sequence, starts: None, duration: 2.0 })
    }

    /// Segment 1 of the sound, read after segment `last`.
    fn sound(data: Vec<u8>, duration: f64, last: Option<u64>) -> Sound {
        Sound::new(data, &Segment::of(1, "", duration), last.and_then(timed))
    }

    #[test]
    fn audio_read_for_a_picture_that_didnt_come_is_read_again() {
        let mut r = Rendition::new("http://provider.invalid/a.m3u8".parse().unwrap());
        (r.at.next, r.at.last, r.at.ahead) = (Some(8), timed(7), 0.5);
        let read = r.read_so_far();
        (r.at.next, r.at.last, r.at.ahead) = (Some(9), timed(8), 0.4);
        r.go_back(read);
        assert_eq!((r.at.next, r.at.last, r.at.ahead), (Some(8), timed(7), 0.5));
        // Let be meanwhile: it's picked up at its live edge all the same.
        for _ in 0..FAILURES {
            r.failed(Duration::from_secs(100), "timed out");
        }
        r.go_back(read);
        assert_eq!((r.at.next, r.at.last, r.at.ahead), (None, None, 0.0));
    }

    #[test]
    fn sound_ends_by_the_picture_give_or_take_its_cut_and_rounding() {
        // It starts at 0.
        let ends_before =
            |duration, seconds: f64| sound(id3(0), duration, None).ends_before((seconds * 90_000.0) as u64);
        // 5.76 s, said exactly, or rounded; cut a frame late.
        assert!(ends_before(5.76, 5.76) && ends_before(6.0, 5.76) && ends_before(5.78, 5.76));
        assert!(!ends_before(5.76, 5.5) && !ends_before(6.0, 5.4) && !ends_before(0.2, 0.1));
        // Not on the picture's clock.
        assert!(!ends_before(6.0, 600.0));
    }

    #[test]
    fn audio_that_keeps_failing_is_let_be_and_picked_up_again() {
        let mut r = Rendition::new("http://provider.invalid/a.m3u8".parse().unwrap());
        (r.at.next, r.at.ahead) = (Some(5), -4.0);
        let now = Duration::from_secs(100);
        r.failed(now, "timed out");
        r.failed(now, "timed out");
        assert!(r.active(now));
        r.playlist = Some(segments("#EXTM3U\n#EXTINF:2,\na.aac\n"));
        r.failed(now, "timed out");
        assert!(!r.active(now) && r.wanted());
        // Picked up at its live edge, not where it stopped: from a playlist
        // read after the pause, and not timed from before it.
        assert_eq!((r.at.next, r.at.last, r.at.ahead), (None, None, 0.0));
        assert!(r.playlist.is_none() && r.due(&beside(5), 2).is_none());
        assert!(r.active(now + PAUSE));
    }

    fn packet(pid: u16, start: bool, payload: &[u8]) -> Packet {
        let mut p = [0xff; TS_PACKET];
        p[..4].copy_from_slice(&[TS_SYNC, if start { 0x40 } else { 0 } | (pid >> 8) as u8, pid as u8, 0x10]);
        p[4..4 + payload.len()].copy_from_slice(payload);
        p
    }

    fn section(table: u8, body: &[u8]) -> Vec<u8> {
        let length = body.len() + 4;
        let mut s = vec![table, 0xb0 | (length >> 8) as u8, length as u8];
        s.extend_from_slice(body);
        let crc = crc32(&s);
        s.extend_from_slice(&crc.to_be_bytes());
        [vec![0], s].concat()
    }

    fn pat(pmt: u16) -> Packet {
        packet(0, true, &section(0, &[0, 1, 0xc1, 0, 0, 0, 1, 0xe0 | (pmt >> 8) as u8, pmt as u8]))
    }

    fn pmt_body(streams: &[(u8, u16, &[u8])]) -> Vec<u8> {
        let mut body = vec![0, 1, 0xc1, 0, 0, 0xe0 | (streams[0].1 >> 8) as u8, streams[0].1 as u8, 0xf0, 0];
        for &(kind, pid, descriptors) in streams {
            body.extend_from_slice(&[kind, 0xe0 | (pid >> 8) as u8, pid as u8, 0xf0, descriptors.len() as u8]);
            body.extend_from_slice(descriptors);
        }
        body
    }

    /// A PMT with PCR on the first stream.
    fn pmt(pid: u16, streams: &[(u8, u16)]) -> Packet {
        let streams: Vec<_> = streams.iter().map(|&(kind, pid)| (kind, pid, &[][..])).collect();
        packet(pid, true, &section(2, &pmt_body(&streams)))
    }

    fn streams(packet: &[u8]) -> Vec<(u8, u16)> {
        Pmt::read(packet).unwrap().streams.iter().map(|s| (s.kind, s.pid)).collect()
    }

    fn adts(rate_index: u8, payload: &[u8]) -> Vec<u8> {
        let length = 7 + payload.len();
        let mut frame = vec![
            0xff,
            0xf1,
            0x40 | (rate_index << 2),
            0x80 | (length >> 11) as u8,
            (length >> 3) as u8,
            ((length & 7) << 5) as u8 | 0x1f,
            0xfc,
        ];
        frame.extend_from_slice(payload);
        frame
    }

    fn id3(pts: u64) -> Vec<u8> {
        let mut frame = TIMESTAMP_OWNER.to_vec();
        frame.extend_from_slice(&pts.to_be_bytes());
        let mut tag = b"ID3\x04\0\0".to_vec();
        let size = 10 + frame.len();
        tag.extend_from_slice(&[0, 0, 0, size as u8]);
        tag.extend_from_slice(b"PRIV");
        tag.extend_from_slice(&[0, 0, 0, frame.len() as u8, 0, 0]);
        tag.extend_from_slice(&frame);
        tag
    }

    fn heard(data: Vec<u8>) -> Sound {
        sound(data, 2.0, Some(0))
    }

    fn packets(data: &[u8]) -> Vec<Packet> {
        data.as_chunks::<TS_PACKET>().0.to_vec()
    }

    /// The timestamps of the PES packets on `pid`.
    fn timestamps(out: &[Packet], pid: u16) -> Vec<u64> {
        out.iter()
            .filter(|p| packet_pid(*p) == pid && p[1] & 0x40 != 0)
            .map(|p| {
                let pes = ts_payload(p).unwrap();
                read_pts(&pes[9..14])
            })
            .collect()
    }

    #[test]
    fn packed_aac_goes_into_the_picture_named_in_its_pmt() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100)]), packet(0x100, true, &[0, 0, 1, 0xe0])].concat();
        let video = [video, packet(0x100, false, &[]).repeat(3)].concat();
        let audio = [id3(90_000), adts(3, &[1; 300]), adts(3, &[2; 10])].concat();
        let mut join = Join::default();
        let out = packets(&join.join(&video, &[heard(audio)]).unwrap());

        // The PMT names an audio stream on a free PID, with a good CRC.
        assert_eq!(streams(&out[1]), [(0x1b, 0x100), (ADTS_AAC, 0x101)]);
        let section = &out[1][5..5 + 3 + 23];
        assert_eq!(crc32(section), 0);

        // Each frame is a PES packet with its timestamp: 1024 samples at
        // 48 kHz apart. The first spans two packets, the last filled out.
        let sound: Vec<_> = out.iter().filter(|p| packet_pid(*p) == 0x101).collect();
        assert_eq!(sound.len(), 3);
        assert_eq!(sound.iter().map(|p| p[3] & 0x0f).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(&sound[0][4..8], &[0, 0, 1, AUDIO_STREAM_ID]);
        assert_eq!(timestamps(&out, 0x101), [90_000, 90_000 + 1920]);
        assert_eq!(sound[1][1] & 0x40, 0);
        let last = sound[2];
        assert_eq!(last[3] & 0x30, 0x30);
        let pes = &last[5 + usize::from(last[4])..];
        assert_eq!(&pes[14..21], &adts(3, &[2; 10])[..7]);

        // Spread among the picture's packets once its first has started, where
        // a viewer who joins does, the picture's order kept.
        let at: Vec<_> = out.iter().map(|p| packet_pid(p)).collect();
        assert_eq!(at, [0, 0x1000, 0x100, 0x100, 0x101, 0x100, 0x101, 0x100, 0x101]);
        assert_eq!(out[2], packets(&video)[2]);

        // A segment without a timestamp follows on from the last.
        let out = packets(&join.join(&video, &[heard(adts(3, &[3; 10]))]).unwrap());
        let sound: Vec<_> = out.iter().filter(|p| packet_pid(*p) == 0x101).collect();
        assert_eq!(sound[0][3] & 0x0f, 3);
        assert_eq!(timestamps(&out, 0x101), [90_000 + 2 * 1920]);
    }

    #[test]
    fn timestamps_wrap_at_33_bits() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100)])].concat();
        let audio = [id3(TIME_MASK - 959), adts(3, &[0; 4]), adts(3, &[0; 4])].concat();
        let mut join = Join::default();
        let out = packets(&join.join(&video, &[heard(audio)]).unwrap());
        assert_eq!(timestamps(&out, 0x101), [TIME_MASK - 959, 960]);
        assert_eq!(join.next_pts, Some(960 + 1920));
    }

    #[test]
    fn a_frame_cut_short_ends_the_segment() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100)])].concat();
        let mut cut = adts(3, &[0; 100]);
        cut.truncate(50);
        let audio = [id3(0), adts(3, &[0; 4]), cut].concat();
        let mut join = Join::default();
        let out = packets(&join.join(&video, &[heard(audio)]).unwrap());
        assert_eq!(timestamps(&out, 0x101), [0]);
        // The next segment goes on from the whole frames.
        assert_eq!(join.next_pts, Some(1920));
    }

    #[test]
    fn audio_in_mpeg_ts_moves_to_a_pid_of_its_own() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100), (0x15, 0x101)])].concat();
        // The audio's stream uses the picture's PID, AC-3 marked the DVB way.
        let audio_pmt = packet(0x1000, true, &section(2, &pmt_body(&[(0x06, 0x100, &[0x6a, 1, 0])])));
        let audio = [pat(0x1000), audio_pmt, packet(0x100, true, &[0, 0, 1, 0xbd])].concat();
        let mut join = Join::default();
        let out = packets(&join.join(&video, &[heard(audio)]).unwrap());
        assert_eq!(streams(&out[1]), [(0x1b, 0x100), (0x15, 0x101), (0x06, 0x102)]);
        // Its descriptor goes with it.
        assert_eq!(Pmt::read(&out[1]).unwrap().streams[2].descriptors, [0x6a, 1, 0]);
        assert_eq!(out.len(), 3);
        assert_eq!(packet_pid(&out[2]), 0x102);
        assert_eq!(&out[2][4..8], &[0, 0, 1, 0xbd]);
    }

    #[test]
    fn a_picture_with_sound_of_its_own_keeps_it() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100), (0x0f, 0x101)])].concat();
        let mut join = Join::default();
        assert_eq!(join.join(&video, &[heard(adts(3, &[0; 4]))]).unwrap(), video);
        assert!(!join.wanted());
        // AC-3 marked the DVB way is sound too; teletext isn't.
        let teletext = packet(0x1000, true, &section(2, &pmt_body(&[(0x1b, 0x100, &[]), (0x06, 0x101, &[0x56, 0])])));
        let mut join = Join::default();
        join.join(&[pat(0x1000), teletext].concat(), &[heard([id3(0), adts(3, &[0; 4])].concat())]).unwrap();
        assert!(join.wanted());
        let ac3 = packet(0x1000, true, &section(2, &pmt_body(&[(0x1b, 0x100, &[]), (0x06, 0x101, &[0x6a, 1, 0])])));
        let video = [pat(0x1000), ac3].concat();
        let mut join = Join::default();
        assert_eq!(join.join(&video, &[heard(adts(3, &[0; 4]))]).unwrap(), video);
        assert!(!join.wanted());
    }

    #[test]
    fn audio_that_cant_be_put_in_is_said() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100)])].concat();
        let mut join = Join::default();
        assert!(join.join(&video, &[heard(b"not audio".to_vec())]).is_err());
        // Packed AAC needs a timestamp to start from: a segment or two
        // without is left out, then the rendition is given up.
        let mut join = Join::default();
        for _ in 1..UNTIMED {
            assert_eq!(join.join(&video, &[heard(adts(3, &[0; 4]))]).unwrap(), video);
        }
        assert!(join.join(&video, &[heard(adts(3, &[0; 4]))]).is_err());
        // Tiny frames, each a packet, are bounded.
        let flood = [id3(0), adts(3, &[]).repeat(ROUND_PACKETS + 1)].concat();
        assert!(Join::default().join(&video, &[heard(flood)]).is_err());
    }

    #[test]
    fn a_pmt_with_no_room_is_said() {
        // One spanning packets.
        let mut long = pmt(0x1000, &[(0x1b, 0x100)]);
        long[6] = 0xb0 | 1;
        long[7] = 0;
        let video = [pat(0x1000), long].concat();
        let audio = [id3(0), adts(3, &[0; 4])].concat();
        assert!(Join::default().join(&video, &[heard(audio.clone())]).is_err());
        // One filling its packet.
        let full = packet(0x1000, true, &section(2, &pmt_body(&[(0x1b, 0x100, &[0x52; 160])])));
        let video = [pat(0x1000), full].concat();
        assert!(Join::default().join(&video, &[heard(audio)]).is_err());
    }

    #[test]
    fn a_pmt_packet_with_no_payload_left_is_passed_on() {
        // An adaptation field filling the packet: no pointer field to read.
        let mut empty = [0xff; TS_PACKET];
        empty[..6].copy_from_slice(&[TS_SYNC, 0x40 | 0x10, 0x00, 0x30, 183, 0]);
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100)]), empty].concat();
        let mut join = Join::default();
        let out = join.join(&video, &[heard([id3(0), adts(3, &[0; 4])].concat())]).unwrap();
        assert!(packets(&out).contains(&empty));
        assert_eq!(section_at(&empty), None);
        assert!(Pmt::read(&empty).is_none());
    }

    #[test]
    fn requests_end_by_the_rounds_deadline() {
        let now = Duration::from_secs(100);
        let wait = Duration::from_secs(4);
        assert_eq!(within(wait, now + Duration::from_secs(10), now), Some(wait));
        assert_eq!(within(wait, now + Duration::from_secs(1), now), Some(Duration::from_secs(1)));
        // Too little left, or none: no request.
        assert_eq!(within(wait, now + Duration::from_millis(100), now), None);
        assert_eq!(within(wait, now, now + Duration::from_secs(1)), None);
    }

    #[test]
    fn a_picture_with_sound_of_its_own_doesnt_wait_for_the_rendition() {
        let mut r = Rendition::new("http://provider.invalid/a.m3u8".parse().unwrap());
        assert!(r.active(Duration::ZERO));
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100), (0x0f, 0x101)])].concat();
        assert!(r.is_first(&video) && !r.is_first(&video));
        assert!(!r.active(Duration::ZERO) && !r.wanted());
    }

    #[test]
    fn audio_after_a_gap_isnt_timed_from_before_it() {
        let video = [pat(0x1000), pmt(0x1000, &[(0x1b, 0x100)])].concat();
        let mut join = Join::default();
        join.join(&video, &[heard([id3(0), adts(3, &[0; 4])].concat())]).unwrap();
        assert_eq!(join.next_pts, Some(1920));
        // A segment without a timestamp after a gap is left out.
        let gap = sound(adts(3, &[0; 4]), 2.0, None);
        assert_eq!(join.join(&video, &[gap]).unwrap().len(), video.len());
        assert_eq!(join.next_pts, None);
    }
}
