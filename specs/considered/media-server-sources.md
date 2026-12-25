# Other media servers as sources

Status: **under consideration** ([PLAN.md](../../PLAN.md#under-consideration)).
Not committed; kept as a design so the decision to take it on starts from
something. Builds on the source layer ([sources.md](../sources.md)) and on
what phase 2's `server` backend builds for any remote source
([federation.md](../federation.md)).

Libraries on a Plex, Jellyfin, Emby or Pley server, read by Bosh as a
source: a friend's server that shares with you, or the household's own old
server while it moves to Bosh a library at a time. Plex is only for the
household's own server, unless friends' shares are
[added later](#open-questions). Bosh signs in there as a user, reads what
that user may see, and streams it as it plays.

Contents: [The direction](#the-direction) · [How it fits the source
layer](#how-it-fits-the-source-layer) · [Matching](#matching) ·
[Playback](#playback) · [Watch state](#watch-state) · [The
servers](#the-servers) · [What the household sees](#what-the-household-sees)
· [Security](#security) · [Another Bosh](#another-bosh) · [Order to build
them](#order-to-build-them) · [Testing](#testing) · [Open
questions](#open-questions)

## The direction

Settled with the owner:

- **Source backends, not pairings.** These servers have their own sharing:
  a Plex owner shares libraries with a Plex account, a Jellyfin or Emby
  administrator makes a user and chooses its libraries, a Pley
  administrator makes an account. Bosh signs in as that user and reads
  what it's allowed, so each is a connection with an account, like
  `debrid`, not an agreement between two servers with grants
  ([pairing.md](../pairing.md)). Plex is the exception: as decided below,
  Bosh signs in only as the owner of the household's own server, and
  whether it may use an account a friend shares with is still open
  ([Open questions](#open-questions)). The source layer already keeps the kind
  of source away from the scanner, playback and the transcoder
  ([sources.md](../sources.md#rules-for-the-rest-of-the-server)), so
  adding one is adding backends, not changing them.
- **Bosh streams; it never copies files.** It reads either the original's
  bytes, by ranges, or the other server's converted stream, as it plays.
  A copy the household wants to keep is theirs to move. So these copies
  aren't offered for download through Bosh either, as copies at an
  address aren't ([playback.md](../playback.md#downloads)), whatever the
  other server allows.
- **Both kinds of stream, chosen per play**, as a copy on a paired server
  plays ([federation.md](../federation.md#playback)): there, a conversion
  runs next to the file when the pairing allows it, else the home server
  reads the original. Here:
  - **When the original fits the connection**, Bosh reads it (the other
    server's direct-play path) and makes the whole decision itself:
    direct, remux or transcode, tracks, subtitles, quality and seek
    previews, with its own transcoder.
  - **When it doesn't**, Bosh asks the other server to convert it to a
    bitrate and codecs Bosh chooses, and relays that
    ([Their conversion](#their-conversion)).
- **Matching uses their ids**: Plex's agents' GUIDs, Jellyfin's and
  Emby's `ProviderIds`, Pley's TMDB, TVDB and IMDb ids
  ([Matching](#matching)).
- **Watch state starts on Bosh's side only.** Writing plays back to the
  other server is a later option ([Watch state](#watch-state)).
- **Where a friend's share goes is the administrator's choice** (decided
  2026-12-08). Each of their libraries, from the household's own server
  or a friend's, goes into an existing Bosh library of the same kind,
  merged, or into a library of its own. For a friend's, setup suggests a
  library of its own and says in one line what merging means. A friend
  shares with one person, and the household knows better than a rule
  whether that share is for everyone or for one person, so Bosh suggests
  the careful choice, says what the other means, and leaves it to the
  administrator ([What the household sees](#what-the-household-sees)).
  A friend's Plex is the exception: if it's supported at all, it goes only
  into a library of its own ([Open questions](#open-questions)).
- **Plex only for the household's own server, during a move** (decided
  2026-12-20), signed in as its owner on the local network; setup refuses
  one away from it (decided 2026-12-24). Friends' Plex shares are decided
  after two hand checks, PLX-2 and PLX-3 ([Open questions](#open-questions));
  the household's own Plex doesn't wait for them (decided 2026-12-25).
- **Movies and shows first** (decided 2026-12-20). Music and audiobooks
  come once those work, since they bring their own matching (MusicBrainz).
  Plex exempts music from its remote pass only in its own Plexamp, so that
  doesn't help Bosh.
- **After phase 2.** The `server` backend builds what any remote source
  needs first: reads over a slow link, the start-of-file cache
  ([sources.md](../sources.md#caching)), budgets, and a source that goes
  offline ([sources.md](../sources.md#health)). Not started now.

## How it fits the source layer

Each server is an integration with the `Source` role
([integrations.md](../integrations.md#roles)), its connection one
account on one server. The source traits are shaped around files and
folders, and these servers hand out items, so each backend shows its
items as files:

- **Locations**: each of their libraries the account sees is offered as a
  location, its root the library's id there. The administrator chooses
  which go where, as a paired server's shared libraries are
  ([federation.md](../federation.md#what-is-shared)), for any of these
  servers, the household's own or a friend's: into an existing Bosh
  library of the same kind, merged (a work in both is one work with
  several copies), or into a library of its own (the only choice for a
  friend's Plex, if friends' shares are supported). A library of theirs
  waits, hidden and unmatched, until that's chosen, and one added later
  is offered the same way.
- **Entries**: one per playable part (a movie's file, an episode's file,
  each part of a movie in several files), at a path the backend makes
  from their ids, not names: `<item id>/<file id>.<container>`, the file
  id being their own for that one file (Plex's part id, Jellyfin's and
  Emby's media source id), so a version added or reordered there doesn't
  move another file's path. Pley gives a new media source id with each
  sign-in, so on Pley the file id is a hash of the file's name (which
  Pley gives without its folders) and size, with the file's place in the
  item added only to tell two alike apart. `hints` say what they know of
  it: external ids,
  title, year, season and episode, edition, which version and which part
  of how many (so a movie in two files is one copy of two parts,
  [catalog.md](../catalog.md#grouping-files-into-copies)), their rating
  and markers ([Matching](#matching)). `version` is a mark of the file,
  not the item: its size and the modified time they give (Plex's part
  changestamp), so their metadata refreshes don't read as a changed file.
- **Their ids change more than files do**: Jellyfin's and Emby's item ids
  are made from the file's path, so a rename or move there gives a new
  id; Pley's change with its `secret.key`, and its media source ids with
  each sign-in, which is why the path doesn't use them. A new id reads as
  a removal and an addition, and as for a paired server's new id, the
  same fingerprint and size are the same copy, so it keeps its edition
  and what's tied to it ([federation.md](../federation.md#files)). Plex's
  item ids survive a rename, but whether its part ids do isn't known
  (noted in PLX-2), they change with a move to another library, and a
  Plex copy has no fingerprint until it has played (below), so one whose
  part id changes before then comes back as a new copy, without its
  edition.
- **Reading**: `read` asks for the original by ranges with the account's
  token ([The servers](#the-servers) says how on each). The `locator` is
  always `Proxy`: every address that reaches the original holds the
  token, so the transcoder reads it through the read proxy and a player
  through Bosh ([sources.md](../sources.md#reading-files)), never directly.
- **Fingerprints** are made as for any file, from two 64 KiB ranges, so
  a title on the household's old server and on a Bosh disk is one work
  with two copies, and playback takes the local one first
  ([playback.md](../playback.md#choosing-a-copy)). On Plex they wait for
  the first play: there every read of a part opens a playback decision
  on their server, and away from it may be refused ([Plex](#plex)), so
  a scan reads none. A fingerprint read that's refused leaves the copy
  without one, matched by ids alone; it doesn't fail the scan.
- **Probes**: their listing's stream details (codecs, profile, HDR,
  bitrate, tracks) are enough to filter, sort and decide a first play.
  The transcoder's probe is made at the first play, reading ranges
  through the read proxy, and kept, as for a `.strm` copy
  ([playback.md](../playback.md#copies-at-an-address)).
- **Capabilities**: random access yes; cost `Limited` (their server's
  upload, and their own stream limits); `max_concurrency` low (4) by
  default; no writes; changes as each server allows
  ([The servers](#the-servers)), and a full listing compared
  (`ListOnly`) as the fallback every one of them has.
- **Their conversion** is something the traits don't have yet: a source
  that converts for the reader. The `server` backend needs the same for a
  pairing with the `transcode` right, so phase 2 adds it to the traits
  once, for both ([Their conversion](#their-conversion)).
- **Background work** that reads whole files (seek previews made here,
  chapter pictures, audio fingerprints for intro markers) is off for these
  locations, with no setting to turn it on: stricter than metered
  sources, which offer one ([sources.md](../sources.md#costs-and-limits)),
  since a whole-file read here crosses someone else's upload. Their own seek
  previews and markers are used instead where they have them.
- **Cache**: the start-of-file cache ([sources.md](../sources.md#caching))
  is on by default for these locations, unlike others, since every play
  otherwise waits on a server at the other end of the internet. It fills
  only on plays and for what's likely next, never on the scanner's
  reads, so adding a friend's library doesn't pull minutes of every
  file. The cache fills on any first read today, and `Reader::Server`
  covers both a scan's reads and streaming
  ([sources.md](../sources.md#reading-files)), so reads gain a purpose
  (scanning or playing) the cache goes by, when this is taken on.

## Matching

Their matches come as `hints`, read the way a paired server's
identification is ([federation.md](../federation.md#on-the-home-server)):

- **External ids** (TMDB, TVDB, IMDb) find or make the work, and Bosh
  fetches its metadata from its own providers, in its own language, as
  for a local file. Their titles, summaries and artwork aren't taken for
  a matched work: the household's Bosh looks the same whichever server a
  copy is on.
- **Episodes** are placed by the show's ids and their season and episode
  numbers. Where their numbering follows another order (an anime by
  absolute number, a show by DVD order), the ids of the episode itself
  are used when they have them.
- **No ids** (a title their server couldn't match, a home video, an old
  agent's GUID that names no provider): Bosh matches it itself from the
  title, year and numbers they give, as from a file name; one it can't
  match waits, unidentified, as a local file does. A home video's
  metadata (title, date, summary, picture) is taken from them, as owner's
  metadata from a paired server is
  ([federation.md](../federation.md#owners-metadata)).
- **Overrides win**: a match or an edit made on Bosh stays, whatever their
  server says later, and nothing is sent back.
- **Their rating** is kept only for a work Bosh can't match, so that age
  limits still have something to go by ([What the household
  sees](#what-the-household-sees)).

## Playback

A copy on another media server plays by the same decision as any copy
([playback.md](../playback.md)), from its probe, with one more choice:
which of two paths brings it to Bosh. Both count as one stream against
the connection's streams at once.

### The original

Bosh reads the original's bytes by ranges, as their own players do for
direct play, and everything after that is Bosh's, as for a local file:
direct play (relayed through Bosh, never a link to their server), remux or
transcode by Bosh's transcoder reading through the read proxy, its own
track and subtitle choices, burned-in image subtitles, HDR handling and
Automatic's steps between sizes.

Chosen when the original's bitrate (its peak, from the probe, where
there's one, else its average with headroom of a half) fits the path
from their server as Bosh last measured it, after what Bosh's own
uploads to players need. On the household's own server on the local
network, nearly always; on a friend's across the internet, only for what
their upload carries.

### Their conversion

When the original won't fit, Bosh asks their server to convert it, and
relays the result:

- **What Bosh asks for** is what its own decision would make for the
  player: the video codec the player takes (H.264 unless the player plays
  HEVC and their server says it encodes it), a bitrate and size from
  Automatic, within the path's measured speed, the audio codec and
  channels the player takes, and the audio track the person chose, by
  their index for it. Each server's parameters are in [The
  servers](#the-servers).
- **How it reaches the player**: Bosh's transcoder takes their stream as
  its input, through the read proxy, and copies it into Bosh's own HLS
  for the player, segment by segment. Nothing is converted twice: Bosh
  asked for what the player plays, so its transcoder only remuxes. The
  player gets the same kind of stream, session and addresses as any of
  Bosh's, and casting and the Jellyfin-compatible API work unchanged.
- **Seeking** starts their conversion again from the new place, as Bosh's
  own does. **A quality change** does too: their stream has one size, so
  Automatic's step asks them for a new one.
- **Ending**: Bosh tells their server when the play stops, or it stops
  sending, so a conversion isn't left running on someone else's
  computer.
- **No progress sent**: Bosh reports nothing that their server keeps as
  the account's place or watched mark ([Watch state](#watch-state)). It
  keeps a conversion alive by fetching it, and while paused by their
  ping, which records no place (`/Sessions/Playing/Ping`, which Jellyfin,
  Emby and Pley all answer; Plex's transcode ping). A conversion their
  server ended anyway starts
  again from the place on resume, as after a seek.

What Bosh gives up on this path, and how it's limited:

- **Tracks and subtitles**: the audio track is chosen when the stream is
  asked for; changing it starts the stream again. Text subtitles are
  fetched from their server as files (theirs extracts embedded ones) and
  given to the player as Bosh's own WebVTT, so they stay a choice, not
  burned in. Image subtitles (PGS, VobSub) must be burned in by their
  server; choosing one starts the stream again with it.
- **Seek previews**: Bosh's are made from the original, so a title played
  only this way has theirs where they make them (Jellyfin's trickplay,
  Plex's preview thumbnails), else none.
- **Their transcoder's quality and limits**: a server without hardware
  encoding may not keep up with 4K, its tone mapping is its own, and an
  owner may have turned conversion off for the account. A conversion that
  falls behind (Bosh's buffer emptying while the path has room) is asked
  for again at a lower quality, as Automatic steps down. One they refuse
  moves the play to the work's next copy where there is one; where there
  isn't, it stops with the reason, by its cause: too big for the path
  ("Sam's server won't convert this, and it's too big to stream as it
  is"), or the original refused as well ("Sam's server won't send this
  as it is or convert it").
- **A second conversion**, when a player needs something their server
  won't make (a codec it lacks, a bitrate below its floor): Bosh asks for
  the nearest it will make and converts that, the double conversion said
  as a reason. It is the last choice, after a lower quality of their own.
- **Cost to them**: it uses their processor. The connection's setting
  "Let it convert" is on by default (decided 2026-12-20), since it's what
  makes a friend's 4K play across the internet. It can be turned off for a
  friend who'd rather not, leaving the original only.

## Watch state

People's watch state, progress, ratings and lists are Bosh's, kept on
works ([catalog.md](../catalog.md#peoples-data)), whichever copy played.
Nothing is written to the other server: the account there is one for the
whole household, so a play written back would mark the friend's account
watched for everyone, or the household's old server for one person only.

Later options, each on a connection's own switch, off by default:

- **Reading theirs once**, when a connection is set up, for a household
  moving from its own old server: the account's watched marks and
  progress brought to one profile the administrator chooses. Moving in
  from Plex already does this for every Home user
  ([moving-in.md](../moving-in.md#watch-state-and-history)); this is for
  a household that keeps the old server running.
- **Writing plays back**, for an account that is one person's own (their
  user on the household's Jellyfin while the rest of the house still
  uses it): progress and watched marks reported to the other server as a
  player would: the plays of one profile the administrator names for the
  connection, and no one else's.

## The servers

Researched from each server's public documentation and source code, not
by using anyone's server (2026-12-08). What only a real server can settle
is a hand check.

| | Jellyfin | Emby | Pley | Plex |
|---|---|---|---|---|
| Account | A user there | A user there | An account there | Its owner's; an account it's shared with only if friends' shares are [supported](#open-questions) |
| Signing in | Quick Connect, or name and password | Name and password | Name and password, or a token made in Pley | Plex's PIN flow through plex.tv |
| The original | `?static=true`, ranges, no permission checked | The same | The same (its Jellyfin-compatible API) | `/library/parts/…`, ranges; "Allow downloads" to check (PLX-2) |
| Their conversion | `PlaybackInfo`, then a stream or HLS | The same | The same, by its own transcoder | Universal transcode |
| Changes | Websocket, polling, full listing for removals | The same, its own websocket path | Websocket by library, full listing | Websocket (a shared account's access to check, PLX-2), polling, full listing |
| Ids | `ProviderIds` | `ProviderIds` | `ProviderIds` (TMDB, TVDB, IMDb) | `Guid` list, or a legacy `guid` |
| Away from their network | Free | Free | Free | Needs a Plex Pass or Remote Watch Pass (PLX-3) |
| Source | Open (GPL-2.0) | Closed | Open (AGPL-3.0) | Closed |

### Jellyfin

Read from Jellyfin's source (10.11.11, the current release, and master at
`7ea2828`, which will be its next), checked back to 10.8.

- **Signing in**: as an ordinary user, never with an API key (an API key
  is an administrator's, and acts with no user). By Quick Connect where
  the server has it on, as it is by default: Bosh asks for a code
  (`POST /QuickConnect/Initiate`), the person approves it in a Jellyfin
  app where they're signed in, and Bosh trades it for the user's token
  (`/Users/AuthenticateWithQuickConnect`), so it never sees the password.
  Otherwise by name and password (`/Users/AuthenticateByName`), the
  password forgotten once the token is in hand. The token doesn't expire:
  it lasts until that user signs it out, an administrator removes it, or
  the same user signs in again from the same device id, so each
  connection keeps one device id of its own. Bosh sends
  `Authorization: MediaBrowser Client=…, Device=…, DeviceId=…, Version=…,
  Token=…`; Jellyfin's next release refuses the older `X-Emby-…` headers
  and `api_key` by default.
- **Listing**: `/UserViews` for the user's libraries; `/Items` with
  `ParentId`, `Recursive`, `IncludeItemTypes`, paged by `StartIndex` and
  `Limit`, with `Fields=ProviderIds,MediaSources,MediaStreams,DateCreated,Etag`.
  `ProviderIds` is a flat map (`Tmdb`, `Tvdb`, `Imdb`, and others). Only
  what the user may see is listed: their libraries, under their age
  limit. The `/Users/{id}/…` forms still answer but are obsolete since
  10.9.
- **The original**: `/Videos/{id}/stream?static=true&MediaSourceId=…` (and
  `/Audio/{id}/stream?static=true`) answers the file with ranges. It
  checks no permission at all: not the user's library access, not
  `EnableMediaPlayback`, and not `EnableContentDownloading`, which guards
  only `/Items/{id}/Download` (and logs a download there). The playback
  switch is only reported, as each item's `PlayAccess`. So Bosh enforces
  it itself: it reads only items the user's own listings gave it, and
  plays nothing from a user whose policy has `EnableMediaPlayback` off or
  an item whose `PlayAccess` isn't `Full`. It never uses `/Download`.
- **Their conversion**: `POST /Items/{id}/PlaybackInfo` with a device
  profile that asks for what Bosh's decision wants and
  `MaxStreamingBitrate`, then the HLS it answers (`master.m3u8` with
  `VideoCodec`, `AudioCodec`, `VideoBitRate`, `AudioBitRate`, `MaxWidth`,
  `MaxHeight`, `AudioStreamIndex`, `SubtitleStreamIndex` and
  `SubtitleMethod`, `SegmentContainer`, `PlaySessionId`, `StartTimeTicks`),
  or the same as one stream (`/Videos/{id}/stream.mkv` without `static`),
  which suits Bosh's transcoder reading it as input. The user's policy
  decides whether it converts: without `EnableVideoPlaybackTranscoding`
  it only copies, and `PlaybackInfo` says so. Their bitrate limit for
  users away from home applies through `PlaybackInfo`, never to the
  original. A conversion stops 10 seconds (one stream) or 60 (HLS) after
  its last request, and Bosh ends it at once with
  `DELETE /Videos/ActiveEncodings`; no play reports are needed to keep it
  running.
- **Changes**: the `/socket` websocket sends every signed-in user
  `LibraryChanged` (at most every 30 seconds by default) with the ids
  added, changed and removed; added and changed are filtered to what the
  user sees, removed aren't, so a removed id Bosh doesn't know is
  ignored. The message has only ids: Bosh fetches those items. Polling
  uses `MinDateLastSaved`. Jellyfin keeps no record of removals, so a
  full listing of ids (no fields, no pictures: cheap) is compared every
  6 hours, and on reconnecting. Capabilities: `Push`, with `ListOnly` as
  the fallback.
- **Subtitles and the rest**: external and embedded subtitles listed in
  `MediaStreams`, fetched as text in any format Bosh reads at
  `/Videos/{id}/{source}/Subtitles/{index}/Stream.{srt,vtt,ass}` (theirs
  extracts embedded ones), fonts as attachments, pictures at
  `/Items/{id}/Images/{type}` (for a work Bosh can't match), trickplay
  tiles, chapters, and intro and credits markers from `/MediaSegments`
  (10.10 and later).
- **Stability**: the API has no version in its routes; `/System/Info/Public`
  gives the server's version, and each server serves its OpenAPI document
  (`/api-docs/openapi.json`, also at api.jellyfin.org). Routes move between
  releases (10.9 moved the per-user ones), with the old ones kept a while.
  The backend is tested against the current and the previous release.
- **License**: GPL-2.0. Bosh talks to it over HTTP and takes none of its
  code, so nothing follows from it.

### Emby

Jellyfin is a fork of Emby 3.5 (2018); Emby's server has been closed
source since 3.6. From Emby's API documentation (dev.emby.media) and its
Premiere pages; Emby's own behavior wasn't read from source, so what's
said here is checked against a real Emby before it's built.

- **Most is shared**: the item answers, `ProviderIds`, `MediaSources` and
  `MediaStreams`, `PlaybackInfo`, the HLS and stream routes,
  `?static=true`, subtitles, pictures, `ActiveEncodings` and the play
  reports.
- **What differs**: the header (`X-Emby-Authorization: Emby …`, with the
  token in `X-Emby-Token`); the routes, per user (`/Users/{id}/Views`,
  `/Users/{id}/Items`), with an optional `/emby` prefix; the websocket
  (`/embywebsocket`); no Quick Connect, so name and password; intro
  markers as chapters instead of media segments; seek previews as BIF
  files instead of tiles; device profiles that have drifted apart.
- **Emby Premiere**, Emby's subscription, gates hardware conversion, tone
  mapping, the DVR, downloads and the one-minute limit in Emby's own apps;
  conversion in software isn't gated, and neither remote streaming nor
  other apps using the API are mentioned. So Bosh needs no Premiere on
  their server; without it, their conversions are slower.
- **Whether the original needs a token** on Emby isn't known; Bosh sends
  it anyway.
- **One backend or two**: one, with an Emby dialect. The dialect is the
  header, a table of routes, the websocket's path, what's checked for
  before use (Quick Connect, media segments, trickplay), and the device
  profile's shape. Which one is answering is read from
  `/System/Info/Public` (Jellyfin calls itself `Jellyfin Server`), and
  Pley, which answers as Jellyfin, takes the Jellyfin dialect. Pley is told
  apart by its own public `/api/server`, which answers its name and
  version at the same address, for what differs on it: file ids from
  names, and polling by full listing. Where that doesn't answer, it's
  read as Jellyfin.
- **Terms**: Emby publishes its API for other apps to use; no terms
  for them were found beyond its general terms of service.

### Pley

Pley is where Bosh started: Bosh brings over its transcoder and much of its
design ([PLAN.md](../../PLAN.md#reused-from-pley)), and both are AGPL-3.0.
Reading Pley over HTTP takes none of its code, so the license asks
nothing here. Pley has three APIs: its own (`/api`), a Jellyfin-compatible
one and a Plex-compatible one for tools (its `docs/API.md` and
`docs/COMPATIBILITY.md`, checked at upstream `89410d56`).

- **Through its Jellyfin-compatible API** (decided 2026-12-20): Pley answers as
  `Jellyfin Server` with `/Users/AuthenticateByName`, `/UserViews`,
  `/Items` with `ProviderIds` (`Tmdb`, `Imdb`, `Tvdb`), the file with
  ranges at `/Videos/{id}/stream?static=true`, HLS from its own transcoder
  through `PlaybackInfo` and `master.m3u8`, subtitles by `DeliveryUrl`,
  trickplay, `MediaSegments` for intro and credits, and `LibraryChanged`
  on `/socket` (by library, not by item). So the Jellyfin backend reads
  it, with a small Pley variant for what differs (file ids from names,
  and polling by full listing, as [Emby](#emby) says), and tests against
  it. An account with
  two-step sign-in can't sign in with its password there; it makes a
  token for other apps in Pley's Account, which the setup takes instead.
  Pley's ids are keyed with its `secret.key`: a Pley given a new one
  gives every item a new id, which reads as everything removed and added,
  and fingerprints put the copies back on their works
  ([catalog.md](../catalog.md#grouping-files-into-copies)).
- **Through its own API**: fuller (Live TV, audiobooks, markers and files
  in one item's answer, `tmdb_id` and `imdb_id`, Server-Sent Events by
  library, the original at `/api/files/{id}/stream` with ranges), but
  hard for a server to sign in to. Apps by other publishers sign in only
  by OAuth 2.1, off until Pley's administrator allows them, with a client
  ID that is an HTTPS address on a public domain and return addresses on
  that host or loopback; the device-code flow that would suit a server is
  Pley's own apps' only. A Bosh at a home address has no return address
  Pley would take. The password sign-in (`/api/auth/login`) is the web
  app's, not for other apps.
- **Its Plex-compatible API** is for tools, with no playback
  ([plex.md](../plex.md) is Bosh's own of the kind); not a way in.

So Pley is read through the Jellyfin backend, not its own API. That one is
worth it later only for Live TV and audiobooks, and only once Pley lets a
server sign in: the device-code flow opened to other publishers' servers
would be enough. Ask Pley for it only when someone wants Pley's Live TV in
Bosh. What its Jellyfin-compatible API doesn't offer (Live TV, audiobook
libraries, `MinDateLastSaved`) isn't read from Pley until then.

### Plex

From Plex's published OpenAPI document for the media server
(developer.plex.tv, API version 1.2.5), its support articles and terms,
`python-plexapi`, and other apps' reports. Plex's server is closed source.

- **Signing in**: Plex's PIN flow with plex.tv, as moving in signs in
  ([moving-in.md](../moving-in.md#the-steps)). Plex now recommends its JWT
  form: the app keeps an Ed25519 key, and tokens last 7 days, renewed by
  signing a nonce with that key. The older PIN flow's tokens don't expire
  on a schedule. Bosh uses the JWT form, its key kept as a secret.
  `GET https://plex.tv/api/v2/resources` lists the servers the account
  owns or is shared, each with a token for that server and its addresses
  (local, remote, relay, and HTTPS on `*.plex.direct`). plex.tv is needed:
  the server checks a shared account's token and passes against it, so a
  connection with plex.tv out of reach works only as long as the server's
  cache does.
- **Listing**: `/library/sections`, then each section's
  `/library/sections/{id}/all`, paged by `X-Plex-Container-Start` and
  `-Size` (Plex warns a server may page differently, so the answer's own
  counts are read), with `includeGuids=1` for the `Guid` list
  (`tmdb://`, `tvdb://`, `imdb://`) that items matched by Plex's current
  agents carry; an item on a legacy agent has one `guid`
  (`com.plexapp.agents.imdb://tt…`), parsed for its id. Each item has
  `Media` (one per version) with `Part`s (files) and their `Stream`s.
  A share's restrictions (by rating or label) are applied by the server:
  what they hide never comes back. Whether a shared account sees a part's
  path isn't settled, so Bosh doesn't use it.
- **The original**: `GET /library/parts/{part}/{changestamp}/{file}`, with
  ranges, after a `/decision` call that reserves the bandwidth (without
  it the server may answer `503`, or `509` when the owner's upload limit
  leaves no room). Plex documents its `403` as for a client that "requested
  download" when the owner forbids downloads, and download mode is the
  `download=1` parameter, so Bosh never sends it. In 2021 Plex enforced
  "Allow downloads" on direct play for shared accounts and backed it out
  a release later; whether it holds today is **PLX-2**.
- **Their conversion**: `/video/:/transcode/universal/decision` then
  `start` with `path=/library/metadata/{id}`, `protocol=http` (one stream,
  for Bosh's transcoder to read) or `hls`, `directPlay=0`,
  `directStream=1`, `videoBitrate`, `peakBitrate`, `videoResolution`,
  `mediaIndex`, `partIndex`, `offset`, `audioStreamID`,
  `subtitleStreamID` and `subtitles=burn|sidecar|none`, and the codecs
  Bosh wants in `X-Plex-Client-Profile-Extra` (`add-transcode-target`).
  Plex asks players to report `/:/timeline` every 10 seconds, but those
  reports set the account's place and watched mark, so Bosh doesn't send
  them: it keeps the conversion alive with
  `/video/:/transcode/universal/ping` and ends it with `…/stop`. Whether
  a conversion keeps running without timeline reports is noted in PLX-3.
  The owner's remote quality limit and upload setting can refuse the
  original and force this path.
- **Changes**: the notifications websocket (`/:/websockets/notifications`)
  sends `timeline` entries (a state of 9 is a removal); whether a shared
  account may open it isn't settled, so the backend tries it and polls
  without it, with `addedAt>=` and `updatedAt>=` on each section and a
  full listing of ids every 6 hours for removals.
- **Subtitles and the rest**: external subtitles at
  `/library/streams/{id}`; embedded text ones come as sidecars only
  through a conversion (`subtitles=sidecar`), so on the original path Bosh
  reads them from the file as it does any; pictures at
  `/library/metadata/{id}/thumb` and `/photo/:/transcode`; markers
  (`includeMarkers=1`) for intro and credits; chapters
  (`includeChapters=1`).
- **Stability**: Plex published the server's API under Apache-2.0 in 2025,
  versioned by the `X-Plex-Pms-Api-Version` header, with a changelog but
  no promise of stability. It leaves out plex.tv (sign-in, resources),
  stopping a conversion, `includeGuids` and `includeMarkers`, which Bosh
  uses as `python-plexapi` does. Plex says it doesn't review or endorse
  other developers' tools.

**Remote playback needs a pass.** Plex's support article ("Requirements
for remote playback of personal media", updated 2026-04-10) says that
since 2025-04-29, playing personal video "when not on the same local
network as the server" needs one of: the server's owner with Plex Pass
(which covers everyone the server shares with), the viewer's account with
Plex Pass, or the viewer's Remote Watch Pass (that account and its managed
users). "Remote" is "any time that the player app cannot make a connection
to the Plex Media Server on the same subnet of the same local network";
a connection it can't tell is local (a VPN, another subnet, a container
without host networking) counts as remote. Music in Plexamp and photos
are exempt. The article lists Plex's own apps and says "eventually all
apps and platforms will be affected".

What others report since:

- **It covers other apps.** Infuse's developer, quoting Plex in
  September 2026: users of "a third-party app like Infuse" need a pass
  too. A Plex employee, to the press in November 2025: it reaches "any
  third-party clients using the API to offer remote streaming in 2026".
- **The server enforces it.** In Plezy's issue tracker (September 2026),
  the server's log shows a shared account's part request marked `(WAN)`
  and refused `403` at once, while browsing on the same connection still
  works. Servers newer than 1.42.2 have the check, turned on from plex.tv.
  It decides by the address the request comes from, and
  `X-Forwarded-For`.
- **Nothing exempts a server reading another**: Bosh is one more client.

So: the household's own Plex, with Bosh on the same subnet, needs no
pass. Setup refuses one away from the local network, as Plex may refuse
to play from there without a pass. One on the local network that Plex
still counts as remote, as above, may be refused at play all the same. A
friend's Plex across the internet works only if the friend has Plex
Pass, or the account Bosh signs in with has Plex Pass or a Remote Watch
Pass. Whether the refusal covers conversions too (very likely) is part
of **PLX-3**. Bosh never works around it: not by hiding where its
requests come from, and not by asking the owner to list Bosh's network
as local. Plex's terms forbid circumventing its security mechanisms, and
it would cost the account. A friend's server reached over a network both
run as one (a shared tailnet) is the friend's call, not a feature.

**Plex's terms** (revised 2025-10-30) allow other apps that talk to Plex
("Interfacing Software"), with duties on their developer. Three of the
things a user agrees not to do bear on this:

- (a) "use the Plex Solution to create any service, software … that
  performs substantially the same functionality as the Plex Solution".
  Bosh, fed by Plex, is a media server like it. The clause binds the
  user, and Plex can act on their account.
- (c) use it "for the benefit of any third party". A friend's share is
  for the friend's account; Bosh showing it to the whole household reads
  against this.
- (e) "disable, circumvent … any security device, mechanism, protocol",
  as above.

Plex's license is also "personal (non-commercial)". Neither PLX check can
settle the terms. The owner decided on 2026-12-20 to read only the
household's own Plex, during a move; friends' shares wait for a later
decision ([Open questions](#open-questions)).

## What the household sees

- **Where**: their libraries' titles show in the Bosh libraries the
  administrator put them in, merged with the rest or in libraries of
  their own, as a paired server's are. A work with copies in both is one
  work.
- **Whose server**: setup asks whether the server is the household's own
  or a friend's. For the household's own, each of their libraries comes
  with the Bosh library of the same kind already chosen, merged. For a
  friend's, it comes with a library of its own already chosen, and one
  short line under the choice says what merging means: "Merged, it shows
  to everyone who sees Movies." Either way the administrator may choose
  the other. Setup for Plex takes only the household's own server, on the
  local network ([Plex](#plex)); if friends' Plex shares are added, a
  library of its own is their only choice.
- **A library of its own for a friend's share** is marked as one when
  it's made, and a marked library isn't part of "all" in profiles'
  libraries limit: setup asks which profiles see it, none chosen to
  begin with, and only those named do, with administrators, who see
  every library. The mark stays with the library, through moves, renames
  and locations added to it, until an administrator clears it in the
  library's settings; it isn't set on a library made for the household's
  own server, nor on an existing library a friend's share is merged into,
  which keeps its own access. This changes the libraries limit
  ([accounts.md](../accounts.md#limits)) and the catalog's access check
  ([catalog.md](../catalog.md#access)), where "all" now means every
  library but marked ones, with the test that holds the queries alike.
- **A friend's copy next to a local one**: merged or not, a work with a
  copy on a Bosh disk and one on a friend's server is one work, and
  playback prefers the local copy, as it prefers a local copy to any
  remote one ([playback.md](../playback.md#choosing-a-copy)). A profile
  sees only the copies in libraries it may see
  ([catalog.md](../catalog.md#access)), so one that doesn't see the
  friend's library sees the work and plays its local copy, never the
  friend's. When the friend's library is merged, every profile that sees
  the library may play either, by playback's usual order: the local copy
  unless the person picks the friend's, chose its edition before, or
  playback's order ranks it first (the local copy offline, or needing its
  video converted where the friend's doesn't).
- **Labels**: a copy's details say where it is and how it plays, as for a
  paired server ("From Sam's Jellyfin, direct", "… converted by Sam's
  Jellyfin"), with the connection's name, which the administrator gives
  it. Their server's own name is the default.
- **Setting up** is an administrator's, in Settings → Libraries, as a
  location on another server (decided 2026-12-20: it is a library's source,
  as a folder is): choose the kind, give the address (or, for Plex, sign in
  and choose one of the account's own servers), sign in, then choose where
  each of their libraries goes. The connection itself, its health and its
  token show in Settings → Connections with the rest. Servers stays for
  Bosh pairings, whose sharing and limits are a different thing.
- **Offline**: their server is off, unreachable, or the account was
  removed: the connection's health says so
  ([integrations.md](../integrations.md#health)), its copies show
  unavailable and nothing is removed, as for any source
  ([sources.md](../sources.md#health)). A copy taken out of what the
  account sees comes through the next listing as removed. A token
  refused (the friend stopped sharing, changed the password, or signed
  every device out) is offline with its own reason, and asks an
  administrator to sign in again; administrators get a notification.
- **Limits**: a profile's limits apply on top of what the account may see
  ([accounts.md](../accounts.md#limits)): libraries, age limits (by
  Bosh's own metadata for a matched work, else by the rating their
  server gives), labels, streams at once, and conversion. What the
  account may not see never reaches Bosh at all.
- **Their limits**: their server limits the account (Plex's per-share
  limits and remote quality, Jellyfin's and Emby's streams at once and
  bitrate limit). Bosh can't see all of these, so a connection has its
  own setting for streams at once, counted across every profile, which
  the administrator may change. For a friend's server it is 1 by default
  (decided 2026-12-20), so Bosh never takes more of someone else's server
  than one person watching would. For the household's own it starts higher
  (decided 2026-12-24; how high is chosen when it's built). A play past it
  tries the next copy or says the server is busy. A refusal from their server is read the same way.
- **Speed**: Automatic measures the path to the player as for any copy,
  and the path from their server too, from the last plays' throughput, so
  it chooses between the original and their conversion before a first
  stall ([Playback](#playback)).

## Security

- **Tokens are secrets**: a connection keeps the token their server gave,
  stored as connections' secrets are, sealed with `secret.key`, never
  returned by the API, logged, exported or shown
  ([integrations.md](../integrations.md#settings-and-secrets)). Today a
  connection's secrets are only what an administrator sends; these
  backends get theirs from a sign-in (Quick Connect, Plex's PIN) and Plex
  renews its every 7 days, so the integrations layer gains a way for a
  connection to replace its own secret, sealed the same way, the old one
  kept until the new one is written. Bosh
  keeps no password: a Jellyfin, Emby or Pley password is used once to
  get a token and forgotten. Moving in from Plex, which is apart from
  these sources, takes no password either: it keeps Plex's token in
  memory only, then forgets it ([moving-in.md](../moving-in.md#security)).
- **Never to players**: every address that reaches their media carries
  the token, so players and the transcoder read through Bosh, and a
  player's address names only Bosh ([How it fits](#how-it-fits-the-source-layer)).
  Their converted stream is relayed, its playlists rewritten to Bosh's
  own addresses.
- **Addresses** go through `OutsideClient`
  ([integrations.md](../integrations.md#outside-requests)): a connection
  set up with a public address reaches public addresses only, even when a
  name later resolves to the local network, and is never redirected
  there; one set up with a local address (the household's own server)
  may reach the local network. Plex's `plex.direct` names resolve to
  whatever address the server reports, private ones included, so for
  Plex the reach follows the connection the administrator chose, not the
  name: for the household's own server, always a local one.
- **TLS**: HTTPS, with certificates checked, for any public address; plain
  HTTP only on a private address, as single sign-on allows
  ([accounts.md](../accounts.md#single-sign-on)). A certificate that
  doesn't check is refused, never skipped; a server on the local network
  with its own certificate is reached over HTTP or given a name with a
  real one.
- **Untrusted input**: everything they send is bounded and checked as
  outside input is ([federation.md](../federation.md#limits)): page sizes,
  names and ids, pictures by content, subtitles in the formats Bosh reads,
  playlists at most a set size and naming only their own server.
- **Least privilege**: Bosh asks only for what a player needs. It never
  uses an administrator's account or key where a user's will do, and the
  setup says so when the account it signs in with is an administrator
  there. The household's own Plex is an exception by decision
  ([The direction](#the-direction)): Bosh signs in as its owner, so the key
  and tokens it keeps reach the owner's Plex account, and the setup says so.

## Another Bosh

Bosh has a Jellyfin-compatible API ([jellyfin.md](../jellyfin.md)), so a
Jellyfin backend could read another Bosh. Pairing stays the way between
two Bosh servers:

- **More than a player sees**: the change feed with removals and a
  cursor that survives restores, fingerprints and full probes, owner's
  metadata, and grants for direct links
  ([federation.md](../federation.md)). The Jellyfin-compatible API gives a
  player's view: names, streams, and a decision made for the player.
- **Reaching it**: pairing dials by key over iroh, through home routers,
  with no port forward and no address; the Jellyfin backend needs an
  address reachable from Bosh.
- **Sharing chosen by the source**: a pairing's sharing, rights and limits
  are the source server's, with Live TV; the Jellyfin backend borrows one
  person's account for the whole household.

So when the backend finds Bosh at the other end (Bosh's own API answers
at the address, since its Jellyfin-compatible API calls itself Jellyfin),
setup stops and offers pairing instead: "This is a Bosh server.
Pair with it instead."

## Order to build them

After phase 2, in this order, each its own pull request:

1. **Jellyfin, the smallest useful version**: one crate,
   `sources-mediaserver`, with the `jellyfin` integration, and with it
   the libraries limit's marked libraries ([What the household
   sees](#what-the-household-sees)), since a friend's share needs them.
   Signing in by Quick Connect or password; movies and shows; the original only, by
   ranges, with Bosh's own decision; changes by polling and the full
   listing every 6 hours (on Pley, which has no `MinDateLastSaved`, the
   full listing every 15 minutes until step 3); matching by `ProviderIds`;
   watch state on Bosh's side; the connection's streams at once. Tested
   against
   Jellyfin in CI and against Pley. This alone serves the household's
   own Jellyfin, or Pley, on the local network, where the original
   nearly always fits, and a friend's with a fast upload.
2. **Their conversion**, through the trait method phase 2 adds for the
   `server` backend: Jellyfin's `PlaybackInfo` and stream, subtitles as
   files, their seek previews and markers. This is what makes a friend's
   server across the internet work for 4K and remuxes.
3. **The websocket**, for changes within a minute instead of at the next
   poll.
4. **Emby**, as the dialect, once checked against a real Emby (EMB-1 in
   [Testing](#testing)). Little code once Jellyfin works; built when
   someone asks for it.
5. **Plex**, for the household's own server during a move: a backend of its
   own (the `plex` integration), reusing moving in's Plex client and sign-in
   ([moving-in.md](../moving-in.md#the-steps)). Friends' shares are most of
   what people ask of Plex, and the most at risk from Plex's own rules
   ([Plex](#plex)), so they're [decided apart](#open-questions), after PLX-2
   and PLX-3.
6. **Later options**: reading their watch state once, and writing plays
   back ([Watch state](#watch-state)); music and audiobook libraries;
   Pley's own API if it lets a server sign in.

Pley needs no step of its own: step 1 covers it.


## Testing

- **In CI**: Jellyfin's official container (current and previous
  release) set up by a script with a user, a movie library and a show
  library of short generated files; the backend signs in, lists, matches,
  plays the original with seeks, and sees an added and a removed file by
  polling and (step 3) by the websocket. A user without
  `EnableMediaPlayback` plays nothing. The same suite against Pley's
  container, through its Jellyfin-compatible API. The shared
  conformance suite for sources (`sources_api::conformance`) passes.
- **Access**: a friend's library of its own, marked, is unseen by a
  profile on "all" and seen by one named; a work with a local copy and a
  copy in that library offers the unnamed profile only the local copy;
  a friend's library merged into Movies follows Movies' access.
- **A fake** for each server, for what CI can't set up: their server
  going away mid-play, a refused token, a page past the size limits, a
  playlist naming another host.
- **By hand** (in [hand-checks.md](../hand-checks.md), once built): a
  friend's Jellyfin across the internet on a slow upload, choosing their
  conversion and falling back; the household's own Plex on the local
  network, and Plex shared from another account if friends' shares are
  supported.
- **PLX-2 and PLX-3** come before friends' Plex shares only: the owner
  decides on those from their results. Reading the household's own Plex
  doesn't wait for them. They're in
  [hand-checks.md](../hand-checks.md#outside-services).
- **EMB-1** (before Emby is built): a real Emby, free and with Premiere,
  signed in as an ordinary user; the original read by ranges with and
  without the token; `PlaybackInfo` and HLS with the parameters above;
  `/embywebsocket`'s `LibraryChanged`.

## Open questions

The owner answered these on 2026-12-20, each as recommended:

- **Plex's terms**: Plex only for the household's own server during a move.
  Friends' shares are decided after PLX-2 and PLX-3, and then go only into a
  library of their own ([Plex](#plex)).
- **Where it's set up**: in Settings → Libraries, with the connection under
  Connections ([What the household sees](#what-the-household-sees)).
- **Letting them convert, and streams at once**: their server converts by
  default, 1 stream at once ([Their conversion](#their-conversion),
  [What the household sees](#what-the-household-sees)). Since 2026-12-24,
  the 1 is for friends' servers, and the household's own starts higher.
- **Pley**: through its Jellyfin-compatible API, not its own
  ([Pley](#pley)).
- **Kinds**: movies and shows first ([The direction](#the-direction)).

Still open, for the owner:

- **Friends' Plex shares**, once PLX-2 and PLX-3 are in. Plex's terms bind
  the account Bosh signs in with, the household's own, and Plex can act on
  it. Clause (c), on "the benefit of any third party", reads against a
  friend's share merged for the whole household, which is why one would go
  only into a library of its own. If the owner
  finds the checks' results or the terms too much, leave friends' shares
  out. If they're supported, setup says
  plainly that a friend's share uses the friend's goodwill and Plex's
  terms.
