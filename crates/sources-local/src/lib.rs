//! The `local` backend ([sources.md](../../../specs/sources.md#backends)):
//! folders on this computer, network shares it mounts (SMB, NFS) included.
//! It's the only part of the server that touches the file system for media.
//!
//! One connection stands for this computer and takes no settings; each
//! location's root is an absolute folder. Everything is read inside that
//! root: a path can't name `..` ([`SourcePath`]), and a symbolic link is
//! followed only where it leads to somewhere inside the root, so one that
//! leads out is neither walked nor read. A link to a folder isn't walked
//! at all: inside the root, its folder is walked where it really is, so
//! each file has one path whatever order folders are read in.
//!
//! Every file and folder is opened beneath an open handle on the root
//! (`cap-std`: `openat2` with `RESOLVE_BENEATH` on Linux, one name at a time
//! without following links elsewhere), so a folder swapped for a link to
//! elsewhere while it's read can't take a read or a walk out of the root.
//! A link is found with its path first, since one may name its file by an
//! absolute path inside the root, and then opened beneath the root like
//! anything else. What's left: a `Path` handed to the transcoder is opened
//! later, by it.
//!
//! Changes come as file system events ([`ChangeSupport::Push`]): a watch
//! on the root nudges the scanner, which walks the location and compares.
//! A share that sends no events for others' changes (NFS, SMB, AFP,
//! WebDAV) isn't watched: its watch ends at once, and it's walked on a
//! schedule instead (scanning.md#finding-changes).

use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use bytes::BytesMut;
use cap_std::fs::{Dir, Metadata};
use futures_util::stream::{self, BoxStream, StreamExt};
use integrations::{
    BoxFuture, Config, Connection, ConnectionContext, Health, Integration, OpenError, Opened, Role, RoleHandle,
    Secrets, Summary,
};
use schemars::Schema;
use sources_api::{
    Backend, ByteStream, Capabilities, ChangeSupport, CostClass, Drive, Entry, EntryKind, Ignore, Locator,
    LocatorSupport, Nudge, PathError, Reader, Source, SourceError, SourcePath,
};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

mod watch;

/// How deep a walk goes below a location's root.
const MAX_DEPTH: usize = 64;
/// The most a read asks the file system for at once. Each is a trip to a
/// blocking thread: 64 KiB at a time took over 50% more processor time.
const CHUNK: usize = 256 * 1024;

/// The `local` integration.
#[derive(Debug, Default)]
pub struct Local;

impl Integration for Local {
    fn id(&self) -> &'static str {
        "local"
    }

    fn roles(&self) -> &'static [Role] {
        &[Role::Source]
    }

    /// No settings: the connection is this computer.
    fn config_schema(&self) -> Schema {
        let mut schema = serde_json::Map::new();
        schema.insert("type".into(), "object".into());
        schema.insert("additionalProperties".into(), false.into());
        Schema::from(schema)
    }

    fn open<'a>(
        &'a self,
        _cx: ConnectionContext,
        _config: Config,
        _secrets: Secrets,
    ) -> BoxFuture<'a, Result<Opened, OpenError>> {
        let backend: Arc<dyn Backend> = Arc::new(LocalBackend);
        let opened = Opened { connection: Arc::new(LocalConnection { backend }), summary: Summary::default() };
        Box::pin(std::future::ready(Ok(opened)))
    }
}

struct LocalConnection {
    backend: Arc<dyn Backend>,
}

impl Connection for LocalConnection {
    /// This computer is always there; a location that isn't says so
    /// itself.
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(std::future::ready(Health::Online))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::Source).then(|| sources_api::backend_handle(self.backend.clone()))
    }
}

/// The local connection's name as it's saved: the API says it in the
/// request's language (`connections.thisComputer`).
pub const THIS_COMPUTER: &str = "This computer";

