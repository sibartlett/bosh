//! Schedules Direct's answers (its JSON service, version 20141201), read
//! into types that take only what's used. Every field may be missing:
//! the service adds and drops fields, and an answer that lacks one is read
//! as having none.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

/// A number that may come as a number or as text: the service sends
/// `changesRemaining` both ways.
fn number_or_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(i64),
        Text(String),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Option::<Either>::deserialize(d)? {
        Some(Either::Number(n)) => Some(n),
        Some(Either::Text(text)) => text.trim().parse().ok(),
        Some(Either::Other(_)) | None => None,
    })
}

/// What every answer may carry: `code` 0 is "OK", anything else an error
/// named by `response`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Answer {
    pub code: Option<i64>,
    pub response: Option<String>,
    #[serde(rename = "retryTime")]
    pub retry_time: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct TokenRequest<'a> {
    pub username: &'a str,
    /// The password's SHA-1, in lowercase hex.
    pub password: &'a str,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct TokenAnswer {
    pub code: Option<i64>,
    pub token: Option<String>,
    /// When it expires, in seconds since 1970, by the service's clock.
    #[serde(rename = "tokenExpires")]
    pub token_expires: Option<i64>,
    /// The service's clock, in seconds since 1970.
    #[serde(rename = "serverTime")]
    pub server_time: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct StatusAnswer {
    pub account: StatusAccount,
    pub lineups: Vec<StatusLineup>,
    #[serde(rename = "systemStatus")]
    pub system_status: Vec<SystemStatus>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct StatusAccount {
    /// "2027-03-01T00:00:00Z".
    pub expires: Option<String>,
    #[serde(rename = "maxLineups")]
    pub max_lineups: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct StatusLineup {
    pub lineup: Option<String>,
    /// A deleted lineup is named by `ID`.
    #[serde(rename = "ID")]
    pub id: Option<String>,
    pub modified: Option<String>,
    #[serde(rename = "isDeleted")]
    pub is_deleted: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct SystemStatus {
    pub status: Option<String>,
}

/// `available/countries`: by region, the countries the service has.
pub(crate) type CountriesAnswer = BTreeMap<String, Vec<Country>>;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Country {
    #[serde(rename = "fullName")]
    pub full_name: Option<String>,
    /// ISO 3166-1 alpha-3: "USA", "CAN", "GBR".
    #[serde(rename = "shortName")]
    pub short_name: Option<String>,
    #[serde(rename = "postalCodeExample")]
    pub postal_code_example: Option<String>,
    /// The whole country has one: no postal code is asked for.
    #[serde(rename = "onePostalCode")]
    pub one_postal_code: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Headend {
    pub headend: Option<String>,
    /// "Cable", "Satellite", "Antenna".
    pub transport: Option<String>,
    pub location: Option<String>,
    pub lineups: Vec<HeadendLineup>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HeadendLineup {
    pub name: Option<String>,
    pub lineup: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct LineupsAnswer {
    pub lineups: Vec<AccountLineup>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct AccountLineup {
    pub lineup: Option<String>,
    pub name: Option<String>,
    pub transport: Option<String>,
    pub location: Option<String>,
    #[serde(rename = "isDeleted")]
    pub is_deleted: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ChangeAnswer {
    #[serde(rename = "changesRemaining", deserialize_with = "number_or_text")]
    pub changes_remaining: Option<i64>,
}

/// `lineups/{id}`: its channels' map, and its stations.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct LineupAnswer {
    pub map: Vec<MapEntry>,
    pub stations: Vec<Station>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct MapEntry {
    #[serde(rename = "stationID")]
    pub station_id: Option<String>,
    pub channel: Option<String>,
    #[serde(rename = "virtualChannel")]
    pub virtual_channel: Option<String>,
    #[serde(rename = "atscMajor")]
    pub atsc_major: Option<u32>,
    #[serde(rename = "atscMinor")]
    pub atsc_minor: Option<u32>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Station {
    #[serde(rename = "stationID")]
    pub station_id: Option<String>,
    pub name: Option<String>,
    pub callsign: Option<String>,
    pub affiliate: Option<String>,
    #[serde(rename = "stationLogo")]
    pub station_logo: Vec<Logo>,
    pub logo: Option<Logo>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Logo {
    #[serde(rename = "URL")]
    pub url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct StationDays<'a> {
    #[serde(rename = "stationID")]
    pub station_id: &'a str,
    pub date: Vec<String>,
}

/// `schedules/md5`: by station, then by date.
pub(crate) type Md5Answer = BTreeMap<String, Md5Days>;

/// A station's days, or what the service says in their place (an error
/// object) — read as none.
#[derive(Debug, Default)]
pub(crate) struct Md5Days(pub BTreeMap<String, DayMd5>);

impl<'de> Deserialize<'de> for Md5Days {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        let serde_json::Value::Object(map) = value else { return Ok(Self::default()) };
        Ok(Self(
            map.into_iter()
                .filter_map(|(date, day)| serde_json::from_value::<DayMd5>(day).ok().map(|day| (date, day)))
                .collect(),
        ))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct DayMd5 {
    pub code: Option<i64>,
    pub md5: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ScheduleDay {
    #[serde(rename = "stationID")]
    pub station_id: Option<String>,
    pub code: Option<i64>,
    pub programs: Vec<Airing>,
    pub metadata: ScheduleMetadata,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ScheduleMetadata {
    pub md5: Option<String>,
    /// "YYYY-MM-DD", in UTC.
    #[serde(rename = "startDate")]
    pub start_date: Option<String>,
    pub code: Option<i64>,
}

/// One airing in a station's day.
#[derive(Debug, Default, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Airing {
    #[serde(rename = "programID")]
    pub program_id: String,
    /// "2026-11-27T19:00:00Z".
    #[serde(rename = "airDateTime")]
    pub air_date_time: String,
    /// In seconds.
    pub duration: i64,
    pub md5: Option<String>,
    pub new: bool,
    /// "Live", "Tape" or "Delay".
    #[serde(rename = "liveTapeDelay")]
    pub live_tape_delay: Option<String>,
    pub ratings: Vec<Rating>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Rating {
    pub body: Option<String>,
    pub code: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct ProgramAnswer {
    #[serde(rename = "programID")]
    pub program_id: Option<String>,
    pub code: Option<i64>,
    pub md5: Option<String>,
    pub titles: Vec<Title>,
    #[serde(rename = "episodeTitle150")]
    pub episode_title: Option<String>,
    pub descriptions: Descriptions,
    #[serde(rename = "originalAirDate")]
    pub original_air_date: Option<String>,
    #[serde(rename = "entityType")]
    pub entity_type: Option<String>,
    pub genres: Vec<String>,
    pub metadata: Vec<BTreeMap<String, SeasonEpisode>>,
    #[serde(rename = "contentRating")]
    pub content_rating: Vec<Rating>,
    pub movie: Option<MovieFacts>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Title {
    pub title120: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Descriptions {
    pub description1000: Vec<Description>,
    pub description100: Vec<Description>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Description {
    #[serde(rename = "descriptionLanguage")]
    pub language: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct SeasonEpisode {
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct MovieFacts {
    #[serde(deserialize_with = "number_or_text")]
    pub year: Option<i64>,
}
