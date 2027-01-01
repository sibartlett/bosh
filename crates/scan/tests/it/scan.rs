//! Scanning a movie library in a folder on this computer, against a real
//! catalog.

// No `unsafe`, as the workspace has it (the crate only denies it: Cargo.toml).
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use scan::{Scanned, Scanner};
use uuid::Uuid;

/// The clock's time; files are older unless a test says otherwise.
const NOW: u64 = 1_795_000_000;
pub(crate) const OLD: u64 = 1_700_000_000;

pub(crate) struct Setup {
    pub(crate) _dir: tempfile::TempDir,
    pub(crate) media: tempfile::TempDir,
    pub(crate) db: db::Db,
    pub(crate) clock: Arc<ManualClock>,
    pub(crate) catalog: Catalog,
    pub(crate) scanner: Arc<Scanner>,
    pub(crate) context: Context,
    pub(crate) connections: integrations::Connections,
    pub(crate) library: Uuid,
    pub(crate) location: Uuid,
}

pub(crate) async fn setup() -> Setup {
    setup_on(Arc::new(sources_local::Local)).await
}

/// With `local` as this computer's integration.
pub(crate) async fn setup_on(local: Arc<dyn integrations::Integration>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let mut registry = integrations::Registry::new();
    registry.register(local).unwrap();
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
    let root = media.path().to_str().unwrap().to_owned();
    let added = catalog
        .add_library(NewLibrary {
            name: "Movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root }],
        })
        .await
        .unwrap();
    let blobs = metadata::Blobs::new(dir.path().join("blobs"));
    let scanner =
        Scanner::with_follow_ups(context.clone(), catalog.clone(), connections.clone(), Vec::new(), Some(blobs));
    Setup {
        context,
        connections,
        _dir: dir,
        library: added.library.id,
        location: added.locations[0].id,
        media,
        db,
        clock,
        catalog,
        scanner,
    }
}

impl Setup {
    /// Writes a file of `size` bytes (each its offset's low byte), made at
    /// `OLD`.
    pub(crate) fn file(&self, path: &str, size: usize) {
        self.file_at(path, size, OLD);
    }

    fn file_at(&self, path: &str, size: usize, made: u64) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        // Different files differ in their first bytes too.
        let mut bytes: Vec<u8> = (0..size).map(|n| n as u8).collect();
        for (byte, name) in bytes.iter_mut().zip(path.bytes()) {
            *byte = name;
        }
        std::fs::write(&full, bytes).unwrap();
        set_made(&full, made);
    }

    /// Scans as a job, with `follow_ups`; answers what it queued, as kinds
    /// and subjects.
    async fn scan_as_job(&self, follow_ups: Vec<scan::FollowUp>) -> Vec<(String, String)> {
        let context = self.context.clone();
        let blobs = metadata::Blobs::new(self._dir.path().join("blobs"));
        let scanner = Scanner::with_follow_ups(
            context.clone(),
            self.catalog.clone(),
            self.connections.clone(),
            follow_ups,
            Some(blobs),
        );
        let jobs = jobs::Jobs::builder(context, self.db.clone()).handler(scanner).build();
        scan::queue(&jobs, &[self.location], jobs::Class::Waiting).await.unwrap();
        tokio::spawn({
            let jobs = jobs.clone();
            async move { jobs.run().await.unwrap() }
        });
        let found = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let listed = jobs.list(100).await.unwrap();
                if !listed.iter().any(|j| j.kind == scan::SCAN_LOCATION) {
                    return listed;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        found.into_iter().map(|j| (j.kind, j.subject)).collect()
    }

    /// The class of the job of `kind` waiting.
    async fn db_class(&self, kind: &str) -> i64 {
        sqlx::query_scalar("SELECT class FROM jobs WHERE kind = ?1").bind(kind).fetch_one(self.db.read()).await.unwrap()
    }

    pub(crate) async fn scan(&self) -> Scanned {
        self.scanner.scan(self.location, || false).await.unwrap()
    }

    /// The library's works, as "Title (Year): copies/reachable".
    pub(crate) async fn works(&self) -> Vec<String> {
        let page =
            self.catalog.library_works(&catalog::Access::everything(), self.library, None, 100, false).await.unwrap();
        page.items
            .iter()
            .map(|w| match w.year {
                Some(year) => format!("{} ({year}): {}/{}", w.title, w.copies, w.reachable),
                None => format!("{}: {}/{}", w.title, w.copies, w.reachable),
            })
            .collect()
    }

    /// Each copy of the work titled `title`, as its edition and its parts'
    /// paths in order.
    async fn copies(&self, title: &str) -> Vec<(Option<String>, Vec<String>)> {
        let rows: Vec<(Vec<u8>, Option<String>, String)> = sqlx::query_as(
            "SELECT c.id, c.edition, f.path FROM works w JOIN copies c ON c.work_id = w.id
             JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
             WHERE w.title = ?1 ORDER BY c.added, c.id, p.position",
        )
        .bind(title)
        .fetch_all(self.db.read())
        .await
        .unwrap();
        let mut copies: Vec<(Vec<u8>, Option<String>, Vec<String>)> = Vec::new();
        for (id, edition, path) in rows {
            match copies.last_mut() {
                Some(last) if last.0 == id => last.2.push(path),
                _ => copies.push((id, edition, vec![path])),
            }
        }
        copies.into_iter().map(|(_, edition, paths)| (edition, paths)).collect()
    }

    async fn file_id(&self, path: &str) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT id FROM files WHERE path = ?1")
            .bind(path)
            .fetch_optional(self.db.read())
            .await
            .unwrap()
    }

    async fn ids(&self, title: &str) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT i.provider, i.value FROM work_ids i JOIN works w ON w.id = i.work_id WHERE w.title = ?1 ORDER BY 1",
        )
        .bind(title)
        .fetch_all(self.db.read())
        .await
        .unwrap()
    }
}

fn set_made(path: &Path, secs: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
}

#[tokio::test]
async fn a_first_scan_groups_files_into_copies_of_movies() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) - Director's Cut.mkv", 200_000);
    s.file("Inception (2010) {tmdb-27205}/Inception.mkv", 100_000);
    s.file("Inception.2010.1080p.mkv", 90_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    // Left out.
    s.file("Heat (1995)/Trailers/Teaser.mkv", 10_000);
    s.file("Heat (1995)/heat-sample.mkv", 10_000);
    s.file("Heat (1995)/Heat (1995).nfo", 100);
    s.file("Heat (1995)/.hidden.mkv", 10_000);
    s.file("@eaDir/Heat (1995).mkv", 10_000);
    s.file("Private/Secret (2001).mkv", 10_000);
    s.file("Private/.ignore", 0);

    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.missing, scanned.settling), (6, 0, 0), "{scanned:?}");
    assert_eq!(s.works().await, ["Heat (1995): 2/2", "Inception (2010): 2/2", "Kill Bill (2003): 1/1"]);
    assert_eq!(s.copies("Heat").await.len(), 2, "two copies of one movie");
    assert_eq!(
        s.copies("Kill Bill").await,
        [(
            None,
            vec![
                "Kill Bill (2003)/Kill Bill (2003) - cd1.avi".to_owned(),
                "Kill Bill (2003)/Kill Bill (2003) - cd2.avi".to_owned()
            ]
        )],
        "one copy, its parts in order"
    );
    // The id in a folder's name is the work's; the file without one joins
    // it by its title and year.
    assert_eq!(s.ids("Inception").await, [("tmdb".to_owned(), "27205".to_owned())]);

    let again = s.scan().await;
    assert_eq!(again, Scanned::default(), "nothing changed");
}

#[tokio::test]
async fn a_listing_keeps_files_and_sidecars_across_chunks() {
    let s = setup().await;
    s.file("Heat (1995).mkv", 300_000);
    s.scan().await;
    for n in 0..300 {
        s.file(&format!("Notes/{n}.txt"), 1);
    }
    s.file("Ronin (1998).mkv", 200_000);
    s.file("Ronin (1998).en.srt", 100);
    s.file("Private/Secret (2001).mkv", 10_000);
    s.file("Private/.ignore", 0);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.subtitles), (1, 1));
    assert_eq!(s.works().await, ["Heat (1995): 1/1", "Ronin (1998): 1/1"]);
    assert_eq!(s.scan().await, Scanned::default());
}

#[tokio::test]
async fn editions_are_copies_of_one_movie() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) - Director's Cut.mkv", 200_000);
    s.scan().await;
    let mut copies = s.copies("Heat").await;
    copies.sort();
    assert_eq!(
        copies,
        [
            (None, vec!["Heat (1995)/Heat (1995).mkv".to_owned()]),
            (Some("Director's Cut".to_owned()), vec!["Heat (1995)/Heat (1995) - Director's Cut.mkv".to_owned()]),
        ]
    );
}

#[tokio::test]
async fn a_renamed_edition_keeps_the_places_made_in_it() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - Director's Cut.mkv", 200_000);
    s.scan().await;
    let (copy, work): (Uuid, Uuid) =
        sqlx::query_as("SELECT id, work_id FROM copies").fetch_one(s.db.read()).await.unwrap();
    let sam = Uuid::from_u128(1);
    let played = catalog::PlayedTo {
        profile: sam,
        work,
        copy,
        edition_key: catalog::edition_key(Some("Director's Cut")),
        position: 120_000,
        duration: Some(600_000),
        credits: None,
    };
    s.catalog.played_to(&played).await.unwrap();

    std::fs::rename(
        s.media.path().join("Heat (1995)/Heat (1995) - Director's Cut.mkv"),
        s.media.path().join("Heat (1995)/Heat (1995) - Final Cut.mkv"),
    )
    .unwrap();
    s.scan().await;
    let copies = s.copies("Heat").await;
    assert_eq!(copies, [(Some("Final Cut".to_owned()), vec!["Heat (1995)/Heat (1995) - Final Cut.mkv".to_owned()])]);
    let place = s.catalog.progress(sam, work, &catalog::edition_key(Some("Final Cut"))).await.unwrap();
    assert_eq!(place.map(|p| p.position), Some(120_000), "the place moved with its copy");
}

#[tokio::test]
async fn a_file_moved_keeps_its_id_and_a_renamed_one_its_work() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let before = s.file_id("Heat (1995)/Heat (1995).mkv").await.unwrap();

    std::fs::rename(
        s.media.path().join("Heat (1995)/Heat (1995).mkv"),
        s.media.path().join("Heat (1995)/Heat.1995.1080p.mkv"),
    )
    .unwrap();
    let scanned = s.scan().await;
    assert_eq!((scanned.moved, scanned.added, scanned.missing), (1, 0, 0), "{scanned:?}");
    assert_eq!(s.file_id("Heat (1995)/Heat.1995.1080p.mkv").await, Some(before.clone()));
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);

    // Moved to another film's name: the same file, in that film's work.
    std::fs::create_dir_all(s.media.path().join("Ronin (1998)")).unwrap();
    std::fs::rename(
        s.media.path().join("Heat (1995)/Heat.1995.1080p.mkv"),
        s.media.path().join("Ronin (1998)/Ronin (1998).mkv"),
    )
    .unwrap();
    s.scan().await;
    assert_eq!(s.file_id("Ronin (1998)/Ronin (1998).mkv").await, Some(before));
    assert_eq!(s.works().await, ["Ronin (1998): 1/1"], "Heat has no copy left here");
}

/// Each film's labels go with its file, whichever is written first: a film
/// whose own file leaves in the same scan has only the one that comes.
#[tokio::test]
async fn files_renamed_in_a_chain_each_keep_their_labels() {
    let s = setup().await;
    s.file("Alien (1979).mkv", 300_000);
    s.file("Blade (1998).mkv", 200_000);
    s.scan().await;
    let works = s.catalog.library_works(&catalog::Access::everything(), s.library, None, 10, true).await.unwrap().items;
    for (work, label) in works.iter().zip(["Scary", "Teens"]) {
        s.catalog.set_work_labels(work.id, &[label.to_owned()]).await.unwrap();
    }
    s.file("Cube (1997) 4k.mkv", 100_000);
    for (from, to) in [("Blade (1998).mkv", "Cube (1997).mkv"), ("Alien (1979).mkv", "Blade (1998) 4k.mkv")] {
        std::fs::rename(s.media.path().join(from), s.media.path().join(to)).unwrap();
    }
    s.scan().await;
    let works = s.catalog.library_works(&catalog::Access::everything(), s.library, None, 10, true).await.unwrap().items;
    let mut labels = Vec::new();
    for work in works {
        labels.push((work.title, s.catalog.work_labels(work.id).await.unwrap()));
    }
    let labels: Vec<_> = labels.iter().map(|(title, labels)| (title.as_str(), labels.join(", "))).collect();
    assert_eq!(labels, [("Blade", "Teens, Scary".to_owned()), ("Cube", "Teens".to_owned())]);
}

#[tokio::test]
async fn a_gone_file_is_hidden_at_once_and_its_copy_goes_after_a_day() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) - Director's Cut.mkv", 200_000);
    s.scan().await;
    let cut = s.file_id("Heat (1995)/Heat (1995) - Director's Cut.mkv").await;

    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995) - Director's Cut.mkv")).unwrap();
    let scanned = s.scan().await;
    assert_eq!((scanned.missing, scanned.holding), (1, false));
    // Its copy no longer counts, but it's kept, for its file to come back.
    assert_eq!(s.works().await, ["Heat (1995): 1/1"], "hidden at once");
    assert_eq!(s.copies("Heat").await.len(), 2, "kept for the day");

    // Back within the day: as it was, the same file. Written again, it's a
    // change too.
    s.file("Heat (1995)/Heat (1995) - Director's Cut.mkv", 200_000);
    let scanned = s.scan().await;
    assert_eq!((scanned.returned + scanned.changed, scanned.added), (1, 0), "{scanned:?}");
    assert_eq!(s.works().await, ["Heat (1995): 2/2"]);
    assert_eq!(s.file_id("Heat (1995)/Heat (1995) - Director's Cut.mkv").await, cut, "the same file, with its data");

    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995) - Director's Cut.mkv")).unwrap();
    s.scan().await;
    s.clock.advance(Duration::from_secs(23 * 60 * 60));
    assert_eq!(s.scan().await.removed, 0, "not yet a day");
    s.clock.advance(Duration::from_secs(60 * 60));
    assert_eq!(s.scan().await.removed, 1);
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
    assert_eq!(s.copies("Heat").await.len(), 1);
}

#[tokio::test]
async fn a_changed_file_stays_in_its_copy() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let before = s.file_id("Heat (1995)/Heat (1995).mkv").await;
    s.file("Heat (1995)/Heat (1995).mkv", 310_000);
    let scanned = s.scan().await;
    assert_eq!((scanned.changed, scanned.added), (1, 0), "{scanned:?}");
    assert_eq!(s.file_id("Heat (1995)/Heat (1995).mkv").await, before);
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
}

