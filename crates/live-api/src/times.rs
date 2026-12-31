//! Keeps the times of an MPEG-TS stream running on when its provider's clock
//! starts again partway: at a break the provider makes in it, or once it's
//! connected to again. Left as they are, they say the stream goes back, which
//! a player may freeze at, and a recording is hours too long: FFmpeg takes a
//! step back for the times' own wrap at 33 bits, 26 hours on.
//!
//! What comes after a break is moved to follow on from what came before it.
//! The bytes stay as they came up to the first break, and after it only the
//! times in them change (PTS, DTS and the program clock).
//!
//! - Each stream of the program (its picture, its sound) goes by an offset of
//!   its own, as they may meet the break a moment apart: the first past it
//!   starts a new offset, and the others take that once their times are near
//!   those of the first. So picture and sound stay as far apart as the
//!   provider has them. A stream with little in it, as text has, may stay on
//!   the clock from before a break long after it: the others don't go back to
//!   that.
//! - The times' wrap at 33 bits is no break: times are compared the shorter
//!   way round, and wrap as they did.
//! - A small step back (what a new connection sends again) and a gap of less
//!   than a minute (segments that didn't come) aren't breaks either: the clock
//!   is the same, and the picture and the sound may not step together.
//! - One time far from the others may be damaged. A stream goes by it once its
//!   next time is near it too.

use std::cmp::{Ordering, Reverse};
use std::collections::BTreeMap;

use crate::mpegts::{SECOND, TIME_MASK, apart, clock_in, read_clock, read_time, write_clock, write_time};
use crate::ts::{self, PACKET, SYNC};

/// A step back of this much is a break: what FFmpeg takes for one.
const BACK: i64 = 10 * SECOND as i64;
/// So is one forward of this much. Less is a gap. A stream that's new, or
/// was silent, may be this far from the others either way, as sound that
/// comes late is.
const ON: i64 = 60 * SECOND as i64;
/// Within this of the time due by the newest clock, a stream is on that one:
/// the clocks on either side of a break are further apart.
const NEAR: i64 = BACK / 2;
/// A time further on than this from the latest is a leap, and may be damaged.
const LEAP: i64 = SECOND as i64;
/// How long a frame lasts, until two say.
const FRAME: u64 = SECOND / 25;
/// The most held of a stream, for the rest of a header cut between packets.
const HELD_AT_MOST: usize = 64 * PACKET;
/// The most streams followed, far more than a channel has. The one heard from
/// longest ago gives way to another.
const STREAMS_AT_MOST: usize = 64;
/// The packets in a row that tell MPEG-TS from other bytes.
const SURE: usize = 4;
/// The bytes of a PES packet's header up to the end of its times.
const HEADER: usize = 19;

/// Moves the times of the stream it's given, chunk after chunk.
#[derive(Debug, Default)]
pub struct Times {
    /// Packets were found: the next one starts where the last one ended.
    synced: bool,
    /// The end of the last chunk, until the rest of its packet comes, or
    /// enough to tell that it's one.
    held: Vec<u8>,
    /// The program's streams, by their PIDs.
    streams: BTreeMap<u16, Stream>,
    /// The program clock.
    clock: Option<Stream>,
    /// The latest time handed on.
    now: Option<u64>,
    /// How many breaks there were: the newest clock's turn.
    breaks: u64,
}

/// A clock the provider's times are by, from one break to the next.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Clock {
    /// Added to each time by it.
    offset: u64,
    /// Which it is: a break's is the highest yet.
    turn: u64,
}

impl Clock {
    fn moved(self, t: u64) -> u64 {
        t.wrapping_add(self.offset) & TIME_MASK
    }
}

/// How a stream's times are moved.
#[derive(Debug, Clone, Copy)]
struct Stream {
    clock: Clock,
    /// The last, as the provider gave it.
    last: u64,
    /// [`Times::now`] by the last.
    heard: u64,
    /// How far it was from the one before.
    step: u64,
    /// The others don't go by its clock: its last time came again, so it's on
    /// none, or came late, so it may be the first past a break.
    unsure: bool,
    /// A time far from the last that came after it, and its clock. They're
    /// the stream's own once another is near.
    leap: Option<(u64, Clock)>,
}

impl Stream {
    /// One whose first time is `t`, left as it is.
    fn new(t: u64, now: u64) -> Self {
        Self { clock: Clock::default(), last: t, heard: now, step: FRAME, unsure: false, leap: None }
    }

    /// How far `t` is from the time that would be due by `now`.
    fn off(&self, t: u64, now: u64) -> i64 {
        apart(t, self.last.wrapping_add(now).wrapping_sub(self.heard))
    }

    /// The same of the leap, with its clock, if `t` is nearer that.
    fn off_leap(&self, t: u64, now: u64) -> Option<(i64, Clock)> {
        let (at, clock) = self.leap?;
        let off = apart(t, at);
        (off.abs() < self.off(t, now).abs()).then_some((off, clock))
    }

