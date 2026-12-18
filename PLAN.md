# Plan

Bosh is a self-hosted media server written in Rust and licensed under
AGPL-3.0-only. See the [overview](specs/overview.md) for its goals and architecture.

This is a working plan. Phase numbers group related work and give the
specs stable references. We build features out of order when priorities
change or an opportunity comes up. Technical dependencies still apply.

The [public roadmap](https://bosh.media/features/checklist/#roadmap-next)
shows product priorities. The [backlog (#426)](https://github.com/sibartlett/bosh/issues/426)
sets the order of active batches and records what’s paused.

Contents: [Priorities](#priorities) · [Specs](#specs) · [Phases](#phases) · [Version 1](#version-1) ·
[Reused from Pley](#reused-from-pley) · [Risks](#risks) ·
[Open questions](#open-questions)

## Priorities

The [feature checklist](site/src/data/feature-checklist.ts) lists individual
features. These groups carry no dates or release commitments.

- **Next** — Finish Plex migration and tool support, add two-step sign-in,
  OpenID Connect and remote access guides. Add subtitle search, episode and
  recording calendars, and alerts for shows and recordings. Connect Radarr
  and Sonarr so Bosh can handle requests and approvals directly.
- **Later** — Watch together, show where to stream a title, add Windows and
  Unraid installation options, pair servers you own, import existing Seerr
  requests and add movie releases to the calendar.
- **On the horizon** — Music, audiobooks, native Apple, Android and TV apps,
  Live TV across servers, sharing with friends, object storage and WebDAV.

## Specs

Drafts in `specs/`, expected to change. Each names the requirements in the
overview it meets, and its opening says what of it is built. Status as of 2026-12-04.

| Spec | What | Status |
|---|---|---|
| [overview.md](specs/overview.md) | Goals, media, quality targets, requirements, architecture, glossary | Draft |
| [practices.md](specs/practices.md) | How it's built: what comes from Pley, the repository, Rust, migrations, API stability, testing, CI, versions, releases, security reports, docs, review | In use |
| [user-documentation.md](specs/user-documentation.md) | Public guides for watching and running Bosh, search, publishing and verification | First guides and search built |
| [hand-checks.md](specs/hand-checks.md) | Checks run by hand on real machines (Synology, Linux, Windows, Raspberry Pi, Mac, network shares, clients), and where their results go | Draft; none run yet |
| [ops.md](specs/ops.md) | Running the server: the programs, platforms, ports, configuration, the data folder and keys, backups, restoring, moving to another computer, upgrades, starting and stopping, logs, health, metrics, disk space, the command line, support bundles, no telemetry | Partly built |
| [catalog.md](specs/catalog.md) | Libraries, works of every kind, files and copies, availability and wants, ids, metadata sources, people's data, access | Partly built |
| [scanning.md](specs/scanning.md) | Scanning and metadata: finding changes per backend, settling, offline locations, reading files, names, sidecars, identifying and scoring, Needs a match, providers, fetching, refreshing, background work, speed | Partly built |
| [playback.md](specs/playback.md) | Device profiles, the decision, choosing a copy, tracks, HDR, quality and Automatic on the server, sessions, streams, copies on other servers, markers | Partly built |
| [accounts.md](specs/accounts.md) | Accounts and profiles, roles, limits, invitations, passwords, PINs, passkeys, two-step sign-in, single sign-on, confirming for administration, sessions, switching profile, app passwords, app, Jellyfin and tool tokens, scopes, Quick Connect approval | Partly built |
| [api.md](specs/api.md) | Conventions, versions, types, sign-in and scopes, errors, keyset listings, server-composed screens, media addresses, events, remote control, the OpenAPI document | Partly built |
| [web.md](specs/web.md) | The web client: stack, shape, signing in, first-run setup, home, libraries, a work's page, search, the player, offline downloads, music, Live TV, the calendar, requests (phase 7), casting and remote, account, administration, activity, accessibility, languages, browsers, performance, security, testing | Partly built |
| [notifications.md](specs/notifications.md) | Notifications: kinds for everyone, security and administrators, channels (web client, web push, email, ntfy, Discord), choosing, grouping, quiet hours, the `Notifier` role | Web push for downloads' kinds built ahead; the rest not started |
| [integrations.md](specs/integrations.md) | The shared layer for everything outside: integrations, connections, roles, settings and secrets, health, budgets, the read proxy | Partly built |
| [sources.md](specs/sources.md) | The source layer: one Rust trait for local folders, shares, other servers, S3, debrid | Partly built (the `local` backend) |
| [live.md](specs/live.md) | Providers combined into one channel list, feed choice, connections and who comes first, recordings, Live TV through sources | Mostly built |
| [automation.md](specs/automation.md) | Wanted works, following and the calendar (version 1); requests through Radarr and Sonarr (phase 7) and approvals (phase 8), outlined; built-in downloads (under consideration, outlined) | Partly built (Live TV's wants) |
| [casting.md](specs/casting.md) | Casting to Google Cast, AirPlay and DLNA devices from the web client, with the server as sender; device models, pairing, Live TV casting; DLNA TVs as cast targets and browsing the server (under consideration) | Partly built |
| [moving-in.md](specs/moving-in.md) | Moving in from Plex (libraries, people and limits, watch state, collections and smart collections, matches, edits, chosen artwork, markers, recording rules), moving in again; Jellyfin sketched, not planned | Mostly built (Plex) |
| [federation.md](specs/federation.md) | Other servers as sources: pairing scope, the change feed, identification | Not started |
| [remote.md](specs/remote.md) | Reaching the server from away: the ways (Tailscale, Funnel, a reverse proxy, and the away relay, under consideration), their guides, the check from outside, being on the internet | Named proxies built (RP1), and their list in Settings → Network (RP3); the rest not started |
| [pairing.md](specs/pairing.md) | Server keys and ids, connections over iroh, relays, port mapping, invitations, pairing your own servers, sharing back, events, grants, players and sources, ending, versions | Not started (iroh measured) |
| [jellyfin.md](specs/jellyfin.md) | The Jellyfin-compatible API: what it maps, sign-in and Quick Connect, profiles as users, playback, Live TV, remote control, discovery, the apps tested | Mostly built |
| [plex.md](specs/plex.md) | The Plex-compatible API for tools: Kometa, Tautulli, `python-plexapi`; tokens, integer keys, editing, filters, collections and hubs, sessions and notifications, checked against Plex's OpenAPI document | Not started (box-set collections, for moving in) |
| [considered/](specs/considered/) | Designs for items under consideration, kept so a decision to take one on starts from something: the away relay, DLNA, ad breaks, passkeys, other media servers as sources; and offline downloads in the web client, taken on as phase 1f | Under consideration |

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
| 1c. Leaving Plex | Moving in from Plex (users as profiles, libraries and matches, watch state, progress, ratings, collections and smart collections, playlists, edits, artwork, markers); the rest of the Jellyfin-compatible API, for all of 1a, 1b and 1b2, with Jellyfin tokens, Quick Connect, remote control and discovery, checked with Swiftfin and Infuse on Apple TV, iPhone and iPad, and Infuse and Jellyfin Media Player on the Mac, and Jellyfin for Android TV on Fire TV (a secondary check); tool tokens, and the Plex-compatible API for tools with Kometa tested. Built ahead, by 2026-12-04: moving in from Plex, all but matches Plex made differently; collections and playlists, My List, seek previews, markers and resized pictures, which moving in and Jellyfin's apps use; and of the Jellyfin-compatible API, Quick Connect, remote control, discovery, favorites, BoxSets and Playlists, `Trickplay`, `MediaSegments`, and what Swiftfin needs to play and browse. Still to do: matches from Plex; Infuse, Jellyfin Media Player and Jellyfin for Android TV checked; tool tokens and their scopes, with editing metadata through the Jellyfin-compatible API; and the Plex-compatible API with Kometa tested | A household moves off Plex, keeps its place in every show, and watches on it on the Apple TV for a month with Plex turned off, served from the Synology; Kometa runs its collections and overlays against it |
| 1d. Ready for others | The first public release: the repository made public under the project's own organization ([practices.md](specs/practices.md#ci)); the Docker image and the Synology package, and a getting-started guide in the user docs; two-step sign-in, and single sign-on through OpenID Connect, tested against Authelia, Authentik and tsidp; app passwords; notifications in the web client, by web push, email, ntfy and Discord, with following shows, which new-episode notifications go by; reaching the server from away: the guides for Tailscale, Funnel and a reverse proxy, and the check from outside ([remote.md](specs/remote.md)). Built ahead, by 2026-12-04: the repository public, under the owner's account; the Docker image and the Synology package; app passwords; and by 2026-12-09, named reverse proxies (`trusted_proxies`, RP1). Still to do: the project's own organization, the getting-started guide, two-step sign-in, single sign-on, notifications and following shows, the guides for reaching the server from away, and the release | 0.1 is released and installs on the Synology, by its package and in Docker, and a phone on mobile data plays from it through Tailscale Funnel after the guide's check |
| 1e. Tools and extras | Each shipped as its own 0.x release when ready: Tautulli tested against the Plex-compatible API; Home Assistant tested against the Jellyfin-compatible API; watching together across an account's own devices, in the web client and through Jellyfin's SyncPlay; where to watch on a work's page; the calendar of episodes to come; subtitles found on OpenSubtitles from the player ([playback.md](specs/playback.md#subtitles)); `.strm` files; Android phone apps checked in the emulator. Built ahead: Home Assistant's calls tested in CI, not yet against a real Home Assistant | Home Assistant shows and controls a session; a laptop's web client and Jellyfin Media Player on the same account play a movie together and stay within 100 ms through a pause and a seek, with one resume point written |
| 1f. Offline in the web client | Built: the [installed web app](specs/web.md#offline-downloads) collects queued downloads, plays them offline and syncs progress on reconnect. The server [converts and shares copies](specs/playback.md#converted-downloads), checks chunks and cleans up storage. The web client shows the queue in Activity and sets the storage budget in Playback. [Web push](specs/notifications.md#downloads-by-web-push) covers ready and stalled downloads. Pending device checks: CLI-22, CLI-23 and CLI-24. | A season asked for on the laptop is on the phone by the evening, collected while the app was open, and plays on a flight with no signal; what was watched there is the server's once the phone is back online |
| 2. Your own servers (after 1.0) | The `server` backend between servers under one owner: server keys, `own` pairings made from the home server ([pairing.md](specs/pairing.md#pairing-your-own-servers)), grants with every right, source mode, the change feed, owner's metadata, relaying, port mapping as an opt-in, and pairings' notifications ([federation.md](specs/federation.md)) | A movie on the Mac plays on the Apple TV from the Synology's library, with the Synology as the home server and the Mac as a source |
| 3. Live TV | IPTV and HDHomeRun, providers combined into one channel list, feed choice, guides (XMLTV, the providers' own, and Schedules Direct) with programs matched to works, the live buffer, recordings by rule imported as library items, with their notifications; recordings on the calendar; Plex's DVR recording rules brought when moving in; HDHomeRun tested against Threadfin and a fake; Live TV in the Jellyfin-compatible API; casting channels; Live TV shared with your own paired servers' viewers, after local ones. Built ahead, by 2026-12-04: the providers and guides, programs matched to works, the live buffer, recordings by rule imported into libraries, Live TV in the Jellyfin-compatible API, the web client's guide, player and recordings, casting channels to Google Cast and AirPlay devices, and Plex's DVR rules brought when moving in. Still to do: recordings on the calendar and their notifications, HDHomeRun tested against Threadfin, and sharing with paired servers (after 1.0 and phase 2) | A recorded episode appears in its show beside downloaded ones and plays, and a channel plays on the Apple TV (in Swiftfin or Infuse where they show Jellyfin's Live TV, else in the web client on the Mac) |
| 4. Friends' servers (after 1.0) | `friend` pairings with servers under another owner: invitation links, grants with chosen rights and limits, what each side sees, sharing back, changing and ending a pairing ([pairing.md](specs/pairing.md#invitations)), and Live TV shared with friends' viewers after local ones | A show shared by a server under another owner plays (one on Proxmox set up as a friend's, and a real friend's in the beta) |
| Version 1 release | A beta with real households; the Windows installers, the Unraid template and the release archives, and every release file signed ([practices.md](specs/practices.md#releases)); the secondary platforms checked ([practices.md](specs/practices.md#devices)); the interface and the user docs translated into the languages chosen, and the user docs complete; a security review; the benchmarks meeting the quality targets ([overview.md](specs/overview.md#quality-targets)). Built ahead: the words in catalogs, ready for other languages | The household workflows below pass in beta with no known data-loss bugs |
| 5a. Music | Artists, albums, tracks, MusicBrainz, the queue, gapless playback, casting to AirPlay and Cast speakers and speaker groups; music in the Jellyfin-compatible API (Finamp, Symfonium) | An album plays gaplessly from the web client and in Finamp |
| 5b. Audiobooks | On music's audio playback: books, chapters across one file or many, progress across devices, playback speed, sleep timer, bookmarks, authors, narrators and series from Audnexus and Open Library; audiobooks in the Jellyfin-compatible API | A book resumes at its chapter on another device |
| 6a. Apple apps | The apps' license decided first (below, under Risks); iPhone, iPad and Apple TV, with the Swift client library: downloads the app keeps and manages offline, as they are or converted smaller on the server ([playback.md](specs/playback.md#converted-downloads)), audiobooks with offline listening, and watching together with the account's other devices | The Apple apps play, resume and download for offline on an iPhone and an Apple TV |
| 6b. Other apps | Android (phone and TV), Samsung and LG, in an order decided then, with the Kotlin client library | Each app plays, resumes and downloads for offline on its devices |
| 7. Requests | One Request button (AUTO-1, AUTO-5) on a work, on a show's missing seasons, and wherever a title that isn't here is met (Search everywhere, box sets, people, More like this, My List), sent straight to a Radarr or Sonarr connection with the `Fulfiller` role, whose progress shows on the work and on Requests and whose imports are added as they arrive (AUTO-9); Radarr's and Sonarr's monitored titles shown as wants; titles that aren't here kept as TMDB references; no approval, and no notifications needed; then Discover (RQ6), split in RQ9 into [Requests' rows](specs/catalog.md#requests-rows) of titles that aren't here and Home's [Because you watched and Coming soon](specs/catalog.md#because-you-watched-and-coming-soon). Movie releases on the calendar follow later ([automation.md](specs/automation.md#phase-7-requests-through-radarr-and-sonarr)) | A film that isn't in the library, found with Search everywhere and requested, arrives through Radarr and plays, and a missing season requested arrives through Sonarr, their progress shown while they downloaded; checked against real Radarr and Sonarr in Docker on a test machine |
| 8. Approvals | For other members (AUTO-5): requests that wait for an administrator or a rule, approving and declining on Requests, the administrators' indicator, and the approved and declined notifications once notifications are built ([automation.md](specs/automation.md#phase-8-approvals)) | A member requests a season, an administrator approves it, Sonarr gets it and the member sees it's ready on the Requests page |
| 8 follow-up. Seerr import | One-time import of existing requests (AUTO-8) after native requests work | Imported requests retain their status and the requester’s Bosh profile |
| 9. More backends | The `object` backend (S3-compatible buckets, Google Cloud, Azure, WebDAV), debrid services as sources, the read cache, then native SMB | A library on a bucket plays without the server reading files in full, and a file in a debrid account plays without being copied |

**Offline downloads (1f)** are built in the server and installed web app.
The remaining [device checks](specs/hand-checks.md#waiting) cover iPhone
storage, Android background fetching and phone notifications.

**Earlier progress (2026-12-04)**: phases 1a, 1b, 1b2 and 1b3 are built,
and wait on their hand checks, which the owner runs together on the
Synology; none is written up in `bench-results/` yet
([hand-checks.md](specs/hand-checks.md#waiting)). Since the last note
(2026-11-28), most of phase 1c and more of phase 3 were built ahead, at
the owner's choice: features first, the release after. Since 2026-12-02
the follow-ups those left are worked as batches, one at a time, in the
order of the pinned [backlog issue (#426)](https://github.com/sibartlett/bosh/issues/426).

- **1a and 1b**, as planned: movie libraries scanned, watched and
  matched, artwork, people and credits, browsing, search, home, the
  player with Automatic quality, subtitles, copies in several parts,
  watch state, the Jellyfin-compatible API's first slice; then the
  household, backups and restoring, and the web client's Settings, Users
  and Account pages.
- **1b2, Shows**: scanned and matched on TMDB, played in order with Next
  up and Continue Watching, their pages in the web client, and in
  Jellyfin's apps (#253 to #268). The playback queue came with them, on
  the server, in the player and in the cast menu (#247, #256, #262).
- **1b3, Activity**: Now playing, Stop with a message, Tasks, the
  Dashboard, History and the server's numbers (#248, #249). Since then:
  what Bosh sends, charted, and who it's sending to now (#305); Tasks as
  a card per kind of work, from a record of each run kept 30 days (#421,
  #422, #424).

Built ahead of its phase, by the phase it belongs to:

- **1c, Leaving Plex.**
  - *Moving in from Plex* (designed in #358): people as profiles, with
    their pictures and limits; libraries and matches; watch state,
    progress, ratings and watch history; collections, smart collections
    and playlists, their rules translated; edits, chosen artwork and
    markers; earlier dates added; Plex's DVR recording rules; picking up
    a stopped move and moving in again; and the web client's screens
    (#363, #366, #369, #372, #398, #427). Not yet: matches Plex made
    differently ([moving-in.md](specs/moving-in.md#the-librarys-care)).
  - *Collections and playlists* (designed in #347): collections made by
    administrators, playlists made by every profile for itself, smart
    rules for both, pinned rows, and Jellyfin's BoxSets and Playlists
    (#356, #359). TMDB's box sets are apart from collections, with a Box
    sets tab and the "Part of" strip (#403, #404); the Collections tab is
    one grid with sort and search, with no categories (#406); labels in
    rules are for administrators and an account's main profile only
    (#465).
  - *My List and the profile's own rating*, which are Jellyfin's
    favorites and likes (#351).
  - *Seek previews*, made in the background in a shared order (most
    likely played next first), on VAAPI where it can, one file at a
    time per storage; Settings' Background work, the seek bar's previews,
    and Jellyfin's `Trickplay` (#338, #350, #354, #418, #420).
  - *Intro and credits markers*: Skip intro, Up next at the credits, and
    Jellyfin's `MediaSegments` (#368).
  - *Resized pictures* for Jellyfin's apps, at the sizes they ask for,
    cached (#360).
  - *Much of the Jellyfin-compatible API*: Quick Connect (#232),
    sessions and remote control (#233), discovery (#257), what Swiftfin
    needs to play and to browse (#294, #296, #332), Infuse's startup
    probes (#396), and sign-in follow-ups (#432).
- **1d, Ready for others**: the repository public, with CI on pull
  requests and pushes to `main`, macOS included (#334; under the owner's
  account, not yet the project's own organization); the Synology package
  (#255) and the Docker image; app passwords and Account → Apps and
  devices (#242).
- **1e, Tools and extras**: Home Assistant's calls to the
  Jellyfin-compatible API tested in CI (#240; the check against a real
  Home Assistant is still 1e's).
- **3, Live TV**: designed (#271); the providers and guides (M3U,
  Xtream, HDHomeRun, XMLTV, Schedules Direct); tuning, connections and
  the pause buffer; recordings, rules and the schedule, with programs
  matched to works; Settings → Live TV; the guide, the player and
  recordings in the web client; Live TV and recordings in Jellyfin's
  apps (#273 to #289); casting a channel to Google Cast and AirPlay
  devices (#299, #301); Plex's DVR rules moved in (#366); and a 1080p
  feed where a browser can't play 4K (#434). What phase 3 still has to
  do is in its row.
- **Version 1 release**: the words of the server and the web client in
  catalogs, ready for other languages, still English only (#119, #140,
  #202, #203).
- **Casting and remote control**, planned for 1c and 1e: casting to
  Google Cast and AirPlay devices with the server as the sender (#113),
  the web client as a player and as a remote (#114), and a TV layout
  driven by the remote (#190), now with game controllers too (#412,
  #416).

Not in the plan, and built:

- **Hardware transcoding** on Rockchip boards (#303, #316; its check
  waits for a board), and Pley's automatic presets (#399).
- **Settings → Logs**: reading, filtering and following the logs, and
  copying them for a support request ([ops.md](specs/ops.md#logs);
  #436, #440). Settings and Account list only the areas that are built.
- **Places for addresses**: the home network, a private network or a
  country beside an address, from an optional country list
  ([ops.md](specs/ops.md#places-for-addresses); #458, #459).
- **Long lists**: paged by keyset, drawn only near the window, with Back
  returning to your place (#410, #411); browsing widened and Home
  featuring new arrivals (#397).

Next is the backlog in #426, one batch at a time; L4 (Jellyfin
recordings' follow-ups) is in progress. After the backlog come two
candidates, in an order the owner hasn't settled yet (2026-12-04):
what's left of phase 1c (tool tokens and the Plex-compatible API, with
Kometa tested; matches from Plex, the Matches screen;
and Infuse, Jellyfin Media Player and Jellyfin for Android TV checked as
well as Swiftfin), and notifications, with following shows and the
calendar, designed first. This note is replaced when the backlog empties
or a phase's hand checks pass.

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
| No spoilers | Unseen episodes' thumbnails and summaries hidden, and for reality shows their titles and cast, as a profile chooses ([considered/no-spoilers.md](specs/considered/no-spoilers.md)) | Competitions and dramas watched later than they air | Reading TMDB's show type; a design for the setting and hidden episodes |
| Other media servers as sources | Libraries on a Jellyfin, Emby, Pley or Plex server read as a source, signed in as a user there, streamed as they play ([considered/media-server-sources.md](specs/considered/media-server-sources.md)) | A friend's server that shares with you, and the household's own old server during a gradual move | Phase 2's `server` backend (remote reads, the start-of-file cache, health); for Plex, two hand checks (PLX-2, PLX-3) |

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
new media. Offline playback of media already in the library is built.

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
2. **The project's home and keys**, needed by phase 1d's release,
   the first public one: the repository is public (2026-11-28), under the
   owner's account, and moves to the project's own GitHub organization
   soon (decided 2026-12-04; it doesn't live under pley-media-server);
   still to settle are its packages and domain, and registering
   the TMDB and fanart.tv project keys, with TMDB's confirmation that a
   key may ship in open source builds
   ([scanning.md](specs/scanning.md#project-keys)).