#[tokio::test]
async fn a_file_still_being_written_waits_until_it_settles() {
    let s = setup().await;
    s.file_at("Heat (1995)/Heat (1995).mkv", 300_000, NOW - 10);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.settling), (0, 1));
    assert!(s.works().await.is_empty());

    s.clock.advance(scan::SETTLE);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.settling), (1, 0));
}

#[tokio::test]
async fn a_part_that_comes_later_joins_its_stack() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.scan().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    assert_eq!(
        s.copies("Kill Bill").await,
        [(
            None,
            vec![
                "Kill Bill (2003)/Kill Bill (2003) - cd1.avi".to_owned(),
                "Kill Bill (2003)/Kill Bill (2003) - cd2.avi".to_owned()
            ]
        )]
    );
}

#[tokio::test]
async fn a_location_that_cant_be_read_is_offline_not_empty() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let root = s.media.path().to_owned();
    let aside = root.with_extension("aside");
    std::fs::rename(&root, &aside).unwrap();
    let scanned = s.scan().await;
    std::fs::rename(&aside, &root).unwrap();
    assert!(scanned.offline);
    assert_eq!(scanned.missing, 0);
    assert_eq!(s.works().await, ["Heat (1995): 1/0"], "unavailable, not gone");

    let scanned = s.scan().await;
    assert!(!scanned.offline);
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
}

#[tokio::test]
async fn a_location_is_scanned_once_a_scan_reads_it_to_the_end() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    let root = s.media.path().to_owned();
    let aside = root.with_extension("aside");
    std::fs::rename(&root, &aside).unwrap();
    assert!(s.scan().await.offline);
    std::fs::rename(&aside, &root).unwrap();
    let target = s.catalog.scan_target(s.location).await.unwrap().unwrap();
    assert_eq!(target.scanned_at, None, "its first scan is still to come");
    s.scan().await;
    let target = s.catalog.scan_target(s.location).await.unwrap().unwrap();
    assert!(target.scanned_at.is_some());
}

#[tokio::test]
async fn the_same_file_elsewhere_joins_its_work() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    // The same bytes under a name that says nothing.
    std::fs::copy(s.media.path().join("Heat (1995)/Heat (1995).mkv"), s.media.path().join("video.mkv")).unwrap();
    set_made(&s.media.path().join("video.mkv"), OLD);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 2/2"]);
}

#[tokio::test]
async fn a_location_of_a_library_that_went_scans_as_nothing() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    assert!(s.catalog.remove_library(s.library, &scan::names(&s.context)).await.unwrap());
    assert_eq!(s.scan().await, Scanned::default());
}

#[tokio::test]
async fn an_emptied_location_is_offline_not_empty() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    // An unmounted share: its mount point is an empty folder.
    std::fs::remove_dir_all(s.media.path().join("Heat (1995)")).unwrap();
    let scanned = s.scan().await;
    assert!(scanned.offline, "{scanned:?}");
    assert_eq!(scanned.missing, 0);
    assert_eq!(s.works().await, ["Heat (1995): 1/0"]);
}

#[tokio::test]
async fn so_many_files_missing_at_once_removes_none() {
    let s = setup().await;
    for n in 0..30 {
        s.file(&format!("Film {n} (2001)/Film {n} (2001).mkv"), 1_000 + n);
    }
    s.file("Kept (2002)/Kept (2002).mkv", 5_000);
    s.scan().await;
    for n in 0..30 {
        std::fs::remove_dir_all(s.media.path().join(format!("Film {n} (2001)"))).unwrap();
    }
    let scanned = s.scan().await;
    assert!(scanned.holding && !scanned.offline, "{scanned:?}");
    assert_eq!(scanned.missing, 30);
    s.clock.advance(Duration::from_secs(2 * 24 * 60 * 60));
    let scanned = s.scan().await;
    assert_eq!((scanned.removed, scanned.holding), (0, true), "nothing removed while so many are missing");
    let works = s.works().await;
    assert_eq!(works.len(), 31);
    assert!(works.contains(&"Kept (2002): 1/1".to_owned()), "what's there plays: {works:?}");
    assert!(works.contains(&"Film 0 (2001): 1/0".to_owned()), "held, it shows as missing");
    let holding = s.catalog.location_facts(s.library).await.unwrap()[0].holding();
    assert!(holding, "Settings shows the hold");

    // Most come back: the hold ends, and those still missing are hidden.
    for n in 3..30 {
        s.file(&format!("Film {n} (2001)/Film {n} (2001).mkv"), 1_000 + n);
    }
    let scanned = s.scan().await;
    assert!(!scanned.holding, "{scanned:?}");
    let facts = &s.catalog.location_facts(s.library).await.unwrap()[0];
    assert_eq!((facts.holding(), facts.missing), (false, 0), "missing two days: removed");
    let works = s.works().await;
    assert_eq!(works.len(), 28, "{works:?}");
    assert!(!works.iter().any(|w| w.starts_with("Film 0 ")));
}

#[tokio::test]
async fn a_scan_stopped_partway_takes_nothing_for_gone() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    std::fs::rename(
        s.media.path().join("Heat (1995)/Heat (1995).mkv"),
        s.media.path().join("Heat (1995)/Heat.1995.1080p.mkv"),
    )
    .unwrap();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    // Stops once it's past the files it knows, before reading new ones.
    let stop = || calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 1;
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert!(scanned.stopped);
    assert_eq!(scanned.missing, 0);
    let scanned = s.scan().await;
    assert_eq!((scanned.moved, scanned.added), (1, 0), "still a move: {scanned:?}");
}

#[tokio::test]
async fn new_discs_beside_a_whole_file_are_a_copy_of_their_own() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.file("Heat (1995)/Heat (1995) - cd1.avi", 70_000);
    s.file("Heat (1995)/Heat (1995) - cd2.avi", 80_000);
    s.scan().await;
    let mut copies: Vec<usize> = s.copies("Heat").await.iter().map(|(_, parts)| parts.len()).collect();
    copies.sort();
    assert_eq!(copies, [1, 2]);
}

#[tokio::test]
async fn a_stack_missing_a_disc_doesnt_play() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Kill Bill (2003)/Kill Bill (2003) - cd2.avi")).unwrap();
    s.scan().await;
    s.clock.advance(Duration::from_secs(25 * 60 * 60));
    assert_eq!(s.scan().await.removed, 0, "kept while the copy has another part");
    // Hidden, as it can't play whole, and kept whole.
    assert!(s.works().await.is_empty());
    assert_eq!(s.parts("Kill Bill").await, [2]);

    std::fs::remove_file(s.media.path().join("Kill Bill (2003)/Kill Bill (2003) - cd1.avi")).unwrap();
    s.scan().await;
    s.clock.advance(Duration::from_secs(25 * 60 * 60));
    assert_eq!(s.scan().await.removed, 2, "all gone, together");
    assert!(s.works().await.is_empty());
}

#[tokio::test]
async fn a_file_made_in_the_future_is_read_now() {
    let s = setup().await;
    s.file_at("Heat (1995)/Heat (1995).mkv", 300_000, NOW + 3_600);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.settling), (1, 0));
    // A share's clock a little fast: still being written.
    s.file_at("Ronin (1998)/Ronin (1998).mkv", 300_000, NOW + 2);
    assert_eq!(s.scan().await.settling, 1);
}

#[tokio::test]
async fn a_disc_written_again_under_another_name_takes_its_place() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Kill Bill (2003)/Kill Bill (2003) - cd2.avi")).unwrap();
    s.scan().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.mkv", 81_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/1"]);
    assert_eq!(s.copies("Kill Bill").await[0].1.len(), 2);
}

#[tokio::test]
async fn a_stack_renamed_moves_whole() {
    let s = setup().await;
    s.file("Haet (2003)/Haet (2003) - cd1.avi", 70_000);
    s.file("Haet (2003)/Haet (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::rename(s.media.path().join("Haet (2003)"), s.media.path().join("Heat (2003)")).unwrap();
    for n in [1, 2] {
        std::fs::rename(
            s.media.path().join(format!("Heat (2003)/Haet (2003) - cd{n}.avi")),
            s.media.path().join(format!("Heat (2003)/Heat (2003) - cd{n}.avi")),
        )
        .unwrap();
    }
    let scanned = s.scan().await;
    assert_eq!(scanned.moved, 2, "{scanned:?}");
    assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
    assert_eq!(s.copies("Heat").await[0].1.len(), 2, "one copy, both discs");
}

#[tokio::test]
async fn empty_files_are_left_out() {
    let s = setup().await;
    s.file("Alpha (2010)/Alpha (2010).mkv", 0);
    s.file("Beta (2011)/Beta (2011).mkv", 0);
    assert_eq!(s.scan().await.added, 0);
}

#[tokio::test]
async fn a_file_numbered_alone_plays_whole() {
    let s = setup().await;
    s.file("Movie (2010)/Movie (2010) DVD5.mkv", 70_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Movie (2010): 1/1"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_whose_permissions_changed_is_the_same_file() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let path = s.media.path().join("Heat (1995)/Heat (1995).mkv");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET duration = 6000").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    std::thread::sleep(Duration::from_millis(20));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let scanned = s.scan().await;
    assert_eq!(scanned.changed, 0, "{scanned:?}");
    let duration: Option<i64> = sqlx::query_scalar("SELECT duration FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(duration, Some(6000), "what it holds is known still");
}

#[tokio::test]
async fn a_removed_library_takes_its_copies() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    assert!(s.catalog.remove_library(s.library, &scan::names(&s.context)).await.unwrap());
    let left: (i64, Option<i64>) =
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM copies), (SELECT copies_gone FROM works WHERE title = 'Heat')")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(left.0, 0, "no copies left");
    assert!(left.1.is_some(), "the work is marked for removing");
}

#[tokio::test]
async fn one_disc_renamed_to_another_film_leaves_its_stack() {
    let s = setup().await;
    s.file("Movies/Alien (1979) - cd1.avi", 70_000);
    s.file("Movies/Alien (1979) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::rename(
        s.media.path().join("Movies/Alien (1979) - cd2.avi"),
        s.media.path().join("Movies/Aliens (1986).avi"),
    )
    .unwrap();
    let scanned = s.scan().await;
    assert_eq!(scanned.moved, 1, "{scanned:?}");
    assert_eq!(s.works().await, ["Alien (1979): 1/1", "Aliens (1986): 1/1"]);
    assert_eq!(s.copies("Alien").await, [(None, vec!["Movies/Alien (1979) - cd1.avi".to_owned()])]);
}

#[tokio::test]
async fn every_disc_written_again_rejoins_the_stack() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    for n in [1, 2] {
        std::fs::remove_file(s.media.path().join(format!("Kill Bill (2003)/Kill Bill (2003) - cd{n}.avi"))).unwrap();
    }
    s.scan().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.mkv", 71_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.mkv", 81_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/1"]);
    assert_eq!(
        s.copies("Kill Bill").await,
        [(
            None,
            vec![
                "Kill Bill (2003)/Kill Bill (2003) - cd1.mkv".to_owned(),
                "Kill Bill (2003)/Kill Bill (2003) - cd2.mkv".to_owned()
            ]
        )]
    );
}

#[tokio::test]
async fn a_disc_replaced_between_scans_takes_its_place() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Kill Bill (2003)/Kill Bill (2003) - cd2.avi")).unwrap();
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.mkv", 81_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/1"]);
    assert_eq!(s.copies("Kill Bill").await[0].1.len(), 2);
}

#[tokio::test]
async fn discs_that_come_out_of_order_play_in_order() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.file_at("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000, NOW - 10);
    assert_eq!(s.scan().await.settling, 1);
    s.clock.advance(scan::SETTLE);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/1"]);
    assert_eq!(
        s.copies("Kill Bill").await,
        [(
            None,
            vec![
                "Kill Bill (2003)/Kill Bill (2003) - cd1.avi".to_owned(),
                "Kill Bill (2003)/Kill Bill (2003) - cd2.avi".to_owned()
            ]
        )]
    );
}

#[tokio::test]
async fn a_file_finished_in_place_is_read_again() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET duration = 6000").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    // Its middle filled in; its size and both ends as they were.
    let path = s.media.path().join("Heat (1995)/Heat (1995).mkv");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[150_000] ^= 0xff;
    std::fs::write(&path, bytes).unwrap();
    set_made(&path, OLD + 100);
    let scanned = s.scan().await;
    assert_eq!(scanned.changed, 1, "{scanned:?}");
    let duration: Option<i64> = sqlx::query_scalar("SELECT duration FROM files").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(duration, None, "read again");
}

impl Setup {
    pub(crate) fn rename(&self, from: &str, to: &str) {
        let to = self.media.path().join(to);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(self.media.path().join(from), to).unwrap();
    }

    async fn parts(&self, title: &str) -> Vec<usize> {
        let mut parts: Vec<usize> = self.copies(title).await.iter().map(|(_, paths)| paths.len()).collect();
        parts.sort();
        parts
    }
}

#[tokio::test]
async fn a_stack_missing_a_disc_moves_whole() {
    let s = setup().await;
    for n in 1..=3 {
        s.file(&format!("Haet (2003)/Haet (2003) - cd{n}.avi"), 70_000 + n);
    }
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Haet (2003)/Haet (2003) - cd3.avi")).unwrap();
    s.scan().await;
    for n in 1..=2 {
        s.rename(&format!("Haet (2003)/Haet (2003) - cd{n}.avi"), &format!("Heat (2003)/Heat (2003) - cd{n}.avi"));
    }
    s.scan().await;
    // Hidden while its disc is missing.
    assert!(s.works().await.is_empty());
    assert_eq!(s.parts("Heat").await, [3], "one copy, its missing disc with it");
}

#[tokio::test]
async fn a_stack_renamed_a_disc_at_a_time_comes_together() {
    let s = setup().await;
    s.file("Haet (2003)/Haet (2003) - cd1.avi", 70_000);
    s.file("Haet (2003)/Haet (2003) - cd2.avi", 80_000);
    s.scan().await;
    s.rename("Haet (2003)/Haet (2003) - cd1.avi", "Heat (2003)/Heat (2003) - cd1.avi");
    s.scan().await;
    s.rename("Haet (2003)/Haet (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd2.avi");
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
    assert_eq!(s.parts("Heat").await, [2]);
}

