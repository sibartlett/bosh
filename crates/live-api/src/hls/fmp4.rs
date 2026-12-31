// From Pley's apps/server/src/livetv/tuner/fmp4.rs, Copyright (c) 2026 the Pley authors.
//! HLS segments that come as fragmented MP4 (`#EXT-X-MAP`: an initialization
//! section, then `.m4s` fragments) made into MPEG-TS, which is what a feed
//! is handed on as: to the transcoder, to players and to recordings. It's
//! done here because direct play and recordings use no transcoder, and FFmpeg
//! reading one pipe breaks when the initialization section changes. Nothing
//! is encoded again: the pictures and the sound are the same bytes, wrapped
//! otherwise.
//!
//! - The first picture and the first sound are taken. H.264 and HEVC get
//!   start codes, and before each keyframe the parameter sets that MP4 keeps
//!   in the initialization section; AAC gets ADTS headers; AC-3 and E-AC-3
//!   go in as they are.
//! - Timestamps are those of the fragments, moved by the track's edit list,
//!   so sound kept apart in MPEG-TS or MP4 stays in step with the picture:
//!   HLS has both on one clock.
//! - Everything read is the provider's: boxes, counts and samples are checked
//!   against the bytes there are, and what is made of a segment is bounded.
//!
//! The transcoder's reader of fragmented MP4 takes FFmpeg's own output apart
//! and puts it back together, so it knows neither codecs, edit lists nor
//! defaults (`trex`), and the server doesn't depend on that crate.

use crate::ts::PACKET;

use super::ENCRYPTED;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::mpegts::{self, Named, Packet, SECOND, Start, TIME_MASK};

/// The most tracks of an initialization section looked at.
const TRACKS: usize = 32;
/// The most samples (pictures and sound frames) of a segment: ten minutes,
/// the longest one, has fewer.
const SAMPLES: usize = 100_000;
/// The most of a codec's parameter sets: they are a few hundred bytes.
const SETS_BYTES: usize = 16 << 10;
/// What a segment may grow to: MPEG-TS adds little to a picture; the smallest
/// sound frames take a packet each.
const GROWTH: usize = 2;
const GROWTH_SLACK: usize = 2 << 20;
/// How long before it is decoded a picture may be said to be shown.
const EARLIEST: i64 = 2 * SECOND as i64;

const PMT_PID: u16 = 0x1000;
const VIDEO_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;
/// How far the program clock is behind what is decoded: what a player has to
/// take a picture in.
const CLOCK_BEHIND: i64 = SECOND as i64 / 2;

const START_CODE: [u8; 4] = [0, 0, 0, 1];

const NOT_MP4: &str = "the provider's initialization section isn't one of fragmented MP4";
pub(super) const BROKEN: &str = "the provider's segment is broken";
pub(super) const TOO_LARGE: &str = "the provider's segment is too large";

/// Why an initialization section isn't read.
#[derive(Debug, PartialEq)]
pub(super) enum Unread {
    /// It may come whole the next time.
    Broken(&'static str),
    /// Its segments can't be handed on, and why.
    Never(String),
}

/// Makes a channel's fragmented MP4 into one MPEG-TS stream, segment after
/// segment, across changes of its initialization section.
#[derive(Default)]
pub(super) struct Remux {
    video: Option<Track>,
    audio: Option<Track>,
    /// Sound left out, and what it is.
    left_out: Option<String>,
    written: Written,
}

/// How far the MPEG-TS has got: the next connection to the feed goes on from
/// it, or the packets' counters would tell a demuxer that some were lost.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Written {
    /// The continuity counters: the tables', the picture's, the sound's.
    counts: [u8; 3],
    /// The PMT's version, which goes up when its streams change.
    version: u8,
    named: Option<[Option<u8>; 2]>,
    /// How much sooner than the fragments say pictures are decoded, for none
    /// to be shown before it is; until another initialization section than the
    /// one of this hash.
    early: i64,
    section: u64,
}

struct Track {
    id: u32,
    timescale: u32,
    /// Added to its times, in its timescale: what its edit list says.
    shift: i64,
    /// What its samples are when a fragment doesn't say.
    duration: u32,
    size: u32,
    flags: u32,
    codec: Codec,
}

enum Codec {
    Video(Video),
    /// The ADTS header of its frames, without their length.
    Aac([u8; 7]),
    Ac3,
    Eac3,
}

struct Video {
    hevc: bool,
    /// The bytes that give a NAL unit's length.
    length_size: usize,
    /// The parameter sets, with their start codes: those of the
    /// initialization section, until a keyframe brings others.
    sets: Vec<u8>,
}

/// A picture or a sound frame of a segment.
struct Sample {
    video: bool,
    /// The moments it is decoded and shown, 90,000 a second.
    dts: i64,
    pts: i64,
    /// Marked as one that needs no other.
    alone: bool,
    /// Where it is in the segment.
    at: usize,
    size: usize,
}

impl Remux {
    pub(super) fn after(written: Written) -> Self {
        Self { written, ..Self::default() }
    }

    pub(super) fn written(&self) -> Written {
        self.written
    }

    /// Reads an initialization section: what the segments after it are.
    pub(super) fn init(&mut self, data: &[u8]) -> Result<(), Unread> {
        let broken = || Unread::Broken(NOT_MP4);
        let moov = find(data, b"moov").ok_or_else(broken)?;
        let movie_scale = find(moov, b"mvhd").and_then(timescale).unwrap_or(1);
        (self.video, self.audio, self.left_out) = (None, None, None);
        for trak in all(moov, b"trak").take(TRACKS) {
            let Some(mdia) = find(trak, b"mdia") else { continue };
            let (slot, sound) = match find(mdia, b"hdlr").and_then(|h| h.get(8..12)) {
                Some(b"vide") => (&mut self.video, false),
                Some(b"soun") => (&mut self.audio, true),
                _ => continue,
            };
            if slot.is_some() {
                continue;
            }
            match Track::read(trak, mdia, moov, movie_scale) {
                Ok(track) => *slot = Some(track),
                Err(Untaken::Broken) => return Err(broken()),
                Err(Untaken::Encrypted) => return Err(Unread::Never(ENCRYPTED.into())),
                // A channel whose sound can't be put in still has its picture.
                Err(Untaken::Codec(name)) if sound => self.left_out = Some(name),
                Err(Untaken::Codec(name)) => {
                    return Err(Unread::Never(format!("the provider's video is {name}, which isn't read")));
                }
            }
        }
        if self.audio.is_some() {
            self.left_out = None;
        }
        match &self.left_out {
            Some(name) if self.video.is_none() => {
                Err(Unread::Never(format!("the provider's sound is {name}, which isn't read")))
            }
            None if self.video.is_none() && self.audio.is_none() => Err(broken()),
            _ => {
                let mut section = DefaultHasher::new();
                moov.hash(&mut section);
                let section = section.finish();
                if section != self.written.section {
                    (self.written.early, self.written.section) = (0, section);
                }
                Ok(())
            }
        }
    }

    /// The sound the last initialization section has that is left out.
    pub(super) fn left_out(&self) -> Option<&str> {
        self.left_out.as_deref()
    }

