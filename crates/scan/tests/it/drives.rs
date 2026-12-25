//! Drives mounted inside a location (scanning.md#finding-changes): their
//! files are held while they're away.
//!
//! A test can't mount anything, so [`Shelf`] reads this computer as
//! `sources-local` does and says of the folders a test names that a drive
//! is mounted there.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use catalog::FileFacts;
use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use integrations::{
    BoxFuture, Config, Connection, ConnectionContext, Health, Integration, OpenError, Opened, Role, RoleHandle,
    Secrets, Summary,
};
use scan::SCAN_LOCATION;
use scan::watch::Watcher;
use sources_api::{
    Backend, ByteStream, Capabilities, Drive, Entry, Locator, Reader, Result, Source, SourceError, SourcePath,
};
use sources_local::{Local, LocalBackend};

use crate::scan::{Setup, setup_on};

const A_DAY: Duration = Duration::from_secs(24 * 60 * 60 + 1);

/// The folders drives are mounted at, by path, with each drive's identity.
type Mounts = Arc<Mutex<HashMap<String, Option<String>>>>;

#[derive(Clone, Default)]
struct Shelf {
    mounts: Mounts,
}

impl Integration for Shelf {
    fn id(&self) -> &'static str {
        Local.id()
    }

    fn roles(&self) -> &'static [Role] {
        Local.roles()
    }

    fn config_schema(&self) -> schemars::Schema {
        Local.config_schema()
    }

    fn open<'a>(&'a self, _: ConnectionContext, _: Config, _: Secrets) -> BoxFuture<'a, Result<Opened, OpenError>> {
        let opened = Opened { connection: Arc::new(self.clone()), summary: Summary::default() };
        Box::pin(std::future::ready(Ok(opened)))
    }
}

impl Connection for Shelf {
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(std::future::ready(Health::Online))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::Source).then(|| sources_api::backend_handle(Arc::new(self.clone())))
    }
}

impl Backend for Shelf {
    fn root(&self, given: &str) -> Result<String> {
        LocalBackend.root(given)
    }

    fn at(&self, root: &str) -> Result<Arc<dyn Source>> {
        Ok(Arc::new(Shelved { local: LocalBackend.at(root)?, mounts: self.mounts.clone() }))
    }
}

struct Shelved {
    local: Arc<dyn Source>,
    mounts: Mounts,
}

impl Source for Shelved {
    fn capabilities(&self) -> &Capabilities {
        self.local.capabilities()
    }

    fn walk<'a>(&'a self, under: &'a SourcePath) -> BoxStream<'a, Result<Entry>> {
        self.local
            .walk(under)
            .map(|found| {
                let mut entry = found?;
                let mounts = self.mounts.lock().unwrap();
                entry.drive = mounts.get(entry.path.as_str()).map(|identity| Drive { identity: identity.clone() });
                Ok(entry)
            })
            .boxed()
    }

    fn stat<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>>> {
        self.local.stat(path)
    }

    fn read<'a>(&'a self, path: &'a SourcePath, range: Option<Range<u64>>) -> BoxFuture<'a, Result<ByteStream>> {
        self.local.read(path, range)
    }

    fn locate<'a>(&'a self, path: &'a SourcePath, reader: Reader) -> BoxFuture<'a, Result<Locator, SourceError>> {
        self.local.locate(path, reader)
    }
}

struct Fixture {
    s: Setup,
    mounts: Mounts,
}

async fn fixture() -> Fixture {
    let shelf = Shelf::default();
    let mounts = shelf.mounts.clone();
    Fixture { s: setup_on(Arc::new(shelf)).await, mounts }
}

impl Fixture {
    fn shelf(&self) -> Shelf {
        Shelf { mounts: self.mounts.clone() }
    }

    fn film(&self, folder: &str, title: &str) {
        self.s.file(&format!("{folder}/{title}/{title}.mkv"), 10_000 + title.len());
    }

    fn delete(&self, folder: &str, title: &str) {
        std::fs::remove_dir_all(self.s.media.path().join(folder).join(title)).unwrap();
    }