    /// How far `t` is from the nearer of the two, and its clock.
    fn near(&self, t: u64, now: u64) -> (i64, Clock) {
        self.off_leap(t, now).unwrap_or((self.off(t, now), self.clock))
    }

    /// The next time is `t`.
    fn goes_on(&mut self, t: u64, now: u64) {
        let step = apart(t, self.last);
        if (1..=SECOND as i64).contains(&step) {
            self.step = step.unsigned_abs();
        }
        (self.last, self.heard) = (t, now);
    }
}

impl Times {
    /// Those that `end`, what was handed on last, leaves off at, for another
    /// feed to go on from. Any stream may come first in it, so only times that
    /// ran on from one before say where that is.
    pub fn after(end: &[u8]) -> Self {
        let mut times = Self::default();
        let mut lasts = BTreeMap::new();
        let mut at = 0;
        while let Some(skip) = packets(&end[at..]) {
            at += skip;
            while end.len() - at >= PACKET && end[at] == SYNC {
                if let Header::Timed { pts, dts } = Header::read(end, at) {
                    let t = read_time(dts.unwrap_or(pts).map(|i| end[i]));
                    let last = lasts.insert(ts::packet_pid(&end[at..]), t);
                    let runs_on = last.is_some_and(|last| (1..BACK).contains(&apart(t, last)));
                    if runs_on && times.now.is_none_or(|now| apart(t, now) > 0) {
                        times.now = Some(t);
                    }
                }
                let packet = &end[at..at + PACKET];
                if let Some(field) = clock_in(packet).and_then(|at| packet[at].first_chunk()) {
                    let t = read_clock(*field);
                    times.clock = Some(Stream::new(t, t));
                }
                at += PACKET;
            }
            if end.len() - at < PACKET {
                break;
            }
        }
        times
    }

    /// `chunk` as it's handed on: whole packets, so what it ends with may
    /// come with the next. Anything but MPEG-TS stays as it is.
    pub fn follow_on(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut data = std::mem::take(&mut self.held);
        data.extend_from_slice(chunk);
        let mut at = 0;
        while at < data.len() {
            self.synced &= data[at] == SYNC;
            if !self.synced {
                let Some(skip) = packets(&data[at..]) else { return data };
                at += skip;
                if data.len() - at < SURE * PACKET {
                    break;
                }
                self.synced = true;
            }
            if data.len() - at < PACKET {
                break;
            }
            match Header::read(&data, at) {
                Header::Cut if data.len() - at < HELD_AT_MOST => break,
                Header::Cut | Header::Untimed => {}
                Header::Timed { pts, dts } => self.pes(&mut data, at, pts, dts),
            }
            self.program_clock(&mut data[at..at + PACKET]);
            at += PACKET;
        }
        self.held = data.split_off(at);
        data
    }

    /// Another connection to the same feed follows: what the last one cut
    /// short never comes whole.
    pub fn new_connection(&mut self) {
        self.held.clear();
        self.synced = false;
    }

    /// Another feed follows: whatever its times and streams are, they go on
    /// from here.
    pub fn new_stream(&mut self) {
        self.new_connection();
        self.streams.clear();
    }

    /// Moves the times at `pts` and `dts` of the packet at `at`.
    fn pes(&mut self, data: &mut [u8], at: usize, pts: [usize; 5], dts: Option<[usize; 5]>) {
        let read = |data: &[u8], places: [usize; 5]| read_time(places.map(|i| data[i]));
        // The picture's frames are in the order they're decoded.
        let offset = self.offset(ts::packet_pid(&data[at..]), read(data, dts.unwrap_or(pts)));
        if offset == 0 {
            return;
        }
        for places in [Some(pts), dts].into_iter().flatten() {
            let moved = read(data, places).wrapping_add(offset) & TIME_MASK;
            for (i, byte) in places.into_iter().zip(write_time(places.map(|i| data[i]), moved)) {
                data[i] = byte;
            }
        }
    }

    /// What's added to the times of the stream `pid`, whose next is `t`.
    fn offset(&mut self, pid: u16, t: u64) -> u64 {
        let Some(mut now) = self.now else {
            // The first: the others are near it, or are moved to be.
            self.now = Some(t);
            self.streams.insert(pid, Stream::new(t, t));
            return 0;
        };
        if let Some(own) = self.streams.get_mut(&pid)
            && own.last == t
        {
            own.unsure = true;
            return own.clock.offset;
        }
        let own = self.streams.get(&pid).copied();
        let silent = own.is_none_or(|own| apart(now, own.heard) >= BACK);
        let mut stream = own.unwrap_or(Stream::new(t, now));
        let near =
            self.nearest(own.as_ref(), own.map(|own| own.near(t, now)), t, now, if silent { -ON } else { -BACK });
        // At a break it follows on from the latest of all the streams. The
        // others then stay as far from it as they are.
        let (off, clock) = near.unwrap_or_else(|| (0, self.next_clock(t, now.wrapping_add(stream.step))));
        let moved = clock.moved(t);
        let again = stream.off_leap(t, now).is_some_and(|(_, leapt)| leapt == clock);
        let leaps = !again && (near.is_none() || apart(moved, now) > LEAP);
        if leaps && own.is_some() {
            stream.leap = Some((t, clock));
        } else {
            if !leaps && apart(moved, now) > 0 {
                now = moved;
            }
            (stream.clock, stream.unsure, stream.leap) = (clock, off <= -BACK, None);
            stream.goes_on(t, now);
        }
        self.now = Some(now);
        if own.is_none() && self.streams.len() == STREAMS_AT_MOST {
            let quietest = self.streams.iter().max_by_key(|(_, stream)| apart(now, stream.heard));
            if let Some(pid) = quietest.map(|(pid, _)| *pid) {
                self.streams.remove(&pid);
            }
        }
        self.streams.insert(pid, stream);
        clock.offset
    }

