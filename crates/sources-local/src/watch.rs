//! Watching a location for changes ([`Source::watch`](sources_api::Source::watch)).
//!
//! A thread holds the watch and turns its events into nudges, until the
//! stream of nudges is dropped or the watch stops working: the root gone,
//! unmounted or renamed, or a folder that can't be watched. Then the stream
//! ends, and the scanner walks the location until it watches it again.
//!
//! inotify (Linux) watches one folder per watch, with a limit on how many
//! (8,192 on a Synology): each folder is watched by itself, as it comes,
//! leaving out those the caller doesn't read (`@eaDir`, which has a folder
//! for each file, `#snapshot`, hidden folders). A folder is watched before
//! it's listed, so one made in it meanwhile (`mkdir -p`, a copy) is either
//! listed or sends its own event: listed first, it would be neither.
//! Each folder's watch is counted against the limit before it's taken, so
//! watching grows no further than nine tenths of it, as the watch starts
//! and after.
//! FSEvents (macOS) and Windows watch a whole tree with one. kqueue (FreeBSD) holds a file open
//! for each file it watches, so there nothing is watched.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self as std_mpsc, RecvTimeoutError};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Config, ErrorKind, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _};
use sources_api::{EntryKind, Ignore, Nudge, SourceError, SourcePath};
use tokio::sync::mpsc;

use crate::MAX_DEPTH;

/// How often the watching thread looks whether its stream was dropped.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How long a location's watch waits for another's start to watch
/// another folder, before going ahead all the same: one stuck (a share
/// that stopped answering) holds up the others no longer, and one that's
/// slow but under way does.
const TURN_WAIT: Duration = Duration::from_secs(60);

/// Whether each folder is watched by itself.
const PER_FOLDER: bool = cfg!(any(target_os = "linux", target_os = "android"));

/// Starts watching `root`: nudges once now, then on each change, until
/// `nudges` closes or the watch stops working.
pub(crate) fn start(root: &Path, ignore: Ignore, nudges: mpsc::Sender<Nudge>) -> Result<(), SourceError> {
    let real = std::fs::canonicalize(root).map_err(SourceError::Offline)?;
    if let Some(why) = unwatchable(&real) {
        return Err(SourceError::Unsupported(why));
    }
    let (events, received) = std_mpsc::channel();
    // Reads aren't asked for, so the scanner's own walk, and a player,
    // cause no events; a link out of the root isn't followed.
    let config = Config::default().with_follow_symlinks(false).with_event_kinds(EventKindMask::CORE);
    let mut watcher = RecommendedWatcher::new(events, config).map_err(failed)?;
    let mut watching = Watching::new(real, ignore, nudges, &SHARED);
    if PER_FOLDER {
        watching.begin(&mut watcher, watch_limit)?;
    } else {
        watcher.watch(&watching.real, RecursiveMode::Recursive).map_err(failed)?;
    }
    // What changed before the watch began isn't known: a walk finds it.
    watching.nudge();
    std::thread::Builder::new()
        .name("bosh-watch".into())
        .spawn(move || watching.run(watcher, &received))
        .map_err(SourceError::Io)?;
    Ok(())
}

fn failed(err: notify::Error) -> SourceError {
    SourceError::Io(std::io::Error::other(err))
}

/// Adds `folders` to `held`, unless that would take it past `room`; else
/// says how many are held.
fn set_aside(held: &AtomicUsize, folders: usize, room: usize) -> Result<(), usize> {
    held.try_update(Ordering::Relaxed, Ordering::Relaxed, |held| {
        held.checked_add(folders).filter(|&total| total <= room)
    })
    .map(drop)
}

/// What all locations' watches share: inotify's limit is the user's, not
/// each watch's.
struct Shared {
    /// The folders watched one by one, by all locations, each counted
    /// once.
    held: AtomicUsize,
    /// How many watches all locations may hold: nine tenths of the
    /// system's limit as last read, the rest left for other programs.
    room: AtomicUsize,
    /// The system's limit as last read; 0 where it doesn't say.
    limit: AtomicUsize,
    /// Whether a location's watch is starting: starts take turns.
    starting: Mutex<bool>,
    /// Told when a start ends.
    started: Condvar,
    /// How many folders starts have watched: one whose count doesn't
    /// change for [`TURN_WAIT`] is taken as stuck.
    progress: AtomicUsize,
    /// How long a watch waits for a start to watch another folder
    /// ([`TURN_WAIT`]).
    turn_wait: Duration,
    /// Waits on `started` for that long, or until no start is under way:
    /// [`wait_for_start`], or a test's.
    wait: WaitForStart,
}

/// Waits for a start under way to end, or [`Shared::turn_wait`]; whether
/// it timed out.
type WaitForStart = for<'a> fn(&'a Shared, MutexGuard<'a, bool>) -> (MutexGuard<'a, bool>, bool);

fn wait_for_start<'a>(shared: &'a Shared, starting: MutexGuard<'a, bool>) -> (MutexGuard<'a, bool>, bool) {
    let (starting, waited) = shared
        .started
        .wait_timeout_while(starting, shared.turn_wait, |starting| *starting)
        .unwrap_or_else(PoisonError::into_inner);
    (starting, waited.timed_out())
}

static SHARED: Shared = Shared {
    held: AtomicUsize::new(0),
    room: AtomicUsize::new(usize::MAX),
    limit: AtomicUsize::new(0),
    starting: Mutex::new(false),
    started: Condvar::new(),
    progress: AtomicUsize::new(0),
    turn_wait: TURN_WAIT,
    wait: wait_for_start,
};

impl Shared {
    /// Sets the room from the system's limit, if it says; read once, it's
    /// kept if a later read fails.
    fn set_limit(&self, limit: Option<usize>) {
        let Some(limit) = limit else { return };
        // Without the last tenth, small limits aren't rounded down to
        // nothing, and a 32-bit one doesn't overflow.
        self.room.store(limit - limit / 10, Ordering::Relaxed);
        self.limit.store(limit, Ordering::Relaxed);
    }

    /// Waits for no start to be under way, or for [`TURN_WAIT`]; with
    /// `take`, longer while the start under way watches other folders, then
    /// marks one under way, if none is. A watch with no room left, not
    /// starting, waits no longer: meanwhile it sends no nudges.
    fn wait_turn(&self, take: bool) -> Turn<'_> {
        let mut starting = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let progress = self.progress.load(Ordering::Relaxed);
            let timed_out;
            (starting, timed_out) = (self.wait)(self, starting);
            if !take || !timed_out || self.progress.load(Ordering::Relaxed) == progress {
                break;
            }
        }
        let mine = take && !*starting;
        if mine {
            *starting = true;
        }
        Turn { shared: self, mine }
    }
}

