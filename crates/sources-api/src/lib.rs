//! The source layer's traits ([sources.md](../../../specs/sources.md)): one
//! interface to wherever files live, so the scanner, playback and the
//! transcoder never know whether a file is on a local disk, another server or
//! a bucket.
//!
//! A connection with the `Source` role hands out a [`Backend`]
//! ([`source_of`]). A library's location is a backend and a root in it, and
//! [`Backend::at`] opens a [`Source`] there: every path it takes and gives is
//! relative to that root, and can't leave it.
//!
//! Everything a backend gives is untrusted: paths are checked
//! ([`SourcePath`]), and the rest of the server bounds sizes and counts.

#[cfg(feature = "conformance")]
pub mod conformance;
mod path;

use std::io;
use std::ops::Range;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use futures_util::{StreamExt, TryStreamExt};
use integrations::{BoxFuture, Connection, RoleHandle};

pub use integrations::Locator;
pub use path::{MAX_PATH, PathError, SourcePath};

/// The most entries a full listing gathers into one [`Changes`]: a
/// location with more is walked, not listed.
pub const MAX_LISTING: usize = 2_000_000;

/// A file's bytes, as they're read.
pub type ByteStream = BoxStream<'static, Result<Bytes, SourceError>>;

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error(transparent)]
    Path(#[from] PathError),
    /// The location's root can't be read: the location is offline, not
    /// empty (scanning.md#finding-changes).
    #[error("the location's root can't be read")]
    Offline(#[source] io::Error),
    #[error("there's no such file")]
    NotFound,
    /// Something under the root can't be read: a walk gives this and goes
    /// on, so its listing is known to be incomplete.
    #[error("{path:?} can't be read")]
    Unreadable {
        path: SourcePath,
        #[source]
        err: io::Error,
    },
    /// It's there but leads outside the root: a link to elsewhere.
    #[error("the path leads outside the location")]
    Outside,
    #[error("the location's root {0:?} isn't one this backend can open")]
    BadRoot(String),
    #[error("the range is backwards")]
    BadRange,
    #[error("the listing has more than {MAX_LISTING} entries")]
    TooMany,
    #[error("this backend can't {0}")]
    Unsupported(&'static str),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub type Result<T, E = SourceError> = std::result::Result<T, E>;

/// A connection's `Source` role: the store it reaches, and the locations
/// opened in it.
pub trait Backend: Send + Sync {
    /// A root as the location keeps it, written one way, so the same place
    /// is never two locations: a folder without a trailing separator, say.
    /// Refuses what can't be a root.
    fn root(&self, given: &str) -> Result<String> {
        Ok(given.to_owned())
    }

    /// Opens a location's root, as the location keeps it: a folder, a
    /// bucket and prefix, a share on a paired server. Opening doesn't read:
    /// a root that's offline opens, and reading it says so.
    fn at(&self, root: &str) -> Result<Arc<dyn Source>>;
}

/// The [`Backend`] a connection hands out for the `Source` role, if it
/// takes that role.
pub fn source_of(connection: &dyn Connection) -> Option<Arc<dyn Backend>> {
    let handle = connection.role(integrations::Role::Source)?;
    handle.downcast_ref::<BackendHandle>().map(|handle| handle.0.clone())
}

/// What a connection's [`Connection::role`] returns for the `Source` role.
pub fn backend_handle(backend: Arc<dyn Backend>) -> RoleHandle {
    Arc::new(BackendHandle(backend))
}

struct BackendHandle(Arc<dyn Backend>);

/// One location: a root in a backend. Paths are relative to the root.
pub trait Source: Send + Sync {
    fn capabilities(&self) -> &Capabilities;

    /// Every file and folder under `under` (the root for a full scan), not
    /// `under` itself, in no set order. A root that can't be read gives
    /// [`SourceError::Offline`] first; anything under it that can't be read
    /// gives an error, and the walk goes on.
    fn walk<'a>(&'a self, under: &'a SourcePath) -> BoxStream<'a, Result<Entry>>;

    /// One file or folder; `None` if it isn't there. The root that can't
    /// be read gives [`SourceError::Offline`].
    fn stat<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>>>;

    /// What changed since `cursor` (sources.md#finding-changes). A backend
    /// with no record of changes ([`ChangeSupport::ListOnly`]) keeps this:
    /// every time, a full listing marked `reset`, which the scanner
    /// compares with what the catalog has.
    fn changes(&self, cursor: Option<Cursor>) -> BoxFuture<'_, Result<Changes>> {
        let _ = cursor;
        Box::pin(async move {
            let root = SourcePath::root();
            let entries: Vec<Change> =
                self.walk(&root).take(MAX_LISTING + 1).map_ok(Change::Upsert).try_collect().await?;
            if entries.len() > MAX_LISTING {
                return Err(SourceError::TooMany);
            }
            Ok(Changes { entries, next: Cursor::default(), more: false, reset: true })
        })
    }

    /// Wakes the caller when changes are waiting, where the backend can push
    /// ([`ChangeSupport::Push`]). The stream holds what it needs, so it
    /// outlives the call. It nudges once as soon as it's watching, since
    /// what changed before isn't known; it ends when no more nudges will
    /// come (the location can't be watched, or stopped being), and the
    /// caller then walks it instead.
    ///
    /// Changes only to what `ignore` names (a folder the caller leaves out,
    /// a download still being written) aren't nudges, and a backend may
    /// leave a folder it names unwatched.
    fn watch(&self, ignore: Ignore) -> Option<BoxStream<'static, Nudge>> {
        let _ = ignore;
        None
    }

    /// A file's bytes: the whole file, or `range`. A range past the end
    /// ends at the end; one that starts there is empty.
    fn read<'a>(&'a self, path: &'a SourcePath, range: Option<Range<u64>>) -> BoxFuture<'a, Result<ByteStream>>;

    /// Small `ranges` of one file, each whole, as [`Source::read`] reads a
    /// range (one past the end ends at the end), at most `most` bytes of
    /// each: a file's fingerprint reads its two ends. A backend that reads
    /// at offsets opens the file once for them all; this reads each in turn.
    fn read_ranges<'a>(
        &'a self,
        path: &'a SourcePath,
        ranges: &'a [Range<u64>],
        most: usize,
    ) -> BoxFuture<'a, Result<Vec<Vec<u8>>>> {
        Box::pin(async move {
            let mut read = Vec::with_capacity(ranges.len());
            for range in ranges {
                let mut stream = self.read(path, Some(range.clone())).await?;
                let mut bytes = Vec::new();
                while let Some(chunk) = stream.next().await {
                    let chunk = chunk?;
                    let room = most.saturating_sub(bytes.len());
                    bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
                    if room <= chunk.len() {
                        break;
                    }
                }
                read.push(bytes);
            }
            Ok(read)
        })
    }

    /// How `reader` can read the file (sources.md#reading-files).
    fn locate<'a>(&'a self, path: &'a SourcePath, reader: Reader) -> BoxFuture<'a, Result<Locator>>;

    /// Only where `capabilities().write` says so.
    fn writer(&self) -> Option<&dyn SourceWriter> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    File,
    Folder,
}

