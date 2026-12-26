//! Scanning ([scanning.md](../../../specs/scanning.md)): bringing a
//! location's files up to date in the catalog. A scan lists the location,
//! compares what it finds with what the catalog has, reads new and changed
//! files once they've settled, tells what their names say, and hands them
//! to the catalog to group into copies (steps 1 to 5 of
//! scanning.md#a-files-way-in).
//!
//! So far: movie libraries, by a full listing, with files' names,
//! fingerprints, NFOs ([`nfo`]), pictures ([`artwork`]) and subtitle files
//! ([`subtitles`]), when a location's watch nudges ([`watch`]), on its
//! walk's schedule, and when asked. Extras follow.
//!
//! Each scan says when it starts and ends ([`Scanner::changes`]), for the
//! event stream ([api.md](../../../specs/api.md#events)), and how far it
//! has got while it runs ([`Scanner::progress`]): the files found, read and
//! grouped (scanning.md#progress).

// No `unsafe` but the test build's counting allocator (Cargo.toml).
#![cfg_attr(not(test), forbid(unsafe_code))]

pub mod artwork;
mod drives;
pub mod episodes;
mod fingerprint;
#[cfg(test)]
mod fuzz;
mod kinds;

/// Library kinds the scanner can read, in catalog order.
pub fn scanned_kinds() -> impl Iterator<Item = &'static str> {
    catalog::KINDS.iter().copied().filter(|kind| kinds::Kind::of(kind).is_some())
}

mod languages;
pub mod media;
pub mod names;
pub mod nfo;
pub mod subtitles;
pub mod watch;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use catalog::{
    ArtworkSidecar, Catalog, CatalogError, FileFacts, Group, GroupFile, GroupPart, KnownFile, LocalFields, Moves,
    Named, NfoSidecar,
};
use context::{Context, Listeners};
use drives::{Drives, Mounted};
use futures_util::StreamExt;
use integrations::Connections;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError};
use kinds::{Kind, Name};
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
/// be the location going rather than its files: none is removed or hidden
/// (scanning.md#finding-changes).
const MANY_MISSING: usize = 20;

/// Whether `absent` files missing of a location's `known` are so many that
/// it may be the location going rather than its files: none is removed,
/// and they show as missing rather than hidden.
fn holds(absent: usize, known: usize) -> bool {
    absent > MANY_MISSING && absent * 5 > known
}

/// How far ahead of the server's clock a file's time may be and still be
/// the time it's being written at, by a share's clock that runs fast.
const CLOCK_SKEW: i64 = 10 * 60 * 1000;

/// New files a scan reads before it puts those it can in their copies,
/// so a library fills in as it's read (scanning.md#a-files-way-in).
const BATCH_FILES: usize = 200;

/// How long a scan reads before it puts what it can in copies, at most,
/// in milliseconds.
const BATCH_MS: i64 = 15_000;

/// New files whose fingerprints a scan reads at once, in the reading's
/// order, at most (and no more than the source wants at once): a disk
/// array's disks each seek for one, and one disk orders the seeks it's
/// given (scanning.md#a-files-way-in).
const READ_AT_ONCE: usize = 8;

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
    /// Files whose NFO came, changed or went.
    pub nfos: usize,
    /// Files whose pictures came, changed or went.
    pub artwork: usize,
    /// Files whose subtitle files came, changed or went.
    pub subtitles: usize,
    /// Files the source no longer has, and ones it has again.
    pub missing: usize,
    pub returned: usize,
    /// Files missing long enough to be removed.
    pub removed: u64,
    /// New or changed files left for later: still being written.
    pub settling: usize,
    /// Folders that couldn't be read: their files weren't taken for gone.
    pub unreadable: usize,
    /// Of those, the ones the location's last scan could read: failures
    /// to record, where the rest were recorded before.
    pub newly_unreadable: Vec<String>,
    /// The location's root couldn't be read: nothing was changed.
    pub offline: bool,
    /// So many files are missing that none was removed.
    pub holding: bool,
    /// Missing files held for the drive they're on, which is away.
    pub held: usize,
    /// It stopped early, as asked.
    pub stopped: bool,
    /// It was its location's first scan, and read it to the end.
    pub first: bool,
    /// Files it knew were put in copies again, or what plays of them
    /// changed without any going or coming back: its location went offline
    /// or came back, or began or stopped holding what's missing.
    pub shown_otherwise: bool,
}

impl Scanned {
    /// Whether nothing a page of titles shows can have changed: only a
    /// scan that did all it had to can say so. Names every field, so one
    /// added is weighed here too.
    fn changed_nothing(&self) -> bool {
        let &Self {
            added,
            changed,
            moved,
            nfos,
            artwork,
            subtitles,
            missing,
            returned,
            removed,
            stopped,
            first,
            shown_otherwise,
            // Settings alone shows these, or the others tell what came of them.
            settling: _,
            unreadable: _,
            newly_unreadable: _,
            offline: _,
            holding: _,
            held: _,
        } = self;
        [added, changed, moved, nfos, artwork, subtitles, missing, returned].iter().all(|&files| files == 0)
            && removed == 0
            && !(stopped || first || shown_otherwise)
    }
}

/// A scan wrote what NFOs say (a work's rating among it), by its location
/// and the location's library: told as they're written, before the scan
/// reads pictures and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NfosWritten {
    pub library: Uuid,
    pub location: Uuid,
}

/// A scan starting or ending, by its location and the location's library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanChange {
    pub library: Uuid,
    pub location: Uuid,
    /// Whether it started (true) or ended (false), however it ended.
    pub running: bool,
    /// At its end: whether it wrote what NFOs say and told it
    /// ([`NfosWritten`]), so what follows that has been told already.
    /// Always false at its start.
    pub nfos_told: bool,
    /// At its end: the libraries whose titles it may have changed, its own
    /// and those that hold any of the same titles, which may have lost a
    /// copy with it. None when it changed nothing, and at its start.
    pub titles: Vec<Uuid>,
}

/// How far a running scan has got (scanning.md#progress): the files its
/// listing found, those it has to read (new or changed) and has read, and
/// those in their copies, which is every file found once it's done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgress {
    pub library: Uuid,
    pub location: Uuid,
    /// When it began, in milliseconds since 1970.
    pub started: i64,
    /// Whether it's its location's first: no scan has read it to the end
    /// yet. Said only once its listing has found it there, so a location
    /// offline at each try isn't having one.
    pub first: bool,
    /// Whether its listing is done and every file it has to read is
    /// counted, so `found` and `to_read` are all there is.
    pub listed: bool,
    pub found: u64,
    pub to_read: u64,
    pub read: u64,
    pub grouped: u64,
    /// When the first file was read, in milliseconds since 1970: the
    /// reading's pace counts from there.
    pub reading_since: Option<i64>,
}

/// The scans running, by their location.
#[derive(Default)]
struct Progresses(std::sync::Mutex<HashMap<Uuid, ScanProgress>>);

impl Progresses {
    fn change(&self, location: Uuid, change: impl FnOnce(&mut ScanProgress)) {
        let mut all = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(progress) = all.get_mut(&location) {
            change(progress);
        }
    }
}

/// Says a scan ended when it's dropped, so a scan that fails, stops or
/// panics still says so, and its progress goes.
struct Running<'a> {
    listeners: &'a Listeners<ScanChange>,
    progresses: &'a Progresses,
    nfos_told: &'a NfosTold,
    /// What its end says: of titles, those it may change, until it's known
    /// to have changed nothing.
    change: ScanChange,
}

/// The locations whose running scan has told it wrote NFOs.
#[derive(Default)]
struct NfosTold(std::sync::Mutex<std::collections::HashSet<Uuid>>);

impl NfosTold {
    fn insert(&self, location: Uuid) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(location);
    }

    fn take(&self, location: Uuid) -> bool {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&location)
    }
}

impl<'a> Running<'a> {
    fn start(scanner: &'a Scanner, library: Uuid, location: Uuid, started: i64) -> Self {
        let progress = ScanProgress {
            library,
            location,
            started,
            first: false,
            listed: false,
            found: 0,
            to_read: 0,
            read: 0,
            grouped: 0,
            reading_since: None,
        };
        scanner.progresses.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(location, progress);
        let change = ScanChange { library, location, running: true, nfos_told: false, titles: Vec::new() };
        // Left from a scan that panicked as it ended.
        scanner.nfos_told.take(location);
        scanner.listeners.send(change.clone());
        Self {
            listeners: &scanner.listeners,
            progresses: &scanner.progresses,
            nfos_told: &scanner.nfos_told,
            change: ScanChange { titles: vec![library], ..change },
        }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.progresses.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.change.location);
        let nfos_told = self.nfos_told.take(self.change.location);
        let titles = std::mem::take(&mut self.change.titles);
        self.listeners.send(ScanChange { running: false, nfos_told, titles, ..self.change });
    }
}

