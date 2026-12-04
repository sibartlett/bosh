//! The guide: the account's stations, and their programs fetched by the
//! days that changed.
//!
//! Each station's days, and the programs aired in them, are kept in the
//! connection's cache folder, a file a station, and beside it the hash the
//! service gave each day. A fetch asks the service for the days' hashes
//! (`schedules/md5`), then for the days whose hash differs from the one
//! kept (`schedules`), then for the programs in them whose own hash
//! differs (`programs`). A day with a program the service hasn't ready yet
//! keeps no hash, so it's fetched again next time.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::stream::{self, BoxStream, StreamExt};
use integrations::{BoxFuture, CacheDir, Log, Method};
use live_api::{
    DateTime, GuideChannel, GuideChannelId, GuideSource, LIST_AT_MOST, LONG_TEXT_AT_MOST, Program, ProgramKind,
    ProgramRating, TEXT_AT_MOST, bounded,
};
use serde::{Deserialize, Serialize};

use crate::client::{Body, SdError, now_ms};
use crate::lineups::{KEPT_AT_MOST, Lineups, is_station_id, read_json, write_json};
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
/// The most days fetched ahead; the day before a window is one more.
const DAYS_AT_MOST: usize = 21;
/// The most airings a station's day keeps.
const AIRINGS_A_DAY_AT_MOST: usize = 500;
/// Marks a folder of kept days whose airings say whether they're live
/// ([`Guide::folder`]).
const LIVE_READ: &str = "live-read";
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
    /// The kept days' folder looked over for days kept before airings said
    /// whether they're live: once, before anything reads or writes it.
    looked_over: tokio::sync::OnceCell<()>,
}

impl Guide {
    pub(crate) fn new(lineups: Arc<Lineups>, cache: CacheDir, log: Log) -> Self {
        Self { lineups, cache, log, fetching: tokio::sync::Mutex::new(()), looked_over: tokio::sync::OnceCell::new() }
    }

    /// Where stations' days are kept. Days kept before airings kept
    /// whether they're live lack it: their hashes go, once, so they're
    /// fetched again, and are read meanwhile as they are.
    async fn folder(&self) -> Result<PathBuf, SdError> {
        let folder = self.cache.path().await.map_err(|err| SdError::Unavailable(err.to_string()))?.join("stations");
        // Looked over again next time if the mark can't be written.
        let _ = self
            .looked_over
            .get_or_try_init(|| async {
                let marked = folder.join(LIVE_READ);
                if tokio::fs::try_exists(&marked).await.unwrap_or(true) {
                    return Ok(());
                }
                if let Ok(mut entries) = tokio::fs::read_dir(&folder).await {
                    while let Ok(Some(entry)) = entries.next_entry().await {
                        if entry.file_name().to_string_lossy().ends_with(".hashes.json") {
                            let _ = tokio::fs::remove_file(entry.path()).await;
                        }
                    }
                }
                tokio::fs::create_dir_all(&folder).await?;
                tokio::fs::write(&marked, b"").await
            })
            .await;
        Ok(folder)
    }

    /// Yesterday, in UTC: the service has nothing older, and what's kept
    /// from before goes.
    fn yesterday(&self) -> jiff::civil::Date {
        let now = jiff::Timestamp::from_millisecond(now_ms(&self.lineups.client.context)).unwrap_or_default();
        let today = utc(now);
        today.yesterday().unwrap_or(today)
    }

    /// The days `window` covers, in UTC, from the day before it (an airing
    /// is filed under the day it starts, and one that started then may
    /// still be on), and from yesterday at the earliest.
    fn dates(&self, window: &Range<DateTime>) -> Vec<jiff::civil::Date> {
        let start = utc(window.start);
        let first = start.yesterday().unwrap_or(start).max(self.yesterday());
        let last = utc(window.end.checked_sub(jiff::SignedDuration::from_millis(1)).unwrap_or(window.end));
        let mut dates = Vec::new();
        let mut date = first;
        // The day before the window is one more.
        while date <= last && dates.len() <= DAYS_AT_MOST {
            dates.push(date);
            match date.tomorrow() {
                Ok(next) => date = next,
                Err(_) => break,
            }
        }
        dates
    }

