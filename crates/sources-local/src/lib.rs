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
//! Links are resolved, checked, then opened, so something that can write
//! in the folder could swap a folder for a link in between. A read checks
//! afterwards that what it opened is what it resolved; a walk checks each
//! folder again before it reads it. What's left: a `Path` handed to the
//! transcoder is opened later, by it.
//!
//! Changes are found by walking, for now ([`ChangeSupport::ListOnly`]); file
//! system events come with the scanner.

use std::fs::Metadata;
use std::io::{self, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use bytes::BytesMut;
use futures_util::stream::{self, BoxStream, StreamExt};
use integrations::{
    BoxFuture, Config, Connection, ConnectionContext, Health, Integration, OpenError, Opened, Role, RoleHandle,
    Secrets, Summary,
};
use schemars::Schema;
use sources_api::{
    Backend, ByteStream, Capabilities, ChangeSupport, CostClass, Entry, EntryKind, Locator, LocatorSupport, PathError,
    Reader, Source, SourceError, SourcePath,
};
use tokio::fs::{self, File, ReadDir};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

/// How deep a walk goes below a location's root.
const MAX_DEPTH: usize = 64;
/// The most a read asks the file system for at once.
const CHUNK: usize = 64 * 1024;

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
}

/// One folder on this computer, made only by [`LocalBackend::at`].
#[derive(Debug)]
struct LocalSource {
    root: PathBuf,
    capabilities: Capabilities,
}

impl LocalSource {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            capabilities: Capabilities {
                changes: ChangeSupport::ListOnly,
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

    /// The root as the file system names it, links resolved; offline if it
    /// can't be read.
    async fn real_root(&self) -> Result<PathBuf, SourceError> {
        let real = fs::canonicalize(&self.root).await.map_err(SourceError::Offline)?;
        let meta = fs::metadata(&real).await.map_err(SourceError::Offline)?;
        if !meta.is_dir() {
            return Err(SourceError::Offline(io::Error::new(io::ErrorKind::NotADirectory, "not a folder")));
        }
        Ok(real)
    }

    /// Where `path` really is, inside the root: a file or a folder. `None`
    /// if it isn't there, leads outside, or is something else (a pipe, a
    /// socket, a device).
    async fn resolve(&self, path: &SourcePath) -> Result<Option<(PathBuf, Metadata)>, SourceError> {
        let root = self.real_root().await?;
        let mut joined = root.clone();
        for name in path.names() {
            joined.push(checked_name(name)?);
        }
        let real = match fs::canonicalize(&joined).await {
            Ok(real) => real,
            Err(err) if gone(&err) => return Ok(None),
            Err(err) => return Err(unreadable(path, err)),
        };
        if !real.starts_with(&root) {
            tracing::debug!(path = %path, "a link leads outside the location");
            return Ok(None);
        }
        match fs::metadata(&real).await {
            Ok(meta) if meta.is_file() || meta.is_dir() => Ok(Some((real, meta))),
            Ok(_) => Ok(None),
            Err(err) if gone(&err) => Ok(None),
            Err(err) => Err(unreadable(path, err)),
        }
    }

    async fn file(&self, path: &SourcePath) -> Result<(PathBuf, Metadata), SourceError> {
        match self.resolve(path).await? {
            Some((real, meta)) if meta.is_file() => Ok((real, meta)),
            _ => Err(SourceError::NotFound),
        }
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
        let walker = Walker { source: self, under: Some(under.clone()), waiting: Vec::new(), reading: None };
        stream::unfold(walker, |mut walker| async move { walker.next().await.map(|entry| (entry, walker)) }).boxed()
    }

