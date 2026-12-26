//! The Radarr integration against a local stand-in for Radarr.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use automation_api::conformance::{self, Fixture};
use automation_api::{Add, Fulfiller, FulfillerError, Part, TitleId, TitleIds, fulfiller_of};
use context::Context;
use integrations::{Connections, Health, OpenFailed, Registry, Role, SecretKey};
use radarr::Radarr;
use serde_json::{Value, json};
use servarr::fake::{FakeMovie, FakeServarr};
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";

fn heat() -> FakeMovie {
    FakeMovie { tmdb: 949, imdb: "tt0113277", title: "Heat", year: 1995 }
}

struct Setup {
    _dir: tempfile::TempDir,
    connections: Connections,
    fake: FakeServarr,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let fake = FakeServarr::radarr(KEY, Context::system().now_ms(), vec![heat()]).await;
    let mut registry = Registry::new();
    registry.register(Arc::new(Radarr)).unwrap();
    // The connections' budgets go by the system's clock: a manual one
    // would never let a window pass.
    let connections =
        Connections::new(Context::system(), db, registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    Setup { _dir: dir, connections, fake }
}

impl Setup {
    fn settings(&self, more: Value) -> Value {
        let mut settings = json!({ "address": self.fake.address().as_str(), "api_key": KEY });
        if let (Some(settings), Value::Object(more)) = (settings.as_object_mut(), more) {
            settings.extend(more);
        }
        settings
    }

    async fn add(&self, settings: Value) -> Uuid {
        let radarr = self.connections.registry().get("radarr").unwrap().clone();
        self.connections.store().create(radarr.as_ref(), "Radarr", &[Role::Fulfiller], settings).await.unwrap().id
    }

    /// Why a connection with `settings` doesn't open.
    async fn why(&self, settings: Value) -> integrations::Reason {
        let id = self.add(settings).await;
        match self.connections.open(id).await.unwrap_err() {
            OpenFailed::Open(err) => err.reason,
            err => panic!("{err:?}"),
        }
    }

    async fn fulfiller(&self, more: Value) -> (Uuid, Arc<dyn Fulfiller>) {
        let id = self.add(self.settings(more)).await;
        self.connections.open(id).await.unwrap();
        (id, fulfiller_of(self.connections.get(id).unwrap().as_ref()).unwrap())
    }
}

struct RadarrFixture {
    fulfiller: Arc<dyn Fulfiller>,
    fake: FakeServarr,
}

impl Fixture for RadarrFixture {
    fn fulfiller(&self) -> Arc<dyn Fulfiller> {
        self.fulfiller.clone()
    }

    fn unadded(&self) -> TitleIds {
        TitleIds { tmdb: Some(949), ..TitleIds::default() }
    }

    fn unknown(&self) -> TitleIds {
        TitleIds { tmdb: Some(1), ..TitleIds::default() }
    }

    fn downloading(&self, title: TitleId, size: u64, left: u64, at: i64) {
        self.fake.add_queued(json!({
            "movieId": title, "status": "downloading", "trackedDownloadStatus": "ok",
            "trackedDownloadState": "downloading", "size": size, "sizeleft": left, "downloadId": "SAB_1",
        }));
        let date = jiff::Timestamp::from_millisecond(at).unwrap().to_string();
        self.fake.add_history(json!({"movieId": title, "eventType": "grabbed", "date": date, "downloadId": "SAB_1"}));
    }

