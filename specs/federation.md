# Federation: other servers as sources

Status: **draft**. Expect changes; nothing here is implemented yet.
Meets SRC-1, SRC-3, SRC-4 and SRC-6 in the
[overview](overview.md#sources-src), and the source-mode side of SRC-5;
[pairing.md](pairing.md) meets SRC-2.

How one server's library takes in files that live on another server. The
home server keeps the library: works, metadata, artwork, accounts and
people's data. Another server is a *source* of files, as a local folder or a
network share is: the `server` backend of the source layer
([sources.md](sources.md)). This page covers what a source tells its home
server, how it keeps it current, and how the home server uses it.

Contents: [Terms](#terms) · [Pairings](#pairings) · [Files](#files) ·
[Identification](#identification) · [The change feed](#the-change-feed) ·
[Owner's metadata](#owners-metadata) · [Sidecars and
artwork](#sidecars-and-artwork) · [On the home server](#on-the-home-server)
· [Playback](#playback) · [Limits](#limits) · [Errors](#errors) ·
[Testing](#testing) · [Open questions](#open-questions)

## Terms

The general terms (work, copy, home server, source, pairing) are in the
[overview's glossary](overview.md#glossary). This page also uses:

| Term | Meaning |
|---|---|
| Source server | A server that offers some of its libraries to a home server. It may be a full server or one in source mode (files, streams and a transcoder; its libraries are only folders and a type) |
| File | A media file on the source server, with its own id there |

A source server can be a home server for its own people at the same time,
and two servers can each be a source for the other. Each direction is its own
pairing.

## Pairings

Pairing itself (keys, connections, relays, invitations, grants) is
specified in [pairing.md](pairing.md). In short: each server has an Ed25519
key, servers connect only over [iroh](https://iroh.computer) by that key,
and a server accepts federation requests only on connections from its
pairings' keys.

A pairing has:

- **What is shared**, chosen by the source server's administrator
  ([What is shared](#what-is-shared)): whole media types, single libraries,
  or both.
- **Rights**: `play` (stream, direct or converted), `transcode` (may the
  source's transcoder convert for it), `download` (whole files).
- **Limits**: streams at once, bandwidth, set by the source server's owner.
- **Kind**: `own` (one owner, full trust) or `friend` (separate owners).
  The protocol is the same; the kind sets defaults and what the source
  server shows its owner.

### What is shared

A source server's files are in libraries, each of one media type (movies,
shows, music, audiobooks, podcasts, home videos). Live TV can be shared as a
type too: its channels, not files, with the source server's own viewers
first ([live.md](live.md#live-tv-through-sources)). In source mode, a library
is only folders and a type, with no metadata of its own.

The source server's administrator chooses, for each pairing:

- **Media types**: every library of that type, including libraries added
  later. "Movies and shows" shares every movie and show library, now and to
  come.
- **Libraries**: one library at a time, whatever its type. A library added
  later isn't shared until the administrator adds it.

Both can be used together: "every show library, and the Kids' movies
library". A library is shared when its type is shared or it is named. The
administrator can change the choice at any time; the change reaches the home
server through the change feed.

Sharing is by whole libraries and types, never by collection, label or age
rating within a library (Live TV, which has no libraries, is shared whole or
by channel groups; [live.md](live.md#live-tv-through-sources)): those change
as people edit them, and the feed would have to follow every edit. A subset
to share goes in a folder of its own, as a library of its own. Age limits
need no help from the source: shared works carry their ratings, and the home
server's profile limits apply to them as to any work.

**Only the source's own files are shared.** A shared library offers the
files in its own locations, never copies the source itself has through
another pairing. If Alice puts Bob's movies into her "Movies" and shares it
with Carol, Carol gets Alice's files only: Bob chose to share with Alice,
under rights and limits set for that pairing, and they aren't Alice's to
pass on. A work with a copy
of each kind is still shared through Alice's own copy, since the feed lists
files, not works. So two servers that are each a source for the other never
send each other's files back. Sharing onward, with the first source's
consent, is left for after version 1.

The home server learns what is shared from:

```
GET /federation/v1/libraries
```

```json
{
  "libraries": [
    { "library": "l_01…", "name": "Movies", "kind": "movies" },
    { "library": "l_07…", "name": "Kids' movies", "kind": "movies" },
    { "library": "l_02…", "name": "Shows", "kind": "shows" }
  ]
}
```

The home server's administrator then chooses where each shared library goes:
into one of the home server's own libraries of the same kind (so a friend's
movies sit among yours) or into a library of its own ("Alice's movies").
Which of the home server's people see it follows that library's access, as
for any other library. The source server never sees the home server's
people, only the names they chose for the pairing when they play.

- **Names never merge libraries.** Two shared libraries called "Movies",
  or one called "Movies" and one "Films", stay apart until the
  administrator puts them together; libraries of different kinds can't be.
- **What is offered first**, which the administrator can change before
  confirming:
  - **an `own` pairing**: into the home server's library of the same kind
    (the first, when there are several; a new one when there is none),
    since it is all one owner's media;
  - **a `friend` pairing**: a library of its own, named for the server
    ("Alice's movies"), with no one's access until the administrator gives
    it, so a friend's movies join no one's home screen without a choice.
  - A library shared later (a new library of a shared type) is offered the
    same way.
- **Waiting for a choice**: until the administrator confirms where a
  shared library goes (a new pairing's first libraries too), its files are
  still read from the feed and kept, in a home library of its own that no
  one may see, and nothing is matched or fetched for them. Administrators
  see it only in Settings → Libraries, with its files' names, sizes and
  count, so they can look before choosing; it shows in no one's browsing,
  search, home or counts, theirs included, and no one can play from it. Confirming moves
  it where the administrator chose, as moving a library does (below), and
  queues their matching and fetching. No file is read again and none is
  missed, however long the choice takes and whatever restarts in between.
- **Merged, still told apart**: a work in both a home library and a shared
  one is one work with a copy from each, listed once; its page shows each
  copy with the server it is on, and playback chooses among them
  ([playback.md](playback.md#choosing-a-copy)).
- **Moved later**: the administrator can move a shared library into
  another home library or out into one of its own at any time. Its copies
  move with it; people's progress stays, being on works.

On the home server, each pairing is also a connection of the `server`
integration, so its libraries and channels are used like any other
source's and provider's
([integrations.md](integrations.md#pairings-are-connections-too)); on the
source server it is listed under Sharing.

Either side can end a pairing at once. The source server then refuses
everything from that home server; the home server marks the copies from it
unavailable and removes them after a while (see
[On the home server](#on-the-home-server)).

## Files

Each shared file is described by an entry:

| Field | Type | Meaning |
|---|---|---|
| `file` | string | The file's id on the source server, stable for as long as the file exists (a rename or move within a shared library keeps it) |
| `library` | string | The id of the shared library it is in |
| `path` | string | The path within that library's folders, `/`-separated, for display and matching |
| `size` | integer | Bytes |
| `modified` | string | RFC 3339 time the file last changed |
| `fingerprint` | string | Size plus a checksum of its first and last 64 KiB (the OpenSubtitles hash), as in Pley's storage |
| `media` | object | What the catalog filters and sorts on, from the probe: duration, container, video codec, width, height, HDR format, Dolby Vision profile, audio codecs, channels and languages, subtitle languages, bitrate ([catalog.md](catalog.md#files)) |
| `probe_hash` | string | SHA-256 of the transcoder's full probe result, fetched by request ([Probes](#probes)) |
| `sidecars` | array | Files next to it the source server read: NFO, artwork, subtitles ([Sidecars](#sidecars-and-artwork)) |
| `state` | string | `identified`, `owners_own` or `unidentified` ([Identification](#identification)) |
| `ids` | object | External ids when identified: `tmdb`, `tvdb`, `imdb`, `musicbrainz`, … |
| `part` | object | Where the file sits in its work when it isn't the whole of it: season and episode numbers, disc and track, part of a multi-part movie |
| `manual` | boolean | The owner matched it by hand |
| `metadata_version` | integer | With `owners_own`: the version of the owner's metadata |
| `seq` | integer | The change number ([The change feed](#the-change-feed)) |
| `removed` | boolean | A tombstone: the file is gone or no longer shared. Only `file`, `seq` and `removed` are set |

A `.strm` file's entry ([scanning.md](scanning.md#strm-files)) has no
`fingerprint`, and no `media` or `probe_hash` until it has played once on
the source server; the home server shows such a copy with its media
unknown, and the first grant for it has the source probe it before
answering.

A file's id is kept:

- **Across renames and moves** within the source: the source server matches
  the fingerprint and size of a file that disappears with one that appears
  in the same scan.
- **Between two shared libraries**: the entry changes its `library`, with a
  new `seq`, so the home server sees a move, not a removal and a new file.
- **Out of sharing and back**: a file that leaves what a pairing shares and
  returns within 30 days (its tombstone's life) gets its old id back, by
  fingerprint and size.

A new id costs little anyway: the home server treats the same fingerprint
and size as the same copy, and people's progress is kept on works, not
files.

### Probes

The full probe (every track, HDR and Dolby Vision details, chapters; up to
64 KiB) isn't in the feed, which carries `media` (about 1 KiB) and
`probe_hash`, so a first listing of 100,000 files is about 100 MB rather
than gigabytes. The home server fetches probes with
`GET /federation/v1/files/<file>/probe`:

- in the background, a page at a time, after the listing;
- at once when someone plays a copy whose probe it doesn't have yet;
- again only when `probe_hash` changes, kept by hash.

## Identification

Every entry says what the source server knows about the file, in one of
three states:

- **`identified`**: matched to an online work. `ids` holds at least one
  external id; `part` says which episode or track where it matters. `manual`
  is true when the owner chose the match.
- **`owners_own`**: no provider has it (home videos, concerts, a movie not on
  TMDB), or the owner said so. Its metadata is the owner's, fetched from the
  source server ([Owner's metadata](#owners-metadata)).
- **`unidentified`**: not matched yet, or the source server couldn't match
  it. It may change later.

The home server never sends its own matches back. Each library's matches are
its owner's.

## The change feed

The home server learns of files, and of every change to them, from one feed.

### On the source server

- The source stores a random UUID as its feed generation. It survives normal
  restarts. Every backup restore creates and persists a fresh generation
  before the source serves the feed, even when restoring the same backup twice.
- One counter per source server, increasing within its generation. Every
  change to a shared file gives its entry the next number as its `seq`:
  added, modified, renamed or moved, rematched, owner's metadata edited,
  library shared.
- A file that is removed, or whose library is no longer shared, keeps a
  tombstone entry with a new `seq` for 30 days, fixed by the protocol.
- The feed is per pairing: each home server sees only the libraries shared
  with it. Sharing a library (by naming it, sharing its type, or adding a
  library of a shared type) gives its files new numbers, so they appear;
  unsharing one makes tombstones for that pairing.
- A change to what is shared also sends a `sharing` event
  ([pairing.md](pairing.md#events)), and the home server reads
  `GET /federation/v1/libraries` again.

### Reading it

```
GET /federation/v1/changes?since=<seq>&generation=<uuid>&limit=<n>
```

- `since`: the last `seq` the home server applied; `0` for everything.
- Omit `generation` to start a full listing at `since=0`. Every response
  page includes its generation. Send it with `next` on every continuation
  and subsequent poll, including when the saved sequence is zero.
- `limit`: 1 to 1,000, default 500.

```json
{
  "generation": "ed49853a-e5f3-47a4-b406-2049dbdf6cc7",
  "changes": [
    { "seq": 10453, "file": "f_8c1…", "library": "l_01…", "path": "Heat (1995)/Heat.mkv",
      "size": 8123456789, "modified": "2026-11-02T19:04:11Z", "fingerprint": "…",
      "media": { "…": "…" }, "probe_hash": "…", "sidecars": [],
      "state": "identified", "ids": { "tmdb": 949, "imdb": "tt0113277" }, "manual": false },
    { "seq": 10457, "file": "f_2d9…", "library": "l_09…", "path": "2019 Cornwall/Beach.mp4",
      "…": "…", "state": "owners_own", "metadata_version": 4 },
    { "seq": 10460, "file": "f_77a…", "removed": true }
  ],
  "next": 10460,
  "more": false
}
```

- Entries are in `seq` order, each the file's whole current state, not a
  difference. A file changed ten times since `since` appears once, with its
  latest `seq`.
- `next` is the cursor for the next request; `more` says whether to ask
  again at once.
- Applying an entry twice changes nothing, so retries are safe.
- `since=0` is the full listing. It stays consistent while files change: a
  file that changes during the read appears again later with a higher `seq`.

### An old cursor

When `since` is older than the tombstones the source server still keeps,
or the `generation` sent isn't the source's current one (the source was
restored from a backup), the source answers `410` with `cursor_expired`.
The home server then starts a full listing at `since=0` without a
generation, and reconciles:

- It keeps the **set of files seen** in that listing, with the listing's
  generation, saved as it goes, so an interrupted listing resumes from its
  last page; a listing whose generation changes mid-way starts again.
- Files that didn't change compare equal and fetch nothing more, so within
  one generation this costs the listing alone. Across generations, owner's
  metadata is fetched again even when its version is equal or lower, since
  a restored source may reuse versions.
- The home server's own overrides (matches, edits) are kept throughout.
- Only after the listing's last page are the copies from that source
  that weren't seen removed; a partial listing never removes anything.

### Knowing when to read
### Knowing when to read

- **Polling**: on start, and every 5 minutes while the pairing is up.
- **Nudges**: while both servers run, the home server holds an event stream
  to the source server (`GET /federation/v1/events`;
  [pairing.md](pairing.md#events)), which sends
  `{"type":"changes","generation":"<uuid>","seq":10461}` after changes, at
  most once every few seconds. The home server reads the feed when the
  generation differs or the `seq` is past its cursor. Nudges carry no data;
  a lost one costs only time.

## Owner's metadata

For `owners_own` files, the home server fetches the owner's metadata when
the entry's `metadata_version` is newer than its copy:

```
GET /federation/v1/files/<file>/metadata
```

The fields are the ones an NFO holds, as JSON:

| Field | Meaning |
|---|---|
| `kind` | `movie`, `episode`, `video` (a home video or other clip) |
| `title`, `sort_title`, `original_title` | |
| `date` | When it was made, shot or released |
| `summary`, `tagline` | |
| `series` | For episodes and grouped videos: the series' or group's title, id on the source server, season and number |
| `people` | Names with roles (cast, director, writer, appears in) |
| `genres`, `tags` | |
| `language` | The language the owner wrote it in |
| `artwork` | Pictures by kind (poster, backdrop, still) and their SHA-256 |
| `version` | Matches `metadata_version` |

- **Series and groups** are made on the home server from `series`: files
  from one source with the same series id are one series. Groups from
  different sources are never merged by title, which collide too easily
  for owners' own videos ("Vacation 2024"); the home server's administrator
  merges them by hand, and the merge is an override.

The home server shows it as the owner wrote it; there is nothing to fetch in
its own language.

## Sidecars and artwork

- Sidecars are listed in each entry: `{ "kind": "nfo" | "poster" |
  "backdrop" | "subtitle", "name", "size", "sha256", "language"? }`. The
  home server fetches the ones it uses with `GET
  /federation/v1/files/<file>/sidecars/<name>`, and reads an NFO as it reads
  one next to a local file.
- Artwork in owner's metadata is fetched by hash,
  `GET /federation/v1/blobs/<sha256>`, and stored once in the home server's
  blob store. A picture many files share crosses the network once.

## On the home server

For each entry, in one transaction per page, saving the generation and
`next` as the source's cursor in the same transaction
([overview.md](overview.md#data)):

| Entry | The home server |
|---|---|
| New or changed, `identified` | Updates the copy; finds or makes the work by its external ids, and queues fetching its metadata from the providers in its own language. A `manual` match is taken as certain |
| New or changed, `owners_own` | Updates the copy; makes a work of its own for it, and queues fetching the owner's metadata if the version is newer |
| New or changed, `unidentified` | Updates the copy, and queues its own matching from the path, sidecars and probe, as for a local file; if that fails, the copy waits, unidentified |
| Rematched (`ids` or `state` changed) | Moves the copy to the new work, unless the home server's owner overrode that copy's match |
| Removed | Removes the copy. The work stays if it has other copies, or as unavailable if someone watched it or keeps it in a list |

Entries for a library waiting for a choice are applied the same way, into
its hidden library, without the jobs
([Waiting for a choice](#what-is-shared)).

A job's result is written only if the copy's match is as it was when the
job read it ([overview.md](overview.md#work-and-the-scheduler)), so a
matching job queued for an `unidentified` entry never overwrites a match
that a later page or the home server's owner made meanwhile.

The page's copies, its cursor and the jobs it queues are written in one
transaction; the fetching and matching run as jobs after it commits, so a
slow provider or source never holds the writer, and a restart redoes
nothing that committed.

- **Overrides win.** A match or a metadata edit made on the home server
  stays, whatever the source sends later. Clearing the override takes the
  source's again.
- **The same file on two sources** (same fingerprint and size) is one work
  with two copies when neither has a match that disagrees. A fingerprint
  from a source server identifies a copy only when the copy's own state is
  `unidentified`; it never moves a copy that the home server or its owner
  matched ([catalog.md](catalog.md#grouping-files-into-copies)).
- **A source that can't be reached**: its copies stay, shown as
  unavailable, and the feed catches up from the cursor when it returns.
- **Overrides stay on the home server**: for a friend's server, the source
  is never told of them. After version 1, for an `own` pairing, the home
  server's administrator may send a match to the source on purpose ("Send
  this match to the source"), where it becomes a manual match; never
  automatically.
- **An ended pairing**: copies are unavailable at once and removed after 30
  days (the home server's administrator can change that, as for any work
  whose last copy goes; [catalog.md](catalog.md#when-works-go)), unless the
  pairing comes back.

## Playback

Covered fully in [playback.md](playback.md#copies-on-other-servers). In short:

- The home server makes the playback decision, with the device's profile
  and the copy's probe data, and chooses among copies: a local one first.
- For a copy on a source server, it asks for a grant:
  `POST /federation/v1/grants` with the file, the person's name for that
  pairing, and the decision (direct, remux, audio or transcode, with
  settings). The source server checks its rights and limits and returns a
  short-lived grant.
- By default the home server fetches the stream over its connection and
  relays it to the player. Where the source has a player address the
  pairing allows, the player also gets a player grant there, with the
  relay as its fallback ([pairing.md](pairing.md#players-and-sources)).
- A transcode runs on the source's transcoder, next to the file, when the
  pairing allows it; otherwise the home server's transcoder reads the file
  through a server grant ([pairing.md](pairing.md#grants)).
- Jellyfin's apps talk only to the home server, so for them the home
  server relays, or redirects a stream request to the grant's address where
  the app follows redirects ([jellyfin.md](jellyfin.md)).

## Limits

Everything a source server sends is checked like any other outside input:

- Pages at most 1,000 entries and 8 MiB; an entry's `path` at most 4,096
  bytes, checked as any source's ([sources.md](sources.md#the-traits));
  `media` at most 4 KiB; a probe fetched on its own at most 64 KiB.
- Owner's metadata at most 256 KiB; text fields trimmed to set lengths.
- Pictures only as JPEG, PNG, WebP or GIF, checked by content, at most
  20 MiB each; sidecars at most 10 MiB, subtitles in the formats the
  server already reads.
- A source can't name ids or paths outside its pairing's shared libraries,
  and the home server drops entries for libraries it wasn't told are
  shared.

## Errors

The server's usual `{ "code", "message" }`:

| Status | Code | Meaning |
|---|---|---|
| 403 | `not_paired` | No pairing, or it has ended |
| 403 | `not_allowed` | The pairing doesn't allow this (a download, a transcode) |
| 404 | `not_found` | Unknown file, sidecar or blob, or not shared with this pairing |
| 410 | `cursor_expired` | The cursor is too old or from another generation: read from `since=0` without a generation ([An old cursor](#an-old-cursor)) |
| 429 | `limited` | Over the pairing's limits; `Retry-After` says when |

## Testing

- **A restored source**: two servers paired, the source backed up; a file
  added and seen by the home server; the source restored, then another
  file changed so the source reuses the last `seq` the home server saw. On
  its next read the home server reconciles, removes the stale copy and
  applies the changed file, without pairing again.
- The same with the restore between two pages of a full listing: the
  partial listing removes nothing.
- **A late confirmation**: a library shared while the home server's
  administrator hasn't chosen where it goes; the home server reads the
  whole feed and restarts; the administrator confirms. Every file appears
  and is matched, without the feed being read from `since=0` and without
  anything done on the source.
- **Not shared onward**: three servers, A a source for B and B for C; B
  puts A's library into one of its own and shares that with C. C gets B's
  own files only. And two servers, each a source for the other with every
  library shared: neither gets its own files back.
- **A stale match**: a matching job for an `unidentified` entry held
  before it writes; a later page brings a `manual` match for the same file
  (and, separately, the home server's owner matches it by hand); the job
  is released. The newer match stays.

## Open questions

None at the moment.