/// A start's turn, ended as it drops.
struct Turn<'a> {
    shared: &'a Shared,
    /// Whether the turn was taken: not when another start was stuck.
    mine: bool,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if self.mine {
            *self.shared.starting.lock().unwrap_or_else(PoisonError::into_inner) = false;
            self.shared.started.notify_all();
        }
    }
}

/// Which folder a path is: its device and number, where the system says.
type Identity = Option<(u64, u64)>;

#[cfg(unix)]
fn identity(path: &Path) -> Identity {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(path).ok().map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn identity(_: &Path) -> Identity {
    None
}

struct Watching {
    /// The root, where it really is.
    real: PathBuf,
    ignore: Ignore,
    nudges: mpsc::Sender<Nudge>,
    /// Which folder the root was as the watch began.
    root: Identity,
    /// The folders watched one by one, each counted once in `shared.held`,
    /// and which folder each was when watched.
    watched: BTreeMap<PathBuf, Identity>,
    shared: &'static Shared,
    /// Whether this watch is starting, in its turn.
    starting: bool,
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.shared.held.fetch_sub(self.watched.len(), Ordering::Relaxed);
    }
}

/// What watches one folder by itself, and lists the folders in one:
/// notify's watcher and the disk, or a test's.
trait WatchFolder {
    fn watch_folder(&mut self, folder: &Path) -> notify::Result<()>;

    /// Stops watching `folder`, before returning.
    fn unwatch_folder(&mut self, folder: &Path);

    /// The folders in `folder`, links left out.
    fn subfolders(&mut self, folder: &Path) -> Vec<PathBuf> {
        subfolders(folder)
    }
}

impl WatchFolder for RecommendedWatcher {
    fn watch_folder(&mut self, folder: &Path) -> notify::Result<()> {
        self.watch(folder, RecursiveMode::NonRecursive)
    }

    fn unwatch_folder(&mut self, folder: &Path) {
        // notify waits for inotify to say it's done. Gone, its watch went
        // with it.
        let _ = self.unwatch(folder);
    }
}

impl Watching {
    fn new(real: PathBuf, ignore: Ignore, nudges: mpsc::Sender<Nudge>, shared: &'static Shared) -> Self {
        Self { root: identity(&real), real, ignore, nudges, watched: BTreeMap::new(), shared, starting: false }
    }

    /// Nudges, unless a nudge is already waiting.
    fn nudge(&self) {
        let _ = self.nudges.try_send(Nudge);
    }

    /// Watches the location's folders, in one walk, each counted before
    /// its watch is taken. Taking every watch there is, to fail at the
    /// last, would leave none for other locations, so a location whose
    /// folders would take all locations past the room fails once it gets
    /// there, giving back what it took before its turn ends. Starts take
    /// turns: two at once could each take part of the room and both fail,
    /// where one by one the first gets what it needs. `limit` reads the
    /// system's limit, in its turn: it may have been raised or lowered
    /// since another started.
    fn begin(
        &mut self,
        watcher: &mut impl WatchFolder,
        limit: impl FnOnce() -> Option<usize>,
    ) -> Result<(), SourceError> {
        let _turn = self.shared.wait_turn(true);
        self.shared.set_limit(limit());
        self.starting = true;
        let root = self.real.clone();
        let begun = self.watch_under(watcher, &root);
        self.starting = false;
        if begun.is_err() {
            self.give_back(watcher);
        }
        begun
    }

    /// Stops every watch, and then counting them: the watches are gone
    /// before another location counts on their room.
    fn give_back(&mut self, watcher: &mut impl WatchFolder) {
        for folder in self.watched.keys() {
            watcher.unwatch_folder(folder);
        }
        self.shared.held.fetch_sub(self.watched.len(), Ordering::Relaxed);
        self.watched.clear();
    }

    /// Turns events into nudges until the stream is dropped or the watch
    /// stops working, then gives its watches back. Returning drops the
    /// sender, which ends the stream.
    fn run(mut self, mut watcher: RecommendedWatcher, events: &std_mpsc::Receiver<notify::Result<Event>>) {
        self.follow_all(&mut watcher, events);
        self.give_back(&mut watcher);
    }

    fn follow_all(&mut self, watcher: &mut RecommendedWatcher, events: &std_mpsc::Receiver<notify::Result<Event>>) {
        while !self.nudges.is_closed() {
            let event = match events.recv_timeout(LOOK_EVERY) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let event = match event {
                Ok(event) => event,
                Err(err) => {
                    // Events may have been lost: a walk finds what they were.
                    self.nudge();
                    if matches!(err.kind, ErrorKind::MaxFilesWatch) {
                        tracing::warn!(root = %self.real.display(), "the location can't be watched: {err}");
                        return;
                    }
                    continue;
                }
            };
            if self.root_gone(&event) {
                self.nudge();
                return;
            }
            // An event with no paths is events lost.
            let lost = event.need_rescan() || event.paths.is_empty();
            if lost || event.paths.iter().any(|path| self.tells(&event, path)) {
                self.nudge();
            }
            if PER_FOLDER && let Err(err) = self.follow(watcher, &event, lost) {
                tracing::warn!(root = %self.real.display(), "the location can't be watched: {err}");
                self.nudge();
                return;
            }
        }
    }

    /// Keeps the folders `event` tells of watched, and counted once each.
    /// Events lost (`lost`) may have been of folders made or gone: the
    /// whole tree is looked at again. A folder made that would take all
    /// locations past the room fails the watch, as it would have its
    /// start.
    fn follow(&mut self, watcher: &mut impl WatchFolder, event: &Event, lost: bool) -> Result<(), SourceError> {
        if lost {
            if !self.watchable(&self.real) || identity(&self.real) != self.root {
                // Removed, replaced, or its disk unmounted, its own event
                // lost with the others.
                return Err(SourceError::Offline(std::io::Error::other("the root is gone")));
            }
            // Those counted but no longer reached (renamed, or found under
            // another name) go before those found are counted: else this
            // location would hold room for both meanwhile, which another
            // might be refused.
            let root = self.real.clone();
            self.forget_unreached(watcher, &root, &BTreeSet::new());
            return self.watch_under(watcher, &root);
        }
        match event.kind {
            // What a folder was renamed from isn't watched again: where
            // case doesn't matter (a USB drive, a casefolded folder), one
            // renamed only by case is still found there, and would be
            // watched, and counted, under both names. What's there now,
            // renamed over it or made, has its own event. Moved out of the
            // root, or to a name the caller ignores, a folder keeps its
            // watch: it's stopped, before what's at the new name (the same
            // folder, where case doesn't matter) is watched.
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                for path in &event.paths {
                    self.forget(watcher, path);
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if let Some(from) = event.paths.first() {
                    self.forget(watcher, from);
                }
                for path in event.paths.get(1..).unwrap_or_default() {
                    self.watch_under(watcher, path)?;
                }
            }
            // Removed or unmounted, the system drops its watch; what's
            // there now (a folder made again, or renamed over it, or a
            // mount point) is watched.
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) | EventKind::Create(_) => {
                for path in &event.paths {
                    self.watch_under(watcher, path)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether the event says the root itself went: removed, renamed, or
    /// its file system unmounted.
    fn root_gone(&self, event: &Event) -> bool {
        match event.kind {
            // Unmounting a file system mounted inside isn't the root going.
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) => event.paths.contains(&self.real),
            _ => false,
        }
    }

    /// Whether `event` tells of a change at `path` the caller reads. A
    /// folder modified (Windows says so of a folder whose files changed)
    /// tells nothing: its files' own events do.
    fn tells(&self, event: &Event, path: &Path) -> bool {
        if matches!(event.kind, EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_) | ModifyKind::Any))
            && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        {
            return false;
        }
        !self.ignored(path, kind_in(event))
    }

