//! The account's lineups: its status, the countries and headends lineups
//! are found by, adding and removing them on the account, and their
//! stations, which are the guide's channels.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use integrations::{CacheDir, Connection, Log, Method, Reason, RoleHandle};
use live_api::{GuideChannel, GuideChannelId, LIST_AT_MOST, TEXT_AT_MOST, bounded};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::client::{Body, Client, SdError, now_ms};
use crate::{STATUS_EVERY_MS, wire};

/// The largest status, list of lineups or headends read.
const SMALL_AT_MOST: usize = 4 * 1024 * 1024;
/// The largest lineup read: a big cable lineup's map and stations are a
/// few MiB.
const LINEUP_AT_MOST: usize = 32 * 1024 * 1024;
/// The most lineups an account is read with: the service allows 4 unless
/// its support raises it.
const LINEUPS_AT_MOST: usize = 16;
/// The most stations a lineup is read with.
const STATIONS_AT_MOST: usize = 10_000;

/// When the account ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expiry {
    /// Milliseconds since 1970.
    pub at_ms: i64,
    /// Its date, in UTC: "2027-03-01".
    pub date: String,
}

/// The account, as the service last said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub expires: Option<Expiry>,
    /// The lineups the account may have.
    pub max_lineups: Option<u32>,
    /// The lineups on the account, by id, with when each last changed.
    pub lineups: BTreeMap<String, String>,
    /// The service says it's online.
    pub online: bool,
    /// When it was asked (ms since 1970).
    asked: i64,
}

impl Status {
    pub fn lapsed(&self, now_ms: i64) -> bool {
        self.expires.as_ref().is_some_and(|e| e.at_ms <= now_ms)
    }
}

/// A country the service has lineups for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Country {
    /// ISO 3166-1 alpha-3, as the service takes it: "USA", "CAN".
    pub code: String,
    pub name: String,
    /// The service's region: "North America", "Europe".
    pub region: String,
    /// A postal code as the country writes them, to show.
    pub postal_code_example: Option<String>,
    /// The whole country has one lineup list: no postal code is asked for.
    pub one_postal_code: bool,
}

/// A headend: an antenna area, a cable system or a satellite service, and
/// its lineups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Headend {
    pub id: String,
    /// "Antenna", "Cable", "Satellite".
    pub transport: Option<String>,
    pub location: Option<String>,
    pub lineups: Vec<HeadendLineup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeadendLineup {
    /// "USA-IL57303-X".
    pub id: String,
    pub name: String,
}

/// A lineup on the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountLineup {
    pub id: String,
    pub name: Option<String>,
    pub transport: Option<String>,
    pub location: Option<String>,
}

/// A lineup added or removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineupChange {
    /// The changes the account has left today, where the service says.
    pub changes_remaining: Option<i64>,
}

/// Why something about the lineups couldn't be done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineupsError {
    /// The service refused it, or the account: the reason says which
    /// (`schedulesdirect.lineups_full`, `.lineup_changes_used`,
    /// `.postal_code_refused`, `.lapsed`…).
    Refused(Reason),
    /// The service can't be reached, is busy or offline: worth trying
    /// later.
    Unavailable(Reason),
}

impl LineupsError {
    pub fn reason(&self) -> &Reason {
        match self {
            Self::Refused(reason) | Self::Unavailable(reason) => reason,
        }
    }
}

impl From<SdError> for LineupsError {
    fn from(err: SdError) -> Self {
        match err {
            SdError::Busy(_) | SdError::Unavailable(_) | SdError::Malformed(_) => Self::Unavailable(err.reason()),
            err => Self::Refused(err.reason()),
        }
    }
}

