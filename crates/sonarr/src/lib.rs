//! The `sonarr` integration
//! ([automation.md](../../../specs/automation.md#phase-7-requests-through-radarr-and-sonarr)):
//! Sonarr, a `Fulfiller` for shows, through its v3 API. A show is found by
//! its TVDB id, or its TMDB id where Sonarr knows it, added from Sonarr's
//! own look-up into the connection's root folder and quality profile, and
//! monitored whole, by season, by episode, or for what's still to air.
//! What both services share (opening, health, the queue, history and
//! searches) is [`servarr`]'s.
//!
//! A series is changed whole, as Sonarr takes it: read, its monitoring set,
//! and sent back with everything else in it as Sonarr gave it. Sonarr 3's
//! series need a language profile: the first it lists.

use std::sync::Arc;

use automation_api::{
    Add, CommandId, EPISODES_AT_MOST, EpisodeId, EpisodeState, Event, Fulfiller, FulfillerError, Kind, Part,
    QualityProfile, Queued, Result, RootFolder, Searching, SeasonState, TEXT_AT_MOST, TITLES_AT_MOST, Title, TitleId,
    TitleIds,
};
use integrations::{
    BoxFuture, Config, ConnectionContext, Integration, Limits, Method, OpenError, Opened, Reason, Role, Secrets,
};
use schemars::Schema;
use serde::Deserialize;
use serde_json::{Value, json};
use servarr::{ANSWER_AT_MOST, App, Chosen, Client, FulfillerConnection, TITLES_ANSWER_AT_MOST, bounded, millis};
use url::Url;

/// The most seasons read of a show: past this, it's misread.
const SEASONS_AT_MOST: usize = 200;

/// The `sonarr` integration.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sonarr;

impl Integration for Sonarr {
    fn id(&self) -> &'static str {
        App::Sonarr.id()
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::Fulfiller]
    }

    fn config_schema(&self) -> Schema {
        servarr::config_schema(App::Sonarr)
    }

    fn limits(&self) -> Limits {
        servarr::limits()
    }

    /// Sonarr's address, usually on the local network.
    fn address(&self, config: &Config, _secrets: &Secrets) -> Option<Url> {
        servarr::address(config)
    }

    fn open<'a>(
        &'a self,
        cx: ConnectionContext,
        config: Config,
        secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        Box::pin(async move {
            let opening = servarr::open(App::Sonarr, &cx, &config, &secrets).await?;
            // Sonarr 3 adds a series only with a language profile; 4 has
            // none.
            let language_profile = match opening.status.major() {
                Some(3) => {
                    let profiles = opening.client.language_profiles().await;
                    let profiles = profiles.map_err(|err| servarr::open_failed(App::Sonarr, &cx, &err))?;
                    let first = profiles.first().map(|p| p.id);
                    Some(first.ok_or_else(|| OpenError::new(Reason::new("fulfiller.no_language_profiles")))?)
                }
                _ => None,
            };
            let shows =
                Arc::new(Shows { client: opening.client.clone(), chosen: opening.chosen.clone(), language_profile });
            let connection = FulfillerConnection {
                fulfiller: shows,
                client: opening.client,
                chosen: opening.chosen,
                roles: cx.roles,
            };
            Ok(Opened { connection: Arc::new(connection), summary: opening.summary })
        })
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireStatistics {
    #[serde(default)]
    episode_count: u32,
    #[serde(default)]
    episode_file_count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSeason {
    season_number: u32,
    #[serde(default)]
    monitored: bool,
    #[serde(default)]
    statistics: Option<WireStatistics>,
}

/// A series as Sonarr lists it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSeries {
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    year: Option<i32>,
    #[serde(default)]
    tvdb_id: Option<u64>,
    #[serde(default)]
    tmdb_id: Option<u64>,
    #[serde(default)]
    imdb_id: Option<String>,
    #[serde(default)]
    monitored: bool,
    #[serde(default)]
    seasons: Vec<WireSeason>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    added: Option<String>,
}

