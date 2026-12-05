//! What Live TV reads from names: a group's or a channel's region, a channel's time-shift
//! marker and its name without its quality, and names compared loosely
//! with a guide's. Taken from Pley's Live TV.

/// A group name's region and the rest, when it begins with one the way
/// providers write them (live.md#a-large-lineup): two or three capital
/// letters before `|` or `:` ("UK| Sport", "|US| News", "DE: Sport"), or in
/// brackets ("[DE] Sport").
pub fn split_region(name: &str) -> Option<(&str, &str)> {
    let name = name.trim().trim_start_matches('|').trim_start();
    let (region, rest) = if let Some(inner) = name.strip_prefix('[') {
        inner.split_once(']')?
    } else {
        let at = name.find(['|', ':'])?;
        (&name[..at], &name[at + 1..])
    };
    let region = region.trim();
    let rest = rest.trim().trim_start_matches(['|', ':', '-']).trim();
    let code = (2..=3).contains(&region.len()) && region.chars().all(|c| c.is_ascii_uppercase());
    (code && !rest.is_empty()).then_some((region, rest))
}

/// A group's or a channel's name as people see it, and its region, by one
/// rule for both: "UK| Sport" is "Sport", region UK, and "CA| A&E HD" is
/// "A&E HD", region CA. A group without a name is "Other". The provider's
/// own name is kept beside it for matching and search.
pub fn clean_name(source: &str) -> (String, Option<String>) {
    match split_region(source) {
        Some((region, rest)) => (rest.to_owned(), Some(region.to_owned())),
        None if source.trim().is_empty() => (String::new(), None),
        None => (source.trim().to_owned(), None),
    }
}

/// A channel's name as people see it, and its region: as [`clean_name`],
/// but only when the prefix is a country, ISO 3166-1 alpha-2 or alpha-3,
/// or UK (live.md#channels-and-feeds). "CA| A&E HD" is "A&E HD", region
/// CA; "BBC: Earth" and "NFL: RedZone" keep their names. Groups keep the
/// looser rule: their regions are what a large lineup is chosen by.
pub fn clean_channel(source: &str) -> (String, Option<String>) {
    match split_region(source) {
        Some((region, rest)) if is_country_code(region) => (rest.to_owned(), Some(region.to_owned())),
        _ => (source.trim().to_owned(), None),
    }
}

/// Whether `code` is a country as providers prefix names with it: ISO
/// 3166-1 alpha-2 or alpha-3, in capitals, or UK.
pub fn is_country_code(code: &str) -> bool {
    let listed = |list: &str| list.split_ascii_whitespace().any(|c| c == code);
    code == "UK" || (code.len() == 2 && listed(ALPHA_2)) || (code.len() == 3 && listed(ALPHA_3))
}

/// ISO 3166-1 alpha-2, every country (from tzdata's iso3166.tab).
const ALPHA_2: &str = concat!(
    "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT ",
    "BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ",
    "ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT ",
    "HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS ",
    "LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI ",
    "NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG ",
    "SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG ",
    "UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW ",
);

/// ISO 3166-1 alpha-3, every country.
const ALPHA_3: &str = concat!(
    "ABW AFG AGO AIA ALA ALB AND ARE ARG ARM ASM ATA ATF ATG AUS AUT AZE BDI BEL BEN BES BFA BGD BGR BHR ",
    "BHS BIH BLM BLR BLZ BMU BOL BRA BRB BRN BTN BVT BWA CAF CAN CCK CHE CHL CHN CIV CMR COD COG COK COL ",
    "COM CPV CRI CUB CUW CXR CYM CYP CZE DEU DJI DMA DNK DOM DZA ECU EGY ERI ESH ESP EST ETH FIN FJI FLK ",
    "FRA FRO FSM GAB GBR GEO GGY GHA GIB GIN GLP GMB GNB GNQ GRC GRD GRL GTM GUF GUM GUY HKG HMD HND HRV ",
    "HTI HUN IDN IMN IND IOT IRL IRN IRQ ISL ISR ITA JAM JEY JOR JPN KAZ KEN KGZ KHM KIR KNA KOR KWT LAO ",
    "LBN LBR LBY LCA LIE LKA LSO LTU LUX LVA MAC MAF MAR MCO MDA MDG MDV MEX MHL MKD MLI MLT MMR MNE MNG ",
    "MNP MOZ MRT MSR MTQ MUS MWI MYS MYT NAM NCL NER NFK NGA NIC NIU NLD NOR NPL NRU NZL OMN PAK PAN PCN ",
    "PER PHL PLW PNG POL PRI PRK PRT PRY PSE PYF QAT REU ROU RUS RWA SAU SDN SEN SGP SGS SHN SJM SLB SLE ",
    "SLV SMR SOM SPM SRB SSD STP SUR SVK SVN SWE SWZ SXM SYC SYR TCA TCD TGO THA TJK TKL TKM TLS TON TTO ",
    "TUN TUR TUV TWN TZA UGA UKR UMI URY USA UZB VAT VCT VEN VGB VIR VNM VUT WLF WSM YEM ZAF ZMB ZWE ",
);