#[derive(Debug, thiserror::Error)]
pub enum ThisComputerError {
    #[error("the local integration isn't registered")]
    NotRegistered,
    #[error(transparent)]
    Store(#[from] integrations::StoreError),
    #[error(transparent)]
    Open(#[from] integrations::OpenFailed),
}

/// The connection that stands for this computer: saved the first time it's
/// asked for, and open.
pub async fn this_computer(connections: &integrations::Connections) -> Result<uuid::Uuid, ThisComputerError> {
    // One at a time, so the start and a library being added at once save
    // one connection, not two.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    let saved = connections.store().list().await?.into_iter().find(|info| info.integration == "local");
    let id = match saved {
        Some(info) => info.id,
        None => {
            let local = connections.registry().get("local").ok_or(ThisComputerError::NotRegistered)?.clone();
            let info = connections
                .store()
                .create(local.as_ref(), THIS_COMPUTER, &[Role::Source], serde_json::json!({}))
                .await?;
            info.id
        }
    };
    if connections.get(id).is_none() {
        connections.open(id).await?;
    }
    Ok(id)
}

/// The most folders [`browse`] lists from one folder.
pub const BROWSE_AT_MOST: usize = 5000;
/// The most entries [`browse`] reads from one folder, files included.
const BROWSE_READ_AT_MOST: usize = 200_000;

/// A folder's folders, for choosing a location's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// The folder listed; `None` for the top (`/`, or the drives on
    /// Windows).
    pub path: Option<PathBuf>,
    /// The one above, where there is one.
    pub parent: Option<PathBuf>,
    pub folders: Vec<Folder>,
    /// More than [`BROWSE_AT_MOST`] were there.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub path: PathBuf,
}

/// Names that are the system's, not media: hidden, a NAS's or a disk's own.
fn system_folder(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "@eaDir" | "#recycle" | "#snapshot" | "$RECYCLE.BIN" | "System Volume Information" | "lost+found"
        )
}

/// The folders in `path` (absolute), or at the top: for administrators
/// choosing where a library's files are, so it lists any folder the server
/// can read. Links to folders are listed, as the folders they lead to.
pub async fn browse(path: Option<&Path>) -> io::Result<Folders> {
    let path = path.map(Path::to_path_buf);
    tokio::task::spawn_blocking(move || browse_now(path)).await.map_err(io::Error::other)?
}

fn browse_now(path: Option<PathBuf>) -> io::Result<Folders> {
    let (listed, real) = match path {
        Some(path) => {
            let path = normal_folder(&path)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not an absolute path, or has `..`"))?;
            let real = std::fs::canonicalize(&path)?;
            (Some(path), real)
        }
        None if cfg!(windows) => return Ok(drives()),
        None => (None, PathBuf::from("/")),
    };
    // Every folder's name is read and sorted before the list is cut, so
    // what's shown is the first in order; a folder holding more than a
    // listing could ever need is read only so far.
    let mut names = Vec::new();
    for found in std::fs::read_dir(&real)?.take(BROWSE_READ_AT_MOST) {
        let Ok(found) = found else { continue };
        let Ok(name) = found.file_name().into_string() else { continue };
        if system_folder(&name) || !std::fs::metadata(found.path()).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        names.push(name);
    }
    names.sort_by_cached_key(|name| name.to_lowercase());
    let more = names.len() > BROWSE_AT_MOST;
    names.truncate(BROWSE_AT_MOST);
    let base = listed.as_deref().unwrap_or(Path::new("/"));
    let folders = names.into_iter().map(|name| Folder { path: base.join(&name), name }).collect();
    let parent = listed.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    let parent = if cfg!(windows) { parent } else { parent.filter(|_| listed.as_deref() != Some(Path::new("/"))) };
    Ok(Folders { path: listed, parent, folders, more })
}

/// The drives there are, on Windows.
fn drives() -> Folders {
    let folders = (b'A'..=b'Z')
        .map(|letter| format!("{}:\\", letter as char))
        .filter(|drive| Path::new(drive).is_dir())
        .map(|drive| Folder { name: drive.clone(), path: PathBuf::from(drive) })
        .collect();
    Folders { path: None, parent: None, folders, more: false }
}

/// The folders of this computer.
#[derive(Debug, Default)]
pub struct LocalBackend;

