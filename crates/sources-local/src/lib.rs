//! The `local` backend ([sources.md](../../../specs/sources.md#backends)):
//! folders on this computer, network shares it mounts (SMB, NFS) included.
//! It's the only part of the server that touches the file system for media.
//!
//! One connection stands for this computer and takes no settings; each
//! location's root is an absolute folder. Everything is read inside that
//! root: a path can't name `..` ([`SourcePath`]), and a symbolic link is
//! followed only where it leads to somewhere inside the root, so one that
//! leads out is neither walked nor read.
//!
//! Changes are found by walking, for now ([`ChangeSupport::ListOnly`]); file
//! system events come with the scanner.

use std::collections::HashSet;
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
    Reader, Source, SourceError, SourcePath, WriteSupport,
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
    /// `root` is an absolute folder. It needn't be there yet: an unmounted
    /// share opens, and reading it says it's offline.
    fn at(&self, root: &str) -> Result<Arc<dyn Source>, SourceError> {
        let path = Path::new(root);
        if root.contains('\0') || !path.is_absolute() {
            return Err(SourceError::BadRoot(root.to_owned()));
        }
        Ok(Arc::new(LocalSource::new(path.to_path_buf())))
    }
}

/// One folder on this computer.
#[derive(Debug)]
pub struct LocalSource {
    root: PathBuf,
    capabilities: Capabilities,
}

impl LocalSource {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            capabilities: Capabilities {
                changes: ChangeSupport::ListOnly,
                random_access: true,
                locators: LocatorSupport { path: true, url: false, proxy: true },
                write: Some(WriteSupport { hard_links: true }),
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

    /// Where `path` really is, inside the root; `None` if it isn't there or
    /// leads outside.
    async fn resolve(&self, path: &SourcePath) -> Result<Option<(PathBuf, Metadata)>, SourceError> {
        let root = self.real_root().await?;
        let mut joined = root.clone();
        for name in path.names() {
            joined.push(checked_name(name)?);
        }
        let real = match fs::canonicalize(&joined).await {
            Ok(real) => real,
            Err(err) if gone(&err) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        if !real.starts_with(&root) {
            tracing::debug!(path = %path, "a link leads outside the location");
            return Ok(None);
        }
        match fs::metadata(&real).await {
            Ok(meta) => Ok(Some((real, meta))),
            Err(err) if gone(&err) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn file(&self, path: &SourcePath) -> Result<PathBuf, SourceError> {
        match self.resolve(path).await? {
            Some((real, meta)) if meta.is_file() => Ok(real),
            _ => Err(SourceError::NotFound),
        }
    }
}

impl Source for LocalSource {
    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn walk<'a>(&'a self, under: &'a SourcePath) -> BoxStream<'a, Result<Entry, SourceError>> {
        let walker =
            Walker { source: Some(self), under: Some(under.clone()), root: PathBuf::new(), ..Walker::default() };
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
            let real = self.file(path).await?;
            let mut file =
                File::open(&real).await.map_err(|err| if gone(&err) { SourceError::NotFound } else { err.into() })?;
            file.seek(SeekFrom::Start(start)).await?;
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
            let real = self.file(path).await?;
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

/// What changes when the file does: its inode, time and size.
#[cfg(unix)]
fn version(meta: &Metadata, nanos: u128) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{}:{nanos}:{}", meta.ino(), meta.len())
}

#[cfg(not(unix))]
fn version(meta: &Metadata, nanos: u128) -> String {
    format!("{nanos}:{}", meta.len())
}

/// A walk, a folder at a time, each folder read once even where links
/// lead back to it.
#[derive(Default)]
struct Walker<'a> {
    source: Option<&'a LocalSource>,
    /// Where the walk starts, until it has.
    under: Option<SourcePath>,
    root: PathBuf,
    seen: HashSet<PathBuf>,
    waiting: Vec<(PathBuf, SourcePath, usize)>,
    reading: Option<(ReadDir, SourcePath, usize)>,
}

impl<'a> Walker<'a> {
    async fn next(&mut self) -> Option<Result<Entry, SourceError>> {
        if let Some(under) = self.under.take()
            && let Err(err) = self.start(under).await
        {
            self.waiting.clear();
            return Some(Err(err));
        }
        loop {
            let Some((dir, folder, depth)) = &mut self.reading else {
                let (real, folder, depth) = self.waiting.pop()?;
                match fs::read_dir(&real).await {
                    Ok(dir) => self.reading = Some((dir, folder, depth)),
                    Err(err) => tracing::warn!(folder = %folder, "a folder can't be read: {err}"),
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
                    tracing::warn!(folder = %folder, "a folder can't be read to the end: {err}");
                    self.reading = None;
                    continue;
                }
            };
            let (folder, depth) = (folder.clone(), *depth);
            if let Some(entry) = self.visit(&found, &folder, depth).await {
                return Some(Ok(entry));
            }
        }
    }

    async fn start(&mut self, under: SourcePath) -> Result<(), SourceError> {
        let source = self.source.ok_or(SourceError::NotFound)?;
        self.root = source.real_root().await?;
        let depth = under.names().count();
        match source.resolve(&under).await? {
            Some((real, meta)) if meta.is_dir() => {
                self.seen.insert(real.clone());
                self.waiting.push((real, under, depth));
                Ok(())
            }
            Some(_) => Ok(()),
            None => Err(SourceError::NotFound),
        }
    }

    /// One entry of a folder: what to give, if anything, and its folder to
    /// read later.
    async fn visit(&mut self, found: &fs::DirEntry, folder: &SourcePath, depth: usize) -> Option<Entry> {
        let Ok(name) = found.file_name().into_string() else {
            tracing::debug!(folder = %folder, "a name that isn't UTF-8 is left out");
            return None;
        };
        let path = match checked_name(&name).map(|name| folder.join(name)) {
            Ok(Ok(path)) => path,
            _ => {
                tracing::debug!(folder = %folder, "a name that can't be a path is left out");
                return None;
            }
        };
        let kind = found.file_type().await.ok()?;
        let (real, meta) = if kind.is_symlink() {
            let real = fs::canonicalize(found.path()).await.ok()?;
            if !real.starts_with(&self.root) {
                tracing::debug!(path = %path, "a link leads outside the location");
                return None;
            }
            let meta = fs::metadata(&real).await.ok()?;
            (real, meta)
        } else {
            (found.path(), found.metadata().await.ok()?)
        };
        if meta.is_dir() {
            if depth + 1 >= MAX_DEPTH {
                tracing::warn!(path = %path, "a folder deeper than {MAX_DEPTH} isn't walked");
            } else if self.seen.insert(real.clone()) {
                self.waiting.push((real, path.clone(), depth + 1));
            }
        } else if !meta.is_file() {
            // Sockets, pipes, devices.
            return None;
        }
        Some(entry(path, &meta))
    }
}
