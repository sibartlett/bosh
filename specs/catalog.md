# Catalog

Status: **draft**. Expect changes. Built so far, in `crates/catalog`:
paged library listings that reuse orders and jump counts across unrelated local writes,
collection pages that reuse the order read on opening, libraries and their locations,
added, read, changed (name, language,
country, locations, the shared order) and removed; the server's language
and country, which a library follows when it's added without its own, or
when it's set to follow them again (it records which of its language and
country follow the server's: one set for it stays, even set to the
server's own) (a library that moves to another forgets when its waiting
works were last looked up, so they are looked up again at once), and what a scan of a movie or show library writes:
unidentified works with their copies, files and parts, a file's fingerprint,
moves, files missing for a day and then removed, and each work's
availability per library; what matching writes: a provider's ids and
metadata, kept from where a field's value came from, works that share an
id merged, and the candidates of works waiting in Needs a match; and what
a probe writes: the probe whole with its prober's version, the summary
listings use, each file's audio and subtitle tracks, a copy's duration
from its parts, and why a file couldn't be probed; and what fetching
artwork writes: the chosen picture of each kind as `blob:<sha256>` with
its width and height, the tries of one that couldn't be fetched, and a
blob gone from the data folder fetched again; and pictures beside files,
chosen as a work's `local` artwork over providers'. A movie's NFO can
supply its cast and public tags, and an episode's its age rating. Of
[people](#people): a movie's cast (at most 50, in order) and crew
(directors, writers, producers and composers, at most 30) from its
provider, kept as people unique by their provider's id, replaced on each
refresh; each person's
photo fetched into the blob store as works' pictures are, and their
biography, dates and birthplace fetched the first time their page is
opened; their works a profile can see, and people found by name for
[search](#search). Of [edits](#where-values-come-from): an administrator's
value for a work's title, sort title, original title, release date, age
rating, genres, tagline and summary, kept over refreshes with the value it
replaced (kept up to date by them) to go back to; the owner's choice of
poster and backdrop, kept over refreshes; and a match made by hand,
merging into a work that already has the id chosen. The blob store itself is
in `crates/metadata`. Of people's data: progress and watched state, and
the subtitles a profile chose, kept on the show for an episode and on the
work otherwise, by what the track is like. And [search](#search) of works, by their titles,
sort and original titles and aliases (kept in `search_names` by
triggers), as typed and through slips, with the index of slips built in
the background and again at most every 30 seconds after a change, ranked
as it says, Chinese and Japanese by characters; and people credited in
works a profile can see, by a word of their name starting with each word
searched for (folded for case and accents), those in the most works
first; and box sets by name, for a profile they show to. Not yet in
search: characters, collections and Live TV. And
[access](#access): profiles' limits in every query that lists, counts,
finds or opens works, people or copies; works' labels; and each work's age
from its rating.
Of shows: the show, its seasons and its episodes as works, made from
their files and then from their provider ([Kinds](#kinds), [Show
orders](#show-orders)), a double episode's copies sharing its file
([Copies](#copies)), each season's and show's availability from its
episodes', and what a show's page reads ([Availability and
wants](#availability-and-wants)). Of people's data, also My List and the
profile's own rating. [Collections and
playlists](#collections-and-playlists), their smart rules and pinned
rows, and [box sets](#box-sets) apart from them: each section says what's
built. A copy's intro and credits markers and chapters, from named
chapters and from Plex. The server composes [Home](#home-and-rows) and
[Requests](#requests-rows) separately. Requests shows titles outside the library
to profiles allowed to see them.
Meets LIB-1 to LIB-8 and LIB-11, and the catalog's side of LIVE-3, AUTO-1 and SRC-8,
in the [overview](overview.md#requirements).

The catalog is what the server knows: works of every kind, the files that
are copies of them, where those files are, their metadata and artwork, and
people's data about them. Everything else (scanning, metadata, playback,
Live TV, automation, sources) reads and writes it through the `catalog`
crate's interface; nothing else touches its tables.

Contents: [Principles](#principles) · [Libraries](#libraries) ·
[Works](#works) · [Files and copies](#files-and-copies) ·
[Availability and wants](#availability-and-wants) ·
[Identity and ids](#identity-and-ids) · [Metadata](#metadata) ·
[Artwork](#artwork) · [People](#people) · [People's data](#peoples-data) ·
[Collections and playlists](#collections-and-playlists) ·
[Box sets](#box-sets) · [Home and rows](#home-and-rows) · [More like this](#more-like-this) · [Requests' rows](#requests-rows) ·
[Live TV in the catalog](#live-tv-in-the-catalog) · [Search](#search) ·
[Changes](#changes) · [Access](#access) · [Storage](#storage) ·
[Open questions](#open-questions)

## Principles

- **A work is what it is, not where it is.** A movie is one work however
  many files, editions or servers it has.
- **Works can exist without files**: wanted, recorded later, in someone's
  list, watched before the file was deleted, or a show's episode not yet
  aired.
- **People's data belongs to works**, so it survives a file being replaced,
  upgraded or moved to another source.
- **Every kind of media is designed in now** (movies, shows, Live TV, home
  videos, music, audiobooks, podcasts), so a kind that ships later adds
  screens and metadata, not tables.
- **Every id is a UUIDv7**, unique across servers.
- **Edits win**: what the owner sets by hand survives every refresh.

## Libraries

A library is how the owner organizes and shares: a name, a kind, its
locations, its settings, and who may see it.

| Kind | Works in it |
|---|---|
| `movies` | Movies |
| `shows` | Shows, seasons, episodes |
| `music` | Artists, albums, tracks |
| `audiobooks` | Books |
| `podcasts` | Podcasts, podcast episodes |
| `videos` | Home videos and other video, in groups |

- **Library order**: the library offers the [smart rule
  sorts](#smart-rules). Title uses the stored sort title, which drops a
  leading A, An or The unless the owner sets it. Fold accents and file
  numbers, punctuation and other scripts together under # before A, with
  letters that aren't an accented A to Z (Æ, Ø, Ł). Reverse the groups
  with the titles. Other sorts break ties by title, then id. Release date
  falls back to year. Latest episode, offered in a library of shows, goes
  by the newest episode here that's out ([its rules](#smart-rules)). Date
  added uses this library's arrival, a show's by the newest episode here
  the profile sees ([Availability](#availability-and-wants)). Added and
  last watched use the server's time zone for jumps. Missing dates have no
  year stop. Random gives each profile a stable order for the day.
  When a page and its jump counts are requested together, both use the
  same filtered keys. For title, year, release date and rating
  (audience, critic or content), the server keeps the last filtered and
  unfiltered orders and their requested jump counts in memory. Together
  the keys, filters, access values and counts take up to 8 MiB, apart
  from reads still in progress. Matching page requests can share one
  read and sort. A separate counts request can use a completed order.
  Reuse requires the same library, profile, access rules, libraries seen,
  filters, sort, direction and local date. After a commit the server can
  still reuse the order if its own writer made every change since before
  the read and touched none of the tables the listing reads. For example,
  recording a session's last use can leave the order in place. A scan
  that adds titles in another library, a watch state change or a commit
  by another connection makes the next page read its keys again. So does
  any doubt about what changed. Other sorts always read their keys.
  A change to a title or its visibility takes effect on the next page.
  Even if the cursor's work moves or leaves, the cursor still names its
  former place in the order.
- **Locations**: one or more, each a connection's `Source` and a root in it
  ([sources.md](sources.md)). Locations on any backends mix (SRC-8). Each
  keeps when its last full walk began apart from when it was last
  scanned, since a scan may look only where things changed
  ([scanning.md](scanning.md#scanning-what-changed)).
- **Settings**: metadata language and country, which providers, whether
  to make seek previews and intro markers, import target for automation
  (a Radarr or Sonarr connection and a root folder in it, set by
  administrators: [automation.md](automation.md#the-api));
  `.strm` files on or off, and for them whether local addresses are
  allowed, whether players may fetch them directly, and whether background
  work reads them ([scanning.md](scanning.md#strm-files)).
- A work belongs to a library when one of its copies is in one of the
  library's locations, or automation wants it into that library, or
  (from phase 7) a request asks for it there (from phase 8, one waiting
  for approval too). So a movie
  with a 4K copy in "Movies 4K" and an HD copy in "Movies" is one work, in
  both libraries.
- Live TV isn't a library: it is one area per server
  ([live.md](live.md#channels-and-feeds)), and its recordings go into a
  `shows` or `movies` library.

## Works

### Kinds

| Kind | Parent | Notes |
|---|---|---|
| `movie` | – | |
| `show` | – | |
| `season` | `show` | Number 0 is specials, listed after the show's seasons and outside its run ([Next up](#next-up)) |
| `episode` | `season` | |
| `artist` | – | A music artist or group, not a person ([People](#people)) |
| `album` | `artist` | The album artist; tracks may credit others |
| `track` | `album` | Disc and track number |
| `book` | – | An audiobook; authors and narrators are credits; series as a collection |
| `podcast` | – | |
| `podcast_episode` | `podcast` | |
| `video_group` | `video_group` or – | A home video's group: an event, a year, a folder |
| `video` | `video_group` or – | A home video or other clip |
| `extra` | any | A trailer, featurette, deleted scene, behind the scenes, interview; its type says which. A work of its own, with its own metadata, artwork, progress and watched state, listed under its parent, as Pley's extras are |

The hierarchy is fixed per kind; a work's parent is always of the kind the
table says. `root` is the top of its tree (the show, artist, podcast), kept
on every work for listings.

Built for shows: a season is titled `Season N`, or `Specials` for 0,
until its provider names it; its episodes are listed by their number,
then those without one by date. A season isn't found by search (its
show and episodes are). A child takes its root's age (`min_age`), so an
age limit on a show hides its episodes too. An episode's ids are kept
under the kind `episode`.

### Fields

Every work has the common fields; kinds add their own:

| Field | Kinds | Meaning |
|---|---|---|
| `id`, `kind`, `parent`, `root` | all | |
| `title`, `sort_title`, `original_title` | all | In the library's language ([Metadata](#metadata)) |
| `summary`, `tagline` | all | |
| `date` | all | Release, first air, recording or shooting date |
| `year` | all | From `date`, or alone when only the year is known |
| `index` | `season`, `episode`, `track`, `podcast_episode` | Its number in its parent |
| `disc` | `track` | |
| `numbering` | `episode` | Its numbers in each order: aired, DVD, absolute ([Show orders](#show-orders)) |
| `runtime` | all that play | Expected, from metadata; a copy has its own |
| `content_rating`, `rating_country` | all | For age limits (ACC-1) |
| `genres`, `labels` | all | Labels are set by administrators, and seen only by them and an account's main profile; for limits, rules and collections ([accounts.md](accounts.md#limits)) |
| `studios`, `networks`, `countries`, `languages` | `movie`, `show` | |
| `audience_rating`, `audience_votes`, `critic_rating` | `movie`, `show`, `episode` | The provider's, 0 to 10, for sorting, rules, Top Rated, Jellyfin's `CommunityRating` and a page's outside score. One from no votes (TMDB's 0 for a title nobody has rated) isn't kept, and a refresh without a score keeps the one kept; the provider the audience rating is from is kept with it (`details.audience_provider`) |
| `status` | `show`, `podcast` | Continuing, ended, canceled |
| `extra_type` | `extra` | |
| `origin` | all | `provider` (matched online), `owners_own`, or `unidentified` |
| `added` | all | When the work first had a copy here (from a source server, when it reached this server); moved earlier by moving in from Plex |

Text that only shows and is never filtered or sorted on (long cast notes,
provider-specific fields) is kept in a `details` JSON value per work, so a
new field from a provider needs no migration.

### Show orders

TVDB and others number episodes in several orders. Each episode keeps its
numbers in every order the provider gives (`aired`, `dvd`, `absolute`), and
each show has the order it is shown and matched in (default `aired`), set by
an administrator on the show's page, which offers only the orders its
providers give (DVD and absolute come from TheTVDB). Watched marks,
progress and edits stay with their episodes when the order changes.
Seasons are made for the show's order. Anime and other shows where files
use absolute numbers match by `absolute` whatever the order shown.

Built: the `aired` and `absolute` numbers from TMDB, in
`episode_numbers` (an absolute number counts the episodes of seasons 1
on, specials aside); the order is `aired` for every show, set when it's
first matched. An episode a file numbers absolutely, or by its air date,
is placed by them once the show is matched. A show's page lists the
orders its provider gives (`aired` from TMDB; the absolute numbers worked
out from it place files and aren't offered). Not yet: DVD order (TMDB
gives it only through episode groups, TheTVDB directly), and an
administrator choosing the order.

## Files and copies

### Files

A file is a media file in a location, as a `Source` reported it:

| Field | Meaning |
|---|---|
| `id` | The catalog's id |
| `location`, `path` | Where: the location and the path in it ([sources.md](sources.md#the-traits)) |
| `source_file` | The source's own id where it has one (a source server's file id) |
| `size`, `modified`, `version` | As the source reports them |
| `fingerprint` | Size plus a checksum of its first and last 64 KiB (the OpenSubtitles hash); none for a `.strm` file |
| `probe` | The transcoder's probe result, whole, as JSON |
| `media` | What listings filter and sort on, from the probe: duration, container, video codec, width, height, HDR format, Dolby Vision profile, audio codecs, channels and languages, subtitle languages, bitrate |
| `sidecars` | NFOs, artwork and subtitles next to it |
| `address` | For a `.strm` file: the address it holds and its headers, kept as a secret, and whether it answers ranges (learned at the first play) ([scanning.md](scanning.md#strm-files)) |
| `change_seq` | For the change feed a source server offers ([federation.md](federation.md#the-change-feed)) |
| `missing_since` | Set when the source no longer has it; cleared if it returns |
| `drive_id` | The drive mounted inside its location it was last seen on, if any. A missing file that has one is held: never hidden or removed ([scanning.md](scanning.md#finding-changes)) |

### Copies

A copy is a playable version of a work:

| Field | Meaning |
|---|---|
| `id`, `work` | |
| `edition` | The owner's or the file's label: "Director's Cut", "Extended", "4K Remaster" |
| `origin` | `scanned`, `downloaded`, `recorded` |
| `parts` | The files it plays, in order, each with an optional start and end time |

Parts cover the cases one file per copy doesn't:

- **A movie on two files** (CD1, CD2): one copy, two parts.
- **An audiobook in one file per chapter**: one copy, many parts.
- **A double episode in one file**: two copies (one per episode), each a
  part of the same file, with start and end times where chapters say.
  With no chapters, both copies are the whole file: playing either plays
  it, and finishing it marks both episodes watched. Built: the first
  episode's copy holds the file, and each other's is its follower
  (`copies.part_of`), with the same parts, going when it goes. Such a
  double file goes by the copies the profile sees (in its libraries,
  their files not gone), everywhere it's listed: the second episode is
  in the first's row, or an item of its own when the profile also sees a
  separate file of it. A profile sees the file whole or not at all: it's
  hidden when its limits hide any one of its episodes ([Access](#access)).
  A row's numbers are those in it: a file of three whose second has a
  separate file is "E1, E3". So a season's list, a library, a collection, the
  Jellyfin-compatible API's searches, a smart rule, Next up, a show's
  play queue, search and its watch counts have the same episodes for one
  profile, whichever library is browsed (`catalog::OWN_FILE_SQL`,
  `catalog::FOLLOWS_SQL`). One with a separate file is listed, but
  [passed over](playback.md#the-queue) right after the double file plays.
- **An album as one file with a cue sheet**: one copy per track, each a
  part of that file with its times.

A copy's `media` and `duration` come from its parts. When its files change,
the copy is checked again; when all its files are gone, the copy goes, and
a copy missing one of its parts doesn't count as playing.

### Grouping files into copies

Which files are copies of one work, and their editions, follow the naming
people already use for Plex and Jellyfin:

- **Several files in a movie's folder**, or beside each other with the same
  title and year, are copies of that movie, unless they are parts
  (`CD1`, `part2`, `disc 1`) or extras (in an extras folder, or named
  `-trailer`, `-featurette`…), as Pley reads them. Case doesn't count, in any
  script: "KADIN" is "Kadın" as well as "Kadin", so a film named in capitals
  takes both, though those two, in small letters, are two films. "GROSSE" isn't
  "Große", whose capitals are written with another letter. Where a library has
  two works whose names differ only by case, from before this, they stay two: a
  file joins the one written as it is.
- **The edition** comes from, in order: the owner's label; an NFO's
  `<edition>`; Plex's `{edition-Director's Cut}`; Jellyfin's
  `Heat (1995) - Director's Cut.mkv` (the words after ` - ` when they
  aren't a resolution or source such as `1080p`, `4K`, `BluRay`). Without
  one, the copy has no edition. Labels are compared ignoring case,
  spaces and punctuation, so "Director's Cut" and "directors cut" are one
  edition, and with an accent and its letter as one character, so an
  edition a Mac names with "e" and its accent apart is one with the same
  edition written "é". Greek's `ς` and `σ` stay two letters here, unlike in
  files' names: the keys are stored with people's places, and two places
  can't become one without losing one. A
  copy a scan finds under another edition (its file renamed from
  Director's Cut to Final Cut) takes the places made in it along.
- **The same work elsewhere**: files matched to the same external id, in
  other folders, libraries, locations or source servers, are copies of one
  work. A file with no match of its own joins the work of a file with the
  same fingerprint and size ([scanning.md](scanning.md#identifying)). A
  fingerprint never overrides a match: two files matched to different works
  stay apart even when their fingerprints agree, and the pair is listed in
  [Duplicates](#duplicates) for the owner to decide.
- **By hand**: the owner can split a copy off into a work of its own, merge
  copies into one work, or set a copy's edition. These are overrides, kept
  whatever later scans find.
- Episodes work the same way: several files for one episode are copies of
  it, a 4K and a 1080p alike.

### Duplicates

Administrators see a **Duplicates** list (Settings → Libraries): works with
more than one copy of the same edition and resolution, largest first, with
each copy's location, size and quality. It only shows: deleting a file is
the owner's, done where the file is. Copies on source servers are listed
but marked, since they aren't the home server's to remove.
It also lists files with the same fingerprint and size matched to
different works, so the owner can merge them or leave them apart.

The server makes no copies of its own (no pre-converted "optimized
versions"): converting while playing covers what they're for, and they
would double the storage.

### Choosing among copies

Which copy plays is playback's decision
([playback.md](playback.md)): from the device, the network, where the copy
is (local first), its quality, and the person's last choice for that work.
The catalog keeps each person's chosen edition per work.

## Availability and wants

A work's state on this server comes from two places:

- **Copies**: a work is *available to a person* when it has a copy whose
  files are in reachable locations, in a library the person may see;
  *unavailable* when every such copy is in a location that is offline
  ([scanning.md](scanning.md#finding-changes)) or on a source that
  can't be reached. The catalog keeps, for each library and work, the
  number of copies whose locations are reachable, updated as copies and
  locations change. Listings combine it with the person's libraries in the
  query ([Access](#access)), so two people can see one work differently:
  with "Movies" offline, someone who sees "Movies 4K" still has the movie
  and someone who sees only "Movies" doesn't.
- **Wants**, owned by automation ([automation.md](automation.md#wants)):
  *wanted*, *recording*, *met*, *missed*, from phase 7 *searching*,
  *downloading* and *importing* as Radarr or Sonarr report them, *failed*
  with why when one refuses or loses it, and *upgrade wanted* if built-in
  downloads are taken on, each with its target
  library, who asked and why. The catalog stores them; automation
  changes them. In version 1 only Live TV's recording rules want works;
  from phase 7, people's requests and Radarr and Sonarr connections do
  too, and downloads would if taken on.
- **Titles that aren't here** (phase 7): what Search everywhere,
  Requests' rows, a person's other work and More like this show of titles the
  server has no copy of ([automation.md](automation.md#titles-that-arent-here))
  are kept as TMDB references, not works, so browsing doesn't fill the
  catalog. One opens as a page drawn from the reference, and My List can
  hold one. It becomes a work only when asked for, belonging to the
  library its request goes to, and goes as
  [When works go](#when-works-go) says (decided by the owner, #642).

A show or artist is available to a person when any of its children are;
listings say how many of the children the person may see are available
(12 of 24 episodes). Built for shows: a season's and a show's row for a
library count their episodes with a copy there and those reachable, and
were added when their newest episode was. For a profile, a show or a season
was added when the newest episode it sees in the libraries looked in was,
in every list and for apps alike (`Catalog::shows_arrived`); with none it
sees there, it has no date. When two episodes merge across seasons, both
seasons count their episodes again. A show's page counts each
season's episodes, those aired, those here in the libraries the profile
sees, those aired with no copy there (missing), those that play now
and those it has watched; a season's episodes are each here (a copy in
a library the profile sees), missing (aired, or without a date, with
none) or to air (after today), and a double episode's second is listed
in its first's row when the only copies of it the profile sees are that
file's ([Copies](#copies)). A season or
an episode the profile may not see (a label on it, its season or its
show, or on another episode in its file) is left out of all of it: the show's seasons and their counts,
its episodes, and, for a limited profile, a show's count of episodes
here and whether one plays, so its card, the available filter and the
library's counts agree with what it sees. A season the profile sees stays
in the list with zero counts even when all its episodes are hidden.

### When works go

A copy whose file a scan found gone, and which neither its location nor a
drive mounted inside it holds, counts as no copy from then on
([scanning.md](scanning.md#finding-changes)): its work is a work with no
copies here until the file is back or the copy is removed a day later, and
its 30 days start then. A download made of it stays on its device for that
day, and what was played of it offline still counts: it goes with the copy.

A work with no copies is kept while any of these holds: it is wanted; its
children are kept; someone has data for it (progress, a rating, a list, a
watch in history); it is a show's episode from metadata (so missing episodes
show); a request asks for it (from phase 7, and from phase 8 one waiting
for approval too; a declined or removed one doesn't). Otherwise it goes 30 days after the later of its
last copy and the last of these stopping (the owner can set 1 day to
never), so a file moved between disks or briefly offline doesn't lose its
edits, and a declined request's work doesn't stay for good.

## Identity and ids

- **Catalog ids**: UUIDv7 for every row a client or another server sees:
  works, copies, files, libraries, collections, people.
- **External ids**: each work keeps every provider id it has (`tmdb`,
  `tvdb`, `imdb`, `tvmaze`, `musicbrainz`, `isbn`, `asin`, `openlibrary`,
  `podcast_guid`, `itunes`), unique per provider and kind. Two works with the same external id are the
  same work: matching merges them. A refresh that finds another work
  holding one of the ids it brings merges only one still waiting for its
  match, and not placed by the owner, into the refreshed work; otherwise
  it leaves both, and the id stays the other's, for the owner to merge
  or keep apart.
- **Merging and splitting**: the owner can merge two works (a movie matched
  twice) and split a copy off into a work of its own. A split stays split
  through refreshes, kept by the copy's files.
- **What a split keeps**: a copy leaves its work for another when the owner
  chooses another match for it, when a scan finds its file renamed or its
  NFO naming another title, or when a move brings Plex's match for it. In
  the same write:
  - A work with no other copy, new or kept without one, keeps the labels
    the copy had where it was, after any of its own. Copies whose files are
    gone, new in the same scan or renamed away in it don't count.
  - A work with copies of its own keeps its labels as they are. So does the
    work the copy left, always.
  - An episode's labels go with it. In another show, a season or a show
    with no other copy also takes its old season's or show's. Within one
    show, only the episode's own go. An episode added to a file's name
    takes the labels of those the file had.
  - A work with no other copy keeps the date the copy's old work had, or the
    copy's own where that had others.
  - What people have of the work it left (what they watched, ratings, My
    List, collections, playlists) and its edits stay there.
  - A work still waiting for its match brings its labels and its date when
    it's matched to one already there, as merging does.
- **Across servers**: works match by external ids; `owners_own` works by
  their files' fingerprints ([federation.md](federation.md)).
- **Aliases**: other titles a work is known by (from providers, in other
  languages, and the owner's), for matching and search.

### Names alike

Names compared whatever their case are lowered with Turkish's dotted İ
and dotless ı both as an i: "DİĞER" is "Diğer", and "istanbul" finds
"İSTANBUL". Lowering alone makes İ an i with a dot above, two characters
a typed i doesn't match. Every name the server compares whatever its
case is folded so, and so are the keys it keeps for them (sort titles,
Live TV's search names: [live.md](live.md#channels-and-feeds)); the web
client's searches of names fold the same way. Files' titles are told apart more
strictly ([Grouping files into copies](#grouping-files-into-copies)). Queries that lower in the
database still lower ASCII only.

## Metadata

### Where values come from

Each field has a value and where it came from:

| Source | Wins over |
|---|---|
| `owner` | Everything: an edit made by hand, and a lock on the field |
| `local` | Sidecars next to the file: NFO, local artwork |
| `embedded` | Tags in the file: title, date, chapters, cover art |
| `provider` | A metadata provider |
| `generated` | Frame grabs, titles from file names |

A refresh rewrites only fields whose current value came from a source it
outranks or equals. The owner can lock a field without changing it, and
unlock one to take the providers' value again.

An edit keeps the value it replaced, with where that came from and when
the edit was made, so the field can go back to it; a refresh brings that
kept value up to date while the edit stays shown. A title edited also
sorts by it, unless the sort title was edited too; a sort title edited is
shown as typed and sorts in lower case, as those made from titles do; a
release date edited sets the year. A show's is when it first aired: its
page shows it, or the first episode's [the profile sees](#access) while it
has none.

### Languages

- Each library has a metadata language and country; works are fetched in
  them. Each either follows the server's (Settings → Server), taking the
  new one when it changes, or is set for the library and stays. A library
  added without its own follows the server's; one set, even to what the
  server has, stays set until it's made to follow again.
- When a library's language or country changes, its own or the server's
  it follows, its works are fetched again in the new one, in the
  background: those waiting for a match, and those matched already as a
  refresh (Upkeep, going on from where it stopped). A work also in a
  library of another language or country keeps the text it has. With no
  TMDB connection, the refresh waits until one is added, changed or
  opens (the server starting, or the health check opening one that
  couldn't), and runs then, going on from where it stopped; a week at
  most, as a backstop.
- Text in other languages (titles, summaries, taglines) is fetched when a
  person whose language differs opens the work, kept per language, and
  shown to them; listings use the library's language until a person's has
  been fetched, then theirs.
- `owners_own` works are in the language the owner wrote them.

### Content ratings

A work takes one age rating, the same way from a provider's match and a
local file's: the library's country's, else the United States', else an
NFO's bare one (in the owner's own system, read as the server's
country's), else the rating with the oldest known age for the work's
kind, breaking ties by country code. A rating is taken over one saying there's none ("NR"), taken
only when there's nothing else; a blank one counts as none. It's kept with
the country it came from (`rating_country`), never the library's in its
place, so it's read by its own country's table
([accounts.md](accounts.md#age-limits)): a show in a Canadian library
that TMDB rates only in the US is TV-14 read as American. Every country's
rating a provider gives is kept beside it (`details.content_ratings`),
for profiles that use another system.

- A refresh takes the rating the rule picks over one from the same
  country or one the rule prefers less, never over one it prefers more: a
  show rated in the library's country stays so if the provider stops
  rating it there. Between two other countries it takes the pick, even one
  for a lower age: the old rating was lowered or isn't given any more. A rating always replaces "NR", and "NR" never replaces
  a rating. A rating kept without a country
  counts as the library's country's. A rematch takes what the rule picks.
- A rating the owner types has no country, so it's read as the server's
  country's ([accounts.md](accounts.md#age-limits)), unless it's the
  rating the work has; one a move from Plex brings with its country
  (`gb/15`) is read as that country's. The provider's rating it replaced
  is kept with its country, by the same rule, and taken back with it.
- A rating the owner set or cleared, or a local file gave, outranks the
  provider's ([Where values come from](#where-values-come-from)), and a
  work whose refresh is locked keeps its own.

### Refreshing

Works are refreshed from providers on a schedule that slows with age
(daily for a show airing now, monthly for an old movie), when a person asks,
and when a match changes. A refresh never removes a value the provider no
longer has if the value came from elsewhere.

A show counts as fetched only once its seasons are, and is fetched again
when a scan adds episodes to it. A work a provider found nothing for is
looked up again on a wait that grows from a day to a month, from when it
was last asked (`match_attempts`); a provider's error isn't "found
nothing" ([scanning.md](scanning.md#needs-a-match)).

A work's original language (`details.original_language`, for "The
original language" audio and which tracks are the original where a file
marks none, [playback.md](playback.md#audio), and a page's facts) is
written with its other details, and left out when the provider
has none. For a page in a Bokmål library the server gives Norwegian
(`no`) as Bokmål (`nb`), so it isn't listed as a different language.

### Where to watch

From phase 1e, a movie or show's page can say where else it streams in
the person's country: on which services by subscription, free with ads,
or to rent or buy. It helps most for a work with no copy here (in My List,
wanted, watched before its file went), and shows for every work unless
the administrator turns it off.

- **From TMDB**, with the work's other metadata: its watch providers per
  country, which TMDB takes from JustWatch. The server asks for the
  server's country, and a person's country where their profile sets one.
  Nothing about the person goes with the request.
- **Kept** with the work's metadata and refreshed on its schedule
  ([Refreshing](#refreshing)), at most weekly; it's never a source of
  matches, availability or wants.
- **Shown** as the services' logos, grouped (stream, free, rent, buy),
  with JustWatch named as the source, as TMDB's terms ask, and a link to
  TMDB's page for the work, which links on to the services. The server
  makes no links of its own into services, and takes nothing for any.
- **Off** for the whole server in Settings → Libraries, or per profile.

## Artwork

- Pictures are stored once in the blob store by SHA-256, as in Pley; the
  catalog refers to them by hash. Reading and checking a blob takes one
  of the same two hashing slots as profile pictures and channel logos.
- **Served one way**, by `/api/v1` and the Jellyfin-compatible API alike:
  asked for by the hash or tag it has now, a picture is kept a year
  (`private, max-age=31536000, immutable`); otherwise it's `private,
  no-cache`, checked each time by its `ETag`; and it carries
  `Content-Security-Policy: default-src 'none'; sandbox`, so opened by
  itself it runs nothing. One gone from the blob store, or damaged there
  (its bytes aren't its hash, or aren't a picture), is answered `404` and
  fetched again: the pictures that name it are fetched anew, and those
  beside files read again by a scan of their locations (their walks made
  due, should the scan not be queued at once). One whose bytes aren't its
  hash is removed from the store, so a composed cover made of it is made again when it's
  next asked for. Damage is noticed when the picture is next read, not
  while copies made of it before are served
  ([jellyfin.md](jellyfin.md#pictures)): they're still right. Each such blob is reported
  once until it's stored again; a report that fails (the database busy)
  is tried again a minute later, not at each request.
- **Removed only when nothing names it**: nothing drops a picture as it
  stops using it (a poster replaced, a photo of someone no longer in a
  library, a composed cover forgotten, a picture added to choose from and
  never chosen). The server looks at the whole blob store once a day and
  notes what nothing names (`pictures_waiting`). A picture goes once every
  look for 7 days has found the same, and the catalog, asked again just
  before it goes (many go a few hundred at a time), agrees. A look cut short, or one that couldn't read something,
  removes nothing. Only a damaged picture goes at once (above).
  - **One stored or chosen just now stays**, for 10 minutes: what stored it
    is about to name it, and removing it would leave that picture gone. The
    file's modified time records when it was stored (stored again, once 5
    minutes have passed, so it isn't written to each time), so a restart
    keeps this: by that time, one modified in the last 15 minutes stays,
    as does one modified less than a day ahead of now (the clock set back
    since).
  - **What counts as naming one**: a work's pictures and the posters
    offered for it, a person's photo, a channel's logo, a poster of a
    title that isn't here, a composed cover and the posters it was made
    from, a collection's or box set's posters, backdrops and icon (chosen,
    TMDB's and Plex's, and an earlier choice kept beside them), a
    playlist's poster, the pictures a scan found beside files, and what a
    move brought. Where one of these holds more than a hash, any hash found
    in its text counts, whether or not it can be read. One place in the
    code answers this, and a test fails for a column that names pictures and
    isn't in it.
  - **A picture an administrator added** and hasn't chosen is kept for 7
    days from when it was last added or picked, though it holds the same
    bytes as a picture that has waited since before.
- Each work has pictures by kind: `poster`, `backdrop`, `logo`, `thumb`
  (an episode's still), `banner`, `disc`, `square` (album and podcast
  covers), each with its source and language.
- One of each kind is chosen: the owner's choice, else local artwork, else
  embedded, else the provider's best in the library's language, else a
  generated frame grab. A logo, whose words matter, is the provider's
  best in the library's language, else the work's original language,
  else any ([scanning.md](scanning.md#fetching)); a `logo` or
  `clearlogo` beside the files wins over it, as local artwork does.
- **A logo's tone**, `light` or `dark`, is read once from its pixels
  when it's kept: the average relative luminance of what shows, each
  pixel weighted by its alpha, light from 3:1 contrast against
  `night` (0.134) up, as it sits on `night` in every theme. A provider's
  is read as it's fetched; the others (beside the files, an owner's) by the next artwork run, from their
  copies in `blobs/`, never fetched again for it (one whose copy is gone is
  reported missing, and fetched or read again); one at a time, on the
  processor pool pictures are made on. One that can't be read
  (too large: 8 million pixels, 8192 a side at most; not a picture; or
  nothing shows) is dark. Clients are given the chosen logo's tone, and
  over dark art show the title as text in place of a dark one.
- **Light before dark, within a tier.** A provider's logos are ranked by
  their tier (the library's language, the original, any), then the light
  ahead of the dark, then in the provider's order; a tier is never given
  up for tone. A logo's tone is only known once it's fetched, so the
  first three of a tier are tried in turn: the best is fetched, and when
  it's dark, or won't come by trying again soon (not there, or not a
  picture), the next of the three becomes the best, is
  fetched, and takes over if it's light (the dark one shown meanwhile, as
  any best takes over). When all three are dark, the provider's first is
  the best again; those past the third aren't fetched to find out, and
  one fetched for the owner to see isn't chosen for being light. Pages
  showing a work are told when a tone read changes its logo, and when a
  logo that won't come makes way for one already here. The owner's choice and
  a logo beside the files win whatever their tone.
- **No logo, by choice.** An owner may choose to show no logo (Choose
  artwork's **No logo**): the title shows as text, and no logo is
  fetched, nor chosen by a refresh or local artwork, until the choice
  is cleared.
- When the provider's best changes (a refresh finds
  it ordering its pictures anew), the new best is fetched first and takes
  over once it's here, so a picture shown is never swapped for one that
  may not come. When the provider no longer lists any picture of a kind
  (asked in a language it has none in, say), the one shown stays, rather
  than leave the work with nothing; when it lists the kind again, its best
  takes over as above, and another match replaces it at once. A provider's
  picture of any kind that won't come by trying again soon (not there,
  or not a picture) makes way for the next in the provider's order,
  fetched in its place; once its week's wait is over, a refresh makes it
  the best again, and it's tried as any best is.
- What's seen first is fetched first: posters of works at the top of
  their tree (a movie's, a show's, an artist's or podcast's cover) and
  of box sets, then their other pictures (backdrops and logos, a box
  set's backdrop with them), then posters of what holds others (seasons,
  albums, groups), then their other pictures, then the rest (episodes'
  stills, extras), each in the order recorded; people's photos come
  after ([People](#people)). Ahead of the rest of the first, a run fetches
  the posters Home and library pages show first: in each library, the 48
  latest to arrive (Home's Recently Added) and the first 48 by title (a
  library's grid), read only while a first-tier poster waits. The list is read from the top whenever what
  was read runs out, so a show's poster recorded during a long run comes
  ahead of the stills it has left. One that fails in a run waits for a
  later run.
- A poster or an episode's still is made at a card's widths (240 and 480
  pixels, the web client's cards at 1x and 2x) as it's fetched, or read
  beside a file by a scan, beside the run, one at a time and in a resize's turn as a request's
  ([api.md](api.md#media-addresses)): a grid's first screen is served
  those from the cache, not the whole picture, and not after waiting for
  them to be made. When both widths are missing, one turn can make
  both from the same decoded picture. The first copy goes to the cache
  as soon as it's made. If the second would take a request's last free
  turn or put the resize over its [memory limit](jellyfin.md#pictures),
  it takes a separate turn. No decoded picture waits between turns.
  When more than 256 wait, or the cache of made pictures
  is nearly full (past 95%, above the 90% it's cleaned down to), those
  fetched after are made when first asked for, so copies made ahead never
  set off its cleaning themselves. After the server starts, the first waits for the
  cache to be counted (cleaning it, or waiting for a request's cleaning).
- When a requested copy is missing and the server knows the picture's size,
  it reads at most one original ahead per resize turn. A request canceled
  while waiting to read skips that work. A resize that already has its turn
  finishes and fills the cache. Requests for cached copies skip both waits.
  The limit on reading ahead doesn't cover pictures already read to find
  their dimensions.
- Fetching starts as works are matched, not after: each batch of works
  matched queues it, so posters come while the rest of a new library is
  still being matched, and a run fetching people's photos goes back to
  works' pictures when more are waiting, fetching those first.
  Box sets keep the provider's alternatives too. A lasting failure moves
  the picture behind the other candidates of its kind. A passing failure
  leaves their order alone.
  Pictures are fetched continuously, sixteen at once and up to 40 a second
  (the picture server is a content delivery network), each started as
  another ends. A server that asks to slow down (429 or 503) is waited
  for, as any budget does ([integrations.md](integrations.md#budgets)):
  the picture it refused is tried again later, and the rest wait for the
  next run.
  Fetching isn't queued while it waits out an outage or a failure; it
  fetches what was matched meanwhile when the wait is over.
- Pages showing works are told of their new pictures as they come: the
  first within a second, then at most every two seconds while a run goes on, and
  the rest at its end, so a grid fills in during a long first run rather
  than all at once when it ends. Each time is one `works_changed` naming
  every library the works are in, and pages showing works in no library
  refresh too ([api.md](api.md#events)).
- A picture that can't be fetched is tried again later, waiting longer
  each time, up to a day; one that won't come by trying soon (not there,
  or not a picture) waits a week. A refresh tries the first kind again at
  once and leaves the second to its week, as the provider's answer for it
  hasn't changed.
- A picture server that fails 48 times in a row in a run (three times as
  many as are fetched at once) is taken as down for half an hour: its
  pictures are passed over, by that run and those after it, not each
  tried and put off, while other servers' are still fetched; people's photos as well as works' pictures. Those passed over
  are counted as skipped. A run that found every server it needed down
  waits until the first of them is due to be tried again (at least a
  minute, and a minute when none is still down), rather than end at a cap and start again every few minutes. A
  run queued again while one is under way (by matching) starts as that one
  ends, but passes over the servers still down: no outage's wait is cut
  short.
- Generated pictures (frame grabs, seek previews, chapter pictures) are
  named by the file's fingerprint together with its probe's duration and
  stream layout, not stored per work, so they follow a file that moves. A
  file whose probe changes (a download finished in place, after its first
  and last pieces came early) gets new ones.

## People

- A **person** is someone credited: actors, directors, writers, producers,
  composers, authors, narrators, hosts. With external ids, a photo, a
  biography, dates, in the blob store and the library's language as works
  are.
- A **credit** links a person to a work: role (`cast`, `director`,
  `writer`, `author`, `narrator`, `host`, `composer`, …), character for
  cast, and order, with where it came from. A refresh replaces the
  provider's credits whole, and leaves others. A movie's NFO cast
  takes precedence over provider cast, leaving crew and the owner's
  credits in place. Once the NFO stops supplying cast, the next
  provider refresh can supply it again.
- An actor from an NFO shares a person with other local credits under
  the exact same name. A name alone never links that person to a
  provider record or imports a photo.
- A credit TMDB lists without its person's id is left out; the rest of the
  title's details are kept. TMDB's other lists are read the same way: a film
  or show without its id is left out of a search or a box set, and a list
  given as `null` is empty. Not so a show's seasons and episodes: where one
  can't be read, or the list is `null`, the refresh fails, since episodes
  TMDB doesn't list can go.
- People are matched by their provider's id, so the same person credited
  in two works is one person. Their photo is fetched into the blob store
  after works' pictures, with the same tries; their biography, dates and
  birthplace when their page is first opened, in the library's language.
- A person's page lists only their works the profile can see; a person
  with none there is not found. With requests on, a profile that sees
  titles that aren't here also gets their other work, after what's here
  and marked as not here, to request
  ([automation.md](automation.md#titles-that-arent-here)).
- A music **artist** is a work, not a person, since it holds albums and is
  browsed like a show, and groups and bands fit it. An artist that is also
  a credited person (a singer who acts) can be linked to that person, by
  matching external ids (MusicBrainz and Wikidata) or by the owner; the
  artist's page and the person's then link to each other.

## People's data

Kept per profile, on works, never on copies or files:

| Data | Meaning |
|---|---|
| Progress | Position in milliseconds, the copy and edition it was in, when; one per edition (copies with no edition share one); for audiobooks and podcasts, the position in the whole work across its parts |
| Watched | Watched or not, times watched, last watched |
| History | One row per play: the work, copy, device, when, how long, how it played |
| Rating | The person's own, stored as 1 to 10 for every kind; shown as five stars, half stars allowed (a half star is one point), for every kind. The API and imports use 1 to 10 |
| My List | Works saved to watch, in the order added: works at the top of their tree (a movie, a show, an artist, a book), never a season, an episode or an extra. Listed the latest added first. A work's card, page and search result say whether it can be listed (`listable`), so a client never guesses from its kind. From phase 7 it can also hold a title that isn't here, kept apart from its works until the title is here ([automation.md](automation.md#titles-that-arent-here)) |
| Edition | The edition last chosen, per work |
| Tracks | Audio and subtitle choices, per show or per work |
| Hidden | Works or shows hidden from Continue Watching |
| Favorite channels | Live TV channels starred, for the guide and Live TV now ([live.md](live.md#the-lineup)) |
| Channels watched | Live TV channels the profile watched, when and for how long, for Recently watched and Live TV now ([live.md](live.md#group-order)) |
| Library order | The profile's own order of the libraries it sees, or none to follow the shared order |
| Libraries hidden | Libraries left out of the profile's Home and navigation, still open to it |
| Following | Shows followed by hand, or unfollowed, over the automatic rule ([automation.md](automation.md#following)) |
| Calendar feed | The key of the profile's iCalendar address, if it has one ([automation.md](automation.md#the-calendar)) |

- **Library order and hiding**: administrators set the shared order of
  libraries; a profile can reorder the ones it sees for itself, and go
  back to the shared order. A library it can't see is never in its list,
  and one added later goes last until it reorders again. A hidden library
  leaves its Home (its Continue Watching and its rows) and its navigation,
  but stays reachable from search, links and Settings, and its works
  still show in search; it changes what's shown, never access. Home's
  rows of a library (its Recently Added) follow the profile's order of the
  libraries; administrators' pinned rows keep the order they chose
  ([Home and rows](#home-and-rows)). Hiding and showing a library keeps
  the order the profile follows, its own or the shared one. Built so far:
  the profile's order and hiding (`GET`/`PUT /api/v1/profiles/{id}/libraries`,
  read by the profile and its account's main profile, with `own_order`;
  `PUT /api/v1/profiles/{id}/libraries/hidden` to hide alone; an order of
  `null` goes back to the shared one; `hidden` in the libraries list), Home
  leaving hidden libraries out and following the profile's order, and the
  shared order read on its own (`GET /api/v1/libraries/order`,
  administrators', whatever their own order; `PUT` sets it).
- **Resuming by edition**: a work keeps a resume point for each edition
  watched, since 1:30:00 into an extended cut isn't the same scene as in
  the theatrical one. Continue Watching resumes the edition last watched;
  choosing another edition resumes where that one was left, or starts it.
  Watched state is the work's, whichever edition finished it.
  A saved position works without a duration. Prefer the duration recorded
  at playback. If missing, use a positive duration from the saved copy
  only while it still belongs to the same work and edition.
- **Resuming on another copy** of the same edition: when the copies'
  durations differ by less than 2 %, the same position; otherwise the same
  share of the duration, taken back by up to 10 seconds.
- **Watched** is set at 90 % of the duration, or past the credits marker
  where there is one, once for each viewing. Gone back to before that in the same
  viewing and stopped there, it keeps the place to resume; at the end again,
  that place goes, in whichever edition, and one kept elsewhere since stays.
  A viewing goes on when its session is replaced (another quality, track or
  version, a try after a failure, a cast) or the device plays the title again
  from part way, while the session is remembered
  ([playback.md](playback.md#sessions)). Played from its start again, or
  from part way once it had stopped at its end, it's another viewing, and so
  is one on another device it wasn't moved to. Marked unwatched by hand and
  gone back in, a viewing counts at its end again.
- **Marking by hand** isn't a play, so history is untouched. Marking
  watched counts one more time watched, now; a work already watched
  counts no more, but a rewatch in progress is held. Marking unwatched makes it not seen: never watched,
  times watched back to none. A work marked watched part way through
  keeps its place, held: its resume points from before the mark aren't
  offered and leave Continue Watching, and marking it unwatched brings
  them back. A play after the mark is a rewatch,
  resumed as usual: the work
  stays watched, its date and times unchanged until the rewatch is
  finished. A play
  that names no start begins at the start, not at a held place. Undo
  puts the mark back exactly as it was, times and when included, and is
  refused once the mark has changed since (another mark, a play that
  finished it), even back to what it was, so it never takes back what
  happened after: the profile's state on the work counts its mark's
  changes, and Undo carries the count. A file gone since
  doesn't refuse it, for the day its record is
  [kept](#when-works-go), to a profile that saw it; a title the profile
  can't see is refused, gone or not. A date Undo puts back that's
  ahead of the clock (a clock put back since the mark, by up to 24
  hours; further is refused) is put back as now, so a play meanwhile is
  a rewatch, never a place held by a date still to come; the places it
  held that are dated after now are dated now, so they stay held. At
  start, a watched date up to 24 hours ahead of the clock however it was
  written (a mark or a play before the clock was put back) is put back to
  just before now, the places it held with it, and the places played
  after it to now, so they're still after it; one further ahead is left,
  and logged, as the clock is more likely wrong. The
  [Jellyfin-compatible API](jellyfin.md#watch-state) clears every
  edition's position on a played or unplayed mark. Its direct item
  writes keep the exact count, date and position beside the native
  values until another mark or playback changes them. Native history
  uses whole milliseconds, dates between 1970 and now and counts
  between zero and a million. The web client sees an integer
  rating from 1 to 10, with the exact app rating kept until changed.
- A show's progress is its episodes'; Continue Watching and Next Up come
  from them, and its watch state by one rule ([below](#a-shows-watch-state)).
- Removing a profile removes its data; it is never shared with a source
  server ([federation.md](federation.md)).

### A show's watch state

One rule says where a person is with a show, for everything that reads
it: the Watch status filter, the watched counts and the Played badge, the
times watched, last watched and watched sorts, smart rules' watch state,
times watched and last watched, and the Jellyfin-compatible API's
`IsPlayed`, `UnplayedItemCount` and `PlayCount`, `DatePlayed` and
`IsPlayed` sorts.

- **What counts**: the show's episodes the person sees aired (by today
  in the server's time zone, or with no date) with a copy in a library
  they see, that their limits let them see. In every library they see,
  whichever is being browsed, each episode once: browsing "TV 4K" sorts
  and filters a show by the same counts its badge shows, and a smart
  collection holds the same shows in its rows on Home and its library's
  home as on its own page, even when Home hides one of the show's
  libraries. Episodes not yet aired, with no copy, or hidden from the
  person never count, for the filter's "started" too.
- **Its run**: the counted episodes of its own seasons, or its specials
  when none of its own are counted (a show with only specials here is
  watched by them).
- **Watched**: every episode of the run with a file of its own, among
  those the person sees, watched (a double episode's second is in its
  first's file), and at least one.
  **Started**: not watched, and one of those watched, or a place kept in
  an episode of the run. **Not started**: neither.
- **Times watched**: the run's files' times watched, added up. **Last
  watched**: the latest an episode of the run was watched or had its
  place kept. A movie or an episode has its own.
- **Kept** per profile and show (`show_watch`), with the access it was
  worked out for, so browsing a large library by what's watched doesn't
  count every episode. A reader uses a kept state with the same rules
  and the same access to the libraries that hold that show, so Home
  hiding other libraries can use it too. It
  lasts only until an episode with a copy here airs (its first air
  date after the day it was worked out is kept with it); otherwise, or
  with none kept, the query works the show out as it reads. Triggers
  remove a show's kept state when anything it's worked out from changes:
  a play, a place kept or a mark, history brought in, an episode's copies
  added or gone in any library (a library removed too), a file of a
  double file's episode gone or back (`availability_of`, as no trigger
  sees that), an episode
  added, dated, rated, labeled, moved to another show or gone, a season
  renumbered, a profile removed. So a kept state, when read, is always
  what would be worked out. The `background.watch_states` upkeep job keeps
  them again for each profile, as its limits let it see: shows with none
  kept every 5 minutes, and every show once a day, which finds every kept
  state right unless a change was missed (it's logged, and put right).
  Both are checks: a run that changed nothing isn't kept as a run, and
  one that did is in Activity → Tasks' History as "Counting what's been
  watched". A daily pass that's stopped goes on, next time, after the
  last show it finished. The daily check compares saved states by
  profile and show for just the current batch, before and after counting.
  Each write covers at most 200 shows and
  about 5,000 episodes. A longer show gets a write of its own. Reads
  use the saved counts where they still apply, including a count of
  zero, and count the remaining shows in the same query without
  waiting for upkeep. One pass counts both the numbered episodes and
  all episodes, using the latter for the run only when no numbered
  episode counts. The library filter collects matching show IDs once.
  For Not started it excludes the other two states so shows with no
  counted episodes still appear.
- Built: `catalog::watch_state` (the rule's query, `WATCH_SQL`, which
  every query that reads it has, a test holding them alike), the job, and
  a test that runs a long random sequence of these changes and checks
  every kept state, and the counts, filters and sorts read by it,
  against the one worked out from nothing kept (`BOSH_WATCH_STEPS` runs
  it longer).

### No spoilers

Under consideration ([PLAN.md](../PLAN.md#under-consideration)); the design
is in [considered/no-spoilers.md](considered/no-spoilers.md). It hides
unseen episodes' thumbnails and summaries, and for reality shows their
titles and cast, after the furthest episode a profile has watched or
kept a place in, in the show's order. A change to watched marks, kept
places, show orders, Next up or Continue Watching is checked against it.

## Collections and playlists

- **Collections**: works grouped by the owner (manual) or by a rule
  (smart: genre, label, year, rating, credit, any field listings filter
  on), shown in a library as one list, A to Z or newest or last changed
  first, found by name; pinned to a row to highlight one. A collection is what people made: by hand, by a rule, brought
  from Plex, or kept by a tool through the Plex- or Jellyfin-compatible
  API. Book series are collections the server makes, with their source.
  TMDB's film series aren't collections: they're [box sets](#box-sets).
- **Playlists**: ordered lists of works a person makes, mostly music; may
  hold works of several kinds; can be smart.
- Both refer to works, so they keep working when copies change.
- **Who makes them**: administrators make, edit, order, delete and put
  on rows a library's collections (`manage`, as a Plex or Jellyfin tool
  does); every profile makes, orders and deletes its own playlists,
  smart ones included (`lists`). Nobody else edits a collection, and
  nobody sees another profile's playlists.
- **What a profile sees of one**: a collection is its library's, so a
  profile sees it only where it sees that library, holding only the
  works its limits let through. One left with nothing for the profile
  isn't listed for it (in the Collections tab, search, a work's page, a
  row), and its address answers as one that doesn't exist, as a hidden
  work's does. A smart collection whose viewer conditions leave a
  profile nothing (Top Unwatched, all watched) is listed and says so: it
  isn't hidden by a limit. One the profile's limits empty is hidden
  still: with its viewer conditions all taken as met, it finds nothing
  the profile may see. Administrators see every one, empty ones too, as
  they manage them; everyone else is shown neither, listed nor opened by
  its id. The rule is the same in Bosh's own API and web client and in the
  Jellyfin-compatible API ([jellyfin.md](jellyfin.md#collections-playlists-and-editing)).
- **Opening and paging**. The server counts the works visible to the profile
  when it reads a page, even past the end. That total also tells it whether
  to show the collection. Opening one already reads its works in order for
  the cover and running time. The server can reuse the first 1,024 places
  of one such list (up to 512 KiB of sort text) for the same collection,
  profile, limits, day and time zone until the next database commit.
  Another sort, a place it no longer has or a page beyond those places
  uses the usual [paging rules](api.md#listings). Cards are read afresh.
- **How one is made** (its rule, its source: a tool, a move from Plex) is shown to administrators only; others read a collection's
  name, summary and works, and, for a rule about the person looking,
  that it's made for whoever is looking.
- **Kept by a tool**: a collection made through the Jellyfin-compatible
  API remembers the token that made it and the token's name; it stays
  editable, and the editor says the tool puts it back at its next run.
  One a move from Plex brought that a tool kept there is kept by a tool
  not yet named, until a tool's token first changes it and takes it over.
- **Box sets** aren't collections ([Box sets](#box-sets)): no work's
  collections, the Collections tab or a row lists one.
- **No categories**: a library's collections aren't grouped (Highlights
  and groups of the administrators' own were tried). With box sets a thing
  of their own, what's left is what people made, and a shelf per group
  isn't worth what it costs; a pin to a row is how one is highlighted.
- Built: the tables (`collections`,
  `collection_works`, `playlists`, `playlist_entries`),
  in backups as every table is; a removed profile's playlists go with
  it. Routes: `/api/v1/libraries/{id}/collections` (`sort`: `title`, the
  default, `added` or `updated`; `q`: what a name has in it, case aside,
  or words that each start one of its own, in any order and accents aside
  too, as search reads [a title](#search)),
  `/api/v1/collections/{id}` (and `/works`, `/works/{work}`,
  `/works/{work}/position`: a move in one listed in another order, by
  title say, is from the order it's listed in, which becomes its own
  order then, not before), `/api/v1/works/{id}/collections`,
  `/api/v1/playlists` (and `/{id}`, `/{id}/entries`,
  `/{id}/entries/{entry}`, `/{id}/entries/{entry}/position`),
  `/api/v1/works/{id}/playlists`, and
  `POST /api/v1/playback/{session}/queue/playlist`, which saves Up next
  as a playlist ("Up next, Friday") and leaves the queue as it is. A
  whole show in a playlist is one entry, playing on from the profile's
  next episode. Playing a collection or a playlist, or queueing one,
  takes its id as the queue's source.

### How long a list runs

The top of a collection's, a playlist's and a box set's page says how long
what it holds runs, in whole minutes, and so does each row of the Playlists
page:

- **Only what the profile sees** in the list counts, as its count does, so
  the length tells nothing of the rest.
- **Each title** counts for its longest copy, among those the profile sees
  where the list looks: its library for a collection, the libraries its
  rule names for a smart playlist, every one the profile sees for any other
  playlist and a box set. That's the length a list sorted by run time goes
  by. Without a copy's length it's the runtime the metadata gives, and a
  title with neither is left out.
- **A show** counts for nothing: how much of it plays depends on who's
  watching. An episode counts as any title does, and two episodes in one
  file count once, as they're one file, wherever in the list they are.
- **A title in a playlist twice** counts twice, as it does in its count.
- **A smart one** is as long as what its rule finds now. A long list is
  added up whole: there's no size past which it says nothing.
- With nothing to add up, nothing is said.

It's worked out when the lists are asked for, never kept. For a profile's
playlists, the server reads the manual entries together and evaluates each
smart rule. It reads each title's length once per set of libraries and
shares posters across the lists. Each list still chooses its first four
distinct visible works in its own order, even when some have no poster.
The listings of collections don't say how long they run.

### A collection's cover

What a collection or a playlist shows as its picture, the same in the web
client and through the Jellyfin-compatible API (the look is DESIGN.md's,
"A collection's cover"). Built for collections, box sets and playlists.
Jellyfin apps get a playlist's square 2×2 composed by the server; the web
client still draws the same one itself, from the posters its listing gives.

- **Chosen first**: a collection's chosen poster (uploaded, fetched from a
  link, picked from its works', or brought from Plex) is its picture.
  Otherwise the server **composes** one from the posters of its cover works
  ([Its works](#a-collections-cover), below) as the profile sees them; one the profile sees no work of has
  **no picture** ([below](#a-collections-cover)). A playlist has no chosen
  poster: the posters of its first four works (each once; an
  episode's is its show's, so four episodes of one show give the same
  poster four times, as in the web client) make a square 2×2. With fewer than four, the first fills the
  square alone, cropped to its middle. An empty one has none.
- **Composed once, shared**: the composed picture is one JPEG (2:3 at
  960×1440 for a collection, 1440 square for a playlist, 1280×720 for
  [a library](#a-librarys-cover)), stored in the
  blob store by its SHA-256 like any picture, and recorded under a key:
  the layout's version, for its shape, and the hashes of the posters it was
  made from, in order. Asked again with the same key, it's served, not made again, so
  profiles left the same first works (a collection made for whoever is
  looking, say) share one picture, and it's remade only when one of those
  posters or the layout changes. Each key records when a listing last
  named it or a request was served it, to the day; once a day, before the
  look at the blob store, keys neither has touched for 30 days are
  forgotten, and their pictures leave the store as any picture nothing
  names ([Artwork](#artwork)).
- **Derived, so not backed up**: a composed cover is made from what the
  server has, like a resized copy, so it isn't kept. Its key records live
  in their own table (`composed_covers`: key, shape, the posters' hashes,
  the blob once made, and when it was last named), never among a
  work's or a collection's chosen pictures. Backups add only the pictures
  the catalog lists as uploads (`uploaded_pictures`, an allow list), so a
  blob that only that table names is never added, and the backup empties
  the table in its copy of the database, as it overwrites sessions. After
  a restore, or when a key's blob is missing from the blob store (deleted,
  or a damaged disk), the cover counts as not made: the next request
  makes it again, as a missing resized copy is made again when asked
  for. A collection's chosen poster and backdrop
  (uploaded, fetched from a link, or brought from Plex) are uploads, and
  so in every backup; one picked from a work's pictures is that work's
  picture, fetched again as the work's are. One of its own found gone
  from the blob store has nowhere to be fetched from again: the choice
  goes, and the automatic one shows.
- **Safe to clear**: emptying `composed_covers` and removing the blobs
  nothing else names loses nothing: every cover is made again when next
  asked for. A blob that's also another picture (the same bytes) stays,
  as only what nothing names is removed. A "clear
  the cache" action (none in the interface yet), a layout version bump
  and a restore all rely on this.
- **Served as any picture**: at the collection's poster address, by hash
  ([api.md](api.md#media-addresses)), at the widths pictures
  come in. A collection's `poster` in the API is it.
- **Made on the processor pool, when first asked for**: a listing
  records each composed cover's key and posters; the first request for
  its picture makes it on the processor pool, at most two at once beside
  resizes, and waits for it (tens of milliseconds), so no stand-in is
  ever served. However many ask for one at once, it's made once and each
  is given it. Once begun it's finished and kept, though every request for
  it goes away; it isn't begun if they all go before its turn comes. Made
  with the crates resizing already uses (`image` to decode, place and
  encode; `fast_image_resize` to scale, as `metadata::resize` does), from a
  copy of each poster at least as wide as its place: with four works, a collection's cells are 479 pixels wide,
  so its posters' 480-pixel card copies serve as they are (four small
  decodes); the wider places, the third work across the foot (960), two
  works' full-height strips (cut from 960-wide), a lone work (730) and a
  playlist's quarters (719, with the same 2-pixel line of `night` between
  them), come from the poster as stored. One poster is decoded
  at a time, and one that would take more than 192 MiB with its copies isn't:
  that cover isn't made. A few decodes,
  scaled copies and one encode: tens of milliseconds on one core. A lone work's blurred field is its
  poster scaled down to 32 pixels wide and back up, not a blur filter.
- **Its works**: each collection's cover works (four) are picked once,
  not per page, so a library's collections don't show the same posters
  where they can avoid it. When a collection's first works change, the
  server goes through the library's collections without a chosen poster,
  oldest first, and gives each, from its first eight works with a poster
  (as everyone would see them), those no collection before it shows, in order, topped
  up with the rest. The picks are kept in memory for the library, for a
  minute at most, and made again at once when any of its collections
  changes (their count or latest change), so nothing is stored for them.
  A profile's cover takes those of its first sixteen works it sees, in
  that order, then its own next. What's beside a cover on a page never
  changes it, so one picture serves every page.
- **Never a work the viewer can't see**: composed for a profile, a cover
  holds only works that profile sees; without one (a Jellyfin app loading
  a picture without a token, [jellyfin.md](jellyfin.md#collections-playlists-and-editing)),
  only works that every profile shown the collection sees. A playlist is
  its profile's alone, so its cover is that profile's.
- **Its backdrop**: the one an administrator chose (uploaded, fetched
  from a link, picked from a work's, or brought from Plex), else its first
  work's (the first of its first eight with one, in the collection's own
  order, as the profile sees them), or none when an administrator chose
  None.
- **Choosing**: administrators (`manage`) read a collection's choices at
  `GET /api/v1/collections/{id}/artwork` and choose with `PATCH` there
  (`poster`, `backdrop`: `automatic`, `none` for a backdrop, `plex` where
  a move brought one, `work`, or `picture`, an added picture's hash). A
  picture is added first, uploaded to `POST /api/v1/artwork/pictures` (a
  JPEG, PNG or WebP of at most 20 MiB) or fetched from a link by
  `POST /api/v1/artwork/pictures/link` (http or https, public addresses
  only, as metadata fetches are), and seen before it's chosen at
  `/api/v1/artwork/pictures/{hash}`. Choosing Automatic is kept as a
  choice, so a later move from Plex doesn't put Plex's back over it. While
  another poster is chosen, the choices show Automatic as the cover the
  collection would have if it were chosen now.
  Viewers load the pictures at `/api/v1/collections/{id}/artwork/{kind}`,
  as they see the collection.

- **Empty: no picture**: a collection or playlist the profile sees no
  work of has none, as Jellyfin's own server gives an empty collection
  none: `poster` is null in `/api/v1`, and the Jellyfin-compatible API
  gives the item no Primary image tag, so each app draws its own
  placeholder. The web client draws its empty cover itself, as it draws
  its loading card (DESIGN.md, "A collection's cover"). Nothing is drawn,
  bundled, stored or cached on the server for one: no fonts, no hash of
  the id, no `composed_covers` row. Per viewer, as the rest: a collection
  can be empty for one profile (its works hidden by limits or libraries)
  and have a cover for another.

### A library's cover

What a movie or show library shows as its picture in Jellyfin's apps
([jellyfin.md](jellyfin.md#libraries-covers); the look is DESIGN.md's, "A
library's cover"). The web client shows none. The server always draws it:
there's nothing to upload or set.

- **Its titles**: three, the best rated movies or shows there by audience
  rating. As for Top Rated, a rating counts from 100 votes: those with fewer
  come next, then those without a rating, the first Bosh knew of first. Only titles
  with a copy, and with a poster the server has fetched. A library with one or
  two such titles shows those, and one with none has no picture. A poster that can't be
  read is left out, as there's no choosing another; one gone from the blob
  store is fetched again.
- **Steady**: the three are laid out in an order of their own, not by
  rating, so the cover, and the tag apps keep it by, changes only when a
  title joins or leaves the three or has another poster. A scan that finds
  nothing better changes nothing.
- **Kept in memory** for ten minutes (30 seconds while there are fewer than
  three), as finding them reads the whole library: 10 ms for 10,000 movies on
  a fast computer, about 40 ms with limits. What was kept is checked at each use, so a
  title that's removed or hidden leaves the cover at once.
- **Never a title someone who sees the library can't see**: one cover for
  everyone, only of titles that every profile shown the library may see. Apps load
  pictures without a token, and an address can be passed on, so what a
  library shows can't depend on who listed it. A collection's covers are per
  profile because it's often made for whoever is looking; a library's title
  is rarely missed among the rest. The cost: where two profiles' limits leave
  nothing they both see, the library has no picture for anyone.
- **Made, kept and forgotten** as a collection's is
  ([above](#a-collections-cover)): on the processor pool when first asked
  for, from the posters' 480-pixel copies, recorded in `composed_covers` with the shape
  `wide`. Only a request for the picture counts as naming it, not a listing.

### Smart rules

A smart collection or playlist is a rule the server evaluates when it is
listed, so its works follow the library:

- **Conditions** on any field listings filter on: title, year and decade,
  dates (released, added, last watched) absolute or relative ("in the last
  30 days"), for shows their episodes' release dates (below), genre,
  label, collection, studio, network, country, credits (actor, director,
  writer, producer), content rating, ratings (critics', audience's, the
  person's own), duration, resolution, HDR, edition, audio and subtitle
  languages, and for playlists the library (below); with is, is not,
  contains, before, after, between. Days are the server's time zone's, as
  Coming soon counts them: "today" and a date's day begin at its midnight.
  A language is found by any of its codes, whichever a file's tracks have
  (`fr`, `fre`, `fra`), and in every region (`pt-BR` and `pt_BR` are
  Portuguese), and a group of languages by each of its own ("is Norwegian"
  finds Bokmål, `nob`, and Nynorsk, `nno`). One of those is found with the
  group's code before it too ("is Cantonese" finds `yue` and `zh-yue`), as
  Jellyfin apps' filters find a track's
  ([jellyfin.md](jellyfin.md#browsing)); "is not" leaves the same titles
  out. A rule names no region. Subtitle languages count the subtitle files
  beside a video as well as the tracks in it.
- **What a title's files are** (resolution, HDR, edition, duration, audio
  and subtitle languages) is read from the copies in the collection's own
  library: a 4K copy in another library doesn't make a film 4K in this
  one. A playlist has no library of its own, so it reads the copies in
  every library the profile sees, or only in those its rule names. Only
  copies the profile sees count, either way, and a show's are its
  episodes' (but for duration, which is a title's own): a show with an
  episode in a director's cut has that edition. A title with no files there is in neither answer: "is not 4K", "HDR is no"
  and "audio language is not French" leave it out as "is" does, as there's
  nothing to judge. Duration falls back to TMDB's for a title with no
  files, or a show. Sorting by duration goes by the longest of those same
  copies, and a library's own listing by the longest in it.
- **Released in the last…** counts titles that are out: a release date up to
  and including today. "Isn't in the last…" counts those that came out before
  then. A title still to come, or with no date, is in neither. One whose year
  alone is known counts as released on January 1 of it.
- **Library** (is, is not) is for a playlist's rule, which otherwise looks
  in every library its profile sees. A collection belongs to one library
  already, so its rule can't have one.
  - Where every title must be in the libraries named ("library is Movies",
    alone or joined to the rest by *all*), the rule looks only there: the
    copies that make a title 4K, its date added and a show's episodes are
    those in these libraries. "Is not", and a library that's one of *any*
    of several conditions, only choose titles.
  - The libraries offered are those the profile sees that hold what the
    rule lists. One is kept by its id, so a new name changes nothing.
  - A library that's deleted, or that the profile can no longer see, holds
    nothing: "is" finds none by it and "is not" leaves none out. The rule in
    words calls either "one that isn't here", and saving or counting a rule
    that names one is refused in the same words for both, so neither says
    whether there is such a library.
- **Collection** (is, is not) goes by the libraries the profile has, as
  the library condition does.
- **Episodes' release dates**, for rules that list shows, count the
  episodes with a file where the rule looks that the profile sees,
  specials included:
  - *Any episode's release date* finds shows with an episode released then
    ("in the last 7 days"). It has no "isn't in the last…".
  - *Latest episode's release date* goes by the newest that's out, today's
    included: "is before 2020" finds shows with nothing new since. An episode
    still to come doesn't count. A show with none out, or none with a date,
    is in no answer, "isn't in the last…" included, as for other dates.
  - A show's own *release date* stays its premiere.
- **The viewer's own data**: unwatched, in progress, watched, times
  watched, last watched, rated, in My List. These are evaluated for the
  profile looking, so one collection shows each person their own; a
  show's by its watch state, of the episodes that person sees
  ([A show's watch state](#a-shows-watch-state)).
- **Groups**: conditions joined by *all* or *any*, nested, so "(drama or
  thriller) and unwatched" can be said.
- **The kind it lists** (movies, shows, seasons, episodes, artists,
  albums, tracks), a **sort**, and an optional **limit** ("the 20 most
  recently added"). The sorts: title, year, released, latest episode (of
  rules that list shows: by the date above, a show without one as other
  missing dates are, last of the newest first), added, audience and critic
  rating, content rating, duration, times watched, last watched, random.
  Content rating sorts by the age the rating stands for, as limits read it
  (by the country it was given in; a bare age, "06", is 6;
  [accounts.md](accounts.md#limits)): ascending is youngest first, and
  unrated comes last either way; ties by title. Date added, as a sort or a
  condition, is when a work came to the collection's own library, and for
  a playlist the latest among the libraries it looks in; a show's goes by the
  newest episode there the profile sees. A work with no copy there, such
  as one only asked for, has no date, and nor has a show whose episodes
  there are all hidden from the profile. No Date added condition keeps a
  work without a date, "not in the last 30 days" included. A rule sorted
  by Date added also leaves out a show whose episodes there are all
  hidden, whichever order it's listed in.
- Rules are kept as data (JSON, versioned), checked when saved, and
  evaluated by the same query code as listings, with the profile's limits
  applied as always.
- **Made a list**, a smart collection or playlist keeps the titles its
  rule finds then, each once, and has no rule any more. The rule is the
  one it has as it's saved, should it change at the same moment; a title
  gone by then is left out, and one only just arriving may be too. A
  collection whose rule finds more than 1,000 titles is refused; a
  playlist keeps the first 5,000. One whose rule this version can't read
  is refused, as it would be left with nothing.
- **A list a smart one is made from** stays a list. A *collection*
  condition reads only collections chosen by hand, so making one smart would
  leave every smart collection and playlist that names it empty. It's
  refused, telling what uses it as the question before deleting does
  (below), or in general words where that names and counts nothing. A
  rule naming a smart collection, or the collection it's for, is refused
  too. Both are checked as the change is saved, so two made at the same
  moment can't get past them. A move from Plex leaves such a collection a
  list and carries on ([moving-in.md](moving-in.md#smart-collections-and-playlists)).
- **Deleting a list a smart one is made from** isn't refused. A rule that
  says "is" finds nothing by it from then on, and one that says "is not"
  leaves nothing out, so the question before deleting names what uses it:
  the smart collections in libraries the administrator sees and their own
  playlists, with other people's playlists only counted.
- **A rule that names something gone** (a collection, a library, a tag)
  stays as it is while its collection or playlist is renamed or changed
  otherwise, though the rule is sent again with the change. A rule that
  does change is checked, and refused if it still names it.
- **A rule this version can't read** (a newer one wrote it, and the server
  went back) is kept as it was written, through any other change to its
  collection or playlist, until it's given a new one or a server that can
  read it. Until then it holds nothing, it's still smart, and whoever may
  edit it is told so. Nobody else sees such a collection, as one that
  holds nothing.
- **Labels** in a rule are for those who see labels: administrators and
  an account's main profile ([accounts.md](accounts.md#limits)). Saving
  a playlist rule with a label condition from any other profile answers
  `422` naming the condition, and the builder doesn't offer it.
- **Checking** names what's wrong, so the editor can draw it on the
  condition: a field or operator the kind doesn't have, a library named by
  a collection's rule, a value missing, a library that isn't here or
  doesn't hold what the rule lists, a person or tag not found (with the
  nearest names this server has: "No director named “Chris Nolan”;
  Christopher Nolan?"), more than eight levels of groups.
- **The count** for the editor's preview is the same evaluation, for the
  profile asking, or for another profile an administrator names (as
  What … sees does, [accounts.md](accounts.md#limits)), with the first
  works.
- **The format**, version 1: `{"version": 1, "kind": "movie", "match":
  {"all": [...]}, "sort": {"by": "added", "descending": true}, "limit":
  20}`, where `match` is a group, `{"all": [...]}` or `{"any": [...]}`,
  holding conditions `{"field", "op", "values": [...], "unit"}` and
  groups. A refused rule answers `422` with `details.condition` (the
  condition's place, its index in each group from the outermost),
  `details.part` (`field`, `op`, `values`, `unit`, `kind`, `sort`,
  `limit`) and `details.suggestion` (the nearest name, where there's one).
- Built: rules of movies, shows and episodes (`catalog::rules`), with
  every field above but the viewer's "rated" as a number (`my_rating`:
  is, at least, at most, between, set, not set); each condition is found
  on its own and the groups join them, then the listings' query sorts,
  limits and applies the profile's limits. Seasons, artists, albums and
  tracks wait for their listings. `POST /api/v1/rules/count` counts.


## Box sets

A box set is a film series as TMDB lists it (a movie's
`belongs_to_collection`): its own kind of thing, not a collection. Nobody
makes one or chooses its films; the server keeps one for each set its
movies belong to.

- **What it is**: TMDB's id, name and summary, its own poster and
  backdrop, and its parts: every film TMDB lists in it, each with TMDB's
  movie id, title and release date, in release order (TMDB's order where
  dates tie). A part the server has is matched to its work by the TMDB
  id; the rest are parts it doesn't have, kept without pictures: the
  server fetches none for films it doesn't have. One box set for the
  whole server, whatever libraries its films are in.
- **Its name** is TMDB's as given, "Collection" and all ("The Hunger
  Games Collection"): nothing strips a word from it.
- **Its pictures**: the poster and backdrop TMDB gives for the set
  (`/collection/{id}`'s `poster_path` and `backdrop_path`), fetched as
  other artwork is ([Artwork](#artwork)). Its cover is chosen and made as
  [a collection's](#a-collections-cover) is, TMDB's poster standing where
  a collection's brought from Plex does:
  1. a poster an administrator chose;
  2. TMDB's poster for the set;
  3. the automatic cover the server composes from its films here: four
     whole posters (Q), or with one film here, its poster on its own blur.
     The same rules as a collection's: composed once and shared, its
     first films with a poster, in release order, only films the viewer may see
     ([Who sees a box set](#who-sees-a-box-set)), and none when it sees
     none (rare: one is listed only from two films). A box set's films
     are its own series, so it isn't in the collections' pass that keeps
     their covers from repeating a film.

  Its backdrop is the one chosen, else TMDB's, else its first film's here
  (an administrator can choose Automatic, the first film's, over TMDB's),
  or none when an administrator chose None. There are no stacked edges or
  other marks: a box set's card is drawn as a collection's.
- **Kept up to date**: made when a movie's metadata first names its set
  (`work_box_sets`, as now), and its parts fetched from TMDB's collection
  then and at each refresh of its films, on the films' schedule
  ([Refreshing](#refreshing)), so a sequel TMDB adds appears as missing
  until the server has it. Its poster and backdrop are refreshed with it.
  A box set none of whose films are left goes with the last of them. Its
  name, summary and parts come in the language of the first movie
  library holding one of its films, as that library's metadata does
  ([Languages](#languages)).
- **Administrators** (`manage`) choose its poster and backdrop on its
  editor page, from the choices a collection's dialog offers (TMDB's in
  place of Plex's, the automatic one, a film's, or an upload, as
  [Artwork](#artwork) keeps choices), and hide it. Nothing
  else is edited: its name, summary, films and order are TMDB's, so there
  are no rules, ordering or deleting. A hidden box set is
  kept, as is its poster, and comes back as it was when shown again.
- **Where one shows**: a movie library's Box sets, its films' pages ("Part
  of"), its own page, search (its own kind, after collections), and the
  Jellyfin-compatible API's Box sets view
  ([jellyfin.md](jellyfin.md#box-sets)). Never on Home or a library's home:
  box sets aren't rows, and can't be put on one. A hidden one shows
  nowhere but to administrators, in the Box sets tab and at its address.
- **Listed in a library** when the library has at least two of its films
  that the profile may see. A set with one film shows only on that film's
  page, which opens the box set's page.

### Who sees a box set

A box set shows to a profile only through the films it may see
([Access](#access)); it has no access of its own.

- **A film it may not see** (in a library it doesn't see, or hidden by its
  limits) is to it as a film the server doesn't have, and then as a film
  TMDB never listed: it isn't shown, as missing or otherwise, and isn't
  counted.
- **The films the server doesn't have** are shown, as an empty frame
  with their title and year, only to a profile whose access is the whole
  server: every library, and no age or label limit of its own or its main
  profile's. Its
  count is "3 of 4 films".
- **Any other profile** reads only the films it may watch, and a count
  without the whole ("3 films"). The leak this closes: a missing film's
  title is TMDB's, but the server can't tell whether a limit
  would let a film it doesn't have through (its rating isn't fetched, and
  labels are the server's own), so listing them would show a child the
  very titles a limit is for. And showing missing films while
  leaving hidden ones out would let a profile set the box set's page
  beside TMDB's list and see which films the server holds and keeps from
  it. Shown nothing it may not see, a limited profile can't tell a hidden
  film from one the server never had.
- **A box set with no film the profile may see** isn't listed, found in
  search or offered by the Jellyfin-compatible API to it, and its address
  answers as one that doesn't exist, as a hidden work's does. Its name and
  summary are never given to that profile.
- **Search** finds a box set by name only for a profile it shows to, and
  its slips ([Search](#search)) come from the box sets that profile sees,
  as words from works do.
- The checks are in the catalog's queries, as for works: the parts here
  are joined to `works` under the profile's `Access`, so counts, pages,
  listings and search agree.

### Storage and routes

- Tables: `box_sets` (id, provider and provider id, name, summary,
  hidden, when its parts were fetched) and `box_set_parts` (box set,
  position, TMDB's movie id, title, release date); `work_box_sets` stays,
  saying which set a work is in. Its poster and backdrop are rows of
  `artwork` as a work's are, with the box set as their owner, so they're
  fetched, chosen and stored the same way.
  Each change takes the next `catalog_seq` ([Changes](#changes)). In
  backups, as every table is.
- Routes ([api.md](api.md#box-sets)): `/api/v1/libraries/{id}/box-sets`,
  `/api/v1/box-sets/{id}`, `/api/v1/works/{id}/box-set`, and `PATCH
  /api/v1/box-sets/{id}` for administrators.

## Home and rows

Home and each library's home are lists of rows the server composes
([api.md](api.md#screens-the-server-composes)), so every client and the
Jellyfin-compatible API show the same. From Pley's rows, where most rows
are collections.

Home also has a [carousel](#homes-carousel) of six recent arrivals.

**Home's rows**, in this order, empty rows left out:

| Row | Holds |
|---|---|
| Continue Watching | Movies and episodes part way through, and each recently watched show's next episode ([Next up](#next-up)), the most recent first |
| Continue Listening | Audiobooks part way through (phase 5) |
| Because you watched *title* | What's here like the movie or show the profile finished last ([below](#because-you-watched-and-coming-soon)) |
| Coming soon | The next episode of each show the profile follows, airing today or in the next 90 days ([below](#because-you-watched-and-coming-soon)) |
| My List | The profile's list, its 20 newest |
| Live TV now | What's on the profile's favorite channels, then the channels it watches most, where it may watch Live TV |
| The administrators' rows | Collections put on Home, in the order administrators chose ([Pinned rows](#pinned-rows)) |

**A library's home**: Continue Watching for that library, then the
collections put on that library's home, in their order.

### Home's carousel

Up to six movies and shows that lately arrived, are here and play
(decided by the owner, 2026-12-11; built in HC1):

- **Libraries take turns**, in the profile's order of them, leaving out
  those it hides from Home: each one's newest arrival, then each one's
  next, until there are six. So a TV library whose episodes come every
  week doesn't crowd out the films. A library with none left gives its
  turns to the others. A library can take a turn even when none of its
  collections are pinned.
- **An arrival** is a movie, or a show by its newest episode in that
  library that has aired, plays and is one the profile may see. A new
  episode of a show already here counts. Each title is shown once,
  however many libraries it's in.
- **Left out**: movies the profile has watched, shows whose
  [watch state](#a-shows-watch-state) is Watched, and what's on
  Continue Watching's row or was taken off it (until it's played again).
  So a show the profile keeps up with leaves the carousel: its new
  episode is on Continue Watching. A title left out, or hidden by the
  profile's limits, takes no turn.
- With nothing left there's no carousel.

### Because you watched and Coming soon

Two rows about what's here, personal to the profile, moved to Home from
Discover when Discover went (decided by the owner, RQ9; replaced in RQ9,
built in RQ10). Neither holds a title that isn't here, whatever the
profile may see or request: those are [Requests' rows](#requests-rows).

- **Because you watched *title***: of the 10 movies or shows the profile
  finished last in the last 60 days (a show once, by its latest
  episode), the most recent it still sees; its title names the row. It
  holds TMDB's recommendations for that title that are here, as works,
  in TMDB's order, then the rest of what [More like this](#more-like-this)
  ranks, each once, at most 20, and never the title itself or anything
  the profile has watched (a show it has started counts as watched, as
  the Watch status filter has it), or the profile can't play now (no
  copy it may play); on the web's Home, nor what its carousel of
  arrivals already shows (decided by the owner in #673: a client
  without the carousel, as Jellyfin's apps, keeps those). With nothing
  finished in 60 days there's no row.
- **Coming soon**: the next episode of each show the profile follows
  ([automation.md](automation.md#following)) airing today or in the
  next 90 days, today by the server's time zone (profiles have none of
  their own), the soonest first, a show once, at most 20; a show in a
  library the profile sees, whether or not an episode is here yet (one
  requested before it airs), and an episode the profile's limits let it
  see. Episodes, not
  shows: a card is the episode, as Continue Watching's are, and opens
  its season; nothing plays until it's here. Films coming to cinemas
  aren't here, so they're on Requests, not Home.
- **Worked out on each visit**, from what's kept: a work's TMDB lists
  come with its refresh and More like this's score is one query, so
  Home never waits for TMDB; Access applies as to every row. A row
  left empty isn't shown, as Home's other rows aren't; neither has a
  least number of titles.
- **Not pinned or moved**: they're the profile's own, as Continue
  Watching is, so they keep their place before My List; Arrange Home's
  rows lists them locked with it, and administrators can't move or take
  them off. Top Unwatched, which is a collection, is a pinned row (below).

Home and a library's home are the first screens people open, so they
never wait for the database's writer, which a scan or a move-in can hold
for seconds: what a visit records (a web session's last use) is written
beside the request. Jellyfin apps' tokens still record their use in line.

### Built-in collections

Each movie and show library starts with four smart collections, which
administrators change, rename, hide or delete like any other (and can
make again):

| Collection | Rule | Starts on |
|---|---|---|
| Recently Added | Newest first by when the work arrived (a show by the newest episode the profile sees, and one with none it sees is left out; earlier, when moving in brought when Plex had it: [moving-in.md](moving-in.md#the-librarys-care)), copies from source servers by when they reached this server | Home, and the library's home |
| Recently Released | Released in the last year, newest first (a show by its first air date) | The library's home |
| Top Rated | The providers' audience rating, highest first, with at least 100 votes | The library's home |
| Top Unwatched | Top Rated, unwatched by the viewer | Home (from RQ9) |

Top Unwatched starts on Home after Recently Added (decided by the
owner, RQ9; built in RQ10): a new library's is put there. A
built-in goes on Home only while Home has room (50 rows, as an
administrator's pins). Administrators move or remove it as
any row. Collections with one name
on Home are one row, so Movies' and TV Shows' are one "Top Unwatched".

Music and audiobook libraries have Recently Added only (planned). Built-in
names are in each profile's language until an administrator renames them.
Built for movie and show libraries: each library's are made with it, and
one deleted stays deleted until New collection makes it again. No other
kind of library has a built-in collection yet, as collections hold only
movies, shows and episodes; Home gives each of these libraries a Recently
Added row of its own meanwhile ([Pinned rows](#pinned-rows)).

### Pinned rows

- Administrators put any collection on Home or on its library's home, and
  order the rows; the order is the same for everyone.
- On Home, collections with the same title in several libraries are one
  row ("Recently Added" across Movies and Movies 4K), each work once,
  merged into the order they share (smart collections both newest first,
  say), else one collection after the other. A manual collection, or a
  shuffled one, shares no order. A built-in Recently Added left untouched
  is a row of its own, "Recently Added in <library>", in the profile's
  order of the libraries ([People's data](#peoples-data)).
- A row shows its first 30 works the viewer may see, and opens the whole
  collection. Each untouched Recently Added row keeps its own 30 places,
  even for a title with copies in several libraries.
- Built: `GET` and `PUT /api/v1/rows/home` and
  `/api/v1/libraries/{id}/rows` (administrators; `PUT` sends every
  collection to be a row, in order), and `GET /api/v1/libraries/{id}/home`.
  Collections of one name on Home are one row, merged into the order
  they share, else one after the other, each work once. A
  library of a kind without built-in collections (music and the rest,
  until they have them) keeps its Recently Added row on Home.

### Next up

From Pley's rules:

- A show's next episode is the one after the episode watched most
  recently, when that one is unwatched.
- **A rewatch goes on in order**: when the episode watched most recently
  was being seen again, next up is the one after it, seen or not, so going
  through a show again skips nothing.
- **Otherwise** (a gap filled, one favorite seen again), the first
  unwatched episode after where the person had gotten to.
- **A seen episode stopped part way again** is its show's place while
  it's the last of its kind (the show's own episodes, or its specials)
  the person played: Continue Watching, the show's Play and a queue made
  from the show resume it, and the queue goes on in order from it, seen
  or not. Once another is finished or marked watched, that one sets what's
  next, so an old rewatch never holds a show back; its place stays on
  its own row.
- **What's skipped**: specials (season 0) are outside the order, never
  next up after the show's own episodes, and a special played doesn't move
  the show's place; an episode with no copy the person may play (not in
  the library, or hidden by their limits) is passed over, so a gap never
  stops a show. Two episodes in one copy are one step: next up is the one
  after both. With a separate file of the second that the person sees, they
  are two.
- **A show with only specials here** (none of its own episodes aired with
  a copy the person may play) has its specials as its order: they're
  next up, counted and marked with the show as its own episodes would be.
- **Counts** of a show's episodes (watched, left, "12 of 24") are of its
  aired episodes the person may play, specials apart: its watch state's
  ([A show's watch state](#a-shows-watch-state)). A season or an
  episode a person may not see is left out of its show for them: its
  seasons, counts, Next up and queue, and it's never shown as missing.
- **Removing** a movie or a show from Continue Watching hides it until the
  person plays it again (the `Hidden` data above); progress and watched
  marks stay. Undo puts it back. An episode's card is its show's:
  removing it hides the show, and playing any of the show's episodes
  brings it back.
- **The episode watched most recently** is the show's own episode
  (specials apart) last finished or marked watched. **Going through
  again** is when it was seen more than once and so was the one before
  it in order, watched just before it (or it's the show's first); a
  single episode seen again, the one before it not, is a favorite (a
  double episode is one step here too, where its two are one row).
- **Where an episode reached in turn starts** (by its show's Play or by a
  queue): one left part way the first time through at its place, however
  many were finished since, so no place someone left is passed by. One seen
  before, left part way through again before another of its kind (the
  show's own, or its specials) was finished, begins: that's an old
  rewatch's place. Played from its own row, page or menu, on a device by
  remote or cast, or in a Jellyfin app, an episode resumes whichever place
  it has.
- **Continue Watching** has one card per show: its episode stopped part
  way, seen before or not, when it was stopped after the show's last finished episode, else
  its next episode, with the place it was left at the first time, else
  "Next episode". It's dated by when any of the show's
  episodes, specials too, was last played or marked.
  A special stopped part way is resumed there too; specials never make
  a next episode. A show never started has no card.
- **Two episodes in one file** play as one: finishing the file marks
  both watched, and its place is kept on the episode played. Marking
  either watched or unwatched marks both, where the person sees that file,
  and its Undo puts both back, or neither once either's mark has changed
  since.
  Its row's runtime is the two added up.
- **A show's Play** plays its card's episode; never started, its first
  episode (its first special if it has only specials); caught up, its
  first again (resumed too, if left part way the first time), and the page
  says when the next arrives. It resumes an
  episode left part way, and begins one with only an old rewatch's place.
  Play in the show's menu on a card, and a list whose first title is a show,
  do the same, as does a queue that comes to an episode
  ([playback.md](playback.md#the-queue)).
- **Marking a season or a show** marks its aired episodes with a copy
  the person may play at once: a season's (Specials' its specials), or
  the show's own, specials apart. Missing episodes are marked only by
  their own toggle, episodes still to air never. Undo puts each
  episode's mark back as it was before, leaving any whose mark has
  changed since (a play that finished it, another mark) as it is now,
  and any the person may no longer see, or that's gone, left out. One
  mark covers at most 12,000 episodes.
- Built: the rules above (`catalog::next_up`), Continue Watching on Home
  with episode cards (the show's name, the season and number, the
  numbers of the others in a double episode's row, "Next episode" or the time left, the
  still, and the show's pictures), a show's page with what its Play
  plays and its counts, a season's with how many are left to watch, and
  `PUT /shows/{id}/watched` and `PUT /shows/{id}/seasons/{number}/watched`
  with Undo.

### Rows and changes

- Rows follow the viewer's limits and access like every listing; a row
  left empty for someone isn't shown to them.
- A client fetches Home again on the events that change what it shows
  (`work_changed` for the profile's progress and marks, `works_changed` and
  `library_changed` for new arrivals and collections edited), rather than
  polling, and on `home_changed`: a collection on Home or a library's
  home changed (works added, taken out or moved, its title or rule, or
  it went), or that library's rows were arranged, sent to those who see
  the library; or Home's rows were arranged, sent to everyone; at most once
  every 10 seconds for each library, and for Home's rows
  ([api.md](api.md#events)). However the works changed (the web client, a
  tool through the Jellyfin-compatible API, a move from Plex), the
  catalog tells it.
- The Jellyfin-compatible API answers its own home screen from the same
  rows: Resume and Next Up from Continue Watching, Latest from Recently
  Added ([jellyfin.md](jellyfin.md#what-maps-to-what)).

## More like this

A work's page lists up to 20 works like it (60 on request), of the same
library and kind, best first, from one ranking every client shares (the
web client's `GET /works/{id}/related`, Jellyfin apps' Similar), apart
from where a film's box set goes (1):

1. **A film's box set**, the other films of it that are here, in release
   order, up to half the row: the sequels people look for first ("more
   in this set" in Jellyfin apps). The rest of a long series follows
   TMDB's lists. A box set an administrator hid counts for nothing. The
   web client's More like this leaves the set's films out altogether,
   wherever they'd rank, as its page shows them in Part of above it
   ([web.md](web.md#a-works-page)), so its row starts with TMDB's
   recommendations; a hidden set's films rank there as any others.
2. **TMDB's recommendations** that are here, in TMDB's order: what people
   who liked it liked too.
3. **TMDB's similar titles** that are here, in its order: alike by their
   genres and keywords.
4. **The catalog's own score**, as Pley's, for the rest: sharing a
   collection counts most, then directors and creators, the top-billed
   cast, genres, and a release within a few years. Only works that share
   something.

Each once, the work itself never. Movies and shows only; music and books
follow with their phase. Limits apply to all four; the score runs in one
query on the indexes credits and genres already have.

- **TMDB's lists** come with the movie or show, appended to the request
  matching and refreshing make already (a page of 20 each), and are kept
  as TMDB's ids in its order, not as works: a title added to the library
  later takes its place once it's matched, without asking TMDB again. A
  work whose answer left them out is asked for them on its own
  ([scanning.md](scanning.md#providers)).
- **TMDB's ahead of the score**: its recommendations come from what
  people watched, which nothing in the catalog shows. The score fills
  what they leave short (a small library, or a work TMDB knows little
  of), so the row is rarely empty. A collection someone made isn't
  ranked first as a box set is: one can hold hundreds of films.
- **Titles that aren't here** stay out of the ranking, so Jellyfin apps'
  Similar and every count keep to works here. With requests on, the web
  client's More like this, for a profile that sees titles that aren't
  here, follows the row with TMDB's recommendations that aren't here,
  marked, to request
  ([automation.md](automation.md#titles-that-arent-here)).

## Requests' rows

Rows of titles that aren't here, to request, under the profile's
requests on the Requests page ([web.md](web.md#requests-and-the-calendar)).
They replace Discover (designed in RQ1, built in RQ6), which mixed what's
here with what isn't; what's here went to Home
([Because you watched and Coming soon](#because-you-watched-and-coming-soon)),
and Discover's genre, network and studio rows went with it: an
administrator who wants one makes a smart collection and puts it on Home
([Pinned rows](#pinned-rows)). Decided by the owner in RQ9; replaced in
RQ9, built in RQ10
([DESIGN.md](../DESIGN.md#requests)).

- **Rows**, in this order: Trending this week (TMDB's, movies and shows);
  Popular (the movies and shows most popular on TMDB that were made in
  the server's language, one of each in turn: TMDB's own popular lists
  are the world's whatever the country, so a server in English would
  otherwise lead with Turkish and Korean hits; a language TMDB names
  otherwise, as Norwegian's `nb` and `nn` its `no`, is asked as TMDB
  names it; its shows leave out TMDB's Talk, News, Soap and Reality
  genres, ids 10767, 10763, 10766 and 10764, any of them, which would
  otherwise fill it with talk shows every day, decided by the owner in
  RQ11); Coming to cinemas (the films TMDB says are coming to
  cinemas in the server's country, from today by the server's time
  zone: the 20 most popular, put the soonest first, each with its date;
  RQ12 keeps 100 of them, and the row stays TMDB's most popular rather
  than the soonest of the 100); More like what you requested (TMDB's recommendations for the
  titles of the profile's 5 latest requests, a season's being its
  show's, taken from each in turn, a title once).
- **Only titles that aren't here**: TMDB's lists are matched to works by
  TMDB id first, and a title the server has, whether or not the profile
  sees it, is left out (decided by the owner, RQ9), as is a title that
  already has a request, by anyone: it's in the list above, or on its
  way. So is a title of a kind no library the profile sees takes
  requests for: with only Radarr, no shows, and with only Sonarr no
  Coming to cinemas. A title requested from a row keeps its card, with
  its state, until the page is opened again; the page scrolls by as
  much as the list above grows, so the card stays under the pointer.
- **Only for a profile that may request titles that aren't here**: one
  whose access is the whole server and whose Wanting limit lets it
  request ([automation.md](automation.md#titles-that-arent-here)), once
  a library takes requests. Everyone else sees no rows: a member who
  may not request but still has requests sees only them, and one with
  neither doesn't have the page. Not on Everyone's, an administrator's
  view of the household's requests.
- **Each row leads with its own**: in the order the rows are shown, after
  each row's filtering and leaving out rows not shown, a title in the first line (6) of a row
  above moves to the end of a row below, in that row's order, rather
  than leading it again; nothing is dropped for it. Coming to cinemas
  keeps its order, soonest first.
- **Posters kept with the lists**: when TMDB's lists are fetched, their
  titles' posters are fetched and kept too, four at a time, so a row's
  cards never wait on TMDB for one (RQ11, after the owner saw cards
  still blank): each list's first 40 first (room for a row whose titles
  are partly here or of a kind not taken), then the rest of its 100,
  so See all's cards don't wait either (RQ12); after the first day,
  only a list's newcomers are fetched. A poster that couldn't be fetched then, and those of More
  like what you requested, are fetched when first shown, as any title's
  that isn't here; until it's there the card shows its cover's color, and
  a title TMDB has no poster of shows the missing-art card.
- **Shown when it has a line**: a row with fewer titles than fill one
  line (6) is left out; at most 20 each.
- **See all** (RQ12, after the owner compared Pley's Discover): a row
  whose list holds more than the row's 20 (counted by the same rules;
  each row says whether) opens its whole list as a grid, by the row's rules (only titles that
  aren't here and aren't requested, of a kind a library takes requests
  for, only for a profile that may request them), in the list's own
  order: a title that leads a row above isn't moved back, which is only
  across rows, and Coming to cinemas is all of its titles, the soonest
  first. Up to 100
  titles from TMDB's lists and 60 of More like what you requested
  (from the same 5 latest requests, taken in turn), however few: a list
  too short for a row still has them. A title requested there keeps its
  card, with its state, until the page is opened again. Read from what's
  kept, as the rows are: it never waits on TMDB, and nothing of a
  profile's goes out (decided in RQ12 rather than paging TMDB on each
  visit). With no rows (TMDB's lists not
  fetched yet on a new server, no TMDB connection (the lists kept from
  before it went aren't shown), or every title
  requested or here), the page is the profile's requests alone, or,
  with none, its empty state.
- **What goes out**: TMDB's three lists (trending this week, the most
  popular movies and shows made in the server's language, upcoming
  films for the server's country), each its first 5 pages (100 titles;
  popular movies and shows 100 each, one of each in turn; RQ12, for See
  all, before which a list was its first page), fetched once a day for the server
  and the same for everyone, in the server's language; a requested
  title is a work, so its recommendations are the TMDB lists its refresh
  keeps ([More like this](#more-like-this)), not asked for per visit. Nothing of a profile's is sent. Their titles are kept
  as references, and kept past a week while the lists name them.
- **The lists' job** (replaced in RQ9, built in RQ10): `discover.lists`
  becomes `tmdb.lists` and fetches only TMDB's three lists (5 pages each,
  a page at a time; a page that fails fails the day's lists, so those
  kept stay whole), a day after
  they were last fetched, looking each hour, the first a minute after
  start (Activity → Tasks shows it as the other upkeep); lists that
  can't be fetched keep those kept, asked for again in an hour, and with
  no TMDB connection nothing is fetched. The libraries' lists Discover
  worked out daily (Highly rated, the genres, the network, the studio,
  Because you watched and Coming soon) go: Home works out its two rows
  on each visit. Visits read what's kept and never wait for TMDB. Not in
  the Jellyfin-compatible API.
- **And Recommended**: a library's Recommended stays the library's own.
- **Built in RQ6, replaced in RQ10**: `GET /api/v1/discover` and
  `GET /api/v1/discover/shown` went, and the job above was renamed;
  [api.md](api.md#screens-the-server-composes) says what took their
  place.

## Live TV in the catalog

- **Channels, feeds and programs** are Live TV's own tables, not works
  ([live.md](live.md)): they change by the hour and come and go with
  providers.
- A **program** links to the work it is (an episode or a movie) where it
  was matched ([live.md](live.md#the-guide)), so the guide can show "you've
  seen this" and series rules can find airings.
- A **recording** becomes a copy (`origin: recorded`) of that work, or of
  a work made from the guide when nothing matched (an `episode` of a show
  made from the program's series title, or a `movie`).

## Search

From Pley's search, which finds what people mean through slips.

- **What it searches**: titles, sort and original titles, aliases,
  people's names and characters, collection, playlist and box set names, and Live TV channels
  by name, number and what's on, for those who may watch Live TV.
- **Words in any order**, each word of the query matching the start of a
  word in the name; case, accents, apostrophes and punctuation aside.
  Letters often typed as plain ones are spelled so in the index and in the
  query alike: œ and æ as oe and ae, ß as ss, ł, ø, đ and ı as l, o, d and
  i, so "coeur" finds "Cœur" and "cœur" finds "Coeur". A
  year at the end ("alien 1979") keeps titles of that year or one either
  side, unless no title of those years has the other words, when it's a
  word of the title ("blade runner 2049").
- **Ranking**, in each kind: a name that is the whole query (a sort title
  counts, so "office" is the whole of "The Office"), then names that begin
  with it, then a word of the name onwards, then the rest; among equals,
  movies, shows, artists and books before their episodes, albums and
  tracks, then what the person watched and what is available. People: the
  most credited first. A channel's number typed in full counts as its
  whole name.
  A search from Jellyfin's apps lists titles in that order too, with every
  word but the last a whole one ([jellyfin.md](jellyfin.md#browsing)).
- **Slips**: a word that nothing has stands for the closest words that
  exist, the query's other words choosing between them:
  - one letter added, dropped, changed or two swapped from 4 letters, two
    from 8, never the first letter ("matirx", "kaenu");
  - words written together or apart ("spiderman", "rentaboat"), and an
    apostrophe left out ("captains log");
  - numbers and words under 4 letters only as typed;
  - when that finds nothing, names alike enough (most of their letters in
    the same order: "sppjder man").

  What slips find comes after what the query finds as typed, the closest
  first.
- **Chinese and Japanese**, written without spaces, are matched by
  characters (FTS5's trigram tokenizer on those names); slips don't apply
  to them. A query of one or two characters, shorter than a trigram, scans
  the names instead.
- **How**: an FTS5 index for words as typed, and an index of every word of
  every name and its pieces for slips, kept in memory, rebuilt from the
  catalog's changes ([Changes](#changes)) at most every 30 seconds, never
  written to the database or backups. The index knows each name's work,
  its libraries, age and labels, so a profile's slips come only from the
  works it sees: a word only a hidden work has never stands for what was
  typed, nor takes a place among the closest words from one it sees. Which
  works each limits see is worked out once for each index, for the last 8
  limits searched with. It's built in the background after
  start, so start never waits for it, on a thread of its own, so it
  doesn't wait behind a scan's pictures; until it's ready, search finds
  words as typed only, through FTS5. At the [target library
  size](overview.md#quality-targets), it stays within the memory target, and
  a search answers in under 100 ms.
- **An episode found in a double file** is its row ([Copies](#copies)):
  once, as the first's, with every title in it, whichever of them the
  query's words are in. One of another season than the first's isn't
  named there, so it's itself. "Check a title"
  ([accounts.md](accounts.md)) answers for each by itself, as one may have
  a file of its own too.
- **Results** come grouped by kind (titles, then Live TV, then people,
  collections and box sets),
  each kind up to a limit (40 by default, 200 at most), with access and
  limits applied in the query.
- **Listings** filter and sort on every listing field; the API offers the
  ones each kind supports ([api.md](api.md)).

## Changes

Every change to works, copies, collections and people's data takes the next
number of one catalog counter (`catalog_seq`), but for a collection's place
among Home's or its library's rows, which no app lists, so that:

- the event stream can tell clients what changed since the number they
  last saw, and a client that was away can catch up rather than reload;
- the federation change feed is built on the files' own `change_seq`;
- people's data changes are numbered per profile, so a client syncs only
  its profile's.

A work's row in a library keeps the number it was made at (`added_seq`),
so what was added to a library since a number is told apart from what
was updated by the same counter, never by the clock: a write that began
before a number was read but was made after it adds what it holds. The
number is one the write takes for itself, past any read before it's
made. What leaves a library isn't kept, but the library keeps the number
of the last time a movie, show, season or episode left it or lost a copy
there, or a collection of it was deleted (`removed_seq`, written by the
database on every such change,
whichever path makes it), so a client told what changed in a library
since a number knows to read it again.

What changed in a library is told to a profile by the episodes it sees
(`Catalog::library_changes`): a show or a season is added with the first
episode there it sees, and updated when it changed itself or with one it
sees. When the last to change with it are only episodes the profile doesn't
see, or it sees none of those there, it isn't named: the library is read
again.

## Access

- A person sees a work when they may see a library it belongs to and their
  profile's limits allow it (age rating, labels, Live TV groups).
- They see only the copies in libraries they may see: a work in "Movies"
  and "Movies 4K" offers someone with access to "Movies" only the HD copy.
- Access is checked in the catalog's queries, not after them, so counts,
  pages and search never include what a person may not see.
- An `Access` is what a profile's limits come to: the libraries it sees
  (or all), and the rules of its own limits and its main profile's. Each
  query takes it as two JSON parameters and checks it with one fragment
  of SQL, the same in every query (a test holds them alike): a work is
  seen when it's in a library seen and every rule lets it through.
- A rule reads a work's **labels** (`work_tags` of kind `label`, on the
  work itself and, for a season or an episode, on its season and show
  too; a hidden label on one episode hides just it, while a shown label
  counts on the show alone: in SQL, a hidden label on the work, its
  parent or its root, a shown one on its root; [a file with
  others](#copies) goes with it) and its **age**
  (`works.min_age`): the age its rating is for, worked out as the rating
  is written (by a match, an NFO, an edit) from the rating's country, or
  the server's for a rating without one, by the table of 29 countries' ratings
  ([accounts.md](accounts.md#age-limits)); a work with no rating, or one
  the table doesn't know without a number in it, has none (unrated). The
  ages are worked out again for works without a country of their own
  when the server's changes, and checked at each start (one pass over the
  rated works) for those written before.
- **A file of several episodes** is hidden whole from a profile when any
  one of its episodes is: none of them is listed, counted, played,
  downloaded or streamed from it, by id either, or counted as missing.
  An episode that also has a copy in another file, of its own or with only
  episodes the profile sees, is seen by that copy, and offers only it; it's
  hidden when none of its files that are here is left. The copies in the
  libraries the profile sees count (`catalog::RULES_SQL`, for a work, and
  `catalog::FILE_SQL`, for a copy).
- Artists, albums and tracks are exempt from age limits.
- What a person sees of a work's copies, availability and counts is of
  the libraries they see: "available" means a copy in one of them plays
  now, and the available filter and the counts agree with it. An
  episode's count of copies leaves out a [file with others](#copies)
  hidden from the profile, and whether it plays goes by the rest, on its
  season's page, in search, the available filter, a season's and a show's
  counts and Home's carousel (`Catalog::copies_seen`). A work's
  page, playback and the Jellyfin-compatible API offer only those copies;
  a copy elsewhere answers as one that isn't there.
- **A show's dates** (first, last and next aired) are of the episodes the
  profile sees, those with no copy in its libraries too, as its seasons
  list them. The show's own first date, from its provider or an edit, is the
  show's for everyone.
- People are seen through their works: a person in no work a profile
  sees has no page or photo for it, and search doesn't find them.

## Storage

- SQLite in WAL mode; migrations with sqlx, each preceded by a checked
  backup (OPS-1).
- Tables for what listings filter, sort and join on; JSON values for what
  only shows (`details`, `probe`, `sidecars`).
- **Listings are designed with their indexes**: every listing the API
  offers has an index for its sort, and pages by keyset (the last row's
  sort values), never by offset. A benchmark library at the
  [quality targets](overview.md#quality-targets) runs in CI.
- Counts that listings show are kept where they're true for everyone:
  copies reachable per library and work
  ([Availability and wants](#availability-and-wants)), with the work's
  parent beside it. A parent's count is of distinct children, counted in
  the listing's query from those rows: each episode with a reachable copy
  in any library the person may see counts once, however many of those
  libraries hold it, so a show in "TV" and "TV 4K" isn't counted twice.
  Counts that depend on the person (unwatched, in progress) are counted the
  same way, from the profile's data and what the person can see now, so
  they change when access or availability does, not only when the
  profile's data does: a show's are its watch state, kept per profile
  for the same access to that show
  ([A show's watch state](#a-shows-watch-state)). The benchmark library checks it: with episodes 1–8
  in one library and 5–12 in another, someone who sees both has 12; losing
  either, 8; nothing watched changes.
- With profile limits, the Available filter and show cards look up a
  show's episodes by library, show and kind (`library_works_by_root`).
  The filter can stop at the first episode that plays in any library the
  profile sees. The show's page checks each episode once for all its
  [season counts](#availability-and-wants).
  Without limits, a show in one library has its count in its own row there,
  and only one in several has its episodes looked up and counted. A saved
  [watch state](#a-shows-watch-state) is checked by the same index when it
  was saved for other libraries. [Home's carousel](#homes-carousel) and
  the check for unidentified episodes of matched shows use the same
  index so each reads just that show's episodes in the library, even
  before SQLite gathers statistics.
- **Sorting by language**: text sorts by the rules of the language
  shown, never by bytes: accents, each language's order, and pinyin or
  stroke order for Chinese. Each language's collation, from ICU4X
  (Unicode-3.0), is registered with SQLite on every connection, and the
  indexes and keyset pages of text sorts use the one for the request's
  language; a language with no collation of its own uses the root one.
  ICU4X's data for every language is built in, so adding a language to
  the interface needs no change here. `sort_title` is made without a
  leading article in the title's language ("The", "Le", "Los"), unless
  the owner or a provider set it.
- The schema is written whole for this spec before phase 0's first
  migration, and reviewed against Pley's 66 migrations as a list of what a
  media server ends up needing:
  the catalog's tables in the
  [baseline](../crates/db/migrations/20270700000000_baseline.sql), whose
  comments give the conventions every part's tables follow. From
  that review it also keeps:
  - each file's prober version, so a better prober reads again what an
    older one read, and the version of the marker search, likewise;
  - intro and credits markers per file, since one work's files can be
    different cuts;
  - the age a content rating is for, worked out once and inherited by a
    show's episodes, so age limits filter on a number;
  - when each work's metadata was last fetched, for the refresh schedule;
  - pairs the owner keeps apart, so a split survives matching alike;
  - a collection's position as a fraction, so a book sits at 2.5 in its
    series.

## Open questions

None at the moment.
