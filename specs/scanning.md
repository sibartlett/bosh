# Scanning and metadata

Status: **draft**. Expect changes. Built so far, in `crates/scan`: a scan
of a movie library's locations, run as a job when a library is added or
asked for, when a watched location changes, and on each location's walk's
schedule (every 6 hours, or daily for a watched one, not yet set by the
owner): which files are kept, reading a movie's name (from Pley's
`parse.rs` and `walk.rs`), stacks, editions, the OpenSubtitles
fingerprint, settling, moves, missing files, offline locations, and
movies' NFOs (from Pley's `nfo.rs`), including cast and public tags, and the pictures and subtitle files
beside them; a show library's shows, seasons and episodes from their
folders and names, with their NFOs (including episode age ratings) and pictures ([Names](#names), built
for shows as that section's last paragraph says). In
`crates/metadata`, with the `tmdb` integration (`crates/metadata-tmdb`):
movies identified on TMDB by the ids in their names or by searching for
their title and year, scored, and their metadata fetched in the library's
language, on a schedule and after a library is added or scanned; matches
taken without a clear lead (ties broken by runtime, accents, votes, popularity and
TMDB's order) kept as close calls to check; works that can't be matched
wait, with their candidates, and are tried again after a week; shows
matched likewise, by the ids in their folders' names or `tvshow.nfo`
(TheTVDB's and IMDb's through TMDB's find) or by searching, with their
seasons and episodes, their artwork, cast, creators and guest stars
([Identifying](#identifying)); each matched work's chosen poster and backdrop
fetched into the blob store, as a job queued as each batch of works is
matched, after matching, and on a schedule,
from the public internet only, kept only if it's a JPEG, PNG, WebP or
GIF, and tried again later, waiting longer each time, when it can't be.
In `crates/playback`, the probe, as a job that
probes files with none (or an older prober's) one at a time,
queued with a scan and every minute, and keeps a file FFprobe rejects with
the reason until it changes or a scan is asked for; one that can't be
probed now waits longer each time. Built in Settings → Libraries: Needs a
match, Files with problems, each library's scan as it runs, and each
location's row, with Forget for an offline one's files or the missing
files a location holds, and Forget for a title's files that can't play
on its page ([Needs a match](#needs-a-match), [Progress](#progress)). Not yet: probing
as a step of the scan itself, `season.nfo`, extras as works,
`.plexignore`, `.strm` files, scanning only the folders that changed, refreshing on a
schedule or when asked (a change of language refreshes movies, not
shows), other providers, and music. Seek previews are made in the
background ([Background work](#background-work)), and TMDB's box sets
kept ([catalog.md](catalog.md#box-sets)).
Meets LIB-1 to LIB-5 in the [overview](overview.md#library-lib), with
[catalog.md](catalog.md), which holds what this page fills in. Starts from
Pley's scanner (`library`: walk, parse, NFO, sidecars, watcher) and its
providers, which are brought over and put behind the source layer and the
`MetadataProvider` role.

How files become works: finding what changed in each location, reading
each file, telling what it is, fetching its metadata and artwork, keeping
both fresh, and the background work that reads whole files. The data
model (works, copies, where values come from, artwork kinds) is
[catalog.md](catalog.md)'s; this page is the process.

Contents: [Terms](#terms) · [A file's way in](#a-files-way-in) · [Finding
changes](#finding-changes) · [Reading a file](#reading-a-file) ·
[Paths](#paths) · [Names](#names) · [Sidecars](#sidecars) · [`.strm`
files](#strm-files) · [Identifying](#identifying) · [Needs a
match](#needs-a-match) · [Providers](#providers) · [Fetching](#fetching) ·
[Refreshing](#refreshing) · [Background work](#background-work) ·
[Progress](#progress) · [Speed](#speed) · [Errors](#errors) ·
[Limits](#limits) · [Security](#security) · [Open
questions](#open-questions)

## Terms

| Term | Meaning |
|---|---|
| Scan | Bringing a location's files up to date: finding changes, reading new and changed files, grouping them into copies |
| First scan | A location's first, when everything is new |
| Identifying | Deciding which work a copy belongs to: by ids, by the owner, or by searching providers |
| Provider | A connection with the `MetadataProvider` role ([integrations.md](integrations.md#roles)): TMDB, TVmaze, TheTVDB, MusicBrainz, Open Library, Audnexus, fanart.tv |
| Fetch | Getting a work's metadata and artwork from providers |
| Background work | Reading whole files for what playback uses later: intro and credits markers, seek previews, chapter pictures |

## A file's way in

1. **Found** by its location's backend: a change, or a listing
   ([Finding changes](#finding-changes)).
2. **Settled**: a file still being written waits until it stops growing.
3. **Read**: its size and time, fingerprint, the transcoder's probe, and
   tags for music and books ([Reading a file](#reading-a-file)).
4. **Named**: what its path says ([Names](#names)), and its sidecars
   ([Sidecars](#sidecars)).
5. **Grouped** into a copy of a work, with its edition and parts
   ([catalog.md](catalog.md#grouping-files-into-copies)).
6. **Identified**: which work, by ids or by search
   ([Identifying](#identifying)).
7. **Fetched**: metadata and artwork, in the library's language
   ([Fetching](#fetching)).
8. **Analyzed** later, in the background ([Background work](#background-work)).

Steps 1 to 5 are the scan; the copy appears in its library after step 5,
with its name from the path, so a new library fills in within minutes
and gains posters and details as 6 and 7 catch up. A scan groups new
files in batches as it reads them. After 150 new files or 15 seconds
it places the complete groups in one transaction. Short batches let
other writes, including Play, take their turn sooner. A batch takes
the new files of each stack key (a copy's parts and editions, side by
side in a folder) once its last file is read, so a
stack is never split across batches; and only keys no gone file moved
into, and whose known files are all there and in copies of that key
alone, as nothing still to read can change how those group. On a first
scan that's every new file. The rest (new files of a stack beside a
missing or moved file, moves, and stacks a file's NFO now groups again)
wait until everything is read, as do missing and returned files, NFOs'
fields (written once every file has found its work by its name),
subtitles and pictures; but a batch writes the content rating an NFO
gives a copy that's its work's only one, in the transaction that places
it, so no title shows unrated meanwhile, even after a crash. A scan stopped partway places what it has read whole first,
and keeps the copies it made; the next finds those files known. Each
step is a job of the server's queue
([overview.md](overview.md#work-and-the-scheduler)): New for files that
arrive, a library's first scan among them (added, or made by a move from
Plex), Waiting when someone asks, and a restart picks up where it was.

- **As it goes**: each batch put in copies queues its library's matching
  and fetching (New, as the files are new; one already queued or running
  isn't queued twice), so posters come while the scan still reads, not
  after it. The location's probe is queued at the scan's end, as it needs
  the disk the scan holds.
- **Reading**: new files' fingerprints are read up to 8 at once, in the
  reading's order (no more than the source wants at once), as a disk
  array's disks each seek for one and one disk orders what it's given.
  Both ends of a file are read at one open.
- **The disk to itself**: a scan holds the storage its location's files
  are on, as that location's probe and seek previews do
  ([Seek previews](#seek-previews)), so they wait while it reads rather
  than move its disk's heads. A title someone opens is probed beside it
  ([Reading a file](#reading-a-file)); its seek previews, made at once,
  take the disk, and the scan stops and goes on after.
- **Names first was weighed**: grouping a first scan's files by their
  names before reading any fingerprint, and reading them after, would
  make a library browsable in seconds. It isn't done: the fingerprint is
  how a moved or replaced file keeps its work, watch state and seek
  previews (keyed by it), and a library rescanned before every
  fingerprint was read would take a moved file for a new one. Reading
  them concurrently brings most of the gain.

## Finding changes

Each location finds changes by what its backend can do
([sources.md](sources.md#finding-changes)):

| Backend can | The scanner |
|---|---|
| **Push** (file system events on this computer) | Watches the location and scans what changed a few seconds after changes stop (at least every 5 minutes while they don't) ([Scanning what changed](#scanning-what-changed)), and walks it whole once its watch begins, since what changed before isn't known; a full walk once a day as a safety net, since events can be lost |
| **Cursor** (a source server's change feed) | Reads from its cursor on each nudge, and every 5 minutes ([federation.md](federation.md#the-change-feed)) |
| **List only** (a network share without events, a bucket) | Walks on a schedule the owner sets (default every 6 hours for a share, daily for a metered bucket), comparing size and time with what it has |

- **Shares on this computer**: a folder on an NFS, SMB, AFP or WebDAV
  mount gets events only for changes made through this computer, so it
  isn't watched: it's walked every 6 hours, like a list-only backend. A
  FUSE mount (mergerfs, Unraid's user shares) is watched, as writes through
  it send events; what's written beneath it elsewhere is found by the
  daily walk. On Linux each folder is watched by itself, leaving out those
  no scan reads (`@eaDir`, `#snapshot`, hidden folders), as inotify's
  limit on watches is low (8,192 on a Synology); changes there, to hidden
  files other than `.ignore`, and to downloads still being written nudge
  nothing. A folder made while the location is watched is watched before
  it's listed, so the folders made in it at once (a copy, `mkdir -p`) are
  watched too, and when events were lost the whole tree is watched again;
  each folder counts once against the limit until it's removed or renamed
  away, a folder renamed only by case once under its new name. Each
  folder's watch is counted before it's taken, in one walk of the tree as
  the watch starts, and locations start one at a time (one waits while
  another's start keeps watching folders, but no more than a minute once
  it stops, so a share that stopped answering holds up no other; a
  watched location with no room left for a folder made waits a minute at
  most for a start to give some back). The limit is read again at each
  start. A location whose
  folders, with the watches other locations hold, would pass nine tenths
  of that limit isn't watched at all, rather than taking every watch there
  is: one that gets there as it starts gives back the watches it took, and
  one that grows past it while watched stops being watched, like a watch
  that fails. A watch that fails or stops (its root unmounted or renamed) leaves the location walked every
  6 hours, and is tried again after 10 minutes, waiting twice as long
  after each failure in a row, up to 5 hours and 20 minutes; an offline location isn't watched until a scan finds it back.
  FreeBSD's kqueue would hold a file open for each file, so there nothing
  is watched. A walk's schedule counts from when the location's last full
  walk began, whatever it found.

- **A scan when asked**: administrators scan a library or a folder now;
  a work's page scans its folder.
- **Settling**: a new or changed file is read only once its size and time
  have stayed the same for 60 seconds, and files with names of downloads
  in progress (`.part`, `.!qB`, `.crdownload`, `.tmp`, `_UNPACK_` folders)
  are skipped until renamed.
- **Moves and renames** keep the file's id, by matching a file that went
  with one that came, with the same fingerprint and size, in one scan.
  Then each stack a scan touched (one its files moved into or out of, or
  new files came to, with those sharing a copy with it) is grouped again
  from its files' names: the discs numbered, each a different one, are one
  copy at their numbers, a disc renamed without a number beside them
  keeping its place; every other file is a copy of its own. A group keeps
  the copy its files are in when the owner chose its work, when one of its
  files didn't move, when its work has the name's title and year, when it
  has two or more of the copy's files, or when it's a stack with every
  file of the copy that's there: a folder renamed moves whole, its
  missing discs with it. Else its files leave for the work their name
  says. To detach a file, the scan checks just the copies that use it.
  It leaves the chosen copy, its other episodes and any copies made
  outside scanning alone. A file written again at a missing file's place
  takes it, and the missing file goes.
- **Gone files** get `missing_since`, and their copies are hidden at
  once, for everyone, as if they had gone (decided by the owner): not
  listed, not offered to play, not counted in a library's numbers or the
  available filter, and a title left with no copy leaves browsing,
  search and Home's rows, as one whose copies were removed does
  ([catalog.md](catalog.md#when-works-go)); an episode shows as one with
  no file, and a show with none left is hidden. Hidden copies contribute
  no track languages, file facts for rules, formats or durations. The file's record stays
  for a day, so a file replaced in two steps (deleted, then copied in at
  the same path) takes it back with its probe, tracks, seek previews and
  NFO's data, and its title is back as it was; after a day,
  a scan removes it and copies left with no file. Forget, and
  removing a folder or a library, do the same. Each time, a work that
  stays lets go of the fields and the lock the removed files' NFOs gave
  it, keeping what its remaining copies' NFOs give. A stack's missing disc
  stays, missing, while another of its parts is there, and its copy is
  hidden with it. A watched location is walked whole once a day, so a
  file gone from it is removed within two days at most; Scan now removes
  those missing for a day at once.
- **A location that disappears is offline, not empty.** When a location's
  root can't be read, or it lists nothing at all while it has files (an
  unmounted share's mount point), the scanner marks the location offline
  instead of the files missing: its copies show as unavailable, nothing is
  removed, and it's looked at again every 10 minutes. When more than a
  fifth of its files (and more than 20) are missing, the location
  **holds** them (`locations.holding`, kept until a scan finds few enough
  missing, so it lasts through a restart): what's there still plays, its
  missing files' copies show as missing rather than hidden (Bosh doesn't
  know yet whether they're gone), and none is removed until the files
  return or an administrator forgets them. An unmounted NAS never empties
  a library.
- **A drive mounted at a folder inside a location** (a second disk or a
  share at `Movies/More`) can go while the rest of the location stays, and
  leaves an empty folder, or none. Each scan records the folders that are
  on another file system than the folder above them (`location_drives`,
  with what identifies the drive), and each file the drive it was last
  seen on (`files.drive_id`). A drive's files that go missing are **held**,
  however few they are: shown as missing rather than hidden, and never
  removed, until they return or an administrator forgets them.
  - A file counts as deleted, and its day starts, only when a scan finds
    its drive there without it. A drive is there when its identity is found
    with a file on it, at that folder or another of the location. Where the
    file system tells no identity (FAT, exFAT, or Linux before 4.11), a
    file last seen on it, where it was and as large, says so. An empty
    drive, another drive in its place, and a folder of the same name on the
    location's own disk are all taken as the drive being away. A drive
    that's there but lacks more than a fifth of its files (and more than
    20) has them held, as a location does.
  - Several drives can take turns at one folder, each with its own files. A
    drive mounted at another folder of the location brings its files back
    as moves.
  - Held files don't count toward the location's own fifth. While a drive
    is away, a few of its files are looked for every 10 minutes, as an
    offline location is; one found where it was and as large queues a
    scan, which brings them back. A drive back at another folder, or
    without the files looked for, waits for the next scan: its schedule's,
    or Scan now.
  - A drive is known from the first scan that finds it. Links to folders
    aren't followed ([Limits](#limits)), so a linked drive has no files
    here to lose, and neither has one mounted at a folder on Windows,
    which is a link there.
- **A folder that can't be read** keeps its files as they were, neither
  gone nor new. The location keeps which folders its last scan couldn't
  read (up to 1,000); one that has just become unreadable is the scan's
  failure in its run, said once, not at every scan it stays so. Tasks says
  the location has some until a scan can read them all, or it's removed. A
  location's first scan has nothing to compare with, so says none.

### Scanning what changed

A watched location's scan walks only where its events say things changed,
as Pley's scanner does (its `scope.rs`), not the whole location for one
new episode:

- **Where it looks**: the folders directly in the location's root that
  hold the paths that changed, as the watch's nudges carry them
  ([sources.md](sources.md#finding-changes)) (a movie's folder, a show's), or the root's
  own files when one of those changed, and only those works' sidecars.
  The ignore files above what it looks at (the root's, and those of the
  folders on the way) apply as in a full walk. What lies outside is left
  as it was, never taken for gone, moved or renamed.
- **The whole location is walked instead** when more than 256 paths
  changed at once; when the system says events were lost (inotify's queue
  overflowed); when an ignore file (`.ignore`, `.plexignore`) directly in
  the root changed, since it covers the whole location; or when the
  root's listing, which the scan reads anyway, lacks a folder or file the
  catalog has there that no event named. That last means changes went
  unnoticed (a share written to from elsewhere, a tool that renamed a
  folder and reported only its new name), and the files may be anywhere
  in the location. So too, before anything is written, when the scan
  would leave a copy with no files (but for a new file in its folder), or
  finds a new file the size of a known one outside what it looks at
  that's no longer at its path: one end of a move went unseen, and only a
  walk sees both, so the file keeps its id ([Moves and
  renames](#finding-changes)).
- **A folder moved** within the location is a path that went and one that
  came, both looked at in one scan, so its files keep their ids by their
  fingerprints, and its works their people's data, as any move does.
- **No media where it looked**: a scan that finds no media in the folders
  it looked at, and none of the files the catalog has there as they were,
  takes the location as offline, as one that lists nothing is: its works
  stay, as an unmounted drive's do.
- **Where scans never look**: changes only in folders no scan reads
  (`@eaDir`, `#snapshot`, `.Trashes`, `$RECYCLE.BIN`, hidden folders)
  start no scan, and aren't recorded as one; ignore files are looked for
  first, so a changed `.ignore` or `.plexignore` isn't passed over as a
  hidden file. A walk that failed keeps its retries' growing wait
  ([overview.md](overview.md#work-and-the-scheduler)), and an offline
  location its look every 10 minutes: neither a nudge that started
  nothing nor a scan of what changed that worked counts as that walk
  done, or brings the location back, since neither read what failed;
  only a full walk that works does.
- **The last full walk is kept apart from the last scan**: the walk's
  schedule goes by when the last full walk began (`walked_at`), and the
  last scan, which Settings → Libraries shows, moves with every scan. A
  scan of what changed that grew into a walk of the whole location counts
  as a full walk: it moves `walked_at`, and ends a failed walk's
  retries. A picture beside a file found gone from the blob store makes
  its location's walk due at once
  ([catalog.md](catalog.md#artwork)).
- **The daily walk stays**, since events can be lost without the system
  saying so.

List-only locations are always walked whole; cursor backends read their
changes from the cursor ([sources.md](sources.md#finding-changes)).

## Reading a file

- **Kept or skipped**: media by extension and then by probe (`.strm` files
  by their own rules: [`.strm` files](#strm-files)); skipped are
  hidden files, system folders (`@eaDir`, `.Trashes`, `$RECYCLE.BIN`,
  `lost+found`), samples (`sample` in the name, under 2 minutes), and what
  ignore files say: `.ignore` (Jellyfin's, the folder and below), and
  `.plexignore` (Plex's patterns), so a library moved from either keeps
  leaving out what it did.
- **Fingerprint**: size plus a checksum of its first and last 64 KiB
  (the OpenSubtitles hash)
  ([catalog.md](catalog.md#files)), read through the source's
  `read_ranges`, both ends at one open.
- **Probe**: the transcoder's, kept whole on the file; the catalog's
  `media` summary comes from it. A location's probe job (`playback.probe`,
  queued as its scan ends, and every minute for each location with
  files to probe) goes through its files in [the order](#the-order), what
  Home shows first first, 2 to 4 at once (half the processors: FFprobe's
  reads are a few seeks, its work the processor's). It holds the
  location's storage as its scan and seek previews do, so it waits for a
  scan of that disk, and locations on other storage are probed beside it
  (where storage isn't known, those locations take turns). Between pages
  it gives way to a scan of its location waiting for the disk, as urgent
  or more (not a paused one, nor one it outranks), going on at its own
  class as the scan ends, or a minute later. A location is queued every minute only while it has a file
  ready to probe, not one waiting to be tried again. A file whose title
  someone opens (its page, or Play), or one an administrator tries again,
  is probed at once on a job of its own (Waiting, subject
  `{location}/{file}`), which holds neither, so it never waits for a scan
  nor stops one; its seek previews are queued once it's probed, at the
  same class, where it's a video that needs them. A file that can't be read
  now (a share gone, a disk's read error, no permission) isn't taken for a
  damaged one: it's tried again a minute later, then twice as long each time
  up to a day, and what an older prober found of it is kept
  ([TRANSCODER.md](../docs/TRANSCODER.md#media)). A metered location probes by ranges, never reading whole
  files.
- **A track's marks**: as FFprobe reads a stream's disposition, kept on
  the track:
  - **audio description**: `visual_impaired` (Matroska's
    FlagVisualImpaired, an MPEG-TS audio type) or `descriptions` (an MP4's
    `kind` box);
  - **commentary**: `comment` (Matroska's FlagCommentary), on audio or
    subtitles;
  - **for the hearing impaired**: `hearing_impaired` (Matroska's
    FlagHearingImpaired): SDH subtitles, or clearer dialogue;
  - **original language**: `original` (Matroska's FlagOriginal).

  A track whose title names it counts too, whatever read it: "Audio
  Description" or "Descriptive audio", "Commentary", the word `SDH` or
  "Hearing Impaired" (or hyphenated) or "Hard of Hearing". The original language has no such title ("Original
  Score" isn't one), so only its mark counts; where a file marks none,
  playback takes the work's original language for it
  ([playback.md](playback.md#audio)). The prober's version went
  up for the marks (2), so files that only a mark names are found as every
  file is probed again in the background, once for all four, as for any
  better prober ([catalog.md](catalog.md#files)).
- **Tags**: for music, title, artists, album, disc and track, and any
  MusicBrainz ids (as Picard writes them); for books, title, authors,
  narrators, series and an ASIN where present; for video, title and date
  only. Embedded cover art and chapters too.

## Paths

- **Kept as the system gives them**, byte for byte, and compared exactly
  for a file's identity in its location; the fingerprint
  ([Reading a file](#reading-a-file)) recognizes a file moved or renamed.
- **Matched loosely** where names are meant to agree: sidecars to their
  file, ignore patterns, and Plex's paths when moving in
  ([moving-in.md](moving-in.md#finding-plexs-folders)) compare after
  Unicode NFC normalization and case folding, since macOS and some
  SMB shares store accented names decomposed, and Windows and macOS
  ignore case. `Movie.en.srt` belongs to `movie.mkv`. Greek's `ς` and `σ`
  are one letter, as they are in capitals. Discs are grouped by their names
  as written but for case: a film's discs whose accents are written in two
  ways are two stacks, each of which finds its NFO and pictures.
- **Folders as they're written**: a sidecar is looked for in the video's
  own folder (or its season's or show's), never in one named alike in
  another case, which on a disk that tells case apart is another folder:
  `Films/IT/IT.mkv` takes nothing from `Films/It/`. Of NFOs or pictures
  there whose names are alike, one written as the video is comes first, then
  one that differs only in how its accents are written; those named after no
  video (`movie.nfo`, `poster.jpg`) are looked for in lower case.
- **Never trusted**: a path from outside (an NFO's, a `.strm`'s, a
  provider's) never leaves the location it was found in.

## Names

What a path says, by library kind, following the naming people use for
Plex and Jellyfin, as Pley's parser does:

- **Movies**: `Title (Year)`, in a folder of that name or as the file's
  name; ids written in the name are taken as certain: Plex's
  `{tmdb-949}`, `{imdb-tt0113277}`, Jellyfin's `[tmdbid-949]`,
  `[imdbid-tt0113277]`. Editions as
  [catalog.md](catalog.md#grouping-files-into-copies) says; parts as
  `CD1`, `part2`, `disc 1`. A `part` or `pt` is a disc's only when the
  name or its folder gives a year: `Harry Potter and the Deathly Hallows
  - Part 1` and `- Part 2` are two films. Each part keeps its disc's
  number, so discs that come in any order play in order; a stack plays
  when its discs run 1 to n, and a file alone plays whole, whatever its
  number (`DVD5` and `DVD9` are sizes, not numbers). A disc that comes later joins its
  stack's copy, and one written again under another name takes the
  missing one's place: files gone in a scan are taken for missing before
  its new files are added.
- **Shows**: `Show (Year)/Season 01/Show - S01E02 - Title`; ids in the
  show folder's name as for movies (`{tvdb-…}`, `[tvdbid-…]`); several
  episodes in one file as `S01E01-E02` or `S01E01E02`; specials in
  `Season 00` or `Specials`; daily shows by date (`2026-11-22`); anime by
  absolute number where the folder or the owner says the show is ordered
  so ([catalog.md](catalog.md#show-orders)). A show is the show folders of
  one name and year (with case and punctuation folded, nothing more)
  across the library's locations, so a show spread over drives, a season
  on each, is one; a TMDB id in a folder's name stands for its name and
  year, so `Show {tmdb-1}` and a plain `Show` are two shows until matching
  finds them one. Folders whose ids disagree (a `tvshow.nfo`'s, else those
  in the folder's name) are different shows however alike their names:
  two shows called "Show" with no year, in two locations, stay apart. A
  folder without ids joins the show of its name, and one whose ids come
  to agree with another show's joins it. A show is named after the folder
  it was first found in, and keeps that name as others join. Where two
  shows have files in one show folder (one nested in a folder of its
  own, `Doctor Who/Torchwood`, as an owner's match moved it), a new file
  is the show's with files in its own folder; one in the show folder's
  own season folders is the show's with the most files in those (of shows
  with as many, the one with none elsewhere), so neither a bigger nested
  show nor its strays take a season; and otherwise the show's with the
  most files in the show folder. A show
  merged before (before a folder had its NFO, say) is
  split at the next scan, its episodes' people's data going with their
  files, as when files move. A scan of what changed walks the whole
  library instead (each of its locations; only those read whole count as
  walked, and an offline one stays offline) when a folder would join or
  leave a show with folders outside what it looks at, or a show folder's
  `tvshow.nfo` changed. All as Pley's `shows.rs` does.
- **Music**: tags first; the path (`Artist/Album/01 - Title`) only where
  tags are missing.
- **Audiobooks**: `Author/Series/Book` or `Author/Book`, one folder per
  book, its files as parts in name order; tags where present.
- **Home videos and other video**: the folder and file names as they are,
  as `owners_own` works ([federation.md](federation.md#identification)),
  grouped by folder.
- **Extras**: in folders such as `Extras`, `Featurettes`, `Behind The
  Scenes`, `Deleted Scenes`, `Trailers`, or named `-trailer`,
  `-featurette`, `-behindthescenes`, `-deleted`; works of their own under
  their parent ([catalog.md](catalog.md#kinds)).

A name the parser can't read still makes a work, titled from the file
name, waiting to be identified.

Built for shows (`crates/scan`, `episodes.rs` and `kinds.rs`; the
catalog's `shows.rs`):

- **Layouts**: `Show (Year)/Season N/…`, `Specials` and `Season 0`, and
  flat folders (`Show (Year)/Show S01E02.mkv`). The show folder is the
  first folder under the location (a season folder's parent where the
  file is deeper); a location whose seasons' folders are at its root is
  the show, named after the location's folder where the files don't
  name it.
- **Names**: `S01E02`, `s1e2`, `1x02`, `Season 1 Episode 2`, also in
  brackets (`[02x05]`, where a bracket's other numbers are a group's and
  don't count); several episodes as `S01E01-E02`, `S01E01E02`,
  `S01E01-02` or `1x01x02` (a codec's `x264` after a separator is none); a bare number (`Show - 012`) as an absolute
  number, only when there's no season folder; a date (`2026-11-22`,
  `2026.11.22`) as a daily show's. The episode's title is what follows
  its number. Parts as for movies (`- pt1`, `cd2`), each a part of the
  episode's copy.
- **Ids in the show folder's name**: Plex's `{tmdb-1396}`, `{tvdb-81189}`,
  `{imdb-tt0903747}` and Jellyfin's `[tmdbid-1396]`, `[tvdbid-81189]`,
  `[imdbid-tt0903747]`, with `-` or `=`, in any case; a season folder
  under it takes them. A `tvshow.nfo`'s ids are taken whole instead; one
  found or changed later gives the show its ids, merges it into the show
  that has them, or, where the show's own disagree (a match found by
  searching), moves its episodes to the show it names.
- **Until matched**, an episode numbered absolutely or without a number
  is in season 1, and a dated one in the season of its year; matching
  moves them to the provider's season and number (by the absolute
  number, else the air date), merging into the episode there.
- **Several episodes in one file**: one copy for each, sharing the file;
  the first is the main copy and the others are its followers
  (`copies.part_of`), which go with it.
- **Identity**: a show is found by its ids (kind `show`), else by a show
  with files in the same show folder of the same location whose ids
  don't clash (where two have, the one with files in the file's own
  folder (without the season folders at its end) first, when that's a folder in the
  show folder, then the one with the most), else, for a folder without ids, by a show of the same
  title (the case of A to Z ignored) and year in the library that has no ids yet; else
  it's a new show. An episode is found by its season and number (one
  without, by its title in its season), so a file renamed or moved keeps
  its episode and so its watch state, unless it moved into another
  show's folder: then it's that show's.
- Not yet: punctuation folded in a show's name, nor the case of letters
  outside A to Z in a show's or a movie's; splitting
  a show merged before; walking the whole library when a folder would
  join or leave a show outside what a scan looks at; `season.nfo`;
  extras as works (their files are kept out of the shows, as for movies);
  the owner choosing a show's order (it's `aired`).

## Sidecars

In a movie library with NFOs or pictures, the scan checks once which
folders below the location's root hold one movie. A single video file
qualifies on its own, as do multiple copies with the same title and year.
The scan uses that result separately for `movie.nfo` and each kind of
folder picture.

Read beside the file, and in its folder for the folder's work:

- **NFO** (Kodi's and Jellyfin's format, as Pley reads them): ids, which
  are taken as certain, and the fields it holds, at `local` rank
  ([catalog.md](catalog.md#where-values-come-from)). A movie's is
  `<name>.nfo` beside it, else its stack's (`Heat.nfo` for
  `Heat - cd1.mkv`), else `movie.nfo` in its folder; one that only links
  to the movie's TMDB or IMDb page gives its ids. One with no `<movie>`
  but an `<episodedetails>`, as some tools write beside every video they
  save, gives the first episode entry's fields and `<lockdata>` (as
  Jellyfin, Emby and Kodi up to 21 read it), never its ids, season or
  episode, which would name an episode; its title and year name the movie
  (and so match it) but don't group it, as saved videos often share them. Its ids, title, year and
  `<edition>` count as the name's do when files are grouped, ahead of
  them. A show's is `tvshow.nfo` in its folder: its ids (TMDB, TheTVDB,
  IMDb), title and year stand for the folder's name for each of its
  episodes. An episode's is `<name>.nfo` beside it, giving its own
  fields, including its own age rating from `<mpaa>` or `<certification>`,
  but never ids. The [country rule](catalog.md#content-ratings) is the same
  as for a movie. The show's rating still sets the viewing limit.
  The episode carries its show's `tvshow.nfo`'s ids, title and
  year as they were when it was read (not yet read again when only the
  `tvshow.nfo` changes). Ids that name another work move the copy there (merging the two
  when it's its work's only copy), unless the owner chose the copy's work
  or keeps the two apart. Jellyfin's `<lockdata>` stops refreshes from
  providers, while any copy's NFO says so, one that only links included. What was read is kept in the file's `sidecars`, so an NFO
  is read again when its size or time changes or the scanner learns to
  read more fields from it. One still being
  written waits as files do. When it goes, its fields are left to
  providers, unless another copy of the work has one, even a copy whose
  files are missing (a drive that's away), whose NFO still holds.
  A movie also takes up to 50 [cast credits](catalog.md#people) from
  `<actor>` entries with a `<name>` and optional `<role>`, in file order,
  and up to 50 public tags, one per `<tag>`. Empty names, repeated
  name and role pairs and repeated tags are skipped. Tags never grant
  or restrict access. When no copy supplies them, the local tags and
  cast credits go away.
- **Artwork**: `poster`, `folder`, `cover`, `fanart`, `backdrop`, `logo`,
  `clearlogo`, `banner`, `disc`, `landscape`, and an episode's
  `<name>-thumb`, in JPEG, PNG or WebP; season artwork as
  `season01-poster`. A movie's are `<name>-poster` (or `<name>` alone),
  `<name>-fanart` and so on beside it, else its stack's, else the plain
  names in its folder when that holds one movie; `landscape` is its
  `thumb`. Each is checked to be a picture by its own bytes, at most
  20 MiB, and stored in the blob store; what was read is kept in the
  file's `sidecars`, so it's read again only when its size or time
  changes, or when pictures are read differently now (its size is that
  seen, turned as its EXIF says, since reader 1: one read before is read
  again at its location's next scan, taking its new size), and one still
  being written waits. The work's first copy's
  picture of each kind is its `local` one (a missing file's only where no
  file there has one), chosen unless the owner chose another; when it
  goes, the provider's is chosen again. A picture whose blob is lost is
  read again by a scan of its location. A show's are the plain names in
  its folder (`poster`, `fanart`, `show.poster`…); a season's
  `season01-poster`, `season-specials-poster` in the show folder, or the
  plain names in its season folder; an episode's `<name>-thumb` (or
  `<name>.jpg`) beside it, its `thumb`.
- **Subtitles**: `<name>.<language>[.forced][.sdh][.default].<ext>`, in
  SubRip, WebVTT, ASS or PGS (`.sup`), attached to the copy. A movie's are
  those named after its file beside it (`Heat (1995).en.srt`, in any case),
  each the longest-named video's of its folder. A language is an ISO 639
  code (639-1's two letters or 639-2's three, from the Library of
  Congress's list; the 639-3 codes in common use, such as `yue`; and
  withdrawn ones files still have, such as `iw`), with a region or script
  after a hyphen (`pt-BR`, `es-419`, `zh-Hant`), or one of a group's languages
  after the group's code (`zh-yue`, `zh-yue-HK`). It's the first word after
  the movie's name when that is written as a code (`en`, `pt-BR`, three
  capitals as `ENG`) or is the only word but flags (`Eng`, `IT`,
  `SDH.ENG`), or else the last
  word written in lower case (`Commentary.en`). So a title's words aren't
  (`New.Cut`, `EE.en`, `The.Extended.Cut`, `Non-English`, `lo-fi`,
  `DVD.PAL`),
  though a lower-case one may be (`commentary.by.dan`, Danish), and a
  language written otherwise before a title isn't (`Eng.Commentary`).
  Playback takes a withdrawn code as the one it became, `pob` as `pt-BR`,
  and a 639-3 language as one of its group's (`yue` as Chinese).
  `forced` or `foreign` says forced; `sdh` and `cc` say SDH, and so does
  `HI` in any case but `hi`, or `hi` after a language (with none before it, `hi`
  is Hindi); `default` says default;
  the other words are its title. What a name says is kept in the file's
  `sidecars`, and one still being written waits; the file itself is read
  only when it plays.
- Sidecars are read, never written: the server keeps what it makes in its
  own data folder.

## `.strm` files

A `.strm` file (Kodi's, also read by Jellyfin, Emby and Pley) is a small
text file in a library's folder holding the address of the video it
stands for. Off by default; turned on per library
([catalog.md](catalog.md#libraries)). Not built yet: a scan skips `.strm`
files as it skips any file that isn't media.

- **Reading it**: the first non-empty line, at most 4 KiB, is the address:
  `http://` or `https://`, or a path inside one of the library's own
  locations to a file whose extension a scan keeps. Kodi's headers after a `|` (`|User-Agent=…&Referer=…`) are
  kept, at most 8 of them, each at most 1 KiB. Anything else (`file:`,
  `smb:`, a path outside the library, more than 4 KiB) is refused, and the
  file is listed in the library's files with problems ([Errors](#errors)).
- **Only a path on a drive, on Windows**: a network path (`\\host\share\…`),
  a verbatim one (`\\?\…`) or a device one (`\\.\…`) is refused, since
  opening a network path signs in to that host as the account the server
  runs as, which would hand its credentials to whoever wrote the file. As
  Pley does it.
- **Checked again before it's opened**: a path is resolved (links
  followed) and checked again, inside the library's locations, just
  before the file is opened, not only when the `.strm` file is read. On
  Windows the path the `.strm` file holds must name a drive (above). Both
  it and the library's locations are compared resolved: a resolved path
  comes in its verbatim form (`\\?\D:\…`), which counts as the drive it
  names, and a resolved path on a share (`\\?\UNC\…`) is allowed only
  inside a library location's own resolved path on that share, which the
  server reads already. Any other resolved path on a share is refused.
- **The address is a secret**: such addresses often carry keys, so it's
  stored as connections' secrets are, never logged whole (scheme and host
  only), never in an answer or a support bundle
  ([integrations.md](integrations.md#settings-and-secrets)).
- **Private addresses**: an address on the local network, loopback or
  link-local is refused unless the library allows local addresses (for
  `.strm` files pointing at a NAS); the check is made on every request,
  after DNS and after each redirect, by the outside client
  ([integrations.md](integrations.md#outside-requests)).
- **Names and sidecars** work as for any media file: `Movie (2019).strm`
  is named, identified and given its NFO, artwork and subtitles exactly as
  `Movie (2019).mkv` would be.
- **No probe or fingerprint at scan time**: probing every address would be
  slow and may cost the provider. The copy is probed the first time it
  plays ([playback.md](playback.md#copies-at-an-address)), and again when
  the address changes. Until then its `media` is unknown, and listings
  that filter by resolution or HDR leave it out.
- **Changes**: a `.strm` file whose address changes keeps its file id and
  its copy; its probe is dropped and made again at the next play. A local
  file it names that's replaced under the same path (its size no longer
  what was found) is probed again before it's described or served, as
  Pley does it, so a file upgraded in place doesn't play by its old
  codecs.
- **Background work** (seek previews, markers, chapter pictures) is off for
  `.strm` copies, since it would read whole streams. Seek previews stay
  off for them: the transcoder reads local paths only, so the library's
  switch for them isn't offered (decided in #467). Markers from chapters,
  NFOs or the owner still apply.

## Identifying

A copy's work is decided by the first of these that answers:

1. **The owner**: a match made by hand (an override,
   [catalog.md](catalog.md#identity-and-ids)) is never second-guessed.
2. **Ids** from the name, an NFO, or tags (TMDB, IMDb, TheTVDB,
   MusicBrainz, an ASIN or ISBN): looked up, and taken without searching.
   So are the ids moving in from Plex puts on a work
   ([moving-in.md](moving-in.md#matches)); those TMDB doesn't know are
   taken back, and the work is looked for by its name, any id its files'
   names or an NFO gave having gone as Plex's were put.
3. **Another copy**: a file with the same fingerprint and size as one
   already identified, here or on a source server, joins its work.
4. **A search** of the kind's providers by the parsed title and year, or
   tags, scored:

| Signal | Counts |
|---|---|
| Title | Compared after folding case, accents, letters also written with plain ones, punctuation and articles, against the work's title, original title and aliases; an exact match counts most (**Spellings**, below) |
| Year | The same, or one off (release dates differ by country) |
| Kind | A movie library's file is a movie; a show's, a series |
| Runtime | The copy's duration within 10 % of the work's, where both are known |
| Episodes | A show whose seasons have the episodes the files claim |
| Music | Track count and lengths against a release's; the artist's name |
| Books | Author and narrator; the duration against the book's |

- **Spellings** of a title that are the same:
  - Without its accents: the marks of Latin, Greek and Cyrillic letters, and
    those that writers of other scripts often leave out. In Arabic they are the
    vowel marks, the superscript alef, and the hamza and madda above or below a
    letter (أبو and ابو), in Hebrew the points and cantillation marks, and in
    Hindi and other Indic scripts the nukta (ज़ and ज). Other marks make another
    letter or are its vowel (Japanese ガ and カ, Hindi काला and कला), so they
    count.
  - With plain letters, as search reads them: æ as ae, œ as oe, ß as ss, ø as o,
    ł as l, đ as d, ı as i and Arabic's ٱ as ا. "ue" isn't ü, nor "oe" ö: too
    many words have those letters.
  - Drawn otherwise: Arabic's stretching line (ـ), the invisible joiner in
    Hindi words (U+200D), and Greek's ς for σ.

  Of titles that are otherwise the same, one with the accents and letters the
  file name has is listed first, whatever its case: the I in "IŞIK" may be ı's
  capital or i's. A name without any says nothing of them, since
  names often leave them out.
- **Taken automatically** as Plex and Pley take matches: whenever the best
  candidate has the same title and a year at most one off, even when
  another scores as well. Fifteen points (of 90) ahead of the next, it's a
  sure match; nearer, it's a **close call**: taken, and listed beside
  [Needs a match](#needs-a-match) to check, with what settled it and the
  runners-up. Otherwise the copy waits in Needs a match, showing its name
  from the path.
- **Ties**, among the candidates with the same top score, are broken in
  order by the runtime (the copy's duration within 10 % of the
  candidate's, where both are known: the provider is asked for the tied
  candidates' runtimes, each its details alone, and for the one taken
  whole after), with a year by the accents the name has (and letters such as
  ø), TMDB's vote count (steadier than its popularity), its popularity, and
  last its own order. The probe runs as its own job, so a copy matched soon after its scan often has no
  duration yet: a tie with a file the probe is yet to read (not tried, or
  to be tried again) waits for it, up to 30 minutes after that file's copy
  arrived (2 minutes while probing is behind in its library: a reachable
  location's first scan isn't done, or 200 of its files have never been
  probed, so a first scan's posters aren't held for a probe far down the
  line),
  without asking the provider again meanwhile, then is settled without
  the runtime. Settled so (by accents, votes, popularity, the provider's
  order, or taken by its title alone by the year), it's decided again
  once the probe has read the copy, as it would have been with the
  runtime known: the same movie stays (a sure match now, or a close call
  settled by the runtime), and another is matched instead when the
  runtime singles it out or rules out the one matched, unless another
  work already has it (then it's left for the owner to check). Another
  taken for anything else (TMDB's votes or order moved meanwhile) isn't a
  reason to change it: it stays, with what was learned of the runtimes. A close
  call the owner fixed or said is right isn't. A `.strm` copy, probed at
  its first play, doesn't wait.
- **Remakes and namesakes** ("Dune" 1984 and 2021) are told apart by the
  year. Without a year, the only candidate with the same title is taken;
  namesakes wait for a match unless the runtime singles one out, or one
  has ten times the next one's votes, and at least 100.
- **The title counts for more than the year**, as in Plex: with a year in
  the name, when none can be taken by the rules above but candidates have
  exactly the same title (or original title, folded), one of them is
  taken all the same, always as a close call: the one whose runtime is
  near the copy's (waiting for the probe as a tie does), then the one
  whose year is nearest the name's, then by accents, votes, popularity and
  the provider's order. "Beast (2026)", against "The Beast" (2024) and
  "Beast" (2024), is taken so. Still waiting: a copy with no candidate of
  the same title, one without a year in its name (as above), and a
  candidate more than five years off, or without a year, unless its
  runtime agrees: a remake from another decade isn't taken by the name
  alone. One whose runtime is known not to agree isn't taken so, and one
  whose runtime agrees comes before one whose isn't known.
- Identifying a copy to a work that exists merges it there, as another
  copy; two works found to share an external id are merged
  ([catalog.md](catalog.md#identity-and-ids)).

Built for shows (`crates/metadata`, `shows.rs`): a show is identified as a
whole, never an episode alone. A TMDB id is looked up; a TheTVDB or IMDb
id goes through TMDB's find; else TMDB's TV search by the show's title
and its first year, scored as movies are without runtimes (a show's files
don't tell it apart), with close calls kept. A match fetches the show,
then its seasons (at most 100, with at most 500 episodes each and 20
guest stars an episode), twenty a request appended to the show's own
answer, in the library's language, and writes them. TMDB gives an episode
nobody has translated no summary, and a name made of its number ("Épisode
2"), so a season with one is asked for once more in English, which fills
only the empty summaries, the season's own among them, and those names; an
English name made of its number too changes nothing. A library in English
asks once. What's written: each
season and episode found by its number or made, so the show lists the
episodes not here yet, each with its title, summary, air date, runtime,
rating, still, guest stars, director and writer; its aired and absolute
numbers ([catalog.md](catalog.md#show-orders)); and the show's status.
Episodes the provider doesn't list with nothing here (no copy, nobody's
place or history) go, as do seasons left empty. A show that gains an
episode after its match is fetched again at the next run, so the new
episode takes its metadata. A show waiting for a match keeps its seasons
and episodes as its files name them. Not yet: TheTVDB itself, DVD order,
a show's metadata again when its library's language changes.

## Needs a match

Administrators see the movies and shows waiting (Settings → Libraries →
Needs a match), each with its path, what was parsed, and the best
candidates with their posters, years and why they scored as they did. A
show waits whole, in one row named by its folder. The list puts the
newest additions first, using the latest library for a work in several
unless the administrator asks for one library. The path and file count
come from that library. A file shared by two episodes counts once.

- **Choose** a candidate, **search** again with another title or year, or
  **enter an id**.
- **Mark as the owner's own**: a home video, a concert, anything no
  provider has, which then takes its name from the path and the owner's
  edits ([catalog.md](catalog.md#where-values-come-from)).
- A choice can also apply to other waiting movies of the same title
  and year in the same folder and library, even on other pages.
  A choice for a show applies to all its episodes.
- Copies waiting are browsable, marked, and play like any other.
- **Close calls** are listed quietly under the works waiting ("Matched,
  worth a look"), not counted in the tab's badge: each match taken
  without a clear lead, with what settled it (a score only a little
  ahead, the runtime, accents, votes, popularity or the provider's order; taken
  by the title alone, how far off its year is, and that it was the only
  one with the title or the nearest year), the candidate taken and the
  runners-up. A movie's are kept per copy, for the copies it matched,
  each listed with its own file (a show's, with its folder): one that went into a work matched
  already (by an id it shares) is kept and listed too, while the work's
  other copies' match stays settled. A show is matched whole, so its
  close call is the show's (and one that went into a show matched
  already isn't kept). The work plays and browses as
  matched. From the list the owner opens the work and uses Fix the match
  ([web.md](web.md#a-works-page)), chooses a runner-up in place, or says
  it's right; each takes it off the list, and makes the match the owner's
  (`copies.work_by_owner`), never second-guessed after. Choosing in place
  and saying it's right reach the copy the close call matched alone (a
  show, the show): chosen, the copy leaves a work with other copies for
  a work of its own (or the work already the one chosen), and the work
  keeps its other copies and what people have of it; the work's only
  copy takes the work with it, matched again. A copy missing for now
  counts among the work's other copies (it may come back as what it
  was), so what people have of the work stays with it then too. Fix the
  match is of the whole work, and settles all its copies' close calls.
  A close call whose copy counts as none isn't listed, nor answered.
- **Opening a title** queues matching for that title alone (its show
  for an episode or season), in Waiting, subject `{library}/{work}`.
  It keeps any retry wait. Library catch-up stays with the library run.
- **Waiting for a provider**: while no metadata provider is set up
  (Settings → Connections), nothing looks the works waiting up, and the
  list says so of each (`waiting_for: provider`).
- **Tried again**: a work waiting with candidates is tried again after a
  week, with the rules as they are then; an upgrade that changes them
  (as the close calls' did) has the works waiting tried again at once. A work the provider found nothing for (no candidates at all, or an
  id it doesn't know) is looked up again a day after it was added, then
  each time after as long again as it had been in the library when last
  looked up, so the waits about double, at most 30 days apart, as Pley's
  are: a title a provider adds later is found without anyone asking, and
  one it never will costs a few requests a month.
- **At most 50 at a time**: each run of the match job takes at most 50
  works that are due from each library (a show's episodes counted through
  their show), those waiting longest first, at background priority. A
  library with many (after moving in, or a provider's outage) goes
  through them over several runs rather than filling the provider's
  budget ([integrations.md](integrations.md#budgets)). Pley takes them at
  its scans of a whole library; Bosh's match job runs on its own schedule
  and after scans, so a library that's never walked whole (a cursor
  backend's) still has them looked up again.
- **A provider that fails hasn't found nothing**: an error, a timeout, a
  `429` or a connection offline leaves the work as it was, not marked
  looked up, and it's tried at the next run once the budget's back-off
  allows.

The list and Mark as the owner's own are Needs a
match's own (`crates/api`, `needs_match.rs`); searching, entering an id,
choosing and the candidates' posters are shared with a work page's Fix the
match ([web.md](web.md#a-works-page)): `/metadata/candidates`,
`/metadata/posters/…` and `/works/{id}/match` (`manage.rs`), over
`metadata::fix` and the catalog's one write of a match chosen by hand
(`write_metadata`, or `rematch_show` for a show with its seasons):

- The list is the works waiting with a file in the library, newest first,
  a page at a time, and its total counts those alone: one kept there for a
  request, its files gone, is neither. Each has its kind, its first file's
  path, what `scan::names` reads from that file's name, its library,
  when the provider was last asked, how many other works waiting in the
  same folder share its folded title and year, and the candidates the
  last attempt kept. A show has its folder's path (the location's,
  where the location is the show; its first file's, where that alone says
  which show it is) and what `scan::episodes` reads of the
  show from it, how many files its episodes have in that library, and none
  named alike: a choice, or Mark as the owner's own, is of the whole show.
  Each candidate keeps its poster's address and why
  it scored as it did: the title the same, partly or different, the year
  the same, one off, so many off or unknown, or looked up by its id.
- A candidate's poster is served by Bosh by its name alone
  (`/metadata/posters/tmdb/{file}`): the provider makes the address,
  small, it's fetched once, from the public internet only, and kept as a
  blob (`candidate_posters`) to be served from then on,
  so a page loads no picture from elsewhere and no address an asker
  gives is fetched.
- **Search again** and **enter an id** (TMDB, or IMDb through TMDB's find)
  ask the provider now and show what it found, each with why it scored
  so; an id found counts 100. What the work keeps changes only at the
  matcher's next try.
- **Choose** writes the match as the owner's (`copies.work_by_owner`), so
  no later scan or match second-guesses it, for the work and, when asked,
  each work named alike in its folder still waiting as it was read (one
  matched meanwhile keeps its match); its details and
  artwork are then fetched as any match's are. A work kept apart from the
  one chosen is refused, and its candidates stay. Once written, the
  libraries of the work, of those named alike and of the work it went
  into are told it changed. A client that leaves before the answer
  doesn't stop it.
- **Mark as the owner's own** keeps the name from the path, likewise
  marked as the owner's.
- The close calls are `/libraries/close-calls`, each by its own id
  (`call`), and `…/{call}/right` says one is right and `…/{call}/match`
  chooses another for it, a runner-up or any by its id, written as a
  match chosen by hand of its copy alone (`write_copy_metadata`), which
  [keeps its labels](catalog.md#identity-and-ids); they're
  kept apart from the attempts (`match_close_calls`, a movie's by copy,
  a show's by the show), and Fix the match's write of a match chosen by
  hand clears the work's and its copies'. A copy that goes to another
  work afterward (a scan reading its name or its NFO again, a merge)
  leaves its close call behind, by a trigger on `copies`. Each candidate also keeps its vote count, and
  its runtime where it was asked for, with whether it agreed with the
  copy's (`runtime_agrees`), and whether the runtime ruled it out
  (`ruled_out`: its runtime is off, and it was among those the runtime
  told apart: those that scored best, when another of them agrees, or
  those of the same title, when it was taken by the title alone). One ruled out isn't counted among those the
  accents, votes, popularity or order were against, and shows its runtime as what
  set it apart. A close call settled without the runtime keeps what
  the work was searched for as, to be decided again if settled by the
  year, accents, votes, popularity or order. One that went into a work matched already isn't
  decided again (that work was matched without it, and may have been
  made for a request), nor then are the work's own: they're left for the
  owner to check. A work is
  decided again only while every copy of it has a close call waiting so. Decided again, the movie it's matched to has its
  runtime asked for whenever it's tied, however many are, and is taken
  over by another whenever the runtime rules it out.
- **Shows**: Fix the match searches TMDB's shows (`kind=show` on
  `/metadata/candidates`) and takes a TheTVDB id too; choosing one
  fetches the show and writes it and its seasons over the match before
  (their fields and ids replaced), merging into a show already matched to
  it, in one write: one that fails leaves the show as it was.
  The choice is kept on the show (`works.match_by_owner`), so a folder
  whose name gives other ids stays the show's (those ids aren't added to
  it), while its episodes' files still move between episodes as their
  names say. A season or an episode isn't matched
  alone.
- Not yet: Undo after a choice.

## Providers

Providers are connections with the `MetadataProvider` role, each with its
budget ([integrations.md](integrations.md#budgets)). The built-in ones:

| Provider | For | Key |
|---|---|---|
| **TMDB** | Movies, shows, seasons, episodes, people, collections (box sets), artwork | The owner's key, free ([Project keys](#project-keys)) |
| **TVmaze** | Shows and episodes, as TMDB's fallback for shows | None |
| **TheTVDB** | Shows: DVD and absolute orders, anime | The owner's key (and PIN, for some keys); optional |
| **MusicBrainz** with the **Cover Art Archive** | Artists, releases, tracks; album covers | None; one request a second, as MusicBrainz asks |
| **Audnexus** | Audiobooks by ASIN: authors, narrators, series, chapters, covers | None |
| **Open Library** | Books without an ASIN | None |
| **fanart.tv** | Logos, banners, disc art, more backdrops | The owner's key; optional |

- **Which provider** a kind uses is a library setting with these
  defaults: movies TMDB; shows TMDB, then TVmaze; music MusicBrainz; books
  Audnexus, then Open Library. A show can be set to TheTVDB where its
  order needs it.
- **Ids cross providers**: a work keeps every provider's id it learns, so
  changing a library's provider doesn't lose matches.
- **Requests**: through `OutsideClient`, with a generic user agent
  (MusicBrainz's contact is the project's address, never the owner's),
  background priority for scans and refreshes, interactive for a person
  searching ([integrations.md](integrations.md#outside-requests)).
- Providers' answers are untrusted input, bounded and checked.
- **Related titles**: a movie or show is asked for with TMDB's
  recommendations and similar titles appended (`append_to_response`,
  no request of their own), kept by TMDB's ids for More like this
  ([catalog.md](catalog.md#more-like-this)). A work whose answer
  left them out is asked for them by matching's runs, a request each, once:
  a refresh runs only when a library's language or country changes, and
  never for shows, so it couldn't be waited for.

### Project keys

TMDB, fanart.tv and OpenSubtitles need an API key. The project's builds,
releases included, carry none: each server's owner adds their own, which
TMDB gives for free. (OpenSubtitles' downloads also count against an account,
which is the owner's own: [playback.md](playback.md#subtitles).)

- **A build can carry a TMDB key**, so someone building their own copy, for a
  household or a distribution, can save its users the step. The build reads
  `BOSH_TMDB_KEY` if it's set (`option_env!`), and the Docker image's build
  takes it as a build secret, so it isn't in the image's history. Below, that
  is the project key. CI builds with a made-up one on pull requests that
  change the release, and checks that it reaches the server and nothing else.
- **Which key is used**: the owner's own key when the connection has
  one, else the project key, else none. The connection's settings say
  which is in use ("Using the project's key"), never showing the key.
- **`BOSH_TMDB_API_KEY`** (or `BOSH_TMDB_API_KEY_FILE`), read as the server
  starts, sets the owner's TMDB key in place of the one saved, as
  [every setting from the environment](ops.md#settings-from-the-environment)
  is: a key or a read access token. `BOSH_TMDB_KEY` is another, read
  only by the build. It's a connection with an id that's the same at every
  start, marked `set_by: "environment"`, and it can be tested (a `PATCH`
  with nothing to change) but not changed. A test that fails leaves an
  open connection open. Setup doesn't ask for a key then.
- **Without any TMDB key**, setup's "Your server" step asks for one, with
  a link to get one and the choice to skip; until then, movies
  and shows play under the titles their files' and folders' names give, and
  wait in Needs a match. (Planned: shows match by name from TVmaze.)
- **When TMDB refuses the project key** (revoked, or rate limited for
  everyone), the connection goes offline with a translated reason and
  offers adding the owner's own key; scans keep going on what's cached.
- **Not secret**: a key in a binary can be read out of it. The project
  key gets the same care as an owner's at run time (never logged, never
  sent to apps or other servers), but it isn't counted on to stay
  private, which is why the owner's key always wins.
- **Federation never shares keys**: a server uses its own keys, or
  works from what the home server sends.
- **Credit**: the web client's About page, the docs and the first-run
  setup credit TMDB as its terms ask ("This product uses the TMDB API
  but is not endorsed or certified by TMDB", with its logo), and
  fanart.tv likewise.

## Fetching

For an identified work, in the library's language and country
([catalog.md](catalog.md#languages)):

- **Fields** the provider has, written where their current value comes
  from a source the provider outranks or equals
  ([catalog.md](catalog.md#where-values-come-from)).
- **Content ratings** in the library's country, else the United
  States', else another's, by [catalog.md](catalog.md#content-ratings)'s
  rule, with the provider's others kept for profiles that use another
  system.
- **People** with their roles and pictures, merged by provider id
  ([catalog.md](catalog.md#people)).
- **Artwork**: each kind's candidates, in the library's language first,
  then without text, then any; one chosen as [catalog.md](catalog.md#artwork)
  says, the others listed for the owner to pick from. Pictures are
  fetched once, by hash, at the size the server serves from. From TMDB,
  movies and shows have posters, backdrops and title logos (`logos`,
  at `original`, the size they were uploaded at, so a 4K screen's is
  sharp; smaller ones are made from it, see-through parts kept). Logos
  carry words, so theirs go in the library's language, then the work's
  original language, then any (without text among them, in TMDB's
  order), each with its tier; within a tier a light logo can go ahead of
  dark ones ([catalog.md](catalog.md#artwork)). The original language's
  are asked for in a request of their own when the work's answer has no
  logo in the library's language and didn't include them; the work comes
  without them when that answer can't be read. An SVG logo is asked for
  as a PNG (`.png` in place of `.svg` in its address), which TMDB makes
  2000 pixels wide with its see-through parts kept: only JPEG, PNG, WebP
  and GIF are kept.
- **Box sets** from TMDB for movies (`/collection/{id}`), with every
  film TMDB lists in each, its name as TMDB gives it, and the set's own
  poster and backdrop (`poster_path`, `backdrop_path`)
  ([catalog.md](catalog.md#box-sets)); series from Audnexus for books, as
  collections. A box set's pictures go through the same artwork fetch as
  a work's, at the top of the order beside the posters and backdrops of
  movies and shows ([catalog.md](catalog.md#artwork)): its poster in the
  posters' tier, its backdrop in the tier of their other pictures. They're
  fetched again whenever the set's metadata is refreshed, with its films.
  No pictures are fetched for the films of a set the server doesn't
  have.
- **Other languages** on demand, when a person whose language differs
  opens the work ([catalog.md](catalog.md#languages)).
- A first scan fetches the newest works first, so what was just added is
  ready soonest.

## Refreshing

- **On a schedule** that slows with age ([catalog.md](catalog.md#refreshing)):
  daily for a show airing now and for works added in the last week; weekly
  for a show between seasons; monthly for the rest; spread over the day so
  a big library doesn't refresh at once.
- **When asked**: a work, a season, a library; and when a match changes.
- **When a library's language or country changes**: its matched works,
  in the new one ([catalog.md](catalog.md#languages)); a run that changed
  any sends `works_changed`, as matching does, so pages showing them
  refresh ([api.md](api.md#events)).
- **New episodes** of shows airing now are looked for daily, so they
  appear in the calendar before their files exist.
- **A show counts as fetched only once its seasons are**: a season the
  provider didn't answer for (an error, too many requests) leaves the
  show to be fetched again at the next run, as Pley's does, so its
  episodes don't stay without details until someone asks.
- **Episodes added** to a show that was fetched get theirs: a scan that
  adds episodes has the show fetched again. Episodes the provider doesn't
  have yet are looked up again as works found nothing for are ([Needs a
  match](#needs-a-match)).
- A refresh that fails keeps what was there and tries again later; it
  never removes a value the provider no longer has when it came from
  elsewhere.

## Background work

Seek previews are built: the job, the routes below, the play answer's
previews and Jellyfin's `Trickplay` on the server; in the web, Activity →
Tasks' Seek previews card and Past runs, Settings → Libraries' line,
Settings → Server's quiet hours, the library Edit page's switch and the
web player's previews.
Markers, chapter pictures and subtitle extraction follow, each adding its
row; each library's subtitle switch is kept for that (no setting for it
existed before, so nothing moved). What isn't built yet of what's below
is marked where it's described.

Work that reads whole files, done when it bothers no one, as Pley's
library work is. It is the queue's Idle class, or Waiting when someone
opens a title ([overview.md](overview.md#work-and-the-scheduler)):

| Work | Gives |
|---|---|
| Intro and credits markers | From audio fingerprints shared by a show's episodes, where chapters and the owner give none ([playback.md](playback.md#progress-and-markers)) |
| Ad breaks (under consideration) | For recordings and libraries that turn it on, from black frames, silences and the channel's logo; recordings' in the New class, as soon as they're imported ([playback.md](playback.md#ad-breaks)) |
| Seek previews | Sprite sheets for the seek bar, by file fingerprint |
| Chapter pictures | Cut from the previews |
| Subtitle extraction | Embedded text tracks as WebVTT, ahead of their first use |

- **When**: it waits while anything plays, and for a minute after, and
  while a scan of the storage it reads runs. The backlog waits for quiet
  hours, learned from when things play (Pley's rules, with the four
  quietest hours a day always open), or hours the administrator sets. A
  title someone opens goes ahead at once, whatever the hour (in Waiting).
- **Not built yet**: waiting while other programs keep the processors
  busy, and while first scans and a move from Plex run; and what is likely
  to be watched soon going first, at any hour (shows played in the last 30
  days, works begun and not finished, My List, new episodes of shows people
  watch, the newest movies): until then the backlog goes in [the
  order](#the-order), all of it in quiet hours.
- **How many at once**: one file at a time per hard disk, array or network
  server, up to four from a solid-state disk, and two at once in all. Not
  built yet: going by whether the transcoder has cores and memory free, as
  Pley's rules say, for which the two at once stand in. Library
  folders on the same disk or array share its turn: a NAS's Movies and TV
  Shows on one array are read one file at a time between them. A folder's
  storage is found from its mount, and those below it, at start and again
  daily: partitions, LVM and md arrays come down to their disks, a share
  is its server, a ZFS dataset its pool, and an Unraid or mergerfs union's
  folder is read beside no other library's; on Windows, a volume is its
  disks; elsewhere, each file system is one. Where it can't tell, it
  counts them as one.
- **What plays comes first**: a title someone opens gets its previews,
  and a season being watched its markers, at once, whatever the hour.
- **Metered locations** (buckets, debrid) get no background work unless
  the owner allows it for that location, since it reads whole files
  ([sources.md](sources.md#costs-and-limits)); copies on source servers
  take what their source made, where the pairing shares it.
- **Each library chooses** which kinds it gets: every kind is on for a
  new library, and turning one off stops its work there and keeps what
  was made, so turning it on again shows it at once. Removing what was
  made is a separate choice, which says how much space it frees.
- **Copies that get no seek previews**: `.strm` copies, copies in
  several files ([playback.md](playback.md)), and copies whose
  locations aren't folders the transcoder reads by path (network servers'
  and buckets'), whatever their library's switches: the transcoder reads
  local paths only (decided in #467). The locations it can't read are
  never queued, and all of these copies are left out of the backlog, its
  numbers and its failures. Each such copy says so ("None: …"). A file
  that is also a copy of its own gets them. A copy that comes to be in one file gets them too, from the
  next hourly look; what was made for a part before is kept as any set is
  ([Seek previews](#seek-previews)). The library's
  `strm` switch is kept in the API but not offered.
- **Quiet hours** are learned (above), or the administrator's own: from
  and to, on the server's clock. One choice for the whole server.
- **Make them now**: an administrator can start a kind's backlog at once,
  for every library that has it, rather than in quiet hours. It still
  waits while anything plays and for a minute after, and keeps to the
  files at once each disk allows (above), so it bothers no one watching; it ends when the backlog does,
  when it's stopped (Back to quiet hours), or at a restart. It also ends
  when it has made nothing for an hour it could have: the hour counts from
  the last set made or the last time playback held it, whichever is
  later, so something that played between the hourly looks still counts. Running one
  job now is Activity → Tasks' Run now
  ([overview.md](overview.md#work-and-the-scheduler)).
- **Failures**: a file the transcoder can't read for this (it answers
  `failed`, as for a broken stream) is marked with its reason and not tried
  again until the file changes or an administrator says Try again. A
  timeout, a transcoder that's away, a file that's offline or one whose
  disk or share drops out as it's read is the queue's retry instead, and
  isn't the file's failure.
- **Try again that can't be** changes nothing and says why: `409` with
  `details.reason` `no_transcoder`, `offline`, `off` (seek previews off for
  its library) or `unread` (not read yet), and `404` for a file that's gone
  or whose previews were made since.
- **Try again is remembered** (`preview_retries`): from when it's asked
  until it ends, the failure stays listed at the time it first failed,
  marked as being tried (in line, or being made and how far), ahead of the
  backlog. Then its row says what came of it in place: made, and when, or
  failed again, and whether the same way (the new reason is the set's).
  The run that only tried it again isn't listed in Past runs
  (`job_runs.tried_again`): the row says it. A try that comes to
  nothing (its job skipped it: offline, the transcoder away since; or its job gone without an end, found by the hourly
  look) puts the failure back as it stood when asked, with Try again, and
  what came of the try before. What came of it is kept 30
  days, as runs are, and goes with the last file that has its
  fingerprint.
- **How far**: the transcoder says how far each set it's making has read
  (`GET /v1/trickplay/progress`, [TRANSCODER.md](../docs/TRANSCODER.md#media));
  the server asks every 2 seconds while it makes one, and Activity says
  the figure for the video it's on, and only that one's.
- **What Activity keeps**: each night's run of a kind's backlog is a run
  of its own in Activity → Tasks' history
  ([overview.md](overview.md#work-and-the-scheduler)), with the files it
  made, failed and skipped, and why it ended (quiet hours ended,
  something started playing, the queue asked, or done); a file made at
  once for a title someone opened is a run too, in the Waiting class.
  Tasks' numbers for a kind are its items a day, the time an item takes
  on average, its failures, and for the backlog what each of the last 7
  nights made (noon to noon, counting only the backlog's runs, those
  asked to run now too, as Past runs lists them). The
  hourly look for a backlog is a check: it's kept only as a time, and the
  kind's next time is quiet hours' start.
- **What Activity → Tasks shows** for each kind (Settings keeps the
  settings, and Settings → Libraries a line on how it's going): the files done of those it
  applies to (videos in the libraries that have it on, without `.strm`
  copies, copies in several files or copies in locations the transcoder doesn't read by path, and
  without metered locations unless allowed),
  what it's doing now or why it waits (playing, waiting its turn on the
  disk or for a free slot, the transcoder away, quiet hours and when they
  start, in line, paused in Activity), how long what's left should take at the pace of
  the last week's quiet hours, how much space it takes, the libraries
  it's off for, and the files that failed with their reasons. For administrators:
  `GET /api/v1/libraries/background` with each kind's numbers and state,
  `PUT /api/v1/libraries/background/hours`, `POST` and `DELETE
  /api/v1/libraries/background/{kind}/now`, `GET
  /api/v1/libraries/background/{kind}/failed` with `/{file}/retry` (each
  failure with what came of its last Try again), what's being made and
  tried again with how far, each copy's seek previews in `GET
  /api/v1/works/{id}/previews` (made, being made and how far, in line (a
  job of its own queued), not made yet (the backlog's), failed, off for
  its library, offline, or none for a copy that can't have them), and
  each library's kinds in `PATCH /api/v1/libraries/{id}`
  (`background: {previews: true, …, strm: false}`); `DELETE
  /api/v1/libraries/{id}/background/{kind}` removes what was made for a
  library with the kind off.

### The order

Every per-file job's backlog (probing and seek previews now; markers,
chapter pictures, subtitle extraction and artwork fetched for files as
they're built) goes in one order: the files most likely to be played
next first.
Best first:

1. **Next up and Continue Watching**, across every profile, none
   weighted over another: each show's place (its episode part way, else
   its next one), and anything else part way through.
2. **My List**, any profile's: the whole title.
3. **Played in the last 30 days** (History, or a place kept; marking
   watched by hand isn't a play): the rest of that show, or the film.
4. **Recently added**: files that appeared in the last 30 days, by the
   file's own date (its modified time, or when a scan found it if that's
   earlier, never the order a scan found them in), the title with the
   newest file first.
5. **Everything else.**

Within a tier titles go by their sort title, then id; a title's files go
from its start: seasons (or albums) in order, then episodes (or tracks),
specials after, extras last, a copy's parts in order. So a big import that arrives in one scan goes by title, a show from
its first episode.

- **Kept, not worked out per page**: the catalog keeps a key per file
  (`file_ranks`) that sorts as the order goes. Triggers mark a title as
  it changes: a play or a place kept (History and resume), a watched
  mark, My List, files added or gone, its episodes renumbered. A job
  (`background.rank`, Upkeep, one at a time) ranks marked titles again
  every quarter hour, and everything once a day, as the 30 days move on
  (stopped, the daily one goes on from the title it got to). A pass
  that ranks no files, the daily one too, is a check, not a run History
  lists, unless it went on from where one stopped ([overview.md](overview.md#work-and-the-scheduler)). A new file
  is ranked by its path, in the last tier, until then.
- **Next up here keeps to each profile's limits**: a profile's place in
  a show is worked out from the episodes it may see (its limits, as the
  server reads them for it), so an episode hidden from it never ranks in
  its place. A show's episodes are read once for every profile.
- **One way to read it**: `Catalog::files_by_rank(location, filter,
  after, limit)` gives a location's files in the order, past a cursor
  (keyset, as [api.md](api.md#listings) pages). Each kind of work brings
  its own filter, what it still has to do, so files done aren't read.
- **Stopping and going on**: a job keeps the cursor of the last file it
  finished as its checkpoint, and goes on past it, so the file it was
  making is made again; but when a file still to do now ranks before the
  cursor (begun, put in My List or added since, or passed over as it
  couldn't be read), it starts from the top again, where what's done is
  left out. A file whose rank changes while a pass goes on is found by
  the next pass, which starts from the top, so nothing is passed over for
  good.
- **Opened titles** still go first, at once, in Waiting (above), whatever
  their place: their files' probes, their library's matching while the
  title is yet to be matched (unless it's waiting out a failure; matching
  goes through a library's works newest first, as Home's recent arrivals
  do), and their seek previews.

### Seek previews

- **What's made**: for each video file, a thumbnail every 2 to 10
  seconds (the length divided by 360, kept to that range, in whole
  seconds: about 360 for an hour or less, more often for a short one, and
  one every 10 seconds past an hour, 720 for two hours), to the video's
  end, 320 pixels
  wide with the height from the picture's shape (rounded to even, the
  pixels' aspect applied), 10 by 10 to a JPEG sheet at FFmpeg's quality 7,
  HDR and Dolby Vision tone-mapped as playback's picture is. The
  transcoder makes them (`POST /v1/trickplay`), on the GPU where it
  decodes the video for transcodes with VAAPI
  ([TRANSCODER.md](../docs/TRANSCODER.md#media)); the server fetches each
  sheet and keeps it in `generated/` by fingerprint
  ([catalog.md](catalog.md#artwork), [ops.md](ops.md#the-data-folder)),
  with the set's interval, size, count and the transcoder's
  `trickplay_version`. A newer version makes them again, in quiet hours,
  what's likely to be watched first ([the order](#the-order)).
- **What's read**: of an MKV or WebM file, only the keyframes shown, found
  through its index (the Cues). Of any other file, and of an MKV one whose
  index or video doesn't allow it, the whole
  ([TRANSCODER.md](../docs/TRANSCODER.md#media) says when). Measured on
  2026-12-31 on two 1080p MKV films of two hours, 1.1 GB each, already in
  the system's memory, decoded in software: 0.5 s instead of 11 s for
  H.264, and 0.5 s instead of 8 s for HEVC. A disk or share was not
  measured.
- **One width** for every client: 320 is what Jellyfin's apps and the web
  player show, and a second width would double the space for little.
- **Space**: about 5.5 to 6.5 KB a thumbnail, so a full sheet is about
  0.5 MB for a wide (2.39:1) film and 0.65 MB for a 16:9 one: about 4 to
  4.7 MB for a two-hour film (720 thumbnails, 8 sheets) and 2.1 to 2.5 MB
  for a 45-minute episode (386 thumbnails at 7 seconds, 4 sheets), so
  about 25 to 45 GB for 10,000 files, by how many are films. A last sheet
  part full is smaller. Measured on 2026-12-04 by the transcoder's own
  `POST /v1/trickplay` (FFmpeg 9, quality 7, 320 wide) on two 1080p
  films, Tears of Steel (live action, 2.39:1, 12 minutes) and Big Buck
  Bunny (animation, 16:9, 10 minutes), at 2, 5 and 10 seconds: the
  bytes a thumbnail barely changed with the interval (5.5 to 5.7 KB and
  6.2 to 7.0 KB). Busier pictures (grain, noise) take more; what Settings
  shows is measured: the bytes of each sheet as it's written.
- **Kept** as `generated/ab/{fingerprint}-{size}/previews/0.jpg`, `1.jpg`…
  (`ab` the fingerprint's first byte in hex). Backups leave `generated/`
  out ([ops.md](ops.md#backups)): after a restore, sets whose sheets are
  gone are forgotten at the next hourly look and made again.
- **Which files**: videos, not music or books; not a recording until it's
  imported; not `.strm` copies, copies in several files or copies the
  transcoder can't read by path (above); not metered locations unless allowed
  (above). A file whose fingerprint another file shares uses the same
  set.
- **When**: in the Idle class, as above; a title someone opens (its page,
  or playing it) is queued in Waiting, so the previews are usually made
  by the time it plays.
- **Cut short**: when a disk or share drops out while a set is made, the
  set isn't kept as if it were whole. It's asked for again at a later pass
  or opening, and the file is read again no sooner than 10 minutes after.
  The whole sheets already made aren't made again: the next try goes on
  from them, if it comes within a day. The third time, the whole sheets
  there are become the file's set, so a bad sector isn't read at every pass.
  If there's only a part of the first sheet, that is kept, black past what
  was read. Times past the last sheet have no picture, never another time's
  ([TRANSCODER.md](../docs/TRANSCODER.md#media)).
- **Gone** with the last file that has their fingerprint, or when the
  administrator removes them for a library with seek previews off.
- **Given** to the web player in the play answer
  ([playback.md](playback.md#progress-and-markers)), to Jellyfin's apps
  as `Trickplay` ([jellyfin.md](jellyfin.md#trickplay)); the
  Plex-compatible API, which is for tools, offers none
  ([plex.md](plex.md#not-offered)).

## Progress

- Each library shows its scan: files found, read, grouped, identified,
  fetched, with time left once the pace can be told. The event stream
  says when each location's scan starts and ends (`scan_started`,
  `scan_finished`; [api.md](api.md#events)), and at its end that works
  changed, unless it finished and changed nothing (no
  file added, changed, moved, missing, back or removed, nor an NFO,
  picture or subtitle beside one; the location neither went offline nor
  came back, nor began or stopped holding what's missing; and it wasn't
  the location's first); while one runs, a client asks
  `GET /libraries/{id}/scan` every few seconds for the counts. That also
  says whether a scan of one of its locations is queued or under way, so
  a library scanned now shows it queued until every location's scan has
  ended, and Settings says the same of each location (`scan_queued`,
  `scanning`), which a client reads again after `reset` rather than
  waiting for an end it may have missed. Both are null rather than
  false when the queue can't be read and nothing is being scanned. The
  scanner keeps each running scan's progress in memory: whether it has
  listed everything, the files found, those new or changed to read and
  read, and those grouped into copies, which moves on with each batch
  ([A file's way in](#a-files-way-in)). Identified and fetched are the
  library's files past matching and fetching, counted from the catalog.
  The time left is the reading's pace, told once a scan has counted all
  it has to read and read for 10 seconds, the longest of the scans
  running side by side, and none while any of them can't tell yet. A
  location no scan has yet read to the end is having its first, said once
  its listing has found it (one offline at each try isn't), and Home
  shows its library filling ([web.md](web.md#home)).
- A scan counts every file it finds, whatever work each turns out to be,
  so a profile whose limits hide works (an age limit or labels) is told
  only of the files of works it sees, as found and grouped (they're in
  copies), none to read, and no time left. Identified and fetched are
  always of the works it sees ([accounts.md](accounts.md#limits)).
- Settings → Libraries lists each location's last scan (the last that
  read it to the end), how it finds
  changes (watched, or walked every 6 hours), its files, whether it's
  online, and since when it's been offline (from when the scan first
  found it so; locations offline before that have no date), with Check
  again, which scans it now, and, for an offline one, Forget: the
  administrator confirms its files are gone, and Bosh forgets them, the
  copies left with no file, and their works with no copy left. The files
  on disk are never touched, and an online location's files, or one being
  scanned, can't be forgotten. A location holding its missing files, or
  those of a drive mounted inside it, says how many are missing and which
  of the two it is, or how many of them are the drive's (`drive_away` and
  `holding_many`), with Forget for those alone (`/forget-missing`), online or
  not: only files a scan found gone go, the rest stay, and a stack's
  missing disc stays while another of its parts plays.
- A title's files that can't play (missing, or in an offline location;
  its seasons' and episodes' too) are forgotten from its page by an
  administrator, asked first with how many and what becomes of the title
  (`/api/v1/works/{id}/unplayable`, `/forget`): those in an offline
  location too, as confirming there is the administrator's say, and
  never a file that plays, nor a stack's disc while another of its parts
  plays. Files forgotten here or in Settings, or removed with their folder
  or library, leave the pages open on other screens at once
  ([api.md](api.md#events)).
  A copy that can't play says why (`unavailable`: `missing` or
  `offline`), so its page words a missing file as gone, not as a folder
  out of reach. Check again, like Scan now, tries again
  the files the probe rejected. Its tabs are Needs a match and Files with
  problems: the files the probe rejected, with FFprobe's reason as it
  said it, or Bosh's own as a code the client words (`cause`:
  `probe_too_long`, `answer_unreadable`, `transcoder_refused`), or
  couldn't open, with how many times and when it tries again, each with
  Try again now, which keeps it listed, marked as being tried, until the
  probe has read it or failed again, and can't while its location is
  offline. With no transcoder to read it, Try again now is accepted and
  the file says it's tried once a transcoder is available
  (`needs_transcoder`; decided in #492), as does one whose own time to be
  tried has come.
- Background work shows what it is doing and why the rest waits
  ("Waits for quiet hours, 2–6 AM"), in Activity → Tasks.

## Speed

Measure the first scan on the reference Synology DS920+ with local media on
spinning disks, an empty catalog and an empty provider cache. Use a fixed
10,000-file video fixture covering movies and episodes. Its manifest gives
each file's expected match and core metadata, or marks it as deliberately
ambiguous or unmatched. A local provider fixture serves fixed responses
with documented, repeatable latency and rate limits.

Start one wall clock when the scan is requested. Check two milestones:

- **Browsable within 5 minutes.** Every fixture file is represented in
  the browsable library under a title from its path or available metadata.
  Probing and matching may still be running.
- **Identified within 10 minutes of scan start.** For every expected match,
  the library API returns the manifest's provider ID, title, year or air
  date, synopsis and, for episodes, the correct show, season and episode.
  Every expected exception appears in Needs a match. A wrong automatic
  match fails the check. Artwork downloads and preview generation may
  finish later.

Each run reports both times, and the time spent in discovery, probing,
waiting on providers and writing to the database (these overlap). CI
checks the fixture's outcomes; a smaller check against the live providers
tests compatibility and reports its own times, apart from the benchmark.

The [local video benchmark](../bench-results/README.md#local-video-scans)
times first scans of 10,000 movies and episodes and unchanged rescans of
50,000 files. It pauses probing and matching to isolate discovery and
cataloging. The identification target still needs the provider fixture.

The [local scan benchmark](../bench-results/2026-12-26-scanning-artwork.md)
times repeat walks and background card preparation while a reader browses
a synthetic movie library. It checks the page and card images separately
from the first-scan targets above.

The [Needs a match benchmark](../bench-results/2026-12-27-needs-match.md)
times pages and bulk choices with up to 10,000 waiting movies. The catalog
reads files and provider IDs for a page together. It checks missing parts
on the copies it reads, so unrelated missing files cost no lookup per row.

Other scanner targets:

- A later scan of an unchanged library of 50,000 files takes under a
  minute on a local disk, by comparing sizes and times, without reading
  files.
- A new file in a watched location appears within 2 minutes of it being
  finished.

## Errors

- A file that can't be read or probed is listed with the reason (Settings
  → Libraries → Files with problems), tried again on the next scan, and
  never stops the rest.
- A provider offline or rate limited slows fetching, shown as the
  connection's health ([integrations.md](integrations.md#health)); scans
  go on and fetching catches up.

## Limits

- Paths at most 4,096 bytes; a folder's entries listed in pages; symbolic
  links to files followed only within the location, and links to folders
  not walked, so each file has one path.
- NFOs at most 1 MiB, parsed without external entities or DTDs; tags and
  text fields trimmed to the catalog's lengths.
- Pictures from sidecars or providers at most 20 MiB, checked by content,
  stored as JPEG, PNG, WebP or GIF only.
- Probes bounded by the transcoder's own limits (64 KiB of JSON).

## Security

- The scanner reads only inside a library's locations; a symbolic link or
  a path in an NFO pointing outside is ignored.
- The `local` backend opens every file and folder beneath an open handle
  on the location's root (`openat2` with `RESOLVE_BENEATH` on Linux, one
  name at a time without following links elsewhere), so a folder swapped
  for a link while it's read can't lead outside.
- Sidecars and tags are untrusted input: parsed with bounded parsers,
  never run, never shown as HTML.
- Provider keys are connection secrets
  ([integrations.md](integrations.md#settings-and-secrets)).
- The server never writes into media folders.

## Open questions

1. **The identification target.** Ten minutes is confirmed, or changed,
   from the benchmark's first run on the DS920+, before it gates a
   release.
2. **Works waiting with candidates.** They're tried again after a week,
   as built; works found nothing for wait from a day to a month ([Needs a
   match](#needs-a-match)). Pley has no such wait to follow: do both take
   the growing wait, or does the week stay?