#[tokio::test]
async fn a_disc_moved_alone_keeps_its_number() {
    let s = setup().await;
    s.file("Alein (1979)/Alein (1979) - cd1.avi", 70_000);
    s.scan().await;
    s.rename("Alein (1979)/Alein (1979) - cd1.avi", "Alien (1979)/Alien (1979) - cd1.avi");
    s.scan().await;
    s.file("Alien (1979)/Alien (1979) - cd2.avi", 80_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Alien (1979): 1/1"]);
    assert_eq!(s.parts("Alien").await, [2]);
}

#[tokio::test]
async fn releases_on_dvd5_and_dvd9_are_two_copies() {
    let s = setup().await;
    s.file("Movie (2010)/Movie (2010) DVD5.mkv", 70_000);
    s.scan().await;
    s.file("Movie (2010)/Movie (2010) DVD9.mkv", 80_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Movie (2010): 2/2"]);
}

#[tokio::test]
async fn a_stack_with_a_gap_doesnt_play() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd3.avi", 90_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/0"]);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/1"]);
}

#[tokio::test]
async fn a_disc_renumbered_takes_its_new_place() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 80_000);
    s.scan().await;
    s.rename("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", "Kill Bill (2003)/Kill Bill (2003) - cd2.avi");
    s.scan().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill (2003): 1/1"]);
    assert_eq!(
        s.copies("Kill Bill").await[0].1,
        ["Kill Bill (2003)/Kill Bill (2003) - cd1.avi", "Kill Bill (2003)/Kill Bill (2003) - cd2.avi"]
    );
}

#[tokio::test]
async fn a_disc_added_as_its_stack_is_renamed_joins_it() {
    let s = setup().await;
    s.file("Haet (2003)/Haet (2003) - cd1.avi", 70_000);
    s.file("Haet (2003)/Haet (2003) - cd2.avi", 80_000);
    s.scan().await;
    for n in 1..=2 {
        s.rename(&format!("Haet (2003)/Haet (2003) - cd{n}.avi"), &format!("Heat (2003)/Heat (2003) - cd{n}.avi"));
    }
    s.file("Heat (2003)/Heat (2003) - cd3.avi", 90_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
    assert_eq!(s.parts("Heat").await, [3]);
}

#[tokio::test]
async fn a_disc_renamed_into_a_matched_stack_leaves_no_work_behind() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.avi", 70_000);
    s.file("Heat (1995)/Heat (1995) - cd2.avi", 80_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET origin = 'matched'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.rename("Heat (1995)/Heat (1995) - cd2.avi", "Heat (1995)/Heat (1995) - cd2.mkv");
    s.scan().await;
    assert_eq!(s.parts("Heat").await, [2], "it rejoined its stack");
    let stray: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM works w WHERE w.copies_gone IS NULL
         AND NOT EXISTS (SELECT 1 FROM copies c WHERE c.work_id = w.id)",
    )
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert_eq!(stray, 0, "a work made for it is marked for removing");
}

#[tokio::test]
async fn a_disc_renamed_without_a_number_keeps_its_place() {
    let s = setup().await;
    s.file("Heat (2003)/Heat (2003) - cd1.avi", 70_000);
    s.file("Heat (2003)/Heat (2003) - cd2.avi", 80_000);
    s.scan().await;
    s.rename("Heat (2003)/Heat (2003) - cd1.avi", "Heat (2003)/Heat (2003).avi");
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
}

#[tokio::test]
async fn two_discs_one_missing_move_whole() {
    let s = setup().await;
    s.file("Haet (2003)/Haet (2003) - cd1.avi", 70_000);
    s.file("Haet (2003)/Haet (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Haet (2003)/Haet (2003) - cd2.avi")).unwrap();
    s.scan().await;
    s.rename("Haet (2003)/Haet (2003) - cd1.avi", "Heat (2003)/Heat (2003) - cd1.avi");
    s.scan().await;
    // Hidden while its disc is missing.
    assert!(s.works().await.is_empty());
    assert_eq!(s.parts("Heat").await, [2]);
}

#[tokio::test]
async fn a_disc_back_where_it_was_stays_as_the_rest_move() {
    let s = setup().await;
    for n in 1..=3 {
        s.file(&format!("Haet (2003)/Haet (2003) - cd{n}.avi"), 70_000 + n);
    }
    s.scan().await;
    let aside = s.media.path().parent().unwrap().join(format!("cd3-{}", std::process::id()));
    std::fs::rename(s.media.path().join("Haet (2003)/Haet (2003) - cd3.avi"), &aside).unwrap();
    s.scan().await;
    std::fs::rename(&aside, s.media.path().join("Haet (2003)/Haet (2003) - cd3.avi")).unwrap();
    for n in 1..=2 {
        s.rename(&format!("Haet (2003)/Haet (2003) - cd{n}.avi"), &format!("Heat (2003)/Heat (2003) - cd{n}.avi"));
    }
    s.scan().await;
    assert_eq!(s.parts("Heat").await, [2]);
    assert_eq!(s.copies("Haet").await, [(None, vec!["Haet (2003)/Haet (2003) - cd3.avi".to_owned()])]);
}

#[tokio::test]
async fn a_stack_renamed_with_its_discs_renumbered_plays_in_its_new_order() {
    let s = setup().await;
    s.file("Haet (2003)/Haet (2003) - cd1.avi", 70_000);
    s.file("Haet (2003)/Haet (2003) - cd2.avi", 80_000);
    s.scan().await;
    s.rename("Haet (2003)/Haet (2003) - cd1.avi", "Heat (2003)/Heat (2003) - cd2.avi");
    s.rename("Haet (2003)/Haet (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd1.avi");
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
    assert_eq!(s.copies("Heat").await[0].1, ["Heat (2003)/Heat (2003) - cd1.avi", "Heat (2003)/Heat (2003) - cd2.avi"]);
}

#[tokio::test]
async fn a_stack_renamed_with_a_disc_left_unnumbered_keeps_its_order() {
    let s = setup().await;
    s.file("Haet (2003)/Haet (2003) - cd1.avi", 70_000);
    s.file("Haet (2003)/Haet (2003) - cd2.avi", 80_000);
    s.scan().await;
    s.rename("Haet (2003)/Haet (2003) - cd1.avi", "Heat (2003)/Heat (2003).avi");
    s.rename("Haet (2003)/Haet (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd2.avi");
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (2003): 1/1"], "the unnumbered disc keeps its place");
    assert_eq!(s.copies("Heat").await[0].1, ["Heat (2003)/Heat (2003).avi", "Heat (2003)/Heat (2003) - cd2.avi"]);
}

#[tokio::test]
async fn discs_renumbered_in_place_play_in_their_new_order() {
    for by_owner in [false, true] {
        let s = setup().await;
        s.file("Heat (2003)/Heat (2003) - cd1.avi", 70_000);
        s.file("Heat (2003)/Heat (2003) - cd2.avi", 80_000);
        s.scan().await;
        if by_owner {
            let mut tx = s.db.write().await.unwrap();
            sqlx::query("UPDATE copies SET work_by_owner = 1").execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        }
        s.rename("Heat (2003)/Heat (2003) - cd1.avi", "Heat (2003)/Heat (2003) - cd2.mkv");
        s.rename("Heat (2003)/Heat (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd1.mkv");
        assert_eq!(s.scan().await.moved, 2);
        // The files swapped names: 80 000 bytes is now disc 1.
        let sizes: Vec<i64> =
            sqlx::query_scalar("SELECT f.size FROM copy_parts p JOIN files f ON f.id = p.file_id ORDER BY p.position")
                .fetch_all(s.db.read())
                .await
                .unwrap();
        assert_eq!(sizes, [80_000, 70_000], "by_owner: {by_owner}");
        assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
    }
}

#[tokio::test]
async fn a_disc_renumbered_onto_a_missing_ones_place_takes_it() {
    let s = setup().await;
    for n in 1..=3 {
        s.file(&format!("Heat (2003)/Heat (2003) - cd{n}.avi"), 70_000 + n);
    }
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Heat (2003)/Heat (2003) - cd3.avi")).unwrap();
    s.scan().await;
    s.rename("Heat (2003)/Heat (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd3.mkv");
    let scanned = s.scan().await;
    assert_eq!((scanned.moved, scanned.missing), (1, 0), "{scanned:?}");
    let parts: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT p.position, f.size FROM copy_parts p JOIN files f ON f.id = p.file_id ORDER BY p.position",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(parts, [(1, 70_001), (3, 70_002)], "the missing disc 3 went");
    assert_eq!(s.works().await, ["Heat (2003): 1/0"], "disc 2 is gone");
}

#[tokio::test]
async fn the_last_disc_there_renamed_to_another_film_leaves_its_stack() {
    let s = setup().await;
    s.file("Movies/Alien (1979) - cd1.avi", 70_000);
    s.file("Movies/Alien (1979) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Movies/Alien (1979) - cd1.avi")).unwrap();
    s.scan().await;
    s.rename("Movies/Alien (1979) - cd2.avi", "Movies/Aliens (1986).avi");
    s.scan().await;
    // Alien's copy, of a missing disc, is hidden.
    assert_eq!(s.works().await, ["Aliens (1986): 1/1"]);
    assert_eq!(s.copies("Aliens").await, [(None, vec!["Movies/Aliens (1986).avi".to_owned()])]);
    assert_eq!(s.copies("Alien").await, [(None, vec!["Movies/Alien (1979) - cd1.avi".to_owned()])]);
}

#[tokio::test]
async fn a_second_release_beside_a_stack_is_a_stack_of_its_own() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.avi", 70_000);
    s.file("Heat (1995)/Heat (1995) - cd2.avi", 80_000);
    s.scan().await;
    s.file("Heat (1995)/Heat (1995) - cd1.mkv", 71_000);
    s.file("Heat (1995)/Heat (1995) - cd2.mkv", 81_000);
    s.scan().await;
    assert_eq!(s.parts("Heat").await, [2, 2]);
    assert_eq!(s.works().await, ["Heat (1995): 2/2"]);
}

#[tokio::test]
async fn a_name_given_an_id_gives_its_work_the_id() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.rename("Heat (1995)/Heat (1995).mkv", "Heat (1995)/Heat (1995) {tmdb-949}.mkv");
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
    assert_eq!(s.ids("Heat").await, [("tmdb".to_owned(), "949".to_owned())]);
}

#[tokio::test]
async fn a_matched_stack_written_again_keeps_its_work() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET origin = 'provider', title = 'Kill Bill: Vol. 1'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    for n in [1, 2] {
        std::fs::remove_file(s.media.path().join(format!("Kill Bill (2003)/Kill Bill (2003) - cd{n}.avi"))).unwrap();
    }
    s.scan().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.mkv", 71_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.mkv", 81_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Kill Bill: Vol. 1 (2003): 1/1"]);
}

#[tokio::test]
async fn a_missing_disc_stays_when_no_file_takes_its_place() {
    let s = setup().await;
    s.file("Heat (2003)/Heat (2003) - cd1.avi", 70_000);
    s.file("Heat (2003)/Heat (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Heat (2003)/Heat (2003) - cd2.avi")).unwrap();
    s.scan().await;
    s.rename("Heat (2003)/Heat (2003) - cd1.avi", "Heat (2003)/Other (2000).avi");
    s.file("Heat (2003)/Heat (2003) - cd1.mkv", 71_000);
    s.scan().await;
    // Heat's copy is hidden while disc 2 is missing.
    assert_eq!(s.works().await, ["Other (2000): 1/1"]);
    assert_eq!(s.parts("Heat").await, [2], "disc 2 is still missing");
}

#[tokio::test]
async fn a_disc_without_a_number_keeps_its_place_while_its_stack_comes_and_goes() {
    let s = setup().await;
    s.file("Heat (2003)/Heat (2003) - cd1.avi", 70_000);
    s.file("Heat (2003)/Heat (2003) - cd2.avi", 80_000);
    s.scan().await;
    s.rename("Heat (2003)/Heat (2003) - cd1.avi", "Heat (2003)/Heat (2003).avi");
    s.scan().await;
    s.rename("Heat (2003)/Heat (2003) - cd2.avi", "Aside/Heat (2003) - cd2.avi");
    s.file("Heat (2003)/Heat (2003).mkv", 90_000);
    s.scan().await;
    s.rename("Aside/Heat (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd2.avi");
    s.scan().await;
    let mut parts = s.copies("Heat").await;
    parts.sort();
    assert_eq!(
        parts,
        [
            (None, vec!["Heat (2003)/Heat (2003).avi".to_owned(), "Heat (2003)/Heat (2003) - cd2.avi".to_owned()]),
            (None, vec!["Heat (2003)/Heat (2003).mkv".to_owned()]),
        ]
    );
    assert_eq!(s.works().await, ["Heat (2003): 2/2"]);
}

#[tokio::test]
async fn a_second_release_coming_a_disc_at_a_time_comes_together() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.avi", 70_000);
    s.file("Heat (1995)/Heat (1995) - cd2.avi", 80_000);
    s.scan().await;
    s.file("Heat (1995)/Heat (1995) - cd1.mkv", 71_000);
    s.scan().await;
    s.file("Heat (1995)/Heat (1995) - cd2.mkv", 81_000);
    s.scan().await;
    assert_eq!(s.parts("Heat").await, [2, 2]);
    assert_eq!(s.works().await, ["Heat (1995): 2/2"]);
}

