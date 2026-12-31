// From Pley's packages/transcoder-api/src/ts.rs, Copyright (c) 2026 the Pley authors.
//! The MPEG-TS a tuned feed comes as, read as far as a reader joining it
//! late needs: the tables a demuxer wants before anything else (PAT and
//! PMT), where video keyframes start, and what the PMT says the streams
//! are. A reader is handed the tables and what came from a keyframe, so its
//! picture starts whole.

use bytes::Bytes;

/// An MPEG-TS packet's size, and the byte it starts with.
pub const PACKET: usize = 188;
pub const SYNC: u8 = 0x47;

/// What a feed's streams are, as its PMT says: FFmpeg's names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Codecs {
    /// `h264`, `hevc`, `mpeg2video`.
    pub video: Option<&'static str>,
    /// `aac`, `aac_latm`, `mp2`, `ac3`, `eac3`.
    pub audio: Option<&'static str>,
}

/// Reads the packets of a stream chunk by chunk (packets run across
/// chunks), keeping its tables.
#[derive(Debug, Default)]
pub struct Scanner {
    /// The packets were found: the next chunk goes on where this one ended.
    synced: bool,
    /// The start of a packet the last chunk cut short.
    carry: Vec<u8>,
    pat: Option<Bytes>,
    pmt_pid: Option<u16>,
    pmt: Option<Bytes>,
}

impl Scanner {
    /// Where the last video keyframe's first packet starts, from the start
    /// of `chunk`: below 0 when it began in the chunk before.
    pub fn scan(&mut self, chunk: &[u8]) -> Option<i64> {
        let mut keyframe = None;
        let mut at = 0;
        if !self.carry.is_empty() {
            let need = PACKET - self.carry.len();
            if chunk.len() < need {
                self.carry.extend_from_slice(chunk);
                return None;
            }
            let mut packet = std::mem::take(&mut self.carry);
            let back = i64::try_from(packet.len()).unwrap_or(0);
            packet.extend_from_slice(&chunk[..need]);
            if self.packet(&packet) {
                keyframe = Some(-back);
            }
            at = need;
        }
        if !self.synced {
            at += sync(&chunk[at..])?;
            self.synced = true;
        }
        while at + PACKET <= chunk.len() {
            if chunk[at] != SYNC {
                // Lost: found again further on, or in the next chunk.
                match sync(&chunk[at..]) {
                    Some(skip) => at += skip,
                    None => {
                        self.synced = false;
                        return keyframe;
                    }
                }
                continue;
            }
            if self.packet(&chunk[at..at + PACKET]) {
                keyframe = i64::try_from(at).ok();
            }
            at += PACKET;
        }
        if at < chunk.len() {
            if chunk[at] == SYNC {
                self.carry = chunk[at..].to_vec();
            } else {
                self.synced = false;
            }
        }
        keyframe
    }

    /// Reads one whole packet: whether it starts a video keyframe.
    fn packet(&mut self, packet: &[u8]) -> bool {
        if packet[0] != SYNC || packet[1] & 0x40 == 0 {
            return false;
        }
        let pid = packet_pid(packet);
        if pid == 0 {
            self.pat = Some(Bytes::copy_from_slice(packet));
            self.pmt_pid = pmt_pid(packet).or(self.pmt_pid);
            false
        } else if Some(pid) == self.pmt_pid {
            self.pmt = Some(Bytes::copy_from_slice(packet));
            false
        } else {
            is_video_keyframe(packet)
        }
    }

    /// The tables, PAT then PMT, once both have come.
    pub fn tables(&self) -> Option<[Bytes; 2]> {
        Some([self.pat.clone()?, self.pmt.clone()?])
    }

    /// What the PMT says the streams are, once it has come.
    pub fn codecs(&self) -> Option<Codecs> {
        self.pmt.as_deref().and_then(codecs)
    }
}

/// Where packets start in `data`: a sync byte with another a packet on, when
/// there's that much.
pub fn sync(data: &[u8]) -> Option<usize> {
    (0..data.len()).find(|&i| data[i] == SYNC && data.get(i + PACKET).is_none_or(|&b| b == SYNC))
}

/// A packet's PID.
pub fn packet_pid(packet: &[u8]) -> u16 {
    (u16::from(packet[1] & 0x1f) << 8) | u16::from(packet[2])
}

/// A packet's payload, after its adaptation field.
pub fn payload(packet: &[u8]) -> Option<&[u8]> {
    let control = (packet[3] >> 4) & 3;
    if control & 1 == 0 {
        return None;
    }
    let start = if control & 2 != 0 { 5 + usize::from(packet[4]) } else { 4 };
    packet.get(start..)
}