    /// A segment, of the last initialization section read, as MPEG-TS. One
    /// that can't be read leaves the stream where it was.
    pub(super) fn segment(&mut self, data: &[u8]) -> Result<Vec<u8>, &'static str> {
        let written = self.written;
        let sets = self.sets().map(|sets| sets.clone());
        self.make(data).inspect_err(|_| {
            self.written = written;
            if let Some((now, before)) = self.sets().zip(sets) {
                *now = before;
            }
        })
    }

    /// The picture's parameter sets.
    fn sets(&mut self) -> Option<&mut Vec<u8>> {
        match &mut self.video.as_mut()?.codec {
            Codec::Video(video) => Some(&mut video.sets),
            _ => None,
        }
    }

    fn make(&mut self, data: &[u8]) -> Result<Vec<u8>, &'static str> {
        let mut samples = self.samples(data)?;
        // Offsets before 0 (their pictures shown before they are decoded, as
        // some packagers write them) are taken out by decoding sooner.
        let early = samples.iter().filter(|s| s.video).map(|s| s.dts - s.pts).max().unwrap_or(0);
        if early > EARLIEST {
            return Err(BROKEN);
        }
        self.written.early = self.written.early.max(early);
        for sample in samples.iter_mut().filter(|s| s.video) {
            sample.dts -= self.written.early;
        }
        samples.sort_by_key(|s| s.dts);

        let limit = data.len() * GROWTH + GROWTH_SLACK;
        let mut out = Vec::with_capacity(data.len() + data.len() / 16 + 4 * PACKET);
        let mut push = |packet: Packet| {
            if out.len() >= limit {
                return Err(TOO_LARGE);
            }
            out.extend_from_slice(&packet);
            Ok(())
        };
        self.tables().into_iter().try_for_each(&mut push)?;
        let mut pes = Vec::new();
        let mut first = true;
        for sample in &samples {
            let bytes = &data[sample.at..sample.at + sample.size];
            let track = if sample.video { &mut self.video } else { &mut self.audio };
            let Some(Track { codec, .. }) = track else { continue };
            let (pts, dts) = (stamp(sample.pts), stamp(sample.dts));
            let dts = (dts != pts).then_some(dts);
            pes.clear();
            let keyframe = match codec {
                Codec::Video(video) => {
                    mpegts::pes_header(&mut pes, mpegts::VIDEO_STREAM_ID, pts, dts, None);
                    video.annex_b(bytes, sample.alone, &mut pes, limit)?
                }
                Codec::Aac(header) => {
                    let header = adts(*header, bytes.len()).ok_or(BROKEN)?;
                    let length = header.len() + bytes.len();
                    mpegts::pes_header(&mut pes, mpegts::AUDIO_STREAM_ID, pts, dts, Some(length));
                    pes.extend_from_slice(&header);
                    pes.extend_from_slice(bytes);
                    true
                }
                Codec::Ac3 | Codec::Eac3 => {
                    mpegts::pes_header(&mut pes, mpegts::PRIVATE_STREAM_ID, pts, dts, Some(bytes.len()));
                    pes.extend_from_slice(bytes);
                    true
                }
            };
            // A reader starts at a keyframe: it finds the tables there.
            if sample.video && keyframe && !std::mem::take(&mut first) {
                self.tables().into_iter().try_for_each(&mut push)?;
            }
            // The picture leads the clock; the sound does without one.
            let clock = sample.video || self.video.is_none();
            let start = Start { keyframe, clock: clock.then(|| stamp(sample.dts - CLOCK_BEHIND)) };
            let (pid, count) = if sample.video { (VIDEO_PID, 1) } else { (AUDIO_PID, 2) };
            mpegts::cut(&pes, pid, &mut self.written.counts[count], Some(&start), &mut push)?;
        }
        Ok(out)
    }

    /// The PAT and PMT.
    fn tables(&mut self) -> [Packet; 2] {
        let video = self.video.as_ref().map(|t| t.codec.named(VIDEO_PID));
        let audio = self.audio.as_ref().map(|t| t.codec.named(AUDIO_PID));
        let named = [&video, &audio].map(|s| s.as_ref().map(|s| s.kind));
        let written = &mut self.written;
        if written.named.replace(named).is_some_and(|before| before != named) {
            written.version = (written.version + 1) & 0x1f;
        }
        let (count, version) = (written.counts[0], written.version);
        written.counts[0] = (count + 1) & 0x0f;
        let clock = if video.is_some() { VIDEO_PID } else { AUDIO_PID };
        let streams: Vec<Named> = video.into_iter().chain(audio).collect();
        [mpegts::pat(PMT_PID, count), mpegts::pmt(PMT_PID, count, version, clock, &streams)]
    }

    /// The samples of a segment's fragments, of the tracks taken.
    fn samples(&self, data: &[u8]) -> Result<Vec<Sample>, &'static str> {
        let mut samples = Vec::new();
        // Of every track: the samples there are, and their bytes.
        let (mut count, mut bytes) = (0usize, 0usize);
        let (mut fragments, mut end) = (0, 0);
        for moof in boxes(data) {
            end = moof.end;
            if moof.kind != *b"moof" {
                continue;
            }
            fragments += 1;
            // Where a track's data starts when nothing says: after the last's.
            let mut next = moof.at;
            for traf in all(moof.body, b"traf") {
                let header = Header::read(find(traf, b"tfhd").ok_or(BROKEN)?).ok_or(BROKEN)?;
                let track = [(&self.video, true), (&self.audio, false)]
                    .into_iter()
                    .find_map(|(t, video)| t.as_ref().filter(|t| t.id == header.track).map(|t| (t, video)));
                if track.is_some() && header.description.is_some_and(|n| n > 1) {
                    return Err("the provider's segment is of a second format");
                }
                let base = match header.base {
                    Some(base) => usize::try_from(base).map_err(|_| BROKEN)?,
                    None if header.from_moof => moof.at,
                    None => next,
                };
                next = base;
                let mut time = match (find(traf, b"tfdt").and_then(decode_time), track) {
                    (Some(t), _) => i64::try_from(t).map_err(|_| BROKEN)?,
                    (None, None) => 0,
                    (None, Some(_)) => return Err("the provider's segment doesn't say when it plays"),
                };
                for run in all(traf, b"trun") {
                    let mut fields = Fields(run);
                    let run = Run::read(&mut fields).ok_or(BROKEN)?;
                    if let Some(offset) = run.offset {
                        next = base.checked_add_signed(offset as isize).ok_or(BROKEN)?;
                    }
                    count = count.saturating_add(run.count as usize);
                    if count > SAMPLES {
                        return Err(TOO_LARGE);
                    }
                    for i in 0..run.count {
                        let entry = run.sample(&mut fields).ok_or(BROKEN)?;
                        let defaults = track.map_or((0, 0, 0), |(t, _)| (t.duration, t.size, t.flags));
                        let duration = entry.duration.or(header.duration).unwrap_or(defaults.0);
                        let size = entry.size.or(header.size).unwrap_or(defaults.1) as usize;
                        let flags = entry.flags.or(run.first_flags.filter(|_| i == 0)).or(header.flags);
                        let flags = flags.unwrap_or(defaults.2);
                        let at = next;
                        next = at.checked_add(size).ok_or(BROKEN)?;
                        bytes = bytes.saturating_add(size);
                        if let Some((track, video)) = track
                            && size > 0
                        {
                            // Samples are pieces of the segment, none twice.
                            if next > data.len() || bytes > data.len() {
                                return Err(BROKEN);
                            }
                            let pts = track.ticks(time.saturating_add(entry.offset));
                            // Sound is heard in the order it comes.
                            let dts = if video { track.ticks(time) } else { pts };
                            samples.push(Sample { video, dts, pts, alone: stands_alone(flags), at, size });
                        }
                        time = time.saturating_add(i64::from(duration));
                    }
                }
            }
        }
        if fragments == 0 {
            return Err("the provider's segment isn't fragmented MP4");
        }
        // One of several fragments cut short. A few bytes that aren't a box's
        // start are nothing.
        if data[end..].get(4..8).is_some_and(|kind| kind.iter().all(u8::is_ascii_alphanumeric)) {
            return Err(BROKEN);
        }
        Ok(samples)
    }
}

/// Why a track isn't taken.
enum Untaken {
    Broken,
    Encrypted,
    /// Its codec isn't one read.
    Codec(String),
}

impl Track {
    fn read(trak: &[u8], mdia: &[u8], moov: &[u8], movie_scale: u32) -> Result<Self, Untaken> {
        let id = find(trak, b"tkhd").and_then(track_id).ok_or(Untaken::Broken)?;
        let timescale = find(mdia, b"mdhd").and_then(timescale).ok_or(Untaken::Broken)?;
        let stsd = [b"minf", b"stbl", b"stsd"].iter().try_fold(mdia, |at, kind| find(at, kind));
        let entry = stsd.and_then(|s| boxes(s.get(8..)?).next()).ok_or(Untaken::Broken)?;
        let shift = trak_edits(trak, timescale, movie_scale);
        let extends = find(moov, b"mvex").and_then(|m| all(m, b"trex").find_map(|t| extends(t).filter(|e| e.0 == id)));
        let (_, duration, size, flags) = extends.unwrap_or_default();
        Ok(Self { id, timescale, shift, duration, size, flags, codec: Codec::read(&entry)? })
    }