/// A job a scan queues when it added or changed files: work it leaves to
/// other parts (probing, matching), by their job's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowUp {
    /// Its subject is the scanned location.
    Location(&'static str),
    /// Its subject is the location's library.
    Library(&'static str),
    /// A job of the whole server's, without a subject.
    Server(&'static str),
    /// A job of the whole server's, without a subject, queued as upkeep
    /// once a location's first scan reads it to the end: measuring the
    /// database again, which the scan has filled.
    AfterFirst(&'static str),
}

/// Scans locations, and runs [`SCAN_LOCATION`] jobs.
pub struct Scanner {
    context: Context,
    catalog: Catalog,
    connections: Connections,
    follow_ups: Vec<FollowUp>,
    /// Where pictures beside files are stored; without it, they aren't
    /// read.
    blobs: Option<metadata::Blobs>,
    listeners: Listeners<ScanChange>,
    /// Told as a scan has written what NFOs say.
    nfos_written: Listeners<NfosWritten>,
    nfos_told: NfosTold,
    progresses: Progresses,
    /// New files read before a batch is put in copies: [`BATCH_FILES`],
    /// but for tests.
    batch_files: std::sync::atomic::AtomicUsize,
    /// What a location's scan holds of its storage, once it's known.
    storage: std::sync::OnceLock<jobs::StorageClaims>,
}

impl Scanner {
    pub fn new(context: Context, catalog: Catalog, connections: Connections) -> Arc<Self> {
        Self::with_follow_ups(context, catalog, connections, Vec::new(), None)
    }

    /// One whose jobs queue `follow_ups` after a scan that added, changed,
    /// moved or found again any file, and that stores pictures beside
    /// files in `blobs`.
    pub fn with_follow_ups(
        context: Context,
        catalog: Catalog,
        connections: Connections,
        follow_ups: Vec<FollowUp>,
        blobs: Option<metadata::Blobs>,
    ) -> Arc<Self> {
        Arc::new(Self {
            context,
            catalog,
            connections,
            follow_ups,
            blobs,
            listeners: Listeners::default(),
            nfos_written: Listeners::default(),
            nfos_told: NfosTold::default(),
            progresses: Progresses::default(),
            batch_files: std::sync::atomic::AtomicUsize::new(BATCH_FILES),
            storage: std::sync::OnceLock::new(),
        })
    }

    /// What a location's scan holds of the storage its files are on, as
    /// seek previews and probes of it do: a scan has the disk to itself
    /// (scanning.md#a-files-way-in). Without it, a scan holds nothing.
    pub fn set_storage(&self, storage: jobs::StorageClaims) {
        let _ = self.storage.set(storage);
    }

    /// Puts what's read in copies every `files` new files: for tests of
    /// batches smaller than [`BATCH_FILES`]; never in the server.
    #[cfg(feature = "test-util")]
    pub fn set_batch_files(&self, files: usize) {
        self.batch_files.store(files.max(1), std::sync::atomic::Ordering::Relaxed);
    }

    /// A scan of `location` said to run, with no progress, until what's
    /// returned is dropped, when it's said to end: for tests of what reads
    /// the scans running.
    #[cfg(feature = "test-util")]
    pub fn pretend(&self, library: Uuid, location: Uuid) -> impl Drop + '_ {
        Running::start(self, library, location, self.context.now_ms())
    }

    /// How far each scan running now has got, by location.
    pub fn progress(&self) -> Vec<ScanProgress> {
        let all = self.progresses.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut running: Vec<ScanProgress> = all.values().copied().collect();
        running.sort_by_key(|p| (p.started, p.location));
        running
    }

    /// A file read: its progress moves on, and the reading's pace counts
    /// from the first.
    fn read_one(&self, location: Uuid, grouped: bool) {
        let now = self.context.now_ms();
        self.progresses.change(location, |p| {
            p.read += 1;
            if grouped {
                p.grouped += 1;
            }
            p.reading_since.get_or_insert(now);
        });
    }

    /// Each scan's start and end from now on, of the kinds of library
    /// scanned, in order, none missed.
    pub fn changes(&self) -> tokio::sync::mpsc::UnboundedReceiver<ScanChange> {
        self.listeners.listen()
    }

    /// Each time a scan has written what NFOs say from now on, as soon as
    /// it has: a rating an NFO changed is checked against what plays then
    /// (accounts.md#limits), not once the scan ends.
    pub fn nfos_written(&self) -> tokio::sync::mpsc::UnboundedReceiver<NfosWritten> {
        self.nfos_written.listen()
    }

    /// Tells [`Scanner::nfos_written`] of a location's NFOs written, and
    /// marks its scan's end as told ([`ScanChange::nfos_told`]).
    fn tell_nfos_written(&self, library: Uuid, location: Uuid) {
        self.nfos_told.insert(location);
        self.nfos_written.send(NfosWritten { library, location });
    }

    /// Queues the follow-ups of a scan of `location`, as new files' work:
    /// all of them when `files` changed, else only the server's (fetching
    /// pictures). A failure is logged: the follow-ups' own schedules catch
    /// up. `going_on`, as a batch goes in, leaves out the location's own
    /// (probing it): it would wait for the disk the scan holds, and want it
    /// as New, stopping a scan of a worse class.
    async fn follow_up(&self, job: &JobCx, location: Uuid, files: bool, going_on: bool) {
        let library = match self.catalog.scan_target(location).await {
            Ok(Some(target)) => target.library,
            Ok(None) => return,
            Err(err) => {
                tracing::error!(%location, "a scan's follow-ups can't be queued: {err}");
                return;
            }
        };
        for follow_up in &self.follow_ups {
            // As the scan ends, one of the location's that gave way to it
            // waits no longer, files found or not: what it waited for is
            // done.
            if let FollowUp::Location(kind) = follow_up
                && !going_on
                && let Err(err) = job.jobs().hurry(kind, Some(&location.to_string())).await
            {
                tracing::error!(%location, kind, "a scan's follow-up can't be hurried: {err}");
            }
            // Queued only as a first scan ends, below.
            if matches!(follow_up, FollowUp::AfterFirst(_)) {
                continue;
            }
            if !files && !matches!(follow_up, FollowUp::Server(_)) {
                continue;
            }
            if going_on && matches!(follow_up, FollowUp::Location(_)) {
                continue;
            }
            let (kind, subject) = match follow_up {
                FollowUp::Location(kind) => (kind, location.to_string()),
                FollowUp::Library(kind) => (kind, library.to_string()),
                FollowUp::Server(kind) | FollowUp::AfterFirst(kind) => (kind, String::new()),
            };
            if let Err(err) = job.queue(kind, &subject, Class::New).await {
                tracing::error!(%location, kind, "a scan's follow-up can't be queued: {err}");
            }
        }
    }

    /// Queues the follow-ups of a location's first scan, read to the end,
    /// as upkeep. A failure is logged: their own schedules catch up.
    async fn after_first(&self, job: &JobCx, location: Uuid) {
        for follow_up in &self.follow_ups {
            if let FollowUp::AfterFirst(kind) = follow_up
                && let Err(err) = job.queue(kind, "", Class::Upkeep).await
            {
                tracing::error!(%location, kind, "a first scan's follow-up can't be queued: {err}");
            }
        }
    }

    /// Scans `location`; `stop` says when to stop early. A location that's
    /// gone, or whose library isn't of a kind scanned yet, scans as
    /// nothing.
    pub async fn scan(&self, location: Uuid, stop: impl Fn() -> bool) -> Result<Scanned, ScanError> {
        let mut scanned = Scanned::default();
        self.scan_into(location, None, stop, &mut scanned).await.map(|()| scanned)
    }

    /// [`Scanner::scan`], into `scanned`: what it did before an error is
    /// there too, as batches may have put files in copies by then. As a
    /// `job`, each batch put in copies queues the follow-ups, so their
    /// works are probed and matched as the scan goes on.
    async fn scan_into(
        &self,
        location: Uuid,
        job: Option<&JobCx>,
        stop: impl Fn() -> bool,
        scanned: &mut Scanned,
    ) -> Result<(), ScanError> {
        let result = self.scan_location(location, job, stop, scanned).await;
        // Titles in My List that the works read now are (by their files'
        // TMDB ids).
        if let Err(err) = self.catalog.tell_my_list_moves().await {
            tracing::warn!("My List's titles that arrived can't be told: {err}");
        }
        result
    }

    async fn scan_location(
        &self,
        location: Uuid,
        job: Option<&JobCx>,
        stop: impl Fn() -> bool,
        scanned: &mut Scanned,
    ) -> Result<(), ScanError> {
        let Some(target) = self.catalog.scan_target(location).await? else {
            return Ok(());
        };
        let Some(kind) = Kind::of(&target.kind) else {
            return Ok(());
        };
        let started = self.context.now_ms();
        let mut running = Running::start(self, target.library, location, started);
        // Before a title in two libraries loses its last file here, and
        // isn't in this one any more.
        running.change.titles = self.catalog.libraries_sharing(target.library).await;
        let result = self.read_location(&target, kind, started, job, stop, scanned).await;
        // Not open, nothing was read. Another failure may have come partway
        // through writing something.
        let known = matches!(result, Ok(()) | Err(ScanError::NotOpen));
        if known && scanned.changed_nothing() {
            running.change.titles.clear();
        } else {
            // And those that share what it added.
            running.change.titles.extend(self.catalog.libraries_sharing(target.library).await);
            running.change.titles.sort_unstable();
            running.change.titles.dedup();
        }
        result
    }

    /// [`Scanner::scan_location`], said to run.
    async fn read_location(
        &self,
        target: &catalog::ScanTarget,
        kind: Kind,
        started: i64,
        job: Option<&JobCx>,
        stop: impl Fn() -> bool,
        scanned: &mut Scanned,
    ) -> Result<(), ScanError> {
        let location = target.location;
        // The next walk counts from this one's start, whatever it finds.
        self.catalog.set_walked(location, started).await?;
        let Some(open) = self.connections.get(target.connection) else {
            // Its works can't be played meanwhile; a retry finds it open.
            scanned.shown_otherwise |= self.catalog.set_reachable(location, false).await?;
            return Err(ScanError::NotOpen);
        };
        let backend = sources_api::source_of(open.as_ref()).ok_or(ScanError::NotASource)?;
        let source = backend.at(&target.root)?;

        let Some(listing) = list(source.as_ref()).await? else {
            scanned.shown_otherwise |= self.catalog.set_reachable(location, false).await?;
            scanned.offline = true;
            return Ok(());
        };
        scanned.unreadable = listing.unreadable.len();
        let found = u64::try_from(listing.movies.len()).unwrap_or(u64::MAX);
        self.progresses.change(location, |p| p.found = found);

        let now = self.context.now_ms();
        let settled_before = now.saturating_sub(context::ms(SETTLE));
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
            scanned.shown_otherwise |= self.catalog.set_reachable(location, false).await?;
            scanned.offline = true;
            return Ok(());
        }
        // There: which folders couldn't be read is kept, those that just
        // became so said once. (Offline, above, says nothing of them.)
        let folders: Vec<String> = listing.unreadable.iter().map(|f| f.as_str().to_owned()).collect();
        scanned.newly_unreadable = self.catalog.set_unreadable(location, &folders).await?;
        // Which drives are there is kept before anything else is, so that a
        // new file is written with its drive.
        let known_drives = self.catalog.location_drives(location).await?;
        let mut on_drives = {
            let sizes: HashMap<&str, i64> = listing.movies.iter().map(|e| (e.path.as_str(), size_of(e))).collect();
            let new_id = || self.context.new_id();
            Drives::found(&listing.drives, &known_drives, &known, |path| sizes.get(path).copied(), new_id)
        };
        if !(known_drives.is_empty() && on_drives.there.is_empty()) {
            self.catalog.set_drives(location, &on_drives.there, &on_drives.changed).await?;
        }
        // Found there: a first scan says so now.
        let first = target.scanned_at.is_none();
        self.progresses.change(location, |p| p.first = first);
        let mut by_path: HashMap<&str, &KnownFile> = known.iter().map(|k| (k.path.as_str(), k)).collect();
        // Files with a copy, by it: which stacks each copy's files are in.
        let mut parts_of: HashMap<Uuid, usize> = HashMap::new();
        for copy in known.iter().filter_map(|k| k.copy) {
            *parts_of.entry(copy).or_default() += 1;
        }
        let mut new = Vec::new();
        let mut returned = Vec::new();
        for entry in &listing.movies {
            if stop() {
                scanned.stopped = true;
                return Ok(());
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
                    self.progresses.change(location, |p| p.to_read += 1);
                    let fingerprint = read_fingerprint(source.as_ref(), entry).await;
                    // Read or not, it's as done as it will be this time.
                    self.read_one(location, true);
                    let Some(fingerprint) = fingerprint else { continue };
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
        // Known files not listed: gone, or under a folder that couldn't be
        // read.
        let unlisted: HashSet<Uuid> = by_path.values().map(|k| k.id).collect();
        // What's left wasn't found: gone, unless it's under what couldn't
        // be read this time, or already missing.
        let gone: Vec<&KnownFile> = by_path
            .into_values()
            .filter(|k| !k.missing)
            .filter(|k| !listing.unreadable.iter().any(|folder| path_within(&k.path, folder)))
            .collect();
        // Those a new file may be, moved: the ones gone, and the ones held
        // for a drive that's away, which may be back at another folder.
        // The gone ones last, as the first choice among files alike.
        let movable: Vec<&KnownFile> = known
            .iter()
            .filter(|k| k.missing && k.drive.is_some() && unlisted.contains(&k.id))
            .chain(gone.iter().copied())
            .collect();
        let mut gone_by_print: HashMap<(Vec<u8>, i64), Uuid> =
            movable.iter().filter_map(|k| Some(((k.fingerprint.clone()?, k.size), k.id))).collect();

        // Read by folder, then name, whatever the listing's order: a
        // folder's own files together, and the same order each time.
        new.sort_by(|a, b| folder_and_name(a.path.as_str()).cmp(&folder_and_name(b.path.as_str())));
        let max_year = context::time::max_year(self.context.clock().now());
        let gone_by_id: HashMap<Uuid, &KnownFile> = movable.iter().map(|k| (k.id, *k)).collect();
        let mut moves: Vec<(&KnownFile, ReadFile<'_>)> = Vec::new();
        // New files held until everything's read: those of a stack key a
        // file the catalog has is in, or a gone file moved into.
        let mut stacks: BTreeMap<String, Vec<ReadFile<'_>>> = BTreeMap::new();
        // New files put in copies as reading goes: those of a stack key
        // only new files are in, none of them moved, so nothing still to
        // read changes how they group. Each key goes whole, once its last
        // file is read.
        let mut batch: BTreeMap<String, Vec<ReadFile<'_>>> = BTreeMap::new();
        // Only a scan with new files needs them: the known files by their
        // stack key, and the keys whose known files a batch can group new
        // ones with, as nothing the end does changes them: each listed
        // and not missing, its copy's files all in the key.
        let mut known_of: HashMap<String, Vec<&KnownFile>> = HashMap::new();
        let mut copy_keys: HashMap<Uuid, HashSet<String>> = HashMap::new();
        if !new.is_empty() {
            for k in &known {
                let key = kind.stack_key(&k.path);
                if let Some(copy) = k.copy {
                    copy_keys.entry(copy).or_default().insert(key.clone());
                }
                known_of.entry(key).or_default().push(k);
            }
        }
        let settled_keys: HashSet<&str> = known_of
            .iter()
            .filter(|(_, files)| {
                files.iter().all(|k| {
                    !k.missing
                        && !unlisted.contains(&k.id)
                        && k.copy.is_none_or(|c| copy_keys.get(&c).is_some_and(|keys| keys.len() == 1))
                })
            })
            .map(|(key, _)| key.as_str())
            .collect();
        let keys: Vec<String> = new.iter().map(|entry| kind.stack_key(entry.path.as_str())).collect();
        // Where each key's last new file is in the reading.
        let last_of: HashMap<&str, usize> = keys.iter().enumerate().map(|(n, key)| (key.as_str(), n)).collect();
        let mut moved_into: HashSet<&str> = HashSet::new();
        let one_movie = one_movie_folders(kind, &listing.movies, max_year);
        let listed = ListedNfos { by_path: &listing.nfos, one_movie: &one_movie, kind, max_year };
        let mut nfos = Nfos::default();
        let mut replaced: HashSet<Uuid> = HashSet::new();
        let mut moving = Moves::default();
        let batching = Batching {
            source: source.as_ref(),
            listed: &listed,
            unsettled: &unsettled,
            root: &target.root,
            kind,
            max_year,
            location,
            known_of: &known_of,
            parts_of: &parts_of,
        };
        let batch_files = self.batch_files.load(std::sync::atomic::Ordering::Relaxed);
        let mut since_batch = 0_usize;
        let mut batch_at = self.context.now_ms();
        // A location found again is reachable once its gone files are
        // missing, at the end: before, their works would show as playable.
        let mut reachable = !gone.is_empty();
        // Files there as they were, and those left to settle, are as done
        // as they'll be: in their copies, or for a later scan.
        let new_count = u64::try_from(new.len()).unwrap_or(u64::MAX);
        // Everything it has to read is counted now: changed files as it
        // read them, new ones here.
        self.progresses.change(location, |p| {
            p.listed = true;
            p.to_read += new_count;
            p.grouped = p.found.saturating_sub(p.to_read).saturating_add(p.grouped);
        });
        // Fingerprints are read ahead, several at once, and taken in order.
        let at_once = READ_AT_ONCE.min(source.capabilities().max_concurrency).max(1);
        // By index, not reference: a closure over a reference isn't
        // general enough for the job's `Send` future.
        let (to_read, from) = (&new, source.as_ref());
        let mut reads = futures_util::stream::iter(0..new.len())
            .map(|n| async move {
                match to_read.get(n) {
                    Some(entry) => read_fingerprint(from, entry).await,
                    None => None,
                }
            })
            .buffered(at_once);
        for (n, &entry) in new.iter().enumerate() {
            let stopping = stop();
            // Enough read, or stopping: the keys read whole go in their
            // copies, so what was read isn't read again.
            if !batch.is_empty()
                && (stopping
                    || since_batch >= batch_files
                    || self.context.now_ms().saturating_sub(batch_at) >= BATCH_MS)
            {
                let done: Vec<String> = batch
                    .keys()
                    .filter(|key| last_of.get(key.as_str()).is_some_and(|last| *last < n))
                    .cloned()
                    .collect();
                if !done.is_empty() {
                    if !reachable {
                        scanned.shown_otherwise |= self.catalog.set_reachable(location, true).await?;
                        reachable = true;
                    }
                    let files: Vec<ReadFile<'_>> = done.iter().filter_map(|key| batch.remove(key)).flatten().collect();
                    self.place_new(&batching, &mut nfos, files, scanned, &mut replaced, &mut moving).await?;
                    if let Some(job) = job {
                        self.follow_up(job, location, true, true).await;
                    }
                    since_batch = 0;
                    batch_at = self.context.now_ms();
                }
            }
            if stopping {
                // Before anything's taken for gone: what it hasn't read
                // yet may be a gone file, moved. What's in copies stays.
                scanned.stopped = true;
                return Ok(());
            }
            let fingerprint = reads.next().await.flatten();
            // One that can't be read is left for the next scan: done, for
            // this one.
            self.read_one(location, fingerprint.is_none());
            since_batch += 1;
            let Some(fingerprint) = fingerprint else { continue };
            let name = kind.parse(entry.path.as_str(), max_year);
            let file = ReadFile { entry, name, fingerprint };
            let key = keys[n].as_str();
            match gone_by_print.remove(&(file.fingerprint.clone(), size_of(entry))).and_then(|id| gone_by_id.get(&id)) {
                Some(k) => {
                    moves.push((k, file));
                    // The key's new files group with the file moved in.
                    if moved_into.insert(key)
                        && let Some(read) = batch.remove(key)
                    {
                        stacks.entry(key.to_owned()).or_default().extend(read);
                    }
                }
                None if moved_into.contains(key) || (known_of.contains_key(key) && !settled_keys.contains(key)) => {
                    stacks.entry(key.to_owned()).or_default().push(file);
                }
                None => batch.entry(key.to_owned()).or_default().push(file),
            }
        }
        // The rest of the batch is read whole now: it goes in, stopping or
        // not.
        if !batch.is_empty() {
            if !reachable {
                scanned.shown_otherwise |= self.catalog.set_reachable(location, true).await?;
            }
            let files: Vec<ReadFile<'_>> = std::mem::take(&mut batch).into_values().flatten().collect();
            self.place_new(&batching, &mut nfos, files, scanned, &mut replaced, &mut moving).await?;
        }
        if stop() {
            scanned.stopped = true;
            return Ok(());
        }

        let moved: HashSet<Uuid> = moves.iter().map(|(k, _)| k.id).collect();
        // What went and didn't move is missing, before anything else is
        // placed (no batch held a key a missing file is in): a disc written
        // again under another name takes its place.
        let missing: Vec<Uuid> = gone.iter().map(|k| k.id).filter(|id| !moved.contains(id)).collect();
        let missing_now: HashSet<Uuid> = missing.iter().copied().collect();
        let returned_now: HashSet<Uuid> = returned.iter().copied().collect();
        // Missing now, or before and still.
        let is_absent = |k: &KnownFile| missing_now.contains(&k.id) || (k.missing && !returned_now.contains(&k.id));

        // The NFO each file there takes now, read where it came or changed,
        // before anything else is written: a scan stopped here keeps its
        // batches' copies but takes nothing for gone. A file under a folder
        // that couldn't be read keeps its NFO.
        let present = known.iter().filter(|k| {
            !moved.contains(&k.id)
                && !is_absent(k)
                && !listing.unreadable.iter().any(|folder| path_within(&k.path, folder))
        });
        let looks = present
            .map(|k| (k.path.as_str(), Some(k)))
            .chain(moves.iter().map(|(k, file)| (file.entry.path.as_str(), Some(*k))))
            .chain(stacks.values().flatten().map(|file| (file.entry.path.as_str(), None)));
        for (path, k) in looks {
            if stop() {
                scanned.stopped = true;
                return Ok(());
            }
            nfos.look(source.as_ref(), &listed, path, k, &unsettled).await;
        }
        scanned.settling += nfos.settling.len();

        scanned.shown_otherwise |= self.catalog.set_reachable(location, true).await?;
        // Those back first, so that a hold ending doesn't hide them.
        self.catalog.files_returned(&returned).await?;
        let still_missing: HashSet<Uuid> = known.iter().filter(|k| is_absent(k)).map(|k| k.id).collect();
        let back: Vec<_> = on_drives.returning.iter().copied().filter(|(id, _)| !still_missing.contains(id)).collect();
        self.catalog.set_drive_of(&back).await?;
        // Whether so many are missing that they're held, as far as is known
        // now (a file written again in a missing one's place may still take
        // it, below): before they're marked, so held files never hide.
        let absent: Vec<&KnownFile> = known.iter().filter(|k| is_absent(k) && !moved.contains(&k.id)).collect();
        // Files moved onto a drive are there, as those listed on it are.
        for (_, file) in &moves {
            on_drives.count(file.entry.path.as_str());
        }
        // Those on a drive that's away are held for it, and don't count
        // toward the location's own hold.
        let held = on_drives.held(&absent, holds);
        let let_go: Vec<Uuid> = absent
            .iter()
            .filter(|k| k.drive.is_some() && !held.contains(&k.id))
            .filter(|k| !listing.unreadable.iter().any(|folder| path_within(&k.path, folder)))
            .map(|k| k.id)
            .collect();
        self.catalog.let_go(&let_go).await?;
        scanned.shown_otherwise |= !let_go.is_empty();
        let others: Vec<Uuid> = absent.iter().map(|k| k.id).filter(|id| !held.contains(id)).collect();
        let others_absent = |replaced: &HashSet<Uuid>| others.iter().filter(|id| !replaced.contains(id)).count();
        let others_known = known.len().saturating_sub(held.len());
        scanned.shown_otherwise |=
            self.catalog.set_holding(location, holds(others_absent(&replaced), others_known)).await?;
        self.catalog.files_missing(&missing).await?;
        scanned.moved = moved.len();

        // Every file there now, by the stack its name puts it in; and the
        // copies of missing files, by theirs.
        let in_stack = |k: &KnownFile| {
            k.position.is_some_and(|p| p > 0) && k.copy.is_some_and(|c| parts_of.get(&c).is_some_and(|n| *n > 1))
        };
        let mut there: Vec<There> = Vec::new();
        let mut missing_copies: HashMap<(String, bool), Vec<Uuid>> = HashMap::new();
        // The stacks files moved into or out of, or new files came to.
        let mut touched: BTreeSet<String> = BTreeSet::new();
        for (k, file) in &moves {
            touched.extend([&k.path, file.entry.path.as_str()].map(|path| kind.stack_key(path)));
            moving.files.extend((!file.name.same_title(&kind.parse(&k.path, max_year))).then_some(k.id));
        }
        touched.extend(stacks.values().flatten().map(|file| kind.stack_key(file.entry.path.as_str())));
        // A file whose NFO now names another work, title or edition is
        // grouped again.
        for k in &known {
            if nfos.regroups(k) {
                touched.insert(kind.stack_key(&k.path));
            }
        }
        scanned.shown_otherwise |= !touched.is_empty();
        for k in &known {
            if touched.is_empty() || moved.contains(&k.id) {
                // Nothing to group again; or it's placed below.
            } else if is_absent(k) {
                // One held for its drive is as it was there: nothing written
                // elsewhere takes its place.
                if let Some(copy) = k.copy.filter(|_| !held.contains(&k.id)) {
                    let at = (kind.stack_key(&k.path), k.position.is_some_and(|p| p > 0));
                    missing_copies.entry(at).or_default().push(copy);
                }
            } else {
                there.push(There::known(kind, k, in_stack(k), max_year, nfos.now(&k.path, k.nfo.as_ref())));
            }
        }
        for (k, file) in moves {
            // A disc renamed within its stack, not out of it, keeps its place.
            let stays = in_stack(k) && kind.stack_key(&k.path) == kind.stack_key(file.entry.path.as_str());
            let nfo = nfos.now(file.entry.path.as_str(), k.nfo.as_ref());
            there.push(There::moved(kind, k, file, stays, nfo));
        }
        for file in stacks.into_values().flatten() {
            let nfo = nfos.now(file.entry.path.as_str(), None);
            there.push(There::new(kind, file, nfo));
        }

        let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut by_copy: HashMap<Uuid, Vec<usize>> = HashMap::new();
        for (n, file) in there.iter().enumerate() {
            by_key.entry(file.key.as_str()).or_default().push(n);
            if let Some(copy) = file.copy {
                by_copy.entry(copy).or_default().push(n);
            }
        }
        // Stacks touched, with those that share a copy with them, grouped
        // again together.
        let mut done: HashSet<String> = HashSet::new();
        for start in &touched {
            if done.contains(start) {
                continue;
            }
            let mut keys = vec![start.clone()];
            done.insert(start.clone());
            let mut at = 0;
            while let Some(key) = keys.get(at).cloned() {
                at += 1;
                // The copies of its files, and of its missing files.
                let copies =
                    by_key
                        .get(key.as_str())
                        .into_iter()
                        .flatten()
                        .filter_map(|&n| there[n].copy)
                        .chain([true, false].iter().flat_map(|stack| {
                            missing_copies.get(&(key.clone(), *stack)).into_iter().flatten().copied()
                        }))
                        .collect::<Vec<_>>();
                for copy in copies {
                    for &m in by_copy.get(&copy).into_iter().flatten() {
                        if done.insert(there[m].key.clone()) {
                            keys.push(there[m].key.clone());
                        }
                    }
                }
            }
            let mut groups = Vec::new();
            for key in &keys {
                let files: Vec<&There> = by_key.get(key.as_str()).into_iter().flatten().map(|&n| &there[n]).collect();
                groups.extend(group(key, &files, &missing_copies));
            }
            for group in &mut groups {
                kinds::name_from_location(&mut group.guess, &target.root, max_year);
            }
            // A copy goes first to the files that stayed in it, then to
            // those that moved, which leave theirs before new files look
            // for one.
            groups.sort_by_key(|g| {
                let stayed = g.parts.iter().any(|p| {
                    matches!(p.file, GroupFile::Known { moved: None, .. } | GroupFile::Known { renamed: false, .. })
                });
                let known = g.parts.iter().any(|p| matches!(p.file, GroupFile::Known { .. }));
                (!stayed, !known)
            });
            if groups.is_empty() {
                continue;
            }
            let regrouped = self.catalog.regroup(location, &groups, &[], &mut moving).await?;
            let placed = groups
                .iter()
                .flat_map(|g| &g.parts)
                .filter(|p| matches!(p.file, GroupFile::New(_) | GroupFile::Known { moved: Some(_), .. }))
                .count();
            let placed = u64::try_from(placed).unwrap_or(u64::MAX);
            self.progresses.change(location, |p| p.grouped = p.grouped.saturating_add(placed).min(p.found));
            scanned.added += regrouped.added;
            replaced.extend(regrouped.replaced);
        }

        // Every file found is in its copy now, or left for a later scan.
        self.progresses.change(location, |p| p.grouped = p.found);

        // What NFOs say is written once their files are in their copies.
        if !nfos.changed.is_empty() {
            let ids: HashMap<String, Uuid> = if nfos.changed.values().any(|c| c.file.is_none()) {
                self.catalog.location_files(location).await?.into_iter().map(|k| (k.path, k.id)).collect()
            } else {
                HashMap::new()
            };
            let name_of = names(&self.context);
            for (path, change) in &nfos.changed {
                let Some(file) = change.file.or_else(|| ids.get(path).copied()) else { continue };
                let (nfo, fields) = match &change.now {
                    Some(read) => (Some(&read.sidecar), read.fields.as_ref()),
                    None => (None, None),
                };
                // Those written before one fails are told of too.
                if let Err(err) = self.catalog.set_nfo(file, nfo, fields, &name_of, &mut moving).await {
                    if scanned.nfos > 0 {
                        self.tell_nfos_written(target.library, location);
                    }
                    return Err(err.into());
                }
                scanned.nfos += 1;
            }
            if scanned.nfos > 0 {
                self.tell_nfos_written(target.library, location);
            }
        }

        // Replaced files went: no longer missing.
        scanned.missing = missing.iter().filter(|id| !replaced.contains(id)).count();
        scanned.returned = returned.len();

        // The files there now, in their copies, for their sidecars.
        let files = self.catalog.location_files(location).await?;
        let there_now =
            |k: &&KnownFile| !k.missing && !listing.unreadable.iter().any(|folder| path_within(&k.path, folder));

        // Subtitle files beside them, by their names: the files are read
        // only when they play.
        let mut videos: HashMap<String, Vec<String>> = HashMap::new();
        for entry in &listing.movies {
            let (folder, name) = subtitles::split(entry.path.as_str());
            videos.entry(folder.to_owned()).or_default().push(subtitles::fold(subtitles::stem(name)));
        }
        let listed = subtitles::Listed { by_folder: &listing.subtitles, videos: &videos };
        let mut settling: HashSet<&str> = HashSet::new();
        for k in files.iter().filter(there_now) {
            if stop() {
                scanned.stopped = true;
                scanned.settling += settling.len();
                return Ok(());
            }
            let video = subtitles::stem(subtitles::split(&k.path).1);
            let mut now = Vec::new();
            for entry in subtitles::subtitles_for(&listed, &k.path) {
                let had = k.subtitles.iter().find(|s| s.path == entry.path.as_str());
                if unsettled(entry) {
                    // Still being written: what it had, until it settles.
                    settling.insert(entry.path.as_str());
                    now.extend(had.cloned());
                } else {
                    now.extend(subtitles::read_name(entry, video));
                }
            }
            if now != k.subtitles {
                self.catalog.set_subtitles(k.id, &now).await?;
                scanned.subtitles += 1;
            }
        }
        scanned.settling += settling.len();

        // Pictures beside them: one that came or changed is read, and its
        // work's chosen pictures follow.
        if let Some(blobs) = &self.blobs {
            let one_movie = one_movie_folders(kind, &listing.movies, max_year);
            let listed = artwork::Listed { by_stem: &listing.pictures, one_movie: &one_movie, kind, max_year };
            // A picture another file took as it is now isn't read again.
            let taken: HashMap<&str, &ArtworkSidecar> =
                files.iter().flat_map(|k| &k.artwork).map(|a| (a.path.as_str(), a)).collect();
            let mut pictures = artwork::Pictures::default();
            let mut settling: HashSet<&str> = HashSet::new();
            for k in files.iter().filter(there_now) {
                if stop() {
                    // What's written stands; the rest is for the next scan.
                    scanned.stopped = true;
                    scanned.settling += settling.len();
                    return Ok(());
                }
                let mut now: Vec<ArtworkSidecar> = Vec::new();
                for (kind, tried) in artwork::pictures_for(&listed, &k.path) {
                    let had: Vec<&ArtworkSidecar> = k.artwork.iter().filter(|a| a.kind == kind).collect();
                    // Each in turn until one is a picture; those that
                    // aren't are kept too, so they aren't read again. One
                    // that can't be read is passed over, unless the file
                    // had a picture of the kind to keep meanwhile.
                    let mut found = Vec::new();
                    let mut waits = false;
                    // A picture it had that's still there; one gone isn't
                    // kept.
                    let had_one = had.iter().any(|a| a.hash.is_some() && tried.iter().any(|t| artwork::same(a, t)));
                    for entry in tried {
                        let as_it_is =
                            had.iter().copied().find(|had| artwork::current(had, entry)).or_else(|| {
                                taken.get(entry.path.as_str()).copied().filter(|t| artwork::current(t, entry))
                            });
                        let read = match as_it_is {
                            Some(read) => Some(ArtworkSidecar { kind: kind.to_owned(), ..read.clone() }),
                            None if unsettled(entry) => {
                                settling.insert(entry.path.as_str());
                                None
                            }
                            None => pictures.read(source.as_ref(), blobs, kind, entry).await,
                        };
                        let Some(read) = read else {
                            if had_one || unsettled(entry) {
                                waits = true;
                                break;
                            }
                            continue;
                        };
                        let picture = read.hash.is_some();
                        found.push(read);
                        if picture {
                            break;
                        }
                    }
                    // One still being written, or that can't be read, leaves
                    // what the file had until the next scan, with what was
                    // read before it.
                    if waits {
                        let kept: Vec<ArtworkSidecar> =
                            had.into_iter().filter(|h| !found.iter().any(|f| f.path == h.path)).cloned().collect();
                        let mut kind: Vec<ArtworkSidecar> = found.into_iter().chain(kept).collect();
                        // Pictures first: the first is the one taken.
                        kind.sort_by_key(|a| a.hash.is_none());
                        now.extend(kind);
                    } else {
                        now.extend(found);
                    }
                }
                if now != k.artwork {
                    self.catalog.set_artwork(k.id, &now).await?;
                    scanned.artwork += 1;
                }
            }
            scanned.settling += settling.len();
        }
        let absent = others_absent(&replaced);
        let holding = holds(absent, others_known);
        scanned.shown_otherwise |= self.catalog.set_holding(location, holding).await?;
        if holding {
            // A share half mounted, a disk going: what's there plays, what
            // isn't shows as missing, and none is removed until it's back
            // or an administrator forgets them.
            tracing::warn!(%location, absent, "so many files are missing that none is removed");
            scanned.holding = true;
        } else {
            let name_of = names(&self.context);
            scanned.removed = self.catalog.remove_missing(location, &name_of).await?;
        }
        scanned.held = held.len();
        if !held.is_empty() {
            tracing::warn!(%location, held = held.len(), "files are held for a drive that's away");
        }
        // Read to the end: its first scan, if it was, is done.
        self.catalog.set_scanned(location, started).await?;
        scanned.first = first;
        Ok(())
    }

    /// Puts a batch of new files in their copies, with the known files of
    /// their stack keys ([`Batching::known_of`]): one call for the batch,
    /// each key's groups after the one before, as at the end, so a group
    /// finds the work the one before it made. What their NFOs rate them
    /// is written with them, in the same transaction, ahead of the rest of
    /// what NFOs say, which waits for the end: a title is never shown
    /// unrated meanwhile.
    async fn place_new(
        &self,
        b: &Batching<'_>,
        nfos: &mut Nfos,
        files: Vec<ReadFile<'_>>,
        scanned: &mut Scanned,
        replaced: &mut HashSet<Uuid>,
        moving: &mut Moves,
    ) -> Result<(), ScanError> {
        let keys: BTreeSet<String> = files.iter().map(|f| b.kind.stack_key(f.entry.path.as_str())).collect();
        let known: Vec<&KnownFile> = keys.iter().filter_map(|key| b.known_of.get(key)).flatten().copied().collect();
        for file in &files {
            nfos.look(b.source, b.listed, file.entry.path.as_str(), None, &b.unsettled).await;
        }
        for k in &known {
            nfos.look(b.source, b.listed, &k.path, Some(k), &b.unsettled).await;
        }
        let paths: Vec<String> = files.iter().map(|f| f.entry.path.as_str().to_owned()).collect();
        let placed = u64::try_from(files.len()).unwrap_or(u64::MAX);
        let in_stack = |k: &KnownFile| {
            k.position.is_some_and(|p| p > 0) && k.copy.is_some_and(|c| b.parts_of.get(&c).is_some_and(|n| *n > 1))
        };
        let there: Vec<There> = files
            .into_iter()
            .map(|file| {
                let nfo = nfos.now(file.entry.path.as_str(), None);
                There::new(b.kind, file, nfo)
            })
            .chain(
                known
                    .iter()
                    .map(|k| There::known(b.kind, k, in_stack(k), b.max_year, nfos.now(&k.path, k.nfo.as_ref()))),
            )
            .collect();
        let mut by_key: BTreeMap<&str, Vec<&There>> = BTreeMap::new();
        for file in &there {
            by_key.entry(file.key.as_str()).or_default().push(file);
        }
        let none = HashMap::new();
        let mut groups = Vec::new();
        for (key, files) in &by_key {
            let mut found = group(key, files, &none);
            for group in &mut found {
                kinds::name_from_location(&mut group.guess, b.root, b.max_year);
            }
            // A copy goes first to the files that are in it.
            found.sort_by_key(|g| !g.parts.iter().any(|p| matches!(p.file, GroupFile::Known { .. })));
            groups.extend(found);
        }
        // The ratings their NFOs give, with the files placed.
        let rated: Vec<(&str, &LocalFields)> = paths
            .iter()
            .filter_map(|path| Some((path.as_str(), nfos.fields(path).filter(|f| !f.content_ratings.is_empty())?)))
            .collect();
        if !groups.is_empty() {
            let regrouped = self.catalog.regroup(b.location, &groups, &rated, moving).await?;
            scanned.added += regrouped.added;
            replaced.extend(regrouped.replaced);
        }
        self.progresses.change(b.location, |p| p.grouped = p.grouped.saturating_add(placed).min(p.found));
        Ok(())
    }
}

/// Says what a scan did, for its record. One that changed nothing (a
/// walk that found the folder as it was, a location offline, files still
/// being written, folders that stay unreadable) found nothing to do:
/// re-scans every few minutes aren't kept as runs. A folder that has just
/// become unreadable is a failure, kept once: the location keeps which
/// its last scan couldn't read.
fn report_scan(job: &JobCx, s: &Scanned) {
    let parts = [
        (s.added as u64, "added", "added"),
        (s.changed as u64, "changed", "changed"),
        (s.moved as u64, "moved", "moved"),
        (s.returned as u64, "back", "back"),
        (s.removed, "removed", "removed"),
        (s.missing as u64, "missing", "missing"),
        (s.nfos as u64, "NFO read", "NFOs read"),
        (s.artwork as u64, "picture", "pictures"),
        (s.subtitles as u64, "subtitle", "subtitles"),
    ];
    let said: Vec<String> =
        parts.iter().filter(|(n, ..)| *n > 0).map(|(n, one, many)| jobs::counted(*n, one, many)).collect();
    let newly = s.newly_unreadable.len();
    // Files still being written, and folders that stay unreadable, are
    // found again by every re-scan: on their own they're nothing new.
    if said.is_empty() && newly == 0 {
        job.nothing_to_do();
        return;
    }
    job.done((s.added + s.changed + s.moved + s.returned) as u64);
    job.failed(newly as u64);
    job.skipped((s.settling + s.unreadable - newly) as u64);
    let mut notes: Vec<_> = (!said.is_empty()).then(|| format!("Files: {}", said.join(", "))).into_iter().collect();
    if s.settling > 0 {
        notes.push(jobs::counted(s.settling as u64, "file still being written", "files still being written"));
    }
    if let Some((first, more)) = s.newly_unreadable.split_first() {
        // Said alone by a scan that found nothing else.
        let cant = if notes.is_empty() { "Can't" } else { "can't" };
        notes.push(match more.len() {
            0 => format!("{cant} read {first}"),
            n => format!("{cant} read {first} and {}", jobs::counted(n as u64, "other folder", "other folders")),
        });
    }
    if let n @ 1.. = s.unreadable - newly {
        notes.push(jobs::counted(n as u64, "folder still unreadable", "folders still unreadable"));
    }
    job.summary(notes.join("; "));
}

impl Handler for Scanner {
    fn kind(&self) -> &'static str {
        SCAN_LOCATION
    }

    /// The storage of the location's files, as its seek previews and probes
    /// hold it: background readers wait while it's scanned.
    fn claims(&self, subject: &str) -> Vec<jobs::Claim> {
        match (self.storage.get(), subject.parse::<Uuid>()) {
            (Some(storage), Ok(location)) => storage(location),
            _ => Vec::new(),
        }
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Ok(location) = job.subject.parse::<Uuid>() else {
                return Err(JobError::give_up("the subject isn't a location's id"));
            };
            let mut scanned = Scanned::default();
            let result = self.scan_into(location, Some(&job), || job.should_stop(), &mut scanned).await;
            // What it wrote stands, even when it then failed.
            report_scan(&job, &scanned);
            if result.is_err() && scanned.added > 0 {
                // Batches put files in copies before it failed: a retry
                // finds them known, so their works are followed up now.
                self.follow_up(&job, location, true, false).await;
            }
            match result {
                Ok(()) => {}
                Err(ScanError::Catalog(err)) => return Err(JobError::retry(format!("the catalog failed: {err}"))),
                // Trying again finds the same.
                Err(
                    err @ (ScanError::NotASource
                    | ScanError::Source(SourceError::TooMany | SourceError::BadRoot(_) | SourceError::Path(_))),
                ) => return Err(JobError::give_up(err.to_string())),
                Err(err) => return Err(JobError::retry(err.to_string())),
            }
            tracing::info!(
                %location,
                added = scanned.added,
                changed = scanned.changed,
                moved = scanned.moved,
                nfos = scanned.nfos,
                artwork = scanned.artwork,
                subtitles = scanned.subtitles,
                missing = scanned.missing,
                returned = scanned.returned,
                removed = scanned.removed,
                settling = scanned.settling,
                unreadable = scanned.unreadable,
                offline = scanned.offline,
                holding = scanned.holding,
                held = scanned.held,
                "a location was scanned"
            );
            // What it wrote stands even when it stopped early.
            let files = scanned.added + scanned.changed + scanned.moved + scanned.returned + scanned.nfos > 0;
            // Chosen pictures may have changed: a provider's, chosen as a
            // local one went, to fetch.
            let pictures = files || scanned.artwork > 0 || scanned.missing > 0 || scanned.removed > 0;
            if files || pictures {
                self.follow_up(&job, location, files, false).await;
            }
            if scanned.first {
                self.after_first(&job, location).await;
            }
            if scanned.stopped {
                // Nothing to go on from: the next run compares again, and
                // what this one wrote is known by then.
                job.checkpoint(b"").await?;
                return Ok(Done::Stopped);
            }
            if scanned.offline {
                // Looked at again soon; its watch starts when it's back.
                return Ok(Done::After(OFFLINE_AGAIN));
            }
            if scanned.settling > 0 {
                return Ok(Done::After(SETTLE));
            }
            Ok(Done::Finished)
        })
    }
}

/// Queues scans of `locations`: `Waiting` when someone asked, `New` for a
/// library's first, as files just arrived.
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
    /// NFO files, by their paths in lower case: names that differ only in
    /// case are several.
    nfos: HashMap<String, Vec<Entry>>,
    /// Pictures, by their paths without their extensions in lower case.
    pictures: HashMap<String, Vec<Entry>>,
    /// Subtitle files, each with its name in lower case, by their folders.
    subtitles: HashMap<String, Vec<(String, Entry)>>,
    /// The folders other drives are mounted at.
    drives: Vec<Mounted>,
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
    let mut drives = Vec::new();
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
            Ok(entry) => {
                seen_any += 1;
                if let Some(drive) = entry.drive {
                    drives.push(Mounted::new(entry.path, drive));
                }
            }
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
    let on =
        |drives: &[Mounted], path: &SourcePath| drives::within(drives.iter().map(|m| m.path.as_str()), path.as_str());
    for entry in &files {
        if let Some(n) = on(&drives, &entry.path) {
            drives[n].files = true;
        }
    }
    let (nfos, files): (Vec<Entry>, Vec<Entry>) =
        files.into_iter().partition(|entry| media::nfo_file(&entry.path, &ignored));
    let mut by_path: HashMap<String, Vec<Entry>> = HashMap::new();
    for entry in nfos {
        by_path.entry(entry.path.as_str().to_lowercase()).or_default().push(entry);
    }
    let nfos = by_path;
    let (pictures, files): (Vec<Entry>, Vec<Entry>) =
        files.into_iter().partition(|entry| media::picture_file(&entry.path, &ignored));
    let mut by_stem: HashMap<String, Vec<Entry>> = HashMap::new();
    for entry in pictures {
        let path = entry.path.as_str();
        let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem).to_lowercase();
        by_stem.entry(stem).or_default().push(entry);
    }
    let pictures = by_stem;
    let (subtitles, files): (Vec<Entry>, Vec<Entry>) =
        files.into_iter().partition(|entry| media::subtitle_file(&entry.path, &ignored));
    let mut by_folder: HashMap<String, Vec<(String, Entry)>> = HashMap::new();
    for entry in subtitles {
        let (folder, name) = subtitles::split(entry.path.as_str());
        let (folder, name) = (folder.to_owned(), subtitles::fold(name));
        by_folder.entry(folder).or_default().push((name, entry));
    }
    let subtitles = by_folder;
    let movies: Vec<Entry> = files
        .into_iter()
        .filter(|entry| matches!(media::movie_file(&entry.path, entry.size, &ignored), Some(Found::Movie)))
        .collect();
    for entry in &movies {
        if let Some(n) = on(&drives, &entry.path) {
            drives[n].media = true;
        }
    }
    Ok(Some(Listing { movies, nfos, pictures, subtitles, drives, unreadable, empty }))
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