#[tokio::test]
async fn a_stack_renamed_in_place_keeps_its_copy_beside_an_old_release() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.avi", 70_000);
    s.file("Heat (1995)/Heat (1995) - cd2.avi", 80_000);
    s.scan().await;
    for n in [1, 2] {
        std::fs::remove_file(s.media.path().join(format!("Heat (1995)/Heat (1995) - cd{n}.avi"))).unwrap();
    }
    s.file("Heat (1995)/Heat (1995) - cd1.mkv", 71_000);
    s.file("Heat (1995)/Heat (1995) - cd2.mkv", 81_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET edition = 'Mine'").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE works SET origin = 'provider', title = 'Heat!'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    // An older copy of only missing discs beside it.
    s.file("Heat (1995)/Heat (1995) - cd1.avi", 60_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995) - cd1.avi")).unwrap();
    s.scan().await;
    for n in [1, 2] {
        s.rename(&format!("Heat (1995)/Heat (1995) - cd{n}.mkv"), &format!("Heat (1995)/Heat (1995) - part{n}.mkv"));
    }
    assert_eq!(s.scan().await.moved, 2);
    let parts: Vec<String> = sqlx::query_scalar(
        "SELECT f.path FROM copy_parts p JOIN files f ON f.id = p.file_id
         WHERE f.missing_since IS NULL ORDER BY p.position",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(parts, ["Heat (1995)/Heat (1995) - part1.mkv", "Heat (1995)/Heat (1995) - part2.mkv"]);
    assert_eq!(
        s.works().await,
        ["Heat! (1995): 1/1"],
        "its own copy and work; the old copy, of a missing disc, hidden"
    );
    assert_eq!(s.parts("Heat").await, [1], "the old copy, kept beside it");
}

#[tokio::test]
async fn discs_swapped_through_another_name_play_in_their_new_order() {
    let s = setup().await;
    s.file("Heat (2003)/Heat (2003) - cd1.avi", 70_000);
    s.file("Heat (2003)/Heat (2003) - cd2.avi", 80_000);
    s.scan().await;
    s.rename("Heat (2003)/Heat (2003) - cd1.avi", "Heat (2003)/swap.avi");
    s.rename("Heat (2003)/Heat (2003) - cd2.avi", "Heat (2003)/Heat (2003) - cd1.avi");
    s.rename("Heat (2003)/swap.avi", "Heat (2003)/Heat (2003) - cd2.avi");
    s.scan().await;
    let sizes: Vec<i64> =
        sqlx::query_scalar("SELECT f.size FROM copy_parts p JOIN files f ON f.id = p.file_id ORDER BY p.position")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(sizes, [80_000, 70_000]);
    assert_eq!(s.works().await, ["Heat (2003): 1/1"]);
}

#[tokio::test]
async fn a_second_release_doesnt_fill_a_gap_in_the_first() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.mkv", 70_000);
    s.file("Heat (1995)/Heat (1995) - cd2.mkv", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995) - cd2.mkv")).unwrap();
    s.scan().await;
    s.file("Heat (1995)/Heat (1995) - disc1.mkv", 71_000);
    s.file("Heat (1995)/Heat (1995) - disc2.mkv", 81_000);
    s.scan().await;
    let mut copies = s.copies("Heat").await;
    copies.sort();
    assert_eq!(
        copies,
        [
            (
                None,
                vec!["Heat (1995)/Heat (1995) - cd1.mkv".to_owned(), "Heat (1995)/Heat (1995) - cd2.mkv".to_owned()]
            ),
            (
                None,
                vec![
                    "Heat (1995)/Heat (1995) - disc1.mkv".to_owned(),
                    "Heat (1995)/Heat (1995) - disc2.mkv".to_owned()
                ]
            ),
        ]
    );
    // The first, missing a disc, is hidden.
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
}

#[tokio::test]
async fn a_file_written_again_into_a_matched_copy_makes_no_work() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) {tmdb-949}.mkv", 70_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET origin = 'provider', title = 'Heat!'").execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM work_ids").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995) {tmdb-949}.mkv")).unwrap();
    s.scan().await;
    s.file("Heat (1995)/Heat (1995) {tmdb-949}.avi", 71_000);
    s.scan().await;
    let works: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(works, 1, "no stray work");
    assert_eq!(s.works().await, ["Heat! (1995): 1/1"]);
}

#[tokio::test]
async fn discs_renamed_within_their_stack_keep_it_as_others_leave() {
    let s = setup().await;
    for n in 1..=4 {
        s.file(&format!("Heat (1995)/Heat (1995) - cd{n}.avi"), 70_000 + n);
    }
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET edition = 'Mine', edition_by_owner = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.rename("Heat (1995)/Heat (1995) - cd1.avi", "Heat (1995)/Heat (1995) - part1.avi");
    s.rename("Heat (1995)/Heat (1995) - cd2.avi", "Heat (1995)/Heat (1995) - part2.avi");
    s.rename("Heat (1995)/Heat (1995) - cd3.avi", "Alien (1979)/Alien (1979) - cd1.avi");
    s.rename("Heat (1995)/Heat (1995) - cd4.avi", "Alien (1979)/Alien (1979) - cd2.avi");
    assert_eq!(s.scan().await.moved, 4);
    assert_eq!(s.copies("Heat").await[0].0.as_deref(), Some("Mine"), "the copy the edition was set on");
    assert_eq!(s.works().await, ["Alien (1979): 1/1", "Heat (1995): 1/1"]);
}

impl Setup {
    /// Writes `text` at `path`, made at `made`.
    pub(crate) fn text(&self, path: &str, text: &str, made: u64) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, text).unwrap();
        set_made(&full, made);
    }

    /// The work titled `title`: its summary, `field_sources`, content
    /// rating and country, and whether providers may refresh it.
    async fn work_fields(&self, title: &str) -> (Option<String>, String, Option<String>, Option<String>, bool) {
        sqlx::query_as(
            "SELECT summary, field_sources, content_rating, rating_country, refresh_locked FROM works WHERE title = ?1",
        )
        .bind(title)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    async fn genres(&self, title: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT t.value FROM work_tags t JOIN works w ON w.id = t.work_id
             WHERE w.title = ?1 AND t.kind = 'genre' ORDER BY t.position",
        )
        .bind(title)
        .fetch_all(self.db.read())
        .await
        .unwrap()
    }
}

const HEAT_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?>
<movie>
    <title>Heat</title>
    <originaltitle>Heat</originaltitle>
    <year>1995</year>
    <plot>A group of professional bank robbers start to feel the heat.</plot>
    <mpaa>US:R / GB:18</mpaa>
    <genre>Crime</genre>
    <genre>Drama</genre>
    <edition>Director's Definitive Edition</edition>
    <uniqueid type="tmdb" default="true">949</uniqueid>
    <uniqueid type="imdb">tt0113277</uniqueid>
</movie>"#;

#[tokio::test]
async fn an_nfo_names_its_movie_and_gives_its_fields() {
    let s = setup().await;
    s.file("Downloads/heat.1080p.mkv", 300_000);
    s.text("Downloads/heat.1080p.nfo", HEAT_NFO, OLD);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.nfos), (1, 1), "{scanned:?}");
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
    assert_eq!(
        s.ids("Heat").await,
        [("imdb".to_owned(), "tt0113277".to_owned()), ("tmdb".to_owned(), "949".to_owned())]
    );
    assert_eq!(
        s.copies("Heat").await,
        [(Some("Director's Definitive Edition".to_owned()), vec!["Downloads/heat.1080p.mkv".to_owned()])]
    );
    let (summary, sources, rating, country, locked) = s.work_fields("Heat").await;
    assert_eq!(summary.as_deref(), Some("A group of professional bank robbers start to feel the heat."));
    assert_eq!((rating.as_deref(), country.as_deref(), locked), (Some("R"), Some("US"), false));
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    for field in ["title", "year", "summary", "content_rating", "genres"] {
        assert_eq!(sources[field], "local", "{field}");
    }
    assert_eq!(s.genres("Heat").await, ["Crime", "Drama"]);
    assert_eq!(s.scan().await, Scanned::default(), "an NFO that didn't change isn't read again");
}

/// Some tools write `<episodedetails>` beside every video they save: beside
/// a movie it's the movie's, its fields and lock, but not its ids.
const SAVED_VIDEO_NFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<episodedetails>
  <title>A Talk on Rivers</title>
  <premiered>2024-05-13</premiered>
  <plot>Saved from the web.</plot>
  <uniqueid type="tmdb">62085</uniqueid>
  <season>1</season>
  <episode>2</episode>
  <lockdata>true</lockdata>
</episodedetails>"#;

#[tokio::test]
async fn a_movies_nfo_written_as_an_episodes_names_it_without_its_ids() {
    let s = setup().await;
    s.file("Videos/talk-0042.mkv", 300_000);
    s.text("Videos/talk-0042.nfo", SAVED_VIDEO_NFO, OLD);
    // And a movie whose NFO says something.
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.nfos), (2, 2), "{scanned:?}");
    assert_eq!(s.works().await, ["Heat (1995): 1/1", "A Talk on Rivers (2024): 1/1"]);
    assert!(s.ids("A Talk on Rivers").await.is_empty(), "an episode's ids aren't the movie's");
    let (summary, _, _, _, locked) = s.work_fields("A Talk on Rivers").await;
    assert_eq!((summary.as_deref(), locked), (Some("Saved from the web."), true));
}

/// An NFO that gave nothing, read again and still saying nothing, or one
/// that says nothing coming beside a file that had none, takes nothing
/// back: what another copy's NFO gave stays while that copy is away.
#[tokio::test]
async fn an_nfo_that_gave_nothing_takes_nothing_back() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", &HEAT_NFO.replace("</movie>", "<lockdata>true</lockdata></movie>"), OLD);
    s.file("Elsewhere/Heat (1995).mkv", 300_000);
    s.text("Elsewhere/Heat (1995).nfo", "not an NFO", OLD);
    s.file("Third/Heat (1995).mkv", 300_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 3/3"]);
    let files = s.catalog.location_files(s.location).await.unwrap();
    let elsewhere = files.iter().find(|f| f.path == "Elsewhere/Heat (1995).mkv").unwrap();
    // The copy whose NFO gave the fields is away.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE files SET missing_since = 1 WHERE path = 'Heat (1995)/Heat (1995).mkv'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let name_of = |_: &str, _: &str| catalog::Named { title: "Heat".into(), year: Some(1995) };
    let nfo = elsewhere.nfo.clone().unwrap();
    assert!(!nfo.said);
    s.catalog.set_nfo(elsewhere.id, Some(&nfo), None, &name_of, &mut catalog::Moves::default()).await.unwrap();
    let kept = (Some("A group of professional bank robbers start to feel the heat.".to_owned()), true);
    let (summary, _, _, _, locked) = s.work_fields("Heat").await;
    assert_eq!((summary, locked), kept);
    // A file with no NFO gains one that says nothing.
    let third = files.iter().find(|f| f.path == "Third/Heat (1995).mkv").unwrap();
    assert!(third.nfo.is_none());
    let junk = catalog::NfoSidecar { path: "Third/Heat (1995).nfo".into(), size: 10, ..catalog::NfoSidecar::default() };
    s.catalog.set_nfo(third.id, Some(&junk), None, &name_of, &mut catalog::Moves::default()).await.unwrap();
    let (summary, _, _, _, locked) = s.work_fields("Heat").await;
    assert_eq!((summary, locked), kept);
}

/// Saved videos often share a title and year: an episode's entry names
/// each, but they stay apart, grouped by their files' names.
#[tokio::test]
async fn saved_videos_of_one_title_stay_apart() {
    let s = setup().await;
    for name in ["upd-0101", "upd-0315"] {
        s.file(&format!("Videos/{name}.mkv"), 300_000);
        s.text(&format!("Videos/{name}.nfo"), SAVED_VIDEO_NFO, OLD);
    }
    assert_eq!(s.scan().await.added, 2);
    assert_eq!(s.works().await, ["A Talk on Rivers (2024): 1/1", "A Talk on Rivers (2024): 1/1"]);
}

#[tokio::test]
async fn a_changed_nfo_is_read_again_and_a_gone_one_leaves_its_fields_to_providers() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;

    s.text("Heat (1995)/Heat (1995).nfo", &HEAT_NFO.replace("start to feel", "feel"), OLD + 100);
    assert_eq!(s.scan().await.nfos, 1);
    let (summary, ..) = s.work_fields("Heat").await;
    assert_eq!(summary.as_deref(), Some("A group of professional bank robbers feel the heat."));

    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).nfo")).unwrap();
    assert_eq!(s.scan().await.nfos, 1);
    let (summary, sources, ..) = s.work_fields("Heat").await;
    assert_eq!(summary, None, "no provider would write a work not yet identified");
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert_eq!(sources["title"], "generated", "a work not yet identified keeps its name's title");
    assert!(sources.get("summary").is_none(), "{sources}");
    // The edition was the NFO's: the copy has the name's again.
    assert_eq!(s.copies("Heat").await, [(None, vec!["Heat (1995)/Heat (1995).mkv".to_owned()])]);
}

/// What the scan that just ended said at its end.
fn ended(changes: &mut tokio::sync::mpsc::UnboundedReceiver<scan::ScanChange>) -> scan::ScanChange {
    let mut last = None;
    while let Ok(change) = changes.try_recv() {
        last = Some(change);
    }
    last.filter(|c| !c.running).unwrap()
}

#[tokio::test]
async fn a_scan_says_once_it_has_written_what_nfos_say() {
    let s = setup().await;
    let mut written = s.scanner.nfos_written();
    let mut changes = s.scanner.changes();
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    assert!(written.try_recv().is_err(), "no NFO, nothing to say");
    assert!(!ended(&mut changes).nfos_told);

    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    assert_eq!(s.scan().await.nfos, 1);
    assert_eq!(written.try_recv().unwrap(), scan::NfosWritten { library: s.library, location: s.location });
    assert!(written.try_recv().is_err(), "once a scan");
    assert!(ended(&mut changes).nfos_told, "its end says the NFOs were told already");

    s.scan().await;
    assert!(written.try_recv().is_err(), "an NFO that didn't change isn't written again");
    assert!(!ended(&mut changes).nfos_told, "nor is it said at the end of the next scan");
}

#[tokio::test]
async fn a_gone_nfo_leaves_an_owners_own_work_its_names_title() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;
    // Made the owner's own (Needs a match): no provider writes it.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET origin = 'owners_own'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).nfo")).unwrap();
    assert_eq!(s.scan().await.nfos, 1);
    let (summary, sources, ..) = s.work_fields("Heat").await;
    assert_eq!(summary, None, "no provider would write it");
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert_eq!(sources["title"], "generated");
}

#[tokio::test]
async fn the_owners_fields_stay() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET summary = 'Mine.', field_sources = json_set(field_sources, '$.summary', 'owner')")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.text("Heat (1995)/movie.nfo", HEAT_NFO, OLD);
    assert_eq!(s.scan().await.nfos, 1);
    let (summary, sources, ..) = s.work_fields("Heat").await;
    assert_eq!(summary.as_deref(), Some("Mine."));
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert_eq!((sources["summary"].as_str(), sources["genres"].as_str()), (Some("owner"), Some("local")));
}

#[tokio::test]
async fn an_nfo_that_comes_later_joins_its_copy_to_the_work_with_its_id() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Odd/Odd.mkv", 200_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 1/1", "Odd: 1/1"]);

    s.text("Odd/Odd.nfo", "https://www.themoviedb.org/movie/949-heat", OLD);
    assert_eq!(s.scan().await.nfos, 1);
    assert_eq!(s.works().await, ["Heat (1995): 2/2"], "merged into the work with the id");
}

#[tokio::test]
async fn discs_share_their_stacks_nfo() {
    let s = setup().await;
    s.file("Kill Bill/Kill Bill - cd1.avi", 70_000);
    s.file("Kill Bill/Kill Bill - cd2.avi", 80_000);
    s.text(
        "Kill Bill/Kill Bill.nfo",
        "<movie><title>Kill Bill: Vol. 1</title><year>2003</year><uniqueid type=\"tmdb\">24</uniqueid></movie>",
        OLD,
    );
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.nfos), (2, 2), "{scanned:?}");
    assert_eq!(s.works().await, ["Kill Bill: Vol. 1 (2003): 1/1"]);
    assert_eq!(s.copies("Kill Bill: Vol. 1").await[0].1.len(), 2);
}

