//! The automation crate's integration tests, in one program so it links
//! once: each module is an area (specs/practices.md#testing). Radarr and
//! Sonarr are local stand-ins; the catalog is a real database.

#![allow(clippy::unwrap_used)]

mod reads;
mod requests;
mod requests_merged;

use std::sync::Arc;

use automation::{Ask, Asker, Automation, Hooks, Timings};
use catalog::{Access, Catalog, ImportTarget, WantListed, WantsFilter};
use context::{Context, ManualClock, SeededRandom};
use integrations::{Connections, Registry, Role, SecretKey};
use serde_json::json;
use servarr::fake::{FakeMovie, FakeSeries, FakeServarr};
use uuid::Uuid;

const KEY: &str = "0123456789abcdef0123456789abcdef";
const SAM: Uuid = Uuid::from_u128(1);
const ALEX: Uuid = Uuid::from_u128(2);
const FILMS: Uuid = Uuid::from_u128(10);
const TV: Uuid = Uuid::from_u128(11);
const HEAT: Uuid = Uuid::from_u128(100);
const SHOW: Uuid = Uuid::from_u128(200);
const DAY: i64 = 86_400_000;

fn heat() -> FakeMovie {
    FakeMovie { tmdb: 949, imdb: "tt0113277", title: "Heat", year: 1995 }
}

/// A show of two seasons of two episodes, all aired.
fn series(now: i64) -> FakeSeries {
    let aired = Some(now - 400 * DAY);
    FakeSeries {
        tvdb: 81189,
        tmdb: 1396,
        title: "A Show",
        year: 2008,
        seasons: vec![(1, vec![aired, aired]), (2, vec![aired, aired])],
    }
}

pub(crate) struct Setup {
    _dir: tempfile::TempDir,
    pub(crate) db: db::Db,
    pub(crate) catalog: Catalog,
    pub(crate) automation: Automation,
    pub(crate) connections: Connections,
    pub(crate) fake: FakeServarr,
    pub(crate) connection: Uuid,
    pub(crate) now: i64,
    /// Automation's clock, which starts at the system's and moves only when told.
    pub(crate) clock: Arc<ManualClock>,
}

/// A movies library holding Heat with no copy, sending requests to a
/// Radarr that knows it.
pub(crate) async fn movies() -> Setup {
    let now = Context::system().now_ms();
    let fake = FakeServarr::radarr(KEY, now, vec![heat()]).await;
    let setup = setup(fake, "radarr", FILMS).await;
    let mut tx = setup.db.write().await.unwrap();
    work(&mut tx, HEAT, "movie", None, HEAT, None, None).await;
    ids(&mut tx, HEAT, "movie", &[("tmdb", "949"), ("imdb", "tt0113277")]).await;
    in_library(&mut tx, FILMS, HEAT, None, HEAT, "movie").await;
    tx.commit().await.unwrap();
    setup
}

/// A shows library holding a show of two seasons of two episodes, the
/// first episode here, sending requests to a Sonarr that knows it.
pub(crate) async fn shows() -> Setup {
    let now = Context::system().now_ms();
    let fake = FakeServarr::sonarr(KEY, now, vec![series(now)]).await;
    let setup = setup(fake, "sonarr", TV).await;
    let mut tx = setup.db.write().await.unwrap();
    work(&mut tx, SHOW, "show", None, SHOW, None, None).await;
    ids(&mut tx, SHOW, "show", &[("tvdb", "81189"), ("tmdb", "1396")]).await;
    in_library(&mut tx, TV, SHOW, None, SHOW, "show").await;
    let aired = Context::system().zone().date_at(now - 400 * DAY).to_string();
    for season in 1..=2 {
        let season_id = season_of(season);
        work(&mut tx, season_id, "season", Some(SHOW), SHOW, Some(i64::from(season)), None).await;
        in_library(&mut tx, TV, season_id, Some(SHOW), SHOW, "season").await;
        for number in 1..=2 {
            let id = episode(season, number);
            work(&mut tx, id, "episode", Some(season_id), SHOW, Some(i64::from(number)), Some(&aired)).await;
            in_library(&mut tx, TV, id, Some(season_id), SHOW, "episode").await;
        }
    }
    sqlx::query("INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?1, ?1, 'scanned', 0, 0)")
        .bind(episode(1, 1))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    setup
}

pub(crate) fn season_of(season: u32) -> Uuid {
    Uuid::from_u128(300 + u128::from(season))
}

pub(crate) fn episode(season: u32, number: u32) -> Uuid {
    Uuid::from_u128(400 + 10 * u128::from(season) + u128::from(number))
}