/// A path's folder and name, the folder empty at the root.
fn folder_and_name(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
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

/// A new file, read: what its name says, and its fingerprint.
struct ReadFile<'a> {
    entry: &'a Entry,
    name: Name,
    fingerprint: Vec<u8>,
}

/// A file there after a scan: one the catalog has, moved or not, or a
/// new one.
struct There {
    file: GroupFile,
    key: String,
    name: Name,
    path: String,
    /// The copy it's in, and its place there.
    copy: Option<Uuid>,
    position: Option<i64>,
    /// It's a disc of a stack, renamed within it if it moved: it keeps its
    /// place without a number.
    in_stack: bool,
    /// The NFO it takes.
    nfo: Option<NfoSidecar>,
}

impl There {
    fn known(kind: Kind, k: &KnownFile, in_stack: bool, max_year: i32, nfo: Option<NfoSidecar>) -> Self {
        Self {
            file: GroupFile::Known { id: k.id, moved: None, renamed: false },
            key: kind.stack_key(&k.path),
            name: kind.parse(&k.path, max_year),
            path: k.path.clone(),
            copy: k.copy,
            position: k.position,
            in_stack,
            nfo,
        }
    }

    fn moved(kind: Kind, k: &KnownFile, file: ReadFile<'_>, in_stack: bool, nfo: Option<NfoSidecar>) -> Self {
        Self {
            key: kind.stack_key(file.entry.path.as_str()),
            path: file.entry.path.as_str().to_owned(),
            in_stack,
            file: GroupFile::Known {
                id: k.id,
                renamed: kind.stack_key(&k.path) != kind.stack_key(file.entry.path.as_str()),
                moved: Some(facts(file.entry, Some(file.fingerprint))),
            },
            name: file.name,
            copy: k.copy,
            position: k.position,
            nfo,
        }
    }

