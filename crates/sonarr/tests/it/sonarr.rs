//! The Sonarr integration against a local stand-in for Sonarr.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use automation_api::conformance::{self, Fixture};
use automation_api::{Add, Fulfiller, FulfillerError, Part, Searching, TitleId, TitleIds, fulfiller_of};
use context::Context;
use integrations::{Connections, OpenFailed, Registry, Role, SecretKey};
use serde_json::{Value, json};
use servarr::fake::{FakeSeries, FakeServarr};
use sonarr::Sonarr;
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const DAY: i64 = 86_400_000;

/// The system's time: the connections' budgets go by it (a manual clock
/// would never let a window pass), and what's still to air with them.
fn now() -> i64 {
    Context::system().now_ms()
}

/// Specials (one, aired), season 1 (three, aired), season 2 (one aired,
/// one to come, one with no date yet).
fn chapters() -> FakeSeries {
    let aired = Some(now() - 10 * DAY);
    FakeSeries {
        tvdb: 81189,
        tmdb: 1396,
        title: "Chapters",
        year: 2008,
        seasons: vec![(0, vec![aired]), (1, vec![aired, aired, aired]), (2, vec![aired, Some(now() + 10 * DAY), None])],
    }
}

fn by_tvdb() -> TitleIds {
    TitleIds { tvdb: Some(81189), ..TitleIds::default() }
}

struct Setup {
    _dir: tempfile::TempDir,
    _connections: Connections,
    fake: FakeServarr,
    shows: Arc<dyn Fulfiller>,
}

async fn setup() -> Setup {
    setup_as(|_| {}).await
}

/// Sonarr as `version`, where given.
async fn setup_as(prepare: impl FnOnce(&FakeServarr)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let fake = FakeServarr::sonarr(KEY, now(), vec![chapters()]).await;
    prepare(&fake);
    let mut registry = Registry::new();
    registry.register(Arc::new(Sonarr)).unwrap();
    let connections =
        Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    let sonarr = connections.registry().get("sonarr").unwrap().clone();
    let settings = json!({ "address": fake.address().as_str(), "api_key": KEY });
    let id: Uuid =
        connections.store().create(sonarr.as_ref(), "Sonarr", &[Role::Fulfiller], settings).await.unwrap().id;
    connections.open(id).await.unwrap();
    let shows = fulfiller_of(connections.get(id).unwrap().as_ref()).unwrap();
    Setup { _dir: dir, _connections: connections, fake, shows }
}

impl Setup {
    async fn add(&self, part: Part, search: bool) -> TitleId {
        self.shows.add(&Add { ids: by_tvdb(), part, search, root_folder: None }).await.unwrap().id
    }

    /// Which episodes are monitored, by season and number.
    async fn monitored(&self, id: TitleId) -> Vec<(u32, u32)> {
        let episodes = self.shows.episodes(id).await.unwrap();
        episodes.into_iter().filter(|e| e.monitored).map(|e| (e.season, e.number)).collect()
    }

    /// The commands sent, as `name` and what they name.
    fn commands(&self) -> Vec<Value> {
        self.fake.commands().into_iter().map(|c| c["body"].clone()).collect()
    }
}

struct SonarrFixture(Setup);

impl Fixture for SonarrFixture {
    fn fulfiller(&self) -> Arc<dyn Fulfiller> {
        self.0.shows.clone()
    }

    fn unadded(&self) -> TitleIds {
        by_tvdb()
    }

    fn unknown(&self) -> TitleIds {
        TitleIds { tvdb: Some(1), ..TitleIds::default() }
    }

    fn downloading(&self, title: TitleId, size: u64, left: u64, at: i64) {
        self.0.fake.add_queued(json!({
            "seriesId": title, "episodeId": 3, "episode": {"seasonNumber": 1, "episodeNumber": 1},
            "status": "downloading", "trackedDownloadStatus": "ok", "trackedDownloadState": "downloading",
            "size": size, "sizeleft": left, "downloadId": "SAB_2",
        }));
        let date = jiff::Timestamp::from_millisecond(at).unwrap().to_string();
        self.0.fake.add_history(json!({
            "seriesId": title, "episodeId": 3, "episode": {"seasonNumber": 1, "episodeNumber": 1},
            "eventType": "grabbed", "date": date, "downloadId": "SAB_2",
        }));
    }
}