/// A lineup's id as the service gives them ("USA-IL57303-X"): letters,
/// digits, `-` and `_`, so it can go in an address and a file's name as it
/// is.
pub(crate) fn is_lineup_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A station's id: digits and letters.
pub(crate) fn is_station_id(id: &str) -> bool {
    (1..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The account's lineups, for a connection's guide and for the API's
/// Schedules Direct screens ([`lineups_of`]).
pub struct Lineups {
    pub(crate) client: Arc<Client>,
    cache: CacheDir,
    log: Log,
    status: tokio::sync::Mutex<Option<Status>>,
    /// Stations are read one at a time, so a lineup is fetched once.
    stations: tokio::sync::Mutex<()>,
}

impl Lineups {
    pub(crate) fn new(client: Arc<Client>, cache: CacheDir, log: Log) -> Self {
        Self { client, cache, log, status: tokio::sync::Mutex::new(None), stations: tokio::sync::Mutex::new(()) }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, at_most: usize, interactive: bool) -> Result<T, SdError> {
        self.client.call(Method::GET, path, Body::<()>::None, at_most, interactive).await
    }

    /// The account's status: the one asked for within the hour, unless
    /// `fresh`.
    pub(crate) async fn status(&self, fresh: bool) -> Result<Status, SdError> {
        let mut kept = self.status.lock().await;
        let now = now_ms(&self.client.context);
        if let Some(status) = kept.as_ref()
            && !fresh
            && now - status.asked < STATUS_EVERY_MS
            && status.asked <= now
        {
            return Ok(status.clone());
        }
        let answer: wire::StatusAnswer = self.get("status", SMALL_AT_MOST, false).await?;
        let expires =
            answer.account.expires.as_deref().and_then(|e| e.trim().parse::<jiff::Timestamp>().ok()).map(|at| Expiry {
                at_ms: at.as_millisecond(),
                date: at.to_zoned_datetime(jiff::tz::TimeZone::UTC).date().to_string(),
            });
        let lineups = answer
            .lineups
            .into_iter()
            .filter(|l| !l.is_deleted)
            .filter_map(|l| Some((l.lineup.or(l.id)?, l.modified.unwrap_or_default())))
            .filter(|(id, _)| is_lineup_id(id))
            .take(LINEUPS_AT_MOST)
            .collect();
        let online = !answer
            .system_status
            .first()
            .and_then(|s| s.status.as_deref())
            .is_some_and(|s| s.eq_ignore_ascii_case("offline"));
        let status = Status { expires, max_lineups: answer.account.max_lineups, lineups, online, asked: now };
        *kept = Some(status.clone());
        Ok(status)
    }

    /// The account's status, asked for now.
    pub async fn account(&self) -> Result<Status, LineupsError> {
        Ok(self.status(true).await?)
    }

    /// The countries the service has lineups for.
    pub async fn countries(&self) -> Result<Vec<Country>, LineupsError> {
        let answer: wire::CountriesAnswer = self.get("available/countries", SMALL_AT_MOST, true).await?;
        let mut countries: Vec<Country> = answer
            .into_iter()
            .flat_map(|(region, countries)| countries.into_iter().map(move |c| (region.clone(), c)))
            .filter_map(|(region, c)| {
                let code = c.short_name.filter(|code| is_country(code))?;
                Some(Country {
                    name: c.full_name.and_then(|n| bounded(&n, TEXT_AT_MOST)).unwrap_or_else(|| code.clone()),
                    code,
                    region: bounded(&region, TEXT_AT_MOST).unwrap_or_default(),
                    postal_code_example: c.postal_code_example.and_then(|p| bounded(&p, 32)),
                    one_postal_code: c.one_postal_code,
                })
            })
            .take(1_000)
            .collect();
        countries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(countries)
    }

    /// The headends for a country's postal code, with their lineups.
    pub async fn headends(&self, country: &str, postal_code: &str) -> Result<Vec<Headend>, LineupsError> {
        if !is_country(country) {
            return Err(LineupsError::Refused(Reason::new("schedulesdirect.no_such_country")));
        }
        if !is_postal_code(postal_code) {
            return Err(LineupsError::Refused(Reason::new("schedulesdirect.postal_code_refused")));
        }
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("country", country)
            .append_pair("postalcode", postal_code.trim())
            .finish();
        let answer: Vec<wire::Headend> = self.get(&format!("headends?{query}"), SMALL_AT_MOST, true).await?;
        Ok(answer
            .into_iter()
            .filter_map(|h| {
                Some(Headend {
                    id: h.headend.and_then(|id| bounded(&id, 64))?,
                    transport: h.transport.and_then(|t| bounded(&t, 64)),
                    location: h.location.and_then(|l| bounded(&l, TEXT_AT_MOST)),
                    lineups: h
                        .lineups
                        .into_iter()
                        .filter_map(|l| {
                            let id = l.lineup.filter(|id| is_lineup_id(id))?;
                            Some(HeadendLineup {
                                name: l.name.and_then(|n| bounded(&n, TEXT_AT_MOST)).unwrap_or_else(|| id.clone()),
                                id,
                            })
                        })
                        .take(LIST_AT_MOST)
                        .collect(),
                })
            })
            .take(1_000)
            .collect())
    }

    /// The lineups on the account, with their names.
    pub async fn chosen(&self) -> Result<Vec<AccountLineup>, LineupsError> {
        let answer: Result<wire::LineupsAnswer, SdError> = self.get("lineups", SMALL_AT_MOST, true).await;
        let answer = match answer {
            Ok(answer) => answer,
            // NO_LINEUPS: none yet.
            Err(SdError::Lineup(reason)) if reason.key == "schedulesdirect.no_lineups" => return Ok(Vec::new()),
            Err(err) => return Err(err.into()),
        };
        Ok(answer
            .lineups
            .into_iter()
            .filter(|l| !l.is_deleted)
            .filter_map(|l| {
                Some(AccountLineup {
                    id: l.lineup.filter(|id| is_lineup_id(id))?,
                    name: l.name.and_then(|n| bounded(&n, TEXT_AT_MOST)),
                    transport: l.transport.and_then(|t| bounded(&t, 64)),
                    location: l.location.and_then(|t| bounded(&t, TEXT_AT_MOST)),
                })
            })
            .take(LINEUPS_AT_MOST)
            .collect())
    }

    /// Adds a lineup to the account. The service allows a few changes a
    /// day, and so many lineups an account.
    pub async fn add(&self, id: &str) -> Result<LineupChange, LineupsError> {
        self.change(Method::PUT, id).await
    }

    /// Takes a lineup off the account.
    pub async fn remove(&self, id: &str) -> Result<LineupChange, LineupsError> {
        self.change(Method::DELETE, id).await
    }

    async fn change(&self, method: Method, id: &str) -> Result<LineupChange, LineupsError> {
        if !is_lineup_id(id) {
            return Err(LineupsError::Refused(Reason::new("schedulesdirect.no_such_lineup")));
        }
        let removing = method == Method::DELETE;
        // Stations aren't read meanwhile, so a lineup taken off isn't kept
        // again by a read that began before.
        let _stations = self.stations.lock().await;
        let answer: Result<wire::ChangeAnswer, SdError> =
            self.client.call(method, &format!("lineups/{id}"), Body::<()>::None, SMALL_AT_MOST, true).await;
        // The status is asked for again either way: the account's lineups
        // may have changed.
        *self.status.lock().await = None;
        let answer = answer?;
        if removing && let Ok(folder) = self.cache.path().await {
            // Its stations go from the lineups kept too.
            let _ = tokio::fs::remove_file(folder.join("lineups").join(format!("{id}.json"))).await;
        }
        self.log.info(&format!("the lineup {id} changed on the account"));
        Ok(LineupChange { changes_remaining: answer.changes_remaining })
    }

    /// The stations of the account's lineups: the guide's channels, each
    /// with its numbers in every lineup. A lineup is fetched again only
    /// when the service says it changed.
    pub async fn stations(&self) -> Result<Vec<GuideChannel>, LineupsError> {
        Ok(self.read_stations().await?)
    }

    pub(crate) async fn read_stations(&self) -> Result<Vec<GuideChannel>, SdError> {
        let _one = self.stations.lock().await;
        let folder = self.cache.path().await.map_err(|err| SdError::Unavailable(err.to_string()))?.join("lineups");
        let lineups: Vec<wire::LineupAnswer> = match self.status(false).await {
            Ok(status) => {
                forget_lineups_but(&folder, &status.lineups).await;
                let mut lineups = Vec::with_capacity(status.lineups.len());
                for (id, modified) in &status.lineups {
                    lineups.push(self.lineup(&folder, id, modified).await?);
                }
                lineups
            }
            // The service can't be asked: the lineups kept, while it can't.
            Err(err @ (SdError::Busy(_) | SdError::Unavailable(_))) => {
                let kept = kept_lineups(&folder).await;
                if kept.is_empty() {
                    return Err(err);
                }
                kept
            }
            Err(err) => return Err(err),
        };
        let mut by_id: BTreeMap<String, GuideChannel> = BTreeMap::new();
        for lineup in &lineups {
            let mut numbers: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for entry in &lineup.map {
                let Some(station) = entry.station_id.as_deref() else { continue };
                let number = match (entry.atsc_major, entry.atsc_minor) {
                    (Some(major), Some(minor)) if major > 0 => Some(format!("{major}.{minor}")),
                    _ => entry.virtual_channel.clone().or_else(|| entry.channel.clone()),
                };
                if let Some(number) = number.and_then(|n| bounded(&n, 32)) {
                    numbers.entry(station).or_default().push(number);
                }
            }
            for station in lineup.stations.iter().take(STATIONS_AT_MOST) {
                let Some(id) = station.station_id.as_deref().filter(|id| is_station_id(id)) else { continue };
                let call_sign = station.callsign.as_deref().and_then(|c| bounded(c, 64));
                let affiliate = station.affiliate.as_deref().and_then(|a| bounded(a, 64));
                let logo = station
                    .station_logo
                    .iter()
                    .chain(station.logo.iter())
                    .filter_map(|l| l.url.as_deref())
                    .filter_map(|u| Url::parse(u).ok())
                    .find(|u| matches!(u.scheme(), "https" | "http"));
                let channel = by_id.entry(id.to_owned()).or_insert_with(|| GuideChannel {
                    id: GuideChannelId(id.to_owned()),
                    name: station
                        .name
                        .as_deref()
                        .and_then(|n| bounded(n, TEXT_AT_MOST))
                        .or_else(|| call_sign.clone())
                        .unwrap_or_else(|| id.to_owned()),
                    other_names: Vec::new(),
                    call_sign: None,
                    numbers: Vec::new(),
                    affiliate: None,
                    logo: None,
                });
                // A station in several lineups takes what any of them says.
                if channel.call_sign.is_none() {
                    channel.call_sign = call_sign;
                }
                if channel.affiliate.is_none() {
                    channel.affiliate = affiliate;
                }
                if channel.logo.is_none() {
                    channel.logo = logo;
                }
                for number in numbers.get(id).into_iter().flatten() {
                    if channel.numbers.len() < LIST_AT_MOST && !channel.numbers.contains(number) {
                        channel.numbers.push(number.clone());
                    }
                }
            }
        }
        Ok(by_id.into_values().collect())
    }

    /// A lineup, from the cache when it hasn't changed since.
    async fn lineup(&self, folder: &std::path::Path, id: &str, modified: &str) -> Result<wire::LineupAnswer, SdError> {
        let file = folder.join(format!("{id}.json"));
        if let Some(kept) = read_json::<KeptLineup>(&file).await
            && kept.modified == modified
            && !modified.is_empty()
        {
            return Ok(kept.lineup);
        }
        let lineup: wire::LineupAnswer = match self.get(&format!("lineups/{id}"), LINEUP_AT_MOST, false).await {
            Ok(lineup) => lineup,
            // The service can't be asked: the lineup as kept, while it can't.
            Err(err @ (SdError::Busy(_) | SdError::Unavailable(_))) => {
                return read_json::<KeptLineup>(&file).await.map(|kept| kept.lineup).ok_or(err);
            }
            Err(err) => return Err(err),
        };
        let kept = KeptLineup { modified: modified.to_owned(), lineup };
        if let Err(err) = write_json(&file, &kept).await {
            self.log.warn(&format!("a lineup can't be kept in the cache: {err}"));
        }
        Ok(kept.lineup)
    }
}

/// Forgets the lineups kept in `folder` that the account no longer has.
async fn forget_lineups_but(folder: &std::path::Path, has: &BTreeMap<String, String>) {
    let Ok(mut entries) = tokio::fs::read_dir(folder).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let id = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if path.extension().is_some_and(|e| e == "json") && !has.contains_key(&id) {
            let _ = tokio::fs::remove_file(&path).await;
        }
    }
}

/// Every lineup kept in `folder`, for when the service can't say which
/// the account has.
async fn kept_lineups(folder: &std::path::Path) -> Vec<wire::LineupAnswer> {
    let mut lineups = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(folder).await else { return lineups };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "json")
            && let Some(kept) = read_json::<KeptLineup>(&path).await
            && lineups.len() < LINEUPS_AT_MOST
        {
            lineups.push(kept.lineup);
        }
    }
    lineups
}

