//! The suite every backend passes (sources.md#rules-for-the-rest-of-the-server):
//! walking, reading ranges, and changes after files are added, rewritten,
//! renamed and removed. A backend's tests give it a [`Fixture`], and call
//! [`run`]. A new backend is done when it passes.
//!
//! What only some backends can be asked (links that lead outside, a root
//! that goes away) is each backend's own tests'.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::TryStreamExt;
use integrations::BoxFuture;

use crate::{Change, Cursor, Entry, EntryKind, Source, SourceError, SourcePath};

/// A backend's store, emptied for the suite, that it can change from
/// outside the source.
pub trait Fixture: Send + Sync {
    /// A source at an empty root.
    fn source(&self) -> Arc<dyn Source>;
    /// Writes a file, making the folders it's in.
    fn put<'a>(&'a self, path: &'a str, data: &'a [u8]) -> BoxFuture<'a, ()>;
    /// Moves a file, making the folders it goes to.
    fn rename<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, ()>;
    /// Removes a file.
    fn remove<'a>(&'a self, path: &'a str) -> BoxFuture<'a, ()>;
}

/// Runs the whole suite. Panics, saying what failed.
pub async fn run(fixture: &dyn Fixture) {
    let source = fixture.source();
    starts_empty(&*source).await;
    walks(fixture, &*source).await;
    reads(fixture, &*source).await;
    follows_changes(fixture, &*source).await;
}

fn path(path: &str) -> SourcePath {
    SourcePath::new(path).unwrap_or_else(|err| panic!("{path:?}: {err}"))
}

/// Bytes that differ from one offset to the next, so a range read from
/// the wrong place shows.
fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| ((i % 251) as u8).wrapping_add(seed)).collect()
}

async fn listing(source: &dyn Source, under: &SourcePath) -> BTreeMap<SourcePath, Entry> {
    let entries: Vec<Entry> =
        source.walk(under).try_collect().await.unwrap_or_else(|err| panic!("walking {under:?}: {err}"));
    let mut by_path = BTreeMap::new();
    for entry in entries {
        assert!(entry.path.is_within(under) && entry.path != *under, "{:?} isn't under {under:?}", entry.path);
        if let Some(earlier) = by_path.insert(entry.path.clone(), entry) {
            panic!("{:?} was listed twice", earlier.path);
        }
    }
    by_path
}

async fn read_all(source: &dyn Source, file: &SourcePath, range: Option<std::ops::Range<u64>>) -> Vec<u8> {
    let stream =
        source.read(file, range.clone()).await.unwrap_or_else(|err| panic!("reading {file:?} {range:?}: {err}"));
    let chunks: Vec<_> = stream.try_collect().await.unwrap_or_else(|err| panic!("reading {file:?} {range:?}: {err}"));
    chunks.concat()
}

async fn starts_empty(source: &dyn Source) {
    assert!(listing(source, &SourcePath::root()).await.is_empty(), "the fixture's root isn't empty");
    let root = source.stat(&SourcePath::root()).await.unwrap_or_else(|err| panic!("the root: {err}"));
    assert!(root.is_some_and(|root| root.kind == EntryKind::Folder), "the root isn't a folder");
}

const HEAT: &str = "Movies/Heat (1995)/Heat (1995).mkv";
const AMELIE: &str = "Movies/Amélie (2001)/Amélie (2001).mkv";
const PILOT: &str = "Shows/Severance/Season 01/Severance S01E01.mkv";

async fn walks(fixture: &dyn Fixture, source: &dyn Source) {
    fixture.put(HEAT, &pattern(300_000, 0)).await;
    fixture.put(AMELIE, &pattern(1_000, 1)).await;
    fixture.put(PILOT, &pattern(5, 2)).await;

    let all = listing(source, &SourcePath::root()).await;
    let kinds: Vec<(&str, EntryKind)> = all.values().map(|entry| (entry.path.as_str(), entry.kind)).collect();
    use EntryKind::{File, Folder};
    assert_eq!(
        kinds,
        [
            ("Movies", Folder),
            ("Movies/Amélie (2001)", Folder),
            (AMELIE, File),
            ("Movies/Heat (1995)", Folder),
            (HEAT, File),
            ("Shows", Folder),
            ("Shows/Severance", Folder),
            ("Shows/Severance/Season 01", Folder),
            (PILOT, File),
        ],
        "the walk"
    );
    let heat = &all[&path(HEAT)];
    assert_eq!(heat.size, 300_000, "the size walked");
    assert_eq!(all[&path("Movies")].size, 0, "a folder's size");

    let movies = listing(source, &path("Movies")).await;
    assert_eq!(movies.len(), 4, "the walk under Movies: {:?}", movies.keys().collect::<Vec<_>>());
    assert!(listing(source, &path("Movies/Heat (1995)")).await.contains_key(&path(HEAT)));

    let stat = source.stat(&path(HEAT)).await.unwrap_or_else(|err| panic!("stat: {err}"));
    assert_eq!(stat.as_ref(), Some(heat), "stat and the walk agree");
    let folder = source.stat(&path("Shows/Severance")).await.unwrap_or_else(|err| panic!("stat: {err}"));
    assert_eq!(folder.map(|entry| entry.kind), Some(Folder));
    for missing in ["Movies/Ronin (1998)", "Shows/Severance/Season 02/x.mkv"] {
        let stat = source.stat(&path(missing)).await.unwrap_or_else(|err| panic!("stat {missing}: {err}"));
        assert_eq!(stat, None, "{missing} isn't there");
    }
}

