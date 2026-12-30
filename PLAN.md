# Plan

Bosh is a self-hosted media server written in Rust and licensed under
AGPL-3.0-only. See the [overview](specs/overview.md) for its goals and architecture.

This is a working plan. Phase numbers group related work and give the
specs stable references. We build features out of order when priorities
change or an opportunity comes up. Technical dependencies still apply.

Contents: [Priorities](#priorities) · [Specs](#specs) · [Phases](#phases) ·
[Under consideration](#under-consideration) · [Version 1](#version-1) ·
[Reused from Pley](#reused-from-pley) · [Risks](#risks) · [Open questions](#open-questions)

## Priorities

The [backlog (#426)](https://github.com/sibartlett/bosh/issues/426) sets the order of active batches
and records what’s paused. The [public roadmap](https://bosh.media/features/checklist/#roadmap-next)
groups planned features by priority without committing to dates. The [website instructions](site/AGENTS.md)
say when to update it.

## Specs

Check the relevant spec for what’s implemented. Update its build notes when behavior changes.
Use the [code map](docs/code-map.md) to find the implementation and tests. See
[hand checks](specs/hand-checks.md#waiting) for verification that still needs real devices.

| Spec | Scope |
|---|---|
| [overview.md](specs/overview.md) | Goals, media, quality targets, requirements, architecture, glossary |
| [practices.md](specs/practices.md) | How it's built: what comes from Pley, the repository, Rust, migrations, API stability, testing, CI, versions, releases, security reports, docs, review |
| [user-documentation.md](specs/user-documentation.md) | Public guides for watching and running Bosh, search, publishing and verification |
| [hand-checks.md](specs/hand-checks.md) | Checks run by hand on real machines (Synology, Linux, Windows, Raspberry Pi, Mac, network shares, clients), and where their results go |
| [ops.md](specs/ops.md) | Running the server: the programs, platforms, ports, configuration, the data folder and keys, backups, restoring, moving to another computer, upgrades, starting and stopping, [logs](specs/ops.md#logs), [places for addresses](specs/ops.md#places-for-addresses), health, metrics, disk space, the command line, support bundles, no telemetry |
| [catalog.md](specs/catalog.md) | Libraries, works of every kind, files and copies, availability and wants, ids, metadata sources, people's data, access |
| [scanning.md](specs/scanning.md) | Scanning and metadata: finding changes per backend, settling, offline locations, reading files, names, sidecars, identifying and scoring, Needs a match, providers, fetching, refreshing, background work, speed |
| [playback.md](specs/playback.md) | Device profiles, the decision, choosing a copy, tracks, HDR, quality and Automatic on the server, sessions, streams, copies on other servers, markers |
| [accounts.md](specs/accounts.md) | Accounts and profiles, roles, limits, invitations, passwords, PINs, passkeys, two-step sign-in, single sign-on, confirming for administration, sessions, switching profile, app passwords, app, Jellyfin and tool tokens, scopes, Quick Connect approval |
| [api.md](specs/api.md) | Conventions, versions, types, sign-in and scopes, errors, keyset listings, server-composed screens, media addresses, events, remote control, the OpenAPI document |
| [web.md](specs/web.md) | The web client: stack, shape, signing in, first-run setup, home, libraries, a work's page, search, the player, offline downloads, music, Live TV, the calendar, requests (phase 7), casting and remote, account, administration, activity, accessibility, languages, browsers, performance, security, testing |
| [notifications.md](specs/notifications.md) | Notifications: kinds for everyone, security and administrators, channels (web client, web push, email, ntfy, Discord), choosing, grouping, quiet hours, the `Notifier` role |
| [integrations.md](specs/integrations.md) | The shared layer for everything outside: integrations, connections, roles, settings and secrets, health, budgets, the read proxy |
| [sources.md](specs/sources.md) | The source layer: one Rust trait for local folders, shares, other servers, S3, debrid |
| [live.md](specs/live.md) | Providers combined into one channel list, feed choice, connections and who comes first, recordings, Live TV through sources |
| [automation.md](specs/automation.md) | Wanted works, following and the calendar (version 1); requests through Radarr and Sonarr (phase 7) and approvals (phase 8), outlined; built-in downloads (under consideration, outlined) |
| [casting.md](specs/casting.md) | Casting to Google Cast, AirPlay and DLNA devices from the web client, with the server as sender; device models, pairing, Live TV casting; DLNA TVs as cast targets and browsing the server (under consideration) |
| [moving-in.md](specs/moving-in.md) | Moving in from Plex (libraries, people and limits, watch state, collections and smart collections, matches, edits, chosen artwork, markers, recording rules), moving in again; Jellyfin sketched, not planned |
| [federation.md](specs/federation.md) | Other servers as sources: pairing scope, the change feed, identification |
| [remote.md](specs/remote.md) | Reaching the server from away: the ways (Tailscale, Funnel, a reverse proxy, and the away relay, under consideration), their guides, the check from outside, being on the internet |
| [pairing.md](specs/pairing.md) | Server keys and ids, connections over iroh, relays, port mapping, invitations, pairing your own servers, sharing back, events, grants, players and sources, ending, versions |
| [syncplay.md](specs/syncplay.md) | Jellyfin apps as the first clients of Bosh's proposed [shared join operations](specs/playback.md#joining-a-running-play) |
| [jellyfin.md](specs/jellyfin.md) | The Jellyfin-compatible API: what it maps, sign-in and Quick Connect, profiles as users, playback, Live TV, remote control, discovery, the apps tested |
| [plex.md](specs/plex.md) | The Plex-compatible API for tools: Kometa, Tautulli, `python-plexapi`; tokens, integer keys, editing, filters, collections and hubs, sessions and notifications, checked against Plex's OpenAPI document |
| [considered/](specs/considered/) | Designs [under consideration](#under-consideration) |

## Phases

Each phase ends usable, with docs and tests, in American English; other
languages come with the version 1 release.

| Phase | What | Done when |
|---|---|---|
| 0. Foundations | Workspace, CI (clippy, fmt, tests, license checks, `cargo deny`), the transcoder brought over from Pley, the catalog's schema for every kind, the integrations layer, sign-in with a password, OpenAPI generation, the event stream, the job queue and scheduler ([overview.md](specs/overview.md#work-and-the-scheduler)); the data folder, keys, configuration and logs ([ops.md](specs/ops.md)); Docker images and archives built in CI; a measurement of iroh (below); alongside it, the web client's visual design pass ([web.md](specs/web.md#open-questions)), so phase 1a starts from it | A signed-in web client lists an empty library from the generated TypeScript library, on the Synology, from the Docker image built in CI, and iroh's measurement and the design pass are written up |
| 1a. Library and playback | For one person: the source traits with the `local` backend and the read proxy, scanning, metadata, artwork, owner's own media, browsing, search, home rows, playback decisions, direct play and transcoding with Automatic quality, watch state; a thin first slice of 1c, to prove its riskiest path early: the Jellyfin-compatible API's sign-in, opening a movie, playing it and reporting progress ([the early resume check](specs/jellyfin.md#the-early-resume-check)) | Your own library scans, matches and plays in the browser, Automatic quality included; and a movie stopped partway in the browser resumes there on the Apple TV, then in the browser from where the Apple TV stopped |
| 1b. The household | Accounts and profiles, roles, limits and age limits, invitations, PINs, sessions and switching profile ([accounts.md](specs/accounts.md)); backups and restoring ([ops.md](specs/ops.md)) | The server comes back whole from a backup; and with a movie's HD copy offline and its 4K copy reachable in a library one profile can't see, browsing, the available filter and starting playback agree for both profiles |
| 1b2. Shows | Shows, seasons and episodes: scanned from their folders and names, matched on TMDB, with their artwork and credits; their pages in the web client; episodes played in order, next-up and Continue Watching; profiles' limits and the available filter counting them; and a thin slice of the Jellyfin-compatible API for them, as 1a had for movies | A show's library scans and matches, its episodes play one after another in the browser with next-up and Continue Watching right, a limited profile sees only what its limits allow, with the show counts agreeing, and an episode stopped in the browser resumes there on the Apple TV |
| 1b3. Activity | Administrators' Activity ([web.md](specs/web.md#activity)): the server's numbers (the computer's and Bosh's processor and memory sampled every 10 seconds, an hour kept in memory and minute averages for 30 days; conversions counted by hardware and processor; free space per disk) ([ops.md](specs/ops.md#metrics)); the activity routes and events, the jobs routes (pause and resume a kind, run now, cancel) and the history query, each following who sees whose sessions ([accounts.md](specs/accounts.md#sessions)); and the web client's Now playing, Stop with a message, Tasks, Dashboard and History | With a movie playing in the browser and an episode on the Apple TV in Swiftfin, the owner sees both, each with its play mode, and stops the Apple TV's with a message Swiftfin shows; an administrator who isn't the owner doesn't see the owner's; a kind paused in Tasks stays paused across a restart; and the numbers agree with `top` on the Synology within 5 points |
| 1c. Leaving Plex | Moving in from Plex (users as profiles, libraries and matches, watch state, progress, ratings, collections and smart collections, playlists, edits, artwork, markers); the rest of the Jellyfin-compatible API, for all of 1a, 1b and 1b2, with Jellyfin tokens, Quick Connect, remote control and discovery, checked with Swiftfin and Infuse on Apple TV, iPhone and iPad, and Infuse and Jellyfin Media Player on the Mac, and Jellyfin for Android TV on Fire TV (a secondary check), and metadata editing through it; tool tokens with scopes, and the Plex-compatible API for tools with Kometa tested; collections and playlists, My List, seek previews, markers and resized pictures. See [Plex matches](specs/moving-in.md#matches). | A household moves off Plex, keeps its place in every show, and watches on it on the Apple TV for a month with Plex turned off, served from the Synology; Kometa runs its collections and overlays against it |
| 1d. Ready for others | The first public release: the repository made public under the project's own organization ([practices.md](specs/practices.md#ci)); the Docker image and the Synology package, and a getting-started guide in the user docs; two-step sign-in and passkeys, and single sign-on through OpenID Connect, tested against Authelia, Authentik and tsidp; app passwords; notifications in the web client, by web push, email, ntfy and Discord, with following shows, which new-episode notifications go by; reaching the server from away: the guides for Tailscale, Funnel and a reverse proxy named in Settings, and the check from outside ([remote.md](specs/remote.md)) | 0.1 is released and installs on the Synology, by its package and in Docker, and a phone on mobile data plays from it through Tailscale Funnel after the guide's check |
| 1e. Tools and extras | Each shipped as its own 0.x release when ready: Tautulli tested against the Plex-compatible API; Home Assistant tested against the Jellyfin-compatible API, in CI and on a real installation; synchronized playback across an account's own devices, in the web client and through [Jellyfin's SyncPlay](specs/syncplay.md); where to watch on a work's page; the calendar of episodes to come; subtitles found on OpenSubtitles from the player ([playback.md](specs/playback.md#subtitles)); `.strm` files; Android phone apps checked in the emulator | Home Assistant shows and controls a session; a laptop's web client and Jellyfin Media Player on the same account play a movie together and stay within 100 ms through a pause and a seek, with one resume point written |
| 1f. Offline in the web client | The [installed web app](specs/web.md#offline-downloads) collects queued downloads, plays them offline and syncs progress on reconnect. The server [converts and shares copies](specs/playback.md#converted-downloads), checks chunks and cleans up storage. The web client shows the queue in Activity and sets the storage budget in Playback. [Web push](specs/notifications.md#downloads-by-web-push) covers ready and stalled downloads. See [device checks](specs/hand-checks.md) CLI-22, CLI-23 and CLI-24. | A season asked for on the laptop is on the phone by the evening, collected while the app was open, and plays on a flight with no signal; what was watched there is the server's once the phone is back online |
| 2. Your own servers (after 1.0) | The `server` backend between servers under one owner: server keys, `own` pairings made from the home server ([pairing.md](specs/pairing.md#pairing-your-own-servers)), grants with every right, source mode, the change feed, owner's metadata, relaying, port mapping as an opt-in, and pairings' notifications ([federation.md](specs/federation.md)) | A movie on the Mac plays on the Apple TV from the Synology's library, with the Synology as the home server and the Mac as a source |
| 3. Live TV | IPTV and HDHomeRun, providers combined into one channel list, feed choice, guides (XMLTV, the providers' own, and Schedules Direct) with programs matched to works, the live buffer, recordings by rule imported as library items, with their notifications; recordings on the calendar; Plex's DVR recording rules brought when moving in; HDHomeRun tested against Threadfin and a fake; Live TV in the Jellyfin-compatible API; the web client's guide, player and recordings; casting channels to Google Cast and AirPlay; Live TV shared with your own paired servers' viewers, after local ones (needs phase 2, so after 1.0) | A recorded episode appears in its show beside downloaded ones and plays, and a channel plays on the Apple TV (in Swiftfin or Infuse where they show Jellyfin's Live TV, else in the web client on the Mac) |
| 4. Friends' servers (after 1.0) | `friend` pairings with servers under another owner: invitation links, grants with chosen rights and limits, what each side sees, sharing back, changing and ending a pairing ([pairing.md](specs/pairing.md#invitations)), and Live TV shared with friends' viewers after local ones | A show shared by a server under another owner plays (one on Proxmox set up as a friend's, and a real friend's in the beta) |
| Version 1 release | A beta with real households; the Windows installers, the Unraid template and the release archives, and every release file signed ([practices.md](specs/practices.md#releases)); the secondary platforms checked ([practices.md](specs/practices.md#devices)); the interface and the user docs translated into the languages chosen, and the user docs complete; a security review; the benchmarks meeting the quality targets ([overview.md](specs/overview.md#quality-targets)) | The household workflows below pass in beta with no known data-loss bugs |
| 5a. Music | Artists, albums, tracks, MusicBrainz, the queue, gapless playback, casting to AirPlay and Cast speakers and speaker groups; music in the Jellyfin-compatible API (Finamp, Symfonium) | An album plays gaplessly from the web client and in Finamp |
| 5b. Audiobooks | On music's audio playback: books, chapters across one file or many, progress across devices, playback speed, sleep timer, bookmarks, authors, narrators and series from Audnexus and Open Library; audiobooks in the Jellyfin-compatible API | A book resumes at its chapter on another device |
| 6a. Apple apps | The apps' license decided first (below, under Risks); iPhone, iPad and Apple TV, with the Swift client library: downloads the app keeps and manages offline, as they are or converted smaller on the server ([playback.md](specs/playback.md#converted-downloads)), audiobooks with offline listening, and synchronized playback with the account's other devices | The Apple apps play, resume and download for offline on an iPhone and an Apple TV |
| 6b. Other apps | Android (phone and TV), Samsung and LG, in an order decided then, with the Kotlin client library | Each app plays, resumes and downloads for offline on its devices |
| 7. Requests | One Request button (AUTO-1, AUTO-5) on a work, on a show's missing seasons, and wherever a title that isn't here is met (Search everywhere, box sets, people, More like this, My List), sent straight to a Radarr or Sonarr connection with the `Fulfiller` role, whose progress shows on the work and on Requests and whose imports are added as they arrive (AUTO-9); Radarr's and Sonarr's monitored titles shown as wants; titles that aren't here kept as TMDB references; no approval; then Discover (RQ6), split in RQ9 into [Requests' rows](specs/catalog.md#requests-rows) of titles that aren't here and Home's [Because you watched and Coming soon](specs/catalog.md#because-you-watched-and-coming-soon). Movie releases on the calendar follow later ([automation.md](specs/automation.md#phase-7-requests-through-radarr-and-sonarr)) | A film that isn't in the library, found with Search everywhere and requested, arrives through Radarr and plays, and a missing season requested arrives through Sonarr, their progress shown while they downloaded; checked against real Radarr and Sonarr in Docker on a test machine |
| 8. Approvals | For other members (AUTO-5): requests that wait for an administrator or a rule, approving and declining on Requests, the bell's **Needs attention**, and the approved and declined notifications ([automation.md](specs/automation.md#phase-8-approvals)) | A member requests a season, an administrator approves it, Sonarr gets it and the member sees it's ready on the Requests page |
| 8 follow-up. Seerr import | One-time import of existing requests (AUTO-8) after native requests work | Imported requests retain their status and the requester’s Bosh profile |
| 9. More backends | The `object` backend (S3-compatible buckets, Google Cloud, Azure, WebDAV), debrid services as sources, the read cache, then native SMB | A library on a bucket plays without the server reading files in full, and a file in a debrid account plays without being copied |

## Under consideration

Not committed, and in no order. Each is worth doing for the reason given,
and is taken on, with a phase number, when what it waits for is settled.
The design keeps room for all of them where that costs little: the
catalog's kinds (podcasts among them), the source traits, the
integrations' roles, the job queue, the public API's scopes. That room
stays unless there's a reason to remove it.

| Item | What | Why | Waits for |
|---|---|---|---|
| Built-in downloads | Quality profiles and custom formats, indexers, download clients, import and rename, upgrades (AUTO-2 to AUTO-4); debrid services as download clients; moving in from Radarr and Sonarr (AUTO-8's other half) | Automation without other tools | Phase 7 proving the wants flow; the legal care in [Risks](#risks) |
| Watch together across accounts | Groups with other accounts on the server, by invitation, seeing only what each may see ([playback.md](specs/playback.md#synchronized-playback)) | Movie nights with friends | Phase 1e's groups within an account proving the sync; the privacy rules for who sees what a group plays |
| Extensions | Webhooks and extension tokens (EXT-1), WebAssembly providers and indexer definitions (EXT-2), subtitle providers beyond OpenSubtitles, more notifiers (Telegram, Pushover, Gotify) | Features beyond the core, outside it | The public API settling after version 1 |
| Podcasts | Subscriptions as wanted works, episodes downloaded, how many to keep | The last kind in the catalog | Built-in downloads, or a simpler fetcher of its own |
| Away relay | Reaching the server from away with no setup ([considered/away-relay.md](specs/considered/away-relay.md)) | The gap people leaving Plex feel most | Who runs and pays for it; its domain on the Public Suffix List |
| DLNA | DLNA TVs as cast targets, then TVs browsing the server ([considered/dlna.md](specs/considered/dlna.md)) | TVs with no app | The plain-HTTP question; the transcoder's single-stream output |
| Ad breaks | Ad breaks in recordings, marked to skip, never cut ([considered/ad-breaks.md](specs/considered/ad-breaks.md)) | Recordings from commercial channels | The transcoder's measurements; a hand-marked test set |
| No spoilers | Unseen episodes' thumbnails and summaries hidden, and for reality shows their titles and cast, as a profile chooses ([considered/no-spoilers.md](specs/considered/no-spoilers.md)) | Competitions and dramas watched later than they air | Reading TMDB's show type; a design for the setting and hidden episodes |
| Other media servers as sources | Libraries on a Jellyfin, Emby or Pley server read as a source, signed in as a user there, streamed as they play; Plex only for the household's own server, on the local network, during a move, signed in as its owner, with friends' Plex shares left to a later decision ([considered/media-server-sources.md](specs/considered/media-server-sources.md)) | A friend's server that shares with you, and the household's own old server during a gradual move | Phase 2's `server` backend (remote reads, the start-of-file cache, health); for friends' Plex shares only, two hand checks (PLX-2, PLX-3) |

## Version 1

**Bosh 1.0 is for a household running one server.** The first public
release is 0.1 (phase 1d). The [0.x releases](specs/practices.md#versions)
let households try features as they become ready. The 1.0 beta should
demonstrate that a household can:

- Set up a server, add movies and shows, bring over a Plex library, and
  restore a backup without losing profiles, settings or watch history.
- Give each person a profile, enforce parental controls and manage devices.
- Play and resume reliably in the web app and compatible Jellyfin apps,
  cast to a TV, and use the Plex-compatible API for tools.
- Send downloads to another device, watch offline and sync progress
  when it reconnects (phase 1f).
- Watch and record Live TV, then play recordings from the library
  (the single-server parts of phase 3).
- Request a movie or season, approve it manually or by rule, track it
  through Radarr or Sonarr and watch it when it arrives (phases 7 and 8).
  Households that add files themselves can leave automation off.

The web app remains the only first-party client for 1.0. Pairing your own
servers (phase 2), sharing with friends (phase 4) and sharing Live TV
across servers follow 1.0. The one-time Seerr import and movie release
calendar are separate follow-ups to native requests and fulfillment.
Music, audiobooks and native apps also follow 1.0.

[Built-in downloads](#under-consideration) here means finding and fetching
new media. [Offline downloads](specs/web.md#offline-downloads) let people watch media from their library without a connection.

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
| `apps/transcoder`, `packages/transcoder-api` | The transcoder, with reading through the read proxy and whole-file conversions added ([playback.md](specs/playback.md#the-transcoder)) |
| `apps/server/src/library` (walk, parse, NFO, sidecars, watcher) | The scanner |
| `apps/server/src/providers`, `metadata.rs`, `images.rs` | Metadata providers and the blob store |
| `auth/`, `oauth/`, `two_step.rs` | Sign-in, scopes, two-step |
| `livetv/` | Live TV: IPTV, guides, failover (`crates/live`, with the role crate `live-api` and the integrations `live-m3u`, `live-xtream`, `live-hdhomerun`, `live-xmltv` and `schedulesdirect`) |
| `backup.rs`, `store.rs`, `i18n.rs` | Backups, storage clean-up, translations (`i18n.rs` and its English catalog are brought: the `i18n` crate) |
| `deploy/` | The Docker image, Windows installers, Synology package, Unraid template and systemd and launchd service files, renamed ([ops.md](specs/ops.md#where-it-runs)) |
| `cast/`, `airplay/` | Casting to Google Cast and AirPlay devices, built during phase 1b |
| Requests and the Radarr and Sonarr connections | Requests and the Radarr and Sonarr connections in phase 7, approvals in phase 8 |
| `jellyfin/` | The Jellyfin-compatible API (`crates/jellyfin`), from phase 1a's first slice; Live TV, Quick Connect, remote control and discovery are new |
| `plex/` | The Plex-compatible API for tools, from phase 1c (Kometa) and 1e (Tautulli), without its playback |
| `import/` | Moving in from Plex (`crates/moving-in`), built ahead of phase 1c |
| Audiobook support (migrations 0055, 0056, 0062) | A starting point for audiobooks in phase 5 |
| `search/` | Typo-tolerant search, trigrams for Chinese and Japanese ([catalog.md](specs/catalog.md#search)) |
| `markers/`, `trickplay/`, `schedule.rs` | Intro and credits markers, seek previews, and the library-work rules that become the queue's Idle class ([scanning.md](specs/scanning.md#background-work)) |
| `rows.rs`, `collections.rs` | Home rows, next-up rules, collections and pinned rows ([catalog.md](specs/catalog.md#home-and-rows)) |
| `disks.rs` | Which storage a file is read from, so seek previews read one file at a time from each (`crates/disks`) |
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
  for it is decided before it's taken on ([considered/away-relay.md](specs/considered/away-relay.md#open-questions));
  everything else works without it.

- **Scope.** Test the household workflows together during the 0.x releases.
  Track the Seerr import and movie release calendar separately so neither
  delays native requests. Keep federation out of the 1.0 release criteria.
- **Importing requests.** A Seerr account may have no matching Bosh
  profile. Decide how an administrator resolves unmatched requesters before
  building the importer.
- **Automation and the law.** Built-in downloads, if taken on, must keep the server a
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
- **iroh's cost.** The first round of measurements (on the Synology, a
  Raspberry Pi 4 and Linux on Proxmox) met the minimums easily, and
  between homes iroh held up better than TLS. But it costs several times
  TLS's CPU per megabit (about a fifth of a Synology core per 100 Mbps),
  and one connection runs on about one core, though several connections
  use several cores. On CPUs without AES instructions it needs ChaCha20,
  which both ends must agree on. A second round found that direct paths
  between homes need the relay's address discovery
  ([pairing.md](specs/pairing.md#relays)). The pass mark is now a cost
  per 100 Mbps on the Synology, which iroh meets. A third round measured
  Tailscale: on one home network iroh moves off the tailnet by itself;
  over the tailnet alone the Synology pays for WireGuard in software too,
  about two thirds of a core per 100 Mbps, short of the pass mark but
  enough for a home's upload. Still open: real NATs between homes. Port
  mapping is an opt-in, off by default
  ([pairing.md](specs/pairing.md#port-mapping)); the phase 4 beta shows
  whether it helps. The method is in
  [pairing.md](specs/pairing.md#measuring-the-transport), the results in
  [bench-results](bench-results/2026-11-23-iroh.md), its
  [second round](bench-results/2026-11-23-iroh-round-2.md) and
  [third](bench-results/2026-11-24-iroh-tailscale.md).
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
  app until phase 6b: Jellyfin's app for LG needs jellyfin-web served,
  which the server doesn't do, and its app for Samsung hasn't been tried.
  Until then, people use the web client in the TV's browser or cast to it;
  casting to DLNA TVs, under consideration, would help TVs left without an
  app.
- **Keeping Kometa working.** The Plex-compatible API follows Plex's
  published document, but Kometa relies on more than it documents, and
  Plex can change both. Kometa runs in CI against a test server
  ([plex.md](specs/plex.md#testing)), and the document's version is moved
  forward on purpose.
- **Native apps in app stores.** The App Store's terms add restrictions
  the GNU licenses don't allow, so AGPL apps can't take outside
  contributions and still be published there. The native apps' license is
  decided when phase 6 starts: the AGPL with a permission for app stores,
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
2. **The project's home**, needed by phase 1d's release,
   the first public one. The project plans to move to its own GitHub organization.
   Open decisions include package hosting and the domain. Releases carry no
   project keys, so there are none to register
   ([scanning.md](specs/scanning.md#project-keys)).
