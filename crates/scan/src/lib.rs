//! Scanning ([scanning.md](../../../specs/scanning.md)): bringing a
//! location's files up to date in the catalog. A scan lists the location,
//! compares what it finds with what the catalog has, reads new and changed
//! files once they've settled, tells what their names say, and hands them
//! to the catalog to group into copies (steps 1 to 5 of
//! scanning.md#a-files-way-in).
//!
//! So far: movie libraries, by a full listing, with files' names and
//! fingerprints. The transcoder's probe, sidecars (NFOs, artwork,
//! subtitles), extras and watching for changes follow.

mod fingerprint;
pub mod media;
pub mod names;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use catalog::{Catalog, CatalogError, FileFacts, Guess, KnownFile, Move, NewPart, Placed};
use context::Context;
use futures_util::StreamExt;
use integrations::Connections;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError};
use sources_api::{Entry, EntryKind, MAX_LISTING, Source, SourceError, SourcePath};
use uuid::Uuid;

use crate::media::Found;

/// The job that scans one location; its subject is the location's id.
pub const SCAN_LOCATION: &str = "scan.location";

/// How long a new or changed file's size and time must stay the same before
/// it's read: one still being copied or downloaded waits
/// (scanning.md#finding-changes).
pub const SETTLE: Duration = Duration::from_secs(60);

/// More files than this missing, and more than a fifth of a location's, may
/// be the location going rather than its files: none is removed
/// (scanning.md#finding-changes).
const MANY_MISSING: usize = 20;

/// How far ahead of the server's clock a file's time may be and still be
/// the time it's being written at, by a share's clock that runs fast.
const CLOCK_SKEW: i64 = 10 * 60 * 1000;

/// How soon a location found offline is looked at again.
pub const OFFLINE_AGAIN: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error("the location's connection isn't open")]
    NotOpen,
    #[error("the location's connection has no files to read")]
    NotASource,
    #[error("the location can't be listed: {0}")]
    Source(#[from] SourceError),
}

/// What a scan did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scanned {
    /// Files added, as new copies or parts of one.
    pub added: usize,
    pub changed: usize,
    /// Files that went from one path and came at another.
    pub moved: usize,
    /// Files the source no longer has, and ones it has again.
    pub missing: usize,
    pub returned: usize,
    /// Files missing long enough to be removed.
    pub removed: u64,
    /// New or changed files left for later: still being written.
    pub settling: usize,
    /// Folders that couldn't be read: their files weren't taken for gone.
    pub unreadable: usize,
    /// The location's root couldn't be read: nothing was changed.
    pub offline: bool,
    /// So many files are missing that none was removed.
    pub holding: bool,
    /// It stopped early, as asked.
    pub stopped: bool,
}