    /// Says a drive is mounted at `folder`, whatever is there.
    fn mount(&self, folder: &str, identity: Option<&str>) {
        std::fs::create_dir_all(self.s.media.path().join(folder)).unwrap();
        self.mounts.lock().unwrap().insert(folder.to_owned(), identity.map(str::to_owned));
    }

    /// Takes the drive at `folder` away, its files put aside as `drive`,
    /// and leaves no folder.
    fn unplug(&self, folder: &str, drive: &str) {
        self.mounts.lock().unwrap().remove(folder);
        std::fs::rename(self.s.media.path().join(folder), self.s._dir.path().join(drive)).unwrap();
    }

    /// Puts `drive` back, at `folder`.
    fn plug(&self, folder: &str, drive: &str, identity: Option<&str>) {
        let folder_there = self.s.media.path().join(folder);
        if folder_there.exists() {
            std::fs::remove_dir_all(&folder_there).unwrap();
        }
        std::fs::rename(self.s._dir.path().join(drive), folder_there).unwrap();
        self.mount(folder, identity);
    }

    async fn holding(&self) -> (bool, i64) {
        let facts = &self.s.catalog.location_facts(self.s.library).await.unwrap()[0];
        (facts.holding(), facts.missing)
    }

    /// How many are held for a drive that's away, and whether others are as
    /// so many went.
    async fn held_for(&self) -> (i64, bool) {
        let facts = &self.s.catalog.location_facts(self.s.library).await.unwrap()[0];
        (facts.drive_away, facts.holding_many)
    }
}

#[tokio::test]
async fn a_drive_away_has_its_files_held_until_its_back() {
    type Left = fn(&Fixture);
    // What's at the drive's folder while it's away.
    let left: [(&str, Left); 5] = [
        ("no folder", |_| ()),
        ("an empty folder", |f| std::fs::create_dir(f.s.media.path().join("Disk")).unwrap()),
        ("a folder with other files", |f| f.film("Disk", "Tenet (2020)")),
        ("another drive", |f| {
            f.film("Disk", "Tenet (2020)");
            f.mount("Disk", Some("b"));
        }),
        ("an empty drive that seems the same", |f| f.mount("Disk", Some("a"))),
    ];
    for (what, leave) in left {
        let f = fixture().await;
        f.film("Kept", "Alien (1979)");
        f.film("Disk", "Heat (1995)");
        f.film("Disk", "Ronin (1998)");
        f.mount("Disk", Some("a"));
        assert_eq!(f.s.scan().await.added, 3, "{what}");

        f.unplug("Disk", "a");
        leave(&f);
        let scanned = f.s.scan().await;
        assert_eq!((scanned.missing, scanned.held, scanned.holding), (2, 2, false), "{what}: {scanned:?}");
        assert_eq!(f.holding().await, (true, 2), "{what}: Settings shows them, with Forget");
        assert_eq!(f.held_for().await, (2, false), "{what}");
        f.s.clock.advance(A_DAY * 30);
        let scanned = f.s.scan().await;
        assert_eq!((scanned.removed, scanned.held), (0, 2), "{what}: {scanned:?}");
        let works = f.s.works().await;
        for held in ["Heat (1995): 1/0", "Ronin (1998): 1/0", "Alien (1979): 1/1"] {
            assert!(works.contains(&held.to_owned()), "{what}: {works:?}");
        }

        f.plug("Disk", "a", Some("a"));
        let scanned = f.s.scan().await;
        // The other drive, gone in turn, has its own film held.
        let others = usize::from(what == "another drive");
        assert_eq!((scanned.returned, scanned.held, scanned.added), (2, others, 0), "{what}: {scanned:?}");
        let works = f.s.works().await;
        assert!(works.contains(&"Heat (1995): 1/1".to_owned()), "{what}: {works:?}");
        assert_eq!(f.holding().await.0, others > 0, "{what}");
    }
}