    /// A time of its fragments as one of MPEG-TS.
    fn ticks(&self, time: i64) -> i64 {
        let ticks = (i128::from(time) + i128::from(self.shift)) * i128::from(SECOND);
        ticks.div_euclid(i128::from(self.timescale)).clamp(i128::from(i64::MIN / 4), i128::from(i64::MAX / 4)) as i64
    }
}

impl Codec {
    fn read(entry: &Atom<'_>) -> Result<Self, Untaken> {
        // The fields of a picture's sample entry, and of a sound's, before
        // the boxes in it.
        let inside = |fields: usize, kind: &[u8; 4]| entry.body.get(fields..).and_then(|b| find(b, kind));
        let codec = match &entry.kind {
            b"encv" | b"enca" => return Err(Untaken::Encrypted),
            b"avc1" | b"avc3" => inside(78, b"avcC").and_then(avc).map(Codec::Video),
            b"hvc1" | b"hev1" => inside(78, b"hvcC").and_then(hevc).map(Codec::Video),
            b"mp4a" => inside(28, b"esds").and_then(aac).map(Codec::Aac),
            b"ac-3" => Some(Codec::Ac3),
            b"ec-3" => Some(Codec::Eac3),
            _ => None,
        };
        codec.ok_or_else(|| {
            Untaken::Codec(match &entry.kind {
                b"av01" => "AV1".to_owned(),
                b"vp08" => "VP8".to_owned(),
                b"vp09" => "VP9".to_owned(),
                b"dvh1" | b"dvhe" => "Dolby Vision alone".to_owned(),
                b"mp4a" => "MP3 or an unusual AAC".to_owned(),
                // Named as the provider does, what can be read of it.
                other => other.escape_ascii().to_string(),
            })
        })
    }

    fn named(&self, pid: u16) -> Named {
        let (kind, descriptors): (_, &[u8]) = match self {
            Self::Video(v) if v.hevc => (0x24, &[]),
            Self::Video(_) => (0x1b, &[]),
            Self::Aac(_) => (mpegts::ADTS_AAC, &[]),
            // As ATSC and HLS name them, their registration beside.
            Self::Ac3 => (0x81, b"\x05\x04AC-3"),
            Self::Eac3 => (0x87, b"\x05\x04EAC3"),
        };
        Named { kind, pid, descriptors }
    }
}

impl Video {
    /// A picture with start codes for its NAL units' lengths, after an access
    /// unit delimiter, and with the parameter sets when it is a keyframe that
    /// has none: whether it is one. `alone`: it is marked so. It is made no
    /// larger than `limit`.
    fn annex_b(&mut self, sample: &[u8], alone: bool, out: &mut Vec<u8>, limit: usize) -> Result<bool, &'static str> {
        let hevc = self.hevc;
        let kind = |nal: &[u8]| if hevc { nal[0] >> 1 & 0x3f } else { nal[0] & 0x1f };
        // The sets: HEVC's video, sequence and picture ones, H.264's last two.
        let (delimiter, sets, keyframes): (&[u8], _, _) =
            if hevc { (&[0x46, 0x01, 0x50], 32..=34, 16..=23) } else { (&[0x09, 0xf0], 7..=8, 5..=5) };
        // The kinds it has, a bit each, its own sets, and its size as made:
        // units of a byte grow a lot, and are refused before they do.
        let (mut kinds, mut own, mut size) = (0u64, Vec::new(), 0);
        for nal in self.nals(sample) {
            let nal = nal?;
            size += START_CODE.len() + nal.len();
            if size > limit {
                return Err(TOO_LARGE);
            }
            kinds |= 1 << kind(nal);
            if sets.contains(&kind(nal)) && own.len() <= SETS_BYTES {
                own.extend_from_slice(&START_CODE);
                own.extend_from_slice(nal);
            }
        }
        let has = |kind: u8| kinds >> kind & 1 == 1;
        let keyframe = alone || keyframes.clone().any(has);
        let sequence = sets.end() - 1;
        out.reserve(START_CODE.len() + delimiter.len() + self.sets.len() + size);
        out.extend_from_slice(&START_CODE);
        out.extend_from_slice(delimiter);
        if sets.clone().all(has) && own.len() <= SETS_BYTES {
            // What the keyframes after it need too.
            self.sets = own;
        } else if keyframe && !has(sequence) {
            out.extend_from_slice(&self.sets);
        }
        for nal in self.nals(sample) {
            let nal = nal?;
            if kind(nal) != kind(delimiter) {
                out.extend_from_slice(&START_CODE);
                out.extend_from_slice(nal);
            }
        }
        Ok(keyframe)
    }

    /// The NAL units of a sample, each after its length; empty ones left out.
    fn nals<'a>(&self, sample: &'a [u8]) -> impl Iterator<Item = Result<&'a [u8], &'static str>> + use<'a> {
        let (size, mut rest) = (self.length_size, sample);
        std::iter::from_fn(move || {
            while !rest.is_empty() {
                let nal = rest.split_at_checked(size).and_then(|(length, after)| {
                    let length = length.iter().fold(0usize, |n, &b| n << 8 | usize::from(b));
                    after.split_at_checked(length)
                });
                let Some((nal, after)) = nal else {
                    rest = &[];
                    return Some(Err(BROKEN));
                };
                rest = after;
                if !nal.is_empty() {
                    return Some(Ok(nal));
                }
            }
            None
        })
    }
}

/// Whether a sample's flags mark it as one to start at: a sync sample that
/// says it needs no other. All 0, as some packagers leave them, say nothing.
fn stands_alone(flags: u32) -> bool {
    flags & 0x0001_0000 == 0 && flags >> 24 & 3 == 2
}

/// A time as a timestamp. One before 0, as the first pictures' decoding after a
/// provider's clock starts, is 0: a reader would take it for 26 hours later.
fn stamp(time: i64) -> u64 {
    time.max(0) as u64 & TIME_MASK
}

/// The ADTS header of an AAC frame of `length` bytes; `None` when it can't
/// say so many.
fn adts(mut header: [u8; 7], length: usize) -> Option<[u8; 7]> {
    let length = header.len() + length;
    header[3] |= (length >> 11) as u8;
    header[4] = (length >> 3) as u8;
    header[5] |= (length << 5) as u8;
    (length < 1 << 13).then_some(header)
}

/// H.264's configuration: the size of its lengths, and its parameter sets.
fn avc(config: &[u8]) -> Option<Video> {
    let mut fields = Fields(config.get(4..)?);
    let length_size = usize::from(fields.u8()? & 3) + 1;
    let mut sets = Vec::new();
    // The sequence parameter sets, then the picture parameter sets.
    for mask in [0x1f, 0xff] {
        for _ in 0..fields.u8()? & mask {
            let length = fields.u16()?;
            add_set(&mut sets, fields.take(usize::from(length))?)?;
        }
    }
    Some(Video { hevc: false, length_size, sets })
}

/// HEVC's configuration.
fn hevc(config: &[u8]) -> Option<Video> {
    let mut fields = Fields(config.get(21..)?);
    let length_size = usize::from(fields.u8()? & 3) + 1;
    let mut sets = Vec::new();
    for _ in 0..fields.u8()? {
        let kind = fields.u8()? & 0x3f;
        for _ in 0..fields.u16()? {
            let length = fields.u16()?;
            let set = fields.take(usize::from(length))?;
            // Video, sequence and picture parameter sets, and what is said
            // of the whole stream beside them (its HDR).
            if matches!(kind, 32..=34 | 39) {
                add_set(&mut sets, set)?;
            }
        }
    }
    Some(Video { hevc: true, length_size, sets })
}