    /// The clock after a break, by which `t` is `due`.
    fn next_clock(&mut self, t: u64, due: u64) -> Clock {
        self.breaks += 1;
        Clock { offset: due.wrapping_sub(t) & TIME_MASK, turn: self.breaks }
    }

    /// The clock that `t` of the stream `own` is on, and how far off: the
    /// newest it's near, or else the nearest. `on` is the same by its own
    /// times, which may be from `back`.
    fn nearest(
        &self,
        own: Option<&Stream>,
        on: Option<(i64, Clock)>,
        t: u64,
        now: u64,
        back: i64,
    ) -> Option<(i64, Clock)> {
        let sure = self.streams.values().filter(|other| !other.unsure);
        let others = sure.map(|other| other.near(t, now)).filter(|(off, clock)| {
            let Some(own) = own else { return *off > back };
            let goes_back = apart(clock.moved(t), own.clock.moved(own.last)) <= 0;
            *off > match clock.turn.cmp(&own.clock.turn) {
                // A break it has yet to pass, which may take it far.
                Ordering::Greater => -ON,
                // It may go back on its own clock where another did.
                Ordering::Equal if goes_back => -NEAR,
                // But not to one from before that.
                Ordering::Less if goes_back => return false,
                _ => back,
            }
        });
        on.filter(|(off, _)| *off > back).into_iter().chain(others).filter(|(off, _)| *off < ON).min_by_key(
            |(off, clock)| {
                let near = off.abs() < NEAR;
                (!near, near.then_some(Reverse(clock.turn)), off.abs())
            },
        )
    }

    /// Moves the program clock of `packet`, if it has it, as the streams are.
    /// Should it pass a break before any of them, it follows on by itself.
    fn program_clock(&mut self, packet: &mut [u8]) {
        let Some(field) = clock_in(packet).and_then(|at| packet[at].first_chunk_mut::<5>()) else { return };
        let Some(now) = self.now else { return };
        let t = read_clock(*field);
        let mut own = self.clock.unwrap_or(Stream::new(t, now));
        // With no streams, another feed's have yet to come: it's that one's.
        let goes_on = !self.streams.is_empty() && (1 - BACK..ON).contains(&apart(t, own.last));
        if let Some((_, clock)) = self.nearest(self.clock.as_ref(), None, t, now, -BACK) {
            own.clock = clock;
        } else if !goes_on {
            own.clock.offset = own.clock.moved(own.last).wrapping_add(own.step).wrapping_sub(t) & TIME_MASK;
        }
        own.goes_on(t, now);
        self.clock = Some(own);
        if own.clock.offset != 0 {
            *field = write_clock(*field, own.clock.moved(t));
        }
    }
}

/// Where packets start: as many in a row as tell, or as `data` has to its end.
fn packets(data: &[u8]) -> Option<usize> {
    (0..data.len()).find(|&at| data[at..].iter().step_by(PACKET).take(SURE).all(|byte| *byte == SYNC))
}

/// The times in the header of the PES packet that starts in a packet.
enum Header {
    /// Where each byte of them is.
    Timed { pts: [usize; 5], dts: Option<[usize; 5]> },
    /// None starts there, or it has none.
    Untimed,
    /// The rest is in a packet that hasn't come.
    Cut,
}

impl Header {
    /// Of the packet at `at`, and those after it with the rest.
    fn read(data: &[u8], at: usize) -> Self {
        let pid = ts::packet_pid(&data[at..]);
        // Where its bytes are.
        let mut places = Vec::new();
        let end = data.len().min(at + HELD_AT_MOST);
        for from in (at..=end - PACKET).step_by(PACKET) {
            let packet = &data[from..from + PACKET];
            if packet[0] != SYNC {
                return Self::Untimed;
            }
            if ts::packet_pid(packet) != pid {
                continue;
            }
            // None starts here or another does before its end, or it's
            // encrypted.
            let starts = packet[1] & 0x40 != 0;
            if starts != (from == at) || packet[3] & 0xc0 != 0 {
                return Self::Untimed;
            }
            let payload = ts::payload(packet).unwrap_or_default();
            places.extend((from + PACKET - payload.len()..from + PACKET).take(HEADER - places.len()));
            if let Some(read) = Self::of(data, &places) {
                return read;
            }
        }
        Self::Cut
    }

