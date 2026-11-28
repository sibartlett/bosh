# Plan

The order of work for **Bosh** (binaries and ids `bosh`), a new
self-hosted media server, in Rust, under the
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
| [hand-checks.md](specs/hand-checks.md) | Checks run by hand on real machines (Synology, Linux, Windows, Raspberry Pi, Mac, network shares, clients), and where their results go | Draft |
| [ops.md](specs/ops.md) | Running the server: the programs, platforms, ports, configuration, the data folder and keys, backups, restoring, moving to another computer, upgrades, starting and stopping, logs, health, metrics, disk space, the command line, support bundles, no telemetry | Draft |
| [catalog.md](specs/catalog.md) | Libraries, works of every kind, files and copies, availability and wants, ids, metadata sources, people's data, access | Draft |
| [scanning.md](specs/scanning.md) | Scanning and metadata: finding changes per backend, settling, offline locations, reading files, names, sidecars, identifying and scoring, Needs a match, providers, fetching, refreshing, background work, speed | Draft |
| [playback.md](specs/playback.md) | Device profiles, the decision, choosing a copy, tracks, HDR, quality and Automatic on the server, sessions, streams, copies on other servers, markers | Draft |
| [accounts.md](specs/accounts.md) | Accounts and profiles, roles, limits, invitations, passwords, PINs, passkeys, two-step sign-in, single sign-on, confirming for administration, sessions, switching profile, app passwords, app, Jellyfin and tool tokens, scopes, Quick Connect approval | Draft |
| [api.md](specs/api.md) | Conventions, versions, types, sign-in and scopes, errors, keyset listings, server-composed screens, media addresses, events, remote control, the OpenAPI document | Draft |
| [web.md](specs/web.md) | The web client: stack, shape, signing in, first-run setup, home, libraries, a work's page, search, the player, music, Live TV, the calendar, requests (phase 8), casting and remote, account, administration, activity, accessibility, languages, browsers, performance, security, testing | Draft |
| [notifications.md](specs/notifications.md) | Notifications: kinds for everyone, security and administrators, channels (web client, web push, email, ntfy, Discord), choosing, grouping, quiet hours, the `Notifier` role | Draft |
| [integrations.md](specs/integrations.md) | The shared layer for everything outside: integrations, connections, roles, settings and secrets, health, budgets, the read proxy | Draft |
| [sources.md](specs/sources.md) | The source layer: one Rust trait for local folders, shares, other servers, S3, debrid | Draft |
| [live.md](specs/live.md) | Providers combined into one channel list, feed choice, connections and who comes first, recordings, Live TV through sources | In progress |
| [automation.md](specs/automation.md) | Wanted works, following and the calendar (version 1); Radarr and Sonarr connections (phase 7) and requests (phase 8), outlined; built-in downloads (under consideration, outlined) | Draft |
| [casting.md](specs/casting.md) | Casting to Google Cast, AirPlay and DLNA devices from the web client, with the server as sender; device models, pairing, Live TV casting; DLNA TVs as cast targets and browsing the server (under consideration) | Draft |
| [moving-in.md](specs/moving-in.md) | Moving in from Plex (libraries, people and limits, watch state, collections and smart collections, matches, edits, chosen artwork, markers, recording rules), moving in again; Jellyfin sketched, not planned | Draft |
| [federation.md](specs/federation.md) | Other servers as sources: pairing scope, the change feed, identification | Draft |
| [remote.md](specs/remote.md) | Reaching the server from away: the ways (Tailscale, Funnel, a reverse proxy, and the away relay, under consideration), their guides, the check from outside, being on the internet | Draft |
| [pairing.md](specs/pairing.md) | Server keys and ids, connections over iroh, relays, port mapping, invitations, pairing your own servers, sharing back, events, grants, players and sources, ending, versions | Draft |
| [jellyfin.md](specs/jellyfin.md) | The Jellyfin-compatible API: what it maps, sign-in and Quick Connect, profiles as users, playback, Live TV, remote control, discovery, the apps tested | Draft |
| [plex.md](specs/plex.md) | The Plex-compatible API for tools: Kometa, Tautulli, `python-plexapi`; tokens, integer keys, editing, filters, collections and hubs, sessions and notifications, checked against Plex's OpenAPI document | Draft |
| [considered/](specs/considered/) | Designs for items under consideration, kept so a decision to take one on starts from something: the away relay, DLNA, ad breaks, passkeys | Under consideration |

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
| 1c. Leaving Plex | Moving in from Plex (users as profiles, libraries and matches, watch state, progress, ratings, collections and smart collections, playlists, edits, artwork, markers); the rest of the Jellyfin-compatible API, for all of 1a, 1b and 1b2, with Jellyfin tokens, Quick Connect, remote control and discovery, checked with Swiftfin and Infuse on Apple TV, iPhone and iPad, and Infuse and Jellyfin Media Player on the Mac, and Jellyfin for Android TV on Fire TV (a secondary check); tool tokens, and the Plex-compatible API for tools with Kometa tested (Quick Connect, remote control, discovery and what Swiftfin needs to play and browse were built ahead: see the note below) | A household moves off Plex, keeps its place in every show, and watches on it on the Apple TV for a month with Plex turned off, served from the Synology; Kometa runs its collections and overlays against it |
| 1d. Ready for others | The first public release: the repository made public under the project's own organization ([practices.md](specs/practices.md#ci)); the Docker image and the Synology package, and a getting-started guide in the user docs; two-step sign-in, and single sign-on through OpenID Connect, tested against Authelia, Authentik and tsidp; app passwords; notifications in the web client, by web push, email, ntfy and Discord, with following shows, which new-episode notifications go by; reaching the server from away: the guides for Tailscale, Funnel and a reverse proxy, and the check from outside ([remote.md](specs/remote.md)) | 0.1 is released and installs on the Synology, by its package and in Docker, and a phone on mobile data plays from it through Tailscale Funnel after the guide's check |
| 1e. Tools and extras | Each shipped as its own 0.x release when ready: Tautulli tested against the Plex-compatible API; requests through Seerr and Home Assistant, each tested against the Jellyfin-compatible API; watching together across an account's own devices, in the web client and through Jellyfin's SyncPlay; where to watch on a work's page; the calendar of episodes to come; subtitles found on OpenSubtitles from the player ([playback.md](specs/playback.md#subtitles)); `.strm` files; Android phone apps checked in the emulator | A title requested in Seerr arrives through Sonarr and plays, and Home Assistant shows and controls a session; a laptop's web client and Jellyfin Media Player on the same account play a movie together and stay within 100 ms through a pause and a seek, with one resume point written |
| 2. Your own servers | The `server` backend between servers under one owner: server keys, `own` pairings made from the home server ([pairing.md](specs/pairing.md#pairing-your-own-servers)), grants with every right, source mode, the change feed, owner's metadata, relaying, port mapping as an opt-in, and pairings' notifications ([federation.md](specs/federation.md)) | A movie on the Mac plays on the Apple TV from the Synology's library, with the Synology as the home server and the Mac as a source |
| 3. Live TV | IPTV and HDHomeRun, providers combined into one channel list, feed choice, guides (XMLTV, the providers' own, and Schedules Direct) with programs matched to works, the live buffer, recordings by rule imported as library items, with their notifications; recordings on the calendar; Plex's DVR recording rules brought when moving in; HDHomeRun tested against Threadfin and a fake; Live TV in the Jellyfin-compatible API; casting channels; Live TV shared with your own paired servers' viewers, after local ones. Built ahead, by 2026-11-28: the providers and guides, programs matched to works, the live buffer, recordings by rule imported into libraries, Live TV in the Jellyfin-compatible API, the web client's guide, player and recordings, and casting channels to Google Cast and AirPlay devices. Still to do: recordings on the calendar and their notifications, Plex's DVR rules, HDHomeRun tested against Threadfin, and sharing with paired servers (after phase 2) | A recorded episode appears in its show beside downloaded ones and plays, and a channel plays on the Apple TV (in Swiftfin or Infuse where they show Jellyfin's Live TV, else in the web client on the Mac) |
| 4. Friends' servers | `friend` pairings with servers under another owner: invitation links, grants with chosen rights and limits, what each side sees, sharing back, changing and ending a pairing ([pairing.md](specs/pairing.md#invitations)), and Live TV shared with friends' viewers after local ones | A show shared by a server under another owner plays (one on Proxmox set up as a friend's, and a real friend's in the beta) |
| Version 1 release | A beta with real households; the Windows installers, the Unraid template and the release archives, and every release file signed ([practices.md](specs/practices.md#releases)); the secondary platforms checked ([practices.md](specs/practices.md#devices)); the interface and the user docs translated into the languages chosen, and the user docs complete; a security review; the benchmarks meeting the quality targets ([overview.md](specs/overview.md#quality-targets)) | 1.0.0 is released, after a beta with no known bug that loses data or breaks a pairing |
| 5a. Music | Artists, albums, tracks, MusicBrainz, the queue, gapless playback, casting to AirPlay and Cast speakers and speaker groups; music in the Jellyfin-compatible API (Finamp, Symfonium) | An album plays gaplessly from the web client and in Finamp |
| 5b. Audiobooks | On music's audio playback: books, chapters across one file or many, progress across devices, playback speed, sleep timer, bookmarks, authors, narrators and series from Audnexus and Open Library; audiobooks in the Jellyfin-compatible API | A book resumes at its chapter on another device |
| 6a. Apple apps | The apps' license decided first (below, under Risks); iPhone, iPad and Apple TV, with the Swift client library: downloads the app keeps and manages offline, as they are or converted smaller on the server ([playback.md](specs/playback.md#converted-downloads)), audiobooks with offline listening, and watching together with the account's other devices | The Apple apps play, resume and download for offline on an iPhone and an Apple TV |
| 6b. Other apps | Android (phone and TV), Samsung and LG, in an order decided then, with the Kotlin client library | Each app plays, resumes and downloads for offline on its devices |
| 7. Radarr and Sonarr | Wanting any work from its page or search (AUTO-1), sent to a Radarr or Sonarr connection with the `Fulfiller` role, whose progress shows on the work and whose imports are added as they arrive (AUTO-9); Radarr's and Sonarr's monitored titles shown as wants; movie releases on the calendar. Requests stay with Seerr ([automation.md](specs/automation.md#phase-7-radarr-and-sonarr)) | A movie wanted from its page in the web client arrives through Radarr and plays, and its progress showed on the work while it downloaded |
| 8. Requests | Requests in the server (AUTO-5): Discover (TMDB's trending, popular and upcoming), asking for a movie or a show's seasons, approval by administrators or by rules, limits per profile, the requests page and its notifications; an approved request becomes a want sent to Radarr or Sonarr through phase 7; Seerr's requests, who asked and their states, moved in (AUTO-8's Seerr half). Needs only phase 7 ([automation.md](specs/automation.md#phase-8-requests)) | A member asks for a show in the web client, an administrator approves it, Sonarr gets it and the member is told it's ready; and a household's open requests in Seerr come across with who asked |
| 9. More backends | The `object` backend (S3-compatible buckets, Google Cloud, Azure, WebDAV), debrid services as sources, the read cache, then native SMB | A library on a bucket plays without the server reading files in full, and a file in a debrid account plays without being copied |

**Where it stands** (2026-11-28): phases 1a, 1b, 1b2 and 1b3 are built,
and wait on their hand checks, which the owner runs together on the
Synology; none is written up in `bench-results/` yet
([hand-checks.md](specs/hand-checks.md#waiting)).

- **1a and 1b**, as planned: movie libraries scanned, watched and
  matched, artwork, people and credits, browsing, search, home, the
  player with Automatic quality, subtitles, copies in several parts,
  watch state, the Jellyfin-compatible API's first slice; then the
  household, backups and restoring, and the web client's Settings, Users
  and Account pages.
- **1b2, Shows**: designed (#253); scanned and matched on TMDB (#259); played in order,
  with Next up, Continue Watching, season and show marks and limits by
  episode (#268); their pages in the web client (#266); and in Jellyfin's
  apps, with Next up, resume and Latest grouped by show (#265). The
  playback queue came with them: designed (#247); on the server, with
  autoplay and Jellyfin's `PlayNext`, `PlayLast` and `PlayShuffle` (#256),
  another session's queue following Activity's rules (#264); and in the
  web client's player and cast menu (#262). Follow-ups: #261, #267,
  #269, #270, #258, #263.
- **1b3, Activity**: designed (#238); Now playing, Stop with a message and
  Tasks (#248); the Dashboard, History and the server's numbers (#249).
  Follow-ups: #251, #252.
- **Also built** since the last note: a profile's theme, font set and text
  size (#239); the Synology package (#255); the sidebar collapsing to its
  icons (#287, #290).

Built ahead of its phase:

- **Casting** to Google Cast and AirPlay devices with the server as the
  sender (#113; planned for 1c and 1e). **Remote control**: playback
  targets and the remote control socket, with the web client as a player
  and as a remote (#114), and a TV layout driven by the remote (#190).
- **The words** of the server and the web client in catalogs, ready for
  other languages, still English only (#119, #140, #202, #203).
- **The repository public** (planned for 1d), with CI on pull requests
  and pushes to `main`, macOS included; the packages are still built on
  pull requests that change them and by hand
  ([practices.md](specs/practices.md#ci)).
- **App passwords** and Account → Apps and devices (#242; planned for
  1d), and Home Assistant's calls to the Jellyfin-compatible API tested in
  CI (#240; its check is 1e's).
- **Live TV**, from phase 3, at the owner's choice: designed (#271);
  Schedules Direct (#273); providers, channels and guides, from M3U,
  Xtream, HDHomeRun and XMLTV (#274); tuning, connections and the pause
  buffer (#277); Settings → Live TV (#278); watching in the web client,
  with the guide and the small player (#283); recordings, rules and the
  schedule, with programs matched to works and the wants recordings make
  (#282), and in the web client (#288); and in Jellyfin's apps, channels,
  the guide and playing (#281), and recordings and timers (#289); and
  casting a channel to Google Cast and AirPlay devices, with the web
  client's player as the device's remote (designed in #299). What
  phase 3 still has to do is in its row. Follow-ups: #272, #276, #279,
  #280, #284, #285, #286, #291, #293.
- **Much of 1c's Jellyfin-compatible API**: Quick Connect (#232), sessions
  and remote control (#233), discovery on the local network (#257), and
  what Swiftfin needs to play: the bitrate test, Live TV programs as
  items, and subtitles (#294); and what Swiftfin needs to browse:
  filters, sorts, people, similar titles, item details and changing the
  password (#296). Follow-ups: #236, #237, #260, #295, #298.

Next is phase 1c, Leaving Plex. Still to build in it: moving in from Plex
([moving-in.md](specs/moving-in.md)); of the Jellyfin-compatible API,
favorites, with Infuse, Jellyfin Media Player and Jellyfin for Android TV
checked as well as Swiftfin (seek previews' `Trickplay` is built, waiting
on its hand check; resized pictures are built; the web's Background work
section and seek previews in the player are built too); and tool tokens and the Plex-compatible API,
with Kometa tested. This note is replaced when 1c starts or a phase's
hand checks pass.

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
| Watching together across accounts | Groups with other accounts on the server, by invitation, seeing only what each may see ([playback.md](specs/playback.md#watching-together)) | Movie nights with friends | Phase 1e's groups within an account proving the sync; the privacy rules for who sees what a group plays |
| Extensions | Webhooks and extension tokens (EXT-1), WebAssembly providers and indexer definitions (EXT-2), subtitle providers beyond OpenSubtitles, more notifiers (Telegram, Pushover, Gotify) | Features beyond the core, outside it | The public API settling after version 1 |
| Podcasts | Subscriptions as wanted works, episodes downloaded, how many to keep | The last kind in the catalog | Built-in downloads, or a simpler fetcher of its own |
| Away relay | Reaching the server from away with no setup ([considered/away-relay.md](specs/considered/away-relay.md)) | The gap people leaving Plex feel most | Who runs and pays for it; its domain on the Public Suffix List |
| DLNA | DLNA TVs as cast targets, then TVs browsing the server ([considered/dlna.md](specs/considered/dlna.md)) | TVs with no app | The plain-HTTP question; the transcoder's single-stream output |
| Ad breaks | Ad breaks in recordings, marked to skip, never cut ([considered/ad-breaks.md](specs/considered/ad-breaks.md)) | Recordings from commercial channels | The transcoder's measurements; a hand-marked test set |
| Passkeys | Signing in with passkeys, and as the second step ([considered/passkeys.md](specs/considered/passkeys.md)) | Phishing-resistant sign-in for servers on the internet | A `deny.toml` exception for webauthn-rs (MPL-2.0), or another library |

## Version 1

Phases 0 to 4 and the release step after them: movies, shows, your own
servers as sources, Live TV and DVR, and friends' servers, with the web client as the only first-party client, the
Jellyfin-compatible API for phones, TVs and other players, and the
Plex-compatible API for tools such as Kometa. Music and audiobooks come
after version 1, in phase 5. The phases can overlap once phase 1c is
done.

Steps 0 to 1c are tagged builds, used privately, not released. Phase 1d's 0.x release is the first public one; 1e and phases 2 to 4 follow as 0.x releases
([practices.md](specs/practices.md#versions)).

Version 1 has wanted works (for Live TV's recordings) and the calendar,
but no requests of its own and no built-in downloads. Requests come from
Seerr (Overseerr and Jellyseerr, merged), which people may already run: it
signs in through the Jellyfin-compatible API, sees what the library has,
and sends titles to Radarr and Sonarr, whose imports show up as they
arrive. Phase 7 lets the server want any work itself and send it to
Radarr or Sonarr, showing their progress, and phase 8 brings requests
into the server, so Seerr is no longer needed. Built-in downloads are
[under consideration](#under-consideration). Phases 7 to 9 come after
native apps, though they can swap with them; nothing before them depends
on them.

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
| `deploy/` | The Docker image, Windows installers, Synology package, Unraid template and service files, renamed ([ops.md](specs/ops.md#where-it-runs)); in `deploy/` so far: the Docker image, the Synology package, and the systemd and launchd files |
| `cast/`, `airplay/` | Casting to Google Cast and AirPlay devices, built during phase 1b |
| Requests and the Radarr and Sonarr connections | Radarr and Sonarr connections in phase 7, requests in phase 8 |
| `jellyfin/` | The Jellyfin-compatible API (`crates/jellyfin`), from phase 1a's first slice; Live TV, Quick Connect, remote control and discovery are new |
| `plex/` | The Plex-compatible API for tools, from phase 1c (Kometa) and 1e (Tautulli), without its playback |
| `import/` | Moving in from Plex, from phase 1c |
| Audiobook support (migrations 0055, 0056, 0062) | A starting point for audiobooks in phase 5 |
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
  for it is decided before it's taken on ([considered/away-relay.md](specs/considered/away-relay.md#open-questions));
  everything else works without it.

- **Scope.** Version 1 holds two large ideas (one library from many
  sources, and Live TV), two compatibility APIs and moving in from Plex,
  mostly built by one person; automation beyond wanting comes after it,
  narrowed to Radarr and Sonarr. Each step ends usable, from 1d as a public 0.x release, and
  sources wait until the library is solid. If version 1 runs long, these
  go first, in this order, to a release after it: friends' servers (phase
  4; own servers stay), HDHomeRun tuners (IPTV stays), Tautulli. Kometa and moving in from
  Plex stay.
- **Leaning on Seerr.** Until phase 8, requests depend on Seerr, which
  reads the library through the Jellyfin-compatible API and could break on
  a change on either side. A CI test runs Seerr against a test server
  ([jellyfin.md](specs/jellyfin.md#seerr)); if it can't be kept working,
  the server has no requests until phase 8, and phase 8 moves earlier, ahead of the native apps if need be.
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
  app until phase 6b: Jellyfin's apps for them need jellyfin-web served,
  which the server doesn't do. Until then, people use the web client in
  the TV's browser or cast to it; casting to DLNA TVs, under
  consideration, would help TVs left without an app.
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
2. **The public repository and keys**, needed by phase 1d's release,
   the first public one: the public repository, packages and domain, the
   project's own GitHub organization (it doesn't live under pley-media-server), and registering
   the TMDB and fanart.tv project keys, with TMDB's confirmation that a
   key may ship in open source builds
   ([scanning.md](specs/scanning.md#project-keys)).