#[tokio::test]
async fn sonarr_passes_the_fulfillers_suite() {
    let setup = setup().await;
    conformance::run(&SonarrFixture(setup)).await;
}

#[tokio::test]
async fn a_whole_show_is_every_season_but_its_specials() {
    let s = setup().await;
    let id = s.add(Part::Whole, true).await;
    assert_eq!(s.monitored(id).await, vec![(1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3)]);
    let series = &s.fake.series()[0];
    assert_eq!(series["monitorNewItems"], "all", "and its new seasons");
    assert_eq!(series["seasonFolder"], true);
    assert_eq!(series.get("languageProfileId"), None, "Sonarr 4 has none");
    assert_eq!(s.commands(), vec![json!({"name": "SeriesSearch", "seriesId": id})]);
    let title = s.shows.title(&by_tvdb()).await.unwrap().unwrap();
    assert_eq!(title.name, "Chapters");
    assert_eq!(title.ids.tmdb, Some(1396));
    let monitored: Vec<(u32, bool)> = title.seasons.iter().map(|s| (s.number, s.monitored)).collect();
    assert_eq!(monitored, vec![(0, false), (1, true), (2, true)]);
    assert!(!title.has_file);

    for (season, number) in [(1, 1), (1, 2), (1, 3), (2, 1)] {
        s.fake.give_episode_file(id, season, number);
    }
    assert!(s.shows.title(&by_tvdb()).await.unwrap().unwrap().has_file, "every aired episode it monitors");
}

#[tokio::test]
async fn seasons_asked_for_are_the_only_ones_monitored_and_searched_for() {
    let s = setup().await;
    let id = s.add(Part::Seasons(vec![2]), true).await;
    assert_eq!(s.monitored(id).await, vec![(2, 1), (2, 2), (2, 3)]);
    assert_eq!(s.fake.series()[0]["monitorNewItems"], "none");
    // Sonarr looks for what it monitors once it has read the episodes.
    assert_eq!(s.commands(), vec![json!({"name": "SeriesSearch", "seriesId": id})]);
    assert!(s.shows.searching().await.unwrap().contains(&Searching::Title(id)));

    // Another season, then none of the first.
    s.shows.monitor(id, &Part::Seasons(vec![1]), true).await.unwrap();
    s.shows.monitor(id, &Part::Seasons(vec![2]), false).await.unwrap();
    assert_eq!(s.monitored(id).await, vec![(1, 1), (1, 2), (1, 3)]);
    // The show itself, no longer: it looks for nothing more.
    s.shows.monitor(id, &Part::Whole, false).await.unwrap();
    let title = s.shows.title(&by_tvdb()).await.unwrap().unwrap();
    assert!(!title.monitored);
}

#[tokio::test]
async fn coming_episodes_are_those_still_to_air() {
    let s = setup().await;
    let id = s.add(Part::Coming, true).await;
    assert_eq!(s.monitored(id).await, vec![(2, 2), (2, 3)], "the one to come, and the one with no date");
    assert!(s.commands().is_empty(), "nothing to look for yet");
    s.shows.monitor(id, &Part::Coming, false).await.unwrap();
    assert_eq!(s.monitored(id).await, Vec::<(u32, u32)>::new());
    assert_eq!(s.fake.series()[0]["monitorNewItems"], "none");
}

#[tokio::test]
async fn episodes_asked_for_are_searched_for_once_aired() {
    let s = setup().await;
    let part = Part::Episodes(vec![(1, 2), (2, 2)]);
    s.fake.set_unread(true);
    let id = s.add(part.clone(), true).await;
    // Added with none monitored: Sonarr lists the episodes only once it
    // has read them, and they're monitored and looked for then.
    assert!(s.commands().is_empty());
    assert!(matches!(s.shows.monitor(id, &part, true).await, Err(FulfillerError::Unavailable(_))));
    s.fake.set_unread(false);
    assert_eq!(s.monitored(id).await, Vec::<(u32, u32)>::new());
    s.shows.monitor(id, &part, true).await.unwrap();
    s.shows.search(id, &part).await.unwrap();
    assert_eq!(s.monitored(id).await, vec![(1, 2), (2, 2)]);
    let episodes = s.shows.episodes(id).await.unwrap();
    let aired = episodes.iter().find(|e| (e.season, e.number) == (1, 2)).unwrap();
    assert!(aired.airs.is_some_and(|airs| airs < now() - 9 * DAY));
    assert_eq!(s.commands(), vec![json!({"name": "EpisodeSearch", "episodeIds": [aired.id]})]);
}

