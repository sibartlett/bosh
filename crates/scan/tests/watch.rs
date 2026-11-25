//! Watching a movie library's folder for changes, and walking it on a
//! schedule, against a real catalog and job queue.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use scan::watch::{WALK_UNWATCHED, WALK_WATCHED, Watcher};
use scan::{SCAN_LOCATION, Scanner};
use uuid::Uuid;

const NOW: u64 = 1_795_000_000;
/// Long enough for the file system's events to arrive.
const EVENT_WAIT: Duration = Duration::from_secs(15);

struct Setup {
    _dir: tempfile::TempDir,
    media: tempfile::TempDir,
    clock: Arc<ManualClock>,
    catalog: Catalog,
    scanner: Arc<Scanner>,
    watcher: Arc<Watcher>,
    jobs: jobs::Jobs,
    location: Uuid,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let mut registry = integrations::Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        integrations::SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let catalog = Catalog::new(context.clone(), db.clone());
    let media = tempfile::tempdir().unwrap();
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let scanner = Scanner::new(context.clone(), catalog.clone(), connections.clone());
    let watcher = Watcher::with_quiet(context.clone(), catalog.clone(), connections, Duration::from_millis(300));
    // Built, not run: the tests look at what's queued.
    let jobs = jobs::Jobs::builder(context, db).build();
    Setup { _dir: dir, media, clock, catalog, scanner, watcher, jobs, location: added.locations[0].id }
}

impl Setup {
    fn file(&self, path: &str) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, path.as_bytes()).unwrap();
    }

    /// The scans queued, as their locations' ids.
    async fn scans_queued(&self) -> Vec<String> {
        let jobs = self.jobs.list(100).await.unwrap();
        jobs.into_iter().filter(|j| j.kind == SCAN_LOCATION).map(|j| j.subject).collect()
    }

    /// Waits until a scan of the location is queued, then takes it off.
    async fn wait_for_scan(&self) {
        let waited = tokio::time::timeout(EVENT_WAIT, async {
            loop {
                let jobs = self.jobs.list(100).await.unwrap();
                if let Some(job) = jobs.iter().find(|j| j.kind == SCAN_LOCATION) {
                    assert_eq!(job.subject, self.location.to_string());
                    self.jobs.cancel(job.id).await.unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(waited.is_ok(), "no scan was queued");
    }

    /// Starts the watcher; dropping the sender stops it.
    fn watch(&self) -> tokio::sync::watch::Sender<bool> {
        let (stop, stopping) = tokio::sync::watch::channel(false);
        tokio::spawn(self.watcher.clone().run(self.jobs.clone(), stopping));
        stop
    }

    async fn wait_until_watched(&self) {
        let watched = tokio::time::timeout(EVENT_WAIT, async {
            while !self.watcher.is_watched(self.location) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(watched.is_ok(), "the location wasn't watched");
    }

    async fn walks_due(&self) -> Vec<Uuid> {
        self.watcher.walks_due().await.unwrap()
    }
}

#[tokio::test]
async fn a_change_in_a_watched_location_queues_a_scan() {
    let s = setup().await;
    let _stop = s.watch();
    s.wait_until_watched().await;
    // Once watching, a scan finds what changed before.
    s.wait_for_scan().await;

    s.file("Heat (1995)/Heat (1995).mkv");
    s.wait_for_scan().await;
    assert!(s.scans_queued().await.is_empty());
}

#[tokio::test]
async fn changes_in_a_burst_queue_one_scan() {
    let s = setup().await;
    let _stop = s.watch();
    s.wait_until_watched().await;
    s.wait_for_scan().await;

    for n in 0..5 {
        s.file(&format!("Film {n} (2001)/Film {n} (2001).mkv"));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    s.wait_for_scan().await;
    // No more come of it.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(s.scans_queued().await.is_empty());
}

#[tokio::test]
async fn a_hidden_file_queues_no_scan_but_an_ignore_file_does() {
    let s = setup().await;
    let _stop = s.watch();
    s.wait_until_watched().await;
    s.wait_for_scan().await;
    s.file("Heat (1995)/Heat (1995).mkv");
    s.wait_for_scan().await;

    s.file("Heat (1995)/.DS_Store");
    s.file("Heat (1995)/Heat (1995).mkv.part");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(s.scans_queued().await.is_empty());

    s.file("Heat (1995)/.ignore");
    s.wait_for_scan().await;
}

#[tokio::test]
async fn the_watch_stops_with_the_watcher() {
    let s = setup().await;
    let stop = s.watch();
    s.wait_until_watched().await;
    stop.send(true).unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while s.watcher.is_watched(s.location) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_location_never_walked_is_walked() {
    let s = setup().await;
    assert_eq!(s.walks_due().await, vec![s.location]);
}

#[tokio::test]
async fn a_location_not_watched_is_walked_six_hours_after_its_last_walk() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv");
    s.scanner.scan(s.location, || false).await.unwrap();
    assert!(s.walks_due().await.is_empty());

    s.clock.advance(WALK_UNWATCHED - Duration::from_secs(1));
    assert!(s.walks_due().await.is_empty());
    s.clock.advance(Duration::from_secs(1));
    assert_eq!(s.walks_due().await, vec![s.location]);
}

#[tokio::test]
async fn a_watched_location_is_walked_a_day_after_its_last_walk() {
    let s = setup().await;
    s.scanner.scan(s.location, || false).await.unwrap();
    let _stop = s.watch();
    s.wait_until_watched().await;

    s.clock.advance(WALK_UNWATCHED);
    assert!(s.walks_due().await.is_empty());
    s.clock.advance(WALK_WATCHED - WALK_UNWATCHED);
    assert_eq!(s.walks_due().await, vec![s.location]);
}

#[tokio::test]
async fn a_walk_counts_from_when_its_scan_began_whatever_it_found() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv");
    s.scanner.scan(s.location, || false).await.unwrap();
    s.clock.advance(WALK_UNWATCHED);
    // Emptied, as an unmounted share's mount point is: its scan looks
    // again on its own.
    std::fs::remove_dir_all(s.media.path().join("Heat (1995)")).unwrap();
    assert!(s.scanner.scan(s.location, || false).await.unwrap().offline);
    assert!(s.walks_due().await.is_empty());
    assert!(!s.catalog.locations_of_kind("movies").await.unwrap()[0].reachable);
}

#[tokio::test]
async fn a_walk_from_the_future_is_due() {
    let s = setup().await;
    s.clock.advance(Duration::from_secs(30 * 24 * 60 * 60));
    s.scanner.scan(s.location, || false).await.unwrap();
    // The clock put right.
    s.clock.set(UNIX_EPOCH + Duration::from_secs(NOW));
    assert_eq!(s.walks_due().await, vec![s.location]);
}