async fn reads(fixture: &dyn Fixture, source: &dyn Source) {
    let heat = path(HEAT);
    let data = pattern(300_000, 0);
    assert_eq!(read_all(source, &heat, None).await, data, "the whole file");
    assert_eq!(read_all(source, &heat, Some(0..65_536)).await, data[..65_536], "the first 64 KiB");
    assert_eq!(read_all(source, &heat, Some(234_464..300_000)).await, data[234_464..], "the last 64 KiB");
    assert_eq!(read_all(source, &heat, Some(1_000..1_001)).await, data[1_000..1_001], "one byte");
    assert_eq!(read_all(source, &heat, Some(299_990..400_000)).await, data[299_990..], "a range past the end");
    assert!(read_all(source, &heat, Some(300_000..300_010)).await.is_empty(), "a range from the end");
    assert!(read_all(source, &heat, Some(5..5)).await.is_empty(), "an empty range");
    assert!(
        matches!(source.read(&heat, Some(std::ops::Range { start: 10, end: 5 })).await, Err(SourceError::BadRange)),
        "a backwards range is refused"
    );
    assert!(
        matches!(source.read(&path("Movies/nothing.mkv"), None).await, Err(SourceError::NotFound)),
        "reading what isn't there"
    );
    assert_eq!(read_all(source, &path(AMELIE), None).await, pattern(1_000, 1), "a name with an accent");
    let ends = [0..65_536, 234_464..300_000, 299_990..400_000, 300_000..300_010, 0..10];
    let read = source.read_ranges(&heat, &ends, 65_536).await.unwrap_or_else(|err| panic!("reading ends: {err}"));
    let want = [&data[..65_536], &data[234_464..], &data[299_990..], &[][..], &data[..10]];
    assert_eq!(read, want.map(<[u8]>::to_vec), "ranges at one open, as each is read alone");
    let most = source.read_ranges(&heat, &ends[..1], 100).await.unwrap_or_else(|err| panic!("reading: {err}"));
    assert_eq!(most, [data[..100].to_vec()], "no more of each than asked");
    assert!(
        matches!(
            source.read_ranges(&heat, &[0..1, std::ops::Range { start: 10, end: 5 }], 10).await,
            Err(SourceError::BadRange)
        ),
        "a backwards range among them is refused"
    );
    assert!(
        matches!(source.read_ranges(&path("Movies/nothing.mkv"), &ends, 10).await, Err(SourceError::NotFound)),
        "reading the ranges of what isn't there"
    );

    fixture.put(PILOT, &pattern(7, 3)).await;
    assert_eq!(read_all(source, &path(PILOT), None).await, pattern(7, 3), "a file rewritten");
}

/// What the source says is there, by following its changes from `cursor`.
async fn follow(source: &dyn Source, cursor: Option<Cursor>, known: &mut BTreeMap<SourcePath, Entry>) -> Cursor {
    let mut cursor = cursor;
    for _ in 0..10_000 {
        let changes = source.changes(cursor.clone()).await.unwrap_or_else(|err| panic!("changes: {err}"));
        if changes.reset {
            known.clear();
        }
        for change in changes.entries {
            match change {
                Change::Upsert(entry) => {
                    known.insert(entry.path.clone(), entry);
                }
                Change::Remove(gone) => {
                    known.retain(|path, _| !path.is_within(&gone));
                }
            }
        }
        if !changes.more {
            return changes.next;
        }
        cursor = Some(changes.next);
    }
    panic!("the changes never ended");
}

async fn follows_changes(fixture: &dyn Fixture, source: &dyn Source) {
    let mut known = BTreeMap::new();
    let cursor = follow(source, None, &mut known).await;
    assert_eq!(known, listing(source, &SourcePath::root()).await, "the first changes are the whole listing");
    let pilot = known[&path(PILOT)].clone();

    fixture.put("Movies/Ronin (1998)/Ronin (1998).mkv", &pattern(10, 4)).await;
    fixture.put(PILOT, &pattern(70, 5)).await;
    fixture.rename(AMELIE, "Movies/Amélie (2001)/Amélie.mkv").await;
    fixture.remove(HEAT).await;

    let cursor = follow(source, Some(cursor), &mut known).await;
    assert_eq!(known, listing(source, &SourcePath::root()).await, "the changes after adds, a rename and a removal");
    assert!(known.contains_key(&path("Movies/Ronin (1998)/Ronin (1998).mkv")), "the file added");
    assert!(known.contains_key(&path("Movies/Amélie (2001)/Amélie.mkv")), "the file renamed");
    assert!(!known.contains_key(&path(AMELIE)), "the file renamed, gone from where it was");
    assert!(!known.contains_key(&path(HEAT)), "the file removed");
    let rewritten = &known[&path(PILOT)];
    assert_eq!(rewritten.size, 70, "the file rewritten");
    assert!(
        pilot.version.is_none() || rewritten.version != pilot.version,
        "the file rewritten keeps its version: {:?}",
        rewritten.version
    );

    let _ = follow(source, Some(cursor), &mut known).await;
    assert_eq!(known, listing(source, &SourcePath::root()).await, "no changes");
    let files = known.values().filter(|entry| entry.kind == EntryKind::File).count();
    assert_eq!(files, 3, "the files left");
    let names: Vec<_> = known.keys().map(SourcePath::as_str).collect();
    assert!(names.iter().all(|name| !name.is_empty()), "the root isn't an entry");
}