/// The PMT's PID, from a PAT packet: its first program's.
pub fn pmt_pid(packet: &[u8]) -> Option<u16> {
    let payload = payload(packet)?;
    let table = payload.get(1 + usize::from(*payload.first()?)..)?;
    // table_id 0, then the section's length and five bytes of header.
    if table.first() != Some(&0) {
        return None;
    }
    let length = usize::from((u16::from(*table.get(1)? & 0x0f) << 8) | u16::from(*table.get(2)?));
    let programs = table.get(8..(3 + length).saturating_sub(4))?;
    programs
        .as_chunks::<4>()
        .0
        .iter()
        .find(|p| p[0] != 0 || p[1] != 0)
        .map(|p| (u16::from(p[2] & 0x1f) << 8) | u16::from(p[3]))
}

/// What a PMT packet says its streams are: the first video and the first
/// audio.
pub fn codecs(packet: &[u8]) -> Option<Codecs> {
    let payload = payload(packet)?;
    let table = payload.get(1 + usize::from(*payload.first()?)..)?;
    if table.first() != Some(&2) {
        return None;
    }
    let length = usize::from((u16::from(*table.get(1)? & 0x0f) << 8) | u16::from(*table.get(2)?));
    let end = (3 + length).saturating_sub(4).min(table.len());
    let info = usize::from((u16::from(*table.get(10)? & 0x0f) << 8) | u16::from(*table.get(11)?));
    let mut at = 12 + info;
    let mut out = Codecs::default();
    while at + 5 <= end {
        let kind = table[at];
        let es_info = usize::from((u16::from(table[at + 3] & 0x0f) << 8) | u16::from(table[at + 4]));
        let descriptors = table.get(at + 5..(at + 5 + es_info).min(end)).unwrap_or_default();
        let tags = descriptor_tags(descriptors);
        let (video, audio) = match kind {
            0x01 | 0x02 => (Some("mpeg2video"), None),
            0x1b => (Some("h264"), None),
            0x24 => (Some("hevc"), None),
            0x0f => (None, Some("aac")),
            0x11 => (None, Some("aac_latm")),
            0x03 | 0x04 => (None, Some("mp2")),
            0x81 => (None, Some("ac3")),
            0x87 => (None, Some("eac3")),
            0x06 if tags.contains(&0x6a) => (None, Some("ac3")),
            0x06 if tags.contains(&0x7a) => (None, Some("eac3")),
            _ => (None, None),
        };
        out.video = out.video.or(video);
        out.audio = out.audio.or(audio);
        at += 5 + es_info;
    }
    Some(out)
}

fn descriptor_tags(mut descriptors: &[u8]) -> Vec<u8> {
    let mut tags = Vec::new();
    while descriptors.len() >= 2 {
        tags.push(descriptors[0]);
        let skip = 2 + usize::from(descriptors[1]);
        descriptors = descriptors.get(skip..).unwrap_or_default();
    }
    tags
}

/// A packet that starts a video PES at a random access point: a keyframe.
fn is_video_keyframe(packet: &[u8]) -> bool {
    let control = (packet[3] >> 4) & 3;
    let random_access = control & 2 != 0 && packet[4] > 0 && packet[5] & 0x40 != 0;
    random_access && payload(packet).is_some_and(|p| p.len() >= 4 && p[..3] == [0, 0, 1] && is_video_stream(p[3]))
}

/// Whether a PES stream id is a video's.
pub(crate) fn is_video_stream(id: u8) -> bool {
    (0xe0..=0xef).contains(&id)
}

/// Packets for tests: a PAT, a PMT naming H.264 and AAC, keyframes and
/// frames, as a feed's are.
#[cfg(any(test, feature = "conformance"))]
pub mod fake {
    use super::{PACKET, SYNC, packet_pid};
    use crate::mpegts::{self, AUDIO_STREAM_ID, VIDEO_STREAM_ID, apart, pes_header, read_time};

    /// What times count a second.
    pub const SECOND: u64 = mpegts::SECOND;
    pub const PMT_PID: u16 = 0x100;
    pub const VIDEO_PID: u16 = 0x101;
    pub const AUDIO_PID: u16 = 0x102;

    pub fn packet(pid: u16, start: bool, flags: Option<u8>, payload: &[u8]) -> Vec<u8> {
        let [high, low] = pid.to_be_bytes();
        let mut p = vec![SYNC, if start { 0x40 } else { 0 } | (high & 0x1f), low, 0x10];
        if let Some(flags) = flags {
            p[3] = 0x30;
            p.extend([1, flags]);
        }
        p.extend_from_slice(payload);
        p.resize(PACKET, 0xff);
        p
    }