#[tokio::test]
async fn a_show_is_found_by_its_tmdb_id_too() {
    let s = setup().await;
    let by_tmdb = TitleIds { tmdb: Some(1396), ..TitleIds::default() };
    let added =
        s.shows.add(&Add { ids: by_tmdb.clone(), part: Part::Whole, search: false, root_folder: None }).await.unwrap();
    assert_eq!(added.ids.tvdb, Some(81189));
    assert_eq!(s.shows.title(&by_tmdb).await.unwrap().map(|t| t.id), Some(added.id));
    assert!(s.fake.requests().iter().any(|r| r == "GET /series/lookup?term=tmdb%3A1396"));
    s.shows.remove(added.id).await.unwrap();
    assert!(
        s.fake
            .requests()
            .contains(&format!("DELETE /series/{}?deleteFiles=false&addImportListExclusion=false", added.id)),
        "its files stay"
    );
    assert_eq!(s.shows.episodes(added.id).await, Err(automation_api::FulfillerError::NotFound));
}

#[tokio::test]
async fn sonarr_3_adds_a_series_with_its_first_language_profile() {
    let s = setup_as(|fake| fake.set_version("3.0.10.1567")).await;
    s.add(Part::Whole, false).await;
    assert_eq!(s.fake.series()[0]["languageProfileId"], 1);
}

#[tokio::test]
async fn an_early_sonarr_3_opens_though_it_doesnt_say_its_name() {
    let s = setup_as(|fake| {
        fake.set_version("3.0.10.1567");
        fake.set_nameless(true);
    })
    .await;
    s.add(Part::Whole, false).await;
}

#[tokio::test]
async fn a_connection_that_isnt_sonarr_doesnt_open() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let mut registry = Registry::new();
    registry.register(Arc::new(Sonarr)).unwrap();
    let connections =
        Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    let sonarr = connections.registry().get("sonarr").unwrap().clone();
    let radarr = FakeServarr::radarr(KEY, 0, Vec::new()).await;
    let why = || async {
        let settings = json!({ "address": radarr.address().as_str(), "api_key": KEY });
        let id = connections.store().create(sonarr.as_ref(), "Sonarr", &[Role::Fulfiller], settings).await.unwrap().id;
        match connections.open(id).await.unwrap_err() {
            OpenFailed::Open(err) => err.reason,
            err => panic!("{err:?}"),
        }
    };
    let reason = why().await;
    assert_eq!(reason.key, "fulfiller.not_the_service");
    assert_eq!(reason.values.into_iter().collect::<Vec<_>>(), [("found".to_owned(), "Radarr".to_owned())]);
    radarr.set_nameless(true);
    let reason = why().await;
    assert_eq!((reason.key.as_str(), reason.values.len()), ("fulfiller.not_as_the_service", 0), "an early Radarr 3");
}

#[tokio::test]
async fn a_queued_episode_is_named_by_season_and_number() {
    let s = setup().await;
    let id = s.add(Part::Whole, false).await;
    s.fake.add_queued(json!({
        "seriesId": id, "episode": {"seasonNumber": 2, "episodeNumber": 1},
        "status": "completed", "trackedDownloadStatus": "warning", "trackedDownloadState": "importBlocked",
    }));
    let queue = s.shows.queue().await.unwrap();
    assert_eq!(queue[0].episode, Some((2, 1)));
    assert_eq!(queue[0].state, automation_api::QueueState::Failed(automation_api::Failure::ImportBlocked));
    assert!(s.fake.requests().iter().any(|r| r.starts_with("GET /queue?") && r.contains("includeEpisode=true")));
}
