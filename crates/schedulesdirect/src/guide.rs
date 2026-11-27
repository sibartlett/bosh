//! The guide: the account's stations, and their programs fetched by the
//! days that changed.
//!
//! Each station's days, and the programs aired in them, are kept in the
//! connection's cache folder, a file a station, with the hash the service
//! gave each day. A fetch asks the service for the days' hashes
//! (`schedules/md5`), then for the days whose hash differs from the one
//! kept (`schedules`), then for the programs in them whose own hash
//! differs (`programs`). A day with a program the service hasn't ready yet
//! keeps no hash, so it's fetched again next time.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::stream::{self, BoxStream, StreamExt};
use integrations::{BoxFuture, CacheDir, Log, Method};
use live_api::{
    DateTime, GuideChannel, GuideChannelId, GuideSource, LIST_AT_MOST, LONG_TEXT_AT_MOST, Program, ProgramKind,
    ProgramRating, TEXT_AT_MOST, bounded,
};
use serde::{Deserialize, Serialize};

use crate::client::{Body, SdError, now_ms};
use crate::lineups::{Lineups, is_station_id, read_json, write_json};
use crate::wire;

/// Stations asked for in one `schedules/md5` call (the service takes up to
/// 5,000).
const MD5_STATIONS_A_CALL: usize = 500;
/// Stations asked for in one `schedules` call: two weeks of a station is
/// a few hundred KiB.
const SCHEDULE_STATIONS_A_CALL: usize = 50;
/// Programs asked for in one `programs` call (the service takes up to
/// 5,000): a program is a few KiB.
const PROGRAMS_A_CALL: usize = 1_000;
/// The largest answer of hashes read.
const MD5_AT_MOST: usize = 32 * 1024 * 1024;
/// The largest answer of schedules or programs read, unpacked.
const BATCH_AT_MOST: usize = 64 * 1024 * 1024;
/// The most days fetched ahead.
const DAYS_AT_MOST: usize = 21;
/// The most airings a station's day keeps.
const AIRINGS_A_DAY_AT_MOST: usize = 500;
/// The longest an airing may be: past this, it's misread.
const AIRING_AT_MOST_SECS: i64 = 7 * 24 * 60 * 60;

/// A station's days and programs, as kept.
#[derive(Debug, Default, Serialize, Deserialize)]
struct KeptStation {
    /// By date ("2026-11-27", UTC).
    days: BTreeMap<String, KeptDay>,
    /// By program id.
    programs: BTreeMap<String, KeptProgram>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct KeptDay {
    /// The hash the service gave the day; none for one to fetch again.
    md5: Option<String>,
    airings: Vec<wire::Airing>,
}

#[derive(Debug, Serialize, Deserialize)]
struct KeptProgram {
    /// The hash its airing gave it when it was fetched.
    md5: Option<String>,
    program: wire::ProgramAnswer,
}

/// What a fetch asked the service for: for tests and the log.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Fetched {
    pub days: usize,
    pub programs: usize,
}

pub(crate) struct Guide {
    lineups: Arc<Lineups>,
    cache: CacheDir,
    log: Log,
    /// One fetch at a time: a second waits, then finds the days fetched.
    fetching: tokio::sync::Mutex<()>,
}

impl Guide {
    pub(crate) fn new(lineups: Arc<Lineups>, cache: CacheDir, log: Log) -> Self {
        Self { lineups, cache, log, fetching: tokio::sync::Mutex::new(()) }
    }

    async fn folder(&self) -> Result<PathBuf, SdError> {
        Ok(self.cache.path().await.map_err(|err| SdError::Unavailable(err.to_string()))?.join("stations"))
    }

    /// The days `window` covers, in UTC, from yesterday at the earliest
    /// (the service has nothing older).
    fn dates(&self, window: &Range<DateTime>) -> Vec<jiff::civil::Date> {
        let utc = |at: DateTime| at.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let now = jiff::Timestamp::from_millisecond(now_ms(&self.lineups.client.context)).unwrap_or(window.start);
        let earliest = utc(now).yesterday().unwrap_or(utc(now));
        let first = utc(window.start).max(earliest);
        let last = utc(window.end.checked_sub(jiff::SignedDuration::from_millis(1)).unwrap_or(window.end));
        let mut dates = Vec::new();
        let mut date = first;
        while date <= last && dates.len() < DAYS_AT_MOST {
            dates.push(date);
            match date.tomorrow() {
                Ok(next) => date = next,
                Err(_) => break,
            }
        }
        dates
    }