#[derive(serde::Deserialize, Serialize)]
struct KeptLineup {
    modified: String,
    lineup: wire::LineupAnswer,
}

fn is_country(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}

fn is_postal_code(code: &str) -> bool {
    let code = code.trim();
    (1..=16).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'-')
}

/// The largest file read back from the cache.
pub(crate) const KEPT_AT_MOST: u64 = 256 * 1024 * 1024;

/// A file of the cache, read; `None` when it isn't there or can't be read.
pub(crate) async fn read_json<T: DeserializeOwned>(file: &std::path::Path) -> Option<T> {
    let meta = tokio::fs::metadata(file).await.ok()?;
    if meta.len() > KEPT_AT_MOST {
        return None;
    }
    let bytes = tokio::fs::read(file).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes a file of the cache whole, or not at all.
pub(crate) async fn write_json<T: Serialize>(file: &std::path::Path, value: &T) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        tokio::fs::create_dir_all(folder).await?;
    }
    let bytes = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    let mut part = PathBuf::from(file);
    part.set_extension("part");
    tokio::fs::write(&part, bytes).await?;
    tokio::fs::rename(&part, file).await
}

/// The account's [`Lineups`] a connection hands out, if it's a Schedules
/// Direct connection.
pub fn lineups_of(connection: &dyn Connection) -> Option<Arc<Lineups>> {
    let handle = connection.controls()?;
    handle.downcast_ref::<LineupsHandle>().map(|handle| handle.0.clone())
}

pub(crate) fn handle(lineups: Arc<Lineups>) -> RoleHandle {
    Arc::new(LineupsHandle(lineups))
}

struct LineupsHandle(Arc<Lineups>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_go_in_addresses_and_file_names_as_they_are() {
        assert!(is_lineup_id("USA-IL57303-X"));
        assert!(is_lineup_id("GBR-1000014-DEFAULT"));
        for not in ["", "../status", "USA IL", "USA/IL", "a?b", &"x".repeat(65)] {
            assert!(!is_lineup_id(not), "{not}");
        }
        assert!(is_station_id("19651"));
        assert!(!is_station_id("19651/../x"));
        assert!(is_country("USA") && !is_country("usa") && !is_country("US"));
        assert!(is_postal_code("60030") && is_postal_code("K1A 0B1") && !is_postal_code("6003&x=1"));
    }
}