/// A file or folder, as the source reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: SourcePath,
    pub kind: EntryKind,
    /// Bytes; 0 for a folder.
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: Option<i64>,
    /// Anything that changes when the file does: an ETag, an inode and
    /// time, a sequence number.
    pub version: Option<String>,
    /// For a folder another drive is mounted at (a disk or a share, on a
    /// file system other than its parent folder's): that drive. `None` for
    /// any other entry, and from a backend that has no such thing or can't
    /// tell.
    pub drive: Option<Drive>,
}

/// A drive mounted at a folder ([`Entry::drive`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// The same whenever this drive is there, connected again too, and
    /// another's when another is. `None` where the file system says too
    /// little for that.
    pub identity: Option<String>,
}

/// How a backend works, said up front (sources.md#capabilities).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub changes: ChangeSupport,
    /// Reading from the middle is cheap.
    pub random_access: bool,
    pub locators: LocatorSupport,
    pub write: Option<WriteSupport>,
    pub cost: CostClass,
    /// Reads at once it wants at most, across the scanner, the transcoder
    /// and clients.
    pub max_concurrency: usize,
    /// Its locators expire (debrid links, presigned addresses).
    pub expiring_locations: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeSupport {
    /// It nudges ([`Source::watch`]) and answers [`Source::changes`].
    Push,
    /// It keeps a record of changes, read from a cursor.
    Cursor,
    /// No record: the scanner walks it and compares.
    ListOnly,
}

/// Which [`Locator`]s it can give.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocatorSupport {
    pub path: bool,
    pub url: bool,
    pub proxy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteSupport {
    pub hard_links: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostClass {
    Free,
    /// Egress is billed.
    Metered,
    /// Rate limited.
    Limited,
}

/// Opaque to all but the backend; saved by the scanner.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cursor(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Upsert(Entry),
    Remove(SourcePath),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub entries: Vec<Change>,
    pub next: Cursor,
    /// More are waiting: ask again from `next`.
    pub more: bool,
    /// What follows is a full listing, not changes: the cursor was too old,
    /// or the backend keeps no record.
    pub reset: bool,
}

/// The paths whose changes a watch's caller doesn't want
/// ([`Source::watch`]), by what's there: a path gone is taken as a file's.
pub type Ignore = Arc<dyn Fn(&SourcePath, EntryKind) -> bool + Send + Sync>;

/// Changes are waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nudge;

/// Who reads a file (sources.md#reading-files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// The server: probing, fingerprints, sidecars, streaming to a client.
    Server,
    /// FFmpeg, through the transcoder.
    Transcoder,
    /// A player, for direct play.
    Client,
}

/// Writing into a location: only automation does (sources.md#writing-files).
pub trait SourceWriter: Send + Sync {
    fn create<'a>(&'a self, path: &'a SourcePath, data: ByteStream) -> BoxFuture<'a, Result<Entry>>;
    fn rename<'a>(&'a self, from: &'a SourcePath, to: &'a SourcePath) -> BoxFuture<'a, Result<Entry>>;
    fn delete<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<()>>;
    /// Hard links `from` (on another source) where both are on one file
    /// system; `None` where they aren't.
    fn link_from<'a>(&'a self, from: &'a Locator, to: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>>>;
}