/// Whether `region` is `country` (an ISO 3166 code): UK is GB, as
/// providers write it.
pub fn region_is(region: &str, country: &str) -> bool {
    let alias = |c: &str| if c.eq_ignore_ascii_case("UK") { "GB".to_owned() } else { c.to_ascii_uppercase() };
    alias(region) == alias(country)
}

/// Whether a group is one a choice starts without: adult, shopping or
/// radio.
pub fn left_out_at_first(name: &str) -> bool {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '+').filter(|w| !w.is_empty()).collect();
    const LEFT_OUT: [&str; 10] =
        ["adult", "adults", "xxx", "18+", "porn", "shopping", "shop", "teleshopping", "radio", "radios"];
    words.iter().any(|w| LEFT_OUT.contains(w)) || lower.contains("for adults")
}

/// The time-shift marker a channel's name ends with, lower case: `+1`,
/// `east`, `west`, `pacific`. Feeds whose markers differ are never merged
/// automatically (live.md#channels-and-feeds).
pub fn time_shift(name: &str) -> Option<String> {
    let words: Vec<String> = words(name);
    let without_quality: Vec<&String> = words.iter().filter(|w| !is_quality(w)).collect();
    let last = without_quality.last()?;
    let marker = last.as_str();
    let plus = marker
        .strip_prefix('+')
        .is_some_and(|n| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()));
    (plus || matches!(marker, "east" | "west" | "pacific" | "mountain" | "central")).then(|| marker.to_owned())
}

/// A channel's name without its quality and marker, compared loosely: what
/// variants of one channel share ("BBC One HD" and "BBC One 4K" are both
/// "bbcone").
pub fn base_name(name: &str) -> String {
    let marker = time_shift(name);
    words(name)
        .iter()
        .filter(|w| !is_quality(w) && Some(w.as_str()) != marker.as_deref())
        .flat_map(|w| w.chars().filter(|c| c.is_alphanumeric()))
        .collect()
}

/// A name as compared with a guide's: lower case, letters and digits only,
/// and a trailing quality said or not (Pley's `normalize`).
pub fn match_key(name: &str) -> String {
    let mut s: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '+').collect();
    for suffix in ["uhd", "fhd", "hd", "sd", "4k"] {
        if s.len() > suffix.len() + 1 && s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
            break;
        }
    }
    s
}

/// A guide id as compared: lower case, letters and digits only, a separator
/// between digits kept as one dot (Pley's `loose_id`): `KIKA.de` is
/// `Kika.de`, and `21.1` isn't `2.11`.
pub fn loose_id(id: &str) -> String {
    let mut loose = String::with_capacity(id.len());
    let mut chars = id.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() {
            loose.extend(c.to_lowercase());
        } else if c == '+' {
            loose.push('+');
        } else if loose.ends_with(|p: char| p.is_ascii_digit()) && chars.peek().is_some_and(|n| n.is_ascii_digit()) {
            loose.push('.');
        }
    }
    loose
}

/// A channel number to sort by: `5.1` is 5,001; one that isn't a number
/// sorts after those that are.
pub fn number_key(number: Option<&str>) -> Option<i64> {
    let number = number?.trim();
    let (major, minor) = number.split_once(['.', '-']).unwrap_or((number, "0"));
    let major: i64 = major.parse().ok().filter(|n: &i64| (0..1_000_000_000).contains(n))?;
    let minor: i64 = minor.parse().ok().filter(|n: &i64| (0..1000).contains(n)).unwrap_or(0);
    Some(major * 1000 + minor)
}

