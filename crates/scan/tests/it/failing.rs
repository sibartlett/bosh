//! Which locations' scans failed, as Tasks sums the kind up
//! ([`jobs::Handler::sources`]): each is said until it's read again or
//! removed, whichever were scanned since.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use catalog::{NewLibrary, NewLocation};
use uuid::Uuid;

use crate::scan::{Setup, setup_on};

/// A server's queue that scans, over a set-up's folder and a second.
struct Scans {
    s: Setup,
    jobs: jobs::Jobs,
    other: Uuid,
    shows: tempfile::TempDir,
}

async fn scans() -> Scans {
    let s = setup_on(Arc::new(sources_local::Local)).await;
    let shows = tempfile::tempdir().unwrap();
    let other = s
        .catalog
        .add_library(NewLibrary {
            name: "More movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation {
                connection: sources_local::this_computer(&s.connections).await.unwrap(),
                root: shows.path().to_str().unwrap().to_owned(),
            }],
        })
        .await
        .unwrap()
        .locations[0]
        .id;
    let jobs = jobs::Jobs::builder(s.context.clone(), s.db.clone()).handler(s.scanner.clone()).build();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    Scans { s, jobs, other, shows }
}

impl Scans {
    /// Scans `location`, a second after whatever was before, and waits for
    /// it to end.
    async fn scan(&self, location: Uuid) {
        self.s.clock.advance(Duration::from_secs(1));
        scan::queue(&self.jobs, &[location], jobs::Class::Waiting).await.unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            // One away waits to be looked at again: it has run once then.
            while self.jobs.list(100).await.unwrap().iter().any(|j| j.running || j.not_before == 0) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        self.s.clock.advance(Duration::from_secs(1));
    }

    fn film(&self, location: Uuid, name: &str) {
        let root = if location == self.other { self.shows.path() } else { self.s.media.path() };
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{name}.mkv")), name.repeat(20_000)).unwrap();
        self.s.clock.advance(Duration::from_secs(120));
    }

    /// The locations whose scan failed, the latest first, each with how many
    /// folders in it can't be read; none for one that couldn't be scanned.
    async fn failing(&self) -> Vec<(Uuid, Option<u64>)> {
        let kinds = self.jobs.kind_summaries().await.unwrap();
        let failing = kinds.into_iter().find(|k| k.kind == scan::SCAN_LOCATION).unwrap().failing;
        failing.unwrap().into_iter().map(|f| (f.run.subject.parse().unwrap(), f.unread)).collect()
    }

