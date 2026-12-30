# Overview

Status: **draft**.

What the server is, what it must do, and how its parts fit together. The
detailed specs say how each part works and name the requirements here that
they meet. [PLAN.md](../PLAN.md) groups related work and describes release goals.

Contents: [Goals](#goals) · [Non-goals](#non-goals) ·
[Media](#media) · [Who it's for](#who-its-for) ·
[Quality targets](#quality-targets) · [Requirements](#requirements) ·
[Architecture](#architecture) · [Rules for every part](#rules-for-every-part) ·
[Why it's built this way](#why-its-built-this-way) · [Glossary](#glossary)

## Goals

A self-hosted media server, in Rust, under the AGPL-3.0-only, that:

1. **Has a lean core with one stable API.** The server makes the decisions
   (how to play, what a home screen shows), so clients stay thin and anyone
   can write one. Features beyond the core can be built outside it, on
   that API with its own tokens and scopes; an extension system of its
   own is under consideration.
2. **Serves a household from one server in version 1.** After 1.0,
   pairing lets your NAS, your seedbox and a friend's server feed one
   library without a central service.
3. **Has requesting and recording built in.** In version 1, Bosh handles
   requests and approvals, tracks fulfillment through Radarr and Sonarr,
   and adds recordings and imported titles to the same library.

## Non-goals

- A central account, a hosted service the server needs, or anything that
  phones home. The one hosted piece, the away relay
  ([remote.md](remote.md#the-away-relay)), is off unless the owner turns
  it on, sees no content, and can be swapped for one the owner runs.
- Hosting for strangers: many unrelated households on one server.
- A torrent or Usenet client: the server drives existing ones.
- Bundled or suggested indexers.
- Photos.
- Versions the server converts ahead of time ("optimized versions"):
  converting while playing covers them, without doubling the storage.
  Converted downloads, made when someone asks and removed after a week,
  aren't versions ([playback.md](playback.md#converted-downloads)).
- Clients for every platform from the first release (see
  [Clients](#clients)).

## Media

| Kind | Release | Notes |
|---|---|---|
| Movies | Version 1 | |
| TV shows | Version 1 | Shows, seasons, episodes, specials |
| Live TV and DVR | Version 1 | IPTV and tuners, a guide, recordings that become library items |
| Home videos and other video | Version 1 | Media no provider has, with the owner's metadata |
| Music | After version 1 (phase 5) | Artists, albums, tracks |
| Audiobooks | After version 1, with music (phase 5) | Books, chapters, progress |
| Podcasts | Under consideration | Subscriptions, episodes, downloads |

The catalog is designed for every kind in this table from the start, so a
kind that arrives later needs screens and metadata, not a new schema.

## Who it's for

One household and its friends: up to 50 accounts, each with
profiles. An owner who runs it on a NAS, a home server or a seedbox, and is
comfortable with Docker but shouldn't need to be.

## Quality targets

Checked by benchmarks in CI where they can be, and met on the reference
machine, a Synology DS920+ (4-core Intel Celeron, 4 GB of memory, spinning
disks), before each release.

| Target | Value |
|---|---|
| Hardware it runs well on | 4-core ARM64 or x86-64, 4 GB of RAM, media on spinning disks |
| Platforms | Linux (x86-64, ARM64), Windows (x86-64, ARM64), macOS; Docker for x86-64 and ARM64; a Synology package (Intel, DSM 7) |
| Library size | 100,000 video items, 2,000 live channels with 14 days of guide; 1,000,000 music tracks from phase 5 |
| Memory | Under 500 MB for the server at that size, idle, transcoder aside |
| Listings | Any page of any listing in under 100 ms at that size |
| First scan, browsing | All 10,000 fixture files browsable within 5 minutes of the scan's start, on the reference Synology ([scanner benchmark](scanning.md#speed)) |
| First scan, identification | Within 10 minutes of the same start, every expected match has the right provider ID and core metadata, and every expected exception is in Needs a match ([scanner benchmark](scanning.md#speed)) |
| New file | In the library within 2 minutes of being finished (a minute of it settling included) |
| Streams | 10 at once; transcodes as many as the hardware allows |
| Start | As quick as it can be: serving within a second where it can, and within 5 seconds at most, migrations aside. Nothing slow (scans, refreshes, connecting to sources and providers) waits before serving |
| Channel change | Live picture in under 3 seconds on a direct stream |

## Requirements

Numbered so the detailed specs can refer to them. A requirement that changes
keeps its number; one dropped is marked dropped, not reused.

### General (GEN)

- **GEN-1** Runs entirely on the owner's hardware; needs the internet only
  for metadata sources, indexers, IPTV, sources the owner adds, and the
  away relay where the owner turns it on.
- **GEN-2** Sends nothing anywhere the owner didn't set up: no telemetry,
  no update checks unless turned on.
- **GEN-3** One server binary with the web app built in, plus the
  transcoder; nothing else to install but FFmpeg.
- **GEN-4** Every word people read comes from per-language catalogs, never
  the code: American English until version 1, then the languages chosen
  for its release, and more as translators add them.
- **GEN-5** Everything outside the server it reads from or drives (sources,
  Live TV providers, guides, download clients, indexers, metadata providers,
  Radarr and Sonarr, subtitle providers, notifiers)
  is an integration: one shared layer for settings, secrets, health and
  budgets, and a trait for each role ([integrations.md](integrations.md)).

### Library (LIB)

- **LIB-1** Scans folders and network shares, and watches them for changes.
- **LIB-2** Identifies files by name, folder, NFO and embedded tags, and
  fetches metadata from providers (TMDB, TVDB, MusicBrainz and others), in
  the server's or the person's language.
- **LIB-3** Local artwork, NFOs and subtitles next to files win over
  downloaded ones; the server never writes next to media.
- **LIB-4** Media no provider has gets metadata from its tags, its
  sidecars, frame grabs and the owner's edits.
- **LIB-5** A work can have several copies (versions, editions, sources) and
  extras.
- **LIB-6** Editing: matches, metadata and artwork, kept when metadata is
  refreshed.
- **LIB-7** Collections, playlists, lists, smart collections, and home rows
  the server composes.
- **LIB-8** Search across every kind of media.
- **LIB-9** Moving in from Plex, in version 1: its users as profiles,
  libraries and their matches, watch state, progress, ratings, collections
  and playlists, read through Plex's API while it runs.
- **LIB-10** Moving in from Jellyfin: not planned, sketched for whoever
  builds and tests it. There is no moving
  in from Pley: the two servers stay separate.
- **LIB-11** Where to watch: a work's page names the services it streams
  on in the person's country, from TMDB's watch providers, credited to
  JustWatch; off when the administrator chooses.

### Playback (PLAY)

- **PLAY-1** The server decides how a copy plays (direct, remux,
  transcode) from the device's profile, the copy and the network.
- **PLAY-2** Automatic quality steps down and up as playback goes, from one
  set of rules on the server (starting from Pley's QUALITY.md).
- **PLAY-3** HDR kept where the device shows it, tone mapped where it
  doesn't; Dolby Vision profiles handled.
- **PLAY-4** Subtitles: text sent as text, pictures burned in only when the
  device can't show them; added subtitles, uploaded or found through a
  subtitle provider.
- **PLAY-5** Resume, watched state, intro and credits markers, chapters,
  seek previews.
- **PLAY-6** Music: gapless, a queue, audio converted only when the device
  can't play it.
- **PLAY-7** Hardware transcoding where the computer has it; the transcoder
  can run on another computer.
- **PLAY-8** Several devices on one account play a title in sync.
  Each uses its own copy and quality. The server records progress once
  per profile. Synchronized playback covers the web client, Jellyfin's
  SyncPlay and the native apps. An account can save device groups.
  The planned experiment includes Apple TVs over AirPlay alongside web
  players. [Watch parties](playback.md#watch-parties) by invitation
  across accounts are under consideration.
- **PLAY-9** Downloads, for apps that keep files offline: a copy's file
  as it is through the Jellyfin-compatible API, and from phase 6 in the
  native apps, as it is or converted smaller; converted ones kept on the
  server a week, never as a version of the library. The web client has
  no downloads.

### Casting (CAST)

- **CAST-1** The web client casts to Google Cast and AirPlay devices on the
  server's network, and, under consideration, to DLNA TVs, with the
  server as the sender, so any browser can cast to any of them
  ([casting.md](casting.md)).
- **CAST-2** Movies, episodes, home videos, music and Live TV channels can
  be cast; what each device gets fits its model.
- **CAST-3** A cast is a session of the caster's profile, controlled from
  any of the account's remotes, keeping progress and watched state.
- **CAST-4** Devices are found by mDNS and SSDP, or added by address where
  they don't reach; AirPlay devices are paired once, by PIN, for the server.
- **CAST-5** Only the household's profiles cast to the network's devices.
- **CAST-6** The server's own players elsewhere are cast targets too.
- **CAST-7** Under consideration: TVs browse the server as a DLNA
  media server, each TV given one profile by an administrator, on the
  local network only.

### Live TV (LIVE)

- **LIVE-1** Channels from IPTV (M3U, Xtream) and tuners (HDHomeRun);
  guides from XMLTV, Schedules Direct and the providers' own.
- **LIVE-2** One Live TV area per server: every provider's feeds of a
  channel are one channel, with one guide, number and logo; the server picks
  the feed when someone tunes, and moves viewers to another feed when one
  fails ([live.md](live.md)).
- **LIVE-3** Recordings, one-off and by series rule, which become library
  items (episodes, movies) with metadata, like any other copy. Under
  consideration: their ad breaks marked to skip, never cut out.
- **LIVE-4** Pause and rewind live TV within a buffer.
- **LIVE-5** Providers' connection limits are respected. A source server
  can share Live TV with a pairing; its own viewers and recordings always
  come first, and paired viewers use only the connections they leave free.
- **LIVE-6** Channel groups and favorites; access per group.

### Automation (AUTO)

Version 1 covers wants, approvals, the episode and recording calendar,
optional automation and Radarr and Sonarr fulfillment (AUTO-1, AUTO-5,
AUTO-6 in part, AUTO-7 and AUTO-9). Movie release dates and importing
Seerr requests (part of AUTO-8) are separate follow-ups.
AUTO-2 to AUTO-4 and the rest of AUTO-8 are
[under consideration](../PLAN.md#under-consideration).

- **AUTO-1** Any work can be wanted: by a request (one Request, from a
  work's page, search and the other places automation.md lists), a show
  to keep up to date, and, if they're taken on, a list.
- **AUTO-2** Searches Torznab and Newznab indexers on a schedule and by RSS;
  chooses releases by quality profiles and custom formats.
- **AUTO-3** Downloads through qBittorrent, Transmission, SABnzbd and NZBGet;
  imports by hard link, copy or move, renaming by template.
- **AUTO-4** Upgrades a copy while a better release meets the profile.
- **AUTO-5** Requests with approval, by an administrator or by rules,
  asked for wherever a title is met, Requests' own rows among them.
- **AUTO-6** A calendar of episodes, releases and recordings to come.
- **AUTO-7** Works the same with automation off, for owners who add files
  by hand.
- **AUTO-8** Moving in from Seerr (its requests, who asked, their states;
  after phase 8), and from Radarr and Sonarr (monitored titles, quality
  settings) if built-in downloads are taken on.
- **AUTO-9** Wanted works, requests among them, can be sent to Radarr or Sonarr, whose progress shows on the
  work, and what they import is added as it arrives.

### Sources (SRC)

- **SRC-1** Another server can be a source of files; the home server keeps
  the library, its metadata and people's data ([federation.md](federation.md)).
- **SRC-2** Pairing without a central service; requests between servers
  over connections authenticated by each server's key, dialed by key
  through home routers (iroh), with relays the owner chooses.
- **SRC-3** The source server's administrator chooses what each pairing
  shares: whole media types (including libraries added later), single
  libraries, or both; with rights and limits. Either side ends it at once.
- **SRC-4** Files on a source play in the home server's library, streamed
  from the source, converted there when allowed.
- **SRC-5** A source mode: files, streams and a transcoder, without a
  library or accounts.
- **SRC-6** The home server's administrator chooses where each shared
  library goes (into one of its own libraries of the same kind, or into a
  library of its own), and which of its people see it, through that
  library's access.
- **SRC-7** Every kind of source (local folders, mounted shares, other
  servers, later object storage, WebDAV, debrid services and SMB) is a
  backend behind one set of traits; the scanner, playback and automation
  never touch a backend directly ([sources.md](sources.md)).
- **SRC-8** A library can have several locations, on different backends.
- **SRC-9** Backends say what they can do (changes, ranges, writes, direct
  links, cost), and the server adapts: no full reads of metered sources
  unless the owner allows them.
- **SRC-10** A backend's credentials never reach a client, a log or an
  FFmpeg command line.

### Reaching the server (REACH)

- **REACH-1** Players reach the server from away by a way the owner
  chooses (Tailscale, Tailscale Funnel, a reverse proxy with a domain, or
  the away relay), each with a guide in the web client
  ([remote.md](remote.md)).
- **REACH-2** A check from outside, by a phone off the home network, a
  paired server or the away relay, says whether Bosh's address works, for the right server, and
  how fast; again daily while one is set.
- **REACH-3** Under consideration: an away relay, the project's or
  one the owner runs, gives a server an HTTPS address with no port forward, domain or VPN, passing
  connections on still encrypted, with a certificate only the server
  holds.
- **REACH-4** With the away relay: the server watches Certificate Transparency logs for its
  relay address and tells administrators of a certificate it didn't ask
  for.
- **REACH-5** With the away relay: it keeps only what limits and abuse need, for a
  short, published time; turning it on says what it sees.

### Accounts (ACC)

- **ACC-1** Accounts and profiles, PINs, age limits by rating, by age or
  following a birthday, and by label.
- **ACC-2** Two-step sign-in in the web client, and passkeys; sessions people can see and end.
- **ACC-3** Apps sign in with OAuth 2.1 and PKCE, TVs with a device code;
  each token has scopes.
- **ACC-4** Administrators, and access to each library and to Live TV set
  per profile.
- **ACC-5** Single sign-on through an OpenID Connect provider (Authentik,
  Authelia and the like), linked to accounts, with the owner never locked
  out.

### API (API)

- **API-1** One versioned HTTP API, used by every first-party client; changes
  within a version only add.
- **API-2** An OpenAPI document generated from the server's types, and client
  libraries generated from it: TypeScript for the web client in version 1,
  Kotlin and Swift with the native apps.
- **API-3** An event stream for changes, playback sessions, automation and
  sources; remote control over it.

### Extensions (EXT)

Both [under consideration](../PLAN.md#under-consideration).

- **EXT-1** Extensions use the public API with their own tokens and scopes,
  and receive events by webhook or the event stream.
- **EXT-2** Metadata providers and indexer definitions as sandboxed
  WebAssembly components.

### Jellyfin-compatible API (JF)

In version 1, the web client is the only first-party client; phones, TVs
and other players connect through a Jellyfin-compatible API, with
Jellyfin's own apps and the apps built for Jellyfin.

- **JF-1** A Jellyfin-compatible API in version 1, in its own crate, built
  on the same internal interfaces as the server's own API (catalog,
  playback, live, accounts), so the server's API never bends to fit
  Jellyfin's ([jellyfin.md](jellyfin.md)).
- **JF-2** It covers movies, shows, home videos and Live TV (channels,
  the guide, recordings and recording rules); music and audiobooks from
  phase 5. Podcasts aren't offered: Jellyfin has no type for them.
- **JF-3** Signing in by name and password, and by Quick Connect approved
  from the web client, so TVs sign in without typing and accounts with
  two-step sign-in can use apps. Each profile is a Jellyfin user, added to
  an app by Quick Connect; profiles can also be listed on the apps'
  sign-in screens, on the local network, when the owner turns it on. Each
  app gets its own token, which the person can see and end.
- **JF-4** A Jellyfin app's device profile becomes the server's device
  profile, so playback decisions are the server's, as for the web client.
- **JF-5** Watch state, progress, sessions, and remote control of other
  sessions; discovery on the local network; SyncPlay for the server's
  synchronized playback sessions.
- **JF-6** Tested against Jellyfin's main apps on each platform, listed in
  [jellyfin.md](jellyfin.md), with what each can't do.

### Notifications (NOTE)

- **NOTE-1** People are told of new episodes, titles on their list arriving,
  and their recordings; account owners of security events; administrators of
  failures and things to act on ([notifications.md](notifications.md)).
- **NOTE-2** In the web client, by web push and by email in version 1,
  and through notifier connections (ntfy and Discord first). Administrators
  choose who can use each of email notifications, ntfy and Discord.
  All three start off. Only subscribed web push and eligible verified
  email can carry account security notices outside Bosh.
- **NOTE-3** Each person chooses kinds and channels, with quiet hours;
  notifications are grouped, and routine ones come as a daily summary.
- **NOTE-4** Nobody is told what another person watches, and no
  notification carries a secret.

### Plex-compatible API (PLEX)

For tools, not players: Kometa first, then Tautulli and `python-plexapi`
scripts.

- **PLEX-1** A Plex-compatible API in version 1, in its own crate, on the
  same internal interfaces as the server's own API, off by default
  ([plex.md](plex.md)).
- **PLEX-2** Checked against Plex's published OpenAPI document in CI.
- **PLEX-3** Kometa works against it: collections from lists, smart
  collections, labels, overlays, artwork, metadata edits
  and hubs; tested in CI.
- **PLEX-4** Activity tools read sessions, history and notifications
  through it.
- **PLEX-5** Tool tokens only; no plex.tv, and no playback for Plex's
  apps, which use the Jellyfin-compatible API's players instead.

### Operations (OPS)

- **OPS-1** Daily backups and one before every schema change; restore by
  copying a file.
- **OPS-2** Logs with no secrets or personal data; health and metrics
  endpoints.
- **OPS-3** Moving the data folder preserves server state. Copy or remount
  external media to keep it playable. A move using a backup also requires
  copying or remounting the recording folders
  ([ops.md](ops.md#moving-to-another-computer)).

## Architecture

```
            clients (web, Android, Apple, others; generated libraries)
                            │  HTTPS: REST + event stream
┌───────────────────────────▼──────────────────────────────┐
│ server (core)                                             │
│  catalog · scanner · metadata · accounts · playback       │
│  decisions · rows · live TV · automation · sources        │
│  SQLite (WAL) · blob store · scheduler · events           │
└───┬──────────┬───────────┬────────────┬─────────┬─────────┘
    │ HTTP     │ HTTP      │ iroh       │ HTTP    │ API +
    │          │           │ (QUIC)     │         │ webhooks
┌───▼──────┐ ┌─▼────────┐ ┌▼─────────┐ ┌▼───────┐ ┌▼──────────┐
│transcoder│ │indexers, │ │source    │ │IPTV,   │ │extensions │
│(FFmpeg as│ │download  │ │servers   │ │tuners  │ │           │
│a program)│ │clients   │ │          │ │        │ │           │
└──────────┘ └──────────┘ └──────────┘ └────────┘ └───────────┘
```

### Parts

Each part has a narrow interface, in one Rust workspace. Phases 0 to 1b
started with these crates: `db`, `context`, `catalog`, `scan`, `metadata`,
`accounts`, `playback`, `jobs`, `api`, `integrations`, `sources-api`,
`sources-local`, `transcoder-api` and `transcoder`. A later part with a clear
boundary starts as a crate of its own, as `live`, `cast`, `automation` and
`moving-in` did.

The table has every crate, and the parts still to come, marked
*planned* or *under consideration*. "Talks to" names the main ones, not
every dependency.

| Part | Owns | Talks to |
|---|---|---|
| `db` | The SQLite connection pool, the one writer, migrations, copies of the file for backups | Nothing; every part with tables uses it |
| `catalog` | Works, copies, states, collections, people's data, home rows | `db`; the other parts, through its interface |
| `scan` | Walking folders and shares, watching them, reading names and sidecars; tags with music (planned) | `catalog`, `metadata` (the blob store), source backends |
| `metadata` | Providers, matching, artwork, the blob store | `catalog`, providers |
| `accounts` | Accounts, profiles, sessions, sign-in, invitations, apps; tool tokens and their scopes (planned) | `db`, `limits`, `seal` |
| `limits` | Profiles' limits: libraries, ages, labels, streams, downloads, Live TV ([accounts.md](accounts.md#limits)) | `catalog`, which applies them in its queries |
| `oidc` | Signing in through an OpenID Connect provider ([accounts.md](accounts.md#openid-connect)) | `accounts`, as a kind of sign-in; the provider |
| `tailscale` | What the local `tailscaled` says of this server and of a connection, for signing in on the tailnet and finding a direct path at home ([accounts.md](accounts.md#tailscale)) | `tailscaled`; `api` asks it |
| `playback` | Device profiles, decisions, sessions, Automatic quality, probing files, seek previews, downloads | `catalog`, `limits`, `transcoder`, source backends |
| `disks` | Which disk, array or server a file is read from, and how many files it gives at once | Nothing; `playback` finds storage with it |
| `live` | Channels, guides, tuners, the live buffer, recordings and their rules | `catalog`, `playback`, `transcoder`, Live TV providers and guides |
| `automation` | Requests, the wants they make, sending them to Radarr and Sonarr and following them there; planned: approvals and the calendar; if built-in downloads are taken on: indexers, download clients, release choice, import | `catalog`, `scan`, outside services |
| `jobs` | The queue, its scheduler, retries, resource claims and the bounded CPU pool ([Work and the scheduler](#work-and-the-scheduler)) | `db`; every part queues jobs through it |
| `context` | What parts are given: the clock, the server's time zone, the source of random numbers, request ids ([practices.md](practices.md#rust)) | Nothing: most parts depend on it |
| `addresses` | What kind of network an address is on by the address alone: a local network's, this computer's, Tailscale's ([ops.md](ops.md#places-for-addresses)) | Nothing; `places`, `accounts`, `away` and `api` share its rules |
| `places` | Where an address is: the home network, a private network or a country, from a list kept on the server ([ops.md](ops.md#places-for-addresses)) | `addresses`, `db`; `playback`, `cast` and `api` use it |
| `seal` | Sealing secrets kept in the database with keys derived from `secret.key`, one per purpose, each bound to its row: web push's, connections', AirPlay pairings', authenticator apps', sign-in providers' and Moonfin personal keys ([ops.md](ops.md#keys)) | `context`; `notifications`, `integrations`, `cast` and `accounts` seal with it |
| `i18n` | The server's catalogs of words (`crates/i18n/locales/<language>.json`), matching a request's language, looking words up ([api.md](api.md#languages)) | Nothing; `api`, `jellyfin`, `smtp` and `targets` write their words with it, and other parts name theirs by its keys |
| `integrations` | The registry of integrations, connections, settings and secrets, health, budgets, outside requests, locators; the read proxy (planned) | Every part that uses an outside service |
| role crates | `sources-api`, `live-api`, `automation-api`, `metadata-api`: each role's traits and types; `live-api` also reads HLS for its providers, and for `live` reads MPEG-TS and matches a tuner's channel to a guide's. `Notifier` has no traits, and no crate ([integrations.md](integrations.md#crates)) | Integrations, and the parts with the rules |
| `sources` (planned) | Change cursors for every location, the read cache, reads per source. Until then `scan`, `playback`, `api`, `jellyfin` and `live` use the backends through `sources-api` | `scan`, `playback`, `automation`, `transcoder` |
| integration crates | One each: `sources-local` (`local`); `live-m3u`, `live-xtream`, `live-hdhomerun`, `live-xmltv` and `schedulesdirect`, and `radarr` and `sonarr`, each behind a feature of the server; `metadata-tmdb` (`tmdb`); `smtp`. `ntfy` and `discord` are in `notifications` instead. Planned: `server` (pairings, the change feed both ways, grants, source mode), other metadata providers (`tvmaze`, `fanart`…), and from phase 9 `object`, `debrid` and `smb`; download clients and indexers if built-in downloads are taken on | `integrations`, their role crates, their own services |
| `servarr` | What Radarr's and Sonarr's APIs share, for their two integrations | `integrations`, `automation-api` |
| `moving-in` | Moving in from Plex ([moving-in.md](moving-in.md)): signing in with plex.tv, the dry run, the move as a resumable job, its report | `catalog`, `accounts`, `limits`, `live`, `playback`, `backups`, `scan`, `jobs`, `integrations` (outside requests to Plex) |
| `api` | HTTP routes, the OpenAPI document, the event stream, the web app | Every part's interface |
| `proxies` | Who a request is from: the client's own address, and the scheme and host it asked for, from forwarded headers of proxies the owner named alone ([remote.md](remote.md#named-proxies)); keeps the list Settings changes (`proxies_trusted`), and the addresses pages on HTTPS came from (`proxies_https`) | `db`; `api` and `jellyfin` read every request's client with it |
| `away` | Bosh's address and the checks of it ([remote.md](remote.md)). If the away relay is taken on, the server's side of it: its iroh connection, its certificate by ACME, watching Certificate Transparency logs | `db`, the server's identity key; `api` serves it |
| `bosh-relay` (under consideration) | The away relay service, a program of its own: TLS names to servers, limits, the check, abuse suspensions | Servers over iroh; nothing of the server's code but protocol types |
| `notifications` | Notifications: kinds, who gets them, channels, grouping, quiet hours, web push, the `ntfy` and `discord` integrations | `accounts`, `integrations`; `api` runs its worker and sends its emails through `smtp` |
| `backups` | Making backups, on a schedule and when asked, the backup passphrase, restoring ([ops.md](ops.md#backups)) | `db`, `jobs` |
| `logs` | The server's and the transcoder's logs: writing them, reading them back, an area in more detail for an hour ([ops.md](ops.md#logs)) | Nothing but `context`; `api` shows them |
| `targets` | Playback targets: one model of what a remote plays on and controls (the account's players, Jellyfin apps, cast devices), the interface each implements, and who reaches which ([api.md](api.md#remote-control)). A crate of its own so that `cast` and `jellyfin` implement it without depending on `api` | `api`, `cast`, `jellyfin` |
| `cast` | Finding Google Cast and AirPlay devices, their models, AirPlay pairing, sending and controlling casts; DLNA under consideration | `playback`, `catalog`, `live`, `targets`, `db` |
| `jellyfin` | The Jellyfin-compatible API: its routes, ids, sign-in, Quick Connect, sessions, discovery | The same parts' interfaces as `api`, never `api` itself |
| `plex` (planned) | The Plex-compatible API for tools: its routes, integer keys, editing, filters, hubs, sessions | The same parts' interfaces as `api`, never `api` itself |
| `transcoder-api` | The protocol's types, shared by the server and the transcoder, and codecs' names as people know them, which both put in messages | Neither part's code |
| `transcoder` | FFmpeg: probes, HLS, conversions, live channels, seek previews | Only the server, over HTTP ([TRANSCODER.md](../docs/TRANSCODER.md)) |
| `bosh` | The server's program: its configuration, commands and data folder, registering the integrations, starting every part ([ops.md](ops.md#the-command-line)) | Every part |

### Boundaries

- The transcoder is a separate program, the only one that runs FFmpeg, and
  never links FFmpeg's libraries. The server talks to it only over HTTP.
  It is fenced in, since FFmpeg parses untrusted files
  ([playback.md](playback.md#the-transcoder)).
- **Inside the server**, time comes from a clock each part is given,
  processor-heavy work runs apart from the async runtime's threads, on
  one bounded pool but for a few kinds that mustn't wait behind it, and
  every request carries an id across the server, the transcoder and
  paired servers ([practices.md](practices.md#rust)).
- **One server process per data folder**, with no clustering; the data
  folder's lock enforces it ([ops.md](ops.md#starting-and-stopping)).
- **One transcoder** in version 1. Its protocol leaves room for several
  later, with playback choosing one by its free capacity, so another
  computer could take conversions without a redesign.
- **Interfaces are at the level of what's asked**, not of tables: "this
  profile's home rows", "what this profile may see", "start playing this
  on this device". The part composes the answer once (home rows and
  next-up in `catalog`, limits in `limits`, decisions in `playback`),
  and `api`, `jellyfin` and `plex` only translate it to their formats, so
  the three APIs never drift apart.
- **Dependencies go one way.** Cargo refuses cycles, and CI checks the
  crates that must stay apart
  ([check-boundaries.mjs](../scripts/check-boundaries.mjs)). `live`'s
  recording rules and `automation`'s requests both keep their wants in
  `catalog`, where the calendar (planned) will read them; neither calls the
  other.
- Other servers reach only the sources protocol, never the client API.
- Extensions reach only the client API, with their tokens' scopes.
- Download clients, indexers, IPTV providers and metadata providers are
  outside services: every answer from them is untrusted input.

### Main flows

- **A new file**: `scan` sees it, the transcoder probes it, `metadata`
  identifies it, `catalog` adds a copy to its work, and the event stream
  tells clients.
- **Playing**: a client asks `playback` with its device profile; `playback`
  picks a copy and decides how; the client streams from the server, the
  transcoder, or a source server through a grant.
- **Wanting**: once a request is made (or, for some members, approved:
  planned), `automation` sends the wanted work to a Radarr or Sonarr
  connection and follows its progress, and `scan` sees what they import.
  Built-in downloads, if taken on, would search, choose, send to a
  download client and import through `scan`. Either way the work becomes
  available.
- **Recording**: a series rule in `live` wants an airing, and `live`
  writes the channel's stream to a file as it comes; the file is imported
  as a copy of its episode, and the transcoder probes it.
- **A source**: `scan` asks each location's backend for changes; the
  backend answers from file system events, a change feed or a listing, and
  `catalog` and `metadata` treat every backend's files alike.

### Data

- SQLite in WAL mode, the only database, now and later: one household and
  its friends never need a database server, and one SQL dialect keeps
  every query checked at build time ([practices.md](practices.md#rust)).
- **Each part owns its tables** and the queries on them (accounts its
  accounts, `live` its channels and rules, `jobs` its queue); `db` owns
  only the file, its connections and migrations. A part reads another's
  data through that part's interface, never its tables, so a schema
  change stays inside one part. Foreign keys hold within a part; another
  part's ids (a profile, a connection) are plain columns, and that part
  tells this one when they go.
- **Writes** go through one writer task, which batches them into short
  transactions; reads come from a pool of connections, so they never
  wait on writes. Players' progress reports are held in memory and
  written every 10 seconds, and at once on pause, stop, seek or the end of
  a session, so a crash loses at most 10 seconds of a position.
- **One transaction across parts.** A part's write operations take a
  transaction from `db`'s writer rather than opening their own, so one
  short transaction can call several parts' interfaces: a federation page
  updates `catalog`'s copies, saves `federation`'s cursor and queues
  `jobs`' follow-ups together, or none of them; a scanned file and the
  jobs to read and identify it likewise. Nothing waits on the network, a
  disk read or the transcoder inside a transaction: work that needs them
  is queued as a job in the transaction and runs after it commits.
- Pictures stored once by SHA-256 in a blob store; generated files named by
  the media's fingerprint.
- Every id a UUIDv7, so ids never collide across servers.
- Everything in one data folder: database, the server's two keys
  (`identity.key`, `secret.key`; [ops.md](ops.md#keys)), blobs, generated files,
  backups, logs.

### Work and the scheduler

Everything the server does when no one is waiting on a request goes
through one durable queue: the `jobs` crate, which keeps it in the
server's database (through `db`'s one writer) and runs it with its
scheduler: scanning, metadata, background work,
Live TV's guides and recordings, moving in, backups and clean-up.

- **Jobs are small.** A job is one step for one subject: walking a
  location, reading a file, identifying a work, fetching its artwork,
  making a file's seek previews, refreshing a connection's guide,
  importing a recording. Most take seconds, so priorities take effect
  between jobs; a long one (a three-hour movie's previews) stops at
  checkpoints when what it holds is wanted, and goes on later from there.
- **One of a kind per subject**: queuing a job that's already waiting
  raises its class where the new one is higher, never adds a second.
- **Five classes**, in order:

| Class | What | Examples |
|---|---|---|
| 1. Waiting | Someone is waiting on it | A title opened (its files' probes, its library's matching, its previews, its season's markers), Refresh metadata, a search in Needs a match, a backup asked for |
| 2. Live | It has a deadline | Importing a finished recording, a guide refresh before the guide runs out, a recording's conflicts after the guide changes |
| 3. New | Files that just arrived | A library's first scan, settling, reading, probing, identifying and fetching new files, to meet the new-file target ([Quality targets](#quality-targets)) |
| 4. Upkeep | Work that keeps things right | Moving in, scheduled refreshes and walks, the daily backup |
| 5. Idle | Work that can wait for quiet | Background work ([scanning.md](scanning.md#background-work)), clean-up, previews of what isn't likely to be watched |

- **Within a class**, what is likely to be watched soon goes first (as
  [scanning.md](scanning.md#background-work) says), then the oldest. A
  job waiting longer than its class allows (an hour for New, a day for
  Upkeep) moves up one, so nothing waits forever. Idle doesn't move up:
  the four quietest hours a day are always open to it.
- **Resources.** A job says what it holds while it runs: a disk's slot
  (one at a time per hard disk, array or network server, up to four per
  solid-state disk), transcoder slots, a connection's budget
  ([integrations.md](integrations.md#budgets)), processor time. It starts
  only when they're free, and the highest class waiting for each
  resource gets it first, so a slow provider or a busy disk holds up only
  the jobs that need it. A location's scan, its probe and its seek
  previews hold the same storage (`disk.{key}` where it's been found,
  else the location's own), which the part that finds storage gives the
  others (`jobs::StorageClaims`).
- **Playback comes before all of it**: Idle work waits while anything
  plays and for a minute after; Upkeep and New give way to a stream that
  needs the disk or the transcoder; Waiting and Live never wait for
  quiet hours.
- **The scheduler** queues jobs at their times: walks of locations that
  list only, metadata refreshes ([scanning.md](scanning.md#refreshing)),
  guide refreshes ([live.md](live.md#providers)), the daily backup
  ([ops.md](ops.md#backups)), clean-up ([ops.md](ops.md#disk-space)), the
  update check where it's on. A run missed while the server was off runs
  once, a minute after start, so start stays quick.
- **Failures** are retried with growing delays (a minute, doubling up to
  a day: 13 tries, about two and a half days in all), then recorded on their subject (a file with problems, a
  connection unhealthy) and dropped from the queue. One failing job never
  stops the others. The try after a failure is also the run of one queued
  again while it ran, from its start, and counts with those before it; one
  queued again during its last try isn't recorded as failed: it runs again
  instead, as new. Giving way to other work starts no count again; a wait
  for what's needed (below) does. If recording the failure fails (a busy
  database), the job stays, and recording it is tried again with the same
  growing delays, the job itself not run again, until it's recorded or
  the job is queued again, when it runs as new.
- **Waiting for what's needed.** A job that can't go on yet (no provider
  to ask) runs again after a long wait, keeping its checkpoint, and is
  woken when what it waits for comes; woken while it runs, it doesn't
  wait out the wait its run ends with, as it may have looked too soon.
  One someone waits for (a download waiting for room) may keep its class
  instead: it takes what it holds in its turn, but no running job is asked
  to stop for it, as what it waits for isn't what they hold, and its class
  doesn't age while it waits. The hold ends where its wait does: hurried,
  or queued again to run at once.
- **Restarts**: a running job starts again from its last checkpoint;
  jobs are written so running one twice does no harm.
- **Results are checked before they're written.** A job that worked
  outside a transaction (a provider's answer, a match, a probe) writes its
  result only if what it decided is as it was when the job read it. Its
  subject keeps a revision for that (a copy's match, a work's metadata),
  raised whenever it changes by any route, and the job compares it in the
  write transaction. A stale result is dropped, and the job queued again
  if it's still needed: a match made by hand, or a source's newer match
  ([federation.md](federation.md#on-the-home-server)), while an identify
  job waited on a provider, stays.
- **Seen and controlled** in the web client's Activity → Tasks
  ([web.md](web.md#activity)): a row per kind of work, saying what it's
  doing or why it waits ("Waits for quiet hours, 2–6 AM", "Giving way:
  something's playing"), never the classes or job counts; an
  administrator can pause a kind, start seek previews now, or try
  failures again. The routes still run one job now (it becomes Waiting)
  or cancel one.
- **What it did is kept.** A finished job's row leaves the queue, but each
  *run* is recorded: one handler's go at a job, from its start to its end,
  so a backlog that stops at quiet hours' end and goes on the next night
  is two runs of the one job. A run keeps its kind, subject and class,
  when it started and ended, and how it ended: **finished**; **stopped**
  to go on later, with why (quiet hours ended, something started
  playing, or the queue asked: a job that goes first wanted what it held,
  or the server was stopping); **waiting** for what it needs (a provider
  to ask); **failed**, to try again, with the error; **gave up**, with the
  error; or **canceled**. Kinds that count say how many items the run
  did, failed and left for later (sets of seek previews made, failed and
  skipped; files probed; works matched or refreshed; pictures fetched; files a scan
  added or changed; backups made; lineups and guides refreshed; files
  ranked) and a short line on what it did, counting each item as it's
  done so a run that then fails keeps what it did; a kind that doesn't
  count still has its run, with its timing and outcome. A run's
  **failures** are its own (failed, gave up) or its items' (a backup that
  couldn't be made, a file whose previews couldn't be made, a guide that
  couldn't be read, a download that couldn't be made). A guide's, a lineup's
  and a download's run that finished without making or reading it keeps why
  as a fixed key (`live.not_found`, `conversion`), never the source's own
  words, which could hold its address or key; the client words it. Runs
  recorded before that say only what failed. Each guide, each lineup and
  each library's folder is read by runs of its own, so its kind is summed up
  with the last run of each that couldn't be read, not its last run alone: one
  stays until it's read again or removed, whichever others were read since (a
  canceled run changes nothing). A scan that finds nothing new isn't kept, so
  a folder is judged by what it keeps of its last scan: when that was, and how
  many folders in it couldn't be read. One found offline is
  said as that, though a scan that fails after is still a failure. A run of a kind that works through files (seek
  previews, probing) keeps which it did and which failed, with why (the
  first 10,000 done and 500 failed), and a kind that can try one of them again does so from
  the run, in Waiting; a scan's failures are folders that have just
  become unreadable, each counted once, as the location keeps which its
  last scan couldn't read.
- **Checks aren't runs.** A schedule is either something worth saying
  when it next runs (the daily prune, ranking every file daily) or a
  frequent **check** for work (every minute to every hour: probing,
  matching, fetching pictures, walks, Live TV's due refreshes, whether the
  daily backup is due, whether seek previews have a backlog). A run that
  finds nothing to do, because it says so or because it's a check's run
  and counted nothing, isn't kept: its kind's last check time is, and
  how many checks found nothing each day, so checks every few minutes
  never crowd out what did something. A scan
  that changed nothing (a walk that found the folder as it was, a
  location offline, files still being written, looked at again every
  few minutes) is such a run too, and so is a run that only waited
  (held for what it needs, a provider or a sign-in or files still being
  identified, having counted nothing): a move in from Plex waiting a
  minute at a time for its new libraries counts as checks, and its own
  page says what it waits for. A run that did something before it
  waited is kept, with what it waits for (`files`, `plex`, `sign_in`,
  `backup`, `provider`, `sources`, `disk_space`). Tasks'
  Coming up leaves checks out, and shows instead when the kind next does
  something worth saying: the daily backup's time, quiet hours' start for
  seek previews, Live TV's next lineup or guide refresh, a schedule that
  isn't a check, such as the daily clearing of unused pictures. Work that's due now is said at the next check, which
  does it, unless that kind is running. Back up now while a backup asked
  for is being made adds nothing.
- **Kept 30 days**, removed by History's daily prune
  ([ops.md](ops.md#history-and-the-dashboards-numbers)); but the last
  to say that a folder in a library's location can't be read stays while any
  there can't.

### Clients

| Client | Release |
|---|---|
| Web (React, TypeScript), built into the server | Version 1 |
| Jellyfin's apps and apps built for Jellyfin (phones, Android TV, Fire TV, Apple TV, Roku, Kodi, Infuse and others; not Samsung or LG), through the Jellyfin-compatible API | Version 1 |
| Android, phone and TV (Kotlin, Compose, Media3) | After version 1 |
| Apple: iPhone, iPad, Apple TV (Swift, SwiftUI) | After version 1 |
| Samsung and LG TVs, taking Pley's apps as a model (their code only with its authors' permission) | After version 1 |

A conformance suite of recorded answers (planned) will let any client check
itself.

## Rules for every part

- **The server decides, clients show.** A rule that every client would
  otherwise repeat lives on the server. Jellyfin's apps keep some decisions
  of their own (their quality menus, for one); the server decides what they
  leave to it.
- **Input from outside is bounded and checked**: sizes, counts, paths,
  formats. Pictures served only as JPEG, PNG, WebP or GIF.
- **Secrets stay secret**: never in a log, an error or an export.
  API answers never include stored secrets except [personal Moonfin keys](jellyfin.md#moonbase-settings)
  on a resolved settings read by the same profile.
- **Every route checks who is asking** and the access for its area.
- **Licensing**: AGPL-3.0-only. No dependency only available under a
  copyleft license (GPL, LGPL, AGPL and the like), even ones the AGPL could
  be combined with, so any crate can be made permissive later (protocol
  types, the source traits, an extension SDK), code can move to and from
  Pley, and there's nothing extra to comply with. Copyleft software worth
  using runs as a separate program behind a protocol, as FFmpeg does. An
  exception is decided for one library at a time, with the reason in
  `deny.toml`. The native apps (phase 6) may take another license, decided
  then, for app stores ([PLAN.md](../PLAN.md#risks)).
- **American English** is the default language of code and the
  interface ([practices.md](practices.md#from-pley)).
- **Words in catalogs**: every word people read is in a catalog, never in
  the code, so a language is a translation, not a change (GEN-4).
- **Docs change with the code** they describe.

## Why it's built this way

| From | Kept | Avoided |
|---|---|---|
| **Pley** | The transcoder as a separate program over HTTP; SQLite with pictures stored once by hash; generated files named by fingerprint; OAuth 2.1 with scopes; one written spec for quality every app follows; backups before schema changes; translations from day one | Ten native apps each repeating playback rules and screens; a Plex-compatible API that also played media, now only for tools and checked against Plex's published document; a schema grown one migration at a time with ids unique only within one server |
| **Plex** | The server decides how a file plays; hubs the server composes; easy sharing with friends; remote access that just works | A central account and relay every server depends on; features behind a subscription |
| **Jellyfin** | Fully self-hosted; a plugin catalog; many clients; Jellyswarrm shows people want one library across servers | Plugins inside the server's process; slow queries on large libraries; an API shaped by its history; no federation in Jellyfin itself, and Jellyswarrm needs admin access to every server |
| **Radarr, Sonarr, Overseerr** | Quality profiles, custom formats, Torznab and Newznab, download clients by API, calendars, requests | Four databases with their own copies of the same titles, kept in step by webhooks |

## Glossary

| Term | Meaning |
|---|---|
| Work | A movie, show, season, episode, channel's program, artist, album, track, book or podcast episode in the catalog |
| Copy | A file that is a work or part of one, located by its source and its path or id there |
| State | Where a work stands on a server: known, available or unavailable by its copies, and by its wants wanted, recording, searching, downloading, importing, met, missed or failed; upgrade wanted if built-in downloads are taken on ([catalog.md](catalog.md#availability-and-wants)) |
| Source | Anywhere files live: a local folder, a network share, another server, later S3 or a debrid service; each kind is a backend |
| Integration | The code for one kind of outside thing: a source, a Live TV provider, a guide, a download client, an indexer, a metadata provider, a fulfiller (Radarr or Sonarr), a subtitle provider, a notifier |
| Connection | One configured use of an integration, with its settings and secrets: the NAS's folder, the Xtream subscription, the pairing with a friend's server. "Account" always means a person's account |
| Role | One kind of work a connection does, with its own traits (but for `Notifier`): `Source`, `LiveProvider`, `GuideSource`, `DownloadClient`, `Indexer`, `MetadataProvider`, `Fulfiller`, `SubtitleProvider`, `Notifier` |
| Backend | An integration with the `Source` role |
| Location | One root on one backend that a library reads: a folder, a bucket and prefix, a pairing's library |
| Home server | The server that holds a person's library, accounts and watch state |
| Source server | A server that shares some of its libraries with a home server |
| Pairing | The agreement between a home server and a source server: the media types and libraries shared, rights, limits |
| Grant | A short-lived permission from a source server to stream one file or channel |
| Provider | An integration with the `LiveProvider` role: an IPTV subscription, a tuner, or a source server sharing its Live TV |
| Feed | One provider's stream of one channel, in one quality |
| Channel | What people tune: one or more feeds of the same channel, with one name, number and guide |
| Device profile | What a client can play: containers, codecs, HDR, subtitles, limits |
| Owner's own | Media no provider has, whose metadata comes from its owner |
