# Sources

Status: **draft**. Expect changes. Built so far: the traits and the shared
test suite (`crates/sources-api`), and the `local` backend
(`crates/sources-local`), finding changes by watching and by walking.
Meets SRC-7 to SRC-10 in the [overview](overview.md#sources-src).

A source is anywhere files live. Each kind of source is a *backend*: an
integration with the `Source` role ([integrations.md](integrations.md)),
behind one set of Rust traits, so the scanner, playback, automation and the
transcoder never know whether a file is on a local disk, a network share,
another server, S3 or a debrid service. Adding a kind of source means adding
a backend, not changing them.

Contents: [Backends](#backends) · [The traits](#the-traits) ·
[Capabilities](#capabilities) · [Finding changes](#finding-changes) ·
[Reading files](#reading-files) · [Writing files](#writing-files) ·
[Debrid connections](#debrid-connections) · [Caching](#caching) ·
[Costs and limits](#costs-and-limits) · [Health](#health) ·
[Rules for the rest of the server](#rules-for-the-rest-of-the-server) ·
[Backends outside the core](#backends-outside-the-core) ·
[Open questions](#open-questions)

## Backends

| Backend | What | When |
|---|---|---|
| `local` | A folder on this computer, including a network share the system mounts (SMB, NFS) | Phase 1a |
| `server` | Another server, through a pairing ([federation.md](federation.md)) | Phase 2 |
| `object` | Object storage and WebDAV through the `object_store` crate (Apache-2.0): S3-compatible buckets (AWS, Backblaze B2, Wasabi, MinIO, Cloudflare R2), Google Cloud Storage, Azure, and WebDAV shares (Nextcloud, a NAS's WebDAV) | Phase 9 |
| `debrid` | A debrid service's account (Real-Debrid, AllDebrid, TorBox, Premiumize): the files it holds, read over HTTPS; a download client too if built-in downloads are taken on ([Debrid connections](#debrid-connections)) | Phase 9 |
| `smb` | An SMB share read directly, without a system mount, on a pure-Rust client under a permissive license (the `smb` or `smb2` crate), once one proves reliable | Phase 9, after `object` |

Libraries on another media server (Jellyfin, Emby, Pley, or the
household's own Plex during a move), read as a source with an account
there, are under consideration as backends too
([considered/media-server-sources.md](considered/media-server-sources.md)).

NFS has no permissively licensed client (`libnfs` is LGPL-2.1), so NFS
shares are read through a system mount, with the `local` backend. A kind of
store gets a backend of its own only when the `object_store` crate can't do
what it needs.

A library has one or more *locations*, each a backend and a root within it
(a folder, a bucket and prefix, a connection's whole store). The `local`
backend has one connection, this computer, with no settings; its
locations' roots are absolute folders. A library can
mix any of them: shows on the NAS, on a seedbox and in a debrid service, in
one library. Each copy follows its own backend's capabilities and costs, and
playback prefers a local copy over a remote one
([playback.md](playback.md)).

## The traits

The `sources-api` crate holds the traits. A backend is an integration whose
connections hand out a `Backend` for the `Source` role
([integrations.md](integrations.md#the-traits)), read with
`sources_api::source_of(&connection)`: settings, secrets, the "Test"
button, health and budgets come from the shared layer, and the backend
implements only what follows. A location opens a `Source` at its root, and
every path the source takes and gives is relative to that root. The
`sources` crate, with the rules (the read cache, concurrency per source),
sits above it when the first of those is built.

```rust
/// A connection's Source role.
pub trait Backend: Send + Sync {
    /// Opens a location's root, as the location keeps it. Opening doesn't
    /// read: an offline root opens, and reading it says so.
    fn at(&self, root: &str) -> Result<Arc<dyn Source>>;
}

/// One location: a root in a backend.
pub trait Source: Send + Sync {
    fn capabilities(&self) -> &Capabilities;

    /// Every file and folder under `under` (the root for a full scan).
    fn walk<'a>(&'a self, under: &'a SourcePath) -> BoxStream<'a, Result<Entry>>;
    fn stat<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>>>;

    /// What changed since `cursor` ([Finding changes](#finding-changes)).
    fn changes(&self, cursor: Option<Cursor>) -> BoxFuture<'_, Result<Changes>>;
    /// Wakes the caller when changes are waiting, for backends that can push:
    /// once as soon as it's watching (with everything changed, since what
    /// changed before isn't known), then on each change but to what
    /// `ignore` names, saying where ([Finding changes](#finding-changes));
    /// it ends when no more will come, and the location is walked instead.
    fn watch(&self, ignore: Ignore) -> Option<BoxStream<'static, Nudge>> { None }

    /// Reads bytes: the whole file or a range.
    fn read<'a>(&'a self, path: &'a SourcePath, range: Option<Range<u64>>) -> BoxFuture<'a, Result<ByteStream>>;
    /// How someone else can read the file ([Reading files](#reading-files)).
    fn locate<'a>(&'a self, path: &'a SourcePath, reader: Reader) -> BoxFuture<'a, Result<Locator>>;

    /// Only where `capabilities().write` says so.
    fn writer(&self) -> Option<&dyn SourceWriter> { None }
}

pub struct Entry {
    pub path: SourcePath,          // relative to the location's root, '/'-separated
    pub kind: EntryKind,           // File or Folder
    pub size: u64,
    pub modified: Option<i64>,     // milliseconds since 1970
    pub version: Option<String>,   // an ETag, an inode and mtime, a seq: anything that changes when the file does
    pub drive: Option<Drive>,      // a folder another file system is mounted at, with what identifies it where that can be told
    pub hints: Option<Hints>,      // what the source already knows: ids, identification state (the server backend, phase 2)
}
```

- The traits return boxed futures, as the integrations layer's do, so
  they can be used through `dyn` without `async_trait`.
- Health is the connection's (`Connection::health`), not the source's. A
  location whose root can't be read says so on reading: `walk` and `stat`
  give `Offline`, and the scanner marks the location offline.
- `SourcePath` is always relative and checked: no `..` or `.`, no empty
  names, no absolute paths, no NUL, at most 4,096 bytes
  ([scanning.md](scanning.md#limits)). A backend can't name a file outside
  its root. The `local` backend leaves out names that aren't UTF-8.
- `drive` lets the scanner tell a drive that went from files that were
  deleted ([scanning.md](scanning.md#finding-changes)). The `local` backend
  sets it on a folder whose device isn't its parent's, except on Windows,
  where such a folder is a link; other backends leave it empty.
- `hints` is how the `server` backend passes on a source server's
  identification ([federation.md](federation.md#identification)); other
  backends leave it empty, and the scanner identifies files as usual.

## Capabilities

Backends differ, and say how up front instead of failing later:

```rust
pub struct Capabilities {
    pub changes: ChangeSupport,     // Push, Cursor, or ListOnly
    pub random_access: bool,        // ranges are cheap (false: reading from the middle is slow or costly)
    pub locators: LocatorSupport,   // which Locator kinds it can give
    pub write: Option<WriteSupport>,// None, or what it can do: create, move, delete, hard link
    pub cost: CostClass,            // Free, Metered (egress billed), Limited (rate limits)
    pub max_concurrency: usize,     // reads at once it wants at most
    pub expiring_locations: bool,   // locators expire (debrid links, presigned URLs)
}
```

| Backend | Changes | Random access | Locators | Write | Cost |
|---|---|---|---|---|---|
| `local` | Push (file system events); a folder on a network share (NFS, SMB, AFP, WebDAV) isn't watched, its watch ending at once, and is walked as ListOnly ([scanning.md](scanning.md#finding-changes)) | Yes | Path (Proxy for a client) | Yes, hard links within one file system | Free |
| `server` | Cursor and Push (its change feed and nudges) | Yes | Proxy (a server grant over iroh); URL (a player grant) where the source has a player address | No | Limited (the pairing's limits) |
| `object`, buckets | ListOnly (or Push with bucket notifications, later) | Yes | URL (presigned) | Yes, no hard links | Metered |
| `object`, WebDAV | ListOnly | Usually | Proxy | Yes | Free |
| `debrid` | Cursor (the account's list, by time added) | Yes | URL (expiring) | No (files arrive through automation) | Limited |
| `smb` | ListOnly, or Push where the server sends change notifications | Yes | Proxy | Yes, no hard links | Free |

The rest of the server reads capabilities to choose how to work: the scanner
picks events, cursors or listings; seek previews are made only where reading
the whole file is cheap; automation imports by hard link only where the
backend can.

## Finding changes

One interface for three ways backends know about changes:

```rust
pub struct Changes {
    pub entries: Vec<Change>,      // Upsert(Entry) or Remove(SourcePath)
    pub next: Cursor,              // opaque, saved by the scanner
    pub more: bool,
    pub reset: bool,               // the cursor was too old: what follows is a full listing
}
```

- **Push** backends also send nudges from `watch`, and each nudge carries
  where things changed, since the `local` backend keeps no record to ask
  later: its `changes` is a full listing, read on a schedule in case events
  were lost. A nudge is the paths that changed, or everything (the watch
  began, the system lost events, or too many changed at once):

  ```rust
  pub enum Nudge {
      Paths(BTreeSet<SourcePath>),  // these changed: a file or folder made, changed, removed or renamed (both names)
      Everything,                   // what changed isn't known: walk the location
  }
  ```

  The backend gathers what changes while a nudge waits to be taken into
  that nudge, so none is lost when the scanner is busy: paths join the
  waiting set, and past 256 of them, or with events lost, it becomes
  `Everything`. The scanner scans what a nudge names
  ([scanning.md](scanning.md#scanning-what-changed)), and walks the
  location for `Everything`. Planned, not built yet: `Nudge` is a bare
  wake-up for now, and each settled burst of nudges queues a walk of the
  whole location, until scanning what changed is built.
- **Cursor** backends answer `changes` from their own record of what
  changed (the federation change feed, a debrid service's list by time
  added).
- **ListOnly** backends have no record. `changes` answers with a full
  listing marked `reset`, and the scanner compares each entry's size,
  time and `version` with what the catalog has
  ([scanning.md](scanning.md#finding-changes)). The backend only
  implements `walk`.

So the scanner always sees one thing: a cursor, and the changes since, or
a full listing to compare.

## Reading files

Three kinds of reader need a file's bytes:

```rust
pub enum Reader {
    Server,        // the server itself: probing, fingerprints, sidecars, streaming to a client
    Transcoder,    // FFmpeg, through the transcoder
    Client,        // a player, for direct play
}

// Locator is shared with Live TV: Path, Url or Proxy
// (integrations.md, "Locators and the read proxy").
```

- **The server** reads with `read`, a range at a time, for fingerprints
  (the first and last 64 KiB), tags, sidecars, and streaming to clients.
- **The transcoder** gets a `Path` where there is one. Otherwise it reads
  through the server's **read proxy**: an address the transcoder already
  trusts, with its token (loopback for the managed transcoder, the
  server's own address for one elsewhere), which the server answers with
  `read`. A
  backend's credentials, presigned URLs or debrid links never appear in an
  FFmpeg command line, where every account on the computer can read them.
  The transcoder learns to take an `http://…` input from the read proxy as
  well as a path, with FFmpeg reading it by ranges.
- **A client** playing directly is normally streamed by the server. A
  location may allow a direct URL instead (a presigned S3 URL, a debrid
  link, a source server's grant), which saves the server's bandwidth; the
  owner turns that on per location, since the client then talks to the
  backend directly.
- **`.strm` files** give `Url` locators too: a file in any location whose
  copy is the address it holds ([scanning.md](scanning.md#strm-files),
  [playback.md](playback.md#copies-at-an-address)). The backend only
  stores the file; reading the address is the outside client's, through
  the read proxy, under the library's rules.
- **Expiring locations** are fetched again on demand: a player whose link
  expires mid-movie asks the server, which asks the backend for a new one.

## Writing files

Only automation writes: importing a download, renaming, deleting an upgraded
copy.

```rust
pub trait SourceWriter: Send + Sync {
    fn create<'a>(&'a self, path: &'a SourcePath, data: ByteStream) -> BoxFuture<'a, Result<Entry>>;
    fn rename<'a>(&'a self, from: &'a SourcePath, to: &'a SourcePath) -> BoxFuture<'a, Result<Entry>>;
    fn delete<'a>(&'a self, path: &'a SourcePath) -> BoxFuture<'a, Result<()>>;
    /// Hard link `from` (on another source) when both are on one file system.
    fn link_from<'a>(&'a self, from: &'a Locator, to: &'a SourcePath) -> BoxFuture<'a, Result<Option<Entry>>>;
}
```

- Automation imports by hard link where `link_from` can, else by copying
  with `create` and checking the size and fingerprint, then removing the
  download where the download client allows.
- A debrid service doesn't take writes: a debrid download is "imported" by
  recording its file as a copy where it is.
- The server never writes into a location the owner didn't mark as an
  import target, and never next to media in other locations.

## Debrid connections

A debrid service is two things at once: a download client (automation sends
it a magnet or an NZB, and the service fetches it) and a source (the files
it holds can be streamed). The owner sets up one debrid *connection* (for
their account with the service), and it takes both roles. In phase 9 it
takes the `Source` role only; the `DownloadClient` role comes if built-in
downloads are taken on ([PLAN.md](../PLAN.md#under-consideration)), and
the design below keeps room for it:

- The `debrid` integration's connections take two roles, `Source` and
  `DownloadClient`
  ([integrations.md](integrations.md#one-connection-several-roles)).
- Both roles share the connection's credentials, its request budget and its
  health, so a burst of searches can't use up what playback needs.
  Playback's requests go first.
- **Downloading**: automation sends a release; the connection adds it and
  reports progress like any download client. When the service has it, the
  file appears in the connection's change feed, and import records it as a
  copy where it is: nothing is copied or moved.
- **Files already in the account** (added on the service's own site, say)
  appear through the change feed and are identified like any other files.
- **Files the service drops** (services remove files that are no longer
  cached or after a time) come through the change feed as removed. Their
  works go back to *wanted* when automation was keeping them, so automation
  can fetch them again.
- An owner who wants only one role turns the other off for that connection.

## Caching

Remote and metered sources (`object`, `debrid`, `server`) can keep the start
of each file on local disk, so playback starts at once and probing costs
nothing:

- Off by default, turned on per location.
- When on, the first minutes of each file (default 2 minutes, by the file's
  bitrate) are kept, filled the first time the file is read and when a file
  is likely to be played next (the next episode, a title on someone's
  Continue Watching).
- One cache for all locations, in the data folder's `cache/`, with a size
  limit (default 20 GB), least recently used first out. Safe to delete, as
  everything in `cache/` is.
- Reads within the cached part are answered from it, the rest from the
  source; the reader can't tell the difference. A file whose `version`
  changes loses its cached part.
- Whole files are never cached here; a copy the owner wants locally is
  copied by automation into a local location instead.

## Costs and limits

- **Metered** backends (S3 egress) get settings for what may read them in
  full: seek previews, chapter pictures, audio fingerprints for intro
  markers. Off by default for metered sources; probing and fingerprints
  read only ranges and stay on.
- **Limited** backends (debrid rate limits, a pairing's limits) are held to
  their connection's budget ([integrations.md](integrations.md#budgets)), with
  playback's reads first and scans last.
- **Concurrency**: no more reads at once than `max_concurrency`, per
  source, across the scanner, the transcoder and clients.
- A scan of a metered or limited source is spread out rather than done at
  full speed.

## Health

`health` is the connection's ([integrations.md](integrations.md#health)).
While a source is offline its copies are shown unavailable, nothing is
removed, and a scan waits until it is back. Administrators see each
location's health with the library's settings.

## Rules for the rest of the server

- No part of the server but the `local` backend touches the file system for
  media. The scanner, playback and automation use the traits only, so a
  feature that works on local files works on every backend that has the
  capabilities it needs.
- The read cache sits in the `sources` crate, under every backend, so no
  backend implements caching itself.
- Every backend passes one shared test suite (`sources_api::conformance`):
  walking, ranges, changes after adds, renames and removes, cursor resets,
  limits on paths. A new backend is done when it passes.
- Everything a backend returns is untrusted input: sizes, counts, paths and
  names are bounded and checked.

## Backends outside the core

Backends are compiled in to begin with; later, extensions can offer them as
any integration can
([integrations.md](integrations.md#integrations-outside-the-core)), for
services such as debrid providers the core doesn't have.

## Open questions

None at the moment.