impl WireSeries {
    fn into_title(self) -> Title {
        let seasons: Vec<SeasonState> = self
            .seasons
            .into_iter()
            .take(SEASONS_AT_MOST)
            .map(|s| {
                let statistics = s.statistics.unwrap_or_default();
                SeasonState {
                    number: s.season_number,
                    monitored: s.monitored,
                    episodes: statistics.episode_count,
                    files: statistics.episode_file_count,
                }
            })
            .collect();
        let counted = seasons.iter().filter(|s| s.monitored);
        let has_file = counted.clone().any(|s| s.episodes > 0) && counted.clone().all(|s| s.files >= s.episodes);
        Title {
            id: self.id,
            kind: Kind::Shows,
            ids: TitleIds {
                tmdb: self.tmdb_id.filter(|id| *id > 0),
                tvdb: self.tvdb_id.filter(|id| *id > 0),
                imdb: self.imdb_id.map(|id| bounded(&id, 20)).filter(|id| !id.is_empty()),
            },
            name: self.title.map(|t| bounded(&t, TEXT_AT_MOST)).unwrap_or_default(),
            year: self.year.filter(|y| *y > 0),
            monitored: self.monitored,
            has_file,
            seasons,
            path: self.path.map(|p| bounded(&p, TEXT_AT_MOST)),
            added: millis(self.added.as_deref()),
        }
    }
}

/// An episode as Sonarr lists it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireEpisode {
    id: i64,
    season_number: u32,
    episode_number: u32,
    #[serde(default)]
    monitored: bool,
    #[serde(default)]
    has_file: bool,
    #[serde(default)]
    air_date_utc: Option<String>,
}

impl WireEpisode {
    fn into_state(self) -> EpisodeState {
        EpisodeState {
            id: self.id,
            season: self.season_number,
            number: self.episode_number,
            monitored: self.monitored,
            has_file: self.has_file,
            airs: millis(self.air_date_utc.as_deref()),
        }
    }
}

/// The connection's `Fulfiller` role.
struct Shows {
    client: Arc<Client>,
    chosen: Chosen,
    language_profile: Option<i64>,
}

impl Shows {
    /// A series as Sonarr has it, whole, to change and send back.
    async fn series(&self, title: TitleId) -> Result<serde_json::Map<String, Value>> {
        let id = title.to_string();
        match self.client.get::<Value>(&["series", &id], &[], ANSWER_AT_MOST).await? {
            Value::Object(series) => Ok(series),
            _ => Err(FulfillerError::Malformed("series".into())),
        }
    }

    async fn put_series(&self, title: TitleId, series: serde_json::Map<String, Value>) -> Result<()> {
        let id = title.to_string();
        self.client.send_only(Method::PUT, &["series", &id], &Value::Object(series)).await
    }

    /// The ids of `part`'s episodes: those named, or those still to air.
    /// Starting episodes named that Sonarr doesn't list (yet: it lists a
    /// show's only once it has read them) is `Unavailable`, to try again.
    async fn episode_ids(&self, title: TitleId, part: &Part, monitored: bool) -> Result<Vec<EpisodeId>> {
        let now = self.client.http().context().now_ms();
        let episodes = self.episodes(title).await?;
        if let Part::Episodes(named) = part
            && monitored
            && !named.iter().all(|n| episodes.iter().any(|e| (e.season, e.number) == *n))
        {
            return Err(FulfillerError::Unavailable("Sonarr doesn't list those episodes yet".into()));
        }
        Ok(episodes
            .into_iter()
            .filter(|e| match part {
                Part::Episodes(named) => named.contains(&(e.season, e.number)),
                Part::Coming => e.season > 0 && e.airs.is_none_or(|airs| airs > now),
                Part::Whole | Part::Seasons(_) => false,
            })
            .map(|e| e.id)
            .collect())
    }

    async fn monitor_episodes(&self, ids: Vec<EpisodeId>, monitored: bool) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let body = json!({ "episodeIds": ids, "monitored": monitored });
        self.client.send_only(Method::PUT, &["episode", "monitor"], &body).await
    }
}

/// Sets `monitored` on each of `series`'s seasons `which` picks.
fn set_seasons(series: &mut serde_json::Map<String, Value>, which: impl Fn(u64) -> bool, monitored: bool) {
    for season in series.get_mut("seasons").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(number) = season.get("seasonNumber").and_then(Value::as_u64)
            && which(number)
            && let Some(season) = season.as_object_mut()
        {
            season.insert("monitored".into(), json!(monitored));
        }
    }
}

impl Fulfiller for Shows {
    fn kind(&self) -> Kind {
        Kind::Shows
    }