/// A capital sigma in lower case is `ς` at a word's end and `σ` elsewhere,
/// and `.nfo` after it makes it no longer the end.
#[tokio::test]
async fn discs_named_in_greek_share_their_stacks_nfo_and_poster() {
    for (first, second) in [("ΟΔΥΣΣΕΥΣ", "ΟΔΥΣΣΕΥΣ"), ("Οδυσσευς", "ΟΔΥΣΣΕΥΣ")] {
        let s = setup().await;
        s.file(&format!("Films/{first} - cd1.avi"), 70_000);
        s.file(&format!("Films/{second} - cd2.avi"), 80_000);
        s.text("Films/ΟΔΥΣΣΕΥΣ.nfo", "<movie><title>Ulysses</title><year>1954</year></movie>", OLD);
        s.picture("Films/ΟΔΥΣΣΕΥΣ-poster.jpg", &png(1000, 1500));
        let scanned = s.scan().await;
        assert_eq!((scanned.added, scanned.nfos, scanned.artwork), (2, 2, 2), "{first}, {second}: {scanned:?}");
        assert_eq!(s.works().await, ["Ulysses (1954): 1/1"], "{first}, {second}");
        assert_eq!(s.copies("Ulysses").await[0].1.len(), 2, "{first}, {second}");
        assert_eq!(s.artwork("Ulysses").await, ["poster local 1000x1500*"], "{first}, {second}");
    }
}

#[tokio::test]
async fn nfos_too_big_or_being_written_are_not_read_yet() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    let big = HEAT_NFO.replace("<plot>", &format!("<plot>{}", "x".repeat(2 << 20)));
    s.text("Heat (1995)/Heat (1995).nfo", &big, OLD);
    s.scan().await;
    assert!(s.ids("Heat").await.is_empty(), "too big to read");

    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, NOW - 5);
    let scanned = s.scan().await;
    assert_eq!((scanned.nfos, scanned.settling), (0, 1), "{scanned:?}");
    s.clock.advance(Duration::from_secs(120));
    assert_eq!(s.scan().await.nfos, 1);
    assert_eq!(s.ids("Heat").await.len(), 2);
}

#[tokio::test]
async fn jellyfins_lockdata_stops_refreshes() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", &HEAT_NFO.replace("</movie>", "<lockdata>true</lockdata></movie>"), OLD);
    s.scan().await;
    assert!(s.work_fields("Heat").await.4);
}

#[tokio::test]
async fn a_copy_whose_nfo_names_another_movie_leaves_for_it() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Heat (1995) {tmdb-949}/Heat.4k.mkv", 200_000);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 2/2"]);

    s.text(
        "Heat (1995) {tmdb-949}/Heat.4k.nfo",
        "<movie><title>Heat</title><year>1986</year><uniqueid type=\"tmdb\">31672</uniqueid></movie>",
        OLD,
    );
    assert_eq!(s.scan().await.nfos, 1);
    let mut works = s.works().await;
    works.sort();
    assert_eq!(works, ["Heat (1986): 1/1", "Heat (1995): 1/1"]);
}

/// A folder that can't be read until this goes, however the test ends. Unix
/// only: Windows has no permission bits that stop a folder being read.
#[cfg(unix)]
pub(crate) struct Unreadable(std::path::PathBuf);

#[cfg(unix)]
impl Unreadable {
    pub(crate) fn make(folder: &std::path::Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000)).unwrap();
        Self(folder.to_owned())
    }
}

#[cfg(unix)]
impl Drop for Unreadable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_that_cant_be_read_keeps_its_nfo() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Alien (1979)/Alien (1979).mkv", 200_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;
    let folder = s.media.path().join("Heat (1995)");
    let readable = Unreadable::make(&folder);
    if std::fs::read_dir(&folder).is_ok() {
        return; // Run as root: nothing is unreadable.
    }
    let scanned = s.scan().await;
    drop(readable);
    assert_eq!((scanned.unreadable, scanned.nfos), (1, 0), "{scanned:?}");
    let (_, sources, ..) = s.work_fields("Heat").await;
    assert!(sources.contains("\"summary\":\"local\""), "{sources}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_scans_line_says_only_which_folders_it_cant_read_when_it_found_nothing_else() {
    let s = setup().await;
    let films = ["Alien (1979)", "Heat (1995)", "Ran (1985)"];
    for film in films {
        s.file(&format!("{film}/{film}.mkv"), 300_000);
    }
    s.scan().await;
    let unreadable = |film: &str| Unreadable::make(&s.media.path().join(film));
    let line = async || {
        s.scan_as_job(Vec::new()).await;
        let (failed, line): (i64, String) =
            sqlx::query_as("SELECT failed, summary FROM job_runs ORDER BY ended DESC, id DESC LIMIT 1")
                .fetch_one(s.db.read())
                .await
                .unwrap();
        // Whichever the walk met first is named.
        (failed, films.iter().fold(line, |line, film| line.replace(film, "one")))
    };
    let first = unreadable(films[0]);
    if std::fs::read_dir(s.media.path().join(films[0])).is_ok() {
        return; // Run as root: nothing is unreadable.
    }
    assert_eq!(line().await, (1, "Can't read one".to_owned()));
    let others = films[1..].iter().map(|film| unreadable(film)).collect::<Vec<_>>();
    assert_eq!(line().await, (2, "Can't read one and 1 other folder; 1 folder still unreadable".to_owned()));
    s.file("New (2000)/New (2000).mkv", 200_000);
    assert_eq!(line().await, (0, "Files: 1 added; 3 folders still unreadable".to_owned()));
    drop((first, others));
    s.scan().await;
    s.file("Newer (2001)/Newer (2001).mkv", 250_000);
    let _all = films.map(unreadable);
    assert_eq!(line().await, (3, "Files: 1 added; can't read one and 2 other folders".to_owned()));
}

#[tokio::test]
async fn movie_nfo_in_a_folder_of_several_movies_is_none_of_theirs() {
    let s = setup().await;
    s.file("Movies/Alien (1979).mkv", 300_000);
    s.file("Movies/Blade Runner (1982).mkv", 200_000);
    s.text("Movies/movie.nfo", HEAT_NFO, OLD);
    s.file("Heat (1995)/Heat (1995) 1080p.mkv", 100_000);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 90_000);
    s.text("Heat (1995)/movie.nfo", HEAT_NFO, OLD);
    assert_eq!(s.scan().await.nfos, 2, "both versions of one movie take its folder's");
    assert_eq!(s.works().await, ["Alien (1979): 1/1", "Blade Runner (1982): 1/1", "Heat (1995): 2/2"]);
}

#[tokio::test]
async fn a_release_notes_nfo_doesnt_keep_another_copys_fields() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 200_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.text("Heat (1995)/Heat (1995) 2160p.nfo", "Ripped by someone. Enjoy!", OLD);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).nfo")).unwrap();
    s.scan().await;
    let (_, sources, ..) = s.work_fields("Heat").await;
    assert!(!sources.contains("local"), "{sources}");
}

#[tokio::test]
async fn a_link_naming_another_movie_moves_a_known_copy() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Heat (1995) {tmdb-949}/Heat.4k.mkv", 200_000);
    s.scan().await;
    s.text("Heat (1995) {tmdb-949}/Heat.4k.nfo", "https://www.themoviedb.org/movie/31672", OLD);
    assert_eq!(s.scan().await.nfos, 1);
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT value FROM work_ids ORDER BY value").fetch_all(s.db.read()).await.unwrap();
    assert_eq!(ids, ["31672", "949"]);
    assert_eq!(s.works().await.len(), 2, "{:?}", s.works().await);
}

#[tokio::test]
async fn another_movies_nfo_writes_nothing_on_a_work_the_owner_chose() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET work_by_owner = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.text(
        "Heat (1995) {tmdb-949}/Heat.nfo",
        "<movie><title>Heat</title><year>1986</year><plot>The 1986 one.</plot><uniqueid type=\"tmdb\">31672</uniqueid></movie>",
        OLD,
    );
    assert_eq!(s.scan().await.nfos, 1);
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
    assert_eq!(s.work_fields("Heat").await.0, None);
}

#[tokio::test]
async fn a_field_an_nfo_no_longer_gives_goes_back_to_providers() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;
    s.text(
        "Heat (1995)/Heat (1995).nfo",
        &HEAT_NFO.replace("<genre>Crime</genre>\n    <genre>Drama</genre>", ""),
        OLD + 100,
    );
    s.scan().await;
    let (_, sources, ..) = s.work_fields("Heat").await;
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert!(sources.get("genres").is_none(), "{sources}");
    assert_eq!(sources["summary"], "local");
    assert!(s.genres("Heat").await.is_empty(), "no provider will write a work not yet identified");
}

#[tokio::test]
async fn a_gone_nfo_gives_an_unidentified_work_its_names_title_again() {
    let s = setup().await;
    s.file("Odd (2001)/Odd (2001).mkv", 300_000);
    s.text("Odd (2001)/Odd (2001).nfo", HEAT_NFO, OLD);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
    std::fs::remove_file(s.media.path().join("Odd (2001)/Odd (2001).nfo")).unwrap();
    s.scan().await;
    assert_eq!(s.works().await, ["Odd (2001): 1/1"]);
}

#[tokio::test]
async fn works_whose_ids_disagree_arent_merged_by_an_nfo() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Other {tmdb-500}/Other.mkv", 200_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO work_ids (provider, kind, value, work_id)
         SELECT 'imdb', 'movie', 'tt0113277', id FROM works WHERE title = 'Heat'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.text("Other {tmdb-500}/Other.nfo", "<movie><uniqueid type=\"imdb\">tt0113277</uniqueid></movie>", OLD);
    s.scan().await;
    let ids: Vec<(String, String)> = s.ids("Heat").await;
    assert_eq!(ids.iter().filter(|(p, _)| p == "tmdb").count(), 1, "{ids:?}");
}

#[tokio::test]
async fn one_nfo_doesnt_take_what_anothers_gives() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 200_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;
    s.text("Heat (1995)/Heat (1995) 2160p.nfo", "<movie><plot>Only a plot.</plot></movie>", OLD);
    s.scan().await;
    let (_, sources, ..) = s.work_fields("Heat").await;
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert_eq!((sources["genres"].as_str(), sources["title"].as_str()), (Some("local"), Some("local")));
    assert_eq!(s.genres("Heat").await, ["Crime", "Drama"]);
}

#[tokio::test]
async fn a_missing_copys_nfo_keeps_what_it_gives_when_anothers_goes() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 200_000);
    s.text("Heat (1995)/Heat (1995) 2160p.nfo", "<movie><plot>Only a plot.</plot></movie>", OLD);
    s.scan().await;
    // The first copy's file is missing (its drive offline), its NFO kept.
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).mkv")).unwrap();
    assert_eq!(s.scan().await.missing, 1);
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995) 2160p.nfo")).unwrap();
    s.scan().await;
    let (summary, sources, ..) = s.work_fields("Heat").await;
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert_eq!(sources["summary"], "local", "the missing copy's NFO still gives it: {sources}");
    assert!(summary.is_some());
    assert_eq!(s.genres("Heat").await, ["Crime", "Drama"]);

    // Gone for good: what its NFO gave goes with it.
    s.clock.advance(Duration::from_secs(24 * 60 * 60));
    assert_eq!(s.scan().await.removed, 1);
    let (_, sources, ..) = s.work_fields("Heat").await;
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert!(sources.get("summary").is_none(), "{sources}");
}

/// A lock is kept while any copy's NFO says so, even one that gives no
/// fields: only links to the movie.
#[tokio::test]
async fn a_link_only_nfos_lock_keeps_the_work_locked_when_anothers_nfo_goes() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", &HEAT_NFO.replace("</movie>", "<lockdata>true</lockdata></movie>"), OLD);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 200_000);
    s.text("Heat (1995)/Heat (1995) 2160p.nfo", "https://www.themoviedb.org/movie/949", OLD);
    s.scan().await;
    assert!(s.work_fields("Heat").await.4);
    // Read as a link that locks: no reader gives one yet, but what's kept
    // of an NFO can say so.
    let files = s.catalog.location_files(s.location).await.unwrap();
    let file = files.into_iter().find(|f| f.path == "Heat (1995)/Heat (1995) 2160p.mkv").unwrap();
    let link = catalog::NfoSidecar { locked: true, ..file.nfo.clone().unwrap() };
    assert!(!link.said, "{link:?}");
    let name_of = |_: &str, _: &str| catalog::Named { title: "Heat".into(), year: Some(1995) };
    s.catalog.set_nfo(file.id, Some(&link), None, &name_of, &mut catalog::Moves::default()).await.unwrap();

    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).nfo")).unwrap();
    s.scan().await;
    assert!(s.work_fields("Heat").await.4, "the other copy's NFO still locks it");
}

#[tokio::test]
async fn an_nfo_of_a_movie_another_work_has_writes_nothing_on_the_owners_choice() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Thief (1981) {imdb-tt0083190}/Thief.mkv", 200_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET work_by_owner = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.text("Heat (1995) {tmdb-949}/Heat.nfo", "<movie><plot>Thief's.</plot><imdbid>tt0083190</imdbid></movie>", OLD);
    s.scan().await;
    assert_eq!(s.work_fields("Heat").await.0, None);
}

#[tokio::test]
async fn a_work_a_copy_leaves_takes_its_names_title_again() {
    let s = setup().await;
    s.file("Odd (2001) {tmdb-949}/Odd (2001).mkv", 300_000);
    s.file("Odd (2001) {tmdb-949}/Odd (2001) 2160p.mkv", 200_000);
    s.text("Odd (2001) {tmdb-949}/Odd (2001) 2160p.nfo", "<movie><title>Heat</title><year>1995</year></movie>", OLD);
    s.scan().await;
    assert_eq!(s.works().await, ["Heat (1995): 2/2"]);
    s.text(
        "Odd (2001) {tmdb-949}/Odd (2001) 2160p.nfo",
        "<movie><title>Heat</title><year>1986</year><uniqueid type=\"tmdb\">31672</uniqueid></movie>",
        OLD + 100,
    );
    s.scan().await;
    let mut works = s.works().await;
    works.sort();
    assert_eq!(works, ["Heat (1986): 1/1", "Odd (2001): 1/1"]);
}