    fn stat<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>, SourceError>> {
        Box::pin(async move { Ok(self.resolve(path).await?.map(|(_, meta)| entry(path.clone(), &meta))) })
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
            let (real, resolved) = self.file(path).await?;
            let mut file = File::open(&real).await.map_err(|err| match gone(&err) {
                true => SourceError::NotFound,
                false => unreadable(path, err),
            })?;
            let opened = file.metadata().await.map_err(|err| unreadable(path, err))?;
            if !same_file(&opened, &resolved) {
                tracing::warn!(path = %path, "the file changed while it was opened; it isn't read");
                return Err(SourceError::NotFound);
            }
            file.seek(SeekFrom::Start(start)).await.map_err(|err| unreadable(path, err))?;
            let reader = file.take(end - start);
            let chunks = stream::try_unfold(reader, |mut reader| async move {
                let mut buf = BytesMut::with_capacity(CHUNK);
                match reader.read_buf(&mut buf).await? {
                    0 => Ok(None),
                    _ => Ok(Some((buf.freeze(), reader))),
                }
            });
            Ok(chunks.boxed())
        })
    }

    fn locate<'a>(&'a self, path: &'a SourcePath, reader: Reader) -> BoxFuture<'a, Result<Locator, SourceError>> {
        Box::pin(async move {
            let (real, _) = self.file(path).await?;
            Ok(match reader {
                Reader::Server | Reader::Transcoder => Locator::Path(real),
                // A player is streamed by the server.
                Reader::Client => Locator::Proxy,
            })
        })
    }
}

/// A file system name from a path's name, refusing on Windows what would
/// split it or name a drive.
fn checked_name(name: &str) -> Result<&str, SourceError> {
    if cfg!(windows) && name.contains(['\\', ':']) {
        return Err(PathError::BadName.into());
    }
    Ok(name)
}

fn gone(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn unreadable(path: &SourcePath, err: io::Error) -> SourceError {
    SourceError::Unreadable { path: path.clone(), err }
}

/// Whether the file opened is the one resolved: the same file on the same
/// device.
#[cfg(unix)]
fn same_file(opened: &Metadata, resolved: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    opened.dev() == resolved.dev() && opened.ino() == resolved.ino()
}

#[cfg(not(unix))]
fn same_file(opened: &Metadata, resolved: &Metadata) -> bool {
    opened.is_file() && opened.len() == resolved.len() && opened.modified().ok() == resolved.modified().ok()
}

fn entry(path: SourcePath, meta: &Metadata) -> Entry {
    let kind = if meta.is_dir() { EntryKind::Folder } else { EntryKind::File };
    let size = if kind == EntryKind::File { meta.len() } else { 0 };
    let modified = meta.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    Entry {
        path,
        kind,
        size,
        modified: modified.and_then(|since| i64::try_from(since.as_millis()).ok()),
        version: (kind == EntryKind::File).then(|| version(meta, modified.map_or(0, |since| since.as_nanos()))),
    }
}

/// What changes when the file does: its time, the time its inode last
/// changed (which no one can set), and its size. Not the inode itself,
/// which some network mounts number afresh each time they're mounted.
#[cfg(unix)]
fn version(meta: &Metadata, nanos: u128) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{nanos}:{}.{}:{}", meta.ctime(), meta.ctime_nsec(), meta.len())
}

#[cfg(not(unix))]
fn version(meta: &Metadata, nanos: u128) -> String {
    format!("{nanos}:{}", meta.len())
}

/// A walk, a folder at a time. Links to folders aren't followed, so it
/// can't loop.
struct Walker<'a> {
    source: &'a LocalSource,
    /// Where the walk starts, until it has.
    under: Option<SourcePath>,
    /// Folders to read: where each really is, its path, its depth.
    waiting: Vec<(PathBuf, SourcePath, usize)>,
    reading: Option<(ReadDir, SourcePath, usize)>,
}