impl Backend for LocalBackend {
    /// `root` is an absolute folder. It needn't be there: a root that's
    /// gone opens, and reading it says it's offline. A share unmounted from
    /// a mount point that stays behind, empty, reads as empty; telling that
    /// from a library emptied is the scanner's (scanning.md#finding-changes).
    fn at(&self, root: &str) -> Result<Arc<dyn Source>, SourceError> {
        let path = Path::new(root);
        if root.contains('\0') || !path.is_absolute() {
            return Err(SourceError::BadRoot(root.to_owned()));
        }
        Ok(Arc::new(LocalSource::new(path.to_path_buf())))
    }

    /// An absolute folder, without `.`, `..`, doubled separators or a
    /// trailing one. Links in it aren't resolved: the folder is kept as
    /// the owner named it.
    fn root(&self, given: &str) -> Result<String, SourceError> {
        normal_folder(Path::new(given))
            .and_then(|path| path.into_os_string().into_string().ok())
            .ok_or_else(|| SourceError::BadRoot(given.to_owned()))
    }
}

/// `path` written one way, if it's absolute and has no `.` or `..`.
fn normal_folder(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return None;
    }
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            // Windows drops a name's trailing dots and spaces, so `Movies `
            // would open `Movies` but be kept as another root.
            #[cfg(windows)]
            Component::Normal(name) if name.to_str().is_none_or(|n| n.ends_with([' ', '.'])) => return None,
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => normal.push(component),
            Component::CurDir | Component::ParentDir => return None,
        }
    }
    Some(normal)
}

/// One folder on this computer, made only by [`LocalBackend::at`].
#[derive(Debug)]
struct LocalSource {
    root: PathBuf,
    capabilities: Capabilities,
}

/// The root, opened: where it really is, and a handle everything else is
/// opened beneath.
#[derive(Clone)]
struct Root {
    real: Arc<PathBuf>,
    dir: Arc<Dir>,
}

/// Where a path really is, relative to the root, with no links in it.
type Resolved = Option<(PathBuf, Metadata)>;

impl LocalSource {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            capabilities: Capabilities {
                changes: ChangeSupport::Push,
                random_access: true,
                locators: LocatorSupport { path: true, url: false, proxy: true },
                // Hard links within a file system, once automation writes.
                write: None,
                cost: CostClass::Free,
                max_concurrency: 16,
                expiring_locations: false,
            },
        }
    }

    /// The root, opened; offline if it can't be.
    async fn open_root(&self) -> Result<Root, SourceError> {
        let root = self.root.clone();
        blocking(move || {
            let real = std::fs::canonicalize(&root).map_err(SourceError::Offline)?;
            let dir = Dir::open_ambient_dir(&real, cap_std::ambient_authority()).map_err(SourceError::Offline)?;
            Ok(Root { real: Arc::new(real), dir: Arc::new(dir) })
        })
        .await
    }

    async fn resolve(&self, path: &SourcePath) -> Result<(Root, Resolved), SourceError> {
        let root = self.open_root().await?;
        let host = host_path(&root.real, path)?;
        let resolved = blocking({
            let (root, path) = (root.clone(), path.clone());
            move || resolve(&root, &host, &path)
        })
        .await?;
        Ok((root, resolved))
    }

    async fn file(&self, path: &SourcePath) -> Result<(Root, PathBuf), SourceError> {
        match self.resolve(path).await? {
            (root, Some((rel, meta))) if meta.is_file() => Ok((root, rel)),
            _ => Err(SourceError::NotFound),
        }
    }
}

/// Where `path` (at `host`, the root's real path joined with its names)
/// really is: a file or a folder inside the root. `None` if it isn't there,
/// leads outside, or is something else (a pipe, a socket, a device).
fn resolve(root: &Root, host: &Path, path: &SourcePath) -> Result<Resolved, SourceError> {
    let real = match std::fs::canonicalize(host) {
        Ok(real) => real,
        Err(err) if gone(&err) => return Ok(None),
        Err(err) => return Err(unreadable(path, err)),
    };
    let Ok(rel) = real.strip_prefix(&*root.real) else {
        tracing::debug!(path = %path, "a link leads outside the location");
        return Ok(None);
    };
    let meta = if rel.as_os_str().is_empty() { root.dir.dir_metadata() } else { root.dir.metadata(rel) };
    match meta {
        Ok(meta) if meta.is_file() || meta.is_dir() => Ok(Some((rel.to_path_buf(), meta))),
        Ok(_) => Ok(None),
        Err(err) if gone(&err) || escaped(&err) => Ok(None),
        Err(err) => Err(unreadable(path, err)),
    }
}

