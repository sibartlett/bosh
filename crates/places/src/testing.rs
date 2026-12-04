//! A small country list written in MaxMind DB form
//! (<https://maxmind.github.io/MaxMind-DB/>), for tests: built in the test,
//! so nothing is downloaded and no list's license comes with it.

use std::collections::BTreeMap;
use std::net::IpAddr;

/// A country list to write: networks and their countries, and the
/// metadata its maker gives.
#[derive(Debug, Clone)]
pub struct TestList {
    /// `database_type`: DB-IP's is `DBIP-Country-Lite`, MaxMind's
    /// `GeoLite2-Country`.
    pub database_type: String,
    /// `description`, by language.
    pub description: BTreeMap<String, String>,
    /// When it was made, in seconds since 1970.
    pub build_epoch: u64,
    networks: Vec<(IpAddr, u8, String)>,
}

impl TestList {
    /// DB-IP's free country list, as its files say themselves, with the
    /// networks the tests use: Google's 8.8.8.0/24 (US), and the
    /// documentation ranges as Portugal, the US and Ireland, as the mockup
    /// places them.
    pub fn dbip(build_epoch: u64) -> Self {
        Self {
            database_type: "DBIP-Country-Lite".into(),
            description: BTreeMap::from([("en".into(), "IP to Country Lite by DB-IP".into())]),
            build_epoch,
            networks: Vec::new(),
        }
        .with_samples()
    }

    /// MaxMind's GeoLite2 Country, with the same networks.
    pub fn geolite2(build_epoch: u64) -> Self {
        Self {
            database_type: "GeoLite2-Country".into(),
            description: BTreeMap::from([("en".into(), "GeoLite2 Country database".into())]),
            build_epoch,
            networks: Vec::new(),
        }
        .with_samples()
    }

    /// Another maker's, named only by its description.
    pub fn other(build_epoch: u64, description: &str) -> Self {
        Self {
            database_type: "Example-Country".into(),
            description: BTreeMap::from([("en".into(), description.into())]),
            build_epoch,
            networks: Vec::new(),
        }
        .with_samples()
    }

    /// One with no networks at all: it opens, but answers nothing.
    pub fn empty(build_epoch: u64) -> Self {
        Self {
            database_type: "DBIP-Country-Lite".into(),
            description: BTreeMap::from([("en".into(), "IP to Country Lite by DB-IP".into())]),
            build_epoch,
            networks: Vec::new(),
        }
    }

    fn with_samples(self) -> Self {
        self.network("8.8.8.0", 24, "US")
            .network("81.2.69.0", 24, "GB")
            .network("203.0.113.0", 24, "PT")
            .network("198.51.100.16", 28, "US")
            .network("198.51.100.0", 29, "IE")
            .network("2001:4860::", 32, "US")
    }

    /// Places `address/prefix` in `country` (an ISO 3166 code).
    ///
    /// # Panics
    ///
    /// When `address` isn't an IP address: tests write it.
    #[allow(clippy::expect_used, reason = "tests write the addresses")]
    pub fn network(mut self, address: &str, prefix: u8, country: &str) -> Self {
        let ip = address.parse().expect("an IP address");
        self.networks.push((ip, prefix, country.into()));
        self
    }