fn add_set(sets: &mut Vec<u8>, set: &[u8]) -> Option<()> {
    sets.extend_from_slice(&START_CODE);
    sets.extend_from_slice(set);
    (sets.len() <= SETS_BYTES).then_some(())
}

/// The ADTS header of AAC described by an `esds` box; `None` for another
/// codec, or an AAC no such header describes.
fn aac(esds: &[u8]) -> Option<[u8; 7]> {
    let mut stream = Fields(descriptor(&mut Fields(esds.get(4..)?), 3)?);
    stream.u16()?;
    let flags = stream.u8()?;
    if flags & 0x80 != 0 {
        stream.u16()?;
    }
    if flags & 0x40 != 0 {
        let length = stream.u8()?;
        stream.take(usize::from(length))?;
    }
    if flags & 0x20 != 0 {
        stream.u16()?;
    }
    let mut decoder = Fields(descriptor(&mut stream, 4)?);
    // MPEG-4 audio, and MPEG-2's AAC profiles.
    if !matches!(decoder.u8()?, 0x40 | 0x66..=0x68) {
        return None;
    }
    decoder.take(12)?;
    let mut bits = Bits { data: descriptor(&mut decoder, 5)?, at: 0 };
    let mut kind = bits.object_type()?;
    let rate = bits.sample_rate()?;
    let channels = bits.read(4)? as u8;
    // HE-AAC: the AAC inside it is what the header describes.
    if matches!(kind, 5 | 29) {
        bits.sample_rate()?;
        kind = bits.object_type()?;
    }
    // Main, LC, SSR and LTP, in frames of 1024 samples; 1 to 7 name the
    // speakers.
    let long_frames = bits.read(1)? == 0;
    if !matches!(kind, 1..=4) || !matches!(channels, 1..=7) || !long_frames {
        return None;
    }
    let profile = (kind - 1) as u8;
    Some([0xff, 0xf1, profile << 6 | rate << 2 | channels >> 2, channels << 6, 0, 0x1f, 0xfc])
}

/// The content of an MPEG-4 descriptor, when it is a `tag`.
fn descriptor<'a>(fields: &mut Fields<'a>, tag: u8) -> Option<&'a [u8]> {
    if fields.u8()? != tag {
        return None;
    }
    // Seven bits a byte, four bytes at most.
    let mut length = 0;
    for _ in 0..4 {
        let byte = fields.u8()?;
        length = length << 7 | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            break;
        }
    }
    fields.take(length)
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, count: u32) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            value = value << 1 | u32::from(self.data.get(self.at / 8)? >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value)
    }

    fn object_type(&mut self) -> Option<u32> {
        match self.read(5)? {
            31 => Some(32 + self.read(6)?),
            kind => Some(kind),
        }
    }

    /// The index of a sample rate, which may be written out.
    fn sample_rate(&mut self) -> Option<u8> {
        match self.read(4)? as u8 {
            15 => mpegts::sample_rate_index(self.read(24)?),
            index => mpegts::sample_rate(index).map(|_| index),
        }
    }
}

/// What a `tfhd` box says of a track's fragment.
struct Header {
    track: u32,
    base: Option<u64>,
    /// Its data is placed from the start of its `moof`.
    from_moof: bool,
    description: Option<u32>,
    duration: Option<u32>,
    size: Option<u32>,
    flags: Option<u32>,
}

impl Header {
    fn read(tfhd: &[u8]) -> Option<Self> {
        let mut fields = Fields(tfhd);
        let has = fields.u32()?;
        let track = fields.u32()?;
        Some(Self {
            track,
            base: fields.when(has & 0x01 != 0, Fields::u64)?,
            from_moof: has & 0x02_0000 != 0,
            description: fields.when(has & 0x02 != 0, Fields::u32)?,
            duration: fields.when(has & 0x08 != 0, Fields::u32)?,
            size: fields.when(has & 0x10 != 0, Fields::u32)?,
            flags: fields.when(has & 0x20 != 0, Fields::u32)?,
        })
    }
}

/// The head of a `trun` box, whose samples follow.
struct Run {
    has: u32,
    count: u32,
    offset: Option<i32>,
    first_flags: Option<u32>,
}

struct Entry {
    duration: Option<u32>,
    size: Option<u32>,
    flags: Option<u32>,
    /// From when it is decoded to when it is shown.
    offset: i64,
}

impl Run {
    fn read(fields: &mut Fields) -> Option<Self> {
        let has = fields.u32()?;
        Some(Self {
            has,
            count: fields.u32()?,
            offset: fields.when(has & 0x01 != 0, Fields::u32)?.map(|o| o as i32),
            first_flags: fields.when(has & 0x04 != 0, Fields::u32)?,
        })
    }

    fn sample(&self, fields: &mut Fields) -> Option<Entry> {
        let has = self.has;
        Some(Entry {
            duration: fields.when(has & 0x100 != 0, Fields::u32)?,
            size: fields.when(has & 0x200 != 0, Fields::u32)?,
            flags: fields.when(has & 0x400 != 0, Fields::u32)?,
            // Signed since version 1; written so by some before it.
            offset: fields.when(has & 0x800 != 0, Fields::u32)?.map_or(0, |o| i64::from(o as i32)),
        })
    }
}

/// A `tfdt` box's time.
fn decode_time(tfdt: &[u8]) -> Option<u64> {
    let mut fields = Fields(tfdt);
    match fields.u32()? >> 24 {
        1 => fields.u64(),
        _ => fields.u32().map(u64::from),
    }
}

/// The timescale of an `mvhd` or `mdhd` box: after its two dates.
fn timescale(header: &[u8]) -> Option<u32> {
    let mut fields = Fields(header);
    let dates = if fields.u32()? >> 24 == 1 { 16 } else { 8 };
    fields.take(dates)?;
    fields.u32().filter(|&t| t > 0)
}

fn track_id(tkhd: &[u8]) -> Option<u32> {
    let mut fields = Fields(tkhd);
    let dates = if fields.u32()? >> 24 == 1 { 16 } else { 8 };
    fields.take(dates)?;
    fields.u32()
}

/// A `trex` box: its track, and the duration, size and flags of its samples.
fn extends(trex: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let mut fields = Fields(trex.get(4..)?);
    let track = fields.u32()?;
    fields.u32()?;
    Some((track, fields.u32()?, fields.u32()?, fields.u32()?))
}

/// What a track's edit list adds to its times, in its timescale: the empty
/// time it starts with, less where in its media it then starts.
fn trak_edits(trak: &[u8], timescale: u32, movie_scale: u32) -> i64 {
    let read = || {
        let mut fields = Fields(find(find(trak, b"edts")?, b"elst")?);
        let long = fields.u32()? >> 24 == 1;
        let mut empty = 0i64;
        for _ in 0..fields.u32()? {
            let (duration, start) = if long {
                (fields.u64()?, fields.u64()? as i64)
            } else {
                (u64::from(fields.u32()?), i64::from(fields.u32()? as i32))
            };
            fields.u32()?;
            if start >= 0 {
                return empty.checked_sub(start);
            }
            let duration = u128::from(duration) * u128::from(timescale) / u128::from(movie_scale);
            empty = empty.checked_add(i64::try_from(duration).ok()?)?;
        }
        Some(empty)
    };
    read().unwrap_or(0)
}

/// An MP4 box.
struct Atom<'a> {
    kind: [u8; 4],
    /// Where it starts in what it was found in, and where the next does.
    at: usize,
    end: usize,
    body: &'a [u8],
}

/// The boxes `data` is made of, up to one that is cut short.
fn boxes(data: &[u8]) -> impl Iterator<Item = Atom<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let mut fields = Fields(data.get(at..)?);
        let size = fields.u32()?;
        let kind = fields.take(4)?.try_into().ok()?;
        let (head, size) = match size {
            // To the end; and one too large for 32 bits.
            0 => (8, data.len() - at),
            1 => (16, usize::try_from(fields.u64()?).ok()?),
            size => (8, size as usize),
        };
        let end = at.checked_add(size)?;
        let found = Atom { kind, at, end, body: data.get(at + head..end)? };
        at = end;
        Some(found)
    })
}