    fn new(kind: Kind, file: ReadFile<'_>, nfo: Option<NfoSidecar>) -> Self {
        Self {
            key: kind.stack_key(file.entry.path.as_str()),
            path: file.entry.path.as_str().to_owned(),
            in_stack: false,
            file: GroupFile::New(facts(file.entry, Some(file.fingerprint))),
            name: file.name,
            copy: None,
            position: None,
            nfo,
        }
    }
}

/// What a scan's batches of new files share.
struct Batching<'a> {
    source: &'a dyn Source,
    listed: &'a ListedNfos<'a>,
    unsettled: &'a (dyn Fn(&Entry) -> bool + Sync),
    root: &'a str,
    kind: Kind,
    max_year: i32,
    location: Uuid,
    /// The known files by stack key, and how many files each copy has.
    known_of: &'a HashMap<String, Vec<&'a KnownFile>>,
    parts_of: &'a HashMap<Uuid, usize>,
}

/// A stack's discs, each at its place.
type Discs<'a> = Vec<(i64, &'a There)>;

/// The copies the files of one stack key make, by their names: the files
/// numbered as discs, each a different one, are a stack, with a disc of a
/// stack renamed without a number at its place still; each other file is a
/// copy of its own. Discs numbered twice over are two releases: each copy
/// keeps its discs, and a new one joins the release with its extension and
/// not its number, else starts one; discs still numbered twice are each a
/// copy of their own.
fn group(key: &str, files: &[&There], missing: &HashMap<(String, bool), Vec<Uuid>>) -> Vec<Group> {
    let also = |stack: bool| missing.get(&(key.to_owned(), stack)).cloned().unwrap_or_default();
    let numbered = files.iter().any(|f| f.name.part().is_some());
    let place = |file: &There| match file.name.part() {
        Some(part) => Some(i64::from(part)),
        None => file.position.filter(|p| *p > 0 && (numbered || file.in_stack)),
    };
    let mut stacked: Vec<(i64, &There)> = files.iter().filter_map(|f| Some((place(f)?, *f))).collect();
    stacked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.path.cmp(&b.1.path)));
    let twice = |discs: &[(i64, &There)]| discs.windows(2).any(|w| w[0].0 == w[1].0);
    let mut stacks: Vec<Discs<'_>> = Vec::new();
    if twice(&stacked) {
        // Discs already in a copy first, so new ones find their release.
        stacked.sort_by_key(|(_, file)| file.copy.is_none());
        let extension = |f: &There| f.path.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        let mut releases: Vec<(Option<Uuid>, String, Discs<'_>)> = Vec::new();
        for (place, file) in stacked {
            let ext = extension(file);
            let found = match file.copy {
                Some(copy) => releases.iter_mut().find(|r| r.0 == Some(copy)),
                // This scan's new discs together first; else a copy's gap.
                None => {
                    let fits =
                        |r: &(Option<Uuid>, String, Discs<'_>)| r.1 == ext && !r.2.iter().any(|(p, _)| *p == place);
                    match releases.iter().position(|r| r.0.is_none() && fits(r)) {
                        Some(at) => releases.get_mut(at),
                        None => releases.iter_mut().find(|r| fits(r)),
                    }
                }
            };
            match found {
                Some(release) => release.2.push((place, file)),
                None => releases.push((file.copy, ext, vec![(place, file)])),
            }
        }
        for (_, _, mut discs) in releases {
            discs.sort_by_key(|(place, _)| *place);
            stacks.push(discs);
        }
    } else if !stacked.is_empty() {
        stacks.push(stacked);
    }
    let mut groups = Vec::new();
    let single = |file: &There, position: i64| Group {
        parts: vec![GroupPart { file: file.file.clone(), position }],
        guess: file.name.guess(file.nfo.as_ref()),
        stack: false,
        also: also(position > 0),
    };
    for discs in stacks {
        if twice(&discs) {
            groups.extend(discs.iter().map(|(place, file)| single(file, *place)));
        } else if let Some((_, first)) = discs.first() {
            groups.push(Group {
                parts: discs
                    .iter()
                    .map(|(position, f)| GroupPart { file: f.file.clone(), position: *position })
                    .collect(),
                guess: first.name.guess(first.nfo.as_ref()),
                stack: true,
                also: also(true),
            });
        }
    }
    for file in files.iter().filter(|f| place(f).is_none()) {
        groups.push(single(file, 0));
    }
    groups
}

/// An NFO as read for a file.
#[derive(Debug, Clone)]
struct ReadNfo {
    sidecar: NfoSidecar,
    /// What it says beyond ids; `None` for one that's no movie's, or only a
    /// link.
    fields: Option<LocalFields>,
}

/// A file whose NFO came, changed or went.
struct NfoChange {
    /// The file, when the catalog has it already.
    file: Option<Uuid>,
    now: Option<ReadNfo>,
}

/// A location's NFO files, and the folders that hold one movie, whose
/// `movie.nfo` is that movie's.
struct ListedNfos<'a> {
    by_path: &'a HashMap<String, Vec<Entry>>,
    one_movie: &'a HashSet<String>,
    kind: Kind,
    max_year: i32,
}

