// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/mdns.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: a browser's half of it, reading a response's records
// and writing a query; its responder's half left out, and writing a response
// kept for tests.
//! The little of DNS's wire format (RFC 1035, RFC 6762) that looking for
//! devices needs ([`crate::discovery`]): writing a query, and reading the
//! records of a response. What is read comes from any device on the network:
//! names, counts and pointers are bounded, and nothing read is kept beyond
//! what a device says of itself.

use std::net::Ipv4Addr;

pub const TYPE_A: u16 = 1;
pub const TYPE_PTR: u16 = 12;
pub const TYPE_TXT: u16 = 16;
pub const TYPE_SRV: u16 = 33;
const CLASS_IN: u16 = 1;

/// A name's length at most, as RFC 1035 has it.
const MAX_NAME: usize = 255;
/// A label's length at most.
pub const MAX_LABEL: usize = 63;
/// Compression pointers followed in one name, at most.
const MAX_POINTERS: usize = 16;
/// Records read from one response, and strings from one TXT record, at
/// most: a device's answer has a handful.
const MAX_ENTRIES: usize = 32;

/// A name, label by label. An instance's label may hold dots and any UTF-8
/// (DNS-SD, RFC 6763 §4.3): labels are never split on dots.
pub type Name = Vec<String>;

/// Whether two names are the same: labels compare without ASCII case, as
/// DNS's do.
pub fn same(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// The records of a response, its answers and additionals alike, of the
/// kinds [`Data`] holds; others are skipped, and so are goodbyes. `None`
/// for anything but a well-formed response within the bounds.
pub fn records(packet: &[u8]) -> Option<Vec<(Name, Data)>> {
    let header = packet.get(..12)?;
    let word = |at: usize| u16::from_be_bytes([header[at], header[at + 1]]);
    let flags = word(2);
    // A response, opcode 0 (a standard query's) and a response code of 0
    // only (RFC 6762 §18.3 and §18.11).
    if flags & 0x8000 == 0 || flags & 0x7800 != 0 || flags & 0x000F != 0 {
        return None;
    }
    let questions = usize::from(word(4));
    let count = usize::from(word(6)) + usize::from(word(8)) + usize::from(word(10));
    let mut at = 12;
    for _ in 0..questions.min(MAX_ENTRIES) {
        at = skip_name(packet, at)? + 4;
    }
    let mut out = Vec::new();
    for _ in 0..count.min(MAX_ENTRIES) {
        let (name, next) = read_name(packet, at)?;
        let fixed = packet.get(next..next + 10)?;
        let kind = u16::from_be_bytes([fixed[0], fixed[1]]);
        let ttl = u32::from_be_bytes([fixed[4], fixed[5], fixed[6], fixed[7]]);
        let length = usize::from(u16::from_be_bytes([fixed[8], fixed[9]]));
        let start = next + 10;
        let data = packet.get(start..start + length)?;
        at = start + length;
        if ttl == 0 {
            continue;
        }
        let read = match kind {
            TYPE_A if length == 4 => Some(Data::A(Ipv4Addr::new(data[0], data[1], data[2], data[3]))),
            // Names in the data may point back into the packet.
            TYPE_PTR => Some(Data::Ptr(read_name(packet, start)?.0)),
            TYPE_SRV if length > 6 => {
                let port = u16::from_be_bytes([data[4], data[5]]);
                Some(Data::Srv { port, target: read_name(packet, start + 6)?.0 })
            }
            TYPE_TXT => {
                let mut strings = Vec::new();
                let mut i = 0;
                while i < data.len() && strings.len() < MAX_ENTRIES {
                    let len = usize::from(data[i]);
                    let s = data.get(i + 1..i + 1 + len)?;
                    strings.push(String::from_utf8_lossy(s).into_owned());
                    i += 1 + len;
                }
                Some(Data::Txt(strings))
            }
            _ => None,
        };
        out.extend(read.map(|data| (name, data)));
    }
    Some(out)
}

/// The name at `at` in `packet`, and where what follows it begins.
/// Compression pointers must point before the label that points, and are
/// followed [`MAX_POINTERS`] times at most, which ends a loop between
/// them.
fn read_name(packet: &[u8], mut at: usize) -> Option<(Name, usize)> {
    let mut labels = Vec::new();
    let mut length = 0;
    let mut after = None;
    let mut jumps = 0;
    loop {
        let len = usize::from(*packet.get(at)?);
        match len {
            0 => {
                return Some((labels, after.unwrap_or(at + 1)));
            }
            1..=63 => {
                let label = packet.get(at + 1..at + 1 + len)?;
                length += len + 1;
                if length > MAX_NAME {
                    return None;
                }
                labels.push(String::from_utf8_lossy(label).into_owned());
                at += 1 + len;
            }
            0xC0..=0xFF => {
                let target = ((len & 0x3F) << 8) | usize::from(*packet.get(at + 1)?);
                jumps += 1;
                if target >= at || jumps > MAX_POINTERS {
                    return None;
                }
                after.get_or_insert(at + 2);
                at = target;
            }
            // 0x40 and 0x80, extended label types, aren't used.
            _ => return None,
        }
    }
}

/// Where the name at `at` ends, without reading it.
fn skip_name(packet: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let len = usize::from(*packet.get(at)?);
        match len {
            0 => return Some(at + 1),
            1..=63 => at += 1 + len,
            0xC0..=0xFF => return Some(at + 2),
            _ => return None,
        }
    }
}