    /// Keeps a run of a scan of `location` that failed for good now.
    async fn gave_up(&self, location: Uuid) {
        self.s.clock.advance(Duration::from_secs(1));
        let mut tx = self.s.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO job_runs (id, job_id, kind, subject, class, started, ended, outcome, done, failed, skipped,
                 error)
             VALUES (?1, ?1, 'scan.location', ?2, 3, ?3, ?3, 'gave_up', 0, 0, 0, 'the catalog failed')",
        )
        .bind(self.s.context.new_id())
        .bind(location.to_string())
        .bind(self.s.context.now_ms())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        self.s.clock.advance(Duration::from_secs(1));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cant_be_read_is_said_until_it_can_or_is_removed() {
    use crate::scan::Unreadable;
    let t = scans().await;
    let (first, other) = (t.s.location, t.other);
    t.film(first, "Heat (1995)");
    t.film(first, "Ran (1985)");
    t.film(other, "Alien (1979)");
    t.scan(first).await;
    t.scan(other).await;
    assert_eq!(t.failing().await, []);

    let heat = t.s.media.path().join("Heat (1995)");
    let closed = Unreadable::make(&heat);
    if std::fs::read_dir(&heat).is_ok() {
        return; // Run as root: nothing is unreadable.
    }
    t.scan(first).await;
    assert_eq!(t.failing().await, [(first, Some(1))]);

    // Another folder scanned after it, and its own finding something new
    // elsewhere or nothing at all, leave it as it is.
    t.film(other, "Aliens (1986)");
    t.scan(other).await;
    assert_eq!(t.failing().await, [(first, Some(1))], "still, with another scanned after it");
    t.film(first, "Tampopo (1985)");
    t.scan(first).await;
    t.scan(first).await;
    assert_eq!(t.failing().await, [(first, Some(1))], "still, with something new beside it");

    // As many as can't be read now, whichever scan found each.
    let ran = Unreadable::make(&t.s.media.path().join("Ran (1985)"));
    t.scan(first).await;
    assert_eq!(t.failing().await, [(first, Some(2))]);
    drop(ran);
    t.scan(first).await;
    assert_eq!(t.failing().await, [(first, Some(1))]);

    // For as long as that takes, when that time's other runs are gone.
    t.s.clock.advance(jobs::RUNS_KEPT + Duration::from_secs(1));
    assert!(t.jobs.prune_runs().await.unwrap() > 0);
    assert_eq!(t.failing().await, [(first, Some(1))], "still, a month on");

    // Read again, though that finds nothing new and isn't kept as a run.
    drop(closed);
    t.scan(first).await;
    assert_eq!(t.failing().await, []);

    // Its folder removed from the library, with the library.
    let _closed = Unreadable::make(&heat);
    t.scan(first).await;
    assert_eq!(t.failing().await, [(first, Some(1))]);
    t.s.catalog.remove_library(t.s.library, &|_, _| catalog::Named::default()).await.unwrap();
    assert_eq!(t.failing().await, []);
    t.jobs.stop();
}

#[tokio::test]
async fn a_scan_that_failed_is_said_until_its_folder_is_scanned() {
    let t = scans().await;
    let (first, other) = (t.s.location, t.other);
    t.film(first, "Heat (1995)");
    t.film(other, "Alien (1979)");
    t.scan(first).await;
    t.scan(other).await;
    t.gave_up(first).await;
    t.film(other, "Aliens (1986)");
    t.scan(other).await;
    assert_eq!(t.failing().await, [(first, None)], "still, with another scanned after it");
    // Scanned to the end, though it found nothing new.
    t.scan(first).await;
    assert_eq!(t.failing().await, []);

    // Away since: that's said of its folder, not of its scan.
    t.gave_up(first).await;
    assert_eq!(t.failing().await, [(first, None)]);
    std::fs::rename(t.s.media.path().join("Heat (1995)"), t.shows.path().join("Heat (1995)")).unwrap();
    t.scan(first).await;
    assert_eq!(t.failing().await, []);
    t.jobs.stop();
}

/// Away when a month's runs go, it's said again once it's back.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cant_be_read_is_said_again_when_its_drive_is_back() {
    let t = scans().await;
    let location = t.s.location;
    t.film(location, "Heat (1995)");
    t.film(location, "Ran (1985)");
    t.scan(location).await;
    let heat = t.s.media.path().join("Heat (1995)");
    let _closed = crate::scan::Unreadable::make(&heat);
    if std::fs::read_dir(&heat).is_ok() {
        return; // Run as root: nothing is unreadable.
    }
    t.scan(location).await;
    assert_eq!(t.failing().await, [(location, Some(1))]);
    t.s.catalog.set_reachable(location, false).await.unwrap();
    assert_eq!(t.failing().await, [], "offline is said of the folder");
    t.s.clock.advance(jobs::RUNS_KEPT + Duration::from_secs(1));
    t.jobs.prune_runs().await.unwrap();
    t.scan(location).await;
    assert_eq!(t.failing().await, [(location, Some(1))]);
    t.jobs.stop();
}

#[tokio::test]
async fn a_scan_that_fails_while_its_folder_is_offline_is_said() {
    let t = scans().await;
    t.film(t.s.location, "Heat (1995)");
    t.scan(t.s.location).await;
    t.s.connections.close_all().await;
    t.scan(t.s.location).await;
    assert_eq!(t.failing().await, [(t.s.location, None)]);
    t.jobs.stop();
}