    /// Brings the kept days of `stations` up to date for `dates`, asking
    /// only for what changed.
    async fn fetch(&self, stations: &[String], dates: &[jiff::civil::Date]) -> Result<Fetched, SdError> {
        let _one = self.fetching.lock().await;
        let folder = self.folder().await?;
        let dates: Vec<String> = dates.iter().map(ToString::to_string).collect();
        let mut kept: BTreeMap<String, KeptStation> = BTreeMap::new();
        for station in stations {
            kept.insert(station.clone(), read_json(&file(&folder, station)).await.unwrap_or_default());
        }

        // Which days changed.
        let mut changed: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for chunk in stations.chunks(MD5_STATIONS_A_CALL) {
            let ask: Vec<wire::StationDays<'_>> =
                chunk.iter().map(|s| wire::StationDays { station_id: s, date: dates.clone() }).collect();
            let answer: wire::Md5Answer =
                self.lineups.client.call(Method::POST, "schedules/md5", Body::Json(&ask), MD5_AT_MOST, false).await?;
            for (station, days) in answer {
                let Some(have) = kept.get(&station) else { continue };
                for (date, day) in days.0 {
                    let fresh = day.code.unwrap_or(0) == 0 && day.md5.is_some();
                    let same = have.days.get(&date).and_then(|d| d.md5.as_ref()) == day.md5.as_ref();
                    if fresh && !same && dates.contains(&date) {
                        changed.entry(station.clone()).or_default().push(date);
                    }
                }
            }
        }

        // Those days' airings.
        let mut fetched = Fetched::default();
        let mut wanted: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut touched: BTreeSet<String> = BTreeSet::new();
        let changed: Vec<(String, Vec<String>)> = changed.into_iter().collect();
        for chunk in changed.chunks(SCHEDULE_STATIONS_A_CALL) {
            let ask: Vec<wire::StationDays<'_>> =
                chunk.iter().map(|(s, d)| wire::StationDays { station_id: s, date: d.clone() }).collect();
            let answer: Vec<wire::ScheduleDay> =
                self.lineups.client.call(Method::POST, "schedules", Body::Json(&ask), BATCH_AT_MOST, false).await?;
            for day in answer {
                let (Some(station), Some(date)) = (day.station_id, day.metadata.start_date) else { continue };
                if day.code.unwrap_or(0) != 0 || day.metadata.code.unwrap_or(0) != 0 {
                    continue;
                }
                let asked = chunk.iter().any(|(s, d)| *s == station && d.contains(&date));
                let Some(have) = kept.get_mut(&station).filter(|_| asked) else { continue };
                let airings: Vec<wire::Airing> = day
                    .programs
                    .into_iter()
                    .filter(|a| is_program_id(&a.program_id))
                    .take(AIRINGS_A_DAY_AT_MOST)
                    .collect();
                for airing in &airings {
                    let current = have.programs.get(&airing.program_id).is_some_and(|p| p.md5 == airing.md5);
                    if !current {
                        wanted.insert(airing.program_id.clone(), airing.md5.clone());
                    }
                }
                have.days.insert(date, KeptDay { md5: day.metadata.md5, airings });
                touched.insert(station);
                fetched.days += 1;
            }
        }

        // The programs in them that changed.
        let ids: Vec<&String> = wanted.keys().collect();
        let mut got: BTreeMap<String, wire::ProgramAnswer> = BTreeMap::new();
        for chunk in ids.chunks(PROGRAMS_A_CALL) {
            let answer: Vec<wire::ProgramAnswer> =
                self.lineups.client.call(Method::POST, "programs", Body::Json(&chunk), BATCH_AT_MOST, false).await?;
            for program in answer {
                if program.code.unwrap_or(0) != 0 {
                    continue;
                }
                if let Some(id) = program.program_id.clone().filter(|id| wanted.contains_key(id)) {
                    got.insert(id, program);
                }
            }
        }
        fetched.programs = got.len();

        let today = dates.first().cloned().unwrap_or_default();
        for station in &touched {
            let Some(have) = kept.get_mut(station) else { continue };
            for (id, program) in &got {
                if have.days.values().any(|d| d.airings.iter().any(|a| &a.program_id == id)) {
                    let md5 = wanted.get(id).cloned().flatten();
                    have.programs.insert(id.clone(), KeptProgram { md5, program: program.clone() });
                }
            }
            // Days gone by, and programs no day airs, go.
            have.days.retain(|date, _| *date >= today);
            let aired: BTreeSet<&str> =
                have.days.values().flat_map(|d| d.airings.iter().map(|a| a.program_id.as_str())).collect();
            have.programs.retain(|id, _| aired.contains(id.as_str()));
            // A day missing a program is fetched again next time.
            for day in have.days.values_mut() {
                if day.airings.iter().any(|a| !have.programs.contains_key(&a.program_id)) {
                    day.md5 = None;
                }
            }
            if let Err(err) = write_json(&file(&folder, station), have).await {
                self.log.warn(&format!("a station's guide can't be kept in the cache: {err}"));
            }
        }
        Ok(fetched)
    }