    /// `None` when more than its bytes at `places` are needed to tell.
    fn of(data: &[u8], places: &[usize]) -> Option<Self> {
        if places.iter().zip([0, 0, 1]).any(|(at, byte)| data[*at] != byte) {
            return Some(Self::Untimed);
        }
        let [_, _, _, id, _, _, marks, flags, length] = places.first_chunk::<9>()?.map(|at| data[at]);
        // The kinds whose headers have no flags: maps, padding and such.
        let plain = matches!(id, 0xbc | 0xbe | 0xbf | 0xf0..=0xf2 | 0xf8 | 0xff);
        let (has_pts, has_dts) = (flags & 0x80 != 0, flags & 0xc0 == 0xc0);
        if plain || marks & 0xc0 != 0x80 || !has_pts || length < if has_dts { 10 } else { 5 } {
            return Some(Self::Untimed);
        }
        let time = |from: usize| places.get(from..)?.first_chunk::<5>().copied();
        let pts = time(9)?;
        let dts = if has_dts { Some(time(14)?) } else { None };
        Some(Self::Timed { pts, dts })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{self, Rng};
    use crate::mpegts::{AUDIO_STREAM_ID, PRIVATE_STREAM_ID, Start, VIDEO_STREAM_ID, cut, pes_header};

    const PICTURE: u16 = 0x101;
    const SOUND: u16 = 0x102;
    const TEXT: u16 = 0x103;
    /// The picture's frames, 25 a second, are shown this long after they're
    /// decoded, and the clock is this far before that.
    const SHOWN: u64 = 2 * FRAME;
    const AHEAD: u64 = SECOND / 2;

    /// The packets of a PES packet on `pid`.
    fn pes(pid: u16, t: u64) -> Vec<u8> {
        let (mut pes, mut out) = (Vec::new(), Vec::new());
        let (id, pts, dts, start) = match pid {
            PICTURE => {
                let clock = Some(t.wrapping_sub(AHEAD) & TIME_MASK);
                (VIDEO_STREAM_ID, (t + SHOWN) & TIME_MASK, Some(t), Some(Start { keyframe: true, clock }))
            }
            SOUND => (AUDIO_STREAM_ID, t, None, None),
            _ => (PRIVATE_STREAM_ID, t, None, None),
        };
        pes_header(&mut pes, id, pts, dts, None);
        pes.extend([0x55; 300]);
        cut(&pes, pid, &mut 0, start.as_ref(), |p| {
            out.extend(p);
            Ok::<_, ()>(())
        })
        .unwrap();
        out
    }

    /// `frames` on `pid` from `start`.
    fn run(pid: u16, start: u64, frames: u64) -> Vec<u8> {
        (0..frames).flat_map(|n| pes(pid, start + n * FRAME)).collect()
    }

    /// `frames` of the picture from `start`, each with the sound that is
    /// `later` than it.
    fn program(start: u64, frames: u64, later: i64) -> Vec<u8> {
        let at = |n: u64| (start + n * FRAME) & TIME_MASK;
        let sound = |n: u64| at(n).wrapping_add_signed(later) & TIME_MASK;
        (0..frames).flat_map(|n| [pes(PICTURE, at(n)), pes(SOUND, sound(n))].concat()).collect()
    }

    /// The times on `pid` in turn, as they're decoded.
    fn times(data: &[u8], pid: u16) -> Vec<u64> {
        let (packets, rest) = data.as_chunks::<PACKET>();
        assert!(rest.is_empty() && packets.iter().all(|p| p[0] == SYNC));
        let starts = (0..data.len()).step_by(PACKET).filter(|at| ts::packet_pid(&data[*at..]) == pid);
        let read = |places: [usize; 5]| read_time(places.map(|i| data[i]));
        starts
            .filter_map(|at| match Header::read(data, at) {
                Header::Timed { pts, dts } => {
                    if let Some(dts) = dts {
                        assert_eq!(apart(read(pts), read(dts)), SHOWN as i64, "moved together");
                    }
                    Some(read(dts.unwrap_or(pts)))
                }
                _ => None,
            })
            .collect()
    }

    /// The program clocks, in turn.
    fn clocks(data: &[u8]) -> Vec<u64> {
        let packets = data.as_chunks::<PACKET>().0.iter();
        packets.filter_map(|p| Some(read_clock(*p[clock_in(p)?].first_chunk()?))).collect()
    }

    /// Whether each of `times` is a frame after the last.
    fn runs_on(times: &[u64]) -> bool {
        steps(times).iter().all(|step| *step == FRAME as i64)
    }

    fn steps(times: &[u64]) -> Vec<i64> {
        times.windows(2).map(|t| apart(t[1], t[0])).collect()
    }

    /// `parts` moved, each its own chunk.
    fn moved(parts: &[Vec<u8>]) -> Vec<u8> {
        let mut times = Times::default();
        parts.iter().flat_map(|part| times.follow_on(part)).collect()
    }

    #[test]
    fn a_stream_without_a_break_stays_as_it_is() {
        let near_the_wrap = TIME_MASK - 2 * SECOND;
        for start in [0, 5_000 * SECOND, near_the_wrap] {
            let whole = program(start, 200, -20_000);
            assert_eq!(moved(std::slice::from_ref(&whole)), whole, "{start}");
        }
        let other = b"Not MPEG-TS, though Bosh reads it".repeat(20);
        let mut times = Times::default();
        let mut out = times.follow_on(&other);
        out.extend(times.held);
        assert_eq!(out, other);
    }

    #[test]
    fn a_clock_that_starts_again_follows_on_with_the_sound_as_near_the_picture() {
        let hour = 3600 * SECOND;
        let second = SECOND as i64;
        for later in [0, 900, second / 2, -second / 2, -2 * second] {
            for (first, then) in [
                (hour, 2 * SECOND),
                (hour, 25 * hour),
                (hour, hour - 5 * SECOND),
                // By about as much as counts as a break: never for one alone.
                (hour, hour - 2 * SECOND - SECOND / 2),
                (hour, hour - 3 * SECOND + 1_000),
                (hour, hour + 60 * SECOND),
                (hour, hour + 62 * SECOND),
                (hour, hour + 67 * SECOND),
                // Its own wrap is close to the break, on either side.
                (TIME_MASK - 3 * SECOND, 5 * SECOND),
                (hour, TIME_MASK - SECOND),
            ] {
                // Eight seconds of each.
                let out = moved(&[program(first, 200, later), program(then, 200, later), program(5, 200, later)]);
                let case = format!("{later} {first} {then}");
                let (picture, sound) = (times(&out, PICTURE), times(&out, SOUND));
                assert_eq!((picture.len(), sound.len()), (600, 600));
                assert!(picture.iter().zip(&sound).all(|(p, s)| apart(*s, *p) == later), "{case}");
                assert_eq!(picture[0], first, "{case}");
                // At the edge, they go by the one that's nearest.
                let within = -BACK - later.abs()..ON + later.abs();
                assert!(steps(&picture).iter().all(|step| within.contains(step)), "{case}");
                let clocks = clocks(&out);
                assert!(picture.iter().zip(clocks).all(|(p, c)| apart(*p, c) == AHEAD as i64), "{case}");
            }
        }
    }

    #[test]
    fn what_follows_a_break_is_a_frame_on_and_no_more() {
        let parts = [program(900 * SECOND, 100, -9_000), program(3 * SECOND, 100, -9_000)];
        let out = moved(&parts);
        assert!(runs_on(&times(&out, PICTURE)));
        assert!(runs_on(&times(&out, SOUND)));
        // However it's cut into chunks.
        let whole = parts.concat();
        for size in [1, 100, PACKET, 1000, 4096] {
            let chunks: Vec<_> = whole.chunks(size).map(<[u8]>::to_vec).collect();
            assert!(moved(&chunks) == out, "{size}");
        }
    }

    #[test]
    fn the_picture_and_the_sound_may_meet_the_break_a_moment_apart() {
        let (old, new) = (900 * SECOND, 3 * SECOND);
        for first in [PICTURE, SOUND] {
            let second = PICTURE + SOUND - first;
            // One goes on by the old clock for a second past the other.
            let parts = [
                program(old, 100, 0),
                [run(first, new, 25), run(second, old + 100 * FRAME, 25)].concat(),
                run(second, new, 25),
                program(new + 25 * FRAME, 100, 0),
            ];
            let out = moved(&parts);
            let (picture, sound) = (times(&out, PICTURE), times(&out, SOUND));
            assert_eq!(picture[picture.len() - 100..], sound[sound.len() - 100..], "together again");
            let went_on = apart(*picture.last().unwrap(), old);
            assert_eq!(went_on, 224 * FRAME as i64);
        }
    }

    #[test]
    fn a_gap_isnt_a_break_nor_is_what_a_new_connection_sends_again() {
        // The picture skipped 12 s that the sound didn't, and later does.
        let start = 900 * SECOND;
        let skipped = start + 12 * SECOND;
        let whole = [
            program(start, 100, 0),
            run(PICTURE, skipped + 4 * SECOND, 100),
            run(SOUND, start + 4 * SECOND, 100),
            run(SOUND, skipped + 8 * SECOND, 100),
            program(skipped + 12 * SECOND, 100, 0),
            program(skipped + 10 * SECOND, 100, 0),
        ]
        .concat();
        assert!(moved(std::slice::from_ref(&whole)) == whole);
    }

    #[test]
    fn sound_that_was_away_comes_back_as_far_from_the_picture_as_it_is() {
        let start = 900 * SECOND;
        let alone = run(PICTURE, start + 100 * FRAME, 900);
        // Late by 15 s, as it is where segments are long.
        let whole = [program(start, 100, 0), alone, program(start + 1000 * FRAME, 100, -15 * SECOND as i64)].concat();
        assert!(moved(std::slice::from_ref(&whole)) == whole);
    }

    #[test]
    fn a_stream_with_little_in_it_doesnt_take_the_others_back() {
        // A loop of 12 s, with text 3 s and 11 s into it.
        let round = [
            program(0, 75, 0),
            pes(TEXT, 3 * SECOND),
            program(3 * SECOND, 200, 0),
            pes(TEXT, 11 * SECOND),
            program(11 * SECOND, 25, 0),
        ]
        .concat();
        let out = moved(&vec![round; 5]);
        assert!(runs_on(&times(&out, PICTURE)));
        assert!(runs_on(&times(&out, SOUND)));
        let text = [3, 11, 15, 23, 27, 35, 39, 47, 51, 59].map(|s| s * SECOND);
        assert_eq!(times(&out, TEXT), text);
    }

    #[test]
    fn times_that_say_nothing_dont_run_the_others_on() {
        for frames in [100, 200, 500] {
            let whole: Vec<u8> =
                (0..frames).flat_map(|n| [program(900 * SECOND + n * FRAME, 1, 0), pes(TEXT, 0)].concat()).collect();
            let out = moved(&[whole, program(0, 100, 0)]);
            assert!(runs_on(&times(&out, PICTURE)), "{frames}");
        }
    }

    #[test]
    fn a_time_damaged_on_the_way_doesnt_move_whats_after_it() {
        let start = 900 * SECOND;
        let parts = [program(start, 100, 0), pes(PICTURE, 77), program(start + 101 * FRAME, 100, 0)];
        let out = moved(&parts);
        assert_eq!(times(&out, PICTURE).last(), Some(&(start + 200 * FRAME)));
        assert_eq!(times(&out, SOUND).last(), Some(&(start + 200 * FRAME)));
    }

    #[test]
    fn another_feed_goes_on_from_the_last_whatever_its_streams_are() {
        let mut stream = Times::default();
        let mut out = stream.follow_on(&program(900 * SECOND, 100, 0));
        // Cut short in a packet, which never comes whole.
        out.extend(stream.follow_on(&pes(PICTURE, 0)[..100]));
        stream.new_stream();
        let other: Vec<u8> =
            (0..100).flat_map(|n| [pes(TEXT, 7 + n * FRAME), pes(0x200, 7 + n * FRAME)].concat()).collect();
        out.extend(stream.follow_on(&other));
        let from = 900 * SECOND + 100 * FRAME;
        for pid in [TEXT, 0x200] {
            assert_eq!(times(&out, pid), (0..100).map(|n| from + n * FRAME).collect::<Vec<_>>());
        }
    }

    #[test]
    fn what_isnt_mpeg_ts_stays_as_it_is() {
        // Sound alone, as a radio channel has: any bytes, 1 MiB of them.
        for size in [1024, 4096] {
            let mut stream = Times::default();
            let mut rng = Rng::new(size as u64);
            let whole: Vec<u8> = (0..1 << 17).flat_map(|_| rng.next().to_le_bytes()).collect();
            let mut out: Vec<u8> = whole.chunks(size).flat_map(|chunk| stream.follow_on(chunk)).collect();
            out.extend(stream.held);
            assert!(out == whole, "{size}");
        }
    }

    #[test]
    fn one_time_far_ahead_doesnt_take_the_rest_with_it() {
        let start = 900 * SECOND;
        let rest = program(start + 101 * FRAME, 100, 0);
        for ahead in [1 << 20, 1 << 22, 1 << 23] {
            for pid in [PICTURE, SOUND, TEXT] {
                let far = pes(pid, start + 100 * FRAME + ahead);
                let out = moved(&[program(start, 100, 0), far, rest.clone(), program(0, 100, 0)]);
                for pid in [PICTURE, SOUND] {
                    let times = times(&out, pid);
                    assert_eq!(times[times.len() - 101], start + 200 * FRAME, "{ahead} {pid}");
                    assert!(runs_on(&times[times.len() - 101..]), "{ahead} {pid}");
                }
            }
        }
    }

    #[test]
    fn a_stream_with_little_in_it_doesnt_hide_a_break() {
        let start = 900 * SECOND;
        // An ad on its own clock, then the program where it stopped: the text
        // comes before the picture or after it.
        for (text_first, ad) in [true, false].into_iter().flat_map(|first| [10, 50, 75, 120, 200].map(|ad| (first, ad)))
        {
            let back = program(start + 100 * FRAME, 100, 0);
            let text = pes(TEXT, start + 100 * FRAME);
            let out = moved(&[
                program(start, 90, 0),
                pes(TEXT, start + 90 * FRAME),
                program(start + 90 * FRAME, 10, 0),
                program(3 * SECOND, ad, 0),
                if text_first { [text, back].concat() } else { [back, text].concat() },
            ]);
            assert!(runs_on(&times(&out, PICTURE)), "{text_first} {ad}");
            assert!(runs_on(&times(&out, SOUND)), "{text_first} {ad}");
        }
    }

    #[test]
    fn text_that_comes_first_after_a_break_is_soon_with_the_picture() {
        let start = 900 * SECOND;
        for back in [12, 30, 50, 100] {
            let then = start + 1000 * FRAME - back * SECOND;
            let texts =
                (0..8).map(|n| [pes(TEXT, then + n * 50 * FRAME), program(then + n * 50 * FRAME, 50, 0)].concat());
            let before = [pes(TEXT, start), program(start, 1000, 0)].concat();
            let out = moved(&std::iter::once(before).chain(texts).collect::<Vec<_>>());
            let (picture, text) = (times(&out, PICTURE), times(&out, TEXT));
            assert!(runs_on(&picture), "{back}");
            for n in 1..8 {
                assert_eq!(text[1 + n], picture[1000 + n * 50], "{back} {n}");
            }
        }
    }

    #[test]
    fn sound_that_starts_well_before_the_picture_stays_with_it() {
        for lead in [2, 4, 6, 8, 15] {
            let then = 100 * SECOND;
            let out = moved(&[
                program(900 * SECOND, 100, 0),
                pes(PICTURE, then),
                run(SOUND, then - lead * SECOND, lead * 25 + 1),
                program(then + FRAME, 100, 0),
            ]);
            assert!(runs_on(&times(&out, PICTURE)), "{lead}");
            assert_eq!(times(&out, SOUND).last(), times(&out, PICTURE).last(), "{lead}");
        }
    }

    #[test]
    fn whatever_breaks_come_nothing_goes_back_or_parts() {
        let cases = std::env::var("BOSH_FUZZ_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(20);
        for seed in 0..cases {
            let mut rng = Rng::new(seed);
            // The sound and the text come this much after the picture whose
            // time they have, and the text once in so many frames.
            let late = [rng.below(12), rng.below(50)];
            let every = [1, 12, 50, 200, 700][rng.below(5)];
            let mut stream = Times::default();
            stream.follow_on(&crate::ts::fake::packet(0x1fff, false, None, &[]).repeat(SURE));
            let mut clock = rng.next() & TIME_MASK;
            let (mut ends, mut picture, mut parted) = (clock, Vec::new(), 0);
            let mut sends = Vec::new();
            for part in 0..6 {
                let frames = 60 + if rng.one_in(2) { rng.below(80) } else { rng.below(700) } as u64;
                let texts = rng.below(every);
                // The sound may start before the picture it comes after.
                for n in (1..=if rng.one_in(2) { rng.below(200) as u64 } else { 0 }).rev() {
                    sends.push((0, 1, SOUND, clock.wrapping_sub(n * FRAME)));
                }
                for n in 0..frames as usize {
                    sends.push((n, 0, PICTURE, clock + n as u64 * FRAME));
                    sends.push((n + late[0], 1, SOUND, clock + n as u64 * FRAME));
                    if n % every == texts {
                        sends.push((n + late[1], 2, TEXT, clock + n as u64 * FRAME));
                    }
                }
                // What's late is sent before the break all the same.
                sends.iter_mut().for_each(|send| send.0 = send.0.min(frames as usize - 1));
                sends.sort_by_key(|(n, order, ..)| (*n, (order + part) % 3));
                let mut shift = None;
                let mut heard = [0; 3];
                for (n, _, pid, t) in sends.drain(..) {
                    let t = t & TIME_MASK;
                    let out = times(&stream.follow_on(&pes(pid, t)), pid)[0];
                    heard[usize::from(pid - PICTURE)] += 1;
                    if pid == PICTURE {
                        picture.push(out);
                        shift = Some(apart(out, t));
                    }
                    // The first text past a break may be on the old clock.
                    let settled = n > 60 && (pid != TEXT || heard[2] > 2);
                    parted += u64::from(settled && shift != Some(apart(out, t)));
                }
                let end = clock + frames * FRAME;
                clock = match rng.below(4) {
                    // Back to where the program stopped, or an ad.
                    0 => ends,
                    1 => end.wrapping_sub((11 + rng.below(80) as u64) * SECOND),
                    2 => end + (61 + rng.below(80) as u64) * SECOND,
                    _ => rng.next(),
                } & TIME_MASK;
                // Less isn't a break.
                if (-11 * SECOND as i64..61 * SECOND as i64).contains(&apart(clock, end)) {
                    clock = end.wrapping_add(TIME_MASK / 2) & TIME_MASK;
                }
                ends = end;
            }
            assert_eq!(parted, 0, "{seed}");
            let back = steps(&picture).iter().filter(|step| **step <= 0).count();
            assert_eq!(back, 0, "{seed}: {:?}", steps(&picture).iter().min());
        }
    }

    #[test]
    fn another_feeds_clock_goes_on_too_before_any_of_its_streams() {
        for later in [0, 30 * SECOND] {
            let mut stream = Times::default();
            let mut out = stream.follow_on(&program(900 * SECOND, 100, 0));
            stream.new_stream();
            let from = 904 * SECOND + later;
            // Its clock comes in a packet of its own, a frame ahead.
            let mut alone = pes(PICTURE, from - FRAME)[..PACKET].to_vec();
            (alone[1], alone[3], alone[4]) = (alone[1] & 0x1f, 0x20, (PACKET - 5) as u8);
            alone[12..].fill(0xff);
            out.extend(stream.follow_on(&[alone, program(from, 100, 0)].concat()));
            assert!(steps(&clocks(&out)).iter().all(|step| (0..=2 * FRAME as i64).contains(step)), "{later}");
        }
    }

    #[test]
    fn a_recording_goes_on_from_its_end_whatever_comes_first_in_that() {
        let start = 5000 * SECOND;
        let next = program(77 * SECOND, 100, 0);
        // Text stuck on one time, or a time damaged on the way.
        for (pid, t) in [(TEXT, 900 * SECOND), (PICTURE, 3 * SECOND), (SOUND, start + 47 * SECOND)] {
            let first = pes(pid, t);
            let texts = (0..20).flat_map(|n| [program(start + n * 5 * FRAME, 5, 0), pes(TEXT, 900 * SECOND)].concat());
            // It's cut in a packet, and part of it was lost.
            let texts: Vec<u8> = texts.collect();
            let end = [&first[50..], &first, &texts, &[1, 2, 3], &program(start + 100 * FRAME, 100, 0)].concat();
            let mut times_on = Times::after(&end);
            let out = times_on.follow_on(&next);
            for pid in [PICTURE, SOUND] {
                let times = times(&out, pid);
                assert_eq!(times[0], start + 200 * FRAME, "{pid}");
                assert!(runs_on(&times));
            }
            assert_eq!(clocks(&out)[0], start + 200 * FRAME - AHEAD);
        }
        // With nothing to go on from, it's as it came.
        for end in [&[][..], &[SYNC; 3], &[7; 1000]] {
            assert!(Times::after(end).follow_on(&next) == next);
        }
    }

    #[test]
    fn however_many_streams_come_few_are_followed() {
        let start = 900 * SECOND;
        let mut stream = Times::default();
        stream.follow_on(&program(start, 100, 0));
        for pid in 0x200..0x1000 {
            stream.follow_on(&pes(pid, start + 100 * FRAME));
            assert!(stream.streams.len() <= STREAMS_AT_MOST);
        }
        assert!(stream.follow_on(&program(start + 100 * FRAME, 100, 0)) == program(start + 100 * FRAME, 100, 0));
    }

    #[test]
    fn a_header_cut_between_packets_is_moved_too() {
        let start = 3 * SECOND;
        let whole = pes(PICTURE, start);
        let payload: Vec<u8> = whole.chunks(PACKET).flat_map(|p| ts::payload(p).unwrap()).copied().collect();
        // The first packet has `kept` bytes of it, the rest filled out.
        for kept in 1..HEADER {
            let mut first = vec![SYNC, 0x41, 0x01, 0x30, (PACKET - 5 - kept) as u8, 0];
            first.resize(PACKET - kept, 0xff);
            first.extend(&payload[..kept]);
            let mut second = vec![SYNC, 0x01, 0x01, 0x11];
            second.extend(&payload[kept..kept + PACKET - 4]);
            let parts = [program(900 * SECOND, 100, 0), first, pes(SOUND, start), second];
            let out = moved(&parts);
            assert_eq!(times(&out, PICTURE).last(), Some(&(900 * SECOND + 100 * FRAME)), "{kept}");
            assert_eq!(out.len(), parts.iter().map(Vec::len).sum::<usize>());
        }
    }

    #[test]
    fn any_bytes_are_handed_on_with_nothing_lost() {
        let valid = [program(900 * SECOND, 4, 0), program(0, 4, 0)].concat();
        let input = move |rng: &mut Rng| {
            let data = if rng.one_in(8) { rng.bytes(4096) } else { rng.mutate(&valid) };
            (fuzz::Bytes(data), rng.below(2000) + 1)
        };
        let limit = |(data, _): &(fuzz::Bytes, usize)| 16 * data.0.len() + (1 << 16);
        fuzz::check("live times", 4000, input, limit, |(fuzz::Bytes(data), size)| {
            Times::after(data);
            let mut times = Times::default();
            let mut came = 0;
            for chunk in data.chunks(*size) {
                came += times.follow_on(chunk).len();
                assert!(times.held.len() < HELD_AT_MOST);
            }
            assert_eq!(came + times.held.len(), data.len());
        });
    }
}