/// A job a scan queues when it added or changed files: work it leaves to
/// other parts (probing, matching), by their job's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowUp {
    /// Its subject is the scanned location.
    Location(&'static str),
    /// Its subject is the location's library.
    Library(&'static str),
}

/// Scans locations, and runs [`SCAN_LOCATION`] jobs.
pub struct Scanner {
    context: Context,
    catalog: Catalog,
    connections: Connections,
    follow_ups: Vec<FollowUp>,
}

impl Scanner {
    pub fn new(context: Context, catalog: Catalog, connections: Connections) -> Arc<Self> {
        Self::with_follow_ups(context, catalog, connections, Vec::new())
    }

    /// One whose jobs queue `follow_ups` after a scan that added, changed,
    /// moved or found again any file.
    pub fn with_follow_ups(
        context: Context,
        catalog: Catalog,
        connections: Connections,
        follow_ups: Vec<FollowUp>,
    ) -> Arc<Self> {
        Arc::new(Self { context, catalog, connections, follow_ups })
    }

    /// Queues the follow-ups of a scan of `location`, as new files' work.
    /// A failure is logged: the follow-ups' own schedules catch up.
    async fn follow_up(&self, job: &JobCx, location: Uuid) {
        let library = match self.catalog.scan_target(location).await {
            Ok(Some(target)) => target.library,
            Ok(None) => return,
            Err(err) => {
                tracing::error!(%location, "a scan's follow-ups can't be queued: {err}");
                return;
            }
        };
        for follow_up in &self.follow_ups {
            let (kind, subject) = match follow_up {
                FollowUp::Location(kind) => (kind, location),
                FollowUp::Library(kind) => (kind, library),
            };
            if let Err(err) = job.queue(kind, &subject.to_string(), Class::New).await {
                tracing::error!(%location, kind, "a scan's follow-up can't be queued: {err}");
            }
        }
    }

    /// Scans `location`; `stop` says when to stop early. A location that's
    /// gone, or whose library isn't of a kind scanned yet, scans as
    /// nothing.
    pub async fn scan(&self, location: Uuid, stop: impl Fn() -> bool) -> Result<Scanned, ScanError> {
        let mut scanned = Scanned::default();
        let Some(target) = self.catalog.scan_target(location).await? else {
            return Ok(scanned);
        };
        if target.kind != "movies" {
            return Ok(scanned);
        }
        let Some(open) = self.connections.get(target.connection) else {
            // Its works can't be played meanwhile; a retry finds it open.
            self.catalog.set_reachable(location, false).await?;
            return Err(ScanError::NotOpen);
        };
        let backend = sources_api::source_of(open.as_ref()).ok_or(ScanError::NotASource)?;
        let source = backend.at(&target.root)?;

        let Some(listing) = list(source.as_ref()).await? else {
            self.catalog.set_reachable(location, false).await?;
            scanned.offline = true;
            return Ok(scanned);
        };
        scanned.unreadable = listing.unreadable.len();

        let now = self.now_ms();
        let settled_before = now.saturating_sub(i64::try_from(SETTLE.as_millis()).unwrap_or(i64::MAX));
        // A time far in the future (a wrong clock, an archive's) never
        // settles by waiting: it's taken as settled.
        let unsettled = |entry: &Entry| {
            entry
                .modified
                .is_some_and(|modified| modified > settled_before && modified <= now.saturating_add(CLOCK_SKEW))
        };
        let known = self.catalog.location_files(location).await?;
        // An unmounted share reads as an empty folder: a location with
        // files that lists nothing at all is offline, not emptied.
        if listing.empty && known.iter().any(|k| !k.missing) {
            self.catalog.set_reachable(location, false).await?;
            scanned.offline = true;
            return Ok(scanned);
        }
        let mut by_path: HashMap<&str, &KnownFile> = known.iter().map(|k| (k.path.as_str(), k)).collect();
        let mut new = Vec::new();
        let mut returned = Vec::new();
        for entry in &listing.movies {
            if stop() {
                scanned.stopped = true;
                return Ok(scanned);
            }
            match by_path.remove(entry.path.as_str()) {
                Some(k) if k.size == size_of(entry) && k.version == entry.version && k.modified == entry.modified => {
                    if k.missing {
                        returned.push(k.id);
                    }
                }
                Some(k) => {
                    if unsettled(entry) {
                        scanned.settling += 1;
                        continue;
                    }
                    let Some(fingerprint) = read_fingerprint(source.as_ref(), entry).await else { continue };
                    // Only its version moved (a chmod): what it holds is
                    // known still.
                    // A file finished in place (preallocated, its ends
                    // fetched first) has a new time: read again.
                    let same = k.size == size_of(entry)
                        && k.modified == entry.modified
                        && k.fingerprint.as_deref() == Some(fingerprint.as_slice());
                    self.catalog.file_changed(k.id, &facts(entry, Some(fingerprint)), same).await?;
                    if !same {
                        scanned.changed += 1;
                    }
                    if k.missing {
                        returned.push(k.id);
                    }
                }
                None if unsettled(entry) => scanned.settling += 1,
                None => new.push(entry),
            }
        }
        // What's left wasn't found: gone, unless it's under what couldn't
        // be read this time, or already missing.
        let gone: Vec<&KnownFile> = by_path
            .into_values()
            .filter(|k| !k.missing)
            .filter(|k| !listing.unreadable.iter().any(|folder| path_within(&k.path, folder)))
            .collect();
        let mut gone_by_print: HashMap<(Vec<u8>, i64), Uuid> =
            gone.iter().filter_map(|k| Some(((k.fingerprint.clone()?, k.size), k.id))).collect();

        let max_year = self.max_year();
        let gone_by_id: HashMap<Uuid, &KnownFile> = gone.iter().map(|k| (k.id, *k)).collect();
        let mut moves: Vec<(&KnownFile, ReadFile<'_>)> = Vec::new();
        let mut stacks: BTreeMap<String, Vec<ReadFile<'_>>> = BTreeMap::new();
        for entry in new {
            if stop() {
                // Before anything's taken for gone: what it hasn't read
                // yet may be a gone file, moved.
                scanned.stopped = true;
                return Ok(scanned);
            }
            let Some(fingerprint) = read_fingerprint(source.as_ref(), entry).await else { continue };
            let name = names::parse_movie(entry.path.as_str(), max_year);
            let file = ReadFile { entry, name, fingerprint };
            match gone_by_print.remove(&(file.fingerprint.clone(), size_of(entry))).and_then(|id| gone_by_id.get(&id)) {
                Some(k) => moves.push((k, file)),
                None => stacks.entry(names::stack_key(entry.path.as_str())).or_default().push(file),
            }
        }

        let moved: HashSet<Uuid> = moves.iter().map(|(k, _)| k.id).collect();
        // What went and didn't move is missing, before anything's placed:
        // a disc written again under another name takes its place.
        let missing: Vec<Uuid> = gone.iter().map(|k| k.id).filter(|id| !moved.contains(id)).collect();
        self.catalog.set_reachable(location, true).await?;
        self.catalog.files_missing(&missing).await?;
        self.catalog.files_returned(&returned).await?;
        let mut replaced: HashSet<Uuid> = HashSet::new();

        // The copies of each stack already known, for a disc that comes
        // later or is renamed into it.
        let mut known_stacks: HashMap<String, Vec<Uuid>> = HashMap::new();
        for k in &known {
            if let Some(copy) = k.copy
                && k.position.is_some_and(|position| position > 0)
                && !moved.contains(&k.id)
            {
                let copies = known_stacks.entry(names::stack_key(&k.path)).or_default();
                if !copies.contains(&copy) {
                    copies.push(copy);
                }
            }
        }

        // A copy of several parts moves whole when all those that were
        // there moved, to one stack: its folder renamed. One disc renamed
        // alone leaves it, for the stack its new name is in.
        let missing_now: HashSet<Uuid> = missing.iter().copied().collect();
        let returned_now: HashSet<Uuid> = returned.iter().copied().collect();
        // Each copy's parts in all, and those there before this scan's
        // moves (back this scan counts as there).
        let mut parts_of: HashMap<Uuid, (usize, usize)> = HashMap::new();
        for k in &known {
            if let Some(copy) = k.copy {
                let entry = parts_of.entry(copy).or_default();
                entry.0 += 1;
                if (!k.missing || returned_now.contains(&k.id)) && !missing_now.contains(&k.id) {
                    entry.1 += 1;
                }
            }
        }
        let mut moved_of: HashMap<Uuid, MovedParts> = HashMap::new();
        for (k, file) in &moves {
            if let Some(copy) = k.copy {
                let entry = moved_of.entry(copy).or_default();
                entry.stacks.insert(names::stack_key(file.entry.path.as_str()));
                entry.places.push((k.id, file.name.part.map_or(0, i64::from)));
            }
        }
        let mut renumbered: HashSet<Uuid> = HashSet::new();
        for (k, file) in moves {
            let of = k.copy.and_then(|copy| Some((copy, parts_of.get(&copy)?, moved_of.get(&copy)?)));
            let whole = of.is_some_and(|(_, (all, there), moved)| {
                *all > 1 && moved.places.len() == *there && moved.stacks.len() == 1
            });
            // The copy's new places, given with its first part to move.
            let renumber = match of {
                Some((copy, _, moved)) if whole && renumbered.insert(copy) => moved.places.clone(),
                _ => Vec::new(),
            };
            let key = names::stack_key(file.entry.path.as_str());
            let into = match file.name.part {
                Some(_) => known_stacks.get(&key).cloned().unwrap_or_default(),
                None => Vec::new(),
            };
            let how = Move { whole, position: file.name.part.map_or(0, i64::from), into, renumber };
            let guess = guess(&file.name);
            let went = self.catalog.file_moved(k.id, &facts(file.entry, Some(file.fingerprint)), &guess, &how).await?;
            replaced.extend(went.replaced);
            if how.position > 0 {
                let copies = known_stacks.entry(key).or_default();
                if !copies.contains(&went.copy) {
                    copies.push(went.copy);
                }
            }
        }
        scanned.moved = moved.len();

        for (key, mut files) in stacks {
            files.sort_by_key(|file| file.name.part);
            let into = if files.iter().all(|file| file.name.part.is_some()) {
                known_stacks.get(&key).cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            if !into.is_empty() {
                for file in files {
                    let guess = guess(&file.name);
                    let part = file.part();
                    let mut placed = false;
                    for copy in &into {
                        match self.catalog.add_part(location, *copy, part.clone()).await? {
                            Placed::Taken => continue,
                            Placed::Added => {}
                            Placed::Replaced(id) => {
                                replaced.insert(id);
                            }
                        }
                        placed = true;
                        break;
                    }
                    if !placed {
                        self.catalog.add_copy(location, vec![part], &guess).await?;
                    }
                    scanned.added += 1;
                }
                continue;
            }
            // Stacked only when every file is a part, each a different
            // one; else each is a copy of its own.
            let parts: HashSet<Option<u32>> = files.iter().map(|file| file.name.part).collect();
            if files.len() > 1 && (parts.len() != files.len() || parts.contains(&None)) {
                for file in files {
                    let guess = guess(&file.name);
                    self.catalog.add_copy(location, vec![file.part()], &guess).await?;
                    scanned.added += 1;
                }
                continue;
            }
            let Some(first) = files.first().map(|file| guess(&file.name)) else { continue };
            scanned.added += files.len();
            let parts = files.into_iter().map(ReadFile::part).collect();
            self.catalog.add_copy(location, parts, &first).await?;
        }

        // Replaced files went: no longer missing.
        scanned.missing = missing.iter().filter(|id| !replaced.contains(id)).count();
        scanned.returned = returned.len();
        let still_missing =
            known.iter().filter(|k| k.missing && !returned_now.contains(&k.id) && !replaced.contains(&k.id)).count();
        let absent = scanned.missing + still_missing;
        if absent > MANY_MISSING && absent * 5 > known.len() {
            // A share half mounted, a disk going: what's there plays, what
            // isn't shows so, and none is removed until it's back (or,
            // later, an administrator says it's gone).
            tracing::warn!(%location, absent, "so many files are missing that none is removed");
            scanned.holding = true;
        } else {
            scanned.removed = self.catalog.remove_missing(location).await?;
        }
        Ok(scanned)
    }

    fn now_ms(&self) -> i64 {
        let since = self.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default();
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    }

    /// The latest year a name's year may be; one later is a title's
    /// (`Blade Runner 2049`). Next year, as films are named a year ahead.
    fn max_year(&self) -> i32 {
        let secs = self.context.clock().now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let years = i32::try_from(secs / 31_556_952).unwrap_or(0);
        1970_i32.saturating_add(years).saturating_add(1)
    }
}

impl Handler for Scanner {
    fn kind(&self) -> &'static str {
        SCAN_LOCATION
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Ok(location) = job.subject.parse::<Uuid>() else {
                return Err(JobError::give_up("the subject isn't a location's id"));
            };
            let scanned = match self.scan(location, || job.should_stop()).await {
                Ok(scanned) => scanned,
                Err(ScanError::Catalog(err)) => return Err(JobError::retry(format!("the catalog failed: {err}"))),
                // Trying again finds the same.
                Err(
                    err @ (ScanError::NotASource
                    | ScanError::Source(SourceError::TooMany | SourceError::BadRoot(_) | SourceError::Path(_))),
                ) => return Err(JobError::give_up(err.to_string())),
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            tracing::info!(
                %location,
                added = scanned.added,
                changed = scanned.changed,
                moved = scanned.moved,
                missing = scanned.missing,
                returned = scanned.returned,
                removed = scanned.removed,
                settling = scanned.settling,
                unreadable = scanned.unreadable,
                offline = scanned.offline,
                holding = scanned.holding,
                "a location was scanned"
            );
            // What it wrote stands even when it stopped early.
            if scanned.added + scanned.changed + scanned.moved + scanned.returned > 0 {
                self.follow_up(&job, location).await;
            }
            if scanned.stopped {
                // Nothing to go on from: the next run compares again, and
                // what this one wrote is known by then.
                job.checkpoint(b"").await?;
                return Ok(Done::Stopped);
            }
            if scanned.offline {
                // Until watching and the daily walk: looked at again soon.
                return Ok(Done::After(OFFLINE_AGAIN));
            }
            if scanned.settling > 0 {
                return Ok(Done::After(SETTLE));
            }
            Ok(Done::Finished)
        })
    }
}

/// Queues scans of `locations`: `Waiting` when someone asked, `Upkeep` for
/// a library's first.
pub async fn queue(jobs: &jobs::Jobs, locations: &[Uuid], class: Class) -> Result<(), db::DbError> {
    for location in locations {
        jobs.queue(SCAN_LOCATION, &location.to_string(), class, class == Class::Waiting).await?;
    }
    Ok(())
}

/// A location's media files, and the folders under it that couldn't be
/// read.
struct Listing {
    movies: Vec<Entry>,
    unreadable: Vec<SourcePath>,
    /// Nothing at all was found under the root.
    empty: bool,
}

/// Lists a location; `None` when its root can't be read.
async fn list(source: &dyn Source) -> Result<Option<Listing>, ScanError> {
    let root = SourcePath::root();
    let mut walk = source.walk(&root);
    let mut files = Vec::new();
    let mut ignored = Vec::new();
    let mut unreadable = Vec::new();
    let mut seen = 0_usize;
    let mut seen_any = 0_usize;
    while let Some(found) = walk.next().await {
        // What's under a folder a scan leaves out isn't counted, or warned
        // of when it can't be read.
        let folder = match &found {
            Ok(entry) => entry.path.parent(),
            Err(SourceError::Unreadable { path, .. }) => Some(path.clone()),
            Err(_) => None,
        };
        if folder.is_some_and(|folder| folder.names().any(media::left_out_folder)) {
            continue;
        }
        seen += 1;
        if seen > MAX_LISTING {
            return Err(SourceError::TooMany.into());
        }
        match found {
            Ok(entry) if entry.path.as_str().is_empty() => {}
            Ok(entry) if entry.kind == EntryKind::File => {
                if entry.path.name() == Some(media::IGNORE_FILE) {
                    ignored.push(entry.path.parent().unwrap_or_else(SourcePath::root));
                } else {
                    files.push(entry);
                }
            }
            Ok(_) => seen_any += 1,
            Err(SourceError::Offline(_)) => return Ok(None),
            Err(SourceError::Unreadable { path, err }) => {
                tracing::warn!(%path, "a folder in a location can't be read: {err}");
                unreadable.push(path);
            }
            // Anything else leaves the listing in doubt: nothing is taken
            // for gone from it.
            Err(err) => return Err(err.into()),
        }
    }
    let empty = files.is_empty() && seen_any == 0 && unreadable.is_empty();
    let movies = files
        .into_iter()
        .filter(|entry| matches!(media::movie_file(&entry.path, entry.size, &ignored), Some(Found::Movie)))
        .collect();
    Ok(Some(Listing { movies, unreadable, empty }))
}

async fn read_fingerprint(source: &dyn Source, entry: &Entry) -> Option<Vec<u8>> {
    match fingerprint::fingerprint(source, &entry.path, entry.size).await {
        Ok(fingerprint) => Some(fingerprint),
        Err(err) => {
            // Gone since the listing, or unreadable: the next scan sees.
            tracing::warn!(path = %entry.path, "a file can't be read: {err}");
            None
        }
    }
}

fn path_within(path: &str, folder: &SourcePath) -> bool {
    SourcePath::new(path).is_ok_and(|path| path.is_within(folder))
}

fn size_of(entry: &Entry) -> i64 {
    i64::try_from(entry.size).unwrap_or(i64::MAX)
}

fn facts(entry: &Entry, fingerprint: Option<Vec<u8>>) -> FileFacts {
    FileFacts {
        path: entry.path.as_str().to_owned(),
        size: size_of(entry),
        modified: entry.modified,
        version: entry.version.clone(),
        fingerprint,
    }
}

/// The parts of a copy that moved in a scan: the stacks their new names
/// are in, and each one's new place.
#[derive(Default)]
struct MovedParts {
    stacks: HashSet<String>,
    places: Vec<(Uuid, i64)>,
}

/// A new file, read: what its name says, and its fingerprint.
struct ReadFile<'a> {
    entry: &'a Entry,
    name: names::MovieName,
    fingerprint: Vec<u8>,
}

impl ReadFile<'_> {
    /// It as a part of a new copy, at its place in its stack.
    fn part(self) -> NewPart {
        NewPart { position: self.name.part.map_or(0, i64::from), file: facts(self.entry, Some(self.fingerprint)) }
    }
}

fn guess(name: &names::MovieName) -> Guess {
    let mut ids = Vec::new();
    if let Some(tmdb) = name.tmdb_id {
        ids.push(("tmdb", tmdb.to_string()));
    }
    if let Some(imdb) = &name.imdb_id {
        ids.push(("imdb", imdb.clone()));
    }
    Guess { kind: "movie", title: name.title.clone(), year: name.year, ids, edition: name.edition.clone() }
}