    /// Brings the kept days of `stations` up to date for `dates`, asking
    /// only for what changed. Only the days' hashes are read for every
    /// station; a station's days and programs only when they changed.
    async fn fetch(&self, stations: &[String], dates: &[jiff::civil::Date]) -> Result<Fetched, SdError> {
        if stations.is_empty() || dates.is_empty() {
            return Ok(Fetched::default());
        }
        let _one = self.fetching.lock().await;
        let folder = self.folder().await?;
        let dates: Vec<String> = dates.iter().map(ToString::to_string).collect();

        // Which days changed.
        let mut changed: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for chunk in stations.chunks(MD5_STATIONS_A_CALL) {
            let mut hashes: BTreeMap<&str, Hashes> = BTreeMap::new();
            for station in chunk {
                // Hashes without their days are none: the days are fetched.
                let days = tokio::fs::try_exists(file(&folder, station)).await.unwrap_or(false);
                let kept = if days { read_json(&index(&folder, station)).await } else { None };
                hashes.insert(station, kept.unwrap_or_default());
            }
            let ask: Vec<wire::StationDays<'_>> =
                chunk.iter().map(|s| wire::StationDays { station_id: s, date: dates.clone() }).collect();
            let answer: wire::Md5Answer =
                self.lineups.client.call(Method::POST, "schedules/md5", Body::Json(&ask), MD5_AT_MOST, false).await?;
            for (station, days) in answer {
                let Some(have) = hashes.get(station.as_str()) else { continue };
                for (date, day) in days.0 {
                    let fresh = day.code.unwrap_or(0) == 0 && day.md5.is_some();
                    let same = have.get(&date) == day.md5.as_ref();
                    if fresh && !same && dates.contains(&date) {
                        changed.entry(station.clone()).or_default().push(date);
                    }
                }
            }
        }

        // Those days' airings, into the stations' kept days.
        let mut fetched = Fetched::default();
        let mut kept: BTreeMap<String, KeptStation> = BTreeMap::new();
        let mut wanted: BTreeMap<String, Option<String>> = BTreeMap::new();
        let changed: Vec<(String, Vec<String>)> = changed.into_iter().collect();
        for chunk in changed.chunks(SCHEDULE_STATIONS_A_CALL) {
            for (station, _) in chunk {
                kept.insert(station.clone(), read_json(&file(&folder, station)).await.unwrap_or_default());
            }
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
        // What the service hasn't ready: their days are fetched again.
        let missing: BTreeSet<&String> = wanted.keys().filter(|id| !got.contains_key(*id)).collect();

        let yesterday = self.yesterday().to_string();
        for (station, have) in &mut kept {
            for (id, program) in &got {
                if have.days.values().any(|d| d.airings.iter().any(|a| &a.program_id == id)) {
                    let md5 = wanted.get(id).cloned().flatten();
                    have.programs.insert(id.clone(), KeptProgram { md5, program: program.clone() });
                }
            }
            // Days gone by, and programs no day airs, go.
            have.days.retain(|date, _| *date >= yesterday);
            let aired: BTreeSet<&str> =
                have.days.values().flat_map(|d| d.airings.iter().map(|a| a.program_id.as_str())).collect();
            have.programs.retain(|id, _| aired.contains(id.as_str()));
            // A day missing a program, or with one kept as it was before
            // the service changed it, is fetched again next time.
            for day in have.days.values_mut() {
                let stale =
                    |a: &wire::Airing| missing.contains(&a.program_id) || !have.programs.contains_key(&a.program_id);
                if day.airings.iter().any(stale) {
                    day.md5 = None;
                }
            }
            let hashes: Hashes =
                have.days.iter().filter_map(|(date, day)| Some((date.clone(), day.md5.clone()?))).collect();
            // The days first, then their hashes: hashes a step behind only
            // fetch a day again.
            let written = match write_json(&file(&folder, station), have).await {
                Ok(()) => write_json(&index(&folder, station), &hashes).await,
                Err(err) => Err(err),
            };
            if let Err(err) = written {
                self.log.warn(&format!("a station's guide can't be kept in the cache: {err}"));
            }
        }
        Ok(fetched)
    }

    /// A station's kept programs that overlap `window`, by start.
    async fn kept(&self, station: &str, window: &Range<DateTime>) -> Vec<Program> {
        let Ok(folder) = self.folder().await else { return Vec::new() };
        let Some(have) = read_json::<KeptStation>(&file(&folder, station)).await else {
            // Days that can't be read are fetched again; days too large to
            // read would only be too large again.
            let size = tokio::fs::metadata(file(&folder, station)).await.map(|m| m.len()).ok();
            if size.is_none_or(|size| size <= KEPT_AT_MOST) {
                let _ = tokio::fs::remove_file(index(&folder, station)).await;
            }
            return Vec::new();
        };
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
        found
    }

    /// Fetches what changed, and gives the stations whose kept programs
    /// are then read, with why the fetch failed if it did: the guide kept
    /// is then given while it lasts, and the connection's health says why.
    async fn fetch_for(&self, channels: &[GuideChannelId], window: &Range<DateTime>) -> (Vec<String>, Option<SdError>) {
        let mut stations: Vec<String> =
            channels.iter().map(|c| c.as_str().to_owned()).filter(|s| is_station_id(s)).collect();
        stations.sort();
        stations.dedup();
        match self.fetch(&stations, &self.dates(window)).await {
            Ok(fetched) => {
                self.log.debug(&format!(
                    "fetched {} changed days and {} programs of {} stations",
                    fetched.days,
                    fetched.programs,
                    stations.len()
                ));
                (stations, None)
            }
            Err(err) => {
                self.log.info(&format!("the guide couldn't be fetched, so it's the one kept: {err}"));
                (stations, Some(err))
            }
        }
    }
}

/// Whether a connection's cache folder has a guide kept.
pub(crate) async fn kept_any(cache: &CacheDir) -> bool {
    let Ok(folder) = cache.path().await else { return false };
    let Ok(mut entries) = tokio::fs::read_dir(folder.join("stations")).await else { return false };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".json") && !name.ends_with(".hashes.json") {
            return true;
        }
    }
    false
}