/// The NFOs of a scan's files: those that changed, and what each read
/// gave, as discs of a stack share one.
#[derive(Default)]
struct Nfos {
    read: HashMap<String, Option<ReadNfo>>,
    /// By the path of the file that takes it, in order: which of two works
    /// an id goes to first is the same each time.
    changed: BTreeMap<String, NfoChange>,
    /// NFOs still being written, by path, each counted once however many
    /// times it's looked at: looked at again once they've settled.
    settling: HashSet<String>,
}

impl Nfos {
    /// Looks at the NFO of the file at `path` against the one `known` took,
    /// and reads it if it came or changed. One that can't be read is left
    /// for the next scan: an error isn't a file being written.
    async fn look(
        &mut self,
        source: &dyn Source,
        listed: &ListedNfos<'_>,
        path: &str,
        known: Option<&KnownFile>,
        unsettled: &impl Fn(&Entry) -> bool,
    ) {
        let had = known.and_then(|k| k.nfo.as_ref());
        let now = match nfo_for(listed, path) {
            None if had.is_none() => return,
            None => None,
            Some(entry) if had.is_some_and(|had| same_nfo(had, entry)) => return,
            Some(entry) if unsettled(entry) => {
                self.settling.insert(entry.path.as_str().to_owned());
                return;
            }
            Some(entry) => {
                let Some(mut read) = self.read(source, listed.kind, entry).await else {
                    // Read again at the next scan.
                    return;
                };
                // An episode's own NFO names no show: its show folder's
                // `tvshow.nfo` does, read with it.
                if listed.kind == Kind::Shows
                    && !kinds::is_show_nfo(&read.sidecar.path)
                    && let Some(show) = show_nfo_for(listed, path).filter(|e| !unsettled(e))
                    && let Some(show) = self.read(source, listed.kind, show).await
                {
                    read.sidecar.ids = show.sidecar.ids;
                    read.sidecar.title = show.sidecar.title;
                    read.sidecar.year = show.sidecar.year;
                }
                Some(read)
            }
        };
        self.changed.insert(path.to_owned(), NfoChange { file: known.map(|k| k.id), now });
    }