impl Source for LocalSource {
    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// A folder or entry that can't be read gives an error and the walk
    /// goes on, so the listing is known to be incomplete: a full listing
    /// ([`Source::changes`]) then fails rather than leave it out.
    fn walk<'a>(&'a self, under: &'a SourcePath) -> BoxStream<'a, Result<Entry, SourceError>> {
        let walker = Walker {
            source: self,
            under: Some(under.clone()),
            root: None,
            waiting: Vec::new(),
            ready: VecDeque::new(),
        };
        stream::unfold(walker, |mut walker| async move { walker.next().await.map(|entry| (entry, walker)) }).boxed()
    }

    /// Nudges on any change under the root but a read, or in what the
    /// caller ignores ([`watch`]). Setting up the watch reads the disk, so
    /// it's done once the stream is first polled; a root that can't be
    /// read, or is on a share, ends the stream there.
    fn watch(&self, ignore: Ignore) -> Option<BoxStream<'static, Nudge>> {
        let root = self.root.clone();
        let started = async move {
            let (nudges, nudged) = tokio::sync::mpsc::channel(1);
            let shown = root.clone();
            match blocking(move || watch::start(&root, ignore, nudges)).await {
                Ok(()) => Some(nudged),
                Err(err @ (SourceError::Unsupported(_) | SourceError::Offline(_))) => {
                    tracing::debug!(root = %shown.display(), "the location isn't watched, but walked: {err}");
                    None
                }
                Err(err) => {
                    tracing::warn!(root = %shown.display(), "the location can't be watched, so it's walked: {err}");
                    None
                }
            }
        };
        // The watch's thread holds the only sender: the stream ends when
        // the watch stops, and dropping the stream stops the watch.
        let nudges = stream::once(started).flat_map(|nudged| match nudged {
            Some(nudged) => {
                stream::unfold(nudged, |mut nudged| async move { nudged.recv().await.map(|nudge| (nudge, nudged)) })
                    .boxed()
            }
            None => stream::empty().boxed(),
        });
        Some(nudges.boxed())
    }

    fn stat<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>, SourceError>> {
        Box::pin(async move { Ok(self.resolve(path).await?.1.map(|(_, meta)| entry(path.clone(), &meta))) })
    }

    fn read<'a>(
        &'a self,
        path: &'a SourcePath,
        range: Option<Range<u64>>,
    ) -> BoxFuture<'a, Result<ByteStream, SourceError>> {
        Box::pin(async move {
            let (start, end) = match range {
                Some(range) if range.start > range.end => return Err(SourceError::BadRange),
                Some(range) => (range.start, range.end),
                None => (0, u64::MAX),
            };
            let (root, rel) = self.file(path).await?;
            let (file, size) = blocking({
                let path = path.clone();
                move || open_file(&root, &rel, &path)
            })
            .await?;
            let mut file = File::from_std(file);
            file.seek(SeekFrom::Start(start)).await.map_err(|err| unreadable(path, err))?;
            let reader = file.take(end - start);
            // A small file takes a small buffer, a byte over its size: once
            // that's filled the file has grown, and the rest is read in full
            // chunks.
            let left = usize::try_from(size.saturating_sub(start)).unwrap_or(CHUNK);
            let first = left.saturating_add(1).min(CHUNK);
            let chunks = stream::try_unfold((reader, first), |(mut reader, chunk)| async move {
                let limit = usize::try_from(reader.limit()).unwrap_or(CHUNK);
                let mut buf = BytesMut::with_capacity(chunk.min(limit));
                match reader.read_buf(&mut buf).await? {
                    0 => Ok(None),
                    read => Ok(Some((buf.freeze(), (reader, if read < chunk { chunk } else { CHUNK })))),
                }
            });
            Ok(chunks.boxed())
        })
    }

    /// One open, and each range read at its offset, off the async threads.
    fn read_ranges<'a>(
        &'a self,
        path: &'a SourcePath,
        ranges: &'a [Range<u64>],
        most: usize,
    ) -> BoxFuture<'a, Result<Vec<Vec<u8>>, SourceError>> {
        Box::pin(async move {
            if ranges.iter().any(|range| range.start > range.end) {
                return Err(SourceError::BadRange);
            }
            let (root, rel) = self.file(path).await?;
            let (path, ranges) = (path.clone(), ranges.to_vec());
            blocking(move || {
                let (mut file, size) = open_file(&root, &rel, &path)?;
                ranges
                    .into_iter()
                    .map(|range| {
                        let (start, end) = (range.start.min(size), range.end.min(size));
                        let len = usize::try_from(end - start).unwrap_or(usize::MAX).min(most);
                        let mut bytes = Vec::with_capacity(len);
                        file.seek(SeekFrom::Start(start)).map_err(|err| unreadable(&path, err))?;
                        // Short only where the file shrank since it was opened.
                        (&mut file)
                            .take(u64::try_from(len).unwrap_or(u64::MAX))
                            .read_to_end(&mut bytes)
                            .map_err(|err| unreadable(&path, err))?;
                        Ok(bytes)
                    })
                    .collect()
            })
            .await
        })
    }

    fn locate<'a>(&'a self, path: &'a SourcePath, reader: Reader) -> BoxFuture<'a, Result<Locator, SourceError>> {
        Box::pin(async move {
            let (root, rel) = self.file(path).await?;
            Ok(match reader {
                Reader::Server | Reader::Transcoder => Locator::Path(root.real.join(rel)),
                // A player is streamed by the server.
                Reader::Client => Locator::Proxy,
            })
        })
    }
}

