# Plan

Working name: none yet (see [Open questions](#open-questions)). Its ids and
binaries use `newserver` until it has a name.

The order of work for a new self-hosted media server, in Rust, under the
AGPL-3.0-only, that learns from Pley, Plex and Jellyfin. What it is and must
do, its architecture and the reasons are in
[specs/overview.md](specs/overview.md); this page is the roadmap.

Contents: [Specs](#specs) · [Phases](#phases) · [Version 1](#version-1) ·
[Reused from Pley](#reused-from-pley) · [Risks](#risks) ·
[Open questions](#open-questions)

## Specs

Drafts in `specs/`, expected to change. Each names the requirements in the
overview it meets.

| Spec | What | Status |
|---|---|---|
| [overview.md](specs/overview.md) | Goals, media, quality targets, requirements, architecture, glossary | Draft |
| [practices.md](specs/practices.md) | How it's built: what comes from Pley, the repository, Rust, migrations, API stability, testing, CI, versions, releases, security reports, docs, review | Draft |
| [ops.md](specs/ops.md) | Running the server: the programs, platforms, ports, configuration, the data folder and keys, backups, restoring, moving to another computer, upgrades, starting and stopping, logs, health, metrics, disk space, the command line, support bundles, no telemetry | Draft |
| [catalog.md](specs/catalog.md) | Libraries, works of every kind, files and copies, availability and wants, ids, metadata sources, people's data, access | Draft |
| [scanning.md](specs/scanning.md) | Scanning and metadata: finding changes per backend, settling, offline locations, reading files, names, sidecars, identifying and scoring, Needs a match, providers, fetching, refreshing, background work, speed | Draft |
| [playback.md](specs/playback.md) | Device profiles, the decision, choosing a copy, tracks, HDR, quality and Automatic on the server, sessions, streams, copies on other servers, markers | Draft |
| [accounts.md](specs/accounts.md) | Accounts and profiles, roles, limits, invitations, passwords, PINs, passkeys, two-step sign-in, single sign-on, confirming for administration, sessions, switching profile, app passwords, app, Jellyfin and tool tokens, scopes, Quick Connect approval | Draft |
| [api.md](specs/api.md) | Conventions, versions, types, sign-in and scopes, errors, keyset listings, server-composed screens, media addresses, events, remote control, the OpenAPI document | Draft |
| [web.md](specs/web.md) | The web client: stack, shape, signing in, first-run setup, home, libraries, a work's page, search, the player, music, Live TV, the calendar, requests (phase 6), casting and remote, account, administration, activity, accessibility, languages, browsers, performance, security, testing | Draft |
| [notifications.md](specs/notifications.md) | Notifications: kinds for everyone, security and administrators, channels (web client, web push, email, ntfy, Discord), choosing, grouping, quiet hours, the `Notifier` role | Draft |
| [integrations.md](specs/integrations.md) | The shared layer for everything outside: integrations, connections, roles, settings and secrets, health, budgets, the read proxy | Draft |
| [sources.md](specs/sources.md) | The source layer: one Rust trait for local folders, shares, other servers, S3, debrid | Draft |
| [live.md](specs/live.md) | Providers combined into one channel list, feed choice, connections and who comes first, recordings, Live TV through sources | Draft |
| [automation.md](specs/automation.md) | Wanted works, following and the calendar (version 1); requests, built-in downloads (indexers, release choice, download clients, import) and Radarr and Sonarr connections (phase 6, outlined) | Draft |
| [casting.md](specs/casting.md) | Casting to Google Cast, AirPlay and DLNA devices from the web client, with the server as sender; device models, pairing, Live TV casting; DLNA TVs as cast targets and browsing the server (phase 11) | Draft |
| [moving-in.md](specs/moving-in.md) | Moving in from Plex (libraries, people and limits, watch state, collections and smart collections, matches, edits, chosen artwork, markers, recording rules), moving in again; Jellyfin sketched, not planned | Draft |
| [federation.md](specs/federation.md) | Other servers as sources: pairing scope, the change feed, identification | Draft |
| [remote.md](specs/remote.md) | Reaching the server from away: the ways (Tailscale, Funnel, a reverse proxy, the away relay), their guides, the check from outside, the away relay (end to end, certificates, limits, what it keeps), being on the internet | Draft |
| [pairing.md](specs/pairing.md) | Server keys and ids, connections over iroh, relays, invitations, pairing your own servers, sharing back, events, grants, players and sources, ending, versions | Draft |
| [jellyfin.md](specs/jellyfin.md) | The Jellyfin-compatible API: what it maps, sign-in and Quick Connect, profiles as users, playback, Live TV, remote control, discovery, the apps tested | Draft |
| [plex.md](specs/plex.md) | The Plex-compatible API for tools: Kometa, Tautulli, `python-plexapi`; tokens, integer keys, editing, filters, collections and hubs, sessions and notifications, checked against Plex's OpenAPI document | Draft |

## Phases

Each phase ends usable, with docs and tests, in American English; other
languages come with the version 1 release.

| Phase | What | Done when |
|---|---|---|
| 0. Foundations | Workspace, CI (clippy, fmt, tests, license checks, `cargo deny`), the transcoder brought over from Pley, the catalog's schema for every kind, the integrations layer, sign-in with a password, OpenAPI generation, the event stream, the job queue and scheduler ([overview.md](specs/overview.md#work-and-the-scheduler)); the data folder, keys, configuration and logs ([ops.md](specs/ops.md)); Docker images and archives built in CI; a measurement of iroh (below) | A signed-in web client lists an empty library from the generated TypeScript library, on the Synology, from the Docker image built in CI, and iroh's measurement is written up |
| 1a. Library and playback | The web client's visual design pass first ([web.md](specs/web.md#open-questions)); the source traits with the `local` backend and the read proxy, scanning, metadata, artwork, owner's own media, browsing, search, home rows, playback decisions, direct play and transcoding with Automatic quality, watch state, accounts and profiles (age limits, invitations, PINs, sessions), backups; a thin first slice of 1b, to prove its riskiest path early: the Jellyfin-compatible API's sign-in, opening a movie, playing it and reporting progress, and importing one profile's resume positions from Plex ([the early resume check](specs/jellyfin.md#the-early-resume-check)) | Your own library scans, matches and plays in the browser, Automatic quality included, and comes back whole from a backup; and a movie resumes on the Apple TV from its imported Plex position, then in the browser from where the Apple TV stopped; and with a movie's HD copy offline and its 4K copy reachable in a library one profile can't see, browsing, the available filter, the show counts and starting playback agree for both profiles |
| 1b. Leaving Plex | The rest of moving in from Plex (users as profiles, libraries and matches, watch state, progress, ratings, collections and smart collections, playlists, edits, artwork, markers); the rest of the Jellyfin-compatible API, for all of 1a, with Jellyfin tokens, Quick Connect, remote control and discovery, checked with Swiftfin and Infuse on Apple TV, iPhone and iPad, and Infuse and Jellyfin Media Player on the Mac, and Jellyfin for Android TV on Fire TV (a secondary check); casting titles to AirPlay devices; tool tokens, and the Plex-compatible API for tools with Kometa tested | A household moves off Plex, keeps its place in every show, and watches on it on the Apple TV for a month with Plex turned off, served from the Synology; Kometa runs its collections and overlays against it |
| 1c. Ready for others | The first public release: the Docker image and the Synology package, and a getting-started guide in the user docs; two-step sign-in, and single sign-on through OpenID Connect, tested against Authelia, Authentik and tsidp; app passwords; notifications in the web client, by web push, email, ntfy and Discord, with following shows, which new-episode notifications go by; reaching the server from away: the guides for Tailscale, Funnel and a reverse proxy, and the check from outside ([remote.md](specs/remote.md)) | 0.1 is released and installs on the Synology, by its package and in Docker, and a phone on mobile data plays from it through Tailscale Funnel after the guide's check |
| 1d. Tools and extras | Each shipped as its own 0.x release when ready: Tautulli tested against the Plex-compatible API; requests through Seerr and Home Assistant, each tested against the Jellyfin-compatible API; casting to Google Cast devices; watching together, in the web client and through Jellyfin's SyncPlay; converted downloads in the web client; where to watch on a work's page; the calendar of episodes to come; `.strm` files; Android phone apps checked in the emulator | A title requested in Seerr arrives through Sonarr and plays, and Home Assistant shows and controls a session; two accounts watch a movie together, one in the web client and one in Jellyfin Media Player, and stay within 100 ms through a pause and a seek; a season downloads smaller and plays offline on a laptop |
| 2. Live TV | IPTV and HDHomeRun, providers combined into one channel list, feed choice, guides (XMLTV, the providers' own, and Schedules Direct) with programs matched to works, the live buffer, recordings by rule imported as library items, with their notifications; recordings on the calendar; Plex's DVR recording rules brought when moving in; HDHomeRun tested against Threadfin and a fake; Live TV in the Jellyfin-compatible API; casting channels | A recorded episode appears in its show beside downloaded ones and plays, and a channel plays on the Apple TV (in Swiftfin or Infuse where they show Jellyfin's Live TV, else in the web client on the Mac) |
| 3. Sources | The `server` backend: server keys and pairing, source mode, the change feed, owner's metadata, grants and relaying, Live TV shared with paired viewers after local ones; pairings' notifications; own servers first, then friends | A movie on the Mac plays on the Apple TV from the Synology's library, with the Synology as the home server and the Mac as a source, and a show shared by a server under another owner plays (one on Proxmox set up as a friend's, and a real friend's in the beta) |
| Version 1 release | A beta with real households; the Windows installers, the Unraid template and the release archives, and every release file signed ([practices.md](specs/practices.md#releases)); the secondary platforms checked ([practices.md](specs/practices.md#devices)); the interface and the user docs translated into the languages chosen, and the user docs complete; a security review; the benchmarks meeting the quality targets ([overview.md](specs/overview.md#quality-targets)) | 1.0.0 is released, after a beta with no known bug that loses data or breaks a pairing |
| 4. Music and audiobooks | Music first: artists, albums, tracks, MusicBrainz, the queue, gapless playback, casting to AirPlay and Cast speakers and speaker groups. Then audiobooks, on the same audio playback: books, chapters across one file or many, progress across devices, playback speed, sleep timer, bookmarks, authors, narrators and series from Audnexus and Open Library; music and audiobooks in the Jellyfin-compatible API (Finamp, Symfonium) | An album plays gaplessly from the web client, and a book resumes at its chapter on another device |
| 5. Native apps | The apps' license decided first (below, under Risks); Apple apps first (iPhone, iPad, Apple TV), with the Swift client library, downloads the app keeps and manages offline (on 1d's converted downloads) and audiobooks with offline listening; then Android (phone and TV), Samsung and LG, in an order decided then, with the Kotlin client library | The Apple apps play, resume and download for offline on an iPhone and an Apple TV; then each other app does the same on its devices |
| 6. Automation | Requests in the server itself: Discover, asking, approval and limits, notifications; built-in downloads: quality profiles and custom formats, indexers, download clients, import and rename, upgrades; or wanted works sent to Radarr and Sonarr instead; moving in from Radarr, Sonarr and Seerr; movie releases on the calendar | A title requested in the web client arrives and plays with no other tool running |
| 7. Extensions | Webhooks and extension tokens (EXT-1), WebAssembly providers and indexer definitions (EXT-2; their spec is written for this phase), subtitle providers (OpenSubtitles first), more notifiers (Telegram, Pushover, Gotify) | Trakt scrobbling and a notifier work as extensions |
| 8. More backends | The `object` backend (S3-compatible buckets, Google Cloud, Azure, WebDAV), debrid services as sources and download clients, the read cache, then native SMB | A library on a bucket plays without the server reading files in full, and a release sent to a debrid service plays without being copied |
| 9. Podcasts | Podcast subscriptions as wanted works, episodes downloaded by automation, how many to keep | A podcast's new episode downloads and plays |
| 10. Away relay | The away relay ([remote.md](specs/remote.md#the-away-relay)): the server's side (its iroh connection, its certificate by ACME, watching Certificate Transparency logs, the relay's check) and the project's relay service, once who runs and pays for it is settled and its domain is on the Public Suffix List. Needs nothing after version 1, so it can come before other phases | Swiftfin on an iPhone on mobile data signs in and plays through the project's relay, with nothing set up on the router, and a relay the owner runs does the same |
| 11. DLNA | DLNA TVs as cast targets (SSDP search, model rows, one MPEG-TS stream from the transcoder, `AVTransport` control), then TVs browsing the server as a DLNA media server, each given a profile, with its own security review ([casting.md](specs/casting.md#dlna-tvs)); the plain-HTTP question settled first | A movie cast from the web client plays on a Samsung and an LG TV, and a Samsung TV browses and plays the library as the profile it was given |
| 12. Ad breaks | Ad breaks found in recordings and marked to skip, never cut ([playback.md](specs/playback.md#ad-breaks)), with the transcoder's measurements they need; in the web client and as Jellyfin's `Commercial` segments | On the hand-marked set, most break time is found and almost no program time is marked, and a recording plays with "Skip ad break" in the web client and Swiftfin |
| 13. Passkeys | Passkeys in the web client, to sign in and as the second step ([accounts.md](specs/accounts.md#passkeys)); the away-from-home guide sets which name they belong to; the WebAuthn library's license checked first | An account signs in with a passkey in Chrome, Firefox and Safari at the server's HTTPS address, and is told plainly why not at another |

## Version 1

Phases 0 to 3 and the release step after them: movies, shows, Live TV and
DVR, and sources, with the web client as the only first-party client, the
Jellyfin-compatible API for phones, TVs and other players, and the
Plex-compatible API for tools such as Kometa. Music and audiobooks come
after version 1, in phase 4. The phases can overlap once phase 1b is
done.

Steps 0, 1a and 1b are tagged builds, used privately, in a private
repository. Phase 1c's 0.x release is the first public one, so
the name is needed by then; 1d, 2 and 3 follow as 0.x releases
([practices.md](specs/practices.md#versions)).

Version 1 has wanted works (for Live TV's recordings) and the calendar,
but no requests of its own and no built-in downloads. Requests come from
Seerr (Overseerr and Jellyseerr, merged), which people may already run: it
signs in through the Jellyfin-compatible API, sees what the library has,
and sends titles to Radarr and Sonarr, whose imports show up as they
arrive. Built-in automation (phase 6) brings requests into the server,
with downloads of its own or Radarr and Sonarr behind them, and moves
Seerr's requests and Radarr's and Sonarr's monitored titles in. It comes
after native apps, though the two can swap; nothing before it depends on
it.

Moving in from Jellyfin isn't planned: its sketch stays in
[moving-in.md](specs/moving-in.md#from-jellyfin) for anyone who will build
and test it.

Work is checked on reference hardware, in two tiers
([practices.md](specs/practices.md#devices)). Critical, for every phase's
"done when" and every release: a Synology DS920+ (the package, and the
Docker image in Container Manager), the reference machine for the
quality targets; macOS on Apple silicon (the archive, and the Docker
image); and an Apple TV, an iPhone, an iPad and the Mac as clients.
Secondary, before a release as time allows: Linux and Docker on a Proxmox
server, Windows on x86-64 and ARM64 in virtual machines, Raspberry Pis 4
and 3, and a Fire TV.

## Reused from Pley

Both are AGPL-3.0-only, so Pley's code can be copied, keeping its copyright
notices and saying where it came from.

| From Pley | For |
|---|---|
| `apps/transcoder`, `packages/transcoder-api` | The transcoder, almost unchanged |
| `apps/server/src/library` (walk, parse, NFO, sidecars, watcher) | The scanner |
| `apps/server/src/providers`, `metadata.rs`, `images.rs` | Metadata providers and the blob store |
| `auth/`, `oauth/`, `two_step.rs` | Sign-in, scopes, two-step |
| `livetv/` | Live TV: IPTV, guides, failover |
| `backup.rs`, `store.rs`, `i18n.rs` | Backups, storage clean-up, translations |
| `deploy/` | The Docker image, Windows installers, Synology package, Unraid template and service files, renamed ([ops.md](specs/ops.md#where-it-runs)) |
| `cast/`, `airplay/` | Casting to AirPlay devices from phase 1b, Google Cast from 1d |
| Requests and the Radarr and Sonarr connections | Requests and Radarr and Sonarr connections, in phase 6 |
| `jellyfin/` | The Jellyfin-compatible API, from phase 1b; Live TV, Quick Connect, remote control and discovery are new |
| `plex/` | The Plex-compatible API for tools, from phase 1b (Kometa) and 1d (Tautulli), without its playback |
| `import/` | Moving in from Plex, from phase 1b |
| Audiobook support (migrations 0055, 0056, 0062) | A starting point for audiobooks in phase 4 |
| `search/` | Typo-tolerant search, trigrams for Chinese and Japanese ([catalog.md](specs/catalog.md#search)) |
| `markers/`, `trickplay/`, `schedule.rs` | Intro and credits markers, seek previews, and the library-work rules that become the queue's Idle class ([scanning.md](specs/scanning.md#background-work)) |
| `rows.rs`, `categories.rs`, `collections.rs` | Home rows, next-up rules, collections and pinned rows ([catalog.md](specs/catalog.md#home-and-rows)) |
| `ratings/`, `labels.rs` | Age limits by rating system and label rules ([accounts.md](specs/accounts.md#age-limits)) |
| `strm.rs` | `.strm` files ([scanning.md](specs/scanning.md#strm-files)) |
| `events.rs` | The event bus behind the event stream |
| `discovery.rs`, `bonjour.rs` | Answering Jellyfin apps that look for servers, and mDNS |
| `docs/QUALITY.md`, `SECURITY.md` | The playback spec and the security model, adapted |

Not brought: the per-app players, the Plex-compatible API's playback, and
the schema (redesigned for global ids, sources and every kind of media).

## Risks

- **Running the away relay.** The project's relay is the one hosted piece:
  it costs money for every byte it carries, needs an abuse contact and a
  privacy notice, and needs its domain on the Public Suffix List before it
  can take more than a few dozen new servers a week. Who runs and pays
  for it is decided before phase 10 ([remote.md](specs/remote.md#open-questions));
  until then, everything else works without it.

- **Scope.** Version 1 holds two large ideas (one library from many
  sources, and Live TV), two compatibility APIs and moving in from Plex,
  mostly built by one person; built-in automation, the third idea, comes
  after it. Each step ends usable, from 1c as a public 0.x release, and
  sources wait until the library is solid. If version 1 runs long, these
  go first, in this order, to a release after it: sharing with friends'
  servers (own servers stay), HDHomeRun tuners (IPTV stays), Tautulli,
  Google Cast. Kometa and moving in from Plex stay.
- **Leaning on Seerr.** Until phase 6, requests depend on Seerr, which
  reads the library through the Jellyfin-compatible API and could break on
  a change on either side. A CI test runs Seerr against a test server
  ([jellyfin.md](specs/jellyfin.md#seerr)); if it can't be kept working,
  version 1 has no requests.
- **Automation and the law.** Built-in downloads must keep the server a
  neutral tool: no bundled indexers, no defaults that point anywhere, docs
  that say plainly people are responsible for what they download.
- **Reaching other servers.** iroh connects most servers directly through
  home routers, but behind carrier-grade NAT a pairing needs a relay: a
  paired server's, one the owner runs, or n0's if chosen. Setup must make
  that choice plain ([pairing.md](specs/pairing.md#relays)).
- **iroh at the center of federation.** A young 1.0 (June 2026) carries
  every request between servers. It is kept behind one crate,
  `federation-transport`, so it could be replaced without changing the
  protocol; the relay is ours to run either way.
- **iroh's speed is unmeasured for this use.** Direct paths should carry
  media easily, but relayed paths, and QUIC's encryption on CPUs without
  AES instructions (a Raspberry Pi 4), may not. Phase 0 measures it,
  before the sources phase depends on it: on the Synology and the Mac
  first, then a Raspberry Pi 4 and Linux on Proxmox; direct, over
  Tailscale and through the server's own relay; how many 20 and 80 Mbps
  streams each carries, and the CPU each stream costs. Results short of
  that change the defaults or the transport before phase 3.
- **Copies elsewhere relayed to players.** Players don't speak iroh, so
  without a source's player address the home server relays, using its
  upload for people watching away from home.
- **Jellyfin's apps are the only apps at first.** Version 1 depends on
  them for every phone and TV: on what Jellyfin's API can express, on
  apps changing as Jellyfin's server does, and on features the server has
  but Jellyfin's apps don't show (Automatic quality, sources' badges).
  The tested apps and versions are listed and checked in CI where they
  have SDKs, and the server reports a Jellyfin version they accept.
- **Few platforms tested on devices.** The Synology and macOS are checked
  for everything, the other servers and the Fire TV before releases as
  time allows ([practices.md](specs/practices.md#devices)); Android phone
  apps in the emulator, and the rest only as people report them
  ([jellyfin.md](specs/jellyfin.md#apps-tested)).
  Roku may not work, and the docs must say so. Samsung and LG TVs have no
  app until phase 5: Jellyfin's apps for them need jellyfin-web served,
  which the server doesn't do. Until then, people use the web client in
  the TV's browser or cast to it; casting to DLNA TVs (phase 11) helps
  TVs left without an app.
- **Keeping Kometa working.** The Plex-compatible API follows Plex's
  published document, but Kometa relies on more than it documents, and
  Plex can change both. Kometa runs in CI against a test server
  ([plex.md](specs/plex.md#testing)), and the document's version is moved
  forward on purpose.
- **Native apps in app stores.** The App Store's terms add restrictions
  the GNU licenses don't allow, so AGPL apps can't take outside
  contributions and still be published there. The native apps' license is
  decided when phase 5 starts: the AGPL with a permission for app stores,
  MPL-2.0 or Apache-2.0. Pley's app code can be reused under another
  license only with its authors' permission; without it, the apps take
  Pley's ideas, not its code.
- **Pley's future.** Two servers by the same people split attention.

## Open questions

1. **The languages for version 1.** Until then it's American English
   only; which languages its release adds (Pley's are French, Spanish,
   and Simplified and Traditional Chinese, whose translations can carry
   over) is decided before the release step. Nothing in the design
   depends on the answer: words are in catalogs per language, and
   sorting covers every language ([catalog.md](specs/catalog.md#storage)).
2. **The name.** Needed by phase 1c's release, the first public one: for
   the public repository, packages and domain, the project's own GitHub
   organization (it doesn't live under pley-media-server), and registering
   the TMDB and fanart.tv project keys, with TMDB's confirmation that a
   key may ship in open source builds
   ([scanning.md](specs/scanning.md#project-keys)).