impl GuideSource for Guide {
    fn guide_channels(&self) -> BoxFuture<'_, live_api::Result<Vec<GuideChannel>>> {
        Box::pin(async move { Ok(self.lineups.read_stations().await?) })
    }

    /// Fetches what changed, then reads the kept programs a station at a
    /// time, so a large lineup is never held whole.
    fn programs<'a>(
        &'a self,
        channels: &'a [GuideChannelId],
        window: Range<DateTime>,
    ) -> BoxStream<'a, live_api::Result<Program>> {
        let asked = window.clone();
        stream::once(async move { self.fetch_for(channels, &asked).await })
            .flat_map(move |(stations, failed)| -> BoxStream<'a, live_api::Result<Program>> {
                let window = window.clone();
                let gave = Arc::new(AtomicBool::new(false));
                let given = gave.clone();
                let kept = stream::iter(stations)
                    .then(move |station| {
                        let window = window.clone();
                        async move { self.kept(&station, &window).await }
                    })
                    .flat_map(move |programs| {
                        if !programs.is_empty() {
                            given.store(true, Ordering::Relaxed);
                        }
                        stream::iter(programs.into_iter().map(Ok))
                    });
                // A fetch that failed, with nothing kept for the window, is
                // said: no guide, and why.
                let why = stream::once(async move {
                    match failed {
                        Some(err) if !gave.load(Ordering::Relaxed) => Some(Err(err.into())),
                        _ => None,
                    }
                })
                .filter_map(std::future::ready);
                kept.chain(why).boxed()
            })
            .boxed()
    }
}

/// The day `at` is on, in UTC.
fn utc(at: DateTime) -> jiff::civil::Date {
    at.to_zoned_datetime(jiff::tz::TimeZone::UTC).date()
}

/// A station's days' hashes, by date: read for every station at each fetch,
/// so kept apart from the days themselves.
type Hashes = BTreeMap<String, String>;

fn index(folder: &Path, station: &str) -> PathBuf {
    folder.join(format!("{station}.hashes.json"))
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
        live: airing.live_tape_delay.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("live")),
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
            live_tape_delay: None,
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
        assert!(!program.live);
        assert_eq!(program.ratings.len(), 1, "the same rating twice is one");
        assert_eq!(program.start.duration_until(program.end).as_secs(), 1800);
    }

    #[test]
    fn an_airing_said_to_be_live_is() {
        let airing: wire::Airing = serde_json::from_value(serde_json::json!({
            "programID": "SP003154760000", "airDateTime": "2026-11-27T19:00:00Z", "duration": 7200,
            "liveTapeDelay": "Live",
        }))
        .unwrap();
        let details: wire::ProgramAnswer =
            serde_json::from_value(serde_json::json!({ "titles": [{ "title120": "Football" }] })).unwrap();
        assert!(program_of("11299", &airing, &details).unwrap().live);
        let taped = wire::Airing { live_tape_delay: Some("Tape".into()), ..airing };
        assert!(!program_of("11299", &taped, &details).unwrap().live);
    }
}