    /// The list's bytes.
    pub fn bytes(&self) -> Vec<u8> {
        // The tree, over IPv6: IPv4 networks under ::/96, as MaxMind DB
        // files hold them.
        let mut root = Node::default();
        let mut countries: Vec<&str> = Vec::new();
        for (ip, prefix, country) in &self.networks {
            let index = countries.iter().position(|c| c == country).unwrap_or_else(|| {
                countries.push(country);
                countries.len() - 1
            });
            let (bits, len) = match ip {
                IpAddr::V4(v4) => (u128::from(u32::from(*v4)), 96 + usize::from(*prefix)),
                IpAddr::V6(v6) => (u128::from(*v6), usize::from(*prefix)),
            };
            root.insert(bits, len, 0, index);
        }
        // The data: a record for each country, `{country: {iso_code}}`.
        let mut data = Vec::new();
        let offsets: Vec<usize> = countries
            .iter()
            .map(|code| {
                let at = data.len();
                map(&mut data, 1);
                string(&mut data, "country");
                map(&mut data, 1);
                string(&mut data, "iso_code");
                string(&mut data, code);
                at
            })
            .collect();
        // Nodes numbered in preorder, the root first.
        let mut nodes: Vec<[Record; 2]> = Vec::new();
        number(&root, &mut nodes);
        let count = nodes.len();
        let mut out = Vec::new();
        for pair in &nodes {
            for record in pair {
                let value = match *record {
                    Record::Node(n) => n,
                    Record::Empty => count,
                    Record::Data(index) => count + 16 + offsets[index],
                };
                let value = u32::try_from(value).unwrap_or(u32::MAX);
                out.extend_from_slice(&value.to_be_bytes()[1..]);
            }
        }
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&data);
        out.extend_from_slice(b"\xAB\xCD\xEFMaxMind.com");
        map(&mut out, 9);
        string(&mut out, "binary_format_major_version");
        uint(&mut out, 5, 2);
        string(&mut out, "binary_format_minor_version");
        uint(&mut out, 5, 0);
        string(&mut out, "build_epoch");
        uint64(&mut out, self.build_epoch);
        string(&mut out, "database_type");
        string(&mut out, &self.database_type);
        string(&mut out, "description");
        map(&mut out, self.description.len());
        for (language, text) in &self.description {
            string(&mut out, language);
            string(&mut out, text);
        }
        string(&mut out, "ip_version");
        uint(&mut out, 5, 6);
        string(&mut out, "languages");
        array(&mut out, 1);
        string(&mut out, "en");
        string(&mut out, "node_count");
        uint(&mut out, 6, u64::try_from(count).unwrap_or(0));
        string(&mut out, "record_size");
        uint(&mut out, 5, 24);
        out
    }
}

#[derive(Default)]
struct Node {
    children: [Child; 2],
}

#[derive(Default)]
enum Child {
    #[default]
    Empty,
    Data(usize),
    Node(Box<Node>),
}

#[derive(Clone, Copy)]
enum Record {
    Empty,
    Data(usize),
    Node(usize),
}

impl Node {
    fn insert(&mut self, bits: u128, len: usize, depth: usize, data: usize) {
        let bit = usize::from((bits >> (127 - depth)) & 1 == 1);
        if depth + 1 == len {
            self.children[bit] = Child::Data(data);
            return;
        }
        let child = &mut self.children[bit];
        if !matches!(child, Child::Node(_)) {
            // A wider network already here is split: its data goes on
            // down both sides.
            let below = match child {
                Child::Data(d) => Some(*d),
                _ => None,
            };
            let mut node = Node::default();
            if let Some(d) = below {
                node.children = [Child::Data(d), Child::Data(d)];
            }
            *child = Child::Node(Box::new(node));
        }
        if let Child::Node(node) = child {
            node.insert(bits, len, depth + 1, data);
        }
    }
}

/// Numbers `node` and those under it, in preorder: its number is its index.
fn number(node: &Node, nodes: &mut Vec<[Record; 2]>) -> usize {
    let at = nodes.len();
    nodes.push([Record::Empty, Record::Empty]);
    for (side, child) in node.children.iter().enumerate() {
        let record = match child {
            Child::Empty => Record::Empty,
            Child::Data(d) => Record::Data(*d),
            Child::Node(n) => Record::Node(number(n, nodes)),
        };
        nodes[at][side] = record;
    }
    at
}

/// A field's control byte (and extended type), and its size.
fn control(out: &mut Vec<u8>, kind: u8, size: usize) {
    let (first, extra): (u8, Vec<u8>) = match size {
        0..=28 => (u8::try_from(size).unwrap_or(0), Vec::new()),
        29..=284 => (29, vec![u8::try_from(size - 29).unwrap_or(0)]),
        _ => (30, u16::try_from(size - 285).unwrap_or(0).to_be_bytes().to_vec()),
    };
    if kind <= 7 {
        out.push((kind << 5) | first);
    } else {
        out.push(first);
        out.push(kind - 7);
    }
    out.extend_from_slice(&extra);
}

fn string(out: &mut Vec<u8>, s: &str) {
    control(out, 2, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn map(out: &mut Vec<u8>, pairs: usize) {
    control(out, 7, pairs);
}

fn array(out: &mut Vec<u8>, items: usize) {
    control(out, 11, items);
}

/// A uint16 (5) or uint32 (6), in as few bytes as it takes.
fn uint(out: &mut Vec<u8>, kind: u8, value: u64) {
    let bytes = value.to_be_bytes();
    let skip = bytes.iter().take_while(|b| **b == 0).count();
    control(out, kind, 8 - skip);
    out.extend_from_slice(&bytes[skip..]);
}

fn uint64(out: &mut Vec<u8>, value: u64) {
    uint(out, 9, value);
}