    fn root_folders(&self) -> BoxFuture<'_, Result<Vec<RootFolder>>> {
        Box::pin(self.client.root_folders())
    }

    fn quality_profiles(&self) -> BoxFuture<'_, Result<Vec<QualityProfile>>> {
        Box::pin(self.client.quality_profiles())
    }

    /// By its TVDB id; without one, by its TMDB id among the series Sonarr
    /// has.
    fn title<'a>(&'a self, ids: &'a TitleIds) -> BoxFuture<'a, Result<Option<Title>>> {
        Box::pin(async move {
            // Sonarr may not filter, as older builds don't: what it
            // answers is checked against what was asked for.
            let found: Vec<WireSeries> = match (ids.tvdb, ids.tmdb) {
                (Some(tvdb), _) => {
                    let query = tvdb.to_string();
                    let found: Vec<WireSeries> =
                        self.client.get(&["series"], &[("tvdbId", &query)], TITLES_ANSWER_AT_MOST).await?;
                    found.into_iter().filter(|s| s.tvdb_id == Some(tvdb)).collect()
                }
                (None, Some(tmdb)) => {
                    let all: Vec<WireSeries> = self.client.get(&["series"], &[], TITLES_ANSWER_AT_MOST).await?;
                    all.into_iter().filter(|s| s.tmdb_id == Some(tmdb)).collect()
                }
                (None, None) => return Ok(None),
            };
            Ok(found.into_iter().next().map(WireSeries::into_title))
        })
    }

    fn titles(&self) -> BoxFuture<'_, Result<Vec<Title>>> {
        Box::pin(async move {
            let found: Vec<WireSeries> = self.client.get(&["series"], &[], TITLES_ANSWER_AT_MOST).await?;
            Ok(found.into_iter().take(TITLES_AT_MOST).map(WireSeries::into_title).collect())
        })
    }

    fn episodes(&self, title: TitleId) -> BoxFuture<'_, Result<Vec<EpisodeState>>> {
        Box::pin(async move {
            let id = title.to_string();
            let found: Vec<WireEpisode> =
                self.client.get(&["episode"], &[("seriesId", &id)], TITLES_ANSWER_AT_MOST).await?;
            if found.is_empty() {
                // None, or no such series: Sonarr answers both alike.
                self.series(title).await?;
            }
            Ok(found.into_iter().take(EPISODES_AT_MOST).map(WireEpisode::into_state).collect())
        })
    }

    /// From Sonarr's own look-up by TVDB id (or TMDB id): the whole show
    /// and its new seasons, what's still to air, or the seasons asked for.
    /// Sonarr reads a show's episodes only after adding it, and then
    /// monitors them as the add said, over any change made sooner: so
    /// seasons go in the add itself, and episodes asked for are added
    /// with none monitored, for the caller to monitor and look for once
    /// [`Fulfiller::episodes`] lists them.
    fn add<'a>(&'a self, add: &'a Add) -> BoxFuture<'a, Result<Title>> {
        Box::pin(async move {
            if let Some(there) = self.title(&add.ids).await? {
                return Err(FulfillerError::Exists(there.id));
            }
            let term = match (add.ids.tvdb, add.ids.tmdb) {
                (Some(tvdb), _) => format!("tvdb:{tvdb}"),
                (None, Some(tmdb)) => format!("tmdb:{tmdb}"),
                (None, None) => return Err(FulfillerError::NotFound),
            };
            let found: Vec<Value> = self.client.get(&["series", "lookup"], &[("term", &term)], ANSWER_AT_MOST).await?;
            let matches = |series: &Value| match (add.ids.tvdb, add.ids.tmdb) {
                (Some(tvdb), _) => series.get("tvdbId").and_then(Value::as_u64) == Some(tvdb),
                (None, tmdb) => series.get("tmdbId").and_then(Value::as_u64) == tmdb,
            };
            let Some(Value::Object(mut series)) = found.into_iter().find(matches) else {
                return Err(FulfillerError::NotFound);
            };
            // Without a `monitor`, Sonarr monitors the episodes of the
            // seasons monitored here.
            let (monitor, new_seasons) = match add.part {
                Part::Whole => (Some("all"), "all"),
                Part::Coming => (Some("future"), "all"),
                Part::Seasons(_) | Part::Episodes(_) => (None, "none"),
            };
            series.remove("id");
            series.insert("qualityProfileId".into(), json!(self.chosen.quality_profile));
            let folder = add.root_folder.as_deref().unwrap_or(&self.chosen.root_folder);
            series.insert("rootFolderPath".into(), json!(folder));
            if let Some(profile) = self.language_profile {
                series.insert("languageProfileId".into(), json!(profile));
            }
            series.insert("seasonFolder".into(), json!(true));
            series.insert("monitored".into(), json!(true));
            series.insert("monitorNewItems".into(), json!(new_seasons));
            match &add.part {
                Part::Whole => set_seasons(&mut series, |n| n > 0, true),
                Part::Seasons(numbers) => {
                    set_seasons(&mut series, |n| numbers.iter().any(|s| u64::from(*s) == n), true);
                    set_seasons(&mut series, |n| !numbers.iter().any(|s| u64::from(*s) == n), false);
                }
                Part::Episodes(_) => set_seasons(&mut series, |_| true, false),
                Part::Coming => {}
            }
            let search_now = add.search && matches!(add.part, Part::Whole | Part::Seasons(_));
            let mut options = json!({
                "searchForMissingEpisodes": search_now,
                "searchForCutoffUnmetEpisodes": false,
            });
            if let Some(monitor) = monitor {
                options["monitor"] = json!(monitor);
            }
            series.insert("addOptions".into(), options);
            let added: WireSeries = self.client.send(Method::POST, &["series"], &Value::Object(series)).await?;
            Ok(added.into_title())
        })
    }

    fn monitor<'a>(&'a self, title: TitleId, part: &'a Part, monitored: bool) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match part {
                Part::Whole => {
                    let mut series = self.series(title).await?;
                    series.insert("monitored".into(), json!(monitored));
                    if monitored {
                        set_seasons(&mut series, |n| n > 0, true);
                        series.insert("monitorNewItems".into(), json!("all"));
                    }
                    self.put_series(title, series).await
                }
                Part::Seasons(numbers) => {
                    let mut series = self.series(title).await?;
                    if monitored {
                        series.insert("monitored".into(), json!(true));
                    }
                    set_seasons(&mut series, |n| numbers.iter().any(|s| u64::from(*s) == n), monitored);
                    self.put_series(title, series).await
                }
                Part::Episodes(_) => {
                    let ids = self.episode_ids(title, part, monitored).await?;
                    // Only starting needs the show monitored too.
                    if monitored {
                        let mut series = self.series(title).await?;
                        series.insert("monitored".into(), json!(true));
                        self.put_series(title, series).await?;
                    }
                    self.monitor_episodes(ids, monitored).await
                }
                Part::Coming => {
                    let mut series = self.series(title).await?;
                    if monitored {
                        series.insert("monitored".into(), json!(true));
                    }
                    series.insert("monitorNewItems".into(), json!(if monitored { "all" } else { "none" }));
                    self.put_series(title, series).await?;
                    let ids = self.episode_ids(title, part, monitored).await?;
                    self.monitor_episodes(ids, monitored).await
                }
            }
        })
    }

    fn search<'a>(&'a self, title: TitleId, part: &'a Part) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match part {
                Part::Whole => self.client.command(&json!({ "name": "SeriesSearch", "seriesId": title })).await,
                Part::Seasons(numbers) => {
                    for number in numbers {
                        let body = json!({ "name": "SeasonSearch", "seriesId": title, "seasonNumber": number });
                        self.client.command(&body).await?;
                    }
                    Ok(())
                }
                Part::Episodes(_) => {
                    let now = self.client.http().context().now_ms();
                    let episodes = self.episodes(title).await?;
                    let ids: Vec<EpisodeId> = episodes
                        .into_iter()
                        .filter(|e| {
                            matches!(part, Part::Episodes(named) if named.contains(&(e.season, e.number)))
                                && e.airs.is_some_and(|airs| airs <= now)
                        })
                        .map(|e| e.id)
                        .collect();
                    if ids.is_empty() {
                        return Ok(());
                    }
                    self.client.command(&json!({ "name": "EpisodeSearch", "episodeIds": ids })).await
                }
                // Nothing still to air can be found yet.
                Part::Coming => Ok(()),
            }
        })
    }

    fn rescan(&self, title: TitleId) -> BoxFuture<'_, Result<CommandId>> {
        Box::pin(async move { self.client.command_id(&json!({ "name": "RescanSeries", "seriesId": title })).await })
    }

    fn running(&self, command: CommandId) -> BoxFuture<'_, Result<bool>> {
        Box::pin(self.client.running(command))
    }

    fn remove(&self, title: TitleId) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let id = title.to_string();
            let query = [("deleteFiles", "false"), ("addImportListExclusion", "false")];
            self.client.delete(&["series", &id], &query).await
        })
    }

    fn queue(&self) -> BoxFuture<'_, Result<Vec<Queued>>> {
        Box::pin(self.client.queue())
    }

    fn history(&self, since: i64) -> BoxFuture<'_, Result<Vec<Event>>> {
        Box::pin(self.client.history(since))
    }

    fn searching(&self) -> BoxFuture<'_, Result<Vec<Searching>>> {
        Box::pin(self.client.searching())
    }
}