    /// Whether the caller doesn't read `path`: changes there aren't
    /// nudges, and a folder there isn't watched. `kind` is what the event
    /// says is there, if it says: else it's looked at, and a path gone is
    /// taken as a file's.
    fn ignored(&self, path: &Path, kind: Option<EntryKind>) -> bool {
        let Some(rel) = relative(&self.real, path) else { return false };
        let (as_file, as_folder) = ((self.ignore)(&rel, EntryKind::File), (self.ignore)(&rel, EntryKind::Folder));
        if as_file == as_folder {
            return as_file;
        }
        let kind = kind.unwrap_or_else(|| match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => EntryKind::Folder,
            _ => EntryKind::File,
        });
        if kind == EntryKind::Folder { as_folder } else { as_file }
    }

    /// Whether `folder` is one to watch: a folder, not a link, no deeper
    /// than a walk goes, and not one the caller ignores.
    fn watchable(&self, folder: &Path) -> bool {
        let Ok(meta) = std::fs::symlink_metadata(folder) else { return false };
        let depth = folder.strip_prefix(&self.real).map_or(usize::MAX, |rel| rel.components().count());
        meta.is_dir() && depth <= MAX_DEPTH && (depth == 0 || !self.ignored(folder, Some(EntryKind::Folder)))
    }

    /// Watches the folder at `path` and every folder under it, each by
    /// itself, leaving out those ignored and links: a link to a folder is
    /// watched where it really is, if that's inside the root. Each is
    /// counted, then watched, then listed: a folder made in it meanwhile
    /// is then listed, or its event comes. Watched again (its event came
    /// after its parent's listing found it, or it was renamed over), a
    /// folder is counted once; those counted under `path` that aren't
    /// found again stop being counted. A folder that can't be watched
    /// (gone meanwhile) is no failure, and those under it are still
    /// watched; no room left, or reaching the system's limit, is.
    fn watch_under(&mut self, watcher: &mut impl WatchFolder, path: &Path) -> Result<(), SourceError> {
        let mut found = BTreeSet::new();
        let mut pruned = false;
        let mut folders = vec![path.to_path_buf()];
        while let Some(folder) = folders.pop() {
            if !self.watchable(&folder) {
                continue;
            }
            let counted = match self.hold(&folder) {
                Ok(counted) => counted,
                // Some of those counted may be gone, or found again under
                // another name (where case doesn't matter, or through a
                // link): they make room first.
                Err(_) if !pruned && self.under(path).any(|counted| !found.contains(counted)) => {
                    pruned = true;
                    self.forget_unreached(watcher, path, &found);
                    self.hold(&folder)?
                }
                Err(err) => return Err(err),
            };
            if self.starting {
                self.shared.progress.fetch_add(1, Ordering::Relaxed);
            }
            match watcher.watch_folder(&folder) {
                Ok(()) => {
                    // The folder watched now, which may be another than
                    // the one first counted there.
                    if let Some(watched) = self.watched.get_mut(&folder) {
                        *watched = identity(&folder);
                    }
                    folders.extend(watcher.subfolders(&folder));
                    found.insert(folder);
                }
                Err(err) => {
                    // One watched before, and the same folder still,
                    // keeps its watch (one made unreadable); another in
                    // its place has none.
                    if counted || self.watched.get(&folder) != Some(&identity(&folder)) {
                        self.release(&folder);
                    } else {
                        found.insert(folder.clone());
                    }
                    if matches!(err.kind, ErrorKind::MaxFilesWatch) {
                        return Err(failed(err));
                    }
                    tracing::debug!(folder = %folder.display(), "a folder isn't watched: {err}");
                    folders.extend(watcher.subfolders(&folder));
                }
            }
        }
        let gone: Vec<PathBuf> = self.under(path).filter(|folder| !found.contains(*folder)).cloned().collect();
        let here = self.identities(&found);
        self.let_go(watcher, &gone, &here);
        Ok(())
    }

    /// Stops watching and counting the folders counted under `path` that a
    /// walk from it doesn't reach, leaving those in `found`.
    fn forget_unreached(&mut self, watcher: &mut impl WatchFolder, path: &Path, found: &BTreeSet<PathBuf>) {
        let mut reached = BTreeSet::new();
        let mut here = self.identities(found);
        let mut folders = vec![path.to_path_buf()];
        while let Some(folder) = folders.pop() {
            if self.watchable(&folder) {
                folders.extend(subfolders(&folder));
                here.extend(identity(&folder));
                reached.insert(folder);
            }
        }
        let unreached: Vec<PathBuf> =
            self.under(path).filter(|folder| !reached.contains(*folder) && !found.contains(*folder)).cloned().collect();
        self.let_go(watcher, &unreached, &here);
        // Reached, but another folder now: the one watched there went out
        // of reach with its watch, which goes, and its count, before the
        // walk watches and counts what's there now (if it gets there). One
        // watched still, under another name, keeps it.
        let replaced: Vec<PathBuf> = self
            .under(path)
            .filter(|folder| reached.contains(*folder) && !found.contains(*folder))
            .filter(|folder| {
                let was = self.watched.get(*folder).copied().flatten();
                was.is_some_and(|was| identity(folder) != Some(was) && !here.contains(&was))
            })
            .cloned()
            .collect();
        for folder in &replaced {
            watcher.unwatch_folder(folder);
            self.release(folder);
        }
    }

    /// Which folders those counted in `folders` were when watched.
    fn identities(&self, folders: &BTreeSet<PathBuf>) -> BTreeSet<(u64, u64)> {
        folders.iter().filter_map(|folder| self.watched.get(folder).copied().flatten()).collect()
    }

    /// Stops counting `folders`, no longer reached, and watching those
    /// that aren't among the folders `here`. One that is was reached
    /// under another name (renamed only by case, where case doesn't
    /// matter): the system holds one watch for the folder, which stopping
    /// the old name's would stop. One gone took its watch with it.
    fn let_go(&mut self, watcher: &mut impl WatchFolder, folders: &[PathBuf], here: &BTreeSet<(u64, u64)>) {
        for folder in folders {
            let still_here = self.watched.get(folder).copied().flatten().is_some_and(|which| here.contains(&which));
            if !still_here {
                watcher.unwatch_folder(folder);
            }
            self.release(folder);
        }
    }

    /// The folders counted at `path` and under it.
    fn under<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a PathBuf> {
        self.watched
            .range(path.to_path_buf()..)
            .map(|(folder, _)| folder)
            .take_while(move |folder| folder.starts_with(path))
    }

    /// Counts `folder` in [`Shared::held`], unless it's counted already
    /// (then says it wasn't counted now) or there's no room.
    fn hold(&mut self, folder: &Path) -> Result<bool, SourceError> {
        if self.watched.contains_key(folder) {
            return Ok(false);
        }
        if let Err(held) = self.set_aside_one() {
            let mine = self.watched.len();
            let room = self.shared.room.load(Ordering::Relaxed);
            let others = held.saturating_sub(mine);
            return Err(SourceError::Io(std::io::Error::other(format!(
                "it has more folders than the {} watches left for it: other locations hold {others} of the \
                 {room} watches they may, nine tenths of the {} inotify allows (fs.inotify.max_user_watches)",
                room.saturating_sub(others),
                self.shared.limit.load(Ordering::Relaxed)
            ))));
        }
        self.watched.insert(folder.to_path_buf(), identity(folder));
        Ok(true)
    }

    /// Sets one watch aside. A location starting may be holding room it
    /// will give back: with none left, a watch that isn't starting waits
    /// for the start to end, and tries again.
    fn set_aside_one(&self) -> Result<(), usize> {
        let room = || self.shared.room.load(Ordering::Relaxed);
        set_aside(&self.shared.held, 1, room()).or_else(|held| {
            if self.starting {
                return Err(held);
            }
            drop(self.shared.wait_turn(false));
            set_aside(&self.shared.held, 1, room())
        })
    }

    /// Stops counting `folder`.
    fn release(&mut self, folder: &Path) {
        if self.watched.remove(folder).is_some() {
            self.shared.held.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Stops watching, then counting, the folder at `path` and those
    /// under it.
    fn forget(&mut self, watcher: &mut impl WatchFolder, path: &Path) {
        let gone: Vec<PathBuf> = self.under(path).cloned().collect();
        for folder in &gone {
            watcher.unwatch_folder(folder);
            self.release(folder);
        }
    }
}

/// The folders in `folder`, links left out.
fn subfolders(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    entries.flatten().filter(|e| e.file_type().is_ok_and(|k| k.is_dir())).map(|e| e.path()).collect()
}

/// What `event` says is at its paths, where it says.
fn kind_in(event: &Event) -> Option<EntryKind> {
    match event.kind {
        EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder) => Some(EntryKind::Folder),
        EventKind::Create(CreateKind::File) | EventKind::Remove(RemoveKind::File) => Some(EntryKind::File),
        _ => None,
    }
}

