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

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self as std_mpsc, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Config, ErrorKind, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _};
use sources_api::{EntryKind, Ignore, Nudge, SourceError, SourcePath};
use tokio::sync::mpsc;

use crate::MAX_DEPTH;

/// How often the watching thread looks whether its stream was dropped.
const LOOK_EVERY: Duration = Duration::from_secs(1);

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
    let mut watching = Watching::new(real, ignore, nudges, &SHARED, watch_limit());
    if PER_FOLDER {
        // Too big, its watches are given back as `watching` and `watcher`
        // drop.
        watching.begin(&mut watcher)?;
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
    /// The folders watched one by one, by all locations, each set aside
    /// before its watch is taken.
    held: AtomicUsize,
    /// Held while a location's watch starts: one start at a time.
    starting: Mutex<()>,
}

static SHARED: Shared = Shared { held: AtomicUsize::new(0), starting: Mutex::new(()) };

struct Watching {
    /// The root, where it really is.
    real: PathBuf,
    ignore: Ignore,
    nudges: mpsc::Sender<Nudge>,
    /// The folders watched one by one, each counted once in `shared.held`.
    watched: BTreeSet<PathBuf>,
    shared: &'static Shared,
    /// How many watches all locations may hold: nine tenths of the
    /// system's limit, the rest left for other programs.
    room: usize,
    /// The system's limit, where it says.
    limit: Option<usize>,
    /// Whether this watch is starting, holding `shared.starting`.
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

    /// The folders in `folder`, links left out.
    fn subfolders(&mut self, folder: &Path) -> Vec<PathBuf> {
        subfolders(folder)
    }
}

impl WatchFolder for RecommendedWatcher {
    fn watch_folder(&mut self, folder: &Path) -> notify::Result<()> {
        self.watch(folder, RecursiveMode::NonRecursive)
    }
}

impl Watching {
    fn new(
        real: PathBuf,
        ignore: Ignore,
        nudges: mpsc::Sender<Nudge>,
        shared: &'static Shared,
        limit: Option<usize>,
    ) -> Self {
        // Without the last tenth, small limits aren't rounded down to
        // nothing, and a 32-bit one doesn't overflow.
        let room = limit.map_or(usize::MAX, |limit| limit - limit / 10);
        Self { real, ignore, nudges, watched: BTreeSet::new(), shared, room, limit, starting: false }
    }

    /// Nudges, unless a nudge is already waiting.
    fn nudge(&self) {
        let _ = self.nudges.try_send(Nudge);
    }

    /// Watches the location's folders, in one walk, each set aside before
    /// its watch is taken. Taking every watch there is, to fail at the
    /// last, would leave none for other locations, so a location whose
    /// folders would take all locations past the room fails once it gets
    /// there; its watches are given back as it drops. Starts take turns:
    /// two at once could each take part of the room and both fail, where
    /// one by one the first gets what it needs.
    fn begin(&mut self, watcher: &mut impl WatchFolder) -> Result<(), SourceError> {
        let _turn = self.shared.starting.lock().unwrap_or_else(PoisonError::into_inner);
        self.starting = true;
        let root = self.real.clone();
        let begun = self.watch_under(watcher, &root, None);
        self.starting = false;
        begun
    }