/// The file at `rel` under the root, opened beneath it, and its size: not
/// found where it's gone, leads outside, or isn't a file now.
fn open_file(root: &Root, rel: &Path, path: &SourcePath) -> Result<(std::fs::File, u64), SourceError> {
    let file = root.dir.open(rel).map_err(|err| match gone(&err) || escaped(&err) {
        true => SourceError::NotFound,
        false => unreadable(path, err),
    })?;
    let file = file.into_std();
    match file.metadata() {
        Ok(meta) if meta.is_file() => Ok((file, meta.len())),
        Ok(_) => Err(SourceError::NotFound),
        Err(err) => Err(unreadable(path, err)),
    }
}

/// Runs file system calls off the async threads, as `tokio::fs` does.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, SourceError> + Send + 'static,
) -> Result<T, SourceError> {
    tokio::task::spawn_blocking(work).await.map_err(|err| SourceError::Io(io::Error::other(err)))?
}

/// `path` under the root's real path, refusing on Windows a name that would
/// split it or name a drive.
fn host_path(root: &Path, path: &SourcePath) -> Result<PathBuf, SourceError> {
    let mut host = root.to_path_buf();
    for name in path.names() {
        host.push(checked_name(name)?);
    }
    Ok(host)
}

/// `path` relative to the root, as names to open beneath it.
fn relative(path: &SourcePath) -> PathBuf {
    path.names().collect()
}

fn checked_name(name: &str) -> Result<&str, SourceError> {
    if cfg!(windows) && name.contains(['\\', ':']) {
        return Err(PathError::BadName.into());
    }
    Ok(name)
}