/// What a record says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Data {
    A(Ipv4Addr),
    Ptr(Name),
    Srv { port: u16, target: Name },
    Txt(Vec<String>),
}

/// A query for `name`'s records of `kind`, as a browser sends it.
pub fn write_query(name: &[String], kind: u16) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    write_name(&mut out, name);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    out
}

/// Writes `name` uncompressed; each label is bounded to [`MAX_LABEL`] bytes.
fn write_name(out: &mut Vec<u8>, name: &[String]) {
    for label in name {
        let label = &label.as_bytes()[..label.len().min(MAX_LABEL)];
        out.push(label.len() as u8);
        out.extend_from_slice(label);
    }
    out.push(0);
}

/// Writing a response, as a device sends one: for tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A record to send.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct Record {
        pub name: Name,
        pub data: Data,
        /// Seconds; 0 says goodbye.
        pub ttl: u32,
    }

    fn kind(data: &Data) -> u16 {
        match data {
            Data::A(_) => TYPE_A,
            Data::Ptr(_) => TYPE_PTR,
            Data::Srv { .. } => TYPE_SRV,
            Data::Txt(_) => TYPE_TXT,
        }
    }

    /// A response with `answers` and `additionals`.
    pub(crate) fn write(answers: &[Record], additionals: &[Record]) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        for word in [0, 0x8400, 0, answers.len() as u16, 0, additionals.len() as u16] {
            out.extend_from_slice(&word.to_be_bytes());
        }
        for record in answers.iter().chain(additionals) {
            write_name(&mut out, &record.name);
            out.extend_from_slice(&kind(&record.data).to_be_bytes());
            out.extend_from_slice(&CLASS_IN.to_be_bytes());
            out.extend_from_slice(&record.ttl.to_be_bytes());
            let at = out.len();
            out.extend_from_slice(&[0, 0]);
            match &record.data {
                Data::A(ip) => out.extend_from_slice(&ip.octets()),
                Data::Ptr(name) => write_name(&mut out, name),
                Data::Srv { port, target } => {
                    out.extend_from_slice(&[0, 0, 0, 0]);
                    out.extend_from_slice(&port.to_be_bytes());
                    write_name(&mut out, target);
                }
                Data::Txt(strings) => {
                    for s in strings {
                        let s = &s.as_bytes()[..s.len().min(255)];
                        out.push(s.len() as u8);
                        out.extend_from_slice(s);
                    }
                }
            }
            let length = (out.len() - at - 2) as u16;
            out[at..at + 2].copy_from_slice(&length.to_be_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Record, write};
    use super::*;

    fn name(text: &str) -> Name {
        text.split('.').map(str::to_owned).collect()
    }

    #[test]
    fn a_devices_records_are_read_from_its_response() {
        let instance = name("Chromecast-1a2b._googlecast._tcp.local");
        let host = name("1a2b.local");
        let ptr = Record { name: name("_googlecast._tcp.local"), data: Data::Ptr(instance.clone()), ttl: 120 };
        let rest = [
            Record { name: instance.clone(), data: Data::Srv { port: 8009, target: host.clone() }, ttl: 120 },
            Record {
                name: instance.clone(),
                data: Data::Txt(vec!["id=1a2b".into(), "fn=Living room".into()]),
                ttl: 120,
            },
            Record { name: host.clone(), data: Data::A(Ipv4Addr::new(192, 168, 1, 30)), ttl: 120 },
            Record { name: name("old.local"), data: Data::A(Ipv4Addr::new(192, 168, 1, 31)), ttl: 0 },
        ];
        let p = write(std::slice::from_ref(&ptr), &rest);
        let read = records(&p).unwrap();
        assert_eq!(read.len(), 4, "the goodbye is left out");
        assert_eq!(read[0], (name("_googlecast._tcp.local"), Data::Ptr(instance.clone())));
        assert_eq!(read[1], (instance.clone(), Data::Srv { port: 8009, target: host.clone() }));
        assert_eq!(read[2].1, Data::Txt(vec!["id=1a2b".into(), "fn=Living room".into()]));
        assert_eq!(read[3], (host, Data::A(Ipv4Addr::new(192, 168, 1, 30))));
        // Cut short, a query, or an error: none, or fewer.
        for end in 12..p.len() - 1 {
            assert!(records(&p[..end]).is_none_or(|r| r.len() < 4), "{end}");
        }
        assert_eq!(records(&write_query(&name("_googlecast._tcp.local"), TYPE_PTR)), None);
        let mut failed = p.clone();
        failed[3] |= 3;
        assert_eq!(records(&failed), None);
    }

    #[test]
    fn crafted_names_are_refused() {
        let header = |n: u8| vec![0, 0, 0x84, 0, 0, 0, 0, n, 0, 0, 0, 0];
        // A pointer to itself, and one forward.
        let mut p = header(1);
        p.extend_from_slice(b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x78\x00\x04\x01\x02\x03\x04");
        assert_eq!(records(&p), None);
        let mut p = header(1);
        p.extend_from_slice(b"\xc0\x40\x00\x01\x00\x01\x00\x00\x00\x78\x00\x04\x01\x02\x03\x04");
        assert_eq!(records(&p), None);
        // Longer than 255 bytes.
        let mut p = header(1);
        for _ in 0..5 {
            p.push(63);
            p.extend_from_slice(&[b'a'; 63]);
        }
        p.extend_from_slice(b"\x00\x00\x01\x00\x01\x00\x00\x00\x78\x00\x04\x01\x02\x03\x04");
        assert_eq!(records(&p), None);
        // An extended label type, and a count far above what follows.
        let mut p = header(1);
        p.extend_from_slice(b"\x41\x00\x00\x01\x00\x01\x00\x00\x00\x78\x00\x04\x01\x02\x03\x04");
        assert_eq!(records(&p), None);
        let mut p = header(255);
        p.extend_from_slice(b"\x01a\x00\x00\x01\x00\x01\x00\x00\x00\x78\x00\x04\x01\x02\x03\x04");
        assert_eq!(records(&p), None, "the second record isn't there");
        assert_eq!(records(&[0; 5]), None);
    }
}