/// How many folders inotify lets one user watch, where the system says.
fn watch_limit() -> Option<usize> {
    if !PER_FOLDER {
        return None;
    }
    std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches").ok()?.trim().parse().ok()
}

/// `path` relative to `root`, as a source path; `None` for the root itself,
/// a path outside it, or a name that isn't UTF-8.
fn relative(root: &Path, path: &Path) -> Option<SourcePath> {
    let rel = path.strip_prefix(root).ok()?;
    let names: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    let names = names?;
    if names.is_empty() {
        return None;
    }
    SourcePath::new(names.join("/")).ok()
}

/// Why `path` isn't watched, if it isn't: it's on a share whose events
/// don't tell of changes made elsewhere, or watching would hold a file open
/// for each file.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(clippy::unnecessary_cast, clippy::cast_lossless, clippy::cast_possible_wrap)]
fn unwatchable(path: &Path) -> Option<&'static str> {
    const NFS: i64 = 0x6969;
    const SMB: i64 = 0x517b;
    const CIFS: i64 = 0xff53_4d42;
    const SMB2: i64 = 0xfe53_4d42;
    const AFS: i64 = 0x5346_414f;
    const KAFS: i64 = 0x6b41_4653;
    const CEPH: i64 = 0x00c3_6400;
    const CODA: i64 = 0x7375_7245;
    const NCP: i64 = 0x564c;
    const LUSTRE: i64 = 0x0bd0_0bd0;
    const V9P: i64 = 0x0102_1997;
    // A 32-bit system's is signed: its low 32 bits are the magic number.
    let kind = (rustix::fs::statfs(path).ok()?.f_type as i64) & 0xffff_ffff;
    match kind {
        NFS => Some("watch an NFS share"),
        SMB | CIFS | SMB2 => Some("watch an SMB share"),
        AFS | KAFS | CEPH | CODA | NCP | LUSTRE | V9P => Some("watch a network file system"),
        _ => None,
    }
}

/// Why `path` isn't watched, if it isn't: it's on a share whose events
/// don't tell of changes made elsewhere.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unwatchable(path: &Path) -> Option<&'static str> {
    let stat = rustix::fs::statfs(path).ok()?;
    let name: Vec<u8> = stat.f_fstypename.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    match name.as_slice() {
        b"nfs" => Some("watch an NFS share"),
        b"smbfs" | b"cifs" => Some("watch an SMB share"),
        b"afpfs" | b"webdav" | b"ftp" => Some("watch a network file system"),
        _ => None,
    }
}

/// Windows' shares send their own changes' events.
#[cfg(windows)]
fn unwatchable(_: &Path) -> Option<&'static str> {
    None
}

