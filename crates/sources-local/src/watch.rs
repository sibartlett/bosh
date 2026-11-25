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
//! FSEvents (macOS) and Windows watch a whole tree with one. kqueue (FreeBSD) holds a file open
//! for each file it watches, so there nothing is watched.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self as std_mpsc, RecvTimeoutError};
use std::time::Duration;

use notify::event::{CreateKind, ModifyKind, RemoveKind};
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
    let mut watching = Watching { real, ignore, nudges, watched: BTreeSet::new(), counted: 0 };
    if PER_FOLDER {
        let root = watching.real.clone();
        // Taking every watch there is, to fail at the last, would leave
        // none for other locations. Other programs' watches aren't known:
        // some are left for them. The folders are counted, and their
        // watches set aside, before any is taken, so two locations
        // starting at once don't both count on the same room; folders made
        // while it starts are counted after, without a check.
        let limit = watch_limit();
        let room = limit.map_or(usize::MAX, |limit| limit - limit / 10);
        // Past the room left, the count is too many however many more.
        let folders = watching.count_under(&root, room.saturating_sub(HELD.load(Ordering::Relaxed)));
        if let Err(held) = set_aside(&HELD, folders, room) {
            return Err(SourceError::Io(std::io::Error::other(format!(
                "it has {}{folders} folders, and other locations hold {held} watches, of the {} inotify \
                 allows (fs.inotify.max_user_watches)",
                if folders > room.saturating_sub(held) { "over " } else { "" },
                limit.unwrap_or_default()
            ))));
        }
        watching.counted = folders;
        watching.watch_under(&mut watcher, &root)?;
        watching.recount();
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

/// The folders watched one by one, by all locations: inotify's limit is
/// the user's, not each watch's.
static HELD: AtomicUsize = AtomicUsize::new(0);

struct Watching {
    /// The root, where it really is.
    real: PathBuf,
    ignore: Ignore,
    nudges: mpsc::Sender<Nudge>,
    /// The folders watched one by one.
    watched: BTreeSet<PathBuf>,
    /// How many of [`HELD`] are this watch's: `watched`, each once, as of
    /// the last [`recount`](Self::recount).
    counted: usize,
}

impl Drop for Watching {
    fn drop(&mut self) {
        HELD.fetch_sub(self.counted, Ordering::Relaxed);
    }
}

/// What watches one folder by itself: notify's watcher, or a test's.
trait WatchFolder {
    fn watch_folder(&mut self, folder: &Path) -> notify::Result<()>;
}

impl WatchFolder for RecommendedWatcher {
    fn watch_folder(&mut self, folder: &Path) -> notify::Result<()> {
        self.watch(folder, RecursiveMode::NonRecursive)
    }
}

impl Watching {
    /// Nudges, unless a nudge is already waiting.
    fn nudge(&self) {
        let _ = self.nudges.try_send(Nudge);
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
    /// whole tree is looked at again.
    fn follow(&mut self, watcher: &mut impl WatchFolder, event: &Event, lost: bool) -> Result<(), SourceError> {
        let paths = if lost {
            // Counted again from what's watched now: those gone, and those
            // that can't be watched again, aren't.
            self.watched.clear();
            vec![self.real.clone()]
        } else if matches!(event.kind, EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))) {
            // A folder's watch goes with it: removed or unmounted, the
            // system drops it; renamed away, notify does. What's there now
            // (a folder made again, or renamed over it, or a mount point)
            // is watched below.
            for path in &event.paths {
                self.forget(path);
            }
            event.paths.clone()
        } else if matches!(event.kind, EventKind::Create(_)) {
            event.paths.clone()
        } else {
            Vec::new()
        };
        let watched = paths.iter().try_for_each(|path| self.watch_under(watcher, path));
        self.recount();
        watched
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
    /// watched before it's listed: a folder made in it meanwhile is then
    /// listed, or its event comes. Watched again (its event came after its
    /// parent's listing found it), a folder is counted once. A folder that
    /// can't be watched (gone meanwhile) is no failure, and those under it
    /// are still watched; reaching the system's limit is.
    fn watch_under(&mut self, watcher: &mut impl WatchFolder, path: &Path) -> Result<(), SourceError> {
        let mut folders = vec![path.to_path_buf()];
        while let Some(folder) = folders.pop() {
            if !self.watchable(&folder) {
                continue;
            }
            match watcher.watch_folder(&folder) {
                Ok(()) => {
                    folders.extend(subfolders(&folder));
                    self.watched.insert(folder);
                }
                Err(err) if matches!(err.kind, ErrorKind::MaxFilesWatch) => return Err(failed(err)),
                Err(err) => {
                    tracing::debug!(folder = %folder.display(), "a folder isn't watched: {err}");
                    folders.extend(subfolders(&folder));
                    self.watched.remove(&folder);
                }
            }
        }
        Ok(())
    }

    /// How many folders [`watch_under`](Self::watch_under) would watch
    /// under `path`, `path` too, counting no further than one past `most`.
    fn count_under(&self, path: &Path, most: usize) -> usize {
        let mut count = 0usize;
        let mut folders = vec![path.to_path_buf()];
        while let Some(folder) = folders.pop() {
            if count > most {
                break;
            }
            if self.watchable(&folder) {
                folders.extend(subfolders(&folder));
                count = count.saturating_add(1);
            }
        }
        count
    }

    /// Takes the folder at `path` and those under it out of `watched`.
    fn forget(&mut self, path: &Path) {
        let gone: Vec<PathBuf> =
            self.watched.range(path.to_path_buf()..).take_while(|p| p.starts_with(path)).cloned().collect();
        for folder in &gone {
            self.watched.remove(folder);
        }
    }

    /// Brings this watch's part of [`HELD`] up to date with `watched`.
    fn recount(&mut self) {
        let now = self.watched.len();
        if now > self.counted {
            HELD.fetch_add(now - self.counted, Ordering::Relaxed);
        } else {
            HELD.fetch_sub(self.counted - now, Ordering::Relaxed);
        }
        self.counted = now;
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

    use super::*;

    /// Records the folders it's asked to watch, and runs `then` after
    /// watching each, as another program might change the disk meanwhile;
    /// one whose name is `refused` it can't watch.
    struct Recording<F: FnMut(&Path)> {
        watched: Vec<PathBuf>,
        then: F,
        refused: Option<&'static str>,
    }

    fn recording() -> Recording<impl FnMut(&Path)> {
        Recording { watched: Vec::new(), then: |_: &Path| {}, refused: None }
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
    }

    fn watching(root: &Path, ignore: Ignore) -> Watching {
        let (nudges, _) = mpsc::channel(1);
        Watching { real: std::fs::canonicalize(root).unwrap(), ignore, nudges, watched: BTreeSet::new(), counted: 0 }
    }

    fn nothing_ignored() -> Ignore {
        Arc::new(|_: &SourcePath, _| false)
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
        let mut watcher = Recording {
            watched: Vec::new(),
            then: |folder: &Path| {
                if folder.ends_with("New (2002)") {
                    std::fs::create_dir(&made).unwrap();
                }
            },
            refused: None,
        };
        watching.watch_under(&mut watcher, &new).unwrap();
        assert_eq!(watcher.watched, [new, extras]);
    }

    #[test]
    fn a_folder_is_counted_once_however_often_it_is_watched_until_it_goes() {
        use notify::event::Flag;

        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        let new = root.join("New (2002)");
        std::fs::create_dir_all(new.join("Extras")).unwrap();
        std::fs::create_dir_all(root.join("New (2002) Extras")).unwrap();
        let mut watcher = recording();
        assert_eq!(watching.count_under(&root, usize::MAX), 4);
        assert_eq!(watching.count_under(&root, 1), 2, "it stops past the most");
        watching.watch_under(&mut watcher, &root).unwrap();
        assert_eq!(watching.watched.len(), 4);
        // Its event came after its parent's listing found it.
        let made = Event::new(EventKind::Create(CreateKind::Folder)).add_path(new.join("Extras"));
        watching.follow(&mut watcher, &made, false).unwrap();
        assert_eq!(watching.counted, 4);

        // Its Remove came after another folder was renamed over it.
        let removed = Event::new(EventKind::Remove(RemoveKind::Folder)).add_path(new.clone());
        watching.follow(&mut watcher, &removed, false).unwrap();
        assert_eq!(watching.counted, 4);
        std::fs::remove_dir_all(&new).unwrap();
        watching.follow(&mut watcher, &removed, false).unwrap();
        let left: Vec<_> = watching.watched.iter().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("New (2002) Extras")]);
        assert_eq!(watching.counted, 2);

        // Events lost: what went is forgotten, what came is watched.
        std::fs::remove_dir(root.join("New (2002) Extras")).unwrap();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        watching.follow(&mut watcher, &lost, true).unwrap();
        let left: Vec<_> = watching.watched.iter().cloned().collect();
        assert_eq!(left, [root.clone(), root.join("Old (2001)"), root.join("Old (2001)/Extras")]);
        assert_eq!(watching.counted, 3);
    }

    #[test]
    fn the_folders_under_one_that_cant_be_watched_are_watched() {
        let dir = tempfile::tempdir().unwrap();
        let mut watching = watching(dir.path(), nothing_ignored());
        let root = watching.real.clone();
        std::fs::create_dir_all(root.join("Old (2001)/Extras")).unwrap();
        let mut watcher = recording();
        watcher.refused = Some("Old (2001)");
        watching.watch_under(&mut watcher, &root).unwrap();
        watcher.watched.sort();
        assert_eq!(watcher.watched, [root.clone(), root.join("Old (2001)/Extras")]);

        // Watched, then refused when watched again after events were lost,
        // it's no longer counted.
        let mut watcher = recording();
        watching.watch_under(&mut watcher, &root).unwrap();
        watching.recount();
        assert_eq!(watching.counted, 3);
        watcher.refused = Some("Old (2001)");
        let lost = Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
        watching.follow(&mut watcher, &lost, true).unwrap();
        assert_eq!(watching.counted, 2);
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
        watching.watch_under(&mut watcher, &root).unwrap();
        watcher.watched.sort();
        assert_eq!(watcher.watched, [root.clone(), root.join("Old (2001)")]);
        assert_eq!(watching.count_under(&root, usize::MAX), 2);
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
}