#[tokio::test]
async fn a_file_deleted_from_a_drive_thats_there_goes_as_any_other() {
    // Told by its identity, by its other files, and by both.
    for (identity, others) in [(Some("a"), false), (None, true), (Some("a"), true)] {
        let f = fixture().await;
        f.film("Kept", "Alien (1979)");
        f.film("Disk", "Heat (1995)");
        f.s.file("Disk/readme.txt", 10);
        if others {
            f.film("Disk", "Ronin (1998)");
        }
        f.mount("Disk", identity);
        f.s.scan().await;
        f.delete("Disk", "Heat (1995)");
        let scanned = f.s.scan().await;
        assert_eq!((scanned.missing, scanned.held), (1, 0), "{identity:?} {others}: {scanned:?}");
        let hidden = |works: Vec<String>| !works.iter().any(|w| w.starts_with("Heat"));
        assert!(hidden(f.s.works().await), "hidden at once");
        f.s.clock.advance(A_DAY);
        assert_eq!(f.s.scan().await.removed, 1, "{identity:?} {others}");
    }
}

#[tokio::test]
async fn a_file_deleted_while_its_drive_was_away_has_its_day_from_when_its_back() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.film("Disk", "Ronin (1998)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    f.s.scan().await;
    f.s.clock.advance(A_DAY * 30);
    std::fs::remove_dir_all(f.s._dir.path().join("a/Heat (1995)")).unwrap();
    // Connected again to a system that can't tell its identity.
    f.plug("Disk", "a", None);
    let scanned = f.s.scan().await;
    assert_eq!((scanned.returned, scanned.held, scanned.removed), (1, 0, 0), "{scanned:?}");
    assert!(!f.s.works().await.iter().any(|w| w.starts_with("Heat")), "hidden, as its drive is there without it");
    f.s.clock.advance(A_DAY);
    assert_eq!(f.s.scan().await.removed, 1);
}

#[tokio::test]
async fn drives_taking_turns_at_a_folder_each_keep_their_files() {
    // One pair told apart by identity, one that can't be.
    for identities in [[Some("a"), Some("b")], [None, None]] {
        let f = fixture().await;
        f.film("Kept", "Alien (1979)");
        f.film("Disk", "Heat (1995)");
        f.mount("Disk", identities[0]);
        f.s.scan().await;
        f.unplug("Disk", "a");
        f.film("Disk", "Ronin (1998)");
        f.mount("Disk", identities[1]);
        assert_eq!(f.s.scan().await.held, 1, "the first's");
        f.s.clock.advance(A_DAY);
        assert_eq!(f.s.scan().await.held, 1, "still, with the second known");
        f.unplug("Disk", "b");
        f.plug("Disk", "a", identities[0]);
        let scanned = f.s.scan().await;
        assert_eq!((scanned.returned, scanned.held, scanned.removed), (1, 1, 0), "the second's: {scanned:?}");
        f.s.clock.advance(A_DAY);
        assert_eq!(f.s.scan().await.held, 1);
        assert_eq!(f.s.works().await, ["Alien (1979): 1/1", "Heat (1995): 1/1", "Ronin (1998): 1/0"]);
    }
}

#[tokio::test]
async fn a_drive_back_at_another_folder_brings_its_files_there() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    assert_eq!(f.s.scan().await.held, 1);
    f.plug("Disk 1", "a", Some("a"));
    let scanned = f.s.scan().await;
    assert_eq!((scanned.moved, scanned.added, scanned.held), (1, 0, 0), "{scanned:?}");
    assert_eq!(f.s.works().await, ["Alien (1979): 1/1", "Heat (1995): 1/1"]);
    // And it's held there from now on.
    f.unplug("Disk 1", "a");
    assert_eq!(f.s.scan().await.held, 1);
}

#[tokio::test]
async fn a_drive_back_at_another_folder_is_there_without_what_was_deleted() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.film("Disk", "Ronin (1998)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    assert_eq!(f.s.scan().await.held, 2);
    std::fs::remove_dir_all(f.s._dir.path().join("a/Ronin (1998)")).unwrap();
    f.plug("Disk 1", "a", Some("a"));
    let scanned = f.s.scan().await;
    assert_eq!((scanned.moved, scanned.held), (1, 0), "{scanned:?}");
    f.s.clock.advance(A_DAY);
    assert_eq!(f.s.scan().await.removed, 1);
}