/// A name's words, lower case; a `+1` stays one word.
fn words(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '|' | ':' | '-' | '_'))
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '+').to_owned())
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_quality(word: &str) -> bool {
    matches!(word, "sd" | "hd" | "fhd" | "uhd" | "4k" | "8k" | "hevc" | "h265" | "1080p" | "720p" | "2160p" | "raw")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_are_two_or_three_capitals() {
        assert_eq!(split_region("UK| Sport"), Some(("UK", "Sport")));
        assert_eq!(split_region("|US| News"), Some(("US", "News")));
        assert_eq!(split_region("DE: Sport"), Some(("DE", "Sport")));
        assert_eq!(split_region("[FR] Cinéma"), Some(("FR", "Cinéma")));
        assert_eq!(split_region("ARA| MBC"), Some(("ARA", "MBC")));
        assert_eq!(split_region("Live: Sport"), None);
        assert_eq!(split_region("24/7| Shows"), None);
        assert_eq!(split_region("UK|"), None);
        assert_eq!(clean_name("UK| Sport"), ("Sport".to_owned(), Some("UK".to_owned())));
        assert_eq!(clean_name("News"), ("News".to_owned(), None));
        assert!(region_is("UK", "GB") && region_is("gb", "GB") && !region_is("US", "GB"));
    }

    #[test]
    fn channels_are_cleaned_of_a_country_only() {
        let clean = |s: &str| clean_channel(s);
        let with = |name: &str, region: &str| (name.to_owned(), Some(region.to_owned()));
        assert_eq!(clean("CA| A&E HD"), with("A&E HD", "CA"));
        assert_eq!(clean("CA| ABC EAST HD"), with("ABC EAST HD", "CA"));
        assert_eq!(clean("UK| BBC 1 HD"), with("BBC 1 HD", "UK"));
        assert_eq!(clean("|US| News"), with("News", "US"));
        assert_eq!(clean("DE: Sport"), with("Sport", "DE"));
        assert_eq!(clean("[FR] TF1"), with("TF1", "FR"));
        // Names that only start with capitals keep them.
        assert_eq!(clean("AMC HD"), ("AMC HD".to_owned(), None));
        assert_eq!(clean("BBC One"), ("BBC One".to_owned(), None));
        assert_eq!(clean("Sky Sports: F1"), ("Sky Sports: F1".to_owned(), None));
        assert_eq!(clean("ESP: La 1"), with("La 1", "ESP"), "alpha-3 too");
        // Capitals that aren't a country are part of the name.
        assert_eq!(clean("BBC: Earth"), ("BBC: Earth".to_owned(), None));
        assert_eq!(clean("NFL: RedZone"), ("NFL: RedZone".to_owned(), None));
        assert_eq!(clean("[HD] BBC One"), ("[HD] BBC One".to_owned(), None));
        assert_eq!(clean("VIP | US: ESPN"), ("VIP | US: ESPN".to_owned(), None));
        // A group keeps the looser rule its large-lineup choice is made by.
        assert_eq!(clean_name("BBC: Earth"), with("Earth", "BBC"));
        assert_eq!(clean_name("ARA| MBC"), with("MBC", "ARA"));
        assert!(is_country_code("UK") && is_country_code("GB") && is_country_code("GBR") && !is_country_code("EU"));
        assert_eq!(clean("CA|"), ("CA|".to_owned(), None), "a region alone is the name");
    }

    #[test]
    fn markers_and_variants() {
        assert_eq!(time_shift("BBC One East"), Some("east".into()));
        assert_eq!(time_shift("ITV +1 HD"), Some("+1".into()));
        assert_eq!(time_shift("Channel 4+1"), None, "only a word of its own");
        assert_eq!(time_shift("BBC One HD"), None);
        assert_eq!(base_name("BBC One HD"), base_name("BBC One 4K"));
        assert_eq!(base_name("BBC One FHD"), "bbcone");
        assert_ne!(time_shift("ITV +1"), time_shift("ITV"), "a +1 is kept apart by its marker");
        assert_eq!(base_name("BBC One East"), "bbcone");
    }

    #[test]
    fn names_and_ids_compared_loosely() {
        assert_eq!(match_key("BBC One HD"), match_key("bbc one"));
        assert_eq!(loose_id("KIKA.de"), loose_id("Kika.de"));
        assert_ne!(loose_id("21.1"), loose_id("2.11"));
        assert!(left_out_at_first("XXX Adults") && left_out_at_first("Radio") && left_out_at_first("Teleshopping"));
        assert!(!left_out_at_first("Sport") && !left_out_at_first("Radiohead live"));
    }

    #[test]
    fn numbers_sort_as_numbers() {
        assert!(number_key(Some("9")) < number_key(Some("10")));
        assert!(number_key(Some("5.1")) < number_key(Some("5.2")));
        assert_eq!(number_key(Some("abc")), None);
    }
}