async fn setup(fake: FakeServarr, integration: &str, library: Uuid) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let context = Context::system();
    let mut registry = Registry::new();
    registry.register(Arc::new(radarr::Radarr)).unwrap();
    registry.register(Arc::new(sonarr::Sonarr)).unwrap();
    let connections =
        Connections::new(context.clone(), db.clone(), registry, SecretKey::derive(&[3; 32]), dir.path().join("cache"));
    let integration_of = connections.registry().get(integration).unwrap().clone();
    let settings = json!({ "address": fake.address().as_str(), "api_key": KEY });
    let connection =
        connections.store().create(integration_of.as_ref(), "Service", &[Role::Fulfiller], settings).await.unwrap().id;
    connections.open(connection).await.unwrap();
    let mut tx = db.write().await.unwrap();
    sqlx::query("INSERT INTO accounts (id, name, created) VALUES (?1, 'home', 0)")
        .bind(SAM)
        .execute(&mut *tx)
        .await
        .unwrap();
    for (profile, name, main) in [(SAM, "Sam", 1), (ALEX, "Alex", 0)] {
        sqlx::query("INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?1, ?2, ?3, 3, ?4, 0)")
            .bind(profile)
            .bind(SAM)
            .bind(name)
            .bind(main)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let kind = if integration == "radarr" { "movies" } else { "shows" };
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'Library', ?2, 0, 'en', 'US', 0, 0)",
    )
    .bind(library)
    .bind(kind)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let target = ImportTarget { connection, root_folder: None };
    assert!(catalog.set_import_target(library, Some(&target)).await.unwrap());
    let hooks = Hooks::new(context.clone(), db.clone());
    let clock = Arc::new(ManualClock::new(
        std::time::UNIX_EPOCH + std::time::Duration::from_millis(context.now_ms().try_into().unwrap()),
    ));
    let automation = Automation::new(
        Context::new(clock.clone(), Arc::new(SeededRandom::new(5))),
        db.clone(),
        catalog.clone(),
        connections.clone(),
        None,
        hooks,
        Timings::default(),
    );
    Setup { _dir: dir, db, catalog, automation, connections, fake, connection, now: context.now_ms(), clock }
}

async fn work(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    id: Uuid,
    kind: &str,
    parent: Option<Uuid>,
    root: Uuid,
    index: Option<i64>,
    date: Option<&str>,
) {
    sqlx::query(
        r#"INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, "index", date, origin, seq)
           VALUES (?1, ?2, ?3, ?4, 'en', 'A title', 'title', ?5, ?6, 'provider', 0)"#,
    )
    .bind(id)
    .bind(kind)
    .bind(parent)
    .bind(root)
    .bind(index)
    .bind(date)
    .execute(&mut **tx)
    .await
    .unwrap();
}

async fn ids(tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>, work: Uuid, kind: &str, ids: &[(&str, &str)]) {
    for (provider, value) in ids {
        sqlx::query("INSERT INTO work_ids (provider, kind, value, work_id) VALUES (?1, ?2, ?3, ?4)")
            .bind(provider)
            .bind(kind)
            .bind(value)
            .bind(work)
            .execute(&mut **tx)
            .await
            .unwrap();
    }
}

async fn in_library(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    library: Uuid,
    work: Uuid,
    parent: Option<Uuid>,
    root: Uuid,
    kind: &str,
) {
    sqlx::query(
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
    )
    .bind(library)
    .bind(work)
    .bind(parent)
    .bind(root)
    .bind(kind)
    .execute(&mut **tx)
    .await
    .unwrap();
}

/// A second Radarr that knows Heat, opened beside `setup`'s: it and its
/// connection.
pub(crate) async fn second_radarr(setup: &Setup) -> (FakeServarr, Uuid) {
    let fake = FakeServarr::radarr(KEY, setup.now, vec![heat()]).await;
    second_service(setup, fake, "radarr").await
}

async fn second_service(setup: &Setup, fake: FakeServarr, kind: &str) -> (FakeServarr, Uuid) {
    let integration = setup.connections.registry().get(kind).unwrap().clone();
    let settings = json!({ "address": fake.address().as_str(), "api_key": KEY });
    let connection = setup
        .connections
        .store()
        .create(integration.as_ref(), "Second", &[Role::Fulfiller], settings)
        .await
        .unwrap()
        .id;
    setup.connections.open(connection).await.unwrap();
    (fake, connection)
}

pub(crate) fn asker(profile: Uuid) -> Asker {
    Asker { profile, access: Access::new(None, Vec::new()) }
}

pub(crate) fn ask(work: Uuid) -> Ask {
    Ask { work, seasons: None, episodes: None, library: None }
}

impl Setup {
    /// The automation as the server makes it again on starting: what it
    /// kept in memory gone, the database as it was.
    pub(crate) fn restarted(&mut self) {
        self.automation = Automation::new(
            Context::new(self.clock.clone(), Arc::new(SeededRandom::new(6))),
            self.db.clone(),
            self.catalog.clone(),
            self.connections.clone(),
            None,
            Hooks::new(Context::new(self.clock.clone(), Arc::new(SeededRandom::new(7))), self.db.clone()),
            Timings::default(),
        );
    }

    /// Every want, newest first.
    pub(crate) async fn wants(&self) -> Vec<WantListed> {
        let filter = WantsFilter {
            by: None,
            work: None,
            state: None,
            reason: None,
            library: None,
            access: Access::new(None, Vec::new()),
            limit: 1000,
            recordings_of: None,
        };
        self.catalog.wants(&filter).await.unwrap()
    }

    /// The one want of `work`.
    pub(crate) async fn want_of(&self, work: Uuid) -> WantListed {
        let mut found: Vec<WantListed> = self.wants().await.into_iter().filter(|w| w.work == work).collect();
        assert_eq!(found.len(), 1, "one want of {work}");
        found.pop().unwrap()
    }

    /// An event in the service's history, `after` milliseconds from when
    /// the setup was made (so after any want made since).
    pub(crate) fn event(&self, title: (&str, i64), kind: &str, after: i64) {
        let date = jiff::Timestamp::from_millisecond(self.now + after).unwrap().to_string();
        let mut record = json!({ "eventType": kind, "date": date, "downloadId": "SAB_1" });
        record[title.0] = json!(title.1);
        self.fake.add_history(record);
    }
}