fn all<'a>(data: &'a [u8], kind: &'static [u8; 4]) -> impl Iterator<Item = &'a [u8]> {
    boxes(data).filter(move |b| b.kind == *kind).map(|b| b.body)
}

fn find<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|b| b.kind == *kind).map(|b| b.body)
}

/// The numbers of a box, read one after another.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_be_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8)?.try_into().ok().map(u64::from_be_bytes)
    }

    /// A field that is there only when `there`; the outer `None` when it
    /// should be and isn't.
    fn when<T>(&mut self, there: bool, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<Option<T>> {
        if there { read(self).map(Some) } else { Some(None) }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::audio::read_pts;
    use super::*;
    use crate::fuzz::{self, Bytes, Rng};
    use crate::ts;

    pub(in super::super) fn atom(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, &body].concat()
    }

    fn numbers(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// A track of an initialization section: its handler, its timescale, its
    /// sample entry and its edits (their length, and where in its media).
    fn trak(id: u32, handler: &[u8; 4], timescale: u32, entry: &[u8], edits: &[(u32, i32)]) -> Vec<u8> {
        let list: Vec<u32> = edits.iter().flat_map(|&(long, start)| [long, start as u32, 0x1_0000]).collect();
        let elst = atom(b"elst", &[&numbers(&[0, edits.len() as u32]), &numbers(&list)]);
        let stsd = atom(b"stsd", &[&numbers(&[0, 1]), entry]);
        let mdia = [
            atom(b"mdhd", &[&numbers(&[0, 0, 0, timescale, 0, 0])]),
            atom(b"hdlr", &[&numbers(&[0, 0]), handler, &[0; 13]]),
            atom(b"minf", &[&atom(b"stbl", &[&stsd])]),
        ];
        atom(
            b"trak",
            &[
                &atom(b"tkhd", &[&numbers(&[7, 0, 0, id, 0])]),
                &atom(b"edts", &[&elst]),
                &atom(b"mdia", &[&mdia.concat()]),
            ],
        )
    }

    /// An initialization section of `tracks`, in a movie of 1000 a second.
    fn init_of(tracks: &[Vec<u8>]) -> Vec<u8> {
        let mvhd = atom(b"mvhd", &[&numbers(&[0, 0, 0, 1000, 0])]);
        [atom(b"ftyp", &[b"iso5"]), atom(b"moov", &[&mvhd, &tracks.concat()])].concat()
    }

    fn picture(kind: &[u8; 4], config: Vec<u8>) -> Vec<u8> {
        atom(kind, &[&[0; 78], &config])
    }

    fn sound(kind: &[u8; 4], config: Vec<u8>) -> Vec<u8> {
        atom(kind, &[&[0; 28], &config])
    }

    const SPS: &[u8] = &[0x67, 1, 2, 3];
    const PPS: &[u8] = &[0x68, 4];

    fn avc1() -> Vec<u8> {
        let config = [&[1, 0x64, 0, 0x1e, 0xff, 0xe1, 0, 4], SPS, &[1, 0, 2], PPS].concat();
        picture(b"avc1", atom(b"avcC", &[&config]))
    }

    /// AAC as an audio configuration describes it.
    fn mp4a(config: &[u8]) -> Vec<u8> {
        let n = config.len() as u8;
        // A length written long, as many packagers do.
        let head = [0, 0, 0, 0, 3, 0x80, 0x80, 0x80, 22 + n, 0, 1, 0, 4, 15 + n, 0x40, 0x15];
        sound(b"mp4a", atom(b"esds", &[&head, &[0; 11], &[5, n], config, &[6, 1, 2]]))
    }

    /// 48 kHz stereo AAC-LC.
    const LC: &[u8] = &[0x11, 0x90];

    /// An initialization section of H.264, at 1000 a second, and AAC.
    pub(in super::super) fn h264_aac() -> Vec<u8> {
        init_of(&[trak(1, b"vide", 1000, &avc1(), &[]), trak(2, b"soun", 48_000, &mp4a(LC), &[])])
    }

    /// One of AAC alone.
    pub(in super::super) fn aac_alone() -> Vec<u8> {
        init_of(&[trak(2, b"soun", 48_000, &mp4a(LC), &[])])
    }

    /// One of H.264 alone.
    pub(in super::super) fn h264_alone() -> Vec<u8> {
        init_of(&[trak(1, b"vide", 1000, &avc1(), &[])])
    }

    const KEY: u32 = 0x0200_0000;
    const OTHER: u32 = 0x0101_0000;

    /// What a fragment has of a track: when it starts, and its samples, each
    /// its duration, flags, offset and bytes.
    pub(in super::super) type Of<'a> = (u32, u64, &'a [(u32, u32, i32, &'a [u8])]);

    /// A media segment of one fragment, its data placed from its `moof`.
    pub(in super::super) fn fragment(tracks: &[Of]) -> Vec<u8> {
        let moof = |data_at: usize| {
            let mut at = data_at;
            let trafs: Vec<Vec<u8>> = tracks
                .iter()
                .map(|(id, start, samples)| {
                    let entries: Vec<u32> =
                        samples.iter().flat_map(|&(d, f, o, b)| [d, b.len() as u32, f, o as u32]).collect();
                    let run = numbers(&[0x0100_0f01, samples.len() as u32, at as u32]);
                    at += samples.iter().map(|s| s.3.len()).sum::<usize>();
                    let start = [&numbers(&[0x0100_0000])[..], &start.to_be_bytes()].concat();
                    let boxes = [
                        atom(b"tfhd", &[&numbers(&[0x02_0000, *id])]),
                        atom(b"tfdt", &[&start]),
                        atom(b"trun", &[&run, &numbers(&entries)]),
                    ];
                    atom(b"traf", &[&boxes.concat()])
                })
                .collect();
            atom(b"moof", &[&atom(b"mfhd", &[&[0; 8]]), &trafs.concat()])
        };
        let data: Vec<u8> = tracks.iter().flat_map(|t| t.2.iter().flat_map(|s| s.3)).copied().collect();
        let head = moof(0).len();
        let styp = atom(b"styp", &[b"msdh"]);
        [styp, moof(head + 8), atom(b"mdat", &[&data])].concat()
    }

    /// A NAL unit after its length.
    fn nal(bytes: &[u8]) -> Vec<u8> {
        [&(bytes.len() as u32).to_be_bytes()[..], bytes].concat()
    }

    /// A PES packet of a stream: its PID, when it is shown and decoded, its
    /// stream id, whether a reader may start at it, and what it carries.
    #[derive(Debug, PartialEq)]
    struct Pes {
        pid: u16,
        pts: u64,
        dts: u64,
        id: u8,
        start: bool,
        data: Vec<u8>,
    }

    fn read(stream: &[u8]) -> Vec<Pes> {
        let mut out: Vec<Pes> = Vec::new();
        assert_eq!(stream.len() % PACKET, 0);
        for p in stream.as_chunks::<PACKET>().0 {
            let (pid, payload) = (ts::packet_pid(p), ts::payload(p).unwrap());
            if pid == 0 || pid == PMT_PID {
                continue;
            }
            if p[1] & 0x40 == 0 {
                out.iter_mut().rfind(|u| u.pid == pid).unwrap().data.extend_from_slice(payload);
                continue;
            }
            let pts = read_pts(&payload[9..]);
            let dts = if payload[7] & 0x40 != 0 { read_pts(&payload[14..]) } else { pts };
            let data = payload[9 + usize::from(payload[8])..].to_vec();
            out.push(Pes { pid, pts, dts, id: payload[3], start: p[5] & 0x40 != 0, data });
        }
        out
    }

    /// The PID of each picture and sound frame of an MPEG-TS stream, and when
    /// it is shown.
    pub(in super::super) fn shown(stream: &[u8]) -> Vec<(u16, u64)> {
        read(stream).iter().map(|p| (p.pid, p.pts)).collect()
    }

    /// The packets with the program clock.
    fn with_clock(stream: &[u8]) -> impl Iterator<Item = &[u8; PACKET]> {
        let with = |p: &&[u8; PACKET]| p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x10 != 0;
        stream.as_chunks::<PACKET>().0.iter().filter(with)
    }

    /// The PIDs the program clock is on.
    pub(in super::super) fn clocks(stream: &[u8]) -> Vec<u16> {
        with_clock(stream).map(|p| ts::packet_pid(p)).collect()
    }

    /// The program clock's times.
    fn clock(stream: &[u8]) -> Vec<u64> {
        let at = |p: &[u8; PACKET]| {
            u64::from(p[6]) << 25
                | u64::from(p[7]) << 17
                | u64::from(p[8]) << 9
                | u64::from(p[9]) << 1
                | u64::from(p[10] >> 7)
        };
        with_clock(stream).map(at).collect()
    }

    fn made(init: &[u8], segment: &[u8]) -> Vec<u8> {
        let mut remux = Remux::default();
        remux.init(init).unwrap();
        remux.segment(segment).unwrap()
    }

    #[test]
    fn a_picture_and_its_sound_become_one_stream() {
        let (idr, other) = (nal(&[0x65, 9, 9]), [nal(&[0x09, 0x10]), nal(&[]), nal(&[0x41, 7])].concat());
        // 10 s in, on each track's own clock: the picture shown 80 ms after
        // it is decoded, the sound 1024 samples a frame.
        let segment = fragment(&[
            (1, 10_000, &[(40, KEY, 80, &idr), (40, OTHER, 0, &other)]),
            (2, 480_000, &[(1024, 0, 0, &[1; 300]), (1024, 0, 0, &[2; 5])]),
        ]);
        let out = made(&h264_aac(), &segment);
        assert_eq!(ts::pmt_pid(&out[..PACKET]), Some(PMT_PID));
        let pmt = &out[PACKET..2 * PACKET];
        assert_eq!((pmt[17], pmt[22]), (0x1b, 0x0f));
        // With start codes, a delimiter each, and the parameter sets before
        // the keyframe.
        let (aud, code) = (&[0, 0, 0, 1, 9, 0xf0][..], &[0, 0, 0, 1][..]);
        let key = [aud, code, SPS, code, PPS, code, &[0x65, 9, 9]].concat();
        // An ADTS header: LC, 48 kHz, stereo, and the frame's length with it.
        let frame = |n: usize, with: u8| {
            let length = n + 7;
            let sizes = [0x80, (length >> 3) as u8, (length << 5) as u8 | 0x1f, 0xfc];
            [&[0xff, 0xf1, 0x4c][..], &sizes, &vec![with; n]].concat()
        };
        let pes = |pid, pts, dts, id, start, data| Pes { pid, pts, dts, id, start, data };
        assert_eq!(
            read(&out),
            [
                pes(VIDEO_PID, 907_200, 900_000, 0xe0, true, key),
                pes(AUDIO_PID, 900_000, 900_000, 0xc0, true, frame(300, 1)),
                pes(AUDIO_PID, 901_920, 901_920, 0xc0, true, frame(5, 2)),
                pes(VIDEO_PID, 903_600, 903_600, 0xe0, false, [aud, code, &[0x41, 7]].concat()),
            ]
        );
        assert_eq!(clock(&out), [900_000 - 45_000, 903_600 - 45_000]);
        // What the tuner's readers start at is found in it.
        let mut scanner = ts::Scanner::default();
        assert_eq!(scanner.scan(&out), Some(2 * PACKET as i64));
        assert_eq!(scanner.codecs(), Some(ts::Codecs { video: Some("h264"), audio: Some("aac") }));
    }

    #[test]
    fn hevc_keeps_the_parameter_sets_it_comes_with() {
        let (vps, sps, pps, sei) = ([0x40, 1, 5], [0x42, 1, 6], [0x44, 1, 7], [0x4e, 1, 8]);
        let set = |kind: u8, set: &[u8]| [&[0x80 | kind, 0, 1, 0, set.len() as u8], set].concat();
        let sets = [set(32, &vps), set(33, &sps), set(34, &pps), set(39, &sei), set(40, &[0x50, 1, 9])].concat();
        let config = [&[1; 21][..], &[0xff, 5], &sets].concat();
        let (code, aud) = (&[0, 0, 0, 1][..], &[0, 0, 0, 1, 0x46, 1, 0x50][..]);
        for kind in [b"hvc1", b"hev1"] {
            let entry = picture(kind, atom(b"hvcC", &[&config]));
            let init = init_of(&[trak(1, b"vide", 90_000, &entry, &[])]);
            // An IDR, a CRA not marked as a keyframe, and one with its own sets.
            let (idr, cra) = ([0x26, 1, 1], [0x2a, 1, 2]);
            let own = [nal(&sps), nal(&idr)].concat();
            let segment = fragment(&[(1, 0, &[(1, KEY, 0, &nal(&idr)), (1, OTHER, 0, &nal(&cra)), (1, KEY, 0, &own)])]);
            let out = made(&init, &segment);
            assert_eq!(out[PACKET + 17], 0x24);
            let sets = [aud, code, &vps, code, &sps, code, &pps, code, &sei].concat();
            let read = read(&out);
            assert_eq!(read[0].data, [&sets, code, &idr].concat());
            assert_eq!((&read[1].data, read[1].start), (&[&sets, code, &cra].concat(), true));
            assert_eq!(read[2].data, [aud, code, &sps, code, &idr].concat());
        }
    }

    #[test]
    fn a_keyframe_gets_the_parameter_sets_sent_last() {
        let (sps, pps, idr) = ([0x67, 8, 8], [0x68, 8], [0x65, 1]);
        let own = [nal(&sps), nal(&pps), nal(&idr)].concat();
        let segment = fragment(&[(1, 0, &[(1, KEY, 0, &own), (1, KEY, 0, &nal(&idr))])]);
        let read = read(&made(&h264_alone(), &segment));
        assert_eq!(read[0].data, read[1].data);
        assert!(!read[1].data.windows(SPS.len()).any(|w| w == SPS));
    }

    #[test]
    fn ac3_and_eac3_go_in_as_they_are() {
        for (kind, config, stream, name) in [(b"ac-3", b"dac3", 0x81, b"AC-3"), (b"ec-3", b"dec3", 0x87, b"EAC3")] {
            let init = init_of(&[trak(2, b"soun", 48_000, &sound(kind, atom(config, &[&[1, 2, 3]])), &[])]);
            let out = made(&init, &fragment(&[(2, 48_000, &[(1536, 0, 0, &[0x0b, 0x77, 1]), (1536, 0, 0, &[0x0b])])]));
            assert_eq!((out[PACKET + 17], &out[PACKET + 24..PACKET + 28]), (stream, &name[..]));
            let read = read(&out);
            assert_eq!(read.iter().map(|p| (p.id, p.pts)).collect::<Vec<_>>(), [(0xbd, 90_000), (0xbd, 92_880)]);
            assert_eq!(read[0].data, [0x0b, 0x77, 1]);
            // Alone, it has the clock.
            assert_eq!(clock(&out), [45_000, 47_880]);
        }
    }

    #[test]
    fn the_aac_a_header_describes_is_told_from_the_others() {
        // The sample rate's index and the channels of its header.
        let header = |config: &[u8]| {
            let entry = mp4a(config);
            aac(find(&entry[8 + 28..], b"esds").unwrap())
                .map(|h| (h[2] >> 6, h[2] >> 2 & 15, (h[2] & 1) << 2 | h[3] >> 6))
        };
        assert_eq!(header(LC), Some((1, 3, 2)));
        // HE-AAC, version 2 too, is described as the LC inside it, at its rate.
        assert_eq!(header(&[0x2b, 0x11, 0x88, 0x00]), Some((1, 6, 2)));
        assert_eq!(header(&[0xeb, 0x09, 0x88, 0x00]), Some((1, 6, 1)));
        // Its rate written out: 48,000.
        assert_eq!(header(&[0x17, 0x80, 0x5d, 0xc0, 0x10]), Some((1, 3, 2)));
        // xHE-AAC; frames of 960 samples; speakers described on their own.
        assert_eq!(header(&[0xf9, 0x46, 0x40]), None);
        assert_eq!(header(&[0x11, 0x94]), None);
        assert_eq!(header(&[0x11, 0x80]), None);
        assert_eq!(header(&[]), None);
        // MP3 comes under the same name.
        let mut esds = find(&mp4a(LC)[36..], b"esds").unwrap().to_vec();
        assert!(aac(&esds).is_some());
        esds[14] = 0x6b;
        assert_eq!(aac(&esds), None);
    }

    #[test]
    fn edit_lists_and_offsets_before_zero_keep_sound_and_picture_in_step() {
        let frame = nal(&[0x65]);
        // The picture starts 80 ms into its media and the sound 1024 samples
        // in, after half a second of nothing.
        let init = init_of(&[
            trak(1, b"vide", 1000, &avc1(), &[(500, -1), (0, 80)]),
            trak(2, b"soun", 48_000, &mp4a(LC), &[(500, -1), (0, 1024)]),
        ]);
        let segment = fragment(&[(1, 1000, &[(40, KEY, 80, &frame)]), (2, 49_024, &[(1024, 0, 0, &[1])])]);
        let out = read(&made(&init, &segment));
        assert_eq!(
            out.iter().map(|p| (p.pid, p.pts, p.dts)).collect::<Vec<_>>(),
            [(VIDEO_PID, 135_000, 127_800), (AUDIO_PID, 135_000, 135_000)]
        );
        // Shown before the fragments say it is decoded: decoded sooner, from
        // then on.
        let mut remux = Remux::default();
        remux.init(&h264_aac()).unwrap();
        let times = |out: Vec<u8>| read(&out).iter().map(|p| (p.pts, p.dts)).collect::<Vec<_>>();
        let first = fragment(&[(1, 1000, &[(40, KEY, 0, &frame), (40, OTHER, 40, &frame), (40, OTHER, -40, &frame)])]);
        assert_eq!(times(remux.segment(&first).unwrap()), [(90_000, 86_400), (97_200, 90_000), (93_600, 93_600)]);
        let second = fragment(&[(1, 1120, &[(40, KEY, 0, &frame)])]);
        assert_eq!(times(remux.segment(&second).unwrap()), [(100_800, 97_200)]);
        // One that turns out broken changes nothing.
        let cut_short = fragment(&[(1, 1120, &[(40, KEY, -500, &[0, 0, 0, 9, 0x65])])]);
        assert_eq!(remux.segment(&cut_short).unwrap_err(), BROKEN);
        assert_eq!(times(remux.segment(&second).unwrap()), [(100_800, 97_200)]);
        // Nor does its initialization section, read again.
        remux.init(&h264_aac()).unwrap();
        assert_eq!(times(remux.segment(&second).unwrap()), [(100_800, 97_200)]);
        // Another has a say of its own.
        remux.init(&h264_alone()).unwrap();
        assert_eq!(times(remux.segment(&second).unwrap()), [(100_800, 100_800)]);
        remux.init(&h264_aac()).unwrap();
        assert_eq!(times(remux.segment(&first).unwrap())[0], (90_000, 86_400));
        // No picture is shown seconds before it is decoded.
        let odd = fragment(&[(1, 1160, &[(40, KEY, -10_000, &frame)])]);
        assert_eq!(remux.segment(&odd).unwrap_err(), BROKEN);
        assert_eq!(times(remux.segment(&second).unwrap()), [(100_800, 97_200)]);
        // None is before 0.
        let start = fragment(&[(1, 0, &[(40, KEY, 0, &frame), (40, OTHER, 40, &frame)])]);
        assert_eq!(times(remux.segment(&start).unwrap()), [(0, 0), (7200, 0)]);
        // Sound with an offset is moved by it, whole.
        let sound = fragment(&[(2, 48_000, &[(1024, 0, -16, &[1])])]);
        assert_eq!(times(remux.segment(&sound).unwrap()), [(89_970, 89_970)]);
    }

    #[test]
    fn a_new_initialization_section_goes_on_in_the_same_stream() {
        let mut remux = Remux::default();
        let mut out = Vec::new();
        let (idr, sound) = (nal(&[0x65; 400]), [3; 10]);
        for (init, version) in [(h264_aac(), 0), (h264_aac(), 0), (h264_alone(), 1), (h264_aac(), 2)] {
            remux.init(&init).unwrap();
            let made = remux.segment(&fragment(&[(1, 0, &[(40, KEY, 0, &idr)]), (2, 0, &[(1024, 0, 0, &sound)])]));
            let made = made.unwrap();
            assert_eq!(made[PACKET + 10] >> 1 & 0x1f, version, "the PMT's");
            out.extend(made);
        }
        // Each stream's packets are counted on.
        let mut counts = std::collections::HashMap::new();
        for p in out.as_chunks::<PACKET>().0 {
            let count = p[3] & 0x0f;
            if let Some(last) = counts.insert(ts::packet_pid(p), count) {
                assert_eq!(count, (last + 1) & 0x0f, "PID {}", ts::packet_pid(p));
            }
        }
        assert_eq!(counts.len(), 4);
    }

    #[test]
    fn samples_are_found_wherever_a_fragment_says_they_are() {
        // Defaults from the `trex` and `tfhd`, runs one after another, and
        // data placed from the file's start, or after the last track's.
        let traf = |id: u32, has: u32, fields: &[u32], runs: &[Vec<u32>]| {
            let runs: Vec<u8> = runs.iter().flat_map(|r| atom(b"trun", &[&numbers(r)])).collect();
            let tfhd = atom(b"tfhd", &[&numbers(&[has, id]), &numbers(fields)]);
            atom(b"traf", &[&tfhd, &atom(b"tfdt", &[&numbers(&[0, 0])]), &runs])
        };
        let data: Vec<u8> = (10..20).collect();
        let segment = |head: usize| {
            let first = traf(9, 0x01 | 0x10, &[0, head as u32, 2], &[vec![0, 1]]);
            let second = traf(2, 0x08, &[480], &[vec![0, 1], vec![0x200, 2, 1, 2]]);
            [atom(b"moof", &[&first, &second]), atom(b"mdat", &[&data])].concat()
        };
        let head = segment(0).len() - data.len();
        let trex = atom(b"trex", &[&numbers(&[0, 2, 1, 7, 4, 0])]);
        let mut init = init_of(&[trak(2, b"soun", 48_000, &mp4a(LC), &[])]);
        let (moov_at, more) = (atom(b"ftyp", &[b"iso5"]).len(), atom(b"mvex", &[&trex]));
        init.extend_from_slice(&more);
        let length = (init.len() - moov_at) as u32;
        init[moov_at..moov_at + 4].copy_from_slice(&length.to_be_bytes());
        let out = read(&made(&init, &segment(head)));
        let samples: Vec<_> = out.iter().map(|p| (p.pts, p.data[7..].to_vec())).collect();
        assert_eq!(samples, [(0, vec![12, 13, 14, 15]), (900, vec![16]), (1800, vec![17, 18])]);
    }

    #[test]
    fn what_cant_be_read_is_said() {
        // Broken, it may come whole the next time; the rest stays as it is.
        let broken = |init: &[u8]| matches!(Remux::default().init(init), Err(Unread::Broken(why)) if why == NOT_MP4);
        let refused = |tracks: &[Vec<u8>]| match Remux::default().init(&init_of(tracks)) {
            Err(Unread::Never(why)) => why,
            other => panic!("{other:?}"),
        };
        let encrypted = |handler, entry: &[u8; 4]| trak(1, handler, 1000, &atom(entry, &[&[0; 200]]), &[]);
        assert_eq!(refused(&[encrypted(b"vide", b"encv")]), ENCRYPTED);
        assert_eq!(refused(&[trak(1, b"vide", 1000, &avc1(), &[]), encrypted(b"soun", b"enca")]), ENCRYPTED);
        let av1 = trak(1, b"vide", 1000, &picture(b"av01", Vec::new()), &[]);
        let aac = trak(2, b"soun", 48_000, &mp4a(LC), &[]);
        assert_eq!(refused(&[av1, aac.clone()]), "the provider's video is AV1, which isn't read");
        let opus = trak(3, b"soun", 48_000, &sound(b"Opus", Vec::new()), &[]);
        assert_eq!(refused(std::slice::from_ref(&opus)), "the provider's sound is Opus, which isn't read");
        assert!(broken(&init_of(&[trak(1, b"subt", 1000, &atom(b"stpp", &[]), &[])])));
        assert!(broken(b"<html>not found</html>") && broken(b""));

        // A picture plays without the sound; another sound is taken for it.
        let picture = trak(1, b"vide", 1000, &avc1(), &[]);
        let mut remux = Remux::default();
        remux.init(&init_of(&[picture.clone(), opus.clone()])).unwrap();
        assert_eq!(remux.left_out(), Some("Opus"));
        let frame = nal(&[0x65]);
        let segment = fragment(&[(3, 0, &[(960, 0, 0, &[1])]), (1, 0, &[(40, KEY, 0, &frame)])]);
        assert_eq!(read(&remux.segment(&segment).unwrap()).len(), 1);
        remux.init(&init_of(&[picture, opus, aac])).unwrap();
        assert_eq!(remux.left_out(), None);
        // Neither is what isn't a fragment, or has no time.
        assert!(remux.segment(b"<html>not found</html>").is_err());
        let mut untimed = segment.clone();
        let at = untimed.windows(4).position(|w| w == b"tfdt").unwrap();
        untimed[at] = b'x';
        // The first is another track's: that one needs none.
        assert!(remux.segment(&untimed).is_ok());
        let at = segment.windows(4).rposition(|w| w == b"tfdt").unwrap();
        untimed[at] = b'x';
        assert!(remux.segment(&untimed).unwrap_err().contains("when it plays"));
    }

    #[test]
    fn what_a_provider_claims_is_held_to_the_bytes_it_sent() {
        let frame = nal(&[0x65, 1, 2]);
        let (init, segment) =
            (h264_aac(), fragment(&[(1, 0, &[(40, KEY, 0, &frame)]), (2, 0, &[(1024, 0, 0, &[1; 9])])]));
        // Cut short, or with any byte another: an error or a stream, never a
        // panic, and no more than its bound.
        let bound = segment.len() * GROWTH + GROWTH_SLACK + PACKET;
        for cut in 0..init.len() {
            assert!(Remux::default().init(&init[..cut]).is_err(), "{cut}");
        }
        for at in 0..init.len() {
            for with in [0, 1, 0x7f, 0xff] {
                let mut init = init.clone();
                init[at] = with;
                let mut remux = Remux::default();
                if remux.init(&init).is_ok() {
                    assert!(
                        remux.segment(&segment).is_ok_and(|out| out.len() < bound) || remux.segment(&segment).is_err()
                    );
                }
            }
        }
        let mut remux = Remux::default();
        remux.init(&init).unwrap();
        // Of several fragments too, but where the first ends, or the 12 bytes
        // the second starts with do, and in the 8 that start a box after those.
        let several = segment.repeat(2);
        for cut in (0..several.len()).filter(|&cut| !matches!(cut.wrapping_sub(segment.len()), 0..8 | 12..20)) {
            assert!(remux.segment(&several[..cut]).is_err(), "{cut}");
        }
        for at in 0..segment.len() {
            for with in [0, 1, 0x7f, 0xff] {
                let mut segment = segment.clone();
                segment[at] = with;
                if let Ok(out) = remux.segment(&segment) {
                    assert!(out.len() < bound);
                }
            }
        }

        // Four thousand million samples in twenty bytes.
        let flood = |has: u32, count: u32, fields: &[u32]| {
            let boxes = [
                atom(b"tfhd", &[&numbers(&[0x02_0010, 2, 1])]),
                atom(b"tfdt", &[&numbers(&[0, 0])]),
                atom(b"trun", &[&numbers(&[has, count]), &numbers(fields)]),
            ];
            atom(b"moof", &[&atom(b"traf", &[&boxes.concat()])])
        };
        assert_eq!(remux.segment(&flood(0, u32::MAX, &[])).unwrap_err(), TOO_LARGE);
        // The same bytes taken again and again.
        let mut again = flood(0x01, 1, &[0]);
        let run = again.split_off(again.len() - 20);
        let runs = run.repeat(200);
        let grown = (runs.len() - run.len()) as u32;
        for at in [0, 8] {
            let size = u32::from_be_bytes(again[at..at + 4].try_into().unwrap()) + grown;
            again[at..at + 4].copy_from_slice(&size.to_be_bytes());
        }
        let again = [again, runs].concat();
        assert!(remux.segment(&again).is_ok(), "a byte each");
        let whole = again.len() as u32;
        let at = again.windows(4).position(|w| w == b"tfhd").unwrap() + 12;
        let again = [&again[..at], &whole.to_be_bytes(), &again[at + 4..]].concat();
        assert_eq!(remux.segment(&again).unwrap_err(), BROKEN);
        // Parameter sets larger than any are.
        let config = [&[1, 0x64, 0, 0x1e, 0xff, 0xe1, 0xff, 0xff][..], &[0x67; 65_535], &[0]].concat();
        let entry = picture(b"avc1", atom(b"avcC", &[&config]));
        assert!(Remux::default().init(&init_of(&[trak(1, b"vide", 1000, &entry, &[])])).is_err());
    }

    #[test]
    fn any_bytes_are_made_into_whole_packets_or_refused() {
        let hevc = {
            let sets = [&[0x80 | 32, 0, 1, 0, 3, 0x40, 1, 5][..], &[0x80 | 33, 0, 1, 0, 3, 0x42, 1, 6]].concat();
            picture(b"hvc1", atom(b"hvcC", &[&[1; 21], &[0xff, 2], &sets]))
        };
        let inits = [
            h264_aac(),
            init_of(&[
                trak(1, b"vide", 90_000, &hevc, &[(500, -1), (0, 80)]),
                trak(2, b"soun", 48_000, &sound(b"ec-3", atom(b"dec3", &[&[1, 2, 3]])), &[(0, 1024)]),
            ]),
        ];
        let frames = [nal(&[0x65; 300]), [nal(&[0x67, 1]), nal(&[0x68, 1]), nal(&[0x41; 40])].concat()];
        let segments = [0, 1 << 40].map(|start| {
            let pictures = [(40, KEY, 80, &frames[0][..]), (40, OTHER, -40, &frames[1]), (40, OTHER, 0, &frames[1])];
            let sounds = [(1024, 0, 0, &[1; 300][..]), (1024, 0, 0, &[2; 5])];
            fragment(&[(1, start, &pictures), (2, start, &sounds)])
        });
        let whole = made(&inits[0], &segments[0]);
        assert!(whole.len() > 4 * PACKET);
        let input = move |rng: &mut Rng| {
            // Often one of the two is whole, so the other is read further.
            let init = rng.pick(&inits).clone();
            let init = if rng.one_in(2) { init } else { rng.mutate(&init) };
            let data = rng.pick(&segments).clone();
            let data = [rng.mutate(&data), if rng.one_in(4) { rng.bytes(1024) } else { data }];
            (Bytes(init), data.map(Bytes))
        };
        let limit = |(init, data): &(Bytes, [Bytes; 2])| {
            16 * (init.0.len() + data.iter().map(|data| data.0.len()).sum::<usize>()) + 4 * GROWTH_SLACK
        };
        fuzz::check("live fMP4 segments", 4000, input, limit, |(init, segments)| {
            let mut remux = Remux::default();
            if remux.init(&init.0).is_err() {
                return;
            }
            for Bytes(segment) in segments {
                let Ok(out) = remux.segment(segment) else { continue };
                assert!(out.len() <= segment.len() * GROWTH + GROWTH_SLACK + PACKET);
                let (packets, rest) = out.as_chunks::<PACKET>();
                assert!(rest.is_empty() && packets.iter().all(|p| p[0] == ts::SYNC && ts::payload(p).is_some()));
            }
        });
    }
}