    /// The kept programs of `stations` that overlap `window`.
    async fn kept(&self, stations: &[String], window: &Range<DateTime>) -> Result<Vec<Program>, SdError> {
        let folder = self.folder().await?;
        let mut programs = Vec::new();
        for station in stations {
            let Some(have) = read_json::<KeptStation>(&file(&folder, station)).await else { continue };
            let mut found: Vec<Program> = have
                .days
                .values()
                .flat_map(|d| d.airings.iter())
                .filter_map(|airing| {
                    let program = have.programs.get(&airing.program_id)?;
                    program_of(station, airing, &program.program)
                })
                .filter(|p| p.start < window.end && p.end > window.start)
                .collect();
            found.sort_by_key(|a| a.start);
            found.dedup_by(|a, b| a.start == b.start && a.program_id == b.program_id);
            programs.extend(found);
        }
        Ok(programs)
    }

    /// Fetches what changed, then gives what's kept: when the service
    /// can't be asked (the account lapsed, the service down), the guide
    /// kept is given while it lasts, and the connection's health says why.
    pub(crate) async fn programs_in(
        &self,
        channels: &[GuideChannelId],
        window: Range<DateTime>,
    ) -> Result<(Vec<Program>, Fetched), SdError> {
        let mut stations: Vec<String> =
            channels.iter().map(|c| c.as_str().to_owned()).filter(|s| is_station_id(s)).collect();
        stations.sort();
        stations.dedup();
        let dates = self.dates(&window);
        let fetched = match self.fetch(&stations, &dates).await {
            Ok(fetched) => {
                self.log.debug(&format!(
                    "fetched {} changed days and {} programs of {} stations",
                    fetched.days,
                    fetched.programs,
                    stations.len()
                ));
                Some(fetched)
            }
            Err(err) => {
                self.log.info(&format!("the guide couldn't be fetched, so it's the one kept: {err}"));
                let kept = self.kept(&stations, &window).await?;
                if kept.is_empty() && !stations.is_empty() {
                    return Err(err);
                }
                return Ok((kept, Fetched::default()));
            }
        };
        Ok((self.kept(&stations, &window).await?, fetched.unwrap_or_default()))
    }
}

impl GuideSource for Guide {
    fn guide_channels(&self) -> BoxFuture<'_, live_api::Result<Vec<GuideChannel>>> {
        Box::pin(async move { Ok(self.lineups.read_stations().await?) })
    }

    fn programs<'a>(
        &'a self,
        channels: &'a [GuideChannelId],
        window: Range<DateTime>,
    ) -> BoxStream<'a, live_api::Result<Program>> {
        stream::once(async move { self.programs_in(channels, window).await })
            .flat_map(|found| {
                let items: Vec<live_api::Result<Program>> = match found {
                    Ok((programs, _)) => programs.into_iter().map(Ok).collect(),
                    Err(err) => vec![Err(err.into())],
                };
                stream::iter(items)
            })
            .boxed()
    }
}

fn file(folder: &Path, station: &str) -> PathBuf {
    folder.join(format!("{station}.json"))
}

/// A program id: two letters (`EP`, `SH`, `MV`, `SP`) and twelve digits.
fn is_program_id(id: &str) -> bool {
    id.len() == 14
        && id.bytes().take(2).all(|b| b.is_ascii_uppercase())
        && id.bytes().skip(2).all(|b| b.is_ascii_digit())
}

/// The series a program is of: an episode's (`EP`) or a series' own
/// (`SH`) id with its last four digits as zeros, as the service's examples
/// show ("EP012599310061" is of "SH012599310000").
fn series_of(id: &str) -> Option<String> {
    if !is_program_id(id) || !(id.starts_with("EP") || id.starts_with("SH")) {
        return None;
    }
    Some(format!("SH{}0000", &id[2..10]))
}