    fn finish(&self) {
        self.fake.finish_commands();
    }
}

#[tokio::test]
async fn radarr_passes_the_fulfillers_suite() {
    let setup = setup().await;
    let (_, fulfiller) = setup.fulfiller(json!({})).await;
    let Setup { _dir, connections: _connections, fake } = setup;
    conformance::run(&RadarrFixture { fulfiller, fake }).await;
}

#[tokio::test]
async fn opening_says_what_it_found_and_what_titles_go_into() {
    let setup = setup().await;
    let id = setup.add(setup.settings(json!({}))).await;
    let summary = setup.connections.open(id).await.unwrap();
    let facts: Vec<(&str, Vec<&str>)> =
        summary.facts.iter().map(|f| (f.key.as_str(), f.values.values().map(String::as_str).collect())).collect();
    assert_eq!(
        facts,
        vec![
            ("fulfiller.found", vec!["Radarr", "5.14.0.9383"]),
            ("fulfiller.root_folder", vec!["/media/one"]),
            ("fulfiller.quality_profile", vec!["Any"]),
        ],
        "without a choice, the first of each"
    );

    // Those chosen are where titles go.
    let (_, fulfiller) = setup.fulfiller(json!({ "root_folder": "/media/two", "quality_profile": 4 })).await;
    let add = Add {
        ids: TitleIds { tmdb: Some(949), ..TitleIds::default() },
        part: Part::Whole,
        search: false,
        root_folder: None,
    };
    let added = fulfiller.add(&add).await.unwrap();
    assert_eq!(added.name, "Heat");
    assert_eq!(added.year, Some(1995));
    assert_eq!(added.ids.imdb.as_deref(), Some("tt0113277"));
    assert_eq!(added.path.as_deref(), Some("/media/two/Heat (1995)"));
    let movie = &setup.fake.movies()[0];
    assert_eq!((movie["rootFolderPath"].as_str(), movie["qualityProfileId"].as_i64()), (Some("/media/two"), Some(4)));
    assert_eq!(movie["monitored"], true);
    assert!(setup.fake.commands().is_empty(), "not searched for, as asked");
}

#[tokio::test]
async fn a_connection_that_isnt_radarr_doesnt_open() {
    let setup = setup().await;
    let open = |settings: Value| async { setup.why(settings).await.key };
    let wrong_key = json!({ "address": setup.fake.address().as_str(), "api_key": "nope" });
    assert_eq!(open(wrong_key).await, "fulfiller.key_refused");
    let sonarr = FakeServarr::sonarr(KEY, 0, Vec::new()).await;
    let reason = setup.why(json!({ "address": sonarr.address().as_str(), "api_key": KEY })).await;
    assert_eq!(reason.key, "fulfiller.not_the_service");
    // The service that answered, not the one expected.
    assert_eq!(reason.values.into_iter().collect::<Vec<_>>(), [("found".to_owned(), "Sonarr".to_owned())]);
    // Something else, which isn't named: its own words never are.
    sonarr.set_name("Visit example.com");
    let reason = setup.why(json!({ "address": sonarr.address().as_str(), "api_key": KEY })).await;
    assert_eq!((reason.key.as_str(), reason.values.len()), ("fulfiller.not_as_the_service", 0));
    sonarr.set_nameless(true);
    let reason = setup.why(json!({ "address": sonarr.address().as_str(), "api_key": KEY })).await;
    assert_eq!(
        (reason.key.as_str(), reason.values.len()),
        ("fulfiller.not_as_the_service", 0),
        "an early Sonarr 3, which doesn't say its name"
    );
    let signed_in = json!({ "address": "http://user:secret@127.0.0.1:1/", "api_key": KEY });
    assert_eq!(open(signed_in).await, "fulfiller.address_not_web");
    setup.fake.set_root_folders(&[]);
    assert_eq!(open(setup.settings(json!({}))).await, "fulfiller.no_root_folders");
}

#[tokio::test]
async fn radarr_opens_whatever_the_case_and_spacing_of_its_name() {
    let setup = setup().await;
    setup.fake.set_name(" radarr ");
    let id = setup.add(setup.settings(json!({}))).await;
    assert!(setup.connections.open(id).await.is_ok());
}

#[tokio::test]
async fn an_early_radarr_3_opens_though_it_doesnt_say_its_name() {
    let setup = setup().await;
    setup.fake.set_nameless(true);
    let id = setup.add(setup.settings(json!({}))).await;
    assert!(setup.connections.open(id).await.is_ok());
}

#[tokio::test]
async fn choices_that_are_gone_open_degraded() {
    let setup = setup().await;
    let id = setup.add(setup.settings(json!({ "root_folder": "/elsewhere", "quality_profile": 99 }))).await;
    let summary = setup.connections.open(id).await.unwrap();
    let keys: Vec<&str> = summary.facts.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, vec!["fulfiller.found", "fulfiller.root_folder_gone", "fulfiller.quality_profile_gone"]);
    let health = setup.connections.get(id).unwrap().health().await;
    assert!(matches!(health, Health::Degraded { reason } if reason.key == "fulfiller.root_folder_gone"));
}