    pub fn pat() -> Vec<u8> {
        let [high, low] = PMT_PID.to_be_bytes();
        packet(0, true, None, &[0, 0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xe0 | high, low, 0, 0, 0, 0])
    }

    /// A PMT naming H.264 video and ADTS AAC.
    pub fn pmt() -> Vec<u8> {
        let [vh, vl] = VIDEO_PID.to_be_bytes();
        let [ah, al] = AUDIO_PID.to_be_bytes();
        let body =
            [0, 1, 0xc1, 0, 0, 0xe0 | vh, vl, 0xf0, 0, 0x1b, 0xe0 | vh, vl, 0xf0, 0, 0x0f, 0xe0 | ah, al, 0xf0, 0];
        let length = u8::try_from(body.len() + 4).unwrap_or(0);
        let mut section = vec![0, 2, 0xb0, length];
        section.extend(body);
        section.extend([0, 0, 0, 0]);
        packet(PMT_PID, true, None, &section)
    }

    /// A keyframe's first packet, numbered `n`.
    pub fn keyframe(n: u8) -> Vec<u8> {
        packet(VIDEO_PID, true, Some(0x40), &[0, 0, 1, 0xe0, n])
    }

    /// A packet of a frame that isn't a keyframe.
    pub fn frame() -> Vec<u8> {
        packet(VIDEO_PID, true, Some(0), &[0, 0, 1, 0xe0])
    }

    /// A packet of audio.
    pub fn audio() -> Vec<u8> {
        packet(AUDIO_PID, true, Some(0x40), &[0, 0, 1, 0xc0])
    }

    /// The tables, a keyframe numbered `n` and `frames` frames: a second
    /// or so of a feed.
    pub fn gop(n: u8, frames: usize) -> Vec<u8> {
        let mut out = [pat(), pmt(), keyframe(n)].concat();
        for _ in 0..frames {
            out.extend(frame());
            out.extend(audio());
        }
        out
    }

    /// A second of a feed that has times: the tables, then a keyframe and
    /// sound at `t`.
    pub fn timed(t: u64) -> Vec<u8> {
        let start = |pid, id| {
            let mut pes = Vec::new();
            pes_header(&mut pes, id, t, None, None);
            packet(pid, true, Some(0x40), &pes)
        };
        [pat(), pmt(), start(VIDEO_PID, VIDEO_STREAM_ID), start(AUDIO_PID, AUDIO_STREAM_ID)].concat()
    }

    /// How long after the one before each keyframe of [`timed`] seconds is.
    pub fn steps(data: &[u8]) -> Vec<i64> {
        let keyframes = data.as_chunks::<PACKET>().0.iter().filter(|p| packet_pid(*p) == VIDEO_PID);
        let times: Vec<u64> = keyframes.map(|p| read_time([p[15], p[16], p[17], p[18], p[19]])).collect();
        times.windows(2).map(|t| apart(t[1], t[0])).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    fn scan(stream: &[u8], cuts: &[usize]) -> (Scanner, Vec<usize>) {
        let mut scanner = Scanner::default();
        let mut found = Vec::new();
        let mut from = 0;
        for &to in cuts.iter().chain([stream.len()].iter()) {
            if let Some(at) = scanner.scan(&stream[from..to]) {
                found.push(usize::try_from(i64::try_from(from).unwrap() + at).unwrap());
            }
            from = to;
        }
        (scanner, found)
    }

    #[test]
    fn keyframes_and_tables_are_found_across_chunks() {
        let stream = [pat(), pmt(), keyframe(1), frame(), audio(), keyframe(2), frame()].concat();
        let (scanner, found) = scan(&stream, &[400, 900]);
        assert_eq!(found, [2 * PACKET, 5 * PACKET]);
        let [p, m] = scanner.tables().unwrap();
        assert_eq!((p.to_vec(), m.to_vec()), (pat(), pmt()));
        assert_eq!(scanner.codecs(), Some(Codecs { video: Some("h264"), audio: Some("aac") }));
    }

    #[test]
    fn audio_marked_at_every_frame_is_no_keyframe() {
        let stream = [pat(), pmt(), audio(), audio()].concat();
        assert!(scan(&stream, &[]).1.is_empty());
        assert!(scan(b"not a transport stream", &[5]).1.is_empty());
    }

    #[test]
    fn a_pat_cut_short_is_no_pat() {
        // A pointer field leaving one byte of table.
        let mut p = packet(0, true, None, &[]);
        p[4] = u8::try_from(PACKET - 6).unwrap();
        p[PACKET - 1] = 0;
        assert_eq!(pmt_pid(&p), None);
    }
}