    /// Turns events into nudges until the stream is dropped or the watch
    /// stops working. Returning drops the sender, which ends the stream.
    fn run(mut self, mut watcher: RecommendedWatcher, events: &std_mpsc::Receiver<notify::Result<Event>>) {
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
            if PER_FOLDER && let Err(err) = self.follow(&mut watcher, &event, lost) {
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
            // Those gone go first, to make room for those made; what's
            // still watched is counted as it is, not again; those not
            // found again (ignored now, or that can't be watched again)
            // go after.
            let gone: Vec<PathBuf> = self.watched.iter().filter(|folder| !self.watchable(folder)).cloned().collect();
            for folder in &gone {
                self.release(folder);
            }
            let mut found = BTreeSet::new();
            let root = self.real.clone();
            self.watch_under(watcher, &root, Some(&mut found))?;
            let unfound: Vec<PathBuf> = self.watched.difference(&found).cloned().collect();
            for folder in &unfound {
                self.release(folder);
            }
            return Ok(());
        }
        let watch: &[PathBuf] = match event.kind {
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)) => {
                // A folder's watch goes with it: removed or unmounted, the
                // system drops it; renamed away, notify does.
                for path in &event.paths {
                    self.forget(path);
                }
                match event.kind {
                    // What a folder was renamed from isn't watched again:
                    // on a file system where case doesn't matter, one
                    // renamed only by case is still found there, and would
                    // be watched, and counted, under both names. What's
                    // there now, renamed over it or made, has its own
                    // event.
                    EventKind::Modify(ModifyKind::Name(RenameMode::From)) => &[],
                    EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => event.paths.get(1..).unwrap_or(&[]),
                    // Removed: what's there now (a folder made again, or
                    // renamed over it, or a mount point) is watched.
                    _ => &event.paths,
                }
            }
            EventKind::Create(_) => &event.paths,
            _ => &[],
        };
        for path in watch {
            self.watch_under(watcher, path, None)?;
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
    /// watched where it really is, if that's inside the root. Each is set
    /// aside, then watched, then listed: a folder made in it meanwhile is
    /// then listed, or its event comes. Watched again (its event came
    /// after its parent's listing found it), a folder is counted once. A
    /// folder that can't be watched (gone meanwhile) is no failure, and
    /// those under it are still watched; no room left, or reaching the
    /// system's limit, is. Those watched are added to `found`.
    fn watch_under(
        &mut self,
        watcher: &mut impl WatchFolder,
        path: &Path,
        mut found: Option<&mut BTreeSet<PathBuf>>,
    ) -> Result<(), SourceError> {
        let mut folders = vec![path.to_path_buf()];
        while let Some(folder) = folders.pop() {
            if !self.watchable(&folder) {
                continue;
            }
            self.hold(&folder)?;
            match watcher.watch_folder(&folder) {
                Ok(()) => {
                    folders.extend(watcher.subfolders(&folder));
                    if let Some(found) = found.as_deref_mut() {
                        found.insert(folder);
                    }
                }
                Err(err) if matches!(err.kind, ErrorKind::MaxFilesWatch) => {
                    self.release(&folder);
                    return Err(failed(err));
                }
                Err(err) => {
                    tracing::debug!(folder = %folder.display(), "a folder isn't watched: {err}");
                    folders.extend(watcher.subfolders(&folder));
                    self.release(&folder);
                }
            }
        }
        Ok(())
    }

    /// Counts `folder` in [`Shared::held`], unless it's counted already
    /// or there's no room.
    fn hold(&mut self, folder: &Path) -> Result<(), SourceError> {
        if self.watched.contains(folder) {
            return Ok(());
        }
        match self.set_aside_one() {
            Ok(()) => {
                self.watched.insert(folder.to_path_buf());
                Ok(())
            }
            Err(held) => {
                let mine = self.watched.len();
                Err(SourceError::Io(std::io::Error::other(format!(
                    "it has over {mine} folders, and other locations hold {} watches, of the {} inotify \
                     allows (fs.inotify.max_user_watches)",
                    held.saturating_sub(mine),
                    self.limit.unwrap_or_default()
                ))))
            }
        }
    }

    /// Sets one watch aside. A location starting may be holding room it
    /// will give back: with none left, a watch that isn't starting waits
    /// for the start to end, and tries again.
    fn set_aside_one(&self) -> Result<(), usize> {
        set_aside(&self.shared.held, 1, self.room).or_else(|held| {
            if self.starting {
                return Err(held);
            }
            let _turn = self.shared.starting.lock().unwrap_or_else(PoisonError::into_inner);
            set_aside(&self.shared.held, 1, self.room)
        })
    }

    /// Stops counting `folder`.
    fn release(&mut self, folder: &Path) {
        if self.watched.remove(folder) {
            self.shared.held.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// Stops counting the folder at `path` and those under it.
    fn forget(&mut self, path: &Path) {
        let gone: Vec<PathBuf> =
            self.watched.range(path.to_path_buf()..).take_while(|p| p.starts_with(path)).cloned().collect();
        for folder in &gone {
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
        listed: Vec<PathBuf>,
        then: F,
        refused: Option<&'static str>,
    }

    fn recording() -> Recording<impl FnMut(&Path)> {
        doing(|_: &Path| {})
    }

    fn doing<F: FnMut(&Path)>(then: F) -> Recording<F> {
        Recording { watched: Vec::new(), listed: Vec::new(), then, refused: None }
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

        fn subfolders(&mut self, folder: &Path) -> Vec<PathBuf> {
            self.listed.push(folder.to_path_buf());
            subfolders(folder)
        }
    }

    /// Its own count of watches held, apart from other tests'.
    fn shared() -> &'static Shared {
        Box::leak(Box::new(Shared { held: AtomicUsize::new(0), starting: Mutex::new(()) }))
    }

    fn watching(root: &Path, ignore: Ignore) -> Watching {
        limited(root, ignore, None)
    }

    fn limited(root: &Path, ignore: Ignore, limit: Option<usize>) -> Watching {
        let (nudges, _) = mpsc::channel(1);
        Watching::new(std::fs::canonicalize(root).unwrap(), ignore, nudges, shared(), limit)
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
        watching.watch_under(&mut watcher, &new, None).unwrap();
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
        watching.begin(&mut watcher).unwrap();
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
        let err = watching.begin(&mut watcher).unwrap_err();
        assert!(err.to_string().contains("of the 3 inotify allows"), "{err}");
        assert_eq!(held(&watching), 3, "no more than the room is held");
        let shared = watching.shared;
        drop(watching);
        assert_eq!(shared.held.load(Ordering::Relaxed), 0, "a location that failed gives its watches back");
    }

    #[test]
    fn a_location_that_fails_to_start_leaves_room_for_another() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big");
        let small = dir.path().join("small");
        std::fs::create_dir_all(big.join("a/b/c")).unwrap();
        std::fs::create_dir_all(small.join("a")).unwrap();
        let shared = shared();
        let (nudges, _) = mpsc::channel(1);
        let real = |path: &Path| std::fs::canonicalize(path).unwrap();
        let mut first = Watching::new(real(&big), nothing_ignored(), nudges.clone(), shared, Some(3));
        assert!(first.begin(&mut recording()).is_err());
        drop(first);
        let mut second = Watching::new(real(&small), nothing_ignored(), nudges, shared, Some(3));
        second.begin(&mut recording()).unwrap();
        assert_eq!(shared.held.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn folders_made_while_a_location_is_watched_are_held_to_the_room() {
        let dir = tempfile::tempdir().unwrap();
        // 10 less a tenth: room for 9.
        let mut watching = limited(dir.path(), nothing_ignored(), Some(10));
        let root = watching.real.clone();
        let mut watcher = recording();
        watching.begin(&mut watcher).unwrap();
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
        watching.begin(&mut watcher).unwrap();
        assert_eq!(held(&watching), 3);
        std::fs::rename(&lower, &upper).unwrap();
        // Where case doesn't matter (macOS, a USB drive, an SMB share),
        // the old name still finds the folder; elsewhere, a folder made
        // there has an event of its own. Either way, the rename alone
        // doesn't watch what's at the old name.
        if !lower.exists() {
            std::fs::create_dir_all(lower.join("Extras")).unwrap();
        }
        let renamed = |mode| {
            let event = Event::new(EventKind::Modify(ModifyKind::Name(mode)));
            match mode {
                RenameMode::From => event.add_path(lower.clone()),
                RenameMode::To => event.add_path(upper.clone()),
                _ => event.add_path(lower.clone()).add_path(upper.clone()),
            }
        };
        // inotify tells of a rename three times: from, to, and both.
        for mode in [RenameMode::From, RenameMode::To, RenameMode::Both] {
            watching.follow(&mut watcher, &renamed(mode), false).unwrap();
        }
        let left: Vec<_> = watching.watched.iter().cloned().collect();
        assert_eq!(left, [root.clone(), upper.clone(), upper.join("Extras")]);
        assert_eq!(held(&watching), 3);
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
        watching.begin(&mut watcher).unwrap();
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
        let left: Vec<_> = watching.watched.iter().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("New (2002) Extras")]);
        assert_eq!(held(&watching), 2);

        // Events lost: what went is forgotten, what came is watched.
        std::fs::remove_dir(root.join("New (2002) Extras")).unwrap();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        watching.follow(&mut watcher, &lost, true).unwrap();
        let left: Vec<_> = watching.watched.iter().cloned().collect();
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
        let mut watcher = recording();
        watching.begin(&mut watcher).unwrap();
        assert_eq!(held(&watching), 3);
        // Old was renamed to New while events were lost: as many folders
        // as before.
        std::fs::rename(root.join("Old (2001)"), root.join("New (2002)")).unwrap();
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        watching.follow(&mut watcher, &lost, true).unwrap();
        let left: Vec<_> = watching.watched.iter().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("New (2002)"), root.join("New (2002)/Extras")]);
        assert_eq!(held(&watching), 3);
    }

    #[test]
    fn the_folders_under_one_that_cant_be_watched_are_watched() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        let mut watcher = recording();
        watcher.refused = Some("Old (2001)");
        watching.begin(&mut watcher).unwrap();
        watcher.watched.sort();
        assert_eq!(watcher.watched, [root.clone(), root.join("Old (2001)/Extras")]);
        assert_eq!(held(&watching), 2, "one that can't be watched isn't counted");

        // Watched, then refused when watched again after events were lost,
        // it's no longer counted.
        let mut watcher = recording();
        watching.watch_under(&mut watcher, &root, None).unwrap();
        assert_eq!(held(&watching), 3);
        watcher.refused = Some("Old (2001)");
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        watching.follow(&mut watcher, &lost, true).unwrap();
        assert_eq!(held(&watching), 2);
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
        watching.begin(&mut watcher).unwrap();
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
        watching.begin(&mut recording()).unwrap();
        let folder = root.join("New (2002)");
        std::fs::create_dir(&folder).unwrap();
        // Others hold the last of the room, and no start is under way: it
        // takes the starts' turn, finds none left still, and fails.
        watching.shared.held.fetch_add(1, Ordering::Relaxed);
        assert!(watching.follow(&mut recording(), &made(&folder), false).is_err());
        assert!(watching.shared.starting.try_lock().is_ok(), "the turn is given back");
        // Given back, it's taken.
        watching.shared.held.fetch_sub(1, Ordering::Relaxed);
        watching.follow(&mut recording(), &made(&folder), false).unwrap();
        assert_eq!(held(&watching), 2);
    }
}
