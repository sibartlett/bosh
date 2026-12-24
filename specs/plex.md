# Plex-compatible API

Status: **draft**. Expect changes; the Plex-compatible API isn't
implemented yet. Built, when moving in: [Plex collections that are box
sets](#plex-collections-that-are-box-sets).
Meets PLEX-1 to PLEX-5 in the [overview](overview.md#plex-compatible-api-plex).
Starts from Pley's Plex-compatible API (its `plex` module and the Plex part
of its COMPATIBILITY.md), checked against Plex's published OpenAPI
document ([developer.plex.tv](https://developer.plex.tv/)).

For tools, not players. Kometa, Tautulli, `python-plexapi` scripts and
tools like them take a Plex server's address and a token; this API lets
them work against this server. Players use the
[Jellyfin-compatible API](jellyfin.md) instead: Plex's own apps find
servers through plex.tv, which this server never uses.

Contents: [Shape](#shape) · [Reaching it](#reaching-it) ·
[Tokens](#tokens) · [Formats](#formats) · [Ids](#ids) ·
[What maps to what](#what-maps-to-what) · [Kometa](#kometa) ·
[Editing](#editing) · [Searching and filtering](#searching-and-filtering) ·
[Collections and hubs](#collections-and-hubs) ·
[Plex collections that are box sets](#plex-collections-that-are-box-sets) ·
[Sessions, history and notifications](#sessions-history-and-notifications) ·
[Tautulli](#tautulli) · [Not offered](#not-offered) ·
[Testing](#testing) · [Errors](#errors) · [Limits](#limits) ·
[Security](#security) · [Open questions](#open-questions)

## Shape

- A crate of its own, `plex`, built on the same internal interfaces as the
  server's own API and the `jellyfin` crate (`catalog`, `playback`,
  `accounts`), never on either API's crate. Its routes translate Plex's
  requests into the server's terms; the rules are the server's.
- The server's own API never takes a field or a behavior only because
  Plex has it. What Plex has that the server lacks is either made from
  what the server has, or refused plainly ([Not offered](#not-offered)).
- **Plex's OpenAPI document** is the reference for routes, fields and
  types: the crate's types are generated from it where they fit, and CI
  checks every answer the tests get against it. What tools rely on beyond
  the document (found by Pley's Kometa tests) is written here and tested.
- Off by default; an administrator turns it on under Settings → Other apps
  ([web.md](web.md#administration)).

## Reaching it

- **On the server's port**: a request with Plex's headers
  (`X-Plex-Token`, `X-Plex-Client-Identifier`, …) or `X-Plex-Token` in its
  query, or a path only Plex's API has (`/identity`,
  `/library/sections/…`, `/:/…`, `/status/sessions`, `/hubs/…`), goes to
  it. A path the Jellyfin-compatible API or the web client also has goes
  to Plex's only with Plex's headers.
- **On a port of its own**, optionally (32400, Plex's), for tools that
  assume it. Off unless turned on.
- Answers are never pages: `Content-Security-Policy: default-src 'none';
  sandbox`, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`,
  `X-Robots-Tag: noindex, nofollow`.

## Tokens

- Only **tool tokens** made for this API (Apps and devices → New token,
  [accounts.md](accounts.md#apps-and-tools)): no name-and-password sign-in,
  no plex.tv. A token is for one profile, with its limits.
- Scopes, as accounts.md has them: `library` always; `play` to set the
  profile's ratings and watched marks; `manage` to edit metadata, artwork,
  collections and hubs, read files' paths and stop sessions
  (administrators' profiles); `activity` to see everyone's sessions and
  history (administrators' profiles). Kometa wants `manage` and
  `activity`; Tautulli `activity`.
- Tools send the token to plex.tv as they would a Plex one (Tautulli
  does), so the docs say to limit each token to the tool's address, as
  tool tokens can be ([accounts.md](accounts.md#apps-and-tools)).

## Formats

- XML `MediaContainer`s by default; JSON in the same layout with
  `Accept: application/json`.
- Paging by `X-Plex-Container-Start` and `X-Plex-Container-Size`, as
  headers or query parameters, over the catalog's keyset pages; containers
  report `size`, `totalSize` and `offset`.
- Paths with `/:/` segments and trailing slashes as tools send them.
- `/identity` and `/` report a Plex Media Server version current tools
  accept, kept current as they move, and the server's
  `machineIdentifier` (derived from its server id).

## Ids

Plex's keys are integers, and `python-plexapi` reads them as numbers;
the catalog's ids are UUIDv7. So:

- Each work, collection, playlist, file, person and library gets a
  **Plex key**: an integer from one counter, given the first time this API
  shows it and kept for as long as the thing exists, in a table of its own.
  Keys are never reused.
- `ratingKey` is a work's, collection's or playlist's key;
  `librarySectionID` a library's; media and parts a file's; a stream id is
  the file's key × 10,000 + the stream's index.
- Collections and playlists are reached under `/library/metadata/{key}`
  as tools reach them, and under `/library/collections/{key}` and
  `/playlists/{key}`.
- **GUIDs**: `plex://<type>/<key>`, and with `includeGuids=1` the ids the
  catalog knows as `imdb://`, `tmdb://`, `tvdb://` and `mbid://`; the
  `guid` filter finds works by them.

## What maps to what

| The server | Plex |
|---|---|
| Library `movies`, `shows`, `music`, `videos` | Section of type `movie`, `show`, `artist`, `movie` (home videos as Plex's "Other Videos") |
| Library `audiobooks`, `podcasts` | Not listed: Plex has no such sections |
| Movie, show, season, episode | `Video` (`movie`, `episode`), `Directory` (`show`, `season`) |
| Artist, album, track | `Directory` (`artist`, `album`), `Track` |
| A work's copies | `Media` elements, each with its `Part`s; `editionTitle` from the edition |
| A `.strm` copy | A `Part` with the `.strm` file's path; the address it holds is never given |
| Collection | Collection (`type=18`), `smart` with its rule as `content` |
| Playlist | Playlist |
| Labels | `Label` |
| Edited fields | `Field` elements with `locked="1"` |
| Watched, progress, rating | `viewCount`, `viewOffset`, `userRating` (0 to 10) |
| Intro and credits markers | `Marker` with `includeMarkers=1` |
| Seek previews | Not offered ([below](#not-offered)): parts carry no `indexes` attribute |
| Credits | `Role`, `Director`, `Writer`, `Producer` |
| A profile's library order | Sections' order |

## Kometa

Kometa is the tool this API exists for first: collections from lists
(IMDb, Trakt, Letterboxd, TMDB, MDBList), overlays, artwork and
metadata, run on a schedule. Set up with the server's address and a tool
token with `manage` and `activity` under `plex:` in its `config.yml`.

- **Collections** it makes are the catalog's collections, manual or
  smart (its smart filters become [smart rules](catalog.md#smart-rules),
  as moving in translates Plex's), with its labels, sort, artwork and
  summary.
- **Hubs**: `visible_home` and `visible_library` put collections on Home
  and the library's home ([Collections and hubs](#collections-and-hubs)).
- **Overlays**: Kometa draws badges on posters and uploads them; the
  server keeps the uploaded poster as the work's chosen artwork, keeping
  Kometa's overlay mark in it so Kometa knows its own work, and can give
  the original back when Kometa removes the overlay.
- **Box sets** aren't collections here ([catalog.md](catalog.md#box-sets)),
  so Kometa's `franchise` collections don't fight the server's: they're
  collections like any it makes, beside the box sets, and the server has
  no setting to turn box sets off for them. This API doesn't offer box
  sets: Plex has no such kind, and offering them as collections would
  hand Kometa collections it didn't make and would try to sync.
- **Asset folders**: Kometa reads where files are to find its asset
  folders, so with `manage` the token sees files' paths. Paths of files
  on source servers and `.strm` addresses are never given.
- What Kometa does through plex.tv (watchlists, sharing playlists to
  friends, Plex Pass features) doesn't work, and its docs say so.

## Editing

With `manage`, as `python-plexapi` (and so Kometa) sends edits:

- **Fields**: `title`, `titleSort`, `originalTitle`, `year`, `summary`,
  `tagline`, `studio`, `contentRating`, `originallyAvailableAt`, with
  `.value` and `.locked`. An edit is an override at the owner's rank
  ([catalog.md](catalog.md#where-values-come-from)); `field.locked=0`
  gives the field back to the providers. Up to 5,000 works per request.
- **Tags**: `genre`, `label` and `collection`, added and removed as
  `genre[0].tag.tag=` and `genre[].tag.tag-=` send them; a `collection`
  tag adds the work to the collection of that name in its library, made
  when missing.
- **Artwork**: an upload in the body, or an address (`?url=`) on the hosts
  Kometa's images come from: TMDB, TheTVDB, TVmaze, fanart.tv, the Cover
  Art Archive, ThePosterDB and `raw.githubusercontent.com`. Other
  addresses answer `400`, so a tool can't send the server into its own
  network. Pictures are re-encoded, at most 25 MiB, keeping only Kometa's
  overlay mark.
- **Collections**: title, sort title, summary, labels, artwork, sort
  (`collectionSort`), items added, removed and moved; made and deleted.
- **Ratings** (with `play`): `userRating` is the token's profile's own.
- Anything else (critics' and audience ratings, credits, added dates,
  collection modes) answers `400` naming it, and nothing of that request
  is applied.

## Searching and filtering

`/library/sections/{id}/all` and its relatives take Plex's types, sorts,
filters and operators, translated into the catalog's listings, with
`includeMeta=1` describing them as `python-plexapi` checks searches
against:

- strings, numbers, dates (absolute or relative, `-30d`), tags, people,
  booleans (`unwatched`, `inProgress`) and `guid`, with Plex's operators,
  their `=` encoded in the key as Kometa sends it;
- `and`, `or`, `push` and `pop` for groups, eight deep at most;
- what Pley couldn't filter by and this catalog can: `hdr`, `dovi`,
  `resolution` (including `episode.resolution` on shows), audio and
  subtitle languages, `editionTitle`, `country`, `network`, filters on
  ancestors and descendants;
- a filter the catalog can't apply answers `400` naming it, never the
  whole library, since a tool acting on what it finds would act on
  everything.

## Plex collections that are box sets

Plex makes a collection for each TMDB collection its movies are in, and
tools make them as franchises. Here those are box sets
([catalog.md](catalog.md#box-sets)), made from the films' own metadata
whatever Plex had. So a move from Plex
([moving-in.md](moving-in.md#the-librarys-care)):

- **Matches** a Plex collection to a box set when every work it holds is
  a film of that one box set here, and it holds at least two. Its name
  doesn't count: Plex's and TMDB's can differ, and a collection named for
  a series that holds other works is something people made.
- **A match isn't brought at all**: the box set stands for it, with
  TMDB's name, summary and pictures, and the report lists it among those
  that came as box sets. Nothing of the Plex collection comes along: not
  its poster, its title or summary, nor its place on a row (a box set is
  never a row), as the migration keeps nothing of the old ones
  ([catalog.md](catalog.md#from-collections-to-box-sets)). A collection
  the move made before it halted, when the films weren't known as the
  set's yet, goes as the move goes on, unless it was changed here, is on a
  row, or a smart collection or playlist names it.
- **Not a match**: a collection holding other works too, or only one film
  of the set, comes as an ordinary collection. A collection a tool keeps
  (Kometa labels its own) always comes as a collection, so the tool finds
  it when it next runs here.
- **Smart ones** never match: a rule is something people made.

## Collections and hubs

- Collections are listed by section, filtered by title and label, sorted
  by title or dates, as Kometa finds the ones it made by label.
- The server's built-in collections stand for Plex's built-in rows and
  aren't listed as collections; `/hubs/sections/{id}/manage` lists them by
  Plex's identifiers (`movie.recentlyadded`, `tv.recentlyaired`, …).
- **Hub management** (`/hubs/sections/{id}/manage`): `promotedToRecommended`
  puts a collection on its library's home; `promotedToOwnHome` puts it on
  Home, which is one Home for everyone ([catalog.md](catalog.md#pinned-rows));
  `promotedToSharedHome` counts only without the other, as Pley reads
  Kometa's `visible_shared`. Moving orders the library's rows; Home's
  order is set in the web client.
- `/hubs` and `/hubs/sections/{id}` answer the rows
  ([catalog.md](catalog.md#home-and-rows)), up to 30 works each.
- **Recently added**, as Plex lists it and as Pley does, since tools that
  read new episodes (LatestArr, Tautulli's newsletter) skip shows:
  - `/library/sections/{id}/recentlyAdded` is newest first and paged
    (`X-Plex-Container-Start` and `-Size`), so a tool paging back to its
    last run reaches past the newest 50. A TV section's lists its newest
    episodes (`viewGroup="episode"`, `mixedParents="1"`); with `type=2`
    it lists its shows, each by its newest episode, still.
  - `/library/recentlyAdded` lists a TV library's seasons, each by when
    the season was added, among the other libraries' newest titles; an
    episode added to an older season is in its section's list, not here.
  - `/hubs/home/recentlyAdded` (`type` and `sectionID` pick a kind and a
    section) dates a show by its newest episode and carries that
    episode's `addedAt`, so a show with a new episode is taken in. A TV
    section's Recently Added hub opens it with `type=2`, so the hub and
    the list it opens hold the same shows.

## Sessions, history and notifications

For activity tools, with `activity` (or a profile's own, without):

- `/status/sessions` lists every playback session on the server, whatever
  it plays through (the web client, Jellyfin apps, casts), with `User`,
  `Player`, `Session` and `TranscodeSession` where converted.
- `/status/sessions/history/all` is the catalog's history, filtered as
  Plex's is.
- `/:/websockets/notifications` streams `playing` (sessions starting,
  pausing, stopping, and every 10 seconds while they move), `timeline`
  (works added, as Tautulli's recently-added notifications wait for),
  `activity` (scans) and `status`; the token is checked every 10 seconds
  and the socket closes when it ends.
- Stopping a session (`/status/sessions/terminate`) needs `manage`, as in
  Pley.

## Tautulli

Tautulli works in part, as with Pley: set up in its `config.ini` (its setup
insists on a plex.tv sign-in) with the server's address, `machineIdentifier`
and a tool token with `activity`. It then shows what's playing, keeps
history, lists libraries and what was added. It can't tell people apart (its
users come from plex.tv, so plays list under one user) or stop streams (it
asks plex.tv first). Tracearr, through the Jellyfin-compatible API, tells
people apart ([jellyfin.md](jellyfin.md#activity-monitors)).

## Not offered

- **Playing**: no streams, transcodes, play queues or timeline reports;
  players use the Jellyfin-compatible API. Direct file reads
  (`/library/parts/…`) answer only for a token with `manage`, for tools
  that read media info, and never for `.strm` copies or copies on source
  servers.
- **plex.tv**: sign-in, claiming, sharing, remote access, watchlists, and
  tools that reach a server only through plex.tv (Overseerr in its Plex
  mode, Sonarr's and Radarr's Plex connection, PlexTraktSync).
- **Seek previews**: Plex gives them as a BIF index
  (`/library/parts/{id}/indexes/sd`, a part's `indexes="sd"`), which only
  Plex's own players and Roku read: a file of separate JPEGs (Plex's are
  320 pixels wide, every 2 seconds) with a table of their times. The
  tools this API is for never read it, and the players use the Jellyfin
  API's `Trickplay` ([jellyfin.md](jellyfin.md#trickplay)). If a tool
  ever needs it, it's cut from the server's sheets: each thumbnail
  decoded from its sheet and written as its own JPEG, in a BIF whose
  header gives the interval in milliseconds, made once and kept beside
  the sheets.
- **Accounts**: listed, never made or changed.
- **Live TV, audiobooks, podcasts, photos**, server and library
  preferences (`PUT` answers `403`), collection modes, theme music.

## Testing

- Generated types and answers checked against Plex's OpenAPI document in
  CI, at a pinned version, moved forward on purpose.
- `python-plexapi` against a test server: browsing, searching and
  filtering, editing, collections, playlists, hubs, sessions and history.
- **Kometa** against a test server in CI: a config that makes collections
  from TMDB lists (with recorded answers), smart collections, labels,
  overlays uploaded and removed, artwork, and hubs, run twice
  to check that the second run changes nothing.
- Tautulli by hand before each release.

## Errors

Plex's tools read statuses, not bodies: `400` for what isn't offered or
can't be applied (with a plain message naming it), `401` without a valid
token, `403` without the scope, `404` for what the profile can't see.

## Limits

- Edits and additions: 5,000 works per request.
- `/library/metadata/{ids}`: 5,000 comma-separated keys, pages of 500.
- Filter groups: eight deep; query strings: 16 KiB.
- Artwork: 25 MiB, on the hosts above.
- Notifications: one socket per token, 10 per server.

## Security

- Every route checks the token, its scopes and the profile's access and
  limits in the catalog's queries; what a profile can't see answers `404`.
- No token ever reaches server settings, connections, pairings or
  secrets; `PUT` to preferences answers `403`.
- Artwork addresses only on listed hosts, fetched by the outside client,
  re-encoded; uploads bounded and re-encoded.
- Paths of files are given only to `manage` tokens, never for source
  servers' copies or `.strm` addresses; labels only to `manage` tokens,
  since profiles' label rules go by them.

## Open questions

None.