#[tokio::test]
async fn a_drive_back_at_another_folder_with_most_of_its_files_isnt_held() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    for n in 0..110 {
        f.film("Disk", &format!("Film {n} (2001)"));
    }
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    f.s.scan().await;
    for n in 0..21 {
        std::fs::remove_dir_all(f.s._dir.path().join(format!("a/Film {n} (2001)"))).unwrap();
    }
    f.plug("Disk 1", "a", Some("a"));
    let scanned = f.s.scan().await;
    assert_eq!((scanned.moved, scanned.held), (89, 0), "{scanned:?}");
}

#[tokio::test]
async fn another_drive_with_a_file_by_the_same_name_isnt_the_one_away() {
    // Told apart by their identities, and by the file's size.
    for (identities, same_size) in [([Some("a"), Some("b")], true), ([None, None], false), ([Some("a"), None], false)] {
        let f = fixture().await;
        f.film("Kept", "Alien (1979)");
        f.film("Disk", "Heat (1995)");
        f.film("Disk", "Ronin (1998)");
        f.mount("Disk", identities[0]);
        f.s.scan().await;
        f.unplug("Disk", "a");
        if same_size {
            f.film("Disk", "Heat (1995)");
        } else {
            f.s.file("Disk/Heat (1995)/Heat (1995).mkv", 20_000);
        }
        f.mount("Disk", identities[1]);
        for _ in 0..2 {
            let scanned = f.s.scan().await;
            assert_eq!((scanned.held, scanned.removed), (1, 0), "{identities:?}: {scanned:?}");
            f.s.clock.advance(A_DAY);
        }
    }
}

#[tokio::test]
async fn a_held_file_put_back_beside_the_drive_is_held_no_more() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.film("Disk", "Ronin (1998)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    assert_eq!(f.s.scan().await.held, 2);
    // A copy of it, in a folder of the location's own disk.
    f.film("Disk", "Heat (1995)");
    let scanned = f.s.scan().await;
    assert_eq!((scanned.returned, scanned.held), (1, 1), "{scanned:?}");
    f.delete("Disk", "Heat (1995)");
    assert_eq!(f.s.scan().await.held, 1);
    assert!(!f.s.works().await.iter().any(|w| w.starts_with("Heat")), "hidden, as any file deleted there");
}

#[tokio::test]
async fn a_deleted_file_copied_back_to_its_drive_stays_hidden_until_its_whole() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.film("Disk", "Ronin (1998)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.delete("Disk", "Heat (1995)");
    f.s.scan().await;
    assert_eq!(f.holding().await, (false, 1));
    f.film("Disk", "Heat (1995)");
    let heat = f.s.media.path().join("Disk/Heat (1995)/Heat (1995).mkv");
    let now = std::time::UNIX_EPOCH + Duration::from_millis(u64::try_from(f.s.context.now_ms()).unwrap());
    std::fs::File::options().write(true).open(heat).unwrap().set_modified(now).unwrap();
    f.s.scan().await;
    assert_eq!(f.holding().await, (false, 1), "still being copied");
    f.s.clock.advance(Duration::from_secs(61));
    f.s.scan().await;
    assert_eq!(f.holding().await, (false, 0));
    f.unplug("Disk", "a");
    assert_eq!(f.s.scan().await.held, 2);
}

#[tokio::test]
async fn a_drive_away_doesnt_hold_whats_deleted_beside_it() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Kept", "Tenet (2020)");
    for n in 0..30 {
        f.film("Disk", &format!("Film {n} (2001)"));
    }
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    f.delete("Kept", "Tenet (2020)");
    let scanned = f.s.scan().await;
    assert_eq!((scanned.missing, scanned.held, scanned.holding), (31, 30, false), "{scanned:?}");
    assert_eq!((f.holding().await, f.held_for().await), ((true, 31), (30, false)));
    assert!(!f.s.works().await.iter().any(|w| w.starts_with("Tenet")), "hidden at once");
    f.s.clock.advance(A_DAY);
    let scanned = f.s.scan().await;
    assert_eq!((scanned.removed, scanned.held), (1, 30), "{scanned:?}");
}