fn gone(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// `cap-std` refused to leave the root: what was a folder is now a link to
/// elsewhere. Its error carries no system error code, as a refusal by the
/// system does.
fn escaped(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied && err.raw_os_error().is_none()
}

fn unreadable(path: &SourcePath, err: io::Error) -> SourceError {
    SourceError::Unreadable { path: path.clone(), err }
}

fn entry(path: SourcePath, meta: &Metadata) -> Entry {
    let kind = if meta.is_dir() { EntryKind::Folder } else { EntryKind::File };
    let size = if kind == EntryKind::File { meta.len() } else { 0 };
    let modified = meta.modified().ok().and_then(|time| time.into_std().duration_since(UNIX_EPOCH).ok());
    Entry {
        path,
        kind,
        size,
        modified: modified.and_then(|since| i64::try_from(since.as_millis()).ok()),
        version: (kind == EntryKind::File).then(|| version(meta, modified.map_or(0, |since| since.as_nanos()))),
        drive: None,
    }
}

/// The drive mounted at the folder `name` of `dir`, itself on `parent`
/// (a device number): none when both are on one file system. The folder is
/// opened to look, so a share mounted when it's first used is by then.
#[cfg(unix)]
fn drive(parent: Option<u64>, dir: &Dir, name: &str, meta: &Metadata) -> Option<Drive> {
    use cap_std::fs::MetadataExt;

    if parent? == meta.dev() {
        return None;
    }
    let mounted = dir.open_dir(name).ok().filter(|dir| !made_when_mounted(dir));
    let identity = mounted.and_then(|dir| dir.dir_metadata().ok()).and_then(|meta| {
        // Most file systems number their top folder the same: without the
        // time it was made (FAT keeps none, and Linux tells it from 4.11
        // on), two can't be told apart. The device number says nothing: it
        // goes by the order drives are connected in.
        let made = meta.created().ok()?.into_std().duration_since(UNIX_EPOCH).ok().filter(|made| !made.is_zero())?;
        Some(format!("{}:{}", meta.ino(), made.as_nanos()))
    });
    Some(Drive { identity })
}

/// Whether the file system `dir` is on gives the time it was mounted as the
/// one its top folder was made: Linux's exFAT does, which keeps no such time.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(clippy::unnecessary_cast, clippy::cast_lossless, clippy::cast_possible_wrap)]
fn made_when_mounted(dir: &Dir) -> bool {
    const EXFAT_SUPER_MAGIC: i64 = 0x2011_bab0;
    rustix::fs::fstatfs(dir).is_ok_and(|stat| (stat.f_type as i64) & 0xffff_ffff == EXFAT_SUPER_MAGIC)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn made_when_mounted(_dir: &Dir) -> bool {
    false
}

/// Windows doesn't say which volume a listed folder is on, and a folder a
/// drive is mounted at is a link there, which isn't walked.
#[cfg(not(unix))]
fn drive(_parent: Option<u64>, _dir: &Dir, _name: &str, _meta: &Metadata) -> Option<Drive> {
    None
}

/// The file system `dir` is on, as a device number.
#[cfg(unix)]
fn device(dir: &Dir) -> Option<u64> {
    use cap_std::fs::MetadataExt;
    dir.dir_metadata().ok().map(|meta| meta.dev())
}

#[cfg(not(unix))]
fn device(_dir: &Dir) -> Option<u64> {
    None
}

/// What changes when the file does: its time, the time its inode last
/// changed (which no one can set), and its size. Not the inode itself,
/// which some network mounts number afresh each time they're mounted.
#[cfg(unix)]
fn version(meta: &Metadata, nanos: u128) -> String {
    use cap_std::fs::MetadataExt;
    format!("{nanos}:{}.{}:{}", meta.ctime(), meta.ctime_nsec(), meta.len())
}

#[cfg(not(unix))]
fn version(meta: &Metadata, nanos: u128) -> String {
    format!("{nanos}:{}", meta.len())
}

/// A walk, a folder at a time, each folder listed beneath the root. Links
/// to folders aren't followed, so it can't loop.
struct Walker<'a> {
    source: &'a LocalSource,
    /// Where the walk starts, until it has.
    under: Option<SourcePath>,
    root: Option<Root>,
    /// Folders to list: where each is beneath the root, its path, its depth.
    waiting: Vec<(PathBuf, SourcePath, usize)>,
    /// What the last folder listed gave, still to give.
    ready: VecDeque<Result<Entry, SourceError>>,
}

impl Walker<'_> {
    async fn next(&mut self) -> Option<Result<Entry, SourceError>> {
        if let Some(under) = self.under.take()
            && let Err(err) = self.start(under).await
        {
            return Some(Err(err));
        }
        loop {
            if let Some(item) = self.ready.pop_front() {
                return Some(item);
            }
            let (rel, folder, depth) = self.waiting.pop()?;
            let root = self.root.clone()?;
            let listed = blocking(move || Ok(list(&root, &rel, &folder, depth))).await;
            match listed {
                Ok(listing) => {
                    for item in listing {
                        match item {
                            Listed::Entry(entry) => self.ready.push_back(Ok(entry)),
                            Listed::Folder(entry, rel) => {
                                self.waiting.push((rel, entry.path.clone(), depth + 1));
                                self.ready.push_back(Ok(entry));
                            }
                            Listed::Failed(err) => self.ready.push_back(Err(err)),
                        }
                    }
                }
                Err(err) => return Some(Err(err)),
            }
        }
    }

    async fn start(&mut self, under: SourcePath) -> Result<(), SourceError> {
        let (root, resolved) = self.source.resolve(&under).await?;
        let depth = under.names().count();
        match resolved {
            Some((rel, meta)) if meta.is_dir() => {
                // The root itself that can't be listed is offline: a share
                // whose credentials expired, a stale handle.
                if rel.as_os_str().is_empty() {
                    let dir = root.dir.clone();
                    blocking(move || dir.entries().map(drop).map_err(SourceError::Offline)).await?;
                }
                self.waiting.push((rel, under, depth));
                self.root = Some(root);
                Ok(())
            }
            Some(_) => Ok(()),
            None => Err(SourceError::NotFound),
        }
    }
}

