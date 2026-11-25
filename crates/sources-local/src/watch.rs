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
//! for each file, `#snapshot`, hidden folders). FSEvents (macOS) and
//! Windows watch a whole tree with one. kqueue (FreeBSD) holds a file open
//! for each file it watches, so there nothing is watched.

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
    let mut watching = Watching { real, ignore, nudges, held: 0 };
    if PER_FOLDER {
        let folders = watching.folders_under(&watching.real);
        // Taking every watch there is, to fail at the last, would leave
        // none for other locations. Other programs' watches aren't known:
        // some are left for them.
        let held = HELD.load(Ordering::Relaxed);
        if let Some(limit) = watch_limit().filter(|limit| folders.len().saturating_add(held) > limit * 9 / 10) {
            return Err(SourceError::Io(std::io::Error::other(format!(
                "it has {} folders, and other locations hold {held} watches, of the {limit} inotify allows \
                 (fs.inotify.max_user_watches)",
                folders.len()
            ))));
        }
        watching.watch_all(&mut watcher, &folders)?;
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

/// The folders watched one by one, by all locations: inotify's limit is
/// the user's, not each watch's.
static HELD: AtomicUsize = AtomicUsize::new(0);

struct Watching {
    /// The root, where it really is.
    real: PathBuf,
    ignore: Ignore,
    nudges: mpsc::Sender<Nudge>,
    /// How many of [`HELD`] are this watch's.
    held: usize,
}

impl Drop for Watching {
    fn drop(&mut self) {
        HELD.fetch_sub(self.held, Ordering::Relaxed);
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
            if PER_FOLDER && matches!(event.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))) {
                for path in &event.paths {
                    let folders = self.folders_under(path);
                    if let Err(err) = self.watch_all(&mut watcher, &folders) {
                        tracing::warn!(root = %self.real.display(), "the location can't be watched: {err}");
                        self.nudge();
                        return;
                    }
                }
            }
            // An event with no paths is events lost.
            if event.paths.is_empty() || event.paths.iter().any(|path| self.tells(&event, path)) {
                self.nudge();
            }
        }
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

    /// The folder at `path` and every folder under it, leaving out those
    /// ignored and links: a link to a folder is watched where it really
    /// is, if that's inside the root.
    fn folders_under(&self, path: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![path.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&folder) else { continue };
            let depth = folder.strip_prefix(&self.real).map_or(usize::MAX, |rel| rel.components().count());
            if !meta.is_dir() || depth > MAX_DEPTH || (depth > 0 && self.ignored(&folder, Some(EntryKind::Folder))) {
                continue;
            }
            if let Ok(entries) = std::fs::read_dir(&folder) {
                folders.extend(entries.flatten().filter(|e| e.file_type().is_ok_and(|k| k.is_dir())).map(|e| e.path()));
            }
            found.push(folder);
        }
        found
    }

    /// Watches each of `folders` by itself. A folder gone meanwhile is no
    /// failure; reaching the system's limit is.
    fn watch_all(&mut self, watcher: &mut RecommendedWatcher, folders: &[PathBuf]) -> Result<(), SourceError> {
        for folder in folders {
            match watcher.watch(folder, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    // A folder watched again (renamed in) counts twice, so
                    // the count errs on the side of leaving watches free.
                    self.held += 1;
                    HELD.fetch_add(1, Ordering::Relaxed);
                }
                Err(err) if matches!(err.kind, ErrorKind::MaxFilesWatch) => return Err(failed(err)),
                Err(err) => tracing::debug!(folder = %folder.display(), "a folder isn't watched: {err}"),
            }
        }
        Ok(())
    }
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