#[tokio::test]
async fn a_drive_there_without_most_of_its_files_has_them_held() {
    let f = fixture().await;
    for n in 0..200 {
        f.film("Kept", &format!("Kept {n} (2001)"));
    }
    for n in 0..30 {
        f.film("Disk", &format!("Film {n} (2001)"));
    }
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    for n in 1..30 {
        f.delete("Disk", &format!("Film {n} (2001)"));
    }
    assert_eq!(f.s.scan().await.held, 29, "few of the location's, but most of the drive's");
    assert_eq!((f.holding().await, f.held_for().await), ((true, 29), (0, true)), "the drive is there");
    f.s.clock.advance(A_DAY);
    let scanned = f.s.scan().await;
    assert_eq!((scanned.removed, scanned.held), (0, 29), "{scanned:?}");
}

#[tokio::test]
async fn files_gone_with_a_drive_and_many_beside_it_are_told_apart() {
    let f = fixture().await;
    for n in 0..30 {
        f.film("Kept", &format!("Kept {n} (2001)"));
    }
    f.film("Disk", "Heat (1995)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    for n in 1..30 {
        f.delete("Kept", &format!("Kept {n} (2001)"));
    }
    f.s.scan().await;
    assert_eq!((f.holding().await, f.held_for().await), ((true, 30), (1, true)));
}

#[tokio::test]
async fn an_administrator_forgets_the_files_held_for_a_drive() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    f.s.scan().await;
    let forgotten = f.s.catalog.forget_missing(f.s.library, f.s.location, &scan::names(&f.s.context)).await.unwrap();
    assert_eq!(forgotten, Some(1));
    assert_eq!(f.holding().await, (false, 0));
    assert_eq!(f.s.works().await, ["Alien (1979): 1/1"]);
    f.s.scan().await;
    assert_eq!(f.s.catalog.location_drives(f.s.location).await.unwrap(), [], "nothing was last seen on it");
    // Back after all, its files are new.
    f.plug("Disk", "a", Some("a"));
    assert_eq!(f.s.scan().await.added, 1);
}

#[tokio::test]
async fn files_on_a_drive_in_a_drive_are_the_inner_ones() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.film("Disk/Inner", "Ronin (1998)");
    f.mount("Disk", Some("a"));
    f.mount("Disk/Inner", Some("b"));
    f.s.scan().await;
    f.unplug("Disk/Inner", "b");
    assert_eq!(f.s.scan().await.held, 1);
    let works = f.s.works().await;
    assert_eq!(works, ["Alien (1979): 1/1", "Heat (1995): 1/1", "Ronin (1998): 1/0"]);
    f.unplug("Disk", "a");
    assert_eq!(f.s.scan().await.held, 2, "both away");
}

#[tokio::test]
async fn a_scan_stopped_early_has_kept_the_drive_of_what_it_added() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.film("Disk", "Ronin (1998)");
    f.mount("Disk", Some("a"));
    f.s.scanner.set_batch_files(1);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let stop = || calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 5;
    let scanned = f.s.scanner.scan(f.s.location, stop).await.unwrap();
    assert!(scanned.stopped && scanned.added > 0, "{scanned:?}");
    f.unplug("Disk", "a");
    let scanned = f.s.scan().await;
    assert!(scanned.missing > 0 && scanned.held == scanned.missing, "{scanned:?}");
}