fn program_of(station: &str, airing: &wire::Airing, details: &wire::ProgramAnswer) -> Option<Program> {
    let start: jiff::Timestamp = airing.air_date_time.trim().parse().ok()?;
    let length = jiff::SignedDuration::from_secs(airing.duration.clamp(0, AIRING_AT_MOST_SECS));
    let end = start.checked_add(length).ok()?;
    let title = details.titles.iter().find_map(|t| t.title120.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)))?;
    let id = airing.program_id.as_str();
    let kind = match id.get(..2) {
        Some("EP") => Some(ProgramKind::Episode),
        Some("SH") => Some(ProgramKind::Show),
        Some("MV") => Some(ProgramKind::Movie),
        Some("SP") => Some(ProgramKind::Sports),
        _ => None,
    };
    let description = [&details.descriptions.description1000, &details.descriptions.description100]
        .into_iter()
        .flatten()
        .find_map(|d| d.description.as_deref().and_then(|d| bounded(d, LONG_TEXT_AT_MOST)));
    let numbers = details.metadata.iter().find_map(|m| m.get("Gracenote"));
    let mut ratings: Vec<ProgramRating> = Vec::new();
    for rating in airing.ratings.iter().chain(details.content_rating.iter()) {
        let Some(code) = rating.code.as_deref().and_then(|c| bounded(c, 64)) else { continue };
        let rating = ProgramRating { body: rating.body.as_deref().and_then(|b| bounded(b, TEXT_AT_MOST)), code };
        if !ratings.contains(&rating) && ratings.len() < LIST_AT_MOST {
            ratings.push(rating);
        }
    }
    Some(Program {
        channel: GuideChannelId(station.to_owned()),
        start,
        end,
        title,
        episode_title: details.episode_title.as_deref().and_then(|t| bounded(t, TEXT_AT_MOST)),
        description,
        kind,
        program_id: Some(id.to_owned()),
        series_id: series_of(id),
        season: numbers.and_then(|n| n.season),
        episode: numbers.and_then(|n| n.episode),
        original_air_date: details.original_air_date.as_deref().and_then(|d| d.trim().parse().ok()),
        year: details.movie.as_ref().and_then(|m| m.year).and_then(|y| i16::try_from(y).ok()),
        new: airing.new,
        genres: details.genres.iter().filter_map(|g| bounded(g, TEXT_AT_MOST)).take(LIST_AT_MOST).collect(),
        ratings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_series_is_read_from_its_episodes_ids() {
        assert_eq!(series_of("EP012599310061").as_deref(), Some("SH012599310000"));
        assert_eq!(series_of("SH012599310000").as_deref(), Some("SH012599310000"));
        assert_eq!(series_of("MV000000010000"), None);
        assert_eq!(series_of("EP0125"), None);
        assert!(!is_program_id("EP01259931006x"));
    }

    #[test]
    fn a_program_is_read_from_its_airing_and_details() {
        let airing = wire::Airing {
            program_id: "EP012599310061".into(),
            air_date_time: "2026-11-27T19:00:00Z".into(),
            duration: 1800,
            md5: Some("abc".into()),
            new: true,
            ratings: vec![wire::Rating { body: Some("USA Parental Rating".into()), code: Some("TVPG".into()) }],
        };
        let details: wire::ProgramAnswer = serde_json::from_value(serde_json::json!({
            "programID": "EP012599310061",
            "titles": [{ "title120": "The Simpsons" }],
            "episodeTitle150": "Treehouse of Horror",
            "descriptions": { "description1000": [{ "descriptionLanguage": "en", "description": "  Scary. " }] },
            "originalAirDate": "1990-10-25",
            "genres": ["Comedy", "Animated"],
            "metadata": [{ "TVmaze": { "url": "x" } }, { "Gracenote": { "season": 2, "episode": 3 } }],
            "contentRating": [{ "body": "USA Parental Rating", "code": "TVPG" }],
        }))
        .unwrap();
        let program = program_of("11299", &airing, &details).unwrap();
        assert_eq!(program.title, "The Simpsons");
        assert_eq!(program.episode_title.as_deref(), Some("Treehouse of Horror"));
        assert_eq!(program.description.as_deref(), Some("Scary."));
        assert_eq!((program.season, program.episode), (Some(2), Some(3)));
        assert_eq!(program.original_air_date, Some(jiff::civil::date(1990, 10, 25)));
        assert_eq!(program.series_id.as_deref(), Some("SH012599310000"));
        assert_eq!(program.kind, Some(ProgramKind::Episode));
        assert!(program.new);
        assert_eq!(program.ratings.len(), 1, "the same rating twice is one");
        assert_eq!(program.start.duration_until(program.end).as_secs(), 1800);
    }
}