#[tokio::test]
async fn a_field_one_nfo_stops_giving_goes_though_another_says_something_else() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 200_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.text("Heat (1995)/Heat (1995) 2160p.nfo", "<movie><plot>Only a plot.</plot></movie>", OLD);
    s.scan().await;
    s.text(
        "Heat (1995)/Heat (1995).nfo",
        &HEAT_NFO.replace("<genre>Crime</genre>\n    <genre>Drama</genre>", ""),
        OLD + 100,
    );
    s.scan().await;
    let (_, sources, ..) = s.work_fields("Heat").await;
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert!(sources.get("genres").is_none(), "{sources}");
    assert_eq!(sources["summary"], "local", "both give one");
}

#[tokio::test]
async fn a_field_dropped_as_the_nfo_locks_its_work_is_emptied() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET origin = 'provider'").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let locked = HEAT_NFO
        .replace("<genre>Crime</genre>\n    <genre>Drama</genre>", "")
        .replace("</movie>", "<lockdata>true</lockdata></movie>");
    s.text("Heat (1995)/Heat (1995).nfo", &locked, OLD + 100);
    s.scan().await;
    assert!(s.work_fields("Heat").await.4);
    assert!(s.genres("Heat").await.is_empty(), "no provider will write them");
}

#[tokio::test]
async fn an_nfo_its_copys_work_agrees_with_is_written_there() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Wrong {tmdb-123}/Wrong.mkv", 200_000);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO work_ids (provider, kind, value, work_id)
         SELECT 'imdb', 'movie', 'tt0113277', id FROM works WHERE title = 'Wrong'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.text("Heat (1995) {tmdb-949}/Heat.nfo", HEAT_NFO, OLD);
    s.scan().await;
    assert!(s.work_fields("Heat").await.0.is_some(), "its summary is written");
    let mut works = s.works().await;
    works.sort();
    assert_eq!(works, ["Heat (1995): 1/1", "Wrong: 1/1"]);
}

#[tokio::test]
async fn an_owners_work_keeps_what_its_nfo_gave_when_the_nfo_turns_to_another() {
    let s = setup().await;
    s.file("Heat (1995) {tmdb-949}/Heat.mkv", 300_000);
    s.file("Thief (1981) {imdb-tt0083190}/Thief.mkv", 200_000);
    s.text("Heat (1995) {tmdb-949}/Heat.nfo", "<movie><plot>Heat's.</plot></movie>", OLD);
    s.scan().await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET work_by_owner = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.text(
        "Heat (1995) {tmdb-949}/Heat.nfo",
        "<movie><plot>Thief's.</plot><imdbid>tt0083190</imdbid></movie>",
        OLD + 100,
    );
    s.scan().await;
    assert_eq!(s.work_fields("Heat").await.0.as_deref(), Some("Heat's."));
}

/// A PNG's first bytes, as far as its size: enough to be taken for one.
pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes
}

impl Setup {
    /// Writes `bytes` at `path`, made at `OLD`.
    pub(crate) fn picture(&self, path: &str, bytes: &[u8]) {
        self.picture_at(path, bytes, OLD);
    }

    /// Writes `bytes` at `path`, made at `made`: a picture written again
    /// has a new time, as some systems give a file no other sign of it.
    fn picture_at(&self, path: &str, bytes: &[u8], made: u64) {
        let full = self.media.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, bytes).unwrap();
        set_made(&full, made);
    }

    /// The artwork of the work titled `title`, as "kind source WxH", with
    /// a `*` on the chosen; and whether each local one's blob is stored.
    async fn artwork(&self, title: &str) -> Vec<String> {
        type Row = (String, String, Option<String>, Option<i64>, Option<i64>, bool);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT a.kind, a.source, a.blob, a.width, a.height, a.chosen FROM artwork a JOIN works w ON w.id = a.work_id
             WHERE w.title = ?1 ORDER BY a.kind, a.source",
        )
        .bind(title)
        .fetch_all(self.db.read())
        .await
        .unwrap();
        rows.into_iter()
            .map(|(kind, source, blob, width, height, chosen)| {
                if source == "local" {
                    let hash = blob.as_deref().and_then(|b| b.strip_prefix("blob:")).unwrap();
                    assert!(self._dir.path().join("blobs").join(&hash[..2]).join(hash).exists(), "{hash} is stored");
                }
                let star = if chosen { "*" } else { "" };
                format!("{kind} {source} {}x{}{star}", width.unwrap_or(0), height.unwrap_or(0))
            })
            .collect()
    }

    /// Gives the work titled `title` a chosen picture of `kind` from
    /// `source`.
    async fn chosen_picture(&self, title: &str, kind: &str, source: &str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "UPDATE artwork SET chosen = 0 WHERE kind = ?2 AND work_id = (SELECT id FROM works WHERE title = ?1)",
        )
        .bind(title)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO artwork (id, work_id, kind, source, url, width, height, chosen)
             SELECT randomblob(16), id, ?2, ?3, 'https://example.com/a.jpg', 1, 1, 1 FROM works WHERE title = ?1",
        )
        .bind(title)
        .bind(kind)
        .bind(source)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn pictures_beside_a_movie_are_its_chosen_artwork() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.picture("Heat (1995)/Heat (1995)-fanart.png", &png(1920, 1080));
    let scanned = s.scan().await;
    assert_eq!(scanned.artwork, 1);
    assert_eq!(s.artwork("Heat").await, ["backdrop local 1920x1080*", "poster local 1000x1500*"]);

    // Unchanged, it isn't read again.
    assert_eq!(s.scan().await.artwork, 0);
}

#[tokio::test]
async fn pictures_read_before_sizes_were_turned_are_read_again() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.scan().await;
    // As an older reading left it: no reader, and a size that isn't the
    // one it's seen at.
    let mut tx = s.db.write().await.unwrap();
    let files: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, sidecars FROM files").fetch_all(&mut *tx).await.unwrap();
    for (id, sidecars) in files {
        let mut sidecars: serde_json::Value = serde_json::from_str(&sidecars).unwrap();
        for entry in sidecars.as_array_mut().unwrap() {
            if entry["kind"] == "artwork" {
                let entry = entry.as_object_mut().unwrap();
                entry.remove("reader");
                entry.insert("width".into(), 1500.into());
                entry.insert("height".into(), 1000.into());
            }
        }
        sqlx::query("UPDATE files SET sidecars = ?2 WHERE id = ?1")
            .bind(id)
            .bind(sidecars.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE artwork SET width = 1500, height = 1000 WHERE source = 'local'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.artwork("Heat").await, ["poster local 1500x1000*"]);

    assert_eq!(s.scan().await.artwork, 1, "read again");
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500*"]);
    assert_eq!(s.scan().await.artwork, 0, "then left");
}

#[tokio::test]
async fn a_picture_that_changes_or_goes_is_followed() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.scan().await;
    s.chosen_picture("Heat", "backdrop", "provider").await;

    s.picture_at("Heat (1995)/poster.jpg", &png(2000, 3000), OLD + 60);
    s.picture("Heat (1995)/fanart.jpg", &png(1280, 720));
    assert_eq!(s.scan().await.artwork, 1);
    assert_eq!(
        s.artwork("Heat").await,
        ["backdrop local 1280x720*", "backdrop provider 1x1", "poster local 2000x3000*"],
        "the local backdrop over the provider's"
    );

    std::fs::remove_file(s.media.path().join("Heat (1995)/fanart.jpg")).unwrap();
    assert_eq!(s.scan().await.artwork, 1);
    assert_eq!(s.artwork("Heat").await, ["backdrop provider 1x1*", "poster local 2000x3000*"], "the provider's again");
}

#[tokio::test]
async fn the_owners_choice_stays_chosen() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.chosen_picture("Heat", "poster", "owner").await;
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500", "poster owner 1x1*"]);
}

#[tokio::test]
async fn losing_the_last_sidecars_clears_all_their_files() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) 1080p.mkv", 100_000);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 90_000);
    s.text("Heat (1995)/movie.nfo", HEAT_NFO, OLD);
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.file("Heat (1995)/Heat (1995) 1080p.en.srt", 100);
    let added = s.scan().await;
    assert_eq!((added.nfos, added.artwork, added.subtitles), (2, 2, 1));
    assert_eq!(s.scan().await, Scanned::default());
    for name in ["movie.nfo", "poster.jpg", "Heat (1995) 1080p.en.srt"] {
        std::fs::remove_file(s.media.path().join("Heat (1995)").join(name)).unwrap();
    }
    let removed = s.scan().await;
    assert_eq!((removed.nfos, removed.artwork, removed.subtitles), (2, 2, 1));
    let files = s.catalog.location_files(s.location).await.unwrap();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|f| f.nfo.is_none() && f.artwork.is_empty() && f.subtitles.is_empty()));
}

#[tokio::test]
async fn a_folders_pictures_are_its_one_movies_only() {
    let s = setup().await;
    s.file("Films/Heat (1995).mkv", 300_000);
    s.file("Films/Ronin (1998).mkv", 300_000);
    s.picture("Films/poster.jpg", &png(1000, 1500));
    s.picture("Films/Ronin (1998)-poster.jpg", &png(500, 750));
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, Vec::<String>::new());
    assert_eq!(s.artwork("Ronin").await, ["poster local 500x750*"]);
}

#[tokio::test]
async fn a_file_named_as_a_picture_that_isnt_one_is_left() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/poster.jpg", b"<html>not a picture</html>");
    assert_eq!(s.scan().await.artwork, 1, "kept as read");
    assert_eq!(s.artwork("Heat").await, Vec::<String>::new());
    assert_eq!(s.scan().await.artwork, 0, "and not read again");
}

#[tokio::test]
async fn a_picture_still_being_written_waits() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    set_made(&s.media.path().join("Heat (1995)/poster.jpg"), NOW);
    let scanned = s.scan().await;
    assert_eq!((scanned.artwork, scanned.settling), (0, 1));
    assert_eq!(s.artwork("Heat").await, Vec::<String>::new());
    s.clock.advance(Duration::from_secs(120));
    assert_eq!(s.scan().await.artwork, 1);
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500*"]);
}

#[tokio::test]
async fn a_stacks_discs_share_its_pictures() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) - cd2.mkv", 300_000);
    s.picture("Films/unrelated.jpg", &png(1, 1));
    s.picture("Heat (1995)/Heat (1995)-poster.jpg", &png(1000, 1500));
    assert_eq!(s.scan().await.artwork, 2);
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500*"]);
}

#[tokio::test]
async fn a_name_that_isnt_a_picture_leaves_the_next_one() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/Heat (1995)-fanart.jpg", b"");
    s.picture("Heat (1995)/fanart.png", &png(1920, 1080));
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, ["backdrop local 1920x1080*"]);
    assert_eq!(s.scan().await.artwork, 0, "neither is read again");
}

#[tokio::test]
async fn a_missing_files_pictures_stay_unless_a_file_there_gives_its_kind() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995) - cd1.mkv", 300_000);
    s.file("Heat (1995)/Heat (1995) - cd2.mkv", 300_000);
    s.picture("Heat (1995)/Heat (1995)-poster.jpg", &png(1000, 1500));
    s.picture("Heat (1995)/Heat (1995)-fanart.jpg", &png(1920, 1080));
    s.scan().await;
    // Out of the library: missing, not moved.
    let away = s._dir.path().join("away.mkv");
    std::fs::rename(s.media.path().join("Heat (1995)/Heat (1995) - cd1.mkv"), &away).unwrap();
    s.picture_at("Heat (1995)/Heat (1995)-poster.jpg", &png(2000, 3000), OLD + 60);
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995)-fanart.jpg")).unwrap();
    s.scan().await;
    assert_eq!(
        s.artwork("Heat").await,
        ["backdrop local 1920x1080*", "poster local 2000x3000*"],
        "the disc there's poster; the missing one's backdrop"
    );
    std::fs::rename(&away, s.media.path().join("Heat (1995)/Heat (1995) - cd1.mkv")).unwrap();
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, ["poster local 2000x3000*"], "back, and read again");
}

#[tokio::test]
async fn a_lost_blob_is_read_again() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.chosen_picture("Heat", "poster", "provider").await;
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500*", "poster provider 1x1"]);
    let blobs = s._dir.path().join("blobs");
    let hash = std::fs::read_dir(std::fs::read_dir(&blobs).unwrap().next().unwrap().unwrap().path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .into_string()
        .unwrap();
    std::fs::remove_dir_all(&blobs).unwrap();
    s.catalog.set_walked(s.location, 1_795_000_000_000).await.unwrap();
    let missing = s.catalog.blob_missing(&hash).await.unwrap();
    assert_eq!(missing.to_scan, [s.location], "to read it again");
    let walked: Option<i64> =
        sqlx::query_scalar("SELECT walked_at FROM locations").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(walked, None, "its walk due, should queuing its scan fail");
    assert_eq!(missing.works, 1, "its provider's to fetch");
    assert_eq!(s.artwork("Heat").await, ["poster provider 1x1*"], "the provider's meanwhile");
    assert_eq!(s.scan().await.artwork, 1);
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500*", "poster provider 1x1"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_picture_that_cant_be_read_is_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/Heat (1995)-poster.jpg", &png(2000, 3000));
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    let locked = s.media.path().join("Heat (1995)/Heat (1995)-poster.jpg");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        return; // as root, everything can be read
    }
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, ["poster local 1000x1500*"]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    s.scan().await;
    assert_eq!(s.artwork("Heat").await, ["poster local 2000x3000*"], "read once it can be");
}

#[tokio::test]
async fn a_change_of_pictures_alone_queues_only_fetching() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    let queued = s
        .scan_as_job(vec![
            scan::FollowUp::Location("probe"),
            scan::FollowUp::Library("match"),
            scan::FollowUp::Server("fetch"),
        ])
        .await;
    assert_eq!(queued, [("fetch".to_owned(), String::new())]);
}

#[tokio::test]
async fn a_first_scan_read_to_the_end_queues_its_follow_ups_as_upkeep_and_later_ones_dont() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    let follow_ups = || vec![scan::FollowUp::Library("match"), scan::FollowUp::AfterFirst("statistics")];
    let queued = s.scan_as_job(follow_ups()).await;
    assert!(queued.contains(&("statistics".to_owned(), String::new())), "{queued:?}");
    let class = s.db_class("statistics").await;
    assert_eq!(class, jobs::Class::Upkeep.number());

    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.file("Alien (1979)/Alien (1979).mkv", 300_000);
    let queued = s.scan_as_job(follow_ups()).await;
    assert_eq!(queued, [("match".to_owned(), s.library.to_string())], "not its first");
}