#[tokio::test]
async fn a_recording_made_on_a_drive_is_held_with_its_other_files() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    // Finished since that scan, so no scan has seen it there.
    let recorded = FileFacts {
        path: "Disk/Recorded.ts".to_owned(),
        size: 10_000,
        modified: Some(0),
        version: None,
        fingerprint: None,
    };
    let mut tx = f.s.db.write().await.unwrap();
    let heat = sqlx::query_scalar("SELECT id FROM works WHERE title = 'Heat'").fetch_one(&mut *tx).await.unwrap();
    f.s.catalog.add_recorded_copy(&mut tx, f.s.location, &recorded, heat).await.unwrap();
    tx.commit().await.unwrap();
    f.unplug("Disk", "a");
    let scanned = f.s.scan().await;
    assert_eq!((scanned.missing, scanned.held), (2, 2), "{scanned:?}");
}

#[tokio::test]
async fn a_drive_back_is_found_without_a_scan_asked_for() {
    for identity in [Some("a"), None] {
        let f = fixture().await;
        f.film("Kept", "Alien (1979)");
        f.film("Disk", "Heat (1995)");
        f.film("Disk", "Ronin (1998)");
        f.mount("Disk", identity);
        f.s.scan().await;
        let watcher = Watcher::new(f.s.context.clone(), f.s.catalog.clone(), f.s.connections.clone());
        let source = f.shelf().at(f.s.media.path().to_str().unwrap()).unwrap();
        // Built, not run: what a look queues is taken off again.
        let jobs = jobs::Jobs::builder(f.s.context.clone(), f.s.db.clone()).build();
        let back = async || {
            watcher.look(f.s.location, source.as_ref(), &jobs).await.unwrap();
            let queued = jobs.list(10).await.unwrap();
            for job in &queued {
                jobs.cancel(job.id).await.unwrap();
            }
            !queued.is_empty()
        };
        assert!(!back().await, "it's there");

        f.unplug("Disk", "a");
        f.s.scan().await;
        assert!(!back().await, "away, and no folder");
        // Another drive in its place, with a film by the same name.
        f.s.file("Disk/Heat (1995)/Heat (1995).mkv", 5);
        assert!(!back().await, "another drive");

        // Back, though one of its files was deleted meanwhile.
        std::fs::remove_dir_all(f.s._dir.path().join("a/Heat (1995)")).unwrap();
        f.plug("Disk", "a", identity);
        let write = async |sql: &'static str| {
            let mut tx = f.s.db.write().await.unwrap();
            sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
            tx.commit().await.unwrap();
        };
        write("CREATE TRIGGER refuse_job BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT, 'refused'); END").await;
        assert!(!back().await, "none can be queued");
        write("DROP TRIGGER refuse_job").await;
        assert!(back().await, "{identity:?}");
        assert!(!back().await, "once, whatever its scan makes of it");
        assert_eq!(f.s.scan().await.returned, 1);

        // Away and back again with no look between, one is queued again.
        f.s.clock.advance(Duration::from_secs(60));
        f.unplug("Disk", "a");
        f.s.scan().await;
        f.plug("Disk", "a", identity);
        assert!(back().await, "{identity:?} again");
    }
}

#[tokio::test]
async fn the_watcher_queues_a_scan_when_a_drive_is_back() {
    let f = fixture().await;
    f.film("Kept", "Alien (1979)");
    f.film("Disk", "Heat (1995)");
    f.mount("Disk", Some("a"));
    f.s.scan().await;
    f.unplug("Disk", "a");
    f.s.scan().await;
    f.plug("Disk", "a", Some("a"));
    let watcher = Watcher::new(f.s.context.clone(), f.s.catalog.clone(), f.s.connections.clone());
    // Built, not run: the test looks at what's queued.
    let jobs = jobs::Jobs::builder(f.s.context.clone(), f.s.db.clone()).build();
    // This source sends no events, so only the look can queue one.
    let (_stop, stopping) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(watcher.run(jobs.clone(), stopping));
    let queued = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Some(job) = jobs.list(10).await.unwrap().into_iter().find(|j| j.kind == SCAN_LOCATION) {
                return job.subject;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    assert_eq!(queued.await.expect("no scan was queued"), f.s.location.to_string());
    running.abort();
}