impl Walker<'_> {
    async fn next(&mut self) -> Option<Result<Entry, SourceError>> {
        if let Some(under) = self.under.take() {
            match self.start(under).await {
                Ok(()) => {}
                Err(err) => {
                    self.waiting.clear();
                    return Some(Err(err));
                }
            }
        }
        loop {
            let Some((dir, folder, depth)) = &mut self.reading else {
                let (real, folder, depth) = self.waiting.pop()?;
                match self.open(&real, &folder).await {
                    Ok(Some(dir)) => self.reading = Some((dir, folder, depth)),
                    Ok(None) => {}
                    Err(err) => return Some(Err(err)),
                }
                continue;
            };
            let found = match dir.next_entry().await {
                Ok(Some(found)) => found,
                Ok(None) => {
                    self.reading = None;
                    continue;
                }
                Err(err) => {
                    let folder = folder.clone();
                    self.reading = None;
                    return Some(Err(unreadable(&folder, err)));
                }
            };
            let (folder, depth) = (folder.clone(), *depth);
            match self.visit(&found, &folder, depth).await {
                Ok(Some(entry)) => return Some(Ok(entry)),
                Ok(None) => {}
                Err(err) => return Some(Err(err)),
            }
        }
    }

    async fn start(&mut self, under: SourcePath) -> Result<(), SourceError> {
        let root = self.source.real_root().await?;
        let depth = under.names().count();
        match self.source.resolve(&under).await? {
            Some((real, meta)) if meta.is_dir() => {
                // The root itself that can't be listed is offline: a share
                // whose credentials expired, a stale handle.
                let dir = fs::read_dir(&real).await.map_err(|err| match real == root {
                    true => SourceError::Offline(err),
                    false => unreadable(&under, err),
                })?;
                self.reading = Some((dir, under, depth));
                Ok(())
            }
            Some(_) => Ok(()),
            None => Err(SourceError::NotFound),
        }
    }

    /// A folder found earlier, if it's still a folder where it was: checked
    /// again, so one swapped for a link meanwhile isn't read.
    async fn open(&self, real: &Path, folder: &SourcePath) -> Result<Option<ReadDir>, SourceError> {
        match fs::canonicalize(real).await {
            Ok(now) if now == real => {}
            Ok(_) => {
                tracing::warn!(folder = %folder, "a folder became a link while it was walked; it isn't read");
                return Ok(None);
            }
            Err(err) if gone(&err) => return Ok(None),
            Err(err) => return Err(unreadable(folder, err)),
        }
        match fs::read_dir(real).await {
            Ok(dir) => Ok(Some(dir)),
            Err(err) if gone(&err) => Ok(None),
            Err(err) => Err(unreadable(folder, err)),
        }
    }

    /// One entry of a folder: what to give, if anything, and its folder to
    /// read later.
    async fn visit(
        &mut self,
        found: &fs::DirEntry,
        folder: &SourcePath,
        depth: usize,
    ) -> Result<Option<Entry>, SourceError> {
        let Ok(name) = found.file_name().into_string() else {
            tracing::debug!(folder = %folder, "a name that isn't UTF-8 is left out");
            return Ok(None);
        };
        let path = match checked_name(&name).map(|name| folder.join(name)) {
            Ok(Ok(path)) => path,
            _ => {
                tracing::debug!(folder = %folder, "a name that can't be a path is left out");
                return Ok(None);
            }
        };
        let kind = match found.file_type().await {
            Ok(kind) => kind,
            Err(err) if gone(&err) => return Ok(None),
            Err(err) => return Err(unreadable(&path, err)),
        };
        let meta = if kind.is_symlink() {
            // A link counts only as the file it leads to inside the root.
            let Some((_, meta)) = self.source.resolve(&path).await? else {
                return Ok(None);
            };
            if meta.is_dir() {
                tracing::debug!(path = %path, "a link to a folder isn't walked");
                return Ok(None);
            }
            meta
        } else {
            match found.metadata().await {
                Ok(meta) => meta,
                Err(err) if gone(&err) => return Ok(None),
                Err(err) => return Err(unreadable(&path, err)),
            }
        };
        if meta.is_dir() {
            if depth + 1 >= MAX_DEPTH {
                tracing::warn!(path = %path, "a folder deeper than {MAX_DEPTH} isn't walked");
            } else {
                self.waiting.push((found.path(), path.clone(), depth + 1));
            }
        } else if !meta.is_file() {
            // Sockets, pipes, devices.
            return Ok(None);
        }
        Ok(Some(entry(path, &meta)))
    }
}