#[cfg(unix)]
#[tokio::test]
async fn a_picture_gone_isnt_kept_for_one_that_cant_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.picture("Heat (1995)/poster.jpg", &png(1000, 1500));
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Heat (1995)/poster.jpg")).unwrap();
    s.picture("Heat (1995)/Heat (1995)-poster.jpg", &png(2000, 3000));
    s.picture("Heat (1995)/folder.jpg", &png(500, 750));
    let locked = s.media.path().join("Heat (1995)/Heat (1995)-poster.jpg");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        return; // as root, everything can be read
    }
    s.scan().await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(s.artwork("Heat").await, ["poster local 500x750*"]);
}

impl Setup {
    /// The subtitle files the file at `path` has, as "path language
    /// flags".
    async fn subtitle_files(&self, path: &str) -> Vec<String> {
        let known = self.catalog.location_files(self.location).await.unwrap();
        let file = known.iter().find(|k| k.path == path).unwrap();
        file.subtitles
            .iter()
            .map(|s| {
                let flags = [(s.forced, " forced"), (s.hearing_impaired, " sdh")]
                    .iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, name)| *name)
                    .collect::<String>();
                format!("{} {}{flags} {}", s.path, s.language.as_deref().unwrap_or("-"), s.codec)
            })
            .collect()
    }
}

#[tokio::test]
async fn subtitle_files_beside_a_movie_are_kept_by_name() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Heat (1995)/Heat (1995).en.srt", 100);
    s.file("Heat (1995)/Heat (1995).fr.forced.sup", 100);
    s.file("Heat (1995)/Heat (1995) 2.en.srt", 100);
    s.file("Heat (1995)/.Heat (1995).de.srt", 100);
    let scanned = s.scan().await;
    assert_eq!(scanned.subtitles, 1);
    assert_eq!(
        s.subtitle_files("Heat (1995)/Heat (1995).mkv").await,
        [
            "Heat (1995)/Heat (1995).en.srt en subrip",
            "Heat (1995)/Heat (1995).fr.forced.sup fr forced hdmv_pgs_subtitle"
        ]
    );
    assert_eq!(s.scan().await.subtitles, 0, "unchanged");

    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).fr.forced.sup")).unwrap();
    s.file("Heat (1995)/Heat (1995).en.sdh.ass", 100);
    assert_eq!(s.scan().await.subtitles, 1);
    assert_eq!(
        s.subtitle_files("Heat (1995)/Heat (1995).mkv").await,
        ["Heat (1995)/Heat (1995).en.sdh.ass en sdh ass", "Heat (1995)/Heat (1995).en.srt en subrip"]
    );
}

#[tokio::test]
async fn a_subtitle_file_still_being_written_waits() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    s.file_at("Heat (1995)/Heat (1995).en.srt", 100, NOW);
    let scanned = s.scan().await;
    assert_eq!((scanned.subtitles, scanned.settling), (0, 1));
    s.clock.advance(Duration::from_secs(120));
    assert_eq!(s.scan().await.subtitles, 1);
    assert_eq!(s.subtitle_files("Heat (1995)/Heat (1995).mkv").await, ["Heat (1995)/Heat (1995).en.srt en subrip"]);
}

#[tokio::test]
async fn a_scan_says_when_it_starts_and_ends_however_it_ends() {
    let s = setup().await;
    let mut changes = s.scanner.changes();
    s.file("Heat (1995)/Heat (1995).mkv", 1000);
    s.scan().await;
    let start = changes.try_recv().unwrap();
    let told = scan::ScanChange {
        library: s.library,
        location: s.location,
        running: true,
        nfos_told: false,
        titles: Vec::new(),
    };
    assert_eq!(start, told);
    assert_eq!(changes.try_recv().unwrap(), scan::ScanChange { running: false, titles: vec![s.library], ..start });
    assert!(changes.try_recv().is_err(), "once each");

    // One that can't read its location ends all the same.
    let root = s.media.path().to_owned();
    std::fs::remove_dir_all(&root).unwrap();
    let scanned = s.scan().await;
    assert!(scanned.offline, "{scanned:?}");
    assert!(changes.try_recv().unwrap().running);
    assert!(!changes.try_recv().unwrap().running);
}

/// Another movie library, in `folder`, not yet scanned.
async fn another_library(s: &Setup, folder: &Path) -> catalog::LibraryDetail {
    let connection = sources_local::this_computer(&s.connections).await.unwrap();
    let new = NewLibrary {
        name: "Movies 4K".into(),
        kind: "movies".into(),
        language: "en".into(),
        country: "US".into(),
        locations: vec![NewLocation { connection, root: folder.to_str().unwrap().to_owned() }],
    };
    s.catalog.add_library(new).await.unwrap()
}

#[tokio::test]
async fn a_scans_end_names_the_libraries_whose_titles_it_may_have_changed() {
    let s = setup().await;
    let mut changes = s.scanner.changes();
    let heat = "Heat (1995)/Heat (1995).mkv";
    s.file(heat, 300_000);
    s.scan().await;
    assert_eq!(ended(&mut changes).titles, [s.library], "what it added");
    s.scan().await;
    assert!(ended(&mut changes).titles.is_empty(), "nothing changed");

    // Beside a file, and in it.
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.scan().await;
    assert_eq!(ended(&mut changes).titles, [s.library], "its NFO");
    s.file("Heat (1995)/Heat (1995).en.srt", 100);
    s.scan().await;
    assert_eq!(ended(&mut changes).titles, [s.library], "its subtitles");
    s.file(heat, 400_000);
    s.scan().await;
    assert_eq!(ended(&mut changes).titles, [s.library], "a file written again");
    s.scan().await;
    assert!(ended(&mut changes).titles.is_empty(), "nothing since");

    // Another library with the same film loses a copy with this one's.
    let other_media = tempfile::tempdir().unwrap();
    let other = another_library(&s, other_media.path()).await;
    std::fs::write(other_media.path().join("Heat (1995).mkv"), vec![1; 300_000]).unwrap();
    std::fs::write(other_media.path().join("Heat (1995).nfo"), HEAT_NFO).unwrap();
    s.scanner.scan(other.locations[0].id, || false).await.unwrap();
    let mut both = vec![s.library, other.library.id];
    both.sort_unstable();
    assert_eq!(ended(&mut changes).titles, both, "a copy more of a film in both");
    std::fs::remove_file(s.media.path().join(heat)).unwrap();
    assert!(s.scan().await.missing > 0);
    assert_eq!(ended(&mut changes).titles, both, "both show the film");
    s.scan().await;
    assert!(ended(&mut changes).titles.is_empty(), "still gone, as before");
}

#[tokio::test]
async fn a_scan_that_fails_after_adding_a_film_names_the_other_library_that_has_it() {
    let s = setup().await;
    let media = tempfile::tempdir().unwrap();
    let other = another_library(&s, media.path()).await;
    std::fs::write(media.path().join("Heat (1995).mkv"), vec![1; 300_000]).unwrap();
    std::fs::write(media.path().join("Heat (1995).nfo"), HEAT_NFO).unwrap();
    s.scanner.scan(other.locations[0].id, || false).await.unwrap();
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    // Its last write can't be made.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "CREATE TRIGGER broken BEFORE UPDATE OF scanned_at ON locations BEGIN SELECT RAISE(ABORT, 'broken'); END",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut changes = s.scanner.changes();
    s.scanner.scan(s.location, || false).await.unwrap_err();
    let mut both = vec![s.library, other.library.id];
    both.sort_unstable();
    assert_eq!(ended(&mut changes).titles, both);
}

#[tokio::test]
async fn a_scan_that_finds_its_folder_gone_or_back_says_so_once() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    let mut changes = s.scanner.changes();
    let away = s.media.path().with_extension("away");
    std::fs::rename(s.media.path(), &away).unwrap();
    assert!(s.scan().await.offline);
    assert_eq!(ended(&mut changes).titles, [s.library], "nothing in it plays now");
    assert!(s.scan().await.offline);
    assert!(ended(&mut changes).titles.is_empty(), "offline still");
    std::fs::rename(&away, s.media.path()).unwrap();
    assert!(!s.scan().await.offline);
    assert_eq!(ended(&mut changes).titles, [s.library], "it plays again");
    s.scan().await;
    assert!(ended(&mut changes).titles.is_empty());
}

#[tokio::test]
async fn a_scan_whose_connection_stays_closed_says_so_once() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.scan().await;
    // As after a start at which it couldn't be opened.
    let closed = integrations::Connections::new(
        s.context.clone(),
        s.db.clone(),
        integrations::Registry::new(),
        integrations::SecretKey::derive(&[1; 32]),
        s._dir.path().join("cache"),
    );
    let scanner = Scanner::with_follow_ups(s.context.clone(), s.catalog.clone(), closed, Vec::new(), None);
    let mut changes = scanner.changes();
    for told in [vec![s.library], vec![]] {
        let err = scanner.scan(s.location, || false).await.unwrap_err();
        assert!(matches!(err, scan::ScanError::NotOpen), "{err}");
        assert_eq!(ended(&mut changes).titles, told);
    }
}

#[tokio::test]
async fn a_listener_far_behind_misses_no_scans_end() {
    let s = setup().await;
    let mut changes = s.scanner.changes();
    let mut gone = s.scanner.changes();
    gone.close();
    for _ in 0..600 {
        s.scan().await;
    }
    let mut told = 0;
    while let Ok(change) = changes.try_recv() {
        assert_eq!(change.running, told % 2 == 0);
        told += 1;
    }
    assert_eq!(told, 1200);
}

#[tokio::test]
async fn a_scan_of_a_location_that_isnt_there_says_nothing() {
    let s = setup().await;
    let mut changes = s.scanner.changes();
    s.scanner.scan(Uuid::from_u128(9), || false).await.unwrap();
    assert!(changes.try_recv().is_err());
}

/// Six films, each in a folder of its own.
fn six_films(s: &Setup) {
    for (n, title) in ["Alien", "Brazil", "Casino", "Dune", "Fargo", "Heat"].iter().enumerate() {
        s.file(&format!("{title} (199{n})/{title} (199{n}).mkv"), 50_000 + n * 1_000);
    }
}

#[tokio::test]
async fn a_first_scan_fills_the_library_in_as_it_reads() {
    let s = setup().await;
    s.scanner.set_batch_files(2);
    six_films(&s);
    // What's ready, each time the scan asks whether to stop.
    let seen = std::sync::Mutex::new(Vec::new());
    let stop = || {
        if let Some(p) = s.scanner.progress().first() {
            seen.lock().unwrap().push((p.listed, p.read, p.grouped, p.found));
        }
        false
    };
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert_eq!(scanned.added, 6);
    let seen = seen.into_inner().unwrap();
    assert!(
        seen.iter().any(|&(listed, read, grouped, found)| listed && grouped > 0 && grouped < found && read < found),
        "files are ready before the reading ends: {seen:?}"
    );
    assert_eq!(s.works().await.len(), 6);
}

#[tokio::test]
async fn a_scan_as_a_job_follows_up_each_batch_and_holds_its_storage() {
    use jobs::Handler;
    let s = setup().await;
    six_films(&s);
    let scanner = Scanner::with_follow_ups(
        s.context.clone(),
        s.catalog.clone(),
        s.connections.clone(),
        vec![scan::FollowUp::Location("probe"), scan::FollowUp::Library("match")],
        None,
    );
    scanner.set_batch_files(1);
    let location = s.location.to_string();
    assert!(scanner.claims(&location).is_empty(), "no storage known: nothing held");
    scanner.set_storage(Arc::new(|l| vec![jobs::Claim::new(format!("disk.{l}"), 1)]));
    assert_eq!(scanner.claims(&location), [jobs::Claim::new(format!("disk.{location}"), 1)]);

    let jobs = jobs::Jobs::builder(s.context.clone(), s.db.clone()).handler(scanner).build();
    let (mut probes, mut matches) = (jobs.changes("probe"), jobs.changes("match"));
    scan::queue(&jobs, &[s.location], jobs::Class::New).await.unwrap();
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    tokio::time::timeout(Duration::from_secs(15), async {
        while jobs.list(100).await.unwrap().iter().any(|j| j.kind == scan::SCAN_LOCATION) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let count = |changes: &mut tokio::sync::mpsc::UnboundedReceiver<jobs::QueueChange>| {
        std::iter::from_fn(|| changes.try_recv().ok()).count()
    };
    // A batch of one each: each placed as it reads queues matching, and the
    // end once more; probing, which needs the disk the scan holds, only at
    // the end.
    let matched = count(&mut matches);
    assert!(matched > 2, "queued as batches went in, not only at the end: {matched}");
    assert_eq!(count(&mut probes), 1);
    let queued = jobs.list(100).await.unwrap();
    let class = |kind: &str| queued.iter().find(|j| j.kind == kind).map(|j| (j.subject.clone(), j.class));
    assert_eq!(class("probe"), Some((location, jobs::Class::New)));
    assert_eq!(class("match"), Some((s.library.to_string(), jobs::Class::New)));
}

#[tokio::test]
async fn a_scan_stopped_partway_keeps_the_copies_it_made() {
    let s = setup().await;
    six_films(&s);
    // Each with an NFO: those of the files placed are written by the next.
    for (n, title) in ["Alien", "Brazil", "Casino", "Dune", "Fargo", "Heat"].iter().enumerate() {
        let nfo = format!("<movie><title>{title}</title><year>199{n}</year><plot>Told.</plot></movie>");
        s.text(&format!("{title} (199{n})/{title} (199{n}).nfo"), &nfo, OLD);
    }
    // A batch after every file; stops once three files are in their
    // copies, and the fourth, read by then, goes in its copy too.
    s.scanner.set_batch_files(1);
    let stop = || s.scanner.progress().first().is_some_and(|p| p.grouped >= 3);
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert!(scanned.stopped);
    assert_eq!((scanned.added, scanned.nfos), (4, 0), "{scanned:?}");
    // The first four by path.
    assert_eq!(s.works().await, ["Alien (1990): 1/1", "Brazil (1991): 1/1", "Casino (1992): 1/1", "Dune (1993): 1/1"]);

    // The next goes on, and makes no copy twice.
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.moved, scanned.missing, scanned.nfos), (2, 0, 0, 6), "{scanned:?}");
    let works = s.works().await;
    assert_eq!(works.len(), 6, "{works:?}");
    assert!(works.iter().all(|w| w.ends_with(": 1/1")), "one copy each: {works:?}");
    let copies: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM copies").fetch_one(s.db.read()).await.unwrap();
    let parts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM copy_parts").fetch_one(s.db.read()).await.unwrap();
    assert_eq!((copies, parts), (6, 6));
    assert_eq!(s.scan().await, Scanned::default(), "nothing changed");
}