#[tokio::test]
async fn the_first_folder_radarr_can_reach_is_where_titles_go() {
    let setup = setup().await;
    let setup = &setup;
    let facts = |id| async move {
        let summary = setup.connections.open(id).await.unwrap();
        summary.facts.into_iter().find(|f| f.key.starts_with("fulfiller.root_folder")).unwrap()
    };
    setup.fake.set_unreachable(&["/media/one"]);
    let fact = facts(setup.add(setup.settings(json!({}))).await).await;
    assert_eq!((fact.key.as_str(), fact.values["path"].as_str()), ("fulfiller.root_folder", "/media/two"));
    // None it can reach: the first, said to be gone.
    setup.fake.set_unreachable(&["/media/one", "/media/two"]);
    let fact = facts(setup.add(setup.settings(json!({}))).await).await;
    assert_eq!((fact.key.as_str(), fact.values["path"].as_str()), ("fulfiller.root_folder_gone", "/media/one"));
}

#[tokio::test]
async fn files_are_never_deleted_with_a_movie() {
    let setup = setup().await;
    let (_, fulfiller) = setup.fulfiller(json!({})).await;
    let add = Add {
        ids: TitleIds { tmdb: Some(949), ..TitleIds::default() },
        part: Part::Whole,
        search: false,
        root_folder: None,
    };
    let added = fulfiller.add(&add).await.unwrap();
    fulfiller.remove(added.id).await.unwrap();
    let deletes: Vec<String> = setup.fake.requests().into_iter().filter(|r| r.starts_with("DELETE")).collect();
    assert_eq!(deletes, vec![format!("DELETE /movie/{}?deleteFiles=false&addImportExclusion=false", added.id)]);
    let none = Add { ids: TitleIds { imdb: Some("tt0113277".into()), ..TitleIds::default() }, ..add };
    assert_eq!(fulfiller.add(&none).await, Err(FulfillerError::NotFound), "found only by its TMDB id");
}

#[tokio::test]
async fn health_follows_radarr_and_the_choices() {
    let setup = setup().await;
    let (id, _) = setup.fulfiller(json!({ "root_folder": "/media/two" })).await;
    let health = || async { setup.connections.get(id).unwrap().health().await };
    assert_eq!(health().await, Health::Online);
    setup.fake.set_health(vec!["warning", "error"]);
    assert!(matches!(health().await, Health::Degraded { reason } if reason.key == "fulfiller.errors"
        && reason.values["count"] == "1"));
    setup.fake.set_health(Vec::new());
    setup.fake.set_root_folders(&["/media/one"]);
    assert!(matches!(health().await, Health::Degraded { reason } if reason.key == "fulfiller.root_folder_gone"));
    setup.fake.set_down(true);
    assert!(matches!(health().await, Health::Offline { reason, .. } if reason.key == "fulfiller.failing"));
    setup.fake.set_failing(404);
    assert!(matches!(health().await, Health::Offline { reason, .. } if reason.key == "fulfiller.not_as_the_service"));
}

/// Told apart by what came back: nothing, a refused key, or an answer that
/// it's busy or failing.
#[tokio::test]
async fn a_radarr_that_answers_busy_or_failing_isnt_one_that_doesnt_answer() {
    let failing = async |status: u16| {
        let setup = setup().await;
        setup.fake.set_failing(status);
        setup.why(setup.settings(json!({}))).await.key
    };
    let (busy, slow, down, broken) = tokio::join!(failing(429), failing(408), failing(503), failing(500));
    for (status, reason) in [(429, busy), (408, slow), (503, down), (500, broken)] {
        assert_eq!(reason, "fulfiller.failing", "{status}");
    }
    assert_eq!(failing(403).await, "fulfiller.key_refused");
    // A proxy in front of one that's stopped.
    let (stopped, late) = tokio::join!(failing(502), failing(504));
    assert_eq!((stopped.as_str(), late.as_str()), ("cant_connect", "cant_connect"));

    // Nothing listens there any more.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let settings = json!({ "address": format!("http://{gone}"), "api_key": KEY });
    assert_eq!(setup().await.why(settings).await.key, "cant_connect");
}