    /// `entry` read, once a scan: `None` when it can't be.
    async fn read(&mut self, source: &dyn Source, kind: Kind, entry: &Entry) -> Option<ReadNfo> {
        let key = entry.path.as_str().to_owned();
        if !self.read.contains_key(&key) {
            let read = match read_nfo(kind, source, entry).await {
                Ok(read) => Some(read),
                Err(err) => {
                    tracing::warn!(path = %entry.path, "an NFO can't be read: {err}");
                    None
                }
            };
            self.read.insert(key.clone(), read);
        }
        self.read.get(&key).cloned().flatten()
    }

    /// The NFO the file at `path` takes now: the one read, else the one it
    /// had.
    fn now(&self, path: &str, had: Option<&NfoSidecar>) -> Option<NfoSidecar> {
        match self.changed.get(path) {
            Some(change) => change.now.as_ref().map(|read| read.sidecar.clone()),
            None => had.cloned(),
        }
    }

    /// What the NFO read for the file at `path` says beyond ids, if one was
    /// read this scan.
    fn fields(&self, path: &str) -> Option<&LocalFields> {
        self.changed.get(path)?.now.as_ref()?.fields.as_ref()
    }

    /// Whether `k`'s NFO changed what grouping takes of it.
    fn regroups(&self, k: &KnownFile) -> bool {
        let grouping =
            |nfo: Option<&NfoSidecar>| nfo.map(|n| (n.ids.clone(), n.title.clone(), n.year, n.edition.clone()));
        self.changed.get(&k.path).is_some_and(|c| {
            c.file == Some(k.id) && grouping(c.now.as_ref().map(|r| &r.sidecar)) != grouping(k.nfo.as_ref())
        })
    }
}