#[tokio::test]
async fn the_first_batch_leaves_an_incomplete_stack_for_the_next() {
    let s = setup().await;
    for n in 1..150 {
        s.file(&format!("Films/Film{n:03}.mkv"), 4096);
    }
    for disc in 1..=3 {
        s.file(&format!("Films/Heat (1995) - cd{disc}.avi"), 70_000);
    }
    let stop = || s.scanner.progress().first().is_some_and(|p| p.grouped > 0);
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert_eq!((scanned.stopped, scanned.added), (true, 149));
    assert_eq!(s.scan().await.added, 3);
    assert_eq!(s.parts("Heat").await, [3]);
}

#[tokio::test]
async fn a_stack_read_across_batches_is_one_copy() {
    let s = setup().await;
    // A batch after every file: the stack waits for its last disc.
    s.scanner.set_batch_files(1);
    s.file("Films/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Films/Kill Bill (2003) - cd2.avi", 80_000);
    s.file("Films/Kill Bill (2003) - cd3.avi", 90_000);
    s.file("Films/Brazil (1985).mkv", 60_000);
    s.file("Films/Zodiac (2007).mkv", 65_000);
    let scanned = s.scan().await;
    assert_eq!(scanned.added, 5);
    assert_eq!(s.works().await, ["Brazil (1985): 1/1", "Kill Bill (2003): 1/1", "Zodiac (2007): 1/1"]);
    assert_eq!(
        s.copies("Kill Bill").await,
        [(None, (1..=3).map(|n| format!("Films/Kill Bill (2003) - cd{n}.avi")).collect::<Vec<_>>())]
    );
}

#[tokio::test]
async fn a_file_moved_among_new_ones_keeps_its_copy() {
    // The disc moved is read before the new one, or after it, by its
    // name.
    for (moved, new) in [(1, 2), (2, 1)] {
        let s = setup().await;
        s.scanner.set_batch_files(1);
        s.file(&format!("Haet (2003)/Haet (2003) - cd{moved}.avi"), 70_000);
        s.scan().await;
        let before = s.file_id(&format!("Haet (2003)/Haet (2003) - cd{moved}.avi")).await.unwrap();

        // Moved into a folder with a new disc beside it, among new films.
        s.rename(
            &format!("Haet (2003)/Haet (2003) - cd{moved}.avi"),
            &format!("Heat (2003)/Heat (2003) - cd{moved}.avi"),
        );
        s.file(&format!("Heat (2003)/Heat (2003) - cd{new}.avi"), 80_000);
        s.file("Alien (1979)/Alien (1979).mkv", 60_000);
        s.file("Zodiac (2007)/Zodiac (2007).mkv", 65_000);
        let scanned = s.scan().await;
        assert_eq!((scanned.moved, scanned.added, scanned.missing), (1, 3, 0), "{scanned:?}");
        assert_eq!(s.file_id(&format!("Heat (2003)/Heat (2003) - cd{moved}.avi")).await, Some(before));
        assert_eq!(s.works().await, ["Alien (1979): 1/1", "Heat (2003): 1/1", "Zodiac (2007): 1/1"]);
        assert_eq!(s.parts("Heat").await, [2], "cd{moved} moved");
    }
}

#[tokio::test]
async fn a_location_back_with_files_gone_isnt_playable_until_theyre_missing() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.file("Ronin (1998)/Ronin (1998).mkv", 200_000);
    s.scan().await;
    // Offline, then back with Ronin gone and new films.
    s.catalog.set_reachable(s.location, false).await.unwrap();
    std::fs::remove_file(s.media.path().join("Ronin (1998)/Ronin (1998).mkv")).unwrap();
    six_films(&s);
    let stop = || s.scanner.progress().first().is_some_and(|p| p.grouped >= 4);
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert!(scanned.stopped);
    let works = s.works().await;
    assert!(works.contains(&"Ronin (1998): 1/0".to_owned()), "gone, so not playable: {works:?}");
}

#[tokio::test]
async fn a_rating_comes_with_its_title() {
    let s = setup().await;
    s.scanner.set_batch_files(1);
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.file("Ronin (1998)/Ronin (1998).mkv", 200_000);
    s.file("Zodiac (2007)/Zodiac (2007).mkv", 100_000);
    // Stopped before the end, where the rest of what NFOs say is written.
    let stop = || s.scanner.progress().first().is_some_and(|p| p.grouped >= 1);
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert!(scanned.stopped);
    assert_eq!(scanned.nfos, 0, "{scanned:?}");
    let (summary, sources, rating, country, _) = s.work_fields("Heat").await;
    assert_eq!((rating.as_deref(), country.as_deref()), (Some("R"), Some("US")));
    assert_eq!(summary, None, "the rest waits for the end");
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert_eq!(sources["content_rating"], "local");
}

#[tokio::test]
async fn a_disc_beside_a_known_one_joins_its_stack_before_the_end() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.scan().await;
    s.scanner.set_batch_files(1);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.file("Zodiac (2007)/Zodiac (2007).mkv", 65_000);
    s.file("Zulu (1964)/Zulu (1964).mkv", 60_000);
    // Stopped once the disc is placed (the known one counts too): before
    // the end.
    let stop = || s.scanner.progress().first().is_some_and(|p| p.grouped >= 2);
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert!(scanned.stopped);
    assert_eq!(
        s.copies("Kill Bill").await,
        [(None, (1..=2).map(|n| format!("Kill Bill (2003)/Kill Bill (2003) - cd{n}.avi")).collect::<Vec<_>>())]
    );
    assert_eq!(s.works().await[0], "Kill Bill (2003): 1/1");
}

#[tokio::test]
async fn a_disc_beside_a_missing_one_waits_for_the_end() {
    let s = setup().await;
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd1.avi", 70_000);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd2.avi", 80_000);
    s.scan().await;
    std::fs::remove_file(s.media.path().join("Kill Bill (2003)/Kill Bill (2003) - cd2.avi")).unwrap();
    s.scanner.set_batch_files(1);
    s.file("Kill Bill (2003)/Kill Bill (2003) - cd3.avi", 90_000);
    s.file("Zodiac (2007)/Zodiac (2007).mkv", 65_000);
    s.file("Zulu (1964)/Zulu (1964).mkv", 60_000);
    let stop = || s.scanner.progress().first().is_some_and(|p| p.grouped >= 3);
    let scanned = s.scanner.scan(s.location, stop).await.unwrap();
    assert!(scanned.stopped);
    assert_eq!(scanned.missing, 0, "{scanned:?}");
    assert_eq!(s.file_id("Kill Bill (2003)/Kill Bill (2003) - cd3.avi").await, None, "it waits");
    let scanned = s.scan().await;
    assert_eq!((scanned.added, scanned.missing), (1, 1), "the films went in before: {scanned:?}");
    assert_eq!(s.copies("Kill Bill").await.len(), 1);
}

#[tokio::test]
async fn forgetting_missing_files_releases_their_nfo_fields() {
    let s = setup().await;
    s.file("Heat (1995)/Heat (1995).mkv", 300_000);
    s.text("Heat (1995)/Heat (1995).nfo", HEAT_NFO, OLD);
    s.file("Heat (1995)/Heat (1995) 2160p.mkv", 200_000);
    s.scan().await;
    assert!(s.work_fields("Heat").await.0.is_some());
    std::fs::remove_file(s.media.path().join("Heat (1995)/Heat (1995).mkv")).unwrap();
    assert_eq!(s.scan().await.missing, 1);
    assert_eq!(s.catalog.forget_missing(s.library, s.location, &scan::names(&s.context)).await.unwrap(), Some(1));
    let (_, sources, ..) = s.work_fields("Heat").await;
    let sources: serde_json::Value = serde_json::from_str(&sources).unwrap();
    assert!(sources.get("summary").is_none(), "{sources}");
}

/// Heat in the library's folder, saying nothing of itself, and in another
/// folder, whose id is given, with an NFO that says it: of `library`, or
/// of a new library, which is given too.
async fn heat_in_two_folders(s: &Setup, media: &tempfile::TempDir, own_library: bool) -> (Uuid, Uuid) {
    s.file("Heat (1995) {tmdb-949}/Heat (1995) {tmdb-949}.mkv", 300_000);
    s.scan().await;
    let folder = media.path().join("Heat (1995)");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Heat (1995).mkv"), vec![7_u8; 250_000]).unwrap();
    std::fs::write(folder.join("Heat (1995).nfo"), HEAT_NFO.replace("</movie>", "<lockdata>true</lockdata></movie>"))
        .unwrap();
    let connection = sqlx::query_scalar("SELECT connection_id FROM locations").fetch_one(s.db.read()).await.unwrap();
    let new = NewLocation { connection, root: media.path().to_str().unwrap().to_owned() };
    let (library, location) = if own_library {
        let new = NewLibrary {
            name: "More movies".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![new],
        };
        let added = s.catalog.add_library(new).await.unwrap();
        (added.library.id, added.locations[0].id)
    } else {
        (s.library, s.catalog.add_location(s.library, new).await.unwrap().unwrap().id)
    };
    s.scanner.scan(location, || false).await.unwrap();
    let copies: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM copies").fetch_one(s.db.read()).await.unwrap();
    let works: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works").fetch_one(s.db.read()).await.unwrap();
    assert_eq!((copies, works), (2, 1), "both are Heat's");
    let (summary, sources, .., locked) = s.work_fields("Heat").await;
    assert!(summary.is_some() && sources.contains("summary") && locked, "{sources}");
    (library, location)
}

/// The NFO went with its folder: what it gave the work that stays is let
/// go, and its lock.
async fn heat_let_go(s: &Setup) {
    assert_eq!(s.works().await, ["Heat (1995): 1/1"]);
    let (summary, sources, .., locked) = s.work_fields("Heat").await;
    assert!(summary.is_none() && !sources.contains("local") && !locked, "{summary:?} {sources} {locked}");
}

#[tokio::test]
async fn removing_a_folder_releases_its_nfo_fields() {
    let (s, media) = (setup().await, tempfile::tempdir().unwrap());
    let (library, location) = heat_in_two_folders(&s, &media, false).await;
    assert!(s.catalog.remove_location(library, location, &scan::names(&s.context)).await.unwrap());
    heat_let_go(&s).await;
}

#[tokio::test]
async fn removing_a_library_releases_its_nfo_fields() {
    let (s, media) = (setup().await, tempfile::tempdir().unwrap());
    let (library, _) = heat_in_two_folders(&s, &media, true).await;
    assert!(s.catalog.remove_library(library, &scan::names(&s.context)).await.unwrap());
    heat_let_go(&s).await;
}

/// Times full walks while a reader keeps asking for the first page.
/// The scan's clock stays fixed so every file has settled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a benchmark with synthetic files, run alone in a release build"]
async fn browsing_during_scans() {
    use metadata::{Ask, Blobs, CARD_WIDTHS, Resizer};

    let mut s = setup().await;
    let real = Context::system();
    let resizer = Resizer::new(real.clone(), s._dir.path().join("pictures"), jobs::CpuPool::new(2));
    let blobs = Blobs::new(s._dir.path().join("blobs")).with_resizer(resizer.clone());
    s.scanner = Scanner::with_follow_ups(
        s.context.clone(),
        s.catalog.clone(),
        s.connections.clone(),
        Vec::new(),
        Some(blobs.clone()),
    );
    for i in 0..512 {
        s.file(&format!("Film {i:04} (2001)/Film {i:04} (2001).1080p.mkv"), 4096);
    }
    assert_eq!(s.scan().await.added, 512);
    let access = catalog::Access::everything();
    let browse = || s.catalog.library_works(&access, s.library, None, 48, false);
    let expected = browse().await.unwrap();
    assert_eq!(expected.total, 512);
    let mut originals = Vec::new();
    for (stage, walks, adding) in [("bare", 9, false), ("adding posters", 1, true), ("with posters", 9, false)] {
        if adding {
            for i in 0..12 {
                let pixels = image::RgbImage::from_fn(780, 1170, |x, y| image::Rgb([x as u8, y as u8, i * 20]));
                let mut jpeg = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&pixels).unwrap();
                s.picture(&format!("Film {i:04} (2001)/poster.jpg"), &jpeg);
                originals.push(jpeg);
            }
            println!("Original bytes: {}", originals.iter().map(Vec::len).sum::<usize>());
        }
        let scanner = s.scanner.clone();
        let location = s.location;
        let clock = real.clone();
        let catalog = s.catalog.clone();
        let cache = resizer.clone();
        let task = tokio::spawn(async move {
            let mut times = Vec::new();
            for _ in 0..walks {
                let start = clock.clock().elapsed();
                let scanned = scanner.scan(location, || false).await.unwrap();
                times.push((clock.clock().elapsed() - start).as_micros());
                assert_eq!(scanned, Scanned { artwork: if adding { 12 } else { 0 }, ..Scanned::default() });
            }
            if adding {
                let files = catalog.location_files(location).await.unwrap();
                let hashes: Vec<_> = files.iter().flat_map(|f| &f.artwork).filter_map(|a| a.hash.as_deref()).collect();
                assert_eq!(hashes.len(), 12);
                // A miss supplies no bytes, so only the background work can make a card.
                for hash in hashes {
                    for width in CARD_WIDTHS {
                        let ask = Ask { max_width: Some(*width), ..Ask::default() };
                        while cache.made(hash, &ask, async { Ok(None) }).await.unwrap().is_none() {
                            tokio::time::sleep(Duration::from_millis(2)).await;
                        }
                    }
                }
            }
            times
        });
        let mut pages = Vec::new();
        let start = real.clock().elapsed();
        while !task.is_finished() {
            assert!(real.clock().elapsed() - start < Duration::from_secs(30));
            let at = real.clock().elapsed();
            let page = browse().await.unwrap();
            pages.push((real.clock().elapsed() - at).as_micros());
            assert_eq!(page, expected);
        }
        let times = task.await.unwrap();
        let elapsed = real.clock().elapsed() - start;
        assert!(!pages.is_empty());
        pages.sort_unstable();
        println!(
            "{stage}: walks (us) {times:?}, total {elapsed:?}, {} pages, p95 {} us",
            pages.len(),
            pages[(pages.len() * 95).div_ceil(100) - 1]
        );
    }
    for jpeg in originals {
        let hash = blobs.put(jpeg.clone()).await.unwrap();
        for width in CARD_WIDTHS {
            let ask = Ask { max_width: Some(*width), ..Ask::default() };
            let card = resizer.made(&hash, &ask, async { Ok(None) }).await.unwrap().unwrap();
            let fresh = Resizer::uncached().bytes(jpeg.clone(), &ask).await.unwrap();
            assert_eq!(card, fresh);
        }
    }
}