enum Listed {
    Entry(Entry),
    /// A folder, and where it is beneath the root, to list next.
    Folder(Entry, PathBuf),
    Failed(SourceError),
}

/// One folder's entries, opened beneath the root.
fn list(root: &Root, rel: &Path, folder: &SourcePath, depth: usize) -> Vec<Listed> {
    let opened = if rel.as_os_str().is_empty() { root.dir.try_clone() } else { root.dir.open_dir(rel) };
    let dir = match opened {
        Ok(dir) => dir,
        Err(err) if gone(&err) || escaped(&err) => return Vec::new(),
        Err(err) => return vec![Listed::Failed(unreadable(folder, err))],
    };
    let entries = match dir.entries() {
        Ok(entries) => entries,
        Err(err) => return vec![Listed::Failed(unreadable(folder, err))],
    };
    let device = device(&dir);
    let mut listing = Vec::new();
    for found in entries {
        let found = match found {
            Ok(found) => found,
            Err(err) => {
                listing.push(Listed::Failed(unreadable(folder, err)));
                break;
            }
        };
        let Ok(name) = found.file_name().into_string() else {
            tracing::debug!(folder = %folder, "a name that isn't UTF-8 is left out");
            continue;
        };
        let path = match checked_name(&name).map(|name| folder.join(name)) {
            Ok(Ok(path)) => path,
            _ => {
                tracing::debug!(folder = %folder, "a name that can't be a path is left out");
                continue;
            }
        };
        match visit(root, &dir, device, &found, &name, path, depth) {
            Ok(Some(listed)) => listing.push(listed),
            Ok(None) => {}
            Err(err) => listing.push(Listed::Failed(err)),
        }
    }
    listing
}