/// The NFO a video at `path` takes (scanning.md#sidecars): `<name>.nfo`
/// beside it, else its stack's (`Heat.nfo` for `Heat.cd1.mkv`), else
/// `movie.nfo` in its folder when that holds one movie, below the
/// location's root. Names are compared ignoring case, the same case first.
fn nfo_for<'a>(listed: &ListedNfos<'a>, path: &str) -> Option<&'a Entry> {
    let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let at = |wanted: String| {
        let found = listed.by_path.get(&wanted.to_lowercase())?;
        found.iter().find(|e| e.path.as_str() == wanted).or_else(|| found.iter().min_by(|a, b| a.path.cmp(&b.path)))
    };
    let in_folder = |name: &str| at(if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") });
    let stack = listed.kind.stack_key(path);
    let beside = in_folder(&format!("{stem}.nfo")).or_else(|| at(format!("{}.nfo", stack.trim_start_matches('/'))));
    match listed.kind {
        Kind::Movies => beside.or_else(|| listed.one_movie.contains(folder).then(|| in_folder("movie.nfo")).flatten()),
        // An episode without its own takes its show folder's.
        Kind::Shows => beside.or_else(|| show_nfo_for(listed, path)),
    }
}

/// The `tvshow.nfo` in the show folder of the episode at `path`.
fn show_nfo_for<'a>(listed: &ListedNfos<'a>, path: &str) -> Option<&'a Entry> {
    let show = episodes::parse_episode(path, listed.max_year).show_folder;
    if show.is_empty() {
        return None;
    }
    let wanted = format!("{show}/tvshow.nfo");
    let found = listed.by_path.get(&wanted.to_lowercase())?;
    found.iter().find(|e| e.path.as_str() == wanted).or_else(|| found.iter().min_by(|a, b| a.path.cmp(&b.path)))
}

