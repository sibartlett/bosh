//! A country list in MaxMind DB form: DB-IP's, MaxMind's GeoLite2, or
//! another maker's. Read whole into memory (8 MB for DB-IP's), checked,
//! and asked for an address's country.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use maxminddb::{PathElement, Reader};

use crate::Month;

/// The largest list read: a country list is under 10 MB; a city list,
/// at 120 MB, would answer too, but isn't what Bosh reads.
pub const LIST_AT_MOST: u64 = 256 * 1024 * 1024;

/// An address every country list places: Google's public DNS, in the US.
/// A list that has no country for it isn't a country list.
const KNOWN: IpAddr = IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8));

/// Who made a list, from its metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Maker {
    DbIp,
    GeoLite2,
    /// Another maker's, by the list's own description.
    Other(String),
}

impl Maker {
    pub fn word(&self) -> &'static str {
        match self {
            Self::DbIp => "dbip",
            Self::GeoLite2 => "geolite2",
            Self::Other(_) => "other",
        }
    }
}

/// The credit a list's maker asks for, on each page that shows its places:
/// its words, and its link where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    pub text: String,
    pub link: Option<String>,
}

/// A list that opened and answers.
pub struct List {
    reader: Reader<Vec<u8>>,
    pub maker: Maker,
    /// Its month, by when it was made.
    pub month: Option<Month>,
    pub credit: Arc<Credit>,
}

impl std::fmt::Debug for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("List").field("maker", &self.maker).field("month", &self.month).finish_non_exhaustive()
    }
}

/// Why a list can't be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ListError {
    #[error("it isn't a list in MaxMind DB form: {0}")]
    NotAList(String),
    #[error("it has no country for an address every country list places")]
    NoCountries,
    #[error("it's larger than {LIST_AT_MOST} bytes")]
    TooLarge,
}

impl List {
    /// Opens `bytes` as a list, checking the whole of it first: a list
    /// comes from outside, and is read for as long as it's in use.
    pub fn open(bytes: Vec<u8>) -> Result<Self, ListError> {
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > LIST_AT_MOST {
            return Err(ListError::TooLarge);
        }
        let reader = Reader::from_source(bytes).map_err(|err| ListError::NotAList(err.to_string()))?;
        reader.verify().map_err(|err| ListError::NotAList(err.to_string()))?;
        let meta = reader.metadata();
        let english = meta.description.get("en").or_else(|| meta.description.values().next()).cloned();
        let kind = meta.database_type.to_ascii_lowercase();
        let maker = if kind.starts_with("dbip") || english.as_deref().is_some_and(|d| d.contains("DB-IP")) {
            Maker::DbIp
        } else if kind.starts_with("geolite2") {
            Maker::GeoLite2
        } else {
            Maker::Other(english.clone().unwrap_or_else(|| meta.database_type.clone()))
        };
        let credit = match &maker {
            Maker::DbIp => Credit { text: "IP Geolocation by DB-IP".into(), link: Some("https://db-ip.com".into()) },
            Maker::GeoLite2 => {
                Credit { text: "GeoLite2 data created by MaxMind".into(), link: Some("https://www.maxmind.com".into()) }
            }
            Maker::Other(name) => Credit { text: name.clone(), link: None },
        };
        let month = i64::try_from(meta.build_epoch).ok().and_then(|secs| Month::of_ms(secs.saturating_mul(1000)));
        let list = Self { reader, maker, month, credit: Arc::new(credit) };
        if list.country(KNOWN).is_none() {
            return Err(ListError::NoCountries);
        }
        Ok(list)
    }

    /// The country `ip` is in, as an ISO 3166 code; none when the list
    /// doesn't have it.
    pub fn country(&self, ip: IpAddr) -> Option<String> {
        let ip = ip.to_canonical();
        let found = self.reader.lookup(ip).ok()?;
        let code: Option<String> =
            found.decode_path(&[PathElement::Key("country"), PathElement::Key("iso_code")]).ok()?;
        code.filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestList;

    // 2026-12-02, as DB-IP's December list says.
    const DECEMBER: u64 = 1_796_169_600;

    #[test]
    fn a_dbip_list_is_named_credited_and_answers() {
        let list = List::open(TestList::dbip(DECEMBER).bytes()).unwrap();
        assert_eq!(list.maker, Maker::DbIp);
        assert_eq!(list.credit.text, "IP Geolocation by DB-IP");
        assert_eq!(list.credit.link.as_deref(), Some("https://db-ip.com"));
        assert_eq!(list.month, Some(Month { year: 2026, month: 12 }));
        assert_eq!(list.country("203.0.113.42".parse().unwrap()).as_deref(), Some("PT"));
        assert_eq!(list.country("::ffff:81.2.69.142".parse().unwrap()).as_deref(), Some("GB"));
        assert_eq!(list.country("198.51.100.23".parse().unwrap()).as_deref(), Some("US"));
        assert_eq!(list.country("198.51.100.7".parse().unwrap()).as_deref(), Some("IE"));
        assert_eq!(list.country("2001:4860::8888".parse().unwrap()).as_deref(), Some("US"));
        assert_eq!(list.country("198.51.100.9".parse().unwrap()), None, "not in the list");
    }

    #[test]
    fn geolite2_and_other_makers_are_told_apart() {
        let geolite = List::open(TestList::geolite2(DECEMBER).bytes()).unwrap();
        assert_eq!(geolite.maker, Maker::GeoLite2);
        assert_eq!(geolite.credit.link.as_deref(), Some("https://www.maxmind.com"));
        let other = List::open(TestList::other(DECEMBER, "Acme's countries").bytes()).unwrap();
        assert_eq!(other.maker, Maker::Other("Acme's countries".into()));
        assert_eq!(other.credit.link, None);
    }

    #[test]
    fn what_isnt_a_country_list_is_refused() {
        assert!(matches!(List::open(b"not a list".to_vec()), Err(ListError::NotAList(_))));
        assert!(matches!(List::open(Vec::new()), Err(ListError::NotAList(_))));
        assert_eq!(List::open(TestList::empty(DECEMBER).bytes()).unwrap_err(), ListError::NoCountries);
        let mut cut = TestList::dbip(DECEMBER).bytes();
        cut.drain(..40);
        assert!(List::open(cut).is_err(), "a list missing its start");
    }

    #[test]
    fn garbled_lists_are_refused_not_panicked_on() {
        let whole = TestList::dbip(DECEMBER).bytes();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..500 {
            let mut bytes = whole.clone();
            for _ in 0..4 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = usize::try_from(seed % u64::try_from(bytes.len()).unwrap()).unwrap();
                bytes[at] = u8::try_from(seed >> 56).unwrap();
            }
            if let Ok(list) = List::open(bytes) {
                let _ = list.country("203.0.113.42".parse().unwrap());
            }
        }
    }
}