/// kqueue would hold a file open for every file watched.
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", windows)))]
fn unwatchable(_: &Path) -> Option<&'static str> {
    Some("watch with kqueue")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use notify::event::Flag;

    use super::*;

    /// Records the folders it's asked to watch and to list, and runs
    /// `then` after watching each, as another program might change the
    /// disk meanwhile; one whose name is `refused` it can't watch.
    struct Recording<F: FnMut(&Path)> {
        watched: Vec<PathBuf>,
        unwatched: Vec<PathBuf>,
        listed: Vec<PathBuf>,
        then: F,
        refused: Option<&'static str>,
    }

    fn recording() -> Recording<impl FnMut(&Path)> {
        doing(|_: &Path| {})
    }

    fn doing<F: FnMut(&Path)>(then: F) -> Recording<F> {
        Recording { watched: Vec::new(), unwatched: Vec::new(), listed: Vec::new(), then, refused: None }
    }

    impl<F: FnMut(&Path)> WatchFolder for Recording<F> {
        fn watch_folder(&mut self, folder: &Path) -> notify::Result<()> {
            if self.refused.is_some_and(|name| folder.ends_with(name)) {
                return Err(notify::Error::generic("refused"));
            }
            self.watched.push(folder.to_path_buf());
            (self.then)(folder);
            Ok(())
        }

        fn unwatch_folder(&mut self, folder: &Path) {
            self.unwatched.push(folder.to_path_buf());
        }

        fn subfolders(&mut self, folder: &Path) -> Vec<PathBuf> {
            self.listed.push(folder.to_path_buf());
            subfolders(folder)
        }
    }

    /// Its own count of watches held, apart from other tests', with
    /// `limit`.
    fn shared(limit: Option<usize>) -> &'static Shared {
        waiting(limit, TURN_WAIT)
    }

    /// One whose watches wait `turn_wait` for a start to end.
    fn waiting(limit: Option<usize>, turn_wait: Duration) -> &'static Shared {
        let shared = Box::leak(Box::new(Shared {
            held: AtomicUsize::new(0),
            room: AtomicUsize::new(usize::MAX),
            limit: AtomicUsize::new(0),
            starting: Mutex::new(false),
            started: Condvar::new(),
            progress: AtomicUsize::new(0),
            turn_wait,
            wait: wait_for_start,
        }));
        shared.set_limit(limit);
        shared
    }

    fn watching(root: &Path, ignore: Ignore) -> Watching {
        limited(root, ignore, None)
    }

    fn limited(root: &Path, ignore: Ignore, limit: Option<usize>) -> Watching {
        sharing(root, ignore, shared(limit))
    }

    fn sharing(root: &Path, ignore: Ignore, shared: &'static Shared) -> Watching {
        let (nudges, _) = mpsc::channel(1);
        Watching::new(std::fs::canonicalize(root).unwrap(), ignore, nudges, shared)
    }

    fn lost() -> Event {
        Event::new(EventKind::Other).set_flag(Flag::Rescan)
    }

    fn renamed(mode: RenameMode, from: &Path, to: &Path) -> Event {
        let event = Event::new(EventKind::Modify(ModifyKind::Name(mode)));
        match mode {
            RenameMode::From => event.add_path(from.to_path_buf()),
            RenameMode::To => event.add_path(to.to_path_buf()),
            _ => event.add_path(from.to_path_buf()).add_path(to.to_path_buf()),
        }
    }

    /// Follows a folder's rename as inotify tells of it: from, to, both.
    fn follow_rename(watching: &mut Watching, watcher: &mut impl WatchFolder, from: &Path, to: &Path) {
        for mode in [RenameMode::From, RenameMode::To, RenameMode::Both] {
            watching.follow(watcher, &renamed(mode, from, to), false).unwrap();
        }
    }

    fn nothing_ignored() -> Ignore {
        Arc::new(|_: &SourcePath, _| false)
    }

    fn held(watching: &Watching) -> usize {
        watching.shared.held.load(Ordering::Relaxed)
    }

    fn made(path: &Path) -> Event {
        Event::new(EventKind::Create(CreateKind::Folder)).add_path(path.to_path_buf())
    }

    #[test]
    fn a_folder_made_in_one_as_it_is_watched_is_watched() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let new = watching.real.join("New (2002)");
        std::fs::create_dir(&new).unwrap();
        let extras = new.join("Extras");
        // `mkdir -p` makes Extras just after New's event, as New's watch
        // is being set: made before New is listed, no event of its own
        // comes, so only listing after watching finds it.
        let made = extras.clone();
        let mut watcher = doing(|folder: &Path| {
            if folder.ends_with("New (2002)") {
                std::fs::create_dir(&made).unwrap();
            }
        });
        watching.watch_under(&mut watcher, &new).unwrap();
        assert_eq!(watcher.watched, [new, extras]);
    }

    #[test]
    fn a_start_lists_each_folder_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = limited(dir.path(), nothing_ignored(), Some(100));
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        std::fs::create_dir_all(root.join("New (2002)")).unwrap();
        let mut watcher = recording();
        watching.begin(&mut watcher, || None).unwrap();
        watcher.listed.sort();
        let all = [root.clone(), root.join("New (2002)"), root.join("Old (2001)"), root.join("Old (2001)/Extras")];
        assert_eq!(watcher.listed, all);
        assert_eq!(held(&watching), 4);
    }

    #[test]
    fn folders_made_as_a_location_starts_are_held_to_the_room() {
        let dir = tempfile::tempdir().unwrap();
        // Room for 3 of 3.
        let mut watching = limited(dir.path(), nothing_ignored(), Some(3));
        let root = watching.real.clone();
        std::fs::create_dir(root.join("New (2002)")).unwrap();
        let place = root.clone();
        // A copy makes two folders in New as the start watches it: four
        // in all.
        let mut watcher = doing(|folder: &Path| {
            if folder.ends_with("New (2002)") {
                std::fs::create_dir(place.join("New (2002)/Extras")).unwrap();
                std::fs::create_dir(place.join("New (2002)/Featurettes")).unwrap();
            }
        });
        let err = watching.begin(&mut watcher, || None).unwrap_err();
        assert!(err.to_string().contains("of the 3 inotify allows"), "{err}");
        assert_eq!(watcher.watched.len(), 3, "no more than the room is watched");
        assert_eq!(watcher.unwatched, watcher.watched, "a location that failed gives its watches back");
        assert_eq!(held(&watching), 0);
    }

    #[test]
    fn a_location_that_fails_to_start_leaves_room_for_another() {
        let dir = tempfile::tempdir().unwrap();
        let (big, small) = (dir.path().join("big"), dir.path().join("small"));
        std::fs::create_dir_all(big.join("a/b/c")).unwrap();
        std::fs::create_dir_all(small.join("a")).unwrap();
        let shared = shared(Some(3));
        let mut first = sharing(&big, nothing_ignored(), shared);
        assert!(first.begin(&mut recording(), || None).is_err());
        // Given back before its turn ended: not as it drops.
        let mut second = sharing(&small, nothing_ignored(), shared);
        second.begin(&mut recording(), || None).unwrap();
        assert_eq!(shared.held.load(Ordering::Relaxed), 2);
        drop(first);
        assert_eq!(shared.held.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_start_that_takes_too_long_holds_up_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let shared = waiting(None, Duration::ZERO);
        // Another location's start stopped answering in its turn.
        let stuck = shared.wait_turn(true);
        assert!(stuck.mine);
        let mut watching = sharing(dir.path(), nothing_ignored(), shared);
        watching.begin(&mut recording(), || None).unwrap();
        assert_eq!(held(&watching), 1);
        drop(stuck);
        assert!(!*shared.starting.lock().unwrap(), "the turn is the stuck one's, and ends with it");
    }

    #[test]
    fn folders_made_while_a_location_is_watched_are_held_to_the_room() {
        let dir = tempfile::tempdir().unwrap();
        // 10 less a tenth: room for 9.
        let mut watching = limited(dir.path(), nothing_ignored(), Some(10));
        let root = watching.real.clone();
        let mut watcher = recording();
        watching.begin(&mut watcher, || None).unwrap();
        for n in 1..=8 {
            let folder = root.join(format!("Old ({})", 2000 + n));
            std::fs::create_dir(&folder).unwrap();
            watching.follow(&mut watcher, &made(&folder), false).unwrap();
        }
        assert_eq!(held(&watching), 9);
        let tenth = root.join("New (2009)");
        std::fs::create_dir(&tenth).unwrap();
        let err = watching.follow(&mut watcher, &made(&tenth), false).unwrap_err();
        assert!(err.to_string().contains("of the 10 inotify allows"), "{err}");
        assert_eq!(held(&watching), 9, "the last tenth is left for other programs");
        assert!(!watcher.watched.contains(&tenth));
    }

    #[test]
    fn a_folder_renamed_only_by_case_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        let (lower, upper) = (root.join("new (2002)"), root.join("New (2002)"));
        std::fs::create_dir_all(lower.join("Extras")).unwrap();
        let mut watcher = recording();
        watching.begin(&mut watcher, || None).unwrap();
        assert_eq!(held(&watching), 3);
        std::fs::rename(&lower, &upper).unwrap();
        // Where case doesn't matter (macOS, a USB drive, a casefolded
        // folder), the old name still finds the folder; elsewhere, a
        // folder made there has an event of its own. Either way, the
        // rename alone doesn't watch what's at the old name.
        if !lower.exists() {
            std::fs::create_dir_all(lower.join("Extras")).unwrap();
        }
        follow_rename(&mut watching, &mut watcher, &lower, &upper);
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), upper.clone(), upper.join("Extras")]);
        assert_eq!(held(&watching), 3);
    }

    #[test]
    fn a_folder_moved_is_watched_and_counted_once_under_its_new_name() {
        let dir = tempfile::tempdir().unwrap();
        // Room for 4 of 4.
        let mut watching = limited(dir.path(), nothing_ignored(), Some(4));
        let root = watching.real.clone();
        let (old, new) = (root.join("Old (2001)"), root.join("New (2002)"));
        std::fs::create_dir_all(old.join("Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        std::fs::rename(&old, &new).unwrap();
        // Another location takes what room it finds as New is watched.
        let shared = watching.shared;
        let mut watcher = doing(|folder: &Path| {
            if folder.ends_with("New (2002)") {
                let _ = set_aside(&shared.held, 1, 4);
            }
        });
        follow_rename(&mut watching, &mut watcher, &old, &new);
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), new.clone(), new.join("Extras")]);
        // Both, after To, doesn't give New up and count it again, which
        // the other would take.
        assert_eq!(held(&watching), 4, "its 3, and the one the other took as From freed it");
    }

    #[test]
    fn a_folder_moved_in_is_held_to_the_room_as_its_watches_are_taken() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Movies")).unwrap();
        // Room for 3.
        let mut watching = limited(&dir.path().join("Movies"), nothing_ignored(), Some(3));
        let root = watching.real.clone();
        watching.begin(&mut recording(), || None).unwrap();
        let (from, to) = (dir.path().join("New (2002)"), root.join("New (2002)"));
        std::fs::create_dir_all(from.join("Extras/Featurettes")).unwrap();
        std::fs::create_dir_all(from.join("Behind the Scenes")).unwrap();
        std::fs::rename(&from, &to).unwrap();
        let mut watcher = recording();
        let moved_in = renamed(RenameMode::To, &from, &to);
        assert!(watching.follow(&mut watcher, &moved_in, false).is_err());
        assert_eq!(watcher.watched.len(), 2, "no watch is taken past the room");
    }

    #[test]
    fn a_folder_is_counted_once_however_often_it_is_watched_until_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        let new = root.join("New (2002)");
        std::fs::create_dir_all(new.join("Extras")).unwrap();
        std::fs::create_dir_all(root.join("New (2002) Extras")).unwrap();
        let mut watcher = recording();
        watching.begin(&mut watcher, || None).unwrap();
        assert_eq!(held(&watching), 4);
        // Its event came after its parent's listing found it.
        watching.follow(&mut watcher, &made(&new.join("Extras")), false).unwrap();
        assert_eq!(held(&watching), 4);

        // Its Remove came after another folder was renamed over it.
        let removed = Event::new(EventKind::Remove(RemoveKind::Folder)).add_path(new.clone());
        watching.follow(&mut watcher, &removed, false).unwrap();
        assert_eq!(held(&watching), 4);
        std::fs::remove_dir_all(&new).unwrap();
        watching.follow(&mut watcher, &removed, false).unwrap();
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("New (2002) Extras")]);
        assert_eq!(held(&watching), 2);

        // Events lost: what went is forgotten, what came is watched.
        std::fs::remove_dir(root.join("New (2002) Extras")).unwrap();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        watching.follow(&mut watcher, &lost(), true).unwrap();
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("Old (2001)"), root.join("Old (2001)/Extras")]);
        assert_eq!(held(&watching), 3);
    }

    #[test]
    fn events_lost_make_room_for_what_came_from_what_went() {
        let dir = tempfile::tempdir().unwrap();
        // Room for 3.
        let mut watching = limited(dir.path(), nothing_ignored(), Some(3));
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        assert_eq!(held(&watching), 3);
        // Old was renamed to New while events were lost: as many folders
        // as before.
        std::fs::rename(root.join("Old (2001)"), root.join("New (2002)")).unwrap();
        watching.follow(&mut recording(), &lost(), true).unwrap();
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("New (2002)"), root.join("New (2002)/Extras")]);
        assert_eq!(held(&watching), 3);
    }

    #[cfg(unix)]
    #[test]
    fn events_lost_make_room_from_folders_still_there_but_not_reached() {
        let dir = tempfile::tempdir().unwrap();
        // Room for 3.
        let mut watching = limited(dir.path(), nothing_ignored(), Some(3));
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        // Old moved to New, and a link put in its place: Old/Extras is
        // still a folder, through the link, but not one a walk reaches.
        std::fs::rename(root.join("Old (2001)"), root.join("New (2002)")).unwrap();
        std::os::unix::fs::symlink(root.join("New (2002)"), root.join("Old (2001)")).unwrap();
        watching.follow(&mut recording(), &lost(), true).unwrap();
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("New (2002)"), root.join("New (2002)/Extras")]);
        assert_eq!(held(&watching), 3);
    }

    #[test]
    fn events_lost_stop_the_watches_of_folders_moved_out_of_reach() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Movies")).unwrap();
        let mut watching = watching(&dir.path().join("Movies"), nothing_ignored());
        let root = watching.real.clone();
        let old = root.join("Old (2001)");
        std::fs::create_dir_all(old.join("Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        // Moved out of the root while events were lost: the folders are
        // still there, and still watched, but no longer the location's.
        std::fs::rename(&old, dir.path().join("Old (2001)")).unwrap();
        let mut watcher = recording();
        watching.follow(&mut watcher, &lost(), true).unwrap();
        watcher.unwatched.sort();
        assert_eq!(watcher.unwatched, [old.clone(), old.join("Extras")]);
        assert_eq!(held(&watching), 1);
    }

    #[cfg(unix)]
    #[test]
    fn events_lost_stop_the_watch_of_a_folder_moved_away_with_another_in_its_place() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Movies")).unwrap();
        let mut watching = watching(&dir.path().join("Movies"), nothing_ignored());
        let root = watching.real.clone();
        let (old, other) = (root.join("Old (2001)"), dir.path().join("Other"));
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&other).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        // Moved out of the root, and another moved in at its name.
        std::fs::rename(&old, dir.path().join("Away")).unwrap();
        std::fs::rename(&other, &old).unwrap();
        let mut watcher = recording();
        watching.follow(&mut watcher, &lost(), true).unwrap();
        assert_eq!(watcher.unwatched, std::slice::from_ref(&old), "the one moved away");
        assert!(watcher.watched.contains(&old), "then the one there now");
        assert_eq!(held(&watching), 2);
    }

    #[cfg(unix)]
    #[test]
    fn events_lost_keep_the_watch_of_a_folder_renamed_only_by_case() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        let (lower, upper) = (root.join("new (2002)"), root.join("New (2002)"));
        std::fs::create_dir_all(lower.join("Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        std::fs::rename(&lower, &upper).unwrap();
        let mut watcher = recording();
        watching.follow(&mut watcher, &lost(), true).unwrap();
        let left: Vec<_> = watching.watched.keys().cloned().collect();
        assert_eq!(left, [root.clone(), upper.clone(), upper.join("Extras")]);
        assert_eq!(held(&watching), 3);
        // The old names are the same folders, whose one watch each
        // stopping them would stop; where case matters, they're gone.
        assert!(watcher.unwatched.is_empty(), "{:?}", watcher.unwatched);
    }

    #[test]
    fn events_lost_with_the_root_gone_end_the_watch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Movies");
        std::fs::create_dir(&root).unwrap();
        let mut watching = watching(&root, nothing_ignored());
        watching.begin(&mut recording(), || None).unwrap();
        std::fs::remove_dir(&root).unwrap();
        assert!(watching.follow(&mut recording(), &lost(), true).is_err());
    }

    #[test]
    fn the_room_follows_the_limit_as_last_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = limited(dir.path(), nothing_ignored(), Some(10));
        let root = watching.real.clone();
        watching.begin(&mut recording(), || None).unwrap();
        // Raised, and another location started and took more than the
        // old limit.
        let mut other = sharing(dir.path(), nothing_ignored(), watching.shared);
        other.begin(&mut recording(), || Some(100)).unwrap();
        watching.shared.held.fetch_add(49, Ordering::Relaxed);
        let folder = root.join("New (2002)");
        std::fs::create_dir(&folder).unwrap();
        watching.follow(&mut recording(), &made(&folder), false).unwrap();
        assert_eq!(held(&watching), 52);
    }

    #[test]
    fn the_folders_under_one_that_cant_be_watched_are_watched() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        let mut watcher = recording();
        watcher.refused = Some("Old (2001)");
        watching.begin(&mut watcher, || None).unwrap();
        watcher.watched.sort();
        assert_eq!(watcher.watched, [root.clone(), root.join("Old (2001)/Extras")]);
        assert_eq!(held(&watching), 2, "one that can't be watched isn't counted");

        // Watched, then refused when watched again (made unreadable), it
        // keeps the watch it had, and is still counted.
        let mut watcher = recording();
        watching.watch_under(&mut watcher, &root).unwrap();
        assert_eq!(held(&watching), 3);
        watcher.refused = Some("Old (2001)");
        watching.follow(&mut watcher, &made(&root.join("Old (2001)")), false).unwrap();
        assert_eq!(held(&watching), 3);
        watching.follow(&mut watcher, &lost(), true).unwrap();
        assert_eq!(held(&watching), 3);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_in_the_place_of_one_watched_that_cant_be_watched_isnt_counted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Movies")).unwrap();
        let mut watching = watching(&dir.path().join("Movies"), nothing_ignored());
        let root = watching.real.clone();
        let (old, other) = (root.join("Old (2001)"), dir.path().join("Other"));
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&other).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        assert_eq!(held(&watching), 2);
        // Another folder put in its place, while events were lost: the
        // old one's watch went with it.
        std::fs::remove_dir(&old).unwrap();
        std::fs::rename(&other, &old).unwrap();
        let mut watcher = recording();
        watcher.refused = Some("Old (2001)");
        watching.follow(&mut watcher, &lost(), true).unwrap();
        assert_eq!(held(&watching), 1);
    }

    #[cfg(unix)]
    #[test]
    fn events_lost_with_the_root_replaced_end_the_watch() {
        let dir = tempfile::tempdir().unwrap();
        let (root, other) = (dir.path().join("Movies"), dir.path().join("Other"));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&other).unwrap();
        let mut watching = watching(&root, nothing_ignored());
        watching.begin(&mut recording(), || None).unwrap();
        // As a disk unmounted leaves the folder it was mounted on.
        std::fs::remove_dir(&root).unwrap();
        std::fs::rename(&other, &root).unwrap();
        assert!(watching.follow(&mut recording(), &lost(), true).is_err());
    }

    /// Another start watches three more folders while it's waited for,
    /// one each wait, then stops.
    fn others_start_watches_three_then_stops<'a>(
        shared: &'a Shared,
        starting: MutexGuard<'a, bool>,
    ) -> (MutexGuard<'a, bool>, bool) {
        if shared.progress.load(Ordering::Relaxed) < 3 {
            shared.progress.fetch_add(1, Ordering::Relaxed);
        }
        (starting, true)
    }

    /// Another start ends as it's waited for.
    fn others_start_ends<'a>(shared: &'a Shared, mut starting: MutexGuard<'a, bool>) -> (MutexGuard<'a, bool>, bool) {
        shared.progress.fetch_add(1, Ordering::Relaxed);
        *starting = false;
        (starting, false)
    }

    /// One where another location's start is under way, its waits
    /// driven by `wait`.
    fn driven(wait: WaitForStart) -> &'static Shared {
        Box::leak(Box::new(Shared {
            held: AtomicUsize::new(0),
            room: AtomicUsize::new(usize::MAX),
            limit: AtomicUsize::new(0),
            starting: Mutex::new(true),
            started: Condvar::new(),
            progress: AtomicUsize::new(0),
            turn_wait: TURN_WAIT,
            wait,
        }))
    }

    #[test]
    fn a_start_waits_while_another_keeps_watching_folders_then_goes_ahead() {
        let shared = driven(others_start_watches_three_then_stops);
        let turn = shared.wait_turn(true);
        // Waited again after each of the three, and once more with none.
        assert_eq!(shared.progress.load(Ordering::Relaxed), 3);
        assert!(!turn.mine, "the stuck start keeps its turn");
        drop(turn);
        assert!(*shared.starting.lock().unwrap());
    }

    #[test]
    fn a_watch_not_starting_waits_once_for_another_start() {
        let shared = driven(others_start_watches_three_then_stops);
        let turn = shared.wait_turn(false);
        assert_eq!(shared.progress.load(Ordering::Relaxed), 1, "however the other gets on");
        assert!(!turn.mine);
    }

    #[test]
    fn a_start_takes_its_turn_once_another_ends() {
        let shared = driven(others_start_ends);
        let turn = shared.wait_turn(true);
        assert_eq!(shared.progress.load(Ordering::Relaxed), 1);
        assert!(turn.mine);
        drop(turn);
        assert!(!*shared.starting.lock().unwrap(), "its turn ends as it drops");
    }

    #[test]
    fn a_limit_that_cant_be_read_keeps_the_last_read() {
        let shared = shared(Some(10));
        shared.set_limit(None);
        assert_eq!(shared.room.load(Ordering::Relaxed), 9);
        assert_eq!(shared.limit.load(Ordering::Relaxed), 10);
    }

    #[test]
    fn a_watch_that_ends_gives_its_watches_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = limited(dir.path(), nothing_ignored(), Some(10));
        let root = watching.real.clone();
        std::fs::create_dir(root.join("Old (2001)")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        let mut watcher = recording();
        watching.give_back(&mut watcher);
        watcher.unwatched.sort();
        assert_eq!(watcher.unwatched, [root.clone(), root.join("Old (2001)")]);
        assert_eq!(held(&watching), 0);
    }

    #[test]
    fn a_folder_the_caller_ignores_is_not_watched() {
        let dir = tempfile::tempdir().unwrap();
        let ignore: Ignore = Arc::new(|path: &SourcePath, _| path.names().any(|name| name == "@eaDir"));
        let mut watching = watching(dir.path(), ignore);
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("@eaDir/Old (2001).mkv")).unwrap();
        std::fs::create_dir_all(root.join("Old (2001)")).unwrap();
        let mut watcher = recording();
        watching.begin(&mut watcher, || None).unwrap();
        watcher.watched.sort();
        assert_eq!(watcher.watched, [root.clone(), root.join("Old (2001)")]);
        assert_eq!(held(&watching), 2);
    }

    #[test]
    fn watches_are_set_aside_only_while_there_is_room() {
        let held = AtomicUsize::new(5);
        assert_eq!(set_aside(&held, 6, 10), Err(5));
        assert_eq!(held.load(Ordering::Relaxed), 5, "a refusal sets nothing aside");
        assert_eq!(set_aside(&held, 5, 10), Ok(()));
        assert_eq!(held.load(Ordering::Relaxed), 10);
        assert_eq!(set_aside(&held, usize::MAX, usize::MAX), Err(10));
    }

    #[test]
    fn a_watch_with_no_room_left_tries_again_once_no_start_holds_any() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = limited(dir.path(), nothing_ignored(), Some(2));
        let root = watching.real.clone();
        watching.begin(&mut recording(), || None).unwrap();
        let folder = root.join("New (2002)");
        std::fs::create_dir(&folder).unwrap();
        // Others hold the last of the room, and no start is under way: it
        // finds none left still, and fails.
        watching.shared.held.fetch_add(1, Ordering::Relaxed);
        let err = watching.follow(&mut recording(), &made(&folder), false).unwrap_err();
        assert!(err.to_string().contains("than the 1 watches left for it"), "{err}");
        // Given back, it's taken.
        watching.shared.held.fetch_sub(1, Ordering::Relaxed);
        watching.follow(&mut recording(), &made(&folder), false).unwrap();
        assert_eq!(held(&watching), 2);
    }

    #[test]
    fn events_lost_hold_no_more_than_was_held_for_a_tree_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        std::fs::rename(root.join("Old (2001)"), root.join("New (2002)")).unwrap();
        // The most held as each watch is taken, while Old's go and New's
        // come.
        let shared = watching.shared;
        let most = std::cell::Cell::new(0);
        let mut watcher = doing(|_: &Path| most.set(most.get().max(shared.held.load(Ordering::Relaxed))));
        watching.follow(&mut watcher, &lost(), true).unwrap();
        assert_eq!(most.get(), 3, "Old's and New's aren't both held");
        assert_eq!(held(&watching), 3);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_put_in_the_place_of_one_watched_keeps_its_count_once_watched() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Movies")).unwrap();
        let mut watching = watching(&dir.path().join("Movies"), nothing_ignored());
        let root = watching.real.clone();
        let (old, other) = (root.join("Old (2001)"), dir.path().join("Other"));
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&other).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        // Replaced while events were lost, and watched in its place.
        std::fs::remove_dir(&old).unwrap();
        std::fs::rename(&other, &old).unwrap();
        watching.follow(&mut recording(), &lost(), true).unwrap();
        // Then made unreadable: the watch taken on it stays.
        let mut watcher = recording();
        watcher.refused = Some("Old (2001)");
        watching.follow(&mut watcher, &lost(), true).unwrap();
        assert_eq!(held(&watching), 2);
    }

    #[test]
    fn a_folder_renamed_away_is_no_longer_watched() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        let old = root.join("Old (2001)");
        std::fs::create_dir_all(old.join("Extras")).unwrap();
        watching.begin(&mut recording(), || None).unwrap();
        // Moved out of the root: its watches would stay on it.
        let away = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From))).add_path(old.clone());
        let mut watcher = recording();
        watching.follow(&mut watcher, &away, false).unwrap();
        watcher.unwatched.sort();
        assert_eq!(watcher.unwatched, [old.clone(), old.join("Extras")]);
        assert_eq!(held(&watching), 1);
    }

    #[test]
    fn the_limit_is_read_in_a_starts_turn() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let shared = watching.shared;
        let in_turn = std::cell::Cell::new(false);
        watching
            .begin(&mut recording(), || {
                in_turn.set(*shared.starting.lock().unwrap());
                Some(100)
            })
            .unwrap();
        assert!(in_turn.get());
        assert_eq!(shared.room.load(Ordering::Relaxed), 90);
    }
}