/// The folders below the root whose movie files are all one movie, by
/// their names' titles and years.
fn one_movie_folders(kind: Kind, movies: &[Entry], max_year: i32) -> HashSet<String> {
    let mut seen: HashMap<String, Option<(String, Option<i32>)>> = HashMap::new();
    if kind != Kind::Movies {
        return HashSet::new();
    }
    for entry in movies {
        let Some((folder, _)) = entry.path.as_str().rsplit_once('/') else { continue };
        let name = names::parse_movie(entry.path.as_str(), max_year);
        let movie = (catalog::alike(&name.title), name.year);
        seen.entry(folder.to_owned())
            .and_modify(|one| {
                if one.as_ref() != Some(&movie) {
                    *one = None;
                }
            })
            .or_insert(Some(movie));
    }
    seen.into_iter().filter_map(|(folder, one)| one.map(|_| folder)).collect()
}

fn same_nfo(had: &NfoSidecar, entry: &Entry) -> bool {
    had.path == entry.path.as_str()
        && had.size == size_of(entry)
        && had.modified == entry.modified
        && had.version == entry.version
}

/// Reads the NFO `entry`, at most [`nfo::MAX_BYTES`] of it: one bigger, or
/// that isn't a movie's, says nothing.
async fn read_nfo(kind: Kind, source: &dyn Source, entry: &Entry) -> Result<ReadNfo, SourceError> {
    let mut sidecar = NfoSidecar {
        path: entry.path.as_str().to_owned(),
        size: size_of(entry),
        modified: entry.modified,
        version: entry.version.clone(),
        ..NfoSidecar::default()
    };
    let mut bytes = Vec::new();
    if entry.size <= nfo::MAX_BYTES {
        // One more byte than allowed tells a file that has grown since.
        let mut stream = source.read(&entry.path, Some(0..nfo::MAX_BYTES + 1)).await?;
        while let Some(chunk) = stream.next().await {
            bytes.extend_from_slice(&chunk?);
            if bytes.len() as u64 > nfo::MAX_BYTES {
                break;
            }
        }
    }
    if entry.size > nfo::MAX_BYTES || bytes.len() as u64 > nfo::MAX_BYTES {
        tracing::debug!(path = %entry.path, size = entry.size, "an NFO is too big to read");
        return Ok(ReadNfo { sidecar, fields: None });
    }
    if kind == Kind::Shows {
        return Ok(episode_nfo(sidecar, &bytes));
    }
    let Some(movie) = nfo::movie(nfo::parse(&bytes)) else {
        return Ok(ReadNfo { sidecar, fields: None });
    };
    sidecar.ids = nfo::ids(&movie.ids);
    let fields = movie.fields;
    // An episode's entry names the movie but doesn't group it: saved videos
    // often share a title and year (a channel's "Weekly Update"), so they
    // group by their files' names, and take its title and year as fields,
    // by which they're matched. Its `<edition>` still marks the copy, as
    // a movie's does, within the work its file's name groups it in.
    if movie.kind != nfo::NfoKind::Episode {
        sidecar.title = fields.title.clone();
        sidecar.year = fields.year.and_then(|year| i32::try_from(year).ok());
    }
    sidecar.edition = fields.edition.clone();
    sidecar.locked = movie.locked;
    if movie.kind == nfo::NfoKind::Link {
        return Ok(ReadNfo { sidecar, fields: None });
    }
    let mut content_ratings: Vec<(Option<String>, String)> =
        fields.content_ratings.iter().map(|r| (r.country.clone(), r.rating.clone())).collect();
    if content_ratings.is_empty()
        && let Some(rating) = &fields.content_rating
    {
        content_ratings.push((None, rating.clone()));
    }
    let local = LocalFields {
        title: fields.title,
        original_title: fields.original_title,
        summary: fields.summary,
        tagline: fields.tagline,
        date: fields.release_date,
        year: fields.year,
        content_ratings,
        genres: fields.genres,
        studios: fields.studio.into_iter().collect(),
        locked: movie.locked,
    };
    Ok(ReadNfo { sidecar, fields: Some(local) })
}

/// The titles and years files' names give, as [`catalog::NameOf`] asks:
/// what a work takes again once no NFO of its files gives them.
pub fn names(context: &Context) -> impl Fn(&str, &str) -> Named + Sync + use<> {
    let max_year = context::time::max_year(context.clock().now());
    move |work_kind, path| {
        let kind = if work_kind == "episode" { Kind::Shows } else { Kind::Movies };
        match kind.parse(path, max_year) {
            Name::Movie(name) => Named { title: name.title, year: name.year },
            // An episode's own title, as a new one has it.
            Name::Episode(name) => Named { title: episode_title(&name), year: None },
        }
    }
}

/// An episode's title as its name gives it, as a new one is called.
fn episode_title(name: &episodes::EpisodeName) -> String {
    if let Some(title) = name.title.clone().or_else(|| name.date.clone()) {
        return title;
    }
    match name.episodes.first() {
        Some(number) => format!("Episode {number}"),
        None => name.show.clone(),
    }
}

/// What an NFO in a show library says: a `tvshow.nfo`, its show's ids,
/// title and year, for grouping its episodes (scanning.md#names); an
/// episode's own, its fields for its episode, but no ids (an episode's ids
/// aren't its show's).
fn episode_nfo(mut sidecar: NfoSidecar, bytes: &[u8]) -> ReadNfo {
    if kinds::is_show_nfo(&sidecar.path) {
        if let Some(show) = nfo::show(nfo::parse(bytes)) {
            sidecar.ids = nfo::show_ids(&show.ids);
            sidecar.title = show.fields.title;
            sidecar.year = show.fields.year.and_then(|year| i32::try_from(year).ok());
        }
        return ReadNfo { sidecar, fields: None };
    }
    let Some(episode) = nfo::episode(nfo::parse(bytes)) else {
        return ReadNfo { sidecar, fields: None };
    };
    sidecar.locked = episode.locked;
    let fields = episode.fields;
    let local = LocalFields {
        title: fields.title,
        original_title: fields.original_title,
        summary: fields.summary,
        tagline: None,
        date: fields.release_date,
        year: fields.year,
        content_ratings: Vec::new(),
        genres: Vec::new(),
        studios: Vec::new(),
        locked: episode.locked,
    };
    ReadNfo { sidecar, fields: Some(local) }
}