fn visit(
    root: &Root,
    dir: &Dir,
    device: Option<u64>,
    found: &cap_std::fs::DirEntry,
    name: &str,
    path: SourcePath,
    depth: usize,
) -> Result<Option<Listed>, SourceError> {
    let kind = match found.file_type() {
        Ok(kind) => kind,
        Err(err) if gone(&err) => return Ok(None),
        Err(err) => return Err(unreadable(&path, err)),
    };
    if kind.is_symlink() {
        // A link counts only as the file it leads to inside the root.
        let host = host_path(&root.real, &path)?;
        return Ok(match resolve(root, &host, &path)? {
            Some((_, meta)) if meta.is_file() => Some(Listed::Entry(entry(path, &meta))),
            Some(_) => {
                tracing::debug!(path = %path, "a link to a folder isn't walked");
                None
            }
            None => None,
        });
    }
    // Windows answers a listing's metadata from the folder's index, which
    // it updates lazily (a folder's time lags the files added to it), so
    // there each entry is looked at itself. Elsewhere the listing's is.
    let meta = if cfg!(windows) { dir.symlink_metadata(name) } else { found.metadata() };
    let meta = match meta {
        Ok(meta) => meta,
        Err(err) if gone(&err) => return Ok(None),
        Err(err) => return Err(unreadable(&path, err)),
    };
    if meta.is_dir() {
        if depth + 1 >= MAX_DEPTH {
            tracing::warn!(path = %path, "a folder deeper than {MAX_DEPTH} isn't walked");
            return Ok(Some(Listed::Entry(entry(path, &meta))));
        }
        let rel = relative(&path);
        let drive = drive(device, dir, name, &meta);
        return Ok(Some(Listed::Folder(Entry { drive, ..entry(path, &meta) }, rel)));
    }
    // Sockets, pipes and devices are left out.
    Ok(meta.is_file().then(|| Listed::Entry(entry(path, &meta))))
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A root holding `Movies/Heat.mkv`, and a folder outside it holding
    /// `secret.txt`.
    fn setup() -> (tempfile::TempDir, Root, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(root.join("Movies")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("Movies/Heat.mkv"), b"heat").unwrap();
        std::fs::write(outside.join("secret.txt"), b"not yours").unwrap();
        let real = std::fs::canonicalize(&root).unwrap();
        let handle = Dir::open_ambient_dir(&real, cap_std::ambient_authority()).unwrap();
        (dir, Root { real: Arc::new(real), dir: Arc::new(handle) }, outside)
    }

    /// `Movies` swapped for a link to the outside folder, after it was
    /// resolved and before it's opened.
    fn swap(root: &Root, outside: &Path) {
        std::fs::remove_dir_all(root.real.join("Movies")).unwrap();
        symlink(outside, root.real.join("Movies")).unwrap();
    }

    #[test]
    fn a_read_cant_follow_a_folder_swapped_for_a_link() {
        let (_dir, root, outside) = setup();
        let resolved = resolve(&root, &root.real.join("Movies/Heat.mkv"), &SourcePath::new("Movies/Heat.mkv").unwrap());
        assert!(resolved.unwrap().is_some());
        swap(&root, &outside);
        std::fs::write(outside.join("Heat.mkv"), b"outside").unwrap();
        let err = root.dir.open("Movies/Heat.mkv").unwrap_err();
        assert!(escaped(&err), "{err:?}");
    }

    #[test]
    fn a_walk_cant_list_a_folder_swapped_for_a_link() {
        let (_dir, root, outside) = setup();
        let movies = SourcePath::new("Movies").unwrap();
        assert_eq!(list(&root, Path::new("Movies"), &movies, 1).len(), 1);
        swap(&root, &outside);
        assert!(list(&root, Path::new("Movies"), &movies, 1).is_empty());
    }

    #[test]
    fn a_folder_on_another_file_system_is_a_drive() {
        let (_dir, root, _outside) = setup();
        let here = device(&root.dir).unwrap();
        let meta = root.dir.symlink_metadata("Movies").unwrap();
        assert_eq!(drive(Some(here), &root.dir, "Movies", &meta), None, "on its parent's");
        assert_eq!(drive(None, &root.dir, "Movies", &meta), None, "not known");
        // As if its parent were on another.
        let there = drive(Some(here + 1), &root.dir, "Movies", &meta).unwrap();
        std::fs::write(root.real.join("Movies/Ronin.mkv"), b"ronin").unwrap();
        let meta = root.dir.symlink_metadata("Movies").unwrap();
        assert_eq!(drive(Some(here + 1), &root.dir, "Movies", &meta), Some(there), "the same whatever is on it");
        let listed = list(&root, Path::new(""), &SourcePath::root(), 0);
        assert!(matches!(&listed[..], [Listed::Folder(Entry { drive: None, .. }, _)]));
    }

    #[test]
    fn a_real_refusal_isnt_taken_for_an_escape() {
        let refused = io::Error::from_raw_os_error(13);
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        assert!(!escaped(&refused));
    }
}
